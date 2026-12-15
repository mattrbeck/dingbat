use super::*;

// true: $FF70 reads back the three bits last stored ($F8 after a stored 0 and at
// hand-off); false: the bank mapped at $D000 ($F9 for both). true matches the AGS
// read under gbedge p00 (docs/dev/flashcart-runbook.md) and DocBoy
// cgb/boot/boot_regs_cgb; docs/dev/gb-derivations.md, "SVBK readback".
knob!(SVBK_READS_WRITTEN: bool = true);

impl Gb {
    pub fn new_gb_memory(&mut self) -> GbMemory {
        let mut result = GbMemory {
            wram_bank: 1,
            dma_position: 0xA1,
            // FF46 reads back the last value written: $FF after boot on DMG-family models,
            // $00 on CGB (Pan Docs, power-up sequence).
            dma: if self.cgb_enabled { 0x00u8 } else { 0xFFu8 },
            ..Default::default()
        };
        for i in 0..8 {
            result.wram[i] = vec![0u8; 0x1000];
        }
        // Non-zero power-up WRAM (BullyGB InitRAMTest). A fixed xorshift, not a seeded
        // RNG: screenshot, save-state and rollback gates need identical bytes.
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
        if !self.bootrom_path.is_empty() && self.run_bios && std::path::Path::new(&self.bootrom_path).is_file() {
            // Nim's readFile raises out of the constructor on an I/O error;
            // here that is a panic, keeping the by-value signature.
            let raw = std::fs::read(&self.bootrom_path)
                .unwrap_or_else(|e| panic!("cannot read {}: {}", self.bootrom_path, e));
            result.bootrom = raw;
        }
        result
    }

    /// The part of a CPU write that belongs on the M-cycle boundary. The byte itself
    /// commits at the top of its M-cycle, in phase with the mode-3 pipeline; the STAT
    /// line and FF55 effects land here (gambatte m2enable/*_late_*). IF is not
    /// deferred: the CPU's IF store lands ahead of flags the PPU raises in the same
    /// M-cycle (gambatte miscmstatirq).
    pub fn mem_flush_deferred(&mut self) {
        self.memory.write_deferred = false;
        if CGB_WRITE_LATENCY_ANY && self.memory.pipe_reg != 0 {
            let preg = self.memory.pipe_reg;
            let pval = self.memory.pipe_val;
            self.memory.pipe_reg = 0;
            self.ppu_apply_pipeline_write(preg, pval);
        }
        if self.memory.deferred_reg != 0 {
            let reg = self.memory.deferred_reg;
            let v = self.memory.deferred_val;
            self.memory.deferred_reg = 0;
            if CGB_LYC153_SRC_HOLD && reg == 0xFF41 && self.cgb_enabled {
                self.stat_hold = STAT_LYC153_HELD;
                self.ppu_write_machinery(reg, v);
                self.ppu_flush_stat_write();
                self.stat_hold = 0;
                return;
            }
            self.ppu_write_machinery(reg, v);
        }
        self.ppu_flush_stat_write();
    }
}

// The frame sequencer's next step (0-7) at the boot hand-off, per boot ROM (which
// powered the APU on at its start). Pinned by gambatte
// sound/ch2_init_env_counter_timing_*; every other stage fails some.
knob!(BOOT_FS_STAGE_DMG: isize = 1);
knob!(BOOT_FS_STAGE_CGB: isize = 0);

// T-cycles into channel 1's 2016-cycle duty cycle (frequency $7C1, duty 2) at the
// boot hand-off, per boot ROM: the beep's second note is still stepping (NR52
// reads $F1). Pinned by gambatte sound/ch1_init_pos_*: only these values pass
// all of them.
knob!(BOOT_CH1_PHASE_DMG_T: isize = 728);
knob!(BOOT_CH1_PHASE_CGB_T: isize = 1612);
// The CGB boot ROM over a DMG cart, which no test covers: measured by running the
// boot ROM, 12 T earlier than over a CGB cart on every header path
// (cgb_boot_header_t).
knob!(BOOT_CH1_PHASE_CGB_COMPAT_T: isize = 1600);

pub const BOOT_STACK_RESIDUE_CGB: [u8; 11] = [0x71u8, 0x02, 0x4D, 0x01, 0xC1, 0xFF, 0x0D, 0x00, 0xD3, 0x05, 0xF9];
pub const BOOT_STACK_RESIDUE_CGB_COMPAT: [u8; 11] =
    [0x71u8, 0x02, 0x4D, 0x01, 0x00, 0xFF, 0x0D, 0x00, 0xF5, 0x05, 0xF9];
pub const BOOT_STACK_RESIDUE_DMG: [u8; 3] = [0x39u8, 0x01, 0x2E];

impl Gb {
    /// What the boot ROM leaves in HRAM, otherwise random at power-up (Pan Docs,
    /// "Power Up Sequence"; zero here). Measured by running each boot ROM; DocBoy
    /// `boot_hram` reads the same. No boot ROM writes $FFFE, so it stays zero.
    /// CGB: the logo check buffer, the cart's header $0104-$0133 at $FF80-$FFAF (the
    /// cart's own bytes, checked half or not), and stack residue at $FFF2-$FFFC (a
    /// DMG cart differs in two bytes). DMG ABC: stack residue at $FFFA-$FFFC.
    pub fn skip_boot_hram(&mut self) {
        match self.boot_model {
            GbBootModel::CgbAbcde => {
                for i in 0..0x30usize {
                    if 0x104 + i < self.cartridge.rom.len() {
                        self.memory.hram[i] = self.cartridge.rom[0x104 + i];
                    }
                }
                let residue =
                    if self.cgb_flag != CgbFlag::None { BOOT_STACK_RESIDUE_CGB } else { BOOT_STACK_RESIDUE_CGB_COMPAT };
                for (i, b) in residue.iter().enumerate() {
                    self.memory.hram[0xFFF2 - 0xFF80 + i] = *b;
                }
            }
            GbBootModel::DmgAbc => {
                for (i, b) in BOOT_STACK_RESIDUE_DMG.iter().enumerate() {
                    self.memory.hram[0xFFFA - 0xFF80 + i] = *b;
                }
            }
            GbBootModel::Dmg0
            | GbBootModel::Mgb
            | GbBootModel::Sgb
            | GbBootModel::Sgb2
            | GbBootModel::Cgb0
            | GbBootModel::Agb => {}
        }
    }

