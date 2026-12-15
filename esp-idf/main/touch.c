// FT6336 touch as an LVGL pointer input, plus the second touch point for pinch zoom. LVGL (indev_pointer_proc) maps pointer
// coordinates from the native 320x480 frame into the rotated frame, so this driver must report native coordinates and not
// rotate them itself (doing both gave swapped x/y in landscape).
#include "touch.h"
#include <math.h>

static esp_lcd_touch_handle_t touch;
static int pinch_dist;

int touch_pinch_dist(void) { return pinch_dist; }

static void touch_read(lv_indev_t *indev, lv_indev_data_t *data)
{
    static lv_point_t last;
    esp_lcd_touch_point_data_t pt[2];
    uint8_t n = 0;
    esp_lcd_touch_read_data(touch);
    bool down = esp_lcd_touch_get_data(touch, pt, &n, 2) == ESP_OK && n > 0;
    pinch_dist = down && n >= 2 ? (int)hypotf((float)pt[1].x - pt[0].x, (float)pt[1].y - pt[0].y) : 0;
    if (down) {
        last = (lv_point_t){pt[0].x, pt[0].y};  // native panel frame: LVGL rotates pointer coordinates itself for rotated displays
        data->state = LV_INDEV_STATE_PRESSED;
    } else {
        data->state = LV_INDEV_STATE_RELEASED;
    }
    data->point = last;
}

void touch_start(lv_display_t *disp, esp_lcd_touch_handle_t tp)
{
    touch = tp;
    lv_indev_t *in = lv_indev_create();
    lv_indev_set_type(in, LV_INDEV_TYPE_POINTER);
    lv_indev_set_read_cb(in, touch_read);
    lv_indev_set_display(in, disp);
}
