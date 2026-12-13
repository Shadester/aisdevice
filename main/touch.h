#pragma once
#include "esp_lcd_touch.h"
#include "lvgl.h"

// Registers the touch controller as the display's pointer input. Call with the LVGL lock held.
void touch_start(lv_display_t *disp, esp_lcd_touch_handle_t tp);

// Distance in px between two simultaneous touches (0 when fewer than two). Rotation-independent.
int touch_pinch_dist(void);
