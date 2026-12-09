use super::*;

// PORT: dropped when defined(gb_dma_trace), defined(gb_io_trace),
// defined(gb_phase_trace), defined(gb_if_trace) (diagnostic echoes).

knob!(SVBK_READS_WRITTEN: bool = true);

pub fn new_gb_memory(gb: &mut Gb) -> GbMemory {
    let mut result = GbMemory {
        wram_bank: 1,
        dma_position: 0xA1,
        dma: if gb.cgb_enabled { 0x00u8 } else { 0xFFu8 },
        ..Default::default()
    };
    for i in 0..8 {
        result.wram[i] = vec![0u8; 0x1000];
    }
    if GB_POWERUP_WRAM_PATTERN != 0 {
        let mut s: u32 = 0x1234_5678u32;
        for b in 0..8 {
            for j in 0..0x1000 {
                s = s ^ (s << 13);
                s = s ^ (s >> 17);
                s = s ^ (s << 5);
                result.wram[b][j] = (s & 0xFFu32) as u8;
            }
        }
    }
    result.bootrom = Vec::new();
    if gb.bootrom_path.len() > 0
        && gb.run_bios
        && std::path::Path::new(&gb.bootrom_path).is_file()
    {
        // PORT: Nim's readFile raises out of the constructor on an I/O error;
        // here that is a panic, keeping the by-value signature.
        let raw = std::fs::read(&gb.bootrom_path)
            .unwrap_or_else(|e| panic!("cannot read {}: {}", gb.bootrom_path, e));
        result.bootrom = vec![0u8; raw.len()];
        for i in 0..raw.len() {
            result.bootrom[i] = raw[i];
        }
    }
    result
}

pub fn mem_flush_deferred(gb: &mut Gb) {
    gb.memory.write_deferred = false;
    if CGB_WRITE_LATENCY_ANY {
        if gb.memory.pipe_reg != 0 {
            let preg = gb.memory.pipe_reg as isize;
            let pval = gb.memory.pipe_val;
            gb.memory.pipe_reg = 0;
            ppu_apply_pipeline_write(gb, preg, pval);
        }
    }
    if gb.memory.deferred_reg != 0 {
        let reg = gb.memory.deferred_reg as isize;
        let v = gb.memory.deferred_val;
        gb.memory.deferred_reg = 0;
        if CGB_LYC153_SRC_HOLD {
            if reg == 0xFF41 && gb.cgb_enabled {
                gb.stat_hold = STAT_LYC153_HELD;
                ppu_write_machinery(gb, reg, v);
                ppu_flush_stat_write(gb);
                gb.stat_hold = 0;
                return;
            }
        }
        ppu_write_machinery(gb, reg, v);
    }
    ppu_flush_stat_write(gb);
}

knob!(BOOT_FS_STAGE_DMG: isize = 1);
knob!(BOOT_FS_STAGE_CGB: isize = 0);

knob!(BOOT_CH1_PHASE_DMG_T: isize = 728);
knob!(BOOT_CH1_PHASE_CGB_T: isize = 1612);
knob!(BOOT_CH1_PHASE_CGB_COMPAT_T: isize = 1600);

pub const BOOT_STACK_RESIDUE_CGB: [u8; 11] =
    [0x71u8, 0x02, 0x4D, 0x01, 0xC1, 0xFF, 0x0D, 0x00, 0xD3, 0x05, 0xF9];
pub const BOOT_STACK_RESIDUE_CGB_COMPAT: [u8; 11] =
    [0x71u8, 0x02, 0x4D, 0x01, 0x00, 0xFF, 0x0D, 0x00, 0xF5, 0x05, 0xF9];
pub const BOOT_STACK_RESIDUE_DMG: [u8; 3] = [0x39u8, 0x01, 0x2E];

pub fn skip_boot_hram(gb: &mut Gb) {
    match gb.boot_model {
        bmCgbABCDE => {
            for i in 0..0x30usize {
                if 0x104 + i < gb.cartridge.rom.len() {
                    gb.memory.hram[i] = gb.cartridge.rom[0x104 + i];
                }
            }
            let residue = if gb.cgb_flag != cgbNone {
                BOOT_STACK_RESIDUE_CGB
            } else {
                BOOT_STACK_RESIDUE_CGB_COMPAT
            };
            for (i, b) in residue.iter().enumerate() {
                gb.memory.hram[0xFFF2 - 0xFF80 + i] = *b;
            }
        }
        bmDmgABC => {
            for (i, b) in BOOT_STACK_RESIDUE_DMG.iter().enumerate() {
                gb.memory.hram[0xFFFA - 0xFF80 + i] = *b;
            }
        }
        _ => {}
    }
}

