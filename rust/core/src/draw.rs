//! Tiny drawing helpers on a plain RGB565 buffer: ship markers. Pure, host-tested.

/// 0xRRGGBB to RGB565.
pub const fn rgb565(hex: u32) -> u16 {
    let (r, g, b) = ((hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff);
    (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
}

fn put(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, c: u16) {
    if (x as u32) < w as u32 && (y as u32) < h as u32 {
        px[(y * w + x) as usize] = c;
    }
}

/// A ship that is not moving: 7x7 square centred on (x, y).
pub fn square(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, c: u16) {
    for dy in -3..=3 {
        for dx in -3..=3 {
            put(px, w, h, x + dx, y + dy, c);
        }
    }
}

/// A moving ship: triangle pointing along the course over ground (degrees, 0 = north, clockwise).
pub fn arrow(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, cog_deg: f32, c: u16) {
    const LOCAL: [[f32; 2]; 3] = [[0.0, -9.0], [5.0, 6.0], [-5.0, 6.0]];
    let th = cog_deg * core::f32::consts::PI / 180.0;
    let (sn, cs) = (libm::sinf(th), libm::cosf(th));
    let mut p = [[0.0f32; 2]; 3];
    for (q, l) in p.iter_mut().zip(LOCAL) {
        *q = [x as f32 + l[0] * cs - l[1] * sn, y as f32 + l[0] * sn + l[1] * cs];
    }
    let edge = |a: [f32; 2], b: [f32; 2], px: f32, py: f32| (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0]);
    let area = edge(p[0], p[1], p[2][0], p[2][1]);
    let (x0, x1) = (libm::floorf(p.iter().map(|q| q[0]).fold(f32::MAX, f32::min)) as i32, libm::ceilf(p.iter().map(|q| q[0]).fold(f32::MIN, f32::max)) as i32);
    let (y0, y1) = (libm::floorf(p.iter().map(|q| q[1]).fold(f32::MAX, f32::min)) as i32, libm::ceilf(p.iter().map(|q| q[1]).fold(f32::MIN, f32::max)) as i32);
    for py in y0..=y1 {
        for pxl in x0..=x1 {
            let (fx, fy) = (pxl as f32 + 0.5, py as f32 + 0.5);
            let w0 = edge(p[1], p[2], fx, fy) / area;
            let w1 = edge(p[2], p[0], fx, fy) / area;
            let w2 = edge(p[0], p[1], fx, fy) / area;
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                put(px, w, h, pxl, py, c);
            }
        }
    }
}
