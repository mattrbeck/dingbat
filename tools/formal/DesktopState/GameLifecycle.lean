-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models rust/crates/dingbat-desktop/src/app_load.rs: flush_saves load_rom reset_game current_rom_path state_file_path cheat_file_path save_state_slot load_state_slot delete_state_slot refresh_state_slots process_pending_saves process_pending_state
-- @models rust/crates/dingbat-desktop/src/pending.rs: take_step slot_save slot_delete states_due clear
-- @models rust/crates/dingbat-desktop/src/app_ui.rs: render_imgui
-- @models rust/crates/dingbat-desktop/src/app_input.rs: handle_input open_dropped
-- @models rust/crates/dingbat-desktop/src/app_netlink.rs: link_ready teardown_netlink linked_now link_cancel_setup link_auto_stop service_link_setup service_netlink render_netlink_linked render_link_network render_link_window update_link_auto
-- @models rust/crates/dingbat-desktop/src/app_fault.rs: caught save_writer guard_core core_fault
-- @models rust/crates/dingbat-desktop/src/main.rs: main on_open on_save on_load on_delete
-- @models rust/crates/dingbat-desktop/src/link_cable.rs: auto_start auto_stop start_host drop_pending cancel_setup begin_handshake poll_handshake service_setup update_auto teardown
-- @models rust/crates/dingbat-desktop/src/save_states_widget.rs: render_save_states_widget mark_stale
-- @models rust/crates/dingbat-desktop/src/game_load.rs: build_core flush_batteries zip_cache_dir extract_zip_rom
-- @models rust/crates/dingbat-desktop/src/persist.rs: state_file_name
-- @models rust/crates/dingbat-core/src/common/atomicfile.rs: write_save_file
-- @models rust/crates/dingbat-core/src/gba/gba.rs: new_storage handle_saves
-- @models rust/crates/dingbat-core/src/gba/storage.rs: write_save
-- @models rust/crates/dingbat-core/src/gba/savestate.rs: load_storage_state
-- @models rust/crates/dingbat-core/src/gb/gb.rs: mbc_save new_gb handle_saves
-- @models rust/crates/dingbat-core/src/gb/savestate.rs: load_mbc_state
-- @models rust/crates/dingbat-core/src/gb/mbc/mbc.rs: load_cartridge load_cartridge_bytes

/-
# The desktop game lifecycle: loading, switching, resetting and quitting

Two steps share one `body`. `step` (`fix = false`) is the Nim frontend at
a2e038f82, deleted since; it is kept as the record of the bugs this model
found there (the `bug_*` traces). `stepF` (`fix = true`) is the Rust desktop
app (`rust/crates/dingbat-desktop/src/`) at 7d69f19a, checked against it on
2026-12-15; the `regress_*` traces and `fixF_safe` are about it.

| Rust                                                       | what the model takes from it |
|------------------------------------------------------------|------------------------------|
| app_load.rs `load_rom`                                     | missing file and empty zip refused first; `flush_saves`; `claim_files`, `build_core`, `claim_states` (each may refuse: a notice, the old game runs on); `link_auto_stop`, `link_cancel_setup`, `teardown_netlink`, online `disconnect`; the pending saves written from the outgoing core (`process_pending_saves`: a Quick Save, and the window's Saves queued while a linked frame was parked, which never happens here); `flush_saves`; `commit`; the swap; rewind cleared; `cur_path`; recents; `paused` cleared, `pending.clear()`; `mark_stale` |
| `reset_game`                                               | `load_rom(cur_path)` |
| game_load.rs `extract_zip_rom`, `zip_cache_dir`            | one cache folder per zip: crc32 of its canonical path |
| `build_core`                                               | a `.gb` under 0x150 bytes or an empty file refused by length; a constructor's io error is a notice |
| `flush_saves` → `flush_batteries`                          | GB `mbc_save` and GBA `write_save`; both keep the RAM dirty on a failed write |
| gba.rs `new_storage`, mbc.rs `load_cartridge`              | `change_file_ext(rom, ".sav")`; GB pads a short file with $FF |
| gba.rs / gb.rs `handle_saves`                              | a battery write every 280896 / 70224 cycles (one frame) |
| atomicfile.rs `write_save_file` (app_fault.rs `save_writer`) | temp file, sync, rename: a write cut short leaves the last complete one |
| persist.rs `state_file_name`, `state_file_path`            | `states/<rom file name>-<identity>[.slotN].state` |
| `save_state_slot`, `load_state_slot` (refused while linked; clears rewind; thaws a GBA clock), `delete_state_slot`, `refresh_state_slots`, `process_pending_saves`, `process_pending_state`; pending.rs `Pending` | slots |
| gba `load_storage_state`, gb `load_mbc_state`              | a restored battery is marked dirty only if it differs |
| save_states_widget.rs `render_save_states_widget`, `mark_stale`; main.rs `on_open` / `on_save` / `on_load` / `on_delete` | the Save States window; `mark_stale` makes the next draw refill the grid before any button acts |
| app_ui.rs `render_imgui`                                   | File > Open ROM, Recent, Clear, Quick Save, Quick Load (off while linked), Save States, Exit; Emulation > Reset, Link Cable (a GB or GBA game) |
| app_input.rs `handle_input`, `open_dropped`                | Ctrl/Cmd + R, P, S, L (off while linked), Q; the rewind key; a dropped file; SDL quit |
| app_netlink.rs, link_cable.rs                              | `update_link_auto`/`update_auto` (auto-pair while This computer shows; closing the window cancels any setup), `service_link_setup`/`service_setup` (no GBA game: setup cancelled), `begin_handshake`, `poll_handshake` → `linked_now` (rewind cleared), `service_netlink` (read even while paused; BYE ends the link), `render_netlink_linked` (Disconnect), `render_link_network` (Host), `teardown` (BYE, the core back to the app) |
| app_fault.rs `caught`, `guard_core`, `core_fault`          | a core panic closes the game |
| main.rs `main`                                             | the loop (below); after it `link_auto_stop`, `link_cancel_setup`, `teardown_netlink`, online `quitting`, `guard_core(app, process_pending_saves)`, `flush_saves` |

## The main loop is a program counter

One `while app.running` iteration of `main` runs its phases in a fixed order
(`Phase`): `emu` (rewind pop, or one frame, or the netlink's frame; then
`service_netlink`), `pend` (`process_pending_state`), `input` (`handle_input`
drains every queued SDL event: any number of `drop`/`ctrl*`/`quit` events),
`link` (`update_link_auto` + `service_link_setup`), `present` (`render_imgui`:
menu clicks and widget callbacks, any number), `tail` (the idle wait, which
may run `handle_input` again, then the loop test). An event is accepted only
in its phase (`accepts`); in `stepF` the idle wait's input events are also
accepted in `tail`, and `peerGone` (`service_netlink` after the frame) in
`pend`. `rmFile` (the file system) may act at any time. Nothing is
concurrent: the desktop is single-threaded and synchronous, so these phase
boundaries are the only interleaving points.

## Abstractions, and why they do not affect the stated properties

* **Files.** A fixed universe of paths (`Path`) chosen to exhibit every
  identity the code derives from a path: two games in one folder; a game with
  the same stem and another extension (`/r/P.gb`, `/r/P.gbc`); a game with the
  same file name in another folder (`/s/A.gba`); a zero-byte `.gb`; a GBA game
  in a folder dingbat cannot write; one zip reached by a relative and by an
  absolute path (the CLI takes paths as typed; drag-and-drop and the file
  explorer give absolute ones); a zip with no ROM. `savKey`, `stKeyX` and
  `extractX` compute what `new_storage`/`load_cartridge`, `state_file_name`
  and `extract_zip_rom` compute for those paths (`fix = false`: what the old
  code computed). The `.cht` sidecar (`cheat_file_path`) uses the same stem
  as the `.sav`, so everything said about `savKey` holds for cheats too.
  Slot files of older builds (`state_read_path`) are `SavePersistence`'s.
* **Battery bytes** are a `Sav` = (the game whose code produced them, a
  fresh version number). A core's cart RAM (`Storage.memory` /
  `Mbc.ram`) and dirty flag (`Storage.dirty` / `Mbc.ram_dirty`) are
  `Core.ram`/`Core.dirty`.
* **A frame** (`frame due early late`): `due` is the audio/pacing gate (or,
  while rewinding, the 33 ms pop cadence; in `stepF`, while paused and
  unlinked, a frame advance); the running cart may write its battery before
  this frame's `Saves` event (`early`, flushed by it) and/or after it (`late`,
  left dirty until the next frame's). `Saves` recurs every 280896 (GBA) /
  70224 (GB) cycles, one frame, so a write is on disk within one frame of
  emulation, but not before the core is dropped. Timing and audio are not
  modelled. The rewind setting is taken as on (off, nothing is pushed).
* **Save states** carry (the ROM identity, the cart RAM). The core's header
  check (`StateRejectKind::WrongRom`) refuses a state of another ROM; that is
  `loadSlotX`'s game test. Two slots stand for the nine.
* **The link** is `idle` / `setup auto` (listening, connecting or in the
  handshake; auto-pair or manual) / `linked`. In the Rust a handshake or link
  owns the app's GBA core (`link.pending`, `netlink.core`; `gba_emu!` finds
  it there) and `teardown`/`drop_pending` hand it back to `app.gba_emu`; so
  `cur` is the app's core wherever it is held. `orphan` is the old code's
  netlink still driving a core after `load_rom` replaced the app's; the Rust
  ends the link before any swap. Sockets, the handshake, rollback and the
  bounded lead are `NetLink`'s; here only which core the link drives matters.
  The Link Cable window's tabs are not modelled: `linkOpen` opens it on This
  computer (auto-pair), `linkHost` is Over the network's Host.
* **Faults.** An uncaught Nim exception or a nil dereference ended the old
  process: `crash` (pc `done`); whatever dirty battery the live cores held is
  gone (`lost`). The old code's three crash sites in these paths were the
  IndexDefect from a short `.gb`, the IOError from `write_save` into a
  read-only folder and the SIGSEGV of `finish_link` with no GBA core. The
  Rust has none of them (`build_core` refuses the short file; `write_save`
  and `mbc_save` keep the RAM dirty on an error; `begin_handshake` and
  `service_setup` refuse without a GBA core). A panic in a core's work (the
  frame, `service_netlink`, `process_pending_state`, `handle_input`, each
  under `caught`/`guard_core`) is `fault torn` in `stepF`: `core_fault`
  flushes the battery (unless the panic came inside that write, `torn`: the
  file stays its last complete write and that write is gone, `faultLost`),
  ends the link, and closes the game; the app runs on. That holds in the
  `desktop` profile packaging ships (`panic = "unwind"`); every other profile
  aborts. A panic outside those guards (`render_imgui`'s menu loads, the link
  phase) ends the app and is not modelled; `load_rom` flushes before it
  builds the new core, so a panic in a constructor called from the menu loses
  no battery write.
* **Not modelled:** GL, window size, lcd_resp, input log, audio, debug
  windows, the cheats widget's edit buffers, fast-forward/turbo/channel masks,
  the DS core, the online link (`online_link.rs`: `load_rom`,
  `core_fault` and quit end it as they end the cable), the game locks
  (`claim_files`/`claim_states` refuse at the same point and with the same
  outcome as `build_core`; whether they do depends on another process:
  `SavePersistence`). `load_rom` clears a Frame Advance request with the
  rest (`pending.clear()`). Config file writes other than `recents` are `Settings`'.
* `lost`, `faultLost`, `unseenDelete`, `pendFor`, `Core.id` and `hist`'s tag
  are ghosts. `curPath` is a ghost in `step` (the path of the last successful
  load) and `app.cur_path` in `stepF`.

## Checked again against 25fa12b58 (2026-12-16, the Rust cleanup)

No state, event or step changed. `extract_zip_rom` no longer adopts an
older build's zip cache folder (farmhash of the path as given): the model's
`fix` side never had that folder in play (`zcCan` only), and a `.sav` left
in such a folder is no longer read. `build_core` can freeze a GB cartridge
clock (`gb_rtc_frozen_at`, online play only; `load_rom` passes none), and
`load_cartridge_bytes` stamps a new HuC3 clock with the host's time:
clocks are not modelled. After a load `load_state_slot` thaws a GBA clock
the state froze (one kept from an online session; not while recording an
input log): the battery and the rewind ring go as before. `main` reads its options through
dingbat-util's `Opts`, the same forms.

## Checked again against 879966bdb (2026-12-16)

No state, event or step changed. The pending flags are one `Pending`
(pending.rs). `process_pending_state` is `process_pending_saves` (the Quick
Save, then any Saves the window queued) and then the Quick Load, run when
`states_due`: something is pending and the linked core is not parked inside
a frame. This machine's frames are never parked, so the window's Save
(`on_save` → `Pending::slot_save`) writes at once, as `ssSave` does, and the
queue stays empty (`SavePersistence` models it). `load_rom` writes the
pending saves of the outgoing game the same way and clears the rest, Frame
Advance's request too; `core_fault` clears them (`pending.clear()`), as it
did. A paused frame runs only when asked for and unlinked
(`pending.take_step`), as `frameX` already had it.

## Checked again against 198ef2dae (2026-12-16)

`Pending::slot_delete(0)` also clears `save`: the window's Delete of the
Quick slot drops a Quick Save still waiting (`unsave`, in `ssDelete` of
`stepF`). Here that is a Ctrl+S earlier in the same iteration
(`bug_quick_slot_delete_undone` on the old step, which the Rust shared;
`regress_quick_slot_delete_undone`). `Keep` and `fixF_safe` hold as before.

