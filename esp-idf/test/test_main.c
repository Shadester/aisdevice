// Host tests for the pure modules (shipinfo, view, raster). Run with tools/test.sh; needs only a C compiler.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "coast.h"
#include "raster.h"
#include "region.h"
#include "shipinfo.h"
#include "view.h"

static int checks, fails;
#define CHECK(cond)                                                    \
    do {                                                               \
        checks++;                                                      \
        if (!(cond)) {                                                 \
            fails++;                                                   \
            printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);     \
        }                                                              \
    } while (0)
#define CHECK_STR(got, want)                                                                          \
    do {                                                                                              \
        checks++;                                                                                     \
        if (strcmp((got), (want))) {                                                                  \
            fails++;                                                                                  \
            printf("FAIL %s:%d: got \"%s\", want \"%s\"\n", __FILE__, __LINE__, (got), (want));       \
        }                                                                                             \
    } while (0)

static void test_shipinfo(void)
{
    for (int i = 0; i < SHIP_CATS; i++)
        for (int j = i + 1; j < SHIP_CATS; j++) CHECK(ship_cat_color[i] != ship_cat_color[j]);  // every category has its own marker colour
    CHECK(ship_cat(70) == 0 && ship_cat(79) == 0);
    CHECK(ship_cat(80) == 1 && ship_cat(89) == 1);
    CHECK(ship_cat(60) == 2 && ship_cat(69) == 2);
    CHECK(ship_cat(40) == 3 && ship_cat(49) == 3);
    CHECK(ship_cat(36) == 4 && ship_cat(37) == 4);
    CHECK(ship_cat(30) == 5);
    CHECK(ship_cat(35) == 6 && ship_cat(55) == 6);
    CHECK(ship_cat(31) == 7 && ship_cat(34) == 7 && ship_cat(50) == 7 && ship_cat(52) == 7 && ship_cat(58) == 7 && ship_cat(59) == 7);
    CHECK(ship_cat(0) == 8 && ship_cat(90) == 8 && ship_cat(99) == 8 && ship_cat(255) == 8);
    for (int t = 0; t < 256; t++) CHECK(ship_cat(t) >= 0 && ship_cat(t) < SHIP_CATS);

    CHECK_STR(ship_type_name(70), "Cargo");
    CHECK_STR(ship_type_name(52), "Tug");
    CHECK_STR(ship_type_name(37), "Pleasure craft");
    CHECK_STR(ship_type_name(0), "");
    CHECK_STR(ship_type_name(99), "Other");
    CHECK_STR(ship_nav_name(0), "Under way");
    CHECK_STR(ship_nav_name(5), "Moored");
    CHECK_STR(ship_nav_name(15), "");
    CHECK_STR(ship_nav_name(-1), "");

    static const struct { const char *in, *out; } dest[] = {
        {"US LAX => US OAK", "LAX -> OAK"},          // same country: drop it
        {"US LAX => MX ENS", "US LAX -> MX ENS"},    // different countries: keep them
        {"US LAX>US OAK", "LAX -> OAK"},
        {"US OAK #T", "-> OAK (US)"},                // trailing flag removed, lone destination
        {"US LAX => US OAK #T", "LAX -> OAK"},
        {"PIER 29", "-> PIER 29"},
        {"US^0VDF>03BX", "-> 03BX"},                 // junk origin dropped
        {"LAX > OAK", "LAX -> OAK"},
        {"", ""},
        {"   ", ""},
    };
    for (unsigned i = 0; i < sizeof dest / sizeof *dest; i++) {
        char out[24];
        ship_dest_pretty(dest[i].in, out, sizeof out);
        CHECK_STR(out, dest[i].out);
    }
    char small[8];  // never overruns a small output buffer
    ship_dest_pretty("US LAX => MX ENS", small, sizeof small);
    CHECK(strlen(small) < sizeof small);
}

