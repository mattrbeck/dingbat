# GBA core: work split

Nine translators, run in parallel against the settled types
(`gba/types.rs`), knobs (`gba/knobs.rs`) and conventions (PORT_NOTES.md,
section "GBA"). Line counts are Nim source lines. Each bucket groups files
that call each other most; every bucket still calls into others, so derive
signatures by the rules in PORT_NOTES.md and grep the Nim definition.

Already done (no one ports these): gba.nim's type section, constants and
CPU accessors (types.rs, knobs.rs), `note_waits`, the Sprite accessors,
reg.nim (reg.rs), arm/lut.nim (arm/lut.rs), thumb.nim 377-407
(thumb/thumb_lut.rs), hle_bios_image.nim, bus.nim 548-567 (the
`read_u16_ptr` family, top of bus.rs).

| # | Bucket | Nim files (lines) | Rust files | Nim lines |
|---|--------|-------------------|------------|-----------|
| 1 | CPU | arm/arm.nim (872), thumb/thumb.nim minus 377-407 (396), cpu.nim (1053), pipeline.nim (18) | arm/arm.rs, thumb/thumb.rs, cpu.rs, pipeline.rs; remove the two `#[cfg(any())]` pairs in mod.rs | 2339 |
| 2 | Bus | bus.nim 1-547, 568-1994 (1974), mmio.nim (153) | bus.rs (1-1031 around the done helpers), bus_b.rs (1032-1994), mmio.rs | 2127 |
| 3 | DMA, IRQ, timers, I/O | dma.nim (880), interrupts.nim (370), timer.nim (221), keypad.nim (109), serial.nim (354) | dma.rs, interrupts.rs, timer.rs, keypad.rs, serial.rs | 1934 |
| 4 | PPU | ppu.nim (1598), contention.nim (364) | ppu.rs, contention.rs | 1962 |
| 5 | HLE BIOS | hle_bios.nim (475), hle_sound.nim (1775) | hle_bios.rs, hle_sound.rs | 2250 |
| 6 | Sound | apu.nim (630), apu/dma_channels.nim (394), apu/psg_host.nim (217), gs_bon.nim (609) | apu.rs, apu/dma_channels.rs, apu/psg_host.rs, gs_bon.rs | 1850 |
| 7 | MP2K HLE | mp2k.nim (2181) | mp2k.rs (1-1178), mp2k_b.rs (1179-2181) | 2181 |
| 8 | Save states + glue | savestate.nim (1668), gba.nim 1804-1813 and 1834-2376 (~555) + new byte constructors | savestate.rs, gba.rs | ~2230 |
| 9 | Cartridge, storage, clock, waitloops | cartridge.nim (54), storage.nim (60), storage/sram (13), flash (21), eeprom (174), none (10), pending (101), storage_chip.nim (181), rtc.nim (357), rtc_calendar.nim (241), gpio.nim (119), waitloop.nim (668) | the same names under gba/ | 1999 |

Total about 18,900 lines.

## Per bucket: what to watch

1. CPU. `addr carry_out` / `barrel_carry` out-parameters become `&mut
   bool` (thumb.nim 306-366; arm.nim 96-123, 386, 680-789); keep the
   evaluation order around them. `cast[CpuMode](x)` of any 5-bit pattern
   (cpu.nim:3 mode_bank, arm.nim:46, thumb.nim:254): CpuMode is a newtype.
   Handler signatures must match the generated tables exactly (const
   generics in Nim order, types per PORT_NOTES). `thumb_restore_runs_next`
   indexes `thumbLut` directly. The CPU fields `halted` etc. go through the
   accessors in types.rs. `when defined(cpu_testbus)` / `gsbon` /
   `pcprofile`: dropped.
2. Bus. The densest pointer code of the core: bus.nim 38-41, 473, 551-567
   (done), 617-626, 661-890, 1059-1066 (`fetch_ptr` install: set
   `bus.fetch_buf`), 1164, 1200. `ew_ptr` / `rom_ptr` / `sched` are gone
   (see PORT_NOTES). `rom_fetch_cycles(...; is32: static bool)` (bus.nim:354)
   is const generic. Exports the entry points listed in PORT_NOTES exactly.
   `[]=` with a uint32 value is `write_byte_u32` and writes a word.
3. DMA, IRQ, timers, I/O. dma.nim:539 `template transfers(stamp: static
   bool)` (const generic or macro). serial.nim's methods: the SioDriver
   dispatch scheme in PORT_NOTES (base `sio_driver_<name>`, loopback
   `loopback_sio_driver_<name>`, dispatcher `sio_<name>(gba, ...)`). Nim's
   `new_serial` installs a NullSioDriver: `Some(Box::new(SioDriver { kind:
   SioDriverKind::Null }))`. keypad.nim:59-60 test_harness globals ->
   `thread_local!`.
4. PPU. ppu.nim 120-122 (equalMem over OAM: slice `==`), 328-373, 411-442,
   530, 605 (u16 views of PRAM/VRAM: `read_u16_ptr`), 996-1173 (SpanWalk's
   `row: array of ptr`: indices into the buffers instead). Sprite views
   (`ptr UncheckedArray[Sprite]`) -> `sprite_at`; contention.nim 173/187/247
   (`cont_obj_on_line_oam`). `render_reg_bg_impl(...; swar: static bool)`
   and the inner opaque/shade/blend loop templates: const generics or
   macros.
