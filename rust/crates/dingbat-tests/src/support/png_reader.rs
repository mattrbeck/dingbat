//! Port of `tests/png_reader.nim`.
//! Minimal PNG reader for test comparison: greyscale (1/2/4/8-bit),
//! greyscale+alpha, RGB and RGBA (8-bit), indexed (PLTE); non-interlaced
//! only. Alpha is dropped (every reference image is opaque).
// PORT: zippy's zlib uncompress -> miniz_oxide; a file that cannot be opened
// or an IDAT stream that does not inflate is an Err (Nim: nil stream /
// ZippyError).

#[derive(Clone, Default, Debug)]
pub struct PngImage {
    pub width: isize,
    pub height: isize,
    /// 1 = greyscale, 3 = RGB
    pub channels: isize,
    /// greyscale: 1 byte/pixel; RGB: 3 bytes/pixel
    pub pixels: Vec<u8>,
}

/// Nim's FileStream over the whole file: reads past the end come back short.
struct Stream {
    data: Vec<u8>,
    pos: usize,
}

impl Stream {
    fn read_data(&mut self, dst: &mut [u8]) -> usize {
        let n = dst.len().min(self.data.len().saturating_sub(self.pos));
        dst[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        n
    }
    fn read_uint8(&mut self) -> u8 {
        let mut b = [0u8; 1];
        let _ = self.read_data(&mut b);
        b[0]
    }
    fn at_end(&self) -> bool {
        self.pos >= self.data.len()
    }
}

fn read_u32_be(s: &mut Stream) -> u32 {
    let mut buf = [0u8; 4];
    let _ = s.read_data(&mut buf);
    ((buf[0] as u32) << 24) | ((buf[1] as u32) << 16) | ((buf[2] as u32) << 8) | buf[3] as u32
}

fn paeth_predictor(a: isize, b: isize, c: isize) -> isize {
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

pub fn read_png(path: &str) -> Result<PngImage, String> {
    let data = std::fs::read(path).map_err(|_| format!("cannot open: {path}"))?;
    let mut s = Stream { data, pos: 0 };
    let mut result = PngImage::default();

    // Skip PNG signature
    s.pos = 8;

    let mut width: isize = 0;
    let mut height: isize = 0;
    let mut bit_depth: u8 = 0;
    let mut color_type: u8 = 0;
    let mut idat_data: Vec<u8> = Vec::new();
    let mut palette: Vec<[u8; 3]> = Vec::new();

    while !s.at_end() {
        let length = read_u32_be(&mut s);
        let mut chunk_type = [0u8; 4];
        let _ = s.read_data(&mut chunk_type);
        let ct = &chunk_type;

        if ct == b"IHDR" {
            width = read_u32_be(&mut s) as isize;
            height = read_u32_be(&mut s) as isize;
            bit_depth = s.read_uint8();
            color_type = s.read_uint8();
            let _ = s.read_uint8(); // compression
            let _ = s.read_uint8(); // filter
            let _ = s.read_uint8(); // interlace
            let remaining = length as isize - 13;
            if remaining > 0 {
                s.pos += remaining as usize;
            }
        } else if ct == b"PLTE" {
            let count = length as isize / 3;
            palette = vec![[0u8; 3]; count as usize];
            for i in 0..count as usize {
                palette[i][0] = s.read_uint8();
                palette[i][1] = s.read_uint8();
                palette[i][2] = s.read_uint8();
            }
        } else if ct == b"IDAT" {
            let old_len = idat_data.len();
            idat_data.resize(old_len + length as usize, 0);
            let _ = s.read_data(&mut idat_data[old_len..]);
        } else if ct == b"IEND" {
            s.pos += length as usize;
            let _ = read_u32_be(&mut s); // CRC
            break;
        } else {
            s.pos += length as usize;
        }

        let _ = read_u32_be(&mut s); // CRC
    }

    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat_data)
        .map_err(|e| format!("zlib inflate failed: {:?}", e.status))?;

    let pixels_per_byte = 8 / bit_depth as isize;
    let stride = (width + pixels_per_byte - 1) / pixels_per_byte;
    let row_bytes = stride + 1; // +1 for filter byte

    result.width = width;
    result.height = height;

    let mut prev_row = vec![0u8; stride as usize];
    let mut curr_row = vec![0u8; stride as usize];

    if [0u8, 2, 4, 6].contains(&color_type) && bit_depth == 8 {
        // 8-bit formats: greyscale (0), truecolor (2), greyscale+alpha (4), RGBA
        // (6). One unfilter loop; only `bpp` (the sub/paeth look-back) changes.
        let bpp: usize = match color_type {
            0 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        };
        let keep: usize = if [0u8, 4].contains(&color_type) { 1 } else { 3 }; // drop the alpha channel
        result.channels = keep as isize;
        result.pixels = vec![0u8; width as usize * height as usize * keep];
        let row_stride = width as usize * bpp;
        let full_row_bytes = row_stride + 1;
        let mut prev = vec![0u8; row_stride];
        let mut curr = vec![0u8; row_stride];

        for y in 0..height as usize {
            let offset = y * full_row_bytes;
            let filter_type = raw[offset];
            for i in 0..row_stride {
                curr[i] = raw[offset + 1 + i];
            }

            match filter_type {
                0 => {}
                1 => {
                    for i in bpp..row_stride {
                        curr[i] = ((curr[i] as isize + curr[i - bpp] as isize) & 0xFF) as u8;
                    }
                }
                2 => {
                    for i in 0..row_stride {
                        curr[i] = ((curr[i] as isize + prev[i] as isize) & 0xFF) as u8;
                    }
                }
                3 => {
                    for i in 0..row_stride {
                        let a = if i >= bpp { curr[i - bpp] as isize } else { 0 };
                        curr[i] = ((curr[i] as isize + (a + prev[i] as isize) / 2) & 0xFF) as u8;
                    }
                }
                4 => {
                    for i in 0..row_stride {
                        let a = if i >= bpp { curr[i - bpp] as isize } else { 0 };
                        let c = if i >= bpp { prev[i - bpp] as isize } else { 0 };
                        curr[i] = ((curr[i] as isize + paeth_predictor(a, prev[i] as isize, c)) & 0xFF) as u8;
                    }
                }
                _ => {}
            }

            for x in 0..width as usize {
                for c in 0..keep {
                    result.pixels[(y * width as usize + x) * keep + c] = curr[x * bpp + c];
                }
            }
            for i in 0..row_stride {
                prev[i] = curr[i];
            }
        }
    } else if color_type == 3 {
        // Indexed color — expand palette to RGB
        result.channels = 3;
        result.pixels = vec![0u8; width as usize * height as usize * 3];

        for y in 0..height {
            let offset = (y * row_bytes) as usize;
            let filter_type = raw[offset];
            for i in 0..stride as usize {
                curr_row[i] = raw[offset + 1 + i];
            }
            match filter_type {
                0 => {}
                1 => {
                    for i in 1..stride as usize {
                        curr_row[i] = ((curr_row[i] as isize + curr_row[i - 1] as isize) & 0xFF) as u8;
                    }
                }
                2 => {
                    for i in 0..stride as usize {
                        curr_row[i] = ((curr_row[i] as isize + prev_row[i] as isize) & 0xFF) as u8;
                    }
                }
                3 => {
                    for i in 0..stride as usize {
                        let a = if i > 0 { curr_row[i - 1] as isize } else { 0 };
                        curr_row[i] = ((curr_row[i] as isize + (a + prev_row[i] as isize) / 2) & 0xFF) as u8;
                    }
                }
                4 => {
                    for i in 0..stride as usize {
                        let a = if i > 0 { curr_row[i - 1] as isize } else { 0 };
                        let c = if i > 0 { prev_row[i - 1] as isize } else { 0 };
                        curr_row[i] =
                            ((curr_row[i] as isize + paeth_predictor(a, prev_row[i] as isize, c)) & 0xFF) as u8;
                    }
                }
                _ => {}
            }

            let mask = (1isize << bit_depth as isize) - 1;
            for x in 0..width {
                let byte_idx = (x / pixels_per_byte) as usize;
                let bit_offset = (pixels_per_byte - 1 - (x % pixels_per_byte)) * bit_depth as isize;
                let idx = (curr_row[byte_idx] >> bit_offset) as isize & mask;
                let rgb = palette[idx as usize];
                let base = ((y * width + x) * 3) as usize;
                result.pixels[base] = rgb[0];
                result.pixels[base + 1] = rgb[1];
                result.pixels[base + 2] = rgb[2];
            }

            for i in 0..stride as usize {
                prev_row[i] = curr_row[i];
            }
        }
    } else {
        // Sub-byte greyscale (1/2/4-bit)
        assert!(
            color_type == 0,
            "unsupported PNG color type {} at bit depth {}",
            color_type,
            bit_depth
        );
        result.channels = 1;
        result.pixels = vec![0u8; width as usize * height as usize];

        for y in 0..height {
            let offset = (y * row_bytes) as usize;
            let filter_type = raw[offset];
            for i in 0..stride as usize {
                curr_row[i] = raw[offset + 1 + i];
            }
            match filter_type {
                0 => {}
                1 => {
                    for i in 1..stride as usize {
                        curr_row[i] = ((curr_row[i] as isize + curr_row[i - 1] as isize) & 0xFF) as u8;
                    }
                }
                2 => {
                    for i in 0..stride as usize {
                        curr_row[i] = ((curr_row[i] as isize + prev_row[i] as isize) & 0xFF) as u8;
                    }
                }
                3 => {
                    for i in 0..stride as usize {
                        let a = if i > 0 { curr_row[i - 1] as isize } else { 0 };
                        curr_row[i] = ((curr_row[i] as isize + (a + prev_row[i] as isize) / 2) & 0xFF) as u8;
                    }
                }
                4 => {
                    for i in 0..stride as usize {
                        let a = if i > 0 { curr_row[i - 1] as isize } else { 0 };
                        let c = if i > 0 { prev_row[i - 1] as isize } else { 0 };
                        curr_row[i] =
                            ((curr_row[i] as isize + paeth_predictor(a, prev_row[i] as isize, c)) & 0xFF) as u8;
                    }
                }
                _ => {}
            }

            let mask = (1isize << bit_depth as isize) - 1;
            let scale = 255 / mask;
            for x in 0..width {
                let byte_idx = (x / pixels_per_byte) as usize;
                let bit_offset = (pixels_per_byte - 1 - (x % pixels_per_byte)) * bit_depth as isize;
                let val = (curr_row[byte_idx] >> bit_offset) as isize & mask;
                result.pixels[(y * width + x) as usize] = (val * scale) as u8;
            }

            for i in 0..stride as usize {
                prev_row[i] = curr_row[i];
            }
        }
    }
    Ok(result)
}
