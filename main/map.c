// Map screen: OSM land polygons scanline-filled into a cached canvas, ships drawn on top, drag to pan, +/- to zoom,
// tap a ship for details, list button for the ship list.
#include "map.h"
#include <ctype.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ais.h"
#include "lvgl.h"
#include "filter.h"
#include "orient.h"
#include "region.h"
#include "coast.h"
#include "esp_heap_caps.h"

#define MAX_SHIPS AIS_MAX_SHIPS
#define DLAT0 COAST_LAT0  // extent of the coastline data, generated into coast.h
#define DLAT1 COAST_LAT1
#define DLON0 COAST_LON0
#define DLON1 COAST_LON1
#define ZOOM_MAX 3     // zoom steps above the fit-to-data scale: 1x, 2x, 4x, 8x
#define TAP_RADIUS 28
#define DRAG_PX 10
#define MAX_CROSS 255  // polygon edge crossings kept per scanline (uint8 counter; archipelagos cross many islands per row)
#define MAX_DIM 480

static lv_obj_t *scr, *canvas, *ov, *info, *info_lbl, *qr, *status, *btn_plus, *btn_minus, *btn_list, *btn_filter, *filter_icon, *list_scr, *flt_scr;
static lv_color_t *cbuf;  // PSRAM, W*H pixels
static int16_t *cross;    // PSRAM, MAX_DIM * MAX_CROSS
static uint8_t *ccnt;
static ship_t *snap;      // PSRAM, only touched from the LVGL task
static int snap_n, W, H;
static float zf;  // zoom in octaves above the fit-to-data scale: 0 = 1x, 1 = 2x, fractional while pinching
static float S, c_lat = 37.7f, c_lon = -122.45f;  // px per degree latitude, view centre
static int pan_dx, pan_dy;
static bool dragging, pinching;
static int pinch0;
static float zf0;
static uint32_t pinch_render_ms;
static uint32_t selected;

static void recompute_scale(void)
{
    float fit = fmaxf(H / (DLAT1 - DLAT0), W / ((DLON1 - DLON0) * COS_LAT));  // smallest zoom that stays inside the data
    S = fit * exp2f(zf);
}

// Keep the view centre inside the coastline data, but let the view edge overshoot the data by up to OVERSHOOT degrees.
// Requiring the whole view inside the data left no room to pan at the fit-to-data zoom (landscape at 1x: zero range,
// so the view snapped back to the middle).
#define OVERSHOOT 0.10f
static void clamp_center(void)
{
    float hy = fminf(H / 2 / S, OVERSHOOT), hx = fminf(W / 2 / (S * COS_LAT), OVERSHOOT);
    c_lat = fminf(fmaxf(c_lat, DLAT0 + hy), DLAT1 - hy);
    c_lon = fminf(fmaxf(c_lon, DLON0 + hx), DLON1 - hx);
}

static float px(float lon) { return (lon - c_lon) * COS_LAT * S + W / 2; }
static float py(float lat) { return (c_lat - lat) * S + H / 2; }

static void plot(int x, int y, lv_color_t c)
{
    if ((unsigned)x < (unsigned)W && (unsigned)y < (unsigned)H) cbuf[y * W + x] = c;
}

static void line(int x0, int y0, int x1, int y1, lv_color_t c)
{
    int dx = abs(x1 - x0), dy = -abs(y1 - y0), sx = x0 < x1 ? 1 : -1, sy = y0 < y1 ? 1 : -1, err = dx + dy;
    for (;;) {
        plot(x0, y0, c);
        plot(x0 + 1, y0, c);  // 2 px wide
        if (x0 == x1 && y0 == y1) break;
        int e2 = 2 * err;
        if (e2 >= dy) err += dy, x0 += sx;
        if (e2 <= dx) err += dx, y0 += sy;
    }
}

