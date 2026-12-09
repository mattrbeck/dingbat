//! Port of src/dingbat/nds/gpu/gpu.nim.
//!
//! PORT: the procs that reach `g.gpu3d` or `mmem_req` (directly or through
//! callees) take the machine (`g.` -> `n.gpu.`, `g.gpu3d` -> `n.gpu3d`,
//! `mmem_req(mmem_ctx)` -> `nds::mmem_request(n)`); in a machine both are
//! always set, so `!= nil` is `true` (`// PORT: always non-nil`). Engine A's
//! `line3d` selector is resolved to its buffer by `line3d_a!`.

use crate::nds::*;
use std::cell::Cell;

pub fn new_gpu() -> Gpu {
    let mut result = Gpu { vram: vram::new_vram(), hd: 1, ..Default::default() };
    result.engine_a = engine2d::new_engine2d(engA);
    result.engine_b = engine2d::new_engine2d(engB);
    result
}

pub fn dispstat_read(g: &Gpu, s: &DispStat) -> u16 {
    let mut result = (if g.in_vblank { 1u16 } else { 0 })
        | (if g.in_hblank { 2u16 } else { 0 })
        | (if g.vcount == s.vcount_setting as isize { 4u16 } else { 0 });
    if s.vblank_irq {
        result = result | 8;
    }
    if s.hblank_irq {
        result = result | 0x10;
    }
    if s.vcount_irq {
        result = result | 0x20;
    }
    result = result | ((s.vcount_setting & 0x100) >> 1) | ((s.vcount_setting & 0xFF) << 8);
    result
}

pub fn dispstat_write(s: &mut DispStat, v: u16, mask: u16) {
    if (mask & 0x00FF) != 0 {
        s.vblank_irq = (v & 8) != 0;
        s.hblank_irq = (v & 0x10) != 0;
        s.vcount_irq = (v & 0x20) != 0;
        s.vcount_setting = (s.vcount_setting & 0xFF) | ((v & 0x80) << 1);
    }
    if (mask & 0xFF00) != 0 {
        s.vcount_setting = (s.vcount_setting & 0x100) | (v >> 8);
    }
}

pub fn write_powcnt1(g: &mut Gpu, v: u16) {
    g.powcnt1 = v & 0x820F;
    g.engine_a.enabled = (v & 2) != 0;
    g.engine_b.enabled = (v & 0x200) != 0;
}

pub fn start_line(n: &mut Nds) {
    let vcount = n.gpu.vcount;
    engine2d::start_line(&mut n.gpu.engine_a, vcount);
    engine2d::start_line(&mut n.gpu.engine_b, vcount);
    if n.gpu.vcount == 0 {
        n.gpu.capturing = (n.gpu.engine_a.dispcapcnt & 0x8000_0000u32) != 0;
        // capture is the one reader of the 3D dots on the machine, and it runs
        // for the whole frame or not at all: without it, the host GPU's
        // picture is all that shows them (gpu3d.nim, the skip)
        if true {
            // PORT: always non-nil (g.gpu3d)
            n.gpu3d.px_need = n.gpu.capturing || n.gpu.want_dots;
        }
        // ... and with the CPU drawing those dots, at 1x its screens are the
        // GPU's picture too: the handback
        n.gpu.gpu_cpu = n.gpu.gpu_on
            && n.gpu.gpu_handback
            && true // PORT: always non-nil (g.gpu3d)
            && (n.gpu3d.px_need || !n.gpu3d.gpu_skip);
        if true {
            // PORT: always non-nil (g.gpu3d)
            n.gpu3d.gpu_idle = n.gpu.gpu_cpu;
        }
        n.gpu.mmem_need = 256 * 192;
    } else if n.gpu.vcount == 192 && n.gpu.capturing {
        // "the capture enable/busy bit is then automatically cleared (in line
        // 192, regardless of the capture size)" (GBATEK)
        n.gpu.capturing = false;
        n.gpu.engine_a.dispcapcnt = n.gpu.engine_a.dispcapcnt & !0x8000_0000u32;
    }
}

pub const CAPTURE_SIZE: [(isize, isize); 4] = [(128, 128), (256, 64), (256, 128), (256, 192)];

/// Nim `none3d`: the 3D line engine A composites when the host GPU draws the
/// 3D and the CPU skipped it: all transparent.
pub static NONE3D: [u32; 256] = [0; 256];

/// Engine A's 3D line buffer, as its `line3d` selector names it (`l3None`
/// reads nothing: any buffer).
macro_rules! line3d_a {
    ($n:ident) => {
        match $n.gpu.engine_a.line3d {
            l3Gpu3d => &$n.gpu3d.line,
            l3Sub => &$n.gpu.hd_sub,
            _ => &NONE3D,
        }
    };
}

