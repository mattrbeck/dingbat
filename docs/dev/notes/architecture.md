# Architecture

A map, not an essay. Trust the tree over this file.

## Two cores, one design

The emulator exists twice: in Rust (`rust/crates/dingbat-core`) and in Nim
(`src/dingbat/`), which the Rust was ported from line for line, with the same file
names, proc names and constants. They give the same pictures and
save states for every game, and read each other's states. The iOS app runs Rust alone; the web app runs Rust by default and keeps Nim
behind Settings > General > Advanced > Rust core; the desktop app runs Nim. A change to
emulation goes into both: `rust.yml` warns about a Nim file changed without its twin and
compares the two (rust/PORTING.md, "Checking a core against Nim").

## Build targets

| Target | Entry | Build | Links |
|---|---|---|---|
| iOS | `rust/crates/dingbat-ios` | `rust/tools/build-ios-core.sh` → static libs in `ios/lib-rust/` | Swift shell in `ios/Dingbat/`, header `ios/include/dingbat.h`; docs/dev/ios-app.md |
| Browser (wasm) | `rust/crates/dingbat-em` (GB/GBC/GBA), `rust/crates/dingbat-em-nds` (DS) | `OUT=web/rust rust/web-em/build.sh` | Emscripten, with the link flags of `src/dingbat_wasm.nims` (JS presents the picture, plays the sound and reads the keys); emits `web/rust/em.js` + `em.wasm` and `web/rust/nds/`; the exported `_wasm_*`/`_link_*`/`_rollback_*`/`_netlink_*` C ABI is what `web/index.js` calls |
| Browser, Nim core | `src/dingbat_wasm.nim`, `src/dingbat_nds_wasm.nim` | `nimble wasm` (`-d:emscripten`; flags in the `.nims` beside each) | the same ABI (typed by `web/types/em.d.ts`, generated from this file); emits `web/em.js` + `web/em.wasm` |
| Native GUI | `src/dingbat.nim` | `nim c -d:release src/dingbat.nim` | SDL 3 + OpenGL + Dear ImGui (imguin); per-OS link flags in `nim.cfg` (`-d:macdist` static on macOS, `-lGL` on Linux, static mingw on Windows) |
| Test harness, Rust | `rust/crates/dingbat-tests` | `rust/tools/ci.sh build` | twins of the Nim harness and of its test binaries |
| Test harness, Nim | `tests/dingbat_test.nim` (+ `dingbat_test_runner.nim`, `dingbat_bench.nim`) | `nimble test_build` / `bench_build`, always `-d:test_harness` | `-d:test_harness` makes `nim.cfg` skip the SDL 3/GL link flags, which is why headless binaries link on machines without SDL |

`rust/Cargo.toml` has the Rust profiles (fat LTO, one codegen unit, overflow checks off;
the iOS libraries unwind so a panic can be caught). `nim.cfg` sets the Nim core's
perf-critical globals: `threads:off`, `mm:arc` (component→parent back-refs must be
`{.cursor.}` or they leak), `opt:speed`, `-mno-outline` on arm64 (rationale in `nim.cfg`).

## How a core is put together

**Rust.** Each core (`gb`, `gba`, `nds`) is one namespace: its `mod.rs` re-exports every
module, and every file starts with `use super::*;`. The machine is one struct (`Gb`,
`Gba`, `Nds`) that owns its components, and what needs more than one component takes the
whole machine (`&mut self`), so there are no back-references. Types are in `types.rs`,
tuning constants in `knobs.rs` (`knob!`). `dingbat-core` is `#![forbid(unsafe_code)]`;
`unsafe` belongs to the crates around it. Files with a `_b` beside them (`ppu.rs`,
`ppu_b.rs`) are one Nim file in two halves. The long hardware notes stay in the Nim file.

**Nim: `include`, not `import`.** `gba/gba.nim` and `gb/gb.nim` are hubs: each declares
all of its core's types in one block, forward-declares cross-file procs, then `include`s every implementation file. Each
hub is one Nim module and one C translation unit, so the C compiler inlines across files
at plain `-O3` with no LTO. The `{.inline.}` hot procs (bus reads, barrel shifter,
`mbc_read_rom_lo/hi`) and the GB MBC flat-ROM fast path depend on that.

Rules: new fields go in the hub's type block; new procs in the included file; a proc
called before its file is included needs a forward declaration in the hub with the same
pragmas as the definition. Never `import` between core-internal files. Ordering
constraints are commented at the include lists (`hle_bios` before `arm/arm` + `thumb/thumb`;
`arm/arm` before `arm/lut`; `cb_opcodes` before `opcodes`).

