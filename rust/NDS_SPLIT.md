# DS core: work split

> A record of the port from Nim, kept because code comments cite its rules
> and sections. The Nim source it maps from is in git at c9e2911a. The
> conventions as they stand are in [docs/dev/rust.md](../docs/dev/rust.md).

Seven translators, run in parallel against the settled types
(`nds/types.rs`), knobs (`nds/knobs.rs`), dispatch-table macros
(`nds/lut.rs`) and conventions (PORT_NOTES.md, section "DS"). Line counts
are Nim source lines of `src/dingbat/nds/`. Each bucket groups files that
call each other most; calls across buckets use the signatures listed in
PORT_NOTES.md "Cursors" and "The machine, the bus and the CPU", or follow
those rules from the Nim definition.

Done (no one ports these): every type and the size consts (types.rs), the
knobs (knobs.rs), the table macros (lut.rs), the module tree (mod.rs and a
placeholder per file).

| # | Bucket | Nim files (lines) | Rust files | Nim lines |
|---|--------|-------------------|------------|-----------|
| 1 | CPU + HLE BIOS | arm/cpu.nim (1396), arm/cp15.nim (121), hle_bios.nim (500), hle_bios_image.nim (154) | arm/cpu.rs, arm/cp15.rs, hle_bios.rs, hle_bios_image.rs | 2171 |
| 2 | Machine + ARM9 bus | nds.nim (819), bus9.nim (1071), timing.nim (399), sched.nim (97) | nds.rs, bus9.rs, timing.rs, sched.rs | 2386 |
| 3 | ARM7 bus, boot, small I/O, cheats | bus7.nim (468), boot.nim (286), io/irq (55), io/timers (90), io/ipc (105), io/divsqrt (133), io/dma (182), io/input (55), io/mic (75), io/spi (403), cheats.nim (414) | the same names | 2266 |
| 4 | Card, saves, sound, clock, GBA slot | io/cart (402), io/cartcrypt (252), io/backup (399), io/spu (498), io/rtc (486), io/slot2 (338) | the same names | 2375 |
| 5 | 2D display | gpu/engine2d.nim (1314), gpu/gpu.nim (690), mem/vram.nim (376) | gpu/engine2d.rs, gpu/gpu.rs, mem/vram.rs | 2380 |
| 6 | 3D | gpu3d/render.nim (1248), gpu3d/gpu3d.nim (720), gpu3d/geometry.nim (630), gpu3d/gpuexport.nim (106) | the same names under gpu3d/ | 2704 |
| 7 | Wifi + save states | io/wifi.nim (1084), savestate.nim (1187) | io/wifi.rs, savestate.rs | 2271 |

Total 16,553 lines. Not ported: quirky.nim (18; knobs.rs says why),
gpu/capsurvey.nim (116; `-d:nds_cap_survey` only).

## Deferred

