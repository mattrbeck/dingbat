//! MP2K HLE pass detection and FIFO level control (gba/mp2k.rs "Runtime
//! detection", render_frame). No ROMs: a synthetic cartridge, a SoundInfo
//! built in IWRAM, and the stores the driver makes, sent through the bus
//! exactly as the CPU's would be. Each case is a rule the archive census or a
//! sweep established; the comments name where.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gba::*;

struct T {
    failures: isize,
}

fn check(t: &mut T, cond: bool, what: &str) {
    if cond {
        println!("  ok   {}", what);
    } else {
        println!("  FAIL {}", what);
        t.failures += 1;
    }
}

const SIP: u32 = 0x03001000; // SoundInfo, published at 0x03007FF0
const IDLE: u32 = 0x68736D53;
const LOCK: u32 = 0x68736D54;
const RING_A: u32 = SIP + 0x350u32; // pcmBuffer half A (FIFO A)
const RING_B: u32 = SIP + 0x350u32 + 1584u32;

fn make_emu(stereo: bool) -> Box<Gba> {
    // Every word is ARM `b .`: the one check that steps a frame runs a
    // branch-to-self, and no other code touches the stores the test makes.
    let rom_path = std::env::temp_dir().join("dingbat_mp2kpass_loop.gba");
    if !rom_path.is_file() {
        let mut rom = vec![0u8; 0x8000];
        let mut i = 0;
        while i <= rom.len() - 4 {
            rom[i] = 0xFE;
            rom[i + 1] = 0xFF;
            rom[i + 2] = 0xFF;
            rom[i + 3] = 0xEA;
            i += 4;
        }
        std::fs::write(&rom_path, rom).expect("write rom");
    }
    let mut result = new_gba("", &rom_path.to_string_lossy(), false, true, false).expect("new_gba");
    result.post_init().expect("post_init");
    result.mp2k_hle = true;
    let gba = &mut *result;
    gba.write_word_internal(0x03007FF0u32, SIP);
    gba.write_word_internal(SIP, IDLE);
    gba.write_byte_internal(SIP + 0x06, 0); // maxChans: no voices
    gba.write_byte_internal(SIP + 0x0B, 7); // pcmDmaPeriod
    gba.write_half_internal(SIP + 0x10, 224); // pcmSamplesPerVBlank
    gba.write_word_internal(SIP + 0x14, 13379); // pcmFreq
    // The sound DMAs the driver programs: special timing, FIFO A (and B).
    for c in 1..=2usize {
        if c == 2 && !stereo {
            continue;
        }
        gba.dma.dmacnt_h[c].set_enable(true);
        gba.dma.dmacnt_h[c].set_start_timing(3);
        gba.dma.dmadad[c] = if c == 1 { 0x040000A0u32 } else { 0x040000A4u32 };
        gba.dma.dmasad[c] = if c == 1 { RING_A } else { RING_B };
        // the replay cursor a slot into the ring, so the latency estimate and the
        // FIFO target are a real frame's worth, as in a running game
        gba.dma.src[c] = gba.dma.dmasad[c] + 224u32;
    }
    gba.mp2k_frame_poll(); // opens the sound window
    result
}

fn lock(emu: &mut Gba) {
    emu.write_word_internal(SIP, LOCK);
}
fn unlock(emu: &mut Gba) {
    emu.write_word_internal(SIP, IDLE);
}
fn ring_store(emu: &mut Gba, off: u32) {
    emu.write_byte_internal(RING_A + off, 0);
}

/// One SoundMain pass: lock, the sequencer's channel stores, the mixer's
/// first ring store (the seed), the rest of the frame, unlock.
fn pass(emu: &mut Gba) {
    lock(emu);
    emu.write_byte_internal(SIP + 0x50 + 0x10, 0x3C); // a sequencer store
    ring_store(emu, 0);
    ring_store(emu, 1);
    unlock(emu);
}

fn passes(emu: &mut Gba) -> isize {
    emu.mp2k().dbg_hook_fires
}

/// A V-blank: pcmDmaCounter steps, and the DMA's replay cursor keeps its
/// place 100 bytes before the slot the pass fills, as it does in a game.
fn set_counter(emu: &mut Gba, cnt: isize) {
    emu.write_byte_internal(SIP + 0x04, cnt as u8); // pcmDmaCounter
    let slot = (if cnt <= 1 { 0 } else { 7 - (cnt - 1) }) % 7;
    let off = (slot * 224 - 100 + 7 * 224) % (7 * 224);
    for c in 1..=2usize {
        if emu.dma.dmacnt_h[c].enable() {
            emu.dma.src[c] = emu.dma.dmasad[c] + off as u32;
        }
    }
}

