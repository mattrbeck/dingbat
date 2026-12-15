//! gb.nim's compile-time constants (its lines up to the type section).
//!
//! Clean-room (derived from test ROM sources/outputs and dingbat's own trace
//! runs; no emulator source consulted): the CGB line-end group,
//! STAT_LYC_LY_LEAD_DOTS, VBLANK_IRQ_LEAD, LYC_STEPPED_VBLANK_SHUT,
//! LCDON_M0_LAG_DS, STAT_WRITE_LCD_OFF, LYC_PARK_OPEN_DMG, M0_REQ_LAST_PX,
//! STAT_GLITCH_M0_LEAD, STAT_M1_LEAD and IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD.

// LY advances that open the LY = LYC comparator's blind window
// (ly_advance_close): -1 none, 0 rendered-line boundaries, 1 also vblank line
// to vblank line, 2 also the mode 0 -> 1 entry on line 144. Pinned by gambatte
// `m1/*` and `lcdirq_precedence/*`.
knob!(LY_BLIND_SCOPE: isize = 2);

knob!(IF_READ_SAMPLE_T: isize = 0);
// Double speed: an IF read whose M-cycle starts on the line-144 OAM pulse's dot
// sees the pulse (1) or not (0). 1 fails gambatte
// `lcd_offset/offset1_lyc99int_m2irq_count_ds_1` [cgb].
knob!(IF_READ_M2_144_TIE_DS: isize = 0);

// M-cycles by which a running CPU's dispatch sees a TIMA overflow before the
// reload raises IF bit 2; irq_read and the halted wake are untouched. Pinned by
// GBMicrotest `int_timer_*` and mooneye-wilbertpol `timer/timer_if`.
knob!(TIMER_IRQ_RUN_LEAD: isize = 1);
knob!(STAT_IRQ_LEAD: isize = 0);
// The LYC source's STAT_IRQ_LEAD: values on both sides of 0 fail (see
// STAT_M2_LEAD, ppu.rs).
knob!(STAT_LYC_LEAD: isize = 0);
knob!(STAT_M0_TAIL_SPEED_SCALED: bool = false);

// CPU T-cycles (not dots) by which the mode-0 STAT source leads the mode 3 -> 0
// flag; mode 3's end does not move. tools/gbppu/gam_dispatch.py reads the
// mode-0 dispatch 2 dots late from the second line after LCD enable on. A flat
// dot count fails gambatte `sprites/*_m3stat_ds_1`; M3_END_EARLY moves the
// readable field too and fails GBMicrotest `poweron_stat_*`.
knob!(STAT_M0_LEAD_T: isize = 2);
// With a double-speed mode-0 lead, 2 is what AGE `stat-interrupt/stat-int`
// wants (the dispatch grid is on odd dots). Not for other STAT rises: that fails
// the same ROM's mode 2 and mode 1 cases.
knob!(STAT_DISPATCH_MIN_AGE_DS: isize = 0);
// DMG: the four enable bits of a STAT write reach the line together; the line
// is a level OR into an edge detector, so bit 3 falling before bit 6 rises
// would make a false edge (gambatte `miscmstatirq/lycstatwirq_*` writes $40
// over $48). Pinned by gambatte `m0enable/disable_scx*_1`.
knob!(STAT_ENABLE_LATENCY: isize = 0);
// 4 fails gambatte `m0enable/disable*_2` [cgb]; 0 fails
// `m0enable/disable_scx{1,2,5}_1`.
knob!(CGB_STAT_ENABLE_LATENCY: isize = 2);

// A CGB LYC write reaches the comparator at the M-cycle boundary, not at the
// top of its M-cycle as on DMG: wilbertpol `gpu/ly_lyc*_write` needs one NOP
// fewer on `-C` than on `-GS`; gambatte `lycEnable/ff45_enable_weirdpoint_*`
// agrees. A boundary cannot tell 4 dots from 2 (the `lcdoffset1` tests ask).
knob!(CGB_LYC_WRITE_DEFER: bool = true);
// The readable coincidence bit's edge lands at the boundary of the M-cycle
// after the byte (wilbertpol `ly_lyc*_write-C`); a one-shot GbLycEdge event,
// not a per-M-cycle poll, which would put a test on every machine's tick path.
knob!(CGB_LYC_EDGE_DEFER: bool = true);
knob!(CGB_LYC_EDGE_POLL: bool = false);
// 8, not 4: the event is booked after the bus tick has moved the scheduler to
// the next M-cycle, and dispatch is at the top of an M-cycle before its dots.
knob!(CGB_LYC_EDGE_SCHED_T: isize = 8);
// Off: the wilbertpol ROMs are single-speed and gambatte `lycEnable/*_ds_*` is
// worse with it. Unmeasured.
knob!(CGB_LYC_WRITE_DEFER_DS: bool = false);

// The line end as the CGB's STAT line sees it: docs/dev/gb-derivations.md
// "A CGB STAT write across a line's end" and the sections after it.
// false fails seven gambatte [cgb] tests (`lycEnable/ff41_disable_2`,
// `m1/ly143_late_m{0,2}enable_2`, ...).
knob!(CGB_LINE_END_STEPS: bool = true);
// 3 (the DMG's STAT_M2_PULSE) fails gambatte `m2enable/late_enable_lcdoffset2_2`
// [cgb]; -1 fails seven; 0..2 are indistinguishable. Double speed keeps
// STAT_M2_PULSE.
knob!(CGB_M2_PULSE_SS: isize = 2);
// 2 fails gambatte `m1/ly143_late_m2enable_ds_lcdoffset1_2` [cgb]; -1 fails
// four; 0 and 1 are indistinguishable.
knob!(CGB_M2_144_PULSE_DS: isize = 1);
// Pinned by gambatte `miscmstatirq/lycstatwirq_trigger_ly00_10_50_*` [cgb].
knob!(CGB_M1_FALL_FIRST: bool = true);
// Pinned by gambatte `lycEnable/late_ff41_enable_ds_1` [cgb]. Not on line 143,
// where mode 0 outlasts the landing.
knob!(CGB_M0_FALL_DS_FIRST: bool = true);
knob!(CGB_LYC153_SRC_HOLD: bool = true);
// -1 fails gambatte `lycEnable/lyc153_late_ff41_enable_*` [cgb]. Positive
// values are inert: a later write's enables are next looked at past the
// snapback's window (LYC_RELATCH_DOT).
knob!(CGB_LYC153_HOLD_PAST: isize = 0);
// GB.stat_hold bits
pub const STAT_HOLD_M0: u8 = 1u8;
pub const STAT_HOLD_M2_144: u8 = 2u8;
pub const STAT_LAND_AFTER: u8 = 4u8;
pub const STAT_LYC153_HELD: u8 = 8u8;
pub const STAT_M0_GONE: u8 = 16u8;
// docs/dev/gb-derivations.md "CGB LYC write: a sampled comparator".
knob!(CGB_LYC_CMP_LATCH: bool = true);
knob!(CGB_LYC_LAND_T: isize = 2);
knob!(CGB_LYC_LATCH_PHASE: isize = 0);
knob!(CGB_LYC_BRIDGE: isize = 1);

