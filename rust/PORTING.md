# Porting Nim to Rust: the rules

The port is line for line. A reader should be able to put a Nim file and its
Rust file side by side and match them proc by proc, statement by statement.
Do not redesign, simplify, reorder or "improve" anything; idiomatic Rust comes
later. When a rule below does not cover a case, pick the most literal
translation and leave a `// PORT:` note saying what you did.

The Nim source under `src/dingbat/` is the reference and stays untouched
(except where a task says otherwise).

## Layout

- `crates/dingbat-core` holds every ported module. It has
  `#![forbid(unsafe_code)]`: no `unsafe`, no exceptions.
- One Nim file becomes one Rust file at the same relative path
  (`gb/mbc/mbc1.nim` -> `src/gb/mbc/mbc1.rs`).
- A core (`gb`, `gba`, `nds`) is one namespace in Nim (`include`). Keep that:
  every file in a core starts with `use super::*;` (or `use crate::gb::*;`
  from a subdirectory) and the core's `mod.rs` re-exports every module with
  `pub use`. So any proc is callable by its bare name from any file of the
  core, exactly as in Nim. Make every item `pub`.
- Comments: carry over a comment only where the Rust would be unclear
  without it. Do not copy the long hardware notes; the Nim file keeps them,
  and each Rust proc sits under the same name. No doc banners.

## Names

- Procs, fields, consts, types keep their Nim names exactly (`mem_tick_bus`,
  `GbCpu`, `STAT_IRQ_LEAD`). Nim is style-insensitive; where the source
  spells one name two ways, use the spelling at the definition.
- camelCase Nim procs become snake_case (`lz4Compress` -> `lz4_compress`).
- Rust keywords used as names get a trailing underscore: `type_`, `match_`,
  `loop_`, `ref_`, `mod_`, `in_`, `fn_`. Enum members keep their Nim
  spelling as written (`etIME`, `fsSleep`); allow the lint.
- Overloads (same name, different parameter types): the overload on the
  commonest type keeps the name; others get the distinguishing type as a
  suffix (`fnv1a` / `fnv1a_str`). A `method` implementation for a subtype is
  `<subtype>_<name>` in snake case (`mbc1_read`, `mbc1_write`), and the base
  name is the dispatcher.

## Types

| Nim | Rust |
| --- | --- |
| `int` | `isize` |
| `uint` | `usize` |
| `int8..int64`, `uint8..uint64` | `i8..i64`, `u8..u64` |
| `float`, `float64` / `float32` | `f64` / `f32` |
| `bool`, `char` | `bool`, `u8` |
| `byte` | `u8` |
| `string` holding bytes / text | `Vec<u8>` / `String` |
| `seq[T]` | `Vec<T>` |
| `array[N, T]` | `[T; N]`; boxed slice or `Vec<T>` of fixed length when a struct field is 4 KiB or more |
| `array[A..B, T]` (non-zero base) | `[T; B-A+1]`, index with `(i - A) as usize` |
| `openArray[T]` / `var openArray[T]` | `&[T]` / `&mut [T]` |
| `set[Enum]` | a `u32`/`u64` bit mask, bit = ordinal |
| `tuple` | Rust tuple, or a small struct when fields are named and used by name |
| `ref object` (a component) | plain `struct`, owned by value by its parent |
| `Option[T]` / nilable ref | `Option<T>` / `Option<Box<T>>` |
| `CycleCount` | `crate::common::scheduler::CycleCount` (u64; u32 on wasm32) |

- `enum` -> `#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
  #[repr(u8)]` with explicit discriminants where Nim has them. Use the
  `nim_enum!` macro in `crate::nim` which also gives `from_ord(u8) ->
  Option<Self>`, `ord()` and `COUNT`. `ord(x)` -> `x as isize`.
- Every struct derives `Clone` and has a constructor or `Default` giving
  the all-zero state Nim gives a new object (zero, false, empty, enum
  ordinal 0). Arrays too large for `Default` are filled by hand.
- Struct fields are all `pub`, same names, same order.
- A field declared under `when KNOB != 0:` is always present in Rust.

