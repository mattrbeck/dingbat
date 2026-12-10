//! Port of `src/dingbat/gb/sgb.nim`: Super Game Boy command-packet receiver,
//! screen colorization, border. Active only when `gb.sgb.is_some()`.

use super::*;

pub const SGB_ATTR_W: isize = 20;
pub const SGB_ATTR_H: isize = 18;
pub const SGB_BORDER_W: isize = 256;
pub const SGB_BORDER_H: isize = 224;

// Bit 15 of a BGR555 word is unused, so the border image carries "opaque"
// there; SNES colour 0 is transparent.
pub const SGB_OPAQUE: u16 = 0x8000u16;

/// SGB flag 0x03 AND old licensee code 0x33.
pub fn sgb_unlocked(rom: &[u8]) -> bool {
    rom.len() > 0x14C && rom[0x0146] == 0x03u8 && rom[0x014B] == 0x33u8
}

pub fn new_sgb_state() -> SgbState {
    // prev_lines = 3: both select lines idle high after boot.
    let mut result = SgbState { players: 1, prev_lines: 3, ..Default::default() };
    // Power-on palettes: the DMG ramp until a game sends PAL*.
    for p in 0..4 {
        for c in 0..4 {
            result.pal[p * 4 + c] = DMG_COLORS[c];
        }
    }
    result.border = zeroed((SGB_BORDER_W * SGB_BORDER_H) as usize);
    result.frozen = zeroed((GB_WIDTH * GB_HEIGHT) as usize);
    result
}

// ==================== attribute helpers ====================

impl SgbState {
    #[inline]
    pub fn sgb_set_attr(&mut self, x: isize, y: isize, pal: u8) {
        if x >= 0 && x < SGB_ATTR_W && y >= 0 && y < SGB_ATTR_H {
            self.attr[(y * SGB_ATTR_W + x) as usize] = pal & 3;
        }
    }

    /// Copy Attribute File `n` (90 bytes: 18 lines x 5 bytes x 4 cells, MSB pair
    /// first) into the live attribute map.
    pub fn sgb_apply_atf(&mut self, n: isize) {
        if n < 0 || n > 44 {
            return;
        }
        let base = n * 90;
        for row in 0..SGB_ATTR_H {
            for b in 0..5 {
                let byt = self.atf[(base + row * 5 + b) as usize];
                for k in 0..4 {
                    let x = b * 4 + k;
                    self.attr[(row * SGB_ATTR_W + x) as usize] = (byt >> (6 - k * 2)) & 3;
                }
            }
        }
    }
}

// ==================== palette commands ====================

#[inline]
pub fn sgb_le16(p: &[u8], i: isize) -> u16 {
    (p[i as usize] as u16) | ((p[(i + 1) as usize] as u16) << 8)
}

impl SgbState {
    /// Colour 0 of every palette is the shared backdrop.
    #[inline]
    pub fn sgb_set_backdrop(&mut self, col: u16) {
        for p in 0..4 {
            self.pal[p * 4] = col;
        }
    }

    /// PAL01/23/03/12: palette `a` gets colours 0-3, palette `b` gets 1-3 and
    /// shares the colour 0 just written.
    pub fn sgb_cmd_pal(&mut self, p: &[u8], a: isize, b: isize) {
        let c0 = sgb_le16(p, 1) & 0x7FFF;
        self.sgb_set_backdrop(c0);
        for c in 1..=3 {
            self.pal[(a * 4 + c) as usize] = sgb_le16(p, 1 + c * 2) & 0x7FFF;
        }
        for c in 1..=3 {
            self.pal[(b * 4 + c) as usize] = sgb_le16(p, 7 + c * 2) & 0x7FFF;
        }
    }

    pub fn sgb_cmd_pal_set(&mut self, p: &[u8]) {
        for i in 0..4 {
            let id = (sgb_le16(p, 1 + i * 2) as isize) & 0x1FF;
            for c in 0..4 {
                self.pal[(i * 4 + c) as usize] = self.syspal[(id * 4 + c) as usize] & 0x7FFF;
            }
        }
        // The four palettes still share one colour 0 (the backdrop).
        let c0 = self.pal[0];
        self.sgb_set_backdrop(c0);
        let flags = p[9];
        if (flags & 0x80) != 0 {
            self.sgb_apply_atf((flags & 0x3F) as isize);
        }
        if (flags & 0x40) != 0 {
            self.mask = 0;
        }
    }

