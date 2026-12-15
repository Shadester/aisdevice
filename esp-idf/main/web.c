// HTTP server on :80 plus mDNS "aisdevice.local". Every endpoint needs header "X-Token: OTA_TOKEN".
#include "web.h"
#include <string.h>
#include "esp_log.h"
#include "mdns.h"
#include "secrets.h"
#include "web_internal.h"

static const char *TAG = "web";

// ponytail: plain strcmp, shared token over plain HTTP: LAN-only protection. HTTPS + per-device key if it ever leaves the LAN.
bool web_authed(httpd_req_t *r)
{
    char tok[64];
    if (httpd_req_get_hdr_value_str(r, "X-Token", tok, sizeof(tok)) == ESP_OK && !strcmp(tok, OTA_TOKEN)) return true;
    httpd_resp_send_err(r, HTTPD_401_UNAUTHORIZED, "bad token");
    return false;
}

void web_start(void)
{
    httpd_handle_t srv;
    httpd_config_t cfg = HTTPD_DEFAULT_CONFIG();
    cfg.max_uri_handlers = 12;
    cfg.stack_size = 8192;
    ESP_ERROR_CHECK(httpd_start(&srv, &cfg));
    web_maint_register(srv);
    web_debug_register(srv);
    ESP_ERROR_CHECK(mdns_init());
    mdns_hostname_set("aisdevice");
    mdns_service_add(NULL, "_http", "_tcp", 80, NULL, 0);
    ESP_LOGI(TAG, "http up: aisdevice.local");
}
