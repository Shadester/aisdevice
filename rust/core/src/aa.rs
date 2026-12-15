//! Anti-aliased shapes on a plain RGB565 buffer: each pixel gets the shape's coverage (0..1, from a signed distance) and is
//! blended with what is already there. Pure, host-tested.

/// Blend `src` over `dst` (RGB565) with alpha 0..=255.
pub fn blend(dst: u16, src: u16, a: u8) -> u16 {
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let (a, ia) = (a as u32, 255 - a as u32);
    let ch = |v: u16, shift: u32, mask: u32| ((v as u32) >> shift) & mask;
    let mix = |s: u32, d: u32| (s * a + d * ia + 127) / 255;
    let r = mix(ch(src, 11, 31), ch(dst, 11, 31));
    let g = mix(ch(src, 5, 63), ch(dst, 5, 63));
    let b = mix(ch(src, 0, 31), ch(dst, 0, 31));
    ((r << 11) | (g << 5) | b) as u16
}

/// Coverage of a pixel whose centre is `d` px inside a shape edge (negative = outside): a 1 px wide ramp.
fn coverage(d: f32) -> u8 {
    ((d + 0.5).clamp(0.0, 1.0) * 255.0) as u8
}

fn put(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, c: u16, a: u8) {
    if a > 0 && (x as u32) < w as u32 && (y as u32) < h as u32 {
        let p = &mut px[(y * w + x) as usize];
        *p = blend(*p, c, a);
    }
}

/// Visit every pixel of the box (x0..x1, y0..y1) clipped to the buffer, with its centre coordinates.
fn each(w: i32, h: i32, x0: f32, y0: f32, x1: f32, y1: f32, mut f: impl FnMut(i32, i32, f32, f32)) {
    let (xa, xb) = ((libm::floorf(x0) as i32).max(0), (libm::ceilf(x1) as i32).min(w - 1));
    let (ya, yb) = ((libm::floorf(y0) as i32).max(0), (libm::ceilf(y1) as i32).min(h - 1));
    for y in ya..=yb {
        for x in xa..=xb {
            f(x, y, x as f32 + 0.5, y as f32 + 0.5);
        }
    }
}

pub fn fill_rect(px: &mut [u16], w: i32, h: i32, x: i32, y: i32, rw: i32, rh: i32, c: u16) {
    for yy in y.max(0)..(y + rh).min(h) {
        let row = (yy * w) as usize;
        px[row + x.max(0) as usize..row + (x + rw).min(w).max(0) as usize].fill(c);
    }
}

/// Fill pixels `x0..=x1` of row `y` (clipped) with full colour or one constant coverage.
fn span(px: &mut [u16], w: i32, h: i32, y: i32, x0: i32, x1: i32, c: u16, a: u8) {
    let (x0, x1) = (x0.max(0), x1.min(w - 1));
    if y < 0 || y >= h || x0 > x1 || a == 0 {
        return;
    }
    let row = &mut px[(y * w + x0) as usize..=(y * w + x1) as usize];
    if a == 255 {
        row.fill(c);
    } else {
        row.iter_mut().for_each(|p| *p = blend(*p, c, a));
    }
}

/// Anti-aliased filled circle. Each row fills its solid middle as a run and only runs the distance test on the rim.
pub fn fill_circle(px: &mut [u16], w: i32, h: i32, cx: f32, cy: f32, r: f32, c: u16) {
    let lo = (r - 1.0).max(0.0);
    let (ya, yb) = (libm::floorf(cy - r - 1.0) as i32, libm::ceilf(cy + r + 1.0) as i32);
    let (xa, xb) = (libm::floorf(cx - r - 1.0) as i32, libm::ceilf(cx + r + 1.0) as i32);
    for y in ya.max(0)..=yb.min(h - 1) {
        let fy = y as f32 + 0.5;
        let dy2 = (fy - cy) * (fy - cy);
        let hw = if dy2 < lo * lo { libm::sqrtf(lo * lo - dy2) } else { -1.0 };
        // solid pixels: centre within hw of cx; none when hw < 0
        let (s0, s1) = if hw < 0.0 { (xb + 1, xb) } else { (libm::ceilf(cx - hw - 0.5) as i32, libm::floorf(cx + hw - 0.5) as i32) };
        span(px, w, h, y, s0, s1, c, 255);
        for x in (xa..s0.min(xb + 1)).chain((s1 + 1).max(xa)..=xb) {
            let d = r - libm::sqrtf((x as f32 + 0.5 - cx) * (x as f32 + 0.5 - cx) + dy2);
            put(px, w, h, x, y, c, coverage(d));
        }
    }
}

