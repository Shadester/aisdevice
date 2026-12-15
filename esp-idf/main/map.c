// Map screen: OSM land polygons scanline-filled into a cached canvas, ships drawn on top, drag to pan, +/- to zoom,
// tap a ship for details, list button for the ship list.
#include "map.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ships.h"
#include "ui.h"
#include "lvgl.h"
#include "mem.h"
#include "filter.h"
#include "touch.h"
#include "raster.h"
#include "region.h"
#include "shipinfo.h"
#include "view.h"
#include "esp_heap_caps.h"

#define MAX_SHIPS AIS_MAX_SHIPS
#define TAP_RADIUS 28
#define MAX_DIM 480

static lv_obj_t *scr, *canvas, *ov, *info, *info_lbl, *qr, *status, *btn_plus, *btn_minus, *btn_list, *btn_filter, *filter_icon;
static lv_color_t *cbuf;  // PSRAM, w*h pixels: the rendered base map
static int16_t *cross;    // PSRAM, rasterizer scratch
static uint8_t *ccnt;
static ship_t *snap;      // PSRAM, only touched from the LVGL task
static int snap_n;
static view_t V;          // current map view
static int pan_dx, pan_dy;
static bool dragging, pinching;
static int pinch0;
static float zf0;
static uint32_t pinch_render_ms;
static uint32_t selected;

static void render(void)
{
    raster_colors_t c = {lv_color_to_u16(lv_color_hex(0xDCEBF7)), lv_color_to_u16(lv_color_hex(0xE2EED6)), lv_color_to_u16(lv_color_hex(0x7E9C8A))};  // water, land, shore
    raster_coast((uint16_t *)cbuf, &V, cross, ccnt, c);
    lv_obj_invalidate(canvas);
}

static void show_info(const ship_t *s)
{
    // LVGL's built-in printf has no float support (LV_SPRINTF_USE_FLOAT off), so format with newlib.
    char buf[320];
    int n = snprintf(buf, sizeof(buf), "%s\n", s->name[0] ? s->name : "(no name yet)");
    const char *tn = ship_type_name(s->type);
    if (tn[0] || s->flag[0]) n += snprintf(buf + n, sizeof(buf) - n, "%s%s%s\n", tn, tn[0] && s->flag[0] ? "  " : "", s->flag);
    if (s->length) n += snprintf(buf + n, sizeof(buf) - n, "%u x %u m\n", s->length, s->beam);
    if (s->draught > 0) n += snprintf(buf + n, sizeof(buf) - n, "Draft %.1f m\n", s->draught);
    char dest[24];
    ship_dest_pretty(s->dest, dest, sizeof(dest));
    if (dest[0]) n += snprintf(buf + n, sizeof(buf) - n, "%s\n", dest);
    if (s->eta[0]) n += snprintf(buf + n, sizeof(buf) - n, "ETA %s\n", s->eta);
    if (s->nav != 255 && ship_nav_name(s->nav)[0]) n += snprintf(buf + n, sizeof(buf) - n, "%s\n", ship_nav_name(s->nav));
    n += snprintf(buf + n, sizeof(buf) - n, "%.1f kn  %.0f deg", s->sog, s->cog);
    if (s->sog >= 0.5f && s->heading) n += snprintf(buf + n, sizeof(buf) - n, "  hdg %u", s->heading);  // heading only when moving
    lv_label_set_text(info_lbl, buf);
    // QR to the ship's VesselFinder details page (photo, particulars). That page is keyed by IMO; ships without one
    // (most small craft) fall back to the map opened on the MMSI.
    if (s->imo) snprintf(buf, sizeof(buf), "https://www.vesselfinder.com/vessels/details/%u", (unsigned)s->imo);
    else snprintf(buf, sizeof(buf), "https://www.vesselfinder.com/?mmsi=%u", (unsigned)s->mmsi);
    lv_qrcode_update(qr, buf, strlen(buf));
    lv_obj_set_hidden(info, false);
}

// Take the ship snapshot once and redraw. The draw callback runs once per partial-render strip (about a dozen per frame), so
// it must not take its own snapshot: that cost a mutex lock and a 40 KB copy per strip, and the strips could disagree.
static void refresh_ships(void)
{
    snap_n = filter_apply(snap, ships_snapshot(snap, MAX_SHIPS));
    lv_obj_invalidate(ov);
}