pub const STAT_ENABLE_EARLY: bool = STAT_ENABLE_LATENCY < 4 || CGB_STAT_ENABLE_LATENCY < 4;

// STAT_M0_LEAD_T must not run through the other boundary hooks: it would drop
// the mode-0 source early at the line boundary (gambatte `m0enable/disable_scx*`).
knob!(STAT_M0_LEAD_DOMAIN: bool = STAT_IRQ_LEAD != 0 || STAT_LYC_LEAD != 0);

// Off: tools/gbppu/gam_dispatch.py reads the LCD-on line's dispatch as exact.
knob!(STAT_M0_LEAD_FIRST_LINE: bool = false);

// Dot 454, half a CPU M-cycle before the line ends. gambatte
// `lycEnable/ff45_enable_weirdpoint_*` [cgb] is quiet exactly for writes landing
// on 451..454; 1 and 3 each fail dozens of `lcd_offset/*` tests.
knob!(STAT_LYC_LY_LEAD_DOTS: isize = 2);
// Every other value fails dozens to hundreds of `_ds_` tests
// (`lcd_offset/offset1_*_ds_*`). Half an M-cycle is one dot here; the
// single-speed lead is not a dot count to carry over.
knob!(STAT_LYC_LY_LEAD_DS: isize = 0);
// 0 (the request on the boundary) fails gambatte
// `m1/lycint_vblankirq_late_retrigger_2` and DocBoy
// `double_speed/interrupts/single_speed_interrupt_vblank_c`.
knob!(VBLANK_IRQ_LEAD: isize = 1);
// Opening the blind window on a vblank boundary whose comparator already
// stepped drops and re-raises the new match two dots after it rose, a second
// request: gambatte `ly0/lycint152_lyc153irq_late_retrigger_2` (both devices).
knob!(LYC_STEPPED_VBLANK_SHUT: isize = 1);
// Scheduler cycles; 5..8 are one value (one double-speed M-cycle behind the
// flag, where every later line leads it). gambatte
// `enable_display/ly0_m0irq_scx*_ds_{1,2}` [cgb]: 0..4 fail `_ds_1`, 9 up `_ds_2`.
knob!(LCDON_M0_LAG_DS: isize = 8);
// The lock shuts one CPU M-cycle and a dot past the mode-3 flag edge (5 dots
// single speed, 3 double). gambatte `enable_display/ly0_late_vramw_2` [cgb]
// (the DMG drops that write, the CGB takes it); the width by DocBoy
// `double_speed_ppu_vram_write_block_timing_ly0_1_out_of_4` (CPU CGB E).
knob!(VRAM_WRITE_LINE0_CGB_GRACE: isize = 1);
// Pinned only by DocBoy `double_speed_ppu_vram_write_block_timing_ly0_3_out_of_4`
// (lead 2..3 pass); no single-speed test reaches it.
knob!(VRAM_WRITE_LINE0_OPEN_LEAD: isize = 1);
// gambatte `lycEnable/lcdoff_lycirqen_*`; docs/dev/gb-derivations.md "A STAT
// write with the LCD off meets the comparator's frozen answer".
knob!(STAT_WRITE_LCD_OFF: isize = 1);
// Shut keeps a carried match (LYC = LY, LYC + 1 written) one level: gambatte
// `lycEnable/ff45_enable_weirdpoint_3` [dmg]; with no match to carry it opens:
// `miscmstatirq/lycwirq_trigger_m0_late_ly44_lyc45_4` [dmg]. CGB: CGB_LYC_BRIDGE.
knob!(LYC_PARK_OPEN_DMG: isize = 1);
// An object at X = 167 or WX = 166 holds the flag at 3 but not the request:
// gambatte `sprites/10spritesPrLine_10xposA7_m0irq_*`, `window/m2int_wxA6_m0irq*`;
// docs/dev/gb-derivations.md "The mode-0 request does not wait".
knob!(M0_REQ_LAST_PX: isize = 1);
// The DMG STAT-write bug's $FF phase finds the mode-0 source from the flag's dot
// or the dot before, not on the source's own rise dot. gambatte
// `miscmstatirq/m0statwirq_scx*_2` [dmg], DocBoy
// `dmg/stat_write_bug/stat_write_bug_hblank_scx*`.
knob!(STAT_GLITCH_M0_LEAD: isize = 1);
// 0 (the source at line 144's first dot) fails ten gambatte tests
// (`m1/lycint143_m1irq_late_retrigger_2`, `m1/m1irq_m0disable_*`, ...).
knob!(STAT_M1_LEAD: isize = 1);
pub const STAT_LYC_LY_LEAD_ANY: bool = STAT_LYC_LY_LEAD_DOTS != 0 || STAT_LYC_LY_LEAD_DS != 0;
pub const STAT_IRQ_SPLIT: bool =
    STAT_IRQ_LEAD != 0 || STAT_LYC_LEAD != 0 || STAT_M0_LEAD_T != 0 || STAT_LYC_LY_LEAD_ANY;
const _: () = assert!(
    STAT_IRQ_LEAD == 0 || STAT_LYC_LEAD == 0 || STAT_IRQ_LEAD == STAT_LYC_LEAD,
    "STAT_IRQ_LEAD and STAT_LYC_LEAD drive one domain: set one, or set both equal"
);
pub const STAT_DOMAIN_LEAD: isize = if STAT_IRQ_LEAD > STAT_LYC_LEAD { STAT_IRQ_LEAD } else { STAT_LYC_LEAD };

