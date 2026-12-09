# Brief for phase 2: everything that is still Nim

You are porting part of the dingbat emulator from Nim to Rust, line for line. Work in the git worktree /Users/matt/code/dingbat/.claude/worktrees/emulator-rust-rewrite-d69b4a (do not cd elsewhere, do not commit, do not touch git, never push).

Where things stand: the three cores (GB/GBC `gb/`, GBA `gba/`, DS `nds/`) and most of `common/` are already in Rust under `rust/crates/dingbat-core/src/` and run bit-identically to the Nim cores (pixels and full save-state bytes on every frame of 5,644 ROMs). Phase 2 ports the rest: link play / rollback / rewind, the test suite, the benchmarks, the front ends and the tools. Your bucket is one row of `rust/PHASE2_SPLIT.md`.

READ FIRST: `rust/PORTING.md` (the translation rules; binding), the sections of `rust/PORT_NOTES.md` for the core(s) you touch (settled names and conventions; binding), and your row in `rust/PHASE2_SPLIT.md`. When unsure how a Nim construct should look in Rust, find a similar construct in the already-ported core and read it next to its Nim source.

## Rules for every bucket

- **Line for line.** Translate every statement and branch; never summarise, simplify, merge, reorder or "improve". Keep integer widths, operand order, evaluation order and float types exactly. Names: Nim identifiers keep their spelling in snake_case as PORTING.md says. A test's check messages and printed lines stay byte-identical to the Nim test's.
- **The Nim is the reference** and is not to be changed (no edits under `src/` or `tests/*.nim`).
- **Unsafe.** `dingbat-core`, `dingbat-tests` and `dingbat-tools` are safe Rust only (`#![forbid(unsafe_code)]` at the top of every crate root / every bin). Only C-boundary crates (`dingbat-ios`, `dingbat-em`, `dingbat-ffi`, the desktop's binding module) may use `unsafe`, and only in the thin export / binding layer, each block with a `// SAFETY:` line.
- **Dependencies.** Prefer std. A new crate dependency is allowed only where the Nim uses a library with no std equivalent (zip archives, yaml, PNG inflate → `miniz_oxide` is already there). Add it only to YOUR crate's Cargo.toml and list it in your report. Never add a dependency to `dingbat-core` without it being unavoidable.
- **Core gaps.** If the code you port calls something in a core that has no Rust counterpart yet (a `when defined(test_harness)` hook, an accessor, a helper that was dropped as unused), add it to the core file where the Nim has it, translated literally, as a small additive edit (never restructure or reformat existing code; other people are editing the same files, so use minimal, well-anchored edits and re-read the file right before editing). `when defined(test_harness)` → `#[cfg(feature = "test_harness")]`. List every such addition in your report. Do NOT change existing core behaviour: after phase 2 the lockstep sweeps are re-run and must still be bit-identical.
- **Other defines.** `-d:cpu_testbus` and `-d:gb_dot_counter` are cargo features of `dingbat-core` with the same names (re-exported by `dingbat-tests`). `{.booldefine.}`/`{.intdefine.}` knobs are `knob!` consts read from the environment at compile time (`DINGBAT_<NAME>`), see PORTING.md "Knobs"; a test built with `-d:gba_quirky=false` is built with `DINGBAT_GBA_QUIRKY=false` and its own `--target-dir` (see below).
- **Exceptions.** Nim `raise`/`try` → `Result` and `?` (PORTING.md); a test that expects a raise checks for `Err`. The release profile aborts on panic, so never rely on catching a panic.
- **Comments** stay lean: keep the Nim's doc comment where it explains why; mark each real deviation with a one-line `// PORT:`; no narration.
- **Scratch space**: a uniquely named directory under `/private/tmp/claude-501/s/835165567059/scratchpad/` (your bucket id + random suffix). Clean it up. ROM libraries (`~/.cache/dingbat-*`, `~/Documents/emu`, `/tmp/dingbat-test-roms`, `tests/roms`) are READ-ONLY: never write next to a ROM; if a program would write a save file beside its ROM, run it on a symlink or copy in your scratch directory.
- **Never launch a GUI app, a simulator or a browser.** Headless only.
- No file ever contains another emulator's source. Do not commit `.nds`/`.elf` files.

## Building and checking (the machine is small)

- From `rust/`. ONE cargo command at a time; never `-j` above 4; never run two heavy jobs (cargo, nim, a test binary) at once. Cargo's lock is shared by everyone: a command may wait for the lock, that is normal.
- Type-check: `cargo check -p <crate> [--bin <name>] 2>&1 | grep -E "^(error|warning: unused)" -A 12 | head -150`. Fix every error in YOUR files. Errors in files you do not own (someone else mid-edit) are not yours: wait and retry; do not edit them.
- Run: `cargo build --profile testrel -p <crate> --bin <name>` → `rust/target/testrel/<name>` (fast link; do not use `--release` while iterating: its LTO link takes a minute).
- A bin that needs a feature or a knob: `cargo build --profile testrel -p dingbat-tests --bin <name> --features cpu_testbus`; with a knob: `DINGBAT_GBA_QUIRKY=false cargo build --profile testrel --target-dir target/quirky-off -p dingbat-tests --bin <name>` (a separate target dir, so the shared one is not rebuilt back and forth). Say so in the bin's header comment.
- Write each file complete and syntactically whole in one go: a half-written file stops everyone's build of that crate.
- **Verify against the Nim original.** For a test or tool: build the Nim one once (`nim c -d:test_harness -d:release --hints:off --warnings:off --path:src [--path:tests] [its extra flags from .github/scripts/build-tests.sh] --nimcache:<your scratch>/nc -o:<your scratch>/<name>_nim tests/<name>.nim`), run both, and compare output line by line. They must agree: same checks, same PASS/FAIL lines, same exit code (timings and temp paths aside). If the Rust test fails where the Nim passes, find out which side is wrong: a mistranslated test is yours to fix; a real difference in a core is a finding — fix it only if it is a small, certain mistranslation in the core (report it with Nim file:line and Rust file:line), otherwise report it and leave the test failing honestly. Never weaken a check to make it pass.

## Test binaries (`rust/crates/dingbat-tests`)

- One Nim test executable → one `src/bin/<name>.rs` (cargo finds it without a Cargo.toml entry). `<name>` is the Nim file's stem (`mbc3_test.nim` → `mbc3_test.rs`), unless your row says otherwise. Start each bin with `#![forbid(unsafe_code)]` and `#![allow(non_snake_case, non_upper_case_globals, unused)]` as needed.
- A Nim file other tests `import`/`include` (a helper, not an executable) → `src/support/<name>.rs`, used with `#[path = "../support/<name>.rs"] mod <name>;`. Your row says which helpers are yours; use others' the same way once they exist.
- Module-level Nim statements become `fn main()`; module-level `var`s become locals of `main` passed down, or `thread_local!` only when procs really share them. `quit(n)` → `std::process::exit(n)`.
- Core APIs: `use dingbat_core::gb::*;` / `gba::*` (one namespace each), `dingbat_core::nds::<module>::...`, `dingbat_core::common::<module>::...`. Procs take the machine first (`step_frame(&mut gb)`), fields are reached directly as in Nim.
- Temp files: `std::env::temp_dir()` + a unique name; remove them.

## Final report (plain text, at most ~40 lines)

Files and line counts; for each test/tool: Nim result vs Rust result (counts of checks, pass/fail, exit code) and how you compared; every core addition (file, what); every real core difference found (Nim file:line, Rust file:line, fixed or not); every `// PORT:` deviation that changes behaviour; dependencies added; anything not ported and why.
