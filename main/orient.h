#pragma once
#include "driver/i2c_master.h"
#include "esp_lcd_touch.h"
#include "lvgl.h"

// Registers the (rotation-aware) touch input and starts a task that rotates the display from the QMI8658 accelerometer.
// Call with the LVGL lock held.
void orient_start(lv_display_t *disp, esp_lcd_touch_handle_t tp, i2c_master_bus_handle_t bus);

// Distance in px between two simultaneous touches (0 when fewer than two). Rotation-independent.
int orient_pinch_dist(void);