static void ov_draw(lv_event_t *e)
{
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_draw_rect_dsc_t rect;
    lv_draw_rect_dsc_init(&rect);
    lv_draw_triangle_dsc_t tri;
    lv_draw_triangle_dsc_init(&tri);
    for (int i = 0; i < snap_n; i++) {
        const ship_t *s = &snap[i];
        int x = (int)view_x(&V, s->lon) + pan_dx, y = (int)view_y(&V, s->lat) + pan_dy;
        if (x < -20 || x > V.w + 20 || y < -20 || y > V.h + 20) continue;
        lv_color_t col = lv_color_hex(ship_cat_color[ship_cat(s->type)]);
        bool sel = s->mmsi == selected;
        lv_color_t halo = sel ? lv_color_hex(0x000000) : lv_color_hex(0xFFFFFF);  // outline: readable on pale water and land; the selected ship's is black and larger
        if (s->sog < 0.5f) {  // not moving: square
            int r = sel ? 5 : 3;
            rect.bg_color = halo;
            lv_area_t ha = {x - r - 1, y - r - 1, x + r + 1, y + r + 1};
            lv_draw_rect(layer, &rect, &ha);
            rect.bg_color = col;
            lv_area_t a = {x - r, y - r, x + r, y + r};
            lv_draw_rect(layer, &rect, &a);
        } else {  // moving: triangle pointing along course over ground
            float th = s->cog * (float)M_PI / 180.0f, sn = sinf(th), cs = cosf(th);
            const float loc[3][2] = {{0, -9}, {5, 6}, {-5, 6}};
            float k = sel ? 1.5f : 1.0f;
            for (int pass = 0; pass < 2; pass++) {  // pass 0: the larger outline, pass 1: the coloured marker
                float sc = pass == 0 ? k * 1.35f : k;
                tri.color = pass == 0 ? halo : col;
                for (int j = 0; j < 3; j++) {
                    float lx = loc[j][0] * sc, ly = (loc[j][1] - 1.0f) * sc + 1.0f;
                    tri.p[j].x = (lv_value_precise_t)(x + lx * cs - ly * sn);
                    tri.p[j].y = (lv_value_precise_t)(y + lx * sn + ly * cs);
                }
                lv_draw_triangle(layer, &tri);
            }
        }
    }
}

static void ov_event(lv_event_t *e)
{
    lv_event_code_t code = lv_event_get_code(e);
    lv_indev_t *in = lv_indev_active();
    if (code == LV_EVENT_PRESSED) {
        pan_dx = pan_dy = 0;
        dragging = pinching = false;
    } else if (code == LV_EVENT_PRESSING) {
        int d = touch_pinch_dist();
        if (d > 0) {  // two fingers: zoom about the view centre by the change in finger distance
            if (!pinching) {
                pinching = true;
                pinch0 = d < 20 ? 20 : d;
                zf0 = V.zf;
                pan_dx = pan_dy = 0;
                dragging = false;
                lv_obj_set_pos(canvas, 0, 0);
            }
            float nz = fminf(fmaxf(zf0 + log2f((float)d / pinch0), 0), VIEW_ZOOM_MAX);
            if (fabsf(nz - V.zf) > 0.03f && lv_tick_elaps(pinch_render_ms) > 100) {  // ponytail: re-render at <=10 Hz
                V.zf = nz;
                view_set_zoom(&V, V.zf);
                view_clamp(&V);
                render();
                pinch_render_ms = lv_tick_get();
                lv_obj_invalidate(ov);
            }
            return;
        }
        if (pinching) return;  // one finger left after a pinch: ignore until release
        lv_point_t v;
        lv_indev_get_vect(in, &v);
        pan_dx += v.x;
        pan_dy += v.y;
        if (abs(pan_dx) + abs(pan_dy) >= UI_DRAG_PX) dragging = true;
        if (dragging) {
            lv_obj_set_pos(canvas, pan_dx, pan_dy);  // cheap: slide the cached map, re-render on release
            lv_obj_invalidate(ov);
        }
    } else if (code == LV_EVENT_RELEASED) {
        if (pinching) {
            pinching = false;
            view_set_zoom(&V, V.zf);
            view_clamp(&V);
            render();  // final render at the exact zoom
            lv_obj_invalidate(ov);
        } else if (dragging) {
            V.lat += pan_dy / V.scale;
            V.lon -= pan_dx / (V.scale * COS_LAT);
            pan_dx = pan_dy = 0;
            view_clamp(&V);
            lv_obj_set_pos(canvas, 0, 0);
            render();
            lv_obj_invalidate(ov);
        } else {
            lv_point_t t;
            lv_indev_get_point(in, &t);
            int best = -1, best_d = TAP_RADIUS * TAP_RADIUS;
            for (int i = 0; i < snap_n; i++) {
                int dx = (int)view_x(&V, snap[i].lon) - t.x, dy = (int)view_y(&V, snap[i].lat) - t.y;
                if (dx * dx + dy * dy < best_d) best_d = dx * dx + dy * dy, best = i;
            }
            if (best < 0) {
                map_deselect();
            } else {
                selected = snap[best].mmsi;
                show_info(&snap[best]);
            }
            lv_obj_invalidate(ov);
        }
        dragging = false;
    }
}

