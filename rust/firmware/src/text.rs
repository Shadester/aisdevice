//! Anti-aliased text: Montserrat (SIL OFL, `fonts/OFL.txt`) pre-rendered by build.rs at 14 px (the size LVGL's default font has in the C firmware), blended into
//! the RGB565 frame. No allocation and no font parsing on the device.
use aiscore::aa::blend;

pub struct Glyph {
    c: char,
    xmin: i32,
    ymin: i32,
    w: usize,
    h: usize,
    advance: f32,
    offset: usize,
}

pub struct FontData {
    weight: u8,
    size: u8,
    ascent: f32,
    glyphs: &'static [Glyph],
    bitmap: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/glyphs.rs"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular = 0,
}

/// Kept as a type so the UI code does not care where glyphs come from.
pub struct Fonts;

impl Fonts {
    pub fn new() -> Self {
        Fonts
    }

    fn font(w: Weight, size: u8) -> &'static FontData {
        FONTS.iter().find(|f| f.weight == w as u8 && f.size == size).unwrap_or(&FONTS[0])
    }

    fn glyph(f: &'static FontData, c: char) -> Option<&'static Glyph> {
        f.glyphs.iter().find(|g| g.c == c)
    }

    /// Width in px of `s` at `size`.
    pub fn width(&mut self, w: Weight, size: u8, s: &str) -> i32 {
        let f = Self::font(w, size);
        libm::ceilf(s.chars().filter_map(|c| Self::glyph(f, c)).map(|g| g.advance).sum::<f32>()) as i32
    }

    /// Draw `s` with its top (the font's ascent line) at `y`. Returns the width drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, px: &mut [u16], fw: i32, fh: i32, x: i32, y: i32, w: Weight, size: u8, color: u16, s: &str) -> i32 {
        let f = Self::font(w, size);
        let baseline = y + libm::roundf(f.ascent) as i32;
        let mut pen = x as f32;
        for c in s.chars() {
            let Some(g) = Self::glyph(f, c) else { continue };
            let gx = libm::roundf(pen) as i32 + g.xmin;
            let gy = baseline - g.h as i32 - g.ymin;
            for row in 0..g.h {
                let yy = gy + row as i32;
                if !(0..fh).contains(&yy) {
                    continue;
                }
                for col in 0..g.w {
                    let xx = gx + col as i32;
                    let a = f.bitmap[g.offset + row * g.w + col];
                    if a > 0 && (0..fw).contains(&xx) {
                        let p = &mut px[(yy * fw + xx) as usize];
                        *p = blend(*p, color, a);
                    }
                }
            }
            pen += g.advance;
        }
        libm::ceilf(pen) as i32 - x
    }
}
