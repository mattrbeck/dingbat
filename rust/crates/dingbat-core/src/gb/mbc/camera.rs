use super::*;

// Game Boy Camera / Pocket Camera (cart type 0xFC): MAC-GBD mapper + M64282FP
// sensor. RAM bank bit 4 maps the register file over 0xA000-0xBFFF. Reads, and
// register writes, ignore the 0x0A enable; during a capture the RAM window
// reads 0x00 and ignores writes. Pan Docs, "Game Boy Camera" (Antonio Nino
// Diaz's reverse engineering, https://github.com/AntonioND/gbcam-rev-engineer);
// the capture pipeline follows that page's CC0 sample code.

pub const CAM_SENSOR_W: usize = 128;
pub const CAM_SENSOR_EXTRA: usize = 8; // rows the MAC-GBD discards
pub const CAM_H: usize = 112;
pub const CAM_SENSOR_H: usize = CAM_H + CAM_SENSOR_EXTRA;
pub const CAM_IMAGE_OFFSET: usize = 0x0100; // where in RAM bank 0 the tiles land
pub const CAM_IMAGE_LEN: usize = 14 * 16 * 16;

// ---- Sensor image source ----

pub fn camera_test_pattern(x: isize, y: isize) -> u8 {
    // Stand-in scene: a ramp, hard-edged blocks, a disc.
    let mut v = (x * 3 + y * 2) & 0xFF;
    if (((x >> 4) + (y >> 4)) & 1) == 1 {
        v = (v + 96) & 0xFF;
    }
    let dx = x - 64;
    let dy = y - (CAM_SENSOR_H / 2) as isize;
    if dx * dx + dy * dy < 30 * 30 {
        v = 255 - v;
    }
    v as u8
}

// ---- A live picture for the sensor ----