## Integers

All profiles build with overflow checks off, so `+ - * << >>` wrap exactly
as Nim's unsigned ops and `-d:danger` signed ops do. Measured: Nim masks the
shift count to the operand width, as Rust does. So:

- Write plain operators. No `wrapping_*`.
- `div` -> `/`, `mod` -> `%` (both truncate toward zero in both languages).
  `shr` on a signed type is arithmetic in both. `ashr` -> `>>` on signed.
- `T(x)` number conversions and `cast[T](x)` between integer types -> `x as T`.
  `uint8(some_bool)` / `ord(b)` -> `b as u8`. `bool(x)` is `x != 0`.
- `x.int`, `int(x)`: `x as isize`. Index with `arr[i as usize]`.
- `inc x` / `dec x` / `inc(x, n)` -> `x += 1` / `x -= 1` / `x += n`.
- `high(T)` / `low(T)` -> `T::MAX` / `T::MIN`. `high(arr)` -> `arr.len() - 1`.
- Literal suffixes: `0xFF'u8` -> `0xFFu8`. Keep hex literals in hex.
- `a and b`, `a or b`, `a xor b`, `not a` on integers -> `&`, `|`, `^`, `!`.
  On bools -> `&&`, `||`, `!=`, `!` (Nim's `and`/`or` on bools short-circuit).
- `min`/`max`/`abs`/`clamp` -> the method or `core::cmp` forms on the same type.
- Mixed-width arithmetic: Nim widens implicitly in a few places; cast the
  narrower operand to the wider type, never the other way.

## Control flow

- `if/elif/else`, `case`, `while`, `for i in a ..< b`, `for i in a .. b`,
  `for i in countdown(a, b)`, `block name: ... break name` map to `if`,
  `match`, `while`, `for i in a..b`, `a..=b`, `(b..=a).rev()`, labeled blocks.
- `result` -> a `let mut result` returned at the end, when the proc assigns
  it piecemeal; a plain expression otherwise.
- `when CONST:` on a knob -> ordinary `if CONST { }` (the constant folds).
  `when defined(test_harness)` -> `#[cfg(feature = "test_harness")]`.
  `when defined(emscripten)` -> `#[cfg(target_arch = "wasm32")]`.
  Other `when defined(x)` (debug probes, one-off tools) -> drop the code and
  leave `// PORT: dropped when defined(x)`.
- `template` -> `#[inline(always)] fn` when it is an expression of its
  arguments; `macro_rules!` when it captures locals or injects statements.
- `{.inline.}` -> `#[inline]`; `{.noinline.}` -> `#[inline(never)]`. Custom
  inline pragmas (`hot_bus_inline` and the like) -> `#[inline]`.
- `discard expr` -> `let _ = expr;`. `{.discardable.}` procs just return.
- `assert`/`doAssert` -> `debug_assert!`/`assert!`. `static: doAssert` ->
  `const _: () = assert!(...);`.
- `raise newException(...)`/`raise state_error(...)`: the proc returns
  `Result<T, E>` (`StateError` for state code) and callers use `?`.
  `try/except` -> `match` on the `Result`.
- A Defect (an index or range check) is a panic, and the release profiles
  abort on one where Nim's `except Exception` would catch it. The iOS
  library is the exception: built `panic = "unwind"`, its exports catch a
  panic and fault the core as Nim does (`crates/dingbat-ios/src/api.rs`,
  "PORT: faults"). So is the desktop app built with the `desktop` profile
  (`panic = "unwind"`): a panic in a core's work closes that game with a
  notice (`crates/dingbat-desktop/src/app_fault.rs`). The CLI still aborts;
  the web page handles a dead core itself.
- `echo`/`stderr.writeLine` diagnostics in the core -> `echo!` (nim.rs: stderr,
  never panics, as Nim's `echo` never raises); `eprintln!` in tools and tests.

## The machine object: the one structural change

Nim passes components as aliases of the machine: `proc f(cpu: GbCpu; gb: GB)`.
Rust cannot hold both. The rule, applied mechanically:

1. A proc that takes the machine (`gb: GB`, `gba: GBA`, ...) takes
   `gb: &mut Gb` as its FIRST parameter, and loses every component
   parameter that is reachable from it. Inside, the component's fields are
   reached through the machine: `cpu.pc` -> `gb.cpu.pc`,
   `mem.hram[i]` -> `gb.memory.hram[i]`, `ppu.ly` -> `gb.ppu.ly`.
   Remaining parameters keep their order.
   `proc read_byte(mem: GbMemory; gb: GB; idx: int): uint8` ->
   `pub fn read_byte(gb: &mut Gb, idx: isize) -> u8`.
2. A proc that takes only a component (no machine) takes it by reference as
   the first parameter: `&T` when it only reads, `&mut T` when it writes.
   `proc fz(cpu: GbCpu): bool` -> `pub fn fz(cpu: &GbCpu) -> bool`.
   Call as `fz(&gb.cpu)`.
3. A proc that reaches the machine through a back-reference field
   (`cart.gb_ref`) takes `gb: &mut Gb` first, as in rule 1. The back-reference
   field does not exist in Rust.
4. Use `&mut Gb` even when a proc only reads; callers cannot tell and the
   signatures must agree across files written by different people.
5. Default arguments do not exist: every call site passes every argument.
   Look up the default in the Nim definition.
6. When the borrow checker objects to `f(gb, gb.x.y)`, evaluate the argument
   into a `let` first, in the same order Nim evaluates (left to right).
   Never restructure beyond that.

Field paths on the machine are the Nim ones: `gb.cpu`, `gb.memory`,
`gb.ppu`, `gb.apu`, `gb.timer`, `gb.interrupts`, `gb.joypad`, `gb.serial`,
`gb.scheduler`, `gb.cartridge`, `gb.sgb` (an `Option<Box<SgbState>>`).

### Inheritance

- `B = ref object of A` where both have fields: `B` has a first field
  `base: A` and implements `Deref`/`DerefMut` to `A`, so `b.field_of_a`
  still reads the same and a `&mut B` passes where `&mut A` is wanted.
- `gb.fifo_ppu` and `gb.ppu` are one object in Nim. In Rust there is only
  `gb.ppu` (a `GbFifoPpu`, deref to `GbPpu`). Write `gb.ppu` for both.
- A closed family with `method` dispatch (the cartridge mappers, GBA
  storage, serial drivers) is a struct with the base fields plus a `kind`
  enum carrying the subtype's fields. `gb.cartridge.rom` reaches a base
  field; `gb.cartridge.mbc1().reg1` reaches a subtype field through an
  accessor that panics on the wrong kind (`mbc1()` takes `&mut self`;
  `mbc1_ref()` takes `&self`). The base `method` name is a free function
  that matches on `kind` and calls `<subtype>_<name>`.

### The scheduler

`Scheduler` holds no closures. The procs that dispatch events are free
functions generic over the machine (`SchedHost`):
`s.tick(n)` -> `sched_tick(gb, n)`; `call_current`, `fast_forward` ->
`sched_call_current(gb)`, `sched_fast_forward(gb)`.
Every other scheduler proc is a method: `gb.scheduler.schedule(c, kind)`.
`tick`'s `cycles` parameter is `isize` as in Nim.

### Serialization

`Writer`/`Reader` are in `crate::common::serialize`. Writers are infallible:
`w.write_u16(v)`. Every reader call returns `Result<_, StateError>`:
`r.read_u16()?`. `check_range(...)?`, `state_error(msg)` builds the error:
`return Err(state_error("..."))`. Procs that read state return
`Result<(), StateError>` (or `Result<T, StateError>`).

## Knobs

`const X* {.intdefine.} = 2` -> `knob!(X: isize = 2);`
`const X* {.booldefine.} = true` -> `knob!(X: bool = true);`
(macro in `crate::nim`; the value can be overridden per build through the
environment: `rust/tools/variant.sh [-f FEATURES] KNOB=V ... BIN` builds a
binary so, beside the others). Derived consts are
plain `pub const`. Knob consts are `isize` unless Nim gives a type suffix.
Because Nim's untyped int consts adapt to context, cast at the use site
when needed (`STAT_IRQ_LEAD as i32`).

## Globals

A module-level `var` becomes a field on the machine when it is per machine,
or a `thread_local!` with `Cell`/`RefCell` when it is truly process-wide
(test hooks, reused scratch tables). Never `static mut`.

## Files, time, randomness

Keep `std::fs` calls where the Nim core reads or writes files, behind the
same proc names. `std/times` clock reads go through `crate::common::host`.

## Checking your work

- `cargo check -p dingbat-core` from `rust/`. Other people are editing other
  files of the crate at the same time: fix every error reported in YOUR
  files; ignore errors in files you do not own (an unresolved name from a
  module not written yet is expected and is not yours to stub).
- Builds are serialized by cargo's lock. Do not start more than one cargo
  command at a time, and never pass `-j` above 4: the machine is small.
- Do not edit files you do not own. If the shared types are missing a field
  or helper you need, list it in your final report instead.
- Final report: the files written, Nim lines covered, every `// PORT:` note,
  and any proc you could not translate literally and why.

## Checking a core against Nim

Three checks, cheapest first. All compare the frame's pixels and the whole
save-state payload, so one flipped bit anywhere in the machine shows up.

- **Lockstep from traces.** `python3 tools/rsparity/lockstep.py
  --core=gb|gba|nds [--frames=N] [--press=<frame>:<btn>,...] rom...` runs
  `<core>trace_nim` (built from `tools/rsparity/<core>trace.nim`; the build
  line is in each file's header) and `dingbat-rs <core>trace`, and reports
  the first differing frame. `--dump=<frame>:<path>` on either tracer and
  `--load=` on the Rust one move a state across. `--insn=<frame>` (GB, GBA)
  prints one line per instruction for that frame. `TRACE_LAST=1` hashes only
  the last frame (speed runs).
- **Through the app's C API.** `ios/dual/check.sh a.gb b.gba c.nds` builds
  the library that holds both cores for macOS and runs each ROM on either,
  then crossed, each core continuing from the state the other wrote.
  `ios/dual/link_check.sh a.gba,b.gba c.gb` plays an online link session
  with each phone on a different core and compares each role's trace.
- **The wasm build.** `node rust/web/trace.mjs <rom> <frames>` prints the
  same hashes from `dingbat_web.wasm`.

Audio is compared from dumps (`DINGBAT_GBA_AUDIO_DUMP`, `TRACE_AUDIO` for the
DS). On arm64 the Nim build must pass `--passC:-ffp-contract=off` for a
byte-exact match: see "Floats" in PORT_NOTES.md.

Once a core has no Nim twin, the same tracers check Rust against Rust:

- **Reference traces.** `rust/tools/refs.py check` runs `dingbat-rs
  <core>trace --every=100` over the parity ROMs and compares the picture,
  audio and state chains with `tests/trace_refs.txt`, naming the first
  100-frame span and what moved per ROM. `refs.py update` rewrites the file
  (only from sources parity passed on, while Nim exists).
- **Two Rust builds in lockstep.** `rust/tools/lockstep.py --a=<rev>
  [--b=<rev or binary>] rom...` builds each revision once (cached under
  `rust/target/lockstep/`) and reports the first differing frame, then for
  GB/GBA the first differing instruction.

A wrong `else` is the one mistake that survived to a lockstep run: Nim's
indentation attached a branch to an inner `if`, the Rust braces to the outer
one. It only shows on the path that takes the branch, so check nesting
against the Nim's indent widths when translating a dense chain.

## The iOS app

The app links this port alone: `crates/dingbat-ios`, built by
`rust/tools/build-ios-core.sh` into `ios/lib-rust/`. TestFlight build 10
held both cores with Nim the default, build 11 both with Rust the default,
build 12 Rust only. `src/dingbat_ios.nim` stays the reference:
`tests/ios_api_test.nim` drives it, and `ios/dual` compares the two through
the C API (above). A release is profile-guided:

    rust/tools/ios-pgo.sh <out.profdata> <rom>...
    PGO=<out.profdata> rust/tools/build-ios-core.sh device

then the archive line in docs/dev/ios-app.md.

## CI

`.github/workflows/rust.yml`, on the same pushes as test.yml (main, PRs,
by hand). Every step is a subcommand of `rust/tools/ci.sh`; run them in this
order on a desk to do what CI does (`rust/tools/ci.sh` alone lists them):

    (cd rust && cargo fetch --locked)
    python3 rust/tools/ci_changes.py origin/main HEAD   # jobs + hints
    rust/tools/ci.sh generated  # tests job
    rust/tools/ci.sh build
    rust/tools/ci.sh core
    rust/tools/ci.sh ios
    rust/tools/ci.sh unit --extra   # DINGBAT_NDS_ROMS
    rust/tools/ci.sh link
    rust/tools/ci.sh suite      # DINGBAT_ROM_CACHE, DINGBAT_SINGLESTEP_CACHE
    rust/tools/ci.sh signaling  # signaling job
    rust/tools/ci.sh tracers    # parity job
    rust/tools/ci.sh parity     # DINGBAT_ROM_CACHE, DINGBAT_NDS_ROMS
    rust/tools/ci.sh refs check # the same
    rust/tools/fuzz.sh gbstate  # fuzz job: also gbastate, inflate, zip, gbrom, gbarom, gbsave, gbasave

- **changes** decides which of the jobs a push needs and warns for each
  Nim file changed without its Rust twin. A hint only: parity is the check.
- **tests**: one core build per feature set (main, `cpu_testbus`,
  `gb_dot_counter`, the unit-test build, the iOS API's test build, which
  unwinds, the wasm type-check), the iOS API's panic test, the Rust twins
  of test.yml's test steps, the Rust-only tests, the twins of the Nim tests
  test.yml does not run (with test.yml's DS ROMs), and the ROM suites on
  the Rust runner and harness. `generated` first: the HLE BIOS images and
  the GBA dispatch tables must be what their generators write. Every
  `tests/results*.md` must come out as committed (bar the
  `*Generated:` line). A test step added to test.yml needs its twin in
  ci.sh's `UNIT_TESTS`; `unit` warns when one is missing.
- **signaling** (with tests): the signaling server as deployed, static for
  x86_64 Linux (musl, profile `signaling`): its unit tests, `server.test.mjs`
  against that binary, and the binary with its sha256 as an artifact
  (docs/dev/signaling-deploy.md). A desk off Linux builds it for itself.
- **fuzz** (with tests): `rust/tools/fuzz.sh`, a minute of libFuzzer on each
  of `fuzz.rs`'s targets after replaying `tests/fuzz/regress`, which the Nim
  fuzzer shares. A panic is the finding. It needs a clang that ships
  libFuzzer (Homebrew's llvm on a Mac) and no crate: the coverage pass is
  asked for by flag, on the stable compiler. `ndsstate` runs on a desk only.
  `gbrom`/`gbarom` take the input as a ROM, `gbsave`/`gbasave` as a battery
  file beside a cartridge built from `tests/roms`; each boots and runs a few frames.
- **parity**: `rust/tools/parity.py` runs lockstep.py over `tests/roms`,
  test.yml's ROM cache (less its four biggest suites) and the nine DS ROMs
  test.yml builds, 300 frames each; then `refs check` on the same ROMs
  (its file is uploaded: a DS ROM CI built with other bytes, or a ROM the
  committed file lacks, is listed and not compared).

Builds run one after another on a desk; `DINGBAT_RUST_BUILDS=N` runs N at
once (CI: the core count). `build` needs the `wasm32-unknown-emscripten`
target; with
`deps/webrtc` (`nimble webrtc`) it also builds and runs the online link
test. CI pins the toolchain with `RUSTUP_TOOLCHAIN` (rust.yml's env); bump
it there.