static void test_view(void)
{
    view_t v = {.w = 320, .h = 480, .lat = (COAST_LAT0 + COAST_LAT1) / 2, .lon = (COAST_LON0 + COAST_LON1) / 2};
    view_set_zoom(&v, 0);
    CHECK(fabsf(view_x(&v, v.lon) - v.w / 2) < 1e-3f);          // the centre maps to the screen centre
    CHECK(fabsf(view_y(&v, v.lat) - v.h / 2) < 1e-3f);
    CHECK(view_y(&v, v.lat + 0.01f) < view_y(&v, v.lat));        // north is up
    CHECK(view_x(&v, v.lon + 0.01f) > view_x(&v, v.lon));        // east is right

    float s0 = v.scale;
    view_set_zoom(&v, 1);
    CHECK(fabsf(v.scale / s0 - 2) < 1e-4f);                      // one octave = double the scale
    view_set_zoom(&v, -5);
    CHECK(v.zf == 0);
    view_set_zoom(&v, 99);
    CHECK(v.zf == VIEW_ZOOM_MAX);

    view_set_zoom(&v, 1.3f);
    float want = v.scale;
    view_set_zoom(&v, 0);
    view_set_scale(&v, want);                                    // absolute scale round-trips
    CHECK(fabsf(v.zf - 1.3f) < 1e-3f);
    view_set_scale(&v, 1.0f);                                    // far below the fit scale: clamped, not garbage
    CHECK(v.zf == 0);

    v.lat = COAST_LAT0 - 5;
    v.lon = COAST_LON1 + 5;
    view_clamp(&v);
    CHECK(v.lat >= COAST_LAT0 && v.lat <= COAST_LAT1 && v.lon >= COAST_LON0 && v.lon <= COAST_LON1);
    float lat = (COAST_LAT0 + COAST_LAT1) / 2, lon = (COAST_LON0 + COAST_LON1) / 2;
    v.lat = lat;
    v.lon = lon;
    view_clamp(&v);
    CHECK(v.lat == lat && v.lon == lon);                         // a centre inside the data is left alone

    v.lat = COAST_LAT0;                                          // at the data edge the view may overshoot, but only a little
    v.lon = lon;
    view_clamp(&v);
    CHECK(fabsf(v.lat - (COAST_LAT0 + fminf(v.h / 2 / v.scale, 0.10f))) < 1e-4f);

    view_t land = {.w = 480, .h = 320};                          // landscape fits a different scale than portrait
    view_set_zoom(&land, 0);
    CHECK(land.scale != 0 && land.scale != s0);
}

static uint32_t fnv(const uint16_t *p, size_t n)
{
    uint32_t h = 2166136261u;
    for (size_t i = 0; i < n; i++) {
        h = (h ^ (p[i] & 0xff)) * 16777619u;
        h = (h ^ (p[i] >> 8)) * 16777619u;
    }
    return h;
}

static uint32_t render(int w, int h, float lat, float lon, float zf, uint16_t *px, int *land_px, int *water_px)
{
    static int16_t cross[480 * RASTER_MAX_CROSS];
    static uint8_t ccnt[480];
    view_t v = {.w = w, .h = h, .lat = lat, .lon = lon};
    view_set_zoom(&v, zf);
    view_clamp(&v);
    raster_coast(px, &v, cross, ccnt, (raster_colors_t){0x1111, 0x2222, 0x3333});
    *land_px = *water_px = 0;
    for (int i = 0; i < w * h; i++) {
        *land_px += px[i] == 0x2222;
        *water_px += px[i] == 0x1111;
    }
    return fnv(px, (size_t)w * h);
}

static void test_raster(void)
{
    static uint16_t a[480 * 320], b[480 * 320];
    int land, water, land2, water2;
    uint32_t h1 = render(320, 480, PORTRAIT_LAT, PORTRAIT_LON, 0.893f, a, &land, &water);
    uint32_t h2 = render(320, 480, PORTRAIT_LAT, PORTRAIT_LON, 0.893f, b, &land2, &water2);
    CHECK(h1 == h2 && land == land2);                            // deterministic
    CHECK(land > 0 && water > 0);

    // The golden values below belong to the committed San Francisco data; other regions only get the checks above.
    if (COAST_LAT0 == 37.15f && COAST_LON0 == -123.05f && COAST_LAT1 == 38.45f && COAST_LON1 == -121.95f) {
        view_t v = {.w = 320, .h = 480, .lat = PORTRAIT_LAT, .lon = PORTRAIT_LON};
        view_set_zoom(&v, 0.893f);
        view_clamp(&v);
        int oak_x = (int)view_x(&v, -122.2712f), oak_y = (int)view_y(&v, 37.8044f);  // downtown Oakland
        int gg_x = (int)view_x(&v, -122.4786f), gg_y = (int)view_y(&v, 37.8190f);    // Golden Gate strait
        CHECK(a[oak_y * 320 + oak_x] == 0x2222);
        CHECK(a[gg_y * 320 + gg_x] == 0x1111);
        CHECK(h1 == 478349867u);
        uint32_t h3 = render(480, 320, LANDSCAPE_LAT, LANDSCAPE_LON, 0.875f, b, &land2, &water2);
        CHECK(h3 == 1100744343u);
        uint32_t h4 = render(320, 480, 37.80f, -122.40f, 2.6f, b, &land2, &water2);
        CHECK(h4 == 517314479u);
    }
}

int main(void)
{
    test_shipinfo();
    test_view();
    test_raster();
    printf("%d checks, %d failed\n", checks, fails);
    return fails != 0;
}