thread_local! {
    /// The front end's latest camera frame, 128x120 luminance (255 =
    /// bright). Apart from the machine, since the sensor reads it mid-frame.
    pub static CAMERA_FEED: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn camera_feed_pixel(x: isize, y: isize) -> u8 {
    CAMERA_FEED.with_borrow(|f| {
        if f.len() == CAM_SENSOR_W * CAM_SENSOR_H { f[y as usize * CAM_SENSOR_W + x as usize] } else { 0x80 }
    })
}

impl Mbc {
    pub fn has_camera(&self) -> bool {
        matches!(self.kind, MbcKind::PocketCamera(_))
    }

    /// Points the sensor at CAMERA_FEED, mid grey until a frame arrives;
    /// the feed's length.
    pub fn attach_camera_feed(&mut self) -> usize {
        CAMERA_FEED.with_borrow_mut(|f| {
            if f.len() != CAM_SENSOR_W * CAM_SENSOR_H {
                *f = vec![0x80; CAM_SENSOR_W * CAM_SENSOR_H];
            }
        });
        self.set_camera_source(Some(camera_feed_pixel));
        CAM_SENSOR_W * CAM_SENSOR_H
    }

    pub fn camera_pixel(&self, x: isize, y: isize) -> isize {
        let cx = x.clamp(0, CAM_SENSOR_W as isize - 1);
        let cy = y.clamp(0, CAM_SENSOR_H as isize - 1);
        let src = &self.camera_ref().sensor;
        if let Some(src) = src { src(cx, cy) as isize } else { camera_test_pattern(cx, cy) as isize }
    }

    pub fn set_camera_source(&mut self, src: Option<fn(isize, isize) -> u8>) {
        // Replace the synthetic scene. A no-op on other mappers.
        if let MbcKind::PocketCamera(c) = &mut self.kind {
            c.sensor = src;
        }
    }

    // ---- Capture pipeline ----

    pub fn cam_matrix_process(&self, value: isize, x: usize, y: usize) -> isize {
        // 4x4 threshold matrix: three ascending thresholds per cell.
        let regs = &self.camera_ref().regs;
        let base = 6 + ((y & 3) * 4 + (x & 3)) * 3;
        if value < regs[base] as isize {
            0x00
        } else if value < regs[base + 1] as isize {
            0x40
        } else if value < regs[base + 2] as isize {
            0x80
        } else {
            0xC0
        }
    }

    pub fn camera_capture(&mut self) {
        // Run the sensor and the MAC-GBD over one frame, collapsed to one instant.
        if self.ram.len() < CAM_IMAGE_OFFSET + CAM_IMAGE_LEN {
            return;
        }

        // --- sensor configuration ---
        let regs = self.camera_ref().regs;
        let p_bits: isize;
        let m_bits: isize;
        match ((regs[0] as isize) >> 1) & 3 {
            0 => {
                p_bits = 0x00;
                m_bits = 0x01;
            }
            1 => {
                p_bits = 0x01;
                m_bits = 0x00;
            }
            _ => {
                p_bits = 0x01;
                m_bits = 0x02; // values 2 and 3 behave alike
            }
        }

        let n_bit = ((regs[1] as isize) >> 7) & 1;
        let vh_bits = ((regs[1] as isize) >> 5) & 3;
        let exposure = ((regs[2] as isize) << 8) | (regs[3] as isize);
        const EDGE_RATIO_LUT: [f64; 8] = [0.50, 0.75, 1.00, 1.25, 2.00, 3.00, 4.00, 5.00];
        let alpha = EDGE_RATIO_LUT[((regs[4] >> 4) & 7) as usize];
        let e3_bit = ((regs[4] as isize) >> 7) & 1;
        let i_bit = ((regs[4] as isize) >> 3) & 1;

        // Both frames are heap Vecs (240 KiB together), zeroed.
        let mut buf = vec![[0isize; CAM_SENSOR_H]; CAM_SENSOR_W];
        let mut tmp = vec![[0isize; CAM_SENSOR_H]; CAM_SENSOR_W];

        // --- exposure and level shift (gain and level control not emulated) ---
        for i in 0..CAM_SENSOR_W {
            for j in 0..CAM_SENSOR_H {
                let mut v = self.camera_pixel(i as isize, j as isize);
                v = (v * exposure) / 0x0300;
                v = 128 + (v - 128) / 8;
                buf[i][j] = v.clamp(0, 255);
            }
        }

        if i_bit != 0 {
            // M64282FP register 7 bit 3 inverts the image
            for i in 0..CAM_SENSOR_W {
                for j in 0..CAM_SENSOR_H {
                    buf[i][j] = 255 - buf[i][j];
                }
            }
        }

        for i in 0..CAM_SENSOR_W {
            for j in 0..CAM_SENSOR_H {
                buf[i][j] -= 128; // make signed
            }
        }

        // --- edge processing: mode = N, VH, E3 ---
        match (n_bit << 3) | (vh_bits << 1) | e3_bit {
            0x0 => {
                // plain 1-D filter
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        tmp[i][j] = buf[i][j];
                    }
                }
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        let ms = tmp[i][core::cmp::min(j + 1, CAM_SENSOR_H - 1)];
                        let px = tmp[i][j];
                        let mut v = 0;
                        if (p_bits & 1) != 0 {
                            v += px;
                        }
                        if (p_bits & 2) != 0 {
                            v += ms;
                        }
                        if (m_bits & 1) != 0 {
                            v -= px;
                        }
                        if (m_bits & 2) != 0 {
                            v -= ms;
                        }
                        buf[i][j] = v.clamp(-128, 127);
                    }
                }
            }
            0x2 => {
                // 1-D filter with horizontal enhancement: P + (2P - MW - ME) * alpha
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        let mw = buf[i.saturating_sub(1)][j];
                        let me = buf[core::cmp::min(i + 1, CAM_SENSOR_W - 1)][j];
                        let px = buf[i][j];
                        // 0..255 on a signed buffer, as the Pan Docs sample (the
                        // 2-D case uses -128..127). The Camera ROM uses 2-D, so no
                        // title settles it.
                        tmp[i][j] = ((px as f64 + (2 * px - mw - me) as f64 * alpha) as isize).clamp(0, 255);
                    }
                }
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        let ms = tmp[i][core::cmp::min(j + 1, CAM_SENSOR_H - 1)];
                        let px = tmp[i][j];
                        let mut v = 0;
                        if (p_bits & 1) != 0 {
                            v += px;
                        }
                        if (p_bits & 2) != 0 {
                            v += ms;
                        }
                        if (m_bits & 1) != 0 {
                            v -= px;
                        }
                        if (m_bits & 2) != 0 {
                            v -= ms;
                        }
                        buf[i][j] = v.clamp(-128, 127);
                    }
                }
            }
            0xE => {
                // 2-D enhancement: P + (4P - MN - MS - ME - MW) * alpha
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        let ms = buf[i][core::cmp::min(j + 1, CAM_SENSOR_H - 1)];
                        let mn = buf[i][j.saturating_sub(1)];
                        let mw = buf[i.saturating_sub(1)][j];
                        let me = buf[core::cmp::min(i + 1, CAM_SENSOR_W - 1)][j];
                        let px = buf[i][j];
                        tmp[i][j] =
                            ((px as f64 + (4 * px - mw - me - mn - ms) as f64 * alpha) as isize).clamp(-128, 127);
                    }
                }
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        buf[i][j] = tmp[i][j];
                    }
                }
            }
            0x1 => {
                // Pan Docs: "In my GB Camera cartridge this is always the same color."
                for i in 0..CAM_SENSOR_W {
                    for j in 0..CAM_SENSOR_H {
                        buf[i][j] = 0;
                    }
                }
            }
            _ => {} // undocumented combination: pass the image through unfiltered
        }

        for i in 0..CAM_SENSOR_W {
            for j in 0..CAM_SENSOR_H {
                buf[i][j] += 128; // make unsigned
            }
        }

        // --- MAC-GBD: threshold to 2 bits and pack into Game Boy tiles ---
        // The middle rows are kept: offset by half the discarded ones.
        for i in 0..CAM_IMAGE_LEN {
            self.ram[CAM_IMAGE_OFFSET + i] = 0;
        }
        for i in 0..CAM_SENSOR_W {
            for j in 0..CAM_H {
                let level = self.cam_matrix_process(buf[i][j + CAM_SENSOR_EXTRA / 2], i, j);
                let outcolor = 3 - (level >> 6);
                // 16 tiles across, 14 down, 2bpp interleaved
                let base = CAM_IMAGE_OFFSET + ((j >> 3) * 16 + (i >> 3)) * 16 + (j & 7) * 2;
                if (outcolor & 1) != 0 {
                    self.ram[base] |= 1u8 << (7 - (i & 7));
                }
                if (outcolor & 2) != 0 {
                    self.ram[base + 1] |= 1u8 << (7 - (i & 7));
                }
            }
        }
        self.ram_dirty = true;
    }

    pub fn camera_capture_cycles(&self) -> isize {
        // How long the cartridge holds the RAM bus, in T-cycles:
        // Pan Docs, in M-cycles: 32446 + (N ? 0 : 512) + 16 * exposure.
        let c = self.camera_ref();
        let exposure = ((c.regs[2] as isize) << 8) | (c.regs[3] as isize);
        let n_term = if (c.regs[1] & 0x80) != 0 { 0 } else { 512 };
        4 * (32446 + n_term + 16 * exposure)
    }
}

