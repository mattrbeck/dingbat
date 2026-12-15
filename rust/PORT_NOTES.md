# Port notes: what is already decided in the GB core

> A record of the port from Nim, kept because code comments cite its rules
> and sections. The Nim source it maps from is in git at c9e2911a. The
> conventions as they stand are in [docs/dev/rust.md](../docs/dev/rust.md).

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
`sched_fast_forward(gb)`;
`Gb` implements `SchedHost` and calls `gb_dispatch(gb: &mut Gb, kind: EventType)`.

Test-harness hooks (thread_local, `#[cfg(feature = "test_harness")]`, in
joypad.rs): `gb_harness_input`, `gb_harness_ops`, `gb_harness_op`.

## Constructors

`new_<component>` procs return the component by value
(`new_gb_memory(gb: &mut Gb) -> GbMemory` if the Nim takes the machine).

## common/ APIs now finished (read the files for full signatures)

- `serialize.rs`: `make_state_bytes(core, rom_checksum, rom_size, payload: &[u8], thumbnail: &[u8], thumb_w: u16, thumb_h: u16, whole_rom) -> Vec<u8>`, `make_state_bytes_plain(core, rom_checksum, rom_size, payload, whole_rom)`, `make_state_image(..., hashed)` (an unhashed image for `seal_state`), `write_state_file(...)`/`write_state_file_plain(...) -> io::Result<()>`, `pack_state(&[u8]) -> Vec<u8>`, `unpack_state(&[u8]) -> Result<Vec<u8>, StateError>`, `parse_state_payload(raw, core, rom_checksum, rom_size, origin: &str, legacy_checksums: &[u32], whole_rom) -> Result<StatePayload { payload, rev }, StateError>`, `state_names_rom(...) -> Result<bool, StateError>`, `read_state_payload(path, ...) -> Result<StatePayload, StateError>`, `parse_state_thumbnail(&[u8]) -> StateThumbnail { w, h, pixels }`, `downscale_bgr555`, `bgr555_bytes`, `last_state_error()`, `set_last_state_error(&str)`, `last_state_reject_kind()`, `set_last_state_reject_kind(k)` (the front ends' record; each machine's `state_refusal: StateRefusal` writes it).
- `cheats.rs`: `trait MemHooks` (six `&mut self` methods), `CheatEngine { platform, cheats, rom_backup }`, `new_cheat_engine(platform)`, `apply_ram<H: MemHooks>(&CheatEngine, &mut H)`, `apply_rom(&mut CheatEngine, &mut [u8])`, `revert_rom(&mut CheatEngine, &mut [u8])`, `parse_cheat`, `serialize`, `deserialize`. Not glob-imported into `gb` (its `serialize`/`deserialize`/`apply` names are too general): use `crate::common::cheats::...`.
- `lcd_response.rs`, `inflate_bound.rs`: front-end side; not needed inside the core.

## Sound (gb/apu.rs, gb/apu/psg_host.rs, common/psg_channels.rs) — finished

- `apu_read(gb, idx) -> u8`, `apu_write(gb, idx, val)`, `get_sample(gb)`, `tick_frame_sequencer(gb)`, `gb_rebase(gb) -> CycleCount`, `new_gb_apu(gb, headless) -> GbApu`, `apu_env_late_run(&mut gb.apu)`, `ch4_resync_divisor(&mut gb.apu.channel4)`.
- Channel procs take the host first and a selector instead of the channel: `PsgChSel { Ch1, Ch2, Ch3, Ch4 }` (glob-exported). `sq_pcm_edge_zero(gb, Ch1)` / `(gb, Ch2)` — NOT `(ch, gb)`. Square procs (`sq_*`, `psg_nrx4_length`, ...) take `which: PsgChSel`; one-channel procs (`ch1_*`, `ch3_*`, `ch4_*`) drop the channel parameter: `ch1_write(gb, nr, val)`. Grep `common/psg_channels.rs` for the exact form before calling.
- timer.rs must provide `apu_div_phase(gb: &mut Gb) -> isize` and `apu_div_period(gb: &mut Gb) -> isize`.
- Resampler / time-stretch procs are methods: `r.write(x)`, `ts.push(..)`, `ts.pull()`, `ts.reset()`.

## Name collisions settled (several Nim procs share a name across components)

- `skip_boot(component, gb)` exists four times in Nim. Rust names: `skip_boot_cpu(gb)` (cpu.rs), `skip_boot_memory(gb)` (memory.rs), `skip_boot_ppu(gb)` (ppu.rs, done), `skip_boot_timer(gb)` (timer.rs). `gb_skip_boot` in gb.rs calls those.
- In general: when dropping the component parameter makes two procs collide, each gets `_<component>` appended (`handle_input_joypad`).
- `M2_144_EARLY_DOT` (a parameterless Nim template reading the caller's `gb`) is `M2_144_EARLY_DOT(gb) -> i32`.
- `fifo_sync` (the template in gb.nim between the includes, ~line 3400) is defined in gb.rs by the glue owner as `#[inline(always)] pub fn fifo_sync(gb: &mut Gb)`.
- ppu.rs (lines 1..1520 of ppu.nim) is finished: grep it for signatures. Component-only readers take `&GbPpu` (`lcd_enabled(&gb.ppu)`, `mode_flag(&gb.ppu)`, `sprite_height(&gb.ppu) -> isize`, ...); `cpu_vram_open(&gb.ppu, is_write, cgb, ds)`, `cpu_oam_open(&gb.ppu, is_write, mcycle_dots: i32, open_late, ds, cgb)`; `set_coincidence_flag(&mut gb.ppu, on)`; `oam_bug_access(gb, kind, address, val)`; `mixer_write_repaint(gb, back, latency, skip)`; `new_ppu_base(cgb) -> GbPpu`. `DOTS_PER_FRAME` is `isize`.

## Floats

- Measured 2026-12-09: the GB audio output of the two cores differs by one
  16-bit step on about 1 sample in 60,000 on arm64, and is byte-identical when
  the Nim build passes `--passC:-ffp-contract=off`. clang fuses `a*b+c` into
  one FMA on arm64 by default; Rust never does. Nothing in the save state is
  affected (state hashes match either way). Compare audio against a Nim build
  with contraction off.

## Deflate

- `common/zippy/` is zippy 0.10.20's encoder (the version CI pins for the
  Nim builds), so packed states, rewind and clip snapshots are the Nim
  core's bytes; bump both together. Its test holds it to hashes taken from
  the Nim library (`DINGBAT_ZIPPY_DUMP=<dir>` writes the inputs to hash
  again). Inflate is miniz_oxide.
