use super::*;

// Port of mmio.nim.

impl Gba {
    pub fn new_mmio(&mut self) -> MMIO {
        let _ = self; // PORT: the `gba` back-reference is gone
        let mut result = MMIO::default();
        result.waitcnt = WAITCNT(0);
        result.memctrl = 0x0D000020u32; // GBATEK, "System Control"
        result
    }
}

#[cfg(feature = "biosdrvtrace")]
thread_local! {
    // PORT: a Nim closure over the machine is a fn that is handed it.
    pub static bdIoReadHook: core::cell::Cell<Option<fn(&mut Gba, u32)>> = const { core::cell::Cell::new(None) };
}

impl Gba {
    /// Nim `` `[]`(mmio, address): uint8 ``.
    pub fn mmio_read(&mut self, address: u32) -> u8 {
        let io_addr = 0xFFFFFFu32 & address;
        if WL_QUIET_EVENTS {
            self.wl_unsafe = true;
        }
        let io_class = if (0x004u32..=0x007u32).contains(&io_addr) {
            IO_PPU_STATUS
        } else if (0x130u32..=0x133u32).contains(&io_addr) {
            IO_KEYPAD
        } else {
            IO_OTHER
        };
        self.bus.io_read = self.bus.io_read | io_class;
        self.bus.dyn_io = self.bus.dyn_io | io_class;
        #[cfg(feature = "biosdrvtrace")]
        {
            if let Some(h) = bdIoReadHook.with(|c| c.get()) {
                h(self, address);
            }
        }
        match io_addr {
            0x000..=0x055 => self.ppu_read(io_addr),
            0x060..=0x0A7 => {
                // PSG state advances on lazily caught-up deadlines, not events
                self.bus.volatile_read = true;
                self.bus.volatile_pc = self.cpu.r[15];
                self.bus.dyn_vol = true;
                self.apu_read(io_addr)
            }
            0x0B0..=0x0DF => self.dma_read(io_addr),
            0x100..=0x10F => self.timer_read(io_addr),
            0x120..=0x12B | 0x134..=0x15B => self.serial_read(io_addr),
            0x130..=0x133 => self.keypad_read(io_addr),
            0x200..=0x203 | 0x208..=0x209 => self.interrupts_read(io_addr),
            0x204..=0x205 => read(self.mmio.waitcnt, (io_addr & 1) as isize),
            0x206..=0x207 | 0x20A..=0x20B | 0x302..=0x303 => 0u8,
            0x300 => self.mmio.postflg,
            _ => {
                // Internal memory control: 0x04000800, mirrored every 64K of IO space
                if (0x800u32..=0x803u32).contains(&(io_addr & 0xFFFFu32)) {
                    return read(self.mmio.memctrl, (io_addr & 3) as isize);
                }
                #[cfg(feature = "test_harness")]
                {
                    if let Some(to) = self.test_output.as_ref() {
                        if to.mgba_debug_enable == 0xC0DEu16 {
                            if io_addr == 0xFFF780u32 {
                                return 0xEAu8; // low byte of 0x1DEA
                            } else if io_addr == 0xFFF781u32 {
                                return 0x1Du8; // high byte
                            }
                        }
                    }
                }
                self.read_open_bus_value(io_addr)
            }
        }
    }
}

#[cfg(feature = "biosdrvtrace")]
thread_local! {
    // tests/biosdrv_probe.nim: every I/O byte write, before it lands
    pub static bdIoHook: core::cell::Cell<Option<fn(&mut Gba, u32, u8)>> = const { core::cell::Cell::new(None) };
}

