//! The ship card: name as header, details on the left, QR code to VesselFinder on the right.
use core::fmt::Write;

use super::*;

impl App {
    pub(super) fn draw_card(&self, cv: &mut Canvas, s: &Ship) {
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
}
