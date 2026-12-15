#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "ships.h"
#include "shipinfo.h"

// Which ship categories are shown on the map and in the list. Stored in NVS, so it survives reboots.
#define FILTER_CATS SHIP_CATS

void filter_load(void);
uint16_t filter_mask(void);                     // raw bitmask (debug)
bool filter_cat_on(int cat);
void filter_cat_set(int cat, bool on);
bool filter_moving_only(void);
void filter_moving_only_set(bool on);
bool filter_active(void);                       // true when anything is hidden
int filter_apply(ship_t *ships, int n);         // removes hidden ships in place, returns the new count
