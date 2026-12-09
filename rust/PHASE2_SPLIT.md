# Phase 2 work split

Every bucket follows `rust/PHASE2_BRIEF.md`. Paths: Nim under the repo root, Rust under `rust/crates/`. "Owns" = the only bucket that writes that file. The Nim test binaries are already built in the repo root (`./dingbat_<x>_test`, `./dingbat_test`, `./dingbat_test_runner`, `./singlestep_test`; names in `.github/scripts/build-tests.sh`): run those to see the expected output instead of rebuilding them. If one is missing, build it yourself into your scratch directory.

Placeholders for every core file below already exist and are wired into their `mod.rs` (GB and GBA files are part of the one-namespace core: `use super::*;`, glob re-exported; `common/` and `nds/` files are ordinary modules).

## Core remainder

| Id | Nim | Rust (owns) | Notes |
|---|---|---|---|
| C1 | `common/config.nim`, `common/rom_exts.nim` | `dingbat-core/src/common/config.rs`, `rom_exts.rs` | The settings file the desktop reads and writes. If the Nim uses the yaml package, hand-write exactly the subset it reads/writes rather than adding a crate to the core, unless that is clearly worse; say which you chose. `emu.nim` is a base class with no Rust counterpart. |
| C2 | `common/rewind.nim`, `common/rewind_codecs.nim`, `common/fastpack.nim`, `nds/rewinding.nim`; tests `rewind_test.nim`, `rewind_codec_test.nim` | `common/rewind.rs`, `rewind_codecs.rs`, `fastpack.rs`, `nds/rewinding.rs`; `dingbat-tests/src/bin/rewind_test.rs`, `rewind_codec_test.rs` | The rewind ring is generic over the machine in Nim; keep that shape (a trait the three machines implement, as `SchedHost` does for the scheduler). `rewind_codec_test` compares against zippy: compare against `miniz_oxide` instead and say so. |
| L1 | `common/linkproto.nim`, `common/linksync.nim`, `gb/link.nim`, `gb/rollback.nim`; tests `gb_rollback_test.nim`, `gb_rollback_keys_test.nim`; helpers `gb_linkroom.nim`, `gb_nav.nim`, `gb_trade_nav.nim`, `gb_trade_states.nim`; program `gb_trade_repro.nim` | `common/linkproto.rs`, `linksync.rs`, `gb/link.rs`, `gb/rollback.rs`; bins and `support/` files of the same names | Write `linkproto.rs` and `linksync.rs` FIRST and complete (L2 and others call them). Two machines linked: Nim holds refs to both; in Rust the link/rollback session owns or borrows both machines explicitly (decide once, write the rule at the top of `gb/link.rs`, and L2 follows the same rule: tell it in your report). `gb/types.rs` may lack link fields: add them (additive only). |
| L2 | `gba/link.nim`, `gba/netcore.nim`, `gba/netlink.nim`, `gba/rollback.nim`; program `trade_repro.nim`; tests `link_hostile_test.nim`, `linksync_bench.nim` | `gba/link.rs`, `netcore.rs`, `netlink.rs`, `rollback.rs`; bins of the same names | Sockets → `std::net`. Calls `common/linkproto.rs`/`linksync.rs` (L1 writes them; their Nim signatures fix the Rust ones). `link_hostile_test` also needs GB link/rollback (L1): port it, it compiles when L1 lands. zippy → `miniz_oxide`. Ownership rule for two linked machines: see the top of `gb/link.rs` once L1 has written it; if it is not there yet, choose the same obvious shape (the session struct owns `Vec<Box<Gba>>` or takes `&mut [&mut Gba]`) and note it. |
| L3 | `nds/air.nim`; test `nds_wifi_test.nim`; tool `tools/ndsair.nim` | `nds/air.rs`; bin `nds_wifi_test.rs`; `dingbat-tools/src/bin/ndsair.rs` | `nds/io/wifi.rs` posts frames and acks to a mailbox on `Air` instead of calling the other stations directly (see its `// PORT:` notes): `air.rs` delivers them, in the order the Nim's direct calls would have happened (the sender is skipped, as `wifi.nim:413`). |
| H3 | the `when defined(cpu_testbus)` sites in `gb/gb.nim`, `gb/memory.nim`, `gba/bus.nim`, `gba/cpu.nim`, `gba/gba.nim`; tests `singlestep_test.nim`, `singlestep_sm83.nim`, `singlestep_arm7.nim` | the matching `#[cfg(feature = "cpu_testbus")]` code in those core files; bin `singlestep_test.rs` with `support/singlestep_sm83.rs`, `support/singlestep_arm7.rs` | Built with `--features cpu_testbus` and `--target-dir target/testbus`. Vectors: `DINGBAT_SINGLESTEP_CACHE=~/.cache/dingbat-singlestep` (read-only). Compare the Rust run's summary with `./singlestep_test`'s. |

## Harness, runner, benchmarks

