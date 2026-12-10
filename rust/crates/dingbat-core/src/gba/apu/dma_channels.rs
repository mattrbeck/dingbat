//! Port of `src/dingbat/gba/apu/dma_channels.nim`: the DirectSound FIFOs.

use crate::gba::*;

pub const DMA_CHANNELS_RANGE_LOW: u32 = 0xA0u32;
pub const DMA_CHANNELS_RANGE_HIGH: u32 = 0xA7u32;
knob!(FIFO_MASTER_RESET: bool = true);
knob!(FIFO_REQ_BEFORE_POP: bool = true);
knob!(FIFO_DMA_REQUEST_DELAY: isize = 4);
knob!(FIFO_LEVEL_AT_OVERFLOW: bool = true);
knob!(FIFO_POP_LANDED: bool = true);
knob!(FIFO_OBUS_TAKEOVER: bool = true);
knob!(FIFO_GRANT_RECHECK: bool = false);
knob!(FIFO_BACK_TO_BACK_HELD: bool = true);
knob!(FIFO_HELD_WORD_LOST: bool = true);
knob!(FIFO_DROP_BUSY: bool = true);
knob!(FIFO_HANDBACK_CHAIN: bool = true);
knob!(FIFO_CHAIN_GOES_ON: bool = true);
knob!(FIFO_CART_CHAIN_LATE: bool = true);
knob!(FIFO_WORD_WRAP: bool = true);
knob!(FIFO_DMA_WINDOW: bool = true);
knob!(FIFO_WINDOW_LEAD: isize = 16);
knob!(FIFO_RESET_KEEPS_WORD: bool = false);

pub fn dma_channels_in_range(address: u32) -> bool {
    address >= DMA_CHANNELS_RANGE_LOW && address <= DMA_CHANNELS_RANGE_HIGH
}