- One departure: zippy counts the codes of each length in a u8, so 256 or
  more literal/length codes of one length, with longer codes present, give
  a stream nothing inflates (the longer codes overlap the 256). The port
  counts in a u16. Its bytes differ from zippy's only where zippy's do not
  inflate, and there they are zippy's with that one change (deflate.nim
  line 136, `uint8` to `uint16`): `one_length_256_codes_inflate` pins them,
  on a built input that reaches it at every LZ77 level, BEST_SPEED (packed
  states) included. The Nim builds still run zippy as released; 0.10.19
  has the same line. No real state has been seen to reach it.

## GBA

The GBA core (`src/dingbat/gba/`) goes to `crates/dingbat-core/src/gba/`,
one Rust file per Nim file, in gba.nim's include order (see `gba/mod.rs`).
Work split: `rust/GBA_SPLIT.md`. Everything above about the GB core holds
here unless this section says otherwise.

### Where things are

- `gba/types.rs`: every type of the core (gba.nim's type section, reg.nim's
  registers, and types other files declare but several use: SioMode,
  SioDriver, ArmAluOp, MulFlavor, StorageType, FlashStateFlag,
  CalendarTime, TrailerClock). Also, already ported: the CPU accessors
  (gba.nim 1306-1332), `note_waits` (gba.nim 1716), the Sprite accessors
  (gba.nim 1814-1826), `sprite_at`, `ew_buf`/`ew_buf_mut`, `fetch_buf`.
- `gba/knobs.rs`: gba.nim's constants, plus SKIP_BIOS_PRESCALER_PHASE and
  FRAME_STEP_LIMIT from its glue. A knob defined inside another file stays
  in that file.
- `gba/reg.rs`: reg.nim's procs, done.
- `gba/bus.rs`: bus.nim 548-567 (`read_u16_ptr`, `read_u32_ptr`, the `_raw`
  forms, `write_u16_ptr`, `write_u32_ptr`) are done; they take `&[u8]` /
  `&mut [u8]`. Use them for EVERY `cast[ptr uint16/uint32](addr buf[i])[]`
  in the core, in any file.
- `gba/arm/lut.rs`, `gba/thumb/thumb_lut.rs`: the dispatch tables, written
  out by `rust/tools/gen_gba_luts.py`. Both are `#[cfg(any())]` in mod.rs
  until the handlers exist; the CPU translator deletes those two cfgs.
  `arm_execute` is in arm/lut.rs (done); `thumb_execute` and the rest of
  thumb.nim go to thumb/thumb.rs, which skips thumb.nim 377-407.
- `gba/hle_bios_image.rs`: generated data, done (`HLE_BIOS_SEGMENTS:
  &[(isize, &[u8])]`).
- `gba/gba.rs`: holds TEMPORARY `gba_dispatch(gba, kind)` / `gba_pump(gba)`
  stubs (`todo!()`) that `impl SchedHost for Gba` calls. The glue
  translator replaces them.
- Split files: bus.nim is bus.rs (lines 1-1031) + bus_b.rs (1032-1994, from
  "Instruction-fetch fast path"); mp2k.nim is mp2k.rs (1-1178) + mp2k_b.rs
  (1179-2181, from `on_frame`).

### The machine and its parameters

- Nim `GBA` is `Gba`. Component types keep their Nim names: `CPU`, `PPU`,
  `APU`, `DMA`, `Bus`, `MMIO`, `Timer`, `Keypad`, `Serial`, `Interrupts`,
  `GPIO`, `RTC`, `Cartridge`, `Storage`, `EEPROM`, `Flash`, `DMAChannels`,
  `Mp2kHle`, `GsBonHle`, `Pipeline`, `WLTables`.
- Every component that had a `gba` back-reference (Interrupts, Keypad, MMIO,
  Timer, Serial, DMA, RTC, GPIO, Bus, CPU, PPU, DMAChannels, APU, Mp2kHle,
  GsBonHle, PendingStorage, EEPROM) and every Storage method: the proc takes
  `gba: &mut Gba` FIRST and drops the component parameter, whether or not
  its body uses `.gba`. `intr.gba.cpu` -> `gba.cpu`; `bus.sched` /
  `cpu.gba.scheduler` -> `gba.scheduler`.
- Types with no back-reference take the component itself: `&Pipeline` /
  `&mut Pipeline`, `&Cartridge`, `&WLTables`, `&mut EepromBuffer`,
  `&mut RtcBuffer`, samplers, PSG channels. Copy values (registers, Sprite,
  SpritePixel, WLParsed, CpuMode) go by value.
- Exception: the CPU field accessors take the CPU: `halted(&gba.cpu)`,
  `set_halted(&mut gba.cpu, v)`, and `irq_line`, `halt_wake`,
  `intr_wait_active`, `halt_resume_charge` (i32) likewise; `set_cpu_slow`.
  Never write the `*_v` fields directly (cpu_slow would go stale), except
  where the Nim does.
