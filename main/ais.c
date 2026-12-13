// Wi-Fi + Open Waters AIS websocket client + MMSI-keyed ship table.
// Feed format and limits: see CLAUDE.md.
#include "ais.h"
#include <math.h>
#include <string.h>
#include "cJSON.h"
#include "esp_crt_bundle.h"
#include "esp_event.h"
#include "esp_heap_caps.h"
#include "esp_http_client.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_timer.h"
#include "esp_websocket_client.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "mem.h"
#include "region.h"
#include "secrets.h"
#include "web.h"

static const char *TAG = "ais";

#define FEED_URI   "wss://ais.openwaters.io/v1/stream"
#define STR_(x) #x
#define STR(x) STR_(x)
#define BOX STR(FEED_S) "," STR(FEED_W) "," STR(FEED_N) "," STR(FEED_E)
#define SUBSCRIBE "{\"type\":\"subscribe\",\"bbox\":[[" BOX "]]}"
#define MAX_SHIPS  AIS_MAX_SHIPS
#define MSG_MAX    (16 * 1024)
#define STALE_US   (10LL * 60 * 1000000)

static ship_t *ships;  // PSRAM
static esp_websocket_client_handle_t ws;
static char *msg;      // reassembly buffer, PSRAM
static SemaphoreHandle_t lock;  // guards ships[] between the ws task and the UI

static void *psram_malloc(size_t n)
{
    return heap_caps_malloc(n, MALLOC_CAP_SPIRAM);
}

// ponytail: linear scan over 400 entries, fine at ~1 msg/s; hash if the area grows
static ship_t *ship_get(uint32_t mmsi)
{
    int64_t now = esp_timer_get_time();
    ship_t *free_slot = NULL;
    for (int i = 0; i < MAX_SHIPS; i++) {
        if (ships[i].mmsi == mmsi) return &ships[i];
        if (!free_slot && (ships[i].mmsi == 0 || now - ships[i].seen_us > STALE_US)) free_slot = &ships[i];
    }
    if (!free_slot) return NULL;  // table full of fresh ships: drop
    memset(free_slot, 0, sizeof(*free_slot));
    free_slot->mmsi = mmsi;
    free_slot->nav = 255;
    return free_slot;
}

int ais_snapshot(ship_t *out, int max)
{
    int n = 0;
    int64_t now = esp_timer_get_time();
    xSemaphoreTake(lock, portMAX_DELAY);
    for (int i = 0; i < MAX_SHIPS && n < max; i++)
        if (ships[i].mmsi && ships[i].lat != 0 && now - ships[i].seen_us <= STALE_US) out[n++] = ships[i];
    xSemaphoreGive(lock);
    return n;
}

int ais_ship_count(void)
{
    int n = 0;
    int64_t now = esp_timer_get_time();
    xSemaphoreTake(lock, portMAX_DELAY);
    for (int i = 0; i < MAX_SHIPS; i++)
        if (ships[i].mmsi && now - ships[i].seen_us <= STALE_US) n++;
    xSemaphoreGive(lock);
    return n;
}

static void set_name(ship_t *s, const char *n)
{
    if (!n || !*n) return;
    strlcpy(s->name, n, sizeof(s->name));
    for (int i = strlen(s->name) - 1; i >= 0 && (s->name[i] == ' ' || s->name[i] == '@'); i--) s->name[i] = 0;
}

static float num(const cJSON *o, const char *k)
{
    const cJSON *v = cJSON_GetObjectItem(o, k);
    return cJSON_IsNumber(v) ? (float)v->valuedouble : NAN;
}

static void set_str(char *dst, size_t n, const cJSON *v)
{
    if (!cJSON_IsString(v) || !v->valuestring[0]) return;
    strlcpy(dst, v->valuestring, n);
    for (int i = strlen(dst) - 1; i >= 0 && (dst[i] == ' ' || dst[i] == '@'); i--) dst[i] = 0;
}

static double val(const cJSON *o, const char *k)  // 0 if missing
{
    const cJSON *v = cJSON_GetObjectItem(o, k);
    return cJSON_IsNumber(v) ? v->valuedouble : 0;
}

