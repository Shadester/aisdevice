// Auto-rotation from the QMI8658 accelerometer. The display is rotated in hardware (panel swap/mirror) via
// lv_display_set_rotation; see touch.c for how touch coordinates follow.
#include "orient.h"
#include <math.h>
#include <stdbool.h>
#include "esp_log.h"
#include "esp_lvgl_port.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "map.h"

static const char *TAG = "orient";

static lv_display_t *disp;
static i2c_master_dev_handle_t imu;
static volatile bool forced;  // debug: GET /rotate holds a rotation and the accelerometer is ignored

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

// Measured: portrait with USB-C at the bottom (ROTATION_0) reads x = -1 g, so sensor +x points toward the USB-C end.
// LV_DISPLAY_ROTATION_90 is USB-C on the left. All four holds were confirmed upright on the device.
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
        if (forced || !imu_read(&x, &y, &z)) continue;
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

void orient_start(lv_display_t *d, i2c_master_bus_handle_t bus)
{
    disp = d;
    xTaskCreate(orient_task, "orient", 4096, bus, 3, NULL);
}

void orient_force(int rot)
{
    forced = rot >= 0;
    if (!forced) return;
    lvgl_port_lock(0);
    lv_display_set_rotation(disp, (lv_display_rotation_t)rot);
    map_relayout();
    lvgl_port_unlock();
}