pub fn capture_line(n: &mut Nds, y: isize) {
    let cap = n.gpu.engine_a.dispcapcnt;
    let (w, h) = CAPTURE_SIZE[((cap >> 20) & 3) as usize];
    if y >= h {
        return;
    }
    let dst_bank = VramBank::ALL[((cap >> 16) & 3) as usize];
    let src = (cap >> 29) & 3;
    let eva = core::cmp::min(16u32, cap & 0x1F);
    let evb = core::cmp::min(16u32, (cap >> 8) & 0x1F);
    let a_3d = (cap & (1u32 << 24)) != 0;
    let b_fifo = (cap & (1u32 << 25)) != 0;
    let dst = vram::bank_ptr(&n.gpu.vram, dst_bank);
    let write_ok = vram::lcdc_mapped(&n.gpu.vram, dst_bank);
    let wbase = ((cap >> 18) & 3) as isize * 0x8000 + y * w * 2;
    // source B: VRAM reads the DISPCNT bank; the read offset is ignored in
    // VRAM display mode, where the display already reads that bank from 0
    let rbank = vram::bank_ptr(&n.gpu.vram, VramBank::ALL[((n.gpu.engine_a.dispcnt >> 18) & 3) as usize]);
    let roff = if engine2d::display_mode(&n.gpu.engine_a) == 2 { 0 } else { ((cap >> 26) & 3) as isize * 0x8000 };
    let rbase = roff + y * w * 2;
    let l3 = true; // PORT: always non-nil (addr g.gpu3d.line)
    for x in 0..w {
        let xu = x as usize;
        let mut ca: u16 = 0;
        let mut cb: u16 = 0;
        if src != 1 {
            if a_3d {
                // "Dest_Intensity = SrcA_Intensity; Dest_Alpha = SrcA_Alpha"
                // (GBATEK): a transparent 3D dot keeps its colour, without bit 15
                if l3 {
                    ca = gpu3d::to_bgr555(n.gpu3d.line[xu])
                        | (if gpu3d::alpha5(n.gpu3d.line[xu]) != 0 { 0x8000u16 } else { 0 });
                }
            } else {
                ca = n.gpu.engine_a.gfx[xu] | 0x8000;
            }
        }
        if src != 0 {
            if b_fifo {
                cb = n.gpu.engine_a.mmem_line[xu];
            } else {
                let i = rbank + ((rbase + x * 2) & 0x1FFFF) as usize;
                cb = (n.gpu.vram.mem[i] as u16) | ((n.gpu.vram.mem[i + 1] as u16) << 8);
            }
        }
        let c: u16;
        match src {
            0 => c = ca,
            1 => c = cb,
            _ => {
                let aa = if (ca & 0x8000) != 0 { eva } else { 0 };
                let ab = if (cb & 0x8000) != 0 { evb } else { 0 };
                let mix = |sh: u32| -> u32 {
                    core::cmp::min(31u32, ((((ca >> sh) as u32) & 0x1F) * aa + (((cb >> sh) as u32) & 0x1F) * ab) >> 4)
                };
                let mut cc = (mix(0) | (mix(5) << 5) | (mix(10) << 10)) as u16;
                if (aa > 0) || (ab > 0) {
                    cc = cc | 0x8000;
                }
                c = cc;
            }
        }
        if write_ok {
            let i = dst + ((wbase + x * 2) & 0x1FFFF) as usize;
            n.gpu.vram.mem[i] = c as u8;
            n.gpu.vram.mem[i + 1] = (c >> 8) as u8;
        }
    }
}

#[cfg(feature = "test_harness")]
thread_local! {
    /// Nim's `g.mmem_req` as tests/nds_2d_test.nim sets it (a DMA mode 4
    /// stand-in); None = the machine's own, nds::mmem_request.
    pub static mmem_req: Cell<Option<fn(&mut Nds) -> bool>> = const { Cell::new(None) };
}

#[inline]
fn mmem_request(n: &mut Nds) -> bool {
    #[cfg(feature = "test_harness")]
    {
        if let Some(f) = mmem_req.with(|c| c.get()) {
            return f(n);
        }
    }
    nds::mmem_request(n)
}

pub fn mmem_fetch(n: &mut Nds) {
    for x0 in (0..=248isize).step_by(8) {
        if true {
            // PORT: always set (g.mmem_req = nds.mmem_request)
            while n.gpu.mmem_need > 0 && engine2d::mmem_room(&n.gpu.engine_a) && mmem_request(n) {
                n.gpu.mmem_need -= 8;
            }
        }
        engine2d::mmem_take(&mut n.gpu.engine_a, x0);
    }
}

pub fn set_hd(n: &mut Nds, scale: isize) {
    let k = scale.clamp(1, 4);
    n.gpu.hd = k;
    n.gpu.engine_a.hd_on = k > 1;
    if true {
        // PORT: always non-nil (g.gpu3d)
        gpu3d::set_hd(&mut n.gpu3d, k);
    }
    for b in 0..=3 {
        n.gpu.cap_hd[b] = Vec::new();
        n.gpu.cap_1x[b] = Vec::new();
    }
    for s in 0..=1 {
        n.gpu.hd_rep_ok[s] = Vec::new();
        n.gpu.hd_rep[s] = Vec::new();
    }
    if k == 1 {
        n.gpu.hd_top = Vec::new();
        n.gpu.hd_bottom = Vec::new();
    } else {
        n.gpu.hd_top = vec![0u16; (256 * k * 192 * k) as usize];
        n.gpu.hd_bottom = vec![0u16; (256 * k * 192 * k) as usize];
    }
}

