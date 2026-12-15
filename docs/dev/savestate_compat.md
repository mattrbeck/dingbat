# Save-state format and compatibility

`rust/crates/dingbat-core/src/common/serialize.rs` (container), `rust/crates/dingbat-core/src/gba/savestate.rs`
and `rust/crates/dingbat-core/src/gb/savestate.rs` (payloads), `rust/crates/dingbat-tests/src/bin/savestate_compat_test.rs`
(in CI, needs no downloaded ROMs).

## The container

```
magic(8)="DGBSTATE"  version(4)  core(1)  payload_rev(1)  flags(2)
rom_checksum(4)  rom_size(4)  payload_len(4)  payload_hash(4)   = 32 bytes
[payload_len bytes of payload]
[flags bit 0: thumbnail trailer: thumb_w(2) thumb_h(2) len(4) BGR555 pixels]
[flags bit 1: whole-ROM trailer: len(4)=8 fnv1a(whole ROM file)(4) file length(4)]
```

**Packed (container 8, flags bit 15).** Every state that is stored or sent -
a desktop `.state` file, a web slot or session in IndexedDB and on Drive, an
export, the iOS shell's - is packed by `pack_state`: the 32-byte header as
above with bit 15 set, then everything after it (payload and trailers) as
one zlib stream at `BestSpeed`. `payload_len` and `payload_hash` describe the
inflated payload, so the header stays readable without inflating
(`state_names_rom` inflates only for the GBA whole-ROM trailer). Every reader
(`parse_state_payload`, `parse_state_thumbnail`, `parse_state_whole_rom`,
`state_names_rom`) unpacks first; a plain image passes through, so v1-v7
files load as before. A body that does not inflate is refused as
`srkCorrupt`. The in-memory images the cores trade (rollback, run-ahead,
`state_bytes` in tests) stay plain.

A GBA state (Golden Sun: The Lost Age, 3000 frames in) is 559 KB plain and
54 KB packed, 0.6 ms to pack and 0.4 ms to unpack natively; a GBC one
(Kirby Tilt 'n' Tumble) 122 KB to 12 KB. `DefaultCompression` saves 4% more
on the GBA state for six times the time. The container moved to 8 so a v7
reader refuses a packed file as "newer - update" instead of calling it
truncated. The web app packs slots stored plain before this once at boot
(`packStoredStates`) and sends them up again; a session is rewritten packed
the next time its game is left.

Trailers come in flag-bit order after the payload; a reader finds one by
skipping those before it. Every v7 reader discards `flags` and accepts bytes
past the payload, so a new trailer needs no container bump (verified
against origin/main's reader for the whole-ROM one: it loads the new files
and reads the same payload and thumbnail).

`STATE_VERSION` (8; 7 before packing) describes the **header**. Each core has its own payload
revision — `GBA_PAYLOAD_VERSION`, `GB_PAYLOAD_VERSION` — stored in byte 13
(`slot` before v7; every pre-v7 writer put 0 there, and 0 means "derive it"
from the table below). A payload change bumps one core's revision and leaves
the other core's states loadable; that split is the reason v7 exists.

The payload is flat and positional: fields written per subsystem with a
one-byte section tag between subsystems (`GBA_SEC_*` / `GB_SEC_*`), checked by
`expect_tag`. There is no field-level framing — the reader must replay the
writer's sequence with the file's revision in hand.

`parse_state_payload` refuses a state on:

| check | error |
|---|---|
| magic absent | `not a dingbat save state` |
| container newer than this build | `save state format version N not supported` |
| payload revision newer than this core reads | same |
| `core` byte differs | `created by a different core (GBA/GB mismatch)` |
| `rom_checksum` or `rom_size` differ | `belongs to a different ROM` |
| fewer bytes than `payload_len` | `truncated or corrupt` |
| whole-ROM trailer flagged but cut off | `truncated (its ROM identity is cut off)` |
| whole-ROM trailer present and not this cart's (GBA) | `belongs to a different ROM (its whole-ROM identity differs)` |
| FNV-1a of the payload differs | `payload hash mismatch` |