- Never nil: every component is owned by value (`gba.bus`, `gba.ppu`,
  `gba.storage`, `gba.cartridge`, `gba.bus.gpio`, `gba.bus.gpio.rtc`,
  `gba.apu.dma_channels`, `gba.cpu.wlt: Box<WLTables>`). A Nim
  `x != nil` test on one of these is `true` (gba.nim:1844, bus.nim:502,
  gpio.nim:15/17/23, ppu.nim:104, rtc.nim:81/91, pending.nim:54/75):
  keep the branch, mark it `// PORT: always non-nil`.
- Nilable, as in Nim: `gba.mp2k: Option<Box<Mp2kHle>>` (accessors
  `gba.mp2k()` / `gba.mp2k_ref()` panic on None), `gba.gs_bon:
  Option<Box<GsBonHle>>` (`gs_bon()` / `gs_bon_ref()`; always None, since
  it is only built under -d:gsbon), `gba.cheats:
  Option<Box<CheatEngine>>`, `gba.apu.stretch: Option<Box<TimeStretch>>`,
  `gba.serial.driver: Option<Box<SioDriver>>`, `gba.test_output`
  (test_harness only).
- Component constructors that call procs on their half-built result
  (`new_bus` calls update_waitcnt and new_gpio, etc.): take `gba`, build the
  value, install it (`gba.bus = b;`), make the calls on `gba`, then return
  `core::mem::take(&mut gba.bus)`. The caller assigns it straight back.

### Families (Nim methods) and data-model deviations

- `Storage` is one struct: the base fields plus `kind: StorageKind { Base,
  Sram, NoBackup, Pending(PendingStorage), Flash(Flash), Eeprom(EEPROM) }`.
  Accessors `gba.storage.eeprom()` / `eeprom_ref()`, `flash()`,
  `pending()`; tests `is_eeprom()`, `is_flash()`, `is_pending()`,
  `is_sram()`, `is_no_backup()` (Nim `of`). Replacing the chip (pending
  resolution) assigns `gba.storage.kind` and keeps the base fields, or
  builds a new Storage exactly as the Nim does.
- `Storage.rtc` (a cursor to `gba.bus.gpio.rtc`) is a `bool`: true where
  the Nim ref was set. Reach the clock as `gba.bus.gpio.rtc`.
- `SioDriver { kind: SioDriverKind { Base, Null, Loopback } }`. Each method
  is a dispatcher `sio_<name>(gba, ...)` that matches on the kind of
  `gba.serial.driver`; base bodies are `sio_driver_<name>(gba, ...)`, the
  loopback overrides `loopback_sio_driver_<name>(gba, ...)`; `procCall` to
  the base calls `sio_driver_<name>`. The `serial` parameter is dropped.
  (Lockstep / Remote arrive with link play.)
- Sets are bit masks, bit = ordinal: `Storage.candidates: u32`,
  `Flash.state: u32`, `EEPROM.state: u32`. `x in s` -> `s & (1 << x.ord()) != 0`.
- `CpuMode` is a newtype `CpuMode(pub u8)` with consts `modeUSR`..`modeSYS`,
  because the core casts arbitrary 5-bit patterns into it (cpu.nim:3
  mode_bank, arm.nim:46, thumb.nim:254, hle_sound.nim:302). `cast[CpuMode](x)`
  -> `CpuMode(x as u8)`; `case m of modeUSR` -> `match m { modeUSR => ..}`
  works (consts are patterns), add `_ =>` for the Nim `else`.