    // ==================== attribute commands ====================

    pub fn sgb_cmd_attr_blk(&mut self, d: &[u8]) {
        let n = core::cmp::min(d[1] as isize, 0x12);
        for i in 0..n {
            let o = (2 + i * 6) as usize;
            if o + 5 >= d.len() {
                break;
            }
            let ctrl = d[o] & 7;
            let pals = d[o + 1];
            let x1 = (d[o + 2] & 0x1F) as isize;
            let y1 = (d[o + 3] & 0x1F) as isize;
            let x2 = (d[o + 4] & 0x1F) as isize;
            let y2 = (d[o + 5] & 0x1F) as isize;
            let p_in = pals & 3;
            let p_line = (pals >> 2) & 3;
            let p_out = (pals >> 4) & 3;
            // Changing only the Inside or Outside changes the Surrounding line too.
            let do_in = (ctrl & 1) != 0;
            let do_line = (ctrl & 2) != 0;
            let do_out = (ctrl & 4) != 0;
            let line_pal = if do_line {
                p_line
            } else if do_in && !do_out {
                p_in
            } else if do_out && !do_in {
                p_out
            } else {
                p_line
            };
            let line_on = do_line || (do_in != do_out);
            for y in 0..SGB_ATTR_H {
                for x in 0..SGB_ATTR_W {
                    let on_edge =
                        ((x == x1 || x == x2) && y >= y1 && y <= y2) || ((y == y1 || y == y2) && x >= x1 && x <= x2);
                    if on_edge {
                        if line_on {
                            self.sgb_set_attr(x, y, line_pal);
                        }
                    } else if x > x1 && x < x2 && y > y1 && y < y2 {
                        if do_in {
                            self.sgb_set_attr(x, y, p_in);
                        }
                    } else {
                        if do_out {
                            self.sgb_set_attr(x, y, p_out);
                        }
                    }
                }
            }
        }
    }

    pub fn sgb_cmd_attr_lin(&mut self, d: &[u8]) {
        let n = core::cmp::min(d[1] as isize, 0x6E);
        for i in 0..n {
            let o = (2 + i) as usize;
            if o >= d.len() {
                break;
            }
            let v = d[o];
            let line = (v & 0x1F) as isize;
            let pal = (v >> 5) & 3;
            if (v & 0x80) != 0 {
                for x in 0..SGB_ATTR_W {
                    self.sgb_set_attr(x, line, pal);
                }
            } else {
                for y in 0..SGB_ATTR_H {
                    self.sgb_set_attr(line, y, pal);
                }
            }
        }
    }

    pub fn sgb_cmd_attr_div(&mut self, d: &[u8]) {
        let v = d[1];
        let p_lo = v & 3; // below / right of the line
        let p_hi = (v >> 2) & 3; // above / left
        let p_ln = (v >> 4) & 3;
        let horiz = (v & 0x40) != 0;
        let coord = (d[2] & 0x1F) as isize;
        for y in 0..SGB_ATTR_H {
            for x in 0..SGB_ATTR_W {
                let k = if horiz { y } else { x };
                self.sgb_set_attr(
                    x,
                    y,
                    if k < coord {
                        p_hi
                    } else if k == coord {
                        p_ln
                    } else {
                        p_lo
                    },
                );
            }
        }
    }

    pub fn sgb_cmd_attr_chr(&mut self, d: &[u8]) {
        let mut x = (d[1] & 0x1F) as isize;
        let mut y = (d[2] & 0x1F) as isize;
        let count = core::cmp::min(sgb_le16(d, 3) as isize, 360);
        let top_down = (d[5] & 1) != 0;
        for i in 0..count {
            let o = (6 + (i >> 2)) as usize;
            if o >= d.len() {
                break;
            }
            let pal = (d[o] >> (6 - (i & 3) * 2)) & 3;
            self.sgb_set_attr(x, y, pal);
            if top_down {
                y += 1;
                if y >= SGB_ATTR_H {
                    y = 0;
                    x += 1;
                    if x >= SGB_ATTR_W {
                        x = 0;
                    }
                }
            } else {
                x += 1;
                if x >= SGB_ATTR_W {
                    x = 0;
                    y += 1;
                    if y >= SGB_ATTR_H {
                        y = 0;
                    }
                }
            }
        }
    }

