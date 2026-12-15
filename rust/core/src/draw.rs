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
    square_r(px, w, h, x, y, 3, c);
}

/// Square of side `2 * r + 1` centred on (x, y).
pub fn square_r(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, r: i32, c: u16) {
    for dy in -r..=r {
        for dx in -r..=r {
            put(px, w, h, x + dx, y + dy, c);
        }
    }
}
