#pragma once
#include <stdint.h>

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

void ais_init(void);    // allocate the ship table; call before anything reads it (the UI)
void ais_start(void);   // Wi-Fi + websocket client; ships fill the table in the background
int ais_ship_count(void);
int ais_snapshot(ship_t *out, int max);  // copies fresh ships with a position, returns count