/// Rounded rectangle with its top-left corner at (x, y). Per row, the part between the corner arcs has constant coverage
/// and is filled as a run; the distance test only runs on the left and right ends.
pub fn fill_round_rect(px: &mut [u16], w: i32, h: i32, x: f32, y: f32, rw: f32, rh: f32, radius: f32, c: u16) {
    let r = radius.min(rw / 2.0).min(rh / 2.0);
    let (cx, cy, hx, hy) = (x + rw / 2.0, y + rh / 2.0, rw / 2.0 - r, rh / 2.0 - r);
    let (ya, yb) = (libm::floorf(y - 1.0) as i32, libm::ceilf(y + rh + 1.0) as i32);
    let (xa, xb) = (libm::floorf(x - 1.0) as i32, libm::ceilf(x + rw + 1.0) as i32);
    // pixels whose centre is strictly inside (cx - hx, cx + hx) have the same coverage all along a row
    let (i0, i1) = if r >= 1.0 { (libm::floorf(cx - hx - 0.5) as i32 + 1, libm::ceilf(cx + hx - 0.5) as i32 - 1) } else { (xb + 1, xb) };
    let (i0, i1) = if i0 > i1 { (xb + 1, xb) } else { (i0.max(xa), i1.min(xb)) };
    for py in ya.max(0)..=yb.min(h - 1) {
        let fy = py as f32 + 0.5;
        let qy = (fy - cy).abs() - hy;
        span(px, w, h, py, i0, i1, c, if qy < 0.0 { 255 } else { coverage(r - qy) });
        for pxl in (xa..i0).chain((i1 + 1)..=xb) {
            let fx = pxl as f32 + 0.5;
            // signed distance to a rounded box, positive inside
            let qx = (fx - cx).abs() - hx;
            let (ox, oy) = (qx.max(0.0), qy.max(0.0));
            let outside = if ox == 0.0 { oy } else if oy == 0.0 { ox } else { libm::sqrtf(ox * ox + oy * oy) };
            put(px, w, h, pxl, py, c, coverage(r - (outside + qx.max(qy).min(0.0))));
        }
    }
}

/// A straight line `width` px thick with round ends.
pub fn line(px: &mut [u16], w: i32, h: i32, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: u16) {
    let r = width / 2.0;
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len2 = (dx * dx + dy * dy).max(1e-6);
    each(w, h, x0.min(x1) - r - 1.0, y0.min(y1) - r - 1.0, x0.max(x1) + r + 1.0, y0.max(y1) + r + 1.0, |x, y, fx, fy| {
        let mut t = ((fx - x0) * dx + (fy - y0) * dy) / len2;
        if t < 0.0 {
            t = 0.0;
        } else if t > 1.0 {
            t = 1.0;
        }
        let (ex, ey) = (fx - (x0 + t * dx), fy - (y0 + t * dy));
        let d2 = ex * ex + ey * ey;
        // square root only on the edge ramp
        let (lo, hi) = ((r - 0.5).max(0.0), r + 0.5);
        let a = if d2 <= lo * lo { 255 } else if d2 >= hi * hi { 0 } else { coverage(r - libm::sqrtf(d2)) };
        put(px, w, h, x, y, c, a);
    });
}

pub fn fill_triangle(px: &mut [u16], w: i32, h: i32, p: [(f32, f32); 3], c: u16) {
    // make the winding counter-clockwise in screen coordinates so every edge distance is positive inside
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
    let p = if area < 0.0 { [p[0], p[2], p[1]] } else { p };
    let edges: [(f32, f32, f32); 3] = core::array::from_fn(|i| {
        let (a, b) = (p[i], p[(i + 1) % 3]);
        let (nx, ny) = (-(b.1 - a.1), b.0 - a.0); // inward normal for this winding
        let n = libm::sqrtf(nx * nx + ny * ny).max(1e-6);
        (nx / n, ny / n, -(nx * a.0 + ny * a.1) / n)
    });
    let (minx, maxx) = (p.iter().map(|q| q.0).fold(f32::MAX, f32::min), p.iter().map(|q| q.0).fold(f32::MIN, f32::max));
    let (miny, maxy) = (p.iter().map(|q| q.1).fold(f32::MAX, f32::min), p.iter().map(|q| q.1).fold(f32::MIN, f32::max));
    each(w, h, minx - 1.0, miny - 1.0, maxx + 1.0, maxy + 1.0, |x, y, fx, fy| {
        let d = edges.iter().map(|e| e.0 * fx + e.1 * fy + e.2).fold(f32::MAX, f32::min);
        put(px, w, h, x, y, c, coverage(d));
    });
}

/// Ship marker for a moving ship: triangle pointing along the course over ground (deg, 0 = north, clockwise).
pub fn arrow(px: &mut [u16], w: i32, h: i32, x: f32, y: f32, cog_deg: f32, c: u16) {
    arrow_scaled(px, w, h, x, y, cog_deg, 1.0, c);
}

/// [`arrow`] grown by `scale` around its centre: draw it larger in another colour first to get an outline.
pub fn arrow_scaled(px: &mut [u16], w: i32, h: i32, x: f32, y: f32, cog_deg: f32, scale: f32, c: u16) {
    const LOCAL: [(f32, f32); 3] = [(0.0, -9.0), (5.0, 6.0), (-5.0, 6.0)];
    let local = LOCAL.map(|(lx, ly)| (lx * scale, (ly - 1.0) * scale + 1.0));
    let th = cog_deg * core::f32::consts::PI / 180.0;
    let (sn, cs) = (libm::sinf(th), libm::cosf(th));
    let p = local.map(|(lx, ly)| (x + lx * cs - ly * sn, y + lx * sn + ly * cs));
    fill_triangle(px, w, h, p, c);
}