thread_local! {
    /// Frames exported by any core in this process (never reset): a host-GPU
    /// renderer re-uploads only the rows stamped after its upload (gpu_row_at).
    pub static gpu_epoch: Cell<u32> = const { Cell::new(0) };
}

#[inline]
fn epoch() -> u32 {
    gpu_epoch.with(|c| c.get())
}

#[inline]
fn bump_epoch() {
    gpu_epoch.with(|c| c.set(c.get() + 1));
}

pub fn set_gpu(n: &mut Nds, on: bool) {
    if on == n.gpu.gpu_on {
        return;
    }
    n.gpu.gpu_on = on;
    engine2d::set_gp_on(&mut n.gpu.engine_a, on);
    if true {
        // PORT: always non-nil (g.gpu3d)
        gpu3d::set_gpu(&mut n.gpu3d, on);
    }
    for b in 0..=3 {
        n.gpu.cap_1x[b] = Vec::new();
    }
    if on {
        n.gpu.gpu_plane = vec![0u32; 256 * 192 * 4];
        n.gpu.gpu_plane2 = vec![0u32; 256 * 192 * 4];
        n.gpu.gpu_lines = vec![0u32; 192 * 8];
        bump_epoch();
        for y in 0..192 {
            n.gpu.gpu_row_at[y] = epoch();
            n.gpu.gpu_row2_at[y] = epoch();
        }
    } else {
        n.gpu.gpu_plane = Vec::new();
        n.gpu.gpu_plane2 = Vec::new();
        n.gpu.gpu_lines = Vec::new();
    }
}

pub fn gpu_skipping(n: &mut Nds) -> bool {
    n.gpu.gpu_on
        && true // PORT: always non-nil (g.gpu3d)
        && n.gpu3d.gpu_skip
        && n.gpu.hd <= 1
        && !n.gpu3d.px_need
}

pub fn gpu_valid(n: &mut Nds, y: isize) {
    let capc = n.gpu.engine_a.dispcapcnt;
    let bank = ((n.gpu.engine_a.dispcnt >> 18) & 3) as usize;
    let have = n.gpu.cap_1x[bank].len() > 0;
    let (cw, _) = CAPTURE_SIZE[((capc >> 20) & 3) as usize];
    let roff = if engine2d::display_mode(&n.gpu.engine_a) == 2 { 0 } else { ((capc >> 26) & 3) as isize * 0x8000 };
    let rbase = roff + y * cw * 2;
    let p2 = (y * 1024) as usize;
    n.gpu.gpu_row2_at[y as usize] = epoch() + 1;
    for x in 0..256isize {
        let xu = x as usize;
        let mut v = 0u32;
        if have {
            if n.gpu.cap_1x[bank][(y * 256 + x) as usize] == ((n.gpu.hd_vline[xu] as u32) | 0x10000u32) {
                v = 1;
            }
            if x < cw
                && n.gpu.cap_1x[bank][(((rbase + x * 2) & 0x1FFFF) >> 1) as usize]
                    == ((n.gpu.hd_bline[xu] as u32) | 0x10000u32)
            {
                v = v | 2;
            }
        }
        n.gpu.gpu_plane2[p2 + xu * 4] = (n.gpu.engine_a.gfx[xu] as u32) | ((n.gpu.hd_vline[xu] as u32) << 16);
        n.gpu.gpu_plane2[p2 + xu * 4 + 1] =
            (n.gpu.hd_bline[xu] as u32) | ((n.gpu.engine_a.mmem_line[xu] as u32) << 16);
        n.gpu.gpu_plane2[p2 + xu * 4 + 2] = v;
        n.gpu.gpu_plane2[p2 + xu * 4 + 3] = 0;
    }
}