// Bracketed on both sides at each speed (stat_read_mode).
knob!(STAT_READ_SAMPLE: isize = 2);
knob!(STAT_READ_SAMPLE_DS_ADD: isize = 1);

// 0: the DMG field lag is the OAM source arriving an M-cycle late
// (STAT_M2_LEAD). Brackets if revisited: gambatte `m2int_m3stat/scx/*` (field,
// no objects) against `m0enable/disable_scx*` (interrupt) and
// `sprites/*_m3stat_2` (field, objects).
knob!(STAT_M0_FIELD_TAIL: isize = 0);
// At 1 the gambatte `m2int_m3stat` ladder's `_2` members fail on CGB.
knob!(STAT_M0_FIELD_TAIL_CGB: isize = 0);
// `LD A,(C)` / `LD A,(HL)` read IO on M2 and want the tail (gambatte `m3stat`);
// `LDH A,(n)` reads on M3 and must not (GBMicrotest `win*_{a,b}`).
knob!(STAT_M0_TAIL_MAX_MC: isize = 2);
// Objects only: absorbing the window's penalty too fails gambatte `window/*`.
knob!(STAT_M0_FIELD_TAIL_ABSORB: bool = true);
// Must stay 0: gambatte `m2int_m2stat/m2int_{,scx4_}m2stat_ds_2`.
knob!(STAT_MODE3_LAG: isize = 0);
// gambatte `halt/lycirq_m2stat_2` asks for -1, but `m2int_m2stat_1` and others
// fail it, all object-free.
knob!(STAT_MODE3_LAG_CGB: isize = 0);

pub const STAT_M0_TAIL_ANY: bool = STAT_M0_FIELD_TAIL != 0 || STAT_M0_FIELD_TAIL_CGB != 0;

pub const STAT_NO_HOLD: i32 = -1024i32;

// No value works: gambatte `gdma_cycles_*` residuals track SCX, so they are the
// mode 3 -> 0 edge, not setup.
knob!(GDMA_SETUP_MCYCLES: isize = 0);

// The shift clock toggles on a falling edge of a bit of (divider + tap). A
// plateau at [4, 7] on each SoC (gambatte `serial/*`, mooneye
// `boot_sclk_align-dmgABCmgb`); re-seeding the boot divider instead fails
// GBMicrotest `timer_tima_phase_*` and gambatte `div`.
knob!(SERIAL_TAP_DMG: isize = 4);
knob!(SERIAL_TAP_CGB: isize = 4);

// With 0 the DMG and CGB boot ROMs hand off 4 T short of mooneye
// `boot_div-dmgABCmgb` (0xABC8) and `misc/boot_div-cgbABCDE` (0x2674, both
// hardware-verified) while the PPU phase already matches the skip-boot's; 0 and
// 8 both fail.
knob!(BOOT_ROM_DIV_START_T: isize = 4);

// 0: a CPU access is ordered before its M-cycle's tap edge, which lands on the
// M-cycle's last T. Pinned by gambatte `serial/start_wait_read_*` (reads) and
// `serial/nopx1_*` (writes); serial_if_write_fixup by
// `serial/start_wait_clear_if_read_if_*`.
knob!(SERIAL_CPU_SAMPLE_T: isize = 0);

// 1: an OAM write asks the lock after its M-cycle's dots, where a read samples:
// AGE `oam/oam-write-cgbBCE` (mode 2 and mode 0 edges, CGB B, C, E, both
// speeds). Sampled at the start, both edges read 3 dots late at single speed
// and mode 2 a whole M-cycle late at double.
knob!(OAM_WRITE_SAMPLE_END: isize = 1);

