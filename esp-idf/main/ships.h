#pragma once
#include <stdint.h>

#define STALE_US (10LL * 60 * 1000000)  // a ship not heard for this long is dropped

#define AIS_MAX_SHIPS 400  // table size; SF Bay box holds ~250 ships over 30 min

typedef struct {
    uint32_t mmsi;
    float lat, lon, sog, cog;
    char name[21];
    int64_t seen_us;
    // particulars from static data / the REST snapshot; 0 or empty = unknown
    uint8_t type;          // AIS ship type code
    uint8_t nav;           // AIS navigational status, 255 = unknown
    uint8_t beam;          // m
    uint16_t length;       // m
    uint16_t heading;      // deg, 0 = unknown
    uint32_t imo;
    float draught;         // m
    char flag[3], callsign[9], dest[21], eta[12];
} ship_t;

void ships_init(void);   // allocate the table; call before anything reads it (the UI)
int ships_count(void);
int ships_snapshot(ship_t *out, int max);  // copies fresh ships with a position, returns count

// Writers (the feed). Hold the lock while touching a ship_t returned by ships_upsert.
void ships_lock(void);
void ships_unlock(void);
// NAN = field not present. age_us: how long ago the data was heard. NULL if the table is full. Caller holds the lock.
ship_t *ships_upsert(uint32_t mmsi, float lat, float lon, float sog, float cog, const char *name, int64_t age_us);
