#include "view.h"
#include <math.h>
#include "coast.h"
#include "region.h"

// How far the view edge may reach past the coastline data. Requiring the whole view inside the data left no room to pan at
// the fit zoom (landscape at 1x: zero range, so the view snapped back to the middle).
#define OVERSHOOT 0.10f

static float fit_scale(const view_t *v)
{
    return fmaxf(v->h / (COAST_LAT1 - COAST_LAT0), v->w / ((COAST_LON1 - COAST_LON0) * COS_LAT));
}

void view_set_zoom(view_t *v, float zf)
{
    v->zf = fminf(fmaxf(zf, 0), VIEW_ZOOM_MAX);
    v->scale = fit_scale(v) * exp2f(v->zf);
}

void view_set_scale(view_t *v, float scale)
{
    view_set_zoom(v, log2f(scale / fit_scale(v)));
}

void view_clamp(view_t *v)
{
    float hy = fminf(v->h / 2 / v->scale, OVERSHOOT), hx = fminf(v->w / 2 / (v->scale * COS_LAT), OVERSHOOT);
    v->lat = fminf(fmaxf(v->lat, COAST_LAT0 + hy), COAST_LAT1 - hy);
    v->lon = fminf(fmaxf(v->lon, COAST_LON0 + hx), COAST_LON1 - hx);
}

float view_x(const view_t *v, float lon) { return (lon - v->lon) * COS_LAT * v->scale + v->w / 2; }
float view_y(const view_t *v, float lat) { return (v->lat - lat) * v->scale + v->h / 2; }
