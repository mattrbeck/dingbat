//! The DS 3D engine: its registers, command FIFO and timing.
//!
//! The `vram`, `irq` (= n.irq9) and `sched` components are parameters, in
//! that order, after the Gpu3d. Untimed unit tests run with `untimed()`,
//! settable only under `test_harness` (`SCHED_NIL`); functions that read the
//! scheduler only for that test (cmd_cycles, due_lines, now's `g`) do not
//! take it, and catch_up / wake_at keep a `sched` parameter they do not read.
//!
//! Render timing (GBATEK "DS 3D Overview", "RDLINES_COUNT"): rendering starts
//! at line 214 into a 48-line cache with the render registers live ("not
//! swapped ... must be kept intact during rendering"), so lines 0-47 are drawn
//! at line 214 and line y >= 48 when the display takes line y - 48; a write
//! that changes a render register first finishes the lines due with the old
//! value. The rasteriser itself is whole-frame (docs/nds/accuracy.md).
//! Command timing (docs/nds/3d-timing.md): a command starts once the engine is
//! free and its parameters are in, takes effect at that start, and keeps
//! GXSTAT busy until it ends.

use crate::nds::geometry::{CMD_PARAMS, HD_SUB, floor_div};
use crate::nds::gpuexport::GPU_HEADER;
use crate::nds::*;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

// GBATEK "RDLINES_COUNT": rendering starts in line 214, into a 48-line cache
pub const RENDER_START_LINE: usize = 214;
pub const CACHE_LINES: usize = 48;

pub fn new_gpu3d() -> Gpu3d {
    Gpu3d {
        geo: geometry::new_geometry(),
        ren: render::new_renderer(),
        fifo: VecDeque::with_capacity(512),
        rdlines: 46,
        hd_scale: 1,
        px_need: true,
        // at power-on (line 0) the first frame counts as started 49 lines ago
        render_t0: -((sched::LINES - RENDER_START_LINE) as i64) * sched::LINE_CYCLES,
        ..Default::default()
    }
}

#[inline]
pub fn to_bgr555(p: u32) -> u16 {
    (((p >> 1) & 0x1F) | (((p >> 9) & 0x1F) << 5) | (((p >> 17) & 0x1F) << 10)) as u16
}

#[inline]
pub fn alpha5(p: u32) -> u32 {
    (p >> 24) & 31
}

// ---------------------------------------------------------------------------
// FIFO and command timing

// entries held in the PIPE ahead of the FIFO (GBATEK "DS 3D Geometry Commands")
pub const PIPE: usize = 4;
pub const FIFO_SIZE: usize = 256;
pub const NEVER: i64 = i64::MAX;

/// Bus cycles (33.51 MHz) per command, GBATEK "DS 3D Geometry Commands";
/// NORMAL's lights and the mode-2 extra are added in `cmd_cycles`.
pub const CMD_CYCLES: [i16; 256] = {
    let mut c = [0i16; 256];
    const LIST: &[(usize, i16)] = &[
        (0x10, 1),
        (0x11, 17),
        (0x12, 36),
        (0x13, 17),
        (0x14, 36),
        (0x15, 19),
        (0x16, 34),
        (0x17, 30),
        (0x18, 35),
        (0x19, 31),
        (0x1A, 28),
        (0x1B, 22),
        (0x1C, 22),
        (0x20, 1),
        (0x21, 9),
        (0x22, 1),
        (0x23, 9),
        (0x24, 8),
        (0x25, 8),
        (0x26, 8),
        (0x27, 8),
        (0x28, 8),
        (0x29, 1),
        (0x2A, 1),
        (0x2B, 1),
        (0x30, 4),
        (0x31, 4),
        (0x32, 6),
        (0x33, 1),
        (0x34, 32),
        (0x40, 1),
        (0x41, 1),
        (0x50, 392),
        (0x60, 1),
        (0x70, 103),
        (0x71, 9),
        (0x72, 5),
    ];
    let mut k = 0;
    while k < LIST.len() {
        c[LIST[k].0] = LIST[k].1;
        k += 1;
    }
    c
};
pub const SWAP_CYCLES: i64 = 392;

