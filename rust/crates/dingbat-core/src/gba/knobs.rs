//! gba.nim's compile-time constants: its head (up to the includes) and the
//! two knobs among its glue procs (SKIP_BIOS_PRESCALER_PHASE,
//! FRAME_STEP_LIMIT). Knobs defined in other files stay with those files.

use super::*;

// PORT: dropped `gba_quirky` / QUIRKY_CORE (`{.push quirky: on.}`, a Nim
// code-generation switch with no Rust meaning).

pub const CONT_WORDS: isize = 40;
knob!(CONTENTION: bool = true);

pub const WL_VERDICT_SLOTS: isize = 256;
pub const DYN_REST_SLOTS: isize = 256;

knob!(ROM_REFILL_ORDERED: bool = true);
knob!(BRANCH_COMMIT_WAIT: bool = true);
knob!(ROM_REFILL_ORDERED_PF: bool = true);
knob!(DMA_KEEPS_PREFETCH: bool = true);
knob!(PREFETCH_TOGGLE_LAW: bool = true);
knob!(HALT_WAKE_RUNS_ONE: bool = true);
knob!(IRQ_FETCH_VIA_PREFETCH: bool = true);
knob!(FIFO_FETCH_WINDOW: bool = true);
knob!(FIFO_IRQ_PF_EXTRA: isize = 1);
knob!(PF_WAIT_UNDER_BURST: bool = true);
knob!(IRQ_FETCH_STOPPED_BUFFER: bool = true);
knob!(IRQ_INFLIGHT_SEQ: bool = true);
knob!(PF_RUNS_OFF_ROM: bool = true);
knob!(THUMB_RESTORE_RUNS_NEXT: bool = true);
knob!(S_BIT_IRQ_LATE: bool = true);
knob!(HALT_ENTRY_STALL: isize = 2);
pub const HALT_WAKE_INSTR_COST: isize = 3;
knob!(IRQ_ENTRY_EXTRA: isize = 1);
knob!(DMA_ACCESS_WINDOW: bool = true);
knob!(REFILL_WINDOW_SPLIT: bool = true);
pub const SB_SWAP: u8 = 64u8;
knob!(DMA_LEAD_CYCLES: isize = 1);
knob!(DMA_STALLS_IRQ_SYNC: bool = true);
pub const APU_SAMPLE_RATE: isize = 32768;
pub const CPU_CLOCK_SPEED: isize = 1 << 24;
pub const APU_SAMPLE_PERIOD: isize = CPU_CLOCK_SPEED / APU_SAMPLE_RATE;
pub const WL_VOLATILE_REST: isize = 32;
pub const WL_BODY_MAX: isize = 30;
pub const DYN_BODY_MAX: isize = 512;
pub const DYN_FIRST: isize = 1024;
pub const DYN_REST: isize = 64;
pub const WL_ARM_BODY_MAX: isize = 32;
pub const WL_CROSS_PERIOD_MAX: isize = 46;
pub const IO_PPU_STATUS: u8 = 1u8;
pub const IO_KEYPAD: u8 = 2u8;
pub const IO_OTHER: u8 = 128u8;
knob!(WL_QUIET_EVENTS: bool = true);
knob!(IRQ_LAST_WAITS: bool = true);
knob!(DMA_READS_CPU_BUS: bool = true);
knob!(DMA_BUS_BACK_TO_BACK: bool = true);
knob!(DMA_BUS_WHILE_HALTED: bool = true);
knob!(DMA_READS_IO_LOAD: bool = true);
knob!(DMA_SEES_REFILL_FETCH: bool = true);
knob!(IMM_BOUNDARY_GRANT: bool = true);
knob!(IMM_FAST_FETCH_GRANT: bool = true);
knob!(DMA_CHAIN: bool = true);
knob!(DMA_PENDING_CHAIN: bool = true);
knob!(IMM_ACCESS_WAIT: bool = true);
knob!(IMM_FETCH_WAIT: bool = true);
knob!(IMM_IDLE_GRANT: bool = true);
knob!(DMA_REGRAB: isize = 0);
pub const UNDEF_BANK: isize = 6;

// gba.nim, among the glue procs
knob!(SKIP_BIOS_PRESCALER_PHASE: isize = 776);
pub const FRAME_STEP_LIMIT: isize = 16 * 280896;