- Registers (reg.nim's `{.packed.}` objects): newtypes over the raw value,
  `PSR(pub u32)`, `DISPCNT(pub u16)`, ... `r.f` -> `r.f()`, `r.f = v` ->
  `r.set_f(v)` (masks to the width); field types as in Nim (`u16`/`u32`/
  `bool`). `cast[T](v)` and the `toPSR` converter -> `T(v)`; `uint16(r)`,
  `toU16`, `toU32` -> `r.0`. `read(reg, n) -> u8` / `write(&mut reg, v, n)`
  are generic over `RegBytes` (all 16-bit regs, BGREF, u16, u32).
  `aff.num() -> i16`, `bgref.num() -> i32`, `bldcnt.layer_target(layer,
  target) -> bool`. `GbaReg16` gives `to_u16()` / `from_u16()`.
- Bus pointers: `bus.sched` -> `gba.scheduler`; `bus.ew_ptr[i]` ->
  `ew_buf(&gba.bus)[i]` / `ew_buf_mut(&mut gba.bus)[i]` (chip WRAM when
  `ewram_off`, else board WRAM; update_waitcnt's assignment of ew_ptr
  becomes nothing, `// PORT:`); `bus.rom_ptr[i]` -> `gba.cartridge.rom[i]`;
  `bus.fetch_ptr` -> `bus.fetch_buf: FetchBuf { None, WramBoard, WramChip,
  Rom }`, set where Nim set the pointer, read with `fetch_buf(gba)`.
- `ptr UncheckedArray[Sprite]` over OAM -> `sprite_at(&oam, i)`;
  `cont_obj_on_line(sp: ptr UncheckedArray[Sprite]; e, target)` ->
  `cont_obj_on_line_oam(oam: &[u8], e: isize, target: isize)`.
- Large arrays: `WLTables.verdict_body: Vec<[u8; 32]>` and
  `Mp2kHle.samplers: Vec<Mp2kSampler>` (fixed length, from Default).
  `HashSet<u32>` / `HashMap<u32, u32>` for the Nim sets/tables in CPU (only
  membership and lookup; never iterated).
- Debug-only globals and `when defined(x)` blocks for x in: trace defines,
  biosdrvtrace, cpu_testbus, gsbon, mp2kwav, mp2kwcensus, obuslatch(dbg),
  pcprofile, fetchprof, linkTrace, yoshi_eeprom_pin, clang, ... are dropped
  with `// PORT: dropped when defined(x)`. Globals that survive become
  `thread_local!` keeping the Nim name: `sd_swi_t0` / `sd_owed`
  (hle_sound.nim:74/77, written by hle_bios.nim:288/295), `mp2kSincProto` /
  `mp2kSincPhase` / `mp2kSincReady` (mp2k.nim:240-242), `gba_audio_dump_*`
  (apu.nim:27-33, not wasm) and `audio_dump_*` (apu.nim:139-140),
  `keyinput_reads` / `keyinput_last_read` (keypad.nim:59-60, test_harness).

### Bus entry points (exact Rust signatures)

```rust
pub fn read_byte(gba: &mut Gba, address: u32) -> u8;          // bus[address]
pub fn read_half(gba: &mut Gba, address: u32) -> u16;
pub fn read_word(gba: &mut Gba, address: u32) -> u32;
pub fn write_byte(gba: &mut Gba, address: u32, value: u8);    // bus[address] = u8
pub fn write_half(gba: &mut Gba, address: u32, value: u16);
pub fn write_word(gba: &mut Gba, address: u32, value: u32);
pub fn write_byte_u32(gba: &mut Gba, address: u32, value: u32); // bus[address] = u32 (writes a WORD)
pub fn read_byte_internal(gba: &mut Gba, address: u32) -> u8; // and _half (u16), _word (u32)
pub fn write_byte_internal(gba: &mut Gba, address: u32, value: u8); // and _half, _word
pub fn fetch_half(gba: &mut Gba, address: u32) -> u16;
pub fn fetch_word(gba: &mut Gba, address: u32) -> u32;
pub fn read_half_rotate(gba: &mut Gba, address: u32) -> u32;
pub fn read_half_signed(gba: &mut Gba, address: u32) -> u32;
pub fn read_word_rotate(gba: &mut Gba, address: u32) -> u32;
pub fn read_open_bus_word(gba: &mut Gba, address: u32) -> u32;
pub fn read_open_bus_value(gba: &mut Gba, address: u32) -> u8;
pub fn add_cycles(gba: &mut Gba, n: isize);
pub fn idle_window(gba: &mut Gba, n: isize);
pub fn update_waitcnt(gba: &mut Gba, w: WAITCNT);
pub fn write_waitcnt(gba: &mut Gba, w: WAITCNT);
pub fn new_bus(gba: &mut Gba, bios_path: &str) -> Bus;
```

`bus[a] = v` picks its overload by the type of `v`: check it at each call
site (hle_sound.nim:1286 is the one to look at twice).

Component register files (`[]` / `[]=` on a component, all
`(gba, io_addr: u32) -> u8` and `(gba, io_addr: u32, value: u8)`):
`apu_read`/`apu_write`, `dma_read`/`dma_write`,
`interrupts_read`/`interrupts_write`, `gpio_read`/`gpio_write`,
`keypad_read`/`keypad_write`, `mmio_read`/`mmio_write`,
`ppu_read`/`ppu_write`, `timer_read`/`timer_write`,
`serial_read`/`serial_write`.

### Name collisions settled

- Storage `[]` / `[]=` (methods): `storage_read(gba, address: u32) -> u8` /
  `storage_write(gba, address: u32, value: u8)` dispatch on the kind; the
  bodies are `sram_storage_read/_write`, `no_backup_storage_read/_write`,
  `flash_storage_read/_write`, `eeprom_storage_read/_write`,
  `pending_storage_read/_write`, and the base `base_storage_read/_write`
  (Nim quits: `panic!`). storage.nim's `read_half` / `read_word` ->
  `read_half_storage(gba, a)` / `read_word_storage(gba, a)`.
- `timer_overflow(apu, timer)` -> `timer_overflow_apu(gba, timer: isize) ->
  bool`; `timer_overflow(dc, timer)` -> `timer_overflow_dma_channels(gba,
  timer: isize) -> bool`.
- `push` / `shift` / `clear`: Pipeline keeps them (`push(&mut
  gba.cpu.pipeline, instr)`, `shift(..) -> u32`, `clear(..)`); EepromBuffer:
  `push_eeprom_buffer`, `shift_eeprom_buffer`, `clear_eeprom_buffer`;
  RtcBuffer: `clear_rtc_buffer`.
- keypad's `handle_input` -> `handle_input_keypad(gba, input, pressed)`;
  gba.nim's keeps `handle_input(gba, input, pressed)`.
- apu's `toggle_sync` -> `toggle_sync_apu(gba)`; the GBA method is
  `toggle_sync(gba)`; `run_until_frame(gba)` calls `step_frame(gba)`.
- `apply_state_payload(gba, payload)` and the 3-argument overload
  `apply_state_payload_rev(gba, payload, rev)`, both `-> Result<(),
  StateError>` as in the GB core.
- Forward declarations (gba.nim 1335-1706 and in-file ones) are not ported.

### Compile-time machinery

- `lut_macros` / `checkBits` / `armLutBuilder` / `thumbLutBuilder`: no Rust
  counterpart; the tables are written out (`gen_gba_luts.py`, re-run if
  a pattern in arm/lut.nim or thumb.nim changes). `armLut: [ArmHandler;
  4096]`, `thumbLut: [ThumbHandler; 1024]`, `type ArmHandler = fn(&mut
  Gba, u32)`.
- `static` generic parameters are const generics, in the Nim order and with
  the Nim names: `pub fn arm_multiply<const accumulate: bool, const
  set_cond: bool>(gba: &mut Gba, instr: u32)`. `static bool` -> `const x:
  bool`, `static uint32` -> `const x: u32`, `static ArmAluOp` -> `const
  opcode: u8` (compare with `AND.ord() as u8` etc. or match on the
  ordinal). The table's arguments must keep these exact types:
  arm_halfword_data_transfer's `sh` and every Thumb `op`/`cond`/`hs`/... are
  `u32`.
- Other static generics: waitloop's `judge_loop[arm]`, `analyze_loop(...;
  arm: static bool)`, `wl_key` / `loop_worth(...; arm: static bool)`,
  bus.nim:354 `rom_fetch_cycles(...; is32: static bool)`, ppu's
  `render_reg_bg_impl(...; swar: static bool)`, dma.nim:539 `template
  transfers(stamp: static bool)`: const generic parameters. Templates with
  `static int` / `static bool` parameters inside a proc (ppu's
  opaque_loop/shade_loop/blend_loop) may be `macro_rules!` or const-generic
  `#[inline(always)]` fns, translator's choice.