    pub fn skip_boot_memory(&mut self) {
        self.memory.bootrom = Vec::new();
        // Post-boot register state (mooneye boot_hwio-*). NR52 first: sound writes are
        // dropped while the APU is off. NR14 triggers channel 1 like the boot beep (NR52
        // = $F1), decayed by the hand-off.
        self.write_byte(0xFF26, 0xF1);
        self.write_byte(0xFF10, 0x80);
        self.write_byte(0xFF11, 0xBF);
        self.write_byte(0xFF12, 0xF3);
        // The beep's second note: NR13 = $C1, NR14 = $87 (both boot ROMs), so frequency
        // $7C1, one duty step every 252 T. NR13 is write-only; only gambatte
        // sound/ch1_init_pos_* see it (they retrigger without writing it).
        self.write_byte(0xFF13, 0xC1);
        self.write_byte(0xFF14, 0xBF);
        {
            let mut phase: isize = if self.boot_model == GbBootModel::CgbAbcde && self.cgb_flag == CgbFlag::None {
                BOOT_CH1_PHASE_CGB_COMPAT_T
            } else if matches!(self.boot_model, GbBootModel::Cgb0 | GbBootModel::CgbAbcde | GbBootModel::Agb) {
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
            phase %= 8 * STEP;
            let now = self.scheduler.cycles;
            let ch = &mut self.apu.channel1;
            ch.wave_duty_position = phase / STEP;
            ch.sample_bit = PSG_DUTY[ch.duty as usize][ch.wave_duty_position as usize];
            ch.next_step = now + (STEP - phase % STEP) as CycleCount;
            #[allow(unused_mut)]
            let mut stage: isize =
                if matches!(self.boot_model, GbBootModel::Cgb0 | GbBootModel::CgbAbcde | GbBootModel::Agb) {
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
            self.apu.frame_sequencer_stage = stage & 7;
            // The next step skips the length counter when the next stage is odd (Pan Docs,
            // "Obscure Behavior": an NRx4 length enable then clocks it once); re-derived here
            // because the NR52 write above saw a divider not yet seeded. DocBoy dmg/apu
            // ch1_length_timer_delay*.
            self.apu.first_half_of_length_period = (self.apu.frame_sequencer_stage & 1) == 1;
        }
        self.write_byte(0xFF16, 0x3F);
        self.write_byte(0xFF17, 0x00);
        self.write_byte(0xFF19, 0xBF);
        self.write_byte(0xFF1A, 0x7F);
        self.write_byte(0xFF1B, 0xFF);
        self.write_byte(0xFF1C, 0x9F);
        self.write_byte(0xFF1E, 0xBF);
        self.write_byte(0xFF20, 0xFF);
        self.write_byte(0xFF21, 0x00);
        self.write_byte(0xFF22, 0x00);
        self.write_byte(0xFF23, 0xBF);
        self.write_byte(0xFF24, 0x77);
        self.write_byte(0xFF25, 0xF3);
        self.apu.channel1.current_volume = 0;
        self.apu.channel1.vol_env_is_updating = false;
        if matches!(self.boot_model, GbBootModel::Sgb | GbBootModel::Sgb2) {
            // SGB/SGB2 hand off with channel 1 off (mooneye boot_hwio-S: NR52 = $F0).
            self.apu.channel1.enabled = false;
        }
        self.write_byte(0xFF40, 0x91);
        self.write_byte(0xFF42, 0x00);
        self.write_byte(0xFF43, 0x00);
        self.write_byte(0xFF45, 0x00);
        self.write_byte(0xFF47, 0xFC);
        // OBP0/OBP1/DMA: no boot ROM writes them, so they split on the silicon, not the
        // cart's CGB flag: $FF DMG/MGB/SGB, $00 CGB/AGB (Pan Docs for DMA;
        // mooneye-wilbertpol misc/boot_hwio-C for all three).
        let cgb_silicon = matches!(self.boot_model, GbBootModel::Cgb0 | GbBootModel::CgbAbcde | GbBootModel::Agb);
        let obp_boot = if cgb_silicon { 0x00u8 } else { 0xFFu8 };
        self.write_byte(0xFF48, obp_boot);
        self.write_byte(0xFF49, obp_boot);
        self.memory.dma = obp_boot;
        self.write_byte(0xFF4A, 0x00);
        self.write_byte(0xFF4B, 0x00);
        if self.cgb_enabled {
            // Palette-index ports where the boot ROM's palette writes stopped, auto-increment
            // on. DMG cart: mooneye misc/boot_hwio-C. CGB cart: DocBoy cgb/boot/boot_regs_cgb
            // and a boot ROM run.
            let native_cart = self.cgb_flag != CgbFlag::None;
            self.write_byte(0xFF68, if native_cart { 0xC0 } else { 0xC8 });
            self.write_byte(0xFF6A, if native_cart { 0xC1 } else { 0xD0 });
        }
        // SVBK: no boot ROM stores to it, so it hands off holding 0 with bank 1 mapped
        // (reads $F8). P1: the select lines power up low ($CF); boot ROMs that never
        // write P1 hand that off: DMG-family, and CGB/AGB over a CGB cart (Pan Docs: $C7
        // or $CF; the AGS read $CF under gbedge p00). So a cart that leaves P1 alone
        // wakes STOP on a key press (Pan Docs: STOP ends on a P10-P13 line going low,
        // only possible in a selected group). Both groups deselected ($FF): SGB (packets
        // ride on P1), and CGB/AGB over a DMG cart (its palette key poll ends
        // deselected; mooneye misc/boot_hwio-C, boot_hwio-S).
        if matches!(self.boot_model, GbBootModel::Sgb | GbBootModel::Sgb2)
            || (cgb_silicon && self.cgb_flag == CgbFlag::None)
        {
            self.joypad.button_keys = false;
            self.joypad.direction_keys = false;
        }
        self.write_byte(0xFFFF, 0x00);
        self.skip_boot_hram();
        self.mem_flush_deferred();
    }

    #[inline(never)]
    pub fn mem_land_hdma_due(&mut self) {
        if self.ppu.hdma_active && (self.ppu.lcd_status & 3u8) == 0u8 {
            self.ppu_step_hdma(true, true);
        } else {
            self.ppu.hdma_block_due = false;
        }
    }

    #[inline]
    pub fn mem_tick_bus(&mut self, cycles: isize, from_cpu: bool, defer_hdma: bool) {
        if from_cpu {
            self.memory.cycle_tick_count += cycles;
        }
        // An owed HBlank block past its deadline goes before this M-cycle. `defer_hdma`:
        // a write on the grant boundary reaches its register before the block copies
        // (gambatte dma/hdma_late_*); mem_write lands the block after the byte. A read
        // samples at the bottom and loses the race (dma/hdma_start_*_2).
        if HDMA_STEAL_LEAD_DOTS >= 0
            && self.ppu.hdma_block_due
            && from_cpu
            && !defer_hdma
            && self.ppu.cycle_counter >= self.ppu.hdma_due_deadline
        {
            self.mem_land_hdma_due();
        }
        self.sched_tick(cycles);
        self.timer_tick(cycles);
        if self.memory.requested_oam_dma || self.memory.dma_position <= 0xA0 {
            self.mem_dma_tick(cycles);
        }
    }
}

impl GbMemory {
    #[inline(always)]
    pub fn mem_mdots(&self) -> isize {
        4 >> self.ppu_mdot_shift
    }
}

impl Gb {
    /// The PPU's share of `cycles` CPU clocks, in dots.
    #[inline]
    pub fn mem_tick_ppu(&mut self, cycles: isize, ignore_speed: bool) {
        let dots = if ignore_speed { cycles } else { cycles >> self.memory.ppu_mdot_shift };
        self.fifo_tick(dots);
        if CGB_LYC_EDGE_DEFER && CGB_LYC_EDGE_POLL && self.memory.lyc_edge_owed {
            self.memory.lyc_edge_owed = false;
            self.ppu_handle_stat_interrupt();
        }
    }

    #[inline]
    pub fn mem_tick_components(&mut self, cycles: isize, from_cpu: bool, ignore_speed: bool) {
        self.mem_tick_bus(cycles, from_cpu, false);
        self.mem_tick_ppu(cycles, ignore_speed);
    }

    /// CGB per-register write latency: a pipeline-register write reaches the CGB PPU
    /// a register-specific number of dots later than on DMG, so the M-cycle's dots
    /// run in pieces with the store between. One phase offset fails: gambatte
    /// window/late_disable_* flip opposite ways on DMG and CGB. Not in Pan Docs. The
    /// tests behind each value sit at the CGB_*_LATENCY knobs; six independent
    /// numbers rather than one per bus is an assumption.
    #[inline(never)]
    pub fn mem_tick_ppu_latched(&mut self) {
        let reg = self.memory.pipe_reg;
        let val = self.memory.pipe_val;
        self.memory.pipe_reg = 0;
        let mdots = self.memory.mem_mdots();
        let cap = mdots - CGB_LATENCY_CAP;
        let mut done: isize = 0;
        macro_rules! run {
            ($upto:expr) => {{
                let n = core::cmp::min($upto, cap) - done;
                if n > 0 {
                    self.mem_tick_ppu(n, true);
                    done += n;
                }
            }};
        }
        macro_rules! rest {
            () => {{
                let n = mdots - done;
                if n > 0 {
                    self.mem_tick_ppu(n, true);
                }
            }};
        }
        match reg {
            0xFF40 => {
                run!(CGB_LCDC_LATENCY);
                self.ppu_store_lcdc(val);
            }
            0xFF42 => {
                run!(CGB_SCY_LATENCY);
                self.ppu_store_scy(val);
            }
            0xFF43 => {
                run!(CGB_SCX_LATENCY);
                self.ppu_store_scx(val);
            }
            0xFF4A => {
                run!(CGB_WY_LATENCY);
                self.ppu_store_wy(val);
                run!(CGB_WY_LATCH_LATENCY - self.memory.current_speed as isize);
                self.ppu_latch_wy(val);
            }
            0xFF4B => {
                run!(CGB_WX_LATENCY);
                self.ppu_store_wx(val);
            }
            _ => {}
        }
        rest!();
    }
}

impl GbMemory {
    pub fn mem_reset_cycle_count(&mut self) {
        self.cycle_tick_count = 0;
    }
}

impl Gb {
    pub fn mem_tick_extra(&mut self, total_expected: u32) {
        let remaining = total_expected as isize - self.memory.cycle_tick_count;
        if remaining > 0 {
            self.mem_tick_components(remaining, true, false);
        }
        self.memory.mem_reset_cycle_count();
    }

    /// The `unusable` cell for $FEA0..$FEFF: the C-class mask folds four addresses per
    /// cell, CGB-D keeps all 96. Pan Docs gives no mask value; cgb-acid-hell's
    /// readback is the source.
    #[inline]
    pub fn unusable_index(&mut self, idx: u16) -> usize {
        let a = if self.quirks.unusable_region == GbUnusableRegion::RamMasked { idx & !0x18 } else { idx };
        (a - 0xFEA0) as usize
    }

    /// $FEA0..$FEFF, one model per GbUnusableRegion member. Pan Docs: "This area
    /// returns $FF when OAM is blocked", the same lock as an OAM read (DocBoy
    /// dmg/memory/not_usable_read_*). CPU only: DMA sources never land here, and
    /// during OAM DMA mem_read_busy answers $FF.
    #[inline(never)]
    pub fn read_unusable(&mut self, idx: u16) -> u8 {
        if !self.ppu.cpu_oam_open(false, 0, self.quirks.oam_read_open_late, self.memory.current_speed != 0, true) {
            return 0xFFu8;
        }
        match self.quirks.unusable_region {
            GbUnusableRegion::Zero => 0x00u8,
            GbUnusableRegion::NibbleEcho => {
                // Pan Docs: "returns the high nibble of the lower address byte twice".
                let nib = ((idx >> 4) & 0x0F) as u8;
                (nib << 4) | nib
            }
            GbUnusableRegion::RamMasked | GbUnusableRegion::RamPlain => {
                let i = self.unusable_index(idx);
                self.memory.unusable[i]
            }
        }
    }

    #[inline]
    pub fn write_unusable(&mut self, idx: u16, val: u8) {
        match self.quirks.unusable_region {
            GbUnusableRegion::Zero | GbUnusableRegion::NibbleEcho => {}
            GbUnusableRegion::RamMasked | GbUnusableRegion::RamPlain => {
                let i = self.unusable_index(idx);
                self.memory.unusable[i] = val;
            }
        }
    }

    pub fn read_byte(&mut self, idx: u16) -> u8 {
        if !self.memory.bootrom.is_empty()
            && (idx as usize) < self.memory.bootrom.len()
            && !(0x100..0x200).contains(&idx)
        {
            return self.memory.bootrom[idx as usize];
        }
        // The ROM (every opcode fetch) ahead of the match.
        if idx < 0x8000 {
            return if idx < 0x4000 { self.cartridge.mbc_read_rom_lo(idx) } else { self.cartridge.mbc_read_rom_hi(idx) };
        }
        match idx {
            0x0000..=0x3FFF => self.cartridge.mbc_read_rom_lo(idx),
            0x4000..=0x7FFF => self.cartridge.mbc_read_rom_hi(idx),
            0x8000..=0x9FFF => self.ppu_read(idx),
            0xA000..=0xBFFF => self.cartridge.mbc_read(idx),
            0xC000..=0xCFFF => self.memory.wram[0][(idx - 0xC000) as usize],
            0xD000..=0xDFFF => self.memory.wram[self.memory.wram_bank as usize][(idx - 0xD000) as usize],
            0xE000..=0xFDFF => self.read_byte(idx - 0x2000),
            0xFE00..=0xFE9F => self.ppu_read(idx),
            0xFEA0..=0xFEFF => self.read_unusable(idx),
            0xFF00 => self.joypad_read(),
            0xFF01..=0xFF02 => self.serial_read(idx),
            0xFF04..=0xFF07 => self.timer.timer_read(idx),
            0xFF0F => self.interrupts.irq_read(idx),
            0xFF10..=0xFF3F => self.apu_read(idx),
            // Always the last written value (mooneye oam_dma/reg_read).
            0xFF46 => self.memory.dma,
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => self.ppu_read(idx),
            0xFF4D => {
                if self.cgb_ext_io {
                    // KEY0 bit 3 keeps KEY1 (DocBoy cgb_dmg_ext_mode/key1/key1_write_read).
                    0x7Eu8
                        | (self.memory.current_speed << 7)
                        | (if self.memory.requested_speed_switch { 1u8 } else { 0u8 })
                } else {
                    0xFFu8
                }
            }
            0xFF4F => self.ppu_read(idx),
            0xFF51..=0xFF55 => self.ppu_read(idx),
            0xFF68..=0xFF6B => self.ppu_read(idx),
            0xFF56 => {
                if self.cgb_ext_io {
                    (self.memory.rp & 0xC1u8) | 0x3Eu8
                } else {
                    0xFFu8
                }
            }
            0xFF70 => {
                if self.cgb_ext_io {
                    // Pan Docs: bits 0-2 read/write. A stored 0 maps bank 1 but reads 0: the 0 -> 1
                    // substitution is in the bank decode (SVBK_READS_WRITTEN).
                    0xF8u8 | (if SVBK_READS_WRITTEN { self.memory.svbk } else { self.memory.wram_bank })
                } else {
                    0xFFu8
                }
            }
            0xFF6C => {
                if self.cgb_ext_io {
                    // OPRI: $FF in compatibility mode (DocBoy cgb_dmg_mode/ppu/opri_write_read) but
                    // kept by KEY0 bit 3 (cgb_ext_io).
                    0xFEu8 | self.memory.opri
                } else {
                    0xFFu8
                }
            }
            // FF72-FF77 exist on CGB/AGB even in compatibility mode, except FF74 (mooneye
            // misc/bits/unused_hwio-C), which KEY0 bit 3 keeps; DMG reads $FF
            // (acceptance/bits/unused_hwio-GS).
            0xFF72 => {
                if self.cgb_enabled {
                    self.memory.ff72
                } else {
                    0xFFu8
                }
            }
            0xFF73 => {
                if self.cgb_enabled {
                    self.memory.ff73
                } else {
                    0xFFu8
                }
            }
            0xFF74 => {
                if self.cgb_ext_io {
                    self.memory.ff74
                } else {
                    0xFFu8
                }
            }
            0xFF75 => {
                if self.cgb_enabled {
                    self.memory.ff75 | 0x8Fu8
                } else {
                    0xFFu8
                }
            }
            // PCM12/PCM34: the channels' current 4-bit outputs (off channels 0). Channels
            // advance lazily; the catch-up makes the read see this cycle's phase (SameSuite
            // apu/*).
            0xFF76 => {
                if self.cgb_enabled {
                    self.apu_catchup_all();
                    self.apu_env_late_due();
                    let mut lo = self.apu.channel1.sq_dac_input();
                    let mut hi = self.apu.channel2.sq_dac_input();
                    if self.quirks.pcm_read_edge_zero {
                        if self.sq_pcm_edge_zero(Ch1) {
                            lo = 0;
                        }
                        if PCM12_CH2_EDGE_ZERO && self.sq_pcm_edge_zero(Ch2) {
                            hi = 0;
                        }
                    }
                    lo | (hi << 4)
                } else {
                    0xFFu8
                }
            }
            0xFF77 => {
                if self.cgb_enabled {
                    self.apu_catchup_all();
                    self.apu_env_late_due();
                    self.apu.channel3.ch3_dac_input() | (self.apu.channel4.ch4_dac_input() << 4)
                } else {
                    0xFFu8
                }
            }
            0xFF80..=0xFFFE => self.memory.hram[(idx - 0xFF80) as usize],
            0xFFFF => self.interrupts.irq_read(idx),
            _ => 0xFFu8,
        }
    }

    #[inline]
    pub fn console_is_cgb(&mut self) -> bool {
        matches!(self.boot_model, GbBootModel::Cgb0 | GbBootModel::CgbAbcde | GbBootModel::Agb)
    }

    /// Which bus serves an address. WRAM is on the external bus on DMG.
    #[inline]
    pub fn dma_bus_of(&mut self, idx: u16) -> GbDmaBus {
        match idx {
            0x0000..=0x7FFF | 0xA000..=0xBFFF => GbDmaBus::External,
            0x8000..=0x9FFF => GbDmaBus::Video,
            0xC000..=0xFDFF => {
                if self.console_is_cgb() {
                    GbDmaBus::Wram
                } else {
                    GbDmaBus::External
                }
            }
            _ => GbDmaBus::None,
        }
    }
}

// What lands in OAM when a CPU write collides with the DMA on its bus
// (mem_write_busy), by what the DMA's source does to the data lines.
// Tristate: a cartridge sees /WR and lets go; OAM gets the CPU's byte.
// Source: DMG WRAM keeps driving; the two wire-AND.
// Zero: on the CGB video bus the DMA loses the cycle and stores $00.
// Isolated: on the CGB WRAM bus the DMA's read completes; only the CPU's access
// is lost.
nim_enum! {
    pub enum DmaDrive { Tristate, Source, Zero, Isolated }
}

impl Gb {
    #[inline]
    pub fn dma_drive_of(&mut self, idx: u16) -> DmaDrive {
        match idx {
            0x8000..=0x9FFF => {
                if self.console_is_cgb() {
                    DmaDrive::Zero
                } else {
                    DmaDrive::Tristate
                }
            }
            0xC000..=0xFDFF => {
                if self.console_is_cgb() {
                    DmaDrive::Isolated
                } else {
                    DmaDrive::Source
                }
            }
            _ => DmaDrive::Tristate,
        }
    }

    #[inline]
    pub fn mem_read_open(&mut self, idx: u16) -> u8 {
        if (idx & 0xE000) == 0x8000 {
            if HDMA_VISIBLE_DOTS != 0 && self.ppu.hdma_bytes_held {
                self.ppu_land_hdma_if_due();
            }
            if !self.ppu.cpu_vram_open(false, self.cgb_enabled, self.memory.current_speed != 0) {
                return 0xFFu8;
            }
        }
        self.read_byte(idx)
    }
}

// On CGB a non-colliding CPU access to $C000-$FDFF during an external-bus OAM DMA
// keeps its A0-A11 but takes A12 (the WRAM half select) from the DMA's source.
// Pinned by gambatte oamdma/*busy*. Not on DMG, where WRAM shares the external
// bus and the access collides.
knob!(OAMDMA_WRAM_A12: isize = 1);

impl Gb {
    #[inline]
    pub fn dma_wram_addr(&mut self, idx: u16) -> u16 {
        if OAMDMA_WRAM_A12 != 0
            && (0xC000..=0xFDFF).contains(&idx)
            && self.memory.dma_bus == GbDmaBus::External
            && self.console_is_cgb()
        {
            let folded = if idx >= 0xE000 { idx - 0x2000 } else { idx };
            let a12 = (self.memory.current_dma_source >> 12) & 1;
            return (folded & !0x1000) | (a12 << 12);
        }
        idx
    }

    /// A CPU read while OAM DMA owns a bus. On that bus the CPU latches the byte the
    /// DMA moves this M-cycle; other buses and IO/HRAM/IE are untouched (Pan Docs,
    /// "OAM DMA Transfer"). The whole OAM page reads $FF.
    #[inline(never)]
    pub fn mem_read_busy(&mut self, idx: u16) -> u8 {
        if (0xFE00..=0xFEFF).contains(&idx) {
            return 0xFFu8;
        }
        if self.dma_bus_of(idx) == self.memory.dma_bus {
            if self.memory.dma_drive == DmaDrive::Zero {
                let addr = (0xFE00 + self.memory.dma_position as u16).wrapping_sub(1);
                self.ppu_write(addr, 0u8);
            }
            return self.memory.dma_latch;
        }
        let addr = self.dma_wram_addr(idx);
        self.mem_read_open(addr)
    }

    // Nim defines this only when IF_READ_SAMPLE_T < 4.
    #[inline(never)]
    pub fn mem_tick_if_read(&mut self) {
        if IF_READ_SAMPLE_T < 0 {
            self.interrupts.irq_latch_mcycle();
            self.mem_tick_components(4, true, false);
        } else {
            self.mem_tick_bus(4, true, false);
            let dots = self.memory.mem_mdots();
            let mut head = core::cmp::min(dots, IF_READ_SAMPLE_T >> self.memory.current_speed);
            if IF_READ_M2_144_TIE_DS != 0
                && self.memory.current_speed != 0
                && self.ppu.ly == 143u8
                && self.ppu.cycle_counter == M2_144_EARLY_DOT_DS
            {
                head = 1;
            }
            if head <= 0 {
                self.interrupts.irq_latch_mcycle();
                self.mem_tick_ppu(dots, true);
            } else {
                self.mem_tick_ppu(head, true);
                // fifo_tick re-snapshots `read_mode`; keep the head's latch and take only the
                // tail's LY-advanced bit, or the split alone moves gambatte oam_access/vram_m3
                // postread tests.
                let head_rm = self.ppu.read_mode;
                self.interrupts.irq_latch_mcycle();
                if dots > head {
                    self.mem_tick_ppu(dots - head, true);
                    self.ppu.read_mode = head_rm | (self.ppu.read_mode & LY_JUST_CHANGED);
                }
            }
        }
        if SERIAL_CPU_SAMPLE_T < 4 {
            self.serial_if_latch_fixup();
        }
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn mem_read(&mut self, idx: u16) -> u8 {
        #[cfg(feature = "cpu_testbus")]
        {
            self.mem_tick_components(4, true, false);
            return GB_TESTBUS_READ.with(|h| h.get()).unwrap()(self, idx);
        }
        if IF_READ_SAMPLE_T < 4 {
            if idx == 0xFF0F {
                self.mem_tick_if_read();
            } else {
                self.mem_tick_components(4, true, false);
            }
        } else {
            self.mem_tick_components(4, true, false);
        }
        if self.memory.dma_busy {
            return self.mem_read_busy(idx);
        }
        self.mem_read_open(idx)
    }

    #[inline(never)]
    pub fn mem_read_oam_bug(&mut self, idx: u16) {
        if !self.memory.dma_busy {
            self.oam_bug_access(OamBugKind::Read, idx, 0);
        }
    }

    #[inline]
    pub fn mem_read_data(&mut self, idx: u16) -> u8 {
        #[cfg(not(feature = "cpu_testbus"))]
        if (idx & 0xFF00) == 0xFE00 {
            self.mem_read_oam_bug(idx);
        }
        self.mem_read(idx)
    }

    pub fn mem_dma_classify(&mut self) {
        let raw_src = self.memory.current_dma_source;
        // At or above $E000: CGB drives the external bus with nothing on it (open bus);
        // DMG fetches through the echo (mooneye oam_dma/sources-GS).
        if raw_src >= 0xE000 && self.console_is_cgb() {
            self.memory.dma_bus = GbDmaBus::External;
            self.memory.dma_drive = DmaDrive::Tristate;
            self.memory.dma_openbus = true;
        } else {
            let mut bus_src = raw_src;
            if bus_src >= 0xE000 {
                bus_src &= !0x2000;
            }
            self.memory.dma_bus = self.dma_bus_of(bus_src);
            self.memory.dma_drive = self.dma_drive_of(bus_src);
            self.memory.dma_openbus = false;
        }
    }
}

impl GbMemory {
    pub fn mem_dma_transfer(&mut self, source: u8) {
        self.dma = source;
        self.requested_oam_dma = true;
        self.next_dma_counter = 0;
    }
}

impl Gb {
    pub fn write_byte(&mut self, idx: u16, val: u8) {
        self.memory.write_count += 1;
        if (0x8000..0xA000).contains(&idx) || (0xFE00..0xFF80).contains(&idx) {
            self.fifo_sync();
        }
        if idx == 0xFF50 && (val & 1) != 0 {
            self.memory.bootrom = Vec::new();
            self.gb_sync_cgb_native();
            if !self.cgb_ext_io {
                self.ppu.vram_bank = 0;
            }
        }
        match idx {
            0x0000..=0x7FFF => {
                self.mbc_write(idx, val);
                self.cartridge.mbc_sync_rom_map();
            }
            0x8000..=0x9FFF => self.ppu_write(idx, val),
            0xA000..=0xBFFF => self.mbc_write(idx, val),
            0xC000..=0xCFFF => self.memory.wram[0][(idx - 0xC000) as usize] = val,
            0xD000..=0xDFFF => {
                let bank = self.memory.wram_bank as usize;
                self.memory.wram[bank][(idx - 0xD000) as usize] = val;
            }
            0xE000..=0xFDFF => self.write_byte(idx - 0x2000, val),
            0xFE00..=0xFE9F => self.ppu_write(idx, val),
            0xFEA0..=0xFEFF => self.write_unusable(idx, val),
            0xFF00 => self.joypad_write(val),
            0xFF01..=0xFF02 => self.serial_write(idx, val),
            0xFF04..=0xFF07 => self.timer_write(idx, val),
            0xFF0F => {
                self.interrupts.irq_write(idx, val);
                if SERIAL_CPU_SAMPLE_T < 4 {
                    self.serial_if_write_fixup();
                }
            }
            0xFF10..=0xFF3F => self.apu_write(idx, val),
            0xFF46 => {
                if OAMDMA_RESTART_HANDOVER != 0 && self.memory.dma_busy {
                    let old_src = self.memory.current_dma_source;
                    let old_open = self.memory.dma_openbus;
                    self.memory.current_dma_source = (val as u16) << 8;
                    self.mem_dma_classify();
                    self.memory.current_dma_source = old_src;
                    self.memory.dma_openbus = old_open;
                }
                self.memory.mem_dma_transfer(val);
            }
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => {
                if CGB_LYC_CMP_LATCH {
                    if self.lyc_land_left >= 0 {
                        self.lyc_stop_release();
                    }
                    self.ppu_write(idx, val);
                    if self.lyc_land_left >= 0 {
                        self.lyc_stop_arm();
                    }
                } else {
                    self.ppu_write(idx, val);
                }
            }
            0xFF4D => {
                if self.cgb_ext_io {
                    self.memory.requested_speed_switch = (val & 0x1) != 0;
                }
            }
            0xFF4F => self.ppu_write(idx, val),
            0xFF51..=0xFF55 => self.ppu_write(idx, val),
            0xFF68..=0xFF6B => self.ppu_write(idx, val),
            0xFF56 => {
                if self.cgb_ext_io {
                    self.memory.rp = val & 0xC1;
                }
            }
            0xFF70 => {
                if self.cgb_ext_io {
                    self.memory.svbk = val & 0x7;
                    self.memory.wram_bank = if self.memory.svbk == 0 { 1u8 } else { self.memory.svbk };
                }
            }
            0xFF6C => {
                if self.cgb_ext_io {
                    self.memory.opri = val & 0x01;
                }
            }
            0xFF72 => self.memory.ff72 = val,
            0xFF73 => self.memory.ff73 = val,
            0xFF74 => {
                if self.cgb_ext_io {
                    self.memory.ff74 = val;
                }
            }
            0xFF75 => self.memory.ff75 = val | 0x8F,
            0xFF80..=0xFFFE => self.memory.hram[(idx - 0xFF80) as usize] = val,
            0xFFFF => self.interrupts.irq_write(idx, val),
            _ => {}
        }
    }

    #[inline]
    pub fn mem_write_open(&mut self, idx: u16, val: u8, sampled_late: bool) {
        if (idx & 0xE000) == 0x8000 {
            if HDMA_VISIBLE_DOTS != 0 && self.ppu.hdma_bytes_held {
                self.ppu_land_hdma_if_due();
            }
            if !self.ppu.cpu_vram_open(true, self.cgb_enabled, self.memory.current_speed != 0u8) {
                return;
            }
        } else if (0xFE00..=0xFE9F).contains(&idx)
            && !self.ppu.cpu_oam_open(
                true,
                if sampled_late { 0i32 } else { 4 >> self.memory.current_speed },
                false,
                self.memory.current_speed != 0u8,
                self.cgb_enabled,
            )
        {
            return;
        }
        self.write_byte(idx, val);
    }

    /// A CPU write onto the DMA's bus never reaches its destination; the CPU
    /// co-drives the DMA's data lines, and DmaDrive says what lands in OAM (gambatte
    /// oamdma/*busy*).
    #[inline(never)]
    pub fn mem_write_busy(&mut self, idx: u16, val: u8) {
        if (0xFE00..=0xFEFF).contains(&idx) {
            return;
        }
        if self.dma_bus_of(idx) == self.memory.dma_bus {
            if self.memory.dma_drive != DmaDrive::Isolated {
                let driven = match self.memory.dma_drive {
                    DmaDrive::Source => val & self.memory.dma_latch,
                    DmaDrive::Zero => 0u8,
                    DmaDrive::Tristate | DmaDrive::Isolated => val,
                };
                self.memory.dma_latch = driven;
                let addr = (0xFE00 + self.memory.dma_position as u16).wrapping_sub(1);
                self.ppu_write(addr, driven);
            }
            return;
        }
        let addr = self.dma_wram_addr(idx);
        self.mem_write_open(addr, val, false);
    }

    #[inline(never)]
    pub fn mem_write_tail(&mut self) {
        if CGB_WRITE_LATENCY_ANY {
            if self.memory.pipe_reg != 0 {
                self.mem_tick_ppu_latched();
            } else {
                self.mem_tick_ppu(4, false);
            }
        } else {
            self.mem_tick_ppu(4, false);
        }
        self.mem_flush_deferred();
    }
}

// Dots into its M-cycle at which a CPU write to IF lands: a request the PPU
// raises in those dots is overwritten by the write (0 = top of the M-cycle). 1: a
// request on the write's first dot is lost, one on its second survives. Pinned
// both sides by gambatte `*_ifw_*` and DocBoy `dmg/interrupts/*_reset_if_*`.
knob!(IF_WRITE_LAND_DOTS: isize = 1);
// Double speed, in dots: 1 (half the M-cycle), pinned both sides by gambatte
// `*_ifw_ds_*`.
knob!(IF_WRITE_LAND_DOTS_DS: isize = 1);
// Dots into its M-cycle at which a VRAM write issued in mode 3 asks the lock: a
// mode 3 ending in those dots lets it through (0 = off, ask at the top). Pinned
// both sides by gambatte vramw_m3end/*.
knob!(VRAM_WRITE_M3_END_DOTS: isize = 3);
// Double speed, in dots; 1 fails gambatte vramw_m3end/*_ds_*.
knob!(VRAM_WRITE_M3_END_DOTS_DS: isize = 0);

impl Gb {
    #[inline(never)]
    pub fn mem_write_vram_m3(&mut self, idx: u16, val: u8) {
        let dots = self.memory.mem_mdots();
        let pre = core::cmp::min(
            dots,
            if self.memory.current_speed != 0u8 { VRAM_WRITE_M3_END_DOTS_DS } else { VRAM_WRITE_M3_END_DOTS },
        );
        if pre > 0 {
            self.mem_tick_ppu(pre, true);
        }
        self.mem_write_open(idx, val, false);
        if dots - pre > 0 {
            self.mem_tick_ppu(dots - pre, true);
        }
        if self.memory.write_deferred {
            self.mem_flush_deferred();
        }
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn mem_write(&mut self, idx: u16, val: u8) {
        #[cfg(feature = "cpu_testbus")]
        {
            self.mem_tick_components(4, true, false);
            GB_TESTBUS_WRITE.with(|h| h.get()).unwrap()(self, idx, val);
            return;
        }
        if HDMA_STEAL_LEAD_DOTS >= 0 {
            self.mem_tick_bus(4, true, HDMA_WRITE_DEFER_LO <= idx as isize && idx as isize <= HDMA_WRITE_DEFER_HI);
        } else {
            self.mem_tick_bus(4, true, false);
        }
        if self.memory.dma_busy {
            self.mem_write_busy(idx, val);
        } else if (0xFE00..=0xFEFF).contains(&idx) {
            self.oam_bug_access(OamBugKind::Write, idx, val);
            if OAM_WRITE_SAMPLE_END != 0 && idx <= 0xFE9F {
                self.mem_tick_ppu(4, false);
                self.mem_write_open(idx, val, true);
                if self.memory.write_deferred {
                    self.mem_flush_deferred();
                }
                return;
            }
            self.mem_write_open(idx, val, false);
        } else if IF_WRITE_LAND_DOTS != 0 && idx == 0xFF0F {
            let dots = self.memory.mem_mdots();
            let pre = core::cmp::min(
                dots,
                if self.memory.current_speed != 0u8 {
                    IF_WRITE_LAND_DOTS_DS
                } else {
                    core::cmp::min(IF_WRITE_LAND_DOTS, dots - 1)
                },
            );
            if pre > 0 {
                self.mem_tick_ppu(pre, true);
            }
            self.mem_write_open(idx, val, false);
            self.mem_tick_ppu(dots - pre, true);
            if self.memory.write_deferred {
                self.mem_flush_deferred();
            }
            return;
        } else if VRAM_WRITE_M3_END_DOTS != 0 && (idx & 0xE000) == 0x8000 && (self.ppu.lcd_status & 3u8) == 3u8 {
            self.mem_write_vram_m3(idx, val);
            return;
        } else {
            self.mem_write_open(idx, val, false);
        }
        if HDMA_STEAL_LEAD_DOTS >= 0
            && self.ppu.hdma_block_due
            && HDMA_WRITE_DEFER_LO <= idx as isize
            && idx as isize <= HDMA_WRITE_DEFER_HI
            && self.ppu.cycle_counter >= self.ppu.hdma_due_deadline
        {
            self.mem_land_hdma_due();
        }
        if self.memory.write_deferred {
            self.mem_write_tail();
        } else {
            self.mem_tick_ppu(4, false);
        }
    }

    #[inline(never)]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn mem_write_head(&mut self, idx: u16, val: u8, head_t: isize) -> isize {
        #[cfg(feature = "cpu_testbus")]
        {
            let _ = head_t;
            self.mem_tick_components(4, true, false);
            GB_TESTBUS_WRITE.with(|h| h.get()).unwrap()(self, idx, val);
            return 0;
        }
        self.mem_tick_bus(4, true, false);
        if self.memory.dma_busy {
            self.mem_write_busy(idx, val);
        } else if (0xFE00..=0xFEFF).contains(&idx) {
            self.oam_bug_access(OamBugKind::Write, idx, val);
            if OAM_WRITE_SAMPLE_END != 0 && idx <= 0xFE9F {
                self.mem_tick_ppu(4, false);
                self.mem_write_open(idx, val, true);
                if self.memory.write_deferred {
                    self.mem_flush_deferred();
                }
                return 0;
            }
            self.mem_write_open(idx, val, false);
        } else {
            self.mem_write_open(idx, val, false);
        }
        if self.memory.write_deferred {
            self.mem_write_tail();
            return 0;
        }
        let dots = self.memory.mem_mdots();
        let head = (head_t >> self.memory.current_speed).clamp(0, dots);
        if head > 0 {
            self.mem_tick_ppu(head, true);
        }
        dots - head
    }

    #[inline]
    pub fn mem_write_rest(&mut self, rest: isize) {
        if rest > 0 {
            self.mem_tick_ppu(rest, true);
        }
    }

    /// Only LD (nn),SP: low byte first (Game Boy: Complete Technical Reference).
    /// Pushes go high byte first and do their own.
    pub fn mem_write_word(&mut self, idx: u16, val: u16) {
        self.mem_write(idx, (val & 0xFF) as u8);
        self.mem_write(idx.wrapping_add(1), (val >> 8) as u8);
    }

    /// An in-flight OAM DMA stores what the external bus carries; under a VRAM DMA
    /// that is a block byte at the block's source address. Called from the block
    /// copy: it is not clocked by OAM DMA bus cycles (gambatte
    /// dma/hdma_transition_oamdma_1 HALTs across the block). Past $A0 there is no
    /// port.
    pub fn mem_vdma_bus_capture(&mut self, src_lo: u8, val: u8) {
        if self.memory.dma_position <= 0xA0 && src_lo < 0xA0u8 {
            self.memory.dma_latch = val;
            self.write_byte(0xFE00 + src_lo as u16, val);
        }
    }

    #[inline(never)]
    pub fn mem_dma_release_frozen(&mut self) {
        if OAMDMA_FROZEN_RELEASE != 0 && self.memory.dma_position == 0xA0 {
            self.memory.dma_position += 1;
            if OAM_SCAN_DMA_LOCK != 0 && self.memory.dma_busy {
                self.fifo_oam_lock_change(false);
            }
            self.memory.dma_busy = false;
        }
    }

    pub fn mem_dma_tick(&mut self, cycles: isize) {
        if !self.memory.requested_oam_dma && self.memory.dma_position > 0xA0 {
            return;
        }
        // Nim shadows `cycles` inside `when OAMDMA_HALT_PAUSE != 0`; `when`
        // opens no scope, so the loop below sees the shadow either way.
        let mut cycles = cycles;
        if OAMDMA_HALT_PAUSE != 0 {
            if self.cpu.halted {
                if VDMA_OAM_BUS_CAPTURE == 0 || !self.memory.vdma_bus_hold {
                    if OAMDMA_HALT_GRACE != 0 {
                        if !self.memory.dma_was_halted && self.dma_halt_grace < OAMDMA_HALT_GRACE as u8 {
                            self.dma_halt_grace += 1;
                        } else {
                            self.memory.dma_was_halted = true;
                            self.mem_dma_release_frozen();
                            return;
                        }
                    } else {
                        self.memory.dma_was_halted = true;
                        self.mem_dma_release_frozen();
                        return;
                    }
                }
            } else if self.memory.dma_was_halted {
                self.memory.dma_was_halted = false;
                if OAMDMA_HALT_GRACE != 0 {
                    self.dma_halt_grace = 0;
                }
                if OAMDMA_HALT_PAUSE == 1 {
                    cycles += OAMDMA_WAKE_EXTRA;
                }
            } else {
                if OAMDMA_HALT_GRACE != 0 {
                    self.dma_halt_grace = 0;
                }
                if OAMDMA_HALT_PAUSE == 3 {
                    return;
                }
            }
        }
        for _ in 0..cycles {
            if self.memory.requested_oam_dma {
                self.memory.next_dma_counter += 1;
                let start: isize = if CGB_OAM_DMA_START_T != 8 {
                    if self.console_is_cgb() { CGB_OAM_DMA_START_T } else { 8 }
                } else {
                    8
                };
                if self.memory.next_dma_counter as isize == start {
                    if OAM_SCAN_DMA_LOCK != 0 {
                        self.fifo_oam_lock_change(true);
                    }
                    self.memory.requested_oam_dma = false;
                    self.memory.current_dma_source = (self.memory.dma as u16) << 8;
                    self.memory.dma_position = 0;
                    self.memory.internal_dma_timer = 0;
                    self.memory.dma_busy = false;
                    self.mem_dma_classify();
                }
            }
            if self.memory.dma_position <= 0xA0 {
                if (self.memory.internal_dma_timer & 3) == 0 {
                    if self.memory.dma_position < 0xA0 && (VDMA_OAM_BUS_CAPTURE == 0 || !self.memory.vdma_bus_hold) {
                        if self.memory.dma_openbus {
                            self.memory.dma_latch = 0xFFu8;
                        } else {
                            let mut src = self.memory.current_dma_source + self.memory.dma_position as u16;
                            if src >= 0xE000 {
                                src &= !0x2000;
                            }
                            self.memory.dma_latch = self.read_byte(src);
                        }
                        let addr = 0xFE00 + self.memory.dma_position as u16;
                        let latch = self.memory.dma_latch;
                        self.write_byte(addr, latch);
                    }
                    self.memory.dma_position += 1;
                    if OAM_SCAN_DMA_LOCK != 0 && self.memory.dma_position > 0xA0 && self.memory.dma_busy {
                        self.fifo_oam_lock_change(false);
                    }
                    self.memory.dma_busy = self.memory.dma_position <= 0xA0;
                }
                self.memory.internal_dma_timer += 1;
            }
        }
    }
}

// OAM DMA does not step through a speed-switch stall: no bus cycles while the CPU
// clock is off (as at HALT). The timer is a separate domain and keeps counting.
// Pinned by gambatte oamdma/oamdmasrcC0_speedchange_readC000 and
// dma/hdma_transition_speedchange_oamdma.
knob!(SPEED_SWITCH_FREEZES_OAM_DMA: isize = 1);
knob!(SPEED_SWITCH_OAM_DMA_HANDBACK_T: isize = 4);

// The stall in cycles of the CPU clock at the speed switched to, so a to-single
// switch takes twice the real time. 2^17: gambatte speedchange_tima00_* count
// +128 TIMA ticks at TAC=$04. Pinned to one M-cycle both sides by daid
// speed_switch_timing_* and AGE spsw-*. Pan Docs ("FF4D - KEY1") says 2050
// M-cycles; the tests measure 2^17.
knob!(SPEED_SWITCH_STALL_CPU: isize = 131072);

// Dots the PPU advances across the stall beyond the CPU clock's count. daid
// speed_switch_timing_ly/_stat pin 65548 dots across a to-double switch (65536 +
// 12); those ROMs HALT before the STOP, so 12 is 8 for the switch plus the
// halt-exit M-cycle CGB_HALT_PPU_LEAD owns. The gambatte speedchange*_ly44_m3*
// ladder, which never halts, measures 8. Pinned to one dot both sides.
knob!(SPEED_SWITCH_PPU_EXTRA_DOTS: isize = 12 - 4 * CGB_HALT_PPU_LEAD);

pub const SS_EXTRA_SINGLE_SAME: isize = -9999;

// The same for a switch ending in single speed. The ly44_m3 ladder measures 8,
// 11, 19, 22, 30 dots = A, A+B, 2A+B, 2A+2B, 3A+2B, so A = 8, B = 3: a to-single
// switch leaves the PPU grid 3 dots off the CPU's. Open: gambatte lcd_offset
// wants A+B = 0 mod 4.
knob!(SPEED_SWITCH_PPU_EXTRA_DOTS_SINGLE: isize =
    if CGB_HALT_PPU_LEAD != 0 { 3 } else { SS_EXTRA_SINGLE_SAME });

// The timer/serial/OAM-DMA domain runs during the stall (gambatte
// speedchange_tima00_*). Pan Docs' "DIV does not tick" is about the STOP leaves;
// the switch leaf is a HALT (Pan Docs' STOP chart). DIV is still reset at the
// switch, before the stall.
knob!(SPEED_SWITCH_STALL_RUNS_CPU_CLOCK: isize = 1);

impl GbMemory {
    #[inline]
    pub fn spsw_extra_dots(&self) -> isize {
        const EXTRA_SINGLE: isize = if SPEED_SWITCH_PPU_EXTRA_DOTS_SINGLE != SS_EXTRA_SINGLE_SAME {
            SPEED_SWITCH_PPU_EXTRA_DOTS_SINGLE
        } else {
            SPEED_SWITCH_PPU_EXTRA_DOTS
        };
        if self.current_speed == 1 { SPEED_SWITCH_PPU_EXTRA_DOTS } else { EXTRA_SINGLE }
    }
}

impl Gb {
    pub fn mem_tick_stalled(&mut self, cycles: isize, first_chunk: bool, ppu_hold: isize) {
        self.sched_tick(cycles);
        if SPEED_SWITCH_STALL_RUNS_CPU_CLOCK != 0 {
            self.timer_tick(cycles);
            if SPEED_SWITCH_FREEZES_OAM_DMA == 0 {
                self.mem_dma_tick(cycles);
            } else if SPEED_SWITCH_OAM_DMA_HANDBACK_T != 0 && first_chunk {
                self.mem_dma_tick(SPEED_SWITCH_OAM_DMA_HANDBACK_T);
                if !self.memory.requested_oam_dma {
                    self.mem_dma_release_frozen();
                }
            }
        }
        let extra = if first_chunk { self.memory.spsw_extra_dots() } else { 0 };
        let ppu_cycles = (cycles >> self.memory.current_speed) + extra - ppu_hold;
        self.fifo_tick(ppu_cycles);
        if first_chunk {
            let dots = if self.memory.current_speed == 1 { APU_SPSW_EXTRA_DOTS } else { APU_SPSW_EXTRA_DOTS_SINGLE };
            self.apu_stall_extra(dots);
            self.apu_spsw_rephase();
        }
        if CGB_LYC_EDGE_DEFER && CGB_LYC_EDGE_POLL && self.memory.lyc_edge_owed {
            self.memory.lyc_edge_owed = false;
            self.ppu_handle_stat_interrupt();
        }
    }
}

// An interrupt during the stall ends it, as it ends any HALT. c-sp
// speed-switch/caution/spsw-interrupts-*: a timer overflowing mid-stall reads
// DIV = $10 on hardware; a full 2^17 stall can only give $00.
knob!(SPEED_SWITCH_STALL_ENDS_ON_IRQ: isize = 1);
// The stall is the switch leaf's CGB HALT, so it holds the PPU back like any CGB
// halt (CGB_HALT_PPU_LEAD): its first M-cycle runs no dots and the wake pays them
// back. A STAT or VBlank wake lands one M-cycle later, a timer wake does not
// move. DocBoy `double_speed/interrupts/speed_switch_to_*_interrupt_*` (CGB E);
// timer half: c-sp `spsw-interrupts-*` (hardware-checked).
knob!(SPEED_SWITCH_HALT_PPU_LEAD: isize = 1);
// The stall's HALT also checks for an interrupt before its first M-cycle, so a
// request rising inside STOP (after the leaf choice saw none) ends it with no
// stall cycle spent. By then the PPU has run the switch's extra dots less the
// held-back ones (6 into double speed, none into single; the 6 pinned both
// sides). DocBoy `speed_switch_to_double_interrupt_*_aligned_with_stop_nops_*`
// (CGB E).
knob!(SPEED_SWITCH_ENTRY_IRQ_CHECK: isize = 1);

impl Gb {
    pub fn mem_stall_until_irq(&mut self, stall_cycles: isize, ppu_debt: &mut isize) -> isize {
        const STEP: isize = 4;
        let irq = &self.interrupts;
        if !(irq.vblank_enabled
            || irq.lcd_stat_enabled
            || irq.timer_enabled
            || irq.serial_enabled
            || irq.joypad_enabled)
        {
            self.mem_tick_stalled(stall_cycles, true, 0);
            return stall_cycles;
        }
        let hold: isize =
            if SPEED_SWITCH_HALT_PPU_LEAD != 0 { CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed } else { 0 };
        let mut pre: isize = 0;
        if SPEED_SWITCH_ENTRY_IRQ_CHECK != 0 {
            pre = core::cmp::max(0, self.memory.spsw_extra_dots() - hold);
            if pre > 0 {
                self.fifo_tick(pre);
            }
            if self.interrupts.interrupt_ready() {
                let short = core::cmp::min(0, self.memory.spsw_extra_dots() - hold - pre);
                self.mem_tick_stalled(0, true, hold + pre + short);
                *ppu_debt = hold + short;
                return 0;
            }
        }
        let mut done: isize = 0;
        while done < stall_cycles {
            let n = core::cmp::min(STEP, stall_cycles - done);
            let first = done == 0;
            self.mem_tick_stalled(n, first, if first { hold + pre } else { 0 });
            done += n;
            if self.interrupts.interrupt_ready() {
                if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 {
                    if !self.halt_serial_tail_blind() {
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
}

// Leaving STOP mode restarts the oscillator as the KEY1 switch does: the CPU
// waits SPEED_SWITCH_STALL_CPU clocks run as the switch's stall (timer on, OAM
// DMA frozen), and the PPU takes one M-cycle more, the key edge's. DocBoy DMG
// `ppu/interactive/stop_read_{ly,stat}_*`, `stop_trigger_interrupt` (0, 3, 5 and
// 8 extra dots fail; the timer taking the extra M-cycle fails
// `stop_read_tima_*_round1`). Whether the timer runs the 2^17 is unpinned
// (tools/gbprobe/probe_l_stopwake.gb).
knob!(STOP_EXIT_RESTART: isize = 1);

impl Gb {
    pub fn stop_mode_exit(&mut self) {
        if STOP_EXIT_RESTART != 0 {
            let hdma_live = self.ppu.hdma_active;
            if hdma_live {
                self.hdma_switch_stall = true;
            }
            let dots = 4 >> self.memory.current_speed;
            self.fifo_tick(dots);
            self.mem_tick_stalled(SPEED_SWITCH_STALL_CPU, false, 0);
            if hdma_live {
                self.hdma_switch_stall = false;
                self.ppu_hdma_wake(0i32);
            }
            self.wl_mark = self.scheduler.cycles;
        }
    }
}

// A cartridge clock (MBC3, HuC3, TAMA5) keeps counting in STOP. Pan Docs, "MBC3":
// the "RTC requires an external 32.768 kHz Quartz Oscillator", so stopping the
// console's oscillator cannot stop it. STOP freezes the scheduler, so each STOP
// step moves the RTC-second event on by hand. DocBoy
// `mbc/mbc3/interactive/mbc3_rtc_gb_stopped_recover`.
knob!(STOP_RTC_RUNS: isize = 1);

impl Gb {
    /// One step in STOP mode: the machine clock is stopped (Pan Docs, "Using the STOP
    /// Instruction"); only a cartridge clock ticks. The rest paces the frontend:
    /// step_frame waits for `frame`, which a frozen PPU never sets.
    pub fn mem_tick_stopped(&mut self) {
        self.ppu.dots_since_frame += 4 >> self.memory.current_speed;
        if self.ppu.dots_since_frame >= DOTS_PER_FRAME as i32 {
            self.ppu.dots_since_frame = 0;
            self.ppu.frame = true;
        }
        if STOP_RTC_RUNS != 0 {
            let due = self.scheduler.pending_at(EventType::RtcSecond);
            if due != CycleCount::MAX {
                if due <= self.scheduler.cycles + 4 {
                    self.scheduler.clear(EventType::RtcSecond);
                    if matches!(self.cartridge.kind, MbcKind::Mbc3(_)) {
                        self.rtc_tick();
                    } else if matches!(self.cartridge.kind, MbcKind::Huc3(_)) {
                        self.huc3_rtc_tick();
                    } else if matches!(self.cartridge.kind, MbcKind::Tama5(_)) {
                        self.tama5_rtc_tick();
                    }
                } else {
                    let now = self.scheduler.cycles;
                    self.scheduler.advance_pending(EventType::RtcSecond, now, 4);
                }
            }
        }
        #[cfg(feature = "test_harness")]
        {
            if let Some(f) = GB_HARNESS_INPUT.with(|c| c.get()) {
                f(self, true);
            }
        }
    }

    /// The panel during STOP (Pan Docs; daid stop_instr*): DMG blanks white; CGB with
    /// the LCD on shows black, except in mode 3, where the image holds. The mode is
    /// sampled on the STOP fetch.
    pub fn stop_panel(&mut self) {
        if !self.ppu.lcd_enabled() || !self.cgb_enabled {
            self.ppu_blank_frame();
        } else if self.ppu.mode_flag() != 3 {
            for i in 0..self.ppu.framebuffer.len() {
                self.ppu.framebuffer[i] = 0u16;
            }
            self.ppu.panel_blank = false;
            self.ppu.frame = true;
            self.ppu.dots_since_frame = 0;
        }
    }
}

// SPEED_SWITCH_IRQ_LEAF_HOLD_T for the leaf Pan Docs' STOP chart defines: a
// switch with an interrupt pending and IME clear ("mode doesn't change, DIV is
// reset, CPU speed changes"). c-sp's measurements behind
// SPEED_SWITCH_IRQ_LEAF_HOLD_T are on the IME-set "glitches" leaf. DocBoy
// `*_aligned_with_stop_nops_*` (CGB E, IME clear) want 5..8 T; 4 and 9 fail. CGB
// B/C unmeasured, same value. On the glitch leaf DocBoy's `*_ime1_*` want 8 where
// c-sp's CGB-E measurement says 4 (docs/dev/gb-failure-triage.md I7).
knob!(SPEED_SWITCH_IME0_LEAF_HOLD_T: isize = 8);

// 1: the two-byte STOP-mode leaf runs its operand M-cycle, whole machine
// ticking, before the clock stops; the DIV reset lands at its end, one M-cycle
// after the fetch (as SPEED_SWITCH_DIV_RESET_T). 2: tick only the divider. 0:
// reset at the fetch. DocBoy `*stop_read_tima_*` read TIMA one higher after the
// wake (the 262 kHz tap rises in that M-cycle; 1 or 2 pass);
// `dma/interactive/dma_stop_during_transfer_timing_round2` wants the OAM DMA one
// byte further on, which only 1 gives.
knob!(STOP_MODE_OPERAND_MCYCLE: isize = 1);

impl Gb {
    /// STOP ($10). Returns whether the byte after the opcode is consumed. Pan Docs'
    /// STOP flow chart ("Reducing Power Consumption"), sampled at the fetch:
    ///   button held, IRQ pending: 1 byte,  mode unchanged, DIV not reset
    ///   button held, no IRQ:      2 bytes, HALT mode,      DIV not reset
    ///   no switch, IRQ pending:   1 byte,  STOP mode,      DIV reset
    ///   no switch, no IRQ:        2 bytes, STOP mode,      DIV reset
    ///   switch, no IRQ:           2 bytes, HALT mode,      DIV reset, speed changes
    ///   switch, IRQ pending:      1 byte,  mode unchanged, DIV reset, speed changes
    /// A held button beats a requested switch. The chart's IME split on the last leaf
    /// ("glitches non-deterministically") takes the defined leaf. Not modelled:
    /// whether the skipped byte is read.
    pub fn stop_instr(&mut self) -> bool {
        self.fifo_sync();
        self.wl_mark = self.scheduler.cycles;
        let button_held = self.joypad.joypad_lines() != 0x0Fu8;
        let irq_pending = self.interrupts.interrupt_ready();
        let result = !irq_pending;

        if button_held {
            if !irq_pending {
                self.cpu.halted = true;
            }
            return result;
        }

        if self.memory.requested_speed_switch && self.cgb_enabled {
            self.memory.requested_speed_switch = false;
            if HDMA_SPEEDSWITCH_KILL_W != 0 && HDMA_HALT_REQ == 0 && self.ppu.hdma_active {
                self.ppu.hdma_kill_from = self.ppu.cycle_counter;
            }
            // The switch resets DIV (Pan Docs' chart), through the timer so the divider's
            // consumers see a write at the old speed (SPEED_SWITCH_DIV_RESET_T).
            self.timer_speed_switch_div_reset();
            let old_speed = self.memory.current_speed;
            self.memory.current_speed ^= 1;
            self.memory.ppu_mdot_shift = self.memory.current_speed as isize;
            let new_speed = self.memory.current_speed;
            self.apu_rescale_speed(old_speed, new_speed);
            self.scheduler.set_speed(new_speed);
            self.scheduler.clear(EventType::ApuFrameSeq);
            let phase = self.apu_div_phase();
            self.scheduler.schedule(phase, EventType::ApuFrameSeq);
            if SPEED_SWITCH_IRQ_LEAF_HOLD_T != 0 && irq_pending {
                let hold: isize = if !self.cpu.ime {
                    SPEED_SWITCH_IME0_LEAF_HOLD_T
                } else if self.quirks.spsw_irq_leaf_hold_short {
                    SPEED_SWITCH_IRQ_LEAF_HOLD_T / 2
                } else {
                    SPEED_SWITCH_IRQ_LEAF_HOLD_T
                };
                self.timer.hold_t = hold;
                if SPEED_SWITCH_LEAF_PPU != 0 && hold > 0 && (!self.cpu.ime || SPEED_SWITCH_LEAF_PPU_IME1 != 0) {
                    let extra = self.memory.spsw_extra_dots();
                    self.fifo_tick(extra);
                    self.memory.ppu_mdot_shift = PPU_SIT_OUT;
                }
            }
            if !irq_pending {
                const STALL_CYCLES: isize = SPEED_SWITCH_STALL_CPU;
                let mut spent = STALL_CYCLES;
                let mut ppu_debt: isize = 0;
                // `hdma_live` is declared inside `when HDMA_HALT_REQ != 0`
                // in Nim and read by the second such block; hoisted here.
                let mut hdma_live = false;
                if HDMA_HALT_REQ != 0 {
                    hdma_live = self.ppu.hdma_active;
                    if hdma_live {
                        self.hdma_switch_stall = true;
                        self.ppu.hdma_halt_dot = self.ppu.cycle_counter;
                        if self.ppu.hdma_block_due
                            && self.ppu.hdma_due_deadline != i32::MAX
                            && !self.gdma_req
                            && !self.hdma_start_req
                        {
                            if self.ppu.hdma_due_deadline <= self.ppu.cycle_counter + self.hdma_halt_mdots() {
                                self.ppu_hdma_halt_takenuest();
                            } else {
                                self.ppu.hdma_due_deadline = i32::MAX;
                            }
                        } else {
                            self.hdma_halt_open = true;
                        }
                    }
                }
                if SPEED_SWITCH_STALL_RUNS_CPU_CLOCK != 0 {
                    if SPEED_SWITCH_STALL_ENDS_ON_IRQ != 0 {
                        spent = self.mem_stall_until_irq(STALL_CYCLES, &mut ppu_debt);
                    } else {
                        self.mem_tick_stalled(STALL_CYCLES, true, 0);
                    }
                } else {
                    self.scheduler.clear(EventType::ApuFrameSeq);
                    self.mem_tick_stalled(STALL_CYCLES, true, 0);
                    let phase = self.apu_div_phase();
                    self.scheduler.schedule(phase, EventType::ApuFrameSeq);
                }
                if HDMA_HALT_REQ != 0 && hdma_live {
                    self.hdma_switch_stall = false;
                    self.hdma_halt_open = false;
                    let lead_paid = (CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed) as i32 - ppu_debt as i32;
                    if HDMA_WAKE_BLIND_DOTS > 0 {
                        self.hdma_wake_dot = if spent < STALL_CYCLES {
                            self.ppu.cycle_counter
                        } else {
                            self.ppu.cycle_counter - HDMA_WAKE_BLIND_DOTS as i32 - 1i32
                        };
                    }
                    if self.hdma_halt_taken {
                        self.ppu_hdma_pay_halt_request();
                        self.hdma_latch_run = true;
                    } else {
                        self.ppu_hdma_wake(lead_paid);
                    }
                }
                if ppu_debt != 0 {
                    self.mem_tick_ppu(ppu_debt, true);
                }
                self.memory.cycle_tick_count += spent;
            }
            return result;
        }

        if STOP_MODE_OPERAND_MCYCLE == 1 {
            if result {
                self.mem_tick_components(4, true, false);
            }
        } else if STOP_MODE_OPERAND_MCYCLE == 2 && result {
            self.timer_tick(SPEED_SWITCH_DIV_RESET_T);
        }
        self.timer_write(0xFF04, 0);
        self.cpu.halted = true;
        self.cpu.locked = true;
        self.cpu.stopped = true;
        self.stop_panel();
        result
    }
}