impl Gb {
    pub fn camera_schedule(&mut self) {
        self.scheduler.clear(EventType::CameraDone);
        // Raw scheduler cycles, not schedule_gb: the cart clocks from PHI, which
        // doubles in double speed (Pan Docs: exposure values "should be doubled").
        let n = self.cartridge.camera().capture_cycles_left;
        self.scheduler.schedule(n, EventType::CameraDone);
    }
}

impl Mbc {
    pub fn camera_done(&mut self) {
        let c = self.camera();
        c.capture_cycles_left = 0;
        c.regs[0] &= !1u8;
    }
}

// ---- Register file ----

impl Gb {
    pub fn camera_reg_write(&mut self, idx: u16, val: u8) {
        let reg = (idx - 0xA000) & 0x7F; // mirrored every 0x80 bytes
        if reg == 0 {
            // Only the low 3 bits are stored.
            let v = val & 0x07;
            let was_busy = (self.cartridge.camera().regs[0] & 1) != 0;
            if (v & 1) != 0 && !was_busy {
                self.cartridge.camera().regs[0] = v;
                if self.cartridge.camera().capture_cycles_left == 0 {
                    // Fresh capture: run the whole pipeline now, then hold the bus.
                    self.cartridge.camera_capture();
                    let n = self.cartridge.camera_capture_cycles();
                    self.cartridge.camera().capture_cycles_left = n;
                }
                // else: resuming a stopped capture with the old parameters.
                self.camera_schedule();
            } else if (v & 1) == 0 && was_busy {
                // Stop (Pan Docs). The partial image hardware leaves is not modelled.
                let s = &self.scheduler;
                let mut remaining = self.cartridge.camera().capture_cycles_left;
                for ev in s.events() {
                    if ev.kind == EventType::CameraDone {
                        remaining = s.cycles_until(ev);
                    }
                }
                self.cartridge.camera().capture_cycles_left = core::cmp::max(remaining, 0);
                self.scheduler.clear(EventType::CameraDone);
                self.cartridge.camera().regs[0] = v;
            } else {
                self.cartridge.camera().regs[0] = v;
            }
        } else if reg < 0x36 {
            self.cartridge.camera().regs[reg as usize] = val;
        }
        // 0x36-0x7F decode to nothing at all
    }
}