// The CGB leaves a halt later than the DMG (gambatte `halt/lycirq_m2stat_2`,
// `halt/m1int_ly_2`) but spends no time doing it: gambatte `tima/*` fails with
// any charge. The shape is a phase, CGB_HALT_PPU_LEAD.
knob!(CGB_HALT_EXIT_MCYCLES: isize = 0);
knob!(CGB_HALT_LEAD_LYC_ONLY: isize = 0);
// A halted CPU's wake lands on the near side of the snapback's LYC_SETTLE_DOTS
// window: daid `ppu_scanline_bgp` (DMG and GBC). At normal speed redundant with
// LYC_SRC_RELATCH_LEAD; the two differ in double speed, where no ROM separates
// them.
knob!(LYC_SETTLE_HALT_SKIP: bool = true);
// With LYC_SETTLE_HALT_SKIP the snapback wake is already an M-cycle early and
// the lead puts it back; exempting it too would move it twice. 0 confirmed on
// AGB by gbprobe page 51 HALTLEAD (docs/dev/flashcart-runbook.md).
knob!(CGB_HALT_LEAD_SKIP_LYC0: isize = if LYC_SETTLE_HALT_SKIP { 0 } else { 1 });
// A halted CGB's PPU runs this many M-cycles behind and gets them back at the
// wake (cpu_halt_tick): a phase, not a charge, so gambatte `tima/*` does not
// move. Bracketed by gambatte `halt/lycirq_m2stat_*` and `halt/m1int_ly_*`;
// pixel-exact on `cgb-acid-hell` (tools/gbppu/hellsrc.py). `strikethrough` sees
// it summed into OBJ_DMA_BUS_LEAD.
knob!(CGB_HALT_PPU_LEAD: isize = 1);
// The OAM DMA unit is clocked by the CPU's bus cycles, so a HALT freezes it.
// Pinned to the byte by gambatte `oamdma/oamdmasrc80_halt_*_read8000` ($81).
knob!(OAMDMA_HALT_PAUSE: isize = 1);
// gambatte `oamdma/oamdma_src8000_srcchange0000_busyinc`; only the bus is
// pinned, the old transfer's last two bytes staying on the old page is
// untested. docs/dev/gb-derivations.md "An FF46 write under a running transfer".
knob!(OAMDMA_RESTART_HANDOVER: isize = 1);
// The HALT's own execute cycle, a bus cycle (it reads the byte after the HALT).
// The sum with OAMDMA_WAKE_EXTRA is pinned at one M-cycle by gambatte
// `oamdma/oamdmasrc80_halt_*_read8000`; `oamdma/oamdma_late_halt_stat_*` puts
// it all here. docs/dev/gb-derivations.md "The OAM DMA unit under a HALT".
knob!(OAMDMA_HALT_GRACE: isize = 1);
knob!(OAMDMA_WAKE_EXTRA: isize = 0);
// gambatte `oamdma/oamdma_late_halt_stat_2` and `oamdma_late_speedchange_stat_2`
// [cgb] (the latter only with obj_fetch_on).
knob!(OAMDMA_FROZEN_RELEASE: isize = 1);
knob!(CGB_OAM_DMA_START_T: isize = 8);
// Pan Docs "Power-Up Sequence": WRAM and HRAM are random; BullyGB's
// InitRAMTest fails on all-zero WRAM. Hardware (tools/gbprobe/roms/wramscan.asm
// and wrambands.asm on AGB and MGB, docs/dev/flashcart-runbook.md): non-uniform
// bytes, 49-53% of bits set, no 256-byte banding. A fixed seed, never an RNG:
// screenshot gates, states and rollback need identical starts. Costs gambatte
// `oamdma_srcFE00_*` / `srcFF00_*`, which read uninitialised $DE00-$DFFF
// through the echo; zeroing those pages would fit the capture rig, not hardware.
knob!(GB_POWERUP_WRAM_PATTERN: isize = 1);
knob!(HDMA_SPEEDSWITCH_KILL_W: isize = 1);
// Flat dots at both speeds. gambatte `dma/hdma_late_disable_*`: one dot after
// the edge cancels, five does not.
knob!(HDMA_DISABLE_GRACE_DOTS: isize = 4);
// Control, off: a grant at any M-cycle boundary takes mealybug
// `dma/hdma_timing-C`'s operand-fetch boundary, which hardware says runs.
knob!(HDMA_STEAL_LEAD_DOTS: isize = -1);
// The CPU hands an owed HBlank block the bus at the end of its next opcode fetch
// or at an instruction boundary (HDMA_GRANT_BOUNDARY_DOTS), never an operand or
// data M-cycle. Pinned two-sided at edge + 4 at both speeds by gambatte
// `dma/hdma_start*` and mealybug `dma/hdma_timing-C`, counted from the fetch.
knob!(HDMA_GRANT_FETCH_DOTS: isize = 4);
// Bracketed [2, 3] by mealybug `hdma_timing-C` and gambatte
// `irq_precedence/late_hdma_vs_*_scx2_*`. Why one dot under the fetch's is
// unknown.
knob!(HDMA_GRANT_BOUNDARY_DOTS: isize = 3);
knob!(HDMA_GRANT_FETCH_HOLD: bool = false);
knob!(HDMA_WRITE_DEFER_LO: isize = 0xFF00);
// gambatte `hdma_late_destl_1`: the block sees the new IO value;
// `hdma_start_*_2`: a VRAM read on the same boundary is pushed past the block.
// $FF00-$FFFF is internal to the CPU, never on the external bus the DMA holds.
knob!(HDMA_WRITE_DEFER_HI: isize = 0xFFFF);
// Paid before the dispatch: the DMA takes the bus ahead of it (gambatte
// `irq_precedence/hdma_vs_m0*`).
knob!(HDMA_STEAL_DELAY_M: isize = 1);
// Per GDMA transfer (per block fails gambatte `gdma_cycles_long*`), per HBlank
// block. One M-cycle: gambatte `*_cycles` intersect at 4 dots single speed and 2
// double, which no flat dot count is. Costs `hdma_late_enable_1` and two
// mealybug `hdma_timing-C` cells that point opposite ways.
knob!(HDMA_BLOCK_OVERHEAD_BUS: isize = 4);
// An OAM DMA slot inside a VRAM DMA block stores the VRAM DMA's byte at
// `hdma_src & 0xFF`; its own slot is consumed, not doubled. gambatte
// `dma/hdma_transition_oamdma_1`, `oamdma/oamdmasrcC000_hdmasrc0000`.
knob!(VDMA_OAM_BUS_CAPTURE: isize = 1);
// The HBlank trigger's edge detector holds a CPU-clocked copy of the mode, so a
// HALT freezes it. gambatte `dma/hdma_m3halt_m0unhalt*`, `dma/hdma_late_m0halt_*`.
knob!(HDMA_HALT_M0_BLIND: isize = 1);
// Bracketed 2 <= lag < 3 by gambatte `hdma_late_m0halt_1` and `_lcdoffset3_2`.
knob!(HDMA_HALT_BLIND_LAG: isize = 2);
// gambatte `hdma_late_m0halt_ds_1` fails with any nonzero value.
knob!(HDMA_HALT_BLIND_LAG_DS: isize = 0);
// Pan Docs FF55: a halted CPU's VRAM DMA does not run, so the block waits for the
// wake and the instruction after the HALT runs twice. gambatte
// `dma/hdma_late_m3halt_m2unhalt_*`, `dma/hdma_late_m3speedchange_*`;
// docs/dev/gb-derivations.md "A HALT's execute cycle is an opcode fetch".
knob!(HDMA_HALT_REQ: isize = 1);
// Bracketed [4, 7] by gambatte `dma/hdma_m0halt_late_m3unhalt_scx1_*`.
knob!(HDMA_WAKE_BLIND_DOTS: isize = 4);
// Bracketed [3, 5] by gambatte `dma/hdma_late_m0unhalt_*`;
// docs/dev/gb-derivations.md "A HALT wake and the HBlank edge detector".
knob!(HDMA_WAKE_M0_MARGIN: isize = 4);
// Places the block's first byte against a concurrent OAM DMA (gambatte
// `oamdma/oamdmasrcC000_hdmasrc0000`): the boundary grant needs the overhead to
// lead; under the fetch grant the grant is the acquire.
knob!(HDMA_OVERHEAD_LEADS: isize = if HDMA_GRANT_FETCH_DOTS >= 0 { 0 } else { 1 });
// 4: two-sided from gambatte `dma/hdma_start*`. Only the data is held; holding
// the whole block fails `hdma_late_disable_*`. The CGB_HALT_PPU_LEAD term: the
// DMA runs on machine time, the window on the pipeline's.
knob!(HDMA_VISIBLE_DOTS: isize = 4 + 4 * CGB_HALT_PPU_LEAD);
// Sub-M-cycle values are not a finer knob: the halt exit is sampled on the
// M-cycle grid.
knob!(CGB_HALT_PPU_LEAD_DOTS: isize = 4 * CGB_HALT_PPU_LEAD);
pub const CGB_HALT_PPU_LEAD_ANY: bool = CGB_HALT_PPU_LEAD_DOTS != 0;