// PORT: Nim overloads `skip_boot` on each component; this is the GbMemory one.
pub fn skip_boot_memory(gb: &mut Gb) {
    gb.memory.bootrom = Vec::new();
    write_byte(gb, 0xFF26, 0xF1);
    write_byte(gb, 0xFF10, 0x80);
    write_byte(gb, 0xFF11, 0xBF);
    write_byte(gb, 0xFF12, 0xF3);
    write_byte(gb, 0xFF13, 0xC1);
    write_byte(gb, 0xFF14, 0xBF);
    {
        let mut phase: isize = if gb.boot_model == bmCgbABCDE && gb.cgb_flag == cgbNone {
            BOOT_CH1_PHASE_CGB_COMPAT_T
        } else if matches!(gb.boot_model, bmCgb0 | bmCgbABCDE | bmAgb) {
            BOOT_CH1_PHASE_CGB_T
        } else {
            BOOT_CH1_PHASE_DMG_T
        };
        #[cfg(feature = "test_harness")]
        {
            let env = std::env::var("DINGBAT_BOOT_CH1_PHASE").unwrap_or_default();
            if env.len() > 0 {
                phase = env.parse::<isize>().unwrap();
            }
        }
        const STEP: isize = 252;
        phase = phase % (8 * STEP);
        let now = gb.scheduler.cycles;
        let ch = &mut gb.apu.channel1;
        ch.wave_duty_position = phase / STEP;
        ch.sample_bit = PSG_DUTY[ch.duty as usize][ch.wave_duty_position as usize];
        ch.next_step = now + (STEP - phase % STEP) as CycleCount;
        #[allow(unused_mut)]
        let mut stage: isize = if matches!(gb.boot_model, bmCgb0 | bmCgbABCDE | bmAgb) {
            BOOT_FS_STAGE_CGB
        } else {
            BOOT_FS_STAGE_DMG
        };
        #[cfg(feature = "test_harness")]
        {
            let env_stage = std::env::var("DINGBAT_BOOT_FS_STAGE").unwrap_or_default();
            if env_stage.len() > 0 {
                stage = env_stage.parse::<isize>().unwrap();
            }
        }
        gb.apu.frame_sequencer_stage = stage & 7;
        gb.apu.first_half_of_length_period = (gb.apu.frame_sequencer_stage & 1) == 1;
    }
    write_byte(gb, 0xFF16, 0x3F);
    write_byte(gb, 0xFF17, 0x00);
    write_byte(gb, 0xFF19, 0xBF);
    write_byte(gb, 0xFF1A, 0x7F);
    write_byte(gb, 0xFF1B, 0xFF);
    write_byte(gb, 0xFF1C, 0x9F);
    write_byte(gb, 0xFF1E, 0xBF);
    write_byte(gb, 0xFF20, 0xFF);
    write_byte(gb, 0xFF21, 0x00);
    write_byte(gb, 0xFF22, 0x00);
    write_byte(gb, 0xFF23, 0xBF);
    write_byte(gb, 0xFF24, 0x77);
    write_byte(gb, 0xFF25, 0xF3);
    gb.apu.channel1.current_volume = 0;
    gb.apu.channel1.vol_env_is_updating = false;
    if matches!(gb.boot_model, bmSgb | bmSgb2) {
        gb.apu.channel1.enabled = false;
    }
    write_byte(gb, 0xFF40, 0x91);
    write_byte(gb, 0xFF42, 0x00);
    write_byte(gb, 0xFF43, 0x00);
    write_byte(gb, 0xFF45, 0x00);
    write_byte(gb, 0xFF47, 0xFC);
    let cgb_silicon = matches!(gb.boot_model, bmCgb0 | bmCgbABCDE | bmAgb);
    let obp_boot = if cgb_silicon { 0x00u8 } else { 0xFFu8 };
    write_byte(gb, 0xFF48, obp_boot);
    write_byte(gb, 0xFF49, obp_boot);
    gb.memory.dma = obp_boot;
    write_byte(gb, 0xFF4A, 0x00);
    write_byte(gb, 0xFF4B, 0x00);
    if gb.cgb_enabled {
        let native_cart = gb.cgb_flag != cgbNone;
        write_byte(gb, 0xFF68, if native_cart { 0xC0 } else { 0xC8 });
        write_byte(gb, 0xFF6A, if native_cart { 0xC1 } else { 0xD0 });
    }
    if matches!(gb.boot_model, bmSgb | bmSgb2) || (cgb_silicon && gb.cgb_flag == cgbNone) {
        gb.joypad.button_keys = false;
        gb.joypad.direction_keys = false;
    }
    write_byte(gb, 0xFFFF, 0x00);
    skip_boot_hram(gb);
    mem_flush_deferred(gb);
}

#[inline(never)]
pub fn mem_land_hdma_due(gb: &mut Gb) {
    if gb.ppu.hdma_active && (gb.ppu.lcd_status & 3u8) == 0u8 {
        ppu_step_hdma(gb, true, true);
    } else {
        gb.ppu.hdma_block_due = false;
    }
}

#[inline]
pub fn mem_tick_bus(gb: &mut Gb, cycles: isize, from_cpu: bool, defer_hdma: bool) {
    if from_cpu {
        gb.memory.cycle_tick_count += cycles;
    }
    if HDMA_STEAL_LEAD_DOTS >= 0 {
        if gb.ppu.hdma_block_due
            && from_cpu
            && !defer_hdma
            && gb.ppu.cycle_counter >= gb.ppu.hdma_due_deadline
        {
            mem_land_hdma_due(gb);
        }
    }
    sched_tick(gb, cycles);
    timer_tick(gb, cycles);
    if gb.memory.requested_oam_dma || gb.memory.dma_position <= 0xA0 {
        mem_dma_tick(gb, cycles);
    }
}

#[inline(always)]
pub fn mem_mdots(mem: &GbMemory) -> isize {
    4 >> mem.ppu_mdot_shift
}

#[inline]
pub fn mem_tick_ppu(gb: &mut Gb, cycles: isize, ignore_speed: bool) {
    let ppu_cycles = if ignore_speed { cycles } else { cycles >> gb.memory.ppu_mdot_shift };
    fifo_tick(gb, ppu_cycles);
    if CGB_LYC_EDGE_DEFER && CGB_LYC_EDGE_POLL {
        if gb.memory.lyc_edge_owed {
            gb.memory.lyc_edge_owed = false;
            ppu_handle_stat_interrupt(gb);
        }
    }
}

#[inline]
pub fn mem_tick_components(gb: &mut Gb, cycles: isize, from_cpu: bool, ignore_speed: bool) {
    mem_tick_bus(gb, cycles, from_cpu, false);
    mem_tick_ppu(gb, cycles, ignore_speed);
}

#[inline(never)]
pub fn mem_tick_ppu_latched(gb: &mut Gb) {
    let reg = gb.memory.pipe_reg as isize;
    let val = gb.memory.pipe_val;
    gb.memory.pipe_reg = 0;
    let mdots = mem_mdots(&gb.memory);
    let cap = mdots - CGB_LATENCY_CAP;
    let mut done: isize = 0;
    macro_rules! run {
        ($upto:expr) => {{
            let n = core::cmp::min($upto, cap) - done;
            if n > 0 {
                mem_tick_ppu(gb, n, true);
                done += n;
            }
        }};
    }
    macro_rules! rest {
        () => {{
            let n = mdots - done;
            if n > 0 {
                mem_tick_ppu(gb, n, true);
            }
        }};
    }
    match reg {
        0xFF40 => {
            run!(CGB_LCDC_LATENCY);
            ppu_store_lcdc(gb, val);
        }
        0xFF42 => {
            run!(CGB_SCY_LATENCY);
            ppu_store_scy(gb, val);
        }
        0xFF43 => {
            run!(CGB_SCX_LATENCY);
            ppu_store_scx(gb, val);
        }
        0xFF4A => {
            run!(CGB_WY_LATENCY);
            ppu_store_wy(gb, val);
            run!(CGB_WY_LATCH_LATENCY - gb.memory.current_speed as isize);
            ppu_latch_wy(gb, val);
        }
        0xFF4B => {
            run!(CGB_WX_LATENCY);
            ppu_store_wx(gb, val);
        }
        _ => {}
    }
    rest!();
}

pub fn mem_reset_cycle_count(mem: &mut GbMemory) {
    mem.cycle_tick_count = 0;
}

pub fn mem_tick_extra(gb: &mut Gb, total_expected: isize) {
    let remaining = total_expected - gb.memory.cycle_tick_count;
    if remaining > 0 {
        mem_tick_components(gb, remaining, true, false);
    }
    mem_reset_cycle_count(&mut gb.memory);
}

#[inline]
pub fn unusable_index(gb: &mut Gb, idx: isize) -> isize {
    let a = if gb.quirks.unusable_region == urRamMasked { idx & !0x18 } else { idx };
    a - 0xFEA0
}