// REST snapshot feature properties.
static void details_from_props(ship_t *s, const cJSON *p)
{
    if (val(p, "type") > 0) s->type = val(p, "type");
    if (val(p, "length") > 0) s->length = val(p, "length");
    if (val(p, "beam") > 0) s->beam = val(p, "beam");
    if (val(p, "draught") > 0) s->draught = val(p, "draught");
    if (val(p, "imo") > 0) s->imo = val(p, "imo");
    if (val(p, "heading") > 0 && val(p, "heading") < 360) s->heading = val(p, "heading");
    if (cJSON_GetObjectItem(p, "nav_status")) s->nav = val(p, "nav_status");
    set_str(s->flag, sizeof(s->flag), cJSON_GetObjectItem(p, "flag"));
    set_str(s->callsign, sizeof(s->callsign), cJSON_GetObjectItem(p, "callsign"));
    set_str(s->dest, sizeof(s->dest), cJSON_GetObjectItem(p, "destination"));
    set_str(s->eta, sizeof(s->eta), cJSON_GetObjectItem(p, "eta"));
}

// Websocket aisstream-style message object (position, ShipStaticData, StaticDataReport).
static void details_from_msg(ship_t *s, const cJSON *m)
{
    const cJSON *rb = cJSON_GetObjectItem(m, "ReportB");
    const cJSON *src = rb ? rb : m;  // class B static part B carries type/dimensions/callsign
    double t = val(src, rb ? "ShipType" : "Type");
    if (t > 0) s->type = t;
    const cJSON *dim = cJSON_GetObjectItem(src, "Dimension");
    if (dim && val(dim, "A") + val(dim, "B") > 0) {
        s->length = val(dim, "A") + val(dim, "B");
        s->beam = val(dim, "C") + val(dim, "D");
    }
    if (val(m, "ImoNumber") > 0) s->imo = val(m, "ImoNumber");
    if (val(m, "MaximumStaticDraught") > 0) s->draught = val(m, "MaximumStaticDraught");
    if (val(m, "TrueHeading") > 0 && val(m, "TrueHeading") < 360) s->heading = val(m, "TrueHeading");
    if (cJSON_GetObjectItem(m, "NavigationalStatus")) s->nav = val(m, "NavigationalStatus");
    set_str(s->callsign, sizeof(s->callsign), cJSON_GetObjectItem(src, "CallSign"));
    set_str(s->dest, sizeof(s->dest), cJSON_GetObjectItem(m, "Destination"));
}

// Caller holds lock. NAN = field not present. age_us: how long ago the data was heard. Returns NULL if the table is full.
static ship_t *upsert(uint32_t mmsi, float lat, float lon, float sog, float cog, const char *name, int64_t age_us)
{
    ship_t *s = ship_get(mmsi);
    if (!s) return NULL;
    int64_t seen = esp_timer_get_time() - age_us;
    if (seen > s->seen_us) s->seen_us = seen;  // never make a ship look older than we already know it is
    if (lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180) {  // false for NAN and AIS "unavailable" 91/181
        s->lat = lat;
        s->lon = lon;
    }
    if (sog >= 0 && sog < 102.3f) s->sog = sog;  // 102.3 = unavailable
    if (cog >= 0 && cog < 360) s->cog = cog;     // 360 = unavailable
    set_name(s, name);
    return s;
}

