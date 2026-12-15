#pragma once

// The map view: screen size, centre and zoom, plus the lat/lon to pixel projection. Pure maths, no LVGL (host-tested).
// Zoom is in octaves above the "fit" scale, the smallest scale at which the view still lies inside the coastline data.
#define VIEW_ZOOM_MAX 3  // 1x, 2x, 4x, 8x

typedef struct {
    int w, h;         // screen size, px
    float lat, lon;   // view centre, degrees
    float zf;         // zoom, octaves above the fit scale (fractional while pinching)
    float scale;      // px per degree of latitude, derived from zf and the screen size
} view_t;

void view_set_zoom(view_t *v, float zf);     // clamps to 0..VIEW_ZOOM_MAX and recomputes the scale (call after resizing too)
void view_set_scale(view_t *v, float scale); // set zoom from an absolute scale (px per degree latitude)
void view_clamp(view_t *v);                  // keep the centre inside the coastline data (the view edge may overshoot a little)
float view_x(const view_t *v, float lon);    // screen x of a longitude
float view_y(const view_t *v, float lat);    // screen y of a latitude