    // ==================== border ====================

    /// Decode the 32x28 SNES tilemap + 4bpp tiles into a 256x224 BGR555 image.
    /// Colour index 0 is transparent (SGB_OPAQUE clear).
    pub fn sgb_render_border(&mut self) {
        for i in 0..self.border.len() {
            self.border[i] = 0;
        }
        let mut opaque = false;
        for ty in 0..28isize {
            for tx in 0..32isize {
                let e = self.map[(ty * 32 + tx) as usize];
                let tile = (e & 0xFF) as isize;
                let pal = ((e >> 10) & 7) as isize;
                // Only palettes 4-6 exist for the border; 0-3 are the GB screen's.
                let pbase = (if pal >= 4 && pal <= 6 { pal - 4 } else { 0 }) * 16;
                let xflip = (e & 0x4000) != 0;
                let yflip = (e & 0x8000) != 0;
                let tbase = tile * 32;
                for row in 0..8isize {
                    let sr = if yflip { 7 - row } else { row };
                    let p0 = self.chr[(tbase + sr * 2) as usize];
                    let p1 = self.chr[(tbase + sr * 2 + 1) as usize];
                    let p2 = self.chr[(tbase + 16 + sr * 2) as usize];
                    let p3 = self.chr[(tbase + 16 + sr * 2 + 1) as usize];
                    let dst = (ty * 8 + row) * SGB_BORDER_W + tx * 8;
                    for col in 0..8isize {
                        let sc = if xflip { 7 - col } else { col };
                        let sh = 7 - sc;
                        let ci = (((p0 >> sh) & 1)
                            | (((p1 >> sh) & 1) << 1)
                            | (((p2 >> sh) & 1) << 2)
                            | (((p3 >> sh) & 1) << 3)) as isize;
                        if ci != 0 {
                            self.border[(dst + col) as usize] =
                                (self.border_pal[(pbase + ci) as usize] & 0x7FFF) | SGB_OPAQUE;
                            opaque = true;
                        }
                    }
                }
            }
        }
        // "Valid" = something to show.
        self.border_valid = opaque;
        self.border_gen += 1;
    }
}

// ==================== VRAM transfers ====================

impl Gb {
    /// Reconstruct the 4 KiB a real SGB reads from the video signal: each
    /// character $00-$FF through its BG map cell (SCX/SCY, LCDC.3) and LCDC.4.
    pub fn sgb_read_transfer(&mut self, dst: &mut [u8; 4096]) {
        let ppu = &self.ppu;
        let map_base: isize = if (ppu.lcd_control & 0x08u8) != 0 { 0x1C00 } else { 0x1800 };
        let signed_tiles = (ppu.lcd_control & 0x10u8) == 0;
        for n in 0..256isize {
            let cx = n % 20;
            let cy = n / 20;
            let mx = ((cx * 8 + ppu.scx as isize) >> 3) & 31;
            let my = ((cy * 8 + ppu.scy as isize) >> 3) & 31;
            let tn = ppu.vram[0][(map_base + my * 32 + mx) as usize];
            let tile_addr = if signed_tiles { 0x1000 + (tn as i8) as isize * 16 } else { tn as isize * 16 };
            for k in 0..16isize {
                dst[(n * 16 + k) as usize] = ppu.vram[0][((tile_addr + k) & 0x1FFF) as usize];
            }
        }
    }