fn level(emu: &mut Gba) -> isize {
    emu.mp2k().fifo_w - emu.mp2k().fifo_r
}

/// What the APU would have played by the next pass: the FIFO back at its
/// target (no APU runs in this test).
fn drain(emu: &mut Gba) {
    let m = emu.mp2k();
    m.fifo_r = m.fifo_w - m.fifo_target;
}

/// Engaged, primed, and a few passes in so the FIFO target is steady.
fn engaged_emu() -> Box<Gba> {
    let mut result = make_emu(true);
    // A measured latency, as four DMA crossings into a running game give
    // (no DMA runs here): the FIFO target is a frame and a bit.
    result.mp2k().lat_count = 4;
    result.mp2k().lat_avg = 560.0;
    for i in 0..6 {
        set_counter(&mut result, 7 - (i % 7));
        if result.mp2k().fifo_primed {
            drain(&mut result);
        }
        pass(&mut result);
    }
    drain(&mut result);
    result.mp2k_frame_poll();
    result
}

/// `hw_latency` takes the Mp2k object out of the machine.
fn hw_lat(emu: &mut Gba) -> isize {
    let mut m = emu.mp2k.take().unwrap();
    let r = emu.hw_latency(&mut m);
    emu.mp2k = Some(m);
    r
}

/// n output samples go by: both clocks move and the FIFO plays them.
fn advance(emu: &mut Gba, n: isize) {
    emu.mp2k().apu_clock += n;
    emu.scheduler.cycles += (n * APU_SAMPLE_PERIOD) as CycleCount;
    let m = emu.mp2k();
    m.fifo_r = core::cmp::min(m.fifo_r + n, m.fifo_w);
}

/// The byte the newest watched pass stored first leaves the FIFO now.
fn hear(emu: &mut Gba) {
    let mut k: isize = -1;
    for i in 0..=3usize {
        let dc = &emu.apu.dma_channels;
        if dc.watch_addr[i] != 0u32
            && dc.watch_clock[i] < 0
            && (k < 0 || emu.mp2k_ref().watch_pass_cyc[i] > emu.mp2k_ref().watch_pass_cyc[k as usize])
        {
            k = i as isize;
        }
    }
    assert!(k >= 0 && emu.apu.dma_channels.watch_addr[k as usize] == RING_A);
    let clock = emu.mp2k().apu_clock;
    emu.apu.dma_channels.watch_clock[k as usize] = clock;
    emu.apu.dma_channels.watch_cyc[k as usize] = emu.scheduler.cycles as i64;
}

/// Engaged, and one pass's slot heard 400 samples after the pass; the
/// next pass comes a frame (548 samples) after that one, a slot later.
fn heard_emu() -> Box<Gba> {
    let mut result = engaged_emu();
    set_counter(&mut result, 3);
    drain(&mut result);
    pass(&mut result);
    advance(&mut result, 400);
    hear(&mut result);
    advance(&mut result, 148);
    set_counter(&mut result, 2);
    result
}

// 400 + the reconstruction's two DMA periods less half a sample + a frame
// (224 bytes at 13379 Hz) - the 548 samples since the pass
const PLACED: f64 = 400.0 + 2.0 * 548.625 / 224.0 - 0.5 + 224.0 * 32768.0 / 13379.0 - 548.0;

