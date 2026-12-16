//! Pictures: BGR555 widened to RGB, PPM and PNG out, PNG in.

mod png_read;
pub use png_read::{PngImage, read_png};

use dingbat_core::common::linkproto::crc32;
use dingbat_core::common::zippy;

/// A BGR555 colour as 8-bit RGB, each channel `(c << 3) | (c >> 2)`.
pub fn bgr555_rgb(c: u16) -> [u8; 3] {
    let w = |v: u16| ((v << 3) | (v >> 2)) as u8;
    [w(c & 0x1F), w((c >> 5) & 0x1F), w((c >> 10) & 0x1F)]
}

/// A binary PPM of `px` (BGR555), each pixel through `rgb`.
pub fn ppm(w: usize, h: usize, px: &[u16], rgb: impl Fn(u16) -> [u8; 3]) -> Vec<u8> {
    let mut out = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    out.reserve(px.len() * 3);
    for &c in px {
        out.extend_from_slice(&rgb(c));
    }
    out
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

/// An 8-bit RGB PNG of `px` (0x??BBGGRR per pixel, row by row).
pub fn png_rgb(w: usize, h: usize, px: &[u32]) -> Vec<u8> {
    let mut raw: Vec<u8> = Vec::with_capacity(h * (w * 3 + 1));
    for row in px[..w * h].chunks(w.max(1)) {
        raw.push(0);
        for &p in row {
            raw.extend_from_slice(&p.to_le_bytes()[..3]);
        }
    }
    let mut png = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zippy::compress(&raw, zippy::DEFAULT_COMPRESSION, zippy::dfZlib).expect("zippy"));
    chunk(&mut png, b"IEND", &[]);
    png
}

pub fn write_png(path: &str, w: usize, h: usize, px: &[u32]) -> std::io::Result<()> {
    std::fs::write(path, png_rgb(w, h, px))
}

#[cfg(test)]
mod tests {
    #[test]
    fn png_round_trip() {
        let px: Vec<u32> = (0..12u32).map(|i| i * 0x010203).collect();
        let p = std::env::temp_dir().join(format!("dingbat-util-{}.png", std::process::id()));
        let path = p.to_str().unwrap();
        super::write_png(path, 4, 3, &px).unwrap();
        let img = super::read_png(path).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!((img.width, img.height, img.channels), (4, 3, 3));
        let back: Vec<u32> =
            img.pixels.chunks(3).map(|c| c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16).collect();
        assert_eq!(back, px);
    }
}