impl Mbc {
    pub fn camera_reg_read(&self, idx: u16) -> u8 {
        // Write-only except A000; the others read $00.
        if ((idx - 0xA000) & 0x7F) == 0 { self.camera_ref().regs[0] & 0x07 } else { 0x00u8 }
    }

    pub fn camera_rom_map(&self) -> (usize, usize) {
        (0, self.mbc_rom_bank_offset(self.camera_ref().rom_bank_num as usize))
    }

    pub fn camera_read(&mut self, idx: u16) -> u8 {
        match idx {
            0x0000..=0x3FFF => self.rom[idx as usize],
            0x4000..=0x7FFF => {
                // Any ROM bank (0 included): no remap away from 0
                self.rom[self.mbc_rom_bank_offset(self.camera_ref().rom_bank_num as usize) + mbc_rom_offset(idx)]
            }
            0xA000..=0xBFFF => {
                if self.camera_ref().regs_mapped {
                    self.camera_reg_read(idx)
                } else if (self.camera_ref().regs[0] & 1) != 0 {
                    0x00u8 // capture in progress: the MAC-GBD has the RAM to itself
                } else if !self.ram.is_empty() {
                    // No ram_enabled test: reads are always enabled.
                    self.ram
                        [self.mbc_ram_bank_offset(self.camera_ref().ram_bank_num as usize) + self.mbc_ram_offset(idx)]
                } else {
                    0xFFu8
                }
            }
            _ => 0xFFu8,
        }
    }
}

impl Gb {
    pub fn camera_write(&mut self, idx: u16, val: u8) {
        match idx {
            0x0000..=0x1FFF => {
                let cart = &mut self.cartridge;
                let was_enabled = cart.camera().ram_enabled;
                cart.camera().ram_enabled = (val & 0x0F) == 0x0A;
                if was_enabled && !cart.camera().ram_enabled {
                    cart.mbc_save();
                }
            }
            0x2000..=0x3FFF => self.cartridge.camera().rom_bank_num = val & 0x3F,
            0x4000..=0x5FFF => {
                let c = self.cartridge.camera();
                c.ram_bank_num = val & 0x0F;
                c.regs_mapped = (val & 0x10) != 0;
            }
            0x6000..=0x7FFF => {}
            0xA000..=0xBFFF => {
                if self.cartridge.camera().regs_mapped {
                    self.camera_reg_write(idx, val); // "Writing to registers is always enabled"
                } else {
                    let cart = &mut self.cartridge;
                    if (cart.camera().regs[0] & 1) == 0 && cart.camera().ram_enabled && !cart.ram.is_empty() {
                        cart.ram_dirty = true;
                        let o = cart.mbc_ram_bank_offset(cart.camera_ref().ram_bank_num as usize)
                            + cart.mbc_ram_offset(idx);
                        cart.ram[o] = val;
                    }
                }
            }
            _ => {}
        }
    }
}
