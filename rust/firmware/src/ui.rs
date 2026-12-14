//! The whole UI as one state machine: map page, ship list, filter page, ship card. No hardware in here: touch events go in,
//! pixels come out into an RGB565 buffer (`draw`). Mirrors main/map.c, ui_list.c and ui_filter.c.
use alloc::{vec, vec::Vec};
use core::fmt::Write;

use aiscore::{
    draw::{self, rgb565},
    filter::Filter,
    raster::{self, Colors, Scratch},
    region::*,
    shipinfo::{self, CATS, CAT_NAMES},
    ships::Ship,
    view::{View, ZOOM_MAX},
};
use embedded_graphics::{
    mono_font::{
        ascii::{FONT_10X20, FONT_7X13, FONT_7X13_BOLD},
        MonoTextStyle,
    },
    pixelcolor::{raw::RawU16, Rgb565},
    prelude::*,
    primitives::{Circle, PrimitiveStyle, Rectangle, RoundedRectangle},
    text::{Baseline, Text},
};
use heapless::String;
use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};

pub const MAX_DIM: i32 = 480;
const DRAG_PX: i32 = 10;
const TAP_RADIUS: i32 = 28;
const ROW_H: i32 = 36;
const COLORS: Colors = Colors { water: rgb565(0xDCEBF7), land: rgb565(0xE2EED6), shore: rgb565(0x7E9C8A) };
const SHIP: u16 = rgb565(0x1565C0);
const SELECTED: u16 = rgb565(0xE53935);

fn rgb(hex: u32) -> Rgb565 {
    Rgb565::from(RawU16::new(rgb565(hex)))
}

/// An RGB565 buffer as an embedded-graphics draw target.
pub struct FrameBuf<'a> {
    pub px: &'a mut [u16],
    pub w: i32,
    pub h: i32,
}

impl OriginDimensions for FrameBuf<'_> {
    fn size(&self) -> Size {
        Size::new(self.w as u32, self.h as u32)
    }
}