// Even-odd scanline fill of every polygon edge, then the outline. Only runs when the view changes.
static void render(void)
{
    const lv_color_t water = lv_color_hex(0xDCEBF7), land = lv_color_hex(0xE2EED6), shore = lv_color_hex(0x7E9C8A);
    for (int i = 0; i < W * H; i++) cbuf[i] = water;
    memset(ccnt, 0, H);
    int k = 0;
    for (int r = 0; r < coast_ring_count; r++) {
        int n = coast_ring_len[r];
        for (int i = 0; i < n; i++) {
            const float *a = coast_pts[k + i], *b = coast_pts[k + (i + 1) % n];
            float x0 = px(a[1]), y0 = py(a[0]), x1 = px(b[1]), y1 = py(b[0]);
            if ((y0 < 0 && y1 < 0) || (y0 >= H && y1 >= H)) continue;
            if (y0 != y1) {
                float xa = x0, ya = y0, xb = x1, yb = y1;
                if (ya > yb) xa = x1, ya = y1, xb = x0, yb = y0;
                int ys = fmaxf(0, ceilf(ya - 0.5f)), ye = fminf(H - 1, ceilf(yb - 0.5f) - 1);
                float slope = (xb - xa) / (yb - ya);
                for (int y = ys; y <= ye; y++) {
                    if (ccnt[y] >= MAX_CROSS) continue;  // ponytail: extra crossings dropped, raise MAX_CROSS if fill glitches
                    float x = xa + (y + 0.5f - ya) * slope;
                    cross[y * MAX_CROSS + ccnt[y]++] = x < -1 ? -1 : x > W ? W : (int16_t)x;
                }
            }
            if (!((x0 < 0 && x1 < 0) || (x0 >= W && x1 >= W))) line((int)x0, (int)y0, (int)x1, (int)y1, shore);
        }
        k += n;
    }
    for (int y = 0; y < H; y++) {
        int16_t *c = &cross[y * MAX_CROSS];
        for (int i = 1; i < ccnt[y]; i++)  // insertion sort, a handful of entries
            for (int j = i; j > 0 && c[j - 1] > c[j]; j--) {
                int16_t t = c[j];
                c[j] = c[j - 1];
                c[j - 1] = t;
            }
        for (int j = 0; j + 1 < ccnt[y]; j += 2)
            for (int x = c[j] < 0 ? 0 : c[j]; x < c[j + 1] && x < W; x++) {
                lv_color_t *p = &cbuf[y * W + x];
                if (p->full == water.full) *p = land;  // keep already drawn outline pixels
            }
    }
    lv_obj_invalidate(canvas);
}

// AIS ship type code -> short text.
static const char *type_name(int t)
{
    switch (t) {
    case 30: return "Fishing";
    case 31: case 32: return "Towing";
    case 33: return "Dredger";
    case 34: return "Diving ops";
    case 35: return "Military";
    case 36: return "Sailing";
    case 37: return "Pleasure craft";
    case 50: return "Pilot";
    case 51: return "Search & rescue";
    case 52: return "Tug";
    case 53: return "Port tender";
    case 54: return "Anti-pollution";
    case 55: return "Law enforcement";
    case 58: return "Medical";
    }
    if (t >= 40 && t < 50) return "High-speed craft";
    if (t >= 60 && t < 70) return "Passenger";
    if (t >= 70 && t < 80) return "Cargo";
    if (t >= 80 && t < 90) return "Tanker";
    return t ? "Other" : "";
}

static const char *nav_name(int n)
{
    static const char *const names[] = {"Under way", "At anchor", "Not under command", "Restricted manoeuvre", "Constrained by draught",
                                        "Moored", "Aground", "Fishing", "Under sail"};
    return n < 9 ? names[n] : "";
}

// AIS destinations are free text: "US LAX => US OAK" (route), "US OAK" (UN/LOCODE), "PIER 29". Show the route as
// "LAX -> OAK" (country kept only when it differs) and a lone destination as "-> OAK (US)".
static bool is_locode(const char *s)  // "US OAK"
{
    return strlen(s) == 6 && s[2] == ' ' && isupper((unsigned char)s[0]) && isupper((unsigned char)s[1]) &&
           (isupper((unsigned char)s[3]) || isdigit((unsigned char)s[3])) && isupper((unsigned char)s[4]) && isupper((unsigned char)s[5]);
}

