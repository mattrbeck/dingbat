//! What the Nim takes from stb_image: `stbi.loadFromMemory` (the logo PNG,
//! 8-bit RGBA or RGB) and `stbiw.writePNG` (screenshots, --capture, the GUI
//! driver's shots; 8-bit RGB). Pure Rust on the core's inflate and CRC-32
//! (rust/DESKTOP_SPLIT.md, "stb_image").
#![forbid(unsafe_code)]

use dingbat_core::common::inflate_bound::zlib_inflate_capped;
use dingbat_core::common::linkproto::crc32;

/// stb_image's `desired_channels` values the app passes.
pub const RGB: isize = 3;
pub const RGBA: isize = 4;

const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let pa = (p - a as i16).abs();
    let pb = (p - b as i16).abs();
    let pc = (p - c as i16).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// `stbi.loadFromMemory(buffer, x, y, channels_in_file, desired_channels)`:
/// the pixels, rows top first, `desired_channels` bytes each (0: as in the
/// file). Err where stb_image raises (STBIException).
// PORT: 8-bit, non-interlaced RGB and RGBA only (what the app loads); any
// other PNG is an Err.
pub fn load_from_memory(buffer: &[u8], x: &mut isize, y: &mut isize, channels_in_file: &mut isize, desired_channels: isize) -> Result<Vec<u8>, String> {
    if buffer.len() < 8 || buffer[..8] != SIG {
        return Err("not a PNG".to_string());
    }
    let mut pos = 8usize;
    let (mut w, mut h, mut n) = (0usize, 0usize, 0usize);
    let mut idat: Vec<u8> = Vec::new();
    let mut have_ihdr = false;
    while pos + 8 <= buffer.len() {
        let len = be32(&buffer[pos..]) as usize;
        let kind = &buffer[pos + 4..pos + 8];
        let data_end = pos + 8 + len;
        if data_end + 4 > buffer.len() {
            return Err("corrupt PNG: chunk past the end".to_string());
        }
        let data = &buffer[pos + 8..data_end];
        match kind {
            b"IHDR" => {
                if len != 13 {
                    return Err("corrupt PNG: bad IHDR".to_string());
                }
                w = be32(data) as usize;
                h = be32(&data[4..]) as usize;
                let depth = data[8];
                let color = data[9];
                let interlace = data[12];
                if depth != 8 || interlace != 0 {
                    return Err("PNG not supported: 8-bit non-interlaced only".to_string());
                }
                n = match color {
                    2 => 3,
                    6 => 4,
                    _ => return Err("PNG not supported: RGB or RGBA only".to_string()),
                };
                if w == 0 || h == 0 || w > 1 << 24 || h > 1 << 24 {
                    return Err("corrupt PNG: bad size".to_string());
                }
                have_ihdr = true;
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }
    if !have_ihdr {
        return Err("corrupt PNG: no IHDR".to_string());
    }
    let stride = w * n;
    let raw_len = h * (stride + 1);
    let raw = zlib_inflate_capped(&idat, raw_len as isize, raw_len as isize).map_err(|_| "corrupt PNG: bad image data".to_string())?;
    if raw.len() < raw_len {
        return Err("corrupt PNG: not enough pixels".to_string());
    }
    let mut px = vec![0u8; h * stride];
    for row in 0..h {
        let f = raw[row * (stride + 1)];
        let src = &raw[row * (stride + 1) + 1..(row + 1) * (stride + 1)];
        for i in 0..stride {
            let a = if i >= n { px[row * stride + i - n] } else { 0 };
            let b = if row > 0 { px[(row - 1) * stride + i] } else { 0 };
            let c = if row > 0 && i >= n { px[(row - 1) * stride + i - n] } else { 0 };
            let v = match f {
                0 => src[i],
                1 => src[i].wrapping_add(a),
                2 => src[i].wrapping_add(b),
                3 => src[i].wrapping_add(((a as u16 + b as u16) / 2) as u8),
                4 => src[i].wrapping_add(paeth(a, b, c)),
                _ => return Err("corrupt PNG: bad filter".to_string()),
            };
            px[row * stride + i] = v;
        }
    }
    *x = w as isize;
    *y = h as isize;
    *channels_in_file = n as isize;
    let want = if desired_channels == 0 { n } else { desired_channels as usize };
    if want == n {
        return Ok(px);
    }
    if want != 3 && want != 4 {
        return Err("PNG not supported: desired channels".to_string());
    }
    let mut out = vec![0u8; w * h * want];
    for i in 0..w * h {
        for k in 0..3 {
            out[i * want + k] = px[i * n + k];
        }
        if want == 4 {
            out[i * want + 3] = 255;
        }
    }
    Ok(out)
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &v in chunk {
            a += v as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// A zlib stream of stored (uncompressed) deflate blocks.
// PORT: stb_image_write compresses; this crate has no deflate encoder
// (miniz_oxide is not a dependency of dingbat-desktop), so the files are
// larger. Pixels are the same; every reader decodes them alike.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 65535 * 5 + 16);
    out.extend_from_slice(&[0x78, 0x01]);
    let mut chunks = data.chunks(65535).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(c) = chunks.next() {
        let last = chunks.peek().is_none();
        let len = c.len() as u16;
        out.push(last as u8);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut c = Vec::with_capacity(4 + data.len());
    c.extend_from_slice(kind);
    c.extend_from_slice(data);
    out.extend_from_slice(&c);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
}

/// `stbiw.writePNG(filename, w, h, comp, data)`: `comp` bytes a pixel (3 or
/// 4), rows top first, packed. False if it could not be written.
pub fn write_png(filename: &str, w: isize, h: isize, comp: isize, data: &[u8]) -> bool {
    if w <= 0 || h <= 0 || (comp != 3 && comp != 4) {
        return false;
    }
    let (w, h, n) = (w as usize, h as usize, comp as usize);
    let stride = w * n;
    if data.len() < h * stride {
        return false;
    }
    let mut raw = Vec::with_capacity(h * (stride + 1));
    for row in 0..h {
        raw.push(0u8);
        raw.extend_from_slice(&data[row * stride..(row + 1) * stride]);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&SIG);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, if n == 4 { 6 } else { 2 }, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(filename, out).is_ok()
}
