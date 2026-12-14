//! The map view: screen size, centre and zoom, plus the lat/lon to pixel projection.
//! Zoom is in octaves above the "fit" scale, the smallest scale at which the view still lies inside the coastline data.
use crate::coast::{LAT0, LAT1, LON0, LON1};
use crate::region::COS_LAT;

/// 1x, 2x, 4x, 8x
pub const ZOOM_MAX: f32 = 3.0;
/// How far the view edge may reach past the coastline data, so there is room to pan at the fit zoom.
const OVERSHOOT: f32 = 0.10;

#[derive(Clone, Copy, Debug, Default)]
pub struct View {
    pub w: i32,
    pub h: i32,
    pub lat: f32,
    pub lon: f32,
    /// zoom, octaves above the fit scale (fractional while pinching)
    pub zf: f32,
    /// px per degree of latitude, derived from `zf` and the screen size
    pub scale: f32,
}

fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

impl View {
    pub fn new(w: i32, h: i32, lat: f32, lon: f32) -> Self {
        let mut v = View { w, h, lat, lon, zf: 0.0, scale: 0.0 };
        v.set_zoom(0.0);
        v
    }

    fn fit_scale(&self) -> f32 {
        (self.h as f32 / (LAT1 - LAT0)).max(self.w as f32 / ((LON1 - LON0) * COS_LAT))
    }

    /// Clamps to 0..=ZOOM_MAX and recomputes the scale (call after resizing too).
    pub fn set_zoom(&mut self, zf: f32) {
        self.zf = clampf(zf, 0.0, ZOOM_MAX);
        self.scale = self.fit_scale() * libm::exp2f(self.zf);
    }

    /// Set the zoom from an absolute scale (px per degree latitude).
    pub fn set_scale(&mut self, scale: f32) {
        self.set_zoom(libm::log2f(scale / self.fit_scale()));
    }

    /// Keep the centre inside the coastline data (the view edge may overshoot a little).
    pub fn clamp(&mut self) {
        let hy = (self.h as f32 / 2.0 / self.scale).min(OVERSHOOT);
        let hx = (self.w as f32 / 2.0 / (self.scale * COS_LAT)).min(OVERSHOOT);
        self.lat = clampf(self.lat, LAT0 + hy, LAT1 - hy);
        self.lon = clampf(self.lon, LON0 + hx, LON1 - hx);
    }

    pub fn x(&self, lon: f32) -> f32 {
        (lon - self.lon) * COS_LAT * self.scale + self.w as f32 / 2.0
    }

    pub fn y(&self, lat: f32) -> f32 {
        (self.lat - lat) * self.scale + self.h as f32 / 2.0
    }
}
