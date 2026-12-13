// Debug/maintenance HTTP server: BMP screenshot and OTA upload. Both need header "X-Token: OTA_TOKEN".
#include "web.h"
#include <stdlib.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "esp_http_server.h"
#include "esp_log.h"
#include "esp_lvgl_port.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lvgl.h"
#include "filter.h"
#include "map.h"
#include "mdns.h"
#include "secrets.h"

static const char *TAG = "web";

// ponytail: plain strcmp, shared token over plain HTTP: LAN-only protection. HTTPS + per-device key if it ever leaves the LAN.
static bool authed(httpd_req_t *r)
{
    char tok[64];
    if (httpd_req_get_hdr_value_str(r, "X-Token", tok, sizeof(tok)) == ESP_OK && !strcmp(tok, OTA_TOKEN)) return true;
    httpd_resp_send_err(r, HTTPD_401_UNAUTHORIZED, "bad token");
    return false;
}

static void put32(uint8_t *p, uint32_t v)
{
    for (int i = 0; i < 4; i++) p[i] = v >> (8 * i);
}

// Renders the active screen into a PSRAM buffer with LVGL's snapshot, then streams it as a top-down 24-bit BMP.
static esp_err_t shot_get(httpd_req_t *r)
{
    if (!authed(r)) return ESP_FAIL;
    lvgl_port_lock(0);
    const int w = lv_display_get_horizontal_resolution(NULL), h = lv_display_get_vertical_resolution(NULL);
    const uint32_t stride = lv_draw_buf_width_to_stride(w, LV_COLOR_FORMAT_RGB565);
    uint8_t *buf = heap_caps_aligned_alloc(64, stride * h, MALLOC_CAP_SPIRAM);
    lv_draw_buf_t db;
    lv_result_t res = LV_RESULT_INVALID;
    if (buf && lv_draw_buf_init(&db, w, h, LV_COLOR_FORMAT_RGB565, stride, buf, stride * h) == LV_RESULT_OK)
        res = lv_snapshot_take_to_draw_buf(lv_screen_active(), LV_COLOR_FORMAT_RGB565, &db);
    lvgl_port_unlock();
    if (res != LV_RESULT_OK) {
        free(buf);
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "snapshot failed");
    }
    const int row = (w * 3 + 3) & ~3, rows_per_chunk = 8;
    uint8_t hdr[54] = {'B', 'M'};
    put32(hdr + 2, 54 + row * h);
    put32(hdr + 10, 54);
    put32(hdr + 14, 40);
    put32(hdr + 18, w);
    put32(hdr + 22, (uint32_t)-h);  // negative height = top-down
    hdr[26] = 1;
    hdr[28] = 24;
    put32(hdr + 34, row * h);
    httpd_resp_set_type(r, "image/bmp");
    httpd_resp_send_chunk(r, (char *)hdr, sizeof(hdr));
    uint8_t *out = malloc(row * rows_per_chunk);
    if (!out) {
        free(buf);
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "out of memory");
    }
    for (int y = 0; y < h; y += rows_per_chunk) {
        int n = h - y < rows_per_chunk ? h - y : rows_per_chunk;
        memset(out, 0, row * n);
        for (int j = 0; j < n; j++) {
            uint8_t *o = out + j * row;
            for (int x = 0; x < w; x++, o += 3) {
                uint16_t p = ((const uint16_t *)(buf + (size_t)(y + j) * stride))[x];  // native RGB565, the port swaps bytes on flush
                uint8_t r5 = p >> 11, g6 = (p >> 5) & 0x3f, b5 = p & 0x1f;
                o[0] = b5 << 3 | b5 >> 2;
                o[1] = g6 << 2 | g6 >> 4;
                o[2] = r5 << 3 | r5 >> 2;
            }
        }
        httpd_resp_send_chunk(r, (char *)out, row * n);
    }
    httpd_resp_send_chunk(r, NULL, 0);
    free(out);
    free(buf);
    return ESP_OK;
}

// Debug: GET /select?mmsi=N shows that ship's card, so a screenshot can verify the layout without touching the screen.
static esp_err_t select_get(httpd_req_t *r)
{
    if (!authed(r)) return ESP_FAIL;
    char q[48], v[16];
    if (httpd_req_get_url_query_str(r, q, sizeof(q)) != ESP_OK || httpd_query_key_value(q, "mmsi", v, sizeof(v)) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "need ?mmsi=");
    lvgl_port_lock(0);
    bool ok = map_select((uint32_t)strtoul(v, NULL, 10));
    lvgl_port_unlock();
    return httpd_resp_sendstr(r, ok ? "ok\n" : "unknown mmsi\n");
}

static esp_err_t view_get(httpd_req_t *r)
{
    if (!authed(r)) return ESP_FAIL;
    char buf[200], q[80], a[16], b[16], c[16];
    lvgl_port_lock(0);
    if (httpd_req_get_url_query_str(r, q, sizeof(q)) == ESP_OK && httpd_query_key_value(q, "lat", a, sizeof(a)) == ESP_OK &&
        httpd_query_key_value(q, "lon", b, sizeof(b)) == ESP_OK && httpd_query_key_value(q, "zf", c, sizeof(c)) == ESP_OK)
        map_set_view(strtof(a, NULL), strtof(b, NULL), strtof(c, NULL));
    map_view_json(buf, sizeof(buf));
    lvgl_port_unlock();
    httpd_resp_set_type(r, "application/json");
    return httpd_resp_sendstr(r, buf);
}

