#pragma once
#include <stddef.h>
#include <stdint.h>

// Presentation helpers for ship data: AIS type codes, status names and destination text. Pure C, no ESP-IDF or LVGL,
// so they are covered by the host tests in test/ (tools/test.sh).

#define SHIP_CATS 9  // filter categories

extern const char *const ship_cat_name[SHIP_CATS];
// Marker colour per category (0xRRGGBB), picked to stay apart for common colour blindness: cargo is a blue-green, and the pairs that are
// hard to tell (cargo vs tanker, orange vs gold) also differ in lightness.
extern const uint32_t ship_cat_color[SHIP_CATS];

int ship_cat(int type);                 // category 0..SHIP_CATS-1 for an AIS ship type code (unknown types: last category)
const char *ship_type_name(int type);   // short text for an AIS ship type code, "" when unknown
const char *ship_nav_name(int nav);     // AIS navigational status text, "" when not available

// AIS destinations are free text: "US LAX => US OAK" (route), "US OAK" (UN/LOCODE), "PIER 29". Writes a route as
// "LAX -> OAK" (country kept only when it differs) and a lone destination as "-> OAK (US)".
void ship_dest_pretty(const char *raw, char *out, size_t n);
