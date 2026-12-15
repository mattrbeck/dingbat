//! Port of tests/nds_3d_test.nim: DS 3D engine, driven directly: command
//! sequences go through Gpu3d.write_reg exactly as the ARM9 bus delivers
//! them, a V-blank swaps, the frame renders, and each scene is checked at a
//! few dots and written as a PNG for eyeballing (over a grey checkerboard
//! where alpha is 0). Usage: nds_3d_test [OUTDIR]
//!
//! PORT: Nim's Gpu3d holds cursors to its Vram, IrqCtl and (or nil)
//! scheduler; here `G3` holds the four and passes them to each call. A nil
//! scheduler (untimed) is `gpu3d::SCHED_NIL`, set from `G3.timed` before
//! every call.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::zippy;
use dingbat_core::nds::gpu3d::{SCHED_NIL, alpha5};
use dingbat_core::nds::render::{self, cost_bound, costs_fit, render_costs};
use dingbat_core::nds::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;

// --- PNG (as tools/ndsrun.nim) --------------------------------------------

thread_local! {
    static CRC_TABLE: RefCell<[u32; 256]> = const { RefCell::new([0u32; 256]) };
}

fn crc32(data: &[u8]) -> u32 {
    CRC_TABLE.with(|t| {
        let mut table = t.borrow_mut();
        if table[1] == 0 {
            for i in 0u32..=255 {
                let mut c = i;
                for _ in 0..=7 {
                    c = if (c & 1) != 0 { 0xEDB88320u32 ^ (c >> 1) } else { c >> 1 };
                }
                table[i as usize] = c;
            }
        }
        let mut result = 0xFFFFFFFFu32;
        for &b in data {
            result = table[((result ^ b as u32) & 0xFF) as usize] ^ (result >> 8);
        }
        !result
    })
}

fn be32(s: &mut Vec<u8>, v: u32) {
    s.push((v >> 24) as u8);
    s.push((v >> 16) as u8);
    s.push((v >> 8) as u8);
    s.push(v as u8);
}

fn chunk(png: &mut Vec<u8>, kind: &str, data: &[u8]) {
    be32(png, data.len() as u32);
    let mut body: Vec<u8> = Vec::new();
    for c in kind.bytes() {
        body.push(c);
    }
    body.extend_from_slice(data);
    png.extend_from_slice(&body);
    be32(png, crc32(&body));
}

fn write_png(path: &str, w: isize, h: isize, rgba: &[u32]) {
    let mut raw: Vec<u8> = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let p = rgba[(y * w + x) as usize];
            raw.push(p as u8);
            raw.push((p >> 8) as u8);
            raw.push((p >> 16) as u8);
        }
    }
    let mut png = vec![0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr: Vec<u8> = Vec::new();
    be32(&mut ihdr, w as u32);
    be32(&mut ihdr, h as u32);
    ihdr.extend_from_slice(&[8u8, 2, 0, 0, 0]);
    chunk(&mut png, "IHDR", &ihdr);
    let z = zippy::compress(&raw, zippy::DEFAULT_COMPRESSION, zippy::dfZlib).expect("zippy");
    chunk(&mut png, "IDAT", &z);
    chunk(&mut png, "IEND", &[]);
    // PORT: Nim's writeFile raises on failure; here it panics.
    std::fs::write(path, &png).unwrap_or_else(|e| panic!("{}: {}", path, e));
}

// --- driving the engine ------------------------------------------------------

thread_local! {
    static outdir: RefCell<String> = RefCell::new(".".to_string());
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, what: &str) {
    if !cond {
        failures.with(|f| f.set(f.get() + 1));
        println!("  FAIL: {}", what);
    }
}

/// A ROM that is not there fails, or skips its case where only some of them
/// are built (CI: `DINGBAT_NDS_ROMS_PARTIAL=1`).
fn missing(rom: &str) {
    if std::env::var("DINGBAT_NDS_ROMS_PARTIAL").is_ok_and(|v| v == "1") {
        println!("  (no {rom}: skipped)");
    } else {
        check(false, &format!("missing {rom}"));
    }
}

/// Nim `toHex(x)` of a uint32: eight digits.
fn hex8(x: u32) -> String {
    format!("{:08X}", x)
}

/// A Gpu3d with what its Nim cursors point at.
struct G3 {
    g: Box<Gpu3d>,
    v: Vram,
    irq: IrqCtl,
    sched: NdsScheduler,
    /// Nim `g.sched != nil`.
    timed: bool,
}

fn sync(t: &G3) {
    SCHED_NIL.with(|c| c.set(!t.timed));
}

fn write_reg(t: &mut G3, offset: u32, v: u32, mask: u32) {
    sync(t);
    t.g.write_reg(&mut t.v, &mut t.irq, &mut t.sched, offset, v, mask);
}

fn read_reg(t: &mut G3, offset: u32) -> u32 {
    sync(t);
    t.g.read_reg(&mut t.sched, offset)
}

fn on_vblank(t: &mut G3) {
    sync(t);
    t.g.on_vblank(&mut t.irq, &mut t.sched);
}

fn render_frame(t: &mut G3) {
    sync(t);
    t.g.render_frame(&mut t.v);
}

fn wake_at(t: &mut G3, below: isize) -> i64 {
    sync(t);
    t.g.wake_at(&mut t.sched, below as usize)
}

/// Nim `new_gpu3d(vram, irq)`: untimed until given a scheduler.
fn new_g3(v: Vram, irq: IrqCtl) -> G3 {
    let mut g = Box::new(gpu3d::new_gpu3d());
    g.set_raster_threads(raster_threads());
    G3 { g, v, irq, sched: NdsScheduler::new(), timed: false }
}