#[inline(never)]
pub fn read_unusable(gb: &mut Gb, idx: isize) -> u8 {
    if !cpu_oam_open(
        &gb.ppu,
        false,
        0,
        gb.quirks.oam_read_open_late,
        gb.memory.current_speed != 0,
        true,
    ) {
        return 0xFFu8;
    }
    match gb.quirks.unusable_region {
        urZero => 0x00u8,
        urNibbleEcho => {
            let nib = ((idx >> 4) & 0x0F) as u8;
            (nib << 4) | nib
        }
        urRamMasked | urRamPlain => {
            let i = unusable_index(gb, idx);
            gb.memory.unusable[i as usize]
        }
    }
}

#[inline]
pub fn write_unusable(gb: &mut Gb, idx: isize, val: u8) {
    match gb.quirks.unusable_region {
        urZero | urNibbleEcho => {}
        urRamMasked | urRamPlain => {
            let i = unusable_index(gb, idx);
            gb.memory.unusable[i as usize] = val;
        }
    }
}

pub fn read_byte(gb: &mut Gb, idx: isize) -> u8 {
    if gb.memory.bootrom.len() > 0
        && idx < gb.memory.bootrom.len() as isize
        && (idx < 0x100 || idx >= 0x200)
    {
        return gb.memory.bootrom[idx as usize];
    }
    match idx {
        0x0000..=0x3FFF => mbc_read_rom_lo(&mut gb.cartridge, idx),
        0x4000..=0x7FFF => mbc_read_rom_hi(&mut gb.cartridge, idx),
        0x8000..=0x9FFF => ppu_read(gb, idx),
        0xA000..=0xBFFF => mbc_read(&mut gb.cartridge, idx),
        0xC000..=0xCFFF => gb.memory.wram[0][(idx - 0xC000) as usize],
        0xD000..=0xDFFF => gb.memory.wram[gb.memory.wram_bank as usize][(idx - 0xD000) as usize],
        0xE000..=0xFDFF => read_byte(gb, idx - 0x2000),
        0xFE00..=0xFE9F => ppu_read(gb, idx),
        0xFEA0..=0xFEFF => read_unusable(gb, idx),
        0xFF00 => joypad_read(gb),
        0xFF01..=0xFF02 => serial_read(gb, idx),
        0xFF04..=0xFF07 => timer_read(&gb.timer, idx),
        0xFF0F => irq_read(&gb.interrupts, idx),
        0xFF10..=0xFF3F => apu_read(gb, idx),
        0xFF46 => gb.memory.dma,
        0xFF40..=0xFF45 | 0xFF47..=0xFF4B => ppu_read(gb, idx),
        0xFF4D => {
            if gb.cgb_ext_io {
                0x7Eu8
                    | (gb.memory.current_speed << 7)
                    | (if gb.memory.requested_speed_switch { 1u8 } else { 0u8 })
            } else {
                0xFFu8
            }
        }
        0xFF4F => ppu_read(gb, idx),
        0xFF51..=0xFF55 => ppu_read(gb, idx),
        0xFF68..=0xFF6B => ppu_read(gb, idx),
        0xFF56 => {
            if gb.cgb_ext_io { (gb.memory.rp & 0xC1u8) | 0x3Eu8 } else { 0xFFu8 }
        }
        0xFF70 => {
            if gb.cgb_ext_io {
                0xF8u8 | (if SVBK_READS_WRITTEN { gb.memory.svbk } else { gb.memory.wram_bank })
            } else {
                0xFFu8
            }
        }
        0xFF6C => {
            if gb.cgb_ext_io { 0xFEu8 | gb.memory.opri } else { 0xFFu8 }
        }
        0xFF72 => {
            if gb.cgb_enabled { gb.memory.ff72 } else { 0xFFu8 }
        }
        0xFF73 => {
            if gb.cgb_enabled { gb.memory.ff73 } else { 0xFFu8 }
        }
        0xFF74 => {
            if gb.cgb_ext_io { gb.memory.ff74 } else { 0xFFu8 }
        }
        0xFF75 => {
            if gb.cgb_enabled { gb.memory.ff75 | 0x8Fu8 } else { 0xFFu8 }
        }
        0xFF76 => {
            if gb.cgb_enabled {
                apu_catchup_all(gb);
                apu_env_late_due(gb);
                let mut lo = sq_dac_input(&gb.apu.channel1);
                let mut hi = sq_dac_input(&gb.apu.channel2);
                if gb.quirks.pcm_read_edge_zero {
                    if sq_pcm_edge_zero(gb, Ch1) {
                        lo = 0;
                    }
                    if PCM12_CH2_EDGE_ZERO {
                        if sq_pcm_edge_zero(gb, Ch2) {
                            hi = 0;
                        }
                    }
                }
                lo | (hi << 4)
            } else {
                0xFFu8
            }
        }
        0xFF77 => {
            if gb.cgb_enabled {
                apu_catchup_all(gb);
                apu_env_late_due(gb);
                ch3_dac_input(&gb.apu.channel3) | (ch4_dac_input(&gb.apu.channel4) << 4)
            } else {
                0xFFu8
            }
        }
        0xFF80..=0xFFFE => gb.memory.hram[(idx - 0xFF80) as usize],
        0xFFFF => irq_read(&gb.interrupts, idx),
        _ => 0xFFu8,
    }
}

#[inline]
pub fn console_is_cgb(gb: &mut Gb) -> bool {
    matches!(gb.boot_model, bmCgb0 | bmCgbABCDE | bmAgb)
}

#[inline]
pub fn dma_bus_of(gb: &mut Gb, idx: isize) -> u8 {
    match idx {
        0x0000..=0x7FFF | 0xA000..=0xBFFF => dbExternal as u8,
        0x8000..=0x9FFF => dbVideo as u8,
        0xC000..=0xFDFF => {
            if console_is_cgb(gb) { dbWram as u8 } else { dbExternal as u8 }
        }
        _ => dbNone as u8,
    }
}

pub const DriveTristate: u8 = 0u8;
pub const DriveSource: u8 = 1u8;
pub const DriveZero: u8 = 2u8;
pub const DriveIsolated: u8 = 3u8;

#[inline]
pub fn dma_drive_of(gb: &mut Gb, idx: isize) -> u8 {
    match idx {
        0x8000..=0x9FFF => {
            if console_is_cgb(gb) { DriveZero } else { DriveTristate }
        }
        0xC000..=0xFDFF => {
            if console_is_cgb(gb) { DriveIsolated } else { DriveSource }
        }
        _ => DriveTristate,
    }
}

#[inline]
pub fn mem_read_open(gb: &mut Gb, idx: isize) -> u8 {
    if (idx & 0xE000) == 0x8000 {
        if HDMA_VISIBLE_DOTS != 0 {
            if gb.ppu.hdma_bytes_held {
                ppu_land_hdma_if_due(gb);
            }
        }
        if !cpu_vram_open(&gb.ppu, false, gb.cgb_enabled, gb.memory.current_speed != 0) {
            return 0xFFu8;
        }
    }
    read_byte(gb, idx)
}

knob!(OAMDMA_WRAM_A12: isize = 1);

