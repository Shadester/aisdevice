// Debug endpoints (kept always on, same token as OTA): drive the UI so screenshots can show any page or ship without touching
// the screen. GET /select?mmsi=N (0 clears), /view (and ?lat=&lon=&zf= to set), /page?name=filter|list|map,
// /filter (mask) and /filter?cat=N|moving&on=0|1 (persisted, so restore afterwards).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "esp_lvgl_port.h"
#include "filter.h"
#include "map.h"
#include "orient.h"
#include "web_internal.h"

// Debug: GET /select?mmsi=N shows that ship's card, so a screenshot can verify the layout without touching the screen.
static esp_err_t select_get(httpd_req_t *r)
{
    if (!web_authed(r)) return ESP_FAIL;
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
    if (!web_authed(r)) return ESP_FAIL;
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

// Debug: GET /rotate?rot=0|1|2|3|auto holds a rotation (screenshots in both orientations without turning the board).
static esp_err_t rotate_get(httpd_req_t *r)
{
    if (!web_authed(r)) return ESP_FAIL;
    char q[40], v[8];
    if (httpd_req_get_url_query_str(r, q, sizeof(q)) != ESP_OK || httpd_query_key_value(q, "rot", v, sizeof(v)) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "need ?rot=0|1|2|3|auto");
    if (!strcmp(v, "auto")) orient_force(-1);
    else if (v[0] >= '0' && v[0] <= '3' && !v[1]) orient_force(v[0] - '0');
    else return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "need ?rot=0|1|2|3|auto");
    return httpd_resp_sendstr(r, "ok\n");
}

// Debug: GET /page?name=filter|list|map, GET /filter (current mask) and GET /filter?cat=N&on=0|1 (cat=moving for the moving-only switch).
static esp_err_t page_get(httpd_req_t *r)
{
    if (!web_authed(r)) return ESP_FAIL;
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
    if (!web_authed(r)) return ESP_FAIL;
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

void web_debug_register(httpd_handle_t srv)
{
    const httpd_uri_t uris[] = {
        {.uri = "/select", .method = HTTP_GET, .handler = select_get},
        {.uri = "/view", .method = HTTP_GET, .handler = view_get},
        {.uri = "/page", .method = HTTP_GET, .handler = page_get},
        {.uri = "/filter", .method = HTTP_GET, .handler = filter_get},
        {.uri = "/rotate", .method = HTTP_GET, .handler = rotate_get},
    };
    for (size_t i = 0; i < sizeof(uris) / sizeof(uris[0]); i++) httpd_register_uri_handler(srv, &uris[i]);
}
