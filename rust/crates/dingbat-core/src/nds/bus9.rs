//! Port of src/dingbat/nds/bus9.nim (one namespace with nds.nim's includes).

use crate::nds::cpu::{arm_fixed, exec_arm_k, exec_thumb_k, thumb_fixed};
use crate::nds::timing::{
    BRANCH9, FILL_BIOS, FILL_MAIN, IC_ONE, NO_ADDR, PERM_PRIV_R, PERM_PRIV_W, PERM_USER_R, PERM_USER_W, WBUF_WRITE,
};
use crate::nds::*;
use crate::nds::{boot::*, bus7::*, nds::*};
use core::cmp::max;

// `armv5(Arm9Bus)` is `<Arm9Bus as ArmBus>::ARMV5` (true), below.
// PORT: forward declarations not ported.
// PORT: dropped when defined(ndsdebug): dbg_dma_stall, dbg_gx_stall.

// --- I/O ---------------------------------------------------------------

pub fn gx_write(n: &mut Nds, o: u32, v: u32, mask: u32) {
    gpu3d::write_reg(&mut n.gpu3d, &mut n.gpu.vram, &mut n.irq9, &mut n.sched, o, v, mask);
    let t = n.gpu3d.stall_until;
    if t > n.arm9.cycles {
        n.arm9.cycles = t;
        n.arm7.cycles = max(n.arm7.cycles, t);
    }
    if !n.dma9.dma_access && o >= 0x400 {
        gx_service(n, o < 0x600);
    }
}

pub fn write_vcount(n: &mut Nds, v: u32) {
    let v = (v & 0x1FF) as isize;
    if (202..=212).contains(&n.gpu.vcount) && (202..=212).contains(&v) {
        n.vcount_write = v;
    }
}

#[inline(always)]
pub fn sync9(n: &mut Nds) {
    if !n.dma9.dma_access {
        n.sched.now = n.arm9.cycles;
    }
}

#[inline]
pub fn io9_steady(o: u32) -> bool {
    match o {
        0x000..=0x05C
        | 0x064..=0x06C
        | 0x0B0..=0x0EC
        | 0x130
        | 0x180
        | 0x184
        | 0x1A4
        | 0x204
        | 0x208..=0x214
        | 0x240..=0x248
        | 0x300
        | 0x304
        | 0x1000..=0x106C => true,
        _ => false,
    }
}

pub fn io9_read(n: &mut Nds, a: u32) -> u32 {
    let o = a & 0x00FF_FFFCu32;
    if (a & 0x00F0_0000u32) == 0x0010_0000u32 {
        match a & 0x00FF_FFFCu32 {
            0x10_0000 => return ipc::recv(&mut n.ipc, &mut n.irq9, &mut n.irq7, true),
            0x10_0010 => {
                return if n.cart.owner_arm7 {
                    0u32
                } else {
                    cart::read_data(&mut n.cart, &mut n.irq9, &mut n.irq7, &mut n.sched)
                };
            }
            _ => return 0,
        }
    }
    match o {
        0x000 => engine2d::read_reg(&mut n.gpu.engine_a, o),
        0x004 => (gpu::dispstat_read(&n.gpu, &n.gpu.stat9) as u32) | ((n.gpu.vcount as u32) << 16),
        0x008..=0x05C | 0x064..=0x06C => {
            if o == 0x060 {
                gpu3d::read_reg(&mut n.gpu3d, &mut n.sched, o)
            } else {
                engine2d::read_reg(&mut n.gpu.engine_a, o)
            }
        }
        0x060 => gpu3d::read_reg(&mut n.gpu3d, &mut n.sched, o),
        0x0B0..=0x0EC => dma::read_reg(&mut n.dma9, o),
        0x100..=0x10C => timers::read_reg(&mut n.timers9, &mut n.sched, o),
        0x130 => (input::keyinput(&mut n.input) as u32) | ((n.input.keycnt9 as u32) << 16),
        0x180 => ipc::read_sync(&mut n.ipc, true),
        0x184 => ipc::read_fifocnt(&mut n.ipc, true),
        0x1A0..=0x1B8 => {
            if n.cart.owner_arm7 {
                0u32
            } else {
                cart::read_reg(&mut n.cart, &mut n.sched, o)
            }
        }
        0x204 => n.exmemcnt as u32,
        0x208 | 0x210 | 0x214 => irq::read_reg(&n.irq9, o),
        0x240 => {
            (n.gpu.vram.cnt[vbA as usize] as u32)
                | ((n.gpu.vram.cnt[vbB as usize] as u32) << 8)
                | ((n.gpu.vram.cnt[vbC as usize] as u32) << 16)
                | ((n.gpu.vram.cnt[vbD as usize] as u32) << 24)
        }
        0x244 => {
            (n.gpu.vram.cnt[vbE as usize] as u32)
                | ((n.gpu.vram.cnt[vbF as usize] as u32) << 8)
                | ((n.gpu.vram.cnt[vbG as usize] as u32) << 16)
                | ((n.wramcnt as u32) << 24)
        }
        0x248 => (n.gpu.vram.cnt[vbH as usize] as u32) | ((n.gpu.vram.cnt[vbI as usize] as u32) << 8),
        0x280..=0x2BC => divsqrt::read_reg(&mut n.divsqrt, &mut n.sched, o),
        0x300 => n.postflg9 as u32,
        0x304 => n.gpu.powcnt1 as u32,
        0x320..=0x6A0 => gpu3d::read_reg(&mut n.gpu3d, &mut n.sched, o),
        0x1000..=0x106C => engine2d::read_reg(&mut n.gpu.engine_b, o - 0x1000),
        0x4000..=0x4FFC => 0, // DSi SCFG/NDMA block: absent on a DS (runtimes probe it)
        _ => {
            note_unmapped(n, "arm9 io", a, false);
            0
        }
    }
}