/// DINGBAT_RASTER_THREADS: the 3D rasteriser's threads for every engine and
/// machine here (the results must not change).
fn raster_threads() -> usize {
    std::env::var("DINGBAT_RASTER_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1)
}

/// The scene drawn again on 1 thread and on 2, 3 and 4 (bands of rows),
/// natively and at HD scales 2 and 4: the same dots, line costs and RDLINES.
fn check_threads(g: &mut G3, name: &str) {
    let base = (*g.g).clone();
    let mut one = base.clone();
    one.set_raster_threads(1);
    render::render_frame(&mut one.ren, &g.v, &one.polys, &one.verts, one.disp3dcnt, one.ren_param, &mut one.raster);
    for t in [2usize, 3, 4] {
        let mut h = base.clone();
        h.set_raster_threads(t);
        render::render_frame(&mut h.ren, &g.v, &h.polys, &h.verts, h.disp3dcnt, h.ren_param, &mut h.raster);
        check(
            h.ren.color == one.ren.color
                && h.ren.line_cost == one.ren.line_cost
                && h.ren.rdlines == one.ren.rdlines
                && h.ren.underflow == one.ren.underflow,
            &format!("{}: drawn on {} threads", name, t),
        );
    }
    for k in [2usize, 4] {
        let mut hd = Vec::new();
        for t in [1usize, 4] {
            let mut h = base.clone();
            h.set_raster_threads(t);
            h.set_hd(k);
            h.render_hd(&mut g.v);
            hd.push(if k == 2 { h.hd2.as_ref().unwrap().color.clone() } else { h.hd4.as_ref().unwrap().color.clone() });
        }
        check(hd[0] == hd[1], &format!("{}: HD x{} drawn on 4 threads", name, k));
    }
}

fn fx(v: f64) -> u32 {
    ((v * 4096.0).round() as i32) as u32 // 20.12
}
fn fx16(v: f64) -> u32 {
    ((v * 4096.0).round() as i16) as u16 as u32
}

/// Through the command port 0x4000400 + id*4 (one dummy write if none).
fn cmd(g: &mut G3, id: isize, params: &[u32]) {
    let o = (0x400 + id * 4) as u32;
    if params.len() == 0 {
        write_reg(g, o, 0, 0xFFFF_FFFFu32);
    }
    for &p in params {
        write_reg(g, o, p, 0xFFFF_FFFFu32);
    }
}

fn reg(g: &mut G3, offset: isize, v: u32, mask: u32) {
    write_reg(g, offset as u32, v, mask);
}

fn rgb15(r: isize, g: isize, b: isize) -> u32 {
    (r | (g << 5) | (b << 10)) as u32
}

fn vtx(g: &mut G3, x: f64, y: f64, z: f64) {
    cmd(g, 0x23, &[fx16(x) | (fx16(y) << 16), fx16(z)]);
}

fn color(g: &mut G3, r: isize, gg: isize, b: isize) {
    cmd(g, 0x20, &[rgb15(r, gg, b)]);
}
fn texcoord(g: &mut G3, s: f64, t: f64) {
    cmd(g, 0x22, &[(((s * 16.0) as i16) as u16 as u32) | ((((t * 16.0) as i16) as u16 as u32) << 16)]);
}

fn poly_attr(alpha: isize, id: isize, front: bool, back: bool, extra: u32) -> u32 {
    (if back { 0x40u32 } else { 0 })
        | (if front { 0x80u32 } else { 0 })
        | ((alpha as u32) << 16)
        | ((id as u32) << 24)
        | extra
}

fn load4x4(g: &mut G3, m: [f64; 16]) {
    let mut p: Vec<u32> = Vec::new();
    for v in m {
        p.push(fx(v));
    }
    cmd(g, 0x16, &p);
}

fn setup(g: &mut G3, clear_alpha: isize) {
    reg(g, 0x060, 0x0001, 0xFFFF_FFFF); // DISP3DCNT: textures on
    reg(g, 0x350, rgb15(2, 2, 6) | ((clear_alpha as u32) << 16) | (63u32 << 24), 0xFFFF_FFFF);
    reg(g, 0x354, 0x7FFF, 0xFFFF); // clear depth: far
    cmd(g, 0x60, &[0xBFFF0000u32]); // viewport 0,0 - 255,191
    cmd(g, 0x10, &[0]);
    cmd(g, 0x15, &[]); // projection = identity
    cmd(g, 0x10, &[2]);
    cmd(g, 0x15, &[]); // position+vector = identity
}

fn finish(g: &mut G3, name: &str) {
    cmd(g, 0x50, &[0]); // SWAP_BUFFERS
    on_vblank(g);
    render_frame(g);
    check_threads(g, name);
    // the host-GPU skip's pass (render_costs) walks the same spans without
    // drawing: the same line costs, RDLINES and underflow flag
    let costs = g.g.ren.line_cost;
    let (rdlines, underflow) = (g.g.ren.rdlines, g.g.ren.underflow);
    // PORT: Nim passes a nil Vram (render_costs reads none); here the scene's.
    {
        let gg = &mut *g.g;
        render_costs(&mut gg.ren, &g.v, &gg.polys, &gg.verts, gg.disp3dcnt, 0);
    }
    check(
        g.g.ren.line_cost == costs && g.g.ren.rdlines == rdlines && g.g.ren.underflow == underflow,
        &format!("{}: line costs without drawing", name),
    );
    // the vertices-only bound is at least every line's cost, and settles
    // RDLINES and the underflow flag only when they come out the same
    let bound = cost_bound(&g.g.polys, &g.g.verts);
    let mut above = true;
    for y in 0..192usize {
        if bound[y] < costs[y] {
            above = false;
        }
    }
    check(above, &format!("{}: the cost bound is at least each line's cost", name));
    let fits = {
        let gg = &mut *g.g;
        costs_fit(&mut gg.ren, &gg.polys, &gg.verts)
    };
    if fits {
        check(rdlines == 46 && !underflow, &format!("{}: a fitting bound gives the drawn RDLINES", name));
    }
    let mut img = vec![0u32; 256 * 192];
    for y in 0..192isize {
        for x in 0..256isize {
            let p = g.g.ren.color[(y * 256 + x) as usize];
            let a = alpha5(p) as isize;
            let bg: isize = if ((x >> 3) + (y >> 3)) % 2 == 0 { 0x60 } else { 0x90 };
            let mut c = 0u32;
            for k in 0..=2u32 {
                let c6 = ((p >> (8 * k)) & 0x3F) as isize;
                let v = (c6 * 4 + (c6 >> 4)) * a / 31 + bg * (31 - a) / 31;
                c = c | ((v as u32) << (8 * k));
            }
            img[(y * 256 + x) as usize] = c | 0xFF00_0000u32;
        }
    }
    let dir = outdir.with(|d| d.borrow().clone());
    let path = std::path::Path::new(&dir).join(format!("{}.png", name));
    write_png(&path.to_string_lossy(), 256, 192, &img);
}

fn px(g: &G3, x: isize, y: isize) -> u32 {
    g.g.ren.color[(y * 256 + x) as usize]
}
fn rgb_of(p: u32) -> (isize, isize, isize) {
    ((p & 0x3F) as isize, ((p >> 8) & 0x3F) as isize, ((p >> 16) & 0x3F) as isize)
}
fn fresh() -> G3 {
    let v = vram::new_vram();
    new_g3(v, IrqCtl::default())
}

/// Nim `$` of a 3-tuple of ints.
fn tup3(t: (isize, isize, isize)) -> String {
    format!("({}, {}, {})", t.0, t.1, t.2)
}

// --- scenes ------------------------------------------------------------------

fn scene_triangle() {
    println!("triangle");
    let mut g = fresh();
    setup(&mut g, 0);
    cmd(&mut g, 0x29, &[poly_attr(31, 0, true, false, 0)]);
    cmd(&mut g, 0x40, &[0]); // BEGIN_VTXS: triangles
    color(&mut g, 31, 0, 0);
    vtx(&mut g, -0.8, -0.8, 0.0);
    color(&mut g, 0, 31, 0);
    vtx(&mut g, 0.8, -0.8, 0.0);
    color(&mut g, 0, 0, 31);
    vtx(&mut g, 0.0, 0.8, 0.0);
    cmd(&mut g, 0x41, &[]);
    finish(&mut g, "tri");
    check(alpha5(px(&g, 5, 5)) == 0, "corner is the transparent rear plane");
    let c = px(&g, 128, 110);
    check(alpha5(c) == 31, "centre is drawn opaque");
    let (r, gg, b) = rgb_of(c);
    check(r > 10 && gg > 10 && b > 10, &format!("centre mixes all three vertex colours: {}", tup3((r, gg, b))));
    let (r2, _, _) = rgb_of(px(&g, 30, 170));
    check(r2 > 50, "bottom-left is near the red vertex");
    check(read_reg(&mut g, 0x604) == 0, "RAM_COUNT empty after the swap");
}

fn scene_quad_packed() {
    println!("quad (packed GXFIFO)");
    let mut g = fresh();
    setup(&mut g, 0);
    // packed: COLOR, BEGIN_VTXS, VTX_10 x2 / VTX_10 x2, END
    fn w(g: &mut G3, v: u32) {
        reg(g, 0x400, v, 0xFFFF_FFFF);
    }
    fn v10(x: f64, y: f64, z: f64) -> u32 {
        let c = |f: f64| -> u32 { (((f * 64.0).round() as isize) & 0x3FF) as u32 };
        c(x) | (c(y) << 10) | (c(z) << 20)
    }
    cmd(&mut g, 0x29, &[poly_attr(31, 0, true, false, 0)]);
    w(&mut g, 0x24244020u32); // COLOR, BEGIN, VTX_10, VTX_10
    w(&mut g, rgb15(31, 31, 0));
    w(&mut g, 1);
    w(&mut g, v10(-0.5, -0.5, 0.0));
    w(&mut g, v10(0.5, -0.5, 0.0));
    w(&mut g, 0x00002424u32); // VTX_10, VTX_10
    w(&mut g, v10(0.5, 0.5, 0.0));
    w(&mut g, v10(-0.5, 0.5, 0.0));
    check((read_reg(&mut g, 0x600) & (1u32 << 26)) != 0, "GXSTAT: FIFO empty after packed run");
    check((read_reg(&mut g, 0x604) & 0xFFF) == 1, "RAM_COUNT: one polygon");
    check((read_reg(&mut g, 0x604) >> 16) == 4, "RAM_COUNT: four vertices");
    finish(&mut g, "quad");
    check(rgb_of(px(&g, 128, 96)) == (63, 63, 0), "quad centre is yellow");
    check(alpha5(px(&g, 60, 96)) == 0, "left of the quad is clear");
    check(alpha5(px(&g, 70, 96)) == 31 && alpha5(px(&g, 185, 96)) == 31, "quad spans x 64..191");
    check(alpha5(px(&g, 193, 96)) == 0, "right of the quad is clear");
}

fn scene_depth() {
    println!("depth overlap");
    let mut g = fresh();
    setup(&mut g, 0);
    cmd(&mut g, 0x29, &[poly_attr(31, 0, true, true, 0)]);
    cmd(&mut g, 0x40, &[0]);
    // red: tilted, near (z -0.5) on the left, far (+0.5) on the right
    color(&mut g, 31, 0, 0);
    vtx(&mut g, -0.9, -0.6, -0.5);
    vtx(&mut g, 0.9, -0.6, 0.5);
    vtx(&mut g, 0.9, 0.6, 0.5);
    color(&mut g, 31, 0, 0);
    vtx(&mut g, -0.9, -0.6, -0.5);
    vtx(&mut g, 0.9, 0.6, 0.5);
    vtx(&mut g, -0.9, 0.6, -0.5);
    // green: flat at z 0, drawn second
    color(&mut g, 0, 31, 0);
    vtx(&mut g, -0.6, -0.9, 0.0);
    vtx(&mut g, 0.6, -0.9, 0.0);
    vtx(&mut g, 0.6, 0.9, 0.0);
    color(&mut g, 0, 31, 0);
    vtx(&mut g, -0.6, -0.9, 0.0);
    vtx(&mut g, 0.6, 0.9, 0.0);
    vtx(&mut g, -0.6, 0.9, 0.0);
    finish(&mut g, "depth");
    check(rgb_of(px(&g, 70, 96)) == (63, 0, 0), "left: red is in front");
    check(rgb_of(px(&g, 186, 96)) == (0, 63, 0), "right: green is in front");
}

fn tex_setup(g: &mut G3) {
    g.v.write_cnt(VramBank::A, 0x83); // bank A: texture slot 0
    g.v.write_cnt(VramBank::B, 0x8B); // bank B: texture slot 1 (4x4 index data)
    g.v.write_cnt(VramBank::E, 0x83); // bank E: texture palette slots 0-3
}

fn scene_textured(g: &mut G3) {
    let v = &mut g.v;
    // direct colour 32x32 checker (8-texel squares) at 0, a hole at its centre
    for t in 0..=31isize {
        for s in 0..=31isize {
            let mut c = if ((s >> 3) + (t >> 3)) % 2 == 0 { 0x801Fu32 } else { 0xFC00u32 };
            if (12..=19).contains(&s) && (12..=19).contains(&t) {
                c = 0;
            }
            v.write16(VramRegion::Texture, ((t * 32 + s) * 2) as usize, c as u16);
        }
    }
    // 16-colour 16x16 vertical stripes at 0x1000, palette 1 (0x20 bytes)
    for t in 0..=15isize {
        for s in (0..=15isize).step_by(2) {
            v.write8(
                VramRegion::Texture,
                (0x1000 + (t * 16 + s) / 2) as usize,
                ((s & 15) | (((s + 1) & 15) << 4)) as u8,
            );
        }
    }
    for i in 0..=15isize {
        v.write16(VramRegion::TexPal, (0x20 + i * 2) as usize, rgb15(i * 2, 31 - i * 2, 16) as u16);
    }
    // 4x4 compressed 16x16 at 0x2000: mode 3 blocks interpolating black-white
    for blk in 0..=15isize {
        v.write32(VramRegion::Texture, (0x2000 + blk * 4) as usize, 0xE4E4E4E4u32); // texels 0,1,2,3 per row
        v.write16(VramRegion::Texture, (0x20000 + 0x1000 + blk * 2) as usize, (0xC000 | 0x10) as u16); // mode 3, pal +0x40
    }
    v.write16(VramRegion::TexPal, 0x40 + 0x40, 0);
    v.write16(VramRegion::TexPal, 0x40 + 0x42, 0x7FFF);
}

fn scene_texture() {
    println!("textured quads");
    let mut g = fresh();
    tex_setup(&mut g);
    scene_textured(&mut g);
    setup(&mut g, 0);
    cmd(&mut g, 0x29, &[poly_attr(31, 0, true, false, 0)]);
    color(&mut g, 31, 31, 31);
    fn quad(g: &mut G3, x0: f64, y0: f64, x1: f64, y1: f64, size: f64) {
        cmd(g, 0x40, &[1]);
        texcoord(g, 0.0, size);
        vtx(g, x0, y0, 0.0);
        texcoord(g, size, size);
        vtx(g, x1, y0, 0.0);
        texcoord(g, size, 0.0);
        vtx(g, x1, y1, 0.0);
        texcoord(g, 0.0, 0.0);
        vtx(g, x0, y1, 0.0);
    }
    // direct, 32x32, repeated twice
    cmd(&mut g, 0x2A, &[0u32 | (3u32 << 16) | (2u32 << 20) | (2u32 << 23) | (7u32 << 26)]);
    quad(&mut g, -0.95, 0.05, -0.05, 0.95, 64.0);
    // 16-colour, 16x16, palette base 0x20
    cmd(&mut g, 0x2A, &[(0x1000u32 / 8) | (1u32 << 20) | (1u32 << 23) | (3u32 << 26)]);
    cmd(&mut g, 0x2B, &[0x20 / 16]);
    quad(&mut g, 0.05, 0.05, 0.95, 0.95, 16.0);
    // 4x4 compressed, 16x16, palette base 0x40
    cmd(&mut g, 0x2A, &[(0x2000u32 / 8) | (1u32 << 20) | (1u32 << 23) | (5u32 << 26)]);
    cmd(&mut g, 0x2B, &[0x40 / 16]);
    quad(&mut g, -0.95, -0.95, -0.05, -0.05, 16.0);
    // untextured, translucent (alpha 16) over the 16-colour quad
    reg(&mut g, 0x060, 0x0009, 0xFFFF_FFFF); // textures + alpha blending
    cmd(&mut g, 0x2A, &[0]);
    cmd(&mut g, 0x29, &[poly_attr(16, 5, true, false, 0)]);
    color(&mut g, 31, 0, 0);
    cmd(&mut g, 0x40, &[1]);
    vtx(&mut g, 0.3, -0.95, -0.1);
    vtx(&mut g, 0.95, -0.95, -0.1);
    vtx(&mut g, 0.95, 0.5, -0.1);
    vtx(&mut g, 0.3, 0.5, -0.1);
    finish(&mut g, "texture");
    // direct quad covers x 6..121, y 5..90; texel squares are 8 texels =
    // ~7 dots at 2 repeats over 115 dots
    check(
        rgb_of(px(&g, 10, 10)) == (63, 0, 0) || rgb_of(px(&g, 10, 10)) == (0, 0, 63),
        &format!("direct texture texel colour: {}", hex8(px(&g, 10, 10))),
    );
    check(alpha5(px(&g, 35, 26)) == 0, "direct texture alpha-0 texel shows through");
    let (r1, g1, _) = rgb_of(px(&g, 140, 30));
    check(g1 > r1, "16-colour stripes: green-heavy on the left");
    let (r2, g2, _) = rgb_of(px(&g, 185, 30));
    check(r2 > g2 - 30, "16-colour stripes: redder on the right");
    // each block row is texels 0, 1, 2, 3 = black, white, 3/8, 5/8 (mode 3);
    // texel 0 covers about x 6..13, texel 3 about x 28..35
    let (dr, _, _) = rgb_of(px(&g, 9, 150));
    let (br, _, _) = rgb_of(px(&g, 31, 150));
    check(dr == 0 && br > 30 && br < 45, "4x4 compressed: mode 3 texel 0 black, texel 3 at 5/8");
    // over the alpha-0 rear plane a translucent dot is written, not blended
    check(
        px(&g, 200, 150) == 0x1000003Fu32,
        &format!("translucent red over the rear plane: {}", hex8(px(&g, 200, 150))),
    );
    let t = px(&g, 200, 70);
    let (tr, tg, _) = rgb_of(t);
    check(alpha5(t) == 31 && tr > 40 && tg < 40, &format!("translucent red blends over the quad: {}", hex8(t)));
}

fn rot_x(a: f64) -> [f64; 9] {
    [1.0, 0.0, 0.0, 0.0, a.cos(), a.sin(), 0.0, -a.sin(), a.cos()]
}
fn rot_y(a: f64) -> [f64; 9] {
    [a.cos(), 0.0, -a.sin(), 0.0, 1.0, 0.0, a.sin(), 0.0, a.cos()]
}

fn perspective(g: &mut G3, fovy: f64, aspect: f64, n: f64, f: f64) {
    let c = 1.0 / (fovy / 2.0).tan();
    cmd(g, 0x10, &[0]);
    load4x4(
        g,
        [
            c / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            c,
            0.0,
            0.0,
            0.0,
            0.0,
            (n + f) / (n - f),
            -1.0,
            0.0,
            0.0,
            2.0 * n * f / (n - f),
            0.0,
        ],
    );
    cmd(g, 0x10, &[2]);
}

type Face = ([isize; 3], [isize; 3], [isize; 3]);
const FACES: [Face; 6] = [
    ([1, 0, 0], [0, 1, 0], [0, 0, 1]),
    ([-1, 0, 0], [0, 0, 1], [0, 1, 0]),
    ([0, 1, 0], [0, 0, 1], [1, 0, 0]),
    ([0, -1, 0], [1, 0, 0], [0, 0, 1]),
    ([0, 0, 1], [1, 0, 0], [0, 1, 0]),
    ([0, 0, -1], [0, 1, 0], [1, 0, 0]),
];

fn cube(g: &mut G3, lit: bool) {
    let faces = FACES;
    const cols: [(isize, isize, isize); 6] =
        [(31, 0, 0), (0, 31, 0), (0, 0, 31), (31, 31, 0), (31, 0, 31), (0, 31, 31)];
    cmd(g, 0x40, &[1]);
    for (i, (n, u, v)) in faces.iter().enumerate() {
        if lit {
            let nc = |k: usize| -> u32 { ((n[k] * 0x1FF) & 0x3FF) as u32 };
            cmd(g, 0x21, &[nc(0) | (nc(1) << 10) | (nc(2) << 20)]);
        } else {
            color(g, cols[i].0, cols[i].1, cols[i].2);
        }
        for (a, b) in [(-1isize, -1isize), (1, -1), (1, 1), (-1, 1)] {
            let mut p = [0f64; 3];
            for k in 0..=2usize {
                p[k] = 0.5 * ((n[k] + a * u[k] + b * v[k]) as f64);
            }
            vtx(g, p[0], p[1], p[2]);
        }
    }
}

fn scene_cube() {
    println!("rotated cube");
    let mut g = fresh();
    setup(&mut g, 0);
    perspective(&mut g, 70.0 * PI / 180.0, 256.0 / 192.0, 0.1, 40.0);
    cmd(&mut g, 0x15, &[]);
    cmd(&mut g, 0x1C, &[fx(0.0), fx(0.0), fx(-2.2)]);
    let mut m: Vec<u32> = Vec::new();
    for x in rot_y(0.6) {
        m.push(fx(x));
    }
    cmd(&mut g, 0x1A, &m);
    m.clear();
    for x in rot_x(0.5) {
        m.push(fx(x));
    }
    cmd(&mut g, 0x1A, &m);
    cmd(&mut g, 0x29, &[poly_attr(31, 1, true, false, 0)]);
    cube(&mut g, false);
    let rc = read_reg(&mut g, 0x604);
    check((rc & 0xFFF) == 3, &format!("back faces culled: 3 of 6 stored, got {}", read_reg(&mut g, 0x604) & 0xFFF));
    finish(&mut g, "cube");
    check(alpha5(px(&g, 128, 96)) == 31, "cube covers the centre");
    check(alpha5(px(&g, 5, 5)) == 0, "corner is clear");
}

fn scene_lit_cube() {
    println!("lit cube (2 lights)");
    let mut g = fresh();
    setup(&mut g, 0);
    perspective(&mut g, 60.0 * PI / 180.0, 256.0 / 192.0, 0.1, 40.0);
    cmd(&mut g, 0x15, &[]);
    // light 0 white from the upper left front, light 1 dim blue from the right
    let lv = |x: f64, y: f64, z: f64, n: isize| -> u32 {
        ((((x * 511.0) as isize) & 0x3FF) as u32)
            | (((((y * 511.0) as isize) & 0x3FF) as u32) << 10)
            | (((((z * 511.0) as isize) & 0x3FF) as u32) << 20)
            | ((n as u32) << 30)
    };
    cmd(&mut g, 0x32, &[lv(0.577, -0.577, -0.577, 0)]);
    cmd(&mut g, 0x33, &[rgb15(31, 31, 31)]);
    cmd(&mut g, 0x32, &[lv(-0.9, 0.0, -0.43, 1)]);
    cmd(&mut g, 0x33, &[rgb15(0, 0, 20) | (1u32 << 30)]);
    cmd(&mut g, 0x30, &[rgb15(24, 20, 12) | (rgb15(6, 6, 6) << 16)]); // diffuse / ambient
    cmd(&mut g, 0x31, &[rgb15(16, 16, 16) | (rgb15(0, 0, 0) << 16)]); // specular / emission
    cmd(&mut g, 0x1C, &[fx(0.0), fx(0.0), fx(-2.5)]);
    let mut m: Vec<u32> = Vec::new();
    for x in rot_y(-0.7) {
        m.push(fx(x));
    }
    cmd(&mut g, 0x1A, &m);
    m.clear();
    for x in rot_x(0.45) {
        m.push(fx(x));
    }
    cmd(&mut g, 0x1A, &m);
    cmd(&mut g, 0x29, &[poly_attr(31, 2, true, false, 0) | 3]); // lights 0 and 1
    cmd(&mut g, 0x40, &[1]); // latch the light enables
    cube(&mut g, true);
    finish(&mut g, "cube_lit");
    check(alpha5(px(&g, 128, 96)) == 31, "lit cube covers the centre");
}

fn scene_strips_and_clip() {
    println!("strips + clipping");
    let mut g = fresh();
    setup(&mut g, 0);
    cmd(&mut g, 0x29, &[poly_attr(31, 0, true, false, 0)]);
    // a triangle strip zig-zag running off both sides (clipped)
    cmd(&mut g, 0x40, &[2]);
    for i in 0..=9isize {
        let x = -1.4 + (i as f64) * 0.31;
        let y = if i % 2 == 0 { 0.8 } else { 0.2 }; // v0 v1 v2 anticlockwise
        color(&mut g, i * 3, 31 - i * 3, 10);
        vtx(&mut g, x, y, 0.0);
    }
    // a quad strip
    cmd(&mut g, 0x40, &[3]);
    for i in 0..=5isize {
        color(&mut g, 31, i * 6, 0);
        vtx(&mut g, -0.9 + (i as f64) * 0.35, -0.2, 0.0);
        vtx(&mut g, -0.9 + (i as f64) * 0.35, -0.8, 0.0);
    }
    finish(&mut g, "strips");
    check(alpha5(px(&g, 0, 60)) == 31 || alpha5(px(&g, 1, 50)) == 31, "clipped strip reaches the left border");
    check(alpha5(px(&g, 128, 130)) == 31, "quad strip drawn (front faces)");
}

fn scene_effects() {
    println!("wire-frame, edge marking, fog, A3I5/A5I3, 4/256-colour");
    let mut g = fresh();
    tex_setup(&mut g);
    {
        let v = &mut g.v;
        // A3I5 8x8 at 0x3000: alpha rises left to right, index = row
        for t in 0..=7isize {
            for s in 0..=7isize {
                v.write8(VramRegion::Texture, (0x3000 + t * 8 + s) as usize, ((s << 5) | t) as u8);
            }
        }
        // A5I3 8x8 at 0x3100: alpha rises top to bottom, index = column
        for t in 0..=7isize {
            for s in 0..=7isize {
                v.write8(VramRegion::Texture, (0x3100 + t * 8 + s) as usize, (((t * 4 + 3) << 3) | (s & 7)) as u8);
            }
        }
        // 4-colour 8x8 at 0x3200 (diagonal bands), palette at 0x08 (8-byte steps)
        for t in 0..=7isize {
            let mut b0: isize = 0;
            let mut b1: isize = 0;
            for s in 0..=3isize {
                b0 = b0 | (((s + t) & 3) << (2 * s));
            }
            for s in 4..=7isize {
                b1 = b1 | (((s + t) & 3) << (2 * (s - 4)));
            }
            v.write8(VramRegion::Texture, (0x3200 + t * 2) as usize, b0 as u8);
            v.write8(VramRegion::Texture, (0x3201 + t * 2) as usize, b1 as u8);
        }
        for (i, c) in [rgb15(31, 31, 31), rgb15(31, 0, 0), rgb15(0, 31, 0), rgb15(0, 0, 31)].iter().enumerate() {
            v.write16(VramRegion::TexPal, (0x08 + i as isize * 2) as usize, *c as u16);
        }
        // 256-colour 8x8 at 0x3300, palette at 0x200: index = t*8+s, grey ramp
        for i in 0..=63isize {
            v.write8(VramRegion::Texture, (0x3300 + i) as usize, i as u8);
        }
        for i in 0..=63isize {
            v.write16(VramRegion::TexPal, (0x200 + i * 2) as usize, rgb15(i >> 1, i >> 1, i >> 1) as u16);
        }
        for i in 0..=31isize {
            v.write16(VramRegion::TexPal, (0x20 + i * 2) as usize, rgb15(31, i, 31 - i) as u16); // A3I5/A5I3 pal
        }
    }
    setup(&mut g, 31);
    reg(&mut g, 0x060, 0x00A9, 0xFFFF_FFFF); // textures, blending, edge marking, fog
    reg(&mut g, 0x330, rgb15(31, 31, 31), 0xFFFF); // edge colour 0 (IDs 0-7): white
    reg(&mut g, 0x358, rgb15(16, 16, 20) | (31u32 << 16), 0xFFFF_FFFF); // fog colour
    reg(&mut g, 0x35C, 0x3C00, 0xFFFF); // fog offset: boundaries 0x4000 up
    for i in 0..=7isize {
        reg(&mut g, 0x360 + i * 4, (core::cmp::min(127, i * 16 * 4) as u32) * 0x01010101u32, 0xFFFF_FFFF);
    }
    fn quad(g: &mut G3, x0: f64, y0: f64, x1: f64, y1: f64, z: f64, size: f64) {
        cmd(g, 0x40, &[1]);
        texcoord(g, 0.0, size);
        vtx(g, x0, y0, z);
        texcoord(g, size, size);
        vtx(g, x1, y0, z);
        texcoord(g, size, 0.0);
        vtx(g, x1, y1, z);
        texcoord(g, 0.0, 0.0);
        vtx(g, x0, y1, z);
    }
    color(&mut g, 31, 31, 31);
    // top row: wire-frame quad, edge-marked opaque quad (ID 1 over rear ID 63)
    cmd(&mut g, 0x2A, &[0]);
    cmd(&mut g, 0x29, &[poly_attr(0, 1, true, false, 0)]);
    quad(&mut g, -0.9, 0.2, -0.45, 0.9, 0.0, 8.0);
    cmd(&mut g, 0x29, &[poly_attr(31, 2, true, false, 0)]);
    color(&mut g, 0, 16, 31);
    quad(&mut g, -0.35, 0.2, 0.1, 0.9, 0.0, 8.0);
    // fogged quad, receding: near on the left, far on the right
    cmd(&mut g, 0x29, &[poly_attr(31, 9, true, false, 0x8000)]);
    color(&mut g, 31, 16, 0);
    cmd(&mut g, 0x40, &[1]);
    vtx(&mut g, 0.2, 0.2, 0.0);
    vtx(&mut g, 0.9, 0.2, 0.99);
    vtx(&mut g, 0.9, 0.9, 0.99);
    vtx(&mut g, 0.2, 0.9, 0.0);
    // bottom row: A3I5, A5I3, 4-colour, 256-colour
    color(&mut g, 31, 31, 31);
    cmd(&mut g, 0x29, &[poly_attr(31, 10, true, false, 0)]);
    cmd(&mut g, 0x2B, &[0x20 / 16]);
    cmd(&mut g, 0x2A, &[(0x3000u32 / 8) | (1u32 << 26)]);
    quad(&mut g, -0.95, -0.9, -0.55, -0.1, 0.0, 8.0);
    cmd(&mut g, 0x2A, &[(0x3100u32 / 8) | (6u32 << 26)]);
    quad(&mut g, -0.45, -0.9, -0.05, -0.1, 0.0, 8.0);
    cmd(&mut g, 0x2B, &[0x08 / 8]);
    cmd(&mut g, 0x2A, &[(0x3200u32 / 8) | (2u32 << 26) | (3u32 << 16)]);
    quad(&mut g, 0.05, -0.9, 0.45, -0.1, 0.0, 16.0);
    cmd(&mut g, 0x2B, &[0x200 / 16]);
    cmd(&mut g, 0x2A, &[(0x3300u32 / 8) | (4u32 << 26)]);
    quad(&mut g, 0.55, -0.9, 0.95, -0.1, 0.0, 8.0);
    finish(&mut g, "effects");
    // wire-frame: edges drawn, inside shows the rear plane
    check(rgb_of(px(&g, 12, 40)) == (63, 63, 63), &format!("wire-frame left edge drawn: {}", hex8(px(&g, 12, 40))));
    check(rgb_of(px(&g, 40, 40)) == rgb_of(px(&g, 3, 3)), "wire-frame inside is the rear plane");
    // edge marking: the opaque quad's border takes the edge colour
    check(rgb_of(px(&g, 83, 40)) == (63, 63, 63), &format!("edge-marked border is white: {}", hex8(px(&g, 83, 40))));
    check(rgb_of(px(&g, 85, 40)) == (0, 33, 63), "edge-marked interior keeps its colour");
    // fog: more fog to the right
    let (nr, _, _) = rgb_of(px(&g, 160, 40));
    let (fr, _, _) = rgb_of(px(&g, 236, 40));
    check(nr > fr, &format!("fog thickens with depth: {} vs {}", nr, fr));
    // A3I5: transparent column 0, solid on the right
    check(
        px(&g, 7, 150) == px(&g, 3, 3) && px(&g, 50, 150) != px(&g, 3, 3),
        "A3I5: alpha-0 column not drawn, solid column drawn",
    );
    check(
        rgb_of(px(&g, 170, 150)) != rgb_of(px(&g, 175, 150)) || rgb_of(px(&g, 170, 150)) != rgb_of(px(&g, 170, 156)),
        "4-colour bands",
    );
    let (d0, _, _) = rgb_of(px(&g, 198, 106));
    let (d1, _, _) = rgb_of(px(&g, 246, 172));
    check(d1 > d0, &format!("256-colour ramp brightens: {} -> {}", d0, d1));
}

fn scene_shadow() {
    println!("shadow volume");
    let mut g = fresh();
    setup(&mut g, 31);
    reg(&mut g, 0x060, 0x0008, 0xFFFF_FFFF);
    cmd(&mut g, 0x50, &[1]); // manual translucent order (mask before colour) from here on
    on_vblank(&mut g);
    // floor: an opaque quad, ID 1
    cmd(&mut g, 0x29, &[poly_attr(31, 1, true, false, 0)]);
    color(&mut g, 20, 28, 20);
    cmd(&mut g, 0x40, &[1]);
    vtx(&mut g, -0.9, -0.9, 0.0);
    vtx(&mut g, 0.9, -0.9, 0.0);
    vtx(&mut g, 0.9, 0.9, 0.0);
    vtx(&mut g, -0.9, 0.9, 0.0);
    // a box straddling the floor (z -0.5..0.5) over the centre: mask pass
    // renders its back faces with ID 0, then the colour pass its front, ID 2
    fn box_(g: &mut G3) {
        let faces = FACES;
        cmd(g, 0x40, &[1]);
        for (n, u, v) in faces.iter() {
            for (a, b) in [(-1isize, -1isize), (1, -1), (1, 1), (-1, 1)] {
                let mut p = [0f64; 3];
                for k in 0..=2usize {
                    p[k] = 0.4 * ((n[k] + a * u[k] + b * v[k]) as f64);
                }
                // identity projection: smaller z is nearer, so mirror z to keep the
                // outward faces' winding (front = facing -z)
                vtx(g, p[0], p[1], -p[2]);
            }
        }
    }
    color(&mut g, 0, 0, 0);
    cmd(&mut g, 0x29, &[poly_attr(16, 0, false, true, 0) | 0x30]);
    box_(&mut g);
    cmd(&mut g, 0x29, &[poly_attr(16, 2, true, false, 0) | 0x30]);
    box_(&mut g);
    finish(&mut g, "shadow");
    let (fr, fg, _) = rgb_of(px(&g, 20, 20));
    let (sr, sg, _) = rgb_of(px(&g, 128, 96));
    check(sg < fg && sr < fr, &format!("shadow darkens the floor inside the volume: {}", hex8(px(&g, 128, 96))));
}

fn scene_wbuffer() {
    println!("W-buffer + perspective texture");
    let mut g = fresh();
    tex_setup(&mut g);
    scene_textured(&mut g);
    setup(&mut g, 0);
    perspective(&mut g, 60.0 * PI / 180.0, 256.0 / 192.0, 0.1, 40.0);
    cmd(&mut g, 0x15, &[]);
    cmd(&mut g, 0x29, &[poly_attr(31, 0, true, true, 0)]);
    color(&mut g, 31, 31, 31);
    cmd(&mut g, 0x2A, &[0u32 | (3u32 << 16) | (2u32 << 20) | (2u32 << 23) | (7u32 << 26)]);
    // a floor plane receding into the distance, textured 8x repeated
    cmd(&mut g, 0x40, &[1]);
    texcoord(&mut g, 0.0, 256.0);
    vtx(&mut g, -1.0, -0.5, -0.5);
    texcoord(&mut g, 256.0, 256.0);
    vtx(&mut g, 1.0, -0.5, -0.5);
    texcoord(&mut g, 256.0, 0.0);
    vtx(&mut g, 1.0, -0.5, -7.9);
    texcoord(&mut g, 0.0, 0.0);
    vtx(&mut g, -1.0, -0.5, -7.9);
    cmd(&mut g, 0x50, &[2]); // W-buffering for what follows
    on_vblank(&mut g);
    cmd(&mut g, 0x40, &[1]);
    texcoord(&mut g, 0.0, 256.0);
    vtx(&mut g, -1.0, -0.5, -0.5);
    texcoord(&mut g, 256.0, 256.0);
    vtx(&mut g, 1.0, -0.5, -0.5);
    texcoord(&mut g, 256.0, 0.0);
    vtx(&mut g, 1.0, -0.5, -7.9);
    texcoord(&mut g, 0.0, 0.0);
    vtx(&mut g, -1.0, -0.5, -7.9);
    finish(&mut g, "wbuffer");
    check(alpha5(px(&g, 128, 180)) == 31, "near floor drawn");
}

fn scene_line_gaps() {
    // Hardware display captures (StrikerX3/nds-interp, TL-<dx>x<dy>: a white
    // wire-frame line from dot (0,0), drawn with w = 3.0): an x-major run's
    // far end steps the slope without its low 9 bits, so a dot whose centre
    // x(y+1) passes by less than that is left out (docs/nds/3d-edges.md).
    println!("line gaps (hardware captures)");
    for (dx, dy, gapx, gapy, has) in
        [(69isize, 49isize, 53isize, 37isize, false), (251, 69, 145, 39, false), (97, 16, 48, 7, true)]
    {
        let mut g = fresh();
        reg(&mut g, 0x060, 0x0008, 0xFFFF);
        reg(&mut g, 0x350, (31u32 << 16) | (63u32 << 24), 0xFFFF_FFFF);
        reg(&mut g, 0x354, 0x7FFF, 0xFFFF);
        cmd(&mut g, 0x60, &[0xBFFF0000u32]);
        cmd(&mut g, 0x10, &[0]);
        let mut m = [0f64; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 3.0;
        load4x4(&mut g, m);
        cmd(&mut g, 0x10, &[2]);
        cmd(&mut g, 0x15, &[]);
        cmd(&mut g, 0x29, &[poly_attr(0, 0, true, true, 0)]);
        cmd(&mut g, 0x40, &[0]);
        color(&mut g, 31, 31, 31);
        fn v16(g: &mut G3, vx: isize, vy: isize) {
            cmd(g, 0x23, &[((vx as i16) as u16 as u32) | (((vy as i16) as u16 as u32) << 16), 0]);
        }
        v16(&mut g, -12288, 12288);
        v16(&mut g, -12288, 12288);
        v16(&mut g, -12288 + dx * 96, 12288 - dy * 128);
        cmd(&mut g, 0x41, &[]);
        cmd(&mut g, 0x50, &[0]);
        on_vblank(&mut g);
        render_frame(&mut g);
        // the rear plane is black, the line white
        let drawn = (px(&g, gapx, gapy) & 0x3F3F3F) != 0;
        check(
            drawn == has,
            &format!(
                "line to ({},{}): dot ({},{}) {} as on hardware",
                dx,
                dy,
                gapx,
                gapy,
                if has { "drawn" } else { "left out" }
            ),
        );
        check((px(&g, gapx - 1, gapy) & 0x3F3F3F) != 0, &format!("line to ({},{}): the dot before is drawn", dx, dy));
    }
}

fn scene_eye_vertex() {
    // A triangle with a corner at the eye point, clip space (0, 0, 0, 0):
    // the projection sets w = z, so the vertex at the origin weighs nothing
    // and the perspective factor along its edges is 0/0 at that end
    // (render.nim pfac; 140 of this scene's dots reach it). An unguarded
    // division traps in the wasm build; render.nim runs with checks off and
    // arm64 answers 0, so natively this pins only that the scene draws, and
    // draws alike every time.
    println!("eye-point vertex (w = 0)");
    let mut crcs: Vec<u32> = Vec::new();
    for _ in 0..=1 {
        let mut g = fresh();
        setup(&mut g, 0);
        cmd(&mut g, 0x10, &[0]);
        load4x4(&mut g, [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        cmd(&mut g, 0x10, &[2]);
        cmd(&mut g, 0x29, &[poly_attr(31, 0, true, true, 0)]);
        cmd(&mut g, 0x40, &[0]);
        color(&mut g, 31, 0, 0);
        vtx(&mut g, 0.0, 0.0, 0.0);
        color(&mut g, 0, 31, 0);
        vtx(&mut g, -0.25, -0.25, 0.5);
        color(&mut g, 0, 0, 31);
        vtx(&mut g, 0.0, 0.25, 1.0);
        cmd(&mut g, 0x41, &[]);
        finish(&mut g, "eye_vertex");
        let mut pxs = vec![0u8; 256 * 192 * 4];
        for i in 0..256 * 192usize {
            for k in 0..=3usize {
                pxs[i * 4 + k] = ((g.g.ren.color[i] >> (8 * k)) & 0xFF) as u8;
            }
        }
        crcs.push(crc32(&pxs));
    }
    check(crcs[0] == crcs[1], "an eye-point vertex draws the same twice");
}

fn scene_overlap_edges() {
    // polyrastertest's "curse of edge marking" (docs/nds/3d-edges.md): a
    // white triangle and a red one 16/4096 behind it share their diagonal;
    // with edge marking alone and one polygon ID the red one's left edge
    // wins over the white one's right edge ("right ymajor/vert (overriden by
    // left ymajor/vert)"); not with different IDs, nor with AA too (the
    // test program's notes; the scene's projection and vertices).
    println!("overlapping edges with edge marking (polyrastertest notes)");
    for (cnt, wid, want_red, what) in [
        (0x20u32, 0u32, true, "edge marking, one ID: red edge shows"),
        (0x20u32, 1u32, false, "different IDs: white"),
        (0x30u32, 0u32, false, "edge marking + AA: white"),
    ] {
        let mut g = fresh();
        reg(&mut g, 0x060, cnt, 0xFFFF);
        reg(&mut g, 0x350, (31u32 << 16) | (63u32 << 24), 0xFFFF_FFFF);
        reg(&mut g, 0x354, 0x7FFF, 0xFFFF);
        cmd(&mut g, 0x60, &[(191u32 << 24) | (255u32 << 16)]);
        cmd(&mut g, 0x10, &[0]);
        let mut m = [0u32; 16];
        for (i, v) in [131586isize, 0, 0, 0, 0, -175677, 0, 0, 0, 0, -1024, 0, 16, 21, -4096, 4096].iter().enumerate() {
            m[i] = (*v as i32) as u32;
        }
        cmd(&mut g, 0x16, &m);
        cmd(&mut g, 0x10, &[2]);
        cmd(&mut g, 0x15, &[]);
        fn v16(g: &mut G3, x: isize, y: isize, z: isize) {
            cmd(g, 0x23, &[((x as i16) as u16 as u32) | (((y as i16) as u16 as u32) << 16), (z as i16) as u16 as u32]);
        }
        cmd(&mut g, 0x29, &[(31u32 << 16) | 0xC0 | (wid << 24)]);
        cmd(&mut g, 0x40, &[0]);
        cmd(&mut g, 0x20, &[0x7FFF]);
        v16(&mut g, 32, -32, 0);
        v16(&mut g, -32, -32, 0);
        v16(&mut g, -32, 32, 0);
        cmd(&mut g, 0x29, &[(31u32 << 16) | 0xC0]);
        cmd(&mut g, 0x40, &[0]);
        cmd(&mut g, 0x20, &[0x001F]);
        v16(&mut g, 32, -32, -16);
        v16(&mut g, 32, 32, -16);
        v16(&mut g, -32, 32, -16);
        cmd(&mut g, 0x41, &[]);
        cmd(&mut g, 0x50, &[0]);
        on_vblank(&mut g);
        render_frame(&mut g);
        // (127, 95): the shared diagonal's dot on row 95 (128 is red's own)
        let p = px(&g, 127, 95);
        let red = (p & 0x3F) > 40 && ((p >> 8) & 0x3F) < 20;
        check(red == want_red, &format!("{} (dot 127,95: {:06X})", what, p & 0xFFFFFF));
    }
}

fn scene_registers() {
    println!("registers");
    let mut g = fresh();
    cmd(&mut g, 0x10, &[2]);
    for i in 0..=2 {
        cmd(&mut g, 0x11, &[]);
    }
    check(((read_reg(&mut g, 0x600) >> 8) & 31) == 3, "push x3: stack level 3");
    cmd(&mut g, 0x12, &[2]);
    check(((read_reg(&mut g, 0x600) >> 8) & 31) == 1, "pop 2: stack level 1");
    for i in 0..=31 {
        cmd(&mut g, 0x11, &[]);
    }
    check((read_reg(&mut g, 0x600) & 0x8000) != 0, "stack overflow flags GXSTAT.15");
    reg(&mut g, 0x600, 0x8000, 0xFFFF_FFFF);
    check((read_reg(&mut g, 0x600) & 0x8000) == 0, "GXSTAT.15 acknowledged");
    // SWAP_BUFFERS stalls the FIFO until V-blank
    cmd(&mut g, 0x50, &[0]);
    cmd(&mut g, 0x15, &[]);
    cmd(&mut g, 0x10, &[0]);
    let st = read_reg(&mut g, 0x600);
    check(
        ((st >> 16) & 0x1FF) == 0 && (st & (1u32 << 27)) != 0 && (st & (1u32 << 26)) != 0,
        &format!("two commands behind the swap sit in the PIPE: FIFO empty, engine busy: {}", hex8(st)),
    );
    for i in 0..10 {
        cmd(&mut g, 0x15, &[]);
    }
    let st2 = read_reg(&mut g, 0x600);
    check(((st2 >> 16) & 0x1FF) == 8, &format!("12 queued: 4 in the PIPE, 8 in the FIFO: {}", hex8(st2)));
    on_vblank(&mut g);
    check((read_reg(&mut g, 0x600) & (1u32 << 26)) != 0, "FIFO drained at V-blank");
    // POS_TEST through identity clip matrix
    cmd(&mut g, 0x10, &[0]);
    cmd(&mut g, 0x15, &[]);
    cmd(&mut g, 0x10, &[1]);
    cmd(&mut g, 0x15, &[]);
    cmd(&mut g, 0x71, &[fx16(0.5) | (fx16(-0.25) << 16), fx16(1.0)]);
    check(
        read_reg(&mut g, 0x620) == 0x800 && read_reg(&mut g, 0x624) == fx(-0.25) && read_reg(&mut g, 0x62C) == 0x1000,
        "POS_TEST result",
    );
    // box test: a box at the origin is in view, one far off is not
    cmd(&mut g, 0x70, &[0, fx16(0.5) << 16, fx16(0.5) | (fx16(0.5) << 16)]);
    check((read_reg(&mut g, 0x600) & 2) != 0, "BOX_TEST inside");
    cmd(&mut g, 0x70, &[fx16(3.0) | (fx16(3.0) << 16), fx16(3.0) | (fx16(0.5) << 16), fx16(0.5) | (fx16(0.5) << 16)]);
    check((read_reg(&mut g, 0x600) & 2) == 0, "BOX_TEST outside");
    // FIFO IRQ: mode 2 (empty) raises IF.21
    let irq = IrqCtl::default();
    let mut g2 = new_g3(vram::new_vram(), irq);
    reg(&mut g2, 0x600, 2u32 << 30, 0xC000_0000u32);
    check((g2.irq.iff & (1u32 << 21)) != 0, "GX FIFO empty IRQ raised");
}

fn scene_timing() {
    println!("command timing (GBATEK cycles), FIFO stall, swap");
    let mut g = new_g3(vram::new_vram(), IrqCtl::default());
    // g.sched = sc
    g.sched = NdsScheduler::new();
    g.timed = true;
    g.sched.now = 1000;
    // BOX_TEST: 103 bus cycles = 206 master; GXSTAT.0/27 until then
    cmd(&mut g, 0x70, &[0, fx16(0.5) << 16, fx16(0.5) | (fx16(0.5) << 16)]);
    check((read_reg(&mut g, 0x600) & 0x0800_0001u32) == 0x0800_0001u32, "BOX_TEST busy at its start");
    g.sched.now = 1000 + 205;
    check((read_reg(&mut g, 0x600) & 1) == 1, "BOX_TEST still busy 1 cycle before 103");
    g.sched.now = 1000 + 206;
    check((read_reg(&mut g, 0x600) & 0x0800_0001u32) == 0, "BOX_TEST done after 103 bus cycles");
    // MTX_PUSH sets GXSTAT.14 for 17 cycles; the level changes at once
    cmd(&mut g, 0x10, &[1]);
    cmd(&mut g, 0x11, &[]);
    check(((read_reg(&mut g, 0x600) >> 8) & 31) == 0, "push waits for MTX_MODE's cycle");
    g.sched.now += 2;
    let st = read_reg(&mut g, 0x600);
    check((st & 0x4000) != 0 && ((st >> 8) & 31) == 1, &format!("push: stack busy, level 1: {}", hex8(st)));
    g.sched.now += 33;
    check((read_reg(&mut g, 0x600) & 0x4000) != 0, "push busy at 16.5 cycles");
    g.sched.now += 1;
    check((read_reg(&mut g, 0x600) & 0x4000) == 0, "push done after 17 cycles");
    // commands queue behind a busy engine: 10 IDENTITY = 190 cycles
    let t0 = g.sched.now;
    for i in 0..10 {
        cmd(&mut g, 0x15, &[]);
    }
    g.sched.now = t0 + 2 * 190 - 1;
    check((read_reg(&mut g, 0x600) & (1u32 << 27)) != 0, "10 x MTX_IDENTITY busy until 190 cycles");
    g.sched.now = t0 + 2 * 190;
    check((read_reg(&mut g, 0x600) & (1u32 << 27)) == 0, "10 x MTX_IDENTITY done at 190 cycles");
    // a test queued behind other commands is busy from the write that
    // completes it (docs/dev/oracles.md): 2 IDENTITY = 38 cycles, then its 103
    let t1 = g.sched.now;
    for i in 0..2 {
        cmd(&mut g, 0x15, &[]);
    }
    cmd(&mut g, 0x70, &[fx16(2.0), fx16(0.5) << 16, fx16(0.5) | (fx16(0.5) << 16)]);
    check((read_reg(&mut g, 0x600) & 1) == 1, "BOX_TEST busy while queued");
    g.sched.now = t1 + 2 * 38 + 1;
    check((read_reg(&mut g, 0x600) & 1) == 1, "BOX_TEST busy once started");
    g.sched.now = t1 + 2 * (38 + 103);
    check((read_reg(&mut g, 0x600) & 3) == 0, "queued BOX_TEST done, outside the view volume");
    // a game's culling loop (Golden Sun: Dark Dawn): MTX_LOAD_4x3 + BOX_TEST
    // per model, GXSTAT.0 polled straight after; each model reads its own
    // result, not the one before's
    for (i, inside) in [true, false, false, true, true, false].into_iter().enumerate() {
        cmd(&mut g, 0x17, &[0x1000, 0, 0, 0, 0x1000, 0, 0, 0, 0x1000, 0, 0, 0]);
        cmd(&mut g, 0x70, &[(if inside { 0u32 } else { fx16(2.0) }), fx16(0.5) << 16, fx16(0.5) | (fx16(0.5) << 16)]);
        let mut polls = 0;
        while (read_reg(&mut g, 0x600) & 1) != 0 && polls < 100 {
            g.sched.now += 8;
            polls += 1;
        }
        check(
            ((read_reg(&mut g, 0x600) & 2) != 0) == inside && polls > 0,
            &format!("model {}: BOX_TEST polled behind MTX_LOAD_4x3 ({} polls)", i, polls),
        );
    }
    // NORMAL: 9, 9, 10, 11, 12 cycles for 0..4 lights (docs/dev/oracles.md)
    for (mask, want) in [(0i64, 9i64), (1, 9), (3, 10), (7, 11), (15, 12)] {
        cmd(&mut g, 0x29, &[(mask as u32) | 0x1F0080u32]);
        cmd(&mut g, 0x40, &[0]);
        g.sched.now += 100;
        let t1 = g.sched.now;
        cmd(&mut g, 0x21, &[0]);
        g.sched.now = t1 + 2 * want - 1;
        check(
            (read_reg(&mut g, 0x600) & (1u32 << 27)) != 0,
            &format!("NORMAL with mask {} busy at {}", mask, want - 1),
        );
        g.sched.now = t1 + 2 * want;
        check((read_reg(&mut g, 0x600) & (1u32 << 27)) == 0, &format!("NORMAL with mask {} done at {}", mask, want));
    }
    cmd(&mut g, 0x41, &[]);
    // MTX_TRANS in mode 2: 22 + 30
    cmd(&mut g, 0x10, &[2]);
    g.sched.now += 100;
    let t2 = g.sched.now;
    cmd(&mut g, 0x1C, &[0, 0, 0]);
    g.sched.now = t2 + 2 * 52 - 1;
    check((read_reg(&mut g, 0x600) & (1u32 << 27)) != 0, "MTX_TRANS mode 2 busy at 51");
    g.sched.now = t2 + 2 * 52;
    check((read_reg(&mut g, 0x600) & (1u32 << 27)) == 0, "MTX_TRANS mode 2 done at 52");
    // SWAP_BUFFERS: busy to V-blank + 392; a full FIFO behind it stalls the writer
    g.sched.now += 100;
    g.g.next_vblank = g.sched.now + 50_000;
    cmd(&mut g, 0x50, &[0]);
    for i in 0..260 {
        cmd(&mut g, 0x15, &[]);
    }
    check(g.g.stall_until == 0 || g.g.stall_until <= g.sched.now, "260 entries fit (FIFO + PIPE)");
    cmd(&mut g, 0x15, &[]);
    check(
        g.g.stall_until == g.g.next_vblank + 2 * 392,
        &format!("the 261st waits for V-blank + 392: {}", g.g.stall_until),
    );
    check(((read_reg(&mut g, 0x600) >> 16) & 0x1FF) == 256, "GXSTAT shows a full FIFO");
    g.sched.now = g.g.next_vblank;
    on_vblank(&mut g);
    check((read_reg(&mut g, 0x600) & (1u32 << 27)) != 0, "busy for 392 cycles after the swap");
    g.sched.now = g.g.next_vblank + 2 * 392;
    let lv = (read_reg(&mut g, 0x600) >> 16) & 0x1FF;
    check(lv == 256, &format!("the first command behind the swap starts at V-blank + 392: {}", lv));
    // 260 entries left: below half (FIFO 127, PIPE 4) after 260 - 131 more
    // starts, 19 cycles apart
    let w = wake_at(&mut g, 128);
    check(w == g.g.next_vblank + 2 * 392 + 2 * 19 * (260 - 131), &format!("wake_at(128): {}", w - g.g.next_vblank));
}

fn scene_budget() {
    println!("render line budget (RDLINES_COUNT, DISP3DCNT.12)");
    for (n, want, under) in [(1isize, 46u32, false), (16, 42u32, false), (64, 0u32, true)] {
        let mut g = fresh();
        setup(&mut g, 0);
        cmd(&mut g, 0x29, &[poly_attr(31, 0, true, true, 0)]);
        for i in 0..n {
            cmd(&mut g, 0x40, &[1]);
            vtx(&mut g, -1.0, -1.0, 0.0);
            vtx(&mut g, 1.0, -1.0, 0.0);
            vtx(&mut g, 1.0, 1.0, 0.0);
            vtx(&mut g, -1.0, 1.0, 0.0);
        }
        finish(&mut g, &format!("budget{}", n));
        check(
            g.g.ren.rdlines == want && g.g.ren.underflow == under,
            &format!("{} full-screen quads: RDLINES {}, underflow {}", n, g.g.ren.rdlines, g.g.ren.underflow),
        );
        // latched at the next V-blank, the underflow flag until acknowledged
        on_vblank(&mut g);
        check(read_reg(&mut g, 0x320) == want, "RDLINES_COUNT reads the frame's value");
        check(((read_reg(&mut g, 0x060) & 0x1000) != 0) == under, "DISP3DCNT.12 set on underflow");
        reg(&mut g, 0x060, 0x1000, 0xFFFF);
        check((read_reg(&mut g, 0x060) & 0x1000) == 0, "DISP3DCNT.12 acknowledged by writing 1");
    }
}

// --- the 3d_* test ROMs through the whole machine ---------------------------
//
// Each ROM's 3D colour buffer after 30 frames, as a CRC32 of its pixels.
// Where docs/dev/oracles.md (NDS core) lists a ROM as matching a reference core
// at 18-bit colour, the hash is that output too, so a change here is a
// regression against the reference, not just against ourselves.
// NDS3D_UPDATE=1 prints the current table instead of checking it.

const ROM_HASHES: [(&str, u32); 76] = [
    ("3d_aa", 0x61F4ACC0u32),
    ("3d_alpha", 0xF2349E45u32),
    ("3d_alpha_noblend", 0xDD017278u32),
    ("3d_blendmodes", 0xE339E209u32),
    ("3d_clip", 0x5A21F942u32),
    ("3d_depth", 0x2DFBB5E5u32),
    ("3d_depth_w", 0x674FA30Du32),
    ("3d_edge", 0xEAD6701Du32),
    ("3d_fog", 0x01CED223u32),
    ("3d_fog_alpha", 0xB462745Bu32),
    ("3d_geom", 0x5DDB7367u32),
    ("3d_highlight", 0x98B0EEB4u32),
    ("3d_light", 0x21EB405Au32),
    ("3d_lines", 0x0EBC535Au32),
    ("3d_probe_aa", 0xECD367B5u32),
    ("3d_probe_aa2", 0x7FE8EE94u32),
    ("3d_probe_aa3", 0x7CA905F7u32),
    ("3d_probe_aa3_edge", 0x0A099C75u32),
    ("3d_probe_aa3_em", 0xC0E36B35u32),
    ("3d_probe_aa4", 0xCE98E0F8u32),
    ("3d_probe_aa_edge", 0xE3239CE2u32),
    ("3d_probe_aa_rear", 0x3BAC0FDBu32),
    ("3d_probe_aa_rear_bld", 0x3BAC0FDBu32), // the same 3D buffer; the screen differs
    ("3d_probe_aa_rear_opq", 0x94CA5E73u32),
    ("3d_probe_aa_rear_edge", 0x3D233065u32),
    ("3d_probe_clip", 0xA5425543u32),
    ("3d_probe_clip_persp", 0xED82B05Fu32),
    ("3d_probe_clipq", 0x318D51CEu32),
    ("3d_probe_degen", 0xEDFD3D1Cu32),
    ("3d_probe_degen_aa", 0xF0E22BB9u32),
    ("3d_probe_degen_edge", 0x466996FFu32),
    ("3d_probe_dot", 0x8C4DCC1Cu32),
    ("3d_probe_edge2", 0xA1611174u32),
    ("3d_probe_hwline", 0x9D8E2EF2u32),
    ("3d_probe_lerp", 0xB433E213u32),
    ("3d_probe_light", 0x758ED3D5u32),
    ("3d_probe_light_spec", 0x9CE83578u32),
    ("3d_probe_light_sum", 0x087F8B9Du32),
    ("3d_probe_light_tab", 0x73BB57EBu32),
    ("3d_probe_line", 0xCBAC0DCEu32),
    ("3d_probe_persp", 0x20F374FCu32),
    ("3d_probe_persp_tex", 0xD826BD30u32),
    ("3d_probe_persp_w16", 0x99540F9Bu32),
    ("3d_probe_persp_w256", 0x99540F9Bu32),
    ("3d_probe_swap_aa", 0xF89B84FDu32),
    ("3d_probe_tri", 0xD166D2B0u32),
    ("3d_probe_tri_edge", 0x3EF4A7F0u32),
    ("3d_probe_tri_flat", 0xFC1EEC8Au32),
    ("3d_probe_tri_flat_edge", 0xFEE01043u32),
    ("3d_probe_tri_rgb", 0x9BA28853u32),
    ("3d_probe_tri_s2", 0x3E8D02B5u32),
    ("3d_probe_tri_s2_edge", 0xC04E4977u32),
    ("3d_probe_tri_xlu", 0x7CF56E69u32),
    ("3d_probe_wire", 0xF9C3C7B7u32),
    ("3d_probe_xlu_seam", 0x934688EAu32),
    ("3d_probe_xlu_seam_nb", 0xBCFEA4DFu32),
    ("3d_probe_zinterp", 0xE7C9B56Au32),
    ("3d_probe_zinterp_s", 0xAB25A20Du32),
    ("3d_probe_zinterp_x", 0x3DD22C86u32),
    ("3d_probe_zinterp_y2", 0xF1DF10B7u32),
    ("3d_probe_zmap", 0x24AAE7B4u32),
    ("3d_probe_zmap_eq", 0xE26F14D6u32),
    ("3d_probe_zmap_far", 0x60342BC9u32),
    ("3d_probe_zmap_near", 0xD0E24970u32),
    ("3d_probe_ztie", 0xBA1273B1u32),
    ("3d_rearbitmap", 0xE3EA2B86u32),
    ("3d_shadow", 0x355DB884u32),
    ("3d_small", 0xB917CCF7u32),
    ("3d_sort", 0x0BC6BFF2u32),
    ("3d_sort_manual", 0x6ADC1A16u32),
    ("3d_status", 0xC265245Bu32),
    ("3d_tex4x4", 0x2B703353u32),
    ("3d_texcoord", 0x2B123AE8u32),
    ("3d_texfmt", 0x2550B011u32),
    ("3d_texwrap", 0x1CBBF735u32),
    ("3d_vcolor", 0x230F1C99u32),
];

/// `getEnv("DINGBAT_NDS_ROMS", getHomeDir() / ".cache/dingbat-nds/roms")`.
fn roms_dir() -> String {
    std::env::var("DINGBAT_NDS_ROMS")
        .unwrap_or_else(|_| format!("{}/.cache/dingbat-nds/roms", std::env::var("HOME").unwrap_or_default()))
}

fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

/// A machine runs timed (Nim: the machine's Gpu3d has its scheduler).
fn load_machine(path: &str) -> Box<Nds> {
    SCHED_NIL.with(|c| c.set(false));
    let mut n = nds::load_nds(path, "", NdsBoot::Direct);
    n.gpu3d.set_raster_threads(raster_threads());
    n
}

fn rom_scenes() {
    println!("3d_* ROMs (30 frames)");
    // Test ROMs stay out of the repo (tests/nds/README.md).
    let dir = format!("{}/3d", roms_dir());
    let update = std::env::var("NDS3D_UPDATE").unwrap_or_default() == "1";
    for &(name, want) in &ROM_HASHES {
        let path = format!("{}/{}.nds", dir, name);
        if !file_exists(&path) {
            missing(&path);
            continue;
        }
        let mut n = load_machine(&path);
        for f in 0..30 {
            n.run_frame();
        }
        let mut bytes = vec![0u8; 256 * 192 * 4];
        for i in 0..256 * 192usize {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&n.gpu3d.ren.color[i].to_le_bytes());
        }
        let h = crc32(&bytes);
        if update {
            println!("  (\"{}\", 0x{}'u32),", name, hex8(h));
        } else {
            check(h == want, &format!("{}: 3D buffer CRC {}, expected {}", name, hex8(h), hex8(want)));
        }
    }
}

/// The host-GPU export (docs/nds/gpu3d.md): turned on again over a
/// still scene, it makes its planes afresh: a line whose planes were
/// kept in the old ones is drawn into the new ones, not taken as kept.
fn rom_gpu_planes() {
    println!("host-GPU planes, export turned off and on again");
    let path = format!("{}/3d/3d_vcolor.nds", roms_dir());
    if !file_exists(&path) {
        missing(&path);
        return;
    }
    let mut n = load_machine(&path);
    n.set_gpu_export(true);
    for f in 0..30 {
        n.run_frame();
    }
    // (set on again is a no-op now: off and on is what makes new planes)
    n.set_gpu_export(false);
    n.set_gpu_export(true);
    for f in 0..2 {
        n.run_frame();
    }
    let mut painted: isize = 0;
    let mut blank: isize = 0;
    for y in 0..192usize {
        if (n.gpu.gpu_lines[y * 8] & 1) == 0 {
            continue;
        }
        painted += 1;
        let mut any = false;
        for &w in &n.gpu.gpu_plane[y * 1024..y * 1024 + 1024] {
            if w != 0 {
                any = true;
            }
        }
        if !any {
            blank += 1;
        }
    }
    check(
        painted > 0 && blank == 0,
        &format!("gpu planes: {} of {} painted lines blank after the export is turned on again", blank, painted),
    );
}

/// 3d_render_timing (tests/nds/src/3d_render_timing): the renderer reads
/// its registers line by line from line 214, 48 lines ahead of the
/// display (GBATEK "RDLINES_COUNT"); a SWAP_BUFFERS written inside
/// V-blank waits for the next line 192. Top screen = 3D only.
fn rom_render_timing() {
    println!("3d_render_timing ROM (render registers per line, swap in V-blank)");
    let path = format!("{}/3d/3d_render_timing.nds", roms_dir());
    if !file_exists(&path) {
        missing(&path);
        return;
    }
    const RED: u16 = 0x001Fu16;
    const GREEN: u16 = 0x03E0u16;
    const BLUE: u16 = 0x7C00u16;
    const YELLOW: u16 = 0x03FFu16;
    let mut n = load_machine(&path);
    let mut f: isize = 0;
    fn upto(n: &mut Nds, f: &mut isize, frame: isize) {
        while *f < frame {
            n.run_frame();
            *f += 1;
        }
    }
    fn row(n: &Nds, y: isize) -> u16 {
        n.gpu.top[(y * 256 + 128) as usize] & 0x7FFF
    }
    fn bands(n: &Nds, spans: &[(isize, isize, u16)]) -> bool {
        for &(a, b, c) in spans {
            for y in a..=b {
                if row(n, y) != c {
                    return false;
                }
            }
        }
        true
    }
    upto(&mut n, &mut f, 18);
    check(
        bands(&n, &[(0, 47, RED), (48, 107, GREEN), (110, 191, BLUE)]),
        "CLR: CLEAR_COLOR at 200 on lines 0-47, at 230 down to ~108, at 60 below",
    );
    upto(&mut n, &mut f, 38);
    check(
        bands(&n, &[(0, 47, RED), (48, 107, GREEN), (110, 191, BLUE)]),
        "TOON: the toon table read per line the same way",
    );
    upto(&mut n, &mut f, 58);
    check(bands(&n, &[(0, 47, YELLOW), (48, 191, BLUE)]), "FOG: DISP3DCNT fog bit read per line");
    upto(&mut n, &mut f, 78);
    let a = row(&n, 100) == (n.gpu.bottom[100 * 256 + 250] & 0x7FFF);
    upto(&mut n, &mut f, 79);
    check(
        a && row(&n, 100) == (n.gpu.bottom[100 * 256 + 250] & 0x7FFF),
        "SWPD: a swap written at line 100 shows from the next frame",
    );
    upto(&mut n, &mut f, 98);
    check(bands(&n, &[(0, 147, RED), (150, 191, BLUE)]), "L 150: a write at line 100 reaches lines from ~148 on");
    upto(&mut n, &mut f, 218);
    check(
        bands(&n, &[(0, 47, BLUE), (48, 147, RED), (150, 191, BLUE)]),
        "L 214: lines 0-47 were drawn at line 214, before the write",
    );
    upto(&mut n, &mut f, 358);
    let b = row(&n, 100) != (n.gpu.bottom[100 * 256 + 250] & 0x7FFF);
    upto(&mut n, &mut f, 359);
    check(
        b && row(&n, 100) != (n.gpu.bottom[100 * 256 + 250] & 0x7FFF),
        "SWPV: a swap written at line 200 waits for the next line 192",
    );
}

/// disp_bright (tests/nds/src/disp_bright): engine A's colour effects and
/// master brightness on 6-bit channels, 2D colours entering as 2c and 3D
/// ones as 2c+1, each result's top five bits displayed. The formulas are
/// the ones fitted to the reference runs' 6-bit output (docs/dev/oracles.md,
/// disp_bright: every sample of all 55 settings); each frame is checked
/// against them with the registers the frame was drawn with.
fn rom_disp_bright() {
    println!("disp_bright ROM (6-bit colour effects and master brightness)");
    let path = format!("{}/3d/disp_bright.nds", roms_dir());
    if !file_exists(&path) {
        missing(&path);
        return;
    }
    fn col2d(c: isize) -> [isize; 3] {
        [c, 31 - c, (c * 7) & 31]
    }
    fn w2(v: isize) -> isize {
        2 * v
    }
    fn w3(v: isize) -> isize {
        if v > 0 { 2 * v + 1 } else { 0 }
    }
    const C3: [[isize; 3]; 12] = [
        [31, 31, 31],
        [17, 9, 3],
        [1, 2, 3],
        [16, 16, 16],
        [31, 0, 15],
        [5, 25, 30],
        [31, 31, 31],
        [0, 0, 0],
        [17, 9, 3],
        [10, 20, 30],
        [29, 3, 11],
        [2, 31, 8],
    ];
    const C2: [[isize; 3]; 12] = [
        [0, 0, 0],
        [0, 0, 0],
        [31, 31, 31],
        [1, 1, 1],
        [15, 31, 0],
        [9, 3, 27],
        [31, 31, 31],
        [31, 31, 31],
        [30, 1, 16],
        [20, 10, 0],
        [3, 3, 3],
        [16, 16, 16],
    ];
    fn master(v: isize, mb: u16) -> isize {
        let mode = (mb >> 14) as isize;
        let f = core::cmp::min(16, (mb & 0x1F) as isize);
        if mode == 1 {
            (v * 16 + (63 - v) * f) >> 4
        } else if mode == 2 {
            (v * (16 - f)) >> 4
        } else {
            v
        }
    }
    fn px(n: &Nds, x: isize, y: isize) -> [isize; 3] {
        let c = n.gpu.top[(y * 256 + x) as usize] as isize;
        [c & 31, (c >> 5) & 31, (c >> 10) & 31]
    }
    const DIGITS: [&str; 16] = [
        "####.##.##.####",
        ".#.##..#..#.###",
        "###..#####..###",
        "###..####..####",
        "#.##.####..#..#",
        "####..###..####",
        "####..####.####",
        "###..#..#..#..#",
        "####.#####.####",
        "####.####..####",
        "####.#####.##.#",
        "##.#.###.#.###.",
        "####..#..#..###",
        "##.#.##.##.###.",
        "####..####..###",
        "####..####..#..",
    ];
    /// t3d_print's 3x5 glyphs (drawn 2x wide in rows 1-5 of a cell) read
    /// back from the bottom screen; -1 if a cell holds no hex digit
    fn hex_at(n: &Nds, col: isize, row: isize, digits: isize) -> isize {
        let mut result: isize = 0;
        for d in 0..digits {
            let mut bits = String::new();
            for gy in 1..=5isize {
                for gx in 0..=2isize {
                    let x = (col + d) * 8 + gx * 2 + 1;
                    bits.push(if (n.gpu.bottom[((row * 8 + gy) * 256 + x) as usize] & 0x7FFF) != 0 {
                        '#'
                    } else {
                        '.'
                    });
                }
            }
            let k = match DIGITS.iter().position(|&s| s == bits) {
                Some(k) => k as isize,
                None => -1,
            };
            if k < 0 {
                return -1;
            }
            result = result * 16 + k;
        }
        result
    }
    let mut n = load_machine(&path);
    let mut checked: isize = 0;
    let mut bad: isize = 0;
    let mut first_bad = String::new();
    let mut prev_page1 = false;
    /// Nim `$` of array[3, int].
    fn arr3(a: [isize; 3]) -> String {
        format!("[{}, {}, {}]", a[0], a[1], a[2])
    }
    for f in 0..230isize {
        n.run_frame();
        // the setting this frame shows, as the ROM printed it on the bottom
        // screen in the same V-blank as it wrote the registers: "MB ss vvvv"
        let v = hex_at(&n, 6, 3, 4);
        if v < 0 {
            continue;
        }
        let page1 = hex_at(&n, 3, 2, 1) == 1;
        let mb = if page1 { v as u16 } else { 0u16 };
        let bld = if page1 {
            0x0010_0241u32
        } else {
            0x2503u32 | (((v >> 12) as u32) << 6) | ((((v & 0x1F) as u32) | ((((v >> 6) & 0x1F) as u32) << 8)) << 16)
        };
        let bldy = v & 0x1F;
        if f < 12 {
            continue;
        }
        // a page's first frame shows the 3D drawn for the page before
        let switched = page1 != prev_page1;
        prev_page1 = page1;
        if switched {
            continue;
        }
        let mut cmp = |n: &Nds, x: isize, y: isize, want: [isize; 3], what: &str| {
            checked += 1;
            let got = px(n, x, y);
            if got != want {
                bad += 1;
                if first_bad.len() == 0 {
                    first_bad = format!("{} frame {} x {} y {}: got {} want {}", what, f, x, y, arr3(got), arr3(want));
                }
            }
        };
        for c in 0..32isize {
            let x = c * 8 + 4;
            if page1 {
                let mut a = [0isize; 3];
                let mut b = [0isize; 3];
                for i in 0..=2usize {
                    a[i] = master(w2(col2d(c)[i]), mb) >> 1;
                    b[i] = master(w3(col2d(c)[i]), mb) >> 1;
                }
                cmp(&n, x, 24, a, "2D + master brightness");
                cmp(&n, x, 72, b, "3D + master brightness");
                let al = 1 + (c % 30);
                for k in 0..12usize {
                    let mut d = [0isize; 3];
                    for i in 0..=2usize {
                        d[i] = master((w3(C3[k][i]) * (al + 1) + w2(C2[k][i]) * (31 - al) + 16) >> 5, mb) >> 1;
                    }
                    cmp(&n, x, 100 + 8 * k as isize, d, "3D alpha over BG1");
                }
            } else {
                let mode = ((bld >> 6) as isize) & 3;
                let alpha = (bld >> 16) as isize;
                let ea = core::cmp::min(16, alpha & 0x1F);
                let eb = core::cmp::min(16, (alpha >> 8) & 0x1F);
                let fx = |top: isize, below: isize| -> isize {
                    match mode {
                        1 => core::cmp::min(63, (top * ea + below * eb + 8) >> 4),
                        2 => (top * 16 + (63 - top) * core::cmp::min(16, bldy) + 8) >> 4,
                        3 => (top * (16 - core::cmp::min(16, bldy)) + 8) >> 4,
                        _ => top,
                    }
                };
                let mut r1 = [0isize; 3];
                let mut r2 = [0isize; 3];
                let mut r3 = [0isize; 3];
                for i in 0..=2usize {
                    r1[i] = fx(w2(col2d(c)[i]), w2(col2d(31 - c)[i])) >> 1;
                    r2[i] = fx(w2(col2d(c)[i]), w3(col2d(c ^ 31)[i])) >> 1;
                    r3[i] = col2d(c)[i]; // opaque 3D over a 2nd target: kept
                }
                cmp(&n, x, 24, r1, "BG1 over BG2");
                cmp(&n, x, 72, r2, "BG1 over 3D");
                cmp(&n, x, 120, r3, "3D over BG2");
                cmp(&n, x, 168, r1, "BG1 over BG2 (lower)");
            }
        }
    }
    check(
        checked > 60000 && bad == 0,
        &format!(
            "disp_bright: {} of {} samples differ{}",
            bad,
            checked,
            if first_bad.len() > 0 { format!(" (first: {})", first_bad) } else { String::new() }
        ),
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() >= 1 {
        outdir.with(|d| *d.borrow_mut() = args[0].clone());
    }
    let dir = outdir.with(|d| d.borrow().clone());
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {}", dir, e));
    scene_triangle();
    scene_quad_packed();
    scene_depth();
    scene_texture();
    scene_cube();
    scene_lit_cube();
    scene_strips_and_clip();
    scene_effects();
    scene_shadow();
    scene_wbuffer();
    scene_registers();
    scene_timing();
    scene_budget();
    scene_line_gaps();
    scene_overlap_edges();
    scene_eye_vertex();
    rom_scenes();
    rom_gpu_planes();
    rom_render_timing();
    rom_disp_bright();
    let f = failures.with(|f| f.get());
    if f > 0 {
        println!("{} check(s) failed", f);
        std::process::exit(1);
    }
    println!("all 3D checks passed; PNGs in {}", dir);
}