pub fn gpu_line(n: &mut Nds, y: isize, a_top: bool, lcd_on: bool, cap: bool) {
    let dm = engine2d::display_mode(&n.gpu.engine_a);
    let shown = lcd_on && n.gpu.engine_a.enabled;
    let capc = n.gpu.engine_a.dispcapcnt;
    let (cw, ch) = CAPTURE_SIZE[((capc >> 20) & 3) as usize];
    let csrc = (capc >> 29) & 3;
    let cap_line = cap && y < ch;
    let cap_gfx = cap_line && csrc != 1 && (capc & (1u32 << 24)) == 0;
    let paint = true // PORT: always non-nil (g.gpu3d)
        && engine2d::hd_gfx_3d(&n.gpu.engine_a)
        && (shown && dm == 1 || cap_gfx);
    let info = (y * 8) as usize;
    if n.gpu.gpu_cpu {
        for i in 0..8 {
            n.gpu.gpu_lines[info + i] = 0;
        }
    } else {
        n.gpu.gpu_lines[info] = (if paint { 1u32 } else { 0u32 })
            | (if a_top { 2u32 } else { 0u32 })
            | (if shown && dm == 1 { 4u32 } else { 0u32 })
            | (if shown && dm == 2 { 8u32 } else { 0u32 })
            | (if cap_line { 16u32 } else { 0u32 })
            | (dm << 8);
        let painted = paint && {
            let clear3d = n.gpu.engine_a.line3d == l3None3d;
            let l3 = line3d_a!(n);
            let yu = y as usize;
            engine2d::gpu_paint_line(
                &mut n.gpu.engine_a,
                &n.gpu.palette[..512],
                l3,
                y,
                &mut n.gpu.gpu_paint,
                &mut n.gpu.gpu_plane[yu * 1024..],
                &mut n.gpu.gpu_lines[info..info + 8],
                clear3d,
            )
        };
        if painted {
            n.gpu.gpu_row_at[y as usize] = epoch() + 1;
        }
        n.gpu.gpu_lines[info + 4] = capc;
        n.gpu.gpu_lines[info + 5] = (n.gpu.engine_a.dispcnt >> 18) & 3;
        n.gpu.gpu_lines[info + 6] = n.gpu.engine_a.master_bright as u32;
        n.gpu.gpu_lines[info + 7] = 0;
    }
    if y == 191 {
        n.gpu.gpu_frames += 1;
        bump_epoch();
        n.gpu.gpu_frame_cpu = n.gpu.gpu_cpu;
        if true {
            // PORT: always non-nil (g.gpu3d)
            n.gpu3d.gpu_frame = n.gpu.gpu_frames;
        }
    }
    if !cap_line {
        return;
    }
    let dst_bank = ((capc >> 16) & 3) as usize;
    if !vram::lcdc_mapped(&n.gpu.vram, VramBank::ALL[dst_bank]) {
        return;
    }
    if n.gpu.gpu_cpu {
        if n.gpu.cap_1x[dst_bank].len() > 0 {
            let wbase = ((capc >> 18) & 3) as isize * 0x8000 + y * cw * 2;
            for x in 0..cw {
                n.gpu.cap_1x[dst_bank][(((wbase + x * 2) & 0x1FFFF) >> 1) as usize] = 0;
            }
        }
        return;
    }
    if n.gpu.cap_1x[dst_bank].len() == 0 {
        n.gpu.cap_1x[dst_bank] = vec![0u32; 65536];
    }
    let dst = vram::bank_ptr(&n.gpu.vram, VramBank::ALL[dst_bank]);
    let wbase = ((capc >> 18) & 3) as isize * 0x8000 + y * cw * 2;
    for x in 0..cw {
        let wd = (((wbase + x * 2) & 0x1FFFF) >> 1) as usize;
        n.gpu.cap_1x[dst_bank][wd] =
            (((n.gpu.vram.mem[dst + wd * 2] as u16) | ((n.gpu.vram.mem[dst + wd * 2 + 1] as u16) << 8)) as u32)
                | 0x10000u32;
    }
}

pub fn hd_restart(n: &mut Nds) {
    if n.gpu.gpu_on {
        for b in 0..=3 {
            n.gpu.cap_1x[b] = Vec::new();
        }
    }
    if n.gpu.hd <= 1 {
        return;
    }
    for b in 0..=3 {
        n.gpu.cap_hd[b] = Vec::new();
        n.gpu.cap_1x[b] = Vec::new();
    }
    for s in 0..=1 {
        n.gpu.hd_rep_ok[s] = Vec::new();
        n.gpu.hd_rep[s] = Vec::new();
    }
    // Until the next frame draws them, the screens show the loaded 1x ones
    // scaled up (a rewind shows each step it lands on).
    let k = n.gpu.hd;
    for y in 0..192 * k {
        for x in 0..256 * k {
            n.gpu.hd_top[(y * 256 * k + x) as usize] = n.gpu.top[((y / k) * 256 + x / k) as usize];
            n.gpu.hd_bottom[(y * 256 * k + x) as usize] = n.gpu.bottom[((y / k) * 256 + x / k) as usize];
        }
    }
    if true {
        // PORT: always non-nil (g.gpu3d)
        gpu3d::hd_restart(&mut n.gpu3d, &mut n.gpu.vram);
    }
}

pub fn hd_side(n: &mut Nds) -> HdSide {
    HdSide {
        top: n.gpu.hd_top.clone(),
        bottom: n.gpu.hd_bottom.clone(),
        cap_hd: n.gpu.cap_hd.clone(),
        cap_1x: n.gpu.cap_1x.clone(),
        rep_ok: n.gpu.hd_rep_ok.clone(),
        rep: n.gpu.hd_rep.clone(),
        g3: if true {
            // PORT: always non-nil (g.gpu3d)
            gpu3d::hd_side(&mut n.gpu3d)
        } else {
            Hd3dSide::default()
        },
    }
}

pub fn set_hd_side(n: &mut Nds, s: HdSide) {
    let HdSide { top, bottom, cap_hd, cap_1x, rep_ok, rep, g3 } = s;
    n.gpu.hd_top = top;
    n.gpu.hd_bottom = bottom;
    n.gpu.cap_hd = cap_hd;
    n.gpu.cap_1x = cap_1x;
    n.gpu.hd_rep_ok = rep_ok;
    n.gpu.hd_rep = rep;
    if true {
        // PORT: always non-nil (g.gpu3d)
        gpu3d::set_hd_side(&mut n.gpu3d, g3);
    }
}

/// Nim template `hd_rows(g, buf, j)`: the index of row j's first dot in `buf`.
#[inline(always)]
pub fn hd_rows(g: &Gpu, j: isize) -> usize {
    (j * 256 * g.hd) as usize
}

