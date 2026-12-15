//! Port of `src/dingbat/gba/apu/dma_channels.nim`: the DirectSound FIFOs.

use crate::gba::*;

pub const DMA_CHANNELS_RANGE_LOW: u32 = 0xA0u32;
pub const DMA_CHANNELS_RANGE_HIGH: u32 = 0xA7u32;
// Both FIFOs stay empty while SOUNDCNT_X's master enable is off: clearing it
// empties them, writes drop, overflows neither play nor request a DMA. alyosha
// fifo_dma/fifo and fifo_2: without the gate an armed sound DMA refills a FIFO
// that cannot fill, every overflow, and fifo never reaches a verdict. AGB SP,
// payloads/fifoslot.s w = 1: words stored with the master off, then the master
// on, and the first overflow asks for a refill as for an empty FIFO.
knob!(FIFO_MASTER_RESET: bool = true);
// The refill is asked for on the level before the overflow's sample is taken:
// alyosha fifo_dma/fifo_4 preloads exactly 16 bytes, the first overflow asks
// nothing and the second does (judged after the pop, fifo_4 fails).
knob!(FIFO_REQ_BEFORE_POP: bool = true);
// alyosha fifo_dma/fifo_2: 3 and 5 each fail a case. At most one request per
// overflow per FIFO; the grant does not re-check the level (FIFO_GRANT_RECHECK).
knob!(FIFO_DMA_REQUEST_DELAY: isize = 4);
// An overflow inside a refill burst of its own FIFO counts only the words that
// burst wrote by its cycle (dma.fifo_word_at; a word written on that cycle
// counts). AGB SP, payloads/fifoslot.s, empty FIFO A on TM0 at period k: after
// a 4-word EWRAM burst (30 cycles, words in at +8, +15, +22, +29 from the
// grant) the second overflow asks again at +28 (k = 32), not at +29 (k = 33);
// from the gamepak slot (32 cycles, words in at +10 .. +31) the edge is
// between k = 34 and 35.
knob!(FIFO_LEVEL_AT_OVERFLOW: bool = true);
// ... and an overflow before the burst's first word lands plays nothing. AGB
// SP, payloads/fifolog.s and fifoffff.s at periods 1 and 2: off, every later
// refill there comes a cycle early.
knob!(FIFO_POP_LANDED: bool = true);
// The burst takes the bus a cycle before its request event, so a load whose
// data cycle is that cycle reads the burst's word and one whose fetch is reads
// the opcode. AGB SP, fifoffff.s `ob` rows and payloads/hadeslatch.s
// (Hades-Tests dma-latch check 4) at period 1.
knob!(FIFO_OBUS_TAKEOVER: bool = true);
// Refuted (a grant re-reads the level and drops a request made below 16 bytes
// that a burst has since filled): fifolog.s at period 2 with three words
// stored runs the request made at 15 bytes as a second burst right behind the
// first; the count passes 32, wraps empty (FIFO_WORD_WRAP), and refills follow
// at once.
knob!(FIFO_GRANT_RECHECK: bool = false);
// A refill that takes the bus as the same channel's burst before lets go finds
// the CPU still on the access that burst held back, so its internal cycles
// come after both (idle_window). fifolog.s: off, the sample after two such
// bursts reads a cycle early. Only one channel's own refills are measured:
// FIFO A then B back to back keeps the credit (applied there it moves WarioWare
// - Twisted!'s playtest off both reference runs).
knob!(FIFO_BACK_TO_BACK_HELD: bool = true);
// A word read on a hand-back cycle (FIFO_HANDBACK_CHAIN) and held while the
// CPU had the bus is written by the next burst without raising the FIFO's
// count. AGB SP, fifolog.s and fifoffff.s at period 3, empty FIFO: the third
// refill comes four overflows (one word) sooner than a counted word gives.
// Only that case shows it (docs/dev/hwprobe-questions.md); a word written on
// the cycle after its read (FIFO_CHAIN_GOES_ON) counts.
knob!(FIFO_HELD_WORD_LOST: bool = true);
// fifoslot.s: the second overflow's request lands inside the first burst at
// k = 26..28 (EWRAM) and 26..30 (slot), costs the CPU nothing, and the FIFO
// asks again at its next overflow; from the burst's end on it gets a second
// burst, back to back at k = 30 / 32, a cycle or two later at k = 31..32 /
// 33..34. fifospk.s (DMA0 armed, k = 20) agrees. As HDMA_DROP_BUSY (dma.rs).
knob!(FIFO_DROP_BUSY: bool = true);
// A request on the hand-back keeps the bus for the next burst's first read
// (its write waits), then holds that word until the FIFO's next request, whose
// burst writes it and reads the other three with no lead cycle. fifoslot.s,
// EWRAM at k = 29: the CPU loses 36 cycles (the burst less its hand-back, a
// 6-cycle read, the hand-back) then 23 (a write, three transfers, the
// hand-back), where two plain bursts cost 30 and 30; the slot at k = 31, 38
// then 25 (the chained read goes on with the burst's sequential gamepak
// stream, the resumed one starts nonsequential). fifoffff.s
// (tools/hwlink/open-agb.json, IWRAM bursts of 10 at k = 3): 11 then 19.
knob!(FIFO_HANDBACK_CHAIN: bool = true);
// A request on the cycle that hand-back read ends keeps the bus for the rest
// of the burst with no CPU cycle between, and its hand-back can chain again.
// AGB SP, fifolog.s at period 1: refills run 10 + 8 (+ 8 for the first)
// cycles every 32; Hades-Tests dma-latch check 4 reads the refill's word at
// its five NOPs. fifo_handback_read dispatches due events up to the hand-back
// only when the FIFO's timer can put a request there.
knob!(FIFO_CHAIN_GOES_ON: bool = true);
// With the CPU fetching from the gamepak (prefetcher off), a request on the
// cycle after the hand-back chains as one on it does; the chained read comes
// before the CPU's fetch on that cycle (run_pending). AGB SP on a flashcart,
// alyosha fifo_dma/fifo.gba run from the cartridge (FIFO A on TM0 at period
// 32, DMA1 from the cartridge, WAITCNT 0; variants by tests/roms/alyfifo.py):
// the second request takes a 6-cycle read there and the burst's other 25
// cycles come at the third overflow; a back-to-back burst instead fails
// fifo.gba. From RAM the same request gets a back-to-back burst (fifoslot.s,
// the slot at k = 32).
knob!(FIFO_CART_CHAIN_LATE: bool = true);
// The eighth word written leaves the FIFO reading empty (its count wraps).
// AGB SP, payloads/fifomap.s: with eight words stored the first overflow asks
// for a refill as for an empty FIFO, where four, six or seven ask nothing.
// alyosha fifo_dma/fifo_5 stores eight and reads the burst; fifo_4 stores four.
knob!(FIFO_WORD_WRAP: bool = true);
// A request landing inside a CPU data access is granted at the access's end,
// and internal cycles behind it run under the burst (defer_fifo_request). AGB
// SP, dbsuite fifodma: an EWRAM load in flight against the first request costs
// the CPU the burst less its internal cycle; alyosha fifo_dma/fifo_5's burst,
// landing in a ROM load, gives that read the console's count. Seeing where data
// accesses end takes a sync per access (bus.sync_bits 16; fetches stay on the
// fast path), held from FIFO_WINDOW_LEAD cycles before a request the next
// overflow will make to the internal cycles after its grant.
knob!(FIFO_DMA_WINDOW: bool = true);
knob!(FIFO_WINDOW_LEAD: isize = 16);
// On reproduces the reference emulators, refuted: AGB SP, payloads/fiforeset.s
// reads 2 in all 18 cells (law tests/roms/cyclelaws/fiforeset.gba), a reset by
// SOUNDCNT_H bit 11/15 or by the master enable empties the FIFO, the playing
// word included. On, a bit-11/15 reset keeps that word's 1-3 unplayed samples
// (fiforeset.s v = 0 reads 2 5 4 3), and Kingdom Hearts - Chain of Memories'
// FIFO B runs 29 output samples behind FIFO A after its sound restart
// (docs/dev/playtest-bugs.md §30). The master enable clears the word either
// way: keeping it reads one burst short in fifomap cells after a part-played
// cell (tools/hwlink/r0-agb.json, 0x1428) and fails dbsuite fifodma "spike" cells.
knob!(FIFO_RESET_KEEPS_WORD: bool = false);