impl Gba {
    pub fn new_dma_channels(&mut self) -> DMAChannels {
        let _ = self;
        let mut result = DMAChannels::default();
        for ch in 0..=1usize {
            for i in 0..=31usize {
                result.fifos[ch][i] = 0;
            }
            result.positions[ch] = 0;
            result.sizes[ch] = 0;
            result.latches[ch] = 0;
            result.hist[ch] = [0i16, 0, 0, 0];
            result.last_update_cycle[ch] = 0;
            result.inv_period[ch] = 0.0f32;
        }
        result.fifo_interp = true;
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            if std::env::var("DINGBAT_FIFO_INTERP").unwrap_or_default() == "0" {
                result.fifo_interp = false;
            }
        }
        result
    }

    pub fn fifo_reset(&mut self, channel: isize, by_bit: bool) {
        let dc = &mut self.apu.dma_channels;
        let c = channel as usize;
        if FIFO_RESET_KEEPS_WORD {
            let played = dc.positions[c] % 4;
            if by_bit && played != 0 && dc.sizes[c] > 0 {
                dc.sizes[c] = core::cmp::min(4 - played, dc.sizes[c]);
                dc.latches[c] = 0;
                dc.hist[c] = [0i16, 0, 0, 0];
                dc.inv_period[c] = 0.0f32;
                return;
            }
        }
        for i in 0..=31usize {
            dc.fifos[c][i] = 0;
        }
        dc.positions[c] = 0;
        dc.sizes[c] = 0;
        dc.latches[c] = 0;
        dc.hist[c] = [0i16, 0, 0, 0];
        dc.inv_period[c] = 0.0f32;
    }

    pub fn dma_channels_read(&mut self, address: u32) -> u8 {
        self.read_open_bus_value(address)
    }

    pub fn dma_channels_write(&mut self, address: u32, value: u8) {
        let channel = bit(address, 2) as isize;
        let c = channel as usize;
        let mut tag = 0u32;
        if self.mp2k.is_some() {
            let d = &self.dma;
            let by_fifo_dma = self.bus.dma_active
                && (d.current_priority == 1 || d.current_priority == 2)
                && d.dmacnt_h[d.current_priority as usize].start_timing() == 3;
            if !by_fifo_dma {
                self.mp2k().fifo_cpu_bytes += 1;
            } else {
                tag = d.src[d.current_priority as usize] + ((address - DMA_CHANNELS_RANGE_LOW) & 3u32);
            }
        }
        #[cfg(feature = "mp2kwav")]
        dbgFifoWrites.with(|d| {
            let mut v = d.get();
            v[c] += 1;
            d.set(v);
        });
        let dc = &mut self.apu.dma_channels;
        if dc.sizes[c] < 32 {
            dc.tags[c][((dc.positions[c] + dc.sizes[c]) % 32) as usize] = tag;
            dc.fifos[c][((dc.positions[c] + dc.sizes[c]) % 32) as usize] = value as i8;
            dc.sizes[c] += 1;
            if FIFO_WORD_WRAP {
                if dc.sizes[c] == 32 {
                    dc.sizes[c] = 0;
                }
            }
        } else {
            #[cfg(feature = "mp2kwav")]
            dbgFifoDrop.with(|d| {
                let mut v = d.get();
                v[c] += 1;
                d.set(v);
            });
            // PORT: the `log` call is dropped (a no-op unless -d:log).
        }
    }

    #[inline]
    pub fn push_fifo_sample(&mut self, channel: isize, sample: i16) {
        let now = self.scheduler.cycles as i64;
        let dc = &mut self.apu.dma_channels;
        let c = channel as usize;
        dc.hist[c][0] = dc.hist[c][1];
        dc.hist[c][1] = dc.hist[c][2];
        dc.hist[c][2] = dc.hist[c][3];
        dc.hist[c][3] = sample;
        let delta = now - dc.last_update_cycle[c];
        if delta > 0 && delta < 1 << 20 {
            dc.inv_period[c] = 1.0f32 / (delta as f32);
        }
        dc.last_update_cycle[c] = now;
    }

    // PORT: Nim `timer_overflow(dc: DMAChannels; timer)` (name settled in PORT_NOTES).
    pub fn timer_overflow_dma_channels(&mut self, timer: isize) -> bool {
        let mut result = false;
        if FIFO_MASTER_RESET {
            if !self.apu.sound_enabled {
                return result;
            }
        }
        for channel in 0..=1isize {
            let c = channel as usize;
            let ch_timer = if channel == 0 {
                self.apu.soundcnt_h.dma_sound_a_timer() as isize
            } else {
                self.apu.soundcnt_h.dma_sound_b_timer() as isize
            };
            if timer == ch_timer {
                let mut level = self.apu.dma_channels.sizes[c];
                let mut landed = self.apu.dma_channels.sizes[c];
                if FIFO_LEVEL_AT_OVERFLOW {
                    let now = self.scheduler.cycles;
                    for t in self.dma.fifo_word_at[c] {
                        if t > now {
                            level = (level + 28) & 31;
                            landed -= 4;
                        }
                    }
                }
                let want = level < 16;
                if self.apu.dma_channels.sizes[c] > 0 && (!FIFO_POP_LANDED || landed > 0) {
                    #[cfg(feature = "mp2kwav")]
                    {
                        dbgFifoServed.with(|d| {
                            let mut v = d.get();
                            v[c] += 1;
                            d.set(v);
                        });
                        let dtg = self.apu.dma_channels.tags[c][self.apu.dma_channels.positions[c] as usize];
                        if dtg != 0u32 {
                            dbgWatch.with(|w| {
                                let mut w = w.borrow_mut();
                                let mut k = 0usize;
                                while k < w.len() {
                                    if w[k].0 == dtg {
                                        dbgPassReal.with(|r| {
                                            let mut r = r.borrow_mut();
                                            let (pass, kind) = (w[k].1 as usize, w[k].2 as usize);
                                            if r[pass][kind] < 0 {
                                                r[pass][kind] = realDmaCapture.with(|c| c.borrow().len() as isize) / 2;
                                            }
                                        });
                                        w.swap_remove(k); // Nim `del`
                                    } else {
                                        k += 1;
                                    }
                                }
                            });
                        }
                    }
                    // PORT: the `log` call is dropped.
                    let pos = self.apu.dma_channels.positions[c] as usize;
                    let sample = (self.apu.dma_channels.fifos[c][pos] as i16) << 1;
                    let tg = self.apu.dma_channels.tags[c][pos];
                    if tg != 0u32 {
                        for k in 0..=3usize {
                            if self.apu.dma_channels.watch_addr[k] == tg && self.apu.dma_channels.watch_clock[k] < 0 {
                                let clk = self.mp2k().apu_clock;
                                self.apu.dma_channels.watch_clock[k] = clk;
                                self.apu.dma_channels.watch_cyc[k] = self.scheduler.cycles as i64;
                            }
                        }
                    }
                    self.apu.dma_channels.latches[c] = sample;
                    self.push_fifo_sample(channel, sample);
                    let dc = &mut self.apu.dma_channels;
                    dc.positions[c] = (dc.positions[c] + 1) % 32;
                    dc.sizes[c] -= 1;
                } else {
                    #[cfg(feature = "mp2kwav")]
                    dbgFifoEmpty.with(|d| {
                        let mut v = d.get();
                        v[c] += 1;
                        d.set(v);
                    });
                    // PORT: the `log` call is dropped.
                    self.apu.dma_channels.latches[c] = 0;
                    self.push_fifo_sample(channel, 0);
                }
                let req = if FIFO_REQ_BEFORE_POP { want } else { self.apu.dma_channels.sizes[c] < 16 };
                if req {
                    if FIFO_DMA_REQUEST_DELAY > 0 {
                        self.scheduler.schedule(
                            FIFO_DMA_REQUEST_DELAY,
                            if channel == 0 { etFifoARequest } else { etFifoBRequest },
                        );
                    } else {
                        self.trigger_fifo(channel);
                    }
                } else if FIFO_DMA_WINDOW && self.apu.dma_channels.sizes[c] < 16 {
                    let d = self.dma.dmacnt_h[c + 1];
                    if d.enable() && d.start_timing() == 3 {
                        result = true;
                    }
                }
            }
        }
        result
    }

    pub fn fifo_window_open(&mut self) {
        if WL_QUIET_EVENTS {
            if (self.bus.sync_bits & 48) != 16 {
                self.wl_unsafe = true;
            }
        }
        self.bus.sync_bits = (self.bus.sync_bits | 16) & !32u8;
    }

    pub fn fifo_window_book(&mut self, overflow_in: isize) {
        if FIFO_DMA_WINDOW {
            let open_in = overflow_in + FIFO_DMA_REQUEST_DELAY - FIFO_WINDOW_LEAD;
            if open_in <= 0 {
                self.fifo_window_open();
            } else {
                let s = &mut self.scheduler;
                let cur = s.pending_at(etFifoWindow);
                if s.cycles + (open_in as CycleCount) < cur {
                    if cur != CycleCount::MAX {
                        s.clear(etFifoWindow);
                    }
                    s.schedule(open_in, etFifoWindow);
                }
            }
        }
    }

    pub fn fifo_window_stale(&mut self) {
        if FIFO_DMA_WINDOW {
            if (self.bus.sync_bits & 32) != 0 {
                return;
            }
            for channel in 0..=1usize {
                let d = self.dma.dmacnt_h[channel + 1];
                if d.enable()
                    && d.start_timing() == 3
                    && self.scheduler.has_event(if channel == 0 { etFifoARequest } else { etFifoBRequest })
                {
                    return;
                }
            }
            if WL_QUIET_EVENTS {
                if (self.bus.sync_bits & 48) != 0 {
                    self.wl_unsafe = true;
                }
            }
            self.bus.sync_bits = self.bus.sync_bits & !48u8;
        }
    }

    pub fn fifo_window_at_start(&mut self, timer: isize, overflow_in: isize) {
        if FIFO_DMA_WINDOW {
            if !self.apu.sound_enabled {
                return;
            }
            for channel in 0..=1usize {
                let ch_timer = if channel == 0 {
                    self.apu.soundcnt_h.dma_sound_a_timer() as isize
                } else {
                    self.apu.soundcnt_h.dma_sound_b_timer() as isize
                };
                let d = self.dma.dmacnt_h[channel + 1];
                if ch_timer == timer && d.enable() && d.start_timing() == 3 && self.apu.dma_channels.sizes[channel] < 16
                {
                    self.fifo_window_book(overflow_in);
                    return;
                }
            }
        }
    }
}