#[cfg(feature = "test_harness")]
thread_local! {
    /// An untimed Gpu3d (nds_3d_test, nds_2d_test), every command taking no
    /// time.
    pub static SCHED_NIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(feature = "test_harness")]
#[inline]
pub fn untimed() -> bool {
    SCHED_NIL.with(|c| c.get())
}

#[cfg(not(feature = "test_harness"))]
#[inline(always)]
pub fn untimed() -> bool {
    false
}

pub fn cmd_cycles(cmd: u8, mode: usize, attr: u32) -> i64 {
    if untimed() {
        return 0;
    }
    let mut n = CMD_CYCLES[cmd as usize] as i64;
    match cmd {
        // "In MTX_MODE=2 (Simultaneous Set), MTX_MULT/TRANS take additional 30
        // cycles" (GBATEK); MTX_SCALE pays none (3d_timing_cmds SCAL,
        // docs/dev/oracles.md)
        0x18 | 0x19 | 0x1A | 0x1C => {
            if mode == 2 {
                n += 30;
            }
        }
        // NORMAL: GBATEK's 9..12 for 0..4 lights come out 9, 9, 10, 11, 12
        // (3d_timing_cmds NRM, docs/dev/oracles.md)
        0x21 => {
            let lights = (attr & 0xF).count_ones();
            n += lights.saturating_sub(1) as i64;
        }
        _ => {}
    }
    2 * n
}

impl NdsScheduler {
    #[inline]
    pub fn now(&self) -> i64 {
        if untimed() { 0i64 } else { self.now }
    }
}

impl Gpu3d {
    #[inline]
    pub fn write_time(&self, sched: &NdsScheduler) -> i64 {
        core::cmp::max(sched.now(), self.stall_until)
    }

    /// FIFO entries as GXSTAT counts them: the first PIPE entries queued behind
    /// a stalled command sit in the PIPE (3d_status, docs/dev/oracles.md: 40
    /// queued behind SWAP_BUFFERS read as 36).
    #[inline]
    pub fn fifo_level(&self) -> usize {
        core::cmp::min(FIFO_SIZE, self.fifo.len().saturating_sub(PIPE))
    }

    #[inline]
    pub fn fifo_wants_dma(&self) -> bool {
        self.fifo_level() < 128
    }

    #[inline]
    pub fn fifo_irq_mode(&self) -> u32 {
        self.irq_mode
    }

    pub fn run_command(&mut self, cmd: u8, start: i64) {
        self.cur_cmd = cmd;
        self.cur_end = start + cmd_cycles(cmd, self.geo.mode, self.geo.attr);
        if cmd == 0x50 {
            // SWAP_BUFFERS halts the engine until V-blank; its cycles count
            // from there
            self.swap_pending = true;
            self.swap_req = self.ex_params[0] & 3;
            self.cur_end = start;
        } else {
            let np = core::cmp::max(0, CMD_PARAMS[cmd as usize]) as usize;
            self.geo.execute(cmd, &self.ex_params[0..np]);
        }
    }

    /// The queue's next command, its parameter count and start time, if it
    /// starts by `t`.
    #[inline(always)]
    fn next_due(&self, t: i64) -> Option<(u8, usize, i64)> {
        if self.swap_pending || self.fifo.is_empty() {
            return None;
        }
        let cmd = self.fifo[0].cmd;
        let n = core::cmp::max(1, CMD_PARAMS[cmd as usize]) as usize;
        if self.fifo.len() < n {
            return None;
        }
        let start = core::cmp::max(self.cur_end, self.fifo[n - 1].at);
        if start > t { None } else { Some((cmd, n, start)) }
    }

    /// Most calls find nothing due: that test is inline, the commands (with
    /// the geometry inlined, a large frame) out of line.
    #[inline]
    pub fn catch_up(&mut self, _sched: &mut NdsScheduler, t: i64) {
        if self.next_due(t).is_some() {
            self.run_due(t);
        }
    }

