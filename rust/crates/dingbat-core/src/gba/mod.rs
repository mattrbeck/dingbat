//! The Game Boy Advance core: port of `src/dingbat/gba/`.
//!
//! gba.nim `include`s its files into one namespace (in the order below, after
//! the first six); the glob re-exports keep that, so any proc is reachable by
//! its bare name from any file here. gba.nim itself is split in three:
//! `knobs` (its constants), `types` (its type section) and `gba` (its procs).
//! rtc_calendar, storage_chip and hle_bios_image are modules gba.nim imports.
//!

#![warn(non_snake_case, non_upper_case_globals, non_camel_case_types)]
#![warn(unused_imports, unused_variables, unused_mut, unused_assignments, unused_parens, dead_code)]
#![warn(clippy::all)]
// CycleCount is u32 on wasm32, so a cast that is a no-op here is not there.
#![allow(clippy::unnecessary_cast)]
// The indexed loops in the renderers and mixers were tuned by measurement.
#![allow(clippy::needless_range_loop)]
// The module that holds the core's own procs keeps the core's name.
#![allow(clippy::module_inception)]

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

// gba.nim's compile-time constants
#[path = "knobs.rs"]
pub mod knobs;
pub use knobs::*;
// gba.nim's type section + reg.nim's registers
#[path = "types.rs"]
pub mod types;
pub use types::*;
// gba.nim's procs (1306-1335, 1706-1735, 1804-2381)
#[path = "gba.rs"]
pub mod gba;
pub use gba::*;
// imported module
#[path = "rtc_calendar.rs"]
pub mod rtc_calendar;
pub use rtc_calendar::*;
// imported module (shared with the DS)
#[path = "storage_chip.rs"]
pub mod storage_chip;
pub use storage_chip::*;
// imported module (generated data)
#[path = "hle_bios_image.rs"]
pub mod hle_bios_image;
pub use hle_bios_image::*;
#[path = "reg.rs"]
pub mod reg;
pub use reg::*;
#[path = "cartridge.rs"]
pub mod cartridge;
#[path = "pipeline.rs"]
pub mod pipeline;
pub use cartridge::*;
#[path = "storage/sram.rs"]
pub mod sram;
#[path = "storage.rs"]
pub mod storage;
pub use sram::*;
#[path = "storage/flash.rs"]
pub mod flash;
pub use flash::*;
#[path = "storage/eeprom.rs"]
pub mod eeprom;
pub use eeprom::*;
#[path = "storage/none.rs"]
pub mod none;
#[path = "storage/pending.rs"]
pub mod pending;
pub use pending::*;
#[path = "rtc.rs"]
pub mod rtc;
pub use rtc::*;
#[path = "gpio.rs"]
pub mod gpio;
pub use gpio::*;
#[path = "interrupts.rs"]
pub mod interrupts;
pub use interrupts::*;
#[path = "keypad.rs"]
pub mod keypad;
pub use keypad::*;
#[path = "waitloop.rs"]
pub mod waitloop;
pub use waitloop::*;
#[path = "hle_bios.rs"]
pub mod hle_bios;
pub use hle_bios::*;
// included by hle_bios.nim:230
#[path = "hle_sound.rs"]
pub mod hle_sound;
pub use hle_sound::*;
#[path = "arm/arm.rs"]
pub mod arm;
pub use arm::*;
// generated
#[path = "arm/lut.rs"]
pub mod lut;
pub use lut::*;
// thumb.nim minus its LUT (377-407)
#[path = "thumb/thumb.rs"]
pub mod thumb;
// thumb.nim 377-407, generated
#[path = "thumb/thumb_lut.rs"]
pub mod thumb_lut;
pub use thumb_lut::*;
#[path = "cpu.rs"]
pub mod cpu;
pub use cpu::*;
#[path = "apu/psg_host.rs"]
pub mod psg_host;
pub use psg_host::*;
#[path = "apu/dma_channels.rs"]
pub mod dma_channels;
pub use dma_channels::*;
#[path = "apu.rs"]
pub mod apu;
pub use apu::*;
#[path = "timer.rs"]
pub mod timer;
pub use timer::*;
#[path = "dma.rs"]
pub mod dma;
#[path = "serial.rs"]
pub mod serial;
pub use dma::*;
// bus.nim 1-1031
#[path = "bus.rs"]
pub mod bus;
pub use bus::*;
// bus.nim 1032-1994 (from "Instruction-fetch fast path")
#[path = "bus_b.rs"]
pub mod bus_b;
pub use bus_b::*;
// mp2k.nim 1-1178
#[path = "mp2k.rs"]
pub mod mp2k;
pub use mp2k::*;
// mp2k.nim 1179-2181 (from on_frame)
#[path = "mp2k_b.rs"]
pub mod mp2k_b;
pub use mp2k_b::*;
#[path = "gs_bon.rs"]
pub mod gs_bon;
pub use gs_bon::*;
#[path = "ppu.rs"]
pub mod ppu;
pub use ppu::*;
#[path = "contention.rs"]
pub mod contention;
pub use contention::*;
#[path = "mmio.rs"]
pub mod mmio;
#[path = "savestate.rs"]
pub mod savestate;
pub use savestate::*;
#[path = "link.rs"]
pub mod link;
pub use link::*;
#[path = "netcore.rs"]
pub mod netcore;
pub use netcore::*;
#[path = "netlink.rs"]
pub mod netlink;
#[cfg(not(target_arch = "wasm32"))]
pub use netlink::*;
#[path = "rollback.rs"]
pub mod rollback;
pub use rollback::*;
