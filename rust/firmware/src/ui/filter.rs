//! The filter page: one switch per ship category plus moving-only.
use core::fmt::Write;

use super::*;

impl App {
    pub(super) fn draw_filter(&self, cv: &mut Canvas) {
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
            // legend: the marker colour of this category on the map
            let tx = if row < CATS {
                cv.circle(24.0, (y + 21) as f32, 7.5, rgb565(CAT_COLORS[row]));
                38
            } else {
                14
            };
            cv.text(tx, y + 12, Weight::Regular, 16, INK, &label);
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
