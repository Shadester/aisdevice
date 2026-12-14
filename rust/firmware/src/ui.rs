//! The whole UI as one state machine: map page, ship list, filter page, ship card. No hardware in here: touch events go in,
//! pixels come out into an RGB565 buffer (`draw`). Mirrors main/map.c, ui_list.c and ui_filter.c.
use alloc::{vec, vec::Vec};
use core::fmt::Write;

use aiscore::{
    aa,
    draw::{self, rgb565},
    filter::Filter,
    raster::{self, Colors, Scratch},
    region::*,
    shipinfo::{self, CATS, CAT_NAMES},
    ships::Ship,
    view::{View, ZOOM_MAX},
};
use heapless::String;
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

use crate::text::{Fonts, Weight};

pub const MAX_DIM: i32 = 480;
const DRAG_PX: i32 = 10;
const TAP_RADIUS: i32 = 28;
const ROW_H: i32 = 36;
const COLORS: Colors = Colors { water: rgb565(0xDCEBF7), land: rgb565(0xE2EED6), shore: rgb565(0x7E9C8A) };
const SHIP: u16 = rgb565(0x1565C0);
const SELECTED: u16 = rgb565(0xE53935);

const WHITE: u16 = 0xFFFF;
const BLACK: u16 = 0x0000;
const INK: u16 = rgb565(0x22303C);
const BLUE: u16 = rgb565(0x2196F3);
const PAGE_BG: u16 = rgb565(0xF4F7FA);

/// The frame being drawn plus the fonts: everything is anti-aliased (`aiscore::aa`, `text`).
struct Canvas<'a> {
    px: &'a mut [u16],
    w: i32,
    h: i32,
    fonts: &'a mut Fonts,
}