pub fn io9_write(n: &mut Nds, a: u32, v: u32, mask: u32) {
    let o = a & 0x00FF_FFFCu32;
    // A unit switched off in POWCNT1 leaves its ports read-only.
    let pw = n.gpu.powcnt1;
    match o {
        0x008..=0x05C => {
            if (pw & 2) != 0 {
                engine2d::write_reg(&mut n.gpu.engine_a, o, v, mask);
            }
        }
        0x320..=0x3FC => {
            if (pw & 4) != 0 {
                gx_write(n, o, v, mask);
            }
        }
        0x400..=0x6A0 => {
            if (pw & 8) != 0 {
                gx_write(n, o, v, mask);
            }
        }
        0x1008..=0x105C => {
            if (pw & 0x200) != 0 {
                engine2d::write_reg(&mut n.gpu.engine_b, o - 0x1000, v, mask);
            }
        }
        0x000 | 0x064..=0x06C => engine2d::write_reg(&mut n.gpu.engine_a, o, v, mask),
        0x004 => {
            gpu::dispstat_write(&mut n.gpu.stat9, v as u16, mask as u16);
            if (mask & 0xFFFF_0000u32) != 0 {
                write_vcount(n, v >> 16);
            }
        }
        0x060 => gpu3d::write_reg(&mut n.gpu3d, &mut n.gpu.vram, &mut n.irq9, &mut n.sched, o, v, mask),
        0x0B0..=0x0EC => {
            let mut was = [false; 4];
            for i in 0..=3usize {
                was[i] = n.dma9.ch[i].enabled;
            }
            dma::write_reg::<Dma9Bus>(n, o, v, mask);
            // a channel (re)started mid-frame waits for the next frame in mode 4
            for i in 0..=3usize {
                if n.dma9.ch[i].enabled && !was[i] {
                    n.mmem_armed[i] = false;
                }
            }
            gx_service(n, false);
        }
        0x100..=0x10C => timers::write_reg(&mut n.timers9, &mut n.sched, o, v, mask),
        0x130 => {
            if (mask & 0xFFFF_0000u32) != 0 {
                n.input.keycnt9 = (v >> 16) as u16;
                let k = n.input.keycnt9;
                input::check_keypad_irq(&mut n.input, k, &mut n.irq9);
            }
        }
        0x180 => ipc::write_sync(&mut n.ipc, &mut n.irq9, &mut n.irq7, true, v, mask),
        0x184 => ipc::write_fifocnt(&mut n.ipc, &mut n.irq9, &mut n.irq7, true, v, mask),
        0x188 => ipc::send(&mut n.ipc, &mut n.irq9, &mut n.irq7, true, v),
        0x1A0..=0x1B8 => {
            if !n.cart.owner_arm7 {
                let pc = n.arm9.cur_pc;
                cart::write_reg(&mut n.cart, &mut n.irq9, &mut n.irq7, &mut n.sched, o, v, mask, pc, false);
            }
        }
        0x204 => {
            if (mask & 0xFFFF) != 0 {
                // bits 8-10 and 12 read zero, bit 13 reads set; writes to bit
                // 14 are ignored and it stays set from boot
                let m = (mask as u16) & 0x88FFu16;
                n.exmemcnt = (n.exmemcnt & !m) | ((v as u16) & m) | 0x2000;
                n.cart.owner_arm7 = (n.exmemcnt & 0x800) != 0;
                n.slot9_t = timing::slot_timing(n.exmemcnt);
            }
        }
        0x208 | 0x210 | 0x214 => {
            irq::write_reg(&mut n.irq9, o, v, mask);
            if o == 0x214 {
                gpu3d::update_irq(&mut n.gpu3d, &mut n.irq9, &mut n.sched); // IF.21 is level-triggered
            }
        }
        0x240 | 0x244 | 0x248 => {
            for i in 0..=3u32 {
                if ((mask >> (8 * i)) & 0xFF) != 0 {
                    let b = ((v >> (8 * i)) & 0xFF) as u8;
                    let idx = (o - 0x240) as isize + i as isize;
                    match idx {
                        0..=6 => vram::write_cnt(&mut n.gpu.vram, VramBank::from_ord(idx).unwrap(), b),
                        7 => {
                            n.wramcnt = b & 3;
                            fetch_paths_off(n);
                        }
                        8 => vram::write_cnt(&mut n.gpu.vram, vbH, b),
                        9 => vram::write_cnt(&mut n.gpu.vram, vbI, b),
                        _ => {}
                    }
                }
            }
        }
        0x280..=0x2BC => divsqrt::write_reg(&mut n.divsqrt, &mut n.sched, o, v, mask),
        0x300 => {
            if (mask & 0xFF) != 0 {
                n.postflg9 = (n.postflg9 & 1) | ((v & 3) as u8);
            }
        }
        0x304 => {
            if (mask & 0xFFFF) != 0 {
                gpu::write_powcnt1(&mut n.gpu, v as u16);
            }
        }
        0x1000..=0x1004 | 0x1060..=0x106C => engine2d::write_reg(&mut n.gpu.engine_b, o - 0x1000, v, mask),
        _ => note_unmapped(n, "arm9 io", a, true),
    }
}

// --- Memory ------------------------------------------------------------

#[inline]
pub fn pal_oam_on(n: &Nds, a: u32) -> bool {
    (n.gpu.powcnt1 & (if (a & 0x400) == 0 { 2u16 } else { 0x200u16 })) != 0
}

#[inline(always)]
pub fn in_itcm(n: &Nds, a: u32, write: bool) -> bool {
    n.cp15.itcm_enabled && a < n.cp15.itcm_size && !n.dma9.dma_access && (write || !n.cp15.itcm_load_mode)
}

#[inline(always)]
pub fn in_dtcm(n: &Nds, a: u32, write: bool) -> bool {
    n.cp15.dtcm_enabled
        && a >= n.cp15.dtcm_base
        && a - n.cp15.dtcm_base < n.cp15.dtcm_size
        && !n.dma9.dma_access
        && (write || !n.cp15.dtcm_load_mode)
}

#[inline]
pub fn shared_wram9(n: &Nds, a: u32, ok: &mut bool) -> isize {
    *ok = true;
    match n.wramcnt {
        0 => (a & 0x7FFF) as isize,
        1 => 0x4000 + (a & 0x3FFF) as isize,
        2 => (a & 0x3FFF) as isize,
        _ => {
            *ok = false;
            0
        }
    }
}

// The bytes of a `[u16]` (palette, OAM) as the little-endian host sees them.
#[inline(always)]
fn u16s_byte(p: &[u16], i: usize) -> u32 {
    ((p[i >> 1] >> ((i & 1) * 8)) & 0xFF) as u32
}
#[inline(always)]
fn u16s_get<const width: isize>(p: &[u16], i: usize) -> u32 {
    if width == 32 {
        u16s_byte(p, i) | (u16s_byte(p, i + 1) << 8) | (u16s_byte(p, i + 2) << 16) | (u16s_byte(p, i + 3) << 24)
    } else if width == 16 {
        u16s_byte(p, i) | (u16s_byte(p, i + 1) << 8)
    } else {
        u16s_byte(p, i)
    }
}
#[inline(always)]
fn u16s_set_byte(p: &mut [u16], i: usize, b: u8) {
    let sh = (i & 1) * 8;
    p[i >> 1] = (p[i >> 1] & !(0xFFu16 << sh)) | ((b as u16) << sh);
}
#[inline(always)]
fn u16s_put<const width: isize>(p: &mut [u16], i: usize, v: u32) {
    u16s_set_byte(p, i, v as u8);
    if width >= 16 {
        u16s_set_byte(p, i + 1, (v >> 8) as u8);
    }
    if width == 32 {
        u16s_set_byte(p, i + 2, (v >> 16) as u8);
        u16s_set_byte(p, i + 3, (v >> 24) as u8);
    }
}

// --- ARM9 data cache contents (timing.nim DcLine) ------------------------

#[inline(always)]
pub fn dc_through(n: &Nds, a: u32) -> bool {
    !n.dma9.dma_access && n.tm.dc_on && timing::data_cachable(&n.tm, a)
}

#[inline(always)]
pub fn dc_hit(n: &Nds, a: u32, slot: isize) -> bool {
    dc_through(n, a) && n.tm.dline[slot as usize].tag1 == (a >> 5) + 1
}

#[inline(always)]
pub fn dc_slot1(n: &Nds, line: isize) -> isize {
    (n.tm.slot_of[line as usize] & 0xFF) as isize
}

#[inline(always)]
pub fn dc_apart(n: &Nds, i: isize) -> bool {
    n.tm.page_apart[(i >> 12) as usize] != 0
        && dc_slot1(n, i >> 5) != 0
        && n.tm.dline[(dc_slot1(n, i >> 5) - 1) as usize].shadowed
}

// --- ARM9 instruction cache contents (timing.nim IcLine) ------------------

