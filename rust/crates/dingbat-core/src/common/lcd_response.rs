//! Port of `src/dingbat/common/lcd_response.nim`: a per-pixel model of how a
//! Game Boy panel settles. Derivation: docs/dev/lcd_response.md.
//!
//! lut[state8 * 32 + target5] = (next_state8 << 8) | displayed8, with state8
//! the settled code in 5.3 fixed point.

nim_enum! {
    pub enum LcdPanel {
        lpOff,
        lpDmg, // DMG / MGB reflective STN: slowest, most asymmetric
        lpCgb, // Game Boy Color reflective TFT
        lpAgb, // AGB-001 reflective TFT, the smeary one
        lpAgs, // AGS-101 backlit TFT, close to no ghosting
    }
}
pub use LcdPanel::*;

/// Nim's `$` on LcdPanel (the enum's string values).
// PORT: Nim enum members carry string values; this is `$p`.
pub fn lcd_panel_str(p: LcdPanel) -> &'static str {
    match p {
        lpOff => "off",
        lpDmg => "dmg",
        lpCgb => "cgb",
        lpAgb => "agb",
        lpAgs => "ags",
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct PanelSpec {
    // Times in milliseconds (comparable with panel datasheets).
    pub tau_drive: f64,
    pub drive_knee: f64,
    pub tau_relax: f64,
    pub gamma: f64,
}

#[derive(Clone, Default, Debug)]
pub struct LcdResponse {
    pub panel: LcdPanel,
    pub disp_gamma: f64,
    pub lut: Vec<u16>,
    pub state: Vec<u32>,
    pub outbuf: Vec<u16>,
    pub prev: Vec<u16>,
    pub calm: Vec<bool>,
}

// Both cores run at ~59.73 Hz (70224 dots / 4194304 Hz)
const FRAME_MS: f64 = 16.742;

// Panel parameters are a fit; constraints in lcd_response.nim.
const SPECS: [PanelSpec; 5] = [
    // lpOff — never consulted
    PanelSpec { tau_drive: 0.0, drive_knee: 0.0, tau_relax: 0.0, gamma: 2.2 },
    // lpDmg
    PanelSpec { tau_drive: 12.0, drive_knee: 2.0, tau_relax: 61.0, gamma: 2.2 },
    // lpCgb
    PanelSpec { tau_drive: 6.0, drive_knee: 1.5, tau_relax: 24.0, gamma: 2.2 },
    // lpAgb
    PanelSpec { tau_drive: 12.0, drive_knee: 1.5, tau_relax: 32.0, gamma: 2.2 },
    // lpAgs
    PanelSpec { tau_drive: 3.5, drive_knee: 1.0, tau_relax: 12.0, gamma: 2.2 },
];

const STATE_MAX: i32 = 248; // 31 * 8: the settled state of a full-scale code
const CHUNK: isize = 32; // pixels apply() skips together when nothing moves

/// Nim's `clamp` on floats: `if x < a: a elif x > b: b else: x`.
#[inline]
fn clampf(x: f64, a: f64, b: f64) -> f64 {
    if x < a {
        a
    } else if x > b {
        b
    } else {
        x
    }
}

/// Precompute the (state, target) -> (next state, displayed) table. `gamma`
/// is the code->photon exponent of the whole chain downstream.
pub fn build_lut(p: LcdPanel, gamma: f64) -> Vec<u16> {
    let s = SPECS[p as usize];
    // Into frame units: the model advances exactly one frame per call.
    let tau_drive = s.tau_drive / FRAME_MS;
    let tau_relax = s.tau_relax / FRAME_MS;
    let inv_g = 1.0 / gamma;
    let mut result = vec![0u16; 256 * 32];
    for st in 0..=255isize {
        let s_code = clampf(st as f64 / 8.0, 0.0, 31.0); // 5.3 fixed point -> 0..31
        let ls = (s_code / 31.0).powf(gamma); // cell transmittance now
        for tg in 0..=31isize {
            let lt = (tg as f64 / 31.0).powf(gamma); // transmittance asked for
            let tau = if lt < ls { tau_drive * (1.0 + s.drive_knee * lt) } else { tau_relax };
            let a = 1.0 - (-1.0 / tau).exp();
            let l_end = ls + a * (lt - ls);
            // Mean transmittance across the frame (closed form for an exponential)
            let l_avg = lt + (ls - lt) * tau * a;
            let mut nxt = (clampf(l_end, 0.0, 1.0).powf(inv_g) * 31.0 * 8.0).round() as i32;
            // Round to 5 bits here and pre-shift (see lcd_response.nim).
            let dsp = ((clampf(l_avg, 0.0, 1.0).powf(inv_g) * 31.0).round() as i32).clamp(0i32, 31i32) << 3;
            nxt = nxt.clamp(0i32, STATE_MAX);
            // Never stall short of the target (a zero step would leave a permanent ghost)
            let goal = tg as i32 * 8;
            if nxt == st as i32 && nxt != goal {
                nxt += if goal > nxt { 1i32 } else { -1i32 };
            }
            result[(st * 32 + tg) as usize] = ((nxt << 8) | dsp) as u16;
        }
    }
    result
}

impl LcdResponse {
    /// Select the panel (or lpOff); a rebuild drops the cell state.
    /// `display_gamma` 0 keeps the spec's 2.2 (Nim default 0.0).
    pub fn set_panel(&mut self, p: LcdPanel, display_gamma: f64) {
        let g = if display_gamma > 0.0 { display_gamma } else { SPECS[p as usize].gamma };
        if self.panel == p && self.disp_gamma == g && (p == lpOff || self.lut.len() > 0) {
            return;
        }
        self.panel = p;
        self.disp_gamma = g;
        self.state.truncate(0);
        if p == lpOff {
            self.lut.truncate(0);
            self.outbuf.truncate(0);
        } else {
            self.lut = build_lut(p, g);
        }
    }

    /// Drop the cell state so the next frame seeds the cells directly.
    pub fn reset(&mut self) {
        self.state.truncate(0);
    }

    #[inline]
    pub fn active(&self) -> bool {
        self.panel != lpOff
    }
}

/// Packed cell state of a pixel already settled on `c` (code * 8 per channel).
#[inline]
fn settled(c: u16) -> u32 {
    ((c & 31) as u32) << 3 | (((c >> 5) & 31) as u32) << 11 | (((c >> 10) & 31) as u32) << 19
}

impl LcdResponse {
    /// Advance every cell one frame toward this frame's pixels and return what to
    /// display; with the model off this is the core's own framebuffer.
    // PORT: `fb` is a slice of at least `pixels` elements instead of a raw pointer.
    pub fn apply<'a>(&'a mut self, fb: &'a [u16], pixels: isize) -> &'a [u16] {
        if self.panel == lpOff || self.lut.len() == 0 {
            return fb;
        }
        let n = pixels as usize;
        if self.outbuf.len() != n {
            self.outbuf.resize(n, 0);
        }
        let chunks = pixels / CHUNK;
        if self.state.len() != n {
            // First frame after a reset: the cells start settled, nothing ghosts in.
            self.state.resize(n, 0);
            for i in 0..n {
                self.state[i] = settled(fb[i]);
            }
            self.prev.resize(n, 0);
            self.calm.resize(chunks as usize, false);
            for k in 0..chunks as usize {
                self.calm[k] = false;
            }
        }
        let lut = &self.lut;
        let st = &mut self.state;
        let outb = &mut self.outbuf;
        // PORT: the Nim `cell` template, as a macro over the same locals.
        macro_rules! cell {
            ($i:expr, $calm:ident) => {{
                let i = $i;
                let c = fb[i];
                let s = st[i];
                // Settled and asked to stay: skip the lookups.
                if s == settled(c) {
                    outb[i] = c & 0x7FFF;
                } else {
                    let er = lut[(((s & 0xFF) as usize) << 5) | (c & 31) as usize];
                    let eg = lut[((((s >> 8) & 0xFF) as usize) << 5) | ((c >> 5) & 31) as usize];
                    let eb = lut[((((s >> 16) & 0xFF) as usize) << 5) | ((c >> 10) & 31) as usize];
                    let ns = (er >> 8) as u32 | (((eg >> 8) as u32) << 8) | (((eb >> 8) as u32) << 16);
                    st[i] = ns;
                    outb[i] = ((er & 0xFF) >> 3) | (((eg & 0xFF) >> 3) << 5) | (((eb & 0xFF) >> 3) << 10);
                    $calm = $calm && ns == settled(c);
                }
            }};
        }
        // A chunk whose cells all ended settled last frame, fed the same pixels
        // again, would only rewrite the output it already holds.
        let prev = &mut self.prev;
        let calm_v = &mut self.calm;
        let chunk = CHUNK as usize;
        for k in 0..chunks as usize {
            let base = k * chunk;
            if calm_v[k] {
                // PORT: Nim compares 8 u64 words; comparing the u16 slices is the same test.
                let same = fb[base..base + chunk] == prev[base..base + chunk];
                if same {
                    continue;
                }
            }
            let mut calm = true;
            for i in base..base + chunk {
                cell!(i, calm);
            }
            prev[base..base + chunk].copy_from_slice(&fb[base..base + chunk]);
            calm_v[k] = calm;
        }
        let mut spare = true;
        for i in chunks as usize * chunk..n {
            cell!(i, spare);
        }
        &self.outbuf
    }
}

/// The panel follows the machine (see lcd_response.nim). Nim default sgb = false.
pub fn resolve(on: bool, gba: bool, cgb: bool, sgb: bool) -> LcdPanel {
    if !on {
        lpOff
    } else if sgb {
        lpOff
    } else if gba {
        lpAgb
    } else if cgb {
        lpCgb
    } else {
        lpDmg
    }
}

/// Tolerant parse for config files: `auto` and the panel names are all ON.
pub fn parse_enabled(s: &str) -> bool {
    match s {
        "auto" | "on" | "true" | "yes" | "dmg" | "cgb" | "gbc" | "agb" | "agb001" | "gba" | "ags" | "ags101" | "sp" => {
            true
        }
        _ => false,
    }
}

/// Drive a panel by name for harnesses. Nim default sgb = false.
pub fn parse_panel(s: &str, gba: bool, cgb: bool, sgb: bool) -> LcdPanel {
    match s {
        "dmg" => lpDmg,
        "cgb" | "gbc" => lpCgb,
        "agb" | "agb001" | "gba" => lpAgb,
        "ags" | "ags101" | "sp" => lpAgs,
        _ => resolve(parse_enabled(s), gba, cgb, sgb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = 16;

    fn rgb(r: u16, g: u16, b: u16) -> u16 {
        r | (g << 5) | (b << 10)
    }

    impl LcdResponse {
        fn push(&mut self, c: u16) -> u16 {
            let f = [c; N];
            self.apply(&f, N as isize)[0]
        }
    }

    #[test]
    fn static_frames_are_exact_and_transitions_finish() {
        for panel in [lpDmg, lpCgb, lpAgb, lpAgs] {
            let mut r = LcdResponse::default();
            r.set_panel(panel, 0.0);
            for code in 0..=31u16 {
                let c = rgb(code, code, code);
                r.push(c);
                for _ in 0..8 {
                    assert_eq!(r.push(c), c);
                }
                r.reset();
            }
            for a in 0..=31u16 {
                for b in 0..=31u16 {
                    if a == b {
                        continue;
                    }
                    r.reset();
                    r.push(rgb(a, a, a));
                    let mut n = 0;
                    while n < 400 && r.push(rgb(b, b, b)) != rgb(b, b, b) {
                        n += 1;
                    }
                    assert!(n <= 120, "{panel:?} {a}->{b} took {n}");
                }
            }
        }
    }

    #[test]
    fn off_hands_back_the_framebuffer() {
        let mut r = LcdResponse::default();
        r.set_panel(lpOff, 0.0);
        assert!(!r.active());
        let f = [rgb(9, 9, 9); N];
        let p = r.apply(&f, N as isize);
        assert!(core::ptr::eq(p.as_ptr(), f.as_ptr()));
    }

    #[test]
    fn panel_ordering() {
        let settle = |panel| {
            let mut r = LcdResponse::default();
            r.set_panel(panel, 0.0);
            r.push(0);
            let mut n = 0;
            while n < 400 && r.push(rgb(31, 31, 31)) != rgb(31, 31, 31) {
                n += 1;
            }
            n
        };
        let (d, c, a, s) = (settle(lpDmg), settle(lpCgb), settle(lpAgb), settle(lpAgs));
        assert!(d > a && a > c && c > s, "{d} {a} {c} {s}");
    }
}