#[inline]
pub fn dma_wram_addr(gb: &mut Gb, idx: isize) -> isize {
    if OAMDMA_WRAM_A12 != 0 {
        if idx >= 0xC000
            && idx <= 0xFDFF
            && gb.memory.dma_bus == dbExternal as u8
            && console_is_cgb(gb)
        {
            let folded = if idx >= 0xE000 { idx - 0x2000 } else { idx };
            let a12 = (gb.memory.current_dma_source as isize >> 12) & 1;
            return (folded & !0x1000) | (a12 << 12);
        }
    }
    idx
}

#[inline(never)]
pub fn mem_read_busy(gb: &mut Gb, idx: isize) -> u8 {
    if idx >= 0xFE00 && idx <= 0xFEFF {
        return 0xFFu8;
    }
    if dma_bus_of(gb, idx) == gb.memory.dma_bus {
        if gb.memory.dma_drive == DriveZero {
            let addr = 0xFE00 + gb.memory.dma_position - 1;
            ppu_write(gb, addr, 0u8);
        }
        return gb.memory.dma_latch;
    }
    let addr = dma_wram_addr(gb, idx);
    mem_read_open(gb, addr)
}

// PORT: Nim defines this only when IF_READ_SAMPLE_T < 4.
#[inline(never)]
pub fn mem_tick_if_read(gb: &mut Gb) {
    if IF_READ_SAMPLE_T < 0 {
        irq_latch_mcycle(&mut gb.interrupts);
        mem_tick_components(gb, 4, true, false);
    } else {
        mem_tick_bus(gb, 4, true, false);
        let dots = mem_mdots(&gb.memory);
        let mut head = core::cmp::min(dots, IF_READ_SAMPLE_T >> gb.memory.current_speed);
        if IF_READ_M2_144_TIE_DS != 0 {
            if gb.memory.current_speed != 0
                && gb.ppu.ly == 143u8
                && gb.ppu.cycle_counter == M2_144_EARLY_DOT_DS as i32
            {
                head = 1;
            }
        }
        if head <= 0 {
            irq_latch_mcycle(&mut gb.interrupts);
            mem_tick_ppu(gb, dots, true);
        } else {
            mem_tick_ppu(gb, head, true);
            let head_rm = gb.ppu.read_mode;
            irq_latch_mcycle(&mut gb.interrupts);
            if dots > head {
                mem_tick_ppu(gb, dots - head, true);
                gb.ppu.read_mode = head_rm | (gb.ppu.read_mode & LY_JUST_CHANGED);
            }
        }
    }
    if SERIAL_CPU_SAMPLE_T < 4 {
        serial_if_latch_fixup(gb);
    }
}

#[inline]
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn mem_read(gb: &mut Gb, idx: isize) -> u8 {
    #[cfg(feature = "cpu_testbus")]
    {
        mem_tick_components(gb, 4, true, false);
        return gb_testbus_read.with(|h| h.get()).unwrap()(gb, idx);
    }
    if IF_READ_SAMPLE_T < 4 {
        if idx == 0xFF0F {
            mem_tick_if_read(gb);
        } else {
            mem_tick_components(gb, 4, true, false);
        }
    } else {
        mem_tick_components(gb, 4, true, false);
    }
    if gb.memory.dma_busy {
        return mem_read_busy(gb, idx);
    }
    mem_read_open(gb, idx)
}

#[inline(never)]
pub fn mem_read_oam_bug(gb: &mut Gb, idx: isize) {
    if !gb.memory.dma_busy {
        oam_bug_access(gb, obRead, idx as u16, 0);
    }
}

#[inline]
pub fn mem_read_data(gb: &mut Gb, idx: isize) -> u8 {
    #[cfg(not(feature = "cpu_testbus"))]
    if (idx & 0xFF00) == 0xFE00 {
        mem_read_oam_bug(gb, idx);
    }
    mem_read(gb, idx)
}

pub fn mem_dma_classify(gb: &mut Gb) {
    let raw_src = gb.memory.current_dma_source as isize;
    if raw_src >= 0xE000 && console_is_cgb(gb) {
        gb.memory.dma_bus = dbExternal as u8;
        gb.memory.dma_drive = DriveTristate;
        gb.memory.dma_openbus = true;
    } else {
        let mut bus_src = raw_src;
        if bus_src >= 0xE000 {
            bus_src = bus_src & !0x2000;
        }
        gb.memory.dma_bus = dma_bus_of(gb, bus_src);
        gb.memory.dma_drive = dma_drive_of(gb, bus_src);
        gb.memory.dma_openbus = false;
    }
}

pub fn mem_dma_transfer(mem: &mut GbMemory, source: u8) {
    mem.dma = source;
    mem.requested_oam_dma = true;
    mem.next_dma_counter = 0;
}

pub fn write_byte(gb: &mut Gb, idx: isize, val: u8) {
    gb.memory.write_count += 1;
    if (idx >= 0x8000 && idx < 0xA000) || (idx >= 0xFE00 && idx < 0xFF80) {
        fifo_sync(gb);
    }
    if idx == 0xFF50 && (val & 1) != 0 {
        gb.memory.bootrom = Vec::new();
        gb_sync_cgb_native(gb);
        if !gb.cgb_ext_io {
            gb.ppu.vram_bank = 0;
        }
    }
    match idx {
        0x0000..=0x7FFF => {
            mbc_write(gb, idx, val);
            mbc_sync_rom_map(&mut gb.cartridge);
        }
        0x8000..=0x9FFF => ppu_write(gb, idx, val),
        0xA000..=0xBFFF => mbc_write(gb, idx, val),
        0xC000..=0xCFFF => gb.memory.wram[0][(idx - 0xC000) as usize] = val,
        0xD000..=0xDFFF => {
            let bank = gb.memory.wram_bank as usize;
            gb.memory.wram[bank][(idx - 0xD000) as usize] = val;
        }
        0xE000..=0xFDFF => write_byte(gb, idx - 0x2000, val),
        0xFE00..=0xFE9F => ppu_write(gb, idx, val),
        0xFEA0..=0xFEFF => write_unusable(gb, idx, val),
        0xFF00 => joypad_write(gb, val),
        0xFF01..=0xFF02 => serial_write(gb, idx, val),
        0xFF04..=0xFF07 => timer_write(gb, idx, val),
        0xFF0F => {
            irq_write(&mut gb.interrupts, idx, val);
            if SERIAL_CPU_SAMPLE_T < 4 {
                serial_if_write_fixup(gb);
            }
        }
        0xFF10..=0xFF3F => apu_write(gb, idx, val),
        0xFF46 => {
            if OAMDMA_RESTART_HANDOVER != 0 {
                if gb.memory.dma_busy {
                    let old_src = gb.memory.current_dma_source;
                    let old_open = gb.memory.dma_openbus;
                    gb.memory.current_dma_source = (val as u16) << 8;
                    mem_dma_classify(gb);
                    gb.memory.current_dma_source = old_src;
                    gb.memory.dma_openbus = old_open;
                }
            }
            mem_dma_transfer(&mut gb.memory, val);
        }
        0xFF40..=0xFF45 | 0xFF47..=0xFF4B => {
            if CGB_LYC_CMP_LATCH {
                if gb.lyc_land_left >= 0 {
                    lyc_stop_release(gb);
                }
                ppu_write(gb, idx, val);
                if gb.lyc_land_left >= 0 {
                    lyc_stop_arm(gb);
                }
            } else {
                ppu_write(gb, idx, val);
            }
        }
        0xFF4D => {
            if gb.cgb_ext_io {
                gb.memory.requested_speed_switch = (val & 0x1) != 0;
            }
        }
        0xFF4F => ppu_write(gb, idx, val),
        0xFF51..=0xFF55 => ppu_write(gb, idx, val),
        0xFF68..=0xFF6B => ppu_write(gb, idx, val),
        0xFF56 => {
            if gb.cgb_ext_io {
                gb.memory.rp = val & 0xC1;
            }
        }
        0xFF70 => {
            if gb.cgb_ext_io {
                gb.memory.svbk = val & 0x7;
                gb.memory.wram_bank = if gb.memory.svbk == 0 { 1u8 } else { gb.memory.svbk };
            }
        }
        0xFF6C => {
            if gb.cgb_ext_io {
                gb.memory.opri = val & 0x01;
            }
        }
        0xFF72 => gb.memory.ff72 = val,
        0xFF73 => gb.memory.ff73 = val,
        0xFF74 => {
            if gb.cgb_ext_io {
                gb.memory.ff74 = val;
            }
        }
        0xFF75 => gb.memory.ff75 = val | 0x8F,
        0xFF80..=0xFFFE => gb.memory.hram[(idx - 0xFF80) as usize] = val,
        0xFFFF => irq_write(&mut gb.interrupts, idx, val),
        _ => {}
    }
}

