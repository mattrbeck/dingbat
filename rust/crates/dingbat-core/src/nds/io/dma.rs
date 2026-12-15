//! Four DMA channels per CPU (0x40000B0 + 12n: SAD, DAD, CNT), all R/W on the
//! DS. ARM9: 21-bit count, 3-bit start mode (bits 27-29), fill words at
//! 0x40000E0. ARM7: GBA-style 2-bit start mode, GBA count and address limits
//! (GBATEK "DS DMA Transfers"). A block runs to completion when it triggers
//! (the geometry-FIFO and main-memory-display modes move a few words per
//! request) and stalls the owning CPU for its bus time. Transfers go through
//! the CPU's own bus, so they see what that CPU sees, except TCM.
//!
//! The generic functions take the machine and reach the channel set through
//! `B::dma(n)` and the IRQ controller through `B::irq(n)`; the channel pointer
//! `c` is re-reached after every bus call.

use crate::nds::*;

// Per block on the GBA slot and the ARM7: an estimate (Assumed, not measured).
pub const BURST_CYCLES: i64 = 4;

pub fn new_dma(is9: bool) -> Dma {
    Dma { is9, ..Dma::default() }
}

impl Dma {
    pub fn timing(&self, i: usize) -> DmaTiming {
        let c = self.ch[i].cnt;
        if self.is9 {
            DmaTiming::from_ord(((c >> 27) & 7) as isize).unwrap()
        } else {
            match (c >> 28) & 3 {
                0 => DmaTiming::Immediate,
                1 => DmaTiming::VBlank,
                2 => DmaTiming::Cart,
                _ => {
                    if i == 0 || i == 2 {
                        DmaTiming::Wifi
                    } else {
                        DmaTiming::GbaSlot
                    }
                }
            }
        }
    }

    pub fn count_of(&self, i: usize) -> u32 {
        let c = self.ch[i].cnt;
        let mut result: u32;
        if self.is9 {
            result = c & 0x1F_FFFF;
            if result == 0 {
                result = 0x20_0000;
            }
        } else {
            let m = if i == 3 { 0xFFFFu32 } else { 0x3FFFu32 };
            result = c & m;
            if result == 0 {
                result = m + 1;
            }
        }
        result
    }

    pub fn waiting(&self, t: DmaTiming) -> bool {
        for i in 0..4 {
            if self.ch[i].enabled && self.timing(i) == t {
                return true;
            }
        }
        false
    }
}

#[inline]
pub fn side_cycles(a: u32, word: bool) -> i64 {
    match a >> 24 {
        0x02 | 0x05 | 0x06 | 0x08 | 0x09 | 0x0A if word => 2,
        _ => 1,
    }
}

/// ARM9 bus cycles per unit: the reference's costs, pinned by our
/// tests/nds/src/disp_dmatime (docs/dev/oracles.md, unit_cycles9 row); GBATEK
/// only says main RAM reads overlap writes elsewhere. GBA-slot sides keep the
/// estimate. With the older estimate Golden Sun: Dark Dawn's title ran at 40
/// fps instead of 60.
#[inline]
pub fn unit_cycles9(src: u32, dst: u32, word: bool) -> i64 {
    let s = src >> 24;
    let t = dst >> 24;
    if (0x08u32..=0x0Au32).contains(&s) || (0x08u32..=0x0Au32).contains(&t) {
        return side_cycles(src, word) + side_cycles(dst, word);
    }
    if s == 0x02 && t == 0x02 {
        return if word { 18 } else { 16 };
    }
    if !word {
        return 2;
    }
    let r = if (0x05u32..=0x06u32).contains(&s) { 2i64 } else { 1i64 };
    let w = if t == 0x02 || (0x05u32..=0x06u32).contains(&t) { 2i64 } else { 1i64 };
    r + w
}