- **air.nim (67)**: several machines on one radio, used by tools/ndsair.nim
  and two tests, no front end. Bucket 7 ports wifi single-machine: `air`
  is `None`, so `post` and the ACK path are skipped as in Nim without an
  Air. The Air types are settled (types.rs: `Air`, `AirMail`), so the later
  port is air.rs (AirLink: run each machine, then hand `air.mail` to the
  receivers' `queue_rx` / `got_ack`) plus `post` pushing mail.
- **rewinding.nim (43)**: imports common/rewind.nim, which has no Rust
  port yet. Front-end glue (thumbnails, ring); port it after common::rewind.
- **If wifi must slip**, stub its four entry points in io/wifi.rs so the
  machine runs (a plain register file, so code that polls it does not
  hang; nothing that needs the radio works): `new_wifi() -> Wifi` =
  `Wifi::default()`,
  `on_event(w, sched, irq)` = nothing, `read16(w, sched, irq, a) -> u16` =
  `w.regs[((a & 0xFFF) >> 1) as usize]`, `write16(...)` = store into
  `regs`. Save states stay format-compatible only once wifi is real (its
  fields are in the payload).
- cheats.nim is ported (bucket 3): it is the core's code engine, not UI.

## Per bucket: what to watch

1. CPU. `ArmCpu[B]` -> `fn f<B: ArmBus>(n: &mut Nds, ...)`, `cpu.` ->
   `B::cpu(n).`; non-generic helpers take `cpu: &mut ArmCpu`. `exec_arm_k`
   / `exec_thumb_k` are `fn<B: ArmBus, const K: u32, const M: u32>(n:
   &mut Nds, instr: u32)`; `arm_fixed` / `thumb_fixed` become `pub const
   fn` (lut.rs calls them at compile time); `execute_arm` indexes
   `B::arm_table()`. `when defined(ndsdebug)` profiling and cpu.nim:219's
   trace switch per PORT_NOTES. hle_bios_image.nim is generated data:
   convert it mechanically (`HLE_BIOS9_CODE`, `HLE_BIOS7_CODE: [u8; N]`).
2. Machine + ARM9 bus. Owns the mixins (`impl ArmBus for Arm9Bus`, `impl
   DmaBus for Dma9Bus`) and `pub static ARM_TABLE9` / `THUMB_TABLE9` (lut.rs
   doc shows the two lines). The data TLB and fetch fast paths
   (`DtlbEntry.base`, `fptr9`, `fptr7`) are `HostPtr`s; `dtlb_read9` /
   `dtlb_write9` / `fetch_jumped9` pointer arithmetic becomes offset
   arithmetic on `host_bytes`. `read9`/`write9` const generics in Nim order.
   new_nds: drop the cursor wiring lines (`// PORT:`), keep the order of
   everything else. `sleep_for` passes `wake_pending` as `fn(&mut Nds) ->
   bool` to `rtc::sleep_advance(n, cycles, wake_pending)`.
3. ARM7 side. `impl ArmBus for Arm7Bus`, `impl DmaBus for Arm7Bus`
   (delegating: `<Arm7Bus as ArmBus>::read16(n, a)`), the inherent
   `spu_read32`/`spu_write32`, `ARM_TABLE7`/`THUMB_TABLE7`. boot.nim
   writes through `Arm9Bus::write32(n, a, v)`-style calls. dma.nim's `[B]`
   procs take `n` and reach the channels through `B::dma(n)`; Ipc's
   `sides()` split-borrow. cheats: `run(e, m: &mut dyn DsCheatMem)`.
4. Card etc. Cursor params per PORT_NOTES (cart: irq9, irq7, sched; rtc:
   sched, irq). spu.nim's `[B]` procs take `n` (only Arm7Bus exists): a
   `c: var SpuChannel` parameter becomes the index `i`, reached as
   `n.spu.ch[i as usize]` statement by statement (a capture store can
   write SPU registers through the bus). `sleep_advance(n, cycles, stop)`.
   rtc uses `crate::gba::rtc_calendar`, slot2 `crate::gba::storage_chip`
   (the GBA port's; wait for them). rtc.nim:90 needs a nanosecond clock
   that common::host lacks: report it, do not add it to common/.
5. 2D. engine2d's `palette`/`oam` pointers become slice parameters,
   `line3d` a selector plus a `&[u32; 256]` buffer parameter where the line
   is read (render_hd_sub passes its `sub3d`). vram's page pointers are
   `PagePtr` offsets; `RegionView` reads take `(w, v, touch, offset)`.
   gpu.nim: procs that reach gpu3d or the DMA hook take `n` (list in
   PORT_NOTES); `none3d` is a zero `static`; `gpu_epoch` a thread_local.
6. 3D. gpu3d's `vram`, `irq` (= n.irq9), `sched` cursors are parameters;
   `g.sched == nil` paths are dead. render.nim: `RendererOf<const S:
   usize>`, `plot_k<const S, const K>`, page pointers are `RenderPage`s,
   `PolyCtx.tc` an index into `tc_pool`; the `{.push checks: off.}` region
   keeps Rust's checks. `scene_serial` / `tex_serial`: thread_locals.
   r3dprof: dropped.
7. Wifi + save states. wifi: `tx_frame`/`RxSlot.f` are `Rc<AirFrame>`;
   `w.air != nil` -> `w.air.is_some()`. savestate: no `fieldPairs` in Rust:
   one walker per object in field order, each checked by a unit test
   against `T::FIELDS` minus its skip table; the layout hash text uses
   Nim's type spellings (map `FIELD_TYPES`); the payload bytes must equal
   Nim's (tools/rsparity compares). Skip tables name fields types.rs no
   longer has (cursors): skip them silently. `layout_hash_cache` and the
   per-type `elem_bytes` cache: thread_locals.

## Headless runner glue

Bucket 2 writes it in nds.rs; the C API and the lockstep tools wrap it, as
for the GB core.

- `new_nds(rom: Vec<u8>, bios9: Vec<u8>, bios7: Vec<u8>, firmware:
  Vec<u8>, force_hle: bool, boot: NdsBoot) -> Box<Nds>`: empty BIOS
  vectors select the HLE BIOS (nds.nim:447-450), empty firmware the
  synthesized one; `boot = nbDirect`.
- `run_frame(n)`: one video frame (`frame_done`).
- `set_button(n, b: NdsButton, pressed: bool)`, `set_touch(n, x: isize, y:
  isize, down: bool)`, `set_lid(n, closed)`.
- Screens: `n.gpu.top`, `n.gpu.bottom` (`Vec<u16>` BGR555, 256x192 each);
  `bgr555_to_rgba` (nds.nim) converts.
- Audio: `spu::take_samples(&mut n.spu) -> Vec<f32>` (interleaved stereo).
- Save states: `savestate::save_state(n, thumbnail: bool) -> Vec<u8>`,
  `savestate::load_state(n, data: &[u8]) -> Result<bool, StateError>`
  (Nim raises; the Rust form returns the error).
- Save chip: `n.cart.backup.data` / `dirty`; GBA slot through
  `n.slot2.dev.cart()`.
