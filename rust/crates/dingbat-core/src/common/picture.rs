//! The LCD panel colour models, and the pictures a front end makes from a
//! GB/GBA framebuffer (BGR555) outside its shader: colour tables, RGBA8888
//! copies, the ambient-glow grid.
//!
//! The models match the present shaders:
//!  - GBA: linearize with gamma 4.0, mix channels, re-gamma with 2.2.
//!  - GB/GBC: Pokefan531's "GBC-Color" model: gamma 2.2, luminance 0.94,
//!    channel-mix matrix, re-gamma.

use crate::gb;

/// Float min and max by plain comparison, not f64::min's NaN handling.
#[inline]
fn fmin(a: f64, b: f64) -> f64 {
    if a <= b { a } else { b }
}
#[inline]
fn fmax(a: f64, b: f64) -> f64 {
    if b <= a { a } else { b }
}

/// 8-bit RGB of a BGR555 colour on the GBA panel, or the GBC one with
/// `cgb`; without `correct`, a straight 5->8 bit.
pub fn lcd_rgb(px: u16, correct: bool, cgb: bool) -> [u8; 3] {
    let r5 = (px & 0x1F) as f64 / 31.0;
    let g5 = ((px >> 5) & 0x1F) as f64 / 31.0;
    let b5 = ((px >> 10) & 0x1F) as f64 / 31.0;
    let mut out = [0u8; 3];
    if !correct {
        for (o, v) in out.iter_mut().zip([r5, g5, b5]) {
            *o = (v * 255.0).round() as u8;
        }
    } else if cgb {
        const LUM: f64 = 0.94;
        let r = r5.powf(2.2) * LUM;
        let g = g5.powf(2.2) * LUM;
        let b = b5.powf(2.2) * LUM;
        let mixed =
            [0.82 * r + 0.240 * g - 0.060 * b, 0.125 * r + 0.665 * g + 0.210 * b, 0.195 * r + 0.075 * g + 0.730 * b];
        for (o, m) in out.iter_mut().zip(mixed) {
            *o = fmin(255.0, (fmax(0.0, fmin(1.0, m)).powf(1.0 / 2.2) * 255.0).round()) as u8;
        }
    } else {
        let r = r5.powf(4.0);
        let g = g5.powf(4.0);
        let b = b5.powf(4.0);
        let mixed = [
            (0.0 * b + 50.0 * g + 240.0 * r) / 255.0,
            (30.0 * b + 230.0 * g + 10.0 * r) / 255.0,
            (220.0 * b + 10.0 * g + 50.0 * r) / 255.0,
        ];
        for (o, m) in out.iter_mut().zip(mixed) {
            *o = fmin(255.0, (m.powf(1.0 / 2.2) * 255.0).round()) as u8;
        }
    }
    out
}

/// Both panels' BGR555 -> RGBA8888 (R first in memory) tables, 0x8000
/// entries each.
pub fn build_color_luts(gba: &mut [u32], gbc: &mut [u32], correct: bool) {
    for i in 0..0x8000usize {
        let [r, g, b] = lcd_rgb(i as u16, correct, false);
        gba[i] = 0xFF000000 | (b as u32) << 16 | (g as u32) << 8 | r as u32;
        let [r, g, b] = lcd_rgb(i as u16, correct, true);
        gbc[i] = 0xFF000000 | (b as u32) << 16 | (g as u32) << 8 | r as u32;
    }
}

/// `fb` through `lut` into `out`, one RGBA8888 pixel each.
pub fn lut_to_rgba(out: &mut Vec<u32>, fb: &[u16], lut: &[u32]) {
    let n = fb.len();
    if out.len() != n {
        out.resize(n, 0);
    }
    for i in 0..n {
        out[i] = lut[(fb[i] & 0x7FFF) as usize];
    }
}

/// Straight 5->8 bit: border art and the backdrop are SNES output and the
/// shader does not correct them either.
#[inline(always)]
fn unpack(v: u16) -> u32 {
    let r = (v & 0x1F) as u32;
    let g = ((v >> 5) & 0x1F) as u32;
    let b = ((v >> 10) & 0x1F) as u32;
    0xFF000000u32 | ((b * 255 / 31) << 16) | ((g * 255 / 31) << 8) | (r * 255 / 31)
}

/// What the glow samples: a game's framebuffer, inside the SGB border when
/// it shows one.
pub struct GlowSource<'a> {
    pub fb: &'a [u16],
    pub w: isize,
    pub h: isize,
    pub lut: &'a [u32],
    /// The 256x224 border (bit 15 = opaque) and the backdrop around the game.
    pub border: Option<(&'a [u16], u16)>,
    /// The chosen GB shade palette, colours 0-3, already in display space.
    pub shades: Option<[u32; 4]>,
}

/// Point-samples the presented picture into a gw x gh RGBA8888 grid, one
/// sample per cell.
pub fn glow_sample(out: &mut Vec<u32>, gw: isize, gh: isize, src: &GlowSource) {
    if out.len() as isize != gw * gh {
        out.resize((gw * gh) as usize, 0);
    }
    let (game_w, game_h, fb, lut) = (src.w, src.h, src.fb, src.lut);
    let (bp, backdrop) = src.border.unwrap_or((&[], 0));
    let border = src.border.is_some();
    let bw = gb::SGB_BORDER_W as isize;
    let bh = gb::SGB_BORDER_H as isize;
    let out_w = if border { bw } else { game_w };
    let out_h = if border { bh } else { game_h };
    let off_x = if border { (bw - game_w) / 2 } else { 0 };
    let off_y = if border { (bh - game_h) / 2 } else { 0 };
    for y in 0..gh {
        let oy = ((2 * y + 1) * out_h) / (2 * gh);
        for x in 0..gw {
            let ox = ((2 * x + 1) * out_w) / (2 * gw);
            let px: u32;
            if border && (bp[(oy * bw + ox) as usize] & 0x8000) != 0 {
                px = unpack(bp[(oy * bw + ox) as usize] & 0x7FFF);
            } else {
                let gx = ox - off_x;
                let gy = oy - off_y;
                if gx >= 0 && gx < game_w && gy >= 0 && gy < game_h {
                    let raw = fb[(gy * game_w + gx) as usize] & 0x7FFF;
                    // A chosen shade palette bypasses the panel model, as in
                    // the shader.
                    px = match src.shades {
                        Some(p) => match gb::dmg_shade(raw) {
                            s @ 0..=3 => p[s as usize],
                            _ => lut[raw as usize],
                        },
                        None => lut[raw as usize],
                    };
                } else {
                    px = unpack(backdrop);
                }
            }
            out[(y * gw + x) as usize] = px;
        }
    }
}