    #[inline(never)]
    fn run_due(&mut self, t: i64) {
        while let Some((cmd, n, start)) = self.next_due(t) {
            for i in 0..n {
                self.ex_params[i] = self.fifo.pop_front().unwrap().param;
            }
            self.run_command(cmd, start);
        }
    }

    pub fn wake_at(&self, _sched: &mut NdsScheduler, below: usize) -> i64 {
        if self.fifo_level() < below {
            return NEVER;
        }
        if self.swap_pending {
            return NEVER;
        }
        let mut t = self.cur_end;
        let mut i = 0;
        let mut left = self.fifo.len();
        while i < self.fifo.len() {
            let cmd = self.fifo[i].cmd;
            let n = core::cmp::max(1, CMD_PARAMS[cmd as usize]) as usize;
            if i + n > self.fifo.len() {
                return NEVER;
            }
            let start = core::cmp::max(t, self.fifo[i + n - 1].at);
            left -= n;
            if core::cmp::min(FIFO_SIZE, left.saturating_sub(PIPE)) < below {
                return start;
            }
            if cmd == 0x50 {
                return NEVER;
            }
            t = start + cmd_cycles(cmd, self.geo.mode, self.geo.attr);
            i += n;
        }
        NEVER
    }

    #[inline]
    pub fn raise_level_irq(&self, irq: &mut IrqCtl) {
        match self.irq_mode {
            1 => {
                if self.fifo_level() < 128 {
                    irq.raise_irq(IrqSource::GxFifo);
                }
            }
            2 if self.fifo_level() == 0 => {
                irq.raise_irq(IrqSource::GxFifo);
            }
            _ => {}
        }
    }

    pub fn update_irq(&mut self, irq: &mut IrqCtl, sched: &mut NdsScheduler) {
        if self.irq_mode == 0 {
            return;
        }
        let t = sched.now();
        self.catch_up(sched, t);
        self.raise_level_irq(irq);
    }

    pub fn push(&mut self, irq: &mut IrqCtl, sched: &mut NdsScheduler, cmd: u8, param: u32) {
        let mut t = self.write_time(sched);
        self.catch_up(sched, t);
        // FIFO full: "the STR opcode gets freezed" until the next command
        // leaves the FIFO (GBATEK "Sending Commands by Ports"); behind a
        // pending swap that is V-blank + the swap's 392 cycles
        if !untimed() && self.fifo.len() >= FIFO_SIZE + PIPE {
            t = if self.swap_pending {
                core::cmp::max(t, self.next_vblank + 2 * SWAP_CYCLES)
            } else {
                core::cmp::max(t, self.cur_end)
            };
            self.stall_until = t;
            self.catch_up(sched, t);
        }
        self.fifo.push_back(FifoEntry { cmd, param, at: t });
        self.catch_up(sched, t);
        self.raise_level_irq(irq);
    }

    pub fn next_packed(&mut self, irq: &mut IrqCtl, sched: &mut NdsScheduler) {
        while self.pk_cmds != 0 {
            let c = (self.pk_cmds & 0xFF) as u8;
            self.pk_cmds >>= 8;
            let n = CMD_PARAMS[c as usize];
            if c == 0 || n < 0 {
                continue;
            }
            if n == 0 {
                self.push(irq, sched, c, 0);
                continue;
            }
            self.pk_cmd = c;
            self.pk_left = n as usize;
            return;
        }
    }

    pub fn write_gxfifo(&mut self, irq: &mut IrqCtl, sched: &mut NdsScheduler, v: u32) {
        if self.pk_left > 0 {
            let c = self.pk_cmd;
            self.push(irq, sched, c, v);
            self.pk_left -= 1;
            if self.pk_left == 0 {
                self.next_packed(irq, sched);
            }
        } else {
            self.pk_cmds = v;
            self.next_packed(irq, sched);
        }
    }

    // ---------------------------------------------------------------------------
    // Registers

