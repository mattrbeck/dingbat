//! Port of src/dingbat/nds/gpu3d/gpu3d.nim.
//!
//! PORT: the cursors `vram`, `irq` (= n.irq9) and `sched` are parameters,
//! in that order, after the Gpu3d. A machine always has a scheduler and an
//! IrqCtl, so Nim's `g.irq == nil` paths are dead and dropped; `g.sched ==
//! nil` (untimed unit tests) is `untimed()`, settable only under
//! `test_harness` (`sched_nil`); procs that read the cursor only for that test
//! (cmd_cycles, due_lines, now's `g`) do not take it, and catch_up / wake_at
//! keep the `sched` parameter PORT_NOTES fixes but do not read it.
//! The `{.push quirky.}` pragma is dropped.

use crate::nds::geometry::{CMD_PARAMS, HD_SUB, floor_div};
use crate::nds::gpuexport::GPU_HEADER;
use crate::nds::*;
use std::cell::Cell;

pub const RENDER_START_LINE: isize = 214;
pub const CACHE_LINES: isize = 48;

pub fn new_gpu3d() -> Gpu3d {
    // PORT: the vram/irq cursor parameters are gone.
    Gpu3d {
        geo: geometry::new_geometry(),
        ren: render::new_renderer(),
        fifo: VecDeque::with_capacity(512),
        rdlines: 46,
        hd_scale: 1,
        px_need: true,
        render_t0: -((sched::LINES as isize - RENDER_START_LINE) as i64) * sched::LINE_CYCLES as i64,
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

pub const PIPE: isize = 4;
pub const FIFO_SIZE: isize = 256;
pub const NEVER: i64 = i64::MAX;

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
    /// Nim's `g.sched == nil`: an untimed Gpu3d (tests/nds_3d_test.nim,
    /// nds_2d_test.nim), every command taking no time. The tests set it
    /// where the Nim leaves `sched` nil.
    pub static sched_nil: Cell<bool> = const { Cell::new(false) };
}

#[cfg(feature = "test_harness")]
#[inline]
pub fn untimed() -> bool {
    sched_nil.with(|c| c.get())
}

#[cfg(not(feature = "test_harness"))]
#[inline(always)]
pub fn untimed() -> bool {
    false
}

pub fn cmd_cycles(cmd: u8, mode: isize, attr: u32) -> i64 {
    if untimed() {
        return 0;
    }
    let mut n = CMD_CYCLES[cmd as usize] as i64;
    match cmd {
        0x18 | 0x19 | 0x1A | 0x1C => {
            if mode == 2 {
                n += 30;
            }
        }
        0x21 => {
            let mut lights = 0isize;
            for i in 0..=3u32 {
                if (attr & (1u32 << i)) != 0 {
                    lights += 1;
                }
            }
            n += core::cmp::max(0, lights - 1) as i64;
        }
        _ => {}
    }
    2 * n
}

#[inline]
pub fn now(sched: &NdsScheduler) -> i64 {
    if untimed() { 0i64 } else { sched.now }
}

#[inline]
pub fn write_time(g: &Gpu3d, sched: &NdsScheduler) -> i64 {
    core::cmp::max(now(sched), g.stall_until)
}

#[inline]
pub fn fifo_level(g: &Gpu3d) -> isize {
    core::cmp::min(FIFO_SIZE, core::cmp::max(0, g.fifo.len() as isize - PIPE))
}

#[inline]
pub fn fifo_wants_dma(g: &Gpu3d) -> bool {
    fifo_level(g) < 128
}

#[inline]
pub fn fifo_irq_mode(g: &Gpu3d) -> u32 {
    g.irq_mode
}

pub fn run_command(g: &mut Gpu3d, cmd: u8, start: i64) {
    g.cur_cmd = cmd;
    g.cur_end = start + cmd_cycles(cmd, g.geo.mode, g.geo.attr);
    if cmd == 0x50 {
        g.swap_pending = true;
        g.swap_req = g.ex_params[0] & 3;
        g.cur_end = start;
    } else {
        let np = core::cmp::max(0, CMD_PARAMS[cmd as usize] as isize) as usize;
        geometry::execute(&mut g.geo, cmd, &g.ex_params[0..np]);
    }
}

pub fn catch_up(g: &mut Gpu3d, _sched: &mut NdsScheduler, t: i64) {
    while !g.swap_pending && g.fifo.len() > 0 {
        let cmd = g.fifo[0].cmd;
        let n = core::cmp::max(1, CMD_PARAMS[cmd as usize] as isize);
        if (g.fifo.len() as isize) < n {
            return;
        }
        let start = core::cmp::max(g.cur_end, g.fifo[(n - 1) as usize].at);
        if start > t {
            return;
        }
        for i in 0..n as usize {
            g.ex_params[i] = g.fifo.pop_front().unwrap().param;
        }
        run_command(g, cmd, start);
    }
}

pub fn wake_at(g: &mut Gpu3d, _sched: &mut NdsScheduler, below: isize) -> i64 {
    if fifo_level(g) < below {
        return NEVER;
    }
    if g.swap_pending {
        return NEVER;
    }
    let mut t = g.cur_end;
    let mut i = 0isize;
    let mut left = g.fifo.len() as isize;
    while i < g.fifo.len() as isize {
        let cmd = g.fifo[i as usize].cmd;
        let n = core::cmp::max(1, CMD_PARAMS[cmd as usize] as isize);
        if i + n > g.fifo.len() as isize {
            return NEVER;
        }
        let start = core::cmp::max(t, g.fifo[(i + n - 1) as usize].at);
        left -= n;
        if core::cmp::min(FIFO_SIZE, core::cmp::max(0, left - PIPE)) < below {
            return start;
        }
        if cmd == 0x50 {
            return NEVER;
        }
        t = start + cmd_cycles(cmd, g.geo.mode, g.geo.attr);
        i += n;
    }
    NEVER
}

#[inline]
pub fn raise_level_irq(g: &mut Gpu3d, irq: &mut IrqCtl) {
    match g.irq_mode {
        1 => {
            if fifo_level(g) < 128 {
                irq::raise_irq(irq, irqGxFifo);
            }
        }
        2 => {
            if fifo_level(g) == 0 {
                irq::raise_irq(irq, irqGxFifo);
            }
        }
        _ => {}
    }
}

pub fn update_irq(g: &mut Gpu3d, irq: &mut IrqCtl, sched: &mut NdsScheduler) {
    if g.irq_mode == 0 {
        return;
    }
    let t = now(sched);
    catch_up(g, sched, t);
    raise_level_irq(g, irq);
}

pub fn push(g: &mut Gpu3d, irq: &mut IrqCtl, sched: &mut NdsScheduler, cmd: u8, param: u32) {
    let mut t = write_time(g, sched);
    catch_up(g, sched, t);
    if !untimed() && g.fifo.len() as isize >= FIFO_SIZE + PIPE {
        t = if g.swap_pending {
            core::cmp::max(t, g.next_vblank + 2 * SWAP_CYCLES)
        } else {
            core::cmp::max(t, g.cur_end)
        };
        g.stall_until = t;
        catch_up(g, sched, t);
    }
    g.fifo.push_back(FifoEntry { cmd, param, at: t });
    catch_up(g, sched, t);
    raise_level_irq(g, irq);
}

pub fn next_packed(g: &mut Gpu3d, irq: &mut IrqCtl, sched: &mut NdsScheduler) {
    while g.pk_cmds != 0 {
        let c = (g.pk_cmds & 0xFF) as u8;
        g.pk_cmds = g.pk_cmds >> 8;
        let n = CMD_PARAMS[c as usize];
        if c == 0 || n < 0 {
            continue;
        }
        if n == 0 {
            push(g, irq, sched, c, 0);
            continue;
        }
        g.pk_cmd = c;
        g.pk_left = n as isize;
        return;
    }
}

pub fn write_gxfifo(g: &mut Gpu3d, irq: &mut IrqCtl, sched: &mut NdsScheduler, v: u32) {
    if g.pk_left > 0 {
        let c = g.pk_cmd;
        push(g, irq, sched, c, v);
        g.pk_left -= 1;
        if g.pk_left == 0 {
            next_packed(g, irq, sched);
        }
    } else {
        g.pk_cmds = v;
        next_packed(g, irq, sched);
    }
}

// ---------------------------------------------------------------------------
// Registers

pub fn gxstat(g: &mut Gpu3d, sched: &mut NdsScheduler) -> u32 {
    let t = now(sched);
    catch_up(g, sched, t);
    let geo = &g.geo;
    let running = t < g.cur_end;
    let busy = running || g.fifo.len() > 0 || g.swap_pending || g.pk_left > 0;
    let testing = running && (0x70u8..=0x72u8).contains(&g.cur_cmd);
    let stacking = running && (0x11u8..=0x12u8).contains(&g.cur_cmd);
    (if testing { 1u32 } else { 0 })
        | (if geo.box_result { 2u32 } else { 0 })
        | (((geo.pos_sp & 31) as u32) << 8)
        | (((geo.proj_sp & 1) as u32) << 13)
        | (if stacking { 0x4000u32 } else { 0 })
        | (if geo.stack_error { 0x8000u32 } else { 0 })
        | ((fifo_level(g) as u32) << 16)
        | (if fifo_level(g) < 128 { 1u32 << 25 } else { 0 })
        | (if fifo_level(g) == 0 { 1u32 << 26 } else { 0 })
        | (if busy { 1u32 << 27 } else { 0 })
        | (g.irq_mode << 30)
}

pub fn read_reg(g: &mut Gpu3d, sched: &mut NdsScheduler, offset: u32) -> u32 {
    if offset >= 0x600 {
        let t = now(sched);
        catch_up(g, sched, t);
    }
    match offset {
        0x060 => {
            let t = now(sched);
            catch_up(g, sched, t);
            g.disp3dcnt | (if g.geo.overflow { 0x2000u32 } else { 0 })
        }
        0x320 => g.rdlines,
        0x600 => gxstat(g, sched),
        0x604 => (g.geo.polys.len() as u32) | ((g.geo.vram_count as u32) << 16),
        0x620..=0x62C => g.geo.pos_result[((offset - 0x620) >> 2) as usize] as u32,
        0x630 => (g.geo.vec_result[0] as u16 as u32) | ((g.geo.vec_result[1] as u16 as u32) << 16),
        0x634 => g.geo.vec_result[2] as u16 as u32,
        0x640..=0x67C => g.geo.clip[((offset - 0x640) >> 2) as usize] as u32,
        0x680..=0x6A0 => {
            let k = ((offset - 0x680) >> 2) as isize;
            g.geo.vec[((k / 3) * 4 + k % 3) as usize] as u32
        }
        _ => 0,
    }
}

pub fn due_lines(g: &Gpu3d, t: i64) -> isize {
    if untimed() {
        return 192;
    }
    if t < g.render_t0 {
        return 0;
    }
    let first_take = g.render_t0 + (sched::LINES as isize - RENDER_START_LINE) as i64 * sched::LINE_CYCLES as i64;
    if t < first_take {
        return CACHE_LINES;
    }
    core::cmp::min(192, CACHE_LINES + 1 + ((t - first_take) / sched::LINE_CYCLES as i64) as isize)
}

pub fn drawing_dots(g: &Gpu3d) -> bool {
    !(g.gpu_on && g.gpu_skip && g.hd_scale <= 1 && !g.px_need)
}

/// Nim `hd_color(g)`: the HD renderer's colour buffer (a field path, so the
/// borrow stays on `g.hd2/hd3/hd4`).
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

pub fn draw_lines(g: &mut Gpu3d, vram: &mut Vram, n: isize) {
    if n <= g.done_lines {
        return;
    }
    if !g.scratch_ok {
        render_frame(g, vram);
        g.scratch_ok = true;
    }
    if g.px_ok {
        let a = (g.done_lines * 256) as usize;
        let b = (n * 256) as usize;
        g.frame[a..b].copy_from_slice(&g.ren.color[a..b]);
    }
    if g.hd_scale > 1 {
        let k = g.hd_scale;
        let row = 256 * k * k;
        let a = (g.done_lines * row) as usize;
        let b = (n * row) as usize;
        let src = hd_color!(g);
        g.hd_frame[a..b].copy_from_slice(&src[a..b]);
    }
    g.done_lines = n;
}

pub fn render_reg_changing(g: &mut Gpu3d, vram: &mut Vram, sched: &mut NdsScheduler) {
    let n = due_lines(g, now(sched));
    draw_lines(g, vram, n);
    g.scratch_ok = false;
}

pub fn write_reg(
    g: &mut Gpu3d,
    vram: &mut Vram,
    irq: &mut IrqCtl,
    sched: &mut NdsScheduler,
    offset: u32,
    v: u32,
    mask: u32,
) {
    match offset {
        0x060 => {
            let t = now(sched);
            catch_up(g, sched, t);
            let w = v & mask;
            let nv = (g.disp3dcnt & !(mask & 0x4FFFu32)) | (w & 0x4FFFu32);
            if ((nv ^ g.disp3dcnt) & 0x4FFFu32) != 0 {
                render_reg_changing(g, vram, sched);
            }
            g.disp3dcnt = nv;
            if (w & 0x1000) != 0 {
                g.disp3dcnt = g.disp3dcnt & !0x1000u32;
            }
            if (w & 0x2000) != 0 {
                g.geo.overflow = false;
            }
        }
        0x320..=0x3BC => {
            let i = ((offset - 0x320) >> 2) as usize;
            let nv = (g.ren.regs[i] & !mask) | (v & mask);
            if nv != g.ren.regs[i] {
                render_reg_changing(g, vram, sched);
            }
            g.ren.regs[i] = nv;
        }
        0x400..=0x43C => write_gxfifo(g, irq, sched, v),
        0x440..=0x5FC => {
            let cmd = ((offset - 0x400) >> 2) as u8;
            if CMD_PARAMS[cmd as usize] >= 0 {
                push(g, irq, sched, cmd, v);
            }
        }
        0x600 => {
            let t = now(sched);
            catch_up(g, sched, t);
            let m = mask & 0xC000_0000u32;
            g.irq_mode = (((g.irq_mode << 30) & !m) | (v & m)) >> 30;
            if (v & mask & 0x8000) != 0 {
                geometry::ack_stack_error(&mut g.geo);
            }
            update_irq(g, irq, sched);
        }
        0x610 => {
            let t = now(sched);
            catch_up(g, sched, t);
            if (mask & 0xFFFF) != 0 {
                g.geo.one_dot_depth = v & 0x7FFF;
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Frame hooks

pub fn on_vblank(g: &mut Gpu3d, irq: &mut IrqCtl, sched: &mut NdsScheduler) {
    let t = now(sched);
    catch_up(g, sched, t);
    if g.swap_pending {
        if g.last_is_cur {
            core::mem::swap(&mut g.last_polys, &mut g.polys);
            core::mem::swap(&mut g.last_verts, &mut g.verts);
            core::mem::swap(&mut g.last_hpos, &mut g.hpos);
            g.last_is_cur = false;
        }
        core::mem::swap(&mut g.polys, &mut g.geo.polys);
        core::mem::swap(&mut g.verts, &mut g.geo.verts);
        core::mem::swap(&mut g.hpos, &mut g.geo.hpos);
        geometry::reset_ram(&mut g.geo);
        g.ren_param = g.geo_param;
        g.geo_param = g.swap_req;
        g.swap_pending = false;
        g.cur_end = t + (if untimed() { 0i64 } else { 2 * SWAP_CYCLES });
        catch_up(g, sched, t);
        update_irq(g, irq, sched);
    }
    if g.rendered {
        g.rdlines = g.ren.rdlines;
        if g.ren.underflow {
            g.disp3dcnt = g.disp3dcnt | 0x1000;
        }
    }
    g.rendered = false;
    g.render_t0 = t + (RENDER_START_LINE - 192) as i64 * sched::LINE_CYCLES as i64;
    g.done_lines = 0;
    g.scratch_ok = false;
    g.px_need = true;
    g.gpu_idle = false;
}

pub fn render_hd(g: &mut Gpu3d, vram: &mut Vram) {
    let k = g.hd_scale;
    let exact = g.hpos.len() == g.verts.len();
    g.hd_verts.resize(g.verts.len(), Vertex::default());
    for i in 0..g.verts.len() {
        let mut v = g.verts[i].clone();
        if exact {
            v.sx = floor_div(g.hpos[i][0] as i64 * k as i64, HD_SUB as i64) as i32;
            v.sy = floor_div(g.hpos[i][1] as i64 * k as i64, HD_SUB as i64) as i32;
        } else {
            v.sx = v.sx * k as i32 + (k / 2) as i32;
            v.sy = v.sy * k as i32 + (k / 2) as i32;
        }
        g.hd_verts[i] = v;
    }
    match k {
        2 => g.hd2.as_mut().unwrap().regs = g.ren.regs,
        3 => g.hd3.as_mut().unwrap().regs = g.ren.regs,
        _ => g.hd4.as_mut().unwrap().regs = g.ren.regs,
    }
    match k {
        2 => render::render_frame(g.hd2.as_mut().unwrap(), vram, &g.polys, &g.hd_verts, g.disp3dcnt, g.ren_param),
        3 => render::render_frame(g.hd3.as_mut().unwrap(), vram, &g.polys, &g.hd_verts, g.disp3dcnt, g.ren_param),
        _ => render::render_frame(g.hd4.as_mut().unwrap(), vram, &g.polys, &g.hd_verts, g.disp3dcnt, g.ren_param),
    }
}

thread_local! {
    /// Scenes exported by any core in this process (never reset).
    pub static scene_serial: Cell<u32> = const { Cell::new(0) };
    /// Texture images built by any core in this process (never reset).
    pub static tex_serial: Cell<u32> = const { Cell::new(0) };
}

pub fn export_gpu(g: &mut Gpu3d, vram: &mut Vram, reused: bool) {
    if g.gpu_idle {
        g.gpu_owed = true;
        return;
    }
    if !reused || g.gpu_owed {
        g.gpu_owed = false;
        if g.gpu_tex_gen != vram.tex_gen || g.gpu_tex.len() == 0 {
            gpuexport::slot_images(vram, &mut g.gpu_tex, &mut g.gpu_pal);
            g.gpu_tex_gen = vram.tex_gen;
            tex_serial.with(|s| s.set(s.get() + 1));
            g.gpu_tex_ver = tex_serial.with(|s| s.get());
        }
        scene_serial.with(|s| s.set(s.get() + 1));
        g.gpu_gen = scene_serial.with(|s| s.get());
        gpuexport::export_scene(
            &mut g.gpu_last,
            &g.polys,
            &g.verts,
            &g.hpos,
            g.disp3dcnt,
            g.ren_param,
            &g.ren.regs,
            g.gpu_gen,
            g.gpu_tex_ver,
        );
    }
    if g.gpu_last.len() == 0 {
        return;
    }
    if g.done_lines == 0 {
        if (g.gpu_scene.len() as isize) < GPU_HEADER || g.gpu_scene[6] != g.gpu_last[6] {
            g.gpu_scene = g.gpu_last.clone();
        }
        g.gpu_late.clear();
        g.gpu_late_line.clear();
    } else {
        let frame = g.gpu_frame + 1;
        if g.gpu_late_frame != frame {
            g.gpu_late.clear();
            g.gpu_late_line.clear();
            g.gpu_late_frame = frame;
        }
        g.gpu_late.push(g.gpu_last.clone());
        g.gpu_late_line.push(g.done_lines);
    }
}

pub fn set_gpu(g: &mut Gpu3d, on: bool) {
    if on == g.gpu_on {
        return;
    }
    g.gpu_on = on;
    g.geo.hd_on = on || g.hd_scale > 1;
    if !g.geo.hd_on {
        g.geo.hpos.clear();
        g.hpos.clear();
    }
    g.reuse_ok = false;
    g.scratch_ok = false;
}

pub fn set_hd(g: &mut Gpu3d, scale: isize) {
    let k = scale.clamp(1, 4);
    if k == g.hd_scale {
        return;
    }
    g.hd_scale = k;
    g.geo.hd_on = k > 1 || g.gpu_on;
    g.geo.hpos.clear();
    g.hpos.clear();
    g.hd2 = None;
    g.hd3 = None;
    g.hd4 = None;
    match k {
        2 => g.hd2 = Some(Box::new(render::new_renderer_hd::<2>())),
        3 => g.hd3 = Some(Box::new(render::new_renderer_hd::<3>())),
        4 => g.hd4 = Some(Box::new(render::new_renderer_hd::<4>())),
        _ => {}
    }
    if k == 1 {
        g.hd_frame = Vec::new();
        return;
    }
    g.hd_frame = vec![0u32; (256 * k * 192 * k) as usize];
    for y in 0..192 * k {
        for x in 0..256 * k {
            g.hd_frame[(y * 256 * k + x) as usize] = g.frame[((y / k) * 256 + x / k) as usize];
        }
    }
    g.reuse_ok = false;
    g.scratch_ok = false;
}

pub fn hd_restart(g: &mut Gpu3d, vram: &mut Vram) {
    if g.hd_scale <= 1 {
        return;
    }
    let k = g.hd_scale;
    g.geo.hpos.clear();
    g.hpos.clear();
    for y in 0..192 * k {
        for x in 0..256 * k {
            g.hd_frame[(y * 256 * k + x) as usize] = g.frame[((y / k) * 256 + x / k) as usize];
        }
    }
    g.reuse_ok = false;
    if g.scratch_ok {
        render_hd(g, vram);
    }
}

pub fn hd_side(g: &Gpu3d) -> Hd3dSide {
    let mut result =
        Hd3dSide { geo_hpos: g.geo.hpos.clone(), hpos: g.hpos.clone(), frame: g.hd_frame.clone(), color: Vec::new() };
    if g.hd_scale > 1 {
        result.color = hd_color!(g)[..g.hd_frame.len()].to_vec();
    }
    result
}

pub fn set_hd_side(g: &mut Gpu3d, s: Hd3dSide) {
    g.geo.hpos = s.geo_hpos;
    g.hpos = s.hpos;
    g.hd_frame = s.frame;
    if g.hd_scale > 1 && s.color.len() == g.hd_frame.len() {
        hd_color_mut!(g)[..s.color.len()].copy_from_slice(&s.color);
    }
}

/// Nim's `==` on `seq[Polygon]` (PORT: types.rs's Polygon has no PartialEq).
fn polys_eq(a: &[Polygon], b: &[Polygon]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for i in 0..a.len() {
        let (x, y) = (&a[i], &b[i]);
        if !(x.first == y.first
            && x.count == y.count
            && x.attr == y.attr
            && x.tex == y.tex
            && x.pltt == y.pltt
            && x.ymin == y.ymin
            && x.ymax == y.ymax
            && x.translucent == y.translucent)
        {
            return false;
        }
    }
    true
}

/// Nim's `==` on `seq[Vertex]` (PORT: types.rs's Vertex has no PartialEq).
fn verts_eq(a: &[Vertex], b: &[Vertex]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for i in 0..a.len() {
        let (x, y) = (&a[i], &b[i]);
        if !(x.x == y.x
            && x.y == y.y
            && x.z == y.z
            && x.w == y.w
            && x.r == y.r
            && x.g == y.g
            && x.b == y.b
            && x.s == y.s
            && x.t == y.t
            && x.sx == y.sx
            && x.sy == y.sy
            && x.z24 == y.z24)
        {
            return false;
        }
    }
    true
}

pub fn render_frame(g: &mut Gpu3d, vram: &mut Vram) {
    if g.reuse_ok
        && g.reuse_on
        && g.last_gen == vram.tex_gen
        && g.last_disp3dcnt == g.disp3dcnt
        && g.last_param == g.ren_param
        && g.last_regs == g.ren.regs
        && (g.last_is_cur
            || (polys_eq(&g.last_polys, &g.polys)
                && verts_eq(&g.last_verts, &g.verts)
                && ((g.hd_scale <= 1 && !g.gpu_on) || g.last_hpos == g.hpos)))
        && (g.px_ok || !drawing_dots(g))
    {
        g.rendered = true;
        g.reused += 1;
        if g.gpu_on {
            export_gpu(g, vram, true);
        }
        return;
    }
    // PORT: dropped when defined(nds_noraster) (the 1x frame left undrawn).
    if drawing_dots(g) {
        render::render_frame(&mut g.ren, vram, &g.polys, &g.verts, g.disp3dcnt, g.ren_param);
        g.px_ok = true;
    } else {
        if render::costs_fit(&mut g.ren, &g.polys, &g.verts) {
            g.cost_fits += 1;
        } else {
            render::render_costs(&mut g.ren, vram, &g.polys, &g.verts, g.disp3dcnt, g.ren_param);
        }
        // PORT: dropped when defined(nds_cost_check)
        g.px_ok = false;
    }
    g.rendered = true;
    if g.hd_scale > 1 {
        render_hd(g, vram);
    }
    if g.gpu_on {
        export_gpu(g, vram, false);
    }
    if g.reuse_on {
        g.reuse_ok = true;
        g.last_gen = vram.tex_gen;
        g.last_disp3dcnt = g.disp3dcnt;
        g.last_param = g.ren_param;
        g.last_regs = g.ren.regs;
        g.last_is_cur = true;
    }
}

pub fn render_line(g: &mut Gpu3d, vram: &mut Vram, sched: &mut NdsScheduler, y: isize) {
    let n = core::cmp::max(y + 1, due_lines(g, now(sched)));
    draw_lines(g, vram, n);
    let a = (y * 256) as usize;
    g.line.copy_from_slice(&g.frame[a..a + 256]);
}

pub fn touch_line(g: &mut Gpu3d, vram: &mut Vram, sched: &mut NdsScheduler, y: isize) {
    let n = core::cmp::max(y + 1, due_lines(g, now(sched)));
    draw_lines(g, vram, n);
}

pub fn settle_dots(g: &mut Gpu3d, vram: &mut Vram) {
    if g.scratch_ok && !g.px_ok {
        render::render_frame(&mut g.ren, vram, &g.polys, &g.verts, g.disp3dcnt, g.ren_param);
        g.px_ok = true;
        let b = (g.done_lines * 256) as usize;
        g.frame[..b].copy_from_slice(&g.ren.color[..b]);
    }
}

pub fn set_gpu_skip(g: &mut Gpu3d, on: bool) {
    g.gpu_skip = on;
    if !g.px_ok {
        g.scratch_ok = false;
        g.reuse_ok = false;
    }
}