#[inline(never)]
pub fn ic_keep(n: &mut Nds, line: isize) {
    let s = timing::set_slots(&n.tm.icache, line as u32);
    for i in s..s + 4 {
        let iu = i as usize;
        if n.tm.iline[iu].line1 == (line + 1) as u32 && !n.tm.iline[iu].kept {
            let slot = dc_slot1(n, line) - 1;
            if slot >= 0 && n.tm.dline[slot as usize].shadowed {
                let ram = n.tm.dline[slot as usize].ram; // memory's side
                n.tm.iline[iu].code = ram;
            } else {
                let b = (line * 32) as usize;
                n.tm.iline[iu].code.copy_from_slice(&n.main_ram[b..b + 32]);
            }
            n.tm.iline[iu].kept = true;
            page_apart_now(n, line >> 7);
            n.tm.page_apart[(line >> 7) as usize] += 1;
            n.idle_epoch += 1;
        }
    }
}

pub fn ic_drop(n: &mut Nds, slot: isize) {
    let s = slot as usize;
    let line1 = n.tm.iline[s].line1;
    if line1 != 0 {
        n.tm.slot_of[(line1 - 1) as usize] -= IC_ONE;
        if n.tm.iline[s].kept {
            n.tm.page_apart[((line1 - 1) as isize >> 7) as usize] -= 1;
        }
    }
    n.tm.iline[s].line1 = 0;
    n.tm.iline[s].kept = false;
}

pub fn ic_invalidate_all(n: &mut Nds) {
    for slot in 0..n.tm.iline.len() {
        ic_drop(n, slot as isize);
    }
    timing::invalidate(&mut n.tm.icache);
}

pub fn dc_shadow(n: &mut Nds, slot: isize) {
    let s = slot as usize;
    if !n.tm.dline[s].shadowed {
        let b = (n.tm.dline[s].line1 - 1) as usize * 32;
        n.tm.dline[s].ram.copy_from_slice(&n.main_ram[b..b + 32]);
        n.tm.dline[s].shadowed = true;
        n.tm.shadows += 1;
        let p = ((n.tm.dline[s].line1 - 1) as isize) >> 7;
        page_apart_now(n, p);
        n.tm.page_apart[(((n.tm.dline[s].line1 - 1) as isize) >> 7) as usize] += 1;
    }
}

pub fn dc_drop(n: &mut Nds, slot: isize, write_back: bool) {
    let s = slot as usize;
    let line1 = n.tm.dline[s].line1;
    if line1 == 0 {
        return;
    }
    if write_back && n.tm.dline[s].dirty && n.tm.slot_of[(line1 - 1) as usize] >= IC_ONE {
        ic_keep(n, (line1 - 1) as isize); // the CPU's copy reaches memory
    }
    if n.tm.dline[s].shadowed {
        if !(write_back && n.tm.dline[s].dirty) {
            let b = (line1 - 1) as usize * 32;
            n.main_ram[b..b + 32].copy_from_slice(&n.tm.dline[s].ram);
        }
        n.tm.shadows -= 1;
        n.tm.page_apart[(((line1 - 1) as isize) >> 7) as usize] -= 1;
    }
    n.tm.slot_of[(line1 - 1) as usize] = n.tm.slot_of[(line1 - 1) as usize] & 0xFF00u16;
    n.tm.dline[s] = DcLine::default();
}

pub fn dc_clean(n: &mut Nds, slot: isize) {
    let s = slot as usize;
    if n.tm.dline[s].dirty {
        let line = (n.tm.dline[s].line1 - 1) as isize;
        if n.tm.slot_of[line as usize] >= IC_ONE {
            ic_keep(n, line); // the CPU's copy reaches memory
        }
        n.tm.dline[s].dirty = false;
        if n.tm.dline[s].shadowed {
            n.tm.dline[s].shadowed = false;
            n.tm.shadows -= 1;
            n.tm.page_apart[(((n.tm.dline[s].line1 - 1) as isize) >> 7) as usize] -= 1;
        }
    }
}

pub fn dc_fill(n: &mut Nds, a: u32) {
    let slot = n.tm.dcache.victim;
    dc_drop(n, slot, true);
    if (a >> 24) == 2 {
        let line = (a & 0x3FFFFF) >> 5;
        let other = dc_slot1(n, line as isize);
        if other != 0 {
            // the same RAM line cached under another mirror: one copy kept (Assumed)
            dc_drop(n, other - 1, true);
            timing::clear_slot(&mut n.tm.dcache, other - 1);
        }
        n.tm.dline[slot as usize].line1 = line + 1;
        n.tm.dline[slot as usize].tag1 = (a >> 5) + 1;
        n.tm.slot_of[line as usize] = (n.tm.slot_of[line as usize] & 0xFF00u16) | (slot + 1) as u16;
    }
}

pub fn dc_mem_read<const width: isize>(n: &mut Nds, i: isize) -> u32 {
    let slot = dc_slot1(n, i >> 5) - 1;
    if slot >= 0 && n.tm.dline[slot as usize].shadowed {
        let j = (i & 31) as usize;
        let r = &n.tm.dline[slot as usize].ram;
        if width == 32 {
            (r[j] as u32) | ((r[j + 1] as u32) << 8) | ((r[j + 2] as u32) << 16) | ((r[j + 3] as u32) << 24)
        } else if width == 16 {
            (r[j] as u32) | ((r[j + 1] as u32) << 8)
        } else {
            r[j] as u32
        }
    } else {
        if width == 32 {
            rd32(&n.main_ram, i)
        } else if width == 16 {
            rd16(&n.main_ram, i)
        } else {
            n.main_ram[i as usize] as u32
        }
    }
}

/// Nim's local `put` template: `v`'s low `width` bits at `b[o..]`.
#[inline(always)]
fn dc_put<const width: isize>(b: &mut [u8], o: usize, v: u32) {
    b[o] = v as u8;
    if width >= 16 {
        b[o + 1] = (v >> 8) as u8;
    }
    if width == 32 {
        b[o + 2] = (v >> 16) as u8;
        b[o + 3] = (v >> 24) as u8;
    }
}

pub fn dc_write<const width: isize>(n: &mut Nds, i: isize, v: u32, through: bool, write_back: bool) {
    let slot = dc_slot1(n, i >> 5) - 1;
    let s = slot as usize;
    let cpu = i as usize; // `cpu`: main_ram at i
    if through {
        if write_back || n.tm.dline[s].dirty {
            if !n.tm.dline[s].dirty {
                dc_shadow(n, slot);
                n.tm.dline[s].dirty = true;
            }
            dc_put::<width>(&mut n.main_ram, cpu, v);
        } else {
            dc_put::<width>(&mut n.main_ram, cpu, v);
            if n.tm.dline[s].shadowed {
                dc_put::<width>(&mut n.tm.dline[s].ram, (i & 31) as usize, v);
            }
        }
    } else {
        dc_shadow(n, slot);
        dc_put::<width>(&mut n.tm.dline[s].ram, (i & 31) as usize, v);
    }
}

pub fn dc_invalidate_all(n: &mut Nds) {
    for slot in 0..n.tm.dline.len() {
        dc_drop(n, slot as isize, false);
    }
    timing::invalidate(&mut n.tm.dcache);
}

/// A single load/store's bus access overlaps the opcode (template with a
/// side effect on `ovl9`).
#[inline(always)]
pub fn overlap9(n: &mut Nds, a: u32) -> i64 {
    if n.ovl9 == n.arm9.cycles {
        n.ovl9 = -1;
        if n.ovlx9 == n.arm9.cycles && n.ovl_top9 != (a >> 24) { 4i64 } else { 1i64 }
    } else {
        0i64
    }
}