#[inline]
pub fn mem_write_open(gb: &mut Gb, idx: isize, val: u8, sampled_late: bool) {
    if (idx & 0xE000) == 0x8000 {
        if HDMA_VISIBLE_DOTS != 0 {
            if gb.ppu.hdma_bytes_held {
                ppu_land_hdma_if_due(gb);
            }
        }
        if !cpu_vram_open(&gb.ppu, true, gb.cgb_enabled, gb.memory.current_speed != 0u8) {
            return;
        }
    } else if idx >= 0xFE00 && idx <= 0xFE9F {
        if !cpu_oam_open(
            &gb.ppu,
            true,
            if sampled_late { 0i32 } else { (4 >> gb.memory.current_speed) as i32 },
            false,
            gb.memory.current_speed != 0u8,
            gb.cgb_enabled,
        ) {
            return;
        }
    }
    write_byte(gb, idx, val);
}

#[inline(never)]
pub fn mem_write_busy(gb: &mut Gb, idx: isize, val: u8) {
    if idx >= 0xFE00 && idx <= 0xFEFF {
        return;
    }
    if dma_bus_of(gb, idx) == gb.memory.dma_bus {
        if gb.memory.dma_drive != DriveIsolated {
            let driven = match gb.memory.dma_drive {
                DriveSource => val & gb.memory.dma_latch,
                DriveZero => 0u8,
                _ => val,
            };
            gb.memory.dma_latch = driven;
            let addr = 0xFE00 + gb.memory.dma_position - 1;
            ppu_write(gb, addr, driven);
        }
        return;
    }
    let addr = dma_wram_addr(gb, idx);
    mem_write_open(gb, addr, val, false);
}

#[inline(never)]
pub fn mem_write_tail(gb: &mut Gb) {
    if CGB_WRITE_LATENCY_ANY {
        if gb.memory.pipe_reg != 0 {
            mem_tick_ppu_latched(gb);
        } else {
            mem_tick_ppu(gb, 4, false);
        }
    } else {
        mem_tick_ppu(gb, 4, false);
    }
    mem_flush_deferred(gb);
}

knob!(IF_WRITE_LAND_DOTS: isize = 1);
knob!(IF_WRITE_LAND_DOTS_DS: isize = 1);
knob!(VRAM_WRITE_M3_END_DOTS: isize = 3);
knob!(VRAM_WRITE_M3_END_DOTS_DS: isize = 0);

#[inline(never)]
pub fn mem_write_vram_m3(gb: &mut Gb, idx: isize, val: u8) {
    let dots = mem_mdots(&gb.memory);
    let pre = core::cmp::min(
        dots,
        if gb.memory.current_speed != 0u8 { VRAM_WRITE_M3_END_DOTS_DS } else { VRAM_WRITE_M3_END_DOTS },
    );
    if pre > 0 {
        mem_tick_ppu(gb, pre, true);
    }
    mem_write_open(gb, idx, val, false);
    if dots - pre > 0 {
        mem_tick_ppu(gb, dots - pre, true);
    }
    if gb.memory.write_deferred {
        mem_flush_deferred(gb);
    }
}

#[inline]
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn mem_write(gb: &mut Gb, idx: isize, val: u8) {
    #[cfg(feature = "cpu_testbus")]
    {
        mem_tick_components(gb, 4, true, false);
        gb_testbus_write.with(|h| h.get()).unwrap()(gb, idx, val);
        return;
    }
    if HDMA_STEAL_LEAD_DOTS >= 0 {
        mem_tick_bus(gb, 4, true, HDMA_WRITE_DEFER_LO <= idx && idx <= HDMA_WRITE_DEFER_HI);
    } else {
        mem_tick_bus(gb, 4, true, false);
    }
    if gb.memory.dma_busy {
        mem_write_busy(gb, idx, val);
    } else if idx >= 0xFE00 && idx <= 0xFEFF {
        oam_bug_access(gb, obWrite, idx as u16, val);
        if OAM_WRITE_SAMPLE_END != 0 && idx <= 0xFE9F {
            mem_tick_ppu(gb, 4, false);
            mem_write_open(gb, idx, val, true);
            if gb.memory.write_deferred {
                mem_flush_deferred(gb);
            }
            return;
        }
        mem_write_open(gb, idx, val, false);
    } else if IF_WRITE_LAND_DOTS != 0 && idx == 0xFF0F {
        let dots = mem_mdots(&gb.memory);
        let pre = core::cmp::min(
            dots,
            if gb.memory.current_speed != 0u8 {
                IF_WRITE_LAND_DOTS_DS
            } else {
                core::cmp::min(IF_WRITE_LAND_DOTS, dots - 1)
            },
        );
        if pre > 0 {
            mem_tick_ppu(gb, pre, true);
        }
        mem_write_open(gb, idx, val, false);
        mem_tick_ppu(gb, dots - pre, true);
        if gb.memory.write_deferred {
            mem_flush_deferred(gb);
        }
        return;
    } else if VRAM_WRITE_M3_END_DOTS != 0
        && (idx & 0xE000) == 0x8000
        && (gb.ppu.lcd_status & 3u8) == 3u8
    {
        mem_write_vram_m3(gb, idx, val);
        return;
    } else {
        mem_write_open(gb, idx, val, false);
    }
    if HDMA_STEAL_LEAD_DOTS >= 0 {
        if gb.ppu.hdma_block_due
            && HDMA_WRITE_DEFER_LO <= idx
            && idx <= HDMA_WRITE_DEFER_HI
            && gb.ppu.cycle_counter >= gb.ppu.hdma_due_deadline
        {
            mem_land_hdma_due(gb);
        }
    }
    if gb.memory.write_deferred {
        mem_write_tail(gb);
    } else {
        mem_tick_ppu(gb, 4, false);
    }
}