## Checked again against 017af9e56 (2026-12-16)

`main` now runs `guard_core(app, process_pending_saves)` after its loop's
teardown, before `flush_saves`: `exitX true` writes a pending Quick Save
(`savePendingF`, as `load_rom` does; `regress_quick_save_lost_at_quit`).
A panic there is `core_fault`'s; at quit it is not modelled. `on_delete`
first drops a Save the window queued for the slot (`Pending::slot_delete`);
the queue stays empty here, so `ssDelete` is unchanged. A queued Save that
fails sets the state notice; notices are not modelled here.

## Contents

* `stepX fix`: `step := stepX false` is the old code; `stepF := stepX true`
  is the Rust.
* Kept by both, for every reachable state: `pend_current` (a pending Quick
  Save/Load always acts on the game it was asked of), `hist_current` (rewind
  never applies another game's snapshot), `reset_target` (while a game runs,
  `recents[0]` is its path, or recents is empty), `failed_lookup_keeps_game`
  (a missing file or a zip without a ROM changes nothing), `reset_restarts`
  (old code, unlinked: Reset puts a fresh core of the same game in).
* Counterexamples against the old code (all by `decide`):
  `bug_gba_switch_drops_dirty_battery`, `bug_gba_quit_drops_dirty_battery`,
  `bug_gba_paused_state_load_not_persisted` (with `gb_same_trace_persists`),
  `bug_empty_gb_crashes`, `bug_readonly_gba_crashes`,
  `bug_reset_while_linked_runs_outgoing_core`, `bug_gb_switch_keeps_link`,
  `bug_link_setup_crash_after_gb_switch`, `bug_quit_leaves_link_up`,
  `bug_save_states_grid_stale_delete`,
  `bug_reset_after_clear_is_noop`, `bug_quick_save_dropped_by_switch`,
  `bug_quick_save_lost_at_quit`, `bug_quick_slot_delete_undone`, and the
  identity ones `bug_battery_shared_by_stem`, `bug_state_slot_shared_by_file_name`,
  `bug_zip_identity_split`.
* The Rust: `fixF_safe` (no crash, no lost battery, the link never drives a
  core that is not the app's, the grid always shows the running game's slots,
  no unseen delete) for every state `stepF` reaches, `resetF_restarts`, a
  `regress_*` for each counterexample but the shared stem
  (`battery_shared_by_stem_kept`: still so, as in every emulator), and
  `fault_keeps_save` / `fault_in_write_keeps_last_write` for `core_fault`.
* `Keep` is proved for both steps at once (`keep_stepX fix`).
-/

namespace DesktopState.GameLifecycle

set_option maxRecDepth 100000

/-! ## Files and the identities derived from them -/

/-- ROM contents: what a save state's header checks (`state_rom_identity`). -/
inductive Game | A | B | C | P1 | P2 | X | R | Z
  deriving DecidableEq, Repr

inductive Sys | gba | gb
  deriving DecidableEq, Repr

