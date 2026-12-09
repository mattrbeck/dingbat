//! The emulator core, ported from Nim module by module (rust/PORTING.md).
//! Safe Rust only: every `unsafe` the migration needs lives in `dingbat-ffi`.
#![forbid(unsafe_code)]
// A line-for-line port keeps Nim's names and shapes.
#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case)]
#![allow(clippy::all)]
#![allow(unused_imports, unused_variables, unused_mut, unused_assignments, dead_code, unused_parens)]

#[macro_use]
pub mod nim;
pub mod common;
pub mod gb;
pub mod gba;
// skip_nds: build the finished cores while DS files are still landing.
#[cfg(not(feature = "skip_nds"))]
pub mod nds;