static void zoom_cb(lv_event_t *e)
{
    int d = lv_event_get_user_data(e) ? 1 : -1;
    float k = roundf(V.zf) + d;
    if (k < 0 || k > VIEW_ZOOM_MAX) return;
    V.zf = k;
    view_set_zoom(&V, V.zf);
    view_clamp(&V);
    render();
    lv_obj_invalidate(ov);
}

static void status_cb(lv_timer_t *t)
{
    char buf[40];
    refresh_ships();
    if (filter_active()) snprintf(buf, sizeof(buf), "%d of %d ships  %.1fx", snap_n, ships_count(), exp2f(V.zf));
    else snprintf(buf, sizeof(buf), "%d ships  %.1fx", ships_count(), exp2f(V.zf));
    lv_label_set_text(status, buf);
}

void map_show(void)
{
    lv_screen_load(scr);
    refresh_ships();
}

void map_focus(const ship_t *s)
{
    selected = s->mmsi;
    V.lat = s->lat;
    V.lon = s->lon;
    if (V.zf < 1) V.zf = 1;
    view_set_zoom(&V, V.zf);
    view_clamp(&V);
    show_info(s);
    render();
}

void map_deselect(void)
{
    selected = 0;
    lv_obj_set_hidden(info, true);
}

int map_height(void) { return V.h; }

static void list_cb(lv_event_t *e) { ui_list_open(); }
static void filter_cb(lv_event_t *e) { ui_filter_open(); }

static lv_obj_t *button(const char *symbol, lv_event_cb_t cb, void *ud)
{
    lv_obj_t *b = lv_button_create(scr);
    lv_obj_set_size(b, 44, 44);
    lv_obj_set_style_bg_opa(b, LV_OPA_80, 0);
    lv_obj_add_event_cb(b, cb, LV_EVENT_CLICKED, ud);
    lv_obj_center(lv_label_create(b));
    lv_label_set_text(lv_obj_get_child(b, 0), symbol);
    return b;
}

// Debug hook (web.c GET /select): select a ship by MMSI and show its card. LVGL lock held.
bool map_select(uint32_t mmsi)
{
    if (!mmsi) {  // 0 = clear the selection and hide the card
        map_deselect();
        lv_obj_invalidate(ov);
        return true;
    }
    snap_n = filter_apply(snap, ships_snapshot(snap, MAX_SHIPS));
    for (int i = 0; i < snap_n; i++) {
        if (snap[i].mmsi != mmsi) continue;
        selected = mmsi;
        show_info(&snap[i]);
        lv_obj_invalidate(ov);
        return true;
    }
    return false;
}

// Debug hook (web.c GET /page?name=filter|list|map): open a page so a screenshot can show it. LVGL lock held.
bool map_page(const char *name)
{
    if (!strcmp(name, "filter")) {
        ui_filter_open();
    } else if (!strcmp(name, "list")) {
        ui_list_open();
    } else if (!strcmp(name, "map")) {
        ui_list_close();
        ui_filter_close();
    } else {
        return false;
    }
    return true;
}

// Debug hook (web.c GET /view): the current view, to read back a hand-adjusted view and hardcode it as the default.
void map_view_json(char *buf, size_t n)
{
    float hy = V.h / 2 / V.scale, hx = V.w / 2 / (V.scale * COS_LAT);
    snprintf(buf, n, "{\"rot\":%d,\"w\":%d,\"h\":%d,\"lat\":%.4f,\"lon\":%.4f,\"zf\":%.3f,\"bbox\":[%.4f,%.4f,%.4f,%.4f]}\n",
             (int)lv_display_get_rotation(NULL), V.w, V.h, V.lat, V.lon, V.zf, V.lat - hy, V.lon - hx, V.lat + hy, V.lon + hx);
}

// Debug hook (web.c GET /view?lat=&lon=&V.zf=): set the view, e.g. to screenshot a region without touching the screen.
void map_set_view(float lat, float lon, float zoom)
{
    V.lat = lat;
    V.lon = lon;
    V.zf = fminf(fmaxf(zoom, 0), VIEW_ZOOM_MAX);
    view_set_zoom(&V, V.zf);
    view_clamp(&V);
    render();
    lv_obj_invalidate(ov);
}