    pub fn gxstat(&mut self, sched: &mut NdsScheduler) -> u32 {
        let t = sched.now();
        self.catch_up(sched, t);
        let geo = &self.geo;
        let running = t < self.cur_end;
        let busy = running || !self.fifo.is_empty() || self.swap_pending || self.pk_left > 0;
        // bit 0 while a test runs or waits in the queue (Golden Sun: Dark Dawn
        // polls it right after writing BOX_TEST behind a matrix load;
        // 3d_timing_cmds QUE), bit 14 while a push/pop runs (GBATEK);
        // MTX_STORE/RESTORE are not stack-busy (3d_timing_cmds MID)
        let mut testing = running && (0x70u8..=0x72u8).contains(&self.cur_cmd);
        if !testing {
            let mut i = 0;
            while i < self.fifo.len() {
                let cmd = self.fifo[i].cmd;
                if (0x70u8..=0x72u8).contains(&cmd) {
                    testing = true;
                    break;
                }
                i += core::cmp::max(1, CMD_PARAMS[cmd as usize]) as usize;
            }
        }
        let stacking = running && (0x11u8..=0x12u8).contains(&self.cur_cmd);
        (if testing { 1u32 } else { 0 })
            | (if geo.box_result { 2u32 } else { 0 })
            | (((geo.pos_sp & 31) as u32) << 8)
            | (((geo.proj_sp & 1) as u32) << 13)
            | (if stacking { 0x4000u32 } else { 0 })
            | (if geo.stack_error { 0x8000u32 } else { 0 })
            | ((self.fifo_level() as u32) << 16)
            | (if self.fifo_level() < 128 { 1u32 << 25 } else { 0 })
            | (if self.fifo_level() == 0 { 1u32 << 26 } else { 0 })
            | (if busy { 1u32 << 27 } else { 0 })
            | (self.irq_mode << 30)
    }

    pub fn read_reg(&mut self, sched: &mut NdsScheduler, offset: u32) -> u32 {
        if offset >= 0x600 {
            let t = sched.now();
            self.catch_up(sched, t);
        }
        match offset {
            0x060 => {
                let t = sched.now();
                self.catch_up(sched, t);
                self.disp3dcnt | (if self.geo.overflow { 0x2000u32 } else { 0 })
            }
            0x320 => self.rdlines,
            0x600 => self.gxstat(sched),
            0x604 => (self.geo.polys.len() as u32) | ((self.geo.vram_count as u32) << 16),
            0x620..=0x62C => self.geo.pos_result[((offset - 0x620) >> 2) as usize] as u32,
            0x630 => (self.geo.vec_result[0] as u16 as u32) | ((self.geo.vec_result[1] as u16 as u32) << 16),
            0x634 => self.geo.vec_result[2] as u16 as u32,
            0x640..=0x67C => self.geo.clip[((offset - 0x640) >> 2) as usize] as u32,
            0x680..=0x6A0 => {
                let k = ((offset - 0x680) >> 2) as usize;
                self.geo.vec[(k / 3) * 4 + k % 3] as u32
            }
            _ => 0,
        }
    }

    /// Lines of the frame being rendered drawn by master cycle `t`: none before
    /// line 214, the cache's 48 from then on (Assumed: filled at once), then
    /// line y when the display takes line y - 48.
    pub fn due_lines(&self, t: i64) -> usize {
        if untimed() {
            return 192;
        }
        if t < self.render_t0 {
            return 0;
        }
        let first_take = self.render_t0 + (sched::LINES - RENDER_START_LINE) as i64 * sched::LINE_CYCLES;
        if t < first_take {
            return CACHE_LINES;
        }
        core::cmp::min(192, CACHE_LINES + 1 + ((t - first_take) / sched::LINE_CYCLES) as usize)
    }

    pub fn drawing_dots(&self) -> bool {
        !(self.gpu_on && self.gpu_skip && self.hd_scale <= 1 && !self.px_need)
    }
}

