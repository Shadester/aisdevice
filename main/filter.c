// Ship category filter (settings page in map.c). Bit i of the mask = category i shown, bit FILTER_CATS = moving ships only.
#include "filter.h"
#include "nvs.h"

#define ALL_CATS ((1u << FILTER_CATS) - 1)
#define MOVING_BIT (1u << FILTER_CATS)

static uint16_t mask = ALL_CATS;

void filter_load(void)
{
    nvs_handle_t h;  // NVS is initialised once in app_main
    if (nvs_open("ais", NVS_READONLY, &h) == ESP_OK) {
        nvs_get_u16(h, "filter", &mask);
        nvs_close(h);
    }
}

static void save(void)
{
    nvs_handle_t h;
    if (nvs_open("ais", NVS_READWRITE, &h) == ESP_OK) {
        nvs_set_u16(h, "filter", mask);
        nvs_commit(h);
        nvs_close(h);
    }
}

uint16_t filter_mask(void) { return mask; }

bool filter_cat_on(int cat) { return mask >> cat & 1; }

void filter_cat_set(int cat, bool on)
{
    mask = on ? mask | 1u << cat : mask & ~(1u << cat);
    save();
}

bool filter_moving_only(void) { return mask & MOVING_BIT; }

void filter_moving_only_set(bool on)
{
    mask = on ? mask | MOVING_BIT : mask & ~MOVING_BIT;
    save();
}

bool filter_active(void) { return (mask & (ALL_CATS | MOVING_BIT)) != ALL_CATS; }

int filter_apply(ship_t *ships, int n)
{
    if (!filter_active()) return n;
    int k = 0;
    for (int i = 0; i < n; i++)
        if (filter_cat_on(ship_cat(ships[i].type)) && !(filter_moving_only() && ships[i].sog < 0.5f)) ships[k++] = ships[i];
    return k;
}
