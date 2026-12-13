// MMSI-keyed ship table in PSRAM, shared between the feed task and the UI.
#include "ships.h"
#include <math.h>
#include <string.h>
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "mem.h"

static ship_t *ships;  // PSRAM
static SemaphoreHandle_t lock;  // guards ships[] between the feed task and the UI

void ships_init(void)
{
    lock = xSemaphoreCreateMutex();
    ships = mem_psram_zero(AIS_MAX_SHIPS * sizeof(ship_t), "ship table");
}

void ships_lock(void) { xSemaphoreTake(lock, portMAX_DELAY); }
void ships_unlock(void) { xSemaphoreGive(lock); }

// ponytail: linear scan over 400 entries, fine at ~1 msg/s; hash if the area grows
static ship_t *ship_get(uint32_t mmsi)
{
    int64_t now = esp_timer_get_time();
    ship_t *free_slot = NULL;
    for (int i = 0; i < AIS_MAX_SHIPS; i++) {
        if (ships[i].mmsi == mmsi) return &ships[i];
        if (!free_slot && (ships[i].mmsi == 0 || now - ships[i].seen_us > STALE_US)) free_slot = &ships[i];
    }
    if (!free_slot) return NULL;  // table full of fresh ships: drop
    memset(free_slot, 0, sizeof(*free_slot));
    free_slot->mmsi = mmsi;
    free_slot->nav = 255;
    return free_slot;
}

int ships_snapshot(ship_t *out, int max)
{
    int n = 0;
    int64_t now = esp_timer_get_time();
    ships_lock();
    for (int i = 0; i < AIS_MAX_SHIPS && n < max; i++)
        if (ships[i].mmsi && ships[i].lat != 0 && now - ships[i].seen_us <= STALE_US) out[n++] = ships[i];
    ships_unlock();
    return n;
}

int ships_count(void)
{
    int n = 0;
    int64_t now = esp_timer_get_time();
    ships_lock();
    for (int i = 0; i < AIS_MAX_SHIPS; i++)
        if (ships[i].mmsi && now - ships[i].seen_us <= STALE_US) n++;
    ships_unlock();
    return n;
}

static void set_name(ship_t *s, const char *n)
{
    if (!n || !*n) return;
    strlcpy(s->name, n, sizeof(s->name));
    for (int i = strlen(s->name) - 1; i >= 0 && (s->name[i] == ' ' || s->name[i] == '@'); i--) s->name[i] = 0;
}

// Caller holds lock. NAN = field not present. age_us: how long ago the data was heard. Returns NULL if the table is full.
ship_t *ships_upsert(uint32_t mmsi, float lat, float lon, float sog, float cog, const char *name, int64_t age_us)
{
    ship_t *s = ship_get(mmsi);
    if (!s) return NULL;
    int64_t seen = esp_timer_get_time() - age_us;
    if (seen > s->seen_us) s->seen_us = seen;  // never make a ship look older than we already know it is
    if (lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180) {  // false for NAN and AIS "unavailable" 91/181
        s->lat = lat;
        s->lon = lon;
    }
    if (sog >= 0 && sog < 102.3f) s->sog = sog;  // 102.3 = unavailable
    if (cog >= 0 && cog < 360) s->cog = cog;     // 360 = unavailable
    set_name(s, name);
    return s;
}