// Debug: GET /page?name=filter|list|map, GET /filter (current mask) and GET /filter?cat=N&on=0|1 (cat=moving for the moving-only switch).
static esp_err_t page_get(httpd_req_t *r)
{
    if (!authed(r)) return ESP_FAIL;
    char q[48], v[24];
    if (httpd_req_get_url_query_str(r, q, sizeof(q)) != ESP_OK || httpd_query_key_value(q, "name", v, sizeof(v)) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "need ?name=");
    lvgl_port_lock(0);
    bool ok = map_page(v);
    lvgl_port_unlock();
    return httpd_resp_sendstr(r, ok ? "ok\n" : "unknown page\n");
}

static esp_err_t filter_get(httpd_req_t *r)
{
    if (!authed(r)) return ESP_FAIL;
    char q[48], c[16], o[8];
    if (httpd_req_get_url_query_str(r, q, sizeof(q)) != ESP_OK) {  // no query: report the current mask
        snprintf(q, sizeof(q), "{\"mask\":%u}\n", filter_mask());
        return httpd_resp_sendstr(r, q);
    }
    if (httpd_query_key_value(q, "cat", c, sizeof(c)) != ESP_OK ||
        httpd_query_key_value(q, "on", o, sizeof(o)) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "need ?cat=N|moving&on=0|1");
    lvgl_port_lock(0);
    if (!strcmp(c, "moving")) filter_moving_only_set(o[0] == '1');
    else if (atoi(c) >= 0 && atoi(c) < FILTER_CATS) filter_cat_set(atoi(c), o[0] == '1');
    lvgl_port_unlock();
    return httpd_resp_sendstr(r, filter_active() ? "filter active\n" : "all shown\n");
}

static esp_err_t ota_post(httpd_req_t *r)
{
    if (!authed(r)) return ESP_FAIL;
    const esp_partition_t *part = esp_ota_get_next_update_partition(NULL);
    if (!part || r->content_len == 0 || r->content_len > part->size)
        return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "bad image size");
    esp_ota_handle_t h;
    if (esp_ota_begin(part, r->content_len, &h) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "ota begin failed");
    char *buf = malloc(4096);
    if (!buf) {
        esp_ota_abort(h);
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "out of memory");
    }
    for (int left = r->content_len; left > 0;) {
        int n = httpd_req_recv(r, buf, left < 4096 ? left : 4096);
        if (n == HTTPD_SOCK_ERR_TIMEOUT) continue;
        if (n <= 0 || esp_ota_write(h, buf, n) != ESP_OK) {
            esp_ota_abort(h);
            free(buf);
            return ESP_FAIL;
        }
        left -= n;
    }
    free(buf);
    // esp_ota_end validates the image header + checksum; a non-app file is rejected here.
    if (esp_ota_end(h) != ESP_OK || esp_ota_set_boot_partition(part) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "image rejected");
    ESP_LOGI(TAG, "ota ok, %u bytes -> %s, rebooting", (unsigned)r->content_len, part->label);
    httpd_resp_sendstr(r, "ok, rebooting\n");
    vTaskDelay(pdMS_TO_TICKS(500));
    esp_restart();
    return ESP_OK;
}

void web_start(void)
{
    httpd_handle_t srv;
    httpd_config_t cfg = HTTPD_DEFAULT_CONFIG();
    cfg.max_uri_handlers = 12;
    cfg.stack_size = 8192;
    ESP_ERROR_CHECK(httpd_start(&srv, &cfg));
    const httpd_uri_t shot = {.uri = "/screenshot", .method = HTTP_GET, .handler = shot_get};
    const httpd_uri_t ota = {.uri = "/ota", .method = HTTP_POST, .handler = ota_post};
    httpd_register_uri_handler(srv, &shot);
    const httpd_uri_t sel = {.uri = "/select", .method = HTTP_GET, .handler = select_get};
    httpd_register_uri_handler(srv, &ota);
    const httpd_uri_t view = {.uri = "/view", .method = HTTP_GET, .handler = view_get};
    httpd_register_uri_handler(srv, &sel);
    const httpd_uri_t page = {.uri = "/page", .method = HTTP_GET, .handler = page_get};
    const httpd_uri_t flt = {.uri = "/filter", .method = HTTP_GET, .handler = filter_get};
    httpd_register_uri_handler(srv, &view);
    httpd_register_uri_handler(srv, &page);
    httpd_register_uri_handler(srv, &flt);
    ESP_ERROR_CHECK(mdns_init());
    mdns_hostname_set("aisdevice");
    mdns_service_add(NULL, "_http", "_tcp", 80, NULL, 0);
    ESP_LOGI(TAG, "http up: aisdevice.local");
}