impl Gba {
    /// Nim `` `[]=`(mmio, address, value: uint8) ``.
    pub fn mmio_write(&mut self, address: u32, value: u8) {
        let io_addr = 0xFFFFFFu32 & address;
        #[cfg(feature = "biosdrvtrace")]
        {
            if let Some(h) = bdIoHook.with(|c| c.get()) {
                h(self, address, value);
            }
        }
        match io_addr {
            0x000..=0x055 => self.ppu_write(io_addr, value),
            0x060..=0x0A7 => self.apu_write(io_addr, value),
            0x0B0..=0x0DF => {
                self.dma_write(io_addr, value);
                // PORT: dropped when defined(breakirq) / defined(breakwait)
            }
            0x100..=0x10F => self.timer_write(io_addr, value),
            0x120..=0x12B | 0x134..=0x15B => self.serial_write(io_addr, value),
            0x130..=0x133 => self.keypad_write(io_addr, value),
            0x200..=0x203 | 0x208..=0x209 => self.interrupts_write(io_addr, value),
            0x204..=0x205 => {
                write(&mut self.mmio.waitcnt, value, (io_addr & 1) as isize);
                let w = self.mmio.waitcnt;
                self.write_waitcnt(w);
            }
            0x300 => {
                // Bit 0 is set-only: a write of 0 leaves it set.
                self.mmio.postflg = self.mmio.postflg | (value & 1);
            }
            0x301 => {
                // HALTCNT answers only to BIOS code (by r15, the newest fetch)
                if self.cpu.r[15] >= 0x02000000u32 {
                    return;
                }
                let seen = self.cpu.irq_line() && !bit(value, 7);
                self.add_cycles(HALT_ENTRY_STALL);
                if seen {
                    return;
                }
                self.cpu.set_halted(true);
                self.cpu.stopped = bit(value, 7);
                // Stop blanks the LCD without a memory write.
                if self.cpu.stopped {
                    self.ppu.render_dirty = true;
                }
                // Wake immediately if an enabled interrupt is already pending.
                self.schedule_interrupt_check(0);
            }
            _ => {
                if (0x800u32..=0x803u32).contains(&(io_addr & 0xFFFFu32)) {
                    // Internal memory control: the EWRAM wait field, the board WRAM
                    // enable (bit 5) and the swap (bit 0) are live (see update_waitcnt).
                    let was = self.mmio.memctrl & 0x21u32;
                    write(&mut self.mmio.memctrl, value, (io_addr & 3) as isize);
                    let w = self.mmio.waitcnt;
                    self.update_waitcnt(w);
                    if (self.mmio.memctrl & 0x21u32) != was {
                        // the cached fetch page may point at the other RAM, or at a
                        // region the swap moved
                        self.bus.fetch_page = 0xFFFFFFFFu32;
                        self.bus.fetch_key = 0xFFFFFFFFu32;
                    }
                    return;
                }
                #[cfg(feature = "test_harness")]
                {
                    if let Some(to) = self.test_output.as_mut() {
                        if io_addr == 0xFFF780u32 {
                            to.mgba_debug_enable = (to.mgba_debug_enable & 0xFF00u16) | (value as u16);
                        } else if io_addr == 0xFFF781u32 {
                            to.mgba_debug_enable = (to.mgba_debug_enable & 0x00FFu16) | ((value as u16) << 8);
                        } else if io_addr == 0x999990u32 {
                            to.agbeeg_log.push(value);
                        } else if io_addr >= 0xFFF600u32 && io_addr <= 0xFFF6FFu32 {
                            let off = (io_addr - 0xFFF600u32) as usize;
                            to.mgba_debug_buffer[off] = value;
                        } else if io_addr >= 0xFFF700u32 && io_addr <= 0xFFF701u32 {
                            let mut s: Vec<u8> = Vec::new();
                            for &b in to.mgba_debug_buffer.iter() {
                                if b == 0 {
                                    break;
                                }
                                s.push(b);
                            }
                            to.mgba_debug_output.extend_from_slice(&s);
                            to.mgba_debug_output.push(b'\n');
                            to.mgba_debug_buffer = [0u8; 256];
                            to.mgba_debug_pos = 0;
                        }
                    }
                }
            }
        }
    }
}
