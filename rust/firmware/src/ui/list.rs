//! The ship list page (moving ships first) and the page header shared with the filter page.
use core::fmt::Write;

use super::*;

impl App {
    pub(super) fn draw_header(&self, cv: &mut Canvas, right: &str) {
        cv.fill(0, 0, self.w, 52, PAGE_BG);
        cv.button(4, 6, 92, 40, "back");
        if !right.is_empty() {
            let tw = cv.text_w(Weight::SemiBold, 16, right);
            cv.text(self.w - 12 - tw, 17, Weight::SemiBold, 16, INK, right);
        }
    }

    pub(super) fn draw_list(&self, cv: &mut Canvas) {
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
}