    pub fn sgb_vram_transfer(&mut self, cmd: u8, arg: u8) {
        let mut buf = [0u8; 4096];
        self.sgb_read_transfer(&mut buf);
        // PORT: Nim binds `s` before the read; the read does not touch gb.sgb.
        let s = self.sgb.as_mut().unwrap();
        // PORT: dropped when defined(sgb_trace)
        match cmd {
            0x0B => {
                // PAL_TRN: 512 palettes x 4 colours
                for i in 0..2048 {
                    s.syspal[i] = (buf[i * 2] as u16) | ((buf[i * 2 + 1] as u16) << 8);
                }
            }
            0x15 => {
                // ATTR_TRN: 45 attribute files x 90 bytes
                for i in 0..4050 {
                    s.atf[i] = buf[i];
                }
            }
            0x13 => {
                // CHR_TRN: 128 tiles into the low or high half of border CHR RAM
                let base = ((arg as isize) & 1) * 4096;
                for i in 0..4096isize {
                    s.chr[(base + i) as usize] = buf[i as usize];
                }
                s.border_dirty = true;
            }
            0x14 => {
                // PCT_TRN: 32x28 (+1 hidden row) tilemap, then palettes 4-6
                for i in 0..32 * 28 {
                    s.map[i] = (buf[i * 2] as u16) | ((buf[i * 2 + 1] as u16) << 8);
                }
                for i in 0..48 {
                    s.border_pal[i] = (buf[0x800 + i * 2] as u16) | ((buf[0x801 + i * 2] as u16) << 8);
                }
                s.border_dirty = true;
            }
            _ => {}
        }
    }

    // ==================== command dispatch ====================

    // PORT: dropped when defined(sgb_trace) (SGB_CMD_NAMES and the packet log)

    pub fn sgb_execute(&mut self, d: &[u8]) {
        let cmd = d[0] >> 3;
        if self.sgb.as_ref().unwrap().packets_locked {
            return; // ICON_EN bit 2 latched
        }
        // The palettes and attribute map are mixer inputs: run a deferred mode-3
        // stretch with the ones in force before this.
        self.fifo_sync();
        match cmd {
            0x0E => {
                // ICON_EN
                if (d[1] & 0x04) != 0 {
                    self.sgb.as_mut().unwrap().packets_locked = true;
                }
            }
            0x00 => self.sgb.as_mut().unwrap().sgb_cmd_pal(d, 0, 1), // PAL01
            0x01 => self.sgb.as_mut().unwrap().sgb_cmd_pal(d, 2, 3), // PAL23
            0x02 => self.sgb.as_mut().unwrap().sgb_cmd_pal(d, 0, 3), // PAL03
            0x03 => self.sgb.as_mut().unwrap().sgb_cmd_pal(d, 1, 2), // PAL12
            0x04 => self.sgb.as_mut().unwrap().sgb_cmd_attr_blk(d),
            0x05 => self.sgb.as_mut().unwrap().sgb_cmd_attr_lin(d),
            0x06 => self.sgb.as_mut().unwrap().sgb_cmd_attr_div(d),
            0x07 => self.sgb.as_mut().unwrap().sgb_cmd_attr_chr(d),
            0x0A => self.sgb.as_mut().unwrap().sgb_cmd_pal_set(d),
            0x0B | 0x13 | 0x14 | 0x15 => self.sgb_vram_transfer(cmd, d[1]),
            0x11 => {
                // MLT_REQ: does NOT reset the joypad-ID counter, only ANDs it down.
                let s = self.sgb.as_mut().unwrap();
                let req = d[1] & 3;
                s.players = req + 1;
                if req == 2 {
                    s.cur_player = (s.cur_player + 1) & req;
                } else {
                    s.cur_player = s.cur_player & req;
                }
            }
            0x16 => {
                // ATTR_SET
                let s = self.sgb.as_mut().unwrap();
                s.sgb_apply_atf((d[1] & 0x3F) as isize);
                if (d[1] & 0x40) != 0 {
                    s.mask = 0;
                }
            }
            0x17 => self.sgb.as_mut().unwrap().mask = d[1] & 3, // MASK_EN
            _ => {}                                             // sound / SNES-CPU / SNES-UI commands
        }
    }

    // ==================== the P1 pulse receiver ====================