#[inline]
pub fn shadow(g: &Gpu, bank: isize, dot: isize, sub: isize, v1: u16) -> u16 {
    let b = bank as usize;
    if g.cap_1x[b].len() > 0 && g.cap_1x[b][dot as usize] == ((v1 as u32) | 0x10000u32) {
        g.cap_hd[b][(dot * g.hd * g.hd + sub) as usize]
    } else {
        v1
    }
}

pub fn hd_pre(n: &mut Nds, y: isize) {
    let capc = n.gpu.engine_a.dispcapcnt;
    let vb = vram::bank_ptr(&n.gpu.vram, VramBank::ALL[((n.gpu.engine_a.dispcnt >> 18) & 3) as usize]);
    if engine2d::display_mode(&n.gpu.engine_a) == 2 {
        for x in 0..256isize {
            let d = (y * 256 + x) as usize;
            n.gpu.hd_vline[x as usize] = (n.gpu.vram.mem[vb + d * 2] as u16) | ((n.gpu.vram.mem[vb + d * 2 + 1] as u16) << 8);
        }
    }
    let (cw, _) = CAPTURE_SIZE[((capc >> 20) & 3) as usize];
    let roff = if engine2d::display_mode(&n.gpu.engine_a) == 2 { 0 } else { ((capc >> 26) & 3) as isize * 0x8000 };
    let rbase = roff + y * cw * 2;
    for x in 0..cw {
        let rd = (((rbase + x * 2) & 0x1FFFF) >> 1) as usize;
        n.gpu.hd_bline[x as usize] = (n.gpu.vram.mem[vb + rd * 2] as u16) | ((n.gpu.vram.mem[vb + rd * 2 + 1] as u16) << 8);
    }
}