#[inline(always)]
pub fn charge9<const width: isize>(n: &mut Nds, a: u32, write: bool) {
    if n.dma9.dma_access {
        return;
    }
    let seq = a == n.last_data9 + (if width == 32 { 4u32 } else { 2u32 });
    n.last_data9 = a;
    let top = a >> 24;
    if n.tm.dc_on && timing::data_cachable(&n.tm, a) {
        if write {
            if !timing::lookup(&mut n.tm.dcache, a, false) {
                let c = (if timing::data_buffered(&n.tm, a) {
                    WBUF_WRITE
                } else {
                    timing::data9(top, width, seq, &n.slot9_t)
                }) - overlap9(n, a);
                n.wait9 += c;
            }
        } else if !timing::lookup(&mut n.tm.dcache, a, true) {
            let c = (if top == 0xFF { FILL_BIOS } else { FILL_MAIN }) - overlap9(n, a);
            n.wait9 += c;
            dc_fill(n, a);
            n.idle_epoch += 1; // tags change, and an evicted dirty line reaches memory
        }
        return;
    }
    if write && top == 2 && timing::data_buffered(&n.tm, a) {
        let c = WBUF_WRITE - overlap9(n, a);
        n.wait9 += c;
        return;
    }
    let c = timing::data9(top, width, seq, &n.slot9_t) - overlap9(n, a);
    n.wait9 += c;
}

#[inline(always)]
pub fn charge9_tcm(n: &mut Nds, a: u32, itcm: bool) {
    n.last_data9 = a;
    if itcm {
        n.wait9 += 1;
    }
}

#[inline(never)]
pub fn pu_refuse9(n: &mut Nds, a: u32, kind: isize, key: u32) -> bool {
    let priv_ = (key & 0x8000_0000u32) == 0;
    let need = match kind {
        2 => {
            if priv_ {
                PERM_PRIV_W
            } else {
                PERM_USER_W
            }
        }
        _ => {
            if priv_ {
                PERM_PRIV_R
            } else {
                PERM_USER_R
            }
        }
    };
    if timing::allowed(&n.tm, &n.cp15, a, need, kind == 0) {
        n.pu_ok[kind as usize] = key;
        return false;
    }
    if n.dma9.dma_access {
        return false;
    }
    n.arm9.abort = if kind == 0 { cpu::ABORT_PREFETCH } else { cpu::ABORT_DATA };
    true
}

#[inline(always)]
pub fn pu_check9<const kind: isize>(n: &mut Nds, a: u32) -> bool {
    let user = (n.arm9.cpsr & 0x1F) == 0x10 && !n.arm9.bank_xfer;
    let key = (a >> 12) | (if user { 0x8000_0000u32 } else { 0u32 });
    if key == n.pu_ok[kind as usize] { false } else { pu_refuse9(n, a, kind, key) }
}

// --- ARM9 data TLB ----------------------------------------------------------

pub fn dtlb_fill9(n: &mut Nds, a: u32, write: bool, kind: u32) {
    let i = ((a >> 12) & (DTLB_SIZE as u32 - 1)) as usize;
    {
        let t = if write { &n.wtlb9[i] } else { &n.rtlb9[i] };
        if t.tag == a >> 12 && t.kind == kind {
            return; // (a miss in an entered page)
        }
    }
    let mut e = DtlbEntry { tag: a >> 12, kind: kind, base: HOST_NIL };
    if kind == DT_DTCM {
        e.base = HostPtr { mem: nmDtcm, off: (a - n.cp15.dtcm_base) & 0x3000 };
    } else {
        e.base = HostPtr { mem: nmMainRam, off: a & 0x3FF000 };
    }
    let li = (i as u16) | (if write { 0x8000u16 } else { 0u16 });
    if (kind & 3) == DT_MAIN || ((kind & 3) == DT_UNC && timing::data_cachable(&n.tm, a)) {
        if n.dtlb_dlogged < DTLB_LOG as isize {
            n.dtlb_dlog[n.dtlb_dlogged as usize] = li;
        }
        n.dtlb_dlogged += 1;
    } else {
        if n.dtlb_logged < DTLB_LOG as isize {
            n.dtlb_log[n.dtlb_logged as usize] = li;
        }
        n.dtlb_logged += 1;
    }
    if write {
        n.wtlb9[i] = e;
    } else {
        n.rtlb9[i] = e;
    }
}

#[inline(always)]
pub fn dtlb_hit9(n: &mut Nds, a: u32) -> bool {
    (a >> 5) + 1 == n.tm.dcache.last || timing::hit_line(&mut n.tm.dcache, a)
}

/// `size` bytes (1, 2, 4) at `p + o`, zero-extended (Nim `cast[ptr T](...)[]`).
#[inline(always)]
pub fn host_ld<const size: usize>(n: &Nds, p: HostPtr, o: usize) -> u32 {
    let b = host_bytes(n, p);
    if size == 4 {
        ld32(b, o)
    } else if size == 2 {
        ld16(b, o) as u32
    } else {
        b[o] as u32
    }
}

#[inline(always)]
pub fn host_st<const size: usize>(n: &mut Nds, p: HostPtr, o: usize, v: u32) {
    let b = host_bytes_mut(n, p);
    if size == 4 {
        st32(b, o, v);
    } else if size == 2 {
        st16(b, o, v as u16);
    } else {
        b[o] = v as u8;
    }
}

pub fn read9<const width: isize, const timed: bool, const cpu: bool>(n: &mut Nds, a: u32) -> u32 {
    macro_rules! rd {
        ($s:expr, $i:expr) => {
            if width == 32 {
                rd32(&$s, $i)
            } else if width == 16 {
                rd16(&$s, $i)
            } else {
                $s[($i) as usize] as u32
            }
        };
    }
    if in_itcm(n, a, false) {
        if timed {
            if pu_check9::<1>(n, a) {
                return 0;
            }
            charge9_tcm(n, a, true);
        }
        return rd!(n.itcm, (a & 0x7FFF) as isize);
    }
    if in_dtcm(n, a, false) {
        if cpu {
            dtlb_fill9(n, a, false, DT_DTCM);
        }
        if timed {
            charge9_tcm(n, a, false);
        }
        let i = ((a - n.cp15.dtcm_base) & 0x3FFF) as isize;
        return rd!(n.dtcm, i);
    }
    if timed {
        if (a >> 24) != 0x02 && pu_check9::<1>(n, a) {
            return 0;
        }
        charge9::<width>(n, a, false);
    }
    match a >> 24 {
        0x02 => {
            if cpu {
                if n.tm.dc_on && timing::data_cachable(&n.tm, a) {
                    dtlb_fill9(n, a, false, DT_MAIN);
                } else if n.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] == 0 {
                    dtlb_fill9(n, a, false, DT_UNC);
                }
            }
            let i = (a & 0x3FFFFF) as isize;
            if dc_apart(n, i) && !dc_hit(n, a, dc_slot1(n, i >> 5) - 1) {
                dc_mem_read::<width>(n, i)
            } else {
                rd!(n.main_ram, i)
            }
        }
        0x03 => {
            let mut ok = false;
            let i = shared_wram9(n, a, &mut ok);
            if ok { rd!(n.shared_wram, i) } else { 0u32 }
        }
        0x04 => {
            sync9(n);
            n.arm9.attn = true; // a read side effect may raise an IRQ (arm/cpu.nim run)
            if cpu {
                n.dev9 = true; // a device: what an event may change (arm/cpu.nim loop_edge)
            }
            let w = io9_read(n, a & !3u32);
            let o = a & 0x00FF_FFFCu32;
            if !io9_steady(o) {
                // the IPC FIFO pop is seen by the ARM7 too; the rest only by this CPU
                if o == 0x10_0000 {
                    n.idle_epoch += 1;
                } else {
                    n.idle_epoch9 += 1;
                }
            }
            // PORT: dropped when defined(ndsdebug) (iolog)
            if width == 32 {
                w
            } else if width == 16 {
                (w >> ((a & 2) * 8)) & 0xFFFF
            } else {
                (w >> ((a & 3) * 8)) & 0xFF
            }
        }
        0x05 => {
            if cpu {
                n.dev9 = true;
            }
            if !pal_oam_on(n, a) {
                return 0;
            }
            let i = (a & 0x7FF) as usize;
            u16s_get::<width>(&n.gpu.palette, i)
        }
        0x06 => {
            if cpu {
                n.dev9 = true;
            }
            let mut off: isize = 0;
            let r = vram::arm9_region(a, &mut off);
            // PORT: dropped when defined(nds_cap_survey)
            if width == 32 {
                vram::read32(&mut n.gpu.vram, r, off)
            } else if width == 16 {
                vram::read16(&mut n.gpu.vram, r, off) as u32
            } else {
                vram::read8(&mut n.gpu.vram, r, off) as u32
            }
        }
        0x07 => {
            if cpu {
                n.dev9 = true;
            }
            if !pal_oam_on(n, a) {
                return 0;
            }
            let i = (a & 0x7FF) as usize;
            u16s_get::<width>(&n.gpu.oam, i)
        }
        0x08 | 0x09 | 0x0A => {
            if cpu {
                n.dev9 = true;
            }
            slot2_read::<width>(n, a, true)
        }
        0xFF => {
            if a >= 0xFFFF0000u32 {
                rd!(n.bios9, (a & 0xFFF) as isize)
            } else {
                0u32
            }
        }
        _ => {
            note_unmapped(n, "arm9", a, false);
            0u32
        }
    }
}

