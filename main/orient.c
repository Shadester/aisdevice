// Touch input + auto-rotation. The display is rotated in hardware (panel swap/mirror) via lv_display_set_rotation. LVGL
// (indev_pointer_proc) maps pointer coordinates from the native 320x480 frame into the rotated frame, so the touch
// driver must report native coordinates and not rotate them itself (doing both gave swapped x/y in landscape).
#include "orient.h"
#include <math.h>
#include "esp_log.h"
#include "esp_lvgl_port.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "map.h"

static const char *TAG = "orient";

static lv_display_t *disp;
static esp_lcd_touch_handle_t touch;
static i2c_master_dev_handle_t imu;

static int pinch_dist;

int orient_pinch_dist(void) { return pinch_dist; }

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

// QMI8658: reg 0 WHO_AM_I (0x05), 0x02 CTRL1, 0x03 CTRL2 accel, 0x08 CTRL7 enable, 0x35.. accel XYZ int16 LE.
static esp_err_t imu_wr(uint8_t reg, uint8_t v)
{
    uint8_t b[2] = {reg, v};
    return i2c_master_transmit(imu, b, 2, 100);
}

static bool imu_init(i2c_master_bus_handle_t bus)
{
    for (uint8_t addr = 0x6B; addr >= 0x6A; addr--) {
        i2c_device_config_t cfg = {.dev_addr_length = I2C_ADDR_BIT_LEN_7, .device_address = addr, .scl_speed_hz = 400000};
        if (i2c_master_bus_add_device(bus, &cfg, &imu) != ESP_OK) continue;
        uint8_t reg = 0, id = 0;
        if (i2c_master_transmit_receive(imu, &reg, 1, &id, 1, 100) == ESP_OK && id == 0x05) {
            ESP_LOGI(TAG, "QMI8658 at 0x%02x", addr);
            return imu_wr(0x02, 0x40) == ESP_OK && imu_wr(0x03, 0x06) == ESP_OK && imu_wr(0x08, 0x01) == ESP_OK;  // +-2g, 125 Hz
        }
        i2c_master_bus_rm_device(imu);
    }
    return false;
}

static bool imu_read(float *ax, float *ay, float *az)
{
    uint8_t reg = 0x35, b[6];
    if (i2c_master_transmit_receive(imu, &reg, 1, b, 6, 100) != ESP_OK) return false;
    *ax = (int16_t)(b[0] | b[1] << 8) / 16384.0f;
    *ay = (int16_t)(b[2] | b[3] << 8) / 16384.0f;
    *az = (int16_t)(b[4] | b[5] << 8) / 16384.0f;
    return true;
}

// Measured: portrait with USB-C at the bottom (ROT_NONE) reads x = -1 g, so sensor +x points toward the USB-C end.
// The sign of y is inferred (right-handed axes, device tilted back) and the 90/270 sides assume LV_DISPLAY_ROTATION_90 is
// "USB-C on the right"; both are unverified, see the "accel" log lines and fix by swapping the two cases below.
static lv_display_rotation_t pick(float x, float y, lv_display_rotation_t cur)
{
    if (fabsf(x) < 0.6f && fabsf(y) < 0.6f) return cur;  // lying flat: keep
    if (fabsf(x) >= fabsf(y)) return x < 0 ? LV_DISPLAY_ROTATION_0 : LV_DISPLAY_ROTATION_180;
    return y < 0 ? LV_DISPLAY_ROTATION_270 : LV_DISPLAY_ROTATION_90;
}

static void orient_task(void *arg)
{
    if (!imu_init(arg)) {
        ESP_LOGW(TAG, "no IMU, rotation disabled");
        vTaskDelete(NULL);
    }
    lv_display_rotation_t cand = LV_DISPLAY_ROTATION_0;
    int stable = 0;
    float fx = 0, fy = 0;
    for (;;) {
        vTaskDelay(pdMS_TO_TICKS(100));
        float x, y, z;
        if (!imu_read(&x, &y, &z)) continue;
        fx += 0.3f * (x - fx);  // low-pass
        fy += 0.3f * (y - fy);
        lv_display_rotation_t cur = lv_display_get_rotation(disp), want = pick(fx, fy, cur);
        if (want == cur) {
            stable = 0;
            continue;
        }
        stable = want == cand ? stable + 1 : 1;
        cand = want;
        if (stable >= 8) {  // ~0.8 s steady before rotating
            lvgl_port_lock(0);
            lv_display_set_rotation(disp, want);
            map_relayout();
            lvgl_port_unlock();
            ESP_LOGI(TAG, "rotation -> %d", (int)want);
            stable = 0;
        }
    }
}

void orient_start(lv_display_t *d, esp_lcd_touch_handle_t tp, i2c_master_bus_handle_t bus)
{
    disp = d;
    touch = tp;
    lv_indev_t *in = lv_indev_create();
    lv_indev_set_type(in, LV_INDEV_TYPE_POINTER);
    lv_indev_set_read_cb(in, touch_read);
    lv_indev_set_display(in, d);
    xTaskCreate(orient_task, "orient", 4096, bus, 3, NULL);
}
