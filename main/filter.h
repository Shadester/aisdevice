#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "ais.h"

// Which ship categories are shown on the map and in the list. Stored in NVS, so it survives reboots.
#define FILTER_CATS 9

extern const char *const filter_cat_name[FILTER_CATS];

void filter_load(void);
int filter_cat(const ship_t *s);               // category 0..FILTER_CATS-1 from the AIS ship type
uint16_t filter_mask(void);                     // raw bitmask (debug)
bool filter_cat_on(int cat);
void filter_cat_set(int cat, bool on);
bool filter_moving_only(void);
void filter_moving_only_set(bool on);
bool filter_active(void);                       // true when anything is hidden
int filter_apply(ship_t *ships, int n);         // removes hidden ships in place, returns the new count
