//! Placeholder: rtc.nim's libdatachannel and rtc_shim.c calls (`dbn_*`,
//! `rtc*`), owner bucket D5. With feature `online` they are the C
//! functions build.rs links; without it each is a safe stub that fails as
//! an unreachable network would (create/open -> -1, poll -> no event,
//! is_open -> false, send -> -1, close/free -> nothing), so rtc.rs and
//! online_link.rs are the same code in both builds (DESKTOP_SPLIT.md).