fn main() {
    let mut t = T { failures: 0 };

    println!("window");
    {
        let mut emu = make_emu(true);
        let c = emu.bus.snd_wbase == SIP && emu.bus.snd_wlen == 4;
        check(&mut t, c, "between passes the window is the ident word");
        lock(&mut emu);
        let c = emu.bus.snd_wlen > 0x350u32 + 1584u32;
        check(&mut t, c, "the lock opens it through the end of the rings");
        ring_store(&mut emu, 0);
        let c = emu.bus.snd_wlen == 4;
        check(&mut t, c, "the first ring store closes it again");
        unlock(&mut emu);
        emu.mp2k_hle = false;
        emu.step_frame();
        let c = emu.bus.snd_wlen == 0;
        check(&mut t, c, "turning the HLE off closes it");
    }

    println!("engaging");
    {
        let mut emu = make_emu(true);
        pass(&mut emu);
        let c = !emu.mp2k().engaged && passes(&mut emu) == 0;
        check(&mut t, c, "one pass does not engage (initialisation clears the buffer once)");
        pass(&mut emu);
        let c = emu.mp2k().engaged && passes(&mut emu) == 1;
        check(&mut t, c, "a second consecutive pass engages");
        emu.mp2k_frame_poll();
        pass(&mut emu);
        let c = passes(&mut emu) == 2;
        check(&mut t, c, "engaged, every pass counts");
    }

    println!("not passes");
    {
        let mut emu = make_emu(true);
        pass(&mut emu);
        lock(&mut emu);
        unlock(&mut emu);
        pass(&mut emu);
        let c = !emu.mp2k().engaged;
        check(&mut t, c, "a lock with no ring store (a song change) breaks the streak");
        pass(&mut emu);
        let c = emu.mp2k().engaged;
        check(&mut t, c, "two uninterrupted passes after it engage");
    }

    {
        let mut emu = make_emu(true);
        ring_store(&mut emu, 0);
        ring_store(&mut emu, 0);
        let c = emu.mp2k().pass_streak == 0;
        check(&mut t, c, "ring stores without the lock are not passes");
    }

    {
        let mut emu = make_emu(false);
        // Beast Shooter: mono, the sequencer keeps scratch words in the unplayed half.
        lock(&mut emu);
        emu.write_word_internal(RING_B + 400, 0x12345678u32);
        let c = emu.mp2k().armed && emu.mp2k().pass_streak == 0;
        check(&mut t, c, "a store into the half no DMA plays is not the mixer");
        ring_store(&mut emu, 0);
        let c = emu.mp2k().pass_streak == 1;
        check(&mut t, c, "the store into the played ring is");
        unlock(&mut emu);
    }

    {
        let mut emu = make_emu(true);
        emu.dma.dmasad[1] = 0x02010000u32;
        emu.dma.dmasad[2] = 0x02010630u32;
        pass(&mut emu);
        pass(&mut emu);
        let c = !emu.mp2k().engaged;
        check(&mut t, c, "a DMA playing from outside pcmBuffer (a game streaming around the engine) never engages");
    }

    {
        let mut emu = make_emu(true);
        pass(&mut emu);
        pass(&mut emu);
        lock(&mut emu);
        emu.mp2k_state_loaded();
        ring_store(&mut emu, 0);
        let c = passes(&mut emu) == 1;
        check(&mut t, c, "a state loaded inside a pass does not run it");
        emu.mp2k_frame_poll();
        let c = emu.bus.snd_wlen == 4;
        check(&mut t, c, "the next frame poll reopens the window");
        unlock(&mut emu);
        pass(&mut emu);
        let c = passes(&mut emu) == 2;
        check(&mut t, c, "the next locked pass runs");
    }

    println!("extra passes (mixer_pass)");
    {
        let mut emu = engaged_emu();
        let before = level(&mut emu);
        pass(&mut emu); // the counter did not move: the same slot again
        let c = emu.mp2k().dbg_replaced == 1;
        check(&mut t, c, "a pass that finds the counter unmoved is a replacement");
        let c = (level(&mut emu) - before).abs() <= 1;
        check(&mut t, c, "its frame takes the previous frame's place instead of adding one");
        set_counter(&mut emu, 3);
        drain(&mut emu);
        let before2 = level(&mut emu);
        pass(&mut emu);
        let c = emu.mp2k().dbg_replaced == 1 && level(&mut emu) - before2 >= 540;
        let msg = format!(
            "a pass after the counter moved adds a frame of its own (level {} -> {})",
            before2,
            level(&mut emu)
        );
        check(&mut t, c, &msg);
    }

    println!("level control (render_frame)");
    {
        let mut emu = engaged_emu();
        let target = emu.mp2k().fifo_target;
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - 2; // the FIFO ran dry: a V-blank with no pass
        }
        set_counter(&mut emu, 1); // the counter moved: a new slot
        pass(&mut emu);
        let filled = level(&mut emu) - emu.mp2k().frame_n - 2;
        let c = filled > 0 && filled % 548 == 0;
        let msg = format!(
            "a jump of half a frame or more is filled in whole frames (Santa Claus Saves the Earth; filled {}, target {})",
            filled, target
        );
        check(&mut t, c, &msg);
        let c = emu.mp2k().fifo_target == target;
        check(&mut t, c, "the target did not move meanwhile");
    }

    {
        let mut emu = engaged_emu();
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - (m.fifo_target - 120);
        }
        set_counter(&mut emu, 1); // the counter moved: a new slot
        pass(&mut emu);
        let c = level(&mut emu) - emu.mp2k().frame_n == emu.mp2k().fifo_target;
        let msg = format!(
            "a smaller jump is taken up exactly to the target ({} vs {})",
            level(&mut emu) - emu.mp2k().frame_n,
            emu.mp2k().fifo_target
        );
        check(&mut t, c, &msg);
    }

    {
        let mut emu = engaged_emu();
        let h = hw_lat(&mut emu);
        emu.mp2k().lat_hw_ref = h + 200;
        set_counter(&mut emu, 1); // the counter moved: a new slot
        pass(&mut emu);
        let c = hw_lat(&mut emu) > 0
            && emu.mp2k().lat_count == 0
            && emu.mp2k().fifo_target == core::cmp::max(hw_lat(&mut emu), 16);
        check(&mut t, c, "a DMA re-timed by more than 96 samples restarts the latency measurements (Tarzan)");
    }

    println!("slot timing (slot_timing)");

    {
        let mut emu = heard_emu();
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - (PLACED as isize + 40);
        }
        pass(&mut emu);
        let c = emu.mp2k().dbg_steps == 1 && ((level(&mut emu) - emu.mp2k().frame_n) as f64 - PLACED).abs() <= 1.0;
        let msg = format!(
            "a frame 40 samples later than its slot plays is stepped there at once (placed {}, slot {})",
            level(&mut emu) - emu.mp2k().frame_n,
            nim_float_str(PLACED)
        );
        check(&mut t, c, &msg);
    }

    {
        let mut emu = heard_emu();
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - (PLACED.round() as isize + 3);
        }
        let before = level(&mut emu);
        pass(&mut emu);
        let c = emu.mp2k().dbg_steps == 0 && level(&mut emu) - emu.mp2k().frame_n == before;
        check(&mut t, c, "one reading of a 3-sample error moves nothing (it is averaged first)");
        // The next passes, a frame apart, keep finding their frames 3 samples late
        // against the same slot heard (k frames after it).
        let mut trims = 0;
        for k in 2..=7isize {
            advance(&mut emu, 548);
            set_counter(&mut emu, 3 - k + (if 3 - k < 1 { 7 } else { 0 }));
            let slot_at = PLACED + (k - 1) as f64 * (224.0 * 32768.0 / 13379.0 - 548.0);
            let want = slot_at.round() as isize + 3;
            {
                let m = emu.mp2k();
                m.fifo_r = m.fifo_w - want;
            }
            pass(&mut emu);
            if level(&mut emu) - emu.mp2k().frame_n == want - 1 {
                trims += 1;
            }
        }
        let c = emu.mp2k().dbg_steps == 0 && trims >= 3;
        let msg =
            format!("a persisting one is trimmed a sample a frame once the average passes 0.6 ({} of 6 frames)", trims);
        check(&mut t, c, &msg);
    }

    {
        let mut emu = heard_emu();
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - (PLACED as isize + 300);
        }
        pass(&mut emu);
        let c = emu.mp2k().dbg_steps == 0;
        check(&mut t, c, "an error of half a frame or more is not stepped on one pass's word");
        advance(&mut emu, 548);
        set_counter(&mut emu, 1);
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - (PLACED as isize + 300);
        }
        pass(&mut emu);
        let c = emu.mp2k().dbg_steps == 1 && ((level(&mut emu) - emu.mp2k().frame_n) as f64 - PLACED).abs() <= 1.0;
        check(&mut t, c, "the next pass seeing it too steps it");
    }

    {
        let mut emu = engaged_emu();
        set_counter(&mut emu, 3);
        drain(&mut emu);
        pass(&mut emu);
        emu.mp2k().apu_clock += 400; // the output clock ran, the scheduler did not:
        hear(&mut emu); // heard across a pause in substitution
        advance(&mut emu, 148);
        set_counter(&mut emu, 2);
        {
            let m = emu.mp2k();
            m.fifo_r = m.fifo_w - (PLACED as isize + 40);
        }
        pass(&mut emu);
        let c = emu.mp2k().dbg_steps == 0 && !emu.mp2k().meas_valid;
        check(&mut t, c, "a slot heard across a pause in the output clock is ignored");
    }

    {
        let mut emu = heard_emu();
        lock(&mut emu);
        emu.mp2k_state_loaded();
        unlock(&mut emu);
        let c = !emu.mp2k().meas_valid && emu.apu.dma_channels.watch_addr == [0u32, 0, 0, 0];
        check(&mut t, c, "a state load forgets the slots heard and watched");
    }

    println!(
        "summary: {}",
        if t.failures == 0 { "all checks passed".to_string() } else { format!("{} check(s) FAILED", t.failures) }
    );
    if t.failures > 0 {
        std::process::exit(1);
    }
}
