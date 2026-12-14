//! Software rasterizer for the base map: even-odd scanline fill of the land polygons plus a 2 px shoreline, on a plain RGB565
//! buffer. It only runs when the view changes; ships are drawn on top by the UI.
use crate::coast::{PTS, RING_BBOX, RING_LEN};
use crate::region::COS_LAT;
use crate::view::View;

/// Polygon edge crossings kept per scanline; the per-row counter is a `u8`.
pub const MAX_CROSS: usize = 255;

#[derive(Clone, Copy)]
pub struct Colors {
    pub water: u16,
    pub land: u16,
    pub shore: u16,
}

/// Scratch space for [`coast`]: `h * MAX_CROSS` crossings and `h` counters, sized for the tallest screen.
pub struct Scratch<'a> {
    pub cross: &'a mut [i16],
    pub count: &'a mut [u8],
}

fn plot(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, c: u16) {
    if (x as u32) < w as u32 && (y as u32) < h as u32 {
        px[(y * w + x) as usize] = c;
    }
}

fn line(px: &mut [u16], w: i32, h: i32, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: u16) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        plot(px, w, h, x0, y0, c);
        plot(px, w, h, x0 + 1, y0, c); // 2 px wide
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

/// Render the coastline into `px` (`v.w * v.h` pixels).
pub fn coast(px: &mut [u16], v: &View, s: &mut Scratch, c: Colors) {
    let (w, h) = (v.w, v.h);
    px[..(w * h) as usize].fill(c.water);
    s.count[..h as usize].fill(0);
    // View extent in degrees (plus a few px of margin). A ring entirely outside it adds no visible pixels, and its scanline
    // crossings would only pair up at the clamped edges, so skipping it leaves the fill unchanged.
    let hy = ((v.h / 2 + 4) as f32) / v.scale;
    let hx = ((v.w / 2 + 4) as f32) / (v.scale * COS_LAT);
    let mut k = 0usize;
    for (r, &n) in RING_LEN.iter().enumerate() {
        let n = n as usize;
        let bb = &RING_BBOX[r]; // min lat, min lon, max lat, max lon
        if bb[2] < v.lat - hy || bb[0] > v.lat + hy || bb[3] < v.lon - hx || bb[1] > v.lon + hx {
            k += n;
            continue;
        }
        for i in 0..n {
            let a = &PTS[k + i];
            let b = &PTS[k + (i + 1) % n];
            let (x0, y0, x1, y1) = (v.x(a[1]), v.y(a[0]), v.x(b[1]), v.y(b[0]));
            let (hf, wf) = (h as f32, w as f32);
            if (y0 < 0.0 && y1 < 0.0) || (y0 >= hf && y1 >= hf) {
                continue;
            }
            if y0 != y1 {
                // record where this edge crosses each scanline it spans
                let (xa, ya, xb, yb) = if y0 > y1 { (x1, y1, x0, y0) } else { (x0, y0, x1, y1) };
                let ys = libm::ceilf(ya - 0.5).max(0.0) as i32;
                let ye = (libm::ceilf(yb - 0.5) - 1.0).min(hf - 1.0) as i32;
                let slope = (xb - xa) / (yb - ya);
                for y in ys..=ye {
                    let yu = y as usize;
                    if s.count[yu] as usize >= MAX_CROSS {
                        continue; // extra crossings dropped, raise the limit if the fill glitches
                    }
                    let x = xa + (y as f32 + 0.5 - ya) * slope;
                    s.cross[yu * MAX_CROSS + s.count[yu] as usize] = if x < -1.0 { -1 } else if x > wf { w as i16 } else { x as i16 };
                    s.count[yu] += 1;
                }
            }
            if !((x0 < 0.0 && x1 < 0.0) || (x0 >= wf && x1 >= wf)) {
                line(px, w, h, x0 as i32, y0 as i32, x1 as i32, y1 as i32, c.shore);
            }
        }
        k += n;
    }
    for y in 0..h as usize {
        let n = s.count[y] as usize;
        let cr = &mut s.cross[y * MAX_CROSS..y * MAX_CROSS + n];
        cr.sort_unstable();
        for pair in cr.chunks_exact(2) {
            for x in pair[0].max(0) as i32..(pair[1] as i32).min(w) {
                let p = &mut px[y * w as usize + x as usize];
                if *p == c.water {
                    *p = c.land; // keep already drawn outline pixels
                }
            }
        }
    }
}