impl Nds {
    pub fn transfer_units<B: DmaBus>(&mut self, i: usize, units: u32) {
        let iu = i;
        let d = B::dma(self);
        let is9 = d.is9;
        let c = &mut d.ch[iu];
        let n_ = core::cmp::min(units, c.cur_count);
        let word = (c.cnt & (1u32 << 26)) != 0;
        let step = if word { 4u32 } else { 2u32 };
        let dst_ctl = (c.cnt >> 21) & 3;
        let src_ctl = (c.cnt >> 23) & 3;
        let unit_cost = if is9 {
            unit_cycles9(c.cur_src, c.cur_dst, word)
        } else {
            side_cycles(c.cur_src, word) + side_cycles(c.cur_dst, word)
        };
        d.dma_access = true;
        for _ in 0..n_ {
            if word {
                let dst = B::dma(self).ch[iu].cur_dst & !3u32;
                let src = B::dma(self).ch[iu].cur_src & !3u32;
                let val = B::read32(self, src);
                B::write32(self, dst, val);
            } else {
                let dst = B::dma(self).ch[iu].cur_dst & !1u32;
                let src = B::dma(self).ch[iu].cur_src & !1u32;
                let val = B::read16(self, src) as u16;
                B::write16(self, dst, val);
            }
            let c = &mut B::dma(self).ch[iu];
            match src_ctl {
                0 => c.cur_src += step,
                1 => c.cur_src -= step,
                _ => {}
            }
            match dst_ctl {
                0 | 3 => c.cur_dst += step,
                1 => c.cur_dst -= step,
                _ => {}
            }
        }
        let d = B::dma(self);
        d.dma_access = false;
        d.ch[iu].cur_count -= n_;
        let per_block = if !d.is9 {
            BURST_CYCLES
        } else if n_ > 1 {
            2i64
        } else {
            1i64
        };
        B::dma_stall(self, 2 * (per_block + n_ as i64 * unit_cost));
        let d = B::dma(self);
        if d.ch[iu].cur_count > 0 {
            return;
        }
        if (d.ch[iu].cnt & (1u32 << 30)) != 0 {
            B::irq(self).raise_bit(IrqSource::Dma0.ord() as usize + i);
        }
        let d = B::dma(self);
        let repeat = (d.ch[iu].cnt & (1u32 << 25)) != 0;
        if repeat && d.timing(i) != DmaTiming::Immediate {
            d.ch[iu].cur_count = d.count_of(i);
            if dst_ctl == 3 {
                d.ch[iu].cur_dst = d.ch[iu].dad;
            }
        } else {
            d.ch[iu].cnt &= !0x8000_0000u32;
            d.ch[iu].enabled = false;
        }
    }

    pub fn transfer<B: DmaBus>(&mut self, i: usize) {
        let units = B::dma(self).ch[i].cur_count;
        self.transfer_units::<B>(i, units);
    }

    pub fn trigger<B: DmaBus>(&mut self, t: DmaTiming) {
        for i in 0..4 {
            let d = B::dma(self);
            if d.ch[i].enabled && d.timing(i) == t {
                self.transfer::<B>(i);
            }
        }
    }
}

impl Dma {
    pub fn read_reg(&self, offset: u32) -> u32 {
        if offset >= 0xE0 {
            return if self.is9 { self.fill[((offset - 0xE0) >> 2) as usize] } else { 0 };
        }
        let i = ((offset - 0xB0) / 12) as usize;
        match (offset - 0xB0) % 12 {
            0 => self.ch[i].sad,
            4 => self.ch[i].dad,
            _ => self.ch[i].cnt,
        }
    }
}

impl Nds {
    pub fn write_reg<B: DmaBus>(&mut self, offset: u32, v: u32, mask: u32) {
        let d = B::dma(self);
        if offset >= 0xE0 {
            if d.is9 {
                let i = ((offset - 0xE0) >> 2) as usize;
                d.fill[i] = (d.fill[i] & !mask) | (v & mask);
            }
            return;
        }
        let i = ((offset - 0xB0) / 12) as usize;
        let iu = i;
        // ARM7 (GBA limits): SAD 27 bits on DMA0, DAD 27 bits on DMA0-2
        let src_mask = if !d.is9 && i == 0 { 0x07FF_FFFFu32 } else { 0x0FFF_FFFFu32 };
        let dst_mask = if !d.is9 && i < 3 { 0x07FF_FFFFu32 } else { 0x0FFF_FFFFu32 };
        match (offset - 0xB0) % 12 {
            0 => {
                let c = &mut d.ch[iu];
                c.sad = ((c.sad & !mask) | (v & mask)) & src_mask;
            }
            4 => {
                let c = &mut d.ch[iu];
                c.dad = ((c.dad & !mask) | (v & mask)) & dst_mask;
            }
            _ => {
                let was = d.ch[iu].enabled;
                {
                    let c = &mut d.ch[iu];
                    c.cnt = (c.cnt & !mask) | (v & mask);
                    c.enabled = (c.cnt & 0x8000_0000u32) != 0;
                }
                if d.ch[iu].enabled && !was {
                    d.ch[iu].cur_src = d.ch[iu].sad;
                    d.ch[iu].cur_dst = d.ch[iu].dad;
                    d.ch[iu].cur_count = d.count_of(i);
                    if d.timing(i) == DmaTiming::Immediate {
                        self.transfer::<B>(i);
                    }
                    // Burst modes (DmaTiming::GxFifo, DmaTiming::MainMemDisplay) and slot-1 are started by
                    // nds.rs when their source asks.
                }
            }
        }
    }
}
