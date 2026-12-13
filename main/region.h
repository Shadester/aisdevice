#pragma once
// Everything specific to the area on the map. Change these (and regenerate coast.c) to show another place: see README.md.

// AIS feed box (Open Waters order: south, west, north, east, degrees). Used for the websocket subscription and the REST snapshot.
#define FEED_S 37.4
#define FEED_W -122.7
#define FEED_N 38.0
#define FEED_E -122.2

#define COS_LAT 0.79f  // cos(latitude of the region centre): equirectangular longitude squeeze

// Default map view per orientation, as centre + scale (px per degree latitude). Read these back from a hand-adjusted
// view with tools/view.sh (scale = fit * 2^zf, where fit = 480 / data height in degrees for portrait).
#define PORTRAIT_LAT 37.8092f
#define PORTRAIT_LON -122.4638f
#define PORTRAIT_SCALE 685.7f
#define LANDSCAPE_LAT 37.8239f
#define LANDSCAPE_LON -122.4738f
#define LANDSCAPE_SCALE 1012.7f