static void pretty_dest(const char *raw, char *out, size_t n)
{
    char tmp[24], left[24] = "";
    snprintf(tmp, sizeof(tmp), "%s", raw);
    char *hash = strchr(tmp, '#');  // trailing flags such as "US OAK #T"
    if (hash) *hash = 0;
    for (int i = strlen(tmp) - 1; i >= 0 && tmp[i] == ' '; i--) tmp[i] = 0;
    const char *in = tmp, *right = tmp, *gt = strrchr(tmp, '>');
    if (gt) {
        right = gt + 1;
        snprintf(left, sizeof(left), "%.*s", (int)(gt - in) < 23 ? (int)(gt - in) : 23, in);
        for (int i = strlen(left) - 1; i >= 0 && (left[i] == '=' || left[i] == ' '); i--) left[i] = 0;
    }
    while (*right == ' ') right++;
    const char *l = left;
    while (*l == ' ') l++;
    bool junk = false;  // "US^0VDF" style left parts are not worth showing
    for (const char *c = l; *c; c++) junk |= !isalnum((unsigned char)*c) && *c != ' ';
    if (!*right) out[0] = 0;
    else if (is_locode(l) && is_locode(right))
        l[0] == right[0] && l[1] == right[1] ? snprintf(out, n, "%.3s -> %.3s", l + 3, right + 3) : snprintf(out, n, "%s -> %s", l, right);
    else if (*l && !junk) snprintf(out, n, "%s -> %s", l, right);
    else if (is_locode(right)) snprintf(out, n, "-> %.3s (%.2s)", right + 3, right);
    else snprintf(out, n, "-> %s", right);
}

static void show_info(const ship_t *s)
{
    // LVGL's built-in printf has no float support (LV_SPRINTF_USE_FLOAT off), so format with newlib.
    char buf[320];
    int n = snprintf(buf, sizeof(buf), "%s\n", s->name[0] ? s->name : "(no name yet)");
    const char *tn = type_name(s->type);
    if (tn[0] || s->flag[0]) n += snprintf(buf + n, sizeof(buf) - n, "%s%s%s\n", tn, tn[0] && s->flag[0] ? "  " : "", s->flag);
    if (s->length) n += snprintf(buf + n, sizeof(buf) - n, "%u x %u m\n", s->length, s->beam);
    if (s->draught > 0) n += snprintf(buf + n, sizeof(buf) - n, "Draft %.1f m\n", s->draught);
    char dest[24];
    pretty_dest(s->dest, dest, sizeof(dest));
    if (dest[0]) n += snprintf(buf + n, sizeof(buf) - n, "%s\n", dest);
    if (s->eta[0]) n += snprintf(buf + n, sizeof(buf) - n, "ETA %s\n", s->eta);
    if (s->nav != 255 && nav_name(s->nav)[0]) n += snprintf(buf + n, sizeof(buf) - n, "%s\n", nav_name(s->nav));
    n += snprintf(buf + n, sizeof(buf) - n, "%.1f kn  %.0f deg", s->sog, s->cog);
    if (s->sog >= 0.5f && s->heading) n += snprintf(buf + n, sizeof(buf) - n, "  hdg %u", s->heading);  // heading only when moving
    lv_label_set_text(info_lbl, buf);
    // QR to the ship's VesselFinder details page (photo, particulars). That page is keyed by IMO; ships without one
    // (most small craft) fall back to the map opened on the MMSI.
    if (s->imo) snprintf(buf, sizeof(buf), "https://www.vesselfinder.com/vessels/details/%u", (unsigned)s->imo);
    else snprintf(buf, sizeof(buf), "https://www.vesselfinder.com/?mmsi=%u", (unsigned)s->mmsi);
    lv_qrcode_update(qr, buf, strlen(buf));
    lv_obj_clear_flag(info, LV_OBJ_FLAG_HIDDEN);
}

