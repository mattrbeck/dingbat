//! Port of `src/dingbat_ios.nim` and `src/dingbat_ios_audio.c`: the C API the
//! iOS app links (`ios/include/dingbat.h`).
//!
//! `api` is the logic, in safe Rust; `audio` the ring the cores' sound goes
//! into and the render thread drains; `writer` the battery saves' thread;
//! `exports` the C symbols, the only place with `unsafe`.

pub mod api;
pub mod audio;
pub mod writer;
mod exports;

pub use exports::host_perf_cores;
