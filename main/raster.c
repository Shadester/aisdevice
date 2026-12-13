#include "raster.h"
#include <math.h>
#include <stdlib.h>
#include <string.h>
#include "coast.h"
#include "region.h"

static void plot(uint16_t *px, int w, int h, int x, int y, uint16_t c)
{
    if ((unsigned)x < (unsigned)w && (unsigned)y < (unsigned)h) px[y * w + x] = c;
}

static void line(uint16_t *px, int w, int h, int x0, int y0, int x1, int y1, uint16_t c)
{
    int dx = abs(x1 - x0), dy = -abs(y1 - y0), sx = x0 < x1 ? 1 : -1, sy = y0 < y1 ? 1 : -1, err = dx + dy;
    for (;;) {
        plot(px, w, h, x0, y0, c);
        plot(px, w, h, x0 + 1, y0, c);  // 2 px wide
        if (x0 == x1 && y0 == y1) break;
        int e2 = 2 * err;
        if (e2 >= dy) err += dy, x0 += sx;
        if (e2 <= dx) err += dx, y0 += sy;
    }
}

void raster_coast(uint16_t *px, const view_t *v, int16_t *cross, uint8_t *ccnt, raster_colors_t c)
{
    const int w = v->w, h = v->h;
    for (int i = 0; i < w * h; i++) px[i] = c.water;
    memset(ccnt, 0, h);
    // View extent in degrees (plus a few px of margin). A ring entirely outside it adds no visible pixels, and its scanline
    // crossings would only pair up at the clamped edges, so skipping it leaves the fill unchanged.
    const float hy = (v->h / 2 + 4) / v->scale, hx = (v->w / 2 + 4) / (v->scale * COS_LAT);
    int k = 0;
    for (int r = 0; r < coast_ring_count; r++) {
        int n = coast_ring_len[r];
        const float *bb = coast_ring_bbox[r];  // min lat, min lon, max lat, max lon
        if (bb[2] < v->lat - hy || bb[0] > v->lat + hy || bb[3] < v->lon - hx || bb[1] > v->lon + hx) {
            k += n;
            continue;
        }
        for (int i = 0; i < n; i++) {
            const float *a = coast_pts[k + i], *b = coast_pts[k + (i + 1) % n];
            float x0 = view_x(v, a[1]), y0 = view_y(v, a[0]), x1 = view_x(v, b[1]), y1 = view_y(v, b[0]);
            if ((y0 < 0 && y1 < 0) || (y0 >= h && y1 >= h)) continue;
            if (y0 != y1) {  // record where this edge crosses each scanline it spans
                float xa = x0, ya = y0, xb = x1, yb = y1;
                if (ya > yb) xa = x1, ya = y1, xb = x0, yb = y0;
                int ys = fmaxf(0, ceilf(ya - 0.5f)), ye = fminf(h - 1, ceilf(yb - 0.5f) - 1);
                float slope = (xb - xa) / (yb - ya);
                for (int y = ys; y <= ye; y++) {
                    if (ccnt[y] >= RASTER_MAX_CROSS) continue;  // ponytail: extra crossings dropped, raise the limit if the fill glitches
                    float x = xa + (y + 0.5f - ya) * slope;
                    cross[y * RASTER_MAX_CROSS + ccnt[y]++] = x < -1 ? -1 : x > w ? w : (int16_t)x;
                }
            }
            if (!((x0 < 0 && x1 < 0) || (x0 >= w && x1 >= w))) line(px, w, h, (int)x0, (int)y0, (int)x1, (int)y1, c.shore);
        }
        k += n;
    }
    for (int y = 0; y < h; y++) {
        int16_t *cr = &cross[y * RASTER_MAX_CROSS];
        for (int i = 1; i < ccnt[y]; i++)  // insertion sort, a handful of entries
            for (int j = i; j > 0 && cr[j - 1] > cr[j]; j--) {
                int16_t t = cr[j];
                cr[j] = cr[j - 1];
                cr[j - 1] = t;
            }
        for (int j = 0; j + 1 < ccnt[y]; j += 2)
            for (int x = cr[j] < 0 ? 0 : cr[j]; x < cr[j + 1] && x < w; x++) {
                uint16_t *p = &px[y * w + x];
                if (*p == c.water) *p = c.land;  // keep already drawn outline pixels
            }
    }
}