static void ov_draw(lv_event_t *e)
{
    lv_draw_ctx_t *ctx = lv_event_get_draw_ctx(e);
    snap_n = filter_apply(snap, ais_snapshot(snap, MAX_SHIPS));
    lv_draw_rect_dsc_t rect;
    lv_draw_rect_dsc_init(&rect);
    for (int i = 0; i < snap_n; i++) {
        const ship_t *s = &snap[i];
        int x = (int)px(s->lon) + pan_dx, y = (int)py(s->lat) + pan_dy;
        if (x < -20 || x > W + 20 || y < -20 || y > H + 20) continue;
        rect.bg_color = s->mmsi == selected ? lv_color_hex(0xE53935) : lv_color_hex(0x1565C0);
        if (s->sog < 0.5f) {  // not moving: square
            lv_area_t a = {x - 3, y - 3, x + 3, y + 3};
            lv_draw_rect(ctx, &rect, &a);
        } else {  // moving: triangle pointing along course over ground
            float th = s->cog * (float)M_PI / 180.0f, sn = sinf(th), cs = cosf(th);
            const float loc[3][2] = {{0, -9}, {5, 6}, {-5, 6}};
            lv_point_t p[3];
            for (int j = 0; j < 3; j++)
                p[j] = (lv_point_t){(lv_coord_t)(x + loc[j][0] * cs - loc[j][1] * sn), (lv_coord_t)(y + loc[j][0] * sn + loc[j][1] * cs)};
            lv_draw_polygon(ctx, &rect, p, 3);
        }
    }
}

