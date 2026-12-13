// Wi-Fi station with backoff reconnect; starts the web server and the AIS feed once there is an IP.
#include "net.h"
#include <stdbool.h>
#include <string.h>
#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_timer.h"
#include "esp_wifi.h"
#include "feed.h"
#include "secrets.h"
#include "web.h"

static const char *TAG = "net";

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
        static bool started;
        if (!started) {  // web server and feed survive reconnects
            started = true;
            web_start();
        }
        feed_start();
    }
}

void net_start(void)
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
