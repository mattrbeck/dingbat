-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models rust/crates/dingbat-desktop/src/app_load.rs: flush_saves load_rom reset_game current_rom_path cheat_file_path save_cheats load_cheats on_cheats_changed state_file_path state_slot_read_path save_state_slot load_state_slot delete_state_slot refresh_state_slots process_pending_saves process_pending_state
-- @models rust/crates/dingbat-desktop/src/pending.rs: slot_save slot_delete states_due clear
-- @models rust/crates/dingbat-desktop/src/app_ui.rs: render_state_notice poll_battery_notice render_battery_notice render_imgui
-- @models rust/crates/dingbat-desktop/src/app_input.rs: handle_input open_dropped
-- @models rust/crates/dingbat-desktop/src/app_netlink.rs: teardown_netlink link_mid_frame service_netlink service_link_setup linked_now render_netlink_linked
-- @models rust/crates/dingbat-desktop/src/app_fault.rs: save_writer fault_install core_fault guard_core
-- @models rust/crates/dingbat-desktop/src/main.rs: main on_open on_save on_load on_delete
-- @models rust/crates/dingbat-desktop/src/save_states_widget.rs: mark_stale render_save_states_widget
-- @models rust/crates/dingbat-desktop/src/notice.rs: modal_key render_notice
-- @models rust/crates/dingbat-desktop/src/persist.rs: poll dismiss state_file_name legacy_state_file_name state_read_path state_delete_paths
-- @models rust/crates/dingbat-desktop/src/game_load.rs: flush_batteries extract_zip_rom zip_cache_dir
-- @models rust/crates/dingbat-desktop/src/game_lock.rs: files_key states_key try_lock claim claim_files claim_states release abandon commit_one commit
-- @models rust/crates/dingbat-core/src/common/atomicfile.rs: write_save_file write_file_atomic write_file_atomic_staged
-- @models rust/crates/dingbat-desktop/src/config.rs: load_config_file load_config save_config_file save_config move_aside
-- @models rust/crates/dingbat-core/src/common/serialize.rs: parse_state_payload read_state_payload write_state_file
-- @models rust/crates/dingbat-core/src/gba/storage.rs: write_save
-- @models rust/crates/dingbat-core/src/gba/gba.rs: new_storage handle_saves
-- @models rust/crates/dingbat-core/src/gb/gb.rs: mbc_save mbc_load handle_saves
-- @models rust/crates/dingbat-core/src/common/serialize.rs: save_state load_state apply_checked
-- @models rust/crates/dingbat-core/src/gb/mbc/mbc.rs: load_cartridge
-- @models rust/crates/dingbat-core/src/gba/netlink.rs: step_frame_for mid_frame_net_link

/-
# Desktop: what the native app writes to disk for a game, and when

Models the Rust desktop app at 198ef2dae (2026-12-16). The model was first
written against the Nim app at a2e038f82; `real` is that code, kept for its
counterexamples, and `fixed` is the Rust as it is now; `fixedPrev` is the
Rust at 7d69f19a, kept for `bug_window_save_while_parked`, and `fixed879`
the Rust at 879966bdb, kept for `bug_delete_undone_by_queued_save` and
`bug_queued_save_lost_at_quit`, and `fixed017` the Rust at 017af9e56, kept
for `bug_delete_undone_by_waiting_quick_save`. Functions are named, not line
numbers.

879966bdb: the Save States window's Save, while the linked frame is parked
on the peer, is queued (`Pending::slot_save`, `pending.slots`) and written
when the frame is whole, by `process_pending_saves` (from
`process_pending_state`, or from `load_rom` for the outgoing game);
`core_fault` and `load_rom` clear it (`pending.clear()`). The pending flags
are one `Pending` (pending.rs); `states_due` is the old test plus a queued
slot.

017af9e56: the window's Delete drops a Save waiting for its slot
(`Pending::slot_delete`, from `on_delete`, before the file goes); `main`
runs `guard_core(app, process_pending_saves)` after its loop's teardown,
before `flush_saves`; a queued Save that fails sets the state notice (the
modal) instead of the window's line. 198ef2dae: a Delete of the Quick slot
(0) also drops a waiting Quick Save (`slot_delete` clears `save`).

Everything the desktop persists for a game, and the loop phases that write or
read it:

* **Battery save** `<rom path minus extension>.sav` (`new_storage`,
  `load_cartridge`). The core reads it once, when it is built (`new_storage`,
  `mbc_load`; any length, `min(len, chip size)` bytes). A running core
  rewrites the whole file from its `Saves` event, once per emulated frame
  while the RAM is dirty: GBA `handle_saves` -> `write_save`, GB
  `handle_saves` -> `mbc_save`, both through `write_save_file`, which the
  desktop points at `app_fault.rs` `save_writer` -> `write_file_atomic`
  (temp file, fsync, rename). A failed write keeps the RAM dirty (retried
  next frame) and sets `save_error`, which `poll_battery_notice` shows once
  until a write lands. `flush_saves` -> `flush_batteries` flushes both cores
  in `load_rom` and after the loop.
* **Save states** `config_dir/states/<rom file name>-<identity>[.slotN].state`
  (`state_file_path`, persist.rs `state_file_name`; the identity hashes the
  whole ROM). `save_state_slot` -> core `save_state` -> `write_state_file`
  (`write_file_atomic`), false on any error. `load_state_slot` refuses while
  linked, then core `load_state` -> `read_state_payload` ->
  `parse_state_payload`: refused (`StateError`, nothing changed) when
  missing, cut short, damaged, or made for another cart; an applied state
  marks the battery dirty and `load_state_slot` clears the rewind ring
  (and thaws a GBA clock the state froze; clocks are not modelled). The
  cores' `save_state` / `load_state` are serialize.rs `StateCore`'s, one
  copy for GB and GBA (fe175b2d).
  `state_slot_read_path` also reads an older build's name when it names this
  cart; never written.
* **Cheats** `<rom path minus extension>.cht` (`cheat_file_path`), read by
  `load_rom` (`load_cheats`), rewritten by `on_cheats_changed` ->
  `save_cheats` (`write_file_atomic`, no fsync), removed when the list is
  empty.
* **Config** `dingbat.json`: `load_config` once in `main` (an unparsable file
  is moved to `.bad`); the command line's BIOS choices go to
  `app.boot_overrides`, never into the config. `save_config_file` re-reads
  the file and writes only the keys this window changed since it last read
  or wrote it, atomically; called from `load_rom` (recents) and every
  settings change. Since 5e1ac3fb the file is JSON read by serde_json and
  the module is dingbat-desktop's config.rs; the merge, the atomic write and
  the move aside are the same code, so `cfg_ok` stands. A file serde_json
  refuses (a comment, a trailing comma) is unparsable, as a damaged YAML
  file was.
* **Locks** (game_lock.rs): `load_rom` takes an OS lock on the game's
  `.sav`/`.cht` (`claim_files`, before the new core reads the `.sav`) and on
  its slots (`claim_states`, once the core says what cart it is); refused
  when another live window holds either. The window's old locks go at
  `commit`, once the new game is in; the OS drops them when the process ends.

The main loop (`main`) runs these phases in order: the core's frame (or a
rewind pop), `service_netlink`, `process_pending_state` (skipped while the
linked core is parked inside a frame: `link_mid_frame`),
`poll_battery_notice`, `handle_input`, `update_link_auto` and
`service_link_setup`, then, when a present is due, `render_imgui`: the menu,
the file explorer, the notices, the Save States window
(`render_save_states_widget` and the `SaveStatesHost` callbacks in main.rs),
the Link Cable window. After the loop: the link ends (a torn frame is
finished), the saves pending are written (`process_pending_saves`, under
`guard_core`), then `flush_saves`.

## Model

`pc` is the loop's program counter per process. An event is accepted only in
the phase where the code receives it: SDL keys and drops in `input`, a new
link in `link`, menu clicks in `menu`, Save States / Link window clicks in
`win` (after the window's render entry, `mDone`, has run its `on_open`
refresh). Anything else leaves the state unchanged.

There are **two processes** (`app false`, `app true`) sharing one file
system: the Link Cable window pairs two windows on one computer, and nothing
but the locks stops both from loading the same ROM. Their events interleave
freely.

The environment chooses each write's outcome (`Io`): it succeeds, the open
fails (`denied`: a read-only folder or file), it fails part way (`full`), or
the machine loses power part way (`power`: every process stops).

A `Fix` selects the code. `real` (every flag false) is the Nim at
a2e038f82; each flag is one change since, and `fixed` (every flag true) is
the Rust at 198ef2dae. `fixed017` is the Rust at 017af9e56: `quickDrop`
off. `fixed879` is the Rust at 879966bdb: `waitFix` off too. `fixedPrev`
is the Rust at 7d69f19a: `parkGate` off too.

| flag | change | closes | proved by |
|---|---|---|---|
| `linkGate` | `load_state_slot` refuses while linked; File > Quick Load and the window's Load are greyed | `bug_menu_quick_load_while_linked`, `bug_window_load_while_linked`, `bug_quick_load_races_link` | `loads_ok` |
| `staleView` | `load_rom` calls `mark_stale` | `bug_window_shows_previous_games_slots`, `bug_window_delete_hidden_slot` | `fi_ok` (`ViewJ`, `blind = []`) |
| `identity` | slot files are named by file name and ROM identity (`state_file_name`); an older name is only read, and only when the state names this cart | `bug_same_name_state_overwritten` | `st_ok` |
| `lock` | `load_rom` refuses a ROM whose `.sav`/`.cht` (same folder, same name minus extension) or slots (same file name, same identity) another live window holds | `bug_two_windows_lost_update` | `fi_ok` (`Excl`, `BaseJ`, `clobbers = []`), `two_windows_distinct` |
| `catchIo` | both cores catch a battery write error, keep the RAM dirty and set `save_error`, which the app shows until a write lands (`batErr`) | `bug_gba_save_error_crashes`, `gb_save_error_unseen` | `clean_ok`, `regress_gba_save_error` |
| `flushGba` | `flush_batteries` flushes the GBA battery too, at a switch and at quit | `bug_gba_quit_drops_battery` | `clean_ok` |
| `atomic` | every persisted file goes through `write_file_atomic`; a failed Quick Save says the slot is unchanged (`QUICK_SAVE_FAILED`) | `bug_truncated_sav_accepted`, `bug_failed_quick_save_destroys_previous`, `failed_quick_save_silent` | `clean_ok`, `regress_failed_quick_save_says_so` |
| `cliOver` | CLI BIOS flags stay in `boot_overrides`; `save_config_file` writes only the keys its window changed | `bug_cli_flag_persisted`, `bug_two_windows_config_lost` | `cfg_ok` |
| `rewindClear` | an applied state load clears `app.rewind` | `bug_rewind_crosses_state_load` | `rewind_ok` |
| `finishFrame` | a linked frame parks on the peer and hands back (`step_frame_for`); `teardown_netlink` runs a frame the link left torn to its end; pending states wait while parked (`link_mid_frame`) | `bug_state_saved_mid_frame` | `regress_mid`, `parked_quick_save_waits` |
| `loadEnds` | `load_rom` ends the link (finishing a torn frame) and writes the saves pending for the outgoing game (`process_pending_saves`) before it goes | | `switch_ends_link_and_saves`, `queued_save_written_by_switch`; the sections below hold with it |
| `coreFault` | a core's panic is caught (`caught`, `guard_core`) and `core_fault` closes the game: battery flushed, link ended, core and pending saves dropped | | `queued_save_dropped_by_fault`; the sections below hold with it |
| `parkGate` | 879966bdb: the Save States window's Save waits while the linked frame is parked (`Pending::slot_save`) and is written at the frame's end | `bug_window_save_while_parked` (on `fixedPrev`) | `mid_ok`, `regress_park`, `queue_ok` |
| `waitFix` | 017af9e56: Delete drops its slot's waiting Save (`slot_delete`); `main` writes what waits after its loop; a waiting Save's failure is the modal | `bug_delete_undone_by_queued_save`, `bug_queued_save_lost_at_quit` (on `fixed879`) | `delete_kept`, `regress_delete_kept`, `quit_ok`, `regress_quit_writes`, `queued_save_failure_shown` |
| `quickDrop` | 198ef2dae: Delete of the Quick slot drops a waiting Quick Save too | `bug_delete_undone_by_waiting_quick_save` (on `fixed017`) | `delete_kept`, `regress_delete_quick_kept` |

`loads_ok` holds for any `Fix`. `clean_ok`, `cfg_ok`, `st_ok`, `rewind_ok`,
`fi_ok`, `two_windows_distinct`, `mid_ok` (no state is written from a core
stopped inside a frame), `queue_ok` (a queued Save is always for the game
loaded now, so it lands in that game's slot), `delete_kept` (no Save the
window queued before a Delete of its slot, and no Quick Save asked for
before a Delete of the Quick slot, still waits) and `quit_ok` (Quit writes
the pending Quick Save and every queued Save, each to the slot of the game
it was asked in, and leaves nothing waiting; a core fault drops them, by
design) hold for `fixed`, the Rust as it is.

## Abstractions (and why they do not change the properties)

* A ROM is its folder, its name, its extension and its contents (`game`, which
  stands both for the cartridge and for its save-state ROM identity; distinct
  games are assumed to hash differently). A zip is its cache folder
  (`zip_cache_dir`: keyed by the zip's canonical path) and its inner entry's
  name, which is what `state_file_path` sees.
* Battery RAM is a `Bat`: the game that wrote it, a version stamp from a global
  clock, and whether it is whole. A core is its game, a timeline id (fresh at
  every boot and state load), its battery RAM and the dirty flag.
* A frame's `Saves` flush is placed at the start of the frame, before the
  frame's own RAM writes (`w`). The event recurs every 280896 cycles (70224
  for GB) from boot, once per frame at a fixed phase, so this is the same
  behaviour as a write after it in the previous frame.
* Frame pacing, turbo, frame advance and the 33 ms rewind cadence only decide
  whether a phase-1 event is a frame, a pop or `idle`; all three are allowed
  whenever the code would allow them (frame advance: a frame while paused and
  not linked). The rewind ring pushes after every frame (`maybe_push` pushes
  every Nth, a subset).
* A linked frame that parks on the peer (`linkPark`) stops inside the frame;
  the next `frame` finishes it. The part that ran writes no battery RAM here,
  nor does the rest of a torn frame that `teardown_netlink` finishes.
  `load_rom` builds the new core (which reads the `.sav`) before that
  teardown and its second `flush_saves`; with that abstraction the order
  does not matter (the first flush left the RAM clean). In the code a Reset
  while parked can boot on a `.sav` that the torn frame's rest then
  rewrites; see the report.
