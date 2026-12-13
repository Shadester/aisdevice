// Waveshare ESP32-S3-Touch-LCD-3.5-C bring-up: ST7796 + FT6336 + LVGL 9.6.
// Pins from CLAUDE.md (verified against the vendor Arduino demo, not the schematic).
#include "driver/gpio.h"
#include "driver/i2c_master.h"
#include "driver/spi_master.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_panel_ops.h"
#include "esp_lcd_st7796.h"
#include "esp_lcd_touch_ft5x06.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_timer.h"
#include "nvs_flash.h"
#include "esp_lvgl_port.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lvgl.h"
#include "net.h"
#include "ships.h"
#include "map.h"
#include "orient.h"

static const char *TAG = "ais";

#define LCD_HOST   SPI2_HOST
#define PIN_SCLK   5
#define PIN_MOSI   1
#define PIN_MISO   2
#define PIN_DC     3
#define PIN_BL     6
#define PIN_SDA    8
#define PIN_SCL    7
#define LCD_W      320
#define LCD_H      480
#define TCA_ADDR   0x20
#define TCA_LCD_RST_BIT 1  // expander pin 1 (LCD Wizard claims 0; Waveshare demo uses 1)

static i2c_master_bus_handle_t i2c_bus;


// TCA9554: reg 1 = output, reg 3 = direction (0 = output).
static void lcd_reset_via_expander(void)
{
    i2c_master_dev_handle_t tca;
    i2c_device_config_t cfg = {.dev_addr_length = I2C_ADDR_BIT_LEN_7, .device_address = TCA_ADDR, .scl_speed_hz = 400000};
    ESP_ERROR_CHECK(i2c_master_bus_add_device(i2c_bus, &cfg, &tca));
    uint8_t dir[2] = {0x03, (uint8_t)~(1 << TCA_LCD_RST_BIT)};
    // First I2C transaction after bus init can fail (community report): retry.
    for (int i = 0; i < 5 && i2c_master_transmit(tca, dir, 2, 100) != ESP_OK; i++) vTaskDelay(pdMS_TO_TICKS(10));
    const uint8_t levels[3] = {1, 0, 1};
    for (int i = 0; i < 3; i++) {
        uint8_t out[2] = {0x01, (uint8_t)(levels[i] << TCA_LCD_RST_BIT)};
        ESP_ERROR_CHECK(i2c_master_transmit(tca, out, 2, 100));
        vTaskDelay(pdMS_TO_TICKS(20));
    }
    i2c_master_bus_rm_device(tca);
}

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
    i2c_master_bus_config_t bus_cfg = {
        .i2c_port = I2C_NUM_0, .sda_io_num = PIN_SDA, .scl_io_num = PIN_SCL,
        .clk_source = I2C_CLK_SRC_DEFAULT, .glitch_ignore_cnt = 7, .flags.enable_internal_pullup = true,
    };
    ESP_ERROR_CHECK(i2c_new_master_bus(&bus_cfg, &i2c_bus));
    lcd_reset_via_expander();

    spi_bus_config_t spi = {
        .sclk_io_num = PIN_SCLK, .mosi_io_num = PIN_MOSI, .miso_io_num = PIN_MISO,
        .quadwp_io_num = -1, .quadhd_io_num = -1, .max_transfer_sz = LCD_W * 40 * 2,
    };
    ESP_ERROR_CHECK(spi_bus_initialize(LCD_HOST, &spi, SPI_DMA_CH_AUTO));

    esp_lcd_panel_io_handle_t io;
    esp_lcd_panel_io_spi_config_t io_cfg = {
        .dc_gpio_num = PIN_DC, .cs_gpio_num = -1, .pclk_hz = 40 * 1000 * 1000,
        .lcd_cmd_bits = 8, .lcd_param_bits = 8, .spi_mode = 0, .trans_queue_depth = 10,
    };
    ESP_ERROR_CHECK(esp_lcd_new_panel_io_spi((esp_lcd_spi_bus_handle_t)LCD_HOST, &io_cfg, &io));

    esp_lcd_panel_handle_t panel;
    esp_lcd_panel_dev_config_t panel_cfg = {
        .reset_gpio_num = -1, .rgb_ele_order = LCD_RGB_ELEMENT_ORDER_BGR, .bits_per_pixel = 16,
    };
    ESP_ERROR_CHECK(esp_lcd_new_panel_st7796(io, &panel_cfg, &panel));
    ESP_ERROR_CHECK(esp_lcd_panel_init(panel));
    esp_lcd_panel_invert_color(panel, true);  // IPS panel; flip if colours look inverted
    esp_lcd_panel_disp_on_off(panel, true);

    gpio_set_direction(PIN_BL, GPIO_MODE_OUTPUT);
    gpio_set_level(PIN_BL, 1);  // ponytail: on/off only, LEDC PWM if dimming is wanted

    esp_lcd_panel_io_handle_t tp_io;
    esp_lcd_panel_io_i2c_config_t tp_io_cfg = ESP_LCD_TOUCH_IO_I2C_FT5x06_CONFIG();
    ESP_ERROR_CHECK(esp_lcd_new_panel_io_i2c(i2c_bus, &tp_io_cfg, &tp_io));
    esp_lcd_touch_handle_t tp;
    esp_lcd_touch_config_t tp_cfg = {
        .x_max = LCD_W, .y_max = LCD_H, .rst_gpio_num = -1, .int_gpio_num = -1,
    };  // no INT/RST GPIO: polled by esp_lvgl_port's timer
    ESP_ERROR_CHECK(esp_lcd_touch_new_i2c_ft5x06(tp_io, &tp_cfg, &tp));

    lvgl_port_cfg_t lvgl_cfg = ESP_LVGL_PORT_INIT_CONFIG();
    ESP_ERROR_CHECK(lvgl_port_init(&lvgl_cfg));
    lvgl_port_display_cfg_t disp_cfg = {
        .io_handle = io, .panel_handle = panel, .buffer_size = LCD_W * 40, .double_buffer = true,
        .hres = LCD_W, .vres = LCD_H, .rotation = {.mirror_x = true}, .flags = {.buff_dma = true, .swap_bytes = true},  // LVGL 9 has no LV_COLOR_16_SWAP: the port swaps bytes on flush
    };
    lv_display_t *disp = lvgl_port_add_disp(&disp_cfg);

    lvgl_port_lock(0);
    orient_start(disp, tp, i2c_bus);  // own touch driver: rotation-aware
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