// CGB per-register write latency: docs/dev/gb-derivations.md "The CGB delays a
// mid-line write per register". WX 1 on the AGB: gbprobe page 32 WX photographed
// on an AGB SP fires one band later than 0 predicts (docs/dev/flashcart-runbook.md).
knob!(CGB_WX_LATENCY: isize = 1);
// gambatte `window/late_reenable_scx3_2` (DMG window, CGB none) and DocBoy
// `enable_win_during_pixel_transfer_round1`.
knob!(CGB_WE_ENABLE_LATE: isize = 1);
pub const WIN_LX_OFF_V: i32 = -128i32;
// gambatte `window/late_wx_scx3_2` (WX moved off its match on the match's dot:
// window on CGB, none on DMG) and DocBoy `cgb/ppu/visual/change_wx_glitch_*`.
knob!(CGB_WX_LATE_SS: isize = 1);
// gambatte `scx_during_m3/scx_0761c0` [cgb]; the DMG passes at both. No test
// separates moving the reference on every taken store from only on a wrap.
// docs/dev/gb-derivations.md "The map column's borrow".
knob!(SCX_WRAP_BORROW: isize = 1);
// Only gambatte `window/late_disable_scx5_ds_1` pins it.
knob!(WIN_REVOKE_DS_PUSH: isize = 1);
// gambatte `window/on_screen/wxA6_late_we_reenable_3` [dmg].
knob!(WIN_CARRY_HEAD_DROP: isize = 1);
// Bracketed [2, 2] by DocBoy `cgb/ppu/visual/window_bg_reprise_wx*` and gambatte
// `window/on_screen/wx17_weoff_wxA5_weon` [cgb].
knob!(CGB_WE_DISABLE_LATE: isize = 2);
// 0 holds the tail two dots too long. DocBoy
// `cgb_dmg_mode/ppu/m3_lcdc_win_en_change_multiple_wx_timing_*`.
knob!(WIN_TAIL_PASSED_MATCH: isize = 1);
// Only evidence: DocBoy `cgb_dmg_mode/ppu/visual/m3_lcdc_win_en_change_multiple_wx_*`
// references and a black-box SameBoy (CGB E) run agree the window ends at that
// tile; no test passes on it alone. 1 and 3 move fewer rows to the references.
knob!(CGB_WE_ENABLE_FETCH_LATE: isize = 2);
// Bracketed [2, 3] by gambatte `dma/hdma_pc_7ffe` and
// `dma/hdma_late_enable_ds_lcdoffset1_1`.
knob!(HDMA_START_GRANT_FETCH: isize = 2);
// gambatte `dma/late_gdma_pc_7ffe_1`, DocBoy `cgb/hdma/gdma_*`.
knob!(GDMA_GRANT_FETCH: isize = 1);
// With the LCD off the mode reads 0 (Pan Docs FF41), so the switch-off is one
// last HBlank entry. gambatte `dma/hdma_disable_display_*`.
knob!(HDMA_LCD_OFF_BLOCK: isize = 1);
// DocBoy `cgb/hdma/hdma_source_wram_dma_source_ram_during_pixel_transfer_*`
// leave eight OAM bytes unwritten under a nine-M-cycle block, not nine.
knob!(VDMA_OVERHEAD_FREES_BUS: isize = 1);
// The same DocBoy rows: the free OAM slot falls after the block on the
// fetch-granted SCX values and before it on the boundary-granted ones.
knob!(HDMA_BOUNDARY_ACQUIRE: isize = 1);
// Pan Docs "VRAM source copies garbage"; the cartridge and WRAM are separate
// buses, so after a WRAM/HRAM fetch the pull-ups read $FF. DocBoy
// `cgb/hdma/gdma_source_*`.
knob!(VDMA_BUS_RESIDUE: isize = 1);
// Pan Docs (General-Purpose DMA) says only that the transfer "blindly attempts
// to copy". DocBoy `cgb/hdma/gdma_ppu_on_pixel_transfer_conflict_relaxed_*` (all
// 83; docs/dev/oracles.md); hardware question 21 (gbedge p21 VDMABUS).
knob!(VDMA_M3_PORT: isize = 1);
// DocBoy `cgb/hdma/hdma_ppu_on_turn_off_during_*`.
knob!(HDMA_LCD_OFF_EDGE: isize = 1);
// The LCD-on line has no OAM scan: STAT reads mode 0 until mode 3 (mooneye
// `acceptance/ppu/lcdon_timing-GS`), and the HBlank input sees the same.
// DocBoy `cgb/hdma/hdma_remaining_length_ly0_*`.
knob!(HDMA_LCDON_LINE0_M0: isize = 1);
// LCD_ON_STAT_READ_LAG (AGE `stat-mode`); DocBoy
// `hdma_remaining_length_ly0_scx*` bracket the lag at 2 from both sides.
knob!(HDMA_LCDON_LINE0_LAG: isize = 1);
// 2..5 are one value. gambatte `tima/tc00_irq_late_retrigger_*` and
// `serial/start_wait_trigger_int8_read_if_*` (a DMG keeps the requests on T 24
// and 20, a CGB only T 24); docs/dev/gb-derivations.md "A CGB clears a timer or
// serial request at the end of the dispatch".
knob!(IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD: isize = 2);
knob!(CGB_WY_LATENCY: isize = 4);
// Fails gambatte `scy/scy_during_m3_spx08_ds_4`, on the cap edge.
knob!(CGB_SCY_LATENCY: isize = 2);
knob!(CGB_SCX_LATENCY: isize = 2);
knob!(CGB_LCDC_LATENCY: isize = 0);
// Three dots on all six bands of mealybug `m3_lcdc_obj_size_change`'s DMG/CGB
// references (derived at OBJ_PLANE1_LAG).
knob!(CGB_OBJ_SIZE_LATENCY: isize = 3);
// The mode-2 range comparator's second look at LCDC.2; derived at
// fifo_get_sprites from gambatte `sprites/late_sizechange*`.
knob!(CGB_OBJ_SCAN_LEAD: isize = 2);
// Pixel-exact and two-sided on mealybug `m3_lcdc_bg_map_change` /
// `m3_lcdc_win_map_change` and gambatte `bgtilemap`. CPU clock
// (`max(0, 2 - speed)`): a flat dot count fails `bgtilemap/*_ds_*`.
knob!(CGB_MAP_LATENCY: isize = 2);
// Bracketed from both sides by the per-band decode of mealybug
// `m3_lcdc_tile_sel_change2`'s CGB reference; the only value that puts
// `cgb-acid-hell`'s anomaly on the observed plane (writes at 8n+1, reads at 8n+0
// and 8n+2). The mealybug frames sync on mode 2 and `cgb-acid-hell` on LYC, so
// an advanced pipeline (CGB_PIPE_MCYCLES) would want 1 and 5 at once.
knob!(CGB_TDSEL_LATENCY: isize = 1);
// An LCDC.4 change landing on a BG bitplane read (mealybug's PPU notes; the
// per-band decode of `m3_lcdc_tile_sel_change2`'s CGB reference names the byte):
// a RESET delivers the tile index, a SET the byte at the address of the latest
// $8000-region read. The address latch survives H-Blank:
// `m3_lcdc_tile_sel_change` glitches before anything on its line drove an $8000
// address and still gets the line above's byte. A data latch fails: `*_change2`
// glitches the same tile at different planes.
knob!(CGB_TDSEL_GLITCH: bool = true);
// Bracketed to 8..15 on the mealybug `tile_sel` CGB references plus
// `cgb-acid-hell` (tools/gbppu/tdselphase.py). In the default pipeline phase the
// rule fires on nothing, so nothing in the tree can falsify it.
knob!(CGB_TDSEL_IDX_DOTS: isize = 8);
pub const CGB_TDSEL_ANY: bool = CGB_TDSEL_LATENCY != 0 || CGB_TDSEL_GLITCH;
pub const CGB_MAP_ANY: bool = CGB_MAP_LATENCY != 0;
knob!(CGB_WY_LATCH_LATENCY: isize = 0);
// The window's WY comparator schedule: docs/dev/gb-derivations.md "The window's
// WY comparator: when it samples"; pinned by gambatte `window/arg/late_wy_*` and
// `window/late_*`. Bracketed [5, 5].
knob!(WIN_CHECK_DEFER_CGB: isize = 5);
// Bracketed [1, 1].
knob!(WIN_CHECK_DEFER_CGB_DS: isize = 1);
// Bracketed [1, 1].
knob!(WIN_CHECK_DEFER_DMG: isize = 1);
// 5..6 pass.
knob!(WIN_LINE0_CHECK_DOT_CGB: isize = 5);
// Bracketed [5, 5].
knob!(WIN_LINE0_CHECK_DOT_CGB_DS: isize = 5);
// Bracketed [2, 2] by gambatte `window/late_enable_afterVblank_*`.
knob!(WIN_CHECK_CUT_DOTS: isize = 2);
// Bracketed [3, 3].
knob!(WIN_CHECK_CUT_DOTS_DS: isize = 3);
// Bracketed [1, 1] by gambatte `window/arg/late_wy_1toFF_*` [cgb]; the DMG's
// tests pass at 0..2.
knob!(WIN_LINE_CHECK_DOT_SS: isize = 1);
const _: () = assert!(WIN_LINE_CHECK_DOT_SS >= 0 && WIN_LINE_CHECK_DOT_SS <= 3);
pub const WIN_CHECK_DEFER_ANY: bool =
    WIN_CHECK_DEFER_CGB != 0 || WIN_CHECK_DEFER_DMG != 0 || WIN_LINE0_CHECK_DOT_CGB != 0;