- Knobs are compile-time consts (`knob!`, env `DINGBAT_X` at build time):
  `when X:` -> `if X {` (PORTING.md).

## DS

The DS core (`src/dingbat/nds/`) goes to `crates/dingbat-core/src/nds/`.
Work split: `rust/NDS_SPLIT.md`. Everything above about the GB core holds
here unless this section says otherwise.

### Shape

- One Rust module per Nim module, files in the Nim layout (`arm/cpu.rs`,
  `io/wifi.rs`, `gpu3d/render.rs`, ...), declared FLAT in `nds/mod.rs` with
  `#[path]`: the module names are the Nim file names (`cpu`, `cp15`,
  `vram`, `irq`, `timers`, `ipc`, `input`, `mic`, `divsqrt`, `dma`,
  `cartcrypt`, `backup`, `cart`, `spi`, `spu`, `rtc`, `slot2`, `wifi`,
  `engine2d`, `gpu`, `geometry`, `render`, `gpuexport`, `gpu3d`, `sched`,
  `timing`, `hle_bios`, `hle_bios_image`, `nds`, `bus9`, `bus7`, `boot`,
  `savestate`, `cheats`, `rewinding`, `air`). Why modules and not one
  namespace: ten Nim modules each export `read_reg`/`write_reg`, three
  `on_event`, three `render_line`, `step`, `advance`, `fill`, `clear`, ...;
  modules keep every one of them unsuffixed.
