# Port notes: what is already decided in the GB core

Read after PORTING.md. These are facts about code that already exists, so
that files written by different people agree. Add nothing here yourself; put
new facts in your final report.

## Where things are

- `gb/knobs.rs`: every const from the head of gb.nim. Typed `isize` unless
  Nim gave a suffix (then `i32`, `u8`...). Cast at the use site.
- `gb/types.rs`: every type from gb.nim, and `Gb`. Read it before writing.
- `gb/gb.rs`: gb.nim's helper procs before the includes (tables, pixel FIFO
  helpers, CPU register accessors, mbc offset helpers, RTC procs, `mbc_save`,
  `mbc_load`, mixer latency).
- `common/`: `scheduler`, `serialize`, `util` (`bit`, `bits`, `bits_range`,
  `count_set_bits`, ...), `audio_out`, `test_output`, `host`, `atomicfile`;
  `psg`, `psg_channels`, `cheats`, `resampler`, `timestretch` are arriving.
  All of these are glob-imported into the `gb` namespace by `gb/mod.rs`.

## Decisions

- CPU registers: getters are free fns `a(&gb.cpu)`, `f`, `b`, `c`, `d`, `e`,
  `h`, `l`; setters `set_a(&mut gb.cpu, v)` etc. Flags: getters `fz`, `fn_`
  (keyword), `fh`, `fc`; setters `set_fz`, `set_fn`, `set_fh`, `set_fc`.
  16-bit registers are plain fields (`gb.cpu.bc`).
- Nim property setters in general (`proc `x=`(o; v)`) are `set_x(o, v)`.
- Enum members are glob re-exported: write `etIME`, `fsSleep`, `grCgbAB`
  bare. Exceptions: `MbcKind::...` and `GbSerialDriverKind::...`.
- `FETCHER_ORDER` (Nim `array[-5 .. 23]`) is `[FetchStage; 29]`: index with
  `(step + 5) as usize`.
- `GbPixel`, `GbMixHold`, `GbPixelFifo`, `GbSprite`, `GbQuirks` are `Copy`.
- `gb.ppu.sgb_pal` / `sgb_attr` were raw pointers into `gb.sgb`; they are
  now `bool` (true = was non-nil). Read the tables through
  `gb.sgb.as_ref().unwrap().pal` / `.attr`.
- `gb.sgb` is `Option<Box<SgbState>>`; Nim's `gb.sgb != nil` is
  `gb.sgb.is_some()`.
- `gb.test_output` is `Option<Box<TestOutput>>` and exists only under
  `#[cfg(feature = "test_harness")]`.
- A proc whose Nim parameter is a cartridge subtype (`cart: Mbc3`) takes the
  whole `cart: &Mbc` / `&mut Mbc` and reaches subtype fields through
  `cart.mbc3()` / `cart.mbc3_ref()`; it takes `gb: &mut Gb` instead if it
  used `cart.gb_ref`.
- Module-level `var`s keep their Nim spelling as `thread_local!` cells.
- An uncaught standard-library raise (`readFile`) becomes a `Result`.
- `when defined(x)` debug/trace branches other than `test_harness` and
  `emscripten` are dropped with a `// PORT:` note.

## Signatures other files rely on

Cartridge (gb/mbc/mbc.rs):
- `mbc_read(cart: &mut Mbc, idx: isize) -> u8` — call `mbc_read(&mut gb.cartridge, idx)`
- `mbc_write(gb: &mut Gb, idx: isize, val: u8)`
- `mbc_rom_map(cart: &Mbc) -> (isize, isize)`, `mbc_rumble(cart: &Mbc) -> bool`
- `mbc_sync_rom_map(cart: &mut Mbc)`, `mbc_read_rom_lo(cart: &mut Mbc, idx: isize) -> u8`, `mbc_read_rom_hi(...)`
- `load_cartridge(rom_path: &str) -> std::io::Result<Mbc>`
- `set_accelerometer(cart: &mut Mbc, x: f64, y: f64)`, `camera_done(cart: &mut Mbc)`
- A rumble cart is `MbcKind::Mbc5Rumble`; where Nim says `cart of Mbc5`,
  use `mbc5_of(cart)` / `mbc5_of_ref(cart)` (accept both kinds).
- RTC procs that used `gb_ref` take `gb`: `rtc_schedule_full(gb)`,
  `rtc_remaining(gb)`, `rtc_tick(gb)`, `huc3_rtc_schedule(gb)`,
  `huc3_rtc_tick(gb)`, `tama5_rtc_schedule(gb)`, `tama5_rtc_tick(gb)`.
- `mbc_load(cart) -> std::io::Result<()>`; clock reads go through
  `gb_rtc_now()`.

Interrupts (gb/interrupts.rs): readers (`highest_priority`, `irq_read`,
`irq_packed`, `interrupt_ready`, ...) take `&GbInterrupts`; `clear_interrupt`,
`irq_write`, `irq_latch_mcycle` take `&mut GbInterrupts`.

Joypad (gb/joypad.rs): `joypad_lines(&GbJoypad)`, `joypad_sync(&mut GbJoypad)`,
`joypad_update(gb)`, `joypad_read(gb) -> u8`, `joypad_write(gb, val)`,
`handle_input_joypad(gb, inp, pressed)` (Nim's joypad `handle_input`),
`new_gb_joypad()`, `new_gb_interrupts()`. joypad.rs calls
`sgb_p1_write(gb: &mut Gb, val: u8)` from sgb.rs.

Scheduler: `sched_tick(gb, n)`, `sched_call_current(gb)`,
`sched_fast_forward(gb)`, `sched_fast_forward_bounded(gb, bound)`;
`Gb` implements `SchedHost` and calls `gb_dispatch(gb: &mut Gb, kind: EventType)`.

Test-harness hooks (thread_local, `#[cfg(feature = "test_harness")]`, in
joypad.rs): `gb_harness_input`, `gb_harness_ops`, `gb_harness_op`.

## Constructors

`new_<component>` procs return the component by value
(`new_gb_memory(gb: &mut Gb) -> GbMemory` if the Nim takes the machine).