The size check is `<`, not `!=`: the thumbnail trailer lives outside the
hashed payload, so old readers slice by `payload_len` and ignore it.
`load_state` / `load_state_bytes` snapshot the live machine first and restore
it if applying fails midway (verified by mutation in the test).

## Revisions and migrations

Pre-v7 containers map to payload revisions by `legacy_payload_version`
(pinned in a compile-time block in the test):

| container | GBA rev | GB rev | what moved |
|---|---|---|---|
| 1 | 1 | 1 | format introduced |
| 2 | 2 | 1 | GBA CPU halt-wake fields |
| 3 | 3 | 1 | GBA bus ROM trackers + RTC epoch |
| 4 | 3 | 2 | GB serial section |
| 5 | 4 | 2 | GBA CPU `halt_resume_pop` |
| 6 | 4 | 3 | GB PPU `dots_since_frame` |

The reader migrates older revisions instead of refusing:

| migration | default applied | why it is exact |
|---|---|---|
| GBA 1→2 | `halt_wake=false`, `halt_resume_charge=0`, `halt_resume_addr=0` | rev 1 charged the BIOS return up front; nothing is ever deferred |
| GBA 2→3 | ROM trackers cold (`rom_next_addr=1`, `rom_hot=false`); `rtc.deterministic=false`, `epoch=0` | rev ≤ 2 never restored the trackers; cold costs a few cycles on one access |
| GBA 3→4 | `halt_resume_pop=false` + IntrWait stack-frame retrofit | below |
| GB 1→2 | serial idle | the port was a stub |
| GB 2→3 | `dots_since_frame=0` | states are written at frame boundaries (asserted) |
| GBA 6→7 | RTC `status` = `02h \| irq<<3 \| m24<<6`; `bias_set=false`, `bias=0`, `wday_bias=0`, `bias_host=false` | rev ≤ 6 read status back with bit 1 forced and ignored clock writes, so the clock was always the source clock |
| GB 4→5 | no `GB_SEC_SGB` section → fresh `SgbState` | see `docs/dev/sgb.md` |
| GBA 7→8 | bus `pf_paused=false`, `pf_running=false`, `pf_count=0` | rev ≤ 7 had no pause state; a full buffer re-pauses on the next fetch, and a running prefetcher with credit is running again at once, so at most one branch's refill differs |
| GB 5→6 | below | the batched carry |
| GBA 8→9 | no `GBA_SEC_INFLIGHT` section: `irq_line` recomputed (low with a check pending), fetch page dropped, as rev 8 did; memory control and POSTFLG keep the running game's value, as rev 8 did; every other field a new machine's value (sync bits 0-2 clear, stamps 0, no synchroniser raise or stall, capture latch clear, `tm_pre = tm`, PSG `arm_delay` = the current period) | rev 8 dropped these or kept whatever the machine held before the load; the fresh values are what it did when loading into a just-booted game, and they make the load independent of what ran before it |
| GBA 12→13 | no layout change. A stub-BIOS call in progress: IntrWait's wait is moved to the same point of `hle_bios.s`'s routine, Halt's three-word Supervisor frame grows to four, anything else is refused | below |
| GB 6→7 | `apu.spsw_rephase_pending=false` (one trailing byte in the APU section) | rev ≤ 6 had no KEY1 re-phase (`APU_SPSW_REPHASE_*`); none pending is what such a build did, whatever the running machine held |
| GB 7→8 | `apu.env_late_pending=false` (one trailing byte in the APU section); `env_extra_tick` 1 → 1 or 2 by the next stage's parity | rev ≤ 7 had no deferred envelope step; the glitch's "next odd stage" named as a step count |
| GB 9→10 | each square channel's trigger start-up edge (`start_at`, two deadlines at the end of the APU section): none; the divider's hold after a leaf KEY1 switch (`timer.hold_t`, an i32 at the end of the TIMER section): 0; whether the PPU sits that hold out (a bool at the end of the MEM section): no | rev ≤ 9 kept no start-up edge; one still ahead lasts at most two APU ticks past the frame boundary a state is written on, and only a retrigger inside it reads it (`sq_starting`). The hold (two M-cycles at most, `SPEED_SWITCH_IRQ_LEAF_HOLD_T`) was not carried before, so a load kept the running machine's; none is what every state written outside those two M-cycles holds |
| GB 10→11 | channel 4's last divisor restart edge (`restart_edge`, one deadline at the end of the APU section, none once two APU ticks past): none | rev ≤ 10 kept no restart edge; one still live lasts at most two APU ticks past the frame boundary a state is written on, and only a retrigger of a running channel inside it reads it (`ch4_restart_edge`, GB only) |
| GB 11→12 | the tick channel 1's last trigger reached the sweep unit on (`sweep_arrived_at`, one deadline at the end of the APU section, none once two APU ticks past): none. Rev 12 also keeps channel 4's restart edge for four ticks instead of two (same field, `ch4_held_start_pulse`) | rev ≤ 11 kept no arrival; one still live lasts at most two APU ticks past the frame boundary a state is written on, and only a trigger arriving inside it reads it (`ch1_sweep_arrive`, GB only). An older build reading a rev 12 state refuses it as newer |
| GB 8→9 | channel 1's sweep unit (seven trailing bytes in the APU section): `sweep_operand = shadow >> step`, `sweep_calc_n = step`, `sweep_operand_valid=true`, nothing in flight (the rev-6 sweep deadlines are dropped, `sweep_load_kind=0`, `sweep_frozen=0`, `sweep_arrival_after=false`) | rev ≤ 8 computed each sweep clock's value on the spot (Pan Docs); a held operand of shadow >> step is the value the next clock writes back under that rule. What a rev ≤ 8 state had in flight lasts a few M-cycles past the frame boundary it is written on. Also OPRI's bit (`mem.opri`, one trailing byte in the MEM section): 0, the hand-off value of a CGB-mode cart; compatibility mode reads $FF and never sees it |