impl DrawTarget for FrameBuf<'_> {
    type Color = Rgb565;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Rgb565>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, c) in pixels {
            if (p.x as u32) < self.w as u32 && (p.y as u32) < self.h as u32 {
                self.px[(p.y * self.w + p.x) as usize] = RawU16::from(c).into_inner();
            }
        }
        Ok(())
    }

    fn fill_solid(&mut self, area: &Rectangle, c: Rgb565) -> Result<(), Self::Error> {
        let area = area.intersection(&Rectangle::new(Point::zero(), self.size()));
        let v = RawU16::from(c).into_inner();
        for y in area.top_left.y..area.top_left.y + area.size.height as i32 {
            let o = (y * self.w + area.top_left.x) as usize;
            self.px[o..o + area.size.width as usize].fill(v);
        }
        Ok(())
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

fn text<D: DrawTarget<Color = Rgb565>>(d: &mut D, s: &str, x: i32, y: i32, font: &MonoTextStyle<Rgb565>) {
    let _ = Text::with_baseline(s, Point::new(x, y), *font, Baseline::Top).draw(d);
}

fn fill<D: DrawTarget<Color = Rgb565>>(d: &mut D, x: i32, y: i32, w: i32, h: i32, c: Rgb565) {
    let _ = Rectangle::new(Point::new(x, y), Size::new(w.max(0) as u32, h.max(0) as u32)).into_styled(PrimitiveStyle::with_fill(c)).draw(d);
}

fn button<D: DrawTarget<Color = Rgb565>>(d: &mut D, x: i32, y: i32, w: i32, h: i32, label: &str) {
    let _ = RoundedRectangle::with_equal_corners(Rectangle::new(Point::new(x, y), Size::new(w as u32, h as u32)), Size::new(6, 6))
        .into_styled(PrimitiveStyle::with_fill(rgb(0x2196F3)))
        .draw(d);
    if label == "+" || label == "-" {
        // the built-in font's + and - are tiny: draw bars instead
        let (cx, cy) = (x + w / 2, y + h / 2);
        fill(d, cx - 10, cy - 2, 20, 4, Rgb565::WHITE);
        if label == "+" {
            fill(d, cx - 2, cy - 10, 4, 20, Rgb565::WHITE);
        }
        return;
    }
    let style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);
    text(d, label, x + (w - label.len() as i32 * 10) / 2, y + (h - 20) / 2, &style);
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

    /// Draw the current page into `px` (`self.w * self.h` pixels). `shift` slides the cached map while the finger drags.
    pub fn draw(&mut self, px: &mut [u16]) {
        self.dirty = false;
        let mut fb = FrameBuf { px, w: self.w, h: self.h };
        match self.page {
            Page::Map => self.draw_map(&mut fb),
            Page::List => self.draw_list(&mut fb),
            Page::Filter => self.draw_filter(&mut fb),
        }
    }

    fn draw_map(&self, fb: &mut FrameBuf) {
        let (w, h) = (self.w, self.h);
        let (dx, dy) = self.drag.filter(|d| d.active).map_or((0, 0), |d| (d.dx, d.dy));
        if (dx, dy) == (0, 0) {
            fb.px[..(w * h) as usize].copy_from_slice(&self.base[..(w * h) as usize]);
        } else {
            let wu = w as usize;
            for y in 0..h {
                let row = &mut fb.px[y as usize * wu..(y as usize + 1) * wu];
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
            let (x, y) = (self.view.x(s.lon) as i32 + dx, self.view.y(s.lat) as i32 + dy);
            if x < -20 || x > w + 20 || y < -20 || y > h + 20 {
                continue;
            }
            let c = if s.mmsi == self.selected { SELECTED } else { SHIP };
            if s.sog < 0.5 {
                draw::square(fb.px, w, h, x, y, c);
            } else {
                draw::arrow(fb.px, w, h, x, y, s.cog, c);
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
        fill(fb, 2, 2, st.len() as i32 * 10 + 4, 24, rgb(0xFFFFFF));
        text(fb, &st, 4, 4, &MonoTextStyle::new(&FONT_10X20, Rgb565::BLACK));
        // buttons: zoom in, zoom out, list
        let bx = self.w - 52;
        button(fb, bx, 8, 44, 44, "+");
        button(fb, bx, 58, 44, 44, "-");
        button(fb, bx, 108, 44, 44, "");
        for k in 0..3 {
            fill(fb, bx + 10, 121 + k * 8, 24, 3, Rgb565::WHITE);
        }
        self.draw_gear(fb, self.w - 30, self.h - 30);
        if let Some(s) = self.ships.iter().find(|s| s.mmsi == self.selected) {
            self.draw_card(fb, s);
        }
    }

    fn draw_gear(&self, fb: &mut FrameBuf, cx: i32, cy: i32) {
        let black = Rgb565::BLACK;
        let _ = Circle::with_center(Point::new(cx, cy), 17).into_styled(PrimitiveStyle::with_fill(black)).draw(fb);
        for k in 0..8 {
            let a = k as f32 * core::f32::consts::FRAC_PI_4;
            let (x, y) = (cx + (libm::cosf(a) * 10.0) as i32, cy + (libm::sinf(a) * 10.0) as i32);
            fill(fb, x - 2, y - 2, 5, 5, black);
        }
        let _ = Circle::with_center(Point::new(cx, cy), 7).into_styled(PrimitiveStyle::with_fill(rgb(0xDCEBF7))).draw(fb);
    }

    fn draw_card(&self, fb: &mut FrameBuf, s: &Ship) {
        // lines of text (7x13 font, 140 px = 20 chars per line)
        let mut lines: Vec<String<24>> = Vec::new();
        let mut line = |f: &dyn Fn(&mut String<24>)| {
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
            let _ = write!(l, "{:.1} kn  {:.0} deg", s.sog, s.cog);
        });
        if s.sog >= 0.5 && s.heading != 0 {
            line(&|l| {
                let _ = write!(l, "hdg {}", s.heading);
            });
        }
        let (qr_px, pad) = (140, 6);
        let card_w = pad + 140 + 8 + qr_px + pad;
        let card_h = (pad * 2 + 16 + lines.len() as i32 * 15).max(pad * 2 + qr_px);
        let (x0, y0) = (4, self.h - card_h - 4);
        fill(fb, x0, y0, card_w, card_h, rgb(0xFFFFFF));
        let name: &str = if s.name.is_empty() { "(no name yet)" } else { &s.name };
        text(fb, name, x0 + pad, y0 + pad, &MonoTextStyle::new(&FONT_7X13_BOLD, Rgb565::BLACK));
        let plain = MonoTextStyle::new(&FONT_7X13, rgb(0x22303C));
        for (i, l) in lines.iter().enumerate() {
            text(fb, l, x0 + pad, y0 + pad + 18 + i as i32 * 15, &plain);
        }
        // QR to the ship's VesselFinder details page (needs an IMO); ships without one fall back to the map on the MMSI
        let mut url: String<64> = String::new();
        if s.imo != 0 {
            let _ = write!(url, "https://www.vesselfinder.com/vessels/details/{}", s.imo);
        } else {
            let _ = write!(url, "https://www.vesselfinder.com/?mmsi={}", s.mmsi);
        }
        let mut temp = [0u8; Version::MAX.buffer_len()];
        let mut out = [0u8; Version::MAX.buffer_len()];
        if let Ok(qr) = QrCode::encode_text(&url, &mut temp, &mut out, QrCodeEcc::Low, Version::MIN, Version::new(8), None, true) {
            let n = qr.size();
            let scale = (qr_px - 8) / (n + 8).max(1); // 4 module quiet zone each side
            let side = (n + 8) * scale;
            let (qx, qy) = (x0 + pad + 140 + 8 + (qr_px - side) / 2, y0 + pad + (card_h - pad * 2 - side) / 2);
            fill(fb, qx, qy, side, side, Rgb565::WHITE);
            for my in 0..n {
                for mx in 0..n {
                    if qr.get_module(mx, my) {
                        fill(fb, qx + (mx + 4) * scale, qy + (my + 4) * scale, scale, scale, Rgb565::BLACK);
                    }
                }
            }
        }
    }

    fn draw_header(&self, fb: &mut FrameBuf, right: &str) {
        fill(fb, 0, 0, self.w, self.h, rgb(0xF4F7FA));
        button(fb, 4, 4, 90, 40, "< Map");
        let style = MonoTextStyle::new(&FONT_10X20, rgb(0x22303C));
        text(fb, right, self.w - 8 - right.len() as i32 * 10, 14, &style);
    }

    fn draw_list(&self, fb: &mut FrameBuf) {
        let mut head: String<16> = String::new();
        let _ = write!(head, "{} ships", self.list.len());
        self.draw_header(fb, &head);
        let ink = MonoTextStyle::new(&FONT_10X20, rgb(0x22303C));
        let first = (self.scroll / ROW_H) as usize;
        let last = ((self.scroll + self.h - 48) / ROW_H + 1) as usize;
        for i in first..=last.min(self.list.len().saturating_sub(1)) {
            let Some(&idx) = self.list.get(i) else { break };
            let s = &self.ships[idx];
            let y = 48 + i as i32 * ROW_H - self.scroll;
            if y < 48 - ROW_H || y >= self.h {
                continue;
            }
            // rows are clipped at the header by drawing the header again afterwards
            fill(fb, 0, y, self.w, ROW_H, rgb(if i % 2 == 1 { 0xEEF3F8 } else { 0xFFFFFF }));
            let mut name: String<24> = String::new();
            if s.name.is_empty() {
                let _ = write!(name, "MMSI {}", s.mmsi);
            } else {
                let _ = name.push_str(&s.name);
            }
            text(fb, &name, 8, y + 8, &ink);
            let mut sp: String<24> = String::new();
            let _ = write!(sp, "{:.1} kn {:.0} deg", s.sog, s.cog);
            text(fb, &sp, self.w - 8 - sp.len() as i32 * 10, y + 8, &ink);
        }
        fill(fb, 0, 0, self.w, 48, rgb(0xF4F7FA));
        button(fb, 4, 4, 90, 40, "< Map");
        text(fb, &head, self.w - 8 - head.len() as i32 * 10, 14, &MonoTextStyle::new(&FONT_10X20, rgb(0x22303C)));
    }

    fn draw_filter(&self, fb: &mut FrameBuf) {
        self.draw_header(fb, "");
        let ink = MonoTextStyle::new(&FONT_10X20, rgb(0x22303C));
        for row in 0..=CATS {
            let y = 48 + row as i32 * 42 - self.scroll;
            if y < 48 - 42 || y >= self.h {
                continue;
            }
            fill(fb, 0, y, self.w, 42, Rgb565::WHITE);
            let mut label: String<40> = String::new();
            let on = if row < CATS {
                let _ = write!(label, "{}  ({})", CAT_NAMES[row], self.cat_counts[row]);
                self.filter.cat_on(row)
            } else {
                let _ = label.push_str("Moving ships only");
                self.filter.moving_only()
            };
            text(fb, &label, 12, y + 11, &ink);
            // switch
            let (sx, sy) = (self.w - 70, y + 8);
            let _ = RoundedRectangle::with_equal_corners(Rectangle::new(Point::new(sx, sy), Size::new(52, 26)), Size::new(13, 13))
                .into_styled(PrimitiveStyle::with_fill(if on { rgb(0x2196F3) } else { rgb(0xDDDDDD) }))
                .draw(fb);
            let kx = if on { sx + 39 } else { sx + 13 };
            let _ = Circle::with_center(Point::new(kx, sy + 13), 20).into_styled(PrimitiveStyle::with_fill(Rgb565::WHITE)).draw(fb);
        }
        fill(fb, 0, 0, self.w, 48, rgb(0xF4F7FA));
        button(fb, 4, 4, 90, 40, "< Map");
        button(fb, self.w - 128, 4, 56, 40, "All");
        button(fb, self.w - 68, 4, 64, 40, "None");
    }
}