pub fn write9<const width: isize, const timed: bool, const cpu: bool>(n: &mut Nds, a: u32, v: u32) {
    // PORT: dropped watch_write (ndsdebug) and when defined(nds_cap_survey)
    // RAM: only a store that changes memory can end a polling loop
    macro_rules! wr {
        ($s:expr, $i:expr, $ep:expr) => {{
            let p = ($i) as usize;
            if width == 32 {
                if ld32(&$s, p) != v {
                    $ep += 1;
                    st32(&mut $s, p, v);
                }
            } else if width == 16 {
                if ld16(&$s, p) != v as u16 {
                    $ep += 1;
                    st16(&mut $s, p, v as u16);
                }
            } else {
                if $s[p] != v as u8 {
                    $ep += 1;
                    $s[p] = v as u8;
                }
            }
        }};
    }
    if in_itcm(n, a, true) {
        if timed {
            if pu_check9::<2>(n, a) {
                return;
            }
            charge9_tcm(n, a, true);
        }
        wr!(n.itcm, (a & 0x7FFF) as isize, n.idle_epoch9);
        return;
    }
    if in_dtcm(n, a, true) {
        if cpu {
            dtlb_fill9(n, a, true, DT_DTCM);
        }
        if timed {
            charge9_tcm(n, a, false);
        }
        let i = ((a - n.cp15.dtcm_base) & 0x3FFF) as isize;
        wr!(n.dtcm, i, n.idle_epoch9);
        return;
    }
    if timed {
        if (a >> 24) != 0x02 && pu_check9::<2>(n, a) {
            return;
        }
        charge9::<width>(n, a, true);
    }
    if (a >> 24) - 2 >= 2 {
        n.idle_epoch += 1; // I/O, VRAM, palette, OAM, slot 2
    }
    match a >> 24 {
        0x02 => {
            if cpu {
                let kind = (if n.tm.dc_on && timing::data_cachable(&n.tm, a) { DT_MAIN } else { DT_UNC })
                    | (if timing::data_buffered(&n.tm, a) { DT_BUF } else { 0u32 });
                dtlb_fill9(n, a, true, kind);
            }
            let i = (a & 0x3FFFFF) as isize;
            let held = n.tm.slot_of[(i >> 5) as usize];
            let slot = (held & 0xFF) as isize;
            if held == 0 || (slot != 0 && n.tm.dline[(slot - 1) as usize].dirty && dc_hit(n, a, slot - 1)) {
                wr!(n.main_ram, i, n.idle_epoch); // uncached, or a store into an already dirty line
            } else if slot == 0 {
                ic_keep(n, i >> 5); // only the instruction cache holds the line
                wr!(n.main_ram, i, n.idle_epoch);
            } else {
                let through = dc_hit(n, a, slot - 1);
                let write_back = timing::data_buffered(&n.tm, a);
                // all but a store into the CPU's copy of a write-back line reach memory
                if held >= IC_ONE && !(through && write_back) {
                    ic_keep(n, i >> 5);
                }
                dc_write::<width>(n, i, v, through, write_back);
                n.idle_epoch += 1; // a cached store: either side may change (perf.md)
            }
        }
        0x03 => {
            let mut ok = false;
            let i = shared_wram9(n, a, &mut ok);
            if ok {
                wr!(n.shared_wram, i, n.idle_epoch);
            }
        }
        0x04 => {
            let sh = (a & 3) * 8;
            let mask = if width == 32 {
                0xFFFF_FFFFu32
            } else if width == 16 {
                0xFFFFu32 << sh
            } else {
                0xFFu32 << sh
            };
            // PORT: dropped when defined(ndsdebug) (iolog)
            n.arm9.attn = true; // IE/IF/IME, HALTCNT, DMA, ... (arm/cpu.nim run)
            io9_write(n, a & !3u32, v << sh, mask);
        }
        0x05 | 0x07 => {
            if width != 8 {
                if !pal_oam_on(n, a) {
                    return;
                }
                let i = (a & 0x7FF) as usize;
                // a change is seen by the engine owning this half (line reuse,
                // engine2d.nim): a palette change by all its lines, an OAM change by
                // the lines of the OBJs it moves
                let is_a = (a & 0x400) == 0;
                if (a >> 24) == 7 {
                    let k = ((i & 0x3FF) >> 1) as isize;
                    let (e, oam) = if is_a {
                        (&mut n.gpu.engine_a, &mut n.gpu.oam[..512])
                    } else {
                        (&mut n.gpu.engine_b, &mut n.gpu.oam[512..])
                    };
                    engine2d::oam_store(e, oam, k, v as u16);
                    if width == 32 {
                        engine2d::oam_store(e, oam, k + 1, (v >> 16) as u16);
                    }
                } else {
                    let e = if is_a { &mut n.gpu.engine_a } else { &mut n.gpu.engine_b };
                    let p = &mut n.gpu.palette;
                    if width == 32 {
                        if u16s_get::<32>(p, i) != v {
                            u16s_put::<32>(p, i, v);
                            e.mem_gen += 1;
                        }
                    } else {
                        if u16s_get::<16>(p, i) != (v as u16) as u32 {
                            u16s_put::<16>(p, i, v);
                            e.mem_gen += 1;
                        }
                    }
                }
            }
        }
        0x06 => {
            if width != 8 {
                let mut off: isize = 0;
                let r = vram::arm9_region(a, &mut off);
                if width == 32 {
                    vram::write32(&mut n.gpu.vram, r, off, v);
                } else {
                    vram::write16(&mut n.gpu.vram, r, off, v as u16);
                }
            }
        }
        0x08 | 0x09 | 0x0A => slot2_write::<width>(n, a, v, true),
        _ => note_unmapped(n, "arm9", a, true),
    }
}

