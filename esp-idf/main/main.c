// Entry point: storage, ship table, board, UI, then the network. Startup order matters, see CLAUDE.md.
#include "board.h"
#include "esp_log.h"
#include "esp_lvgl_port.h"
#include "esp_ota_ops.h"
#include "esp_timer.h"
#include "map.h"
#include "net.h"
#include "nvs_flash.h"
#include "orient.h"
#include "touch.h"
#include "ships.h"

static const char *TAG = "main";

static void mark_valid(void *arg)
{
    esp_ota_mark_app_valid_cancel_rollback();
}

void app_main(void)
{
    esp_err_t nvs = nvs_flash_init();  // the one place NVS is initialised: Wi-Fi calibration, filter settings
    if (nvs == ESP_ERR_NVS_NO_FREE_PAGES || nvs == ESP_ERR_NVS_NEW_VERSION_FOUND) {
        ESP_ERROR_CHECK(nvs_flash_erase());
        nvs = nvs_flash_init();
    }
    ESP_ERROR_CHECK(nvs);
    ships_init();  // before the UI exists: it reads the ship table
    board_t b = board_init();

    lvgl_port_lock(0);
    touch_start(b.disp, b.touch);
    orient_start(b.disp, b.i2c);
    map_create();
    lvgl_port_unlock();
    ESP_LOGI(TAG, "up");

    net_start();
    // Rollback guard: a new OTA image must survive 15 s before it is kept.
    static esp_timer_handle_t valid_timer;
    const esp_timer_create_args_t targs = {.callback = mark_valid, .name = "valid"};
    ESP_ERROR_CHECK(esp_timer_create(&targs, &valid_timer));
    ESP_ERROR_CHECK(esp_timer_start_once(valid_timer, 15 * 1000000));
}
