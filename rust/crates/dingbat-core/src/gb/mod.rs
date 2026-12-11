//! The Game Boy / Game Boy Color core: port of `src/dingbat/gb/`.
//!
//! gb.nim `include`s every file below into one namespace; the glob re-exports
//! keep that, so any proc is reachable by its bare name from any file here.
//! gb.nim itself is split in three: `knobs` (its compile-time constants),
//! `types` (its type section) and `gb` (its procs).

#![warn(non_snake_case, non_upper_case_globals, non_camel_case_types)]
#![warn(unused_imports, unused_variables, unused_mut, unused_assignments, unused_parens, dead_code)]
#![warn(clippy::all)]
// CycleCount is u32 on wasm32, so a cast that is a no-op here is not there.
#![allow(clippy::unnecessary_cast)]
// The indexed loops in the renderers and mixers were tuned by measurement.
#![allow(clippy::needless_range_loop)]
// The module that holds the core's own procs keeps the core's name.
#![allow(clippy::module_inception)]
// A knob chain keeps one arm per setting, even where two settings act alike.
#![allow(clippy::if_same_then_else)]

pub use crate::common::atomicfile::*;
pub use crate::common::audio_out::*;
pub use crate::common::host::*;
pub use crate::common::input::*;
pub use crate::common::psg::*;
pub use crate::common::psg_channels::*;
pub use crate::common::scheduler::*;
pub use crate::common::serialize::*;
pub use crate::common::test_output::*;
pub use crate::common::util::*;
pub use crate::nim::*;
pub use crate::{knob, nim_enum};

#[path = "knobs.rs"]
pub mod knobs;
pub use knobs::*;
#[path = "types.rs"]
pub mod types;
pub use types::*;
#[path = "gb.rs"]
pub mod gb;
pub use gb::*;
#[path = "mbc/mbc.rs"]
pub mod mbc;
pub use mbc::*;
#[path = "mbc/mbc1.rs"]
pub mod mbc1;
#[path = "mbc/mbc2.rs"]
pub mod mbc2;
#[path = "mbc/mbc3.rs"]
pub mod mbc3;
#[path = "mbc/mbc5.rs"]
pub mod mbc5;
#[path = "mbc/mbc7.rs"]
pub mod mbc7;
#[path = "mbc/rom.rs"]
pub mod rom;
pub use mbc7::*;
#[path = "mbc/huc1.rs"]
pub mod huc1;
#[path = "mbc/huc3.rs"]
pub mod huc3;
#[path = "mbc/mbc6.rs"]
pub mod mbc6;
#[path = "mbc/mmm01.rs"]
pub mod mmm01;
pub use mbc6::*;
#[path = "mbc/camera.rs"]
pub mod camera;
pub use camera::*;
#[path = "apu/psg_host.rs"]
pub mod psg_host;
#[path = "mbc/tama5.rs"]
pub mod tama5;
pub use psg_host::*;
#[path = "apu.rs"]
pub mod apu;
pub use apu::*;
#[path = "interrupts.rs"]
pub mod interrupts;
pub use interrupts::*;
#[path = "serial.rs"]
pub mod serial;
pub use serial::*;
#[path = "timer.rs"]
pub mod timer;
pub use timer::*;
#[path = "sgb.rs"]
pub mod sgb;
pub use sgb::*;
#[path = "joypad.rs"]
pub mod joypad;
pub use joypad::*;
#[path = "ppu.rs"]
pub mod ppu;
pub use ppu::*;
#[path = "ppu_b.rs"]
pub mod ppu_b;
pub use ppu_b::*;
#[path = "fifo_ppu.rs"]
pub mod fifo_ppu;
pub use fifo_ppu::*;
#[path = "fifo_ppu_b.rs"]
pub mod fifo_ppu_b;
pub use fifo_ppu_b::*;
#[path = "memory.rs"]
pub mod memory;
pub use memory::*;
#[path = "cb_opcodes.rs"]
pub mod cb_opcodes;
pub use cb_opcodes::*;
#[path = "opcodes.rs"]
pub mod opcodes;
pub use opcodes::*;
#[path = "cpu.rs"]
pub mod cpu;
pub use cpu::*;
#[path = "savestate.rs"]
pub mod savestate;
pub use savestate::*;
#[path = "printer.rs"]
pub mod printer;
pub use printer::*;
#[path = "link.rs"]
pub mod link;
pub use link::*;
#[path = "rollback.rs"]
pub mod rollback;
pub use rollback::*;
