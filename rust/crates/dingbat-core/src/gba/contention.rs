//! Renderer contention. During active display the renderer reads palette
//! RAM, VRAM and OAM on fixed dots of the line; a CPU or DMA access landing on
//! one waits until it lets go. Measured on an AGB SP with
//! tests/roms/payloads/contmap.s (one access at every dot of a line, per
//! memory, BG mode, layer set, fine scroll, blend and OBJ arrangement; cells in
//! tools/hwlink/r0-agb.json "contmap"); c2seq.s and c2code.s cover access
//! sequences and code run from VRAM. Dots are this core's (0 = VCOUNT changes;
//! the H-blank flag rises at 1007):
//!
//! - palette RAM: one read a pixel at 46 + 4x (x = 0..239), a second at
//!   48 + 4x under alpha blending; none in mode 3, in mode 5 only right of its
//!   160-pixel bitmap
//! - text BG n: per 8-pixel block from base = 31 + 32b + n - 4*(HOFS & 7): the
//!   map entry at base, tiles at base+4 and +20 (4bpp) or +4, +12, +20, +28
//!   (8bpp)
//! - affine BG2: 33 + 4n and 34 + 4n (n = 0..242), then 1005; affine BG3:
//!   31 + 4n and 32 + 4n (n = 0..243); bitmap BG2: 34 + 4n (n = 0..242), modes
//!   3-5 alike
//! - OBJ layer: OAM and OBJ VRAM by the OAM scan (below); it keeps going under
//!   forced blank
//!
//! BG VRAM, OBJ VRAM, palette RAM and OAM are held independently: the OBJ layer
//! never delays a BG VRAM access and the reverse. A 16-bit memory serves a word
//! as two halfwords, each waiting on its own dot (a VRAM word measured; palette
//! RAM's assumed alike); OAM, 32 bits wide, serves a word in one access. Code
//! fetched from these memories waits like data, a branch's refill included.

// Hot path: clippy's rewrites of these shapes cost GBA 2-2.7% more
// instructions retired (measured 2026-12-10), so they stay as tuned.
#![allow(
    clippy::assign_op_pattern,
    clippy::collapsible_match,
    clippy::manual_range_contains,
    clippy::manual_range_patterns
)]

use super::*;

pub const CONT_DOTS: isize = CONT_WORDS as isize * 32;

/// Nim `array[CONT_WORDS, uint32]`.
pub type ContMap = [u32; CONT_WORDS];

#[inline]
pub fn cont_clear(m: &mut ContMap) {
    m.fill(0);
}

#[inline]
pub fn cont_set(m: &mut ContMap, dot: isize) {
    if dot >= 0 && dot < CONT_DOTS {
        m[(dot >> 5) as usize] = m[(dot >> 5) as usize] | (1u32 << (dot & 31));
    }
}

#[inline]
pub fn cont_next_free(m: &ContMap, t: isize) -> isize {
    if t >= CONT_DOTS {
        return t;
    }
    let mut i = (t >> 5) as usize;
    let mut w = (!m[i]) & (0xFFFFFFFFu32 << (t & 31));
    while w == 0 {
        i += 1;
        if i >= CONT_WORDS {
            return CONT_DOTS;
        }
        w = !m[i];
    }
    ((i << 5) + w.trailing_zeros() as usize) as isize
}

/// A fine scroll starts the fetch 4 dots a pixel earlier. Blocks run while
/// their map read is due by 1003 (BG0's frame); a block's tile reads happen
/// only if its map read is due by 999. So fine scroll 0-4 fetches 31 blocks, 5
/// the 32nd's map entry alone, 6 and 7 all of it (contmap; BG1 and 8bpp alike).
pub fn cont_text_bg(m: &mut ContMap, n: isize, bpp8: bool, hofs: isize) {
    const TEXT_LAST_MAP: isize = 1003;
    const TEXT_LAST_TILES: isize = 999;
    let first = 31 + n - 4 * (hofs & 7);
    let mut b: isize = 0;
    loop {
        let base = first + 32 * b;
        if base - n > TEXT_LAST_MAP {
            break;
        }
        cont_set(m, base);
        if base - n <= TEXT_LAST_TILES {
            cont_set(m, base + 4);
            cont_set(m, base + 20);
            if bpp8 {
                cont_set(m, base + 12);
                cont_set(m, base + 28);
            }
        }
        b += 1;
    }
}

