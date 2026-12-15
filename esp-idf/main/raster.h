#pragma once
#include <stdint.h>
#include "view.h"

// Software rasterizer for the base map: even-odd scanline fill of the land polygons plus a 2 px shoreline. Pure C on a
// plain RGB565 buffer (host-tested). It only runs when the view changes; ships are drawn on top by the UI.

#define RASTER_MAX_CROSS 255  // polygon edge crossings kept per scanline; the per-row counter is a uint8_t

typedef struct {
    uint16_t water, land, shore;  // pixel values as stored in the buffer
} raster_colors_t;

// px: v->w * v->h pixels. cross: v->h * RASTER_MAX_CROSS int16_t scratch. ccnt: v->h bytes scratch.
void raster_coast(uint16_t *px, const view_t *v, int16_t *cross, uint8_t *ccnt, raster_colors_t c);
