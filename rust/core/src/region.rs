//! Everything specific to the area on the map (see esp-idf/main/region.h; regenerate for another place).

/// AIS feed box (Open Waters order: south, west, north, east, degrees).
pub const FEED: [f32; 4] = [37.4, -122.7, 38.0, -122.2];

/// cos(latitude of the region centre): equirectangular longitude squeeze.
pub const COS_LAT: f32 = 0.79;

pub const PORTRAIT_LAT: f32 = 37.8092;
pub const PORTRAIT_LON: f32 = -122.4638;
pub const PORTRAIT_SCALE: f32 = 685.7;
pub const LANDSCAPE_LAT: f32 = 37.8239;
pub const LANDSCAPE_LON: f32 = -122.4738;
pub const LANDSCAPE_SCALE: f32 = 1012.7;