// DMG behaviour too, not CGB-only: mealybug's PPU notes and
// `m3_lcdc_win_en_change_multiple*` `_dmg_blob` references, gambatte
// `window/on_screen/*`.
knob!(WIN_EN_ABORT: isize = 1);
// Bracketed [1, 1] by DocBoy `dmg/ppu/visual/window_bg_reprise_wx*`. The CGB
// keeps 0: its `cgb/` twins abort a tile later (CGB_WE_DISABLE_LATE).
knob!(WIN_ABORT_COL_LEAD: isize = 1);
// DocBoy `dmg/ppu/visual/window_turn_off_nops22_sprite_x3_variation_{a,b}` and
// `_alt_nops22_sprite_x3`; false fails those three.
knob!(WIN_ABORT_PUSH_POS: bool = true);
// 40 DocBoy `dmg/ppu/visual/window_turn_off_*` rows; false fails all 40. The CGB
// keeps the window row: no test reaches it there.
knob!(WIN_OFF_BG_ROW: bool = true);
// mealybug `m3_lcdc_win_en_change_multiple_wx`: t = 9's refused match waits two
// dots and is served, t = 8's expires. Sampling LCDC.5 at the map read instead
// costs six dots a refused match does not pay (gambatte `window/late_disable_*`,
// `sprites/space/*`).
knob!(WIN_EN_HOLD: isize = 2);
// gambatte `window/late_reenable_scx{2,5}_2` want mode 3 still running on DMG
// (hold) and mode 0 on CGB; mealybug's `_cgb_c` reference is exact either way.
knob!(CGB_WIN_EN_HOLD: isize = 0);
// mealybug `m3_lcdc_win_en_change_multiple_wx`: t = 9 and t = 10 both start at
// x = 10. The dot is spent at the serve, not the match: gambatte
// `window/late_reenable_scx2_2` [dmg] against `late_disable_scx2_0`.
knob!(WIN_EN_HOLD_BACK: isize = 1);
// docs/dev/gb-derivations.md "A refused window start on a tile boundary inserts
// one colour-0 pixel". DocBoy `dmg/ppu/visual/window_retrigger_pixel_glitch_*`
// (1 fails them). Gated on window_trigger: Pokemon Blue rests at WX = 7 /
// WY = 0 with the window off and draws no white column.
knob!(WIN_EN_HOLD_ZERO: isize = 2);
// gambatte `window/late_disable*` [cgb] fit `k = W - D`, charge 0 (k <= 0) /
// k (1..5) / 6 (k >= 6); k = 5 is pinned both ways. A fixed defer fails them,
// and no global phase serves this and CGB_WY_LATENCY (opposite signs).
knob!(CGB_WIN_EN_DEFER: isize = 5);
// DocBoy `cgb_dmg_mode/ppu/m3_lcdc_win_en_change_multiple_wx_timing_*`: the
// object's penalty fits only on the window's tile grid,
// `11 - min(5, (x - (WX - 7)) mod 8)`. Double speed keeps the undo (unmeasured).
knob!(CGB_WIN_REVOKE_KEEP: isize = 1);
// DocBoy `cgb_dmg_mode/ppu/visual/m3_lcdc_win_en_change_multiple_wx_*` (16
// tile-data pairs decode each byte); mealybug's CPU CGB C and D photos show the
// same. docs/dev/gb-derivations.md "The bytes a cut CGB window fetch leaves".
knob!(CGB_WIN_CUT_PLANES: bool = true);
// The same DocBoy rows (lines 10 and 38, and the object rows' moved lines).
// docs/dev/gb-derivations.md "A WX match on the LCDC.5 fall's own dot (CGB)".
knob!(CGB_WIN_FALL_MATCH: bool = true);
// 2 fails gambatte `window/late_disable_1`.
knob!(CGB_WIN_REVOKE_LAG: isize = 1);
// gambatte `window/late_disable*_ds_1`; at single speed too it fails
// `late_scx03_wx12_2`.
knob!(CGB_WIN_REVOKE_DS_TRIM: isize = 1);
// One dot and all-or-nothing: gambatte `window/late_disable*` [dmg] need k = 1
// revoked and k = 2 kept.
knob!(DMG_WIN_EN_REVOKE: isize = 1);
pub const WIN_EN_REVOKE_ANY: bool = CGB_WIN_EN_DEFER != 0 || DMG_WIN_EN_REVOKE != 0;
// Placed by mealybug `m3_wx_{4,5,6}_change`: 5 and 7 both fail.
knob!(WIN_LINE_START_WX: isize = 6);
// Mode 3 is `172 + 6` for every WX below WIN_LINE_START_WX, as mealybug
// `m3_window_timing`'s flat reference says.
knob!(WIN_HEAD_ABSORB: isize = 1);
// mealybug `m3_lcdc_win_en_change_multiple_wx`'s WX = 0 line reads
// `first tile = -7..0`, the formula of every other WX. The skipped dot is what
// `m3_window_timing_wx_0.asm` calls activating one T-cycle later when WX = 0
// and SCX > 0.
knob!(WIN_WX0_PHASE: isize = 1);
// The window's pixel 8 + s lands at x = 0 (DocBoy `window_wx0_scx1..6`, DMG and
// CGB E, and its own run of patched ROMs at every s), where Pan Docs' unsourced
// sentence has 7 + s.
knob!(WIN_WX0_SCX_DOT: isize = 1);
// DocBoy cgb `window_wx0_scx1..7` draw none of column 1's tile,
// `_scx1_fancy_tile0` draws tile 0's at x = 0..6. A fit: DocBoy's patched-ROM
// run draws tile 0 there at s = 1 but other pixels at s >= 2, which no row pins.
knob!(CGB_WX0_TILE1_ZERO: isize = 1);
// Pan Docs "Window": only WX = 0's window is switched to before the fine scroll
// adjustment. Mode 3 length unchanged (gambatte `window/m2int_wx03_scx*`). No
// ROM pins the picture: a reference run draws it unshifted (docs/dev/oracles.md,
// docs/dev/gb-failure-triage.md I6).
knob!(WIN_FINE_PAD: isize = 1);
// Bracketed on both sides by two mealybug ROMs.
knob!(WIN_LINE_START_LATCH: isize = 1);
// 82..85 pass gambatte `window/arg/late_*_wx00_*` on both devices; 85 is the dot
// before the head's own read of WX.
knob!(WIN_HEAD_LATE_DOT: isize = 85);
// mealybug `m3_wx_6_change` writes WX = 6 in mode 2 and WX = LY at dot 93 and
// draws no window on LY 4 or 5, which rules out WIN_LINE_START_WX = 7.
knob!(WIN_START_PRE_PIXEL: isize = 1);
// DocBoy `cgb/ppu/visual/change_wx_glitch_*`.
knob!(WIN_HEAD_WX_SCAN: isize = 1);
// DocBoy `cgb/ppu/visual/change_wx_glitch*` (the ROM's comment says the same).
knob!(CGB_WIN_RETRIG_LATCH: isize = 1);
// Mode 3 is the same either way (GBMicrotest `win6_a/_b`); mealybug
// `m3_lcdc_win_en_change_multiple_wx`'s WX = 6 line resumes the background at
// x = 7, which only 1 produces.
knob!(WIN_PRE_PX_PHASE: isize = 1);
// 0 = a six-dot startup fetch (Pan Docs). DMG pinned by mealybug's DMG set; the
// CGB value confirmed on AGB by gbprobe page 50 WINRESTART (6 dots), refuting
// probe (f)'s five-dot reading (docs/dev/flashcart-runbook.md).
knob!(WIN_RESTART_COUNTER: isize = 0);
knob!(CGB_WIN_RESTART_COUNTER: isize = 0);
// gambatte `window/m2int_wxA5_m3stat_1` (WX = 165).
knob!(WIN_TAIL_FETCH: isize = 1);
// Off: fails gambatte `window/on_screen/*` pairs whose device references differ;
// DMG_WIN_LAST_PX_CARRY is the half that survives.
knob!(DMG_WIN_START_LAST_PX: isize = 0);
// gambatte `window/on_screen/wxA6_*`.
knob!(DMG_WIN_LAST_PX_CARRY: isize = 1);
// gambatte `window/on_screen/wxA6_wy0*` (diagonal maps).
knob!(WIN_CARRY_TILE: isize = 1);
// gambatte `window/on_screen/wxA6_late_we_reenable_*` want the rows every four
// lines, not eight.
knob!(WIN_CARRY_REACT_LINES: isize = 1);
// Mode 3 ends a flat six dots over the window-less line wherever the restart
// lands (Pan Docs "Mode 3 Length"): AGE `stat-mode-window` (identical for
// WX 1..166 on CGB B/C/E and DMG C) and gambatte `window/m2int_wxA6_m3stat_3`
// [cgb]. Without it the tail waits for the restart's push: one dot more at
// WX = 165, two at 166.
knob!(WIN_TAIL_FLAG_LEAD: isize = 1);
// gambatte `window/m2int_wxA6_*_m3stat` bracket the device difference to 5..7
// dots, one six-dot fetch. A DMG comparator one slot short at both ends instead
// fails `m2int_wxA6_*_1`. Costs `m2int_wxA6_scx5_m3stat_3` [cgb] (wants <= 5)
// against its `_ds_1` sibling (wants >= 6).
knob!(CGB_WIN_TAIL_LAST: isize = 1);
// No test separates 0..3.
knob!(OBJ_BG_RUN: isize = 4);
// The head budget is 12 dots either way; this only places the first real tile's
// three VRAM reads.
knob!(M3_THROWAWAY_DOTS: isize = 4);
knob!(OBJ_ABORT: isize = 1);
// mealybug `m3_lcdc_obj_en_change_variant` is pixel-exact against `_cgb_c` with
// the cancel off and against its DMG reference with it on.
knob!(CGB_OBJ_ABORT: isize = 0);
// mealybug's pixel ruler fails at 1 and 3; gambatte `sprite_late_enable` fails
// at 3.
knob!(OBJ_ABORT_LEAD: isize = 2);
// gambatte `sprite_late{,_late}_disable_spx*` want the flag charged
// `W - OBJ_ABORT_LEAD - T`, the same as mealybug's pixels.
knob!(OBJ_ABORT_FLAG_HOLD: isize = 0);
// gambatte `sprites/sprite_late_late_disable_spx*_1`. Not for the head arm:
// mealybug `m3_lcdc_obj_en_change_variant` band 0 wants no refund.
knob!(OBJ_ABORT_LATE: bool = true);
knob!(MIXER_PRIORITY_BACK: isize = 1);
// mealybug `m3_lcdc_bg_en_change` shows white runs of 12 and 8 pixels off tile
// boundaries, which a sample at the FIFO push cannot produce.
knob!(BG_EN_AT_MIX: isize = 1);
// mealybug `m3_obp0_change` is exact at 2, not 1.
knob!(MIXER_PALETTE_BACK: isize = 2);
// mealybug `m3_bgp_change` samples BGP's low two bits once per dot.
knob!(MIXER_PALETTE_OR: isize = 1);
// On/off only: a second dot fails the tests that need the first.
knob!(MIXER_DOT_LAG: isize = 1);
// Derived from mealybug `m3_bgp_change`'s seventh write.
knob!(MIXER_TAIL_HBLANK: isize = 1);
pub const NO_LCDC2_FLIP: i32 = i32::MIN;
pub const OBJ_FIX_OFF: i32 = i32::MAX;
pub const OBJ_HI_DOT_OFF: i32 = -(1i32 << 20);
pub const OBJ_ABORT_LAST_OFF: i32 = i32::MIN / 2;
pub const NO_TDSEL_CHANGE: i32 = i32::MIN;
pub const NO_MAP_CHANGE: i32 = i32::MIN;
pub const TDSEL_ADDR_OFF: i32 = -1i32;
pub const TDSEL_ADDR_BANK: isize = 13;
pub const TDSEL_IDX_SHIFT: isize = 14;
// mealybug `m3_bgp_change_sprites` says dots: a write reaches a pixel iff it
// left the FIFO within MIXER_PALETTE_BACK dots, stall or no stall.
knob!(MIXER_TAIL_DOTS: isize = 1);
// mealybug `m3_lcdc_bg_en_change` bands 0-2 blank x = 0 two dots after it
// leaves; `m3_bgp_change` says the palettes are not extended.
knob!(MIXER_HEAD_LINGER: isize = 1);
// AGE `m3-bg-bgp-dmgC`: a BGP pulse whose restoring write finds pixel 0 exactly
// MIXER_PALETTE_BACK stages down leaves it white on hardware where `old | new`
// is black; one pixel further on it blends.
knob!(MIXER_PALETTE_OR_HEAD: isize = 0);
knob!(MIX_HOLD: isize = 4);
// mealybug `m3_lcdc_obj_en_change` (priority, one stage) and `m3_obp0_change`
// (palette, two stages) are exact on both consoles only at 1.
knob!(CGB_MIXER_LATENCY: isize = 1);
// One dot cancels the mixer's lag, so the CGB skips the repaint: mealybug
// `m3_lcdc_obj_en_change` is exact on `_cgb_c` without it and on the DMG
// references with it. LCDC only: the palettes take the mixer's dot on both
// consoles (`m3_obp0_change`).
knob!(CGB_LCDC_MIXER_LATENCY: isize = 1);
// Only double speed can tell 0 from 1.
knob!(CGB_LATENCY_CAP: isize = 1);
pub const CGB_LCDC_LATENCY_ANY: bool = CGB_LCDC_LATENCY != 0;
pub const CGB_WY_LATENCY_ANY: bool = CGB_WY_LATENCY != 0 || CGB_WY_LATCH_LATENCY != 0;
pub const CGB_WRITE_LATENCY_ANY: bool =
    CGB_WX_LATENCY != 0 || CGB_SCY_LATENCY != 0 || CGB_SCX_LATENCY != 0 || CGB_LCDC_LATENCY_ANY || CGB_WY_LATENCY_ANY;

