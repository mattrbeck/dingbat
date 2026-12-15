//! Port of src/dingbat/nds/gpu3d/gpuexport.nim.
//!
//! The 3D scene for a host-GPU renderer (docs/nds/gpu3d.md; web/nds/gpu3d.js
//! reads it); display only, nothing here is machine state. Words (LE u32):
//! 0 magic "G3D1", 1 polygon count, 2 vertex count, 3 DISP3DCNT, 4 swap
//! parameter, 5 bit 0 positions exact, 6 scene generation, 7 texture
//! generation, 8..47 render registers 0x4000320-0x40003BF. Then per polygon in
//! drawing order: attr, TEXIMAGE_PARAM, PLTT_BASE, first | count << 16 |
//! translucent << 24 | left chain forward << 25. Then per vertex: x, y
//! (1/HD_SUB dots), Z-buffer depth, w, r | g << 8 | b << 16 (5-bit), s, t
//! (12.4), 0.

use crate::nds::geometry::HD_SUB;
use crate::nds::*;

pub const GPU_MAGIC: u32 = 0x31443347;
pub const GPU_HEADER: usize = 48;
pub const GPU_POLY_WORDS: usize = 4;
pub const GPU_VERT_WORDS: usize = 8;
pub const TEX_IMAGE_SIZE: usize = 0x80000;
pub const PAL_IMAGE_SIZE: usize = 0x18000;

pub fn export_scene(
    dst: &mut Vec<u32>,
    polys: &[Polygon],
    verts: &[Vertex],
    hpos: &[[i32; 2]],
    disp3dcnt: u32,
    swap_param: u32,
    regs: &[u32; 40],
    gen_: u32,
    tex_ver: u32,
) {
    let exact = hpos.len() == verts.len();
    dst.resize(GPU_HEADER + polys.len() * GPU_POLY_WORDS + verts.len() * GPU_VERT_WORDS, 0);
    dst[0] = GPU_MAGIC;
    dst[1] = polys.len() as u32;
    dst[2] = verts.len() as u32;
    dst[3] = disp3dcnt;
    dst[4] = swap_param;
    dst[5] = if exact { 1u32 } else { 0u32 };
    dst[6] = gen_;
    dst[7] = tex_ver;
    dst[8..48].copy_from_slice(regs);
    // the rasteriser's order (render.rs `prepare`)
    let key = |i: usize| -> i64 {
        ((polys[i].ymax as i64 + 0x400) << 40) | ((polys[i].ymin as i64 + 0x400) << 20) | i as i64
    };
    let mut order: Vec<i64> = Vec::with_capacity(polys.len());
    for (i, p) in polys.iter().enumerate() {
        if !p.translucent {
            order.push(key(i));
        }
    }
    let n_opaque = order.len();
    let manual = (swap_param & 1) != 0;
    for (i, p) in polys.iter().enumerate() {
        if p.translucent {
            order.push(if manual { i as i64 } else { key(i) });
        }
    }
    order[..n_opaque].sort();
    if !manual && order.len() > n_opaque {
        order[n_opaque..].sort();
    }
    let mut o = GPU_HEADER;
    for &k in &order {
        let p = &polys[(k & 0xFFFFF) as usize];
        dst[o] = p.attr;
        dst[o + 1] = p.tex;
        dst[o + 2] = p.pltt;
        let fwd = render::facing(verts, p.first as usize, p.count as usize) >= 0.0;
        dst[o + 3] = (p.first as u32)
            | ((p.count as u32) << 16)
            | (if p.translucent { 1u32 << 24 } else { 0 })
            | (if fwd { 1u32 << 25 } else { 0 });
        o += GPU_POLY_WORDS;
    }
    for i in 0..verts.len() {
        let v = &verts[i];
        if exact {
            dst[o] = hpos[i][0] as u32;
            dst[o + 1] = hpos[i][1] as u32;
        } else {
            dst[o] = (v.sx * HD_SUB as i32 + (HD_SUB / 2) as i32) as u32;
            dst[o + 1] = (v.sy * HD_SUB as i32 + (HD_SUB / 2) as i32) as u32;
        }
        dst[o + 2] = v.z24 as u32;
        dst[o + 3] = v.w as u32;
        dst[o + 4] = (v.r as u32) | ((v.g as u32) << 8) | ((v.b as u32) << 16);
        dst[o + 5] = v.s as u32;
        dst[o + 6] = v.t as u32;
        dst[o + 7] = 0;
        o += GPU_VERT_WORDS;
    }
}

/// The texture (512 KB) and palette (96 KB) slots as the renderer reads them
/// (render.rs `page_ptr`): each 16 KB page from its bank, the OR of several,
/// or zeros.
pub fn slot_images(vram: &Vram, tex: &mut Vec<u8>, pal: &mut Vec<u8>) {
    tex.resize(TEX_IMAGE_SIZE, 0);
    pal.resize(PAL_IMAGE_SIZE, 0);
    fn fill(vram: &Vram, reg: VramRegion, page: usize, dst: &mut [u8]) {
        dst[..0x4000].fill(0);
        let mask = vram.page_banks(reg, page);
        for &b in VramBank::ALL {
            if (mask & (1u16 << b.ord())) != 0 {
                let src = vram.bank_ptr(b);
                let base = (page * 0x4000) & (vram::BANK_SIZE[b as usize] - 1);
                if (mask & (mask - 1)) == 0 {
                    dst[..0x4000].copy_from_slice(&vram.mem[src + base..src + base + 0x4000]);
                } else {
                    for i in 0..0x4000usize {
                        dst[i] |= vram.mem[src + base + i];
                    }
                }
            }
        }
    }
    for p in 0..32 {
        fill(vram, VramRegion::Texture, p, &mut tex[p * 0x4000..]);
    }
    for p in 0..6 {
        fill(vram, VramRegion::TexPal, p, &mut pal[p * 0x4000..]);
    }
}
