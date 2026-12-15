//! The whole UI as one state machine: map page, ship list, filter page, ship card. No hardware in here: touch events go in,
//! pixels come out into an RGB565 buffer (`draw`). Mirrors esp-idf/main/map.c, ui_list.c and ui_filter.c.
use alloc::{vec, vec::Vec};
use core::fmt::Write;

use aiscore::{
    aa,
    draw::{self, rgb565},
    filter::Filter,
    raster::{self, Colors, Scratch},
    region::*,
    shipinfo::{self, category, CATS, CAT_COLORS, CAT_NAMES},
    ships::Ship,
    view::{View, ZOOM_MAX},
};
use heapless::String;
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

use crate::text::{Fonts, Weight};

mod canvas;
mod card;
mod filter;
mod list;
mod map;

use canvas::Canvas;

pub const MAX_DIM: i32 = 480;
/// Pixels of the largest frame (480 x 320, either orientation): the frame and the cached map are this big.
pub const MAX_PIXELS: usize = (MAX_DIM * 320) as usize;
const DRAG_PX: i32 = 10;
const TAP_RADIUS: i32 = 28;
const ROW_H: i32 = 36;
const COLORS: Colors = Colors { water: rgb565(0xDCEBF7), land: rgb565(0xE2EED6), shore: rgb565(0x7E9C8A) };
/// Outline of an ordinary marker: keeps every colour readable on both the pale water and the pale land.
const HALO: u16 = 0xFFFF;
/// The selected ship gets a larger black outline (no colour of its own: all of them are taken by ship types).
const SELECTED_HALO: u16 = rgb565(0x000000);

const WHITE: u16 = 0xFFFF;
const BLACK: u16 = 0x0000;
const INK: u16 = rgb565(0x22303C);
const BLUE: u16 = rgb565(0x2196F3);
const PAGE_BG: u16 = rgb565(0xF4F7FA);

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
            base: vec![0; MAX_PIXELS],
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
        let t0 = esp_hal::time::Instant::now(); // not embassy-time on this core, see ui_task.rs
        raster::coast(&mut self.base, &self.view, &mut Scratch { cross: &mut self.cross, count: &mut self.count }, COLORS);
        crate::status::RENDER_MS.store(t0.elapsed().as_millis() as u32, core::sync::atomic::Ordering::Relaxed);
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

    // ---- drawing: map.rs, card.rs, list.rs, filter.rs ----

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
}