/// The HD renderer's colour buffer (a field path, so the borrow stays on
/// `g.hd2/hd3/hd4`).
macro_rules! hd_color {
    ($g:expr) => {
        match $g.hd_scale {
            2 => &$g.hd2.as_ref().unwrap().color[..],
            3 => &$g.hd3.as_ref().unwrap().color[..],
            _ => &$g.hd4.as_ref().unwrap().color[..],
        }
    };
}
macro_rules! hd_color_mut {
    ($g:expr) => {
        match $g.hd_scale {
            2 => &mut $g.hd2.as_mut().unwrap().color[..],
            3 => &mut $g.hd3.as_mut().unwrap().color[..],
            _ => &mut $g.hd4.as_mut().unwrap().color[..],
        }
    };
}

impl Gpu3d {
    pub fn draw_lines(&mut self, vram: &mut Vram, n: usize) {
        if n <= self.done_lines {
            return;
        }
        if !self.scratch_ok {
            self.render_frame(vram);
            self.scratch_ok = true;
        }
        if self.px_ok {
            let a = self.done_lines * 256;
            let b = n * 256;
            self.frame[a..b].copy_from_slice(&self.ren.color[a..b]);
        }
        if self.hd_scale > 1 {
            let k = self.hd_scale;
            let row = 256 * k * k;
            let a = self.done_lines * row;
            let b = n * row;
            let src = hd_color!(self);
            self.hd_frame[a..b].copy_from_slice(&src[a..b]);
        }
        self.done_lines = n;
    }

    pub fn render_reg_changing(&mut self, vram: &mut Vram, sched: &NdsScheduler) {
        let n = self.due_lines(sched.now());
        self.draw_lines(vram, n);
        self.scratch_ok = false;
    }