    /// P14 and P15 both low is the reset pulse; each low pulse on P14 sends a 0
    /// bit, on P15 a 1 bit, LSB first, 16 bytes then a stop bit. The bit is taken
    /// on the release back to both-high, only if that line went low from
    /// both-high (`pending`).
    pub fn sgb_p1_write(&mut self, val: u8) {
        let s = self.sgb.as_mut().unwrap();
        let cur = (val >> 4) & 3; // bit0 = P14 level, bit1 = P15 level
        let prev = s.prev_lines;
        s.prev_lines = cur;
        if cur == prev {
            return;
        }
        if cur == 0 {
            // Reset pulse: restarts the bit counter, drops any bit in flight.
            s.receiving = true;
            s.pending = false;
            s.bit_count = 0;
            for i in 0..16 {
                s.packet[i] = 0;
            }
            return;
        }
        // MLT_REQ rotation on P15 rising; not suppressed during a packet.
        if (prev & 2) == 0 && (cur & 2) != 0 {
            s.cur_player = (s.cur_player + 1) & (s.players - 1);
        }
        if prev == 3 {
            s.pending = true; // a line just left both-high: bit incoming
        }
        if cur != 3 {
            return; // still low, and `prev` will name which line
        }
        if !s.pending {
            return; // a release with no pulse behind it
        }
        s.pending = false;
        if !s.receiving {
            return;
        }
        if s.bit_count >= 128 {
            // The stop bit. Whatever it is, the packet is over.
            s.receiving = false;
            return;
        }
        if prev == 1 {
            // P15 was the line held low -> a 1 bit
            s.packet[(s.bit_count >> 3) as usize] = s.packet[(s.bit_count >> 3) as usize] | (1u8 << (s.bit_count & 7));
        }
        s.bit_count += 1;
        if s.bit_count < 128 {
            return;
        }
        // Packet complete.
        if s.pkt_index == 0 {
            s.pkt_total = (s.packet[0] & 7) as isize;
            if s.pkt_total == 0 {
                // length 0 is not a valid header
                s.receiving = false;
                return;
            }
        }
        if s.pkt_index < 7 {
            for i in 0..16 {
                s.group[(s.pkt_index * 16 + i) as usize] = s.packet[i as usize];
            }
        }
        s.pkt_index += 1;
        if s.pkt_index >= s.pkt_total {
            let group = s.group;
            self.sgb_execute(&group);
            let s = self.sgb.as_mut().unwrap();
            s.pkt_index = 0;
            s.pkt_total = 0;
        }
    }

    // ==================== per-frame ====================

    /// Runs at the frame boundary, after the PPU has pushed a frame.
    pub fn sgb_frame_end(&mut self) {
        let s = self.sgb.as_mut().unwrap();
        // PORT: dropped when defined(sgb_trace)
        if s.border_dirty {
            s.sgb_render_border();
            s.border_dirty = false;
        }
        match s.mask {
            0 => {
                // Not masked: remember this picture so a later MASK_EN 1 can freeze it.
                let n = s.frozen.len();
                s.frozen.copy_from_slice(&self.ppu.framebuffer[0..n]);
            }
            1 => {
                let n = s.frozen.len();
                self.ppu.framebuffer[0..n].copy_from_slice(&s.frozen);
            }
            2 => {
                for i in 0..self.ppu.framebuffer.len() {
                    self.ppu.framebuffer[i] = 0;
                }
            }
            _ => {
                let c = s.pal[0];
                for i in 0..self.ppu.framebuffer.len() {
                    self.ppu.framebuffer[i] = c;
                }
            }
        }
    }

    /// Gates the border surface, the output size and the UI.
    // PORT: Nim also tests `gb != nil`; a `&mut Gb` is never null.
    #[inline]
    pub fn sgb_active(&mut self) -> bool {
        self.sgb.is_some()
    }

    /// As above, and a border has been transferred.
    #[inline]
    pub fn sgb_has_border(&mut self) -> bool {
        self.sgb.is_some() && self.sgb.as_ref().unwrap().border_valid
    }

    #[inline]
    pub fn sgb_border_gen(&mut self) -> u32 {
        self.sgb.as_ref().unwrap().border_gen
    }

    /// The 256x224 border image, BGR555 with bit 15 = opaque.
    // PORT: Nim returns `ptr uint16` to element 0; here the slice.
    pub fn sgb_border_ptr(&mut self) -> &[u16] {
        &self.sgb.as_ref().unwrap().border
    }

    /// SGB colour 0 (all four palettes).
    #[inline]
    pub fn sgb_backdrop(&mut self) -> u16 {
        self.sgb.as_ref().unwrap().pal[0]
    }

    /// Wire the renderer's SGB hooks (the palette table and the attribute map).
    // PORT: the hooks are flags here (PORT_NOTES); the renderer reads the tables
    // through `gb.sgb`.
    pub fn sgb_attach(&mut self) {
        if self.sgb.is_none() {
            return;
        }
        self.ppu.sgb_pal = true;
        self.ppu.sgb_attr = true;
    }
}
