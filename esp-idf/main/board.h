#pragma once
#include "driver/i2c_master.h"
#include "esp_lcd_touch.h"
#include "lvgl.h"

typedef struct {
    lv_display_t *disp;
    esp_lcd_touch_handle_t touch;
    i2c_master_bus_handle_t i2c;  // shared with the IMU
} board_t;

// Bring up I2C, display, touch controller and the LVGL port. Aborts on failure.
board_t board_init(void);