impl Canvas<'_> {
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        aa::fill_rect(self.px, self.w, self.h, x, y, w, h, c);
    }
    fn rrect(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, c: u16) {
        aa::fill_round_rect(self.px, self.w, self.h, x as f32, y as f32, w as f32, h as f32, r, c);
    }
    fn circle(&mut self, cx: f32, cy: f32, r: f32, c: u16) {
        aa::fill_circle(self.px, self.w, self.h, cx, cy, r, c);
    }
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: u16) {
        aa::line(self.px, self.w, self.h, x0, y0, x1, y1, width, c);
    }
    fn text(&mut self, x: i32, y: i32, wt: Weight, size: u8, c: u16, s: &str) -> i32 {
        self.fonts.draw(self.px, self.w, self.h, x, y, wt, size, c, s)
    }
    fn text_w(&mut self, wt: Weight, size: u8, s: &str) -> i32 {
        self.fonts.width(wt, size, s)
    }
    /// `s` cut with "..." so it fits in `max` px.
    fn fit<const N: usize>(&mut self, wt: Weight, size: u8, s: &str, max: i32) -> String<N> {
        let mut out: String<N> = String::new();
        if self.text_w(wt, size, s) <= max {
            let _ = out.push_str(s);
            return out;
        }
        for c in s.chars() {
            let mut probe = out.clone();
            let _ = probe.push(c);
            let _ = probe.push_str("...");
            if self.text_w(wt, size, &probe) > max {
                break;
            }
            let _ = out.push(c);
        }
        let _ = out.push_str("...");
        out
    }
    /// Blue rounded button with a centred label; "+", "-" and "list" are drawn as shapes.
    fn button(&mut self, x: i32, y: i32, w: i32, h: i32, label: &str) {
        self.rrect(x, y, w, h, 8.0, BLUE);
        let (cx, cy) = (x as f32 + w as f32 / 2.0, y as f32 + h as f32 / 2.0);
        match label {
            "+" | "-" => {
                self.line(cx - 9.0, cy, cx + 9.0, cy, 3.5, WHITE);
                if label == "+" {
                    self.line(cx, cy - 9.0, cx, cy + 9.0, 3.5, WHITE);
                }
            }
            "list" => {
                for k in -1..=1 {
                    let ly = cy + k as f32 * 7.0;
                    self.circle(cx - 9.0, ly, 1.8, WHITE);
                    self.line(cx - 4.0, ly, cx + 10.0, ly, 2.8, WHITE);
                }
            }
            "back" => {
                self.line(x as f32 + 22.0, cy - 7.0, x as f32 + 15.0, cy, 2.8, WHITE);
                self.line(x as f32 + 15.0, cy, x as f32 + 22.0, cy + 7.0, 2.8, WHITE);
                self.text(x + 32, y + (h - 16) / 2, Weight::SemiBold, 16, WHITE, "Map");
            }
            _ => {
                let tw = self.text_w(Weight::SemiBold, 16, label);
                self.text(x + (w - tw) / 2, y + (h - 16) / 2, Weight::SemiBold, 16, WHITE, label);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Map,
    List,
    Filter,
}

#[derive(Clone, Copy)]
struct Drag {
    x0: i32,
    y0: i32,
    dx: i32,
    dy: i32,
    active: bool,
}

pub struct App {
    pub w: i32,
    pub h: i32,
    /// 0 = USB-C at the bottom, 1 = USB-C left, 2 = top, 3 = right (LVGL numbering of the C firmware)
    pub rot: u8,
    view: View,
    base: Vec<u16>,
    cross: Vec<i16>,
    count: Vec<u8>,
    /// ships that pass the filter, as copied from the ship table
    ships: Vec<Ship>,
    /// all fresh ships, before the filter
    pub total: usize,
    /// ships per category, before the filter (shown on the filter page)
    cat_counts: [usize; CATS],
    pub filter: Filter,
    page: Page,
    selected: u32,
    drag: Option<Drag>,
    /// two-finger zoom: (finger distance at the start, zoom at the start)
    pinch: Option<(i32, f32)>,
    last_pinch_ms: u64,
    last_pan_ms: u64,
    scroll: i32,
    list: Vec<usize>, // indices into `ships`, sorted for the list page
    pub dirty: bool,
    /// the filter changed and should be saved
    pub filter_changed: bool,
}

fn inside(x: i32, y: i32, rx: i32, ry: i32, rw: i32, rh: i32) -> bool {
    x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

impl App {
    pub fn new(w: i32, h: i32) -> Self {
        let mut app = App {
            w,
            h,
            rot: 0,
            view: View::new(w, h, PORTRAIT_LAT, PORTRAIT_LON),
            base: vec![0; (MAX_DIM * MAX_DIM) as usize],
            cross: vec![0; MAX_DIM as usize * raster::MAX_CROSS],
            count: vec![0; MAX_DIM as usize],
            ships: Vec::new(),
            total: 0,
            cat_counts: [0; CATS],
            filter: Filter::default(),
            page: Page::Map,
            selected: 0,
            drag: None,
            pinch: None,
            last_pinch_ms: 0,
            last_pan_ms: 0,
            scroll: 0,
            list: Vec::new(),
            dirty: true,
            filter_changed: false,
        };
        app.resize(w, h);
        app
    }

    /// Rotate the UI: dimensions follow, the view goes back to the default for that orientation.
    pub fn set_rotation(&mut self, rot: u8) {
        self.rot = rot;
        let (w, h) = if rot % 2 == 0 { (320, 480) } else { (480, 320) };
        self.resize(w, h);
    }

    /// New screen size (rotation): back to the hand-picked default view for that orientation, pages closed.
    pub fn resize(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
        self.page = Page::Map;
        self.drag = None;
        let portrait = h > w;
        self.view = View::new(w, h, if portrait { PORTRAIT_LAT } else { LANDSCAPE_LAT }, if portrait { PORTRAIT_LON } else { LANDSCAPE_LON });
        self.view.set_scale(if portrait { PORTRAIT_SCALE } else { LANDSCAPE_SCALE });
        self.view.clamp();
        self.render_map();
    }

    fn render_map(&mut self) {
        raster::coast(&mut self.base, &self.view, &mut Scratch { cross: &mut self.cross, count: &mut self.count }, COLORS);
        self.dirty = true;
    }

    /// Replace the ship list from the table (called every 2 s and when the filter changes).
    pub fn set_ships<'a>(&mut self, fresh: impl Iterator<Item = &'a Ship>) {
        self.ships.clear();
        self.cat_counts = [0; CATS];
        self.total = 0;
        for s in fresh {
            self.total += 1;
            self.cat_counts[shipinfo::category(s.ship_type)] += 1;
            if self.filter.shows(s.ship_type, s.sog) {
                self.ships.push(s.clone());
            }
        }
        if self.selected != 0 && !self.ships.iter().any(|s| s.mmsi == self.selected) {
            self.selected = 0; // the selected ship is gone or filtered out
        }
        if self.page == Page::List {
            self.sort_list();
        }
        self.dirty = true;
    }

    fn sort_list(&mut self) {
        let ships = &self.ships;
        self.list = (0..ships.len()).collect();
        self.list.sort_by(|&a, &b| {
            let (a, b) = (&ships[a], &ships[b]);
            let (ma, mb) = (a.sog >= 0.5, b.sog >= 0.5);
            mb.cmp(&ma) // moving first
                .then_with(|| if ma { b.sog.partial_cmp(&a.sog).unwrap_or(core::cmp::Ordering::Equal) } else { core::cmp::Ordering::Equal }) // fastest first
                .then_with(|| a.name.is_empty().cmp(&b.name.is_empty())) // named before unnamed
                .then_with(|| a.name.cmp(&b.name))
        });
    }

    // ---- touch ----

    pub fn down(&mut self, x: i32, y: i32) {
        self.drag = Some(Drag { x0: x, y0: y, dx: 0, dy: 0, active: false });
    }

    pub fn moved(&mut self, x: i32, y: i32, now_ms: u64) {
        if self.pinch.is_some() {
            return; // one finger left after a pinch: ignore until release
        }
        let Some(mut d) = self.drag else { return };
        d.dx = x - d.x0;
        d.dy = y - d.y0;
        if d.dx.abs() + d.dy.abs() >= DRAG_PX {
            d.active = true;
        }
        if d.active {
            if self.page == Page::Map {
                if now_ms.saturating_sub(self.last_pan_ms) >= 100 {
                    // pan for real every 100 ms, so the coastline is redrawn while the finger moves (between renders the
                    // cached map slides with the finger); the drag then starts again from here
                    self.last_pan_ms = now_ms;
                    self.view.lat += d.dy as f32 / self.view.scale;
                    self.view.lon -= d.dx as f32 / (self.view.scale * COS_LAT);
                    self.view.clamp();
                    self.render_map();
                    (d.x0, d.y0, d.dx, d.dy) = (x, y, 0, 0);
                }
            } else {
                // lists scroll with the finger: take the movement since the last event out of the drag
                let dy = d.dy;
                d.y0 += dy;
                d.dy = 0;
                self.scroll_by(-dy);
            }
            self.dirty = true;
        }
        self.drag = Some(d);
    }

    fn content_h(&self) -> i32 {
        match self.page {
            Page::List => self.list.len() as i32 * ROW_H,
            Page::Filter => (CATS as i32 + 1) * 42 + 8,
            Page::Map => 0,
        }
    }

    fn scroll_by(&mut self, dy: i32) {
        let max = (self.content_h() - (self.h - 48)).max(0);
        self.scroll = (self.scroll + dy).clamp(0, max);
    }

    /// Two fingers on the map: zoom about the view centre by the change in finger distance (re-rendered at most every 100 ms).
    pub fn pinch(&mut self, dist: i32, now_ms: u64) {
        if self.page != Page::Map {
            return;
        }
        let (d0, zf0) = *self.pinch.get_or_insert_with(|| (dist.max(20), self.view.zf));
        if self.drag.take().is_some() {
            self.dirty = true; // a drag that turned into a pinch: drop the shifted preview
        }
        let nz = (zf0 + libm::log2f(dist as f32 / d0 as f32)).clamp(0.0, ZOOM_MAX);
        if (nz - self.view.zf).abs() > 0.03 && now_ms.saturating_sub(self.last_pinch_ms) > 100 {
            self.last_pinch_ms = now_ms;
            self.view.set_zoom(nz);
            self.view.clamp();
            self.render_map();
        }
    }

    pub fn up(&mut self, x: i32, y: i32) {
        if self.pinch.take().is_some() {
            self.view.set_zoom(self.view.zf); // final render at the exact zoom
            self.view.clamp();
            self.render_map();
            self.drag = None;
            return;
        }
        let Some(d) = self.drag.take() else { return };
        self.dirty = true;
        match self.page {
            Page::Map => {
                if d.active {
                    self.view.lat += d.dy as f32 / self.view.scale;
                    self.view.lon -= d.dx as f32 / (self.view.scale * COS_LAT);
                    self.view.clamp();
                    self.render_map();
                } else {
                    self.tap_map(x, y);
                }
            }
            Page::List if !d.active => self.tap_list(x, y),
            Page::Filter if !d.active => self.tap_filter(x, y),
            _ => {}
        }
    }

    fn zoom(&mut self, by: f32) {
        let zf = (self.view.zf + 0.5) as i32 as f32 + by; // zf is never negative
        if (0.0..=ZOOM_MAX).contains(&zf) {
            self.view.set_zoom(zf);
            self.view.clamp();
            self.render_map();
        }
    }

    fn tap_map(&mut self, x: i32, y: i32) {
        let bx = self.w - 52;
        if x >= bx && x < bx + 44 {
            match y {
                8..=51 => return self.zoom(1.0),
                58..=101 => return self.zoom(-1.0),
                108..=151 => return self.open(Page::List),
                _ => {}
            }
        }
        if inside(x, y, self.w - 52, self.h - 52, 44, 44) {
            return self.open(Page::Filter);
        }
        let (mut best, mut best_d) = (None, TAP_RADIUS * TAP_RADIUS);
        for s in &self.ships {
            let (dx, dy) = (self.view.x(s.lon) as i32 - x, self.view.y(s.lat) as i32 - y);
            if dx * dx + dy * dy < best_d {
                best_d = dx * dx + dy * dy;
                best = Some(s.mmsi);
            }
        }
        self.selected = best.unwrap_or(0);
    }

    fn open(&mut self, page: Page) {
        self.page = page;
        self.scroll = 0;
        if page == Page::List {
            self.sort_list();
        }
    }

    // ---- debug hooks (the HTTP endpoints drive these) ----

    pub fn debug_select(&mut self, mmsi: u32) {
        self.selected = if self.ships.iter().any(|s| s.mmsi == mmsi) { mmsi } else { 0 };
        self.dirty = true;
    }

    pub fn debug_page(&mut self, page: Page) {
        if page == Page::Map {
            self.close_page();
        } else {
            self.open(page);
        }
        self.dirty = true;
    }

    pub fn debug_view(&mut self, lat: f32, lon: f32, zf: f32) {
        self.view.lat = lat;
        self.view.lon = lon;
        self.view.set_zoom(zf);
        self.view.clamp();
        self.render_map();
    }

    /// `cat` = None is the moving-only switch.
    pub fn debug_filter(&mut self, cat: Option<usize>, on: bool) {
        match cat {
            Some(c) if c < CATS => self.filter.set_cat(c, on),
            Some(_) => return,
            None => self.filter.set_moving_only(on),
        }
        self.filter_changed = true;
    }

    /// The current view as JSON, to read back a hand-adjusted view and hardcode it as the default.
    pub fn view_json(&self) -> String<200> {
        let mut s = String::new();
        let (hy, hx) = (self.h as f32 / 2.0 / self.view.scale, self.w as f32 / 2.0 / (self.view.scale * COS_LAT));
        let rot = self.rot;
        let _ = write!(
            s,
            "{{\"rot\":{},\"w\":{},\"h\":{},\"lat\":{:.4},\"lon\":{:.4},\"zf\":{:.3},\"bbox\":[{:.4},{:.4},{:.4},{:.4}]}}\n",
            rot, self.w, self.h, self.view.lat, self.view.lon, self.view.zf, self.view.lat - hy, self.view.lon - hx, self.view.lat + hy, self.view.lon + hx
        );
        s
    }

    fn close_page(&mut self) {
        self.page = Page::Map;
    }

    fn tap_list(&mut self, x: i32, y: i32) {
        if inside(x, y, 4, 4, 90, 40) {
            return self.close_page();
        }
        if y < 48 {
            return;
        }
        let i = ((y - 48 + self.scroll) / ROW_H) as usize;
        if let Some(&idx) = self.list.get(i) {
            let s = &self.ships[idx];
            self.selected = s.mmsi;
            self.view.lat = s.lat;
            self.view.lon = s.lon;
            if self.view.zf < 1.0 {
                self.view.zf = 1.0;
            }
            self.view.set_zoom(self.view.zf);
            self.view.clamp();
            self.render_map();
            self.close_page();
        }
    }

    fn tap_filter(&mut self, x: i32, y: i32) {
        if inside(x, y, 4, 4, 90, 40) {
            return self.close_page();
        }
        if inside(x, y, self.w - 128, 4, 56, 40) || inside(x, y, self.w - 68, 4, 64, 40) {
            let on = x < self.w - 68; // "All" / "None"
            for c in 0..CATS {
                self.filter.set_cat(c, on);
            }
            self.filter_changed = true;
            return;
        }
        if y < 48 {
            return;
        }
        let row = ((y - 48 + self.scroll) / 42) as usize;
        if row < CATS {
            self.filter.set_cat(row, !self.filter.cat_on(row));
        } else if row == CATS {
            self.filter.set_moving_only(!self.filter.moving_only());
        } else {
            return;
        }
        self.filter_changed = true;
    }

    // ---- drawing ----

    /// Draw the current page into `px` (`self.w * self.h` pixels).
    pub fn draw(&mut self, px: &mut [u16], fonts: &mut Fonts) {
        self.dirty = false;
        let mut cv = Canvas { px, w: self.w, h: self.h, fonts };
        match self.page {
            Page::Map => self.draw_map(&mut cv),
            Page::List => self.draw_list(&mut cv),
            Page::Filter => self.draw_filter(&mut cv),
        }
    }

    fn draw_map(&self, cv: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (dx, dy) = self.drag.filter(|d| d.active).map_or((0, 0), |d| (d.dx, d.dy));
        if (dx, dy) == (0, 0) {
            cv.px[..(w * h) as usize].copy_from_slice(&self.base[..(w * h) as usize]);
        } else {
            let wu = w as usize;
            for y in 0..h {
                let row = &mut cv.px[y as usize * wu..(y as usize + 1) * wu];
                row.fill(COLORS.water);
                let sy = y - dy;
                if !(0..h).contains(&sy) {
                    continue;
                }
                let (x0, x1) = (dx.max(0), (w + dx).min(w));
                if x0 < x1 {
                    row[x0 as usize..x1 as usize].copy_from_slice(&self.base[sy as usize * wu + (x0 - dx) as usize..sy as usize * wu + (x1 - dx) as usize]);
                }
            }
        }
        for s in &self.ships {
            let (x, y) = (self.view.x(s.lon) + dx as f32, self.view.y(s.lat) + dy as f32);
            if x < -20.0 || x > (w + 20) as f32 || y < -20.0 || y > (h + 20) as f32 {
                continue;
            }
            let c = if s.mmsi == self.selected { SELECTED } else { SHIP };
            if s.sog < 0.5 {
                draw::square(cv.px, w, h, x as i32, y as i32, c);
            } else {
                aa::arrow(cv.px, w, h, x, y, s.cog, c);
            }
        }
        // status
        let mut st: String<40> = String::new();
        let zoom = libm::exp2f(self.view.zf);
        if self.filter.active() {
            let _ = write!(st, "{} of {} ships  {:.1}x", self.ships.len(), self.total, zoom);
        } else {
            let _ = write!(st, "{} ships  {:.1}x", self.total, zoom);
        }
        let tw = cv.text_w(Weight::SemiBold, 15, &st);
        cv.rrect(4, 4, tw + 16, 26, 6.0, WHITE);
        cv.text(12, 9, Weight::SemiBold, 15, INK, &st);
        // buttons: zoom in, zoom out, list
        let bx = self.w - 52;
        cv.button(bx, 8, 44, 44, "+");
        cv.button(bx, 58, 44, 44, "-");
        cv.button(bx, 108, 44, 44, "list");
        self.draw_gear(cv, (self.w - 30) as f32, (self.h - 30) as f32);
        if let Some(s) = self.ships.iter().find(|s| s.mmsi == self.selected) {
            self.draw_card(cv, s);
        }
    }

    fn draw_gear(&self, cv: &mut Canvas, cx: f32, cy: f32) {
        for k in 0..8 {
            let a = k as f32 * core::f32::consts::FRAC_PI_4;
            let (c, s) = (libm::cosf(a), libm::sinf(a));
            cv.line(cx + c * 7.0, cy + s * 7.0, cx + c * 11.0, cy + s * 11.0, 4.5, BLACK);
        }
        cv.circle(cx, cy, 8.5, BLACK);
        cv.circle(cx, cy, 3.5, COLORS.water);
    }

    fn draw_card(&self, cv: &mut Canvas, s: &Ship) {
        let mut lines: Vec<String<32>> = Vec::new();
        let mut line = |f: &dyn Fn(&mut String<32>)| {
            let mut l = String::new();
            f(&mut l);
            lines.push(l);
        };
        let tn = shipinfo::type_name(s.ship_type);
        if !tn.is_empty() || !s.flag.is_empty() {
            line(&|l| {
                let _ = write!(l, "{}{}{}", tn, if !tn.is_empty() && !s.flag.is_empty() { "  " } else { "" }, s.flag);
            });
        }
        if s.length > 0 {
            line(&|l| {
                let _ = write!(l, "{} x {} m", s.length, s.beam);
            });
        }
        if s.draught > 0.0 {
            line(&|l| {
                let _ = write!(l, "Draft {:.1} m", s.draught);
            });
        }
        let dest: String<24> = shipinfo::dest_pretty(&s.dest);
        if !dest.is_empty() {
            line(&|l| {
                let _ = l.push_str(&dest);
            });
        }
        if !s.eta.is_empty() {
            line(&|l| {
                let _ = write!(l, "ETA {}", s.eta);
            });
        }
        if s.nav != 255 && !shipinfo::nav_name(s.nav).is_empty() {
            line(&|l| {
                let _ = l.push_str(shipinfo::nav_name(s.nav));
            });
        }
        line(&|l| {
            let _ = write!(l, "{:.1} kn  {:.0}\u{b0}", s.sog, s.cog);
        });
        if s.sog >= 0.5 && s.heading != 0 {
            line(&|l| {
                let _ = write!(l, "Heading {}\u{b0}", s.heading);
            });
        }
        let (qr_px, pad, text_w, lh, head) = (140, 8, 140, 17, 26);
        // QR to the ship's VesselFinder details page (needs an IMO); ships without one fall back to the map on the MMSI
        let mut url: String<64> = String::new();
        if s.imo != 0 {
            let _ = write!(url, "https://www.vesselfinder.com/vessels/details/{}", s.imo);
        } else {
            let _ = write!(url, "https://www.vesselfinder.com/?mmsi={}", s.mmsi);
        }
        let mut temp = [0u8; Version::MAX.buffer_len()];
        let mut out = [0u8; Version::MAX.buffer_len()];
        let qr = QrCode::encode_text(&url, &mut temp, &mut out, QrCodeEcc::Low, Version::MIN, Version::new(8), None, true).ok();
        // module size with a 4-module quiet zone each side; the card is white, so the quiet zone needs no fill
        let (n, scale) = qr.as_ref().map_or((0, 0), |q| (q.size(), (qr_px - 8) / (q.size() + 8).max(1)));
        let card_w = pad + text_w + 8 + qr_px + pad;
        // the name is the card's header across the full width; details on the left and the QR on the right below it
        let body_h = (lines.len() as i32 * lh).max(n * scale);
        let card_h = pad + head + body_h + pad;
        let (x0, y0) = (4, self.h - card_h - 4);
        cv.rrect(x0, y0, card_w, card_h, 10.0, WHITE);
        let name: &str = if s.name.is_empty() { "(no name yet)" } else { &s.name };
        let name: String<40> = cv.fit(Weight::SemiBold, 16, name, card_w - 2 * pad);
        cv.text(x0 + pad, y0 + pad, Weight::SemiBold, 16, BLACK, &name);
        let body_y = y0 + pad + head;
        for (i, l) in lines.iter().enumerate() {
            let l: String<40> = cv.fit(Weight::Regular, 13, l, text_w);
            cv.text(x0 + pad, body_y + i as i32 * lh, Weight::Regular, 13, INK, &l);
        }
        if let Some(qr) = qr {
            let qx = x0 + card_w - pad - n * scale - 4; // right-aligned, modules level with the first detail line
            for my in 0..n {
                for mx in 0..n {
                    if qr.get_module(mx, my) {
                        cv.fill(qx + mx * scale, body_y + my * scale, scale, scale, BLACK);
                    }
                }
            }
        }
    }

    fn draw_header(&self, cv: &mut Canvas, right: &str) {
        cv.fill(0, 0, self.w, 52, PAGE_BG);
        cv.button(4, 6, 92, 40, "back");
        if !right.is_empty() {
            let tw = cv.text_w(Weight::SemiBold, 16, right);
            cv.text(self.w - 12 - tw, 17, Weight::SemiBold, 16, INK, right);
        }
    }

    fn draw_list(&self, cv: &mut Canvas) {
        let mut head: String<16> = String::new();
        let _ = write!(head, "{} ships", self.list.len());
        cv.fill(0, 0, self.w, self.h, PAGE_BG);
        let first = (self.scroll / ROW_H) as usize;
        let last = ((self.scroll + self.h - 48) / ROW_H + 1) as usize;
        for i in first..=last.min(self.list.len().saturating_sub(1)) {
            let Some(&idx) = self.list.get(i) else { break };
            let s = &self.ships[idx];
            let y = 48 + i as i32 * ROW_H - self.scroll;
            if y < 48 - ROW_H || y >= self.h {
                continue;
            }
            // rows are clipped at the header by drawing the header afterwards
            cv.fill(0, y, self.w, ROW_H, if i % 2 == 1 { rgb565(0xEEF3F8) } else { WHITE });
            let mut sp: String<24> = String::new();
            let _ = write!(sp, "{:.1} kn  {:.0}\u{b0}", s.sog, s.cog);
            let sw = cv.text_w(Weight::Regular, 15, &sp);
            cv.text(self.w - 12 - sw, y + 10, Weight::Regular, 15, INK, &sp);
            let mut name: String<24> = String::new();
            if s.name.is_empty() {
                let _ = write!(name, "MMSI {}", s.mmsi);
            } else {
                let _ = name.push_str(&s.name);
            }
            let name: String<32> = cv.fit(Weight::SemiBold, 15, &name, self.w - 36 - sw);
            cv.text(12, y + 10, Weight::SemiBold, 15, INK, &name);
        }
        self.draw_header(cv, &head);
    }

    fn draw_filter(&self, cv: &mut Canvas) {
        cv.fill(0, 0, self.w, self.h, PAGE_BG);
        for row in 0..=CATS {
            let y = 48 + row as i32 * 42 - self.scroll;
            if y < 48 - 42 || y >= self.h {
                continue;
            }
            cv.fill(0, y, self.w, 42, WHITE);
            cv.fill(12, y + 41, self.w - 12, 1, rgb565(0xE6EBF0));
            let mut label: String<40> = String::new();
            let on = if row < CATS {
                let _ = write!(label, "{}  ({})", CAT_NAMES[row], self.cat_counts[row]);
                self.filter.cat_on(row)
            } else {
                let _ = label.push_str("Moving ships only");
                self.filter.moving_only()
            };
            cv.text(14, y + 12, Weight::Regular, 16, INK, &label);
            // switch
            let (sx, sy) = (self.w - 70, y + 8);
            cv.rrect(sx, sy, 52, 26, 13.0, if on { BLUE } else { rgb565(0xD5DBE1) });
            let kx = if on { sx + 39 } else { sx + 13 };
            cv.circle(kx as f32, (sy + 13) as f32, 10.5, WHITE);
        }
        self.draw_header(cv, "");
        cv.button(self.w - 128, 6, 56, 40, "All");
        cv.button(self.w - 68, 6, 64, 40, "None");
    }

}