pub fn dma_channels_in_range(address: u32) -> bool {
    (DMA_CHANNELS_RANGE_LOW..=DMA_CHANNELS_RANGE_HIGH).contains(&address)
}

impl Gba {
    pub fn new_dma_channels(&self) -> DMAChannels {
        let _ = self;
        let mut result = DMAChannels::default();
        for ch in 0..2usize {
            for i in 0..32usize {
                result.fifos[ch][i] = 0;
            }
            result.positions[ch] = 0;
            result.sizes[ch] = 0;
            result.latches[ch] = 0;
            result.hist[ch] = [0i16, 0, 0, 0];
            result.last_update_cycle[ch] = 0;
            result.inv_period[ch] = 0.0f32;
        }
        // Cubic reconstruction by default; off is the raw held latch, what the
        // console's DAC puts out.
        result.fifo_interp = true;
        #[cfg(all(not(feature = "test_harness"), not(target_arch = "wasm32")))]
        {
            if std::env::var("DINGBAT_FIFO_INTERP").unwrap_or_default() == "0" {
                result.fifo_interp = false;
            }
        }
        result
    }

    pub fn fifo_reset(&mut self, c: usize, by_bit: bool) {
        let dc = &mut self.apu.dma_channels;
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
        for i in 0..32usize {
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
        let c = bit(address, 2) as usize;
        // MP2K HLE: the m4a driver feeds the FIFOs only through DMA1/2 in FIFO
        // timing; bytes arriving any other way are the game's own stream.
        let mut tag = 0u32;
        if self.mp2k.is_some() {
            let d = &self.dma;
            let by_fifo_dma = self.bus.dma_active
                && (d.current_priority == 1 || d.current_priority == 2)
                && d.dmacnt_h[d.current_priority].start_timing() == 3;
            if !by_fifo_dma {
                self.mp2k().fifo_cpu_bytes += 1;
            } else {
                tag = d.src[d.current_priority] + ((address - DMA_CHANNELS_RANGE_LOW) & 3u32);
            }
        }
        #[cfg(feature = "mp2kwav")]
        DBG_FIFO_WRITES.with(|d| {
            let mut v = d.get();
            v[c] += 1;
            d.set(v);
        });
        let dc = &mut self.apu.dma_channels;
        if dc.sizes[c] < 32 {
            dc.tags[c][(dc.positions[c] + dc.sizes[c]) % 32] = tag;
            dc.fifos[c][(dc.positions[c] + dc.sizes[c]) % 32] = value as i8;
            dc.sizes[c] += 1;
            if FIFO_WORD_WRAP && dc.sizes[c] == 32 {
                dc.sizes[c] = 0;
            }
        } else {
            #[cfg(feature = "mp2kwav")]
            DBG_FIFO_DROP.with(|d| {
                let mut v = d.get();
                v[c] += 1;
                d.set(v);
            });
        }
    }

    /// Called on every overflow that advances the DAC, empty-FIFO zeros too. The
    /// cycles between overflows are the phase denominator: counting 32768 Hz reads
    /// instead degenerates at FIFO rates near the output rate into broadband noise.
    #[inline]
    pub fn push_fifo_sample(&mut self, c: usize, sample: i16) {
        let now = self.scheduler.cycles as i64;
        let dc = &mut self.apu.dma_channels;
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

    /// Also whether a FIFO this timer drives will ask for a refill at its next
    /// overflow (FIFO_DMA_WINDOW books the window for it).
    pub fn timer_overflow_dma_channels(&mut self, timer: usize) -> bool {
        let mut result = false;
        if FIFO_MASTER_RESET && !self.apu.sound_enabled {
            return result;
        }
        for c in 0..2usize {
            let ch_timer = if c == 0 {
                self.apu.soundcnt_h.dma_sound_a_timer() as usize
            } else {
                self.apu.soundcnt_h.dma_sound_b_timer() as usize
            };
            if timer == ch_timer {
                let mut level = self.apu.dma_channels.sizes[c];
                let mut landed = self.apu.dma_channels.sizes[c] as isize;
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
                        DBG_FIFO_SERVED.with(|d| {
                            let mut v = d.get();
                            v[c] += 1;
                            d.set(v);
                        });
                        let dtg = self.apu.dma_channels.tags[c][self.apu.dma_channels.positions[c]];
                        if dtg != 0u32 {
                            DBG_WATCH.with(|w| {
                                let mut w = w.borrow_mut();
                                let mut k = 0usize;
                                while k < w.len() {
                                    if w[k].0 == dtg {
                                        DBG_PASS_REAL.with(|r| {
                                            let mut r = r.borrow_mut();
                                            let (pass, kind) = (w[k].1 as usize, w[k].2 as usize);
                                            if r[pass][kind] < 0 {
                                                r[pass][kind] =
                                                    REAL_DMA_CAPTURE.with(|c| c.borrow().len() as isize) / 2;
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
                    let pos = self.apu.dma_channels.positions[c];
                    let sample = (self.apu.dma_channels.fifos[c][pos] as i16) << 1;
                    let tg = self.apu.dma_channels.tags[c][pos];
                    if tg != 0u32 {
                        for k in 0..4usize {
                            if self.apu.dma_channels.watch_addr[k] == tg && self.apu.dma_channels.watch_clock[k] < 0 {
                                let clk = self.mp2k().apu_clock;
                                self.apu.dma_channels.watch_clock[k] = clk;
                                self.apu.dma_channels.watch_cyc[k] = self.scheduler.cycles as i64;
                            }
                        }
                    }
                    self.apu.dma_channels.latches[c] = sample;
                    self.push_fifo_sample(c, sample);
                    let dc = &mut self.apu.dma_channels;
                    dc.positions[c] = (dc.positions[c] + 1) % 32;
                    dc.sizes[c] -= 1;
                } else {
                    #[cfg(feature = "mp2kwav")]
                    DBG_FIFO_EMPTY.with(|d| {
                        let mut v = d.get();
                        v[c] += 1;
                        d.set(v);
                    });
                    self.apu.dma_channels.latches[c] = 0;
                    self.push_fifo_sample(c, 0);
                }
                let req = if FIFO_REQ_BEFORE_POP { want } else { self.apu.dma_channels.sizes[c] < 16 };
                if req {
                    if FIFO_DMA_REQUEST_DELAY > 0 {
                        self.scheduler.schedule(
                            FIFO_DMA_REQUEST_DELAY,
                            if c == 0 { EventType::FifoARequest } else { EventType::FifoBRequest },
                        );
                    } else {
                        self.trigger_fifo(c);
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
        if WL_QUIET_EVENTS && (self.bus.sync_bits & 48) != 16 {
            self.wl_unsafe = true;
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
                let cur = s.pending_at(EventType::FifoWindow);
                if s.cycles + (open_in as CycleCount) < cur {
                    if cur != CycleCount::MAX {
                        s.clear(EventType::FifoWindow);
                    }
                    s.schedule(open_in, EventType::FifoWindow);
                }
            }
        }
    }

    pub fn fifo_window_stale(&mut self) {
        if FIFO_DMA_WINDOW {
            if (self.bus.sync_bits & 32) != 0 {
                return;
            }
            for channel in 0..2usize {
                let d = self.dma.dmacnt_h[channel + 1];
                if d.enable()
                    && d.start_timing() == 3
                    && self.scheduler.has_event(if channel == 0 {
                        EventType::FifoARequest
                    } else {
                        EventType::FifoBRequest
                    })
                {
                    return;
                }
            }
            if WL_QUIET_EVENTS && (self.bus.sync_bits & 48) != 0 {
                self.wl_unsafe = true;
            }
            self.bus.sync_bits &= !48u8;
        }
    }

    pub fn fifo_window_at_start(&mut self, timer: usize, overflow_in: isize) {
        if FIFO_DMA_WINDOW {
            if !self.apu.sound_enabled {
                return;
            }
            for channel in 0..2usize {
                let ch_timer = if channel == 0 {
                    self.apu.soundcnt_h.dma_sound_a_timer() as usize
                } else {
                    self.apu.soundcnt_h.dma_sound_b_timer() as usize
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

/// Four-point cubic through y1 and y2 at fraction mu (Paul Bourke, "Cubic
/// Interpolation"). Through y1/y2, not y2/y3, keeps it causal at a ~1.5-sample
/// (~150 us) group delay.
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
    /// Once per 32768 Hz output sample.
    pub fn dma_channels_get_amplitude(&self) -> (i16, i16) {
        let now = self.scheduler.cycles as i64;
        let dc = &self.apu.dma_channels;
        if !dc.fifo_interp {
            return (dc.latches[0], dc.latches[1]);
        }
        let mut res: [i16; 2] = [0; 2];
        for ch in 0..2usize {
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
