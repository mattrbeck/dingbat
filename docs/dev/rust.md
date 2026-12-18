# The Rust code: layout, conventions, checks, CI

Everything dingbat runs is Rust, under `rust/`: the cores, the web and iOS
exports, the desktop app, the signaling server, the tests and the tools.

## Crates

| crate | what |
| --- | --- |
| `dingbat-core` | the GB/GBC, GBA and DS cores and `common/` (scheduler, serialization, sound, cheats, rewind, link). `#![forbid(unsafe_code)]` |
| `dingbat-em`, `dingbat-em-nds` | the web exports (`web/index.js`, `createNdsCore`), linked by emcc: `rust/web-em/build.sh` |
| `dingbat-ios` | the C API the iOS app links (`ios/include/dingbat.h`): `rust/tools/build-ios-core.sh` |
| `dingbat-applepack` | Apple's LZ4 (libcompression) for `common/fastpack.rs`, a C call kept out of the core |
| `dingbat-desktop` | the desktop app and its front end; every `unsafe` is in `src/sys/` |
| `dingbat-signaling` | the signaling server as deployed ([signaling-deploy.md](signaling-deploy.md)) |
| `dingbat-cli` | `dingbat-rs`: the tracers (`<core>trace`) the reference traces and lockstep use |
| `dingbat-web` | the tracers built for wasm (`node rust/web/trace.mjs <rom> <frames>`) |
| `dingbat-tests` | one binary per test (`src/bin/<name>.rs`), the ROM-suite runner (`dingbat_test_runner`) and harness (`dingbat_test`), the fuzz targets |
| `dingbat-tools` | the programs `tools/` drives a core through (playtest's `dingbat_driver`, `dingbat_shot`, `statefuzz`, ...) |
| `dingbat-util` | what the tests, tools and desktop app share: the option parser, number parsing, PNG/PPM/WAV/JSON files, FNV hashes, the seeded generator. `#![forbid(unsafe_code)]` |

## Conventions in the cores

- A core (`gb`, `gba`) is one namespace: every file starts with
  `use super::*;` (or `use crate::gb::*;` from a subdirectory) and the core's
  `mod.rs` re-exports every module with `pub use`, so a function is callable
  by its bare name from any file of the core. Items and struct fields are
  `pub`. The DS core is the exception: its modules share names (`read_reg`,
  `on_event`, `render_line`), so they are declared flat and called qualified
  (`irq::raise_irq(...)`, `nds/mod.rs`). A DS component's function takes the
  other parts it reaches (`sched`, `irq`) as parameters after the component;
  one that needs the bus takes `n: &mut Nds` first.
- A function that works on the machine takes it first, `gb: &mut Gb` (or
  `gba`, `nds`), and reaches components through it (`gb.cpu.pc`,
  `gb.memory.hram[i]`), even when it only reads. A function that needs only
  one component takes `&T` or `&mut T` to it. When the borrow checker
  objects to `f(gb, gb.x.y)`, evaluate the argument into a `let` first.
- Names: snake_case functions; a name shared by several types gets the type
  as a suffix (`fnv1a` / `fnv1a_str`, `render_cheats_widget`); a variant's
  method is `<variant>_<name>` (`mbc1_read`) and the base name dispatches.
  Rust keywords used as names take a trailing underscore (`type_`, `fn_`).
  Enum members keep their short prefixed spelling (`etIME`, `fsSleep`).
- A closed family (the cartridge mappers, GBA storage, serial drivers) is a
  struct with the shared fields and a `kind` enum carrying each variant's
  own; an accessor (`gb.cartridge.mbc1()`, `mbc1_ref()`) panics on the wrong
  kind. A type extending another holds it as `base` and derefs to it.
- Enums: `ord_enum!` (`crate::util`) gives `from_ord(u8) -> Option<Self>`,
  `ord()` and `COUNT`; a set of an enum is a `u32`/`u64` bit mask, bit =
  ordinal. Every struct derives `Clone` and builds its all-zero state.
- Integers: overflow checks are off in every profile (`rust/Cargo.toml`), so
  `+ - * << >>` wrap and shift counts are masked; write plain operators.
- The scheduler holds no closures: events dispatch through `SchedHost`
  (`sched_tick(gb, n)`, `sched_call_current(gb)`); the rest are methods
  (`gb.scheduler.schedule(c, kind)`).
- Serialization (`common/serialize.rs`): `Writer` is infallible; every
  `Reader` call and every state load returns `Result<_, StateError>`
  (`r.read_u16()?`, `check_range(...)?`). Never change what a state holds
  without a revision (`docs/dev/savestate_compat.md`).
- Knobs: `knob!(X: isize = 2);` (`crate::util`) is a constant a build can
  override through the environment; `rust/tools/variant.sh [-f FEATURES]
  KNOB=V ... BIN` builds a binary so, beside the others.
- Process-wide state is a `thread_local!` with `Cell`/`RefCell`, never
  `static mut`; per-machine state is a field of the machine.
- Clock reads go through `crate::common::host`.
- A panic is a bug. The release profiles abort on one; the iOS library
  (`panic = "unwind"`, `crates/dingbat-ios/src/api.rs`) faults the core
  instead, and the desktop app (profile `desktop`) closes that game with a
  notice (`crates/dingbat-desktop/src/app_fault.rs`). The web page handles a
  dead core itself. Diagnostics in a core go through `echo!` (stderr, never
  panics); tools and tests use `eprintln!`.
- `common/zippy/` is zippy 0.10.20's deflate encoder, so packed states,
  rewind and clip snapshots keep their bytes; its test pins them to hashes.
  One change from zippy: it counts the codes of each length in a u16, not a
  u8, so 256 or more literal/length codes of one length with longer codes
  present still give a stream that inflates (`one_length_256_codes_inflate`
  pins those bytes). Inflate is miniz_oxide.

## Checking a change

- **Tests and suites**: the CI steps below, each runnable on a desk.
- **Reference traces.** `rust/tools/refs.py check` runs `dingbat-rs
  <core>trace --every=100` over `tests/roms`, the downloaded ROM cache (less
  its four largest suites) and the DS ROMs, and compares the picture, audio
  and state chains with `tests/trace_refs.txt`, naming per ROM the first
  100-frame span that moved and in what. A change meant to move a ROM's
  output updates the file (`refs.py update`) in the same commit, saying
  which ROMs moved and why.
- **Two builds in lockstep.** `rust/tools/lockstep.py --a=<rev> [--b=<rev or
  binary>] rom...` builds each revision once (cached under
  `rust/target/lockstep/`) and reports the first frame whose picture or
  state differs, then for GB/GBA the first instruction.
- **The playtest corpus**: `.claude/skills/playtest-train/SKILL.md`.

## The iOS library

`rust/tools/build-ios-core.sh` builds `crates/dingbat-ios` into
`ios/lib-rust/`. A release is profile-guided:

    rust/tools/ios-pgo.sh <out.profdata> <rom>...
    PGO=<out.profdata> rust/tools/build-ios-core.sh device

then the archive line in [ios-app.md](ios-app.md).

## CI

`.github/workflows/rust.yml`, on pushes to main and PRs that touch `rust/`,
`tests/`, the HLE BIOS scripts or `web/signaling/`, and by hand. Every step is
a subcommand of `rust/tools/ci.sh` (alone, it lists them); on a desk, in this
order:

    (cd rust && cargo fetch --locked)
    python3 rust/tools/ci_changes.py origin/main HEAD   # which jobs a push needs
    rust/tools/ci.sh generated
    rust/tools/ci.sh build
    rust/tools/ci.sh core
    rust/tools/ci.sh ios
    rust/tools/ci.sh unit --extra   # DINGBAT_NDS_ROMS
    rust/tools/ci.sh link
    rust/tools/ci.sh suite      # DINGBAT_ROM_CACHE, DINGBAT_SINGLESTEP_CACHE
    rust/tools/ci.sh signaling
    rust/tools/ci.sh cli
    rust/tools/ci.sh refs check # DINGBAT_ROM_CACHE, DINGBAT_NDS_ROMS
    rust/tools/fuzz.sh gbstate  # also gbastate, inflate, zip, gbrom, gbarom, gbsave, gbasave, ndsrom, link

- **changes** decides which jobs a push needs (`ci_changes.py`).
- **tests**: `generated` first (the HLE BIOS images and the GBA dispatch
  tables must be what their generators write), then one core build per
  feature set (main, `cpu_testbus`, `gb_dot_counter`, the unit-test build,
  the iOS API's test build, which unwinds, the wasm type-check), the core's
  and the iOS API's unit tests, the test binaries (`UNIT_TESTS` and
  `EXTRA_TESTS` in ci.sh, the DS ones with test.yml's DS ROMs), link
  acceptance, and the ROM suites: every `tests/results*.md` must come out as
  committed (bar the `*Generated:` line). The suites download their ROMs
  into the job's cache (`test-roms-...`, keyed in rust.yml; bump it with a
  download URL or version), which the other jobs restore.
- **macos**: the tests job on macOS (arm64) less the ROM suites and the
  online link test. **windows**: the core's unit tests.
- **signaling** (with tests): the server as deployed, static for x86_64
  Linux (musl, profile `signaling`): its unit tests, `server.test.mjs`
  against that binary, and the binary with its sha256 as an artifact. A desk
  off Linux builds it for itself.
- **fuzz** (with tests): `rust/tools/fuzz.sh`, a minute of libFuzzer on each
  of `fuzz.rs`'s targets after replaying `tests/fuzz/regress`. A panic is
  the finding. It needs a clang that ships libFuzzer (Homebrew's llvm on a
  Mac) and no crate. `ndsstate` runs on a desk only.
- **refs**: `dingbat-rs` built (`cli`) and `refs check`; the file the run
  makes is uploaded, for a DS ROM CI built with other bytes or a ROM the
  committed file lacks.

Builds run one after another on a desk; `DINGBAT_RUST_BUILDS=N` runs N at
once (CI: the core count). `build` type-checks the web crates when the
toolchain has the `wasm32-unknown-emscripten` target (CI requires it); with `deps/webrtc` (`.github/scripts/build-webrtc.sh deps/webrtc`)
it also builds and runs the online link test. CI pins the toolchain with
`RUSTUP_TOOLCHAIN` (rust.yml's env); bump it there.

Build the desktop app with `-p dingbat-desktop`, never in a workspace-wide
`cargo build`/`check`: feature unification would give it the core with
`dingbat-tests`' `test_harness`, which the app does not compile against.
Its ImGui declarations (`src/sys/cimgui_*.rs`, from `rust/tools/gen-cimgui`)
were generated on LP64 macOS; Linux has the same layouts (the file's layout
asserts check); Windows (LLP64) is unchecked.

The web app's own checks (Node unit tests, tsc, the signaling server's room
lifecycle, the shaders in Chromium and WebKit, the end-to-end suites) are
`.github/workflows/test.yml`'s.