pub fn hd_line(n: &mut Nds, y: isize, a_top: bool, lcd_on: bool, cap: bool) {
    let k = n.gpu.hd;
    let wk = 256 * k;
    let yu = y as usize;
    // PORT: `g3` is n.gpu3d (always non-nil); `ta` / `tb` (pointers to
    // hd_top / hd_bottom) are these macros
    macro_rules! ta {
        () => {
            (if a_top { &mut n.gpu.hd_top } else { &mut n.gpu.hd_bottom })
        };
    }
    macro_rules! tb {
        () => {
            (if a_top { &mut n.gpu.hd_bottom } else { &mut n.gpu.hd_top })
        };
    }
    // which screen is which; a line drawn by repeating dots is skipped when
    // the screen's rows already hold that 1x line repeated (`hd_rep`)
    let (sa, sb): (usize, usize) = if a_top { (0, 1) } else { (1, 0) };
    if n.gpu.hd_rep_ok[0].len() != 192 {
        for s in 0..=1 {
            n.gpu.hd_rep_ok[s] = vec![false; 192];
            n.gpu.hd_rep[s] = vec![[0u16; 256]; 192];
        }
    }
    macro_rules! scaled {
        ($is_ta:expr, $scr:expr, $src:expr) => {{
            // PORT: {.noinit.} -> zeroed
            let mut line = [0u16; 256];
            if lcd_on {
                line = $src;
            } else {
                line = [0u16; 256];
            }
            let scr: usize = $scr;
            if !(n.gpu.hd_rep_ok[scr][yu] && n.gpu.hd_rep[scr][yu] == line) {
                let dst: &mut Vec<u16> = if $is_ta { ta!() } else { tb!() };
                let row0 = (y * k * wk) as usize;
                for x in 0..256usize {
                    let c = line[x];
                    for i in 0..k as usize {
                        dst[row0 + x * k as usize + i] = c;
                    }
                }
                for j in 1..k as usize {
                    dst.copy_within(row0..row0 + wk as usize, row0 + j * wk as usize);
                }
                n.gpu.hd_rep_ok[scr][yu] = true;
                n.gpu.hd_rep[scr][yu] = line;
            }
        }};
    }
    scaled!(false, sb, n.gpu.engine_b.line);
    let dm = engine2d::display_mode(&n.gpu.engine_a);
    let capc = n.gpu.engine_a.dispcapcnt;
    let (cw, ch) = CAPTURE_SIZE[((capc >> 20) & 3) as usize];
    let csrc = (capc >> 29) & 3;
    let a_3d = (capc & (1u32 << 24)) != 0;
    let cap_line = cap && y < ch;
    let cap_gfx = cap_line && csrc != 1 && !a_3d;
    let hd3 = true /* PORT: always non-nil (g3) */ && n.gpu3d.hd_scale == k;
    // PORT: dropped when defined(hd_nocomposite)
    let has3d = hd3 && engine2d::hd_gfx_3d(&n.gpu.engine_a);
    if n.gpu.hd_a_gfx.len() != (k * wk) as usize {
        n.gpu.hd_a_gfx.resize((k * wk) as usize, 0);
    }
    if n.gpu.hd_a_line.len() != (k * wk) as usize {
        n.gpu.hd_a_line.resize((k * wk) as usize, 0);
    }
    // engine A's composite at HD (only where it holds 3D: else the 1x one)
    if has3d && (dm == 1 || cap_gfx) {
        // l1x = addr g3.line: n.gpu3d.line
        let hofs = n.gpu.engine_a.bghofs[0] as isize;
        let mut prepared = false;
        let mut clear_done = false;
        // per dot, the last 3D pixel composited and its results (first the 1x
        // pixel's): a sub-dot repeating it costs a compare
        for x in 0..256usize {
            let sx = (x as isize + hofs) & 511;
            n.gpu.hd_lp[x] = if sx < 256 { n.gpu3d.line[sx as usize] } else { 0u32 };
            n.gpu.hd_lg[x] = n.gpu.engine_a.gfx[x];
            n.gpu.hd_ld[x] = n.gpu.engine_a.line[x];
        }
        // WG / WL: the composite (capture) and display results are wanted
        let direct = lcd_on && n.gpu.engine_a.enabled && dm == 1;
        let ku = k as usize;
        macro_rules! sub_dots {
            ($WG:expr, $WL:expr) => {{
                for j in 0..k {
                    let og = hd_rows(&n.gpu, j);
                    // (shown: straight into the screen's rows)
                    let ol = if direct { ((y * k + j) * wk) as usize } else { hd_rows(&n.gpu, j) };
                    let hf = ((y * k + j) * wk) as usize;
                    macro_rules! ol_set {
                        ($i:expr, $v:expr) => {{
                            let oi: usize = $i;
                            let ov: u16 = $v;
                            if direct {
                                ta!()[oi] = ov;
                            } else {
                                n.gpu.hd_a_line[oi] = ov;
                            }
                        }};
                    }
                    for x in 0..256usize {
                        let mut lp = n.gpu.hd_lp[x];
                        let mut lg = n.gpu.hd_lg[x];
                        let mut ld = n.gpu.hd_ld[x];
                        let sx = (x as isize + hofs) & 511;
                        if sx >= 256 {
                            for i in 0..ku {
                                if $WG {
                                    n.gpu.hd_a_gfx[og + x * ku + i] = lg;
                                }
                                if $WL {
                                    ol_set!(ol + x * ku + i, ld);
                                }
                            }
                            continue;
                        }
                        let p1 = n.gpu3d.line[sx as usize];
                        for i in 0..ku {
                            let p = n.gpu3d.hd_frame[hf + sx as usize * ku + i];
                            if p != lp {
                                let mut gg = n.gpu.engine_a.gfx[x];
                                let mut dd = n.gpu.engine_a.line[x];
                                if p == p1 {
                                } else if gpu3d::alpha5(p) == 0 {
                                    if gpu3d::alpha5(p1) != 0 {
                                        if !clear_done {
                                            for q in 0..256 {
                                                n.gpu.hd_sub[q] = 0;
                                            }
                                            engine2d::render_hd_sub(
                                                &mut n.gpu.engine_a,
                                                &n.gpu.palette[..512],
                                                &n.gpu.hd_sub,
                                                &mut n.gpu.hd_clear_gfx,
                                                &mut n.gpu.hd_clear_line,
                                            );
                                            clear_done = true;
                                        }
                                        gg = n.gpu.hd_clear_gfx[x];
                                        dd = n.gpu.hd_clear_line[x];
                                    }
                                } else {
                                    if !prepared {
                                        let l3 = line3d_a!(n);
                                        engine2d::hd_prepare(
                                            &mut n.gpu.engine_a,
                                            &n.gpu.palette[..512],
                                            l3,
                                            &mut n.gpu.hd_paint,
                                        );
                                        prepared = true;
                                    }
                                    engine2d::hd_dot(&n.gpu.engine_a, &n.gpu.hd_paint, x as isize, p, &mut gg, &mut dd);
                                }
                                lp = p;
                                lg = gg;
                                ld = dd;
                            }
                            if $WG {
                                n.gpu.hd_a_gfx[og + x * ku + i] = lg;
                            }
                            if $WL {
                                ol_set!(ol + x * ku + i, ld);
                            }
                        }
                        n.gpu.hd_lp[x] = lp;
                        n.gpu.hd_lg[x] = lg;
                        n.gpu.hd_ld[x] = ld;
                    }
                }
            }};
        }
        if dm != 1 {
            sub_dots!(true, false)
        } else if cap_gfx {
            sub_dots!(true, true)
        } else {
            sub_dots!(false, true)
        }
    }
    // the display
    let a_enabled = n.gpu.engine_a.enabled;
    if lcd_on && a_enabled && (dm == 1 && has3d || dm == 2) {
        n.gpu.hd_rep_ok[sa][yu] = false;
    }
    let mb = n.gpu.engine_a.master_bright;
    if lcd_on && a_enabled && dm == 1 && has3d {
        // sub_dots wrote the rows
    } else if lcd_on && a_enabled && dm == 2 && ([0u16, 3u16].contains(&(mb >> 14)) || (mb & 0x1F) == 0) {
        // VRAM display, no master brightness: each dot's HD sub-dots straight
        // from the capture's copy while the bank holds what it wrote (`shadow`
        // once per dot)
        let bank = ((n.gpu.engine_a.dispcnt >> 18) & 3) as usize;
        let have = n.gpu.cap_1x[bank].len() > 0;
        let kk = k * k;
        for x in 0..256isize {
            let v1 = n.gpu.hd_vline[x as usize];
            let d = y * 256 + x;
            if have && n.gpu.cap_1x[bank][d as usize] == ((v1 as u32) | 0x10000u32) {
                let base = d * kk;
                for j in 0..k {
                    let row = (y * k + j) * wk + x * k;
                    for i in 0..k {
                        let c = n.gpu.cap_hd[bank][(base + j * k + i) as usize] & 0x7FFF;
                        ta!()[(row + i) as usize] = c;
                    }
                }
            } else {
                let c = v1 & 0x7FFF;
                for j in 0..k {
                    let row = (y * k + j) * wk + x * k;
                    for i in 0..k {
                        ta!()[(row + i) as usize] = c;
                    }
                }
            }
        }
    } else if lcd_on && a_enabled && dm == 2 {
        let bank = ((n.gpu.engine_a.dispcnt >> 18) & 3) as isize;
        for j in 0..k {
            let row = (y * k + j) * wk;
            for i in 0..k {
                for x in 0..256isize {
                    let s = shadow(&n.gpu, bank, y * 256 + x, j * k + i, n.gpu.hd_vline[x as usize]) & 0x7FFF;
                    n.gpu.hd_out[x as usize] = s;
                }
                engine2d::hd_bright(&mut n.gpu.engine_a, &mut n.gpu.hd_out);
                for x in 0..256isize {
                    let c = n.gpu.hd_out[x as usize];
                    ta!()[(row + x * k + i) as usize] = c;
                }
            }
        }
    } else {
        scaled!(true, sa, n.gpu.engine_a.line);
    }
    // display capture at HD, as capture_line (which has written the 1x line)
    // PORT: dropped when defined(hd_nocapture)
    if !cap_line {
        return;
    }
    let dst_bank = ((capc >> 16) & 3) as usize;
    if !vram::lcdc_mapped(&n.gpu.vram, VramBank::ALL[dst_bank]) {
        return;
    }
    let kk = k * k;
    if n.gpu.cap_1x[dst_bank].len() == 0 {
        n.gpu.cap_1x[dst_bank] = vec![0u32; 65536];
    }
    if n.gpu.cap_hd[dst_bank].len() != (65536 * kk) as usize {
        n.gpu.cap_hd[dst_bank] = vec![0u16; (65536 * kk) as usize];
        for v in n.gpu.cap_1x[dst_bank].iter_mut() {
            *v = 0;
        }
    }
    let dst = vram::bank_ptr(&n.gpu.vram, VramBank::ALL[dst_bank]);
    let eva = core::cmp::min(16u32, capc & 0x1F);
    let evb = core::cmp::min(16u32, (capc >> 8) & 0x1F);
    let b_fifo = (capc & (1u32 << 25)) != 0;
    let wbase = ((capc >> 18) & 3) as isize * 0x8000 + y * cw * 2;
    let rb = ((n.gpu.engine_a.dispcnt >> 18) & 3) as isize;
    let roff = if dm == 2 { 0 } else { ((capc >> 26) & 3) as isize * 0x8000 };
    let rbase = roff + y * cw * 2;
    let l3 = true; // PORT: always non-nil (addr g3.line)
    if csrc == 0 && !a_3d {
        // the composite alone (the common case): its HD sub-dots, opaque
        for x in 0..cw {
            let wd = ((wbase + x * 2) & 0x1FFFF) >> 1;
            for j in 0..k {
                for i in 0..k {
                    let c = (if has3d {
                        n.gpu.hd_a_gfx[(j * wk + x * k + i) as usize]
                    } else {
                        n.gpu.engine_a.gfx[x as usize]
                    }) | 0x8000;
                    n.gpu.cap_hd[dst_bank][(wd * kk + j * k + i) as usize] = c;
                }
            }
            let wdu = wd as usize;
            n.gpu.cap_1x[dst_bank][wdu] =
                (((n.gpu.vram.mem[dst + wdu * 2] as u16) | ((n.gpu.vram.mem[dst + wdu * 2 + 1] as u16) << 8)) as u32)
                    | 0x10000u32;
        }
        return;
    }
    for x in 0..cw {
        let xu = x as usize;
        let wd = ((wbase + x * 2) & 0x1FFFF) >> 1;
        let rd = ((rbase + x * 2) & 0x1FFFF) >> 1;
        let rv1 = n.gpu.hd_bline[xu];
        for j in 0..k {
            for i in 0..k {
                let mut ca: u16 = 0;
                let mut cb: u16 = 0;
                if csrc != 1 {
                    if a_3d {
                        if hd3 {
                            let p = n.gpu3d.hd_frame[((y * k + j) * wk + x * k + i) as usize];
                            ca = gpu3d::to_bgr555(p) | (if gpu3d::alpha5(p) != 0 { 0x8000u16 } else { 0 });
                        } else if l3 {
                            ca = gpu3d::to_bgr555(n.gpu3d.line[xu])
                                | (if gpu3d::alpha5(n.gpu3d.line[xu]) != 0 { 0x8000u16 } else { 0 });
                        }
                    } else {
                        ca = (if has3d {
                            n.gpu.hd_a_gfx[(j * wk + x * k + i) as usize]
                        } else {
                            n.gpu.engine_a.gfx[xu]
                        }) | 0x8000;
                    }
                }
                if csrc != 0 {
                    cb = if b_fifo { n.gpu.engine_a.mmem_line[xu] } else { shadow(&n.gpu, rb, rd, j * k + i, rv1) };
                }
                let c: u16;
                match csrc {
                    0 => c = ca,
                    1 => c = cb,
                    _ => {
                        let aa = if (ca & 0x8000) != 0 { eva } else { 0 };
                        let ab = if (cb & 0x8000) != 0 { evb } else { 0 };
                        let mix = |sh: u32| -> u32 {
                            core::cmp::min(
                                31u32,
                                ((((ca >> sh) as u32) & 0x1F) * aa + (((cb >> sh) as u32) & 0x1F) * ab) >> 4,
                            )
                        };
                        let mut cc = (mix(0) | (mix(5) << 5) | (mix(10) << 10)) as u16;
                        if (aa > 0) || (ab > 0) {
                            cc = cc | 0x8000;
                        }
                        c = cc;
                    }
                }
                n.gpu.cap_hd[dst_bank][(wd * kk + j * k + i) as usize] = c;
            }
        }
        // what the 1x capture left there: the HD copy stands for it while it stays
        let wdu = wd as usize;
        n.gpu.cap_1x[dst_bank][wdu] =
            (((n.gpu.vram.mem[dst + wdu * 2] as u16) | ((n.gpu.vram.mem[dst + wdu * 2 + 1] as u16) << 8)) as u32)
                | 0x10000u32;
    }
}

