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

## common/ APIs now finished (read the files for full signatures)

- `serialize.rs`: `make_state_bytes(core, rom_checksum, rom_size, payload: &[u8], thumbnail: &[u8], thumb_w: u16, thumb_h: u16, whole_rom) -> Vec<u8>`, `make_state_bytes_plain(core, rom_checksum, rom_size, payload, whole_rom)`, `write_state_file(...)`/`write_state_file_plain(...) -> io::Result<()>`, `pack_state(&[u8]) -> Vec<u8>`, `unpack_state(&[u8]) -> Result<Vec<u8>, StateError>`, `parse_state_payload(raw, core, rom_checksum, rom_size, origin: &str, legacy_checksums: &[u32], whole_rom) -> Result<StatePayload { payload, rev }, StateError>`, `state_names_rom(...) -> Result<bool, StateError>`, `read_state_payload(path, ...) -> Result<StatePayload, StateError>`, `parse_state_thumbnail(&[u8]) -> StateThumbnail { w, h, pixels }`, `downscale_bgr555`, `bgr555_bytes`, `restore_backup(|| -> Result<(), StateError>)`, `last_state_error()`, `set_last_state_error(&str)`, `last_state_reject_kind()`, `set_last_state_reject_kind(k)`.
- `cheats.rs`: `trait MemHooks` (six `&mut self` methods), `CheatEngine { platform, cheats, rom_backup }`, `new_cheat_engine(platform)`, `apply_ram<H: MemHooks>(&CheatEngine, &mut H)`, `apply_rom(&mut CheatEngine, &mut [u8])`, `revert_rom(&mut CheatEngine, &mut [u8])`, `has_rom_patches(&CheatEngine)`, `parse_cheat`, `serialize`, `deserialize`. Not glob-imported into `gb` (its `serialize`/`deserialize`/`apply` names are too general): use `crate::common::cheats::...`.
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