impl Gba {
    pub fn cont_build_bg(&mut self, key: u32) {
        cont_clear(&mut self.ppu.cont_bg);
        self.ppu.cont_bg_key = key;
        if (key & 0x80u32) != 0 {
            return;
        }
        let en = (self.ppu.dispcnt.0 >> 8) & 0xF;
        match self.ppu.dispcnt.bg_mode() {
            0 | 1 => {
                let texts = if self.ppu.dispcnt.bg_mode() == 0 { 4 } else { 2 };
                for n in 0..texts {
                    if bit(en, n) {
                        let bpp8 = self.ppu.bgcnt[n as usize].color_mode_8bpp();
                        let hofs = self.ppu.bghofs[n as usize].offset() as isize;
                        cont_text_bg(&mut self.ppu.cont_bg, n, bpp8, hofs);
                    }
                }
                if self.ppu.dispcnt.bg_mode() == 1 && bit(en, 2) {
                    for n in 0..243isize {
                        cont_set(&mut self.ppu.cont_bg, 33 + 4 * n);
                        cont_set(&mut self.ppu.cont_bg, 34 + 4 * n);
                    }
                    cont_set(&mut self.ppu.cont_bg, 1005);
                }
            }
            2 => {
                if bit(en, 2) {
                    for n in 0..243isize {
                        cont_set(&mut self.ppu.cont_bg, 33 + 4 * n);
                        cont_set(&mut self.ppu.cont_bg, 34 + 4 * n);
                    }
                    cont_set(&mut self.ppu.cont_bg, 1005);
                }
                if bit(en, 3) {
                    for n in 0..244isize {
                        cont_set(&mut self.ppu.cont_bg, 31 + 4 * n);
                        cont_set(&mut self.ppu.cont_bg, 32 + 4 * n);
                    }
                }
            }
            3 | 4 | 5 => {
                if bit(en, 2) {
                    for n in 0..243isize {
                        cont_set(&mut self.ppu.cont_bg, 34 + 4 * n);
                    }
                }
            }
            _ => {}
        }
    }

    #[inline]
    pub fn cont_bg_key_now(&self) -> u32 {
        let mut k = (self.ppu.dispcnt.0 & 0x0F87u16) as u32;
        if self.ppu.fb_hold > 0 {
            k = k | 0x80u32;
        }
        for n in 0..4usize {
            if self.ppu.bgcnt[n].color_mode_8bpp() {
                k = k | (1u32 << (16 + n));
            }
            k = k | (((self.ppu.bghofs[n].offset() as u32) & 7) << (20 + 3 * n));
        }
        k
    }

    /// Alpha blending with a second target reads a second palette entry a
    /// pixel (contmap; none with the effect off).
    #[inline]
    pub fn cont_pram_key_now(&self) -> u32 {
        let bld = self.ppu.bldcnt.0;
        let alpha = ((bld >> 6) & 3) == 1 && (bld & 0x3F00u16) != 0;
        ((self.ppu.dispcnt.0 & 0x0087u16) as u32)
            | (if alpha { 0x100u32 } else { 0u32 })
            | (if self.ppu.fb_hold > 0 { 0x80u32 } else { 0u32 })
    }

    pub fn cont_build_pram(&mut self, key: u32) {
        cont_clear(&mut self.ppu.cont_pram);
        self.ppu.cont_pram_key = key;
        if (key & 0x80u32) != 0 {
            return;
        }
        let mode = self.ppu.dispcnt.bg_mode();
        if mode == 3 {
            return;
        }
        for x in (if mode == 5 { 160isize } else { 0 })..=239 {
            cont_set(&mut self.ppu.cont_pram, 46 + 4 * x);
            if (key & 0x100u32) != 0 {
                cont_set(&mut self.ppu.cont_pram, 48 + 4 * x);
            }
        }
    }
}