**GB rev 6, the batched carry.** Every field the GB core had been holding
back for one revision, plus what the state soak (`rust/crates/dingbat-tests/src/bin/state_soak_test.rs`)
found a loaded core needs to run on bit for bit with the machine that wrote
the state (a scratch tool loaded every frame boundary of the soak's random
programs, over 20 seeds, into a new core and a rewound one, and moved the
live values across one field at a time until nothing diverged):

| section | added | an older state gets |
|---|---|---|
| CPU | `stopped`; `halted`/`locked` now written raw | `stopped=false` (older writers masked STOP out: it loads as the running CPU after the STOP, as it did) |
| `GB_SEC_MACH` (new, after `cgb_enabled`) | `revision`, then four reserved slots (i16, i16, u64, i32; written 0, 0, 0, -1 and ignored on load since 2026-11-13) | the running machine's revision (as before) |
| MEM | `$FEA0-$FEFF`, RP, SVBK readback (`$F8` \| the stored bits; loaded only where it agrees with the mapped bank, i.e. a stored 0 over bank 1) | the running machine's, as before (SVBK readback from the bank) |
| PPU | `lcd_on_first_frame`, the pending STAT drop (`pending`, `level`, `dot`), FIFO `win_carry`/`win_carry_gap`, the OAM comparator's Y/X latches, the tile-data address latch | LCD-on flag clear, no pending drop, no carry, latches as an undisturbed scan of the loaded OAM leaves them, address latch empty |
| APU | `tick_phase`, `noise_phase`, `div_skip`, `spsw_fs_lag`, CH1/CH2 `sample_bit` and `env_extra_tick`, CH1's sweep deadlines and `sweep_load_value`, CH3 `wave_fetched`, CH4 `env_extra_tick`, `div_counter`, `div_next` | the running machine's phases, lag and latches (as before); no extra envelope tick or sweep deadline in flight; CH4's divisor stage rebuilt from its LFSR deadline (`ch4_resync_divisor`) |