    pub fn write_reg(
        &mut self,
        vram: &mut Vram,
        irq: &mut IrqCtl,
        sched: &mut NdsScheduler,
        offset: u32,
        v: u32,
        mask: u32,
    ) {
        match offset {
            0x060 => {
                let t = sched.now();
                self.catch_up(sched, t);
                let w = v & mask;
                let nv = (self.disp3dcnt & !(mask & 0x4FFFu32)) | (w & 0x4FFFu32);
                if ((nv ^ self.disp3dcnt) & 0x4FFFu32) != 0 {
                    self.render_reg_changing(vram, sched);
                }
                self.disp3dcnt = nv;
                if (w & 0x1000) != 0 {
                    self.disp3dcnt &= !0x1000u32;
                }
                if (w & 0x2000) != 0 {
                    self.geo.overflow = false;
                }
            }
            0x320..=0x3BC => {
                let i = ((offset - 0x320) >> 2) as usize;
                let nv = (self.ren.regs[i] & !mask) | (v & mask);
                if nv != self.ren.regs[i] {
                    self.render_reg_changing(vram, sched);
                }
                self.ren.regs[i] = nv;
            }
            0x400..=0x43C => self.write_gxfifo(irq, sched, v),
            0x440..=0x5FC => {
                let cmd = ((offset - 0x400) >> 2) as u8;
                if CMD_PARAMS[cmd as usize] >= 0 {
                    self.push(irq, sched, cmd, v);
                }
            }
            0x600 => {
                let t = sched.now();
                self.catch_up(sched, t);
                let m = mask & 0xC000_0000u32;
                self.irq_mode = (((self.irq_mode << 30) & !m) | (v & m)) >> 30;
                if (v & mask & 0x8000) != 0 {
                    self.geo.ack_stack_error();
                }
                self.update_irq(irq, sched);
            }
            // DISP_1DOT_DEPTH is not through the FIFO: it applies to every
            // polygon not yet assembled, queued ones included (GBATEK)
            0x610 => {
                let t = sched.now();
                self.catch_up(sched, t);
                if (mask & 0xFFFF) != 0 {
                    self.geo.one_dot_depth = v & 0x7FFF;
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------------------
    // Frame hooks

    /// Line 192: a pending SWAP_BUFFERS hands the geometry buffer to the
    /// renderer and the engine resumes 392 cycles later; the next frame renders
    /// afresh; the frame just shown latches RDLINES_COUNT and underflow.
    pub fn on_vblank(&mut self, irq: &mut IrqCtl, sched: &mut NdsScheduler) {
        let t = sched.now();
        self.catch_up(sched, t);
        if self.swap_pending {
            if self.last_is_cur {
                core::mem::swap(&mut self.last_polys, &mut self.polys);
                core::mem::swap(&mut self.last_verts, &mut self.verts);
                core::mem::swap(&mut self.last_hpos, &mut self.hpos);
                self.last_is_cur = false;
            }
            core::mem::swap(&mut self.polys, &mut self.geo.polys);
            core::mem::swap(&mut self.verts, &mut self.geo.verts);
            core::mem::swap(&mut self.hpos, &mut self.geo.hpos);
            self.geo.reset_ram();
            self.ren_param = self.geo_param;
            self.geo_param = self.swap_req;
            self.swap_pending = false;
            self.cur_end = t + (if untimed() { 0i64 } else { 2 * SWAP_CYCLES });
            self.catch_up(sched, t);
            self.update_irq(irq, sched);
        }
        if self.rendered {
            self.rdlines = self.ren.rdlines;
            if self.ren.underflow {
                self.disp3dcnt |= 0x1000;
            }
        }
        self.rendered = false;
        self.render_t0 = t + (RENDER_START_LINE - 192) as i64 * sched::LINE_CYCLES;
        self.done_lines = 0;
        self.scratch_ok = false;
        self.px_need = true;
        self.gpu_idle = false;
    }

    pub fn render_hd(&mut self, vram: &Vram) {
        let k = self.hd_scale;
        let exact = self.hpos.len() == self.verts.len();
        self.hd_verts.resize(self.verts.len(), Vertex::default());
        for i in 0..self.verts.len() {
            let mut v = self.verts[i].clone();
            if exact {
                v.sx = floor_div(self.hpos[i][0] as i64 * k as i64, HD_SUB) as i32;
                v.sy = floor_div(self.hpos[i][1] as i64 * k as i64, HD_SUB) as i32;
            } else {
                v.sx = v.sx * k as i32 + (k / 2) as i32;
                v.sy = v.sy * k as i32 + (k / 2) as i32;
            }
            self.hd_verts[i] = v;
        }
        match k {
            2 => self.hd2.as_mut().unwrap().regs = self.ren.regs,
            3 => self.hd3.as_mut().unwrap().regs = self.ren.regs,
            _ => self.hd4.as_mut().unwrap().regs = self.ren.regs,
        }
        match k {
            2 => render::render_frame(
                self.hd2.as_mut().unwrap(),
                vram,
                &self.polys,
                &self.hd_verts,
                self.disp3dcnt,
                self.ren_param,
                &mut self.raster,
            ),
            3 => render::render_frame(
                self.hd3.as_mut().unwrap(),
                vram,
                &self.polys,
                &self.hd_verts,
                self.disp3dcnt,
                self.ren_param,
                &mut self.raster,
            ),
            _ => render::render_frame(
                self.hd4.as_mut().unwrap(),
                vram,
                &self.polys,
                &self.hd_verts,
                self.disp3dcnt,
                self.ren_param,
                &mut self.raster,
            ),
        }
    }
}

// Scenes exported and texture images built by any core in this process,
// never reset: a host keeps its uploads across cores and knows an export by
// these numbers, so they cannot belong to one machine.
static SCENE_SERIAL: AtomicU32 = AtomicU32::new(0);
static TEX_SERIAL: AtomicU32 = AtomicU32::new(0);

/// Late parts (render-register writes mid-frame) exported per frame.
pub const GPU_LATE_MAX: usize = 8;

impl Gpu3d {
    pub fn export_gpu(&mut self, vram: &Vram, reused: bool) {
        if self.gpu_idle {
            self.gpu_owed = true;
            return;
        }
        if !reused || self.gpu_owed {
            self.gpu_owed = false;
            if self.gpu_tex_gen != vram.tex_gen || self.gpu_tex.is_empty() {
                gpuexport::slot_images(vram, &mut self.gpu_tex, &mut self.gpu_pal);
                self.gpu_tex_gen = vram.tex_gen;
                self.gpu_tex_ver = TEX_SERIAL.fetch_add(1, Relaxed) + 1;
            }
            self.gpu_gen = SCENE_SERIAL.fetch_add(1, Relaxed) + 1;
            gpuexport::export_scene(
                &mut self.gpu_last,
                &self.polys,
                &self.verts,
                &self.hpos,
                self.disp3dcnt,
                self.ren_param,
                &self.ren.regs,
                self.gpu_gen,
                self.gpu_tex_ver,
            );
        }
        if self.gpu_last.is_empty() {
            return;
        }
        if self.done_lines == 0 {
            if self.gpu_scene.len() < GPU_HEADER || self.gpu_scene[6] != self.gpu_last[6] {
                self.gpu_scene = self.gpu_last.clone();
            }
            self.gpu_late.clear();
            self.gpu_late_line.clear();
        } else {
            let frame = self.gpu_frame + 1;
            if self.gpu_late_frame != frame {
                self.gpu_late.clear();
                self.gpu_late_line.clear();
                self.gpu_late_frame = frame;
            }
            // A host renders each part with buffers of its own, so a frame
            // that rewrites the render registers on every line would ask for
            // ~190 of them: past the cap the last part takes the newest scene.
            if self.gpu_late.len() < GPU_LATE_MAX {
                self.gpu_late.push(self.gpu_last.clone());
                self.gpu_late_line.push(self.done_lines);
            } else if let Some(last) = self.gpu_late.last_mut() {
                last.clone_from(&self.gpu_last);
            }
        }
    }

    pub fn set_gpu(&mut self, on: bool) {
        if on == self.gpu_on {
            return;
        }
        self.gpu_on = on;
        self.geo.hd_on = on || self.hd_scale > 1;
        if !self.geo.hd_on {
            self.geo.hpos.clear();
            self.hpos.clear();
        }
        self.reuse_ok = false;
        self.scratch_ok = false;
    }

    pub fn set_hd(&mut self, scale: usize) {
        let k = scale.clamp(1, 4);
        if k == self.hd_scale {
            return;
        }
        self.hd_scale = k;
        self.geo.hd_on = k > 1 || self.gpu_on;
        self.geo.hpos.clear();
        self.hpos.clear();
        self.hd2 = None;
        self.hd3 = None;
        self.hd4 = None;
        match k {
            2 => self.hd2 = Some(Box::new(render::new_renderer_hd::<2>())),
            3 => self.hd3 = Some(Box::new(render::new_renderer_hd::<3>())),
            4 => self.hd4 = Some(Box::new(render::new_renderer_hd::<4>())),
            _ => {}
        }
        if k == 1 {
            self.hd_frame = Vec::new();
            return;
        }
        self.hd_frame = vec![0u32; 256 * k * 192 * k];
        for y in 0..192 * k {
            for x in 0..256 * k {
                self.hd_frame[y * 256 * k + x] = self.frame[(y / k) * 256 + x / k];
            }
        }
        self.reuse_ok = false;
        self.scratch_ok = false;
    }

    /// Threads the software rasteriser draws a frame on (1: the caller's
    /// only; the web targets keep 1). The frame comes out the same.
    pub fn set_raster_threads(&mut self, n: usize) {
        self.raster.set_threads(n);
    }

    pub fn hd_restart(&mut self, vram: &mut Vram) {
        if self.hd_scale <= 1 {
            return;
        }
        let k = self.hd_scale;
        self.geo.hpos.clear();
        self.hpos.clear();
        for y in 0..192 * k {
            for x in 0..256 * k {
                self.hd_frame[y * 256 * k + x] = self.frame[(y / k) * 256 + x / k];
            }
        }
        self.reuse_ok = false;
        if self.scratch_ok {
            self.render_hd(vram);
        }
    }

    pub fn hd_side(&self) -> Hd3dSide {
        let mut result = Hd3dSide {
            geo_hpos: self.geo.hpos.clone(),
            hpos: self.hpos.clone(),
            frame: self.hd_frame.clone(),
            color: Vec::new(),
        };
        if self.hd_scale > 1 {
            result.color = hd_color!(self)[..self.hd_frame.len()].to_vec();
        }
        result
    }

    pub fn set_hd_side(&mut self, s: Hd3dSide) {
        self.geo.hpos = s.geo_hpos;
        self.hpos = s.hpos;
        self.hd_frame = s.frame;
        if self.hd_scale > 1 && s.color.len() == self.hd_frame.len() {
            hd_color_mut!(self)[..s.color.len()].copy_from_slice(&s.color);
        }
    }
}

impl Gpu3d {
    /// The renderer reads only the swapped lists, DISP3DCNT, the swap
    /// parameter, the render registers and the slots (`tex_gen`), so a frame
    /// whose inputs equal the last one's is not drawn again: a game standing
    /// still re-submits the same scene (docs/nds/perf.md "3D frame reuse").
    pub fn render_frame(&mut self, vram: &mut Vram) {
        if self.reuse_ok
            && self.reuse_on
            && self.last_gen == vram.tex_gen
            && self.last_disp3dcnt == self.disp3dcnt
            && self.last_param == self.ren_param
            && self.last_regs == self.ren.regs
            && (self.last_is_cur
                || (self.last_polys == self.polys
                    && self.last_verts == self.verts
                    && ((self.hd_scale <= 1 && !self.gpu_on) || self.last_hpos == self.hpos)))
            && (self.px_ok || !self.drawing_dots())
        {
            self.rendered = true;
            self.reused += 1;
            if self.gpu_on {
                self.export_gpu(vram, true);
            }
            return;
        }
        if self.drawing_dots() {
            render::render_frame(
                &mut self.ren,
                vram,
                &self.polys,
                &self.verts,
                self.disp3dcnt,
                self.ren_param,
                &mut self.raster,
            );
            self.px_ok = true;
        } else {
            if render::costs_fit(&mut self.ren, &self.polys, &self.verts) {
                self.cost_fits += 1;
            } else {
                render::render_costs(&mut self.ren, vram, &self.polys, &self.verts, self.disp3dcnt, self.ren_param);
            }
            self.px_ok = false;
        }
        self.rendered = true;
        if self.hd_scale > 1 {
            self.render_hd(vram);
        }
        if self.gpu_on {
            self.export_gpu(vram, false);
        }
        if self.reuse_on {
            self.reuse_ok = true;
            self.last_gen = vram.tex_gen;
            self.last_disp3dcnt = self.disp3dcnt;
            self.last_param = self.ren_param;
            self.last_regs = self.ren.regs;
            self.last_is_cur = true;
        }
    }

    pub fn render_line(&mut self, vram: &mut Vram, sched: &NdsScheduler, y: usize) {
        let n = core::cmp::max(y + 1, self.due_lines(sched.now()));
        self.draw_lines(vram, n);
        let a = y * 256;
        self.line.copy_from_slice(&self.frame[a..a + 256]);
    }

    pub fn touch_line(&mut self, vram: &mut Vram, sched: &NdsScheduler, y: usize) {
        let n = core::cmp::max(y + 1, self.due_lines(sched.now()));
        self.draw_lines(vram, n);
    }

    pub fn settle_dots(&mut self, vram: &Vram) {
        if self.scratch_ok && !self.px_ok {
            render::render_frame(
                &mut self.ren,
                vram,
                &self.polys,
                &self.verts,
                self.disp3dcnt,
                self.ren_param,
                &mut self.raster,
            );
            self.px_ok = true;
            let b = self.done_lines * 256;
            self.frame[..b].copy_from_slice(&self.ren.color[..b]);
        }
    }

    pub fn set_gpu_skip(&mut self, on: bool) {
        self.gpu_skip = on;
        if !self.px_ok {
            self.scratch_ok = false;
            self.reuse_ok = false;
        }
    }
}