// ---- the OBJ layer ----
//
// During line L the OBJ layer fetches line L+1 (lines 227 and 0-158), from dot
// 40 to 1272 (the next line's 40), or 1000 with H-Blank Interval Free; nothing
// it would do after that happens (contmap):
// - OAM scan: entry i's first word (attr0/1) at an even dot, 2 dots an entry,
//   from 40; an entry not on the line costs just that.
// - A sprite found at dot p: attr2 at W = p + 2. Regular: VRAM from W + 2, a
//   read every 2 dots, width/2 reads. Affine: the four parameters at W+2..W+8,
//   VRAM from W + 12, a read every 2 dots, one per drawn pixel.
// - Look-ahead: the next entry's first word is read as the sprite starts
//   (regular: its first VRAM read; affine: W + 10), then the scan waits for the
//   sprite's last VRAM read, L. If that entry is on the line its attr2 is read
//   at L and its VRAM starts at L + 2 (sprites back to back); if not, the scan
//   resumes with the entry after it at L.
// The scan reads live OAM; the renderer draws from its own latched view.

pub const OBJ_SCAN_START: isize = 40;

#[inline]
pub fn cont_obj_on_line(s: Sprite, target: isize) -> bool {
    if (s.attr0 & 0x0300u16) == 0x0200u16 {
        return false;
    }
    let g = obj_geometry(s);
    obj_row(g, target) < g.h
}

/// Nim `cont_obj_on_line(sp: ptr UncheckedArray[Sprite]; e, target)`.
#[inline]
pub fn cont_obj_on_line_oam(oam: &[u8], e: usize, target: isize) -> bool {
    cont_obj_on_line(sprite_at(oam, e), target)
}

impl Gba {
    pub fn cont_build_obj(&mut self, line: isize, key: i64) {
        cont_clear(&mut self.ppu.cont_objv);
        cont_clear(&mut self.ppu.cont_oam);
        self.ppu.cont_obj_key = key;
        // Forced blank stops the BG layers and palette reads, not the OBJ
        // layer (contmap, DISPCNT 0x1F80)
        if !bit(self.ppu.dispcnt.0, 12) {
            return;
        }
        if !(line == 227 || line < 159) {
            return;
        }
        let target = (line + 1) % 228;
        let limit: isize = if self.ppu.dispcnt.hblank_interval_free() { 1000 } else { 1272 };
        macro_rules! oam_at {
            ($t:expr) => {
                if $t < limit {
                    cont_set(&mut self.ppu.cont_oam, $t);
                }
            };
        }
        let mut p = OBJ_SCAN_START;
        let mut i: usize = 0;
        let mut done = false;
        while !done && i < 128 && p < limit {
            oam_at!(p);
            if !cont_obj_on_line_oam(&self.ppu.oam[..], i, target) {
                p += 2;
                i += 1;
                continue;
            }
            let mut e = i;
            let mut w = p + 2;
            loop {
                oam_at!(w);
                let s = sprite_at(&self.ppu.oam[..], e);
                let g = obj_geometry(s);
                let v: isize;
                let look: isize;
                let n: isize;
                if bit(s.attr0, 8) {
                    for j in 1..5isize {
                        oam_at!(w + 2 * j);
                    }
                    look = w + 10;
                    v = w + 12;
                    n = g.w;
                } else {
                    look = w + 2;
                    v = w + 2;
                    n = g.w >> 1;
                }
                for j in 0..core::cmp::max(n, 1) {
                    if v + 2 * j >= limit {
                        break;
                    }
                    cont_set(&mut self.ppu.cont_objv, v + 2 * j);
                }
                let last = v + 2 * (core::cmp::max(n, 1) - 1);
                if e == 127 {
                    done = true;
                    break;
                }
                oam_at!(look);
                if cont_obj_on_line_oam(&self.ppu.oam[..], e + 1, target) {
                    // its attr2 is read at `last` even when the limit cut this
                    // sprite short (OAM at 1002 with H-blank free), then nothing
                    if last >= limit {
                        if last < limit + 4 {
                            cont_set(&mut self.ppu.cont_oam, last);
                        }
                        done = true;
                        break;
                    }
                    e += 1;
                    w = last;
                } else {
                    p = last;
                    i = e + 2;
                    break;
                }
            }
        }
    }