pub fn ic_fill(n: &mut Nds, a: u32) {
    let slot = n.tm.icache.victim;
    ic_drop(n, slot);
    match a >> 24 {
        0x02 => {
            let line = (a & 0x3FFFFF) >> 5;
            n.tm.iline[slot as usize].line1 = line + 1;
            n.tm.slot_of[line as usize] += IC_ONE;
        }
        0x03 | 0x05 | 0x06 | 0x07 => {
            // writable memory no store path watches: copy the line now, as a
            // fetch would read it
            let base = a & !31u32;
            for k in 0u32..=7 {
                let w = read9::<32, false, false>(n, base + 4 * k);
                for j in 0u32..=3 {
                    n.tm.iline[slot as usize].code[(4 * k + j) as usize] = (w >> (8 * j)) as u8;
                }
            }
            n.tm.iline[slot as usize].kept = true;
        }
        _ => {} // BIOS (read-only), I/O and the GBA slot: read live
    }
}

#[inline(never)]
pub fn ic_code<const width: isize>(n: &mut Nds, a: u32) -> u32 {
    if n.tm.ic_on && timing::code_cachable(&n.tm, a) {
        let slot = timing::find_slot(&n.tm.icache, a);
        if slot >= 0 && n.tm.iline[slot as usize].kept {
            let j = (a & 31) as usize;
            let c = &n.tm.iline[slot as usize].code;
            if width == 32 {
                return (c[j] as u32)
                    | ((c[j + 1] as u32) << 8)
                    | ((c[j + 2] as u32) << 16)
                    | ((c[j + 3] as u32) << 24);
            } else {
                return (c[j] as u32) | ((c[j + 1] as u32) << 8);
            }
        }
    }
    if (a >> 24) == 0x02 {
        dc_mem_read::<width>(n, (a & 0x3FFFFF) as isize)
    } else {
        read9::<width, false, false>(n, a)
    }
}

// --- CPU mixins --------------------------------------------------------

#[inline]
pub fn fetch_cost9<const size: u32>(n: &mut Nds, a: u32) -> bool {
    n.last_data9 = NO_ADDR;
    let w = a & !3u32;
    let sequential = a == n.last_pc9 + size;
    // a backward branch's target: a loop head (arm/cpu.nim loop_edge)
    if !sequential && a <= n.last_pc9 {
        if n.arm9.wl_cold > 0 {
            n.arm9.wl_cold -= 1;
        } else if n.arm9.wl_on {
            cpu::loop_edge::<Arm9Bus>(n);
        }
    }
    n.last_pc9 = a;
    if sequential && w == n.last_fetch9 {
        return false;
    }
    let mut c = 0i64;
    if !sequential || (w & 0xFFFu32) == 0 {
        if !sequential {
            c = BRANCH9;
        }
        if pu_check9::<0>(n, a) {
            n.last_fetch9 = NO_ADDR;
            return true;
        }
    }
    n.last_fetch9 = w;
    if n.cp15.itcm_enabled && a < n.cp15.itcm_size {
    } else if n.tm.ic_on && timing::code_cachable(&n.tm, a) {
        if !timing::lookup(&mut n.tm.icache, a, true) {
            c += if (a >> 24) == 0xFF { FILL_BIOS } else { FILL_MAIN };
            ic_fill(n, a);
            n.idle_epoch9 += 1; // a line fill changes the tags
        }
    } else {
        c += timing::code9_uncached(a >> 24, &n.slot9_t);
        n.ovlx9 = n.arm9.cycles; // a load/store may overlap this fetch (overlap9)
        n.ovl_top9 = a >> 24;
    }
    n.wait9 += c;
    false
}

/// Nim template injecting `return` into read8/16/32: the data TLB's load.
macro_rules! dtlb_read9 {
    ($n:ident, $a:ident, $size:literal) => {{
        let ei = (($a >> 12) & (DTLB_SIZE as u32 - 1)) as usize;
        if $n.rtlb9[ei].tag == $a >> 12 {
            let kind = $n.rtlb9[ei].kind;
            let base = $n.rtlb9[ei].base;
            let o = ($a & 0xFFF) as usize;
            if kind == DT_DTCM || (kind == DT_MAIN && dtlb_hit9($n, $a)) {
                $n.last_data9 = $a;
                return host_ld::<$size>($n, base, o);
            }
            if kind == DT_UNC {
                let seq = $a == $n.last_data9 + (if $size == 4 { 4u32 } else { 2u32 });
                $n.last_data9 = $a;
                let c = timing::data9(0x02, $size * 8, seq, &$n.slot9_t) - overlap9($n, $a);
                $n.wait9 += c;
                return host_ld::<$size>($n, base, o);
            }
        }
    }};
}

/// Nim template injecting `return` into write8/16/32: the data TLB's store.
macro_rules! dtlb_write9 {
    ($n:ident, $a:ident, $v:expr, $size:literal) => {{
        let ei = (($a >> 12) & (DTLB_SIZE as u32 - 1)) as usize;
        if $n.wtlb9[ei].tag == $a >> 12 {
            let kind = $n.wtlb9[ei].kind;
            let base = $n.wtlb9[ei].base;
            let o = ($a & 0xFFF) as usize;
            if kind == DT_DTCM {
                $n.sched.now = $n.arm9.cycles; // sync9
                $n.last_data9 = $a;
                if host_ld::<$size>($n, base, o) != $v {
                    $n.idle_epoch9 += 1;
                    host_st::<$size>($n, base, o, $v);
                }
                return;
            }
            let held = $n.tm.slot_of[(($a & 0x3FFFFF) >> 5) as usize];
            let ds = (held & 0xFF) as isize;
            if held == 0
                || ((kind & 3) == DT_MAIN
                    && ds != 0
                    && $n.tm.dline[(ds - 1) as usize].tag1 == ($a >> 5) + 1
                    && $n.tm.dline[(ds - 1) as usize].dirty)
            {
                if held != 0 {
                    $n.tm.dcache.last = ($a >> 5) + 1;
                } else {
                    let seq = $a == $n.last_data9 + (if $size == 4 { 4u32 } else { 2u32 });
                    let c = (if (kind & DT_BUF) != 0 {
                        WBUF_WRITE
                    } else {
                        timing::data9(0x02, $size * 8, seq, &$n.slot9_t)
                    }) - overlap9($n, $a);
                    $n.wait9 += c;
                }
                $n.sched.now = $n.arm9.cycles;
                $n.last_data9 = $a;
                if host_ld::<$size>($n, base, o) != $v {
                    $n.idle_epoch += 1;
                    host_st::<$size>($n, base, o, $v);
                }
                return;
            }
        }
    }};
}

#[inline(never)]
pub fn line_clean9(n: &mut Nds, a: u32) -> bool {
    let line = ((a & 0x3FFFFF) >> 5) as isize;
    let ds = dc_slot1(n, line);
    if ds != 0 && n.tm.dline[(ds - 1) as usize].shadowed {
        return false;
    }
    let slot = timing::find_slot(&n.tm.icache, a);
    slot < 0 || !n.tm.iline[slot as usize].kept
}

