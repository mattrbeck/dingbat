//! PENDING: stands in for `link_net_modes.rs` while `gba/netcore.rs`,
//! `gba/netlink.rs` and `gba/rollback.rs` are placeholders. Build with
//! `--features link_net` to get the real modes; delete this file and the
//! feature once those modules have landed.
use super::*;

fn pending(mode: &str) -> i32 {
    println!(
        "dingbat_test: --mode={mode} is not built (needs gba/netcore.rs, gba/netlink.rs, gba/rollback.rs; build with --features link_net)"
    );
    1
}

pub fn netlink_test(
    _rom: &str,
    _bios_path: &str,
    _listen_port: isize,
    _connect_to: &str,
    _timeout: isize,
    _delay_ms: isize,
    _contract: LinkContract,
) -> i32 {
    pending("netlink")
}

pub fn spec_link_test(_rom: &str, _bios_path: &str, _contract: LinkContract, _delay: isize, _timeout_frames: isize) -> i32 {
    pending("speclink")
}

pub fn spec_link_bench(_rom: &str, _bios_path: &str, _contract: LinkContract, _delay: isize, _timeout_frames: isize) -> i32 {
    pending("speclinkbench")
}

pub fn rollback_net_test(_rom: &str, _bios_path: &str) -> i32 {
    pending("rollbacknet")
}

pub fn rollback_sync_test(_rom: &str, _bios_path: &str) -> i32 {
    pending("rollbacksync")
}
