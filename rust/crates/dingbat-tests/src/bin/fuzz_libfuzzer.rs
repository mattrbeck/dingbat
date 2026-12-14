//! fuzz.rs's targets under libFuzzer: the coverage-guided runs that look for
//! inputs, where fuzz.rs itself only replays them. Built and run by
//! rust/tools/fuzz.sh (stable Rust: LLVM's coverage pass by flag, libFuzzer's
//! runtime from the clang that links it); a plain `cargo build` skips it.
//!
//! DINGBAT_FUZZ_TARGET names the target (libFuzzer owns the arguments). A
//! panic aborts, which libFuzzer records as a crash-* file.
#![no_main]
#![allow(non_snake_case)]

#[path = "fuzz.rs"]
mod targets;

use std::cell::RefCell;

thread_local!(static FUZZ: RefCell<Option<targets::Fuzz>> = const { RefCell::new(None) });

#[unsafe(no_mangle)]
pub extern "C" fn LLVMFuzzerTestOneInput(data: *const u8, size: usize) -> i32 {
    let data: &[u8] = if size == 0 {
        &[]
    } else {
        // SAFETY: libFuzzer hands over `size` readable bytes at `data`, which
        // it leaves alone until this call returns.
        unsafe { std::slice::from_raw_parts(data, size) }
    };
    FUZZ.with(|cell| {
        let mut slot = cell.borrow_mut();
        let f = slot.get_or_insert_with(|| {
            let target = std::env::var("DINGBAT_FUZZ_TARGET").unwrap_or_default();
            if !targets::TARGETS.contains(&target.as_str()) {
                eprintln!("DINGBAT_FUZZ_TARGET: one of {}", targets::TARGETS.join(", "));
                std::process::exit(2);
            }
            targets::Fuzz::new(&target)
        });
        targets::test_one_input(f, data)
    })
}