pub fn fetch_line9(n: &mut Nds, a: u32) {
    n.fline9 = NO_PAGE;
    n.fitcm9 = n.cp15.itcm_enabled && a < n.cp15.itcm_size;
    if n.fitcm9 {
        n.fptr9 = HostPtr { mem: nmItcm, off: a & 0x7FE0 };
    } else if n.tm.ic_on && timing::code_cachable(&n.tm, a) {
        if (a >> 24) == 0x02 {
            if n.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] != 0 && !line_clean9(n, a) {
                return;
            }
            n.fptr9 = HostPtr { mem: nmMainRam, off: a & 0x3FFFE0 };
        } else if a >= 0xFFFF0000u32 {
            n.fptr9 = HostPtr { mem: nmBios9, off: a & 0xFE0 };
        } else {
            return;
        }
    } else {
        return;
    }
    n.fline9 = a >> 5;
}

#[inline(never)]
pub fn fetch_slow9<const size: u32>(n: &mut Nds, a: u32) -> u32 {
    macro_rules! rd {
        ($s:expr, $i:expr) => {
            if size == 4 { rd32(&$s, $i) } else { rd16(&$s, $i) }
        };
    }
    n.fline9 = NO_PAGE;
    if fetch_cost9::<size>(n, a) {
        return 0;
    }
    fetch_line9(n, a);
    if n.cp15.itcm_enabled && a < n.cp15.itcm_size {
        return rd!(n.itcm, (a & 0x7FFF) as isize);
    }
    // PORT: `ic_code(a, int(size) * 8)`: the width as a branch (no const
    // arithmetic on generic parameters).
    if (a >> 24) == 0x02 {
        // code reads memory, not the data cache, or a line the instruction
        // cache kept (either makes the page `apart`)
        if n.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] != 0 {
            return if size == 4 { ic_code::<32>(n, a) } else { ic_code::<16>(n, a) };
        }
        return rd!(n.main_ram, (a & 0x3FFFFF) as isize);
    }
    if a >= 0xFFFF0000u32 {
        return rd!(n.bios9, (a & 0xFFF) as isize);
    }
    n.dev9 = true; // code in shared WRAM or a device (VRAM, ...)
    if size == 4 { ic_code::<32>(n, a) } else { ic_code::<16>(n, a) }
}

#[inline(always)]
pub fn fetch_fast9<const size: u32>(n: &Nds, a: u32) -> bool {
    (a >> 5) == n.fline9 && a == n.last_pc9 + size
}

#[inline(always)]
pub fn fetch_next9<const size: u32>(n: &mut Nds, a: u32) -> bool {
    (a >> 5) == n.fline9 + 1
        && a == n.last_pc9 + size
        && (a & 0xFFFu32) != 0
        && (n.fitcm9
            || (timing::hit_line(&mut n.tm.icache, a)
                && ((a >> 24) != 0x02 || n.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] == 0 || line_clean9(n, a))))
}

#[inline(always)]
pub fn fetch_jump9(n: &mut Nds, a: u32) -> bool {
    (a >> 12) == (n.fline9 >> 7)
        && ((a >> 12) | (if (n.arm9.cpsr & 0x1F) == 0x10 && !n.arm9.bank_xfer { 0x8000_0000u32 } else { 0u32 }))
            == n.pu_ok[0]
        && ((a >> 5) == n.fline9
            || n.fitcm9
            || (timing::hit_line(&mut n.tm.icache, a)
                && ((a >> 24) != 0x02 || n.tm.page_apart[((a & 0x3FFFFF) >> 12) as usize] == 0 || line_clean9(n, a))))
}

#[inline(always)]
pub fn fetch_jumped9(n: &mut Nds, a: u32) {
    n.last_data9 = NO_ADDR;
    if a <= n.last_pc9 {
        // a backward branch's target: a loop head
        if n.arm9.wl_cold > 0 {
            n.arm9.wl_cold -= 1;
        } else if n.arm9.wl_on {
            cpu::loop_edge::<Arm9Bus>(n);
        }
    }
    n.last_pc9 = a;
    n.last_fetch9 = a & !3u32;
    n.wait9 += BRANCH9;
    // the line's bytes: the page is one block on the host (ITCM, main RAM, BIOS)
    n.fptr9 = HostPtr { off: (n.fptr9.off as i64 + ((a >> 5) as i64 - n.fline9 as i64) * 32) as u32, ..n.fptr9 };
    n.fline9 = a >> 5;
}

// The ARM9 DMA's accesses: the general path, without the data TLB.
impl DmaBus for Dma9Bus {
    #[inline(always)]
    fn dma(n: &mut Nds) -> &mut Dma {
        &mut n.dma9
    }
    #[inline(always)]
    fn irq(n: &mut Nds) -> &mut IrqCtl {
        &mut n.irq9
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        read9::<16, true, false>(n, a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        read9::<32, true, false>(n, a)
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        sync9(n);
        write9::<16, true, false>(n, a, v as u32);
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        sync9(n);
        write9::<32, true, false>(n, a, v);
    }
    fn dma_stall(n: &mut Nds, cycles: i64) {
        // PORT: dropped when defined(ndsdebug) (dbg_dma_stall)
        n.arm9.cycles = max(n.arm9.cycles, n.sched.now) + cycles;
        n.idle_epoch += 1; // the CPU's clock moved (arm/cpu.nim loop_edge)
    }
}

impl ArmBus for Arm9Bus {
    const ARMV5: bool = true;

    #[inline(always)]
    fn cpu(n: &mut Nds) -> &mut ArmCpu {
        &mut n.arm9
    }

    #[inline]
    fn read8(n: &mut Nds, a: u32) -> u32 {
        dtlb_read9!(n, a, 1);
        read9::<8, true, true>(n, a)
    }
    #[inline]
    fn read16(n: &mut Nds, a: u32) -> u32 {
        dtlb_read9!(n, a, 2);
        read9::<16, true, true>(n, a)
    }
    #[inline]
    fn read32(n: &mut Nds, a: u32) -> u32 {
        dtlb_read9!(n, a, 4);
        read9::<32, true, true>(n, a)
    }

    #[inline]
    fn write8(n: &mut Nds, a: u32, v: u8) {
        dtlb_write9!(n, a, v as u32, 1);
        sync9(n);
        write9::<8, true, true>(n, a, v as u32);
    }
    #[inline]
    fn write16(n: &mut Nds, a: u32, v: u16) {
        dtlb_write9!(n, a, v as u32, 2);
        sync9(n);
        write9::<16, true, true>(n, a, v as u32);
    }
    #[inline]
    fn write32(n: &mut Nds, a: u32, v: u32) {
        dtlb_write9!(n, a, v, 4);
        sync9(n);
        write9::<32, true, true>(n, a, v);
    }

    #[inline(always)]
    fn fetch32(n: &mut Nds, a: u32) -> u32 {
        if fetch_fast9::<4>(n, a) {
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a;
            return host_ld::<4>(n, n.fptr9, (a & 31) as usize);
        }
        if fetch_next9::<4>(n, a) {
            n.fline9 = a >> 5;
            n.fptr9 = HostPtr { off: n.fptr9.off + 32, ..n.fptr9 };
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a;
            return host_ld::<4>(n, n.fptr9, 0);
        }
        if fetch_jump9(n, a) {
            fetch_jumped9(n, a);
            return host_ld::<4>(n, n.fptr9, (a & 31) as usize);
        }
        fetch_slow9::<4>(n, a)
    }