/-- The paths the model's user can hand to `load_rom`. -/
inductive Path
  | aGba   -- /r/A.gba            game A
  | bGba   -- /r/B.gba            game B
  | cGb    -- /r/C.gb             game C
  | pGb    -- /r/P.gb             game P1
  | pGbc   -- /r/P.gbc            game P2 (another game with the same stem)
  | xGba   -- /s/A.gba            game X (same file name as /r/A.gba, other folder)
  | eGb    -- /r/E.gb             a .gb too short for a cartridge header (< 0x150 bytes)
  | roGba  -- /ro/R.gba           game R, in a folder dingbat cannot write
  | zRel   -- z.zip               /r/z.zip as typed on the CLI from /r (holds Z.gba)
  | zAbs   -- /r/z.zip            the same zip, dragged or picked in the explorer
  | zNone  -- /r/n.zip            a zip with no .gba/.gb/.gbc entry
  | zcRel  -- config_dir/zip-cache/z-<hash("z.zip")>/Z.gba      (the old code's)
  | zcAbs  -- config_dir/zip-cache/z-<hash("/r/z.zip")>/Z.gba   (the old code's)
  | zcCan  -- config_dir/zip-cache/z-<crc32("/r/z.zip")>/Z.gba  (`zip_cache_dir`)
  deriving DecidableEq, Repr

def Path.isZip : Path → Bool
  | .zRel | .zAbs | .zNone => true
  | _ => false

/-- Where a zip's ROM is extracted; none when it holds no ROM. The old code
keyed the cache folder by a hash of the zip path as given; `zip_cache_dir`
keys it by crc32 of the canonical path, one folder however the zip is
named (an older build's folder is no longer adopted, since 6798c597). -/
def extractX (fix : Bool) : Path → Option Path
  | .zRel => some (if fix then .zcCan else .zcRel)
  | .zAbs => some (if fix then .zcCan else .zcAbs)
  | _ => none

/-- `load_rom`: the file the core is built from. -/
def romOfX (fix : Bool) (p : Path) : Option Path := if p.isZip then extractX fix p else some p

/-- `.gb`/`.gbc` build a GB core, anything else a GBA core (`is_gb_rom`,
`GB_ROM_EXTS`, which also has `.cgb`/`.sgb`; no path here has either). -/
def sysOf : Path → Sys
  | .cGb | .pGb | .pGbc | .eGb => .gb
  | _ => .gba

/-- The game in a ROM file; `none`: not a game. The old code's constructor
raised on it (`eGb`: `load_cartridge` read `rom[0x0147]` past the end of a
short file, an IndexDefect nothing caught); `build_core` refuses it by
length. -/
def gameOf : Path → Option Game
  | .aGba => some .A
  | .bGba => some .B
  | .cGb => some .C
  | .pGb => some .P1
  | .pGbc => some .P2
  | .xGba => some .X
  | .roGba => some .R
  | .zcRel | .zcAbs | .zcCan => some .Z
  | _ => none

/-- Battery file names: `change_file_ext(rom_path, ".sav")` (`new_storage`,
`load_cartridge`); the old code's were the same for these paths. -/
inductive SavKey | rA | rB | rC | rP | sA | rE | roR | zcRel | zcAbs | zcCan | other
  deriving DecidableEq, Repr

def savKey : Path → SavKey
  | .aGba => .rA
  | .bGba => .rB
  | .cGb => .rC
  | .pGb | .pGbc => .rP          -- /r/P.sav for both
  | .xGba => .sA
  | .eGb => .rE
  | .roGba => .roR
  | .zcRel => .zcRel
  | .zcAbs => .zcAbs
  | .zcCan => .zcCan
  | _ => .other

/-- Whether writing that battery file succeeds. -/
def writable : SavKey → Bool
  | .roR => false
  | _ => true

/-- State file names. The old code's: `config_dir/states/<rom file
name>[.slotN].state`, no folder, so `/r/A.gba` and `/s/A.gba` shared one. -/
inductive StKey | aGba | bGba | cGb | pGb | pGbc | eGb | rGba | zGba | xGba | other
  deriving DecidableEq, Repr

def stateKey : Path → StKey
  | .aGba | .xGba => .aGba       -- both are "A.gba"
  | .bGba => .bGba
  | .cGb => .cGb
  | .pGb => .pGb
  | .pGbc => .pGbc
  | .eGb => .eGb
  | .roGba => .rGba
  | .zcRel | .zcAbs | .zcCan => .zGba     -- the zip entry's own name
  | _ => .other

/-- `state_file_name`: `<rom file name>-<identity>[.slotN].state`. Of these
paths only `/r/A.gba` and `/s/A.gba` share a file name; their identities
differ. -/
def stKeyX (fix : Bool) (p : Path) : StKey :=
  if fix && p == .xGba then .xGba else stateKey p

inductive Slot | q | s1     -- slot 0 (Quick) and one numbered slot
  deriving DecidableEq, Repr

/-! ## State -/

structure Sav where
  owner : Game
  ver : Nat
  deriving DecidableEq, Repr

/-- A save state file: the ROM it was made in and the cart RAM inside it. -/
structure Snap where
  game : Game
  ram : Option Sav
  deriving DecidableEq, Repr

/-- A core (`Gba` / `Gb`). -/
structure Core where
  id : Nat           -- ghost: which `build_core` built it
  rom : Path         -- rom_path (for a zip: the extracted file)
  game : Game
  sys : Sys
  ram : Option Sav   -- Storage.memory / Mbc.ram (with RTC trailer)
  dirty : Bool       -- Storage.dirty / Mbc.ram_dirty
  deriving DecidableEq, Repr

inductive Link
  | idle                  -- link.setup = lsNone, netlink = None
  | setup (auto : Bool)   -- lsListening / lsConnecting / lsHandshake; auto = link.auto
  | linked                -- app.netlink is Some
  deriving DecidableEq, Repr

inductive Phase | emu | pend | input | link | present | tail | done
  deriving DecidableEq, Repr

structure St where
  pc : Phase               -- where the main loop is
  running : Bool           -- app.running
  crashed : Bool           -- the process ended on an error
  cur : Option Core        -- the app's core: gba_emu!(app) / gb_emu!(app)
  orphan : Option Core     -- old code: netlink.gba when it was no longer the app's core
  link : Link              -- app.link.setup / app.link.auto / app.netlink
  linkWin : Bool           -- app.link_window
  paused : Bool            -- app.paused
  pendSave : Bool          -- app.pending_save
  pendLoad : Bool          -- app.pending_load
  pendFor : Option Nat     -- ghost: the core current when a pending flag was set
  rewinding : Bool         -- app.rewinding
  hist : Option (Nat × Option Sav) -- app.rewind: (ghost: core id of the snapshots, cart RAM in the newest)
  ssWin : Bool             -- app.save_states.window
  ssShows : Option StKey   -- ghost: whose files the grid was last filled from
  ssUsed : Slot → Bool     -- app.save_states.slots[i].used, as last filled
  recents : List Path      -- app.cfg.recents (saved by save_config)
  curPath : Option Path    -- ghost in `step`; app.cur_path in `stepF`
  sav : SavKey → Option Sav            -- battery files on disk
  states : StKey → Slot → Option Snap  -- state files on disk
  present : Path → Bool    -- file_exists
  clock : Nat              -- source of fresh battery versions
  nextId : Nat             -- ghost: next core id
  lost : Bool              -- ghost: a dirty battery (writable file) was dropped unwritten
  faultLost : Bool         -- ghost: a core panic inside a battery write dropped that write
  unseenDelete : Bool      -- ghost: Delete removed a state file the grid did not show

/-- Start-up with the recents list `rs` read from the config file (any list,
including entries for files that no longer exist). -/
def initR (rs : List Path) : St where
  pc := .emu
  running := true
  crashed := false
  cur := none
  orphan := none
  link := .idle
  linkWin := false
  paused := false
  pendSave := false
  pendLoad := false
  pendFor := none
  rewinding := false
  hist := none
  ssWin := false
  ssShows := none
  ssUsed := fun _ => false
  recents := rs
  curPath := none
  sav := fun _ => none
  states := fun _ _ => none
  present := fun p => match p with
    | .zcRel | .zcAbs | .zcCan => false
    | _ => true
  clock := 0
  nextId := 1
  lost := false
  faultLost := false
  unseenDelete := false

def init : St := initR []

inductive Ev
  -- phase `emu` (main: the frame under `caught`, then service_netlink)
  | frame (due early late : Bool)
  | peerGone            -- step_frame_for's error, or the peer's BYE (service_netlink)
  -- phase `pend`
  | pend                -- process_pending_state
  -- phase `input`: SDL events drained by handle_input
  | drop (p : Path)     -- SDL_EVENT_DROP_FILE (open_dropped); also the CLI load
  | ctrlR | ctrlP | ctrlS | ctrlL
  | quit                -- Ctrl/Cmd+Q or SDL_EVENT_QUIT (window close)
  | rewindKey (held : Bool)
  | endInput
  -- phase `link`
  | service (peer : Bool) -- update_link_auto + service_link_setup; peer: a peer answers
  -- phase `present`: ImGui clicks inside render_imgui
  | recent (i : Nat) | openFile (p : Path) | clear | reset | exit
  | quickSave | quickLoad
  | ssOpen | ssClose | ssSave (i : Slot) | ssDelete (i : Slot) | ssLoad (i : Slot)
  | linkOpen | linkHost | linkClose | disconnect
  | endPresent
  -- phase `tail`
  | loopTop
  -- a panic in a core's work (`caught` / `guard_core`): phases emu, pend,
  -- input and tail (`accepts`); torn: inside a battery write
  | fault (torn : Bool)
  -- the environment, at any time
  | rmFile (p : Path)
  deriving DecidableEq, Repr

def Ev.phase : Ev → Option Phase
  | .frame .. | .peerGone => some .emu
  | .pend => some .pend
  | .drop _ | .ctrlR | .ctrlP | .ctrlS | .ctrlL | .quit | .rewindKey _ | .endInput => some .input
  | .service _ => some .link
  | .loopTop => some .tail
  | .rmFile _ | .fault _ => none
  | _ => some .present

/-- Whether the loop at `pc` takes `e`. `stepF` also takes the idle wait's
`handle_input` (input events but `endInput`) in `tail`, and
`service_netlink`'s BYE after the frame (`peerGone` in `pend`). -/
def accepts (fix : Bool) (pc : Phase) : Ev → Bool
  | .fault _ => pc == .emu || pc == .pend || pc == .input || pc == .tail
  | e => match e.phase with
    | none => true
    | some ph => ph == pc ||
        (fix && ((ph == .input && e != .endInput && pc == .tail) || (e == .peerGone && pc == .pend)))

/-! ## Helpers -/

def upd {α β : Type} [DecidableEq α] (f : α → β) (a : α) (v : β) : α → β :=
  fun x => if x = a then v else f x

def updSt (f : StKey → Slot → Option Snap) (k : StKey) (i : Slot) (v : Option Snap) :
    StKey → Slot → Option Snap :=
  fun k' i' => if k' = k ∧ i' = i then v else f k' i'

/-- `load_rom`: the path to the front, duplicates out, at most 8. -/
def addRecent (p : Path) (rs : List Path) : List Path := (p :: rs.erase p).take 8

/-- The cart writes its battery RAM. -/
def write (c : Core) (v : Nat) : Core := { c with ram := some ⟨c.game, v⟩, dirty := true }

/-- A dirty core whose battery could have been written. -/
def dirtyW : Option Core → Bool
  | some c => c.dirty && writable (savKey c.rom)
  | none => false

/-- One battery flush: GBA `handle_saves` → `write_save`, GB `handle_saves` →
`mbc_save`. Returns the files, the core, and whether it raised. Both Rust
writers keep the RAM dirty on an error (`save_error`, the battery notice):
`flushX true`. The old GB writer caught the error too; the old GBA one let it
escape `main`. -/
def flushX (fix : Bool) (sv : SavKey → Option Sav) (c : Core) :
    (SavKey → Option Sav) × Core × Bool :=
  if c.dirty then
    if writable (savKey c.rom) then (upd sv (savKey c.rom) c.ram, { c with dirty := false }, false)
    else (sv, c, !fix && c.sys == .gba)
  else (sv, c, false)

/-- The process dies: nothing more runs; dirty battery RAM is gone. -/
def crash (s : St) : St :=
  { s with crashed := true, pc := .done, lost := s.lost || dirtyW s.cur || dirtyW s.orphan }

/-- One `run_until_frame` of `c` (see the header). -/
def runFrame (fix : Bool) (s : St) (c : Core) (early late : Bool) : St × Core × Bool :=
  let c1 := if early then write c s.clock else c
  let r := flushX fix s.sav c1
  let c3 := if late && !r.2.2 then write r.2.1 (s.clock + 1) else r.2.1
  ({ s with sav := r.1, clock := s.clock + 2 }, c3, r.2.2)

/-- `flush_saves` → `flush_batteries` flushes whichever core is loaded. The
old code's `flush_gb_save` flushed the GB core only. -/
def flushCur (fix : Bool) (s : St) : St :=
  match s.cur with
  | some c =>
    if fix || c.sys == .gb then
      let r := flushX true s.sav c
      { s with sav := r.1, cur := some r.2.1 }
    else s
  | none => s

/-- The swap replaces the app's core. The outgoing core is released, unless
the old code's netlink still held it: then it lived on as the core the link
drove. -/
def dropCur (s : St) : St :=
  match s.cur with
  | none => s
  | some o =>
    if s.link == .linked && s.orphan.isNone then { s with orphan := some o }
    else { s with lost := s.lost || dirtyW (some o) }

/-- `teardown_netlink` with `link_auto_stop`/`link_cancel_setup`: the link is
gone (the core back in the app's slot), and with the old code's netlink its
reference to a core. -/
def teardown (s : St) : St :=
  { s with link := .idle, orphan := none, lost := s.lost || dirtyW s.orphan }

/-- Closing the Link Cable window ends any setup (`update_auto`); a link
that is up stays. -/
def closeSetup : Link → Link
  | .setup _ => .idle
  | l => l

/-- Host game shows in the Rust only with no setup in progress (the old code:
anything but a link). -/
def hostOk (fix : Bool) : Link → Bool
  | .idle => true
  | .setup _ => !fix
  | .linked => false

def snapOf (c : Core) : Snap := ⟨c.game, c.ram⟩

/-- `refresh_state_slots` (`on_open`) for the running game. -/
def refreshX (fix : Bool) (s : St) : St :=
  match s.cur with
  | some c =>
    let k := stKeyX fix c.rom
    { s with ssShows := some k, ssUsed := fun i => (s.states k i).isSome }
  | none => { s with ssShows := none, ssUsed := fun _ => false }

/-- A restored battery (a state load or a rewind pop). The Rust marks it
dirty only if it differs (`load_storage_state`, `load_mbc_state`); the old
code always did. -/
def restored (fix : Bool) (c : Core) (r : Option Sav) : Core :=
  { c with ram := r, dirty := if fix then c.dirty || r != c.ram else true }

/-- `load_state_slot`: refused while linked (Rust); the core refuses another
ROM's state (`WrongRom`) and a missing file; a load clears rewind (Rust). -/
def loadSlotX (fix : Bool) (s : St) (c : Core) (i : Slot) : St :=
  if fix && s.link == .linked then s
  else match s.states (stKeyX fix c.rom) i with
  | some sn =>
    if sn.game = c.game then
      { s with cur := some (restored fix c sn.ram), hist := if fix then none else s.hist }
    else s
  | none => s

/-- `save_state_slot`. -/
def saveSlotX (fix : Bool) (s : St) (c : Core) (i : Slot) : St :=
  { s with states := updSt s.states (stKeyX fix c.rom) i (some (snapOf c)) }

/-- The Save States window's Delete of slot `i`: the Rust drops a Quick Save
still waiting when `i` is the Quick slot (`Pending::slot_delete`, since
198ef2dae). -/
def unsave (fix : Bool) (i : Slot) (b : Bool) : Bool := if fix && i == .q then false else b

/-- `process_pending_state`: Quick Save, then Quick Load, slot 0. -/
def processPendingX (fix : Bool) (s : St) : St :=
  match s.cur with
  | none => s
  | some c =>
    let s1 := if s.pendSave then saveSlotX fix s c .q else s
    let s2 := if s.pendLoad then loadSlotX fix s1 c .q else s1
    { s2 with pendSave := false, pendLoad := false, pendFor := none }

/-- `load_rom` saves a pending Quick Save from the outgoing core, which is at
a frame boundary wherever `load_rom` runs (phases input and present). -/
def savePendingF (s : St) : St :=
  if s.pendSave then
    match s.cur with
    | some c => saveSlotX true s c .q
    | none => s
  else s

/-- The new core is in. -/
def swapIn (s : St) (p r : Path) (g : Game) : St :=
  let c : Core := { id := s.nextId, rom := r, game := g, sys := sysOf r,
                    ram := s.sav (savKey r), dirty := false }
  { s with cur := some c, nextId := s.nextId + 1, hist := none, rewinding := false,
           paused := false, pendSave := false, pendLoad := false, pendFor := none,
           recents := addRecent p s.recents, curPath := some p }

/-- `load_rom(p)`. The Rust: flush whichever core is loaded (before the new
core reads the `.sav`), build and check the new core (`build_core`);
refused, the old game keeps running. Only then end the link, save a pending
Quick Save, flush again (`teardown_netlink` finishes a frame the link left
torn; this machine's frames never are, so the new core's `.sav` read is the
same either side of it), swap, and `mark_stale` (the grid is refilled before
any button acts). The old code flushed only a GB core, raised on a bad file
after that, and kept the link. -/
def loadRomX (fix : Bool) (s : St) (p : Path) : St :=
  if s.present p = false then s                                    -- "isn't there any more"
  else match romOfX fix p with
  | none => s                                                      -- "No ... ROM could be read"
  | some r =>
    let s1 := { s with present := upd s.present r true }           -- extraction wrote r
    if fix then
      let s2 := flushCur true s1
      match gameOf r with
      | none => s2                                                 -- build_core refuses: notice
      | some g => refreshX true (swapIn (dropCur (flushCur true (savePendingF (teardown s2)))) p r g)
    else
      let s2 := flushCur false s1
      match gameOf r with
      | none => crash s2                                           -- old: new_gb raised
      | some g => swapIn (dropCur s2) p r g

/-- A peer's HELLO is in (`poll_handshake` → `linked_now`, which clears
rewind). The handshake owns `app.gba_emu`: with no GBA core the Rust never
gets here (`begin_handshake` and `service_setup` refuse); the old code's
`new_net_core` dereferenced the missing core. -/
def finishLinkX (fix : Bool) (s : St) : St :=
  if isGbaOf s.cur then { s with link := .linked, hist := none, rewinding := false }
  else if fix then { s with link := .idle } else crash s
where
  isGbaOf : Option Core → Bool
    | some c => c.sys == .gba
    | none => false

/-- `core_fault`: flush the battery unless the panic came inside that write,
end the link, close the game. -/
def coreFault (torn : Bool) (s : St) : St :=
  let s1 := if torn then { s with faultLost := s.faultLost || dirtyW s.cur } else flushCur true s
  let s2 := teardown s1
  refreshX true { s2 with cur := none, hist := none, rewinding := false, paused := false,
                          pendSave := false, pendLoad := false, pendFor := none, curPath := none }

/-- Reset: `reset_game` loads `app.cur_path`; the old code loaded
`recents[0]`. -/
def resetX (fix : Bool) (s : St) : St :=
  if fix then
    match s.curPath with
    | some p => loadRomX true s p
    | none => s
  else
    match s.recents with
    | p :: _ => loadRomX false s p
    | [] => s

/-- The frame phase of `main`: rewind pop, else a frame of the app's core, or,
linked with a GBA core loaded, of the netlink's core; then the rewind push
(not while linked). Paused, no frame; in `stepF`, unlinked, a due frame is a
frame advance (`pending.take_step`, refused while linked). -/
def frameX (fix : Bool) (s : St) (due early late : Bool) : St :=
  let s0 := { s with pc := .pend }
  if !due then s0
  else if s.rewinding && s.cur.isSome && s.link != .linked then
    match s.cur, s.hist with
    | some c, some (_, r) => { s0 with cur := some (restored fix c r) }
    | _, _ => s0
  else if s.paused && !(fix && s.link != .linked) then s0
  else match s.cur with
    | none => s0
    | some c =>
      if c.sys == .gba && s.link == .linked then
        match s.orphan with
        | some o =>
          let r := runFrame fix s0 o early late
          if r.2.2 then crash { r.1 with orphan := some r.2.1 } else { r.1 with orphan := some r.2.1 }
        | none =>
          let r := runFrame fix s0 c early late
          if r.2.2 then crash { r.1 with cur := some r.2.1 } else { r.1 with cur := some r.2.1 }
      else
        let r := runFrame fix s0 c early late
        if r.2.2 then crash { r.1 with cur := some r.2.1 }
        else { r.1 with cur := some r.2.1,
                        hist := if s.link == .linked then s.hist else some (c.id, r.2.1.ram) }

/-- After the loop: the Rust ends the link (the peer hears BYE), writes a
pending Quick Save (`guard_core(app, process_pending_saves)`, since
017af9e56) and runs `flush_saves`; the old code ran only `flush_gb_save`. -/
def exitX (fix : Bool) (s : St) : St :=
  let s1 := flushCur fix (if fix then savePendingF (teardown s) else s)
  { s1 with pc := .done, lost := s1.lost || dirtyW s1.cur || dirtyW s1.orphan }

def isGba (s : St) : Bool :=
  match s.cur with
  | some c => c.sys == .gba
  | none => false

def body (fix : Bool) (s : St) : Ev → St
  | .frame due early late => frameX fix s due early late
  | .peerGone =>                                                   -- service_netlink, step_frame_for
    if fix then
      if s.link == .linked then { teardown s with pc := .pend } else s
    else if s.link == .linked && isGba s && !s.paused then { teardown s with pc := .pend } else s
  | .pend =>                                                       -- process_pending_state
    let s := { s with pc := .input }
    if (s.pendSave || s.pendLoad) && s.cur.isSome then processPendingX fix s else s
  | .fault torn => if fix then coreFault torn s else crash s       -- core_fault
  | .drop p => loadRomX fix s p                                    -- open_dropped
  | .ctrlR => resetX fix s                                         -- handle_input: reset_game
  | .ctrlP => { s with paused := !s.paused }
  | .ctrlS =>
    match s.cur with
    | some c => { s with pendSave := true, pendFor := some c.id }
    | none => s
  | .ctrlL =>                                                      -- off while linked
    match s.cur with
    | some c => if s.link != .linked then { s with pendLoad := true, pendFor := some c.id } else s
    | none => s
  | .quit => { s with running := false }
  | .rewindKey b =>                                                -- off while linked
    { s with rewinding := b && s.cur.isSome && s.link != .linked }
  | .endInput => { s with pc := .link }
  | .service peer =>                                               -- service_link_setup
    let s := { s with pc := .present }
    match s.link with
    | .setup _ =>
      if fix && !isGba s then { s with link := .idle }             -- setup outlived its GBA game
      else if peer then finishLinkX fix s else s
    | _ => s
  | .recent i =>                                                   -- File > Recent
    match s.recents[i]? with
    | some p => loadRomX fix s p
    | none => s
  | .openFile p => loadRomX fix s p                                -- the file explorer's pick
  | .clear => { s with recents := [] }                             -- File > Recent > Clear
  | .reset => resetX fix s                                         -- Emulation > Reset
  | .exit => { s with running := false }                           -- File > Exit
  | .quickSave =>
    match s.cur with
    | some c => { s with pendSave := true, pendFor := some c.id }
    | none => s
  | .quickLoad =>                                                  -- off while linked (Rust)
    match s.cur with
    | some c =>
      if fix && s.link == .linked then s else { s with pendLoad := true, pendFor := some c.id }
    | none => s
  | .ssOpen => if s.cur.isSome then refreshX fix { s with ssWin := true } else s -- on_open
  | .ssClose => { s with ssWin := false }
  | .ssSave i =>                                                   -- on_save, then on_open
    match s.cur with
    | some c => if s.ssWin then refreshX fix (saveSlotX fix s c i) else s
    | none => s
  | .ssDelete i =>                                                 -- on_delete, then on_open
    match s.cur with
    | some c =>
      if s.ssWin && s.ssUsed i then
        let k := stKeyX fix c.rom
        let unseen := s.ssShows != some k && (s.states k i).isSome
        -- the Rust (198ef2dae): `slot_delete` of the Quick slot drops a waiting Quick Save
        refreshX fix { s with states := updSt s.states k i none, unseenDelete := s.unseenDelete || unseen,
                              pendSave := unsave fix i s.pendSave }
      else s
    | none => s
  | .ssLoad i =>                                                   -- on_load
    match s.cur with
    | some c => if s.ssWin && s.ssUsed i then loadSlotX fix s c i else s
    | none => s
  | .linkOpen =>                                                   -- Emulation > Link Cable...
    if fix then
      if s.cur.isSome then
        if s.linkWin then { s with linkWin := false, link := closeSetup s.link }
        else { s with linkWin := true, link := if s.link == .idle && isGba s then .setup true else s.link }
      else s
    else if isGba s then
      if s.linkWin then
        { s with linkWin := false, link := if s.link == .setup true then .idle else s.link }
      else
        { s with linkWin := true, link := if s.link == .idle then .setup true else s.link }
    else s
  | .linkHost =>                                                   -- Host game (link_ready)
    if s.linkWin && isGba s && hostOk fix s.link then
      { s with link := .setup false }
    else s
  | .linkClose =>                                                  -- the window's close box
    { s with linkWin := false,
             link := if fix then closeSetup s.link else if s.link == .setup true then .idle else s.link }
  | .disconnect =>                                                 -- render_netlink_linked
    if s.linkWin && s.link == .linked then teardown s else s
  | .endPresent => { s with pc := .tail }
  | .loopTop => if s.running then { s with pc := .emu } else exitX fix s
  | .rmFile p => { s with present := upd s.present p false }

def stepX (fix : Bool) (s : St) (e : Ev) : St :=
  if accepts fix s.pc e then body fix s e else s

/-- The old code. -/
def step : St → Ev → St := stepX false
/-- The Rust. -/
def stepF : St → Ev → St := stepX true

/-- The core the main loop advances: linked with a GBA game loaded, the
netlink's core; otherwise the app's. -/
def driven (s : St) : Option Core :=
  if s.link == .linked && isGba s then
    match s.orphan with
    | some o => some o
    | none => s.cur
  else s.cur

def run (s : St) (es : List Ev) : St := es.foldl step s
def runF (s : St) (es : List Ev) : St := es.foldl stepF s

inductive Reachable : St → Prop
  | init (rs : List Path) : Reachable (initR rs)
  | step {s} (e : Ev) : Reachable s → Reachable (step s e)

inductive ReachableF : St → Prop
  | init (rs : List Path) : ReachableF (initR rs)
  | step {s} (e : Ev) : ReachableF s → ReachableF (stepF s e)

/-! ## Traces

`iter f ins ui`: one main-loop iteration from phase `emu`: the frame event
`f`, the pending check, the SDL events `ins`, the link service (no peer),
the ImGui clicks `ui`, and the loop test. -/

def iter (f : Ev) (ins ui : List Ev) : List Ev :=
  [f, .pend] ++ ins ++ [.endInput, .service false] ++ ui ++ [.endPresent, .loopTop]

/-- A frame that is not due. -/
def idle : Ev := .frame false false false
/-- A frame in which the cart writes its battery before the frame's Saves event. -/
def wEarly : Ev := .frame true true false
/-- A frame in which the cart writes its battery after the frame's Saves event. -/
def wLate : Ev := .frame true false true

/-! ## Counterexamples against the old code -/

/-- **GBA battery dropped on a switch.** A GBA game writes its save in the
frame before the user drops another ROM: the old `load_rom` flushed only a
GB core, and the GBA core was released with the write still in RAM. -/
theorem bug_gba_switch_drops_dirty_battery :
    let s := run init (iter idle [.drop .aGba] [] ++ iter wLate [.drop .bGba] [])
    s.lost = true ∧ s.sav .rA = none := by decide

/-- **GBA battery dropped at quit.** After the old loop only `flush_gb_save`
ran. -/
theorem bug_gba_quit_drops_dirty_battery :
    let s := run init (iter idle [.drop .aGba] [] ++ iter wLate [.quit] [])
    s.pc = .done ∧ s.crashed = false ∧ s.lost = true ∧ s.sav .rA = none := by decide

/-- The paused trigger: play A (its save reaches disk), Quick Save, play on
(a newer save reaches disk), pause, Quick Load, quit. The state's battery was
restored into the core, marked dirty, and never written: a paused core runs
no `Saves`, and the old code flushed no GBA core at quit. -/
def pausedLoadTrace (p : Path) : List Ev :=
  iter idle [.drop p] [] ++ iter wEarly [.ctrlS] [] ++ iter idle [] [] ++
  iter wEarly [.ctrlP] [] ++ iter idle [.ctrlL] [] ++ iter idle [.quit] []

theorem bug_gba_paused_state_load_not_persisted :
    let s := run init (pausedLoadTrace .aGba)
    s.lost = true ∧ s.sav .rA = some ⟨.A, 2⟩ ∧ s.states .aGba .q = some ⟨.A, some ⟨.A, 0⟩⟩ := by
  decide

/-- The same steps on a GB game do write the restored battery at quit. -/
theorem gb_same_trace_persists :
    let s := run init (pausedLoadTrace .cGb)
    s.lost = false ∧ s.sav .rC = some ⟨.C, 0⟩ := by decide

/-- **A short `.gb` killed the app.** Dropping a zero-byte (or truncated)
`.gb` raised IndexDefect in the old `load_cartridge`; nothing caught it. -/
theorem bug_empty_gb_crashes :
    let s := run init (iter idle [.drop .aGba] [] ++ iter idle [.drop .eGb] [])
    s.crashed = true ∧ s.pc = .done := by decide

/-- **A GBA game in a read-only folder killed the app at its first save.**
The old `write_save` had no `try`. -/
theorem bug_readonly_gba_crashes :
    let s := run init (iter idle [.drop .roGba] [] ++ [wEarly])
    s.crashed = true := by decide

/-- Link A to a peer (the Link Cable window auto-pairs). -/
def linkA : List Ev :=
  iter idle [.drop .aGba] [.linkOpen] ++
  [idle, .pend, .endInput, .service true, .endPresent, .loopTop]

/-- **Reset while linked drove the old core.** The old `load_rom` never tore
the link down; `netlink.gba` was still the outgoing core, and the loop's GBA
branch stepped the netlink, not `app.gba_emu`. The new core never ran (the
screen froze on its first frame), the old one kept playing the link with no
input and kept writing `A.sav`, which the new core read before. -/
theorem bug_reset_while_linked_runs_outgoing_core :
    let s := run init (linkA ++ iter idle [.ctrlR] [] ++ iter wEarly [] [])
    s.link = .linked ∧ (s.cur.map Core.id, s.orphan.map Core.id) = (some 2, some 1) ∧
    (driven s).map Core.id = some 1 ∧
    s.cur.bind Core.ram = none ∧ s.sav .rA = some ⟨.A, 0⟩ := by decide

/-- **Switching to a GB game while linked kept the link.** Linked, the Link
Cable window closed, a GB ROM is dropped. The netlink was never stepped
again (GB branch) and never torn down; rewind and Ctrl+L stayed disabled for
the GB game, and the only Disconnect button was in the Link Cable window,
whose menu item was disabled for a GB game. -/
def gbWhileLinked : List Ev :=
  linkA ++ iter idle [] [.linkClose] ++ iter idle [.drop .cGb] [] ++ [idle, .pend]

theorem bug_gb_switch_keeps_link :
    let s := run init gbWhileLinked
    s.pc = .input ∧ s.link = .linked ∧ s.cur.map Core.sys = some .gb ∧ s.orphan.isSome ∧
    (step s (.rewindKey true)).rewinding = false ∧ (step s .ctrlL).pendLoad = false ∧
    (run s [.endInput, .service false, .linkOpen]).linkWin = false ∧
    (run s [.endInput, .service false, .endPresent, .loopTop, .peerGone]).link = .linked := by
  decide

/-- **A link set up for a GBA game completed after a switch to GB: SIGSEGV.**
Open Link Cable (auto-pair starts), drop a GB ROM with the window still open,
and let the peer arrive: the old `finish_link` handed the missing GBA core to
`new_net_core`. -/
theorem bug_link_setup_crash_after_gb_switch :
    let s := run init (iter idle [.drop .aGba] [.linkOpen] ++
                       [idle, .pend, .drop .cGb, .endInput, .service true])
    s.crashed = true := by decide

/-- **Quitting while linked left the link up.** Nothing after the old loop
tore the netlink down: the peer never heard BYE and took its error path
(`NetLink.bug_quit_while_linked_sends_no_bye`). -/
theorem bug_quit_leaves_link_up :
    let s := run init (linkA ++ iter idle [.quit] [])
    s.pc = .done ∧ s.link = .linked := by decide

/-- **The Save States grid kept the previous game's slots.** The old
`load_rom` did not refresh or close the window; its grid (and which slots
are `used`, which enables Delete and Load) belonged to the old game, while
Save, Load and Delete acted on the new game's files. Here B's slot 2 is
deleted from a window showing A's thumbnail in that slot. -/
theorem bug_save_states_grid_stale_delete :
    let s := run init (iter idle [.drop .bGba] [.ssOpen, .ssSave .s1, .ssClose] ++
                       iter idle [.drop .aGba] [.ssOpen, .ssSave .s1] ++
                       iter idle [.drop .bGba] [.ssDelete .s1])
    s.unseenDelete = true ∧ s.states .bGba .s1 = none ∧ s.states .aGba .s1 ≠ none := by decide

/-- **Reset did nothing after File > Recent > Clear.** The old Reset was
`load_rom(recents[0])`, guarded by a non-empty list. -/
theorem bug_reset_after_clear_is_noop :
    let s := run init (iter idle [.drop .aGba] [.clear] ++ iter wEarly [] [])
    (step (run s [idle, .pend]) .ctrlR).cur = (run s [idle, .pend]).cur ∧
    s.cur.map Core.id = some 1 := by decide

/-- **A Quick Save pressed just before a switch was dropped** (both in one
`handle_input` batch, or Ctrl+S then a menu load in the same iteration): the
old `load_rom` cleared `pending_save`. Sub-frame window. -/
theorem bug_quick_save_dropped_by_switch :
    let s := run init (iter idle [.drop .aGba] [] ++ iter idle [.ctrlS, .drop .bGba] [] ++
                       iter idle [] [])
    s.states .aGba .q = none ∧ s.states .bGba .q = none := by decide

/-- **A Quick Save pressed just before Quit was dropped** (Ctrl+S, then
Ctrl+Q in the same `handle_input` batch): nothing after the loop wrote it.
The Rust did the same until 017af9e56. -/
theorem bug_quick_save_lost_at_quit :
    let s := run init (iter idle [.drop .aGba] [] ++ iter idle [.ctrlS, .quit] [])
    s.pc = .done ∧ s.states .aGba .q = none := by decide

/-- Ctrl+S, then, in the same iteration, the Save States window's Delete of
the Quick slot (slot 1 of the grid), which holds an earlier Quick Save. -/
def delQuickTrace : List Ev :=
  iter idle [.drop .aGba] [] ++ iter idle [.ctrlS] [] ++ iter idle [.ctrlS] [.ssOpen, .ssDelete .q] ++
  iter idle [] []

/-- **The Quick slot came back after its Delete.** The Quick Save asked for
earlier in the same iteration still waited, and the next
`process_pending_state` wrote it. The Rust did the same until 198ef2dae. -/
theorem bug_quick_slot_delete_undone :
    let s := run init delQuickTrace
    s.states .aGba .q ≠ none ∧ (run init (iter idle [.drop .aGba] [] ++ iter idle [.ctrlS] [] ++
      iter idle [.ctrlS] [.ssOpen, .ssDelete .q])).states .aGba .q = none := by decide

/-! ### Identity: which file each game's artefacts go to -/

/-- **Same stem, other extension: one `.sav`.** `/r/P.gb` and `/r/P.gbc` both
use `/r/P.sav` (and `/r/P.cht`): P2 boots on P1's battery and its first save
replaces it. -/
theorem bug_battery_shared_by_stem :
    let s1 := run init (iter idle [.drop .pGb] [] ++ iter wEarly [.drop .pGbc] [])
    let s2 := run s1 [wEarly]
    s1.cur.map Core.game = some .P2 ∧ s1.cur.bind Core.ram = some ⟨.P1, 0⟩ ∧
    s2.sav .rP = some ⟨.P2, 2⟩ := by decide

/-- **Same file name, other folder: one set of state slots.** `/r/A.gba` and
`/s/A.gba` (game X) shared `states/A.gba.state`: X's Quick Save replaced A's
(the ROM check then refused it in A: "belongs to a different game"). -/
theorem bug_state_slot_shared_by_file_name :
    let s1 := run init (iter idle [.drop .aGba] [.quickSave] ++ iter idle [.drop .xGba] [.quickSave])
    let s2 := run s1 (iter idle [] [])
    (s1.states .aGba .q).map Snap.game = some .A ∧ (s2.states .aGba .q).map Snap.game = some .X := by
  decide

/-- **One zip, two identities.** The old zip cache was keyed by the path
string as given, so `dingbat z.zip` from a terminal and dragging `/r/z.zip`
extracted to different folders: the save made in one was not there in the
other. -/
theorem bug_zip_identity_split :
    let s := run init (iter idle [.drop .zRel] [] ++ iter wEarly [.drop .zAbs] [])
    s.cur.map Core.game = some .Z ∧ s.cur.bind Core.ram = none ∧ s.sav .zcRel = some ⟨.Z, 0⟩ := by
  decide

/-! ## What both keep

`Keep` holds in every state either step reaches: pending Quick Save/Load and
the rewind history always belong to the running core, the running core was
built from what its path names, and `recents[0]` (when there is one) and the
ghost `curPath` name the running game. -/

/-- What identifies a core object: which constructor call, from which file. -/
def key (c : Core) : Nat × Path × Game × Sys := (c.id, c.rom, c.game, c.sys)

structure Keep (k : Bool) (s : St) : Prop where
  pend : s.pendSave = true ∨ s.pendLoad = true → ∃ c, s.cur = some c ∧ s.pendFor = some c.id
  hist : ∀ i r, s.hist = some (i, r) → ∃ c, s.cur = some c ∧ c.id = i
  core : ∀ c, s.cur = some c → c.id < s.nextId ∧ gameOf c.rom = some c.game ∧ c.sys = sysOf c.rom
  recent : ∀ c, s.cur = some c → s.recents = [] ∨ ∃ p rest, s.recents = p :: rest ∧ romOfX k p = some c.rom
  path : ∀ c, s.cur = some c → ∃ p, s.curPath = some p ∧ romOfX k p = some c.rom

/-- `t` agrees with `s` on what `Keep` reads, except that pending flags may
be cleared or set for the running core, and the history may be emptied or
refilled from the running core. -/
structure Same (s t : St) : Prop where
  cur : t.cur.map key = s.cur.map key
  recents : t.recents = s.recents
  curPath : t.curPath = s.curPath
  nextId : t.nextId = s.nextId
  pend : t.pendSave = true ∨ t.pendLoad = true →
    ((s.pendSave = true ∨ s.pendLoad = true) ∧ t.pendFor = s.pendFor) ∨
    ∃ c, s.cur = some c ∧ t.pendFor = some c.id
  hist : ∀ i r, t.hist = some (i, r) → s.hist = some (i, r) ∨ ∃ c, s.cur = some c ∧ c.id = i

theorem map_key_fwd {s t : St} (h : t.cur.map key = s.cur.map key) {c : Core}
    (hc : s.cur = some c) : ∃ c', t.cur = some c' ∧ key c' = key c := by
  rw [hc] at h
  cases ht : t.cur with
  | none => rw [ht] at h; cases h
  | some c' => rw [ht] at h; exact ⟨c', rfl, Option.some.inj h⟩

theorem map_key_bwd {s t : St} (h : t.cur.map key = s.cur.map key) {c' : Core}
    (hc : t.cur = some c') : ∃ c, s.cur = some c ∧ key c' = key c := by
  rw [hc] at h
  cases hs : s.cur with
  | none => rw [hs] at h; cases h
  | some c => rw [hs] at h; exact ⟨c, rfl, Option.some.inj h⟩

theorem key_eq {c c' : Core} (h : key c' = key c) :
    c'.id = c.id ∧ c'.rom = c.rom ∧ c'.game = c.game ∧ c'.sys = c.sys := by
  simp only [key, Prod.mk.injEq] at h
  exact h

theorem keep_of_same {k : Bool} {s t : St} (h : Keep k s) (hs : Same s t) : Keep k t where
  pend := by
    intro hp
    rcases hs.pend hp with ⟨hp', hf⟩ | ⟨c, hc, hf⟩
    · obtain ⟨c, hc, hcf⟩ := h.pend hp'
      obtain ⟨c', hc', hk⟩ := map_key_fwd hs.cur hc
      exact ⟨c', hc', by rw [hf, hcf, (key_eq hk).1]⟩
    · obtain ⟨c', hc', hk⟩ := map_key_fwd hs.cur hc
      exact ⟨c', hc', by rw [hf, (key_eq hk).1]⟩
  hist := by
    intro i r hh
    rcases hs.hist i r hh with hh' | ⟨c, hc, hi⟩
    · obtain ⟨c, hc, hi⟩ := h.hist i r hh'
      obtain ⟨c', hc', hk⟩ := map_key_fwd hs.cur hc
      exact ⟨c', hc', by rw [(key_eq hk).1, hi]⟩
    · obtain ⟨c', hc', hk⟩ := map_key_fwd hs.cur hc
      exact ⟨c', hc', by rw [(key_eq hk).1, hi]⟩
  core := by
    intro c' hc'
    obtain ⟨c, hc, hk⟩ := map_key_bwd hs.cur hc'
    obtain ⟨h1, h2, h3, h4⟩ := key_eq hk
    obtain ⟨k1, k2, k3⟩ := h.core c hc
    rw [hs.nextId, h1, h2, h3, h4]
    exact ⟨k1, k2, k3⟩
  recent := by
    intro c' hc'
    obtain ⟨c, hc, hk⟩ := map_key_bwd hs.cur hc'
    rw [hs.recents, (key_eq hk).2.1]
    exact h.recent c hc
  path := by
    intro c' hc'
    obtain ⟨c, hc, hk⟩ := map_key_bwd hs.cur hc'
    rw [hs.curPath, (key_eq hk).2.1]
    exact h.path c hc

/-- The usual case: nothing `Keep` reads changes but the running core's
RAM/dirty flag. -/
theorem same_of {s t : St} (hc : t.cur.map key = s.cur.map key) (hr : t.recents = s.recents)
    (hp : t.curPath = s.curPath) (hn : t.nextId = s.nextId) (hps : t.pendSave = s.pendSave)
    (hpl : t.pendLoad = s.pendLoad) (hpf : t.pendFor = s.pendFor) (hh : t.hist = s.hist) :
    Same s t where
  cur := hc
  recents := hr
  curPath := hp
  nextId := hn
  pend := fun h => Or.inl ⟨by rw [hps, hpl] at h; exact h, hpf⟩
  hist := fun i r h => Or.inl (by rw [hh] at h; exact h)

theorem keep_eqs {k : Bool} {s t : St} (h : Keep k s) (hc : t.cur = s.cur) (hr : t.recents = s.recents)
    (hp : t.curPath = s.curPath) (hn : t.nextId = s.nextId) (hps : t.pendSave = s.pendSave)
    (hpl : t.pendLoad = s.pendLoad) (hpf : t.pendFor = s.pendFor) (hh : t.hist = s.hist) :
    Keep k t :=
  keep_of_same h (same_of (by rw [hc]) hr hp hn hps hpl hpf hh)

/-- No game loaded, nothing pending, no history. -/
theorem keep_noCore {k : Bool} {t : St} (hc : t.cur = none) (hp : t.pendSave = false)
    (hl : t.pendLoad = false) (hh : t.hist = none) : Keep k t where
  pend := fun h => by rw [hp, hl] at h; simp at h
  hist := fun _ _ h => by rw [hh] at h; cases h
  core := fun _ h => by rw [hc] at h; cases h
  recent := fun _ h => by rw [hc] at h; cases h
  path := fun _ h => by rw [hc] at h; cases h

theorem flushX_key (fix : Bool) (sv : SavKey → Option Sav) (c : Core) :
    key (flushX fix sv c).2.1 = key c := by
  unfold flushX
  split
  · split <;> rfl
  · rfl

theorem write_key (c : Core) (v : Nat) : key (write c v) = key c := rfl

theorem runFrame_key (fix : Bool) (s : St) (c : Core) (early late : Bool) :
    key (runFrame fix s c early late).2.1 = key c := by
  simp only [runFrame]
  generalize hc1 : (if early then write c s.clock else c) = c1
  have h1 : key c1 = key c := by rw [← hc1]; split <;> rfl
  generalize hr : flushX fix s.sav c1 = r
  have h2 : key r.2.1 = key c := by rw [← hr, flushX_key]; exact h1
  split
  · rw [write_key]; exact h2
  · exact h2

theorem keep_crash {k : Bool} {s : St} (h : Keep k s) : Keep k (crash s) :=
  keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl

theorem keep_flushCur (fix : Bool) {k : Bool} {s : St} (h : Keep k s) : Keep k (flushCur fix s) := by
  unfold flushCur
  split
  · rename_i c hc
    split
    · exact keep_of_same h (same_of (by simp [hc, flushX_key]) rfl rfl rfl rfl rfl rfl rfl)
    · exact h
  · exact h

theorem keep_dropCur {k : Bool} {s : St} (h : Keep k s) : Keep k (dropCur s) := by
  unfold dropCur
  split
  · exact h
  · split
    · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl

theorem keep_teardown {k : Bool} {s : St} (h : Keep k s) : Keep k (teardown s) :=
  keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl

/-- Clearing a pending Quick Save keeps `Keep`. -/
theorem keep_unsave {k : Bool} {s t : St} (h : Keep k s) (hc : t.cur = s.cur) (hh : t.hist = s.hist)
    (hn : t.nextId = s.nextId) (hr : t.recents = s.recents) (hp : t.curPath = s.curPath)
    (hl : t.pendLoad = s.pendLoad) (hf : t.pendFor = s.pendFor)
    (hs : t.pendSave = true → s.pendSave = true) : Keep k t where
  pend := by
    intro hq
    rw [hc, hf]
    apply h.pend
    rcases hq with hq | hq
    · exact Or.inl (hs hq)
    · exact Or.inr (hl ▸ hq)
  hist := by rw [hh, hc]; exact h.hist
  core := by rw [hc, hn]; exact h.core
  recent := by rw [hc, hr]; exact h.recent
  path := by rw [hc, hp]; exact h.path

theorem keep_refreshX (fix : Bool) {k : Bool} {s : St} (h : Keep k s) : Keep k (refreshX fix s) := by
  unfold refreshX
  split
  · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl

theorem keep_saveSlotX (fix : Bool) {k : Bool} {s : St} (c : Core) (i : Slot) (h : Keep k s) :
    Keep k (saveSlotX fix s c i) :=
  keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl

theorem keep_savePendingF {k : Bool} {s : St} (h : Keep k s) : Keep k (savePendingF s) := by
  unfold savePendingF
  split
  · split
    · exact keep_saveSlotX _ _ _ h
    · exact h
  · exact h

theorem keep_loadSlotX (fix : Bool) {k : Bool} {s : St} {c : Core} (i : Slot) (h : Keep k s)
    (hc : s.cur = some c) : Keep k (loadSlotX fix s c i) := by
  unfold loadSlotX
  split
  · exact h
  · split
    · split
      · refine keep_of_same h ⟨by rw [hc]; rfl, rfl, rfl, rfl, fun hp => Or.inl ⟨hp, rfl⟩, ?_⟩
        intro i r hh
        cases fix
        · simp at hh; exact Or.inl hh
        · simp at hh
      · exact h
    · exact h

theorem keep_clear_pend {k : Bool} {s : St} (h : Keep k s) :
    Keep k { s with pendSave := false, pendLoad := false, pendFor := none } where
  pend := fun hp => by simp at hp
  hist := h.hist
  core := h.core
  recent := h.recent
  path := h.path

theorem keep_processPendingX (fix : Bool) {k : Bool} {s : St} (h : Keep k s) :
    Keep k (processPendingX fix s) := by
  unfold processPendingX
  split
  · exact h
  · rename_i c hc
    dsimp only
    have h1 : Keep k (if s.pendSave = true then saveSlotX fix s c .q else s) := by
      split
      · exact keep_saveSlotX _ _ _ h
      · exact h
    have hc1 : (if s.pendSave = true then saveSlotX fix s c .q else s).cur = some c := by
      split
      · exact hc
      · exact hc
    have h2 : Keep k (if s.pendLoad = true then
        loadSlotX fix (if s.pendSave = true then saveSlotX fix s c .q else s) c .q
        else (if s.pendSave = true then saveSlotX fix s c .q else s)) := by
      split
      · exact keep_loadSlotX _ _ h1 hc1
      · exact h1
    exact keep_clear_pend h2

theorem addRecent_head (p : Path) (rs : List Path) : ∃ rest, addRecent p rs = p :: rest :=
  ⟨(rs.erase p).take 7, rfl⟩

theorem keep_swapIn {k : Bool} (s : St) {p r : Path} {g : Game} (hr : romOfX k p = some r)
    (hg : gameOf r = some g) : Keep k (swapIn s p r g) where
  pend := fun hp => by simp [swapIn] at hp
  hist := fun i r hh => by simp [swapIn] at hh
  core := by
    intro c hc
    simp only [swapIn, Option.some.injEq] at hc
    subst hc
    exact ⟨Nat.lt_succ_self _, hg, rfl⟩
  recent := by
    intro c hc
    simp only [swapIn, Option.some.injEq] at hc
    subst hc
    obtain ⟨rest, hrest⟩ := addRecent_head p s.recents
    exact Or.inr ⟨p, rest, hrest, hr⟩
  path := by
    intro c hc
    simp only [swapIn, Option.some.injEq] at hc
    subst hc
    exact ⟨p, rfl, hr⟩

theorem keep_loadRomX (fix : Bool) {s : St} (p : Path) (h : Keep fix s) :
    Keep fix (loadRomX fix s p) := by
  unfold loadRomX
  split
  · exact h
  · split
    · exact h
    · rename_i r hr
      have h1 : Keep fix { s with present := upd s.present r true } :=
        keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
      dsimp only
      split
      · split
        · exact keep_flushCur _ h1
        · rename_i g hg
          exact keep_refreshX _ (keep_swapIn _ hr hg)
      · split
        · exact keep_crash (keep_flushCur _ h1)
        · rename_i g hg
          exact keep_swapIn _ hr hg

theorem keep_finishLinkX (fix : Bool) {k : Bool} {s : St} (h : Keep k s) :
    Keep k (finishLinkX fix s) := by
  unfold finishLinkX
  split
  · exact keep_of_same h ⟨rfl, rfl, rfl, rfl, fun hp => Or.inl ⟨hp, rfl⟩,
      fun i r hh => by simp at hh⟩
  · split
    · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact keep_crash h

theorem keep_coreFault {k : Bool} (torn : Bool) (s : St) : Keep k (coreFault torn s) := by
  unfold coreFault
  exact keep_refreshX true (keep_noCore rfl rfl rfl rfl)

theorem keep_resetX (fix : Bool) {s : St} (h : Keep fix s) : Keep fix (resetX fix s) := by
  cases fix
  · unfold resetX
    simp only [Bool.false_eq_true, ↓reduceIte]
    split
    · exact keep_loadRomX _ _ h
    · exact h
  · unfold resetX
    simp only [↓reduceIte]
    split
    · exact keep_loadRomX _ _ h
    · exact h

theorem keep_frameX (fix : Bool) {k : Bool} {s : St} (due early late : Bool) (h : Keep k s) :
    Keep k (frameX fix s due early late) := by
  have h0 : Keep k { s with pc := .pend } := keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  unfold frameX
  dsimp only
  split
  · exact h0
  · split
    · split
      · rename_i c _ hc _
        exact keep_of_same h0 (same_of (by rw [hc]; rfl) rfl rfl rfl rfl rfl rfl rfl)
      · exact h0
    · split
      · exact h0
      · split
        · exact h0
        · rename_i c hc
          split
          · split
            · rename_i o _
              split
              · exact keep_crash (keep_eqs h0 rfl rfl rfl rfl rfl rfl rfl rfl)
              · exact keep_eqs h0 rfl rfl rfl rfl rfl rfl rfl rfl
            · split
              · exact keep_crash (keep_of_same h0 (same_of (by simp [hc, runFrame_key])
                  rfl rfl rfl rfl rfl rfl rfl))
              · exact keep_of_same h0 (same_of (by simp [hc, runFrame_key])
                  rfl rfl rfl rfl rfl rfl rfl)
          · split
            · exact keep_crash (keep_of_same h0 (same_of (by simp [hc, runFrame_key])
                rfl rfl rfl rfl rfl rfl rfl))
            · refine keep_of_same h0 ⟨by simp [hc, runFrame_key], rfl, rfl, rfl,
                fun hp => Or.inl ⟨hp, rfl⟩, ?_⟩
              intro i r hh
              split at hh
              · exact Or.inl hh
              · simp only [Option.some.injEq, Prod.mk.injEq] at hh
                exact Or.inr ⟨c, hc, hh.1⟩

theorem keep_exitX (fix : Bool) {k : Bool} {s : St} (h : Keep k s) : Keep k (exitX fix s) := by
  have h0 : Keep k (if fix then savePendingF (teardown s) else s) := by
    split
    · exact keep_savePendingF (keep_teardown h)
    · exact h
  exact keep_eqs (keep_flushCur fix h0) rfl rfl rfl rfl rfl rfl rfl rfl

theorem keep_setPend {k : Bool} {s : St} {c : Core} (h : Keep k s) (hc : s.cur = some c) (a b : Bool) :
    Keep k { s with pendSave := a || s.pendSave, pendLoad := b || s.pendLoad, pendFor := some c.id } :=
  keep_of_same h ⟨rfl, rfl, rfl, rfl, fun _ => Or.inr ⟨c, hc, rfl⟩,
    fun _ _ hh => Or.inl hh⟩

theorem keep_body (fix : Bool) {s : St} (e : Ev) (h : Keep fix s) : Keep fix (body fix s e) := by
  cases e with
  | frame due early late => exact keep_frameX fix due early late h
  | peerGone =>
    simp only [body]
    split
    · split
      · exact keep_eqs (keep_teardown h) rfl rfl rfl rfl rfl rfl rfl rfl
      · exact h
    · split
      · exact keep_eqs (keep_teardown h) rfl rfl rfl rfl rfl rfl rfl rfl
      · exact h
  | pend =>
    simp only [body]
    split
    · exact keep_processPendingX _ (keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl)
    · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | fault torn =>
    simp only [body]
    split
    · exact keep_coreFault torn s
    · exact keep_crash h
  | drop p => exact keep_loadRomX fix p h
  | ctrlR => exact keep_resetX fix h
  | ctrlP => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | ctrlS =>
    simp only [body]
    split
    · rename_i c hc
      have := keep_setPend h hc true false
      simpa using this
    · exact h
  | ctrlL =>
    simp only [body]
    split
    · rename_i c hc
      split
      · have := keep_setPend h hc false true
        simpa using this
      · exact h
    · exact h
  | quit => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | rewindKey b => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | endInput => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | service peer =>
    simp only [body]
    have h0 : Keep fix { s with pc := .present } := keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
    split
    · split
      · exact keep_eqs h0 rfl rfl rfl rfl rfl rfl rfl rfl
      · split
        · exact keep_finishLinkX _ h0
        · exact h0
    · exact h0
  | recent i =>
    simp only [body]
    split
    · exact keep_loadRomX fix _ h
    · exact h
  | openFile p => exact keep_loadRomX fix p h
  | clear => exact ⟨h.pend, h.hist, h.core, fun _ _ => Or.inl rfl, h.path⟩
  | reset => exact keep_resetX fix h
  | exit => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | quickSave =>
    simp only [body]
    split
    · rename_i c hc
      have := keep_setPend h hc true false
      simpa using this
    · exact h
  | quickLoad =>
    simp only [body]
    split
    · rename_i c hc
      split
      · exact h
      · have := keep_setPend h hc false true
        simpa using this
    · exact h
  | ssOpen =>
    simp only [body]
    split
    · exact keep_refreshX _ (keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl)
    · exact h
  | ssClose => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | ssSave i =>
    simp only [body]
    split
    · split
      · exact keep_refreshX _ (keep_saveSlotX _ _ _ h)
      · exact h
    · exact h
  | ssDelete i =>
    simp only [body]
    split
    · split
      · refine keep_refreshX _ (keep_unsave h rfl rfl rfl rfl rfl rfl rfl ?_)
        intro hp; unfold unsave at hp; split at hp
        · cases hp
        · exact hp
      · exact h
    · exact h
  | ssLoad i =>
    simp only [body]
    split
    · rename_i c hc
      split
      · exact keep_loadSlotX _ _ h hc
      · exact h
    · exact h
  | linkOpen =>
    simp only [body]
    split
    · split
      · split
        · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
        · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
      · exact h
    · split
      · split
        · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
        · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
      · exact h
  | linkHost =>
    simp only [body]
    split
    · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact h
  | linkClose => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | disconnect =>
    simp only [body]
    split
    · exact keep_teardown h
    · exact h
  | endPresent => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
  | loopTop =>
    simp only [body]
    split
    · exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact keep_exitX fix h
  | rmFile p => exact keep_eqs h rfl rfl rfl rfl rfl rfl rfl rfl

theorem keep_stepX (fix : Bool) {s : St} (e : Ev) (h : Keep fix s) : Keep fix (stepX fix s e) := by
  unfold stepX
  split
  · exact keep_body fix e h
  · exact h

theorem keep_init (k : Bool) (rs : List Path) : Keep k (initR rs) where
  pend := fun hp => by simp [initR] at hp
  hist := fun i r hh => by simp [initR] at hh
  core := fun c hc => by simp [initR] at hc
  recent := fun c hc => by simp [initR] at hc
  path := fun c hc => by simp [initR] at hc

theorem keep_reachable {s : St} (h : Reachable s) : Keep false s := by
  induction h with
  | init rs => exact keep_init false rs
  | step e _ ih => exact keep_stepX false e ih

theorem keep_reachableF {s : St} (h : ReachableF s) : Keep true s := by
  induction h with
  | init rs => exact keep_init true rs
  | step e _ ih => exact keep_stepX true e ih

/-- A pending Quick Save/Load always acts on the game it was asked of: the
flags are set only with a core loaded, and `load_rom` clears them. -/
theorem pend_current {s : St} (h : Reachable s) (hp : s.pendSave = true ∨ s.pendLoad = true) :
    ∃ c, s.cur = some c ∧ s.pendFor = some c.id :=
  (keep_reachable h).pend hp

/-- Rewind never applies another game's snapshot: `load_rom` clears the
history and only the app's own core pushes to it. -/
theorem hist_current {s : St} (h : Reachable s) {i : Nat} {r : Option Sav}
    (hh : s.hist = some (i, r)) : ∃ c, s.cur = some c ∧ c.id = i :=
  (keep_reachable h).hist i r hh

/-- While a game runs, `recents[0]` names it, unless the list was cleared. -/
theorem reset_target {s : St} (h : Reachable s) {c : Core} (hc : s.cur = some c) :
    s.recents = [] ∨ ∃ p rest, s.recents = p :: rest ∧ romOfX false p = some c.rom :=
  (keep_reachable h).recent c hc

/-- A missing file, or a zip with no ROM in it, changes nothing: the running
game keeps running. -/
theorem failed_lookup_keeps_game (fix : Bool) (s : St) (p : Path)
    (h : s.present p = false ∨ romOfX fix p = none) : loadRomX fix s p = s := by
  unfold loadRomX
  rcases h with h | h
  · simp [h]
  · split
    · rfl
    · simp [h]

theorem flushCur_nextId (fix : Bool) (s : St) : (flushCur fix s).nextId = s.nextId := by
  unfold flushCur; split
  · split <;> rfl
  · rfl

theorem dropCur_nextId (s : St) : (dropCur s).nextId = s.nextId := by
  unfold dropCur; split
  · rfl
  · split <;> rfl

theorem flushCur_link (fix : Bool) (s : St) : (flushCur fix s).link = s.link := by
  unfold flushCur; split
  · split <;> rfl
  · rfl

theorem dropCur_link (s : St) : (dropCur s).link = s.link := by
  unfold dropCur; split
  · rfl
  · split <;> rfl

/-- **Reset restarted the running game** in the old code when `recents` was
not empty and the file still there: a fresh core (new object, clean battery
read from disk) of the same ROM file, and, unlinked, the core the loop runs. -/
theorem reset_restarts {s : St} (h : Reachable s) (hpc : s.pc = .input) {c : Core}
    (hc : s.cur = some c) (hne : s.recents ≠ [])
    (hp : ∀ p rest, s.recents = p :: rest → s.present p = true) :
    ∃ c', (step s .ctrlR).cur = some c' ∧ c'.game = c.game ∧ c'.rom = c.rom ∧ c'.id ≠ c.id ∧
      c'.dirty = false ∧ (step s .ctrlR).link = s.link := by
  have K := keep_reachable h
  obtain ⟨hid, hg, _⟩ := K.core c hc
  rcases K.recent c hc with hr | ⟨p, rest, hrec, hro⟩
  · exact absurd hr hne
  have hstep : step s .ctrlR = loadRomX false s p := by
    simp [step, stepX, accepts, Ev.phase, hpc, body, resetX, hrec]
  rw [hstep]
  unfold loadRomX
  simp only [hp p rest hrec, hro, hg, Bool.true_eq_false, ite_false, Bool.false_eq_true]
  refine ⟨_, rfl, rfl, rfl, ?_, rfl, ?_⟩
  · simp only [dropCur_nextId, flushCur_nextId]
    exact Nat.ne_of_gt hid
  · simp only [swapIn, dropCur_link, flushCur_link]

/-! ## The Rust

`stepF` is the Rust at 7d69f19a (the header's table): `flush_saves` flushes
both cores and neither writer lets a write error out; `load_rom` refuses a
bad file before it touches the running game, ends the link, saves a pending
Quick Save, flushes again, swaps and marks the Save States grid stale;
Reset is `load_rom(cur_path)`; the link window's close ends any setup; a
state load is refused while linked; after the loop the link ends (BYE) and
`flush_saves` runs; a core panic closes the game (`coreFault`).
-/

structure Safe (s : St) : Prop where
  nocrash : s.crashed = false
  nolost : s.lost = false
  noorphan : s.orphan = none
  linkGba : s.link ≠ .idle → isGba s = true
  grid : s.ssWin = true → s.ssShows = s.cur.map (fun c => stKeyX true c.rom)
  seen : s.unseenDelete = false

theorem isGba_of_key {s t : St} (h : t.cur.map key = s.cur.map key) : isGba t = isGba s := by
  unfold isGba
  cases ht : t.cur with
  | none =>
    cases hs : s.cur with
    | none => rfl
    | some c => rw [ht, hs] at h; cases h
  | some c' =>
    cases hs : s.cur with
    | none => rw [ht, hs] at h; cases h
    | some c =>
      rw [ht, hs] at h
      have := (key_eq (Option.some.inj h)).2.2.2
      simp [this]

theorem shows_of_key {s t : St} (h : t.cur.map key = s.cur.map key) :
    t.cur.map (fun c => stKeyX true c.rom) = s.cur.map (fun c => stKeyX true c.rom) := by
  cases ht : t.cur with
  | none =>
    cases hs : s.cur with
    | none => rfl
    | some c => rw [ht, hs] at h; cases h
  | some c' =>
    cases hs : s.cur with
    | none => rw [ht, hs] at h; cases h
    | some c =>
      rw [ht, hs] at h
      have := (key_eq (Option.some.inj h)).2.1
      simp [this]

theorem safe_eqs {s t : St} (h : Safe s) (hc : t.cur.map key = s.cur.map key)
    (hcr : t.crashed = s.crashed) (hl : t.lost = s.lost) (ho : t.orphan = s.orphan)
    (hk : t.link = s.link) (hw : t.ssWin = s.ssWin) (hsh : t.ssShows = s.ssShows)
    (hu : t.unseenDelete = s.unseenDelete) : Safe t where
  nocrash := by rw [hcr]; exact h.nocrash
  nolost := by rw [hl]; exact h.nolost
  noorphan := by rw [ho]; exact h.noorphan
  linkGba := by rw [hk, isGba_of_key hc]; exact h.linkGba
  grid := by rw [hw, hsh, shows_of_key hc]; exact h.grid
  seen := by rw [hu]; exact h.seen

/-- `safe_eqs` for an update that leaves the core objects alone. -/
theorem safe_same {s t : St} (h : Safe s) (hc : t.cur = s.cur)
    (hcr : t.crashed = s.crashed) (hl : t.lost = s.lost) (ho : t.orphan = s.orphan)
    (hk : t.link = s.link) (hw : t.ssWin = s.ssWin) (hsh : t.ssShows = s.ssShows)
    (hu : t.unseenDelete = s.unseenDelete) : Safe t :=
  safe_eqs h (by rw [hc]) hcr hl ho hk hw hsh hu

theorem flushX_true_ok (sv : SavKey → Option Sav) (c : Core) : (flushX true sv c).2.2 = false := by
  unfold flushX
  split
  · split
    · rfl
    · simp
  · rfl

theorem runFrame_true_ok (s : St) (c : Core) (early late : Bool) :
    (runFrame true s c early late).2.2 = false := by
  simp only [runFrame]; exact flushX_true_ok _ _

theorem flushX_true_clean (sv : SavKey → Option Sav) (c : Core) :
    dirtyW (some (flushX true sv c).2.1) = false := by
  unfold flushX dirtyW
  by_cases hd : c.dirty = true
  · by_cases hw : writable (savKey c.rom) = true
    · simp [hd, hw]
    · simp [hd, hw]
  · simp [hd]

theorem dirtyW_none : dirtyW none = false := rfl

theorem flushX_true_clean' (sv : SavKey → Option Sav) (c : Core) :
    (flushX true sv c).2.1.dirty = true → writable (savKey (flushX true sv c).2.1.rom) = false := by
  have := flushX_true_clean sv c
  simp [dirtyW] at this
  exact this

theorem safe_frameF {s : St} (due early late : Bool) (h : Safe s) :
    Safe (frameX true s due early late) := by
  have h0 : Safe { s with pc := .pend } := safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  unfold frameX
  dsimp only
  split
  · exact h0
  · split
    · split
      · rename_i c _ hc _
        exact safe_eqs h0 (by rw [hc]; rfl) rfl rfl rfl rfl rfl rfl rfl
      · exact h0
    · split
      · exact h0
      · split
        · exact h0
        · rename_i c hc
          split
          · split
            · rename_i o ho
              exact absurd ho (by rw [h.noorphan]; simp)
            · split
              · rename_i hb; rw [runFrame_true_ok] at hb; cases hb
              · exact safe_eqs h0 (by simp [hc, runFrame_key]) rfl rfl rfl rfl rfl rfl rfl
          · split
            · rename_i hb; rw [runFrame_true_ok] at hb; cases hb
            · exact safe_eqs h0 (by simp [hc, runFrame_key]) rfl rfl rfl rfl rfl rfl rfl

theorem refresh_shows (s : St) :
    (refreshX true s).ssShows = s.cur.map (fun c => stKeyX true c.rom) := by
  unfold refreshX; split <;> simp [*]

theorem refresh_cur (fix : Bool) (s : St) : (refreshX fix s).cur = s.cur := by
  unfold refreshX; split <;> rfl

/-- `refreshX true` touches only the grid, and then the grid shows the
running game. -/
theorem safe_refresh {s : St} (h1 : s.crashed = false) (h2 : s.lost = false)
    (h3 : s.orphan = none) (h4 : s.link ≠ .idle → isGba s = true)
    (h6 : s.unseenDelete = false) : Safe (refreshX true s) where
  nocrash := by unfold refreshX; split <;> exact h1
  nolost := by unfold refreshX; split <;> exact h2
  noorphan := by unfold refreshX; split <;> exact h3
  linkGba := by
    have : isGba (refreshX true s) = isGba s := by unfold isGba; rw [refresh_cur]
    rw [this]; unfold refreshX; split <;> exact h4
  grid := fun _ => by rw [refresh_shows, refresh_cur]
  seen := by unfold refreshX; split <;> exact h6

/-- The flush touches only battery files and the core's dirty flag. -/
theorem safe_flushCur_true {s : St} (h : Safe s) : Safe (flushCur true s) := by
  unfold flushCur
  split
  · rename_i c hc
    split
    · exact safe_eqs h (by simp [hc, flushX_key]) rfl rfl rfl rfl rfl rfl rfl
    · exact h
  · exact h

theorem flushCur_other (fix : Bool) (s : St) :
    (flushCur fix s).lost = s.lost ∧ (flushCur fix s).orphan = s.orphan ∧
    (flushCur fix s).crashed = s.crashed ∧ (flushCur fix s).unseenDelete = s.unseenDelete := by
  unfold flushCur; split
  · split <;> exact ⟨rfl, rfl, rfl, rfl⟩
  · exact ⟨rfl, rfl, rfl, rfl⟩

set_option linter.unusedSimpArgs false in
/-- `load_rom` from a safe state lands in a safe state. -/
theorem safe_loadRomF {s : St} (p : Path) (h : Safe s) : Safe (loadRomX true s p) := by
  unfold loadRomX
  split
  · exact h
  · split
    · exact h
    · rename_i r hr
      dsimp only
      simp only [ite_true]
      split
      · exact safe_flushCur_true (safe_same h rfl rfl rfl rfl rfl rfl rfl rfl)
      · rename_i g hg
        have ho := h.noorphan
        have hcr := h.nocrash
        have hl := h.nolost
        have hu := h.seen
        cases hps : s.pendSave <;> cases hc : s.cur <;>
          exact safe_refresh
            (by simp [savePendingF, teardown, flushCur, dropCur, swapIn, saveSlotX, hps, hc, hcr])
            (by simp [savePendingF, teardown, flushCur, dropCur, swapIn, saveSlotX, hps, hc, hl, ho,
                      dirtyW] <;> exact flushX_true_clean' _ _)
            (by simp [savePendingF, teardown, flushCur, dropCur, swapIn, saveSlotX, hps, hc])
            (by simp [savePendingF, teardown, flushCur, dropCur, swapIn, saveSlotX, hps, hc])
            (by simp [savePendingF, teardown, flushCur, dropCur, swapIn, saveSlotX, hps, hc, hu])

theorem finishLinkX_gba (fix : Bool) {s : St} (h : isGba s = true) :
    finishLinkX fix s = { s with link := .linked, hist := none, rewinding := false } := by
  unfold finishLinkX
  have : finishLinkX.isGbaOf s.cur = true := by
    unfold isGba at h; unfold finishLinkX.isGbaOf; exact h
  simp [this]

/-- The old exit (flush, then done) from a safe state. -/
theorem safe_exit_flush {s : St} (h : Safe s) :
    Safe (let s1 := flushCur true s
          { s1 with pc := .done, lost := s1.lost || dirtyW s1.cur || dirtyW s1.orphan }) := by
  have ho := h.noorphan
  have hl := h.nolost
  unfold flushCur
  cases hc : s.cur with
  | none =>
    exact safe_same h rfl rfl (by simp [hc, hl, ho, dirtyW]) rfl rfl rfl rfl rfl
  | some c =>
    refine safe_eqs h (by simp [hc, flushX_key]) rfl ?_ rfl rfl rfl rfl rfl
    simp [hl, ho, dirtyW]
    exact flushX_true_clean' _ _

theorem safe_teardown {s : St} (h : Safe s) : Safe (teardown s) :=
  ⟨h.nocrash, by simp [teardown, h.nolost, h.noorphan, dirtyW], rfl,
    fun hk => absurd rfl hk, h.grid, h.seen⟩

theorem safe_saveSlotF {s : St} (c : Core) (i : Slot) (h : Safe s) : Safe (saveSlotX true s c i) :=
  safe_same h rfl rfl rfl rfl rfl rfl rfl rfl

theorem safe_savePendingF {s : St} (h : Safe s) : Safe (savePendingF s) := by
  unfold savePendingF
  split
  · split
    · exact safe_saveSlotF _ _ h
    · exact h
  · exact h

theorem safe_exitF {s : St} (h : Safe s) : Safe (exitX true s) := by
  unfold exitX
  simp only [ite_true]
  exact safe_exit_flush (safe_savePendingF (safe_teardown h))

theorem safe_loadSlotF {s : St} {c : Core} (i : Slot) (h : Safe s) (hc : s.cur = some c) :
    Safe (loadSlotX true s c i) := by
  unfold loadSlotX
  split
  · exact h
  · split
    · split
      · exact safe_eqs h (by rw [hc]; rfl) rfl rfl rfl rfl rfl rfl rfl
      · exact h
    · exact h

theorem safe_processPendingF {s : St} (h : Safe s) : Safe (processPendingX true s) := by
  unfold processPendingX
  split
  · exact h
  · rename_i c hc
    dsimp only
    have h1 : Safe (if s.pendSave = true then saveSlotX true s c .q else s) := by
      split
      · exact safe_saveSlotF _ _ h
      · exact h
    have hc1 : (if s.pendSave = true then saveSlotX true s c .q else s).cur = some c := by
      split
      · exact hc
      · exact hc
    have h2 : Safe (if s.pendLoad = true then
        loadSlotX true (if s.pendSave = true then saveSlotX true s c .q else s) c .q
        else (if s.pendSave = true then saveSlotX true s c .q else s)) := by
      split
      · exact safe_loadSlotF _ h1 hc1
      · exact h1
    exact safe_same h2 rfl rfl rfl rfl rfl rfl rfl rfl

/-- `core_fault` from a safe state: the game is closed, the link is down, and
no dirty battery was dropped but the one a panic cut short (`faultLost`). -/
theorem safe_coreFault {s : St} (torn : Bool) (h : Safe s) : Safe (coreFault torn s) := by
  unfold coreFault
  have ho := h.noorphan
  have hl := h.nolost
  have hcr := h.nocrash
  have hu := h.seen
  have f := flushCur_other true s
  cases torn
  · exact safe_refresh (by simp [teardown, f.2.2.1, hcr]) (by simp [teardown, f.1, f.2.1, hl, ho, dirtyW])
      rfl (fun hk => absurd rfl hk) (by simp [teardown, f.2.2.2, hu])
  · exact safe_refresh (by simp [teardown, hcr]) (by simp [teardown, hl, ho, dirtyW])
      rfl (fun hk => absurd rfl hk) (by simp [teardown, hu])

theorem closeSetup_idle {l : Link} (h : closeSetup l ≠ .idle) : l ≠ .idle := by
  intro hl; subst hl; exact h rfl

theorem safe_bodyF {s : St} (e : Ev) (h : Safe s) : Safe (body true s e) := by
  cases e with
  | frame due early late => exact safe_frameF due early late h
  | peerGone =>
    simp only [body, ↓reduceIte]
    split
    · exact ⟨h.nocrash, by simp [teardown, h.nolost, h.noorphan, dirtyW], rfl,
        fun hk => absurd rfl hk, h.grid, h.seen⟩
    · exact h
  | pend =>
    simp only [body]
    have h0 : Safe { s with pc := .input } := safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
    split
    · exact safe_processPendingF h0
    · exact h0
  | fault torn =>
    simp only [body, ↓reduceIte]
    exact safe_coreFault torn h
  | drop p => exact safe_loadRomF p h
  | ctrlR =>
    simp only [body, resetX, ite_true]
    split
    · exact safe_loadRomF _ h
    · exact h
  | ctrlP => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | ctrlS =>
    simp only [body]
    split
    · exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact h
  | ctrlL =>
    simp only [body]
    split
    · split
      · exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
      · exact h
    · exact h
  | quit => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | rewindKey b => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | endInput => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | service peer =>
    simp only [body]
    have h0 : Safe { s with pc := .present } := safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
    split
    · rename_i a hk
      have hg : isGba { s with pc := .present } = true := h.linkGba (by rw [hk]; simp)
      split
      · rename_i hn
        simp [hg] at hn
      · split
        · rw [finishLinkX_gba _ hg]
          exact ⟨h.nocrash, h.nolost, h.noorphan, fun _ => hg, h.grid, h.seen⟩
        · exact h0
    · exact h0
  | recent i =>
    simp only [body]
    split
    · exact safe_loadRomF _ h
    · exact h
  | openFile p => exact safe_loadRomF p h
  | clear => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | reset =>
    simp only [body, resetX, ite_true]
    split
    · exact safe_loadRomF _ h
    · exact h
  | exit => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | quickSave =>
    simp only [body]
    split
    · exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact h
  | quickLoad =>
    simp only [body]
    split
    · split
      · exact h
      · exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact h
  | ssOpen =>
    simp only [body]
    split
    · exact safe_refresh h.nocrash h.nolost h.noorphan h.linkGba h.seen
    · exact h
  | ssClose =>
    exact ⟨h.nocrash, h.nolost, h.noorphan, h.linkGba, (fun hw => by simp [body] at hw), h.seen⟩
  | ssSave i =>
    simp only [body]
    split
    · split
      · exact safe_refresh h.nocrash h.nolost h.noorphan h.linkGba h.seen
      · exact h
    · exact h
  | ssDelete i =>
    simp only [body]
    split
    · rename_i c hc
      split
      · rename_i hw
        have hw' : s.ssWin = true := by simp at hw; exact hw.1
        have hsh : s.ssShows = some (stKeyX true c.rom) := by rw [h.grid hw', hc]; rfl
        exact safe_refresh h.nocrash h.nolost h.noorphan h.linkGba (by simp [hsh, h.seen])
      · exact h
    · exact h
  | ssLoad i =>
    simp only [body]
    split
    · rename_i c hc
      split
      · exact safe_loadSlotF _ h hc
      · exact h
    · exact h
  | linkOpen =>
    simp only [body, ↓reduceIte]
    split
    · split
      · exact ⟨h.nocrash, h.nolost, h.noorphan, fun hk => h.linkGba (closeSetup_idle hk),
          h.grid, h.seen⟩
      · refine ⟨h.nocrash, h.nolost, h.noorphan, ?_, h.grid, h.seen⟩
        intro hk
        show isGba s = true
        cases hcl : (s.link == .idle && isGba s)
        · rw [hcl] at hk; exact h.linkGba hk
        · simp at hcl; exact hcl.2
    · exact h
  | linkHost =>
    simp only [body]
    split
    · rename_i hc
      have hg : isGba s = true := by simp at hc; exact hc.1.2
      exact ⟨h.nocrash, h.nolost, h.noorphan, fun _ => hg, h.grid, h.seen⟩
    · exact h
  | linkClose =>
    simp only [body, ↓reduceIte]
    exact ⟨h.nocrash, h.nolost, h.noorphan, fun hk => h.linkGba (closeSetup_idle hk),
      h.grid, h.seen⟩
  | disconnect =>
    simp only [body]
    split
    · exact ⟨h.nocrash, by simp [teardown, h.nolost, h.noorphan, dirtyW], rfl,
        fun hk => absurd rfl hk, h.grid, h.seen⟩
    · exact h
  | endPresent => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
  | loopTop =>
    simp only [body]
    split
    · exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl
    · exact safe_exitF h
  | rmFile p => exact safe_same h rfl rfl rfl rfl rfl rfl rfl rfl

theorem safe_stepF {s : St} (e : Ev) (h : Safe s) : Safe (stepF s e) := by
  unfold stepF stepX
  split
  · exact safe_bodyF e h
  · exact h

theorem safe_init (rs : List Path) : Safe (initR rs) where
  nocrash := rfl
  nolost := rfl
  noorphan := rfl
  linkGba := fun hk => absurd rfl hk
  grid := fun hw => by cases hw
  seen := rfl

/-- **The Rust is safe on every path it has here:** no crash, no dirty
battery dropped on a switch, at quit or by a core panic outside a battery
write, the link never drives a core that is not the app's (and is set up or
up only with a GBA game in), the Save States grid always shows the running
game's slots, and Delete never removes a file the grid did not show. -/
theorem fixF_safe {s : St} (h : ReachableF s) : Safe s := by
  induction h with
  | init rs => exact safe_init rs
  | step e _ ih => exact safe_stepF e ih

theorem savePendingF_nextId (s : St) : (savePendingF s).nextId = s.nextId := by
  unfold savePendingF; split
  · split <;> rfl
  · rfl

theorem savePendingF_link (s : St) : (savePendingF s).link = s.link := by
  unfold savePendingF; split
  · split <;> rfl
  · rfl

theorem refresh_link (fix : Bool) (s : St) : (refreshX fix s).link = s.link := by
  unfold refreshX; split <;> rfl

theorem driven_of_link_idle {t : St} (h : t.link = .idle) : driven t = t.cur := by
  unfold driven; rw [h]; rfl

/-- Reset restarts the running game (whatever became of `recents`), and the
fresh core is the one the loop runs. -/
theorem resetF_restarts {s : St} (h : ReachableF s) (hpc : s.pc = .input) {c : Core}
    (hc : s.cur = some c) (hp : ∀ p, s.curPath = some p → s.present p = true) :
    ∃ c', (stepF s .ctrlR).cur = some c' ∧ c'.game = c.game ∧ c'.rom = c.rom ∧
      c'.id ≠ c.id ∧ driven (stepF s .ctrlR) = some c' := by
  have K := keep_reachableF h
  obtain ⟨hid, hg, _⟩ := K.core c hc
  obtain ⟨p, hcp, hro⟩ := K.path c hc
  have hstep : stepF s .ctrlR = loadRomX true s p := by
    simp [stepF, stepX, accepts, Ev.phase, hpc, body, resetX, hcp]
  rw [hstep]
  unfold loadRomX
  simp only [hp p hcp, hro, hg, Bool.true_eq_false, ite_false, ite_true]
  rw [refresh_cur]
  refine ⟨_, rfl, rfl, rfl, ?_, ?_⟩
  · dsimp only [swapIn]
    rw [dropCur_nextId, flushCur_nextId, savePendingF_nextId]
    show (flushCur true _).nextId ≠ c.id
    rw [flushCur_nextId]
    exact Nat.ne_of_gt hid
  · have hl : (refreshX true (swapIn (dropCur (flushCur true (savePendingF (teardown (flushCur true
        { s with present := upd s.present c.rom true }))))) p c.rom c.game)).link = .idle := by
      rw [refresh_link]
      show (dropCur _).link = .idle
      rw [dropCur_link, flushCur_link, savePendingF_link]
      rfl
    rw [driven_of_link_idle hl, refresh_cur]
    rfl

/-! ### The counterexamples, replayed against the Rust -/

theorem regress_gba_switch_drops_dirty_battery :
    let s := runF init (iter idle [.drop .aGba] [] ++ iter wLate [.drop .bGba] [])
    s.lost = false ∧ s.sav .rA = some ⟨.A, 1⟩ := by decide

theorem regress_gba_quit_drops_dirty_battery :
    let s := runF init (iter idle [.drop .aGba] [] ++ iter wLate [.quit] [])
    s.pc = .done ∧ s.lost = false ∧ s.sav .rA = some ⟨.A, 1⟩ := by decide

theorem regress_gba_paused_state_load_not_persisted :
    let s := runF init (pausedLoadTrace .aGba)
    s.lost = false ∧ s.sav .rA = some ⟨.A, 0⟩ := by decide

theorem regress_empty_gb_crashes :
    let s := runF init (iter idle [.drop .aGba] [] ++ iter idle [.drop .eGb] [])
    s.crashed = false ∧ s.cur.map Core.game = some .A ∧ s.recents = [.aGba] := by decide

theorem regress_readonly_gba_crashes :
    let s := runF init (iter idle [.drop .roGba] [] ++ [wEarly])
    s.crashed = false := by decide

theorem regress_reset_while_linked_runs_outgoing_core :
    let s := runF init (linkA ++ iter idle [.ctrlR] [] ++ iter wEarly [] [])
    s.link = .idle ∧ s.orphan = none ∧ s.cur.map Core.id = some 2 ∧
    (driven s).map Core.id = some 2 ∧ s.cur.bind Core.ram = some ⟨.A, 0⟩ := by decide

theorem regress_gb_switch_keeps_link :
    let s := runF init gbWhileLinked
    s.link = .idle ∧ s.orphan = none ∧ (runF s [.rewindKey true]).rewinding = true := by decide

theorem regress_link_setup_crash_after_gb_switch :
    let s := runF init (iter idle [.drop .aGba] [.linkOpen] ++
                        [idle, .pend, .drop .cGb, .endInput, .service true])
    s.crashed = false ∧ s.link = .idle := by decide

theorem regress_quit_leaves_link_up :
    let s := runF init (linkA ++ iter idle [.quit] [])
    s.pc = .done ∧ s.link = .idle ∧ s.lost = false := by decide

theorem regress_save_states_grid_stale_delete :
    let s := runF init (iter idle [.drop .bGba] [.ssOpen, .ssSave .s1, .ssClose] ++
                        iter idle [.drop .aGba] [.ssOpen, .ssSave .s1] ++
                        iter idle [.drop .bGba] [])
    s.unseenDelete = false ∧ s.ssShows = some .bGba := by decide

theorem regress_reset_after_clear_is_noop :
    let s := runF init (iter idle [.drop .aGba] [.clear] ++ iter wEarly [] [])
    ((stepF (runF s [idle, .pend]) .ctrlR).cur.map Core.id) = some 2 := by decide

theorem regress_quick_slot_delete_undone :
    let s := runF init delQuickTrace
    s.states .aGba .q = none ∧ s.pendSave = false := by decide

theorem regress_quick_save_lost_at_quit :
    let s := runF init (iter idle [.drop .aGba] [] ++ iter idle [.ctrlS, .quit] [])
    s.pc = .done ∧ s.states .aGba .q ≠ none := by decide

theorem regress_quick_save_dropped_by_switch :
    let s := runF init (iter idle [.drop .aGba] [] ++ iter idle [.ctrlS, .drop .bGba] [] ++
                        iter idle [] [])
    (s.states .aGba .q).map Snap.game = some .A ∧ s.states .bGba .q = none := by decide

/-- `state_file_name` adds the ROM identity: A's and X's Quick slots are two
files. -/
theorem regress_state_slot_shared_by_file_name :
    let s1 := runF init (iter idle [.drop .aGba] [.quickSave] ++ iter idle [.drop .xGba] [.quickSave])
    let s2 := runF s1 (iter idle [] [])
    (s2.states .aGba .q).map Snap.game = some .A ∧ (s2.states .xGba .q).map Snap.game = some .X := by
  decide

/-- `zip_cache_dir`: the zip typed relative and dragged absolute is one
folder, so the save made through one is there through the other. -/
theorem regress_zip_identity_split :
    let s := runF init (iter idle [.drop .zRel] [] ++ iter wEarly [.drop .zAbs] [])
    s.cur.map Core.game = some .Z ∧ s.cur.bind Core.ram = some ⟨.Z, 0⟩ ∧
    s.sav .zcCan = some ⟨.Z, 0⟩ := by decide

/-- Same stem, other extension still shares one `.sav` in the Rust
(`change_file_ext`), as in every emulator. -/
theorem battery_shared_by_stem_kept :
    let s1 := runF init (iter idle [.drop .pGb] [] ++ iter wEarly [.drop .pGbc] [])
    let s2 := runF s1 [wEarly]
    s1.cur.map Core.game = some .P2 ∧ s1.cur.bind Core.ram = some ⟨.P1, 0⟩ ∧
    s2.sav .rP = some ⟨.P2, 2⟩ := by decide

/-! ### A core panic (`core_fault`) -/

/-- A panic after the cart wrote its battery: the write reaches disk, the
game closes, the app runs on, and Reset has nothing to reload. -/
theorem fault_keeps_save :
    let s := runF init (iter idle [.drop .aGba] [] ++ [wLate, .fault false])
    s.crashed = false ∧ s.lost = false ∧ s.faultLost = false ∧ s.cur = none ∧
    s.curPath = none ∧ s.sav .rA = some ⟨.A, 1⟩ ∧ (stepF (runF s [.pend]) .ctrlR).cur = none := by
  decide

/-- A panic inside the battery write: the file keeps the last complete write,
and the one being made is gone (what `core_fault` tells the player). -/
theorem fault_in_write_keeps_last_write :
    let s := runF init (iter idle [.drop .aGba] [] ++ iter wEarly [] [] ++ [wLate, .fault true])
    s.crashed = false ∧ s.lost = false ∧ s.faultLost = true ∧ s.cur = none ∧
    s.sav .rA = some ⟨.A, 0⟩ := by decide

/-- A panic while linked ends the link too (the friend hears BYE). -/
theorem fault_ends_link :
    let s := runF init (linkA ++ [wEarly, .fault false])
    s.link = .idle ∧ s.orphan = none ∧ s.cur = none ∧ s.sav .rA = some ⟨.A, 0⟩ := by decide

/-! ### The keys -/

theorem stateKeyF_separates : stKeyX true .aGba ≠ stKeyX true .xGba := by decide

/-- Two paths share state slots in the Rust only if they hold the same game. -/
theorem stateKeyF_game {p q : Path} (h : stKeyX true p = stKeyX true q) : gameOf p = gameOf q := by
  cases p <;> cases q <;> first | rfl | (simp [stKeyX, stateKey] at h)

theorem zipKeyF_one_identity : extractX true .zRel = extractX true .zAbs := rfl

end DesktopState.GameLifecycle
