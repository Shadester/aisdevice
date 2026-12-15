//! The map page: cached coastline, ships, status line, buttons.
use core::fmt::Write;

use super::*;

impl App {
    pub(super) fn draw_map(&self, cv: &mut Canvas) {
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
            let c = rgb565(CAT_COLORS[category(s.ship_type)]);
            let sel = s.mmsi == self.selected;
            let halo = if sel { SELECTED_HALO } else { HALO };
            if s.sog < 0.5 {
                let r = if sel { 5 } else { 3 };
                draw::square_r(cv.px, w, h, x as i32, y as i32, r + 1, halo);
                draw::square_r(cv.px, w, h, x as i32, y as i32, r, c);
            } else {
                let k = if sel { 1.5 } else { 1.0 };
                aa::arrow_scaled(cv.px, w, h, x, y, s.cog, k * 1.35, halo);
                aa::arrow_scaled(cv.px, w, h, x, y, s.cog, k, c);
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

    pub(super) fn draw_gear(&self, cv: &mut Canvas, cx: f32, cy: f32) {
        for k in 0..8 {
            let a = k as f32 * core::f32::consts::FRAC_PI_4;
            let (c, s) = (libm::cosf(a), libm::sinf(a));
            cv.line(cx + c * 7.0, cy + s * 7.0, cx + c * 11.0, cy + s * 11.0, 4.5, BLACK);
        }
        cv.circle(cx, cy, 8.5, BLACK);
        cv.circle(cx, cy, 3.5, COLORS.water);
    }
}