static void handle_event(const char *json)
{
    cJSON *root = cJSON_Parse(json);
    if (!root) return;
    const cJSON *type = cJSON_GetObjectItem(root, "type");
    const cJSON *mmsi = cJSON_GetObjectItem(root, "mmsi");
    const cJSON *mt = cJSON_GetObjectItem(root, "msg_type");
    if (!cJSON_IsString(type) || strcmp(type->valuestring, "event") || !cJSON_IsNumber(mmsi) || !cJSON_IsString(mt)) {
        if (cJSON_IsString(type) && strcmp(type->valuestring, "event")) ESP_LOGI(TAG, "feed: %.200s", json);
        goto out;
    }
    const cJSON *m = cJSON_GetObjectItem(root, "message");
    const cJSON *n = cJSON_GetObjectItem(m, "Name");  // ShipStaticData
    if (!n) n = cJSON_GetObjectItem(cJSON_GetObjectItem(m, "ReportA"), "Name");  // StaticDataReport
    xSemaphoreTake(lock, portMAX_DELAY);
    ship_t *s = upsert((uint32_t)mmsi->valuedouble, num(root, "lat"), num(root, "lon"), num(m, "Sog"), num(m, "Cog"),
                       cJSON_IsString(n) ? n->valuestring : NULL, 0);
    if (s) details_from_msg(s, m);
    ship_t copy = s ? *s : (ship_t){0};  // log outside the lock: the UI waits on it
    xSemaphoreGive(lock);
    if (copy.mmsi)
        ESP_LOGI(TAG, "%u %-20s %s %.4f,%.4f %.1fkn %.0fdeg", (unsigned)copy.mmsi, copy.name, mt->valuestring, copy.lat, copy.lon, copy.sog, copy.cog);
out:
    cJSON_Delete(root);
}

// One-shot REST snapshot of the box (names, positions, speed, course) so the map is not empty after boot and names do not
// wait for the next static-data broadcast (every ~6 min per ship). Repeated every 10 min.
#define SNAP_URL "https://ais.openwaters.io/v1/vessels?bbox=" BOX "&max_age=10m"
#define SNAP_MAX (320 * 1024)
static char *snap_buf;
static size_t snap_len;

static esp_err_t snap_http_ev(esp_http_client_event_t *e)
{
    if (e->event_id == HTTP_EVENT_ON_DATA) {
        if (snap_len + e->data_len < SNAP_MAX) {
            memcpy(snap_buf + snap_len, e->data, e->data_len);
            snap_len += e->data_len;
        } else {
            snap_len = SNAP_MAX;  // overflow: discard
        }
    }
    return ESP_OK;
}

static void load_snapshot(const char *json)
{
    cJSON *root = cJSON_Parse(json);
    if (!root) return;
    int n = 0;
    const cJSON *f;
    cJSON_ArrayForEach(f, cJSON_GetObjectItem(root, "features"))
    {
        const cJSON *p = cJSON_GetObjectItem(f, "properties");
        const cJSON *c = cJSON_GetObjectItem(cJSON_GetObjectItem(f, "geometry"), "coordinates");
        const cJSON *mm = cJSON_GetObjectItem(p, "mmsi"), *nm = cJSON_GetObjectItem(p, "name");
        const cJSON *kind = cJSON_GetObjectItem(p, "kind");
        if (!cJSON_IsNumber(mm) || cJSON_GetArraySize(c) < 2) continue;
        if (cJSON_IsString(kind) && strcmp(kind->valuestring, "vessel")) continue;
        xSemaphoreTake(lock, portMAX_DELAY);
        ship_t *s = upsert((uint32_t)mm->valuedouble, cJSON_GetArrayItem(c, 1)->valuedouble, cJSON_GetArrayItem(c, 0)->valuedouble,
                           num(p, "sog"), num(p, "cog"), cJSON_IsString(nm) ? nm->valuestring : NULL,
                           STALE_US / 2);  // the snapshot covers the last 10 min: assume it was heard 5 min ago, not just now
        if (s) {
            details_from_props(s, p);
            n++;
        }
        xSemaphoreGive(lock);
    }
    ESP_LOGI(TAG, "snapshot: %d vessels", n);
    cJSON_Delete(root);
}

static void snapshot_task(void *arg)
{
    snap_buf = mem_psram(SNAP_MAX, "snapshot download");
    for (;;) {
        snap_len = 0;
        esp_http_client_config_t cfg = {
            .url = SNAP_URL, .event_handler = snap_http_ev, .crt_bundle_attach = esp_crt_bundle_attach, .timeout_ms = 20000,
        };
        esp_http_client_handle_t c = esp_http_client_init(&cfg);
        esp_err_t err = esp_http_client_perform(c);
        int status = esp_http_client_get_status_code(c);
        esp_http_client_cleanup(c);
        if (err == ESP_OK && status == 200 && snap_len < SNAP_MAX) {
            snap_buf[snap_len] = 0;
            load_snapshot(snap_buf);
        } else {
            ESP_LOGW(TAG, "snapshot failed: err %d status %d len %u", err, status, (unsigned)snap_len);
        }
        vTaskDelay(pdMS_TO_TICKS(10 * 60 * 1000));
    }
}

