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
        // same geometry as the C firmware's LVGL card: 6 px padding, 16 px lines, text 140 px wide, QR 140 px plus a 4 px quiet border
        let (qr_px, pad, text_w, lh) = (140, 6, 140, 16);
        // QR to the ship's VesselFinder details page (needs an IMO); ships without one fall back to the map on the MMSI
        let mut url: String<64> = String::new();
        if s.imo != 0 {
            let _ = write!(url, "https://www.vesselfinder.com/vessels/details/{}", s.imo);
        } else {
            let _ = write!(url, "https://www.vesselfinder.com/?mmsi={}", s.mmsi);
        }
        // Same code as the C card (LVGL's lv_qrcode): error correction M, the smallest version that fits, as many pixels per module as fit 140 px
        let mut temp = [0u8; Version::new(10).buffer_len()];
        let mut out = [0u8; Version::new(10).buffer_len()];
        let min_v = (1..=10u8).find(|&v| QrCode::encode_text(&url, &mut temp, &mut out, QrCodeEcc::Medium, Version::new(v), Version::new(v), None, false).is_ok());
        let qr = min_v.and_then(|v| QrCode::encode_text(&url, &mut temp, &mut out, QrCodeEcc::Medium, Version::new(v), Version::new(v), None, true).ok());
        let n = qr.as_ref().map_or(0, |q| q.size());
        let scale = if n > 0 { qr_px / n } else { 0 };
        let card_w = pad + text_w + 8 + qr_px + 8 + pad;
        // the name is a one-line header over the full width; the details (left) and the QR (right, 4 px white border) sit below it
        // the QR's white border is the card's own white, so only the modules take height: the card is as tall as the C one
        let (text_h, qr_h) = (lines.len() as i32 * lh, n * scale);
        let body_h = text_h.max(qr_h);
        let card_h = pad + lh + body_h + pad;
        let (x0, y0) = (4, self.h - card_h - 4);
        cv.rrect(x0, y0, card_w, card_h, 10.0, WHITE);
        let name: &str = if s.name.is_empty() { "(no name yet)" } else { &s.name };
        let name: String<40> = cv.fit(Weight::Regular, 14, name, card_w - 2 * pad);
        cv.text(x0 + pad, y0 + pad, Weight::Regular, 14, BLACK, &name);
        let body_y = y0 + pad + lh;
        // details and QR are both bottom-aligned in the body, so their lower edges line up
        let text_y = body_y + body_h - text_h;
        for (i, l) in lines.iter().enumerate() {
            let l: String<40> = cv.fit(Weight::Regular, 14, l, text_w);
            cv.text(x0 + pad, text_y + i as i32 * lh, Weight::Regular, 14, INK, &l);
        }
        if let Some(qr) = qr {
            let (qx, qy) = (x0 + card_w - pad - 4 - (qr_px + n * scale) / 2, body_y + body_h - qr_h);
            for my in 0..n {
                for mx in 0..n {
                    if qr.get_module(mx, my) {
                        cv.fill(qx + mx * scale, qy + my * scale, scale, scale, BLACK);
                    }
                }
            }
        }
    }
}
