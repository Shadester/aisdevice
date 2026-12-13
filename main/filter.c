// Ship category filter (settings page in map.c). Bit i of the mask = category i shown, bit FILTER_CATS = moving ships only.
#include "filter.h"
#include "nvs.h"
#include "nvs_flash.h"

const char *const filter_cat_name[FILTER_CATS] = {"Cargo",   "Tanker",        "Passenger",    "High-speed craft", "Sailing & pleasure",
                                                  "Fishing", "Military & law", "Tug & service", "Other / unknown"};

#define ALL_CATS ((1u << FILTER_CATS) - 1)
#define MOVING_BIT (1u << FILTER_CATS)

static uint16_t mask = ALL_CATS;

void filter_load(void)
{
    esp_err_t e = nvs_flash_init();  // idempotent, ais_start() calls it too
    if (e == ESP_ERR_NVS_NO_FREE_PAGES || e == ESP_ERR_NVS_NEW_VERSION_FOUND) {
        nvs_flash_erase();
        nvs_flash_init();
    }
    nvs_handle_t h;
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

int filter_cat(const ship_t *s)
{
    int t = s->type;
    if (t >= 70 && t < 80) return 0;
    if (t >= 80 && t < 90) return 1;
    if (t >= 60 && t < 70) return 2;
    if (t >= 40 && t < 50) return 3;
    if (t == 36 || t == 37) return 4;
    if (t == 30) return 5;
    if (t == 35 || t == 55) return 6;
    if ((t >= 31 && t <= 34) || (t >= 50 && t <= 54) || t == 58 || t == 59) return 7;
    return 8;  // other and not yet known (type arrives with the static data)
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
        if (filter_cat_on(filter_cat(&ships[i])) && !(filter_moving_only() && ships[i].sog < 0.5f)) ships[k++] = ships[i];
    return k;
}
