// Ship list page: one custom-drawn object (visible rows only), moving ships first, tap a row to centre the map on it.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "filter.h"
#include "lvgl.h"
#include "mem.h"
#include "ships.h"
#include "ui.h"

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

static lv_obj_t *scr;
static ship_t *snap;  // PSRAM, the filtered and sorted rows
static int snap_n;

void ui_list_close(void)
{
    if (!scr) return;
    lv_obj_t *old = scr;
    scr = NULL;
    map_show();
    lv_obj_delete_async(old);
}

static void back_cb(lv_event_t *e) { ui_list_close(); }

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
    } else if (code == LV_EVENT_RELEASED && lst_acc < UI_DRAG_PX) {  // tap, not a scroll
        lst_off = press_off;
        lv_point_t t;
        lv_indev_get_point(in, &t);
        lv_area_t oa;
        lv_obj_get_coords(o, &oa);
        int i = (t.y - oa.y1 + lst_off) / ROW_H;
        if (i >= 0 && i < snap_n) {
            map_focus(&snap[i]);
            ui_list_close();
        }
    }
}

void ui_list_open(void)
{
    if (scr) return;
    if (!snap) snap = mem_psram(AIS_MAX_SHIPS * sizeof(ship_t), "list rows");
    snap_n = filter_apply(snap, ships_snapshot(snap, AIS_MAX_SHIPS));
    qsort(snap, snap_n, sizeof(ship_t), cmp_ship);
    lst_off = 0;
    scr = lv_obj_create(NULL);
    lv_obj_t *back = lv_button_create(scr);
    lv_obj_set_size(back, 90, 40);
    lv_obj_align(back, LV_ALIGN_TOP_LEFT, 4, 4);
    lv_obj_add_event_cb(back, back_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(back), LV_SYMBOL_LEFT " Map");
    lv_obj_t *count = lv_label_create(scr);
    lv_label_set_text_fmt(count, "%d ships", snap_n);
    lv_obj_align(count, LV_ALIGN_TOP_RIGHT, -8, 14);
    lst = lv_obj_create(scr);
    lv_obj_set_size(lst, lv_pct(100), map_height() - 48);
    lv_obj_align(lst, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_style_pad_all(lst, 0, 0);
    lv_obj_set_style_border_width(lst, 0, 0);
    lv_obj_set_style_radius(lst, 0, 0);
    lv_obj_set_scrollable(lst, false);
    lv_obj_add_event_cb(lst, lst_draw, LV_EVENT_DRAW_MAIN_END, NULL);
    lv_obj_add_event_cb(lst, lst_event, LV_EVENT_ALL, NULL);
    lv_screen_load(scr);
}