* `flush_saves` at a switch or quit is assumed to land (its failures are the
  frame flush's; a core dropped with its RAM unwritten loses it, and the
  notice has said so). The saves `load_rom` writes for the outgoing game
  are assumed to land too (a failure is `process_pending_state`'s, below).
  The writes of one `process_pending_saves` share one outcome (`Io`); every
  property is proved write by write, for any outcome, so this only narrows
  the traces. A queued Save that fails sets the state notice
  (`SLOT_SAVE_FAILED`), the modal (879966bdb: the window's own line, which
  `load_rom`'s `mark_stale` cleared before it was drawn; not modelled).
  The saves `main` writes after its loop are taken as landing too; a panic
  there is `core_fault`, which drops them, not modelled.
* `pending.slots` holds slot numbers; the model adds the game whose grid the
  Save was clicked in (a ghost), to state `queue_ok`. The ghost `gone`
  (the slot files the window deleted, less those a Save was asked for
  since: queued from the window, or a Quick Save for slot 0) states
  `delete_kept`.
* `main` after its loop is the phase `after`, passed through inside
  `loopEnd` (the link ends, `quitPend`, `flush_saves`); no event is taken
  there.
* Nine slots are any `Nat`. The thumbnail a slot shows is the file it was read
  from (`viewFiles`); `used` is `viewFiles k ≠ none`.
* ImGui's skip condition in `render_imgui` is `imguiSkipped` (every other
  window and notice closed); the menu is visible whenever the user moves the
  mouse, so menu clicks are allowed in every present. The state notice is
  modal: it blocks menu and window clicks until OK, Return or Escape
  (`noticeOk`). The other notices (battery, load, settings) are modal too and
  are not modelled; they only remove clicks. `WantCaptureKeyboard` only
  removes key events.
* `handle_input` also runs once more when the loop idles close to a paced
  slot; an event it takes is one the next iteration's input phase could take
  before the frame, as far as these files go.
* Config is two fields: `hle` (the BIOS mode the CLI can set) and `vol` (any
  GUI setting). Recents only ride along in the same write. The fullscreen
  flag `main` may write at start is one more key of the same kind.
* Netlink traffic, SIO, the peer, audio and video are not modelled: `linked`
  is `app.netlink.is_some()` (the gates also test `online_on`; an online
  session never stops inside a frame), `setup` is `app.link.setup != lsNone`,
  `linkLost` is `step_frame_for` returning `NetLinkError`, `linkPark` is it
  returning false (8 ms parked on the peer), and `disconnect` is the window's
  Disconnect or the peer's BYE (`service_netlink`).
* The config file and `.cht` are always written whole here; `.cht` is
  modelled only for its identity (`wrongCht`, the same name as the `.sav`).
  `save_cheats` does not fsync before its rename, so a power cut just after
  a cheat edit can leave an empty `.cht` on a file system that reorders
  (not modelled).
* The lock (`lock`) is the other process's `cur` while it is live: the
  claims and `commit` move the locks exactly where `cur` changes, and the OS
  drops them when the process ends (`dead`, `exited`). A folder is its real
  path, and on macOS and Windows case does not count (the keys fold it),
  which only refuses more. Not modelled: a lock file that cannot be made,
  where `load_rom` goes ahead unlocked.
* A core that panics (`app_fault.rs`, the packaged `desktop` profile) is
  `fault`, in the phases whose work is guarded (the frame and
  `service_netlink`, `process_pending_state`, `handle_input`): `core_fault`
  flushes its battery, ends the link, drops the core, the pending saves and
  the locks (`faultStep`). A panic inside the battery write itself leaves
  the file as it was and loses the RAM, as a `dead` process does here; not
  modelled. A panic outside a core's work (`render_imgui`) ends the process;
  its dirty battery RAM of the last frame is lost, like a `dead` process.
* Ghost fields (`base`, `gone`, `loads`, `clobbers`, `foreign`, `blind`, `dropped`,
  `truncs`, `crashes`, `staleRewind`, `midSaves`, `userHle`, `userVol`,
  `wrongBoot`, `wrongCht`) only record what happened; no code reads them.
-/
namespace DesktopState.SavePersistence

set_option linter.unusedSimpArgs false

/-! ## Maps -/

/-- `f` with `k ↦ v`. -/
def upd {κ α : Type} [DecidableEq κ] (f : κ → α) (k : κ) (v : α) : κ → α :=
  fun x => if x = k then v else f x

@[simp] theorem upd_same {κ α : Type} [DecidableEq κ] (f : κ → α) (k : κ) (v : α) :
    upd f k v k = v := by simp [upd]

theorem upd_apply {κ α : Type} [DecidableEq κ] (f : κ → α) (k : κ) (v : α) (x : κ) :
    upd f k v x = if x = k then v else f x := rfl

/-! ## Files and cores -/

/-- A ROM file on disk. -/
structure Rom where
  dir  : Nat   -- its folder (a zip: zip_cache_dir, keyed by the zip's canonical path)
  base : Nat   -- file name without extension (a zip: the inner entry's)
  ext  : Nat   -- 0 = .gba, 1 = .gb, 2 = .gbc
  game : Nat   -- its contents: the cartridge, and its state_rom_identity
deriving DecidableEq, Repr

/-- `build_core`: `.gb`/`.gbc` build a GB core, anything else a GBA core. -/
def Rom.gba (r : Rom) : Bool := r.ext == 0

/-- A battery file path: `<dir>/<base>.sav` (and `.cht`). -/
abbrev SavPath := Nat × Nat

/-- A save-state file name under `config_dir/states`: the ROM identity (0 in
    a2e038f82's names, which carried none), the ROM's file name (`base`,
    `ext`) and the slot. -/
abbrev StPath := Nat × Nat × Nat × Nat

/-- A battery image. -/
structure Bat where
  game  : Nat    -- the game whose cart RAM this is
  ver   : Nat    -- when it was written (global clock)
  whole : Bool   -- false: a write that stopped part way
deriving DecidableEq, Repr

/-- The emulator core (`app.gba_emu` / `app.gb_emu`), as far as persistence sees it. -/
structure Core where
  game  : Nat          -- the cart it was built for
  line  : Nat          -- timeline: fresh at boot and at every applied state load
  ram   : Option Bat   -- cart battery RAM (none = blank, no .sav read)
  dirty : Bool         -- gba `storage.dirty` / gb `cartridge.ram_dirty`
deriving DecidableEq, Repr

/-- A `.state` file. -/
structure StF where
  ident : Nat    -- the header's ROM identity
  core  : Core   -- the payload
  whole : Bool   -- false: cut short, a hash mismatch, or a body that does not
                 -- inflate (`parse_state_payload`: Truncated / Corrupt)
deriving DecidableEq, Repr

/-- `Config` (config.rs), the two fields that matter here. -/
structure Cfg where
  hle : Bool   -- use_hle / run_bios / hle_after_bios / bios_path: what the CLI can set
  vol : Nat    -- any GUI setting (volume, rewind, filter, ...)
deriving DecidableEq, Repr

def Cfg.dflt : Cfg := ⟨false, 0⟩

/-- Where a process's main loop is (`main`'s `while app.running`). -/
inductive Phase where
  | off     -- not running
  | emu     -- the core's frame under `caught`: rewind pop / one frame / nothing, then the rewind push
  | pend    -- service_netlink, then process_pending_state
  | input   -- handle_input (every queued SDL event)
  | link    -- update_link_auto, service_link_setup
  | pres    -- is a present due?
  | menu    -- render_imgui: menu bar, file explorer, notices
  | win     -- render_imgui: Save States and Link Cable windows
  | dead    -- killed: a2e038f82's uncaught exception, or the power went
  | after   -- `main` after its loop: the link ends, the saves pending, `flush_saves`
  | exited  -- left the loop normally
deriving DecidableEq, Repr

/-- What happens to one write. -/
inductive Io where
  | ok      -- written
  | denied  -- the open fails: read-only folder/file; nothing written, an error
  | full    -- the write fails part way (disk full): an error
  | power   -- the machine dies part way: every process gone
deriving DecidableEq, Repr

/-- One dingbat process's `App`, as far as this machine reads or writes it. -/
structure App where
  pc        : Phase
  cur       : Option Rom      -- current_rom_path(), emu_kind != ekNone
  core      : Option Core     -- app.gba_emu / app.gb_emu
  paused    : Bool            -- app.paused
  running   : Bool            -- app.running
  pendSave  : Bool            -- app.pending.save (Quick Save)
  pendLoad  : Bool            -- app.pending.load (Quick Load)
  slots     : List (Nat × Rom) -- app.pending.slots: the Save States window's Saves waiting
                              -- for the frame's end; the `Rom` is a ghost, the game whose
                              -- window the Save was clicked in
  linked    : Bool            -- app.netlink.is_some()
  setup     : Bool            -- app.link.setup != lsNone (auto-pair / host / join in progress)
  mid       : Bool            -- the core stopped inside a frame: parked on the peer
                              -- (link_mid_frame), or a2e038f82's torn frame after a link loss
  rewind    : List Core       -- app.rewind (newest first)
  rewinding : Bool            -- app.rewinding
  notice    : Bool            -- app.state_notice != "" (the modal)
  win       : Bool            -- app.save_states.window
  wasOpen   : Bool            -- save_states.was_open
  view      : Option Rom      -- whose slots the grid was last filled from (refresh_state_slots)
  viewFiles : Nat → Option StF -- slots[k]: the file each thumbnail/label was read from
  cfg       : Cfg             -- app.cfg
  over      : Bool            -- this run's CLI BIOS override (app.boot_overrides), never persisted
  batErr    : Bool            -- the core's `save_error` is set (the last battery write
                              -- failed), which the app shows (`poll_battery_notice`)
  base      : Option Bat      -- ghost: the .sav content this process last read or wrote
  gone      : List StPath     -- ghost: slot files this window's Delete removed, less those
                              -- a Save was asked for since (queued, or a Quick Save)

def App.off : App :=
  { pc := .off, cur := none, core := none, paused := false, running := true,
    pendSave := false, pendLoad := false, slots := [], linked := false, setup := false, mid := false,
    rewind := [],
    rewinding := false, notice := false, win := false, wasOpen := false, view := none,
    viewFiles := fun _ => none, cfg := Cfg.dflt, over := false, batErr := false, base := none,
    gone := [] }

structure St where
  app     : Bool → App             -- the two processes
  sav     : SavPath → Option Bat   -- .sav files
  cht     : SavPath → Option Nat   -- .cht files: the game whose cheat list it holds
  st      : StPath → Option StF    -- .state files
  cfgDisk : Option Cfg             -- dingbat.json
  clock   : Nat
  -- ghost state (not in the code; for stating properties)
  loads     : List (Bool × Rom × StF)          -- applied state loads: linked?, into, file
  wrongBoot : List (Rom × Bat)                 -- a core built on another game's .sav
  wrongCht  : List (Rom × Nat)                 -- a ROM that read another game's .cht
  clobbers  : List (SavPath × Option Bat × Bat) -- a .sav write over content its writer never saw
  foreign   : List (StPath × StF × StF)        -- a .state write over another game's state
  blind     : List StPath                      -- a window Save/Delete on a file its grid did not show
  dropped   : List Bat                         -- dirty battery RAM thrown away at a switch or quit
  truncs    : Nat                              -- writes that left a truncated file
  crashes   : Nat                              -- processes killed by an uncaught exception
  staleRewind : Nat                            -- rewind pops onto another timeline
  userHle   : Bool                             -- the BIOS mode the user last chose in Settings
  userVol   : Nat                              -- the GUI setting the user last chose
  midSaves  : Nat                              -- state files written from a core stopped mid-frame

def init : St :=
  { app := fun _ => App.off, sav := fun _ => none, cht := fun _ => none, st := fun _ => none,
    cfgDisk := none, clock := 1, loads := [], wrongBoot := [], wrongCht := [], clobbers := [],
    foreign := [], blind := [], dropped := [], truncs := 0, crashes := 0, staleRewind := 0,
    userHle := false, userVol := 0, midSaves := 0 }

/-- The code: every flag false is a2e038f82; `fixed` is the Rust at 198ef2dae. -/
structure Fix where
  linkGate    : Bool  -- no state load while linked, wherever it is asked for
  staleView   : Bool  -- load_rom marks the Save States window stale
  identity    : Bool  -- state files named by ROM identity and file name, not by file name alone
  lock        : Bool  -- a second window on a game's files is refused
  catchIo     : Bool  -- a GBA battery write error caught, like GB's
  flushGba    : Bool  -- the GBA battery is flushed at a switch and at quit, like GB's
  atomic      : Bool  -- every write goes to a temp file, then renames over
  cliOver     : Bool  -- CLI BIOS flags kept out of app.cfg; save_config writes only its keys
  rewindClear : Bool  -- an applied state load clears the rewind ring
  finishFrame : Bool  -- a linked frame may park on the peer; a torn frame is finished at teardown;
                      -- pending states wait while parked
  loadEnds    : Bool  -- load_rom ends the link and writes the outgoing game's pending saves
  coreFault   : Bool  -- a core's panic closes the game (core_fault), not the app
  parkGate    : Bool  -- the Save States window's Save waits out a parked linked frame (queued)
  waitFix     : Bool  -- 017af9e56: Delete drops its slot's waiting Save (`slot_delete`); `main`
                      -- writes what waits after its loop; a waiting Save's failure is the modal
  quickDrop   : Bool  -- 198ef2dae: Delete of the Quick slot (0) drops a waiting Quick Save too
deriving DecidableEq, Repr

def real : Fix :=
  ⟨false, false, false, false, false, false, false, false, false, false, false, false, false, false,
   false⟩
/-- The Rust at 7d69f19a (through 25fa12b58): the window's Save wrote a parked frame. -/
def fixedPrev : Fix :=
  ⟨true, true, true, true, true, true, true, true, true, true, true, true, false, false, false⟩
/-- The Rust at 879966bdb: the window's Save waits, but Delete and Quit pass it by. -/
def fixed879 : Fix :=
  ⟨true, true, true, true, true, true, true, true, true, true, true, true, true, false, false⟩
/-- The Rust at 017af9e56: Delete drops the window's waiting Save, not a Quick Save. -/
def fixed017 : Fix :=
  ⟨true, true, true, true, true, true, true, true, true, true, true, true, true, true, false⟩
/-- The Rust at 198ef2dae. -/
def fixed : Fix :=
  ⟨true, true, true, true, true, true, true, true, true, true, true, true, true, true, true⟩

/-! ## Paths -/

/-- `new_storage` / `load_cartridge`: `change_file_ext(rom_path, ".sav")`;
    `cheat_file_path` the same with `.cht`. -/
def savPath (r : Rom) : SavPath := (r.dir, r.base)

/-- `state_file_path`. a2e038f82: `config_dir/states/<rom file name>[.slotN].state`.
    Fixed (persist.rs `state_file_name`): `<rom file name>-<identity>[.slotN].state`,
    the identity a hash of the whole ROM file (`state_rom_identity`).
    `state_slot_read_path` also reads, never writes, an older build's
    `<rom file name>-<1 MB identity>[.slotN].state` (GBA) and
    `<rom file name>[.slotN].state` when the slot has no file of its own and
    that file names this cart (`state_read_path`; Delete removes them too,
    `state_delete_paths`). The model's `init` holds no such files (every run
    starts on an empty disk), so that fallback is not modelled; its loads are
    guarded by the same identity check as any other (`loads_ok`) and it never
    shows or deletes another game's file that says whose it is (an older
    build's GBA state names only its first 1 MB). `r.game` is the whole-ROM
    identity. -/
def stPath (fx : Fix) (r : Rom) (k : Nat) : StPath :=
  (if fx.identity then r.game else 0, r.base, r.ext, k)

/-! ## Helpers -/

def setA (s : St) (i : Bool) (a : App) : St := { s with app := upd s.app i a }

def live (a : App) : Bool :=
  match a.pc with
  | .off | .dead | .exited => false
  | _ => true

/-- Power lost: every process stops where it is. -/
def powerDown (s : St) : St := { s with app := fun j => { s.app j with pc := .dead } }

/-- How one write ended: written, failed, or the machine died. -/
inductive Out where
  | ok | raised | died
deriving DecidableEq, Repr

/-- One write of `v` to `k`: the new map and how it ended. a2e038f82
    truncated first. `atomic` (`write_file_atomic_staged`): a temp file
    `<path>.tmp<pid>`, written, fsynced (`sync`), renamed over; a failure
    removes the temp file and leaves the old one. -/
def wr {κ α : Type} [DecidableEq κ] (atomic : Bool) (f : κ → Option α) (k : κ) (v cut : α) :
    Io → (κ → Option α) × Out
  | .ok => (upd f k (some v), .ok)
  | .denied => (f, .raised)
  | .full => (if atomic then f else upd f k (some cut), .raised)
  | .power => (if atomic then f else upd f k (some cut), .died)

/-- Did this write leave a truncated file? -/
def cuts (atomic : Bool) : Io → Bool
  | .full | .power => !atomic
  | _ => false

/-- Did this write fail (and the process live on)? -/
def Io.raises : Io → Bool
  | .denied | .full => true
  | _ => false

/-- The per-frame battery flush (`Saves` event): GBA `handle_saves` ->
    `write_save`, GB `handle_saves` -> `mbc_save`, each through
    `write_save_file`. a2e038f82: the GBA write was not caught, and its
    error ended the process; GB's was caught and only logged. Fixed
    (`catchIo`): both match on the `io::Result`, keep the RAM dirty and set
    `save_error`, which `poll_battery_notice` shows until a write lands
    (`batErr`); the once-per-run notice and its dismissal (persist.rs `poll`,
    `dismiss`) are desktop_persist_test's. -/
def flushFrame (fx : Fix) (s : St) (i : Bool) (io : Io) : St :=
  let a := s.app i
  match a.cur, a.core with
  | some r, some c =>
    match c.dirty, c.ram with
    | true, some b =>
      let p := savPath r
      let s1 := { s with clobbers := if s.sav p = a.base then s.clobbers
                                     else s.clobbers ++ [(p, s.sav p, b)] }
      let w := wr fx.atomic s.sav p b { b with whole := false } io
      let s2 := { s1 with sav := w.1, truncs := s1.truncs + (if cuts fx.atomic io then 1 else 0) }
      let a2 := { a with base := w.1 p,
                         core := some (if w.2 = .ok then { c with dirty := false } else c),
                         batErr := fx.catchIo && w.2 = .raised }
      match w.2 with
      | .ok => setA s2 i a2
      | .raised =>
        if r.gba && !fx.catchIo then
          setA { s2 with crashes := s2.crashes + 1 } i { a2 with pc := .dead }  -- a2e038f82: uncaught
        else setA s2 i a2                                                       -- caught, RAM kept dirty
      | .died => powerDown s2
    | _, _ => s
  | _, _ => s

/-- The battery flush at a switch (`load_rom`) or at quit (after `main`'s
    loop): `flush_saves` -> `flush_batteries`. a2e038f82 flushed GB only
    (fixed, `flushGba`: both). Assumed to land (its failures are the frame
    flush's). -/
def flushOut (fx : Fix) (s : St) (i : Bool) : St :=
  let a := s.app i
  match a.cur, a.core with
  | some r, some c =>
    match c.dirty, c.ram with
    | true, some b =>
      if r.gba && !fx.flushGba then { s with dropped := s.dropped ++ [b] }
      else
        let p := savPath r
        let s1 := { s with clobbers := if s.sav p = a.base then s.clobbers
                                       else s.clobbers ++ [(p, s.sav p, b)] }
        setA { s1 with sav := upd s1.sav p (some b) } i
          { a with base := some b, core := some { c with dirty := false } }
    | _, _ => s
  | _, _ => s

/-- `o` holds something whose `g` is not `x`. -/
def differs {α : Type} (o : Option α) (g : α → Nat) (x : Nat) : Bool :=
  match o with
  | some v => g v != x
  | none => false

/-- The same `.sav` and `.cht`: game_lock.rs `files_key` (the folder, symlinks
    resolved, and the name minus the extension). -/
def sameFiles (r r' : Rom) : Bool := r.dir == r'.dir && r.base == r'.base

/-- The same save-state slots: game_lock.rs `states_key` (the file name and
    the ROM identity, in any folder). -/
def sameStates (r r' : Rom) : Bool := r.game == r'.game && r.base == r'.base && r.ext == r'.ext

/-- Two ROMs whose files would collide. -/
def conflict (r r' : Rom) : Bool := sameFiles r r' || sameStates r r'

/-- Fixed code only: the other process holds the lock `same` names for `r`.
    A lock is held from the load that took it until the process ends or its
    next successful switch: exactly while that process is live with the game
    as `cur` (`load_rom` `commit`s the new game's locks where `cur` changes). -/
def holds (s : St) (i : Bool) (same : Rom → Rom → Bool) (r : Rom) : Bool :=
  let o := s.app (!i)
  live o && (match o.cur with
    | some r' => same r r'
    | none => false)

/-- Ghost only: a core built on another game's battery file, a cheat list
    read from another game's `.cht`. -/
def noteBoot (s : St) (r : Rom) (ram : Option Bat) : St :=
  { s with
    wrongBoot := if differs ram Bat.game r.game then s.wrongBoot ++ [(r, ram.getD ⟨0, 0, true⟩)]
                 else s.wrongBoot
    wrongCht := if differs (s.cht (savPath r)) id r.game
                then s.wrongCht ++ [(r, (s.cht (savPath r)).getD 0)] else s.wrongCht }

@[simp] theorem noteBoot_app (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).app = s.app := rfl
@[simp] theorem noteBoot_sav (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).sav = s.sav := rfl
@[simp] theorem noteBoot_st (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).st = s.st := rfl
@[simp] theorem noteBoot_cht (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).cht = s.cht := rfl
@[simp] theorem noteBoot_clock (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).clock = s.clock := rfl
@[simp] theorem noteBoot_cfgDisk (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).cfgDisk = s.cfgDisk := rfl
@[simp] theorem noteBoot_loads (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).loads = s.loads := rfl
@[simp] theorem noteBoot_clobbers (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).clobbers = s.clobbers := rfl
@[simp] theorem noteBoot_foreign (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).foreign = s.foreign := rfl
@[simp] theorem noteBoot_blind (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).blind = s.blind := rfl
@[simp] theorem noteBoot_dropped (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).dropped = s.dropped := rfl
@[simp] theorem noteBoot_truncs (s : St) (r : Rom) (b : Option Bat) : (noteBoot s r b).truncs = s.truncs := rfl
@[simp] theorem noteBoot_crashes (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).crashes = s.crashes := rfl
@[simp] theorem noteBoot_staleRewind (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).staleRewind = s.staleRewind := rfl
@[simp] theorem noteBoot_userHle (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).userHle = s.userHle := rfl
@[simp] theorem noteBoot_userVol (s : St) (r : Rom) (b : Option Bat) :
    (noteBoot s r b).userVol = s.userVol := rfl

/-- `save_state_slot` -> core `save_state` -> `write_state_file`, false on any
    error. a2e038f82 wrote the file in place; fixed (`atomic`) through
    `write_file_atomic`. The file is one write of one image. A state written
    from a core stopped inside a frame is counted (`midSaves`). -/
def saveSlot (fx : Fix) (s : St) (i : Bool) (k : Nat) (io : Io) : St :=
  let a := s.app i
  match a.cur, a.core with
  | some r, some c =>
    let p := stPath fx r k
    let f : StF := ⟨r.game, c, true⟩
    let s1 := { s with foreign := if differs (s.st p) StF.ident r.game
                                  then s.foreign ++ [(p, (s.st p).getD f, f)] else s.foreign }
    let w := wr fx.atomic s.st p f { f with whole := false } io
    let s2 := { s1 with st := w.1, truncs := s1.truncs + (if cuts fx.atomic io then 1 else 0),
                        midSaves := s1.midSaves + (if a.mid then 1 else 0) }
    if w.2 = .died then powerDown s2 else s2
  | _, _ => s

/-- The window's queued Saves, in order (`process_pending_saves`' loop):
    `save_state_slot` for each slot, at whatever game is loaded now, then
    `mark_stale`. A failure: 879966bdb set the window's own line under the
    grid (not modelled); 017af9e56 (`waitFix`) sets `SLOT_SAVE_FAILED` as
    the state notice, the modal. A power cut stops the rest. -/
def saveQ (fx : Fix) (i : Bool) (io : Io) : St → List (Nat × Rom) → St
  | s, [] => s
  | s, p :: q =>
    let s1 := saveSlot fx s i p.1 io
    if (s1.app i).pc = .dead then s1
    else saveQ fx i io (setA s1 i { s1.app i with wasOpen := false,
                                                  notice := (s1.app i).notice || (fx.waitFix && io.raises) }) q

/-- `process_pending_saves`: the pending Quick Save (slot 0; fixed,
    `atomic`: a failure sets `QUICK_SAVE_FAILED`), then the Saves the window
    queued (`pending.slots`). Both are taken (cleared) first. The writes of
    one call share one outcome `io`: every property below is proved write by
    write, for any outcome. -/
def quickSave (fx : Fix) (s : St) (i : Bool) (io : Io) : St :=
  let a := s.app i
  let s0 := setA s i { a with pendSave := false, slots := [] }
  if a.pendSave then
    let s' := saveSlot fx s0 i 0 io
    setA s' i { s'.app i with wasOpen := false,              -- mark_stale
                              notice := (s'.app i).notice || (fx.atomic && io.raises) }
  else s0

def pendSaves (fx : Fix) (s : St) (i : Bool) (io : Io) : St :=
  let s1 := quickSave fx s i io
  if (s1.app i).pc = .dead then s1 else saveQ fx i io s1 (s.app i).slots

/-- `load_rom`, the outgoing game's last steps once the new one is let
    through (fixed, `loadEnds`): the link ends (`link_auto_stop`,
    `link_cancel_setup`, `teardown_netlink`, which runs a torn frame to its
    end), and the saves pending in this batch of input, and any the window
    queued while the frame was parked, are the outgoing game's:
    `process_pending_saves` now. Their writes are taken as landing (a failed
    Quick Save sets the same notice as `process_pending_state`'s). -/
def endOld (fx : Fix) (s : St) (i : Bool) : St :=
  let a := s.app i
  pendSaves fx (setA s i { a with linked := false, setup := false, mid := false }) i .ok

def pre (fx : Fix) (s : St) (i : Bool) : St := if fx.loadEnds then endOld fx s i else s

/-- `load_rom` once let through: the new core, built on whatever `.sav` is
    there (`build_core`: `new_storage` / `mbc_load`, any length), replaces the
    old one; cheats are read (`load_cheats`); rewind, pause and pending
    states are cleared; `save_config` writes the recents. a2e038f82 wrote the
    whole config object; fixed (`cliOver`), only the keys this window changed,
    which here is none of `hle`/`vol`. Fixed (`staleView`): `mark_stale`. -/
def boot (fx : Fix) (s : St) (i : Bool) (r : Rom) : St :=
  let a := s.app i
  let disk := s.sav (savPath r)
  let s1 := noteBoot s r disk
  let a' := { a with cur := some r, core := some ⟨r.game, s.clock, disk, false⟩,
                     base := disk, batErr := false,
                     rewind := [], rewinding := false,
                     paused := false, pendSave := false, pendLoad := false, slots := [],
                     wasOpen := if fx.staleView then false else a.wasOpen }
  let cfgD := if fx.cliOver then some (s.cfgDisk.getD Cfg.dflt) else some a.cfg
  setA { s1 with clock := s1.clock + 1, cfgDisk := cfgD } i a'

/-- `load_rom`. The running game's battery is flushed first (`flush_saves`).
    Fixed (`lock`): then refused (a notice, the running game left as it is)
    when another window holds this ROM's `.sav`/`.cht` (`claim_files`, before
    the new core reads the `.sav`) or, once the core is built, its slots
    (`claim_states`); nothing between the two changes what this machine sees.
    The second `flush_saves` after `endOld` writes nothing here (see the
    header). -/
def loadRom (fx : Fix) (s0 : St) (i : Bool) (r : Rom) : St :=
  let s := flushOut fx s0 i
  if fx.lock && holds s i conflict r then s else
  boot fx (pre fx s i) i r

/-- `main`: options, `load_config`, then `load_rom(rom_path)`. `cli`: any of
    `--hle`, `--hle-after-bios`, `--run-bios`, `--skip-bios`, a BIOS path
    argument. a2e038f82 wrote them into the loaded config; fixed (`cliOver`)
    they stay in `app.boot_overrides`. -/
def launch (fx : Fix) (s : St) (i : Bool) (cli : Bool) (ro : Option Rom) : St :=
  let cfg0 := s.cfgDisk.getD Cfg.dflt
  let a := { App.off with pc := .emu,
                          cfg := (if cli && !fx.cliOver then { cfg0 with hle := true } else cfg0),
                          over := cli && fx.cliOver }
  let s := setA s i a
  match ro with
  | some r => loadRom fx s i r
  | none => s

/-- `load_state_slot` -> core `load_state` -> `read_state_payload`: refused
    unless the file is there, whole, and made for this cart; an applied state
    marks the battery dirty. a2e038f82 left the rewind ring as it was and did
    not check the link. Fixed: refused while linked (`linkGate`); the ring is
    cleared (`rewindClear`). Returns whether it applied. -/
def loadSlot (fx : Fix) (s : St) (i : Bool) (k : Nat) : St × Bool :=
  let a := s.app i
  if fx.linkGate && a.linked then (s, false) else
  match a.cur, a.core with
  | some r, some _ =>
    match s.st (stPath fx r k) with
    | some f =>
      if f.whole && f.ident == r.game then
        (setA { s with clock := s.clock + 1, loads := s.loads ++ [(a.linked, r, f)] } i
           { a with core := some { f.core with line := s.clock, dirty := true },
                    rewind := if fx.rewindClear then [] else a.rewind }, true)
      else (s, false)
    | none => (s, false)
  | _, _ => (s, false)

/-- `refresh_state_slots`, the window's `on_open`. -/
def refresh (fx : Fix) (s : St) (i : Bool) : St :=
  let a := s.app i
  match a.cur with
  | some r => setA s i { a with view := some r, viewFiles := fun k => s.st (stPath fx r k) }
  | none => setA s i { a with view := none, viewFiles := fun _ => none }

/-- The phase after the guarded one a panic came in. -/
def afterFault : Phase → Phase
  | .emu => .pend
  | .pend => .input
  | _ => .link

theorem afterFault_ne (p : Phase) :
    afterFault p ≠ .win ∧ afterFault p ≠ .dead ∧ afterFault p ≠ .off ∧ afterFault p ≠ .exited := by
  cases p <;> simp [afterFault]

/-- `core_fault` (fixed, `coreFault`), a panic in the core's frame,
    `service_netlink`, `process_pending_state` or `handle_input`: the battery
    is flushed (`flush_saves`; a panic inside that very write leaves the file
    as it was and loses the RAM, as a `dead` process does, and is not
    modelled), the link and any pairing end (a torn frame is not finished),
    the core goes, `pending.clear()` drops the pending Quick Save and Load
    and every queued Save, the locks go (`abandon`: `cur` none), and
    `mark_stale`. The loop goes on with the next phase. -/
def faultStep (fx : Fix) (s : St) (i : Bool) : St :=
  let s1 := flushOut fx s i
  let a := s1.app i
  setA s1 i { a with cur := none, core := none, linked := false, setup := false, mid := false,
                     rewind := [], rewinding := false, paused := false, pendSave := false,
                     pendLoad := false, slots := [], wasOpen := false, batErr := false,
                     pc := afterFault a.pc }

/-- `main` after its loop, before `flush_saves`. 879966bdb: the link ends
    and nothing pending is written. 017af9e56 (`waitFix`): the link ends
    (`teardown_netlink` finishes a torn frame), then
    `guard_core(app, process_pending_saves)`: `endOld`, its writes taken as
    landing. A panic inside it is `core_fault`'s, which drops what waits; not
    modelled. -/
def quitPend (fx : Fix) (s : St) (i : Bool) : St := if fx.waitFix then endOld fx s i else s

/-- The end of a loop iteration: `while app.running`, else leave the loop
    (`after`): `quitPend`, then `flush_saves`, and the process ends. -/
def loopEnd (fx : Fix) (s : St) (i : Bool) : St :=
  let a := s.app i
  if a.running then setA s i { a with pc := .emu }
  else
    let s1 := flushOut fx (quitPend fx (setA s i { a with pc := .after }) i) i
    setA s1 i { s1.app i with pc := .exited }

/-- `process_pending_state`, run when a game is loaded and something is
    pending (`states_due`); fixed (`finishFrame`), not while the linked core
    is parked inside a frame (`link_mid_frame`). The saves first
    (`process_pending_saves`), then the Quick Load. a2e038f82 discarded a
    failed Quick Save's result; fixed (`atomic`), the slot still holds its
    previous file and the notice says so (`QUICK_SAVE_FAILED`). -/
def pendStep (fx : Fix) (s : St) (i : Bool) (io : Io) : St :=
  let a := s.app i
  if a.cur.isNone || !(a.pendSave || a.pendLoad || !a.slots.isEmpty) ||
     (fx.finishFrame && a.linked && a.mid) then
    setA s i { a with pc := .input } else
  let s1 := pendSaves fx s i io
  if (s1.app i).pc = .dead then s1 else
  let a1 := s1.app i
  let s2 :=
    if a1.pendLoad then
      let r := loadSlot fx (setA s1 i { a1 with pendLoad := false }) i 0
      if r.2 then r.1 else setA r.1 i { r.1.app i with notice := true }
    else s1
  setA s2 i { s2.app i with pc := .input }

/-- `Pending::slot_save` with a parked frame: the slot joins the queue
    unless it is there already. -/
def queueSlot (q : List (Nat × Rom)) (k : Nat) (r : Rom) : List (Nat × Rom) :=
  if q.any (fun p => p.1 == k) then q else q ++ [(k, r)]

/-- The window's Delete of slot `k`: 017af9e56 (`waitFix`) drops a Save
    waiting for it (`Pending::slot_delete`); 879966bdb left it queued. -/
def dropSlot (fx : Fix) (q : List (Nat × Rom)) (k : Nat) : List (Nat × Rom) :=
  if fx.waitFix then q.filter (fun p => p.1 != k) else q

/-- The window's Delete of the Quick slot (0): 198ef2dae (`quickDrop`) drops
    a waiting Quick Save too (`slot_delete` clears `save`). -/
def dropQuick (fx : Fix) (b : Bool) (k : Nat) : Bool :=
  if fx.quickDrop && k == 0 then false else b

/-- `render_imgui`'s skip condition, with every debug/overlay/explorer
    window and every other notice closed; `menuVisible` is `show_menu_bar()`
    (mouse over, recently moved). -/
def imguiSkipped (a : App) (menuVisible : Bool) : Bool :=
  a.cur.isSome && !a.paused && !a.rewinding && !menuVisible && !a.win && !a.notice

/-! ## Events -/

inductive Ev where
  -- process start
  | launch (i : Bool) (cli : Bool) (r : Option Rom) -- `dingbat [flags] [ROM]` (main)
  -- phase emu
  | frame (i : Bool) (w : Bool) (io : Io) -- one frame (run_until_frame / step_frame_for): the Saves
                                          -- flush (outcome io), then the game writes its battery
                                          -- RAM (w); then the rewind push (maybe_push)
  | rewindPop (i : Bool)                  -- rewind.pop + apply_state_payload
  | linkLost (i : Bool)                   -- step_frame_for returns NetLinkError inside a linked frame;
                                          -- main tears the link down (teardown_netlink)
  | linkPark (i : Bool)                   -- step_frame_for returns false: parked on the peer for
                                          -- LINK_FRAME_BUDGET_MS, inside the frame
  | idle (i : Bool)                       -- nothing emulated (paused, not due)
  -- phase pend
  | pend (i : Bool) (io : Io)             -- process_pending_state (io: its writes' outcome)
  -- phases emu, pend, input
  | fault (i : Bool)                      -- a core panics (caught / guard_core): core_fault
  -- phase input (handle_input)
  | keySave (i : Bool)                    -- Cmd/Ctrl+S
  | keyLoad (i : Bool)                    -- Cmd/Ctrl+L (refused while linked)
  | drop (i : Bool) (r : Rom)             -- SDL_EVENT_DROP_FILE -> open_dropped -> load_rom;
                                          -- also Cmd/Ctrl+R (reset_game)
  | keyPause (i : Bool)                   -- Cmd/Ctrl+P
  | rewindKey (i : Bool) (held : Bool)    -- the rewind binding (krRewind)
  | quit (i : Bool)                       -- Cmd/Ctrl+Q / SDL_EVENT_QUIT
  | inputDone (i : Bool)
  -- phase link
  | linkUp (i : Bool)                     -- service_link_setup -> linked_now
  | linkIdle (i : Bool)
  -- phase pres
  | present (i : Bool)                    -- render_imgui runs
  | noPresent (i : Bool)
  -- phase menu (render_imgui)
  | mQuickSave (i : Bool)                 -- File > Quick Save
  | mQuickLoad (i : Bool)                 -- File > Quick Load (a2e038f82: no link check)
  | mStates (i : Bool)                    -- File > Save States...
  | mOpen (i : Bool) (r : Rom)            -- File > Recent / Open ROM (file explorer) / Emulation > Reset
  | mLink (i : Bool)                      -- the Link Cable window's Local tab: auto-pair starts
  | mSetHle (i : Bool) (b : Bool)         -- Settings > BIOS, applied (save_config)
  | mSetVol (i : Bool) (v : Nat)          -- any setting changed (save_config)
  | mCheat (i : Bool)                     -- a cheat edit: on_cheats_changed
  | noticeOk (i : Bool)                   -- the state notice's OK, Return or Escape (render_notice)
  | mDone (i : Bool)                      -- render_save_states_widget's entry (on_open)
  -- phase win
  | wSave (i : Bool) (k : Nat) (io : Io)  -- Save: on_save then on_open (fixed: queued while the
                                          -- linked frame is parked)
  | wLoad (i : Bool) (k : Nat)            -- Load (enabled when slots[k].used, greyed while linked)
  | wDelete (i : Bool) (k : Nat)          -- Delete (enabled when slots[k].used), then on_open
  | wClose (i : Bool)                     -- the window's close box
  | disconnect (i : Bool)                 -- the Link Cable window's Disconnect, or the peer's BYE
                                          -- (service_netlink): teardown_netlink
  | presentDone (i : Bool)
deriving DecidableEq, Repr

/-- Accept `f` only in phase `ph` of process `i`. -/
def at_ (s : St) (i : Bool) (ph : Phase) (f : St) : St :=
  if (s.app i).pc = ph then f else s

/-- Menu/window clicks: render_imgui ran, and no modal is up. -/
def click (s : St) (i : Bool) (ph : Phase) (f : St) : St :=
  if (s.app i).pc = ph && !(s.app i).notice then f else s

def step (fx : Fix) (s : St) : Ev → St
  | .launch i cli ro =>
      match (s.app i).pc with
      | .off | .dead | .exited => launch fx s i cli ro
      | _ => s
  | .frame i w io =>
      let a := s.app i
      if a.pc = .emu && a.cur.isSome && a.core.isSome && (!a.paused || !a.linked) &&
         !(a.rewinding && !a.linked) then
        let s1 := flushFrame fx s i io
        let a1 := s1.app i
        if a1.pc = .dead then s1 else
        match a1.core with
        | some c =>
          let c' := if w then { c with ram := some ⟨c.game, s1.clock, true⟩, dirty := true } else c
          setA { s1 with clock := s1.clock + 1 } i
            { a1 with core := some c', pc := .pend, mid := false,
                      rewind := if a1.linked then a1.rewind else c' :: a1.rewind }
        | none => s1
      else s
  | .rewindPop i =>
      let a := s.app i
      if a.pc = .emu && a.rewinding && a.cur.isSome && !a.linked then
        match a.rewind, a.core with
        | h :: t, some c =>
          setA { s with staleRewind := s.staleRewind + (if h.line = c.line then 0 else 1) } i
            { a with core := some { h with dirty := true }, rewind := t, pc := .pend }
        | _, _ => setA s i { a with pc := .pend }
      else s
  | .linkLost i =>
      let a := s.app i
      if a.pc = .emu && a.linked && a.cur.isSome && a.core.isSome && !a.paused then
        setA s i { a with linked := false, mid := !fx.finishFrame, pc := .pend }
      else s
  | .linkPark i =>
      let a := s.app i
      if fx.finishFrame && a.pc = .emu && a.linked && a.cur.isSome && a.core.isSome && !a.paused then
        setA s i { a with mid := true, pc := .pend }
      else s
  | .idle i => at_ s i .emu (setA s i { s.app i with pc := .pend })
  | .pend i io => at_ s i .pend (pendStep fx s i io)
  | .fault i =>
      let a := s.app i
      if fx.coreFault && a.cur.isSome && (a.pc = .emu || a.pc = .pend || a.pc = .input) then
        faultStep fx s i
      else s
  | .keySave i =>
      let a := s.app i
      at_ s i .input
        (match a.cur with
         | some r => setA s i { a with pendSave := true,
                                       gone := a.gone.filter (fun x => x != stPath fx r 0) }
         | none => s)
  | .keyLoad i =>
      let a := s.app i
      at_ s i .input (if a.cur.isSome && !a.linked then setA s i { a with pendLoad := true } else s)
  | .drop i r => at_ s i .input (loadRom fx s i r)
  | .keyPause i => at_ s i .input (setA s i { s.app i with paused := !(s.app i).paused })
  | .rewindKey i held =>
      let a := s.app i
      at_ s i .input (setA s i { a with rewinding := held && a.cur.isSome && !a.linked })
  | .quit i => at_ s i .input (setA s i { s.app i with running := false })
  | .inputDone i => at_ s i .input (setA s i { s.app i with pc := .link })
  | .linkUp i =>
      let a := s.app i
      at_ s i .link
        (if a.setup then
           setA s i { a with linked := true, setup := false, rewind := [], rewinding := false, pc := .pres }
         else setA s i { a with pc := .pres })
  | .linkIdle i => at_ s i .link (setA s i { s.app i with pc := .pres })
  | .present i => at_ s i .pres (setA s i { s.app i with pc := .menu })
  | .noPresent i => at_ s i .pres (loopEnd fx s i)
  | .mQuickSave i =>
      let a := s.app i
      click s i .menu
        (match a.cur with
         | some r => setA s i { a with pendSave := true,
                                       gone := a.gone.filter (fun x => x != stPath fx r 0) }
         | none => s)
  | .mQuickLoad i =>
      let a := s.app i
      click s i .menu
        (if a.cur.isSome && !(fx.linkGate && a.linked) then setA s i { a with pendLoad := true } else s)
  | .mStates i =>
      let a := s.app i
      click s i .menu (if a.cur.isSome then setA s i { a with win := true } else s)
  | .mOpen i r => click s i .menu (loadRom fx s i r)
  | .mLink i =>
      let a := s.app i
      click s i .menu
        (match a.cur with
         | some r => if r.gba && !a.linked then setA s i { a with setup := true } else s
         | none => s)
  | .mSetHle i b =>
      let a := s.app i
      let cfg := { a.cfg with hle := b }
      click s i .menu
        (setA { s with userHle := b,
                       cfgDisk := (if fx.cliOver then some { s.cfgDisk.getD Cfg.dflt with hle := b }
                                   else some cfg) } i
           { a with cfg := cfg })
  | .mSetVol i v =>
      let a := s.app i
      let cfg := { a.cfg with vol := v }
      click s i .menu
        (setA { s with userVol := v,
                       cfgDisk := (if fx.cliOver then some { s.cfgDisk.getD Cfg.dflt with vol := v }
                                   else some cfg) } i
           { a with cfg := cfg })
  | .mCheat i =>
      let a := s.app i
      click s i .menu
        (match a.cur with
         | some r => { s with cht := upd s.cht (savPath r) (some r.game) }
         | none => s)
  | .noticeOk i =>
      let a := s.app i
      at_ s i .menu (setA s i { a with notice := false })
  | .mDone i =>
      let a := s.app i
      at_ s i .menu
        (if !a.win then setA s i { a with wasOpen := false, pc := .win }
         else if !a.wasOpen then
           let s1 := refresh fx s i
           setA s1 i { s1.app i with wasOpen := true, pc := .win }
         else setA s i { a with pc := .win })
  | .wSave i k io =>
      let a := s.app i
      click s i .win
        (if !a.win then s else
         match a.cur with
         | some r =>
           let p := stPath fx r k
           let s0 := { s with blind := if s.st p = a.viewFiles k then s.blind else s.blind ++ [p] }
           if fx.parkGate && a.linked && a.mid then
             -- `Pending::slot_save`: queued until the frame's end
             refresh fx (setA s0 i { a with slots := queueSlot a.slots k r,
                                            gone := a.gone.filter (fun x => x != p) }) i
           else
           let s1 := saveSlot fx s0 i k io
           if (s1.app i).pc = .dead then s1 else refresh fx s1 i
         | none => s)
  | .wLoad i k =>
      let a := s.app i
      click s i .win
        (if a.win && (a.viewFiles k).isSome then (loadSlot fx s i k).1 else s)
  | .wDelete i k =>
      let a := s.app i
      click s i .win
        (if !(a.win && (a.viewFiles k).isSome) then s else
         match a.cur with
         | some r =>
           let p := stPath fx r k
           let s0 := { s with blind := if s.st p = a.viewFiles k || s.st p = none then s.blind
                                       else s.blind ++ [p] }
           -- `on_delete`: `slot_delete`, `delete_state_slot`; then `on_open`
           let s1 := refresh fx { s0 with st := upd s0.st p none } i
           setA s1 i { s1.app i with slots := dropSlot fx (s1.app i).slots k,
                                     pendSave := dropQuick fx (s1.app i).pendSave k,
                                     gone := p :: (s1.app i).gone }
         | none => s)
  | .wClose i => click s i .win (setA s i { s.app i with win := false })
  | .disconnect i =>
      let a := s.app i
      click s i .win
        (if a.linked then setA s i { a with linked := false, mid := a.mid && !fx.finishFrame } else s)
  | .presentDone i => at_ s i .win (loopEnd fx s i)

def run (fx : Fix) (s : St) : List Ev → St
  | [] => s
  | e :: es => run fx (step fx s e) es

inductive Reachable (fx : Fix) : St → Prop
  | init : Reachable fx init
  | step {s : St} (e : Ev) : Reachable fx s → Reachable fx (step fx s e)

theorem run_reachable (fx : Fix) (s : St) (es : List Ev) (h : Reachable fx s) :
    Reachable fx (run fx s es) := by
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih _ (Reachable.step e h)

/-! ## Scripted iterations -/

/-- The tail of one iteration after phase 1, with `inp` in handle_input,
    `men` in the menu and `wins` in the windows. -/
def iter (i : Bool) (em : Ev) (inp men wins : List Ev) (lk : Ev := .linkIdle i) : List Ev :=
  [em, .pend i .ok] ++ inp ++ [.inputDone i, lk, .present i] ++ men ++ [.mDone i] ++ wins ++
    [.presentDone i]


/-! # Proofs

Each section proves one safety property of the Rust (`fixed`) for every
reachable state (every interleaving of both windows' events and every write
outcome). `loads_ok` also holds for a2e038f82. -/

/-- `load_rom` in the Rust: flush, the lock check, the outgoing game's last
    steps, the boot. -/
theorem loadRom_fixed (s : St) (i : Bool) (r : Rom) :
    loadRom fixed s i r =
      if holds (flushOut fixed s i) i conflict r then flushOut fixed s i
      else boot fixed (endOld fixed (flushOut fixed s i) i) i r := rfl

/-- `main`'s loop end in the Rust. -/
theorem loopEnd_fixed (s : St) (i : Bool) :
    loopEnd fixed s i =
      if (s.app i).running then setA s i { s.app i with pc := .emu }
      else setA (flushOut fixed (endOld fixed (setA s i { s.app i with pc := .after }) i) i) i
        { (flushOut fixed (endOld fixed (setA s i { s.app i with pc := .after }) i) i).app i with
          pc := .exited } := rfl

/-- A slot write that lands changes no app. -/
theorem saveSlot_ok_app (fx : Fix) (s : St) (i : Bool) (k : Nat) :
    (saveSlot fx s i k .ok).app = s.app := by
  simp only [saveSlot]
  split <;> simp [wr]

/-- What the saves of `process_pending_saves` do to app `i`: they take
    (clear) what was pending and mark the grid stale; nothing else. -/
def Light (a b : App) : Prop :=
  a.cur = b.cur ∧ a.core = b.core ∧ a.rewind = b.rewind ∧ a.mid = b.mid ∧ a.linked = b.linked ∧
  a.pc = b.pc ∧ (∀ p ∈ a.slots, p ∈ b.slots) ∧ a.gone = b.gone ∧
  (a.pendSave = true → b.pendSave = true)

theorem saveQ_pres (fx : Fix) (P : St → Prop) (i : Bool) (io : Io)
    (hs : ∀ s k, P s → P (saveSlot fx s i k io))
    (ha : ∀ s (a : App), P s → Light a (s.app i) → P (setA s i a)) :
    ∀ (q : List (Nat × Rom)) (s : St), P s → P (saveQ fx i io s q) := by
  intro q
  induction q with
  | nil => intro s h; exact h
  | cons p q ih =>
    intro s h
    simp only [saveQ]
    split
    · exact hs s p.1 h
    · exact ih _ (ha _ _ (hs s p.1 h) ⟨rfl, rfl, rfl, rfl, rfl, rfl, fun _ hp => hp, rfl, id⟩)

/-- Whatever every slot write keeps, and every change to app `i` that only
    takes what is pending, `process_pending_saves` keeps. -/
theorem pendSaves_pres (fx : Fix) (P : St → Prop) (s : St) (i : Bool) (io : Io)
    (hs : ∀ s k, P s → P (saveSlot fx s i k io))
    (ha : ∀ s (a : App), P s → Light a (s.app i) → P (setA s i a)) (h : P s) :
    P (pendSaves fx s i io) := by
  have h0 : P (setA s i { s.app i with pendSave := false, slots := [] }) :=
    ha _ _ h ⟨rfl, rfl, rfl, rfl, rfl, rfl, fun _ hp => by simp at hp, rfl, fun hp => by simp at hp⟩
  have h1 : P (quickSave fx s i io) := by
    simp only [quickSave]
    split
    · exact ha _ _ (hs _ 0 h0) ⟨rfl, rfl, rfl, rfl, rfl, rfl, fun _ hp => hp, rfl, id⟩
    · exact h0
  simp only [pendSaves]
  generalize quickSave fx s i io = s1 at h1 ⊢
  split
  · exact h1
  · exact saveQ_pres fx P i io hs ha _ _ h1

/-- `saveQ` writes only the slot files of the game loaded in app `i`. -/
theorem saveQ_pc (fx : Fix) (i : Bool) (io : Io) (q : List (Nat × Rom)) (s : St) :
    ((saveQ fx i io s q).app i).pc = (s.app i).pc ∨ ((saveQ fx i io s q).app i).pc = .dead := by
  induction q generalizing s with
  | nil => exact Or.inl rfl
  | cons p q ih =>
    simp only [saveQ]
    have hp : ((saveSlot fx s i p.1 io).app i).pc = (s.app i).pc ∨
        ((saveSlot fx s i p.1 io).app i).pc = .dead := by
      simp only [saveSlot]
      cases io <;> simp only [wr] <;> repeat' split
      all_goals first | exact Or.inl rfl | exact Or.inr rfl | simp_all [powerDown]
    split
    · exact hp
    · rename_i hnd
      generalize saveSlot fx s i p.1 io = s1 at hp hnd ⊢
      rcases ih (setA s1 i { s1.app i with wasOpen := false,
                                           notice := (s1.app i).notice || (fx.waitFix && io.raises) })
        with h | h
      · left; rw [h]; simp only [setA, upd_same]; rcases hp with hp | hp
        · exact hp
        · exact absurd hp hnd
      · exact Or.inr h

section Ghost

@[simp] theorem cuts_true (io : Io) : cuts true io = false := by cases io <;> rfl
@[simp] theorem fixed_atomic : fixed.atomic = true := rfl
@[simp] theorem fixed_catchIo : fixed.catchIo = true := rfl
@[simp] theorem fixed_flushGba : fixed.flushGba = true := rfl

@[simp] theorem setA_app (s : St) (i : Bool) (a : App) : (setA s i a).app = upd s.app i a := rfl
@[simp] theorem setA_crashes (s : St) (i : Bool) (a : App) : (setA s i a).crashes = s.crashes := rfl
@[simp] theorem setA_dropped (s : St) (i : Bool) (a : App) : (setA s i a).dropped = s.dropped := rfl
@[simp] theorem setA_truncs (s : St) (i : Bool) (a : App) : (setA s i a).truncs = s.truncs := rfl

theorem flushFrame_ghost (s : St) (i : Bool) (io : Io) :
    (flushFrame fixed s i io).crashes = s.crashes ∧ (flushFrame fixed s i io).dropped = s.dropped ∧
    (flushFrame fixed s i io).truncs = s.truncs := by
  cases io <;> simp only [flushFrame, fixed_atomic, cuts_true, wr] <;> repeat' split
  all_goals simp_all [setA, powerDown, fixed]

theorem flushOut_ghost (s : St) (i : Bool) :
    (flushOut fixed s i).crashes = s.crashes ∧ (flushOut fixed s i).dropped = s.dropped ∧
    (flushOut fixed s i).truncs = s.truncs := by
  simp only [flushOut]
  repeat' split
  all_goals simp_all [setA, fixed]

theorem saveSlot_ghost (s : St) (i : Bool) (k : Nat) (io : Io) :
    (saveSlot fixed s i k io).crashes = s.crashes ∧ (saveSlot fixed s i k io).dropped = s.dropped ∧
    (saveSlot fixed s i k io).truncs = s.truncs := by
  cases io <;> simp only [saveSlot, fixed_atomic, cuts_true, wr] <;> repeat' split
  all_goals simp_all [powerDown]

theorem pendSaves_ghost (s : St) (i : Bool) (io : Io) :
    (pendSaves fixed s i io).crashes = s.crashes ∧ (pendSaves fixed s i io).dropped = s.dropped ∧
    (pendSaves fixed s i io).truncs = s.truncs :=
  pendSaves_pres fixed (fun t => t.crashes = s.crashes ∧ t.dropped = s.dropped ∧ t.truncs = s.truncs)
    s i io (fun t k ht => by have := saveSlot_ghost t i k io; simp_all)
    (fun t a ht _ => by simp_all) ⟨rfl, rfl, rfl⟩

theorem endOld_ghost (s : St) (i : Bool) :
    (endOld fixed s i).crashes = s.crashes ∧ (endOld fixed s i).dropped = s.dropped ∧
    (endOld fixed s i).truncs = s.truncs := by
  have := pendSaves_ghost (setA s i { s.app i with linked := false, setup := false, mid := false }) i .ok
  simp only [endOld]; simp_all

theorem faultStep_ghost (s : St) (i : Bool) :
    (faultStep fixed s i).crashes = s.crashes ∧ (faultStep fixed s i).dropped = s.dropped ∧
    (faultStep fixed s i).truncs = s.truncs := by
  have := flushOut_ghost s i
  simp only [faultStep]; simp_all

theorem boot_ghost (fx : Fix) (s : St) (i : Bool) (r : Rom) :
    (boot fx s i r).crashes = s.crashes ∧ (boot fx s i r).dropped = s.dropped ∧
    (boot fx s i r).truncs = s.truncs := by
  simp [boot, setA]

theorem loadRom_ghost (s : St) (i : Bool) (r : Rom) :
    (loadRom fixed s i r).crashes = s.crashes ∧ (loadRom fixed s i r).dropped = s.dropped ∧
    (loadRom fixed s i r).truncs = s.truncs := by
  have h := flushOut_ghost s i
  rw [loadRom_fixed]
  split
  · exact h
  · have h2 := endOld_ghost (flushOut fixed s i) i
    have h3 := boot_ghost fixed (endOld fixed (flushOut fixed s i) i) i r
    exact ⟨h3.1.trans (h2.1.trans h.1), h3.2.1.trans (h2.2.1.trans h.2.1),
      h3.2.2.trans (h2.2.2.trans h.2.2)⟩

theorem launch_ghost (s : St) (i : Bool) (c : Bool) (ro : Option Rom) :
    (launch fixed s i c ro).crashes = s.crashes ∧ (launch fixed s i c ro).dropped = s.dropped ∧
    (launch fixed s i c ro).truncs = s.truncs := by
  simp only [launch]
  split
  · exact loadRom_ghost _ _ _
  · simp

theorem loadSlot_ghost (s : St) (i : Bool) (k : Nat) :
    (loadSlot fixed s i k).1.crashes = s.crashes ∧ (loadSlot fixed s i k).1.dropped = s.dropped ∧
    (loadSlot fixed s i k).1.truncs = s.truncs := by
  simp only [loadSlot]
  repeat' split
  all_goals simp_all

theorem refresh_ghost (s : St) (i : Bool) :
    (refresh fixed s i).crashes = s.crashes ∧ (refresh fixed s i).dropped = s.dropped ∧
    (refresh fixed s i).truncs = s.truncs := by
  simp only [refresh]
  split <;> simp

theorem loopEnd_ghost (s : St) (i : Bool) :
    (loopEnd fixed s i).crashes = s.crashes ∧ (loopEnd fixed s i).dropped = s.dropped ∧
    (loopEnd fixed s i).truncs = s.truncs := by
  rw [loopEnd_fixed]
  split
  · simp
  · generalize hs0 : setA s i { s.app i with pc := .after } = s0
    have e0 : s0.crashes = s.crashes ∧ s0.dropped = s.dropped ∧ s0.truncs = s.truncs := by
      subst hs0; simp
    have h2 := endOld_ghost s0 i
    generalize endOld fixed s0 i = s1 at h2 ⊢
    have h1 := flushOut_ghost s1 i
    generalize flushOut fixed s1 i = s2 at h1 ⊢
    simp only [setA_crashes, setA_dropped, setA_truncs]
    exact ⟨h1.1.trans (h2.1.trans e0.1), h1.2.1.trans (h2.2.1.trans e0.2.1),
      h1.2.2.trans (h2.2.2.trans e0.2.2)⟩

theorem pendStep_ghost (s : St) (i : Bool) (io : Io) :
    (pendStep fixed s i io).crashes = s.crashes ∧ (pendStep fixed s i io).dropped = s.dropped ∧
    (pendStep fixed s i io).truncs = s.truncs := by
  simp only [pendStep]
  split
  · simp
  · have h1 := pendSaves_ghost s i io
    generalize pendSaves fixed s i io = s1 at h1 ⊢
    split
    · exact h1
    · generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : s2.crashes = s1.crashes ∧ s2.dropped = s1.dropped ∧ s2.truncs = s1.truncs := by
        subst hs2; split
        · have := loadSlot_ghost (setA s1 i { s1.app i with pendLoad := false }) i 0
          split <;> simp_all
        · simp
      simp_all

theorem step_ghost (s : St) (e : Ev) :
    (step fixed s e).crashes = s.crashes ∧ (step fixed s e).dropped = s.dropped ∧
    (step fixed s e).truncs = s.truncs := by
  cases e <;> simp only [step, at_, click] <;> repeat' split
  all_goals simp_all [launch_ghost, loadRom_ghost, flushFrame_ghost, saveSlot_ghost, loadSlot_ghost,
    refresh_ghost, loopEnd_ghost, pendStep_ghost, faultStep_ghost]

/-- **Proved (fixed):** no process is killed by a battery-write error, no
    dirty battery RAM is dropped at a switch or quit, and no write leaves a
    truncated file. -/
theorem clean_ok {s : St} (h : Reachable fixed s) :
    s.crashes = 0 ∧ s.dropped = [] ∧ s.truncs = 0 := by
  induction h with
  | init => exact ⟨rfl, rfl, rfl⟩
  | step e _ ih =>
    rename_i s0 _
    obtain ⟨h1, h2, h3⟩ := step_ghost s0 e
    exact ⟨by rw [h1]; exact ih.1, by rw [h2]; exact ih.2.1, by rw [h3]; exact ih.2.2⟩

end Ghost

section Loads

@[simp] theorem setA_loads (s : St) (i : Bool) (a : App) : (setA s i a).loads = s.loads := rfl

theorem flushFrame_loads (fx : Fix) (s : St) (i : Bool) (io : Io) :
    (flushFrame fx s i io).loads = s.loads := by
  cases io <;> simp only [flushFrame, wr] <;> repeat' split
  all_goals simp_all [powerDown]

theorem flushOut_loads (fx : Fix) (s : St) (i : Bool) : (flushOut fx s i).loads = s.loads := by
  simp only [flushOut]
  repeat' split
  all_goals simp_all

theorem saveSlot_loads (fx : Fix) (s : St) (i : Bool) (k : Nat) (io : Io) :
    (saveSlot fx s i k io).loads = s.loads := by
  cases io <;> simp only [saveSlot, wr] <;> repeat (first | split | simp_all [powerDown])

theorem pendSaves_loads (fx : Fix) (s : St) (i : Bool) (io : Io) :
    (pendSaves fx s i io).loads = s.loads :=
  pendSaves_pres fx (fun t => t.loads = s.loads) s i io
    (fun t k ht => by rw [saveSlot_loads]; exact ht) (fun t a ht _ => by simp [ht]) rfl

theorem endOld_loads (fx : Fix) (s : St) (i : Bool) : (endOld fx s i).loads = s.loads := by
  simp only [endOld]; rw [pendSaves_loads]; simp

theorem faultStep_loads (fx : Fix) (s : St) (i : Bool) : (faultStep fx s i).loads = s.loads := by
  simp only [faultStep]; simp [flushOut_loads]

theorem pre_loads (fx : Fix) (s : St) (i : Bool) : (pre fx s i).loads = s.loads := by
  simp only [pre]
  split <;> simp [endOld_loads]

theorem boot_loads (fx : Fix) (s : St) (i : Bool) (r : Rom) : (boot fx s i r).loads = s.loads := by
  simp [boot, setA]

theorem loadRom_loads (fx : Fix) (s : St) (i : Bool) (r : Rom) :
    (loadRom fx s i r).loads = s.loads := by
  simp only [loadRom]
  split
  · exact flushOut_loads fx s i
  · rw [boot_loads, pre_loads, flushOut_loads]

theorem launch_loads (fx : Fix) (s : St) (i : Bool) (c : Bool) (ro : Option Rom) :
    (launch fx s i c ro).loads = s.loads := by
  simp only [launch]
  split
  · simp [loadRom_loads]
  · simp

theorem refresh_loads (fx : Fix) (s : St) (i : Bool) : (refresh fx s i).loads = s.loads := by
  simp only [refresh]
  split <;> simp

theorem loopEnd_loads (fx : Fix) (s : St) (i : Bool) : (loopEnd fx s i).loads = s.loads := by
  simp only [loopEnd]
  split
  · rfl
  · show (flushOut fx _ i).loads = s.loads
    rw [flushOut_loads]
    simp only [quitPend]
    split
    · rw [endOld_loads]; rfl
    · rfl

/-- Every applied state load: a whole file, made for the cart it went into;
    in the fixed code also never while linked. -/
def LoadsInv (fx : Fix) (s : St) : Prop :=
  ∀ x ∈ s.loads, x.2.2.whole = true ∧ x.2.2.ident = x.2.1.game ∧ (fx.linkGate = true → x.1 = false)

theorem loadSlot_loads (fx : Fix) (s : St) (i : Bool) (k : Nat) :
    (loadSlot fx s i k).1.loads = s.loads ∨
    ∃ r f, (loadSlot fx s i k).1.loads = s.loads ++ [((s.app i).linked, r, f)] ∧
      f.whole = true ∧ f.ident = r.game ∧ (fx.linkGate = true → (s.app i).linked = false) := by
  simp only [loadSlot]
  repeat' split
  all_goals first
    | exact Or.inl rfl
    | (right; refine ⟨_, _, rfl, ?_⟩; simp_all)

theorem loadsInv_of (fx : Fix) {s t : St} (i : Bool) (h : LoadsInv fx s)
    (ht : t.loads = s.loads ∨
      ∃ r f, t.loads = s.loads ++ [((s.app i).linked, r, f)] ∧
        f.whole = true ∧ f.ident = r.game ∧ (fx.linkGate = true → (s.app i).linked = false)) :
    LoadsInv fx t := by
  rcases ht with ht | ⟨r, f, ht, hw, hi, hl⟩
  · rw [LoadsInv, ht]; exact h
  · intro x hx
    rw [ht, List.mem_append] at hx
    rcases hx with hx | hx
    · exact h x hx
    · simp at hx; subst hx; exact ⟨hw, hi, hl⟩

theorem loadsInv_congr {fx : Fix} {s t : St} (h : LoadsInv fx s) (ht : t.loads = s.loads) :
    LoadsInv fx t := by
  rw [LoadsInv, ht]; exact h

theorem pendStep_loads (fx : Fix) (s : St) (i : Bool) (io : Io) (h : LoadsInv fx s) :
    LoadsInv fx (pendStep fx s i io) := by
  simp only [pendStep]
  split
  · exact loadsInv_congr h rfl
  · have h1 : LoadsInv fx (pendSaves fx s i io) := loadsInv_congr h (pendSaves_loads fx s i io)
    generalize pendSaves fx s i io = s1 at h1 ⊢
    split
    · exact h1
    · generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : LoadsInv fx s2 := by
        subst hs2; split
        · have h1' : LoadsInv fx (setA s1 i { s1.app i with pendLoad := false }) :=
            loadsInv_congr h1 rfl
          have := loadsInv_of fx i h1' (loadSlot_loads fx _ i 0)
          split
          · exact this
          · exact loadsInv_congr this rfl
        · exact h1
      exact loadsInv_congr h2 rfl

theorem step_loads (fx : Fix) (s : St) (e : Ev) (h : LoadsInv fx s) : LoadsInv fx (step fx s e) := by
  cases e <;> simp only [step, at_, click] <;> repeat' split
  all_goals first
    | exact h
    | exact pendStep_loads _ _ _ _ h
    | exact loadsInv_of fx _ h (loadSlot_loads _ _ _ _)
    | (apply loadsInv_congr h; simp_all [launch_loads, loadRom_loads, flushFrame_loads,
          saveSlot_loads, refresh_loads, loopEnd_loads, faultStep_loads])

/-- **Proved (real code too):** a state is only ever applied from a whole
    file whose header names the cart it goes into (`parse_state_payload`'s
    checks); in the fixed code, also never while linked. -/
theorem loads_ok (fx : Fix) {s : St} (h : Reachable fx s) : LoadsInv fx s := by
  induction h with
  | init => intro x hx; simp [init] at hx
  | step e _ ih => exact step_loads fx _ e ih

end Loads

/-! ## The fixed code: configuration -/

section Cfg

/-- The config file holds what the user chose in Settings (the BIOS mode and
    any GUI setting), and nothing a command line or another window put there. -/
def CfgInv (s : St) : Prop :=
  (s.cfgDisk.getD Cfg.dflt).hle = s.userHle ∧ (s.cfgDisk.getD Cfg.dflt).vol = s.userVol

theorem flushFrame_cfg (s : St) (i : Bool) (io : Io) :
    (flushFrame fixed s i io).cfgDisk = s.cfgDisk ∧ (flushFrame fixed s i io).userHle = s.userHle ∧ (flushFrame fixed s i io).userVol = s.userVol := by
  cases io <;> simp only [flushFrame, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA])

theorem flushOut_cfg (s : St) (i : Bool) :
    (flushOut fixed s i).cfgDisk = s.cfgDisk ∧ (flushOut fixed s i).userHle = s.userHle ∧ (flushOut fixed s i).userVol = s.userVol := by
  simp only [flushOut] <;> repeat (first | split | simp_all [powerDown, setA])

theorem saveSlot_cfg (s : St) (i : Bool) (k : Nat) (io : Io) :
    (saveSlot fixed s i k io).cfgDisk = s.cfgDisk ∧ (saveSlot fixed s i k io).userHle = s.userHle ∧ (saveSlot fixed s i k io).userVol = s.userVol := by
  cases io <;> simp only [saveSlot, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA])

theorem loadSlot_cfg (s : St) (i : Bool) (k : Nat) :
    ((loadSlot fixed s i k).1).cfgDisk = s.cfgDisk ∧ ((loadSlot fixed s i k).1).userHle = s.userHle ∧ ((loadSlot fixed s i k).1).userVol = s.userVol := by
  simp only [loadSlot] <;> repeat (first | split | simp_all [powerDown, setA])

theorem refresh_cfg (s : St) (i : Bool) :
    (refresh fixed s i).cfgDisk = s.cfgDisk ∧ (refresh fixed s i).userHle = s.userHle ∧ (refresh fixed s i).userVol = s.userVol := by
  simp only [refresh] <;> repeat (first | split | simp_all [powerDown, setA])

theorem pendSaves_cfg (s : St) (i : Bool) (io : Io) :
    (pendSaves fixed s i io).cfgDisk = s.cfgDisk ∧ (pendSaves fixed s i io).userHle = s.userHle ∧
    (pendSaves fixed s i io).userVol = s.userVol :=
  pendSaves_pres fixed (fun t => t.cfgDisk = s.cfgDisk ∧ t.userHle = s.userHle ∧ t.userVol = s.userVol)
    s i io (fun t k ht => by have := saveSlot_cfg t i k io; simp_all) (fun _ _ ht _ => ht)
    ⟨rfl, rfl, rfl⟩

theorem endOld_cfg (s : St) (i : Bool) :
    (endOld fixed s i).cfgDisk = s.cfgDisk ∧ (endOld fixed s i).userHle = s.userHle ∧
    (endOld fixed s i).userVol = s.userVol :=
  pendSaves_cfg _ i .ok

theorem faultStep_cfg (s : St) (i : Bool) :
    (faultStep fixed s i).cfgDisk = s.cfgDisk ∧ (faultStep fixed s i).userHle = s.userHle ∧
    (faultStep fixed s i).userVol = s.userVol :=
  flushOut_cfg s i

theorem boot_cfg (s : St) (i : Bool) (r : Rom) :
    (boot fixed s i r).cfgDisk.getD Cfg.dflt = s.cfgDisk.getD Cfg.dflt ∧
    (boot fixed s i r).userHle = s.userHle ∧ (boot fixed s i r).userVol = s.userVol := by
  simp [boot, setA, fixed]

theorem loadRom_cfg (s : St) (i : Bool) (r : Rom) :
    (loadRom fixed s i r).cfgDisk.getD Cfg.dflt = s.cfgDisk.getD Cfg.dflt ∧
    (loadRom fixed s i r).userHle = s.userHle ∧ (loadRom fixed s i r).userVol = s.userVol := by
  have h := flushOut_cfg s i
  have h2 := endOld_cfg (flushOut fixed s i) i
  have h3 := boot_cfg (endOld fixed (flushOut fixed s i) i) i r
  rw [loadRom_fixed]
  split
  · exact ⟨by rw [h.1], h.2.1, h.2.2⟩
  · exact ⟨by rw [h3.1, h2.1, h.1], h3.2.1.trans (h2.2.1.trans h.2.1), h3.2.2.trans (h2.2.2.trans h.2.2)⟩

theorem launch_cfg (s : St) (i : Bool) (c : Bool) (ro : Option Rom) :
    (launch fixed s i c ro).cfgDisk.getD Cfg.dflt = s.cfgDisk.getD Cfg.dflt ∧
    (launch fixed s i c ro).userHle = s.userHle ∧ (launch fixed s i c ro).userVol = s.userVol := by
  simp only [launch]
  split <;> simp [loadRom_cfg, setA]

theorem loopEnd_cfg (s : St) (i : Bool) :
    (loopEnd fixed s i).cfgDisk = s.cfgDisk ∧ (loopEnd fixed s i).userHle = s.userHle ∧
    (loopEnd fixed s i).userVol = s.userVol := by
  rw [loopEnd_fixed]
  split
  · simp [setA]
  · generalize hs0 : setA s i { s.app i with pc := .after } = s0
    have e0 : s0.cfgDisk = s.cfgDisk ∧ s0.userHle = s.userHle ∧ s0.userVol = s.userVol := by
      subst hs0; simp [setA]
    have h2 := endOld_cfg s0 i
    generalize endOld fixed s0 i = s1 at h2 ⊢
    have h1 := flushOut_cfg s1 i
    generalize flushOut fixed s1 i = s2 at h1 ⊢
    simp only [setA]
    exact ⟨h1.1.trans (h2.1.trans e0.1), h1.2.1.trans (h2.2.1.trans e0.2.1),
      h1.2.2.trans (h2.2.2.trans e0.2.2)⟩

theorem pendStep_cfg (s : St) (i : Bool) (io : Io) :
    (pendStep fixed s i io).cfgDisk = s.cfgDisk ∧ (pendStep fixed s i io).userHle = s.userHle ∧
    (pendStep fixed s i io).userVol = s.userVol := by
  have h1 := fun t => pendSaves_cfg t i io
  have h2 := fun t => loadSlot_cfg t i 0
  simp only [pendStep] <;> repeat (first | split | simp_all [setA])

theorem cfgInv_congr {s t : St} (h : CfgInv s) (h1 : t.cfgDisk.getD Cfg.dflt = s.cfgDisk.getD Cfg.dflt)
    (h2 : t.userHle = s.userHle) (h3 : t.userVol = s.userVol) : CfgInv t := by
  unfold CfgInv at *; rw [h1, h2, h3]; exact h

theorem step_cfg (s : St) (e : Ev) (h : CfgInv s) : CfgInv (step fixed s e) := by
  cases e <;> simp only [step, at_, click] <;> repeat' split
  all_goals first
    | exact h
    | (apply cfgInv_congr h <;>
        simp_all [launch_cfg, loadRom_cfg, flushFrame_cfg, saveSlot_cfg, loadSlot_cfg, refresh_cfg,
          loopEnd_cfg, pendStep_cfg, faultStep_cfg, setA] <;> done)
    | (simp_all [CfgInv, setA, fixed])

/-- **Proved (fixed):** the config file only ever holds what the user chose in
    Settings; a command-line flag, and a second window's stale copy, never
    reach it. -/
theorem cfg_ok {s : St} (h : Reachable fixed s) : CfgInv s := by
  induction h with
  | init => simp [CfgInv, init, Cfg.dflt]
  | step e _ ih => exact step_cfg _ e ih

end Cfg

/-! ## The fixed code: save-state files are named by the game they hold -/

section StIdent

/-- Every `.state` file sits under its own game's name, and no save has
    replaced another game's state. -/
def StInv (s : St) : Prop :=
  s.foreign = [] ∧ ∀ p f, s.st p = some f → f.ident = p.1

theorem flushFrame_st (s : St) (i : Bool) (io : Io) :
    (flushFrame fixed s i io).st = s.st ∧ (flushFrame fixed s i io).foreign = s.foreign := by
  cases io <;> simp only [flushFrame, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA])

theorem flushOut_st (s : St) (i : Bool) :
    (flushOut fixed s i).st = s.st ∧ (flushOut fixed s i).foreign = s.foreign := by
  simp only [flushOut] <;> repeat (first | split | simp_all [powerDown, setA])

theorem loadSlot_st (s : St) (i : Bool) (k : Nat) :
    ((loadSlot fixed s i k).1).st = s.st ∧ ((loadSlot fixed s i k).1).foreign = s.foreign := by
  simp only [loadSlot] <;> repeat (first | split | simp_all [powerDown, setA])

theorem refresh_st (s : St) (i : Bool) :
    (refresh fixed s i).st = s.st ∧ (refresh fixed s i).foreign = s.foreign := by
  simp only [refresh] <;> repeat (first | split | simp_all [powerDown, setA])

theorem boot_st (fx : Fix) (s : St) (i : Bool) (r : Rom) :
    (boot fx s i r).st = s.st ∧ (boot fx s i r).foreign = s.foreign := by
  simp [boot, setA]

theorem stInv_congr {s t : St} (h : StInv s) (h1 : t.st = s.st) (h2 : t.foreign = s.foreign) :
    StInv t := by
  unfold StInv at *; rw [h1, h2]; exact h

theorem differs_st {s : St} (h : ∀ p f, s.st p = some f → f.ident = p.1) (r : Rom)
    (k : Nat) : differs (s.st (stPath fixed r k)) StF.ident r.game = false := by
  unfold differs
  split
  · rename_i f hf
    have := h _ _ hf
    simp [stPath, fixed] at this
    simp [this]
  · rfl

theorem st_upd_ok {s : St} (hs : ∀ p f, s.st p = some f → f.ident = p.1) (r : Rom)
    (k : Nat) (c : Core) :
    ∀ q f, upd s.st (stPath fixed r k) (some ⟨r.game, c, true⟩) q = some f → f.ident = q.1 := by
  intro q f hq
  simp only [upd_apply] at hq
  split at hq
  · rename_i hqe
    subst hqe; simp at hq; subst hq; simp [stPath, fixed]
  · exact hs q f hq

theorem saveSlot_stInv (s : St) (i : Bool) (k : Nat) (io : Io) (h : StInv s) :
    StInv (saveSlot fixed s i k io) := by
  obtain ⟨hf, hs⟩ := h
  cases hcur : (s.app i).cur with
  | none => simp only [saveSlot, hcur]; exact ⟨hf, hs⟩
  | some r =>
    cases hcore : (s.app i).core with
    | none => simp only [saveSlot, hcur, hcore]; exact ⟨hf, hs⟩
    | some c =>
      have hd := differs_st hs r k
      have hup := st_upd_ok hs r k c
      cases io <;> simp [saveSlot, hcur, hcore, hd, wr, powerDown] <;> exact ⟨hf, by assumption⟩

theorem refresh_stInv {s : St} (i : Bool) (h : StInv s) : StInv (refresh fixed s i) :=
  stInv_congr h (refresh_st s i).1 (refresh_st s i).2

theorem pendSaves_stInv (s : St) (i : Bool) (io : Io) (h : StInv s) :
    StInv (pendSaves fixed s i io) :=
  pendSaves_pres fixed StInv s i io (fun t k ht => saveSlot_stInv t i k io ht)
    (fun _ _ ht _ => stInv_congr ht rfl rfl) h

theorem endOld_stInv (s : St) (i : Bool) (h : StInv s) : StInv (endOld fixed s i) :=
  pendSaves_stInv _ i .ok (stInv_congr h rfl rfl)

theorem faultStep_stInv (s : St) (i : Bool) (h : StInv s) : StInv (faultStep fixed s i) :=
  stInv_congr h (flushOut_st s i).1 (flushOut_st s i).2

theorem loadRom_stInv (s : St) (i : Bool) (r : Rom) (h : StInv s) : StInv (loadRom fixed s i r) := by
  have h1 := stInv_congr h (flushOut_st s i).1 (flushOut_st s i).2
  rw [loadRom_fixed]
  split
  · exact h1
  · have h2 := endOld_stInv _ i h1
    exact stInv_congr h2 (boot_st _ _ _ _).1 (boot_st _ _ _ _).2

theorem launch_stInv (s : St) (i : Bool) (c : Bool) (ro : Option Rom) (h : StInv s) :
    StInv (launch fixed s i c ro) := by
  simp only [launch]
  split
  · exact loadRom_stInv _ i _ (stInv_congr h rfl rfl)
  · exact stInv_congr h rfl rfl

theorem loopEnd_stInv (s : St) (i : Bool) (h : StInv s) : StInv (loopEnd fixed s i) := by
  rw [loopEnd_fixed]
  split
  · exact stInv_congr h rfl rfl
  · have h1 := endOld_stInv _ i (stInv_congr h (t := setA s i { s.app i with pc := .after }) rfl rfl)
    exact stInv_congr h1 (flushOut_st _ i).1 (flushOut_st _ i).2

theorem pendStep_stInv (s : St) (i : Bool) (io : Io) (h : StInv s) :
    StInv (pendStep fixed s i io) := by
  simp only [pendStep]
  split
  · exact stInv_congr h rfl rfl
  · have h1 := pendSaves_stInv s i io h
    generalize pendSaves fixed s i io = s1 at h1 ⊢
    split
    · exact h1
    · generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : StInv s2 := by
        subst hs2; split
        · have := loadSlot_st (setA s1 i { s1.app i with pendLoad := false }) i 0
          split
          · exact stInv_congr h1 this.1 this.2
          · exact stInv_congr h1 this.1 this.2
        · exact h1
      exact stInv_congr h2 rfl rfl

theorem stInv_del {s : St} (h : StInv s) (p : StPath) : StInv { s with st := upd s.st p none } := by
  refine ⟨h.1, fun q f hq => ?_⟩
  simp only [upd_apply] at hq
  split at hq
  · cases hq
  · exact h.2 q f hq

theorem step_stInv (s : St) (e : Ev) (h : StInv s) : StInv (step fixed s e) := by
  cases e <;> simp only [step, at_, click] <;> repeat' split
  all_goals first
    | exact h
    | exact pendStep_stInv _ _ _ h
    | exact faultStep_stInv _ _ h
    | exact loadRom_stInv _ _ _ h
    | exact launch_stInv _ _ _ _ h
    | exact loopEnd_stInv _ _ h
    | (apply stInv_congr h <;>
        simp_all [flushFrame_st, loadSlot_st, refresh_st, setA]
        <;> done)
    | exact saveSlot_stInv _ _ _ _ (stInv_congr h rfl rfl)
    | exact refresh_stInv _ (saveSlot_stInv _ _ _ _ (stInv_congr h rfl rfl))
    | exact refresh_stInv _ (stInv_del (stInv_congr h rfl rfl) _)
    | exact refresh_stInv _ (stInv_congr (stInv_del (stInv_congr h rfl rfl) _) rfl rfl)

/-- **Proved (fixed):** every save-state file holds a state of the game it
    is named after, and no save ever replaces another game's state. -/
theorem st_ok {s : St} (h : Reachable fixed s) : StInv s := by
  induction h with
  | init => exact ⟨rfl, fun p f hp => by simp [init] at hp⟩
  | step e _ ih => exact step_stInv _ e ih

end StIdent

/-! ## The fixed code: rewind never crosses a state load -/

section Rewind

/-- The timelines of an app's core and of its rewind ring. -/
def lr (a : App) : Option Nat × List Nat := (a.core.map Core.line, a.rewind.map Core.line)

/-- Every snapshot in the ring is from the core's own timeline. -/
def RewOK (a : App) : Prop := ∀ l, (lr a).1 = some l → ∀ x ∈ (lr a).2, x = l

def RewInv (s : St) : Prop := s.staleRewind = 0 ∧ ∀ j, RewOK (s.app j)

theorem rewInv_of {s t : St} (h : RewInv s) (h1 : t.staleRewind = s.staleRewind)
    (h2 : ∀ j, lr (t.app j) = lr (s.app j)) : RewInv t := by
  refine ⟨h1 ▸ h.1, fun j => ?_⟩
  unfold RewOK; rw [h2 j]; exact h.2 j

theorem rewInv_fresh {s t : St} (i : Bool) (h : RewInv s) (h1 : t.staleRewind = s.staleRewind)
    (h2 : ∀ j, j ≠ i → lr (t.app j) = lr (s.app j)) (h3 : (t.app i).rewind = []) : RewInv t := by
  refine ⟨h1 ▸ h.1, fun j => ?_⟩
  by_cases hj : j = i
  · subst hj; intro l _ x hx; simp [lr, h3] at hx
  · unfold RewOK; rw [h2 j hj]; exact h.2 j

theorem flushFrame_lr (s : St) (i : Bool) (io : Io) :
    (flushFrame fixed s i io).staleRewind = s.staleRewind ∧ ∀ j, lr ((flushFrame fixed s i io).app j) = lr (s.app j) := by
  cases io <;> simp only [flushFrame, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA, lr, upd_apply])

theorem flushOut_lr (s : St) (i : Bool) :
    (flushOut fixed s i).staleRewind = s.staleRewind ∧ ∀ j, lr ((flushOut fixed s i).app j) = lr (s.app j) := by
  simp only [flushOut] <;> repeat (first | split | simp_all [powerDown, setA, lr, upd_apply])

theorem saveSlot_lr (s : St) (i : Bool) (k : Nat) (io : Io) :
    (saveSlot fixed s i k io).staleRewind = s.staleRewind ∧ ∀ j, lr ((saveSlot fixed s i k io).app j) = lr (s.app j) := by
  cases io <;> simp only [saveSlot, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA, lr, upd_apply])

theorem refresh_lr (s : St) (i : Bool) :
    (refresh fixed s i).staleRewind = s.staleRewind ∧ ∀ j, lr ((refresh fixed s i).app j) = lr (s.app j) := by
  simp only [refresh] <;> repeat (first | split | simp_all [powerDown, setA, lr, upd_apply])


theorem rewInv_setA {s : St} (i : Bool) {a : App} (h : RewInv s) (ha : RewOK a) :
    RewInv (setA s i a) := by
  refine ⟨h.1, fun j => ?_⟩
  simp only [setA_app, upd_apply]
  split
  · exact ha
  · exact h.2 j

theorem rewOK_of {a b : App} (h : RewOK a) (e : lr b = lr a) : RewOK b := by
  unfold RewOK; rw [e]; exact h

theorem rewInv_setA_lr {s : St} (i : Bool) {a : App} (h : RewInv s) (e : lr a = lr (s.app i)) :
    RewInv (setA s i a) := rewInv_setA i h (rewOK_of (h.2 i) e)

theorem rewInv_ff {s : St} (i : Bool) (io : Io) (h : RewInv s) : RewInv (flushFrame fixed s i io) :=
  rewInv_of h (flushFrame_lr s i io).1 (flushFrame_lr s i io).2
theorem rewInv_fo {s : St} (i : Bool) (h : RewInv s) : RewInv (flushOut fixed s i) :=
  rewInv_of h (flushOut_lr s i).1 (flushOut_lr s i).2
theorem rewInv_ss {s : St} (i : Bool) (k : Nat) (io : Io) (h : RewInv s) :
    RewInv (saveSlot fixed s i k io) :=
  rewInv_of h (saveSlot_lr s i k io).1 (saveSlot_lr s i k io).2
theorem rewInv_rf {s : St} (i : Bool) (h : RewInv s) : RewInv (refresh fixed s i) :=
  rewInv_of h (refresh_lr s i).1 (refresh_lr s i).2

theorem rewOK_empty (a : App) (h : a.rewind = []) : RewOK a := by
  intro l _ x hx; simp [lr, h] at hx

theorem pendSaves_rew (s : St) (i : Bool) (io : Io) (h : RewInv s) :
    RewInv (pendSaves fixed s i io) :=
  pendSaves_pres fixed RewInv s i io (fun t k ht => rewInv_ss i k io ht)
    (fun t a ht hl => rewInv_setA_lr i ht (by simp only [lr, hl.2.1, hl.2.2.1])) h

theorem endOld_rew (s : St) (i : Bool) (h : RewInv s) : RewInv (endOld fixed s i) :=
  pendSaves_rew _ i .ok (rewInv_setA_lr i h rfl)

theorem faultStep_rew (s : St) (i : Bool) (h : RewInv s) : RewInv (faultStep fixed s i) :=
  rewInv_setA i (rewInv_fo i h) (rewOK_empty _ rfl)

theorem boot_rew (fx : Fix) (s : St) (i : Bool) (r : Rom) (h : RewInv s) : RewInv (boot fx s i r) := by
  simp only [boot]
  exact rewInv_setA i (rewInv_of h rfl (fun _ => rfl)) (rewOK_empty _ rfl)

theorem loadRom_rew (s : St) (i : Bool) (r : Rom) (h : RewInv s) : RewInv (loadRom fixed s i r) := by
  rw [loadRom_fixed]
  split
  · exact rewInv_fo i h
  · exact boot_rew _ _ i r (endOld_rew _ i (rewInv_fo i h))

theorem launch_rew (s : St) (i : Bool) (c : Bool) (ro : Option Rom) (h : RewInv s) :
    RewInv (launch fixed s i c ro) := by
  simp only [launch]
  split
  · exact loadRom_rew _ i _ (rewInv_setA i h (rewOK_empty _ rfl))
  · exact rewInv_setA i h (rewOK_empty _ rfl)

theorem loadSlot_rew (s : St) (i : Bool) (k : Nat) (h : RewInv s) :
    RewInv (loadSlot fixed s i k).1 := by
  simp only [loadSlot]
  repeat' split
  all_goals first
    | exact h
    | (refine rewInv_setA i ⟨h.1, h.2⟩ ?_
       intro l _ x hx; simp_all [lr, fixed])

theorem loopEnd_rew (s : St) (i : Bool) (h : RewInv s) : RewInv (loopEnd fixed s i) := by
  rw [loopEnd_fixed]
  split
  · exact rewInv_setA_lr i h rfl
  · exact rewInv_setA_lr i (rewInv_fo i (endOld_rew _ i (rewInv_setA_lr i h rfl))) rfl

theorem pendStep_rew (s : St) (i : Bool) (io : Io) (h : RewInv s) : RewInv (pendStep fixed s i io) := by
  simp only [pendStep]
  split
  · exact rewInv_setA_lr i h rfl
  · have h1 := pendSaves_rew s i io h
    generalize pendSaves fixed s i io = s1 at h1 ⊢
    split
    · exact h1
    · generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : RewInv s2 := by
        subst hs2; split
        · have := loadSlot_rew _ i 0 (rewInv_setA_lr i h1 (a := { s1.app i with pendLoad := false }) rfl)
          split
          · exact this
          · exact rewInv_setA_lr i this rfl
        · exact h1
      exact rewInv_setA_lr i h2 rfl

theorem rewOK_frame (a : App) (c : Core) (hc : a.core = some c) (h : RewOK a) (c' : Core)
    (hl : c'.line = c.line) (ph : Phase) (m : Bool) (rw : List Core)
    (hrw : rw = a.rewind ∨ rw = c' :: a.rewind) :
    RewOK { a with core := some c', pc := ph, mid := m, rewind := rw } := by
  have hok : ∀ y ∈ a.rewind, y.line = c.line := fun y hy =>
    h c.line (by simp [lr, hc]) y.line (List.mem_map_of_mem hy)
  intro l hl' x hx
  simp only [lr, Option.map_some, Option.some.injEq] at hl'
  subst hl'
  simp only [lr, List.mem_map] at hx
  obtain ⟨y, hy, rfl⟩ := hx
  rcases hrw with rfl | rfl
  · rw [hl]; exact hok y hy
  · simp only [List.mem_cons] at hy
    rcases hy with rfl | hy
    · rfl
    · rw [hl]; exact hok y hy

theorem rewOK_pop (a : App) (hd : Core) (tl : List Core) (c : Core) (hr : a.rewind = hd :: tl)
    (hc : a.core = some c) (h : RewOK a) :
    hd.line = c.line ∧ RewOK { a with core := some { hd with dirty := true }, rewind := tl, pc := .pend } := by
  have hok : ∀ y ∈ a.rewind, y.line = c.line := fun y hy =>
    h c.line (by simp [lr, hc]) y.line (List.mem_map_of_mem hy)
  have hh : hd.line = c.line := hok hd (by simp [hr])
  refine ⟨hh, ?_⟩
  intro l hl' x hx
  simp only [lr, Option.map_some, Option.some.injEq] at hl'
  subst hl'
  simp only [lr, List.mem_map] at hx
  obtain ⟨y, hy, rfl⟩ := hx
  rw [hh]; exact hok y (by simp [hr, hy])

theorem step_rew (s : St) (e : Ev) (h : RewInv s) : RewInv (step fixed s e) := by
  cases e
  case frame i w io =>
    simp only [step]
    split
    · have h1 := rewInv_ff i io h
      generalize flushFrame fixed s i io = s1 at h1 ⊢
      split
      · exact h1
      · split
        · rename_i c hc
          exact rewInv_setA i ⟨h1.1, h1.2⟩
            (rewOK_frame _ c hc (h1.2 i) _ (by split <;> rfl) _ _ _ (by split <;> simp))
        · exact h1
    · exact h
  case rewindPop i =>
    simp only [step]
    split
    · split
      · rename_i hd tl c hr hc
        obtain ⟨hh, hok⟩ := rewOK_pop _ hd tl c hr hc (h.2 i)
        exact rewInv_setA i ⟨by simp [h.1, hh], h.2⟩ hok
      · exact rewInv_setA_lr i h rfl
    · exact h
  case linkUp i =>
    simp only [step, at_]
    repeat' split
    all_goals first
      | exact h
      | exact rewInv_setA_lr i h rfl
      | exact rewInv_setA i h (by intro l _ x hx; simp [lr] at hx)
  all_goals simp only [step, at_, click] <;> repeat' split
  all_goals first
    | exact h
    | exact rewInv_setA_lr _ h rfl
    | exact launch_rew _ _ _ _ h
    | exact loadRom_rew _ _ _ h
    | exact pendStep_rew _ _ _ h
    | exact faultStep_rew _ _ h
    | exact loopEnd_rew _ _ h
    | exact (loadSlot_rew _ _ _ h)
    | exact rewInv_of h rfl (fun _ => rfl)
    | exact rewInv_rf _ (rewInv_setA_lr _ h rfl)
    | exact rewInv_setA_lr _ (rewInv_rf _ h) rfl
    | exact rewInv_ss _ _ _ (rewInv_of h rfl (fun _ => rfl))
    | exact rewInv_rf _ (rewInv_ss _ _ _ (rewInv_of h rfl (fun _ => rfl)))
    | exact rewInv_rf _ (rewInv_of h rfl (fun _ => rfl))

/-- **Proved (fixed):** hold-to-rewind only ever steps back through the
    loaded state's own past. -/
theorem rewind_ok {s : St} (h : Reachable fixed s) : RewInv s := by
  induction h with
  | init => exact ⟨rfl, fun j l hl => by simp [init, lr, App.off] at hl⟩
  | step e _ ih => exact step_rew _ e ih

end Rewind

/-! ## The fixed code: two windows, one file each; the grid shows the truth -/

section Excl

/-- Two live windows never run games whose files collide. -/
def Excl (s : St) : Prop :=
  ∀ j r r', live (s.app j) = true → live (s.app !j) = true → (s.app j).cur = some r →
    (s.app !j).cur = some r' → conflict r r' = false

/-- A live window's `.sav` is exactly what it last read or wrote. -/
def BaseJ (s : St) (j : Bool) : Prop :=
  live (s.app j) = true → ∀ r, (s.app j).cur = some r →
    s.sav (savPath r) = (s.app j).base

/-- A live window whose Save States grid is marked fresh shows its current
    game's slot files, exactly as they are on disk. -/
def ViewJ (s : St) (j : Bool) : Prop :=
  live (s.app j) = true → ∀ r, (s.app j).cur = some r → (s.app j).wasOpen = true →
    (s.app j).view = some r ∧ ∀ k, (s.app j).viewFiles k = s.st (stPath fixed r k)

/-- In the window phase an open Save States window has been refreshed. -/
def WinJ (s : St) (j : Bool) : Prop :=
  (s.app j).pc = .win → (s.app j).win = true → (s.app j).wasOpen = true

def FI (s : St) : Prop :=
  Excl s ∧ (∀ j, BaseJ s j) ∧ (∀ j, ViewJ s j) ∧ (∀ j, WinJ s j) ∧ s.clobbers = [] ∧ s.blind = []

/-- `FI` with `ViewJ` for `i` left out: what holds between a change to `i`'s
    own slot files and the refresh (or `mark_stale`) that follows it. -/
def FIx (s : St) (i : Bool) : Prop :=
  Excl s ∧ (∀ j, BaseJ s j) ∧ ViewJ s (!i) ∧ (∀ j, WinJ s j) ∧ s.clobbers = [] ∧ s.blind = []

theorem conflict_symm (r r' : Rom) : conflict r r' = conflict r' r := by
  have e : ∀ x y : Nat, (x == y) = (y == x) := fun x y => by
    by_cases h : x = y
    · subst h; rfl
    · rw [beq_false_of_ne h, beq_false_of_ne (Ne.symm h)]
  simp only [conflict, sameFiles, sameStates, e r.dir, e r.base, e r.game, e r.ext]

theorem savPath_eq {r r' : Rom} (h : savPath r = savPath r') : conflict r r' = true := by
  simp [savPath] at h
  obtain ⟨h1, h2⟩ := h
  simp [conflict, sameFiles, h1, h2]

theorem stPath_eq {r r' : Rom} {k k' : Nat}
    (h : stPath fixed r k = stPath fixed r' k') : conflict r r' = true := by
  simp [stPath, fixed] at h
  obtain ⟨h1, h2, h3, _⟩ := h
  simp [conflict, sameStates, h1, h2, h3]

/-- Two live windows' files are distinct. -/
theorem distinct {s : St} (h : Excl s) {j : Bool} {r r' : Rom} (hl : live (s.app j) = true)
    (hl' : live (s.app !j) = true) (hc : (s.app j).cur = some r) (hc' : (s.app !j).cur = some r') :
    savPath r ≠ savPath r' ∧ ∀ k k', stPath fixed r k ≠ stPath fixed r' k' := by
  constructor
  · intro he
    have := h j r r' hl hl' hc hc'
    rw [savPath_eq he] at this; cases this
  · intro k k' he
    have := h j r r' hl hl' hc hc'
    rw [stPath_eq he] at this; cases this

/-- What `FI` reads of an app, apart from `base`. -/
structure SameNB (a b : App) : Prop where
  live : live a = live b
  cur : a.cur = b.cur
  view : a.view = b.view
  files : a.viewFiles = b.viewFiles
  wasOpen : a.wasOpen = b.wasOpen
  win : a.win = b.win
  pcwin : a.pc = .win → b.pc = .win

theorem SameNB.rfl' (a : App) : SameNB a a := ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩

theorem sameNB_upd {f : Bool → App} {i : Bool} {a : App} (h : SameNB a (f i)) (j : Bool) :
    SameNB (upd f i a j) (f j) := by
  simp only [upd_apply]
  split
  · rename_i hj; subst hj; exact h
  · exact SameNB.rfl' _

theorem other_eq {i j : Bool} (h : j ≠ i) : j = !i := by cases i <;> cases j <;> simp_all

/-- `FI` moves along any change that keeps what it reads of every app (but
    `base`), keeps the state files and ghosts, and re-establishes `BaseJ`. -/
theorem fi_transfer {s t : St} (h : FI s) (hA : ∀ j, SameNB (t.app j) (s.app j))
    (hB : ∀ j, BaseJ t j) (hst : t.st = s.st) (hc : t.clobbers = s.clobbers)
    (hb : t.blind = s.blind) : FI t := by
  obtain ⟨hx, _, hv, hw, hcl, hbl⟩ := h
  refine ⟨?_, hB, ?_, ?_, hc ▸ hcl, hb ▸ hbl⟩
  · intro j r r' hl hl' hcur hcur'
    rw [(hA j).live] at hl; rw [(hA !j).live] at hl'
    rw [(hA j).cur] at hcur; rw [(hA !j).cur] at hcur'
    exact hx j r r' hl hl' hcur hcur'
  · intro j hl r hcur hwo
    rw [(hA j).live] at hl; rw [(hA j).cur] at hcur; rw [(hA j).wasOpen] at hwo
    rw [(hA j).view, (hA j).files, hst]
    exact hv j hl r hcur hwo
  · intro j hpc hwin
    have hpc' := (hA j).pcwin hpc; rw [(hA j).win] at hwin
    rw [(hA j).wasOpen]
    exact hw j hpc' hwin

theorem base_congr {s t : St} (hbase : ∀ j, BaseJ s j) (hA : ∀ j, SameNB (t.app j) (s.app j))
    (hb : ∀ j, (t.app j).base = (s.app j).base) (hsav : t.sav = s.sav) : ∀ j, BaseJ t j := by
  intro j hl r hc
  rw [(hA j).live] at hl; rw [(hA j).cur] at hc
  rw [hsav, hb j]
  exact hbase j hl r hc

theorem fi_congr {s t : St} (h : FI s) (hA : ∀ j, SameNB (t.app j) (s.app j))
    (hb : ∀ j, (t.app j).base = (s.app j).base) (hsav : t.sav = s.sav)
    (hst : t.st = s.st) (hc : t.clobbers = s.clobbers) (hbl : t.blind = s.blind) : FI t :=
  fi_transfer h hA (base_congr h.2.1 hA hb hsav) hst hc hbl

theorem fi_setA {s : St} {i : Bool} {a : App} (h : FI s) (ha : SameNB a (s.app i))
    (hb : a.base = (s.app i).base) : FI (setA s i a) :=
  fi_congr h (sameNB_upd ha) (fun j => by simp only [setA_app, upd_apply]; split <;> simp_all) rfl rfl rfl rfl

theorem fi_powerDown {s : St} (h : FI s) : FI (powerDown s) := by
  obtain ⟨_, _, _, _, hcl, hbl⟩ := h
  refine ⟨?_, ?_, ?_, ?_, hcl, hbl⟩
  · intro j r r' hl; simp [powerDown, live] at hl
  · intro j hl; simp [powerDown, live] at hl
  · intro j hl; simp [powerDown, live] at hl
  · intro j hpc; simp [powerDown] at hpc

/-- A write of `v` to live window `i`'s own `.sav`, recorded as its new base. -/
theorem base_write {s t : St} {i : Bool} {r : Rom} {v : Bat} (hx : Excl s)
    (hbase : ∀ j, BaseJ s j) (hl : live (s.app i) = true) (hc : (s.app i).cur = some r)
    (hA : ∀ j, SameNB (t.app j) (s.app j)) (hbi : (t.app i).base = some v)
    (hbo : (t.app !i).base = (s.app !i).base)
    (hsav : t.sav = upd s.sav (savPath r) (some v)) : ∀ j, BaseJ t j := by
  intro j hl' r1 hc1
  rw [(hA j).live] at hl'; rw [(hA j).cur] at hc1
  rw [hsav]
  by_cases hj : j = i
  · subst hj
    rw [hc] at hc1; cases hc1
    rw [upd_same, hbi]
  · have hj' := other_eq hj; subst hj'
    have hne : savPath r1 ≠ savPath r :=
      Ne.symm (distinct hx hl (by simpa using hl') hc (by simpa using hc1)).1
    simp only [upd_apply, hne, ite_false, hbo]
    exact hbase _ hl' r1 hc1

theorem live_of_pc {a : App} {ph : Phase} (h : a.pc = ph)
    (hp : ph ≠ .off ∧ ph ≠ .dead ∧ ph ≠ .exited) : live a = true := by
  unfold live; rw [h]; cases ph <;> simp_all

/-- The app `i` with only non-`FI` fields and `base` changed. -/
theorem sameNB_upd_i {s : St} {i : Bool} {a : App} (h : SameNB a (s.app i)) :
    ∀ j, SameNB ((setA s i a).app j) (s.app j) := sameNB_upd h

theorem setA_other {s : St} {i : Bool} {a : App} : (setA s i a).app (!i) = s.app (!i) := by
  simp [setA, upd_apply]

theorem setA_self {s : St} {i : Bool} {a : App} : (setA s i a).app i = a := by
  simp [setA]

/-- A flush of window `i`'s dirty battery to its own file (the per-frame
    `Saves` flush, and `flush_batteries` at a switch or quit), from a state
    satisfying `FI`: no clobber, and `FI` again. -/
theorem fi_flushWrite {s : St} {i : Bool} {r : Rom} {b : Bat} (h : FI s)
    (hl : live (s.app i) = true) (hc : (s.app i).cur = some r) (a : App)
    (ha : SameNB a (s.app i)) (hab : a.base = some b) (tr : Nat) :
    FI (setA { s with sav := upd s.sav (savPath r) (some b), truncs := tr } i a) := by
  refine fi_transfer h (sameNB_upd_i ha) ?_ rfl rfl rfl
  exact base_write h.1 h.2.1 hl hc (sameNB_upd_i ha) (by rw [setA_self]; exact hab)
    (by rw [setA_other]) rfl

theorem flushFrame_F {s : St} {i : Bool} (io : Io) (h : FI s) (hpc : (s.app i).pc = .emu) :
    FI (flushFrame fixed s i io) := by
  have hl : live (s.app i) = true := live_of_pc hpc (by simp)
  simp only [flushFrame]
  cases hcur : (s.app i).cur with
  | none => exact h
  | some r =>
    cases hcore : (s.app i).core with
    | none => exact h
    | some c =>
      simp only
      cases hd : c.dirty <;> cases hram : c.ram
      all_goals try exact h
      rename_i bat
      have hb := h.2.1 i hl r hcur
      simp only [hb, ite_true]
      cases io
      all_goals simp only [wr, fixed_atomic, fixed_catchIo, cuts_true, Bool.not_true, Bool.and_false,
        Bool.false_eq_true, ite_false, ite_true, reduceCtorEq]
      · refine fi_flushWrite h hl hcur _ ?_ ?_ _
        · exact ⟨rfl, by simp [hcur], rfl, rfl, rfl, rfl, id⟩
        · simp
      · refine fi_setA (fi_congr h (fun _ => SameNB.rfl' _) (fun _ => rfl) rfl rfl rfl rfl) ?_ ?_
        · exact ⟨rfl, by simp [hcur], rfl, rfl, rfl, rfl, id⟩
        · simp [hb]
      · refine fi_setA (fi_congr h (fun _ => SameNB.rfl' _) (fun _ => rfl) rfl rfl rfl rfl) ?_ ?_
        · exact ⟨rfl, by simp [hcur], rfl, rfl, rfl, rfl, id⟩
        · simp [hb]
      · exact fi_powerDown (fi_congr h (fun _ => SameNB.rfl' _) (fun _ => rfl) rfl rfl rfl rfl)

theorem flushOut_F {s : St} {i : Bool} (h : FI s) (hl : live (s.app i) = true) :
    FI (flushOut fixed s i) := by
  simp only [flushOut]
  cases hcur : (s.app i).cur with
  | none => exact h
  | some r =>
    cases hcore : (s.app i).core with
    | none => exact h
    | some c =>
      simp only
      cases hd : c.dirty <;> cases hram : c.ram
      all_goals try exact h
      rename_i bat
      have hb := h.2.1 i hl r hcur
      simp only [hb, ite_true, fixed_flushGba, Bool.not_true, Bool.and_false, Bool.false_eq_true, ite_false]
      refine fi_flushWrite h hl hcur _ ?_ ?_ s.truncs
      · exact ⟨rfl, by simp [hcur], rfl, rfl, rfl, rfl, id⟩
      · rfl

/-- What `flushOut` leaves of every app: all `FI` reads but `base`, and the phase. -/
theorem flushOut_app (s : St) (i : Bool) (j : Bool) :
    SameNB ((flushOut fixed s i).app j) (s.app j) ∧ ((flushOut fixed s i).app j).pc = (s.app j).pc ∧
    ((flushOut fixed s i).app j).running = (s.app j).running ∧
    (j ≠ i → (flushOut fixed s i).app j = s.app j) := by
  simp only [flushOut]
  repeat' split
  all_goals first
    | exact ⟨SameNB.rfl' _, rfl, rfl, fun _ => rfl⟩
    | (simp only [setA_app, upd_apply]
       split
       · rename_i hj; subst hj
         exact ⟨⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩, rfl, rfl, fun h => absurd rfl h⟩
       · exact ⟨SameNB.rfl' _, rfl, rfl, fun _ => rfl⟩)

theorem flushOut_rest (s : St) (i : Bool) :
    (flushOut fixed s i).st = s.st ∧ (flushOut fixed s i).blind = s.blind := by
  simp only [flushOut] <;> repeat (first | split | simp_all [setA])

/-- A boot of ROM `r` in live window `i` (not in the window phase), which the
    lock let through (no live window has a colliding game), from a state
    satisfying `FI`. -/
theorem fi_boot {s t : St} {i : Bool} {r : Rom} (h : FIx s i) (hw : (s.app i).pc ≠ .win)
    (ha_pc : (t.app i).pc = (s.app i).pc) (ha_cur : (t.app i).cur = some r)
    (key : live (s.app !i) = true → ∀ r', (s.app !i).cur = some r' → conflict r r' = false)
    (ha_base : (t.app i).base = s.sav (savPath r)) (ha_wo : (t.app i).wasOpen = false)
    (ho : t.app (!i) = s.app (!i)) (hsav : t.sav = s.sav) (hst : t.st = s.st)
    (hcl : t.clobbers = s.clobbers) (hbl : t.blind = s.blind) : FI t := by
  obtain ⟨hx, hbase, hv, hwj, hcl0, hbl0⟩ := h
  refine ⟨?_, ?_, ?_, ?_, hcl ▸ hcl0, hbl ▸ hbl0⟩
  · intro j r1 r2 hl1 hl2 hc1 hc2
    by_cases hj : j = i
    · subst hj
      rw [ho] at hl2 hc2
      rw [ha_cur] at hc1; cases hc1
      exact key hl2 r2 hc2
    · have hj' := other_eq hj; subst hj'
      simp only [Bool.not_not] at hl2 hc2
      rw [ho] at hl1 hc1
      rw [ha_cur] at hc2; cases hc2
      rw [conflict_symm]; exact key hl1 r1 hc1
  · intro j hl1 r1 hc1
    by_cases hj : j = i
    · subst hj
      rw [ha_cur] at hc1; cases hc1
      rw [hsav, ha_base]
    · have hj' := other_eq hj; subst hj'
      rw [ho] at hl1 hc1 ⊢; rw [hsav]; exact hbase _ hl1 r1 hc1
  · intro j hl1 r1 hc1 hwo
    by_cases hj : j = i
    · subst hj; rw [ha_wo] at hwo; cases hwo
    · have hj' := other_eq hj; subst hj'
      rw [ho] at hl1 hc1 hwo ⊢; rw [hst]; exact hv hl1 r1 hc1 hwo
  · intro j hpc hwin
    by_cases hj : j = i
    · subst hj; rw [ha_pc] at hpc; exact absurd hpc hw
    · have hj' := other_eq hj; subst hj'
      rw [ho] at hpc hwin ⊢; exact hwj _ hpc hwin

/-- What `holds` reads is the other window's app. -/
theorem holds_false {s : St} {i : Bool} {same : Rom → Rom → Bool} {r : Rom}
    (h : holds s i same r = false) (hl : live (s.app !i) = true) {r' : Rom}
    (hc : (s.app !i).cur = some r') : same r r' = false := by
  simp only [holds, hl, hc, Bool.true_and] at h; exact h

theorem fi_to_fix {s : St} (i : Bool) (h : FI s) : FIx s i :=
  ⟨h.1, h.2.1, h.2.2.1 _, h.2.2.2.1, h.2.2.2.2.1, h.2.2.2.2.2⟩

theorem fix_dead {s : St} {i : Bool} (h : FIx s i) (hl : live (s.app i) = false) : FI s := by
  obtain ⟨hx, hb, hv, hw, hc, hbl⟩ := h
  refine ⟨hx, hb, fun j => ?_, hw, hc, hbl⟩
  by_cases hj : j = i
  · subst hj; intro hl'; rw [hl] at hl'; cases hl'
  · have := other_eq hj; subst this; exact hv

/-- An app `i` that is not running (killed or left the loop). -/
theorem fi_offline {s : St} {i : Bool} {a : App} (h : FI s) (hl : live a = false) (hw : a.pc ≠ .win) :
    FI (setA s i a) := by
  obtain ⟨hx, hb, hv, hwj, hc, hbl⟩ := h
  have hi : (setA s i a).app i = a := setA_self
  have ho : (setA s i a).app (!i) = s.app (!i) := setA_other
  refine ⟨?_, ?_, ?_, ?_, hc, hbl⟩
  · intro j r r' hl1 hl2 hc1 hc2
    by_cases hj : j = i
    · subst hj; rw [hi, hl] at hl1; cases hl1
    · have := other_eq hj; subst this
      simp only [Bool.not_not] at hl2; rw [hi, hl] at hl2; cases hl2
  · intro j hl1
    by_cases hj : j = i
    · subst hj; rw [hi, hl] at hl1; cases hl1
    · have := other_eq hj; subst this; rw [ho] at hl1 ⊢; exact hb _ hl1
  · intro j hl1
    by_cases hj : j = i
    · subst hj; rw [hi, hl] at hl1; cases hl1
    · have := other_eq hj; subst this; rw [ho] at hl1 ⊢; exact hv _ hl1
  · intro j hpc
    by_cases hj : j = i
    · subst hj; rw [hi] at hpc; exact absurd hpc hw
    · have := other_eq hj; subst this; rw [ho] at hpc ⊢; exact hwj _ hpc

/-- A fresh app with no game loaded. -/
theorem fi_fresh {s : St} {i : Bool} {a : App} (h : FI s) (hc : a.cur = none) (hw : a.pc ≠ .win) :
    FI (setA s i a) := by
  obtain ⟨hx, hb, hv, hwj, hcl, hbl⟩ := h
  have hi : (setA s i a).app i = a := setA_self
  have ho : (setA s i a).app (!i) = s.app (!i) := setA_other
  refine ⟨?_, ?_, ?_, ?_, hcl, hbl⟩
  · intro j r r' hl1 hl2 hc1 hc2
    by_cases hj : j = i
    · subst hj; rw [hi, hc] at hc1; cases hc1
    · have := other_eq hj; subst this
      simp only [Bool.not_not] at hc2; rw [hi, hc] at hc2; cases hc2
  · intro j hl1 r hc1
    by_cases hj : j = i
    · subst hj; rw [hi, hc] at hc1; cases hc1
    · have := other_eq hj; subst this; rw [ho] at hl1 hc1 ⊢; exact hb _ hl1 r hc1
  · intro j hl1 r hc1
    by_cases hj : j = i
    · subst hj; rw [hi, hc] at hc1; cases hc1
    · have := other_eq hj; subst this; rw [ho] at hl1 hc1 ⊢; exact hv _ hl1 r hc1
  · intro j hpc
    by_cases hj : j = i
    · subst hj; rw [hi] at hpc; exact absurd hpc hw
    · have := other_eq hj; subst this; rw [ho] at hpc ⊢; exact hwj _ hpc

theorem loadSlot_F {s : St} (i : Bool) (k : Nat) (h : FI s) : FI (loadSlot fixed s i k).1 := by
  simp only [loadSlot]
  repeat' split
  all_goals first
    | exact h
    | exact fi_setA (fi_congr h (fun _ => SameNB.rfl' _) (fun _ => rfl) rfl rfl rfl rfl)
        ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl

/-- Replacing app `i` by one that keeps what `Excl` and `BaseJ` read and
    satisfies `ViewJ i` and `WinJ i` itself, from `FIx s i`. -/
theorem fix_setA_view {s : St} {i : Bool} {a : App} (h : FIx s i)
    (hl : live a = live (s.app i)) (hc : a.cur = (s.app i).cur)
    (hb : a.base = (s.app i).base)
    (hW : a.pc = .win → a.win = true → a.wasOpen = true)
    (hV : live a = true → ∀ r, a.cur = some r → a.wasOpen = true →
      a.view = some r ∧ ∀ k, a.viewFiles k = s.st (stPath fixed r k)) :
    FI (setA s i a) := by
  obtain ⟨hx, hbj, hv, hwj, hcl, hbl⟩ := h
  have hi : (setA s i a).app i = a := setA_self
  have ho : (setA s i a).app (!i) = s.app (!i) := setA_other
  refine ⟨?_, ?_, ?_, ?_, hcl, hbl⟩
  · intro j r1 r2 hl1 hl2 hc1 hc2
    by_cases hj : j = i
    · subst hj
      rw [hi] at hl1 hc1; rw [ho] at hl2 hc2
      rw [hl] at hl1; rw [hc] at hc1
      exact hx j r1 r2 hl1 hl2 hc1 hc2
    · have := other_eq hj; subst this
      simp only [Bool.not_not] at hl2 hc2
      rw [hi] at hl2 hc2; rw [ho] at hl1 hc1
      rw [hl] at hl2; rw [hc] at hc2
      exact hx (!i) r1 r2 hl1 (by simpa using hl2) hc1 (by simpa using hc2)
  · intro j hl1 r1 hc1
    by_cases hj : j = i
    · subst hj
      rw [hi] at hl1 hc1 ⊢; rw [hl] at hl1; rw [hc] at hc1; rw [hb]
      exact hbj j hl1 r1 hc1
    · have := other_eq hj; subst this
      rw [ho] at hl1 hc1 ⊢; exact hbj _ hl1 r1 hc1
  · intro j
    by_cases hj : j = i
    · subst hj; unfold ViewJ; rw [hi]; exact hV
    · have := other_eq hj; subst this
      intro hl1 r1 hc1 hw1; rw [ho] at hl1 hc1 hw1 ⊢; exact hv hl1 r1 hc1 hw1
  · intro j
    by_cases hj : j = i
    · subst hj; unfold WinJ; rw [hi]; exact hW
    · have := other_eq hj; subst this
      intro hpc1 hwin1; rw [ho] at hpc1 hwin1 ⊢; exact hwj _ hpc1 hwin1

theorem fix_refresh {s : St} {i : Bool} (h : FIx s i) : FI (refresh fixed s i) := by
  simp only [refresh]
  split
  · rename_i r hcur
    refine fix_setA_view h rfl rfl rfl (h.2.2.2.1 i) ?_
    intro _ r1 hc1 _
    simp only [hcur] at hc1; cases hc1
    exact ⟨rfl, fun _ => rfl⟩
  · rename_i hcur
    refine fix_setA_view h rfl rfl rfl (h.2.2.2.1 i) ?_
    intro _ r1 hc1; simp only [hcur] at hc1; cases hc1

theorem fi_refresh {s : St} (i : Bool) (h : FI s) : FI (refresh fixed s i) := fix_refresh (fi_to_fix i h)

/-- `mark_stale` (or a load_rom in the fixed code) outside the window phase. -/
theorem fix_stale {s : St} {i : Bool} (h : FIx s i) (hw : (s.app i).pc ≠ .win) (n : Bool) :
    FI (setA s i { s.app i with wasOpen := false, notice := n }) :=
  fix_setA_view h rfl rfl rfl (fun hp => absurd hp hw) (fun _ _ _ hwo => by cases hwo)

theorem fi_allDead {t : St} (hd : ∀ j, (t.app j).pc = .dead) (hcl : t.clobbers = [])
    (hbl : t.blind = []) : FI t := by
  have hl : ∀ j, live (t.app j) = false := fun j => by simp [live, hd j]
  refine ⟨?_, ?_, ?_, ?_, hcl, hbl⟩
  · intro j r r' hl1; rw [hl] at hl1; cases hl1
  · intro j hl1; rw [hl] at hl1; cases hl1
  · intro j hl1; rw [hl] at hl1; cases hl1
  · intro j hpc; rw [hd] at hpc; cases hpc

/-- A change to window `i`'s own slot file `stPath r k` only. -/
theorem fix_stWrite {s t : St} {i : Bool} {r : Rom} {k : Nat} (h : FI s)
    (hl : live (s.app i) = true) (hc : (s.app i).cur = some r)
    (happ : t.app = s.app) (hsav : t.sav = s.sav) (hcl : t.clobbers = s.clobbers)
    (hbl : t.blind = s.blind) (hst : ∀ q, q ≠ stPath fixed r k → t.st q = s.st q) :
    FIx t i := by
  obtain ⟨hx, hb, hv, hw, hcl0, hbl0⟩ := h
  refine ⟨?_, ?_, ?_, ?_, hcl ▸ hcl0, hbl ▸ hbl0⟩
  · intro j; rw [happ]; exact hx j
  · intro j hl1 r1 hc1; rw [happ] at hl1 hc1 ⊢; rw [hsav]; exact hb j hl1 r1 hc1
  · intro hl1 r1 hc1 hwo
    rw [happ] at hl1 hc1 hwo ⊢
    obtain ⟨h1, h2⟩ := hv (!i) hl1 r1 hc1 hwo
    refine ⟨h1, fun k' => ?_⟩
    rw [h2 k', hst]
    exact (distinct hx hl hl1 hc hc1).2 k k' ∘ Eq.symm
  · intro j; unfold WinJ; rw [happ]; exact hw j

theorem saveSlot_F {s : St} {i : Bool} (k : Nat) (io : Io) (h : FI s) (hl : live (s.app i) = true) :
    FIx (saveSlot fixed s i k io) i := by
  simp only [saveSlot]
  cases hcur : (s.app i).cur with
  | none => exact fi_to_fix i h
  | some r =>
    cases hcore : (s.app i).core with
    | none => exact fi_to_fix i h
    | some c =>
      simp only
      have hst : ∀ (v : Option StF), ∀ q, q ≠ stPath fixed r k →
          upd s.st (stPath fixed r k) v q = s.st q := fun v q hq => by
        simp only [upd_apply, hq, ite_false]
      cases io <;> simp only [wr, fixed_atomic, ite_true, reduceCtorEq, ite_false]
      all_goals first
        | exact fix_stWrite (k := k) h hl hcur rfl rfl rfl rfl (hst _)
        | exact fix_stWrite (k := k) h hl hcur rfl rfl rfl rfl (fun _ _ => rfl)
        | exact fi_to_fix i (fi_allDead (fun j => rfl) h.2.2.2.2.1 h.2.2.2.2.2)

theorem saveSlot_pc (s : St) (i : Bool) (k : Nat) (io : Io) (j : Bool) :
    ((saveSlot fixed s i k io).app j).pc = (s.app j).pc ∨ ((saveSlot fixed s i k io).app j).pc = .dead := by
  simp only [saveSlot]
  cases io <;> simp only [wr, fixed_atomic, ite_true, reduceCtorEq, ite_false] <;> repeat' split
  all_goals first | exact Or.inl rfl | exact Or.inr rfl

/-- The window's queued Saves, each followed by `mark_stale`, from `FI`. -/
theorem saveQ_F {i : Bool} (io : Io) (q : List (Nat × Rom)) : ∀ s : St, FI s →
    live (s.app i) = true → (s.app i).pc ≠ .win → FI (saveQ fixed i io s q) := by
  induction q with
  | nil => intro s h _ _; exact h
  | cons p q ih =>
    intro s h hl hw
    simp only [saveQ]
    have hs := saveSlot_F p.1 io h hl
    have hp := saveSlot_pc s i p.1 io i
    split
    · rename_i hd; exact fix_dead hs (by simp [live, hd])
    · rename_i hnd
      have hp' : ((saveSlot fixed s i p.1 io).app i).pc = (s.app i).pc := by
        rcases hp with hp | hp
        · exact hp
        · exact absurd hp hnd
      apply ih
      · exact fix_setA_view hs rfl rfl rfl (fun hp2 => absurd (hp'.symm.trans hp2) hw)
          (fun _ _ _ hwo => by cases hwo)
      · rw [setA_self]; unfold live at hl ⊢; rw [hp']; exact hl
      · rw [setA_self]; rw [hp']; exact hw

/-- `process_pending_saves` from `FI`, outside the window phase: `FI` again,
    the phase kept unless the power went. -/
theorem pendSaves_F {s : St} {i : Bool} (io : Io) (h : FI s) (hl : live (s.app i) = true)
    (hw : (s.app i).pc ≠ .win) :
    FI (pendSaves fixed s i io) ∧
    (((pendSaves fixed s i io).app i).pc = (s.app i).pc ∨
     ((pendSaves fixed s i io).app i).pc = .dead) := by
  have h0 : FI (setA s i { s.app i with pendSave := false, slots := [] }) :=
    fi_setA h ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl
  have hq : FI (quickSave fixed s i io) ∧ (((quickSave fixed s i io).app i).pc = (s.app i).pc ∨
      ((quickSave fixed s i io).app i).pc = .dead) := by
    simp only [quickSave]
    split
    · have hs := saveSlot_F 0 io h0 (by rw [setA_self]; exact hl)
      have hp := saveSlot_pc (setA s i { s.app i with pendSave := false, slots := [] }) i 0 io i
      have hx : ((setA s i { s.app i with pendSave := false, slots := [] }).app i).pc =
          (s.app i).pc := by rw [setA_self]
      rw [hx] at hp
      refine ⟨fix_stale hs (by rcases hp with hp | hp <;> rw [hp] <;> simp [hw]) _, ?_⟩
      rw [setA_self]; exact hp
    · exact ⟨h0, Or.inl (by rw [setA_self])⟩
  simp only [pendSaves]
  generalize quickSave fixed s i io = s1 at hq ⊢
  obtain ⟨h1, hp1⟩ := hq
  split
  · exact ⟨h1, hp1⟩
  · rename_i hnd
    have hp1' : (s1.app i).pc = (s.app i).pc := by
      rcases hp1 with hp1 | hp1
      · exact hp1
      · exact absurd hp1 hnd
    refine ⟨saveQ_F io _ s1 h1 (by unfold live at hl ⊢; rw [hp1']; exact hl)
      (by rw [hp1']; exact hw), ?_⟩
    rcases saveQ_pc fixed i io (s.app i).slots s1 with hq | hq
    · left; rw [hq, hp1']
    · right; exact hq

/-- With every write landing, `process_pending_saves` leaves the phase and
    the other window as they were. -/
theorem pendSaves_ok_app (s : St) (i : Bool) :
    ((pendSaves fixed s i .ok).app i).pc = (s.app i).pc ∧
    (pendSaves fixed s i .ok).app (!i) = s.app (!i) :=
  pendSaves_pres fixed (fun t => (t.app i).pc = (s.app i).pc ∧ t.app (!i) = s.app (!i)) s i .ok
    (fun t k ht => by simp only [saveSlot_ok_app]; exact ht)
    (fun t a ht hl => by
      constructor
      · show ((setA t i a).app i).pc = _
        rw [setA_self]; exact hl.2.2.2.2.2.1.trans ht.1
      · show (setA t i a).app (!i) = _
        rw [setA_other]; exact ht.2)
    ⟨rfl, rfl⟩

/-- `load_rom`'s end of the outgoing game: the link ends and the pending
    saves are written to the outgoing game's own slots. -/
theorem endOld_F {s : St} {i : Bool} (h : FI s) (hl : live (s.app i) = true)
    (hw : (s.app i).pc ≠ .win) :
    FIx (endOld fixed s i) i ∧ ((endOld fixed s i).app i).pc = (s.app i).pc ∧
    (endOld fixed s i).app (!i) = s.app (!i) := by
  have h0 : FI (setA s i { s.app i with linked := false, setup := false, mid := false }) :=
    fi_setA h ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl
  have hp := pendSaves_ok_app (setA s i { s.app i with linked := false, setup := false, mid := false }) i
  simp only [endOld]
  refine ⟨fi_to_fix i (pendSaves_F .ok h0 (by rw [setA_self]; exact hl)
    (by rw [setA_self]; exact hw)).1, ?_, ?_⟩
  · rw [hp.1, setA_self]
  · rw [hp.2, setA_other]

theorem faultStep_F {s : St} {i : Bool} (h : FI s) (hl : live (s.app i) = true) :
    FI (faultStep fixed s i) :=
  fi_fresh (flushOut_F h hl) rfl (afterFault_ne _).1

theorem loadRom_F {s : St} {i : Bool} (r : Rom) (h : FI s) (hl : live (s.app i) = true)
    (hw : (s.app i).pc ≠ .win) : FI (loadRom fixed s i r) := by
  have h0 := flushOut_F h hl
  have hA := flushOut_app s i i
  rw [loadRom_fixed]
  generalize flushOut fixed s i = s0 at h0 hA ⊢
  split
  · exact h0
  · rename_i hs
    simp only [Bool.not_eq_true] at hs
    obtain ⟨h1, hp1, ho1⟩ := endOld_F h0 (hA.1.live.trans hl) (by rw [hA.2.1]; exact hw)
    refine fi_boot (r := r) h1 (by rw [hp1, hA.2.1]; exact hw) ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_ ?_
    · simp [boot, setA, upd_apply]
    · simp [boot, setA, upd_apply]
    · rw [ho1]; exact fun hl' _ hc' => holds_false hs hl' hc'
    all_goals simp [boot, setA, upd_apply, fixed]

theorem launch_F {s : St} {i : Bool} (c : Bool) (ro : Option Rom) (h : FI s) :
    FI (launch fixed s i c ro) := by
  simp only [launch]
  split
  · rename_i r
    refine loadRom_F r (fi_fresh h rfl (by simp)) ?_ ?_
    · rw [setA_self]; rfl
    · rw [setA_self]; simp
  · exact fi_fresh h rfl (by simp)

theorem fix_saved {s : St} {i : Bool} (h : FIx s i) :
    FI (if (s.app i).pc = .dead then s else refresh fixed s i) := by
  split
  · exact fix_dead h (by simp [live, *])
  · exact fix_refresh h

/-- `endOld` from `FI`, outside the window phase. -/
theorem endOld_FI {s : St} {i : Bool} (h : FI s) (hl : live (s.app i) = true)
    (hw : (s.app i).pc ≠ .win) :
    FI (endOld fixed s i) ∧ ((endOld fixed s i).app i).pc = (s.app i).pc := by
  have h0 : FI (setA s i { s.app i with linked := false, setup := false, mid := false }) :=
    fi_setA h ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl
  have hp := pendSaves_ok_app (setA s i { s.app i with linked := false, setup := false, mid := false }) i
  simp only [endOld]
  refine ⟨(pendSaves_F .ok h0 (by rw [setA_self]; exact hl) (by rw [setA_self]; exact hw)).1, ?_⟩
  rw [hp.1, setA_self]

theorem loopEnd_F {s : St} {i : Bool} (h : FI s) (hl : live (s.app i) = true) :
    FI (loopEnd fixed s i) := by
  rw [loopEnd_fixed]
  split
  · exact fi_setA h ⟨by rw [hl]; rfl, rfl, rfl, rfl, rfl, rfl, fun hp => by cases hp⟩ rfl
  · have h0 : FI (setA s i { s.app i with pc := .after }) :=
      fi_setA h ⟨by rw [hl]; rfl, rfl, rfl, rfl, rfl, rfl, fun hp => by cases hp⟩ rfl
    obtain ⟨h1, hp1⟩ := endOld_FI h0 (by rw [setA_self]; rfl) (by rw [setA_self]; simp)
    rw [setA_self] at hp1
    exact fi_offline (flushOut_F h1 (by unfold live; rw [hp1])) (by simp [live]) (by simp)

theorem pendStep_F {s : St} {i : Bool} (io : Io) (h : FI s) (hpc : (s.app i).pc = .pend) :
    FI (pendStep fixed s i io) := by
  have hl : live (s.app i) = true := live_of_pc hpc (by simp)
  simp only [pendStep]
  split
  · exact fi_setA h ⟨by rw [hl]; rfl, rfl, rfl, rfl, rfl, rfl, fun hp => by cases hp⟩ rfl
  · have h1 := pendSaves_F io h hl (by rw [hpc]; simp)
    rw [hpc] at h1
    generalize pendSaves fixed s i io = s1 at h1 ⊢
    obtain ⟨h1, hp1⟩ := h1
    split
    · exact h1
    · rename_i hnd
      have hp1' : (s1.app i).pc = .pend := by rcases hp1 with hp1 | hp1; exact hp1; exact absurd hp1 hnd
      generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : FI s2 ∧ (s2.app i).pc = .pend := by
        subst hs2; split
        · have h0 : FI (setA s1 i { s1.app i with pendLoad := false }) :=
            fi_setA h1 ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl
          have hL := loadSlot_F i 0 h0
          have hLp : ((loadSlot fixed (setA s1 i { s1.app i with pendLoad := false }) i 0).1.app i).pc =
              .pend := by
            simp only [loadSlot]; repeat' split
            all_goals simp [setA, hp1']
          split
          · exact ⟨hL, hLp⟩
          · exact ⟨fi_setA hL ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl, by rw [setA_self]; exact hLp⟩
        · exact ⟨h1, hp1'⟩
      obtain ⟨h2, hp2⟩ := h2
      exact fi_setA h2 ⟨by simp [live, hp2], rfl, rfl, rfl, rfl, rfl, fun hp => by cases hp⟩ rfl

theorem flushFrame_pc (s : St) (i : Bool) (io : Io) :
    ((flushFrame fixed s i io).app i).pc = (s.app i).pc ∨ ((flushFrame fixed s i io).app i).pc = .dead := by
  cases io <;> simp only [flushFrame, wr, fixed_atomic, cuts_true, fixed_catchIo] <;> repeat' split
  all_goals first | exact Or.inl rfl | exact Or.inr rfl | simp_all [setA, powerDown]

theorem refresh_view (s : St) (i : Bool) :
    (refresh fixed s i).st = s.st ∧ ∀ r, ((refresh fixed s i).app i).cur = some r →
      ((refresh fixed s i).app i).view = some r ∧
      ∀ k, ((refresh fixed s i).app i).viewFiles k = s.st (stPath fixed r k) := by
  simp only [refresh]
  split
  · rename_i r0 hcur
    refine ⟨rfl, fun r hr => ?_⟩
    simp only [setA_self] at hr ⊢
    rw [hcur] at hr; cases hr
    exact ⟨rfl, fun _ => rfl⟩
  · rename_i hcur
    refine ⟨rfl, fun r hr => ?_⟩
    simp only [setA_self] at hr; rw [hcur] at hr; cases hr

theorem refresh_app (s : St) (i : Bool) :
    live ((refresh fixed s i).app i) = live (s.app i) ∧ ((refresh fixed s i).app i).cur = (s.app i).cur ∧
    ((refresh fixed s i).app i).base = (s.app i).base ∧
    ((refresh fixed s i).app i).pc = (s.app i).pc := by
  simp only [refresh]; split <;> simp [setA_self, live]

/-- The Save States grid a click lands on shows the files on disk. -/
theorem view_at_click {s : St} {i : Bool} {r : Rom} (h : FI s) (hpc : (s.app i).pc = .win)
    (hwin : (s.app i).win = true) (hc : (s.app i).cur = some r) (k : Nat) :
    (s.app i).viewFiles k = s.st (stPath fixed r k) :=
  (h.2.2.1 i (live_of_pc hpc (by simp)) r hc (h.2.2.2.1 i hpc hwin)).2 k

theorem step_F (s : St) (e : Ev) (h : FI s) : FI (step fixed s e) := by
  cases e
  case launch i c ro =>
    simp only [step]; split <;> first | exact launch_F c ro h | exact h
  case frame i w io =>
    simp only [step]
    split
    · rename_i hcond
      have hpc : (s.app i).pc = .emu := by simp at hcond; exact hcond.1.1.1.1
      have h1 := flushFrame_F io h hpc
      have hp1 := flushFrame_pc s i io
      rw [hpc] at hp1
      generalize flushFrame fixed s i io = s1 at h1 hp1 ⊢
      split
      · exact h1
      · rename_i hnd
        have hp1' : (s1.app i).pc = .emu := by rcases hp1 with hp1 | hp1; exact hp1; exact absurd hp1 hnd
        split
        · exact fi_setA (fi_congr h1 (fun _ => SameNB.rfl' _) (fun _ => rfl) rfl rfl rfl rfl)
            ⟨by simp [live, hp1'], rfl, rfl, rfl, rfl, rfl, fun hp => by cases hp⟩ rfl
        · exact h1
    · exact h
  case mStates i =>
    simp only [step, click]
    repeat' split
    all_goals first
      | exact h
      | exact fix_setA_view (fi_to_fix i h) rfl rfl rfl (fun hp => by simp_all) (h.2.2.1 i)
  case mDone i =>
    simp only [step, at_]
    split
    · rename_i hpc
      have hl : live (s.app i) = true := live_of_pc hpc (by simp)
      have hlw : ∀ a : App, a.pc = .win → live a = true := fun a ha => live_of_pc ha (by simp)
      split
      · exact fix_setA_view (fi_to_fix i h) (by rw [hl]; rfl) rfl rfl (fun _ hw => by simp_all)
          (fun _ _ _ hwo => by cases hwo)
      · split
        · have h1 := fi_refresh i h
          obtain ⟨hst, hv⟩ := refresh_view s i
          obtain ⟨ha1, ha2, ha3, _⟩ := refresh_app s i
          refine fix_setA_view (fi_to_fix i h1) (by rw [ha1, hl]; rfl) rfl rfl (fun _ _ => rfl) ?_
          intro _ r hr _
          obtain ⟨hv1, hv2⟩ := hv r hr
          exact ⟨hv1, fun k => by rw [hv2 k, hst]⟩
        · rename_i hwin hwo
          exact fix_setA_view (fi_to_fix i h) (by rw [hl]; rfl) rfl rfl (fun _ _ => by simpa using hwo)
            (fun _ r hc hw1 => h.2.2.1 i hl r hc hw1)
    · exact h
  case wSave i k io =>
    simp only [step, click]
    split
    · rename_i hcl
      have hpc : (s.app i).pc = .win := by simp at hcl; exact hcl.1
      have hl : live (s.app i) = true := live_of_pc hpc (by simp)
      split
      · exact h
      · rename_i hwin
        simp only [Bool.not_eq_true', Bool.not_eq_false] at hwin
        split
        · rename_i r hcur
          have hv := view_at_click h hpc (by simpa using hwin) hcur k
          simp only [hv, ite_true]
          have h0 : FI { s with blind := s.blind } := h
          split
          · exact fi_refresh i (fi_setA h0 ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl)
          · exact fix_saved (saveSlot_F k io h0 hl)
        · exact h
    · exact h
  case wDelete i k =>
    simp only [step, click]
    split
    · rename_i hcl
      have hpc : (s.app i).pc = .win := by simp at hcl; exact hcl.1
      have hl : live (s.app i) = true := live_of_pc hpc (by simp)
      split
      · exact h
      · rename_i hwin
        split
        · rename_i r hcur
          have hv := view_at_click h hpc (by simp_all) hcur k
          simp only [hv, true_or, decide_true, Bool.true_or, ite_true]
          refine fi_setA (fix_refresh (fix_stWrite (k := k) h hl hcur rfl rfl rfl rfl ?_))
            ⟨rfl, rfl, rfl, rfl, rfl, rfl, id⟩ rfl
          intro q hq; simp only [upd_apply, hq, ite_false]
        · exact h
    · exact h
  case wClose i =>
    simp only [step, click]
    split
    · exact fix_setA_view (fi_to_fix i h) rfl rfl rfl (fun _ hw => by cases hw) (h.2.2.1 i)
    · exact h
  case drop i r =>
    simp only [step, at_]; split
    · rename_i hpc; exact loadRom_F r h (live_of_pc hpc (by simp)) (by simp [hpc])
    · exact h
  case fault i =>
    simp only [step]; split
    · rename_i hc
      exact faultStep_F h (by unfold live; split <;> simp_all [fixed])
    · exact h
  case mOpen i r =>
    simp only [step, click]; split
    · rename_i hpc
      have hpc' : (s.app i).pc = .menu := by simp at hpc; exact hpc.1
      exact loadRom_F r h (live_of_pc hpc' (by simp)) (by simp [hpc'])
    · exact h
  case noPresent i =>
    simp only [step, at_]; split
    · rename_i hpc; exact loopEnd_F h (live_of_pc hpc (by simp))
    · exact h
  case presentDone i =>
    simp only [step, at_]; split
    · rename_i hpc; exact loopEnd_F h (live_of_pc hpc (by simp))
    · exact h
  all_goals simp only [step, at_, click]
  all_goals repeat' split
  all_goals first
    | exact h
    | exact fi_setA h ⟨by simp_all [live], rfl, rfl, rfl, rfl, rfl, fun hp => by simp_all⟩ rfl
    | exact pendStep_F _ h (by simp_all)
    | exact loadRom_F _ h (live_of_pc (by simp_all) (by simp)) (by simp_all)
    | exact loopEnd_F h (live_of_pc (by simp_all) (by simp))
    | exact (loadSlot_F _ _ h)
    | exact fi_congr h (fun _ => SameNB.rfl' _) (fun _ => rfl) rfl rfl rfl rfl

/-- **Proved (fixed):** under every interleaving of two windows: no two live
    windows write the same battery file; a battery write never replaces
    content its writer has not seen (`clobbers = []`); every click in the
    Save States window lands on a grid that shows the current game's files
    as they are on disk (`blind = []`). -/
theorem fi_ok {s : St} (h : Reachable fixed s) : FI s := by
  induction h with
  | init =>
    refine ⟨?_, ?_, ?_, ?_, rfl, rfl⟩
    · intro j r r' hl; simp [init, App.off, live] at hl
    · intro j hl; simp [init, App.off, live] at hl
    · intro j hl; simp [init, App.off, live] at hl
    · intro j hpc; simp [init, App.off] at hpc
  | step e _ ih => exact step_F _ e ih

/-- **Proved (fixed):** two live windows never write the same `.sav` or
    `.cht` (both named by `savPath`) nor the same save-state file. -/
theorem two_windows_distinct {s : St} (h : Reachable fixed s) {r r' : Rom}
    (hl : live (s.app false) = true) (hl' : live (s.app true) = true)
    (hc : (s.app false).cur = some r) (hc' : (s.app true).cur = some r') :
    savPath r ≠ savPath r' ∧ ∀ k k', stPath fixed r k ≠ stPath fixed r' k' :=
  distinct (j := false) (fi_ok h).1 hl hl' hc hc'

end Excl

/-! ## No state is written from inside a frame

At 7d69f19a the Rust wrote a state at a frame boundary on every path but
one: the Save States window's Save while the linked frame was parked on the
peer (`bug_window_save_while_parked`, on `fixedPrev`). 879966bdb queues that
Save (`Pending::slot_save`) and writes it once the frame is whole. -/

section Mid

/-- What `MidInv` reads of an app. -/
def ml (a : App) : Bool × Bool := (a.mid, a.linked)

/-- A core stopped inside a frame is a linked one, parked on its peer. -/
def MidOK (a : App) : Prop := a.mid = true → a.linked = true

/-- Only a linked core is ever stopped inside a frame, and no state file was
    written from one. -/
def MidInv (s : St) : Prop := s.midSaves = 0 ∧ ∀ j, MidOK (s.app j)

theorem midOK_of {a b : App} (h : MidOK a) (e : ml b = ml a) : MidOK b := by
  simp only [ml, Prod.mk.injEq] at e
  intro hm
  rw [e.2]; apply h; rw [← e.1]; exact hm

theorem midOK_false (a : App) (ha : a.mid = false) : MidOK a := by
  intro hm; rw [ha] at hm; cases hm

theorem midInv_of {s t : St} (h : MidInv s) (h1 : t.midSaves = s.midSaves)
    (h2 : ∀ j, ml (t.app j) = ml (s.app j)) : MidInv t :=
  ⟨h1 ▸ h.1, fun j => midOK_of (h.2 j) (h2 j)⟩

theorem midInv_setA {s : St} (i : Bool) {a : App} (h : MidInv s) (ha : MidOK a) :
    MidInv (setA s i a) := by
  refine ⟨h.1, fun j => ?_⟩
  simp only [setA_app, upd_apply]; split
  · exact ha
  · exact h.2 j

theorem midInv_setA_ml {s : St} (i : Bool) {a : App} (h : MidInv s) (e : ml a = ml (s.app i)) :
    MidInv (setA s i a) := midInv_setA i h (midOK_of (h.2 i) e)

theorem flushFrame_mid (s : St) (i : Bool) (io : Io) :
    (flushFrame fixed s i io).midSaves = s.midSaves ∧
    ∀ j, ml ((flushFrame fixed s i io).app j) = ml (s.app j) := by
  cases io <;> simp only [flushFrame, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA, upd_apply, ml])

theorem flushOut_mid (s : St) (i : Bool) :
    (flushOut fixed s i).midSaves = s.midSaves ∧
    ∀ j, ml ((flushOut fixed s i).app j) = ml (s.app j) := by
  simp only [flushOut] <;> repeat (first | split | simp_all [powerDown, setA, upd_apply, ml])

theorem loadSlot_mid (s : St) (i : Bool) (k : Nat) :
    ((loadSlot fixed s i k).1).midSaves = s.midSaves ∧
    ∀ j, ml (((loadSlot fixed s i k).1).app j) = ml (s.app j) := by
  simp only [loadSlot] <;> repeat (first | split | simp_all [powerDown, setA, upd_apply, ml])

theorem refresh_mid (s : St) (i : Bool) :
    (refresh fixed s i).midSaves = s.midSaves ∧
    ∀ j, ml ((refresh fixed s i).app j) = ml (s.app j) := by
  simp only [refresh] <;> repeat (first | split | simp_all [powerDown, setA, upd_apply, ml])

/-- A slot write from a core that is not stopped inside a frame. -/
theorem saveSlot_midInv (s : St) (i : Bool) (k : Nat) (io : Io) (h : MidInv s)
    (hm : (s.app i).mid = false) : MidInv (saveSlot fixed s i k io) := by
  refine midInv_of h ?_ ?_
  · cases io <;> simp only [saveSlot, wr, fixed_atomic, cuts_true] <;>
      repeat (first | split | simp_all [powerDown, setA, upd_apply])
  · intro j
    cases io <;> simp only [saveSlot, wr, fixed_atomic, cuts_true] <;>
      repeat (first | split | simp_all [powerDown, setA, upd_apply, ml])

theorem saveSlot_ml (s : St) (i : Bool) (k : Nat) (io : Io) (j : Bool) :
    ml ((saveSlot fixed s i k io).app j) = ml (s.app j) := by
  cases io <;> simp only [saveSlot, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA, upd_apply, ml])

/-- `process_pending_saves` from a core not stopped inside a frame. -/
theorem pendSaves_midInv (s : St) (i : Bool) (io : Io) (h : MidInv s)
    (hm : (s.app i).mid = false) : MidInv (pendSaves fixed s i io) :=
  (pendSaves_pres fixed (fun t => MidInv t ∧ (t.app i).mid = false) s i io
    (fun t k ht => ⟨saveSlot_midInv t i k io ht.1 ht.2, by
      have := saveSlot_ml t i k io i
      simp only [ml, Prod.mk.injEq] at this
      rw [this.1]; exact ht.2⟩)
    (fun t a ht hl => ⟨midInv_setA_ml i ht.1 (by simp only [ml, hl.2.2.2.1, hl.2.2.2.2.1]),
      by rw [setA_self]; exact hl.2.2.2.1.trans ht.2⟩)
    ⟨h, hm⟩).1

theorem endOld_midInv (s : St) (i : Bool) (h : MidInv s) : MidInv (endOld fixed s i) := by
  have h0 : MidInv (setA s i { s.app i with linked := false, setup := false, mid := false }) :=
    midInv_setA i h (midOK_false _ rfl)
  exact pendSaves_midInv _ i .ok h0 (by rw [setA_self])

theorem faultStep_midInv (s : St) (i : Bool) (h : MidInv s) : MidInv (faultStep fixed s i) :=
  midInv_setA i (midInv_of h (flushOut_mid s i).1 (flushOut_mid s i).2) (midOK_false _ rfl)

theorem boot_mid (fx : Fix) (s : St) (i : Bool) (r : Rom) :
    (boot fx s i r).midSaves = s.midSaves ∧ ∀ j, ml ((boot fx s i r).app j) = ml (s.app j) := by
  refine ⟨rfl, fun j => ?_⟩
  simp only [boot, setA_app, upd_apply, noteBoot_app]
  split <;> simp_all [ml]

theorem loadRom_midInv (s : St) (i : Bool) (r : Rom) (h : MidInv s) :
    MidInv (loadRom fixed s i r) := by
  have h0 := midInv_of h (flushOut_mid s i).1 (flushOut_mid s i).2
  rw [loadRom_fixed]
  split
  · exact h0
  · have h1 := endOld_midInv _ i h0
    exact midInv_of h1 (boot_mid _ _ _ _).1 (boot_mid _ _ _ _).2

theorem launch_midInv (s : St) (i : Bool) (c : Bool) (ro : Option Rom) (h : MidInv s) :
    MidInv (launch fixed s i c ro) := by
  simp only [launch]
  split
  · exact loadRom_midInv _ i _ (midInv_setA i h (midOK_false _ rfl))
  · exact midInv_setA i h (midOK_false _ rfl)

theorem loopEnd_midInv (s : St) (i : Bool) (h : MidInv s) : MidInv (loopEnd fixed s i) := by
  rw [loopEnd_fixed]
  split
  · exact midInv_setA_ml i h rfl
  · have h1 := endOld_midInv _ i (midInv_setA_ml i h (a := { s.app i with pc := .after }) rfl)
    have h0 := midInv_of h1 (flushOut_mid _ i).1 (flushOut_mid _ i).2
    exact midInv_setA_ml i h0 rfl

theorem pendStep_midInv (s : St) (i : Bool) (io : Io) (h : MidInv s) :
    MidInv (pendStep fixed s i io) := by
  simp only [pendStep]
  split
  · exact midInv_setA_ml i h rfl
  · rename_i hgo
    have hm : (s.app i).mid = false := by
      cases hmi : (s.app i).mid
      · rfl
      · have hlk := h.2 i hmi
        simp [hmi, hlk, fixed] at hgo
    have h1 := pendSaves_midInv s i io h hm
    generalize pendSaves fixed s i io = s1 at h1 ⊢
    split
    · exact h1
    · generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : MidInv s2 := by
        subst hs2; split
        · have h1' := midInv_setA_ml i h1 (a := { s1.app i with pendLoad := false }) rfl
          have := midInv_of h1' (loadSlot_mid _ i 0).1 (loadSlot_mid _ i 0).2
          split
          · exact this
          · exact midInv_setA_ml i this rfl
        · exact h1
      exact midInv_setA_ml i h2 rfl

theorem midInv_ff {s : St} (i : Bool) (io : Io) (h : MidInv s) :
    MidInv (flushFrame fixed s i io) :=
  midInv_of h (flushFrame_mid s i io).1 (flushFrame_mid s i io).2
theorem midInv_rf {s : St} (i : Bool) (h : MidInv s) : MidInv (refresh fixed s i) :=
  midInv_of h (refresh_mid s i).1 (refresh_mid s i).2

theorem step_midInv (s : St) (e : Ev) (h : MidInv s) : MidInv (step fixed s e) := by
  cases e
  case linkPark i =>
    simp only [step]
    split
    · rename_i hc
      refine midInv_setA i h (fun _ => ?_)
      show (s.app i).linked = true
      cases hlk : (s.app i).linked
      · simp [hlk] at hc
      · rfl
    · exact h
  case wSave i k io =>
    have hmf : (fixed.parkGate && (s.app i).linked && (s.app i).mid) = false →
        (s.app i).mid = false := fun hp => by
      cases hmi : (s.app i).mid
      · rfl
      · have hlk := h.2 i hmi
        simp [hmi, hlk, fixed] at hp
    simp only [step, click]
    repeat' split
    all_goals first
      | exact h
      | exact midInv_rf _ (midInv_setA_ml i (midInv_of h rfl (fun _ => rfl)) rfl)
      | (refine saveSlot_midInv _ i k io (midInv_of h rfl (fun _ => rfl)) ?_
         exact hmf (by simp_all))
      | (refine midInv_rf _ (saveSlot_midInv _ i k io (midInv_of h rfl (fun _ => rfl)) ?_)
         exact hmf (by simp_all))
  case fault i =>
    simp only [step]; split
    · exact faultStep_midInv _ _ h
    · exact h
  all_goals simp only [step, at_, click] <;> repeat' split
  all_goals first
    | exact h
    | exact midInv_setA_ml _ h rfl
    | exact midInv_setA _ h (midOK_false _ rfl)
    | exact midInv_setA _ h (fun _ => rfl)
    | exact midInv_setA _ h (fun hm => by simp [fixed] at hm)
    | exact launch_midInv _ _ _ _ h
    | exact loadRom_midInv _ _ _ h
    | exact pendStep_midInv _ _ _ h
    | exact loopEnd_midInv _ _ h
    | exact midInv_of h (loadSlot_mid _ _ _).1 (loadSlot_mid _ _ _).2
    | exact midInv_of h rfl (fun _ => rfl)
    | exact midInv_ff _ _ h
    | exact midInv_setA _ (midInv_ff _ _ h) (midOK_false _ rfl)
    | exact midInv_rf _ (midInv_of h rfl (fun _ => rfl))
    | exact midInv_setA_ml _ (midInv_rf _ h) rfl

/-- **Proved (fixed):** no state file is ever written from a core stopped
    inside a frame. -/
theorem mid_ok {s : St} (h : Reachable fixed s) : MidInv s := by
  induction h with
  | init => exact ⟨rfl, fun _ hm => by simp [init, App.off] at hm⟩
  | step e _ ih => exact step_midInv _ e ih

end Mid

/-! ## A queued Save lands in its own game's slot

The window's Save, queued while the linked frame is parked
(`Pending::slot_save`), keeps only a slot number; the write at the frame's
end (`process_pending_saves`) is `save_state_slot` of whatever game is loaded
then. It must be the game whose grid the Save was clicked in. Every way the
game can change between the two drains or drops the queue first: `load_rom`
writes it for the outgoing game before the swap (and its refusals return
before they touch it), `core_fault` drops it (`pending.clear()`), and a new
process starts with none.

017af9e56: and no Save waits on a slot the window deleted after it was
clicked. `on_delete` takes the slot out of the queue (`slot_delete`) before
it deletes the file; at 879966bdb the Save stayed and wrote the file back
(`bug_delete_undone_by_queued_save`). 198ef2dae: the same for a Quick Save
waiting when the Quick slot is deleted (`slot_delete(0)` clears `save`; at
017af9e56 it wrote the slot back, `bug_delete_undone_by_waiting_quick_save`).
The ghost `gone` holds the slot files the window deleted, less those a Save
was asked for since (the window's, queued, or a Quick Save for slot 0). -/

section Queue

/-- Every queued Save was clicked while the game loaded now was, and after
    the window's last Delete of its slot; a waiting Quick Save was asked for
    after the last Delete of the Quick slot. -/
def QOK (a : App) : Prop :=
  (∀ p ∈ a.slots, a.cur = some p.2 ∧ stPath fixed p.2 p.1 ∉ a.gone) ∧
  (a.pendSave = true → ∀ r, a.cur = some r → stPath fixed r 0 ∉ a.gone)

def QInv (s : St) : Prop := ∀ j, QOK (s.app j)

/-- What `QInv` reads of an app. -/
def qa (a : App) : Option Rom × List (Nat × Rom) × List StPath × Bool :=
  (a.cur, a.slots, a.gone, a.pendSave)

theorem qOK_of {a b : App} (h : QOK a) (e : qa b = qa a) : QOK b := by
  simp only [qa, Prod.mk.injEq] at e
  obtain ⟨e1, e2, e3, e4⟩ := e
  refine ⟨fun p hp => ?_, fun hs r hr => ?_⟩
  · rw [e1, e3]; exact h.1 p (e2 ▸ hp)
  · rw [e3]; exact h.2 (e4 ▸ hs) r (e1 ▸ hr)

theorem qInv_of {s t : St} (h : QInv s) (e : ∀ j, qa (t.app j) = qa (s.app j)) : QInv t :=
  fun j => qOK_of (h j) (e j)

theorem qInv_setA {s : St} (i : Bool) {a : App} (h : QInv s) (ha : QOK a) : QInv (setA s i a) := by
  intro j; simp only [setA_app, upd_apply]; split
  · exact ha
  · exact h j

theorem qInv_setA_qa {s : St} (i : Bool) {a : App} (h : QInv s) (e : qa a = qa (s.app i)) :
    QInv (setA s i a) := qInv_setA i h (qOK_of (h i) e)

theorem qOK_nil (a : App) (h : a.slots = []) (h2 : a.pendSave = false) : QOK a := by
  refine ⟨fun p hp => ?_, fun hs => ?_⟩
  · rw [h] at hp; cases hp
  · rw [h2] at hs; cases hs

theorem qOK_queue {a : App} {r : Rom} (h : QOK a) (hc : a.cur = some r) (k : Nat) :
    QOK { a with slots := queueSlot a.slots k r,
                 gone := a.gone.filter (fun x => x != stPath fixed r k) } := by
  have hg : ∀ x, x ∉ a.gone → x ∉ a.gone.filter (fun x => x != stPath fixed r k) :=
    fun x hx hm => hx (List.mem_filter.mp hm).1
  refine ⟨fun p hp => ?_, fun hs r' hr' => hg _ (h.2 hs r' hr')⟩
  show a.cur = some p.2 ∧ _
  simp only [queueSlot] at hp
  split at hp
  · exact ⟨(h.1 p hp).1, hg _ (h.1 p hp).2⟩
  · simp only [List.mem_append, List.mem_singleton] at hp
    rcases hp with hp | rfl
    · exact ⟨(h.1 p hp).1, hg _ (h.1 p hp).2⟩
    · refine ⟨hc, fun hm => ?_⟩
      have := (List.mem_filter.mp hm).2
      simp at this

/-- A Quick Save asked for (Ctrl+S, File > Quick Save) is a later Save of
    the Quick slot. -/
theorem qOK_quick {a : App} {r : Rom} (h : QOK a) (hc : a.cur = some r) :
    QOK { a with pendSave := true, gone := a.gone.filter (fun x => x != stPath fixed r 0) } := by
  have hg : ∀ x, x ∉ a.gone → x ∉ a.gone.filter (fun x => x != stPath fixed r 0) :=
    fun x hx hm => hx (List.mem_filter.mp hm).1
  refine ⟨fun p hp => ⟨(h.1 p hp).1, hg _ (h.1 p hp).2⟩, fun _ r' hr' hm => ?_⟩
  have hr : r' = r := Option.some.inj (hr'.symm.trans hc)
  subst hr
  have := (List.mem_filter.mp hm).2
  simp at this

/-- The Rust's Delete of slot `k` of `r`: the slot's waiting Save goes. -/
theorem qOK_drop {a : App} {r : Rom} (h : QOK a) (hc : a.cur = some r) (k : Nat) :
    QOK { a with slots := dropSlot fixed a.slots k, pendSave := dropQuick fixed a.pendSave k,
                 gone := stPath fixed r k :: a.gone } := by
  refine ⟨fun p hp => ?_, fun hs r' hr' hm => ?_⟩
  · show a.cur = some p.2 ∧ _
    simp only [dropSlot, fixed, ite_true, List.mem_filter, bne_iff_ne, ne_eq] at hp
    obtain ⟨hp, hk⟩ := hp
    refine ⟨(h.1 p hp).1, fun hm => ?_⟩
    rcases List.mem_cons.mp hm with he | hm
    · simp only [stPath, fixed, ite_true, Prod.mk.injEq] at he
      exact hk he.2.2.2
    · exact (h.1 p hp).2 hm
  · have hr : r' = r := Option.some.inj (hr'.symm.trans hc)
    subst hr
    have hk : k ≠ 0 := by
      intro hk; subst hk; simp [dropQuick, fixed] at hs
    have hs' : a.pendSave = true := by
      simpa [dropQuick, fixed, hk] using hs
    rcases List.mem_cons.mp hm with he | hm
    · simp only [stPath, fixed, ite_true, Prod.mk.injEq] at he
      exact hk he.2.2.2.symm
    · exact h.2 hs' r' hr' hm

theorem flushFrame_qa (s : St) (i : Bool) (io : Io) (j : Bool) :
    qa ((flushFrame fixed s i io).app j) = qa (s.app j) := by
  cases io <;> simp only [flushFrame, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA, upd_apply, qa])

theorem flushOut_qa (s : St) (i : Bool) (j : Bool) :
    qa ((flushOut fixed s i).app j) = qa (s.app j) := by
  simp only [flushOut] <;> repeat (first | split | simp_all [powerDown, setA, upd_apply, qa])

theorem saveSlot_qa (s : St) (i : Bool) (k : Nat) (io : Io) (j : Bool) :
    qa ((saveSlot fixed s i k io).app j) = qa (s.app j) := by
  cases io <;> simp only [saveSlot, wr, fixed_atomic, cuts_true] <;>
    repeat (first | split | simp_all [powerDown, setA, upd_apply, qa])

theorem loadSlot_qa (s : St) (i : Bool) (k : Nat) (j : Bool) :
    qa (((loadSlot fixed s i k).1).app j) = qa (s.app j) := by
  simp only [loadSlot] <;> repeat (first | split | simp_all [powerDown, setA, upd_apply, qa])

theorem refresh_qa (s : St) (i : Bool) (j : Bool) :
    qa ((refresh fixed s i).app j) = qa (s.app j) := by
  simp only [refresh] <;> repeat (first | split | simp_all [powerDown, setA, upd_apply, qa])

theorem refresh_cur (s : St) (i : Bool) (j : Bool) :
    ((refresh fixed s i).app j).cur = (s.app j).cur := congrArg Prod.fst (refresh_qa s i j)

theorem qInv_ff {s : St} (i : Bool) (io : Io) (h : QInv s) : QInv (flushFrame fixed s i io) :=
  qInv_of h (flushFrame_qa s i io)
theorem qInv_fo {s : St} (i : Bool) (h : QInv s) : QInv (flushOut fixed s i) :=
  qInv_of h (flushOut_qa s i)
theorem qInv_ss {s : St} (i : Bool) (k : Nat) (io : Io) (h : QInv s) :
    QInv (saveSlot fixed s i k io) :=
  qInv_of h (saveSlot_qa s i k io)
theorem qInv_rf {s : St} (i : Bool) (h : QInv s) : QInv (refresh fixed s i) :=
  qInv_of h (refresh_qa s i)

theorem pendSaves_q (s : St) (i : Bool) (io : Io) (h : QInv s) : QInv (pendSaves fixed s i io) :=
  pendSaves_pres fixed QInv s i io (fun t k ht => qInv_ss i k io ht)
    (fun t a ht hl => qInv_setA i ht
      ⟨fun p hp => by
        rw [hl.1, hl.2.2.2.2.2.2.2.1]; exact (ht i).1 p (hl.2.2.2.2.2.2.1 p hp),
       fun hs r hr => by
        rw [hl.2.2.2.2.2.2.2.1]; exact (ht i).2 (hl.2.2.2.2.2.2.2.2 hs) r (hl.1 ▸ hr)⟩) h

theorem endOld_q (s : St) (i : Bool) (h : QInv s) : QInv (endOld fixed s i) :=
  pendSaves_q _ i .ok (qInv_setA_qa i h rfl)

theorem boot_q (s : St) (i : Bool) (r : Rom) (h : QInv s) : QInv (boot fixed s i r) := by
  simp only [boot]
  exact qInv_setA i (qInv_of h (fun j => by simp [noteBoot_app])) (qOK_nil _ rfl rfl)

theorem loadRom_q (s : St) (i : Bool) (r : Rom) (h : QInv s) : QInv (loadRom fixed s i r) := by
  rw [loadRom_fixed]
  split
  · exact qInv_fo i h
  · exact boot_q _ i r (endOld_q _ i (qInv_fo i h))

theorem launch_q (s : St) (i : Bool) (c : Bool) (ro : Option Rom) (h : QInv s) :
    QInv (launch fixed s i c ro) := by
  simp only [launch]
  split
  · exact loadRom_q _ i _ (qInv_setA i h (qOK_nil _ rfl rfl))
  · exact qInv_setA i h (qOK_nil _ rfl rfl)

theorem loopEnd_q (s : St) (i : Bool) (h : QInv s) : QInv (loopEnd fixed s i) := by
  rw [loopEnd_fixed]
  split
  · exact qInv_setA_qa i h rfl
  · exact qInv_setA_qa i (qInv_fo i (endOld_q _ i (qInv_setA_qa i h rfl))) rfl

theorem faultStep_q (s : St) (i : Bool) (h : QInv s) : QInv (faultStep fixed s i) :=
  qInv_setA i (qInv_fo i h) (qOK_nil _ rfl rfl)

theorem pendStep_q (s : St) (i : Bool) (io : Io) (h : QInv s) : QInv (pendStep fixed s i io) := by
  simp only [pendStep]
  split
  · exact qInv_setA_qa i h rfl
  · have h1 := pendSaves_q s i io h
    generalize pendSaves fixed s i io = s1 at h1 ⊢
    split
    · exact h1
    · generalize hs2 : (if (s1.app i).pendLoad = true then _ else s1) = s2
      have h2 : QInv s2 := by
        subst hs2; split
        · have h1' := qInv_setA_qa i h1 (a := { s1.app i with pendLoad := false }) rfl
          have := qInv_of h1' (loadSlot_qa _ i 0)
          split
          · exact this
          · exact qInv_setA_qa i this rfl
        · exact h1
      exact qInv_setA_qa i h2 rfl

theorem step_q (s : St) (e : Ev) (h : QInv s) : QInv (step fixed s e) := by
  cases e
  case frame i w io =>
    simp only [step]
    split
    · have h1 := qInv_ff i io h
      generalize flushFrame fixed s i io = s1 at h1 ⊢
      split
      · exact h1
      · split
        · exact qInv_setA_qa i (show QInv { s1 with clock := s1.clock + 1 } from h1) rfl
        · exact h1
    · exact h
  case fault i =>
    simp only [step]; split
    · exact faultStep_q _ _ h
    · exact h
  case wDelete i k =>
    simp only [step, click]
    split
    · split
      · exact h
      · split
        · rename_i r hcur
          refine qInv_setA i ?h1 (qOK_drop (r := r) ?h2 ?h3 k)
          case h1 => exact qInv_rf i (qInv_of h (fun _ => rfl))
          case h2 => refine qInv_rf i ?_ i; exact qInv_of h (fun _ => rfl)
          case h3 => rw [refresh_cur]; exact hcur
        · exact h
    · exact h
  all_goals simp only [step, at_, click] <;> repeat' split
  all_goals first
    | exact h
    | exact qInv_setA_qa _ h rfl
    | exact launch_q _ _ _ _ h
    | exact loadRom_q _ _ _ h
    | exact pendStep_q _ _ _ h
    | exact loopEnd_q _ _ h
    | exact qInv_of h (loadSlot_qa _ _ _)
    | exact qInv_of h (fun _ => rfl)
    | exact qInv_rf _ (qInv_setA_qa _ h rfl)
    | exact qInv_setA_qa _ (qInv_rf _ h) rfl
    | exact qInv_rf _ (qInv_of h (fun _ => rfl))
    | exact qInv_ss _ _ _ (qInv_of h (fun _ => rfl))
    | exact qInv_rf _ (qInv_ss _ _ _ (qInv_of h (fun _ => rfl)))
    | exact qInv_rf _ (qInv_setA _ h (qOK_queue (h _) (by assumption) _))
    | exact qInv_setA _ h (qOK_quick (h _) (by assumption))

/-- **Proved (fixed):** every Save the window has queued is for the game
    loaded now. The write at the frame's end goes to `stPath r k` of the
    loaded game `r` (`saveSlot`), so a queued Save never lands in another
    game's slot. -/
theorem qInv_ok {s : St} (h : Reachable fixed s) : QInv s := by
  induction h with
  | init => intro j; exact qOK_nil _ rfl rfl
  | step e _ ih => exact step_q _ e ih

theorem queue_ok {s : St} (h : Reachable fixed s) : ∀ j, ∀ p ∈ (s.app j).slots,
    (s.app j).cur = some p.2 :=
  fun j p hp => ((qInv_ok h j).1 p hp).1

/-- **Proved (fixed):** a slot the window deleted stays deleted until a later
    Save of it. No Save the window queued before the Delete still waits, and
    a waiting Quick Save was asked for after the last Delete of the Quick
    slot; every write at the frame's end, a switch or Quit is one of those
    (`saveQ`, `quickSave`). -/
theorem delete_kept {s : St} (h : Reachable fixed s) :
    ∀ j, (∀ p ∈ (s.app j).slots, stPath fixed p.2 p.1 ∉ (s.app j).gone) ∧
      ((s.app j).pendSave = true → ∀ r, (s.app j).cur = some r →
        stPath fixed r 0 ∉ (s.app j).gone) :=
  fun j => ⟨fun p hp => ((qInv_ok h j).1 p hp).2, (qInv_ok h j).2⟩

end Queue

/-! ## Quit writes what waits

017af9e56: after its loop `main` ends the link (`teardown_netlink` finishes
a torn frame) and runs `guard_core(app, process_pending_saves)` before
`flush_saves`, so a Quick Save or a window Save the app took is written
before the process ends; at 879966bdb they were dropped
(`bug_queued_save_lost_at_quit`). A panic inside that call is `core_fault`,
which drops them; it is not modelled at quit. Its writes are taken as
landing, as `load_rom`'s are. -/

section Quit

/-- A slot write that lands, from game `r` on core `c`. -/
theorem saveSlot_ok_st (s : St) (i : Bool) (k : Nat) {r : Rom} {c : Core}
    (hc : (s.app i).cur = some r) (hco : (s.app i).core = some c) :
    (saveSlot fixed s i k .ok).st = upd s.st (stPath fixed r k) (some ⟨r.game, c, true⟩) := by
  simp [saveSlot, hc, hco, wr]

theorem saveQ_ok (i : Bool) (r : Rom) (c : Core) (q : List (Nat × Rom)) : ∀ s : St,
    (s.app i).cur = some r → (s.app i).core = some c → (s.app i).pc ≠ .dead →
    ((saveQ fixed i .ok s q).app i).cur = some r ∧ ((saveQ fixed i .ok s q).app i).core = some c ∧
    ((saveQ fixed i .ok s q).app i).pc = (s.app i).pc ∧
    ((saveQ fixed i .ok s q).app i).pendSave = (s.app i).pendSave ∧
    ((saveQ fixed i .ok s q).app i).slots = (s.app i).slots ∧
    ∀ k, (s.st (stPath fixed r k) = some ⟨r.game, c, true⟩ ∨ k ∈ q.map Prod.fst) →
      (saveQ fixed i .ok s q).st (stPath fixed r k) = some ⟨r.game, c, true⟩ := by
  induction q with
  | nil =>
    intro s h1 h2 _
    refine ⟨h1, h2, rfl, rfl, rfl, fun k hk => ?_⟩
    simp only [saveQ]; simpa using hk
  | cons p q ih =>
    intro s h1 h2 h3
    have ha := saveSlot_ok_app fixed s i p.1
    have hst := saveSlot_ok_st s i p.1 h1 h2
    simp only [saveQ]
    generalize saveSlot fixed s i p.1 .ok = s1 at ha hst ⊢
    have hnd : (s1.app i).pc ≠ .dead := by rw [ha]; exact h3
    rw [ite_eq_right_of_eq_false _ _ (eq_false hnd)]
    generalize hX : setA s1 i { s1.app i with
      wasOpen := false, notice := (s1.app i).notice || (fixed.waitFix && Io.ok.raises) } = t
    have e : (t.app i).cur = (s.app i).cur ∧ (t.app i).core = (s.app i).core ∧
        (t.app i).pc = (s.app i).pc ∧ (t.app i).pendSave = (s.app i).pendSave ∧
        (t.app i).slots = (s.app i).slots ∧ t.st = s1.st := by
      subst hX; rw [setA_self, ha]; exact ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
    obtain ⟨e1, e2, e3, e4, e5, e6⟩ := e
    obtain ⟨g1, g2, g3, g4, g5, g6⟩ := ih t (e1 ▸ h1) (e2 ▸ h2) (e3 ▸ h3)
    refine ⟨g1, g2, g3.trans e3, g4.trans e4, g5.trans e5, fun k hk => g6 k ?_⟩
    by_cases hkq : k ∈ q.map Prod.fst
    · exact Or.inr hkq
    · left
      rw [e6, hst, upd_apply]
      split
      · rfl
      · rename_i hne
        rcases hk with hk | hk
        · exact hk
        · simp only [List.map_cons, List.mem_cons] at hk
          rcases hk with hk | hk
          · exact absurd (by rw [hk]) hne
          · exact absurd hk hkq

/-- `process_pending_saves` with every write landing, from game `r` on core
    `c`: the Quick Save is in slot 0, each queued Save in its slot, and
    nothing waits. -/
theorem pendSaves_ok (s : St) (i : Bool) {r : Rom} {c : Core}
    (h1 : (s.app i).cur = some r) (h2 : (s.app i).core = some c) (h3 : (s.app i).pc ≠ .dead) :
    ((pendSaves fixed s i .ok).app i).pc = (s.app i).pc ∧
    ((pendSaves fixed s i .ok).app i).pendSave = false ∧
    ((pendSaves fixed s i .ok).app i).slots = [] ∧
    ((s.app i).pendSave = true →
      (pendSaves fixed s i .ok).st (stPath fixed r 0) = some ⟨r.game, c, true⟩) ∧
    ∀ p ∈ (s.app i).slots,
      (pendSaves fixed s i .ok).st (stPath fixed r p.1) = some ⟨r.game, c, true⟩ := by
  generalize hs0 : setA s i { s.app i with pendSave := false, slots := [] } = s0
  have e0 : (s0.app i).cur = some r ∧ (s0.app i).core = some c ∧ (s0.app i).pc = (s.app i).pc ∧
      (s0.app i).pendSave = false ∧ (s0.app i).slots = [] ∧ s0.st = s.st := by
    subst hs0; rw [setA_self]; exact ⟨h1, h2, rfl, rfl, rfl, rfl⟩
  -- the state after the Quick Save, before the queue
  have hq : ∃ s1, quickSave fixed s i .ok = s1 ∧ (s1.app i).cur = some r ∧
      (s1.app i).core = some c ∧ (s1.app i).pc = (s.app i).pc ∧ (s1.app i).pendSave = false ∧
      (s1.app i).slots = [] ∧
      ((s.app i).pendSave = true → s1.st (stPath fixed r 0) = some ⟨r.game, c, true⟩) ∧
      ∀ k, s.st (stPath fixed r k) = some ⟨r.game, c, true⟩ →
        s1.st (stPath fixed r k) = some ⟨r.game, c, true⟩ := by
    refine ⟨_, rfl, ?_⟩
    simp only [quickSave]
    rw [hs0]
    split
    · have ha := saveSlot_ok_app fixed s0 i 0
      have hst := saveSlot_ok_st s0 i 0 e0.1 e0.2.1
      generalize saveSlot fixed s0 i 0 .ok = s' at ha hst ⊢
      rw [setA_self, ha]
      refine ⟨e0.1, e0.2.1, e0.2.2.1, e0.2.2.2.1, e0.2.2.2.2.1, fun _ => ?_, fun k hk => ?_⟩
      · show s'.st _ = _; rw [hst]; simp
      · show s'.st _ = _; rw [hst, upd_apply]; split
        · rfl
        · rw [e0.2.2.2.2.2]; exact hk
    · rename_i hps
      refine ⟨e0.1, e0.2.1, e0.2.2.1, e0.2.2.2.1, e0.2.2.2.2.1, fun hp => absurd hp hps,
        fun k hk => ?_⟩
      rw [e0.2.2.2.2.2]; exact hk
  obtain ⟨s1, hs1, q1, q2, q3, q4, q5, q6, q7⟩ := hq
  simp only [pendSaves]
  rw [hs1, ite_eq_right_of_eq_false _ _ (eq_false (by rw [q3]; exact h3))]
  obtain ⟨g1, g2, g3, g4, g5, g6⟩ := saveQ_ok i r c (s.app i).slots s1 q1 q2 (by rw [q3]; exact h3)
  refine ⟨g3.trans q3, g4.trans q4, g5.trans q5, fun hp => g6 0 (Or.inl (q6 hp)), fun p hp => ?_⟩
  exact g6 p.1 (Or.inr (List.mem_map.mpr ⟨p, hp, rfl⟩))

theorem flushOut_pend (s : St) (i : Bool) :
    ((flushOut fixed s i).app i).pendSave = (s.app i).pendSave ∧
    ((flushOut fixed s i).app i).slots = (s.app i).slots ∧
    ((flushOut fixed s i).app i).pc = (s.app i).pc := by
  simp only [flushOut] <;> repeat (first | split | simp_all [setA, upd_apply])

/-- **Proved (fixed):** Quit leaves nothing the app took unwritten. When the
    loop ends with game `r` on core `c`, the pending Quick Save is in slot 0
    and every Save the window queued is in its slot of `r` (the game it was
    clicked in, `queue_ok`), each holding the state at the loop's end, and
    nothing waits when the process ends. -/
theorem quit_writes (s : St) (i : Bool) {r : Rom} {c : Core}
    (hrun : (s.app i).running = false)
    (hc : (s.app i).cur = some r) (hco : (s.app i).core = some c) :
    ((loopEnd fixed s i).app i).pc = .exited ∧
    ((loopEnd fixed s i).app i).pendSave = false ∧ ((loopEnd fixed s i).app i).slots = [] ∧
    ((s.app i).pendSave = true →
      (loopEnd fixed s i).st (stPath fixed r 0) = some ⟨r.game, c, true⟩) ∧
    ∀ p ∈ (s.app i).slots,
      (loopEnd fixed s i).st (stPath fixed r p.1) = some ⟨r.game, c, true⟩ := by
  rw [loopEnd_fixed, ite_eq_right_of_eq_false _ _ (by simp [hrun])]
  generalize hv : setA (setA s i { s.app i with pc := .after }) i
    { (setA s i { s.app i with pc := .after }).app i with
      linked := false, setup := false, mid := false } = v
  have ev : (v.app i).cur = some r ∧ (v.app i).core = some c ∧ (v.app i).pc = .after ∧
      (v.app i).pendSave = (s.app i).pendSave ∧ (v.app i).slots = (s.app i).slots := by
    subst hv; simp [setA_self, hc, hco]
  have hend : endOld fixed (setA s i { s.app i with pc := .after }) i = pendSaves fixed v i .ok := by
    rw [← hv]; rfl
  rw [hend]
  obtain ⟨g1, g2, g3, g4, g5⟩ := pendSaves_ok v i ev.1 ev.2.1 (by rw [ev.2.2.1]; simp)
  have hf := flushOut_pend (pendSaves fixed v i .ok) i
  have hfs := (flushOut_st (pendSaves fixed v i .ok) i).1
  generalize flushOut fixed (pendSaves fixed v i .ok) i = u at hf hfs
  rw [setA_self]
  refine ⟨rfl, hf.1.trans g2, hf.2.1.trans g3, fun hp => ?_, fun p hp => ?_⟩
  · show u.st _ = _; rw [hfs]; exact g4 (ev.2.2.2.1.trans hp)
  · show u.st _ = _; rw [hfs]; exact g5 p (ev.2.2.2.2 ▸ hp)

/-- `quit_writes` for every reachable state: each queued Save lands in the
    slot of the game it was clicked in. -/
theorem quit_ok {s : St} (h : Reachable fixed s) (i : Bool) {r : Rom} {c : Core}
    (hrun : (s.app i).running = false)
    (hc : (s.app i).cur = some r) (hco : (s.app i).core = some c) :
    ((loopEnd fixed s i).app i).pc = .exited ∧
    ((loopEnd fixed s i).app i).pendSave = false ∧ ((loopEnd fixed s i).app i).slots = [] ∧
    ((s.app i).pendSave = true →
      (loopEnd fixed s i).st (stPath fixed r 0) = some ⟨r.game, c, true⟩) ∧
    ∀ p ∈ (s.app i).slots,
      (loopEnd fixed s i).st (stPath fixed p.2 p.1) = some ⟨p.2.game, c, true⟩ := by
  obtain ⟨q1, q2, q3, q4, q5⟩ := quit_writes s i hrun hc hco
  refine ⟨q1, q2, q3, q4, fun p hp => ?_⟩
  have hr : r = p.2 := Option.some.inj (hc.symm.trans (queue_ok h i p hp))
  subst hr
  exact q5 p hp

end Quit

/-! ## What the real code keeps -/

/-- **Proved (both):** ImGui is never skipped while the state notice is set
    (`render_imgui`'s skip condition), nor while the game is paused, so a
    refused Quick Load is always drawn at the next present. -/
theorem notice_drawn (a : App) (mv : Bool) (h : a.notice = true ∨ a.paused = true) :
    imguiSkipped a mv = false := by
  unfold imguiSkipped; rcases h with h | h <;> simp [h]

/-! # Counterexamples (the code at a2e038f82)

Each trace is a run of the real code from the initial state; each is checked
by the kernel. `F` is one frame of window 0; `iter` is the rest of one loop
iteration (process_pending_state, handle_input, link, render_imgui). The
traces at the end run the Rust (`fixed`). -/

/-! ## ROMs used by the traces -/

/-- `~/roms/usa/Pokemon.gba` -/
def romA : Rom := ⟨0, 5, 0, 100⟩
/-- `~/roms/hacks/Pokemon.gba`: another game, same file name, another folder. -/
def romB : Rom := ⟨1, 5, 0, 200⟩
/-- `~/roms/usa/Golden Sun.gba` -/
def romC : Rom := ⟨0, 6, 0, 300⟩
/-- `~/roms/Tetris.gb` -/
def romG : Rom := ⟨0, 7, 1, 400⟩
/-- `~/roms/Tetris.gbc`: another game, same name, same folder. -/
def romH : Rom := ⟨0, 7, 2, 500⟩

/-- One iteration of process `false` with nothing but phase 1 = `e`. -/
def F (w : Bool := false) (io : Io := .ok) : Ev := .frame false w io

def tLinkMenu : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [.mLink false] [] ++
  iter false (F) [] [.mQuickLoad false] [] (.linkUp false) ++
  iter false (F) [] [] []

def tLinkWindow : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [.mLink false, .mStates false] [] ++
  iter false (F) [] [] [.wLoad false 0] (.linkUp false)

def tLinkRace : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [.mLink false] [] ++
  iter false (F) [.keyLoad false] [] [] (.linkUp false) ++
  iter false (F) [] [] []

def tSameName : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [] [] ++
  iter false (F) [.drop false romB] [] [] ++
  iter false (F) [.keySave false] [] [] ++
  iter false (F) [.drop false romA] [] [] ++
  iter false (F) [.keyLoad false] [] [] ++
  [F, .pend false .ok]

def tStalePre : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [] [.mStates false] [.wSave false 1 .ok] ++
  iter false (F) [] [] [.wClose false] ++
  iter false (F) [.drop false romC] [] [] ++
  iter false (F) [] [.mStates false] [.wSave false 1 .ok] ++
  [F, .pend false .ok, .drop false romA, .inputDone false, .linkIdle false, .present false,
   .mDone false]

def tStale : List Ev := tStalePre ++ [.wDelete false 1]

def tGbaCrash (r : Rom) : List Ev :=
  [.launch false false (some r)] ++
  iter false (F true) [] [] [] ++
  [F false .denied]

def tQuit (r : Rom) : List Ev :=
  [.launch false false (some r)] ++
  iter false (F true) [.quit false] [] []

def tPower : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F true) [] [] [] ++
  iter false (F true) [] [] [] ++
  [F false .power, .launch false false (some romA)]

def tStateCut : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [] [] ++
  iter false (F) [.keySave false] [] [] ++
  [F, .pend false .full, .keyLoad false, .inputDone false, .linkIdle false, .noPresent false,
   F, .pend false .ok]

def tCli : List Ev :=
  [.launch false true (some romA), F, .pend false .ok, .quit false, .inputDone false,
   .linkIdle false, .noPresent false, .launch false false (some romA)]

def tRewind : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [] [] ++
  iter false (F) [.keyLoad false] [] [] ++
  iter false (F) [.rewindKey false true] [] [] ++
  [.rewindPop false]

def tTwo : List Ev :=
  [.launch false false (some romA), .launch true false (some romA),
   F true, .pend false .ok, .inputDone false, .linkIdle false, .noPresent false,
   F,
   .frame true true .ok, .pend true .ok, .inputDone true, .linkIdle true, .noPresent true,
   .frame true false .ok]

def tTwoCfg : List Ev :=
  [.launch false false (some romA), .launch true false (some romC),
   F, .pend false .ok, .inputDone false, .linkIdle false, .present false, .mSetVol false 7,
   .mDone false, .presentDone false,
   .frame true false .ok, .pend true .ok, .drop true romA]

def tMid : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [] [.mLink false] [] ++
  iter false (F) [.keySave false] [] [] (.linkUp false) ++
  [.linkLost false, .pend false .ok]

def tBasename : List Ev :=
  [.launch false false (some romG)] ++
  iter false (F true) [] [] [] ++
  iter false (F) [.drop false romH] [] [] ++
  iter false (F true) [] [] [] ++
  iter false (F) [.drop false romG] [] []


/-- **Loading a state while linked, from the File menu.** a2e038f82: Ctrl+L
    refused while linked, File > Quick Load did not, and
    `process_pending_state` loaded whatever was pending. The pair desyncs;
    the Link window itself said save-state load is paused while linked. -/
theorem bug_menu_quick_load_while_linked :
    Reachable real (run real init tLinkMenu) ∧
    (run real init tLinkMenu).loads.map (·.1) = [true] ∧
    ((run real init tLinkMenu).app false).linked = true :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel⟩

/-- **Loading a state while linked, from the Save States window.** a2e038f82's
    `on_load` called `load_state_slot` with no link check. -/
theorem bug_window_load_while_linked :
    Reachable real (run real init tLinkWindow) ∧
    (run real init tLinkWindow).loads.map (·.1) = [true] :=
  ⟨run_reachable _ _ _ .init, by decide +kernel⟩

/-- **Ctrl+L just before the link comes up.** The key is checked against
    `app.netlink` in `handle_input`; the link is established in
    `service_link_setup` later in the same iteration; a2e038f82 ran the load
    in `process_pending_state` of the next, linked. Window: one loop
    iteration (at most a frame). -/
theorem bug_quick_load_races_link :
    Reachable real (run real init tLinkRace) ∧
    (run real init tLinkRace).loads.map (·.1) = [true] :=
  ⟨run_reachable _ _ _ .init, by decide +kernel⟩

/-- **Two ROMs with the same file name share their save-state files.**
    a2e038f82's `state_file_path` used only the ROM's file name. B's Quick
    Save replaces A's Quick slot; A's Quick Load is then refused (the header
    names another cart) and A's state is gone. -/
theorem bug_same_name_state_overwritten :
    Reachable real (run real init tSameName) ∧
    (run real init tSameName).foreign.length = 1 ∧
    ((run real init tSameName).st (stPath real romA 0)).map (·.ident) = some 200 ∧
    ((run real init tSameName).app false).notice = true ∧
    (run real init tSameName).loads = [] :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- **The Save States window keeps the previous game's slots after a ROM
    switch.** `on_open` runs only on the window's open edge
    (`render_save_states_widget`); a2e038f82's `load_rom` did not call
    `mark_stale`. -/
theorem bug_window_shows_previous_games_slots :
    Reachable real (run real init tStalePre) ∧
    ((run real init tStalePre).app false).pc = .win ∧
    ((run real init tStalePre).app false).win = true ∧
    ((run real init tStalePre).app false).view = some romC ∧
    ((run real init tStalePre).app false).cur = some romA :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- **... and its Delete deletes a slot the grid does not show.** Delete is
    enabled from the stale `used` flag and acts on the current game's file:
    A's slot 2 is deleted while the grid showed C's. -/
theorem bug_window_delete_hidden_slot :
    Reachable real (run real init tStale) ∧
    (run real init tStale).blind = [stPath real romA 1] ∧
    (run real init tStale).st (stPath real romA 1) = none ∧
    ((run real init tStale).st (stPath real romC 1)).isSome = true :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- **A GBA battery write that fails kills the app.** a2e038f82's GBA
    `write_save` did not catch the write error, which left `run_until_frame`
    and `main`. The game's progress is lost. -/
theorem bug_gba_save_error_crashes :
    Reachable real (run real init (tGbaCrash romA)) ∧
    ((run real init (tGbaCrash romA)).app false).pc = .dead ∧
    (run real init (tGbaCrash romA)).crashes = 1 ∧
    (run real init (tGbaCrash romA)).sav (savPath romA) = none :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- The same failure on a GB cart was caught (`mbc_save`). -/
theorem gb_save_error_survives :
    ((run real init (tGbaCrash romG)).app false).pc = .pend ∧
    (run real init (tGbaCrash romG)).crashes = 0 := by decide +kernel

/-- **GBA battery RAM written in the last frame is not flushed at quit (or at a
    ROM switch).** a2e038f82's flush covered GB only. -/
theorem bug_gba_quit_drops_battery :
    Reachable real (run real init (tQuit romA)) ∧
    ((run real init (tQuit romA)).app false).pc = .exited ∧
    (run real init (tQuit romA)).dropped.length = 1 ∧
    (run real init (tQuit romA)).sav (savPath romA) = none :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel⟩

theorem gb_quit_flushes :
    (run real init (tQuit romG)).sav (savPath romG) = some ⟨400, 2, true⟩ := by decide +kernel

/-- **A truncated `.sav` replaces the good one and is accepted.** a2e038f82
    truncated the file first; power lost mid-write leaves a short file, and
    `new_storage` / `mbc_load` read whatever length is there. -/
theorem bug_truncated_sav_accepted :
    Reachable real (run real init tPower) ∧
    (run real init tPower).sav (savPath romA) = some ⟨100, 3, false⟩ ∧
    ((run real init tPower).app false).core.map (·.ram) = some (some ⟨100, 3, false⟩) :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel⟩

/-- **A failed Quick Save destroys the previous state, silently.** The
    truncated file is refused on load (cut short), but the good one it
    replaced is gone; the failed save itself showed nothing (a2e038f82's
    `process_pending_state` discarded the result). -/
theorem bug_failed_quick_save_destroys_previous :
    Reachable real (run real init tStateCut) ∧
    ((run real init tStateCut).st (stPath real romA 0)).map (·.whole) = some false ∧
    (run real init tStateCut).truncs = 1 ∧
    ((run real init tStateCut).app false).notice = true ∧
    (run real init tStateCut).loads = [] :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- **A one-off command-line BIOS flag becomes permanent.** a2e038f82's
    `main` wrote the flags into the loaded config and `load_rom` saved it.
    The next plain launch runs with it. -/
theorem bug_cli_flag_persisted :
    Reachable real (run real init tCli) ∧
    (run real init tCli).cfgDisk = some ⟨true, 0⟩ ∧
    (run real init tCli).userHle = false ∧
    ((run real init tCli).app false).cfg.hle = true :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- **Rewind after a state load walks into the timeline the load replaced.**
    Neither `process_pending_state` nor `on_load` clears `app.rewind`. -/
theorem bug_rewind_crosses_state_load :
    Reachable real (run real init tRewind) ∧ (run real init tRewind).staleRewind = 1 :=
  ⟨run_reachable _ _ _ .init, by decide +kernel⟩

/-- **Two windows on the same ROM file: last writer wins.** Both read
    `Pokemon.sav` at boot; window 0 saves (v3); window 1, still on the boot
    image, saves (v5) over it. Window 0's save is gone from disk while it
    keeps running. -/
theorem bug_two_windows_lost_update :
    Reachable real (run real init tTwo) ∧
    (run real init tTwo).clobbers.length = 1 ∧
    (run real init tTwo).sav (savPath romA) = some ⟨100, 5, true⟩ ∧
    ((run real init tTwo).app false).base = some ⟨100, 3, true⟩ :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- **Two windows: a setting changed in one is reverted by the other's next
    ROM load** (a2e038f82's `save_config` wrote the whole object). -/
theorem bug_two_windows_config_lost :
    Reachable real (run real init tTwoCfg) ∧
    (run real init tTwoCfg).cfgDisk = some ⟨false, 0⟩ ∧ (run real init tTwoCfg).userVol = 7 :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel⟩

/-- **Same name, different extension, same folder: one `.sav`.**
    `Tetris.gb` and `Tetris.gbc` both use `Tetris.sav` (`load_cartridge`): each
    boots on the other's battery and writes over it. (Not fixed below: every
    emulator uses this convention; see the report.) -/
theorem bug_same_basename_shares_sav :
    Reachable real (run real init tBasename) ∧
    (run real init tBasename).wrongBoot.length = 2 ∧
    (run real init tBasename).sav (savPath romG) = some ⟨500, 5, true⟩ :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel⟩

/-- **A Quick Save queued just before the peer drops is written from inside a
    frame.** a2e038f82's `step_frame` raised NetLinkError mid-frame (a reset
    connection, EOF, or a 30 s stall); `main` tore the link down and went on
    to `process_pending_state`, which assumes a frame boundary. The GBA state
    format assumes one (DMA arbitration is idle at frame boundaries and not
    serialized). Window: the key press in the iteration before the failing
    frame. -/
theorem bug_state_saved_mid_frame :
    Reachable real (run real init tMid) ∧ (run real init tMid).midSaves = 1 :=
  ⟨run_reachable _ _ _ .init, by decide +kernel⟩

/-! # Regressions: the same traces through the fixed code -/

theorem regress_link_loads :
    (run fixed init tLinkMenu).loads = [] ∧ (run fixed init tLinkWindow).loads = [] ∧
    (run fixed init tLinkRace).loads = [] := by decide +kernel

theorem regress_same_name :
    (run fixed init tSameName).foreign = [] ∧ (run fixed init tSameName).loads.length = 1 ∧
    ((run fixed init tSameName).app false).notice = false := by decide +kernel

theorem regress_window_view :
    ((run fixed init tStalePre).app false).view = some romA ∧ (run fixed init tStale).blind = [] := by
  decide +kernel

/-- The failed write is survived and shown; the next frame retries it, and a
    write that lands takes the notice down and saves the RAM the failure kept. -/
def tGbaRecover : List Ev :=
  tGbaCrash romA ++ [.pend false .ok, .inputDone false, .linkIdle false, .noPresent false, F]

theorem regress_gba_save_error :
    ((run fixed init (tGbaCrash romA)).app false).pc = .pend ∧
    (run fixed init (tGbaCrash romA)).crashes = 0 ∧
    ((run fixed init (tGbaCrash romA)).app false).batErr = true ∧
    ((run fixed init tGbaRecover).app false).batErr = false ∧
    (run fixed init tGbaRecover).sav (savPath romA) = some ⟨100, 2, true⟩ := by decide +kernel

/-- The real code's GB flush survives the same failure but tells only stdout. -/
theorem gb_save_error_unseen : ((run real init (tGbaCrash romG)).app false).batErr = false := by
  decide +kernel

theorem regress_gb_save_error_shown : ((run fixed init (tGbaCrash romG)).app false).batErr = true := by
  decide +kernel

theorem regress_gba_quit :
    (run fixed init (tQuit romA)).dropped = [] ∧
    (run fixed init (tQuit romA)).sav (savPath romA) = some ⟨100, 2, true⟩ := by decide +kernel

theorem regress_power :
    (run fixed init tPower).sav (savPath romA) = some ⟨100, 2, true⟩ := by decide +kernel

theorem regress_state_cut :
    (run fixed init tStateCut).loads.length = 1 ∧ (run fixed init tStateCut).truncs = 0 := by
  decide +kernel

/-- Two Quick Saves, the second cut short by a full disk. -/
def tSaveCut : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [] [] ++
  iter false (F) [.keySave false] [] [] ++
  [F, .pend false .full]

/-- The real code says nothing and leaves the slot truncated ... -/
theorem failed_quick_save_silent :
    ((run real init tSaveCut).app false).notice = false ∧
    ((run real init tSaveCut).st (stPath real romA 0)).map (·.whole) = some false := by
  decide +kernel

/-- ... the fixed code keeps the slot's previous state whole and says so. -/
theorem regress_failed_quick_save_says_so :
    ((run fixed init tSaveCut).app false).notice = true ∧
    ((run fixed init tSaveCut).st (stPath fixed romA 0)).map (·.whole) = some true := by
  decide +kernel

theorem regress_cli :
    (run fixed init tCli).cfgDisk = some ⟨false, 0⟩ ∧ ((run fixed init tCli).app false).cfg.hle = false := by
  decide +kernel

theorem regress_rewind : (run fixed init tRewind).staleRewind = 0 := by decide +kernel

/-- The second window's `dingbat Pokemon.gba` is refused (`load_rom`'s notice,
    the window open with no game); the first window's save stays on disk. -/
theorem regress_two_windows :
    (run fixed init tTwo).clobbers = [] ∧
    ((run fixed init tTwo).app true).cur = none ∧
    ((run fixed init tTwo).app true).pc = .emu ∧
    (run fixed init tTwo).sav (savPath romA) = some ⟨100, 2, true⟩ ∧
    (run fixed init tTwoCfg).cfgDisk = some ⟨false, 7⟩ ∧
    ((run fixed init tTwoCfg).app true).cur = some romC := by decide +kernel

/-- `~/roms/usa/Pokemon copy.gba`: the same game under another name. -/
def romCopy : Rom := ⟨0, 8, 0, 100⟩
/-- `~/roms/backup/Pokemon.gba`: the same game under the same name elsewhere. -/
def romBak : Rom := ⟨2, 5, 0, 100⟩

/-- `tTwo` with window 1 opening `r`. -/
def tTwoOf (r : Rom) : List Ev :=
  [.launch false false (some romA), .launch true false (some r),
   F true, .pend false .ok, .inputDone false, .linkIdle false, .noPresent false,
   F,
   .frame true true .ok, .pend true .ok, .inputDone true, .linkIdle true, .noPresent true,
   .frame true false .ok]

/-- What the refusal notice suggests: a copy under another name runs, on a
    `.sav` of its own. -/
theorem regress_copy_other_name :
    (run fixed init (tTwoOf romCopy)).clobbers = [] ∧
    ((run fixed init (tTwoOf romCopy)).app true).cur = some romCopy ∧
    (run fixed init (tTwoOf romCopy)).sav (savPath romA) = some ⟨100, 3, true⟩ ∧
    (run fixed init (tTwoOf romCopy)).sav (savPath romCopy) = some ⟨100, 5, true⟩ := by
  decide +kernel

/-- A copy under the same file name in another folder has its own `.sav` but
    the same save-state slots: refused. -/
theorem regress_copy_same_name :
    ((run fixed init (tTwoOf romBak)).app true).cur = none ∧
    (run fixed init (tTwoOf romBak)).clobbers = [] := by decide +kernel

/-- The lock goes with the process: once window 0 has quit, window 1 opens
    the game. -/
theorem regress_open_after_quit :
    ((run fixed init (tQuit romA ++ [.launch true false (some romA)])).app true).cur = some romA := by
  decide +kernel

theorem regress_mid : (run fixed init tMid).midSaves = 0 := by decide +kernel

/-! # The Rust: the window's Save while the linked frame is parked -/

/-- Window 0 runs Pokemon, linked over the network. -/
def tLinked : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [] [.mLink false] [] ++
  iter false (F) [] [] [] (.linkUp false)

/-- The linked frame parks on the peer (8 ms with no answer: the friend paused,
    a slow link); the user opens Save States and saves to slot 1. -/
def tWinPark : List Ev :=
  tLinked ++
  [.linkPark false, .pend false .ok, .inputDone false, .linkIdle false, .present false,
   .mStates false, .mDone false, .wSave false 1 .ok]

/-- **Fixed in 879966bdb. At 7d69f19a a slot saved from the Save States
    window while the linked frame was parked was written from inside the
    frame.** `step_frame_for` hands back after `LINK_FRAME_BUDGET_MS` with
    the core inside its frame (`link_mid_frame`); `process_pending_state`
    waited for the boundary, but the window's `on_save` called
    `save_state_slot` with no such check. The GBA state format assumes a
    boundary (DMA arbitration is not serialized). -/
theorem bug_window_save_while_parked :
    Reachable fixedPrev (run fixedPrev init tWinPark) ∧
    (run fixedPrev init tWinPark).midSaves = 1 ∧
    ((run fixedPrev init tWinPark).app false).linked = true ∧
    ((run fixedPrev init tWinPark).st (stPath fixedPrev romA 1)).isSome = true :=
  ⟨run_reachable _ _ _ .init, by decide +kernel, by decide +kernel, by decide +kernel⟩

/-- The Rust: the same clicks queue the Save (`Pending::slot_save`); it is
    written once the frame has finished, from a whole frame. -/
theorem regress_park :
    (run fixed init tWinPark).midSaves = 0 ∧
    (run fixed init tWinPark).st (stPath fixed romA 1) = none ∧
    ((run fixed init tWinPark).app false).slots = [(1, romA)] ∧
    (run fixed init (tWinPark ++ [.presentDone false, F, .pend false .ok])).midSaves = 0 ∧
    ((run fixed init (tWinPark ++ [.presentDone false, F, .pend false .ok])).st
      (stPath fixed romA 1)).isSome = true ∧
    ((run fixed init (tWinPark ++ [.presentDone false, F, .pend false .ok])).app false).slots = [] := by
  decide +kernel

/-- Still parked, a drop of another ROM: `load_rom` ends the link (the torn
    frame is finished) and writes the queued Save to Pokemon's slot before
    Golden Sun goes in. -/
theorem queued_save_written_by_switch :
    let t := run fixed init (tWinPark ++ [.presentDone false, .linkPark false, .pend false .ok,
                                          .drop false romC])
    (t.app false).cur = some romC ∧ (t.app false).slots = [] ∧ t.midSaves = 0 ∧
    (t.st (stPath fixed romA 1)).isSome = true ∧ t.st (stPath fixed romC 1) = none := by
  decide +kernel

/-- A core panic while the Save is queued drops it with the game. -/
theorem queued_save_dropped_by_fault :
    let t := run fixed init (tWinPark ++ [.presentDone false, .linkPark false, .fault false])
    (t.app false).cur = none ∧ (t.app false).slots = [] ∧ t.st (stPath fixed romA 1) = none := by
  decide +kernel

/-- Slot 1 holds a state saved before the link; then, with the linked frame
    parked, Save to slot 1 (queued) and Delete slot 1. -/
def tDelQ : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [] [.mLink false, .mStates false] [.wSave false 1 .ok] ++
  iter false (F) [] [] [] (.linkUp false) ++
  [.linkPark false, .pend false .ok, .inputDone false, .linkIdle false, .present false,
   .mDone false, .wSave false 1 .ok, .wDelete false 1]

/-- **Fixed in 017af9e56. At 879966bdb a Delete was undone by a queued
    Save.** `on_delete` (main.rs) deleted the file at once and the grid
    showed the slot empty, but the Save queued before it (`pending.slots`)
    still held slot 1, and the frame's end wrote it back: Save then Delete
    left a state. -/
theorem bug_delete_undone_by_queued_save :
    (run fixed879 init tDelQ).st (stPath fixed879 romA 1) = none ∧
    ((run fixed879 init tDelQ).app false).viewFiles 1 = none ∧
    ((run fixed879 init (tDelQ ++ [.presentDone false, F, .pend false .ok])).st
      (stPath fixed879 romA 1)).isSome = true := by
  decide +kernel

/-- The Rust: Delete takes the waiting Save with it (`slot_delete`); the
    slot stays empty after the frame's end. -/
theorem regress_delete_kept :
    (run fixed init tDelQ).st (stPath fixed romA 1) = none ∧
    ((run fixed init tDelQ).app false).slots = [] ∧
    (run fixed init (tDelQ ++ [.presentDone false, F, .pend false .ok])).st
      (stPath fixed romA 1) = none := by
  decide +kernel

/-- Slot 1 (the Quick slot, slot 0 here) holds a state; then, with the linked
    frame parked, Ctrl+S (it waits) and the window's Delete of the Quick
    slot. -/
def tDelQuick : List Ev :=
  [.launch false false (some romA)] ++
  iter false (F) [.keySave false] [.mLink false, .mStates false] [] ++
  iter false (F) [] [] [] (.linkUp false) ++
  [.linkPark false, .pend false .ok, .keySave false, .inputDone false, .linkIdle false,
   .present false, .mDone false, .wDelete false 0]

/-- **Fixed in 198ef2dae. At 017af9e56 a Delete was undone by a waiting
    Quick Save.** The Quick slot is slot 1 of the window's grid.
    `slot_delete` dropped only the window's own queued Saves
    (`pending.slots`), not `pending.save`: a Quick Save asked for while the
    linked frame was parked (or earlier in the same iteration), then a Delete
    of the Quick slot, and the frame's end wrote the Quick Save back. -/
theorem bug_delete_undone_by_waiting_quick_save :
    (run fixed017 init tDelQuick).st (stPath fixed017 romA 0) = none ∧
    ((run fixed017 init tDelQuick).app false).viewFiles 0 = none ∧
    ((run fixed017 init tDelQuick).app false).pendSave = true ∧
    ((run fixed017 init (tDelQuick ++ [.presentDone false, F, .pend false .ok])).st
      (stPath fixed017 romA 0)).isSome = true := by
  decide +kernel

/-- The Rust: Delete of the Quick slot takes the waiting Quick Save with it. -/
theorem regress_delete_quick_kept :
    (run fixed init tDelQuick).st (stPath fixed romA 0) = none ∧
    ((run fixed init tDelQuick).app false).pendSave = false ∧
    (run fixed init (tDelQuick ++ [.presentDone false, F, .pend false .ok])).st
      (stPath fixed romA 0) = none := by
  decide +kernel

/-- With the Save queued, the user quits (Cmd+Q) while the frame is still
    parked. -/
def tQuitQ : List Ev :=
  tWinPark ++ [.presentDone false, .linkPark false, .pend false .ok, .quit false, .inputDone false,
               .linkIdle false, .noPresent false]

/-- Ctrl+S, then Cmd+Q in the same batch of input. -/
def tQuitQuick : List Ev :=
  tLinked ++ [F, .pend false .ok, .keySave false, .quit false, .inputDone false, .linkIdle false,
              .noPresent false]

/-- **Fixed in 017af9e56. At 879966bdb a queued Save was lost at quit.**
    After its loop `main` ended the link (`teardown_netlink` finishes the
    frame) and flushed the battery, but did not run
    `process_pending_saves`: the Save the window accepted was never written,
    and nothing said so. A Quick Save pending when the loop ended was
    dropped the same way. -/
theorem bug_queued_save_lost_at_quit :
    ((run fixed879 init tQuitQ).app false).pc = .exited ∧
    (run fixed879 init tQuitQ).st (stPath fixed879 romA 1) = none ∧
    ((run fixed879 init tQuitQuick).app false).pc = .exited ∧
    (run fixed879 init tQuitQuick).st (stPath fixed879 romA 0) = none := by
  decide +kernel

/-- The Rust: `main` writes both after its loop. -/
theorem regress_quit_writes :
    ((run fixed init tQuitQ).app false).pc = .exited ∧
    ((run fixed init tQuitQ).st (stPath fixed romA 1)).isSome = true ∧
    (run fixed init tQuitQ).midSaves = 0 ∧
    ((run fixed init tQuitQuick).app false).pc = .exited ∧
    ((run fixed init tQuitQuick).st (stPath fixed romA 0)).isSome = true := by
  decide +kernel

/-- The queued Save fails (a read-only folder): 017af9e56 says so in the
    state notice, the modal, which no switch clears; the slot is as it
    was. -/
theorem queued_save_failure_shown :
    let t := run fixed init (tWinPark ++ [.presentDone false, F, .pend false .denied])
    (t.app false).notice = true ∧ t.st (stPath fixed romA 1) = none ∧ (t.app false).slots = [] := by
  decide +kernel

/-- Ctrl+S while the linked frame is parked; the next iteration is parked too,
    then the frame finishes. -/
def tParkQuick : List Ev :=
  tLinked ++
  [.linkPark false, .pend false .ok, .keySave false, .inputDone false, .linkIdle false,
   .noPresent false, .linkPark false, .pend false .ok, .inputDone false, .linkIdle false,
   .noPresent false]

/-- The Quick Save waits while the frame is parked, and lands at the
    boundary. -/
theorem parked_quick_save_waits :
    ((run fixed init tParkQuick).app false).pendSave = true ∧
    (run fixed init tParkQuick).st (stPath fixed romA 0) = none ∧
    (run fixed init (tParkQuick ++ [F, .pend false .ok])).midSaves = 0 ∧
    ((run fixed init (tParkQuick ++ [F, .pend false .ok])).st (stPath fixed romA 0)).isSome = true := by
  decide +kernel

/-- Ctrl+S, then a drop of another ROM in the same batch of input, while
    linked. -/
def tSwitch : List Ev :=
  tLinked ++ [F, .pend false .ok, .keySave false, .drop false romC]

/-- `load_rom` ends the link and writes the outgoing game's pending Quick Save
    before the new game goes in. -/
theorem switch_ends_link_and_saves :
    ((run fixed init tSwitch).app false).linked = false ∧
    ((run fixed init tSwitch).app false).cur = some romC ∧
    ((run fixed init tSwitch).st (stPath fixed romA 0)).isSome = true := by
  decide +kernel

end DesktopState.SavePersistence