    pub fn cont_obj_entry_moved(&mut self, e: usize, old0: u16, old1: u16) {
        if self.ppu.cont_obj_key < 0 {
            return;
        }
        let target = ((self.ppu.cont_obj_key >> 8) as isize + 1) % 228;
        if cont_obj_on_line_oam(&self.ppu.oam[..], e, target)
            || cont_obj_on_line(Sprite { attr0: old0, attr1: old1, ..Default::default() }, target)
        {
            self.ppu.cont_obj_key = -1;
        }
    }

    pub fn cont_obj_free(&mut self, want_oam: bool, line: isize, t: isize) -> isize {
        let mut l = line;
        let mut d = t;
        let mut base: isize = 0;
        while d >= 1232 {
            l = (l + 1) % 228;
            d -= 1232;
            base += 1232;
        }
        if d < OBJ_SCAN_START {
            l = (l + 227) % 228;
            d += 1232;
            base -= 1232;
        }
        for _hop in 0..3 {
            let key = ((l as i64) << 8) | (((self.ppu.dispcnt.0 >> 5) & 0xFF) as i64);
            if key != self.ppu.cont_obj_key {
                self.cont_build_obj(l, key);
            }
            let f =
                if want_oam { cont_next_free(&self.ppu.cont_oam, d) } else { cont_next_free(&self.ppu.cont_objv, d) };
            if f < 1232 + OBJ_SCAN_START {
                return base + f;
            }
            l = (l + 1) % 228;
            d = f - 1232;
            base += 1232;
        }
        base + d
    }

    pub fn contend_wait(&mut self, address: u32, is32: bool, cost: isize) -> isize {
        if address >= 0x10000000u32 {
            return 0;
        }
        let mut dot =
            (self.scheduler.cycles as i64 + (self.bus.cycles - cost) as i64 - self.ppu.line_start_cycle) as isize;
        let mut line = self.ppu.vcount as isize;
        // Whole lines in one step: a long DMA leaves `dot` many lines past the
        // line start, and stepping a line at a time made each access cost that many.
        if dot >= 1232 {
            let k = dot / 1232;
            dot -= k * 1232;
            line = if line <= 227 { (line + k) % 228 } else { line + k };
        }
        if dot < 0 {
            return 0;
        }
        self.contend_wait_at(address, is32, line, dot)
    }

    pub fn contend_wait_at(&mut self, address: u32, is32: bool, line: isize, dot: isize) -> isize {
        let mut result: isize = 0;
        let page = bits_range(address, 24, 27) as isize;
        let mut obj = page == 7;
        if page == 6 {
            let mut a = address & 0x1FFFFu32;
            if a > 0x17FFFu32 {
                a -= 0x8000u32;
            }
            obj = a >= (if self.ppu.dispcnt.bg_mode() >= 3 { 0x14000u32 } else { 0x10000u32 });
        }
        let halves = if is32 && page != 7 { 2 } else { 1 };
        let mut t = dot;
        if obj {
            for _h in 0..halves {
                let f = self.cont_obj_free(page == 7, line, t);
                result += f - t;
                t = f + 1;
            }
            return result;
        }
        if line >= 160 {
            return 0;
        }
        if self.ppu.cont_regs_stale {
            self.ppu.cont_regs_stale = false;
            let pk = self.cont_pram_key_now();
            if pk != self.ppu.cont_pram_key {
                self.cont_build_pram(pk);
            }
            let bk = self.cont_bg_key_now();
            if bk != self.ppu.cont_bg_key {
                self.cont_build_bg(bk);
            }
        }
        if page == 5 {
            for _h in 0..halves {
                let f = cont_next_free(&self.ppu.cont_pram, t);
                result += f - t;
                t = f + 1;
            }
        } else {
            for _h in 0..halves {
                let f = cont_next_free(&self.ppu.cont_bg, t);
                result += f - t;
                t = f + 1;
            }
        }
        result
    }

    #[inline(never)]
    pub fn contend_slow(&mut self, address: u32, is32: bool, cost: isize) -> isize {
        cost + self.contend_wait(address, is32, 0)
    }
}