- Every file starts `use crate::nds::*;` (types, size consts, knobs, the
  prelude: common::{host, serialize, util}, nim, HashMap, VecDeque, Rc,
  RefCell, gba's StorageType/FlashStateFlag) and calls other modules
  qualified, as Nim names its imports: `irq::raise_irq(&mut n.irq9,
  irqVBlank)`, `vram::read16(&n.gpu.vram, vrABg, off)`.
- nds.nim `include`s bus9, bus7 and boot: those four files are one Nim
  namespace, so each glob-imports the other three (placeholders have the
  line) and every fn in them is `pub`.
- `nds/types.rs`: every struct and enum of the core with all fields in Nim
  order, plus the consts array sizes need (VRAM_TOTAL..TOUCH_ALL,
  MMEM_FIFO_WORDS, FIFO_WORDS, WIFI_REGS, W/H/NPIX, DTLB_SIZE, DT_*,
  DTLB_LOG). Modules do not redefine those. `nds_struct!` gives each struct
  `Default` (Nim's zero, `Input.penirq_enabled = true`) and `FIELDS` /
  `FIELD_TYPES` (names in order) for savestate.rs.
- `nds/knobs.rs`: TEXGEN_NORMAL_SHIFT, TEXGEN_VERTEX_SHIFT,
  RENDER_POLY_CYCLES, RENDER_DOTS_PER_CYCLE. quirky.nim is not ported.
- `io/rtc.rs`, `io/slot2.rs`, `savestate.rs` use the GBA port's
  `crate::gba::rtc_calendar` / `crate::gba::storage_chip` (Nim
  `../../gba/...`); they need those files finished.
- Forward declarations (vram rebuild_fast, backup chip_transfer, wifi
  start_tx, gpu3d render_frame, savestate io, bus9 gx_service) are not ported.
- Visibility: everything `pub` (Nim private procs too: harmless, and
  savestate.rs reads private fields as Nim does with `privateAccess`).

### The machine, the bus and the CPU

- Nim `NDS` is `Nds`; `new_nds(rom, bios9, bios7, firmware, force_hle,
  boot) -> Box<Nds>`, `load_nds(rom_path, bios_dir, boot) -> Box<Nds>`.
  Every component is a field by value (`n.gpu`, `n.gpu3d`, `n.irq9`, ...);
  `n.gpu.vram`, `n.spi.mic`, `n.cart.backup`, `n.gpu.engine_a/b`,
  `n.gpu3d.geo/ren` as in Nim. `size_of::<Nds>()` is 58 KB.
- `ArmCpu` is not generic and has no `bus` field. The bus types `Arm9Bus`,
  `Arm7Bus`, `Dma9Bus` are unit structs (Nim's `nds` cursor is gone).
- `trait ArmBus` (types.rs) holds every arm/cpu.nim mixin as an associated
  fn taking the machine, plus `const ARMV5`, `cpu(n) -> &mut ArmCpu`,
  `arm_table()`, `thumb_table()`. bus9.rs / bus7.rs write the mixins inside
  `impl ArmBus for Arm9Bus { ... }` / `for Arm7Bus`. Exact signatures:
  `read8/read16/read32(n: &mut Nds, a: u32) -> u32`,
  `write8(n, a, v: u8)`, `write16(n, a, v: u16)`, `write32(n, a, v: u32)`,
  `fetch32/fetch16(n, a) -> u32`, `idle_epoch/ev_epoch(n) -> u64`,
  `dev_read(n) -> bool`, `clear_dev(n)`, `idle_sig(n) -> IdleSig`,
  `irq_line/irq_wake(n) -> bool`, `data_overlap(n)`, `access_cycles(n) ->
  i64`, `cp15_read(n, op1, cn, cm, op2: u32) -> u32`, `cp15_write(n, op1,
  cn, cm, op2, v: u32)`, `data_cached(n, a) -> bool`, `swi_hook(n, comment:
  u32) -> bool`, `slice_cut(n) -> i64`.
- `trait DmaBus` (types.rs): `dma(n) -> &mut Dma`, `irq(n) -> &mut IrqCtl`
  (Nim's `d.irq`), `read16/read32(n, a) -> u32`, `write16(n, a, v: u16)`,
  `write32(n, a, v: u32)`, `dma_stall(n, cycles: i64)`. Implemented for
  `Dma9Bus` (bus9.rs) and `Arm7Bus` (bus7.rs, delegating to its ArmBus
  fns). Arm7Bus has both traits, so a concrete call must name one:
  `<Arm7Bus as ArmBus>::read16(n, a)`. Generic code (`B: DmaBus`) writes
  `B::read16(n, a)`.
- Arm7Bus's other mixins, `spu_read32(n, a) -> u32` / `spu_write32(n, a,
  v: u32)`, are inherent: `impl Arm7Bus { pub fn spu_read32 ... }`.
- CPU procs that are generic over B in Nim: `fn f<B: ArmBus>(n: &mut Nds,
  ...)`; `cpu.x` -> `B::cpu(n).x` (a `let cpu = B::cpu(n);` over a stretch
  with no bus call is fine); `read32(cpu.bus, a)` -> `B::read32(n, a)`;
  `when armv5(B):` -> `if B::ARMV5 {`. Non-generic CPU procs (switch_mode,
  set_cpsr, cond_passed, shift_value, ...) take `cpu: &mut ArmCpu`. Callers:
  `cpu::run::<Arm9Bus>(n, until)`, `cpu::step::<Arm7Bus>(n)`.
  `new_arm_cpu(base_cycles: i64) -> ArmCpu`.
- hle_bios.nim's `[B]` procs: `fn hle_swi<B: ArmBus>(n: &mut Nds, comment:
  u32) -> bool`, the same shape for the others.
- Machine-side bus (bus9/bus7): `read9::<WIDTH, TIMED, CPU>(n, a) -> u32`
  with `const width: isize, const timed: bool, const cpu: bool` (Nim's
  defaults `timed = false, cpu = false` written out at every call);
  `write9::<width, timed, cpu>(n, a, v: u32)`; `read7::<width>(n, a)`,
  `write7::<width>(n, a, v)`; `slot2_read::<width>(n, a, is9)`,
  `cheat_read::<width>(n, a)` likewise. `n.read9(a, 32, true)` ->
  `read9::<32, true, false>(n, a)`.
- Construction: Nim builds a component then wires cursors (`n.gpu3d.sched
  = n.sched`, `n.spi.set_sched(n.sched)`, `n.gpu.mmem_req = ...`); those
  lines are dropped (`// PORT:`). Constructors lose their cursor
  parameters: `new_dma(is9)`, `new_ipc()`, `new_divsqrt()`,
  `new_spi(firmware)`, `new_cart(rom)`, `new_wifi()`, `new_gpu3d()`,
  `new_engine2d(id)`, `new_gpu()`.

### Cursors (`{.cursor.}` links between components)

The field is gone; the target comes from the machine (`n.sched`,
`n.irq9`/`n.irq7`, `n.input`, `n.gpu.vram`). Two forms:

1. A component proc takes the targets it uses (directly or through its
   callees) as parameters right after the component, in the order the
   object declares them, named as the field, always `&mut`: `t.sched.now`
   -> `sched.now`. `x.sched == nil` / `x.irq == nil` (unit-test
   "untimed" paths) -> `false`. Cross-module exports, exact:
   - timers: `overflow(t: &mut Timers, sched: &mut NdsScheduler, irq: &mut
     IrqCtl, i: isize)`, `on_event(t, sched, irq, ev: NdsEvent)`,
     `read_reg(t, sched, offset: u32) -> u32`, `write_reg(t, sched,
     offset, v, mask: u32)`.
   - ipc (IpcEnd's `irq` cursors): `read_sync(p: &mut Ipc, is9: bool) ->
     u32`, `read_fifocnt(p, is9)`, and `write_sync(p, irq9: &mut IrqCtl,
     irq7: &mut IrqCtl, is9, v, mask)`, `write_fifocnt(p, irq9, irq7, is9,
     v, mask)`, `send(p, irq9, irq7, is9, v: u32)`, `recv(p, irq9, irq7,
     is9) -> u32`. `sides()` must split-borrow `p.arm9`/`p.arm7` (and the
     matching irqs) from `p.q`.
   - divsqrt: `read_reg(d, sched, offset) -> u32`, `write_reg(d, sched,
     offset, v, mask)`.
   - dma (non-generic): `timing(d: &Dma, i: isize) -> DmaTiming`,
     `waiting(d: &Dma, t) -> bool`, `read_reg(d: &Dma, offset) -> u32`.
   - spi: `transfer_end(s, sched, irq)`, `busy(s, sched, irq) -> bool`,
     `write_cnt(s, sched, irq, v, mask: u32)`, `write_data(s, sched, irq,
     input: &mut Input, v: u8)`, `read_reg(s, sched, irq, offset) -> u32`,
     `backlight(&s, top: bool) -> bool`, `user_settings_offset(&s) ->
     isize`, `user_settings(&s) -> isize`; mic procs take the same `sched`.
     `set_sched` is not ported.
   - cart: `read_data(c, irq9, irq7, sched) -> u32`, `read_reg(c, sched,
     offset) -> u32`, `write_reg(c, irq9, irq7, sched, offset, v, mask, pc:
     u32, from7: bool)`, `word_ready(c)`, `power_on(c)`, `data_ready(&c)`,
     `set_key1_table(c, table: Vec<u8>)`.
   - rtc: `on_event(r, sched, irq)`, `read_rcnt(r, sched, irq) -> u16`,
     `write_rcnt(r, sched, irq, v, mask: u16)`, `read_reg(r) -> u16`,
     `write_reg(r, sched, irq, v: u16)`, `now_ticks(r, sched) -> i64`,
     `set_fixed_clock(r, sched, calendar_seconds: i64)`. `sleep_advance` is the exception:
     `sleep_advance(n: &mut Nds, cycles: i64, stop: fn(&mut Nds) -> bool)`
     (`r.` -> `n.rtc.`; Nim's closure reads the IRQ state that on_event
     changes, so it cannot be a closure here).
   - wifi: `on_event(w, sched, irq)`, `read16(w, sched, irq, a: u32) ->
     u16`, `write16(w, sched, irq, a, v: u16)`.
   - gpu3d: `catch_up(g, sched, t: i64)`, `wake_at(g, sched, below:
     isize) -> i64`, `update_irq(g, irq, sched)`, `read_reg(g, sched, offset) ->
     u32`, `write_reg(g, vram: &mut Vram, irq, sched, offset, v, mask)`,
     `on_vblank(g, irq, sched)`, `render_line(g, vram, sched, y: isize)`,
     `touch_line(g, vram, sched, y)`, `settle_dots(g, vram)`,
     `render_frame(g, vram)`, `hd_restart(g, vram)`, and cursor-free
     `fifo_wants_dma(&g)`, `fifo_irq_mode(&g)`, `set_gpu`, `set_hd`,
     `set_gpu_skip`, `hd_side`, `set_hd_side`. (irq is n.irq9.)
   - engine2d: `palette: &[u16]` and `oam: &mut [u16]` are this engine's
     halves of Gpu.palette/Gpu.oam (`&n.gpu.palette[..512]` for A,
     `[512..]` for B). `line3d` stays a field as the selector `Line3d`;
     a proc that reads the line takes `line3d: &[u32; 256]` (the caller
     resolves: n.gpu3d.line, a zero line, n.gpu.hd_sub). `render_line(e,
     vram, palette, oam, line3d, y: isize, need_gfx: bool)`,
     `render_gfx(e, vram, palette, oam, line3d, y)`, `render_bg_line`
     likewise, `oam_store(e, oam, k: isize, v: u16)`; cursor-free:
     `read_reg(&e, offset)`, `write_reg(e, offset, v, mask)`,
     `start_line(e, vcount: isize)`, `end_line(e)`, `mmem_room(&e)`,
     `mmem_take(e, x0)`.
2. A proc that needs the bus or the machine takes `n: &mut Nds` first and
   reaches its component by path (PORTING rule 3): everything in nds.rs,
   bus9.rs, bus7.rs, boot.rs, savestate.rs; gpu.nim's procs that use
   `g.gpu3d` or `mmem_req` directly or through callees (`g.` -> `n.gpu.`,
   `g.gpu3d` -> `n.gpu3d`; Nim's `mmem_req` callback ->
   `nds::mmem_request(n) -> bool`): start_line, capture_line, mmem_fetch,
   set_hd, set_gpu, gpu_skipping, gpu_valid, gpu_line, hd_restart,
   hd_side, set_hd_side, hd_pre, hd_line, render_line, all `(n, ...)`; the
   others take the component: `dispstat_read(g: &Gpu, s: &DispStat) ->
   u16`, `dispstat_write(s: &mut DispStat, v, mask: u16)`,
   `write_powcnt1(g: &mut Gpu, v: u16)`; dma.nim's
   `[B]` procs: `transfer_units::<B: DmaBus>(n, i: isize, units: u32)`,
   `transfer::<B>(n, i)`, `trigger::<B>(n, t: DmaTiming)`,
   `write_reg::<B>(n, offset, v, mask)` (`d.` -> `B::dma(n).`, `d.irq` ->
   `B::irq(n)`); spu.nim's `[B]` procs, de-genericised (only Arm7Bus):
   `tick(n)`, `step(n, i)`, `advance(n, i)`, `fill(n, i)`, `fetch_word(n, i,
   wi, looped)`, `capture_store(n, x, value)` with `s.` -> `n.spu.` and a
   `c: var SpuChannel` parameter -> its index `i` (`n.spu.ch[i as
   usize]`), reborrowed per statement.

### Pointers and closures (data-model deviations)

- `ptr UncheckedArray[uint8]` into machine memory (`DtlbEntry.base`,
  `fptr9`, `fptr7`) -> `HostPtr { mem: NdsMem, off: u32 }`; `p[i]` ->
  `host_bytes(n, p)[i]` / `host_bytes_mut`, `p + k` -> `HostPtr { off:
  p.off + k, ..p }`, nil -> `HOST_NIL` (`mem == nmNil`). Derived state, not
  saved, as in Nim.
- `cast[ptr uint16/uint32/uint64](addr b[i])[]` -> `ld16/ld32/ld64(&b, i)`,
  stores `st16/st32/st64(&mut b, i, v)` (types.rs).
- Vram `fast`/`wfast` (`seq[PagePtr]`): `PagePtr = i32` = the page's first
  byte index in `mem`, `ZERO_BASE` for the `zero` page, `PAGE_NIL` for nil.
  `bank_ptr(v, b)` returns the bank's offset in `mem` (usize).
  `RegionView` keeps `mask` and `region`; `view(v: &Vram, r) ->
  RegionView`, `rd8/rd16/rd32(w: &RegionView, v: &Vram, touch: &mut Touch,
  offset: isize)`, `fetch8(w, v, touch, offset, dst: &mut [u8; 8])`;
  engine2d passes `&mut e.touch`.
- Renderer `tex_pages`/`pal_pages` -> `RenderPage` (`rpZero`,
  `rpVram(byte index)`, `rpMixed(k)`); `tex8`/`pal16` take `vram: &Vram`.
  `PolyCtx.tc` (ptr into tc_pool) -> `isize` index, -1 = nil.
  `tc_index: Table` -> `HashMap` (lookups only).
- `RendererOf[S: static int]` -> `RendererOf<const S: usize>`, `color`/`px`
  `Vec`s of NPIX*S*S; `Gpu3d.hd2/hd3/hd4: Option<Box<RendererOf<N>>>`.
- Wifi: `AirFrame` is immutable once sent: `Rc<AirFrame>` (`tx_frame:
  Option<Rc<AirFrame>>`, `RxSlot.f`). `Wifi.air: Option<Rc<RefCell<Air>>>`.
  Nim's `Air.stations` holds other machines' Wifi objects, which a Rust
  machine cannot reach: `stations: Vec<isize>` (station numbers) and
  `mail: Vec<AirMail>`; `post` and the ACK in `deliver` push mail, and the
  AirLink hands it to each receiver (`queue_rx`, `got_ack`) after the
  sending machine's `run_until` returns. Same results: a receiver only
  changes while it runs, and machines run one after another.
- cheats.nim `DsCheatMem` (six closures) -> `trait DsCheatMem` (types.rs);
  `run(e, m: &mut dyn DsCheatMem)`. The front end implements it over
  `&mut Nds` with `nds::cheat_read::<8>(n, a)` etc.
- `set[NdsButton]`, `set[FlashStateFlag]` -> `u32` masks. `Deque` ->
  `VecDeque`. `Slot2Device` (case object) -> enum with `cart()`,
  `rumble_pak()`, `expansion_pak()` accessors (+ `_ref`).
- `LineKey.gen` is `gen_` (`gen` is reserved in edition 2024).
- savestate.nim walks objects with `fieldPairs`/`typetraits`. Rust has no
  reflection: savestate.rs writes one walker per object, field by field in
  declaration order, and a unit test checks each walker's visited names
  against `T::FIELDS` minus the skip table, so an added field cannot go
  unsaved. The layout text needs Nim's type names (`uint16`, `int`,
  `array[0..255, uint16]`): map them from `FIELD_TYPES`. Byte format as
  Nim's (states move between the cores).

### Globals, threads, platform

- No threads, locks or atomics. Module-level vars: gpu.nim `none3d`
  (zeros) -> a `static NONE3D: [u32; 256]`; gpu.nim `gpu_epoch`,
  gpu3d.nim `scene_serial` / `tex_serial`, savestate.nim
  `layout_hash_cache` and `elem_bytes`'s `{.global.}` cache ->
  `thread_local!` Cells. bus9.nim `dbg_dma_stall`/`dbg_gx_stall`,
  render.nim's r3dprof counters, capsurvey: dropped with their `when`.
- `getEnv` (nds.nim 481 DINGBAT_NDS_NO_SKIP, 515 DINGBAT_NDS_BIOS, 519
  DINGBAT_NDS_HLE) -> `std::env::var`. `read_file_bytes` -> `std::fs`.
  rtc.nim:90 `getTime()` needs nanoseconds: common::host has only
  `unix_now()` seconds (missing: a nanosecond host clock).
- `stderr.writeLine` -> `eprintln!`. cpu.nim:219 `when defined(ndstrace) or
  not defined(release)` -> `if cfg!(debug_assertions)`.
- `{.noinit.}` arrays (engine2d 801-804, gpu 432) -> zeroed locals.
- `codegenDecl: always_inline` -> `#[inline(always)]`.
- gpu3d/gpuexport.nim (`export_scene`, `slot_images`) builds the host-GPU
  scene ("G3D1" words) and the 512 KB texture / 96 KB palette images that
  `src/dingbat_nds_wasm.nim` (WebGL2) and `src/dingbat_ios.nim` (Metal,
  `dingbat_nds_gpu_scene`) read. Display only, plain data: ports as is.
- Floats: geometry's set_light_vector (sqrt, division) and the SPU's f32
  output; the FMA note above applies.

### Compile-time machinery

- Dispatch tables: `nds/lut.rs` macros `nds_arm_lut!` / `nds_thumb_lut!`
  build `[ArmExec; 4096]` / `[ArmExec; 1024]` statics at compile time, each
  entry `exec_arm_k::<B, {k & m}, {m}>` exactly as Nim's `arm_lut`
  (`k`/`m` from `lut_arm_k(i)` and cpu.rs's `pub const fn arm_fixed`).
  `ArmExec = fn(&mut Nds, u32)`. `exec_arm_k<B: ArmBus, const K: u32, const
  M: u32>(n, instr)`. Tested in lut.rs.
- `static` params -> const generics with the Nim names, in Nim order:
  `width: static int` -> `const width: isize`, `static bool` -> `const x:
  bool`, `RendererOf[S]`/`plot_k[S, K]` -> `const S: usize, const K:
  isize`, `composite_k[EXPORT]` -> `const EXPORT: bool`. Templates with
  static params inside a proc: `macro_rules!` or const-generic
  `#[inline(always)]` fns.
- Compile-time tables (hle_bios SINE/PITCH/VOLUME, CMD_PARAMS,
  CMD_CYCLES, BANK_OFFSET, MASK_TABLE): `const` items, computed by `const
  fn` where Nim computes them; hle_bios_image.nim is generated data
  (convert it mechanically).
- Knobs (`knob!`): nds/knobs.rs.