| Id | Nim | Rust (owns) | Notes |
|---|---|---|---|
| H1 | `tests/dingbat_test.nim`, helper `png_reader.nim` | bin `dingbat_test.rs`, `support/png_reader.rs` | The single-ROM harness every suite runs through. Same CLI, same stdout, same exit codes, same screenshot bytes: the runner parses its output. Link modes call L1/L2 code and compile when those land; everything else must build and be verified now (blargg, mooneye, mgba-suite, jsmolka, gambatte, docboy, screenshot, stateroundtrip: ROMs in `/tmp/dingbat-test-roms`, `~/.cache/dingbat-roms-agent-a392`, `tests/roms`). Uses `support/gb_timed_input.rs` (bucket T1 writes it). |
| H2 | `tests/dingbat_test_runner.nim` | bin `dingbat_test_runner.rs` | Downloads/caches ROM sets, shells out to the harness, writes `tests/results*.md`, exits non-zero on a regression. The harness it runs is `dingbat_test` beside its own executable. Zip extraction: smallest thing that works (a hand-written central-directory reader over `miniz_oxide`, or the `zip` crate without default features). Network fetches go through whatever the Nim uses (curl); do not re-download what the cache has. Verify by running one small suite end to end with `DINGBAT_ROM_CACHE=/tmp/dingbat-test-roms` against the Nim harness binary `./dingbat_test` first (the Rust harness may not be ready), with the results files redirected or restored afterwards: `tests/results*.md` must be left byte-identical to git. |
| H4 | `tests/dingbat_bench.nim`, `tests/nds_perf_test.nim`, `tests/latency_probe.nim` | bins of the same names | `dingbat_bench` uses `common/rewind.rs` (C2) and compiles fully when that lands. Same CLI and output format; timings will differ, everything else (frame counts, hashes, checks) must not. |

## Tests

| Id | Nim tests → bins of the same names | Notes |
|---|---|---|
| T1 | `gb_lcd_on_pacing_test`, `gb_obj_abort_late_test`, `gb_window_scx_test`, `gb_timed_input_test` (+ helper `gb_timed_input.nim` → `support/`, write it FIRST: H1 uses it), `gbapu_rebase_test`, `mbc3_test`, `mbc7_test`, `savefooter_test`, `sgb_test`, `gb_printer_test`, `psg_agb_test` | `gb_lcd_on_pacing_test` needs feature `gb_dot_counter`: port the `when defined(gb_dot_counter)` sites in `gb/ppu.nim`, `gb/fifo_ppu.nim` as `#[cfg(feature = "gb_dot_counter")]`, build that bin with `--features gb_dot_counter --target-dir target/dotcounter`. |
| T2 | `cheats_test`, `cheats_integration_test`, `lcdresponse_test`, `timestretch_test`, `inflate_bound_test`, `clip_replay_test` | zippy comparisons → `miniz_oxide`. |
| T3 | `savestate_compat_test`, `state_soak_test`, `state_hygiene_test`, `silent_audio_test` | `state_soak_test.nim` is both an executable and (under `-d:soak_lib`) the library the other two `include`: put the shared part in `support/state_soak.rs`. `state_soak_test` and `state_hygiene_test` are built with `DINGBAT_GBA_QUIRKY=false` and `--target-dir target/quirky-off`. `state_soak_test` uses `common/rewind.rs` (C2). `savestate_compat_test` pins enum ordinals at compile time in Nim: make them `const` assertions. |
| T4 | `ppucomposite_test`, `ppubgunpack_test`, `ppuobjlist_test`, `render_skip_test` | Reach deep into the GBA PPU; harness-only fallbacks (`when defined(test_harness)`) may be missing from `gba/ppu.rs`: add them literally. |
| T5 | `gba_rtc_test`, `mp2k_pass_test`, `cyclelaws_test`, `swihalt_test`, `irqburst_test`, `mgba_video`, `mgba_misc_drive`, `biosdrv_probe`, `mp2k_probe`, `mp2k_sweep` | The last five are programs, not pass/fail tests: same CLI and output. |
| T6 | `nds_hle_bios_test`, `nds_cpu_test`, `nds_boot_test`, `nds_cheats_test` | DS ROMs: `~/.cache/dingbat-nds/roms` (read-only). |
| T7 | `nds_3d_test`, `nds_2d_test`, `nds_spu_test`; tool `tools/ndsrun.nim` → `dingbat-tools/src/bin/ndsrun.rs` plus `dingbat-tests/src/support/ndsrun.rs` if `nds_2d_test` imports parts of it | zippy → `miniz_oxide`. |
| T8 | `nds_savestate_test`, `nds_periph_test`, `nds_system_test`, `nds_slot2_test`, `nds_compat_test`, `nds_testroms_test` | `nds_savestate_test` uses `nds/air.rs` (L3). |

## Front ends and tools (second round; rows filled in when it starts)

| Id | Nim | Rust |
|---|---|---|
| F1 | `src/dingbat_ios.nim`; test `ios_api_test.nim` | `dingbat-ios`; bin `ios_api_test.rs` |
| F2 | `src/dingbat_wasm.nim`, `src/dingbat_nds_wasm.nim` | `dingbat-em` |
| F3 | `src/dingbat.nim`, `src/dingbat/frontend/*.nim`; tests `desktop_*_test.nim`, `online_peer.nim`; `web/signaling/server.nim` | `dingbat-desktop`, `dingbat-signaling` |
| F4 | `tools/**/*.nim` that drive a core (playtest driver, `ndssweep`, `statefuzz`, `replay_report`, the small dump tools) | `dingbat-tools/src/bin/` |