    #[inline(always)]
    fn fetch16(n: &mut Nds, a: u32) -> u32 {
        if fetch_fast9::<2>(n, a) {
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a & !3u32;
            return host_ld::<2>(n, n.fptr9, (a & 31) as usize);
        }
        if fetch_next9::<2>(n, a) {
            n.fline9 = a >> 5;
            n.fptr9 = HostPtr { off: n.fptr9.off + 32, ..n.fptr9 };
            n.last_data9 = NO_ADDR;
            n.last_pc9 = a;
            n.last_fetch9 = a;
            return host_ld::<2>(n, n.fptr9, 0);
        }
        if fetch_jump9(n, a) {
            fetch_jumped9(n, a);
            return host_ld::<2>(n, n.fptr9, (a & 31) as usize);
        }
        fetch_slow9::<2>(n, a)
    }

    // Idle-loop skipping (arm/cpu.nim loop_edge): the epoch, and the timing
    // state that decides what the next accesses cost.
    #[inline]
    fn idle_epoch(n: &mut Nds) -> u64 {
        n.idle_epoch + n.idle_epoch9
    }
    #[inline]
    fn ev_epoch(n: &mut Nds) -> u64 {
        n.ev_epoch
    }
    #[inline]
    fn dev_read(n: &mut Nds) -> bool {
        n.dev9
    }
    #[inline]
    fn clear_dev(n: &mut Nds) {
        n.dev9 = false;
    }
    #[inline]
    fn idle_sig(n: &mut Nds) -> IdleSig {
        [
            n.last_fetch9,
            n.last_data9,
            n.last_pc9,
            n.pu_ok[0],
            n.pu_ok[1],
            n.pu_ok[2],
            n.tm.icache.last,
            n.tm.dcache.last,
        ]
    }

    #[inline]
    fn irq_line(n: &mut Nds) -> bool {
        irq::line(&n.irq9)
    }
    /// The ARM9 halts through CP15 (wait for interrupt), which only the IRQ
    /// line ends: it needs IME=1; the CPSR I bit doesn't matter.
    #[inline]
    fn irq_wake(n: &mut Nds) -> bool {
        irq::line(&n.irq9)
    }

    #[inline]
    fn data_overlap(n: &mut Nds) {
        n.ovl9 = n.arm9.cycles;
    }

    #[inline]
    fn access_cycles(n: &mut Nds) -> i64 {
        let result = n.wait9;
        n.wait9 = 0;
        result
    }

    fn cp15_read(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32) -> u32 {
        cp15::read(&mut n.cp15, op1, cn, cm, op2)
    }

    fn cp15_write(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32, v: u32) {
        n.idle_epoch += 1; // incl. cache clean/invalidate, which the ARM7 can see in memory
        n.fline9 = NO_PAGE; // TCMs, cache enables and contents, instruction-cache tags
        let tables = |c: &Cp15| (c.dcache_cfg, c.icache_cfg, c.wbuf_cfg, c.data_perm, c.code_perm, c.prot_regions);
        let ctl_before = n.cp15.control;
        let before = tables(&n.cp15);
        let dc_before = n.tm.dc_on;
        cp15::write(&mut n.cp15, op1, cn, cm, op2, v);
        match cn {
            1 | 2 | 3 | 5 | 6 => {
                // rewriting a value changes nothing, and a control write only the
                // enables (timing.nim update_control)
                if tables(&n.cp15) != before {
                    timing::update_regions(&mut n.tm, &n.cp15);
                    n.pu_ok = [NO_PAGE, NO_PAGE, NO_PAGE];
                    dtlb_off(n); // cachability
                } else if n.cp15.control != ctl_before {
                    timing::update_control(&mut n.tm, &n.cp15);
                    n.pu_ok = [NO_PAGE, NO_PAGE, NO_PAGE];
                    // the data TLB: TCM enables and load modes (bits 16-19) move pages
                    // between DTCM, ITCM and memory; the data cache's enable (the PU's
                    // included) decides cached main RAM
                    if ((n.cp15.control ^ ctl_before) & 0xF_0000u32) != 0 {
                        dtlb_off(n);
                    } else if n.tm.dc_on != dc_before {
                        dtlb_dc_switched(n);
                    }
                }
            }
            9 => dtlb_off(n), // TCM windows
            7 => {
                // cache maintenance (GBATEK "ARM CP15 Cache Control")
                let dslot = |n: &Nds| -> isize {
                    if op2 == 1 {
                        timing::find_slot(&n.tm.dcache, v)
                    } else if op2 == 2 {
                        timing::set_index_slot(&n.tm.dcache, v)
                    } else {
                        -1
                    }
                };
                match cm {
                    5 => {
                        if op2 == 0 {
                            ic_invalidate_all(n);
                        } else if op2 == 1 {
                            let slot = timing::find_slot(&n.tm.icache, v);
                            if slot >= 0 {
                                ic_drop(n, slot);
                                timing::clear_slot(&mut n.tm.icache, slot);
                            }
                        }
                    }
                    13 => {
                        // fills as a fetch would (Assumed: whatever control bit 12 says,
                        // for an address the protection unit makes cachable; no cycles)
                        if op2 == 1
                            && n.tm.pu_on
                            && timing::code_cachable(&n.tm, v)
                            && !timing::lookup(&mut n.tm.icache, v, true)
                        {
                            ic_fill(n, v);
                        }
                    }
                    6 => {
                        if op2 == 0 {
                            dc_invalidate_all(n);
                        } else if op2 == 1 {
                            let slot = dslot(&*n);
                            if slot >= 0 {
                                dc_drop(n, slot, false);
                                timing::clear_slot(&mut n.tm.dcache, slot);
                            }
                        }
                    }
                    10 => {
                        let slot = dslot(&*n);
                        if slot >= 0 {
                            dc_clean(n, slot);
                        }
                    }
                    14 => {
                        let slot = dslot(&*n);
                        if slot >= 0 {
                            dc_drop(n, slot, true);
                            timing::clear_slot(&mut n.tm.dcache, slot);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        n.arm9.vector_base = cp15::vector_base(&mut n.cp15);
        n.arm9.no_load_interwork = (n.cp15.control & 0x8000) != 0;
        if n.cp15.halt_request {
            n.cp15.halt_request = false;
            n.arm9.halted = true;
        }
    }

    /// The data cache is on and covers `a` (HLE BIOS: IsDebugger).
    fn data_cached(n: &mut Nds, a: u32) -> bool {
        n.tm.dc_on && timing::data_cachable(&n.tm, a)
    }

    /// HLE BIOS: true = the SWI ran in Rust (hle_bios.rs), skip the vector.
    fn swi_hook(n: &mut Nds, comment: u32) -> bool {
        n.hle_bios9 && hle_bios::hle_swi::<Arm9Bus>(n, comment)
    }

    /// nds.nim `slice_cut*(b: Arm9Bus)`.
    #[inline]
    fn slice_cut(n: &mut Nds) -> i64 {
        if n.long_slice { nds::slice_cut(n) } else { i64::MAX }
    }

    fn arm_table() -> &'static [ArmExec; 4096] {
        &ARM_TABLE9
    }
    fn thumb_table() -> &'static [ArmExec; 1024] {
        &THUMB_TABLE9
    }
}

// The dispatch tables (arm/cpu.nim): after every mixin their handlers use.
pub static ARM_TABLE9: [ArmExec; 4096] = crate::nds_arm_lut!(ArmExec, exec_arm_k, Arm9Bus, arm_fixed);
pub static THUMB_TABLE9: [ArmExec; 1024] = crate::nds_thumb_lut!(ArmExec, exec_thumb_k, Arm9Bus, thumb_fixed);