pub fn render_line(n: &mut Nds, y: isize) {
    let cap = n.gpu.capturing && n.gpu.engine_a.enabled;
    // the main-memory FIFO runs when display mode 3 or capture source B reads it
    if engine2d::display_mode(&n.gpu.engine_a) == 3
        || cap
            && (n.gpu.engine_a.dispcapcnt & (1u32 << 25)) != 0
            && ((n.gpu.engine_a.dispcapcnt >> 29) & 3) != 0
    {
        mmem_fetch(n);
    }
    // the 3D line is pulled when something shows or captures it
    if true // PORT: always non-nil (g.gpu3d)
        && ((engine2d::bg0_is_3d(&n.gpu.engine_a) && (n.gpu.engine_a.dispcnt & 0x100) != 0)
            || (cap && (n.gpu.engine_a.dispcapcnt & (1u32 << 24)) != 0))
    {
        if gpu_skipping(n) {
            gpu3d::touch_line(&mut n.gpu3d, &mut n.gpu.vram, &mut n.sched, y);
            n.gpu.engine_a.line3d = l3None3d;
        } else {
            gpu3d::render_line(&mut n.gpu3d, &mut n.gpu.vram, &mut n.sched, y);
            n.gpu.engine_a.line3d = l3Gpu3d;
        }
    } else {
        n.gpu.engine_a.line3d = l3None;
    }
    let need_gfx = cap
        && ((n.gpu.engine_a.dispcapcnt >> 29) & 3) != 1
        && (n.gpu.engine_a.dispcapcnt & (1u32 << 24)) == 0;
    // PORT: dropped when defined(nds_cap_survey)
    {
        let l3 = line3d_a!(n);
        engine2d::render_line(
            &mut n.gpu.engine_a,
            &mut n.gpu.vram,
            &n.gpu.palette[..512],
            &mut n.gpu.oam[..512],
            l3,
            y,
            need_gfx,
        );
    }
    engine2d::render_line(
        &mut n.gpu.engine_b,
        &mut n.gpu.vram,
        &n.gpu.palette[512..],
        &mut n.gpu.oam[512..],
        &NONE3D,
        y,
        false,
    );
    // (the GPU reads gpu_plane2 only on lines captured or shown from VRAM)
    let valid = n.gpu.gpu_on && !n.gpu.gpu_cpu && (cap || engine2d::display_mode(&n.gpu.engine_a) == 2);
    if n.gpu.hd > 1 || valid {
        hd_pre(n, y);
    }
    if valid {
        gpu_valid(n, y);
    }
    if cap {
        capture_line(n, y);
    }
    engine2d::end_line(&mut n.gpu.engine_a);
    engine2d::end_line(&mut n.gpu.engine_b);
    let a_top = (n.gpu.powcnt1 & 0x8000) != 0;
    let lcd_on = (n.gpu.powcnt1 & 1) != 0;
    let base = (y * 256) as usize;
    if lcd_on {
        if a_top {
            n.gpu.top[base..base + 256].copy_from_slice(&n.gpu.engine_a.line);
            n.gpu.bottom[base..base + 256].copy_from_slice(&n.gpu.engine_b.line);
        } else {
            n.gpu.bottom[base..base + 256].copy_from_slice(&n.gpu.engine_a.line);
            n.gpu.top[base..base + 256].copy_from_slice(&n.gpu.engine_b.line);
        }
    } else {
        if a_top {
            n.gpu.top[base..base + 256].fill(0);
            n.gpu.bottom[base..base + 256].fill(0);
        } else {
            n.gpu.bottom[base..base + 256].fill(0);
            n.gpu.top[base..base + 256].fill(0);
        }
    }
    if n.gpu.hd > 1 {
        hd_line(n, y, a_top, lcd_on, cap);
    }
    if n.gpu.gpu_on {
        gpu_line(n, y, a_top, lcd_on, cap);
    }
}
