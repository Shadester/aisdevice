// Map screen: OSM land polygons scanline-filled into a cached canvas, ships drawn on top, drag to pan, +/- to zoom,
// tap a ship for details, list button for the ship list.
#include "map.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ships.h"
#include "lvgl.h"
#include "mem.h"
#include "filter.h"
#include "orient.h"
#include "raster.h"
#include "region.h"
#include "shipinfo.h"
#include "view.h"
#include "esp_heap_caps.h"

#define MAX_SHIPS AIS_MAX_SHIPS
#define TAP_RADIUS 28
#define DRAG_PX 10
#define MAX_DIM 480

static lv_obj_t *scr, *canvas, *ov, *info, *info_lbl, *qr, *status, *btn_plus, *btn_minus, *btn_list, *btn_filter, *filter_icon, *list_scr, *flt_scr;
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
        lv_color_t col = s->mmsi == selected ? lv_color_hex(0xE53935) : lv_color_hex(0x1565C0);
        if (s->sog < 0.5f) {  // not moving: square
            rect.bg_color = col;
            lv_area_t a = {x - 3, y - 3, x + 3, y + 3};
            lv_draw_rect(layer, &rect, &a);
        } else {  // moving: triangle pointing along course over ground
            float th = s->cog * (float)M_PI / 180.0f, sn = sinf(th), cs = cosf(th);
            const float loc[3][2] = {{0, -9}, {5, 6}, {-5, 6}};
            tri.color = col;
            for (int j = 0; j < 3; j++) {
                tri.p[j].x = (lv_value_precise_t)(x + loc[j][0] * cs - loc[j][1] * sn);
                tri.p[j].y = (lv_value_precise_t)(y + loc[j][0] * sn + loc[j][1] * cs);
            }
            lv_draw_triangle(layer, &tri);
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
        int d = orient_pinch_dist();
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
        if (abs(pan_dx) + abs(pan_dy) >= DRAG_PX) dragging = true;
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
                selected = 0;
                lv_obj_set_hidden(info, true);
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

static int cmp_ship(const void *pa, const void *pb)
{
    const ship_t *a = pa, *b = pb;
    bool ma = a->sog >= 0.5f, mb = b->sog >= 0.5f;
    if (ma != mb) return mb - ma;                      // moving first
    if (ma) return (b->sog > a->sog) - (b->sog < a->sog);  // fastest first
    if (!a->name[0] != !b->name[0]) return !a->name[0] - !b->name[0];  // named before unnamed
    return strcmp(a->name, b->name);
}

#define ROW_H 36

static lv_obj_t *lst;
static int lst_off, press_off, lst_acc;

static void close_list(void)
{
    if (!list_scr) return;
    lv_screen_load(scr);
    lv_obj_delete_async(list_scr);
    list_scr = NULL;
    refresh_ships();  // the list sorted the shared snapshot
}

static void back_cb(lv_event_t *e) { close_list(); }

// The list is one custom-drawn object (visible rows only) instead of ~250 button+label widgets: building those took
// seconds on the S3 and made the screen look frozen.
static bool area_intersect(lv_area_t *res, const lv_area_t *a, const lv_area_t *b)
{
    res->x1 = a->x1 > b->x1 ? a->x1 : b->x1;
    res->y1 = a->y1 > b->y1 ? a->y1 : b->y1;
    res->x2 = a->x2 < b->x2 ? a->x2 : b->x2;
    res->y2 = a->y2 < b->y2 ? a->y2 : b->y2;
    return res->x1 <= res->x2 && res->y1 <= res->y2;
}

static void lst_draw(lv_event_t *e)
{
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t oa, clip;
    lv_obj_get_coords(lv_event_get_target_obj(e), &oa);
    const lv_area_t old = layer->_clip_area;
    if (!area_intersect(&clip, &old, &oa)) return;
    layer->_clip_area = clip;  // rows partly above or below the list must not paint over the header or the screen edge
    int h = lv_area_get_height(&oa);
    lv_draw_rect_dsc_t rd;
    lv_draw_rect_dsc_init(&rd);
    rd.border_width = 0;
    lv_draw_label_dsc_t ld, rl;
    lv_draw_label_dsc_init(&ld);
    ld.color = lv_color_hex(0x22303C);
    ld.text_local = 1;  // the text buffer below is reused for every row
    rl = ld;
    rl.align = LV_TEXT_ALIGN_RIGHT;
    for (int i = lst_off / ROW_H; i <= (lst_off + h) / ROW_H && i < snap_n; i++) {
        const ship_t *s = &snap[i];
        int y = oa.y1 + i * ROW_H - lst_off;
        rd.bg_color = lv_color_hex(i % 2 ? 0xEEF3F8 : 0xFFFFFF);
        lv_area_t row = {oa.x1, y, oa.x2, y + ROW_H - 1};
        lv_draw_rect(layer, &rd, &row);
        char buf[40], buf2[40];
        if (s->name[0]) snprintf(buf, sizeof(buf), "%s", s->name);
        else snprintf(buf, sizeof(buf), "MMSI %u", (unsigned)s->mmsi);
        ld.text = buf;
        lv_area_t left = {oa.x1 + 8, y + 9, oa.x2 - 120, y + ROW_H - 1};
        lv_draw_label(layer, &ld, &left);
        snprintf(buf2, sizeof(buf2), "%.1f kn  %.0f deg", s->sog, s->cog);
        rl.text = buf2;
        lv_area_t right = {oa.x2 - 130, y + 9, oa.x2 - 8, y + ROW_H - 1};
        lv_draw_label(layer, &rl, &right);
    }
    layer->_clip_area = old;
}

static void lst_event(lv_event_t *e)
{
    lv_event_code_t code = lv_event_get_code(e);
    lv_obj_t *o = lv_event_get_target(e);
    lv_indev_t *in = lv_indev_active();
    if (code == LV_EVENT_PRESSED) {
        press_off = lst_off;
        lst_acc = 0;
    } else if (code == LV_EVENT_PRESSING) {
        lv_point_t v;
        lv_indev_get_vect(in, &v);
        lst_acc += abs(v.y);
        int max = snap_n * ROW_H - lv_obj_get_height(o);
        lst_off -= v.y;  // ponytail: no momentum scrolling
        lst_off = lst_off > max ? max : lst_off;
        lst_off = lst_off < 0 ? 0 : lst_off;
        lv_obj_invalidate(o);
    } else if (code == LV_EVENT_RELEASED && lst_acc < DRAG_PX) {  // tap, not a scroll
        lst_off = press_off;
        lv_point_t t;
        lv_indev_get_point(in, &t);
        lv_area_t oa;
        lv_obj_get_coords(o, &oa);
        int i = (t.y - oa.y1 + lst_off) / ROW_H;
        if (i >= 0 && i < snap_n) {
            const ship_t *s = &snap[i];
            selected = s->mmsi;
            V.lat = s->lat;
            V.lon = s->lon;
            if (V.zf < 1) V.zf = 1;
            view_set_zoom(&V, V.zf);
            view_clamp(&V);
            show_info(s);
            render();
            close_list();
        }
    }
}

static void list_cb(lv_event_t *e)
{
    snap_n = filter_apply(snap, ships_snapshot(snap, MAX_SHIPS));
    qsort(snap, snap_n, sizeof(ship_t), cmp_ship);
    lst_off = 0;
    list_scr = lv_obj_create(NULL);
    lv_obj_t *back = lv_button_create(list_scr);
    lv_obj_set_size(back, 90, 40);
    lv_obj_align(back, LV_ALIGN_TOP_LEFT, 4, 4);
    lv_obj_add_event_cb(back, back_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(back), LV_SYMBOL_LEFT " Map");
    lv_obj_t *count = lv_label_create(list_scr);
    lv_label_set_text_fmt(count, "%d ships", snap_n);
    lv_obj_align(count, LV_ALIGN_TOP_RIGHT, -8, 14);
    lst = lv_obj_create(list_scr);
    lv_obj_set_size(lst, lv_pct(100), V.h - 48);
    lv_obj_align(lst, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_style_pad_all(lst, 0, 0);
    lv_obj_set_style_border_width(lst, 0, 0);
    lv_obj_set_style_radius(lst, 0, 0);
    lv_obj_set_scrollable(lst, false);
    lv_obj_add_event_cb(lst, lst_draw, LV_EVENT_DRAW_MAIN_END, NULL);
    lv_obj_add_event_cb(lst, lst_event, LV_EVENT_ALL, NULL);
    lv_screen_load(list_scr);
}

// ---- filter page ----
static lv_obj_t *flt_sw[FILTER_CATS + 1];  // [FILTER_CATS] = "moving only"

static void flt_close(void)
{
    if (!flt_scr) return;
    lv_screen_load(scr);
    lv_obj_delete_async(flt_scr);
    flt_scr = NULL;
    refresh_ships();  // the filter may have changed
}

static void flt_back_cb(lv_event_t *e) { flt_close(); }

static void flt_changed(void)
{
    selected = 0;  // the selected ship may have been hidden
    lv_obj_set_hidden(info, true);
}

static void flt_switch_cb(lv_event_t *e)
{
    int id = (int)(intptr_t)lv_event_get_user_data(e);
    bool on = lv_obj_has_state(lv_event_get_target(e), LV_STATE_CHECKED);
    if (id == FILTER_CATS) filter_moving_only_set(on);
    else filter_cat_set(id, on);
    flt_changed();
}

static void flt_all_cb(lv_event_t *e)  // "All" shows every category, "None" hides every category
{
    bool on = lv_event_get_user_data(e) != NULL;
    for (int i = 0; i < FILTER_CATS; i++) {
        filter_cat_set(i, on);
        if (on) lv_obj_add_state(flt_sw[i], LV_STATE_CHECKED);
        else lv_obj_remove_state(flt_sw[i], LV_STATE_CHECKED);
    }
    flt_changed();
}

static lv_obj_t *flt_row(lv_obj_t *parent, const char *text, int id, bool on)
{
    lv_obj_t *row = lv_obj_create(parent);
    lv_obj_set_size(row, lv_pct(100), 42);
    lv_obj_set_style_border_width(row, 0, 0);
    lv_obj_set_style_bg_opa(row, LV_OPA_TRANSP, 0);
    lv_obj_set_style_pad_all(row, 4, 0);
    lv_obj_set_scrollable(row, false);
    lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(row, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_label_set_text(lv_label_create(row), text);
    lv_obj_t *sw = lv_switch_create(row);
    if (on) lv_obj_add_state(sw, LV_STATE_CHECKED);
    lv_obj_add_event_cb(sw, flt_switch_cb, LV_EVENT_VALUE_CHANGED, (void *)(intptr_t)id);
    flt_sw[id] = sw;
    return row;
}

static void filter_cb(lv_event_t *e)
{
    int counts[FILTER_CATS] = {0};  // how many ships of each kind are around right now (unfiltered)
    int n = ships_snapshot(snap, MAX_SHIPS);
    for (int i = 0; i < n; i++) counts[ship_cat(snap[i].type)]++;
    flt_scr = lv_obj_create(NULL);
    lv_obj_t *back = lv_button_create(flt_scr);
    lv_obj_set_size(back, 90, 40);
    lv_obj_align(back, LV_ALIGN_TOP_LEFT, 4, 4);
    lv_obj_add_event_cb(back, flt_back_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(back), LV_SYMBOL_LEFT " Map");
    lv_obj_t *none = lv_button_create(flt_scr);
    lv_obj_set_size(none, 64, 40);
    lv_obj_align(none, LV_ALIGN_TOP_RIGHT, -4, 4);
    lv_obj_add_event_cb(none, flt_all_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(none), "None");
    lv_obj_t *all = lv_button_create(flt_scr);
    lv_obj_set_size(all, 56, 40);
    lv_obj_align(all, LV_ALIGN_TOP_RIGHT, -72, 4);
    lv_obj_add_event_cb(all, flt_all_cb, LV_EVENT_CLICKED, (void *)1);
    lv_label_set_text(lv_label_create(all), "All");
    lv_obj_t *col = lv_obj_create(flt_scr);  // scrolls in landscape
    lv_obj_set_size(col, lv_pct(100), V.h - 52);
    lv_obj_align(col, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_style_border_width(col, 0, 0);
    lv_obj_set_style_pad_all(col, 8, 0);
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    for (int i = 0; i < FILTER_CATS; i++) {
        char buf[48];
        snprintf(buf, sizeof(buf), "%s  (%d)", ship_cat_name[i], counts[i]);
        flt_row(col, buf, i, filter_cat_on(i));
    }
    flt_row(col, "Moving ships only", FILTER_CATS, filter_moving_only());
    lv_screen_load(flt_scr);
}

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
        selected = 0;
        lv_obj_set_hidden(info, true);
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
        if (!flt_scr) filter_cb(NULL);
    } else if (!strcmp(name, "list")) {
        if (!list_scr) list_cb(NULL);
    } else if (!strcmp(name, "map")) {
        close_list();
        flt_close();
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
    close_list();  // its layout is fixed to the old size
    flt_close();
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
