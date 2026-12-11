//! The Nintendo DS core: port of `src/dingbat/nds/`.
//!
//! One Rust module per Nim module, in the Nim layout (`#[path]`), declared
//! flat so a call reads as Nim's import does: `irq::raise_irq(...)`,
//! `vram::read16(...)`, `gpu3d::render_line(...)`. The procs stay in their
//! modules (several modules share names: read_reg, write_reg, on_event,
//! render_line, ...); the types, the consts their sizes need and the knobs
//! are shared below. Every file starts `use crate::nds::*;`.
//!
//! nds.nim `include`s bus9, bus7 and boot: those four files are one
//! namespace in Nim, so each also does `use crate::nds::{nds::*, bus9::*,
//! bus7::*, boot::*};` and all their procs are `pub`.
//!
//! Not ported: quirky.nim (knobs.rs says why) and gpu/capsurvey.nim
//! (`-d:nds_cap_survey` only).

// The indexed loops in the rasteriser, geometry and mixers were tuned by measurement.
#![allow(clippy::needless_range_loop)]
// The module that holds the core's own procs keeps the core's name.
#![allow(clippy::module_inception)]
// The span and texel procs take the polygon's state as arguments, unpacked once.
#![allow(clippy::too_many_arguments)]

pub use crate::common::host::*;
pub use crate::common::serialize::*;
pub use crate::common::util::*;
pub use crate::gba::types::{FlashStateFlag, FlashStateFlag::*, StorageType, StorageType::*};
pub use crate::nim::*;
pub use crate::{knob, nim_enum};
pub use std::cell::RefCell;
pub use std::collections::{HashMap, VecDeque};
pub use std::rc::Rc;
pub use std::sync::{Arc, Mutex, MutexGuard};

pub mod knobs;
pub use knobs::*;
pub mod types;
pub use types::*;
pub mod lut;

#[path = "air.rs"]
pub mod air;
#[path = "io/backup.rs"]
pub mod backup;
#[path = "boot.rs"]
pub mod boot;
#[path = "bus7.rs"]
pub mod bus7;
#[path = "bus9.rs"]
pub mod bus9;
#[path = "io/cart.rs"]
pub mod cart;
#[path = "io/cartcrypt.rs"]
pub mod cartcrypt;
#[path = "cheats.rs"]
pub mod cheats;
#[path = "arm/cp15.rs"]
pub mod cp15;
#[path = "arm/cpu.rs"]
pub mod cpu;
#[path = "io/divsqrt.rs"]
pub mod divsqrt;
#[path = "io/dma.rs"]
pub mod dma;
#[path = "gpu/engine2d.rs"]
pub mod engine2d;
#[path = "gpu3d/geometry.rs"]
pub mod geometry;
#[path = "gpu/gpu.rs"]
pub mod gpu;
#[path = "gpu3d/gpu3d.rs"]
pub mod gpu3d;
#[path = "gpu3d/gpuexport.rs"]
pub mod gpuexport;
#[path = "hle_bios.rs"]
pub mod hle_bios;
#[path = "hle_bios_image.rs"]
pub mod hle_bios_image;
#[path = "io/input.rs"]
pub mod input;
#[path = "io/ipc.rs"]
pub mod ipc;
#[path = "io/irq.rs"]
pub mod irq;
#[path = "io/mic.rs"]
pub mod mic;
#[path = "nds.rs"]
pub mod nds;
#[path = "gpu3d/render.rs"]
pub mod render;
#[path = "rewinding.rs"]
pub mod rewinding;
#[path = "io/rtc.rs"]
pub mod rtc;
#[path = "savestate.rs"]
pub mod savestate;
#[path = "sched.rs"]
pub mod sched;
#[path = "io/slot2.rs"]
pub mod slot2;
#[path = "io/spi.rs"]
pub mod spi;
#[path = "io/spu.rs"]
pub mod spu;
#[path = "io/timers.rs"]
pub mod timers;
#[path = "timing.rs"]
pub mod timing;
#[path = "mem/vram.rs"]
pub mod vram;
#[path = "io/wifi.rs"]
pub mod wifi;