static void ws_event(void *arg, esp_event_base_t base, int32_t id, void *data)
{
    esp_websocket_event_data_t *d = data;
    switch (id) {
    case WEBSOCKET_EVENT_CONNECTED:
        ESP_LOGI(TAG, "feed connected");
        esp_websocket_client_send_text(ws, SUBSCRIBE, strlen(SUBSCRIBE), portMAX_DELAY);
        break;
    case WEBSOCKET_EVENT_DISCONNECTED:
        ESP_LOGW(TAG, "feed disconnected (client auto-reconnects)");
        break;
    case WEBSOCKET_EVENT_DATA:
        if (d->op_code != 0x1) break;  // text frames only
        if (d->payload_len >= MSG_MAX) break;  // oversized: drop
        memcpy(msg + d->payload_offset, d->data_ptr, d->data_len);
        if (d->payload_offset + d->data_len == d->payload_len) {
            msg[d->payload_len] = 0;
            handle_event(msg);
        }
        break;
    }
}

static esp_timer_handle_t retry_timer;
static int retry_count;

static void retry_connect(void *arg)
{
    esp_wifi_connect();
}

static void net_event(void *arg, esp_event_base_t base, int32_t id, void *data)
{
    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_START) {
        esp_wifi_connect();
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        // Back off 1, 2, 4 ... 30 s instead of hammering the access point while it is down.
        int delay_s = retry_count < 5 ? 1 << retry_count : 30;
        if (retry_count < 5) retry_count++;
        ESP_LOGW(TAG, "wifi down, retrying in %d s", delay_s);
        esp_timer_start_once(retry_timer, (uint64_t)delay_s * 1000000);
    } else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        retry_count = 0;
        ESP_LOGI(TAG, "wifi up, ip " IPSTR, IP2STR(&((ip_event_got_ip_t *)data)->ip_info.ip));
        if (!ws) {
            web_start();
            xTaskCreate(snapshot_task, "snap", 10240, NULL, 3, NULL);
            esp_websocket_client_config_t cfg = {
                .uri = FEED_URI, .buffer_size = 4096, .crt_bundle_attach = esp_crt_bundle_attach,
                .network_timeout_ms = 10000, .reconnect_timeout_ms = 5000,
            };
            ws = esp_websocket_client_init(&cfg);
            esp_websocket_register_events(ws, WEBSOCKET_EVENT_ANY, ws_event, NULL);
            esp_websocket_client_start(ws);
        }
    }
}

void ais_init(void)
{
    // cJSON trees of the 100 KB snapshot go to PSRAM, internal RAM is scarce
    cJSON_Hooks hooks = {.malloc_fn = psram_malloc, .free_fn = heap_caps_free};
    cJSON_InitHooks(&hooks);
    lock = xSemaphoreCreateMutex();
    ships = mem_psram_zero(MAX_SHIPS * sizeof(ship_t), "ship table");
    msg = mem_psram(MSG_MAX, "websocket message");
}

void ais_start(void)
{
    const esp_timer_create_args_t targs = {.callback = retry_connect, .name = "wifi_retry"};
    ESP_ERROR_CHECK(esp_timer_create(&targs, &retry_timer));
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    esp_netif_create_default_wifi_sta();
    wifi_init_config_t wic = WIFI_INIT_CONFIG_DEFAULT();
    ESP_ERROR_CHECK(esp_wifi_init(&wic));
    ESP_ERROR_CHECK(esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, net_event, NULL));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, net_event, NULL));
    wifi_config_t wc = {.sta = {.ssid = WIFI_SSID, .password = WIFI_PASS}};
    if (!strlen(WIFI_PASS)) ESP_LOGW(TAG, "WIFI_PASS empty in main/secrets.h");
    ESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));
    ESP_ERROR_CHECK(esp_wifi_set_config(WIFI_IF_STA, &wc));
    ESP_ERROR_CHECK(esp_wifi_start());
}