**GB rev 8** (2026-10-14) appends `env_late_pending` to the APU section (a
double-speed step 7 whose envelope clock is still to come on CGB E,
`GbQuirks.env_clock_ds_late`; an older state has none) and turns
`env_extra_tick`'s byte (CH1, CH2, CH4) from a bool, "at the next odd stage",
into the number of DIV-APU steps until the envelope-enable glitch lands; the
loader converts an old `1` into the count that names the same step. One
change needs no field: a period-0 envelope's timer now counts from 8 instead
of resting at 0 (`psg_trigger_envelope`). An older state's 0 runs out at the
next clock, reloads 8 and counts on, so a period written later steps up to
seven envelope clocks earlier than the machine that wrote the state would
have; the old build had no count to carry.

Deadlines (the sweep's, CH4's divisor) are written as a signed distance from
the payload's own `scheduler.cycles` with a pending flag, because
`CycleCount` is 32 bits in the web build and 64 on desktop.
`lcdon_lines` and the other fields that exist only under a `when` of a
control that ships off are not carried: nothing in the shipping build reads
or writes them, and a payload never depends on a compile-time switch.

Rev 6 also changes which states load. The LCD-on frame's state (the LCDC
write pushes the frame from inside the instruction, leaving the PPU at LY 0
a few dots into mode 2) loads: nothing in mode 2 is renderer scratch, and the
counter is still bounded by mode 2's stop dot, which is what b5dddb0c's
refusal protected. Mode 3 stays refused. `step_frame` no longer leaves one:
the speed switch's stall (most of a frame) can retire with the PPU anywhere,
so the frame runs on to the end of mode 3 (a CPU in STOP mode, whose PPU is
frozen, is left where it is, so a STOP entered in mode 3 on a CGB is the one
refused state a writer can still produce).

**IntrWait retrofit.** Rev 4 made the HLE IntrWait push `{r2, lr}` + `{r4, lr}`
on the System stack for the whole wait and pop all four on resume. A rev-3
state still holds the caller's values in those registers (the old build never
touched them while waiting), so the loader writes them where the pop expects
them and lowers sp by 16 — dead stack the new build clobbers anyway. The one
unreconstructible case, `intr_wait_active` set but the CPU not halted (the
user IRQ handler is mid-flight on that stack), raises a named `StateError`.
The test builds both shapes from `hle_intr_wait`'s definition, converts new →
old → new and asserts a byte-identical payload (up to the rev-9 section, which
a rev-3 state never had).

**Stub-BIOS calls in progress (GBA rev 13).** Up to rev 12 the stub BIOS
ran IntrWait from code of its own at 0x1000 and kept other routines' code in
0xBC0-0x152F and 0x3A00-0x3FFF; since rev 13 the routines are
`gba/hle_bios.s`'s, elsewhere in the image. The payload did not change, but
a state can hold a call half done, known by where it runs next: the next
instruction, and the return address of an interrupt taken over the call (the
sixth word of the BIOS interrupt handler's first frame on the default
interrupt stack, or `r14_irq` before the push). `migrate_old_bios_call`
(`gba/savestate.rs`), under the stub BIOS only:

* **IntrWait / VBlankIntrWait waiting** (next instruction 0x1004, or a
  handler returning to 0x1018): the registers and both stacks are already
  the new routine's at its halt, so the program counter moves to the
  instruction after that halt (the handler's return address to 0x35C) and
  the System `lr` is set to the routine's re-halt address, 0x34C, which the
  old code only raised after the wake.
* **Halt waiting** (next instruction 0x1B4, or a handler returning to 0x174
  or 0x1B8): the old dispatch pushed status, r12 and the return address on
  the Supervisor stack; the return now pops status, r11, r12 and the return
  address. r11 is still the caller's, so the frame is rewritten four words
  long, one word lower. The addresses are the same in both builds. Two old
  Halt frames stacked (the Supervisor sp 24, 36, ... below 0x03007FE0) are
  refused: the lower one cannot grow.
* **Anything else** in the old code's ranges, and a copy or decompression an
  older build parked mid-way (`halt_resume_charge` without
  `halt_resume_pop`, rev 4 on): refused by name ("saved inside a BIOS call
  by an older build", `srkIncompatible`). The old ranges hold undefined
  instructions now, so nothing runs there by accident.

`tests/roms/oldstate-*.state` are rev-12 states of `tests/roms/oldstate.s`
in each shape, with the 600 frames the build that wrote them ran next
(`.frames`); the test holds this build to them.

Within rev 13 the routines keep their addresses, so a call in progress in a
state from an earlier rev-13 build goes on where it was. RegisterRamReset
was rewritten (a five-word frame, a zero word, each clear a fill from it):
the earlier body stays in the image at its old address, 0x3278-0x3473,
reached only by such a state, which it finishes. ArcTan2 and SoundBias
changed in place, instruction for instruction.

**The in-flight section (GBA rev 9).** A frame boundary is an instruction
boundary, not a quiet one: an interrupt line already up with another check
still booked, a timer raise inside the synchroniser, a PPU-timed DMA's access
window open, the video-capture latch set, the page the CPU fetches from (the
prefetch logic reads it; it is not only the fetch cache's key), the DMA
stamps behind open bus and the prefetch hand-off, the frames a DMA backlog
already finished ahead of `step_frame`; also the CPU's refill flag and an HLE
CpuSet's preempted state, the count a timer's cold enable found and the reload
a write replaced, the immediate DMA channels' request cycles, and the delay
each PSG channel's pending step was armed with. Rev ≤ 8 dropped these or
kept whatever the machine held before the load, so a state loaded into a
running core and one loaded into a new core replayed differently
(the state soak, `rust/crates/dingbat-tests/src/bin/state_soak_test.rs`, found each). `GBA_SEC_INFLIGHT`, one fixed-length
section just before `GBA_SEC_END`, carries them, with the internal memory
control register (EWRAM wait states) and POSTFLG, the two registers a game
writes that no section had. Its layout is pinned by length in the compat
test; every cycle stamp in it is bounded like a scheduler event.

**The PSG section (GBA rev 10).** `GBA_SEC_PSG`, after the in-flight section
and last before `GBA_SEC_END`, carries what the shared PSG
(`common/psg*.rs`) keeps between register writes that no older section has a
field for: channel 1's shift-0 check (`s0_slow`, `s0_anchor`, `sweep_armed`
and a pending stop, which revs ≤ 9 packed into spare bits of the sweep fields
and rev 10 writes clear), the master-on stamp `PSG_POWER_ON_WINDOW` reads
(never carried before), and the channels' latched state -- the squares' duty
output, the envelopes' pending extra ticks, the noise divider's two stages and
the wave bank playing (rev ≤ 9 flipped SOUND3CNT_L's own bank bit). A rev ≤ 9
load decodes the spare bits as before, leaves no master-on
window, and takes each square's latch from its position. Deadlines are
distances from the payload's clock; the length is pinned in the compat test.

**The sound-FIFO hand-back word (GBA rev 11).** At the end of the DMA
section, one byte per sound channel (DMA1, DMA2): `DMA.fifo_chain`. A refill
request that lands in a burst's hand-back cycle takes the next burst's first
read there and holds the word in the channel's latch until the FIFO's next
request, whose burst writes it and reads three more
(`gba/apu/dma_channels.rs` FIFO_HANDBACK_CHAIN). A state can fall between the
two; rev ≤ 10 builds never held a word, so their states load with none held.
The first of the two bytes keeps `fifo_chain` in its low nibble (0..2); its
high nibble is `DMA.imm_blocked` (`gba/dma.rs` IMM_NEEDS_EDGE, 2026-10-16),
one bit per channel switched to immediate timing while enabled, with no
enable edge, which requests nothing until CNT_H disables or edge-enables it.
Builds before it wrote 0 there, so their states load with no channel blocked.

Three states stay refused: GBA rev ≤ 3 taken mid-IntrWait with the handler
running, GBA rev ≤ 12 taken inside a stub-BIOS routine other than IntrWait
and Halt (above), and sub-1 MiB GBA carts' states from before the ROM-buffer
resize (below).

## ROM identity

`gba_rom_checksum` (the header's identity) hashes `min(rom_size, 1 MiB)` of
the **file**, and `rom_size` holds a fixed tag, so the header alone cannot tell
apart two carts that share their first 1 MiB (a hack that changes only later
banks). Every GBA state therefore also carries the whole-ROM trailer
(`gba_whole_rom`: FNV-1a over the whole file and its length, hashed once at
load in the same pass as the 1 MiB one, from the file rather than the
cheat-patched buffer). A reader refuses a state whose trailer is not this
cart's; a state without one (any build before the trailer) is judged by the
header alone, so it still loads, in the hack too. The header is unchanged, so
older builds still load new states (and still cannot tell the hack apart).
GB never had the limit: its header hashes the whole file and carries its real
length, and it writes no trailer. The desktop names slot files by the
whole-ROM identity and reads the 1 MiB-named ones as a fallback
(`rust/crates/dingbat-desktop/src/persist.rs`).

The 1 MiB hash is of the **file** — never the
allocated buffer, whose length and padding changed when the buffer became
`next_pow2(file)` and silently re-identified every sub-1 MiB cart.
`gba_legacy_rom_checksums` recomputes the two superseded identities (the
`next_pow2` buffer and the earlier 32 MB open-bus one) as an accept-list, so
old states load and new ones carry the corrected identity. Downgrade is
one-way for sub-1 MiB carts. `GBA_STATE_ROM_TAG` is pinned to the old
`0x02000000` so `rom_size` keeps matching. An implemented-since mapper
changes `mbc_kind_tag` and refuses states of the broken emulation, which is
fine. `load_storage_state` / `load_mbc_state` refuse a backup of a different
length from the one the cart autodetects.

Netplay never puts a payload on the wire: `linkproto` exchanges inputs and
SIO words under `LINKPROTO_VERSION`, and its peer ROM check is a CRC-32 of
the file (`LinkHello.rom_crc`; web rollback has its own `rbHash`). None of
those is `gba_rom_checksum`.

## What is deliberately not in the payload

The MP2K sound-engine HLE (`rust/crates/dingbat-core/src/gba/mp2k.rs`) keeps no state in the
payload. Everything it holds is a shadow of the game's own driver state in
emulated RAM — the pass detector and the bus window it watches (reopened
by the next frame poll), each voice's read cursor and 64-sample
tap window, the quality tier's per-frame gain ramps, the echo ring, and the
frame FIFO that lands each pass at the hardware's latency — and a load rebuilds
it from that RAM (`mp2k_state_loaded`: every voice re-latches at the engine's
own cursor, the next lock write arms pass detection again, and
the first frame after the load starts the FIFO at its target level with
silence). Consequences a reader may notice: the first V-blank after a load
plays the hardware path or silence rather than the HLE's render, a note that
was mid-decay resumes at its next per-frame value (no ramp across the load),
and a state saved with the HLE off loads identically with it on. None of that
is a bug to chase, and none of it justifies a payload revision.

## Rules for changing the format

* **`EventType` is append-only.** `scheduler.save_to` writes `ord(ev.kind)`;
  inserting a kind mid-enum reinterprets every pending event in every state
  with no error. The test pins every ordinal at compile time; a reorder fails
  the build.
* Bump the owning core's payload revision, add a migration that defaults the
  new field to what the old build implicitly did, and keep every corpus entry
  (`tests/states/<rom>.v<N>.state`, real images from the committed test ROMs,
  generated by building the old tree with `git archive`) green. If a field
  genuinely cannot be reconstructed, refuse *that case* by name. Never delete
  a corpus entry to make the test pass.
* The header constants, trailer flags and `CoreKind` ordinals are pinned too.
  A trailer is only ever appended (a new flag bit, after the others) or
  lengthened (its `len` grows; readers use the prefix they know).
* `--mode=rollback`, `--mode=rollbacknet` and `--mode=speclink` drive
  `state_payload` / `apply_state_payload` thousands of times and assert
  bit-identical replay; run them after any reader/writer change.

## User-facing messages

`parse_state_payload` classifies each refusal (`StateRejectKind`, left in
`last_state_reject_kind`), and both frontends turn the kind into one
sentence: `state_reject_sentence` on desktop, `STATE_REJECT_COPY` in
`web/index.js` (via `wasm_state_error_kind`). A state from a newer payload
revision is `srkTooNew` and reads "made by a newer version of dingbat"
(update, or on the web reload), never "a different game": the revision is
checked before the ROM identity. Files are never deleted on a failed load;
keep that.