void map_relayout(void)
{
    ui_list_close();  // its layout is fixed to the old size
    ui_filter_close();
    V.w = lv_display_get_horizontal_resolution(NULL);
    V.h = lv_display_get_vertical_resolution(NULL);
    lv_canvas_set_buffer(canvas, cbuf, V.w, V.h, LV_COLOR_FORMAT_RGB565);
    lv_obj_set_pos(canvas, 0, 0);
    lv_obj_set_size(ov, V.w, V.h);
    lv_obj_set_pos(btn_plus, V.w - 52, 8);
    lv_obj_set_pos(btn_minus, V.w - 52, 58);
    lv_obj_set_pos(btn_list, V.w - 52, 108);
    lv_obj_set_pos(btn_filter, V.w - 52, V.h - 52);
    // Hand-picked default views (tools/view.sh), stored as an absolute scale so they survive a bigger coastline.
    bool portrait = V.h > V.w;
    V.lat = portrait ? PORTRAIT_LAT : LANDSCAPE_LAT;
    V.lon = portrait ? PORTRAIT_LON : LANDSCAPE_LON;
    view_set_scale(&V, portrait ? PORTRAIT_SCALE : LANDSCAPE_SCALE);
    view_clamp(&V);
    render();
}

void map_create(void)
{
    filter_load();
    cbuf = mem_psram(MAX_DIM * 320 * sizeof(lv_color_t), "map canvas");
    cross = mem_psram(MAX_DIM * RASTER_MAX_CROSS * sizeof(int16_t), "raster scratch");
    ccnt = mem_psram(MAX_DIM, "raster counters");
    snap = mem_psram(MAX_SHIPS * sizeof(ship_t), "ship snapshot");
    scr = lv_obj_create(NULL);
    lv_obj_set_style_bg_color(scr, lv_color_hex(0xDCEBF7), 0);
    lv_obj_set_scrollable(scr, false);
    canvas = lv_canvas_create(scr);
    ov = lv_obj_create(scr);  // transparent full-screen layer: draws ships, takes touch
    lv_obj_set_style_bg_opa(ov, LV_OPA_TRANSP, 0);
    lv_obj_set_style_border_width(ov, 0, 0);
    lv_obj_set_style_radius(ov, 0, 0);
    lv_obj_set_style_pad_all(ov, 0, 0);
    lv_obj_set_scrollable(ov, false);
    lv_obj_add_event_cb(ov, ov_draw, LV_EVENT_DRAW_POST_END, NULL);
    lv_obj_add_event_cb(ov, ov_event, LV_EVENT_ALL, NULL);
    status = lv_label_create(scr);
    lv_obj_set_style_bg_color(status, lv_color_white(), 0);
    lv_obj_set_style_bg_opa(status, LV_OPA_70, 0);
    lv_obj_align(status, LV_ALIGN_TOP_LEFT, 4, 4);
    btn_plus = button(LV_SYMBOL_PLUS, zoom_cb, (void *)1);
    btn_minus = button(LV_SYMBOL_MINUS, zoom_cb, NULL);
    btn_list = button(LV_SYMBOL_LIST, list_cb, NULL);
    btn_filter = lv_button_create(scr);  // just the cogwheel, no button background; bottom right
    lv_obj_set_size(btn_filter, 44, 44);
    lv_obj_set_style_bg_opa(btn_filter, LV_OPA_TRANSP, 0);
    lv_obj_set_style_shadow_width(btn_filter, 0, 0);
    lv_obj_add_event_cb(btn_filter, filter_cb, LV_EVENT_CLICKED, NULL);
    filter_icon = lv_label_create(btn_filter);
    lv_label_set_text(filter_icon, LV_SYMBOL_SETTINGS);
    lv_obj_set_style_text_font(filter_icon, &lv_font_montserrat_24, 0);
    lv_obj_set_style_text_color(filter_icon, lv_color_black(), 0);  // the status label ("x of y ships") shows when a filter is active
    lv_obj_center(filter_icon);
    info = lv_obj_create(scr);  // card: text on the left, QR on the right
    lv_obj_set_size(info, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
    lv_obj_set_style_bg_color(info, lv_color_white(), 0);
    lv_obj_set_style_bg_opa(info, LV_OPA_90, 0);
    lv_obj_set_style_pad_all(info, 6, 0);
    lv_obj_set_style_pad_column(info, 8, 0);
    lv_obj_set_flex_flow(info, LV_FLEX_FLOW_ROW);
    lv_obj_set_scrollable(info, false);
    info_lbl = lv_label_create(info);
    lv_obj_set_width(info_lbl, 140);  // wraps long destinations, keeps the card inside a portrait screen
    qr = lv_qrcode_create(info);
    lv_qrcode_set_size(qr, 140);
    lv_qrcode_set_dark_color(qr, lv_color_black());
    lv_qrcode_set_light_color(qr, lv_color_white());
    lv_obj_set_style_border_color(qr, lv_color_white(), 0);
    lv_obj_set_style_border_width(qr, 4, 0);
    lv_obj_align(info, LV_ALIGN_BOTTOM_LEFT, 4, -4);
    lv_obj_set_hidden(info, true);
    map_relayout();
    refresh_ships();
    lv_timer_create(status_cb, 2000, NULL);
    lv_screen_load(scr);
}
