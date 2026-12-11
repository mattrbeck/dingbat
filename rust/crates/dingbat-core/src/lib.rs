//! The emulator core, ported from Nim module by module (rust/PORTING.md).
//! Safe Rust only: every `unsafe` the migration needs lives in `dingbat-ffi`.
#![forbid(unsafe_code)]

#[macro_use]
pub mod nim;
pub mod common;
pub mod gb;
pub mod gba;
// skip_nds: build the finished cores while DS files are still landing.
#[cfg(not(feature = "skip_nds"))]
pub mod nds;

// Every machine can be built on one thread and stepped on another; a field
// that is not `Send` (an `Rc`, a `RefCell` shared between machines) fails here.
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<gb::types::Gb>();
    assert_send::<gba::types::Gba>();
    #[cfg(not(feature = "skip_nds"))]
    assert_send::<nds::types::Nds>();
    #[cfg(not(feature = "skip_nds"))]
    assert_send::<nds::types::AirLink>();
    assert_send::<common::rewind::Rewind>();
};