static void ov_event(lv_event_t *e)
{
    lv_event_code_t code = lv_event_get_code(e);
    lv_indev_t *in = lv_indev_get_act();
    if (code == LV_EVENT_PRESSED) {
        pan_dx = pan_dy = 0;
        dragging = pinching = false;
    } else if (code == LV_EVENT_PRESSING) {
        int d = orient_pinch_dist();
        if (d > 0) {  // two fingers: zoom about the view centre by the change in finger distance
            if (!pinching) {
                pinching = true;
                pinch0 = d < 20 ? 20 : d;
                zf0 = zf;
                pan_dx = pan_dy = 0;
                dragging = false;
                lv_obj_set_pos(canvas, 0, 0);
            }
            float nz = fminf(fmaxf(zf0 + log2f((float)d / pinch0), 0), ZOOM_MAX);
            if (fabsf(nz - zf) > 0.03f && lv_tick_elaps(pinch_render_ms) > 100) {  // ponytail: re-render at <=10 Hz
                zf = nz;
                recompute_scale();
                clamp_center();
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
            recompute_scale();
            clamp_center();
            render();  // final render at the exact zoom
            lv_obj_invalidate(ov);
        } else if (dragging) {
            c_lat += pan_dy / S;
            c_lon -= pan_dx / (S * COS_LAT);
            pan_dx = pan_dy = 0;
            clamp_center();
            lv_obj_set_pos(canvas, 0, 0);
            render();
            lv_obj_invalidate(ov);
        } else {
            lv_point_t t;
            lv_indev_get_point(in, &t);
            int best = -1, best_d = TAP_RADIUS * TAP_RADIUS;
            for (int i = 0; i < snap_n; i++) {
                int dx = (int)px(snap[i].lon) - t.x, dy = (int)py(snap[i].lat) - t.y;
                if (dx * dx + dy * dy < best_d) best_d = dx * dx + dy * dy, best = i;
            }
            if (best < 0) {
                selected = 0;
                lv_obj_add_flag(info, LV_OBJ_FLAG_HIDDEN);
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
    float k = roundf(zf) + d;
    if (k < 0 || k > ZOOM_MAX) return;
    zf = k;
    recompute_scale();
    clamp_center();
    render();
    lv_obj_invalidate(ov);
}

static void status_cb(lv_timer_t *t)
{
    char buf[40];
    if (filter_active()) snprintf(buf, sizeof(buf), "%d of %d ships  %.1fx", snap_n, ais_ship_count(), exp2f(zf));
    else snprintf(buf, sizeof(buf), "%d ships  %.1fx", ais_ship_count(), exp2f(zf));
    lv_label_set_text(status, buf);
    lv_obj_invalidate(ov);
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
    lv_scr_load(scr);
    lv_obj_del_async(list_scr);
    list_scr = NULL;
}

static void back_cb(lv_event_t *e) { close_list(); }

// The list is one custom-drawn object (visible rows only) instead of ~250 button+label widgets: building those took
// seconds on the S3 and made the screen look frozen.
static void lst_draw(lv_event_t *e)
{
    lv_draw_ctx_t *ctx = lv_event_get_draw_ctx(e);
    lv_area_t oa, clip;
    lv_obj_get_coords(lv_event_get_target(e), &oa);
    const lv_area_t *old = ctx->clip_area;
    if (!_lv_area_intersect(&clip, old, &oa)) return;
    ctx->clip_area = &clip;
    int h = lv_area_get_height(&oa);
    lv_draw_rect_dsc_t rd;
    lv_draw_rect_dsc_init(&rd);
    rd.border_width = 0;
    lv_draw_label_dsc_t ld, rl;
    lv_draw_label_dsc_init(&ld);
    ld.color = lv_color_hex(0x22303C);
    rl = ld;
    rl.align = LV_TEXT_ALIGN_RIGHT;
    for (int i = lst_off / ROW_H; i <= (lst_off + h) / ROW_H && i < snap_n; i++) {
        const ship_t *s = &snap[i];
        int y = oa.y1 + i * ROW_H - lst_off;
        rd.bg_color = lv_color_hex(i % 2 ? 0xEEF3F8 : 0xFFFFFF);
        lv_area_t row = {oa.x1, y, oa.x2, y + ROW_H - 1};
        lv_draw_rect(ctx, &rd, &row);
        char buf[40];
        if (s->name[0]) snprintf(buf, sizeof(buf), "%s", s->name);
        else snprintf(buf, sizeof(buf), "MMSI %u", (unsigned)s->mmsi);
        lv_area_t left = {oa.x1 + 8, y + 9, oa.x2 - 120, y + ROW_H - 1};
        lv_draw_label(ctx, &ld, &left, buf, NULL);
        snprintf(buf, sizeof(buf), "%.1f kn  %.0f deg", s->sog, s->cog);
        lv_area_t right = {oa.x2 - 130, y + 9, oa.x2 - 8, y + ROW_H - 1};
        lv_draw_label(ctx, &rl, &right, buf, NULL);
    }
    ctx->clip_area = old;
}

static void lst_event(lv_event_t *e)
{
    lv_event_code_t code = lv_event_get_code(e);
    lv_obj_t *o = lv_event_get_target(e);
    lv_indev_t *in = lv_indev_get_act();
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
            c_lat = s->lat;
            c_lon = s->lon;
            if (zf < 1) zf = 1;
            recompute_scale();
            clamp_center();
            show_info(s);
            render();
            close_list();
        }
    }
}

static void list_cb(lv_event_t *e)
{
    snap_n = filter_apply(snap, ais_snapshot(snap, MAX_SHIPS));
    qsort(snap, snap_n, sizeof(ship_t), cmp_ship);
    lst_off = 0;
    list_scr = lv_obj_create(NULL);
    lv_obj_t *back = lv_btn_create(list_scr);
    lv_obj_set_size(back, 90, 40);
    lv_obj_align(back, LV_ALIGN_TOP_LEFT, 4, 4);
    lv_obj_add_event_cb(back, back_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(back), LV_SYMBOL_LEFT " Map");
    lv_obj_t *count = lv_label_create(list_scr);
    lv_label_set_text_fmt(count, "%d ships", snap_n);
    lv_obj_align(count, LV_ALIGN_TOP_RIGHT, -8, 14);
    lst = lv_obj_create(list_scr);
    lv_obj_set_size(lst, lv_pct(100), H - 48);
    lv_obj_align(lst, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_style_pad_all(lst, 0, 0);
    lv_obj_set_style_border_width(lst, 0, 0);
    lv_obj_set_style_radius(lst, 0, 0);
    lv_obj_clear_flag(lst, LV_OBJ_FLAG_SCROLLABLE);
    lv_obj_add_event_cb(lst, lst_draw, LV_EVENT_DRAW_MAIN_END, NULL);
    lv_obj_add_event_cb(lst, lst_event, LV_EVENT_ALL, NULL);
    lv_scr_load(list_scr);
}

// ---- filter page ----
static lv_obj_t *flt_sw[FILTER_CATS + 1];  // [FILTER_CATS] = "moving only"

static void flt_close(void)
{
    if (!flt_scr) return;
    lv_scr_load(scr);
    lv_obj_del_async(flt_scr);
    flt_scr = NULL;
    lv_obj_invalidate(ov);
}

static void flt_back_cb(lv_event_t *e) { flt_close(); }

static void flt_changed(void)
{
    selected = 0;  // the selected ship may have been hidden
    lv_obj_add_flag(info, LV_OBJ_FLAG_HIDDEN);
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
        else lv_obj_clear_state(flt_sw[i], LV_STATE_CHECKED);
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
    lv_obj_clear_flag(row, LV_OBJ_FLAG_SCROLLABLE);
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
    int n = ais_snapshot(snap, MAX_SHIPS);
    for (int i = 0; i < n; i++) counts[filter_cat(&snap[i])]++;
    flt_scr = lv_obj_create(NULL);
    lv_obj_t *back = lv_btn_create(flt_scr);
    lv_obj_set_size(back, 90, 40);
    lv_obj_align(back, LV_ALIGN_TOP_LEFT, 4, 4);
    lv_obj_add_event_cb(back, flt_back_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(back), LV_SYMBOL_LEFT " Map");
    lv_obj_t *none = lv_btn_create(flt_scr);
    lv_obj_set_size(none, 64, 40);
    lv_obj_align(none, LV_ALIGN_TOP_RIGHT, -4, 4);
    lv_obj_add_event_cb(none, flt_all_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(none), "None");
    lv_obj_t *all = lv_btn_create(flt_scr);
    lv_obj_set_size(all, 56, 40);
    lv_obj_align(all, LV_ALIGN_TOP_RIGHT, -72, 4);
    lv_obj_add_event_cb(all, flt_all_cb, LV_EVENT_CLICKED, (void *)1);
    lv_label_set_text(lv_label_create(all), "All");
    lv_obj_t *col = lv_obj_create(flt_scr);  // scrolls in landscape
    lv_obj_set_size(col, lv_pct(100), H - 52);
    lv_obj_align(col, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_style_border_width(col, 0, 0);
    lv_obj_set_style_pad_all(col, 8, 0);
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    for (int i = 0; i < FILTER_CATS; i++) {
        char buf[48];
        snprintf(buf, sizeof(buf), "%s  (%d)", filter_cat_name[i], counts[i]);
        flt_row(col, buf, i, filter_cat_on(i));
    }
    flt_row(col, "Moving ships only", FILTER_CATS, filter_moving_only());
    lv_scr_load(flt_scr);
}

static lv_obj_t *button(const char *symbol, lv_event_cb_t cb, void *ud)
{
    lv_obj_t *b = lv_btn_create(scr);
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
        lv_obj_add_flag(info, LV_OBJ_FLAG_HIDDEN);
        lv_obj_invalidate(ov);
        return true;
    }
    snap_n = filter_apply(snap, ais_snapshot(snap, MAX_SHIPS));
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
    float hy = H / 2 / S, hx = W / 2 / (S * COS_LAT);
    snprintf(buf, n, "{\"rot\":%d,\"w\":%d,\"h\":%d,\"lat\":%.4f,\"lon\":%.4f,\"zf\":%.3f,\"bbox\":[%.4f,%.4f,%.4f,%.4f]}\n",
             (int)lv_disp_get_rotation(NULL), W, H, c_lat, c_lon, zf, c_lat - hy, c_lon - hx, c_lat + hy, c_lon + hx);
}

// Debug hook (web.c GET /view?lat=&lon=&zf=): set the view, e.g. to screenshot a region without touching the screen.
void map_set_view(float lat, float lon, float zoom)
{
    c_lat = lat;
    c_lon = lon;
    zf = fminf(fmaxf(zoom, 0), ZOOM_MAX);
    recompute_scale();
    clamp_center();
    render();
    lv_obj_invalidate(ov);
}

void map_relayout(void)
{
    close_list();  // its layout is fixed to the old size
    flt_close();
    W = lv_disp_get_hor_res(NULL);
    H = lv_disp_get_ver_res(NULL);
    lv_canvas_set_buffer(canvas, cbuf, W, H, LV_IMG_CF_TRUE_COLOR);
    lv_obj_set_pos(canvas, 0, 0);
    lv_obj_set_size(ov, W, H);
    lv_obj_set_pos(btn_plus, W - 52, 8);
    lv_obj_set_pos(btn_minus, W - 52, 58);
    lv_obj_set_pos(btn_list, W - 52, 108);
    lv_obj_set_pos(btn_filter, W - 52, H - 52);
    // Hand-picked default views, read back from the device with tools/view.sh (2026-12-13). Stored as an absolute scale
    // so they do not change when the coastline data (and with it the fit-to-data zoom) grows.
    float want;
    if (H > W) {
        c_lat = PORTRAIT_LAT;
        c_lon = PORTRAIT_LON;
        want = PORTRAIT_SCALE;
    } else {
        c_lat = LANDSCAPE_LAT;
        c_lon = LANDSCAPE_LON;
        want = LANDSCAPE_SCALE;
    }
    float fit = fmaxf(H / (DLAT1 - DLAT0), W / ((DLON1 - DLON0) * COS_LAT));
    zf = fminf(fmaxf(log2f(want / fit), 0), ZOOM_MAX);
    recompute_scale();
    clamp_center();
    render();
}

void map_create(void)
{
    filter_load();
    cbuf = heap_caps_malloc(MAX_DIM * 320 * sizeof(lv_color_t), MALLOC_CAP_SPIRAM);
    cross = heap_caps_malloc(MAX_DIM * MAX_CROSS * sizeof(int16_t), MALLOC_CAP_SPIRAM);
    ccnt = heap_caps_malloc(MAX_DIM, MALLOC_CAP_SPIRAM);
    snap = heap_caps_malloc(MAX_SHIPS * sizeof(ship_t), MALLOC_CAP_SPIRAM);
    scr = lv_obj_create(NULL);
    lv_obj_set_style_bg_color(scr, lv_color_hex(0xDCEBF7), 0);
    lv_obj_clear_flag(scr, LV_OBJ_FLAG_SCROLLABLE);
    canvas = lv_canvas_create(scr);
    ov = lv_obj_create(scr);  // transparent full-screen layer: draws ships, takes touch
    lv_obj_set_style_bg_opa(ov, LV_OPA_TRANSP, 0);
    lv_obj_set_style_border_width(ov, 0, 0);
    lv_obj_set_style_radius(ov, 0, 0);
    lv_obj_set_style_pad_all(ov, 0, 0);
    lv_obj_clear_flag(ov, LV_OBJ_FLAG_SCROLLABLE);
    lv_obj_add_event_cb(ov, ov_draw, LV_EVENT_DRAW_POST_END, NULL);
    lv_obj_add_event_cb(ov, ov_event, LV_EVENT_ALL, NULL);
    status = lv_label_create(scr);
    lv_obj_set_style_bg_color(status, lv_color_white(), 0);
    lv_obj_set_style_bg_opa(status, LV_OPA_70, 0);
    lv_obj_align(status, LV_ALIGN_TOP_LEFT, 4, 4);
    btn_plus = button(LV_SYMBOL_PLUS, zoom_cb, (void *)1);
    btn_minus = button(LV_SYMBOL_MINUS, zoom_cb, NULL);
    btn_list = button(LV_SYMBOL_LIST, list_cb, NULL);
    btn_filter = lv_btn_create(scr);  // just the cogwheel, no button background; bottom right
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
    lv_obj_clear_flag(info, LV_OBJ_FLAG_SCROLLABLE);
    info_lbl = lv_label_create(info);
    lv_obj_set_width(info_lbl, 140);  // wraps long destinations, keeps the card inside a portrait screen
    qr = lv_qrcode_create(info, 140, lv_color_black(), lv_color_white());
    lv_obj_set_style_border_color(qr, lv_color_white(), 0);
    lv_obj_set_style_border_width(qr, 4, 0);
    lv_obj_align(info, LV_ALIGN_BOTTOM_LEFT, 4, -4);
    lv_obj_add_flag(info, LV_OBJ_FLAG_HIDDEN);
    map_relayout();
    lv_timer_create(status_cb, 2000, NULL);
    lv_scr_load(scr);
}