#[inline(never)]
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn mem_write_head(gb: &mut Gb, idx: isize, val: u8, head_t: isize) -> isize {
    #[cfg(feature = "cpu_testbus")]
    {
        mem_tick_components(gb, 4, true, false);
        gb_testbus_write.with(|h| h.get()).unwrap()(gb, idx, val);
        return 0;
    }
    mem_tick_bus(gb, 4, true, false);
    if gb.memory.dma_busy {
        mem_write_busy(gb, idx, val);
    } else if idx >= 0xFE00 && idx <= 0xFEFF {
        oam_bug_access(gb, obWrite, idx as u16, val);
        if OAM_WRITE_SAMPLE_END != 0 && idx <= 0xFE9F {
            mem_tick_ppu(gb, 4, false);
            mem_write_open(gb, idx, val, true);
            if gb.memory.write_deferred {
                mem_flush_deferred(gb);
            }
            return 0;
        }
        mem_write_open(gb, idx, val, false);
    } else {
        mem_write_open(gb, idx, val, false);
    }
    if gb.memory.write_deferred {
        mem_write_tail(gb);
        return 0;
    }
    let dots = mem_mdots(&gb.memory);
    let head = (head_t >> gb.memory.current_speed).clamp(0, dots);
    if head > 0 {
        mem_tick_ppu(gb, head, true);
    }
    dots - head
}

#[inline]
pub fn mem_write_rest(gb: &mut Gb, rest: isize) {
    if rest > 0 {
        mem_tick_ppu(gb, rest, true);
    }
}

pub fn mem_read_word(gb: &mut Gb, idx: isize) -> u16 {
    (mem_read(gb, idx) as u16) | ((mem_read(gb, (idx + 1) & 0xFFFF) as u16) << 8)
}

pub fn mem_write_word(gb: &mut Gb, idx: isize, val: u16) {
    mem_write(gb, idx, (val & 0xFF) as u8);
    mem_write(gb, (idx + 1) & 0xFFFF, (val >> 8) as u8);
}

pub fn mem_vdma_bus_capture(gb: &mut Gb, src_lo: u8, val: u8) {
    if gb.memory.dma_position <= 0xA0 && src_lo < 0xA0u8 {
        gb.memory.dma_latch = val;
        write_byte(gb, 0xFE00 + src_lo as isize, val);
    }
}

#[inline(never)]
pub fn mem_dma_release_frozen(gb: &mut Gb) {
    if OAMDMA_FROZEN_RELEASE != 0 {
        if gb.memory.dma_position == 0xA0 {
            gb.memory.dma_position += 1;
            if OAM_SCAN_DMA_LOCK != 0 {
                if gb.memory.dma_busy {
                    fifo_oam_lock_change(gb, false);
                }
            }
            gb.memory.dma_busy = false;
        }
    }
}

pub fn mem_dma_tick(gb: &mut Gb, cycles: isize) {
    if !gb.memory.requested_oam_dma && gb.memory.dma_position > 0xA0 {
        return;
    }
    // PORT: Nim shadows `cycles` inside `when OAMDMA_HALT_PAUSE != 0`; `when`
    // opens no scope, so the loop below sees the shadow either way.
    let mut cycles = cycles;
    if OAMDMA_HALT_PAUSE != 0 {
        if gb.cpu.halted {
            if VDMA_OAM_BUS_CAPTURE == 0 || !gb.memory.vdma_bus_hold {
                if OAMDMA_HALT_GRACE != 0 {
                    if !gb.memory.dma_was_halted && gb.dma_halt_grace < OAMDMA_HALT_GRACE as u8 {
                        gb.dma_halt_grace += 1;
                    } else {
                        gb.memory.dma_was_halted = true;
                        mem_dma_release_frozen(gb);
                        return;
                    }
                } else {
                    gb.memory.dma_was_halted = true;
                    mem_dma_release_frozen(gb);
                    return;
                }
            }
        } else if gb.memory.dma_was_halted {
            gb.memory.dma_was_halted = false;
            if OAMDMA_HALT_GRACE != 0 {
                gb.dma_halt_grace = 0;
            }
            if OAMDMA_HALT_PAUSE == 1 {
                cycles += OAMDMA_WAKE_EXTRA;
            }
        } else {
            if OAMDMA_HALT_GRACE != 0 {
                gb.dma_halt_grace = 0;
            }
            if OAMDMA_HALT_PAUSE == 3 {
                return;
            }
        }
    }
    for _ in 0..cycles {
        if gb.memory.requested_oam_dma {
            gb.memory.next_dma_counter += 1;
            let start: isize = if CGB_OAM_DMA_START_T != 8 {
                if console_is_cgb(gb) { CGB_OAM_DMA_START_T } else { 8 }
            } else {
                8
            };
            if gb.memory.next_dma_counter as isize == start {
                if OAM_SCAN_DMA_LOCK != 0 {
                    fifo_oam_lock_change(gb, true);
                }
                gb.memory.requested_oam_dma = false;
                gb.memory.current_dma_source = (gb.memory.dma as u16) << 8;
                gb.memory.dma_position = 0;
                gb.memory.internal_dma_timer = 0;
                gb.memory.dma_busy = false;
                mem_dma_classify(gb);
            }
        }
        if gb.memory.dma_position <= 0xA0 {
            if (gb.memory.internal_dma_timer & 3) == 0 {
                if gb.memory.dma_position < 0xA0 {
                    if VDMA_OAM_BUS_CAPTURE == 0 || !gb.memory.vdma_bus_hold {
                        if gb.memory.dma_openbus {
                            gb.memory.dma_latch = 0xFFu8;
                        } else {
                            let mut src =
                                gb.memory.current_dma_source as isize + gb.memory.dma_position;
                            if src >= 0xE000 {
                                src = src & !0x2000;
                            }
                            gb.memory.dma_latch = read_byte(gb, src);
                        }
                        let addr = 0xFE00 + gb.memory.dma_position;
                        let latch = gb.memory.dma_latch;
                        write_byte(gb, addr, latch);
                    }
                }
                gb.memory.dma_position += 1;
                if OAM_SCAN_DMA_LOCK != 0 {
                    if gb.memory.dma_position > 0xA0 && gb.memory.dma_busy {
                        fifo_oam_lock_change(gb, false);
                    }
                }
                gb.memory.dma_busy = gb.memory.dma_position <= 0xA0;
            }
            gb.memory.internal_dma_timer += 1;
        }
    }
}