// No fit: GBMicrotest `int_hblank_*` (line 0) say 0, `hblank_int_scx*` (line 1)
// and the boot hand-off tests say -2, gambatte `enable_display` says 0;
// LINE0 = 2, LINE1 = -2 is closest but nothing derives it.
knob!(LCD_ON_LINE0_TRIM: i32 = 0);
knob!(LCD_ON_LINE1_TRIM: i32 = 0);
pub const LCD_ON_TRIM_ANY: bool = LCD_ON_LINE0_TRIM != 0 || LCD_ON_LINE1_TRIM != 0;

knob!(SCX_FINE_LATCH_LIVE: bool = true);
// gambatte `scx_during_m3/scx_0360c0` and `scx_0761c0`.
knob!(SCX_LIVE_BORROW_LATCHED: bool = true);
// The discard is a three-bit slot counter compared each dot with the live
// `SCX & 7`; a slot-7 miss wraps into a whole further pass ("SCX banging").
// gambatte `scx_m3_extend`'s `_ds` pair.
knob!(SCX_FINE_LATCH_WRAP: i32 = 8);
// gambatte `scx_m3_extend`: mode 3 is longer after a store lowering `SCX & 7`,
// and its `_ds` member prices one at 8 dots.
knob!(SCX_STORE_STALL_DOTS: i32 = 0);
