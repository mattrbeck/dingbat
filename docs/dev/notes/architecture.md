# Architecture

A map, not an essay. Trust the tree over this file.

## Build targets

Everything is Rust, under `rust/` ([../rust.md](../rust.md)): one core crate and the
front ends around it.

| Target | Entry | Build | Links |
|---|---|---|---|
| iOS | `rust/crates/dingbat-ios` | `rust/tools/build-ios-core.sh` → static libs in `ios/lib-rust/` | Swift shell in `ios/Dingbat/`, header `ios/include/dingbat.h`; docs/dev/ios-app.md |
| Browser (wasm) | `rust/crates/dingbat-em` (GB/GBC/GBA), `rust/crates/dingbat-em-nds` (DS) | `rust/web-em/build.sh` | Emscripten, with the link flags in the script and the exports in `em.exports`/`nds.exports` beside it (JS presents the picture, plays the sound and reads the keys); emits `web/em.js` + `em.wasm` and `web/nds/nds.js` + `nds.wasm`; the exported `_wasm_*`/`_link_*`/`_rollback_*`/`_netlink_*` C ABI is what `web/index.js` calls (typed by `web/types/em.d.ts`) |
| Native GUI | `rust/crates/dingbat-desktop` | `cargo build --profile desktop -p dingbat-desktop --bin dingbat` (docs/building.md) | SDL 3 + Metal (macOS) or OpenGL 3.3 + Dear ImGui (vendored cimgui, built by `build.rs`) |
| Test harness | `rust/crates/dingbat-tests` | `rust/tools/ci.sh build` | `tests/README.md` |

`rust/Cargo.toml` has the profiles (fat LTO, one codegen unit, overflow checks off;
the iOS library and the desktop app unwind so a panic can be caught).

## How a core is put together

**Rust.** Each core (`gb`, `gba`, `nds`) is one namespace: its `mod.rs` re-exports every
module, and every file starts with `use super::*;`. The machine is one struct (`Gb`,
`Gba`, `Nds`) that owns its components, and what needs more than one component takes the
whole machine (`&mut self`), so there are no back-references. Types are in `types.rs`,
tuning constants in `knobs.rs` (`knob!`). `dingbat-core` is `#![forbid(unsafe_code)]`;
`unsafe` belongs to the crates around it. Some modules are split in two files, the
second taking over where the first stops (`ppu.rs` and `ppu_regs.rs`, `bus.rs` and
`bus_access.rs`).

## Directory map

Under `rust/crates/dingbat-core/src/`.

`common/`: `cheats`, `input`, `linkproto` (network wire format),
`resampler`, `rewind` (ring of compressed XOR deltas), `scheduler` (one instance per
core), `serialize` (`.state` header; payload changes bump the per-core
`GBA_PAYLOAD_VERSION`/`GB_PAYLOAD_VERSION` with a migration, guarded by
`savestate_compat_test`), `inflate_bound`, `timestretch` (WSOLA),
`util`, `web_audio` (the web build's sample buffer; both APUs append to it). `atomicfile`
(save files; an app may hand them to a writer thread). `zippy/` (zippy's deflate
encoder, so states compress to the same bytes). The GBA decode tables are generated:
`rust/tools/gen_gba_luts.py` writes `gba/arm/lut.rs` and `gba/thumb/thumb_lut.rs`.

`gba/`: `reg`, `pipeline`, `cartridge`, `storage` + `storage/{sram,flash,eeprom}`,
`gpio`, `rtc`, `interrupts`, `keypad`, `waitloop`, `hle_bios`, `hle_sound`, `arm/arm` +
`arm/lut`, `thumb/thumb`, `cpu`, `apu/` + `apu`, `timer`, `serial`, `dma`, `bus`, `mp2k` /
`gs_bon` (sound-driver HLE shadow mixers), `ppu`, `mmio`, `savestate`, and on top `link`,
`rollback`, `netcore`, `netlink`. `hle_bios.s` is the whole stub BIOS: the
vectors, the interrupt handler, the exception routine, the SWI dispatcher and routines
(ARM code the emulated CPU runs), and the traps and tables the host side of the HLE keeps
there; `tools/gba_hle_bios.sh` assembles it into `hle_bios_image.rs` (its `--check`
runs in CI), which `bus` lays down as the stub image before balancing its checksum.

`gb/`: `mbc/` (one file per mapper), `apu/` + `apu`, `interrupts`, `serial`, `timer`,
`joypad`, `sgb`, `ppu` (shared base), `fifo_ppu`, `memory`, `cb_opcodes`, `opcodes`,
`cpu`, `savestate`, and on top `link`, `rollback`.

`nds/`: docs/nds/spec.md, "Layout".

`rust/crates/dingbat-desktop/src/`: the native GUI and its ImGui widgets; `config`
(the settings file, `dingbat.json`).

## Web front-end (`web/`)

Script-tag, no-build: `index.html` loads `glpresent.js`, `framegrid.js` (the game loop's
clock, shared with the embed), `settings.js` (the Settings map and its renderer:
docs/dev/settings-design.md), `index.js` (the whole app),
`sdputil.js`, `netplay.js`, `em.js` as plain scripts in one global scope. `embed.html` +
`embed.js` is the 2P pane.

- `web/types/`: `tsc --checkJs` over the shipped files; `em.d.ts` is generated from the
  `extern "C"` functions of `rust/crates/dingbat-em/src/lib.rs` that `rust/web-em/em.exports`
  lists (`node web/types/gen-emdts.mjs`, CI checks staleness); `globals.d.ts` is hand-written.
- `sw.js`: its `ASSETS` precache list must name every script `index.html` loads
  (`web/tests/sw-assets.test.mjs` is the tripwire).
- `web/tests/`: node:vm unit suite over the real `index.js` (`web/tests/README.md`).
- `web/signaling/`: room-code rendezvous (`server.js` for development and tests;
  the one to deploy is `rust/crates/dingbat-signaling`).
- `serve.py`: dev server; must send `same-origin-allow-popups` COOP or Drive sign-in breaks.
- `web/bench/`: browser throughput bench.

## Tests, tools, docs

- `tests/` — harnesses, committed baselines, homebrew ROMs: `tests/README.md`.
- `tools/` — `gbfuzz/`, `romfuzz/` (cross-emulator library sweeps), `gbgate/`, `gbdiff/`,
  `gbppu/`, `gbapu/`, `gbprobe/`, `gbphoto/`, `nbadiff/`, `mp2k_*.py` / `pcmdiff.py`.
- `docs/` — usage, building, multiplayer, performance, hardware-probe catalog, Pan Docs
  disagreement list, per-suite triage. `docker/`, `.github/workflows/` — cross-build, CI.
