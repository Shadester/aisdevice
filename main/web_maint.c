// Maintenance endpoints: BMP screenshot and OTA upload.
#include <stdlib.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_lvgl_port.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lvgl.h"
#include "web_internal.h"

static const char *TAG = "web";

static void put32(uint8_t *p, uint32_t v)
{
    for (int i = 0; i < 4; i++) p[i] = v >> (8 * i);
}

// Renders the active screen into a PSRAM buffer with LVGL's snapshot, then streams it as a top-down 24-bit BMP.
static esp_err_t shot_get(httpd_req_t *r)
{
    if (!web_authed(r)) return ESP_FAIL;
    lvgl_port_lock(0);
    const int w = lv_display_get_horizontal_resolution(NULL), h = lv_display_get_vertical_resolution(NULL);
    const uint32_t stride = lv_draw_buf_width_to_stride(w, LV_COLOR_FORMAT_RGB565);
    uint8_t *buf = heap_caps_aligned_alloc(64, stride * h, MALLOC_CAP_SPIRAM);
    lv_draw_buf_t db;
    lv_result_t res = LV_RESULT_INVALID;
    if (buf && lv_draw_buf_init(&db, w, h, LV_COLOR_FORMAT_RGB565, stride, buf, stride * h) == LV_RESULT_OK)
        res = lv_snapshot_take_to_draw_buf(lv_screen_active(), LV_COLOR_FORMAT_RGB565, &db);
    lvgl_port_unlock();
    if (res != LV_RESULT_OK) {
        free(buf);
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "snapshot failed");
    }
    const int row = (w * 3 + 3) & ~3, rows_per_chunk = 8;
    uint8_t hdr[54] = {'B', 'M'};
    put32(hdr + 2, 54 + row * h);
    put32(hdr + 10, 54);
    put32(hdr + 14, 40);
    put32(hdr + 18, w);
    put32(hdr + 22, (uint32_t)-h);  // negative height = top-down
    hdr[26] = 1;
    hdr[28] = 24;
    put32(hdr + 34, row * h);
    httpd_resp_set_type(r, "image/bmp");
    httpd_resp_send_chunk(r, (char *)hdr, sizeof(hdr));
    uint8_t *out = malloc(row * rows_per_chunk);
    if (!out) {
        free(buf);
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "out of memory");
    }
    for (int y = 0; y < h; y += rows_per_chunk) {
        int n = h - y < rows_per_chunk ? h - y : rows_per_chunk;
        memset(out, 0, row * n);
        for (int j = 0; j < n; j++) {
            uint8_t *o = out + j * row;
            for (int x = 0; x < w; x++, o += 3) {
                uint16_t p = ((const uint16_t *)(buf + (size_t)(y + j) * stride))[x];  // native RGB565, the port swaps bytes on flush
                uint8_t r5 = p >> 11, g6 = (p >> 5) & 0x3f, b5 = p & 0x1f;
                o[0] = b5 << 3 | b5 >> 2;
                o[1] = g6 << 2 | g6 >> 4;
                o[2] = r5 << 3 | r5 >> 2;
            }
        }
        httpd_resp_send_chunk(r, (char *)out, row * n);
    }
    httpd_resp_send_chunk(r, NULL, 0);
    free(out);
    free(buf);
    return ESP_OK;
}

static esp_err_t ota_post(httpd_req_t *r)
{
    if (!web_authed(r)) return ESP_FAIL;
    const esp_partition_t *part = esp_ota_get_next_update_partition(NULL);
    if (!part || r->content_len == 0 || r->content_len > part->size)
        return httpd_resp_send_err(r, HTTPD_400_BAD_REQUEST, "bad image size");
    esp_ota_handle_t h;
    if (esp_ota_begin(part, r->content_len, &h) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "ota begin failed");
    char *buf = malloc(4096);
    if (!buf) {
        esp_ota_abort(h);
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "out of memory");
    }
    for (int left = r->content_len; left > 0;) {
        int n = httpd_req_recv(r, buf, left < 4096 ? left : 4096);
        if (n == HTTPD_SOCK_ERR_TIMEOUT) continue;
        if (n <= 0 || esp_ota_write(h, buf, n) != ESP_OK) {
            esp_ota_abort(h);
            free(buf);
            return ESP_FAIL;
        }
        left -= n;
    }
    free(buf);
    // esp_ota_end validates the image header + checksum; a non-app file is rejected here.
    if (esp_ota_end(h) != ESP_OK || esp_ota_set_boot_partition(part) != ESP_OK)
        return httpd_resp_send_err(r, HTTPD_500_INTERNAL_SERVER_ERROR, "image rejected");
    ESP_LOGI(TAG, "ota ok, %u bytes -> %s, rebooting", (unsigned)r->content_len, part->label);
    httpd_resp_sendstr(r, "ok, rebooting\n");
    vTaskDelay(pdMS_TO_TICKS(500));
    esp_restart();
    return ESP_OK;
}

void web_maint_register(httpd_handle_t srv)
{
    const httpd_uri_t shot = {.uri = "/screenshot", .method = HTTP_GET, .handler = shot_get};
    const httpd_uri_t ota = {.uri = "/ota", .method = HTTP_POST, .handler = ota_post};
    httpd_register_uri_handler(srv, &shot);
    httpd_register_uri_handler(srv, &ota);
}