knob!(SPEED_SWITCH_FREEZES_OAM_DMA: isize = 1);
knob!(SPEED_SWITCH_OAM_DMA_HANDBACK_T: isize = 4);

knob!(SPEED_SWITCH_STALL_CPU: isize = 131072);

knob!(SPEED_SWITCH_PPU_EXTRA_DOTS: isize = 12 - 4 * CGB_HALT_PPU_LEAD);

pub const SS_EXTRA_SINGLE_SAME: isize = -9999;

knob!(SPEED_SWITCH_PPU_EXTRA_DOTS_SINGLE: isize =
    if CGB_HALT_PPU_LEAD != 0 { 3 } else { SS_EXTRA_SINGLE_SAME });

knob!(SPEED_SWITCH_STALL_RUNS_CPU_CLOCK: isize = 1);

#[inline]
pub fn spsw_extra_dots(mem: &GbMemory) -> isize {
    const EXTRA_SINGLE: isize = if SPEED_SWITCH_PPU_EXTRA_DOTS_SINGLE != SS_EXTRA_SINGLE_SAME {
        SPEED_SWITCH_PPU_EXTRA_DOTS_SINGLE
    } else {
        SPEED_SWITCH_PPU_EXTRA_DOTS
    };
    if mem.current_speed == 1 { SPEED_SWITCH_PPU_EXTRA_DOTS } else { EXTRA_SINGLE }
}

pub fn mem_tick_stalled(gb: &mut Gb, cycles: isize, first_chunk: bool, ppu_hold: isize) {
    sched_tick(gb, cycles);
    if SPEED_SWITCH_STALL_RUNS_CPU_CLOCK != 0 {
        timer_tick(gb, cycles);
        if SPEED_SWITCH_FREEZES_OAM_DMA == 0 {
            mem_dma_tick(gb, cycles);
        } else if SPEED_SWITCH_OAM_DMA_HANDBACK_T != 0 {
            if first_chunk {
                mem_dma_tick(gb, SPEED_SWITCH_OAM_DMA_HANDBACK_T);
                if !gb.memory.requested_oam_dma {
                    mem_dma_release_frozen(gb);
                }
            }
        }
    }
    let extra = if first_chunk { spsw_extra_dots(&gb.memory) } else { 0 };
    let ppu_cycles = (cycles >> gb.memory.current_speed) + extra - ppu_hold;
    fifo_tick(gb, ppu_cycles);
    if first_chunk {
        let dots = if gb.memory.current_speed == 1 {
            APU_SPSW_EXTRA_DOTS as isize
        } else {
            APU_SPSW_EXTRA_DOTS_SINGLE as isize
        };
        apu_stall_extra(gb, dots);
        apu_spsw_rephase(gb);
    }
    if CGB_LYC_EDGE_DEFER && CGB_LYC_EDGE_POLL {
        if gb.memory.lyc_edge_owed {
            gb.memory.lyc_edge_owed = false;
            ppu_handle_stat_interrupt(gb);
        }
    }
}

knob!(SPEED_SWITCH_STALL_ENDS_ON_IRQ: isize = 1);
knob!(SPEED_SWITCH_HALT_PPU_LEAD: isize = 1);
knob!(SPEED_SWITCH_ENTRY_IRQ_CHECK: isize = 1);

pub fn mem_stall_until_irq(gb: &mut Gb, stall_cycles: isize, ppu_debt: &mut isize) -> isize {
    const STEP: isize = 4;
    let irq = &gb.interrupts;
    if !(irq.vblank_enabled
        || irq.lcd_stat_enabled
        || irq.timer_enabled
        || irq.serial_enabled
        || irq.joypad_enabled)
    {
        mem_tick_stalled(gb, stall_cycles, true, 0);
        return stall_cycles;
    }
    let hold: isize = if SPEED_SWITCH_HALT_PPU_LEAD != 0 {
        CGB_HALT_PPU_LEAD_DOTS >> gb.memory.current_speed
    } else {
        0
    };
    let mut pre: isize = 0;
    if SPEED_SWITCH_ENTRY_IRQ_CHECK != 0 {
        pre = core::cmp::max(0, spsw_extra_dots(&gb.memory) - hold);
        if pre > 0 {
            fifo_tick(gb, pre);
        }
        if interrupt_ready(&gb.interrupts) {
            let short = core::cmp::min(0, spsw_extra_dots(&gb.memory) - hold - pre);
            mem_tick_stalled(gb, 0, true, hold + pre + short);
            *ppu_debt = hold + short;
            return 0;
        }
    }
    let mut done: isize = 0;
    while done < stall_cycles {
        let n = core::cmp::min(STEP, stall_cycles - done);
        let first = done == 0;
        mem_tick_stalled(gb, n, first, if first { hold + pre } else { 0 });
        done += n;
        if interrupt_ready(&gb.interrupts) {
            if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 {
                if !halt_serial_tail_blind(gb) {
                    break;
                }
            } else {
                break;
            }
        }
    }
    *ppu_debt = hold;
    done
}

knob!(STOP_EXIT_RESTART: isize = 1);

pub fn stop_mode_exit(gb: &mut Gb) {
    if STOP_EXIT_RESTART != 0 {
        let hdma_live = gb.ppu.hdma_active;
        if hdma_live {
            gb.hdma_switch_stall = true;
        }
        let dots = 4 >> gb.memory.current_speed;
        fifo_tick(gb, dots);
        mem_tick_stalled(gb, SPEED_SWITCH_STALL_CPU, false, 0);
        if hdma_live {
            gb.hdma_switch_stall = false;
            ppu_hdma_wake(gb, 0i32);
        }
        gb.wl_mark = gb.scheduler.cycles;
    }
}

knob!(STOP_RTC_RUNS: isize = 1);

pub fn mem_tick_stopped(gb: &mut Gb) {
    gb.ppu.dots_since_frame += (4 >> gb.memory.current_speed) as i32;
    if gb.ppu.dots_since_frame >= DOTS_PER_FRAME as i32 {
        gb.ppu.dots_since_frame = 0;
        gb.ppu.frame = true;
    }
    if STOP_RTC_RUNS != 0 {
        let due = gb.scheduler.pending_at(etRtcSecond);
        if due != CycleCount::MAX {
            if due <= gb.scheduler.cycles + 4 {
                gb.scheduler.clear(etRtcSecond);
                if matches!(gb.cartridge.kind, MbcKind::Mbc3(_)) {
                    rtc_tick(gb);
                } else if matches!(gb.cartridge.kind, MbcKind::Huc3(_)) {
                    huc3_rtc_tick(gb);
                } else if matches!(gb.cartridge.kind, MbcKind::Tama5(_)) {
                    tama5_rtc_tick(gb);
                }
            } else {
                let now = gb.scheduler.cycles;
                gb.scheduler.advance_pending(etRtcSecond, now, 4);
            }
        }
    }
    #[cfg(feature = "test_harness")]
    {
        if let Some(f) = gb_harness_input.with(|c| c.get()) {
            f(gb, true);
        }
    }
}