#[inline]
pub fn cubic4(y0: i16, y1: i16, y2: i16, y3: i16, mu: f32) -> i16 {
    let f0 = y0 as f32;
    let f1 = y1 as f32;
    let f2 = y2 as f32;
    let f3 = y3 as f32;
    let a = f3 - f2 - f0 + f1;
    let b = f0 - f1 - a;
    let c = f2 - f0;
    let d = f1;
    let v = ((a * mu + b) * mu + c) * mu + d;
    v.clamp(-32768.0f32, 32767.0f32) as i16
}

impl Gba {
    pub fn dma_channels_get_amplitude(&mut self) -> (i16, i16) {
        let now = self.scheduler.cycles as i64;
        let dc = &self.apu.dma_channels;
        if !dc.fifo_interp {
            return (dc.latches[0], dc.latches[1]);
        }
        let mut res: [i16; 2] = [0; 2];
        for ch in 0..=1usize {
            if dc.inv_period[ch] == 0.0f32 {
                res[ch] = dc.latches[ch];
            } else {
                let mu = ((now - dc.last_update_cycle[ch]) as f32 * dc.inv_period[ch]).clamp(0.0f32, 1.0f32);
                res[ch] = cubic4(dc.hist[ch][0], dc.hist[ch][1], dc.hist[ch][2], dc.hist[ch][3], mu);
            }
        }
        (res[0], res[1])
    }
}
