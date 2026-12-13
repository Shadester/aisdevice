#pragma once
// Internal interface between the map screen (map.c) and its sub-pages (ui_list.c, ui_filter.c). LVGL lock held by callers.
#include "ships.h"

#define UI_DRAG_PX 10  // finger travel before a press counts as a drag, not a tap

// map.c
void map_show(void);                  // back to the map screen and refresh its ships (the page has just been deleted)
void map_focus(const ship_t *s);      // select a ship, centre and zoom on it, show its card
void map_deselect(void);              // clear the selection and hide the card
int map_height(void);                 // current screen height in pixels

// ui_list.c, ui_filter.c: open is idempotent; close returns to the map
void ui_list_open(void);
void ui_list_close(void);
void ui_filter_open(void);
void ui_filter_close(void);