pub fn stop_panel(gb: &mut Gb) {
    if !lcd_enabled(&gb.ppu) || !gb.cgb_enabled {
        ppu_blank_frame(gb);
    } else if mode_flag(&gb.ppu) != 3 {
        for i in 0..gb.ppu.framebuffer.len() {
            gb.ppu.framebuffer[i] = 0u16;
        }
        gb.ppu.panel_blank = false;
        gb.ppu.frame = true;
        gb.ppu.dots_since_frame = 0;
    }
}

knob!(SPEED_SWITCH_IME0_LEAF_HOLD_T: isize = 8);

knob!(STOP_MODE_OPERAND_MCYCLE: isize = 1);

pub fn stop_instr(gb: &mut Gb) -> bool {
    fifo_sync(gb);
    gb.wl_mark = gb.scheduler.cycles;
    let button_held = joypad_lines(&gb.joypad) != 0x0Fu8;
    let irq_pending = interrupt_ready(&gb.interrupts);
    let result = !irq_pending;

    if button_held {
        if !irq_pending {
            gb.cpu.halted = true;
        }
        return result;
    }

    if gb.memory.requested_speed_switch && gb.cgb_enabled {
        gb.memory.requested_speed_switch = false;
        if HDMA_SPEEDSWITCH_KILL_W != 0 && HDMA_HALT_REQ == 0 {
            if gb.ppu.hdma_active {
                gb.ppu.hdma_kill_from = gb.ppu.cycle_counter;
            }
        }
        timer_speed_switch_div_reset(gb);
        let old_speed = gb.memory.current_speed;
        gb.memory.current_speed = gb.memory.current_speed ^ 1;
        gb.memory.ppu_mdot_shift = gb.memory.current_speed as isize;
        let new_speed = gb.memory.current_speed;
        apu_rescale_speed(gb, old_speed, new_speed);
        gb.scheduler.set_speed(new_speed);
        gb.scheduler.clear(etAPUFrameSeq);
        let phase = apu_div_phase(gb);
        gb.scheduler.schedule(phase, etAPUFrameSeq);
        if SPEED_SWITCH_IRQ_LEAF_HOLD_T != 0 {
            if irq_pending {
                let hold: isize = if !gb.cpu.ime {
                    SPEED_SWITCH_IME0_LEAF_HOLD_T
                } else if gb.quirks.spsw_irq_leaf_hold_short {
                    SPEED_SWITCH_IRQ_LEAF_HOLD_T / 2
                } else {
                    SPEED_SWITCH_IRQ_LEAF_HOLD_T
                };
                gb.timer.hold_t = hold;
                if SPEED_SWITCH_LEAF_PPU != 0 {
                    if hold > 0 && (!gb.cpu.ime || SPEED_SWITCH_LEAF_PPU_IME1 != 0) {
                        let extra = spsw_extra_dots(&gb.memory);
                        fifo_tick(gb, extra);
                        gb.memory.ppu_mdot_shift = PPU_SIT_OUT;
                    }
                }
            }
        }
        if !irq_pending {
            const STALL_CYCLES: isize = SPEED_SWITCH_STALL_CPU;
            let mut spent = STALL_CYCLES;
            let mut ppu_debt: isize = 0;
            // PORT: `hdma_live` is declared inside `when HDMA_HALT_REQ != 0`
            // in Nim and read by the second such block; hoisted here.
            let mut hdma_live = false;
            if HDMA_HALT_REQ != 0 {
                hdma_live = gb.ppu.hdma_active;
                if hdma_live {
                    gb.hdma_switch_stall = true;
                    gb.ppu.hdma_halt_dot = gb.ppu.cycle_counter;
                    if gb.ppu.hdma_block_due
                        && gb.ppu.hdma_due_deadline != i32::MAX
                        && !gb.gdma_req
                        && !gb.hdma_start_req
                    {
                        if gb.ppu.hdma_due_deadline <= gb.ppu.cycle_counter + hdma_halt_mdots(gb) {
                            ppu_hdma_halt_takenuest(gb);
                        } else {
                            gb.ppu.hdma_due_deadline = i32::MAX;
                        }
                    } else {
                        gb.hdma_halt_open = true;
                    }
                }
            }
            if SPEED_SWITCH_STALL_RUNS_CPU_CLOCK != 0 {
                if SPEED_SWITCH_STALL_ENDS_ON_IRQ != 0 {
                    spent = mem_stall_until_irq(gb, STALL_CYCLES, &mut ppu_debt);
                } else {
                    mem_tick_stalled(gb, STALL_CYCLES, true, 0);
                }
            } else {
                gb.scheduler.clear(etAPUFrameSeq);
                mem_tick_stalled(gb, STALL_CYCLES, true, 0);
                let phase = apu_div_phase(gb);
                gb.scheduler.schedule(phase, etAPUFrameSeq);
            }
            if HDMA_HALT_REQ != 0 {
                if hdma_live {
                    gb.hdma_switch_stall = false;
                    gb.hdma_halt_open = false;
                    let lead_paid = (CGB_HALT_PPU_LEAD_DOTS >> gb.memory.current_speed) as i32
                        - ppu_debt as i32;
                    if HDMA_WAKE_BLIND_DOTS > 0 {
                        gb.hdma_wake_dot = if spent < STALL_CYCLES {
                            gb.ppu.cycle_counter
                        } else {
                            gb.ppu.cycle_counter - HDMA_WAKE_BLIND_DOTS as i32 - 1i32
                        };
                    }
                    if gb.hdma_halt_taken {
                        ppu_hdma_pay_halt_request(gb);
                        gb.hdma_latch_run = true;
                    } else {
                        ppu_hdma_wake(gb, lead_paid);
                    }
                }
            }
            if ppu_debt != 0 {
                mem_tick_ppu(gb, ppu_debt, true);
            }
            gb.memory.cycle_tick_count += spent;
        }
        return result;
    }

    if STOP_MODE_OPERAND_MCYCLE == 1 {
        if result {
            mem_tick_components(gb, 4, true, false);
        }
    } else if STOP_MODE_OPERAND_MCYCLE == 2 {
        if result {
            timer_tick(gb, SPEED_SWITCH_DIV_RESET_T);
        }
    }
    timer_write(gb, 0xFF04, 0);
    gb.cpu.halted = true;
    gb.cpu.locked = true;
    gb.cpu.stopped = true;
    stop_panel(gb);
    result
}
