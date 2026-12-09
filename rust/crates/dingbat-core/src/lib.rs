//! The emulator core, ported from Nim module by module. Safe Rust only: every
//! `unsafe` the migration needs lives in the `dingbat-ffi` crate.
#![forbid(unsafe_code)]

pub mod common;