## Directory map

Under `rust/crates/dingbat-core/src/`; the Nim twin of each file is at the same path under
`src/dingbat/`, as `.nim`.

`common/`: `cheats`, `config` (YAML), `input`, `linkproto` (network wire format),
`resampler`, `rewind` (ring of compressed XOR deltas), `scheduler` (one instance per
core), `serialize` (`.state` header; payload changes bump the per-core
`GBA_PAYLOAD_VERSION`/`GB_PAYLOAD_VERSION` with a migration, guarded by
`savestate_compat_test` in both languages), `inflate_bound`, `timestretch` (WSOLA),
`util`, `web_audio` (the web build's sample buffer; both APUs append to it). `atomicfile`
(save files; in Rust an app may hand them to a writer thread). Rust only: `zippy/` (the Nim
library's deflate, so states compress to the same bytes). Nim only: `emu` (the `Emu` base
the front-ends drive), `lut_macros` (compile-time decode tables; in Rust
`rust/tools/gen_gba_luts.py` writes them into `gba/arm/lut.rs` and `gba/thumb/thumb_lut.rs`).

`gba/`: `reg`, `pipeline`, `cartridge`, `storage` + `storage/{sram,flash,eeprom}`,
`gpio`, `rtc`, `interrupts`, `keypad`, `waitloop`, `hle_bios`, `hle_sound`, `arm/arm` +
`arm/lut`, `thumb/thumb`, `cpu`, `apu/` + `apu`, `timer`, `serial`, `dma`, `bus`, `mp2k` /
`gs_bon` (sound-driver HLE shadow mixers), `ppu`, `mmio`, `savestate`, and on top `link`,
`rollback`, `netcore`, `netlink`. `src/dingbat/gba/hle_bios.s` is the whole stub BIOS: the
vectors, the interrupt handler, the exception routine, the SWI dispatcher and routines
(ARM code the emulated CPU runs), and the traps and tables the host side of the HLE keeps
there; `tools/gba_hle_bios.sh` assembles it into `hle_bios_image.nim`, which
`hle_bios_image.rs` copies and `bus` lays down as the stub image before balancing its
checksum.

`gb/`: `mbc/` (one file per mapper), `apu/` + `apu`, `interrupts`, `serial`, `timer`,
`joypad`, `sgb`, `ppu` (shared base), `fifo_ppu`, `memory`, `cb_opcodes`, `opcodes`,
`cpu`, `savestate`, and on top `link`, `rollback`.

`nds/`: docs/nds/spec.md, "Layout".

`src/dingbat/frontend/` (Nim): the native GUI's ImGui widgets.

## Web front-end (`web/`)

Script-tag, no-build: `index.html` loads `glpresent.js`, `framegrid.js` (the game loop's
clock, shared with the embed), `settings.js` (the Settings map and its renderer:
docs/dev/settings-design.md), `index.js` (the whole app),
`sdputil.js`, `netplay.js`, `em.js` as plain scripts in one global scope. `embed.html` +
`embed.js` is the 2P pane.

- `web/types/`: `tsc --checkJs` over the shipped files; `em.d.ts` is generated from the
  `{.exportc.}` procs in `src/dingbat_wasm.nim` (`node web/types/gen-emdts.mjs`, CI checks
  staleness); `globals.d.ts` is hand-written.
- `sw.js`: its `ASSETS` precache list must name every script `index.html` loads
  (`web/tests/sw-assets.test.mjs` is the tripwire).
- `web/tests/`: node:vm unit suite over the real `index.js` (`web/tests/README.md`).
- `web/signaling/`: room-code rendezvous (`server.js`, and `server.nim` for VPS deployment;
  its Rust twin is `rust/crates/dingbat-signaling`).
- `serve.py`: dev server; must send `same-origin-allow-popups` COOP or Drive sign-in breaks.
- `web/bench/`: browser throughput bench.

## Tests, tools, docs

- `tests/` — harnesses, committed baselines, homebrew ROMs: `tests/README.md`.
- `tools/` — `gbfuzz/`, `romfuzz/` (cross-emulator library sweeps), `gbgate/`, `gbdiff/`,
  `gbppu/`, `gbapu/`, `gbprobe/`, `gbphoto/`, `nbadiff/`, `mp2k_*.py` / `pcmdiff.py`.
- `docs/` — usage, building, multiplayer, performance, hardware-probe catalog, Pan Docs
  disagreement list, per-suite triage. `docker/`, `.github/workflows/` — cross-build, CI.