5. HLE BIOS. hle_sound.nim is included by hle_bios.nim:230 (keep it a
   separate Rust file). Globals `sd_swi_t0` / `sd_owed` (hle_sound.nim:74/77,
   written at hle_bios.nim:288/295) -> `thread_local!` `Cell`s.
   `cast[CpuMode]` at hle_sound.nim:302. hle_sound.nim:1286 `bus[port_addr]
   = v`: pick the overload by v's type.
6. Sound. psg_host.nim implements `PsgHost` for `Gba` (GBA values: shl 2,
   tick 16, cgb true, the q_* hooks false) plus the GBA-only
   `ch1_s0_kill_at` hook; copy the shape of gb/apu/psg_host.rs. apu.nim
   21 (web_audio, emscripten) and 27-33 / 139-140 (audio dump globals,
   native only) -> `thread_local!` or `// PORT:` as PORTING.md says for
   emscripten. gs_bon.nim (322, 450-526: `ptr GsBonSampler`) is dead in
   every default build (`gba.gs_bon` is only built under -d:gsbon): port it
   last, literally.
7. MP2K. Pointer-heavy: mp2k.nim 278-342 (`ptr UncheckedArray[float32]`
   tap windows: slices), 416-443, 600-1673 (`addr m.pend[i]`, `addr
   m.samplers[i]`: index or `&mut`). Globals `mp2kSincProto` /
   `mp2kSincPhase` / `mp2kSincReady` (240-242) -> `thread_local!`. The
   object is `gba.mp2k: Option<Box<Mp2kHle>>`: procs taking `m: Mp2kHle`
   take `gba` and reach it through `gba.mp2k()`; take the Box out with
   `gba.mp2k.take()` around stretches that also need `gba.bus` mutably,
   and put it back.
8. Save states + glue. savestate.nim 483, 763 (copyMem / equalMem: slice
   copy / compare). Follow gb/savestate.rs for the visitor, StateError and
   Result shapes; `apply_state_payload` / `apply_state_payload_rev`.
   Glue, gba.nim:
   - `new_storage` (1834), `new_gba` (1890): file-based, as in Nim. Add, as
     the GB core does (`new_gb_from_bytes`), `// PORT: no Nim counterpart`
     constructors for hosts without a file system: `new_gba_from_bytes(rom:
     Vec<u8>, bios: Option<Vec<u8>>, save: Option<Vec<u8>>, run_bios,
     use_hle, hle_after_bios) -> Box<Gba>`, sharing the body after the
     reads (`new_cartridge` / `new_storage` / `new_bus` each split into a
     read and a from-bytes half). Coordinate the split names with buckets
     2 and 9.
   - `defer_dma_request`, `defer_fifo_request`, `wl_passable`,
     `gba_dispatch` (2006: a proc returning a closure; becomes `pub fn
     gba_dispatch(gba: &mut Gba, kind: EventType)`), `post_init` (2151; its
     `scheduler.pump` closure becomes `pub fn gba_pump(gba: &mut Gba)`),
     both replacing the stubs in gba.rs; `SchedHost` already calls them.
   - `handle_saves`, `end_frame` (2203; gba.nim:2305 loops over `addr` of
     two Interrupts fields: unroll or use a two-element array of `&mut`),
     `apply_cheats` / `refresh_cheat_rom_patches` (2325-2345: the
     `cheat_hooks` closures become a `GbaCheatHooks` wrapper implementing
     `MemHooks` over the `_internal` bus accessors, as gb.rs's
     `GbCheatHooks`), `step_frame`, `run_until_frame`, `handle_input`,
     `toggle_sync`, `set_audio_silent` (1804).
9. Cartridge, storage, clock, waitloops. cartridge.nim:26 (copyMem rom
   mirror: `copy_within`), storage.nim:18, gba.nim-side copies,
   eeprom.nim:153 (`cast[ptr UncheckedArray[uint64]]` over memory: write 8
   bytes at `address * 8`). The Storage family per PORT_NOTES (`kind`
   enum, `storage_read` / `storage_write` dispatchers, `*_storage_read/_write`
   bodies, `chip_of` and `new_pending_storage` return `Storage`).
   storage_chip.nim is shared with the DS in Nim: port it as the GBA's
   module now; its `flash_read` / `flash_write` take `(memory, state, bank,
   ...)` and keep those names. rtc_calendar.nim:117 `local_zone_offset`
   needs the host's UTC offset, which std Rust cannot give: put it behind a
   host hook (`// PORT:`) returning 0 by default, and say so in the report.
   waitloop.nim 340-358 (`equalMem` over `ew_ptr`: compare slices of
   `ew_buf`), `judge_loop[arm]`, `analyze_loop` / `wl_key` / `loop_worth`
   (`arm: static bool`) -> const generics.

## Deferred: link play

Not ported now, not in mod.rs: link.nim (314), netlink.nim (293),
netcore.nim (926), rollback.nim (190), about 1,720 lines; and the common
modules only they use (linkproto, linksync).

Nothing in the core calls them: each `import gba` and layers on top. Their
hooks into the core are data the core already has, so no call site needs a
stub:
- LockstepSioDriver (link.nim) and RemoteSioDriver (netcore.nim) subclass
  SioDriver. `SioDriverKind` has only Base / Null / Loopback for now; when
  link play is ported they become variants and the `sio_*` dispatchers
  gain arms.
- `cpu.wl_cross_events` (cleared for cores in lockstep) and the RTC's
  `deterministic` / `epoch` fields are plain fields the link code sets.
- Rollback uses `state_payload` / `apply_state_payload` and the rebase in
  `end_frame`, all in the core.
