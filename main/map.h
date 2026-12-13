#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

void map_create(void);    // builds the map screen and loads it; call with the LVGL lock held
void map_relayout(void);  // after the display rotation or size changed; LVGL lock held
bool map_select(uint32_t mmsi);  // debug: select + show card, LVGL lock held
void map_view_json(char *buf, size_t n);  // debug: current view as JSON, LVGL lock held
void map_set_view(float lat, float lon, float zoom);  // debug: set the view, LVGL lock held
bool map_page(const char *name);  // debug: open the filter or list page, or go back to the map; LVGL lock held
