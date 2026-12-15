// Filter page: ship categories and moving-only, persisted by filter.c.
#include <stdint.h>
#include <stdio.h>
#include "filter.h"
#include "lvgl.h"
#include "ships.h"
#include "shipinfo.h"
#include "mem.h"
#include "ui.h"

static lv_obj_t *scr;
static lv_obj_t *flt_sw[FILTER_CATS + 1];  // [FILTER_CATS] = "moving only"

void ui_filter_close(void)
{
    if (!scr) return;
    lv_obj_t *old = scr;
    scr = NULL;
    map_show();  // refreshes ships: the filter may have changed
    lv_obj_delete_async(old);
}

static void flt_back_cb(lv_event_t *e) { ui_filter_close(); }

static void flt_changed(void)
{
    map_deselect();  // the selected ship may have been hidden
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

static lv_obj_t *flt_row(lv_obj_t *parent, const char *text, int id, bool on, int32_t dot)
{
    lv_obj_t *row = lv_obj_create(parent);
    lv_obj_set_size(row, lv_pct(100), 42);
    lv_obj_set_style_border_width(row, 0, 0);
    lv_obj_set_style_bg_opa(row, LV_OPA_TRANSP, 0);
    lv_obj_set_style_pad_all(row, 4, 0);
    lv_obj_set_scrollable(row, false);
    lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(row, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_t *left = lv_obj_create(row);  // dot (the category's marker colour on the map) and text
    lv_obj_set_size(left, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
    lv_obj_set_style_border_width(left, 0, 0);
    lv_obj_set_style_bg_opa(left, LV_OPA_TRANSP, 0);
    lv_obj_set_style_pad_all(left, 0, 0);
    lv_obj_set_style_pad_column(left, 8, 0);
    lv_obj_set_scrollable(left, false);
    lv_obj_set_flex_flow(left, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(left, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    if (dot >= 0) {
        lv_obj_t *d = lv_obj_create(left);
        lv_obj_set_size(d, 14, 14);
        lv_obj_set_style_radius(d, LV_RADIUS_CIRCLE, 0);
        lv_obj_set_style_border_width(d, 0, 0);
        lv_obj_set_style_bg_color(d, lv_color_hex(ship_cat_color[dot]), 0);
    }
    lv_label_set_text(lv_label_create(left), text);
    lv_obj_t *sw = lv_switch_create(row);
    if (on) lv_obj_add_state(sw, LV_STATE_CHECKED);
    lv_obj_add_event_cb(sw, flt_switch_cb, LV_EVENT_VALUE_CHANGED, (void *)(intptr_t)id);
    flt_sw[id] = sw;
    return row;
}

void ui_filter_open(void)
{
    if (scr) return;
    int counts[FILTER_CATS] = {0};  // how many ships of each kind are around right now (unfiltered)
    static ship_t *fleet;  // PSRAM scratch, allocated on first use
    if (!fleet) fleet = mem_psram(AIS_MAX_SHIPS * sizeof(ship_t), "filter counts");
    int n = ships_snapshot(fleet, AIS_MAX_SHIPS);
    for (int i = 0; i < n; i++) counts[ship_cat(fleet[i].type)]++;
    scr = lv_obj_create(NULL);
    lv_obj_t *back = lv_button_create(scr);
    lv_obj_set_size(back, 90, 40);
    lv_obj_align(back, LV_ALIGN_TOP_LEFT, 4, 4);
    lv_obj_add_event_cb(back, flt_back_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(back), LV_SYMBOL_LEFT " Map");
    lv_obj_t *none = lv_button_create(scr);
    lv_obj_set_size(none, 64, 40);
    lv_obj_align(none, LV_ALIGN_TOP_RIGHT, -4, 4);
    lv_obj_add_event_cb(none, flt_all_cb, LV_EVENT_CLICKED, NULL);
    lv_label_set_text(lv_label_create(none), "None");
    lv_obj_t *all = lv_button_create(scr);
    lv_obj_set_size(all, 56, 40);
    lv_obj_align(all, LV_ALIGN_TOP_RIGHT, -72, 4);
    lv_obj_add_event_cb(all, flt_all_cb, LV_EVENT_CLICKED, (void *)1);
    lv_label_set_text(lv_label_create(all), "All");
    lv_obj_t *col = lv_obj_create(scr);  // scrolls in landscape
    lv_obj_set_size(col, lv_pct(100), map_height() - 52);
    lv_obj_align(col, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_style_border_width(col, 0, 0);
    lv_obj_set_style_pad_all(col, 8, 0);
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    for (int i = 0; i < FILTER_CATS; i++) {
        char buf[48];
        snprintf(buf, sizeof(buf), "%s  (%d)", ship_cat_name[i], counts[i]);
        flt_row(col, buf, i, filter_cat_on(i), i);
    }
    flt_row(col, "Moving ships only", FILTER_CATS, filter_moving_only(), -1);
    lv_screen_load(scr);
}

