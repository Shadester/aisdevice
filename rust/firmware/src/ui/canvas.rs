//! Drawing primitives on the RGB565 frame, all anti-aliased.
use heapless::String;

use super::*;

/// The frame being drawn plus the fonts: everything is anti-aliased (`aiscore::aa`, `text`).
pub(super) struct Canvas<'a> {
    pub px: &'a mut [u16],
    pub w: i32,
    pub h: i32,
    pub fonts: &'a mut Fonts,
}

impl Canvas<'_> {
    pub(super) fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        aa::fill_rect(self.px, self.w, self.h, x, y, w, h, c);
    }
    pub(super) fn rrect(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, c: u16) {
        aa::fill_round_rect(self.px, self.w, self.h, x as f32, y as f32, w as f32, h as f32, r, c);
    }
    pub(super) fn circle(&mut self, cx: f32, cy: f32, r: f32, c: u16) {
        aa::fill_circle(self.px, self.w, self.h, cx, cy, r, c);
    }
    pub(super) fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: u16) {
        aa::line(self.px, self.w, self.h, x0, y0, x1, y1, width, c);
    }
    pub(super) fn text(&mut self, x: i32, y: i32, wt: Weight, size: u8, c: u16, s: &str) -> i32 {
        self.fonts.draw(self.px, self.w, self.h, x, y, wt, size, c, s)
    }
    pub(super) fn text_w(&mut self, wt: Weight, size: u8, s: &str) -> i32 {
        self.fonts.width(wt, size, s)
    }
    /// `s` cut with "..." so it fits in `max` px.
    pub(super) fn fit<const N: usize>(&mut self, wt: Weight, size: u8, s: &str, max: i32) -> String<N> {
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
    pub(super) fn button(&mut self, x: i32, y: i32, w: i32, h: i32, label: &str) {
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

