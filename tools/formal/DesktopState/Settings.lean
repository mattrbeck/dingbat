-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models rust/crates/dingbat-desktop/src/app_load.rs: load_rom reset_game apply_color_correction apply_master_volume apply_fifo_interp set_fullscreen remember_fullscreen track_fullscreen
-- @models rust/crates/dingbat-desktop/src/app_ui.rs: render_imgui
-- @models rust/crates/dingbat-desktop/src/app_input.rs: handle_input open_dropped
-- @models rust/crates/dingbat-desktop/src/app_fault.rs: core_fault
-- @models rust/crates/dingbat-desktop/src/main.rs: main live_sync cheat_engine
-- @models rust/crates/dingbat-desktop/src/held_input.rs: route_key bindable_key
-- @models rust/crates/dingbat-desktop/src/config_editor.rs: new_config_editor do_reset do_apply has_unapplied_edits end_captures do_factory_reset capturing_keys capturing_buttons render_config_editor
-- @models rust/crates/dingbat-desktop/src/keybindings_widget.rs: wants_input_keybindings_widget key_released load_preset render_keybindings_widget reset_keybindings_widget apply_to_keybindings_widget apply_keybindings_widget
-- @models rust/crates/dingbat-desktop/src/controller_widget.rs: wants_input_controller_widget button_released render_controller_widget reset_controller_widget apply_to_controller_widget apply_controller_widget
-- @models rust/crates/dingbat-desktop/src/bios_selection.rs: render_bios_selection reset_bios_selection apply_to_bios_selection apply_bios_selection
-- @models rust/crates/dingbat-desktop/src/video_widget.rs: reset_video_widget apply_to_video_widget apply_video_widget
-- @models rust/crates/dingbat-desktop/src/file_explorer.rs: new_file_explorer shown render_file_explorer close
-- @models rust/crates/dingbat-desktop/src/game_load.rs: is_rom_file
-- @models rust/crates/dingbat-desktop/src/cheats_widget.rs: attach
-- @models rust/crates/dingbat-desktop/src/config.rs: with_defaults reset_to_defaults default_keybindings default_controller_bindings controller_button_name controller_button_from_name gba_bios_file_ok boot_settings parse_config parse_config_text move_aside config_entries same_file load_config_file load_config save_config_file save_config key_name_to_code key_code_to_name keycode_file_name keycode_from_file_name
-- @models rust/crates/dingbat-desktop/src/window_restore.rs: restores_windows system_restores_windows start_fullscreen observe
/-
# Settings: the config editor, the input-capture widgets, and the config file

Models the Rust desktop app at 7d69f19a (2026-12-15):
`rust/crates/dingbat-desktop/src/`, its settings module then in
`dingbat-core` `common/config.rs`.

Checked again against 25fa12b58 (2026-12-16, the Rust cleanup). The
settings module is dingbat-desktop's `config.rs` now, and the file is
`dingbat.json`, read by serde_json (5e1ac3fb; it was `dingbat.yml` and a
hand-written YAML reader). What that changes here:
* `Disk.bad` is now any file serde_json refuses or whose top level is not
  an object: hand-edited JSON with a comment or a trailing comma is one.
  It is moved aside and the app starts from the defaults, as before
  (`moveAside`). An old `dingbat.yml` is not read at all: to this build
  that is `Disk.missing`, the defaults, and nothing is moved or written
  over it.
* A binding table that is empty (every key unbound) is written `{}` and
  reads back empty. The YAML build wrote an empty `keybindings:`, which
  read back as null, so the table came back as the defaults: `persist`
  (load of a save is the config, whatever the keys) was wrong about that
  build for this one config and is right about this one.
* The migrations of retired keys (scanlines, frame_blend, a string
  lcd_response) are gone; none of those fields is modelled.
* `load_config_file`, `save_config_file` (the merge), `move_aside`,
  `parse_config`'s defaults and `keycode_file_name` /
  `keycode_from_file_name` are otherwise the same code. `main` reads its
  options through dingbat-util's `Opts`, the same forms (`--hle`,
  `--hle-after-bios`, `--run-bios`, `--skip-bios`, the BIOS and ROM
  arguments), into `app.boot_overrides` as before.
No state, event or step changed.

Checked again against 879966bdb (2026-12-16): `load_rom`, `core_fault`,
`render_imgui`, `handle_input` and `main` now keep their pending requests in
one `Pending` (pending.rs), `load_rom` writes the outgoing game's pending
saves through `process_pending_saves`, the window's Save waits out a parked
linked frame, Frame Advance is refused at the frame while linked, and the
Link Cable window's tab is `LinkTabs`. None of it reads or writes a setting,
the config file or a capture. No state, event or step changed.

Checked again against 017af9e56 (2026-12-16): after its loop `main` writes
the saves still pending (`guard_core(app, process_pending_saves)`) before
`flush_saves`, and `on_delete` drops a queued Save of its slot. Neither
reads or writes a setting, the config file or a capture. No state, event or
step changed.

History: first written against the Nim app at a2e038f82, whose behaviour is
the `real` switches; every `bug_*` theorem is a trace of that code and stays
as its record. The fix round's switches (`Fix`) were each checked against
the Rust; all of them are on in it, and so is one more (`resetCur`), so
`fixed` is the Rust as it is, and every `regress_*` and `fixed_*` theorem is
about it.

| Rust                                                          | what the model takes from it |
|---------------------------------------------------------------|------------------------------|
| config_editor.rs `render_config_editor`                       | the open edge's `do_reset`, `prev_open`, `visible` cleared every frame then set by the tab bar, Apply / Revert / OK, Reset to Defaults and its modal, the X (`end_captures`, `has_unapplied_edits`, "Discard changes?") |
| `do_reset` / `do_apply` / `do_factory_reset`                  | the widgets' reset / apply; `Config::reset_to_defaults`, then App's `live_sync` (main.rs) |
| `capturing_keys` / `capturing_buttons`                        | the editor open, and the widget's `wants_input_*` |
| keybindings_widget.rs `key_released`, `load_preset`           | held_input.rs `bindable_key` refuses keys the game never gets |
| controller_widget.rs `button_released`                        | only named buttons (`controller_button_name`) |
| bios_selection.rs, video_widget.rs reset / apply              | the BIOS mode, run_bios and file; the SGB switch |
| file_explorer.rs `render_file_explorer`                       | `selected_idx = -1` on every open and folder change; Open re-checks `shown` |
| config.rs `load_config_file`, `parse_config`, `save_config_file`, `config_entries`, `boot_settings` | the file round trip, the damaged file moved aside, the command line kept apart |
| app_load.rs `load_rom`, `reset_game`, `apply_*`, `set_fullscreen` | a load, Reset, live settings, fullscreen saved |
| app_ui.rs `render_imgui`                                       | the skip condition, File / Emulation / Audio-Video menus, the ROM explorer, `render_config_editor` |
| app_input.rs `handle_input`                                    | held_input.rs `route_key`, pad buttons, `open_dropped` |
| main.rs `main`                                                 | `load_config`, `start_fullscreen`, `BootOverrides`, the loop |
| app_fault.rs `core_fault`                                      | a core's panic closes the game |

## The loop, as the model sees it

`main`'s `while app.running` loop is a program counter `pc`:

* `emu` -- the frame (under `caught`), `service_netlink` / `service_online`,
  `process_pending_state`, `poll_battery_notice`. Nothing there writes this
  machine's state; the frame only reads `cfg.rewind`. One event, `frame`,
  moves on to `input`.
* `input` -- `handle_input`: any number of SDL events (`key`, `padBtn`,
  `drop`, `toggleFs`), then `endInput`. `update_rumble` and the link services
  touch nothing here and are folded into `endInput`.
* `present` -- either `renderTop` (render_imgui runs: `igNewFrame` computes
  `io.WantCaptureKeyboard`, and the top of `render_config_editor` runs: the
  open edge, `prev_open`, and the tab bar's `visible` flags), after which the
  `ui` pc takes ImGui clicks until `endFrame`; or `noRender`: no present this
  iteration, or render_imgui's early return. Either way no widget code runs.
  `noRender` is always allowed. When nothing was presented the idle wait may
  run `handle_input` once more; with nothing here between it and the next
  `input` phase, that is the same as the next iteration's.
* Clicks exist only at `pc = ui`, keys only at `pc = input`. So a flag set by
  a click is first read by `handle_input` in the NEXT iteration, and
  `WantCaptureKeyboard` is the value computed at the last NewFrame, which is
  before that frame's clicks.
* A core's panic (`coreFault`), caught around the frame and `handle_input`:
  `core_fault` drops the core and clears `cur_path`; cfg is untouched. A panic
  anywhere else (render_imgui runs unguarded), or any panic in a build that
  aborts, ends the app: `restart`.

## Abstractions, and why they do not affect the stated properties

* **Inputs** are `0..9` (`Input`: UP DOWN LEFT RIGHT A B SELECT START L R).
* **Keys** are classes, by how `route_key` and config.rs treat them:
  `plain n` a key that has a KEYCODE_TABLE name and no shortcut use
  (`plain 0..9` are the default keys: arrows, z, x, backspace, return, a, s);
  `unnamed` a key with no KEYCODE_TABLE name (every keypad key, and non-US
  letters such as e-acute -- `key_label` still shows a name in the widget);
  `backquote`, `f9`, `f12` (taken before the bindings); `tab`, `digit`
  (taken after them); `modKey`, the shortcut modifier itself (LCtrl/RCtrl off
  macOS, LGui/RGui on macOS: `SHORTCUT_KEYS`). Its own KeyDown carries its own
  modifier bit; `modHeld` tracks that.
* **Routes.** `keyRoute` is where one key event goes. For presses it is
  `route_key`'s order. A release in the Rust is applied to the game before
  any filter (held_input.rs), and `route_key` then answers `krNone` unless a
  capture takes it; that rule is `RunInput`'s. Here only the capture's
  release and the press's route matter. Without a core a bound key's press
  is `none` here; the Rust records it as held, which no core hears.
* **Bindings** are functions (`HashMap<i32, Input>`). `key_released`
  deletes the FIRST key bound to the selection; the model clears every key
  bound to it. They differ only on a hand-edited file that binds two keys to
  one input, and no property here depends on it.
* **Controller** buttons are `Nat`, named iff `< 15`
  (`CONTROLLER_BUTTON_NAMES`). The widget refuses unnamed ones itself, so they
  are not a finding; the pad is modelled only for the capture routing.
* **DS beta** is off here, and there is no DS core. With it on, a capture
  goes on past R to the DS's X and Y (two more releases), and in a DS game
  `nds_keybindings` come before the bindings; the General tab's DS beta box
  and the DS fields count in `has_unapplied_edits`, which `edited` already
  over-approximates.
* **Config fields**: only the ones a property reads. Filter, LCD response,
  preserve-aspect, the SGB border and the DS's 3D resolution are read by
  `render_game` / `letterbox` at every present, so they are live by
  construction and not modelled. Pitch correction, the low-pass and the MP2K
  HLE follow exactly the `fifo_interp` pattern (an apply function called from
  the menu, `load_rom` and `live_sync`), so `interp` stands for all four.
  `explorer_dir` is written only by the file explorer (and saved), never by a
  widget, so it is left out. Rumble (`gb_rumble`) is read live by
  `update_rumble`.
* **The file**: `Disk.ok c` is "the file `save_config(c)` wrote"; `loadDisk`
  is `parse_config` of it. `Disk.bad` is a file `parse_config_text` rejects
  (hand-edited, damaged; not JSON, or not a JSON object). A write failure is not modelled (the model's save
  always succeeds); the Rust keeps the old file then (`write_file_atomic`)
  and says so once. `save_config_file` drops keys it does not know (a
  retired one, or a newer build's); none is modelled.
* **Files** the explorer and drop can load: a GB ROM, a GBA ROM, and the
  GBA BIOS image `gba_bios.bin` (hidden by the ROM dialog's extension
  filter, not accepted by `open_dropped`).
* **Cores** keep the settings `load_rom` passes them and the fields the
  `apply_*` functions write. `gen` is the core's identity, `file` the file it
  was loaded from (`cur_path`). A load that fails (the file is gone, another
  window holds the game, the core refuses the file) leaves everything here as
  it was, so only loads that succeed are modelled.
* **Not modelled**: the save-state slots, rewind history, link, debug
  windows (other machines); shortcut effects beyond "the key went to a
  shortcut" (`Route`); notices (modals: like the explorer's, they only add
  `imgui` routes); ImGui's ActiveId (a mouse-held widget also sets
  WantCaptureKeyboard -- it only adds `imgui` routes); a pad being unplugged
  (the Controller tab then clears its own selection).

## Results

Refuted for the Nim at a2e038f82 (`real`), each a concrete trace from
`init`:
* (c) `bug_close_midcapture_eats_keys`, `_eats_quit`, `_eats_pad`,
  `bug_collapse_midcapture_eats_keys`: a capture outlives its window.
* (c) `bug_bound_f12_never_reaches_game`, `bug_bound_modifier_never_presses`.
* (b) `bug_numpad_binding_lost_on_restart`, `bug_cli_flag_persists`,
  `bug_bad_file_overwritten`.
* (a) `bug_real_bios_without_file`, `bug_run_bios_without_file`.
* `bug_rom_dialog_opens_hidden_selection`.
* (d) `bug_reset_defaults_keeps_interp`.
* `bug_fullscreen_forgotten`: fullscreen is never saved; every start is
  windowed.
* `bug_skip_bios_cannot_undo_saved_intro`, `bug_bad_file_destroyed` (the
  overwrite as a history bit).

Proved for both: `liveOK_reachable` (every live setting agrees with cfg in
every reachable state, Reset to Defaults and a core's panic included),
`cheatsOK_reachable`, `apply_menu_commute` / `apply_keeps_menu_fields` (the
Settings window and the menus cannot overwrite each other), `persist_idem`.

Proved for the Rust (`fixed`): `invF_reachable` and its corollaries
`fixed_roundtrip`, `fixed_bound_key_reaches_game`, `fixed_bios`,
`fixed_never_loads_bios_as_rom`, plus `fixed_closed_never_captures`,
`fixed_reset_is_defaults`, `fixed_never_destroys_bad_file`, `liveOK_fixed`,
`fixed_close_drops_nothing`, `fsOK_reachable`, `fixed_restart_fullscreen`,
and a `regress_*` replay of every trace. `capture_fix_needs_both_halves`
shows why the capture fix has the parts it has.

The switches, as the Rust does them:
* `openGate`, `visGate`: `capturing_keys` / `capturing_buttons` require the
  editor open, and `render_config_editor` clears both `visible` flags every
  frame before the tab bar sets one.
* `captureFilter` + `numericKeys`: `config_entries` writes a key with no
  table name as its decimal keycode (`keycode_file_name`) and `parse_config`
  reads it back (`keycode_from_file_name`), so `persist fixed` keeps every
  binding and `fixed_roundtrip` is load(save(cfg)) = cfg with no condition on
  the keys. `key_released` therefore refuses only what `bindable_key` names:
  the keys `route_key` takes before the bindings.
  `obs_unnamed_refusal_keeps_old_key` is the filter as first proposed, which
  would refuse a key that works.
* `cliApart`: the command line's BIOS options are `app.boot_overrides`
  (`S.cli`); only `load_rom` reads them, through `boot_settings`, and
  --skip-bios overrides a saved intro.
* `biosGate`: `boot_settings` falls back to HLE without the intro when
  `gba_bios_file_ok` fails. The BIOS tab also disables "Run BIOS intro" and
  the two real-BIOS modes without a file; the model keeps those controls
  enabled, a superset, so the gate is proved for configs the controls cannot
  produce (older files, a file that went missing).
* `moveAside`: `load_config_file` and `save_config_file` rename a file that
  does not parse aside (`move_aside`), and say so in `cfg.notice`; when it
  cannot be moved, nothing is written over it.
* `resetAll`: Reset to Defaults is `Config::reset_to_defaults` (everything
  but the paths, recents, explorer folder and fullscreen), and `live_sync`
  re-applies the audio niceties.
* `feFresh`: `render_file_explorer` opens each dialog (and starts each folder)
  with nothing selected.
* The config half of finding 1 (`save_config_file` writes only the keys this
  process changed, over a fresh read) is a two-process property; it is
  modelled in `SavePersistence`, not here.
* `fsRestore`: `set_fullscreen` (and `track_fullscreen`, for the OS's own
  fullscreen) saves `cfg.fullscreen`; `main` starts fullscreen when it is set
  and `system_restores_windows()` (Windows and Linux always, macOS per its
  Close-windows switch), and otherwise clears it.
* `confirmDiscard`: the X ends a capture, and with edits Apply would save
  opens "Discard changes?" (Apply / Discard / Cancel) with the window kept
  open behind it.
* `resetCur` (new to the model; the last Nim already did it): Emulation >
  Reset and Cmd/Ctrl+R reload `cur_path`, the running game, not Recent's
  first entry, so Reset after File > Recent > Clear still resets
  (`regress_reset_after_clear`).
* `faultCloses` (the Rust's `desktop` profile): a core's panic closes the
  game (`core_fault`), not the app; nothing here changes but the core.
-/
namespace DesktopState.Settings

/-! ## Keys, inputs, files -/

/-- `Input` (common/input.rs): UP DOWN LEFT RIGHT A B SELECT START L R = 0..9. -/
abbrev Inp := Nat

/-- key_released / button_released: the selection moves to the next input,
and ends after R (with DS beta off). -/
def nextInp (i : Inp) : Option Inp := if i + 1 < 10 then some (i + 1) else none

inductive Key where
  | plain (n : Nat)   -- a KEYCODE_TABLE-named key no shortcut uses
  | unnamed           -- no KEYCODE_TABLE name: keypad keys, non-US letters
  | backquote | f9 | f12
  | tab | digit
  | modKey            -- SHORTCUT_KEYS: LCtrl/RCtrl (Windows, Linux) or LGui/RGui (macOS)
  deriving DecidableEq, Repr

/-- `key_code_to_name(k) != ""` (config.rs). -/
def Key.named : Key → Bool
  | .unnamed => false
  | _ => true

/-- Keys `route_key` takes before it looks at the bindings: `!bindable_key`. -/
def Key.reserved : Key → Bool
  | .backquote | .f9 | .f12 | .modKey => true
  | _ => false

/-- The keys the finite checks below look at. -/
def allKeys : List Key :=
  (List.range 10).map Key.plain ++ [.unnamed, .backquote, .f9, .f12, .tab, .digit, .modKey]

/-- default_keybindings (config.rs). -/
def defaultKb : Key → Option Inp
  | .plain n => if n < 10 then some n else none
  | _ => none

/-- default_controller_bindings (config.rs `DEFAULT_CONTROLLER_MAPPING`). -/
def defaultPad : Nat → Option Inp
  | 0 => some 4 | 1 => some 5 | 2 => some 4 | 3 => some 5 | 4 => some 6
  | 6 => some 7 | 9 => some 8 | 10 => some 9
  | 11 => some 0 | 12 => some 1 | 13 => some 2 | 14 => some 3
  | _ => none

inductive FileE where
  | gbRom | gbaRom
  | biosBin           -- gba_bios.bin
  deriving DecidableEq, Repr

inductive Kind where
  | gb | gba
  | junk              -- a file that is not a ROM, loaded as a GBA cart
  deriving DecidableEq, Repr

def FileE.kind : FileE → Kind
  | .gbRom => .gb
  | .gbaRom => .gba
  | .biosBin => .junk   -- build_core: any extension but a GB one (`is_gb_rom`) is a GBA cart

/-! ## The fixes, as switches (all off = the Nim at a2e038f82, all on = the Rust) -/

structure Fix where
  /-- The capture also requires the editor to be open (`capturing_keys`,
  `capturing_buttons`). -/
  openGate : Bool := false
  /-- render_config_editor clears `visible` every frame before the tab bar
  sets it. -/
  visGate : Bool := false
  /-- key_released refuses keys that never reach the game (`bindable_key`;
  and, without `numericKeys`, keys the file cannot name). -/
  captureFilter : Bool := false
  /-- do_factory_reset resets every setting (`reset_to_defaults`), fifo_interp
  included. -/
  resetAll : Bool := false
  /-- `boot_settings` maps "no BIOS image" to HLE and no intro. -/
  biosGate : Bool := false
  /-- render_file_explorer clears the selection when a dialog opens. -/
  feFresh : Bool := false
  /-- save_config writes an unnamed key as its decimal keycode
  (`keycode_file_name`), and parse_config reads it back (finding 14). -/
  numericKeys : Bool := false
  /-- The command-line BIOS options live in `app.boot_overrides`, never in
  cfg; load_rom applies them through `boot_settings`, and --skip-bios
  overrides a saved intro (finding 17). -/
  cliApart : Bool := false
  /-- A config file that does not parse is renamed aside (`move_aside`, at
  start or when a save finds it), never overwritten (finding 18). -/
  moveAside : Bool := false
  /-- Fullscreen is saved when toggled; a start comes back fullscreen when
  it quit fullscreen and the platform restores windows (`start_fullscreen`),
  and otherwise clears the saved flag (fix round 2). -/
  fsRestore : Bool := false
  /-- The Settings window's X ends a capture, and with edits Apply would
  save it opens "Discard changes?" (Apply / Discard / Cancel) instead of
  closing (fix round 2). -/
  confirmDiscard : Bool := false
  /-- Reset reloads the running game (`reset_game`: `cur_path`), not
  Recent's first entry. -/
  resetCur : Bool := false
  /-- A core's panic closes the game (`core_fault`), not the app. -/
  faultCloses : Bool := false

/-- The Nim at a2e038f82. -/
def real : Fix := {}
/-- The Rust at 7d69f19a. -/
def fixed : Fix :=
  { openGate := true, visGate := true, captureFilter := true, resetAll := true, biosGate := true,
    feFresh := true, numericKeys := true, cliApart := true, moveAside := true, fsRestore := true,
    confirmDiscard := true, resetCur := true, faultCloses := true }

/-! ## Config and the file -/

structure Cfg where
  kb        : Key → Option Inp   -- cfg.keybindings
  pad       : Nat → Option Inp   -- cfg.controller_bindings
  useHle    : Bool               -- cfg.use_hle
  afterBios : Bool               -- cfg.hle_after_bios
  runBios   : Bool               -- cfg.run_bios
  biosFile  : Bool               -- cfg.bios_path names an existing file
  sgb       : Bool               -- cfg.sgb_enable
  volume    : Nat                -- cfg.volume
  color     : Bool               -- cfg.color_correction
  interp    : Bool               -- cfg.fifo_interp (stands for the audio niceties)
  rewind    : Bool               -- cfg.rewind
  recent    : Option FileE       -- cfg.recents[0]
  fullscreen : Bool              -- cfg.fullscreen (the Nim at a2e038f82 had no such key)

/-- `Config::with_defaults` (fifo_interp, pitch_correct_ff and audio_lowpass
on, so `interp` defaults on). -/
def defaults : Cfg :=
  { kb := defaultKb, pad := defaultPad, useHle := true, afterBios := false,
    runBios := false, biosFile := false, sgb := false,
    volume := 100, color := true, interp := true, rewind := true,
    recent := none, fullscreen := false }

/-- `load_config_file` of what `save_config_file(c)` wrote. Without
`numericKeys` (the Nim at a2e038f82) an unnamed key was written as `  : a`,
which reads as the key "", which `key_name_to_code` maps to -1, which
parse_config dropped: run headless then, KP_1 and e-acute bound to A and B
came back as neither, everything else intact. In the Rust
(`numericKeys`), `config_entries` writes such a key as its decimal keycode
(`keycode_file_name`) and `parse_config` reads it back
(`keycode_from_file_name`; no table name is all digits, so the two never
meet), so every binding survives (desktop_settings_test round-trips a keypad
key and e-acute). Controller buttons: save writes only named ones
(`controller_button_name`), and the widget binds only named ones.
Everything else round-trips (bools, the clamped volume, the recents list
as JSON strings); `"defaults_rev": 2` is written first, so a file
this build wrote keeps pitch_correct_ff / audio_lowpass. -/
def persist (fx : Fix) (c : Cfg) : Cfg :=
  { c with kb := fun k => if k.named || fx.numericKeys then c.kb k else none,
           pad := fun b => if b < 15 then c.pad b else none }

inductive Disk where
  | missing           -- no ~/.config/dingbat/dingbat.json
  | ok (c : Cfg)      -- the file save_config(c) wrote
  | bad               -- a file parse_config_text rejects

/-- load_config_file: no file, or one that does not parse, gives
`Config::with_defaults()`. The Nim did that silently; the Rust first moves
the bad file aside and says so (`launch`). -/
def loadDisk (fx : Fix) : Disk → Cfg
  | .missing => defaults
  | .ok c => persist fx c
  | .bad => defaults

/-- The command-line BIOS overrides (`BootOverrides`). The Nim at a2e038f82
wrote them INTO cfg; the Rust keeps them in `app.boot_overrides` (`S.cli`)
and only `loadRom` reads them. -/
structure Cli where
  hle       : Bool := false          -- --hle
  afterBios : Bool := false          -- --hle-after-bios
  runBios   : Option Bool := none    -- --run-bios (some true) / --skip-bios (some false), the last given
  biosArg   : Option Bool := none    -- `dingbat BIOS ROM`: some (the file exists)

/-- The Nim's `main` (real) / `boot_settings` before its fallback (fixed), in
`boot_settings`'s order. In the Nim --skip-bios only cleared the flag an
earlier --run-bios set, so it could not turn a saved intro off. -/
def cliApply (fx : Fix) (a : Cli) (c : Cfg) : Cfg :=
  let c := if a.hle then { c with useHle := true, runBios := false } else c
  let c := if a.afterBios then { c with afterBios := true, runBios := true } else c
  let c := match a.biosArg with
    | some ex => if !a.hle && !a.afterBios then { c with biosFile := ex, useHle := false }
                 else { c with biosFile := ex }
    | none => c
  match a.runBios with
  | some true => { c with runBios := true }
  | some false => if fx.cliApart then { c with runBios := false } else c
  | none => c

/-! ## The editor, the explorer, the core -/

inductive Tab where
  | kb | video | pad | bios
  deriving DecidableEq, Repr

structure Ed where
  isOpen     : Bool             -- ConfigEditor.open
  prevOpen   : Bool             -- ConfigEditor.prev_open
  collapsed  : Bool             -- ImGui's collapsed state of "Settings" (igBegin returns false)
  tab        : Tab              -- ImGui's selected tab of "SettingsTabBar"
  kbVis      : Bool             -- keybindings.visible
  kbSel      : Option Inp       -- keybindings.selection
  kbEdit     : Key → Option Inp -- keybindings.editing
  padVis     : Bool             -- controller.visible
  padSel     : Option Inp       -- controller.selection
  padEdit    : Nat → Option Inp -- controller.editing
  bMode      : Nat              -- bios.bios_mode (0 HLE, 1 real BIOS, 2 real init + HLE SWIs)
  bRun       : Bool             -- bios.run_bios
  bFile      : Bool             -- bios.bios_buf names an existing file
  vSgb       : Bool             -- video.sgb_enable
  resetPopup : Bool             -- the "Reset settings?" modal is open
  /-- A control that writes a widget value was used since the widgets were
  last loaded or applied. The Rust's check (has_unapplied_edits: the
  widgets applied to a copy of cfg, compared by same_file) is exact; this
  over-approximates it (an edit put back by hand still counts), which only
  adds prompts to the model. `discOK_reachable` shows that whenever it is
  false, Apply would change nothing, so the Rust's check is silent too. -/
  edited     : Bool
  discardPopup : Bool           -- the "Discard changes?" modal is open

/-- new_config_editor: widgets are created empty; the first open's do_reset
fills them. The first tab is ImGui's default. -/
def initEd : Ed :=
  { isOpen := false, prevOpen := false, collapsed := false, tab := .kb,
    kbVis := false, kbSel := none, kbEdit := fun _ => none,
    padVis := false, padSel := none, padEdit := fun _ => none,
    bMode := 0, bRun := false, bFile := false, vSgb := false,
    resetPopup := false, edited := false, discardPopup := false }

inductive Dlg where
  | none | rom | bios
  deriving DecidableEq, Repr

structure Fe where
  dlg : Dlg             -- fe.open, and which popup (the "ROM" or "GBA BIOS" modal) it is
  sel : Option FileE    -- entries[selected_idx] when that entry is a file

structure Core where
  kind      : Kind
  file      : FileE     -- app.cur_path: the file it was loaded from (what reset_game reloads)
  gen       : Nat       -- identity of this load
  sgb       : Bool      -- CoreOptions.sgb
  hle       : Bool      -- gba.use_hle
  afterBios : Bool      -- gba.hle_after_bios
  runBios   : Bool      -- gba.run_bios
  biosFile  : Bool      -- a BIOS image is mapped (not the IRQ-only stub)
  volume    : Nat       -- apu master volume (with mute and APU.silent, written together)
  interp    : Bool      -- GBA apu fifo_interp

inductive Pc where
  | emu | input | present | ui
  deriving DecidableEq, Repr

/-- Where one KeyDown/KeyUp goes in handle_input (`route_key`'s `KeyRoute`). -/
inductive Route where
  | imgui          -- io.WantCaptureKeyboard: krNone
  | capture        -- krCapture: the Keybindings widget takes it
  | modHotkey      -- krShortcut: Cmd/Ctrl + R P N S L F Q
  | mark           -- krMark: F9
  | shot           -- krScreenshot: F12
  | rewind         -- krRewind: backquote
  | game (i : Inp) -- a binding: held, and the core told
  | ff             -- krFastForward: Tab
  | chan           -- krChannel: 1..6
  | none
  deriving DecidableEq, Repr

structure S where
  pc          : Pc
  cfg         : Cfg
  disk        : Disk
  ed          : Ed
  fe          : Fe
  core        : Option Core      -- app.gba_emu / app.gb_emu (and cur_path)
  gen         : Nat              -- loads so far
  cheatsGen   : Option Nat       -- which core's CheatEngine the Cheats window edits
  shaderColor : Bool             -- app.look.color_correct, the shader's input
  wck         : Bool             -- io.WantCaptureKeyboard, as of the last igNewFrame
  modHeld     : Bool             -- MOD_KEY_MASK bit of SDL's modstate
  lastRoute   : Route            -- where the last key event went
  cli         : Cli              -- this run's command line (the Rust: app.boot_overrides)
  lostBad     : Bool             -- a file that did not parse was overwritten (history)
  fs          : Bool             -- app.fullscreen: the window is fullscreen
  /-- The platform reopens windows as they were at quit: always on Windows
  and Linux; on macOS when "Close windows when quitting an application" is
  off (NSQuitAlwaysKeepsWindows = 1). The environment; the user may flip it. -/
  sysRestore  : Bool

/-! ## Helpers: the app's functions -/

def Disk.isBad : Disk → Bool
  | .bad => true
  | _ => false

/-- save_config. The Nim's truncate-and-write replaced a file that did not
parse; the Rust's `save_config_file` (`moveAside`) renames it aside first. -/
def save (fx : Fix) (s : S) : S :=
  { s with disk := .ok s.cfg,
           lostBad := if fx.moveAside then s.lostBad else s.lostBad || s.disk.isBad }

/-- apply_master_volume: the master volume and mute, and `silent := mute ||
volume <= 0` (a muted core skips its mix), all from cfg in one function;
`volume` stands for the three. -/
def applyVolume (s : S) : S :=
  { s with core := s.core.map fun c => { c with volume := s.cfg.volume } }

/-- apply_fifo_interp: GBA core only. -/
def applyInterp (s : S) : S :=
  { s with core := s.core.map fun c =>
      if c.kind = .gb then c else { c with interp := s.cfg.interp } }

/-- apply_color_correction (`cfg.color_correction`, never on a DS's own panel;
no DS core here). -/
def applyColor (s : S) : S := { s with shaderColor := s.cfg.color }

/-- load_rom, once the new core is built (a load that fails changes nothing
here). The cheats widget is re-attached (`attach`); `apply_master_volume`,
`apply_fifo_interp`; recents[0] := the file, `cur_path` := it, and cfg is
saved. The BIOS fields come from `boot_settings(cfg, boot_overrides)`: the
command line (`cliApart`), then the fallback to HLE without an image
(`biosGate`). -/
def loadRom (fx : Fix) (s : S) (f : FileE) : S :=
  let c := s.cfg
  let b := if fx.cliApart then cliApply fx s.cli c else c
  let hle := if fx.biosGate then b.useHle || !b.biosFile else b.useHle
  let rb  := if fx.biosGate then b.runBios && b.biosFile else b.runBios
  let core : Core :=
    { kind := f.kind, file := f, gen := s.gen + 1,
      sgb := c.sgb,                                     -- CoreOptions.sgb
      hle := hle, afterBios := b.afterBios, runBios := rb,
      biosFile := b.biosFile,
      volume := c.volume,                               -- apply_master_volume
      interp := c.interp }                              -- apply_fifo_interp
  save fx { s with core := some core, gen := s.gen + 1, cheatsGen := some (s.gen + 1),
                   cfg := { c with recent := some f } }

/-- The widgets' reset functions, i.e. do_reset. -/
def edLoad (c : Cfg) (e : Ed) : Ed :=
  { e with kbSel := none, kbEdit := c.kb,                          -- reset_keybindings_widget
           padSel := none, padEdit := c.pad,                       -- reset_controller_widget
           bMode := if c.afterBios then 2 else if c.useHle then 0 else 1,  -- reset_bios_selection
           bRun := c.runBios, bFile := c.biosFile,
           vSgb := c.sgb,                                          -- reset_video_widget
           edited := false }

/-- The widgets' apply_to functions (do_apply before its save_config). -/
def edStore (e : Ed) (c : Cfg) : Cfg :=
  { c with kb := e.kbEdit, pad := e.padEdit,                       -- keybindings, controller
           biosFile := e.bFile, runBios := e.bRun,                 -- apply_to_bios_selection
           useHle := e.bMode == 0, afterBios := e.bMode == 2,
           sgb := e.vSgb }                                         -- apply_to_video_widget

/-- do_apply (the keybindings and controller widgets' apply also end their
captures). -/
def doApply (fx : Fix) (s : S) : S :=
  save fx { s with cfg := edStore s.ed s.cfg,
                   ed := { s.ed with kbSel := none, padSel := none, edited := false } }

/-- do_factory_reset's cfg writes. The Nim listed fields and left out
fifo_interp; the Rust's `reset_to_defaults` resets all but the paths,
recents, explorer folder and fullscreen. -/
def factoryCfg (fx : Fix) (c : Cfg) : Cfg :=
  { c with kb := defaults.kb, pad := defaults.pad, runBios := defaults.runBios,
           useHle := defaults.useHle, afterBios := defaults.afterBios,
           volume := defaults.volume,
           color := defaults.color, sgb := defaults.sgb, rewind := defaults.rewind,
           interp := if fx.resetAll then defaults.interp else c.interp }

/-- do_factory_reset: cfg writes, do_reset, do_apply (saves), then App's
live_sync (color, volume, mp2k, interp, pitch, low-pass, frame size). -/
def factoryReset (fx : Fix) (s : S) : S :=
  let s1 := { s with cfg := factoryCfg fx s.cfg }
  let s2 := doApply fx { s1 with ed := edLoad s1.cfg s1.ed }
  let s3 := applyInterp (applyVolume (applyColor s2))
  { s3 with ed := { s3.ed with resetPopup := false } }

/-- The top of render_config_editor: the open edge reloads the widgets,
`prev_open` follows `open`, and while the window is open and expanded the
tab bar sets each widget's `visible`. Closed or collapsed (igBegin false), the
Nim left `visible` as it was; the Rust clears it first (`visGate`). -/
def ceTop (fx : Fix) (c : Cfg) (e : Ed) : Ed :=
  let e1 := if e.isOpen && !e.prevOpen then edLoad c e else e
  let live := e1.isOpen && !e1.collapsed
  { e1 with prevOpen := e1.isOpen,
            kbVis := if live then e1.tab == .kb else if fx.visGate then false else e1.kbVis,
            padVis := if live then e1.tab == .pad else if fx.visGate then false else e1.padVis }

/-- capturing_keys: `wants_input_keybindings_widget`, and (`openGate`) the
editor open. -/
def wantsKb (fx : Fix) (s : S) : Bool :=
  (!fx.openGate || s.ed.isOpen) && s.ed.kbVis && s.ed.kbSel.isSome

/-- capturing_buttons: `wants_input_controller_widget`, and the editor open. -/
def wantsPad (fx : Fix) (s : S) : Bool :=
  (!fx.openGate || s.ed.isOpen) && s.ed.padVis && s.ed.padSel.isSome

/-- route_key, for a press; `mods` is the event's MOD_KEY_MASK bit. (A
release: see Routes in the header.) -/
def keyRoute (fx : Fix) (s : S) (k : Key) (mods : Bool) : Route :=
  if s.wck then .imgui
  else if wantsKb fx s then .capture
  else if mods then .modHotkey
  else match k with
    | .f9 => .mark
    | .f12 => .shot
    | .backquote => .rewind
    | _ =>
      match s.core with
      | none => .none                                   -- ekNone: no branch
      | some _ =>
        match s.cfg.kb k with
        | some i => .game i
        | none =>
          match k with
          | .tab => .ff
          | .digit => .chan
          | _ => .none

/-- key_released, with the filter (`captureFilter`: `bindable_key`). -/
def captureKey (fx : Fix) (e : Ed) (k : Key) : Ed :=
  match e.kbSel with
  | none => e
  | some sel =>
    if fx.captureFilter && (k.reserved || (!fx.numericKeys && !k.named)) then e
    else { e with kbEdit := fun k' => if k' = k then some sel
                                      else if e.kbEdit k' = some sel then none else e.kbEdit k',
                  kbSel := nextInp sel, edited := true }

/-- button_released: named buttons only. -/
def capturePad (e : Ed) (b : Nat) : Ed :=
  if b ≥ 15 then e else
  match e.padSel with
  | none => e
  | some sel =>
    { e with padEdit := fun b' => if b' = b then some sel
                                  else if e.padEdit b' = some sel then none else e.padEdit b',
             padSel := nextInp sel, edited := true }

/-- One KeyDown (`down`) / KeyUp. -/
def onKey (fx : Fix) (s : S) (k : Key) (down : Bool) : S :=
  let mods := if k = .modKey then down else s.modHeld
  let r := keyRoute fx s k mods
  { s with modHeld := mods, lastRoute := r,
           ed := if r = .capture && !down then captureKey fx s.ed k else s.ed }

/-- A gamepad button down/up in handle_input: a release goes to
`button_released` while `capturing_buttons`; no WantCaptureKeyboard gate. -/
def onPad (fx : Fix) (s : S) (b : Nat) (down : Bool) : S :=
  { s with ed := if wantsPad fx s && !down then capturePad s.ed b else s.ed }

/-- load_config, and (the Nim) the CLI overrides written into it. -/
def cfg0 (fx : Fix) (d : Disk) (a : Cli) : Cfg :=
  if fx.cliApart then loadDisk fx d else cliApply fx a (loadDisk fx d)

/-- The app as `main` leaves it before the loop, from whatever file is on
disk: load_config, the CLI overrides (the Nim wrote them into cfg; the Rust
keeps them beside it), new_file_explorer (nothing selected),
new_config_editor, apply_color_correction. A quit (the loop's end) or a
crash, then a relaunch, is this with the old disk. In the Rust a file that
does not parse is moved aside, so the disk has none. -/

def launch (fx : Fix) (d : Disk) (a : Cli) (gen : Nat) (lost : Bool) (sys : Bool) : S :=
  let c0 := cfg0 fx d a
  -- main: start_fullscreen(cfg.fullscreen, system_restores_windows()); a
  -- flag the platform does not honour is cleared and saved.
  let stale := fx.fsRestore && c0.fullscreen && !sys
  let c := if stale then { c0 with fullscreen := false } else c0
  { pc := .emu, cfg := c,
    disk := if stale then .ok c else if fx.moveAside && d.isBad then .missing else d,
    ed := initEd, fe := { dlg := .none, sel := none },
    core := none, gen := gen, cheatsGen := none, shaderColor := c.color, wck := false,
    modHeld := false, lastRoute := .none, cli := a, lostBad := lost,
    fs := fx.fsRestore && c0.fullscreen && sys, sysRestore := sys }

/-- A first start where the platform restores windows (Windows, Linux);
`setSys` flips that. -/
def init : S := launch real .missing {} 0 false true

/-! ## Events and the step -/

inductive Ev where
  -- the loop
  | frame | endInput | renderTop | noRender | endFrame
  -- SDL, in handle_input
  | key (k : Key) (down : Bool)
  | padBtn (b : Nat) (down : Bool)
  | drop (f : FileE)
  -- ImGui: menus (render_imgui)
  | menuSettings
  | menuInterp | menuColor | menuRewind
  | menuVolume (v : Nat)
  | menuOpenRom | menuReset | menuClearRecent
  -- ImGui: the Settings window
  | winClose | winCollapse (b : Bool) | selectTab (t : Tab)
  | bindKey (i : Inp) | bindPad (i : Inp) | kbPresetDefault
  | setBiosMode (m : Nat) | setRunBios (b : Bool) | biosBrowse
  | setSgb (b : Bool)
  | apply | revert | ok | resetDefaults | resetConfirm | resetCancel
  | discardApply | discardConfirm | discardCancel   -- the "Discard changes?" modal (fixed)
  -- ImGui: the file explorer modal
  | feSelect (f : FileE) | feNavigate | feOpen | feCancel
  -- the window: Audio/Video > Fullscreen, Cmd/Ctrl+F (set_fullscreen), or the
  -- OS's own fullscreen adopted by track_fullscreen
  | toggleFs
  -- a core's panic, caught: core_fault closes the game
  | coreFault
  -- the environment
  | restart (a : Cli)      -- quit or crash, then launch again (with these flags)
  | corruptFile            -- the file stops parsing (a hand edit, a cut-short write)
  | setSys (b : Bool)      -- the user flips macOS's Close-windows switch

/-- No modal popup is up, so the menu bar and the Settings window take clicks. -/
def uiFree (s : S) : Bool :=
  s.pc == .ui && !s.ed.resetPopup && !s.ed.discardPopup && s.fe.dlg == .none
/-- The Settings window's title bar takes clicks. -/
def inWin (s : S) : Bool := uiFree s && s.ed.isOpen
/-- A tab's contents take clicks. -/
def inTab (s : S) (t : Tab) : Bool :=
  inWin s && !s.ed.collapsed && s.ed.tab == t && (t != .kb || s.ed.kbVis) &&
    (t != .pad || s.ed.padVis)

def gbaCore (s : S) : Bool :=
  match s.core with
  | some c => c.kind != .gb
  | none => false

/-- The ROM dialog lists directories and `ROM_DIALOG_EXTS` (.gba/.gb/.gbc/.zip,
and .nds with DS beta); the BIOS dialog lists every file. -/
def shown : Dlg → FileE → Bool
  | .rom, .biosBin => false
  | .none, _ => false
  | _, _ => true

/-- What Reset reloads: Recent's first entry (the Nim at a2e038f82), or
`cur_path`, the running game's file (`reset_game`). -/
def resetTarget (fx : Fix) (s : S) : Option FileE :=
  if fx.resetCur then s.core.map (·.file) else s.cfg.recent

/-- `none` = the event cannot happen in this state. -/
def stepO (fx : Fix) (s : S) : Ev → Option S
  | .frame => if s.pc == .emu then some { s with pc := .input } else none
  | .endInput => if s.pc == .input then some { s with pc := .present } else none
  | .renderTop =>
    -- igNewFrame computes WantCaptureKeyboard from the popups open now
    -- (ActiveId or a modal), then render_config_editor's top.
    if s.pc == .present then
      some { s with pc := .ui, wck := s.ed.resetPopup || s.ed.discardPopup || s.fe.dlg != .none,
                    ed := ceTop fx s.cfg s.ed }
    else none
  | .noRender => if s.pc == .present then some { s with pc := .emu } else none
  | .endFrame => if s.pc == .ui then some { s with pc := .emu } else none
  | .key k d => if s.pc == .input then some (onKey fx s k d) else none
  | .padBtn b d => if s.pc == .input then some (onPad fx s b d) else none
  | .drop f =>
    -- open_dropped: ROM extensions and .zip only (`is_rom_file`)
    if s.pc == .input && f != .biosBin then some (loadRom fx s f) else none
  | .menuSettings =>
    -- File > Settings: ce.open = true; render_config_editor runs later in the same frame
    if uiFree s then some { s with ed := ceTop fx s.cfg { s.ed with isOpen := true } } else none
  | .menuInterp =>
    -- Audio/Video > Audio interpolation: enabled for a GBA core
    if uiFree s && gbaCore s then
      some (save fx (applyInterp { s with cfg := { s.cfg with interp := !s.cfg.interp } }))
    else none
  | .menuColor =>
    -- Audio/Video > LCD Color Correction
    if uiFree s then
      some (save fx (applyColor { s with cfg := { s.cfg with color := !s.cfg.color } }))
    else none
  | .menuRewind =>
    -- Emulation > Rewind
    if uiFree s then
      some (save fx { s with cfg := { s.cfg with rewind := !s.cfg.rewind } })
    else none
  | .menuVolume v =>
    -- Audio/Video > Volume: the slider applies live, saves when released
    if uiFree s && v ≤ 100 then
      some (save fx (applyVolume { s with cfg := { s.cfg with volume := v } }))
    else none
  | .menuOpenRom =>
    -- File > Open ROM, then render_file_explorer("ROM", open_popup): fe.open, igOpenPopup
    if uiFree s then
      some { s with fe := { dlg := .rom, sel := if fx.feFresh then none else s.fe.sel } }
    else none
  | .menuReset =>
    -- Emulation > Reset: load_rom of `resetTarget`, when there is one
    if uiFree s then
      some (match resetTarget fx s with
            | some f => loadRom fx s f
            | none => s)
    else none
  | .menuClearRecent =>
    if uiFree s then some (save fx { s with cfg := { s.cfg with recent := none } }) else none
  | .winClose =>
    -- igBegin's X writes ed.open = false. The Nim did nothing else; the Rust
    -- ends the captures, and edits keep the window open behind the modal.
    if inWin s then
      some (if fx.confirmDiscard then
              { s with ed := { s.ed with kbSel := none, padSel := none, isOpen := s.ed.edited,
                                         discardPopup := s.ed.edited } }
            else { s with ed := { s.ed with isOpen := false } })
    else none
  | .winCollapse b =>
    if inWin s then some { s with ed := { s.ed with collapsed := b } } else none
  | .selectTab t =>
    if inWin s && !s.ed.collapsed then some { s with ed := { s.ed with tab := t } } else none
  | .bindKey i =>
    -- keybindings 76-77
    if inTab s .kb && i < 10 then some { s with ed := { s.ed with kbSel := some i } } else none
  | .bindPad i =>
    -- controller 88-89
    if inTab s .pad && i < 10 then some { s with ed := { s.ed with padSel := some i } } else none
  | .kbPresetDefault =>
    -- the Preset combo's Default: load_preset
    if inTab s .kb then
      some { s with ed := { s.ed with kbEdit := defaultKb, kbSel := none, edited := true } }
    else none
  | .setBiosMode m =>
    if inTab s .bios && m < 3 then some { s with ed := { s.ed with bMode := m, edited := true } }
    else none
  | .setRunBios b =>
    if inTab s .bios then some { s with ed := { s.ed with bRun := b, edited := true } } else none
  | .biosBrowse =>
    -- Browse: render_file_explorer("GBA BIOS", browse, every file)
    if inTab s .bios then
      some { s with fe := { dlg := .bios, sel := if fx.feFresh then none else s.fe.sel } }
    else none
  | .setSgb b =>
    if inTab s .video then some { s with ed := { s.ed with vSgb := b, edited := true } } else none
  | .apply => if inWin s && !s.ed.collapsed then some (doApply fx s) else none
  | .revert =>
    if inWin s && !s.ed.collapsed then some { s with ed := edLoad s.cfg s.ed } else none
  | .ok =>
    if inWin s && !s.ed.collapsed then
      some (let s' := doApply fx s; { s' with ed := { s'.ed with isOpen := false } })
    else none
  | .resetDefaults =>
    if inWin s && !s.ed.collapsed then some { s with ed := { s.ed with resetPopup := true } }
    else none
  | .resetConfirm =>
    if s.pc == .ui && s.ed.resetPopup then some (factoryReset fx s) else none
  | .resetCancel =>
    if s.pc == .ui && s.ed.resetPopup then some { s with ed := { s.ed with resetPopup := false } }
    else none
  | .discardApply =>
    if s.pc == .ui && s.ed.discardPopup then
      some (let s' := doApply fx s
            { s' with ed := { s'.ed with isOpen := false, discardPopup := false } })
    else none
  | .discardConfirm =>
    -- the edits stay in the widgets; the next open's do_reset drops them
    if s.pc == .ui && s.ed.discardPopup then
      some { s with ed := { s.ed with isOpen := false, discardPopup := false } }
    else none
  | .discardCancel =>
    if s.pc == .ui && s.ed.discardPopup then some { s with ed := { s.ed with discardPopup := false } }
    else none
  | .feSelect f =>
    -- a click on a listed file: selected_idx
    if s.pc == .ui && shown s.fe.dlg f then some { s with fe := { s.fe with sel := some f } }
    else none
  | .feNavigate =>
    -- a crumb or a folder's double-click: the selection cleared, explorer_dir saved
    if s.pc == .ui && s.fe.dlg != .none then
      some (save fx { s with fe := { s.fe with sel := none } })
    else none
  | .feOpen =>
    -- Open (or a double-click): entries[selected_idx] if it is a file. The Nim did not
    -- re-check the filter; the Rust does (`shown`), and `feFresh` already keeps the
    -- ROM dialog's selection a ROM (`InvF.fe`).
    if s.pc == .ui && s.fe.dlg != .none then
      some (match s.fe.sel with
        | none => s
        | some f =>
          let s' := { s with fe := { s.fe with dlg := .none } }
          match s.fe.dlg with
          | .rom => loadRom fx s' f                                   -- render_imgui's `picked`
          | _ => { s' with ed := { s'.ed with bFile := true, edited := true } })  -- bios_buf
    else none
  | .feCancel =>
    if s.pc == .ui && s.fe.dlg != .none then some { s with fe := { s.fe with dlg := .none } }
    else none
  | .toggleFs =>
    -- the shortcut (input phase) or the menu item (a drawn frame, no modal).
    -- The Nim flipped the window only; the Rust cfg too, and saves
    -- (remember_fullscreen).
    if s.pc == .input || uiFree s then
      some (if fx.fsRestore then save fx { s with fs := !s.fs, cfg := { s.cfg with fullscreen := !s.fs } }
            else { s with fs := !s.fs })
    else none
  | .coreFault =>
    -- `caught` around the frame, `guard_core` around handle_input: core_fault
    -- drops the core and clears cur_path. The Nim's exceptions ended the app.
    if fx.faultCloses && (s.pc == .emu || s.pc == .input) then
      some { s with core := none, cheatsGen := none }
    else none
  | .restart a => some (launch fx s.disk a s.gen s.lostBad s.sysRestore)
  | .corruptFile => some { s with disk := .bad }
  | .setSys b => some { s with sysRestore := b }

def step (fx : Fix) (s : S) (e : Ev) : S := (stepO fx s e).getD s

inductive Reachable (fx : Fix) : S → Prop
  | init : Reachable fx init
  | step {s} (e : Ev) : Reachable fx s → Reachable fx (step fx s e)

/-- A trace, failing if any event is not possible where it lands. -/
def run (fx : Fix) (s : S) : List Ev → Option S
  | [] => some s
  | e :: es => match stepO fx s e with
    | some s' => run fx s' es
    | none => none

theorem run_reachable (fx : Fix) : ∀ (es : List Ev) (s t : S),
    Reachable fx s → run fx s es = some t → Reachable fx t := by
  intro es
  induction es with
  | nil => intro s t hs h; simp [run] at h; subst h; exact hs
  | cons e es ih =>
    intro s t hs h
    simp only [run] at h
    split at h
    · rename_i s' he
      have : step fx s e = s' := by simp [step, he]
      exact ih s' t (this ▸ Reachable.step e hs) h
    · cases h

/-! ## Trace building blocks -/

/-- One loop iteration with no keys and a drawn frame whose clicks are `cs`. -/
def iter (cs : List Ev) : List Ev := [.frame, .endInput, .renderTop] ++ cs ++ [.endFrame]
/-- One loop iteration whose input phase sees `ks`, with no ImGui frame. -/
def keys (ks : List Ev) : List Ev := [.frame] ++ ks ++ [.endInput, .noRender]
def tap (k : Key) : List Ev := [.key k true, .key k false]

/-- Launch, drop a GBA ROM, open Settings (Keybindings is the first tab). -/
def openSettingsGba : List Ev :=
  keys [.drop .gbaRom] ++ iter [.menuSettings]

/-! ## (c) A capture in progress outlives the window -/

/-- The Nim: close the Settings window with its X while a key is being
captured: the keyboard stays captured. The next key the player presses --
here the default A key, and then Cmd/Ctrl+Q -- goes to the hidden widget,
not to the game or the shortcuts. -/
def trCloseMidCapture : List Ev :=
  openSettingsGba ++ iter [.bindKey 0, .winClose] ++ keys (tap (.plain 4))

theorem bug_close_midcapture_eats_keys :
    ((run real init trCloseMidCapture).map fun s =>
      (s.ed.isOpen, s.lastRoute, s.ed.kbSel)) = some (false, .capture, some 1) := by
  decide

/-- The same player then tries Cmd/Ctrl+Q to quit: eaten too (the capture
test came before the modifier test; it still does, in `route_key`). -/
theorem bug_close_midcapture_eats_quit :
    ((run real init (trCloseMidCapture ++ keys [.key .modKey true, .key (.plain 20) true,
        .key (.plain 20) false])).map fun s => s.lastRoute) = some .capture := by
  decide

set_option maxRecDepth 8000 in
/-- It ends by itself only once the selection has walked past R: up to ten key
releases (here, from UP, ten taps). The widget's edits are thrown away by the
next open's do_reset, so cfg never changes. -/
theorem obs_capture_walks_off_after_ten :
    ((run real init (openSettingsGba ++ iter [.bindKey 0, .winClose] ++
        keys ((List.range 10).flatMap fun _ => tap (.plain 4)) ++ keys (tap (.plain 4)))).map
      fun s => (s.ed.kbSel, s.lastRoute, s.cfg.kb (.plain 4))) = some (none, .game 4, some 4) := by
  decide

/-- Collapsing the window (double-click its title bar) does the same while it
stays open: igBegin returns false, the tab bar does not run, `visible` stays. -/
theorem bug_collapse_midcapture_eats_keys :
    ((run real init (openSettingsGba ++ iter [.bindKey 0, .winCollapse true] ++
        iter [] ++ keys (tap (.plain 4)))).map fun s => (s.ed.collapsed, s.lastRoute)) =
      some (true, .capture) := by
  decide

/-- The controller capture has the same hole: pad presses go nowhere. -/
theorem bug_close_midcapture_eats_pad :
    ((run real init (openSettingsGba ++ iter [.selectTab .pad] ++ iter [.bindPad 4, .winClose] ++
        keys [.padBtn 0 true])).map fun s => (s.ed.isOpen, wantsPad real s)) =
      some (false, true) := by
  decide

/-- The two halves of the fix are each needed.
* Clearing `visible` in render alone (`visGate`) does not stop the close
  trace: after the X, render may never run again (render_imgui's early
  return when nothing is open and the menu bar has hidden; here
  every later iteration is `noRender`), and in any case the next
  `handle_input` comes before the next render.
* Testing `open` alone (`openGate`) does not stop the collapse trace: the
  window is still open. -/
theorem capture_fix_needs_both_halves :
    ((run { visGate := true } init trCloseMidCapture).map fun s => s.lastRoute) =
      some .capture ∧
    ((run { openGate := true } init trCloseMidCapture).map fun s => s.lastRoute) =
      some (.game 4) ∧
    ((run { openGate := true } init (openSettingsGba ++ iter [.bindKey 0, .winCollapse true] ++
        iter [] ++ keys (tap (.plain 4)))).map fun s => s.lastRoute) = some .capture ∧
    ((run { visGate := true } init (openSettingsGba ++ iter [.bindKey 0, .winCollapse true] ++
        iter [] ++ keys (tap (.plain 4)))).map fun s => s.lastRoute) = some (.game 4) := by
  decide

/-- The Rust: after the window closes, no key or pad button is captured. -/
theorem fixed_closed_never_captures (s : S) (h : s.ed.isOpen = false) :
    wantsKb fixed s = false ∧ wantsPad fixed s = false := by
  simp [wantsKb, wantsPad, fixed, h]

theorem regress_close_midcapture :
    ((run fixed init trCloseMidCapture).map fun s => s.lastRoute) = some (.game 4) := by
  decide

/-- Collapse, in the Rust: the next frame's render clears `visible`. -/
theorem regress_collapse_midcapture :
    ((run fixed init (openSettingsGba ++ iter [.bindKey 0, .winCollapse true] ++
        iter [] ++ keys (tap (.plain 4)))).map fun s => s.lastRoute) = some (.game 4) := by
  decide

/-! ## (c) A capture accepts keys the game can never receive -/

/-- The Nim: bind START to F12 (or F9, or backquote) in the Keybindings tab
and press OK. The widget shows F12 next to START, cfg has it, and F12 still
takes a screenshot: START is never pressed (F12 is taken before the
bindings). -/
def trBindF12 : List Ev :=
  openSettingsGba ++ iter [.bindKey 7] ++ keys (tap .f12) ++ iter [.ok] ++ keys [.key .f12 true]

theorem bug_bound_f12_never_reaches_game :
    ((run real init trBindF12).map fun s => (s.cfg.kb .f12, s.lastRoute)) =
      some (some 7, .shot) := by
  decide

/-- The Nim: bind B to Ctrl (Windows/Linux) or Cmd (macOS). Its KeyDown
carries its own modifier bit, so it takes the shortcut branch: B is never
pressed. -/
def trBindMod : List Ev :=
  openSettingsGba ++ iter [.bindKey 5] ++ keys (tap .modKey) ++ iter [.ok] ++
    keys [.key .modKey true]

theorem bug_bound_modifier_never_presses :
    ((run real init trBindMod).map fun s => (s.cfg.kb .modKey, s.lastRoute)) =
      some (some 5, .modHotkey) := by
  decide

/-- Binding Tab (or 1-6) works: the binding is tested first (still so in
`route_key`, and `bindable_key` allows them). The menu still labels Fast
Forward "Tab", which then no longer fast-forwards. -/
theorem obs_bound_tab_shadows_fast_forward :
    ((run real init (openSettingsGba ++ iter [.bindKey 5] ++ keys (tap .tab) ++ iter [.ok] ++
        keys [.key .tab true])).map fun s => s.lastRoute) = some (.game 5) := by
  decide

theorem regress_bound_f12 :
    ((run fixed init trBindF12).map fun s => (s.cfg.kb .f12, s.cfg.kb (.plain 7), s.lastRoute)) =
      some (none, some 7, .shot) := by
  decide

/-! ## (b) save_config(load_config(f)) and what survives a restart -/

/-- The Nim: bind UP to a keypad key (the widget shows "Keypad 8"), press
OK, quit, start again: UP has no key at all. The arrow key it replaced was
unbound by the capture, and the keypad key did not survive the file. -/
def trNumpad : List Ev :=
  openSettingsGba ++ iter [.bindKey 0] ++ keys (tap .unnamed) ++ iter [.ok] ++ [.restart {}]

def keysFor (c : Cfg) (i : Inp) : List Key := allKeys.filter fun k => c.kb k == some i

theorem bug_numpad_binding_lost_on_restart :
    ((run real init (openSettingsGba ++ iter [.bindKey 0] ++ keys (tap .unnamed) ++
        iter [.ok])).map fun s => keysFor s.cfg 0) = some [.unnamed] ∧
    ((run real init trNumpad).map fun s => keysFor s.cfg 0) = some [] := by
  decide

/-- The round trip loses only unnamed keys: `persist` is idempotent, and it
is the identity on a cfg whose bound keys all have names. -/
theorem persist_idem (fx : Fix) (c : Cfg) : persist fx (persist fx c) = persist fx c := by
  simp only [persist]
  congr 1
  · funext k; split <;> simp_all
  · funext b; split <;> simp_all

def KbNamed (c : Cfg) : Prop := ∀ k i, c.kb k = some i → k.named = true

theorem persist_id_of_named (fx : Fix) (c : Cfg) (h : KbNamed c ∨ fx.numericKeys = true)
    (hp : ∀ b i, c.pad b = some i → b < 15) : persist fx c = c := by
  cases c with
  | mk kb pad a b c' d f g h' i j k' l =>
    simp only [persist, Cfg.mk.injEq, and_true]
    constructor
    · funext x
      cases hx : kb x with
      | none => simp
      | some v =>
        rcases h with h | h
        · simp [h x v hx]
        · simp [h]
    · funext x
      cases hx : pad x with
      | none => simp
      | some v => simp [hp x v hx]

/-- The Nim wrote the CLI overrides into cfg, and the next save_config saved
them -- here the recents update of the ROM load. A user who chose the
real BIOS in Settings, then once ran `dingbat --hle game.gba`, is on HLE for
good: the Settings window now shows HLE, and nothing said so. -/
def trCliChoose : List Ev :=
  openSettingsGba ++ iter [.selectTab .bios] ++ iter [.biosBrowse] ++
    iter [.feSelect .biosBin, .feOpen] ++ iter [.setBiosMode 1, .ok] ++ [.restart {}]
def trCli : List Ev :=
  trCliChoose ++ [.restart { hle := true }] ++ keys [.drop .gbaRom] ++ [.restart {}]

theorem bug_cli_flag_persists :
    ((run real init trCliChoose).map fun s => (s.cfg.useHle, s.cfg.biosFile)) =
      some (false, true) ∧
    ((run real init trCli).map fun s => s.cfg.useHle) = some true := by
  decide

/-- The Nim: a config file that no longer parses is replaced by the defaults
on the first save_config (a ROM load's recents update), with no message:
every binding, the recents, the BIOS path and the volume are gone. -/
theorem bug_bad_file_overwritten :
    ((run real init (iter [.menuVolume 40] ++ [.corruptFile, .restart {}] ++
        keys [.drop .gbRom])).map fun s =>
      (match s.disk with | .ok c => c.volume | _ => 0)) = some 100 := by
  decide

/-- The Nim: --skip-bios cannot turn off an intro saved in Settings: it only
clears the flag an earlier --run-bios set on the same command line. -/
def trSkipBios : List Ev :=
  openSettingsGba ++ iter [.selectTab .bios] ++ iter [.biosBrowse] ++
    iter [.feSelect .biosBin, .feOpen] ++ iter [.setRunBios true, .ok] ++
    [.restart { runBios := some false }] ++ keys [.drop .gbaRom]

theorem bug_skip_bios_cannot_undo_saved_intro :
    ((run real init trSkipBios).map fun s => s.core.map (·.runBios)) = some (some true) := by
  decide

/-- The overwrite, as a history bit: the user's damaged file is gone, at a
relaunch's first save or at any save once the file stopped parsing. -/
theorem bug_bad_file_destroyed :
    ((run real init (iter [.menuVolume 40] ++ [.corruptFile, .restart {}] ++
        keys [.drop .gbRom])).map (·.lostBad)) = some true ∧
    ((run real init (iter [.menuVolume 40] ++ [.corruptFile] ++ iter [.menuVolume 50])).map
      (·.lostBad)) = some true := by
  decide

/-- The Rust (`cliApart`): the --hle run boots HLE, and the next plain start is
back on the real BIOS the user chose; --skip-bios skips the saved intro. -/
theorem regress_cli_flag_persists :
    ((run fixed init (trCliChoose ++ [.restart { hle := true }] ++ keys [.drop .gbaRom])).map
      fun s => s.core.map fun c => (c.hle, c.runBios)) = some (some (true, false)) ∧
    ((run fixed init trCli).map fun s => (s.cfg.useHle, s.cfg.biosFile)) = some (false, true) ∧
    ((run fixed init trSkipBios).map fun s => s.core.map (·.runBios)) = some (some false) := by
  decide

/-- The Rust (`moveAside`): the damaged file is renamed aside at the relaunch
(or by the save that finds it), so no save replaces it. -/
theorem regress_bad_file_overwritten :
    ((run fixed init (iter [.menuVolume 40] ++ [.corruptFile, .restart {}] ++
        keys [.drop .gbRom])).map (·.lostBad)) = some false ∧
    ((run fixed init (iter [.menuVolume 40] ++ [.corruptFile] ++ iter [.menuVolume 50])).map
      (·.lostBad)) = some false := by
  decide

/-! ## (a) BIOS settings the running app cannot honour -/

/-- The Nim: "Real BIOS" with no BIOS file (the help text said a BIOS is
embedded) is accepted, saved, and loaded: the core maps the 16 KB IRQ-only
stub and sends every SWI to its vector 0x08, which the stub does not
implement. Run headless then (new_gba("", rom, run_bios = false,
use_hle = false)): Advance Wars showed 2 distinct frames in 900, against 714
with HLE -- the game hangs at its first BIOS call. The Rust's
`boot_settings` falls back to HLE and prints why. -/
def trRealNoFile : List Ev :=
  openSettingsGba ++ iter [.selectTab .bios] ++ iter [.setBiosMode 1, .ok] ++
    keys [.drop .gbaRom]

theorem bug_real_bios_without_file :
    ((run real init trRealNoFile).map fun s =>
      s.core.map fun c => (c.kind, c.hle, c.afterBios, c.biosFile)) =
      some (some (.gba, false, false, false)) := by
  decide

/-- The Nim: "Run BIOS intro" with no file: the core boots at 0 into the
same stub. Headless: PC parked at 0x1C, one (black) frame in 900. -/
theorem bug_run_bios_without_file :
    ((run real init (openSettingsGba ++ iter [.selectTab .bios] ++
        iter [.setRunBios true, .ok] ++ keys [.drop .gbaRom])).map fun s =>
      s.core.map fun c => (c.runBios, c.biosFile)) = some (some (true, false)) := by
  decide

theorem regress_real_bios_without_file :
    ((run fixed init trRealNoFile).map fun s =>
      s.core.map fun c => (c.hle, c.runBios)) = some (some (true, false)) := by
  decide

/-- The Rust, replayed. The keypad key is written as its keycode and comes
back after the restart (`numericKeys`); Ctrl is refused by the capture
(`bindable_key`), so the input keeps its old key and the capture stays on
that input. -/
theorem regress_numpad_and_modifier :
    ((run fixed init trNumpad).map fun s => keysFor s.cfg 0) = some [.unnamed] ∧
    ((run fixed init trBindMod).map fun s => (s.cfg.kb .modKey, keysFor s.cfg 5)) =
      some (none, [.plain 5]) := by
  decide

/-- The capture half alone (the filter as first proposed, refusing keys the
file could not name) also keeps UP bound, to its old key: the keypad key
never becomes a binding. With the numeric keycodes, refusing it would only
take a working key away, so `bindable_key` does not. -/
theorem obs_unnamed_refusal_keeps_old_key :
    ((run { captureFilter := true } init trNumpad).map fun s => keysFor s.cfg 0) =
      some [.plain 0] := by
  decide

/-! ## The file explorer's remembered selection -/

/-- The Nim: pick the BIOS through Settings > BIOS > Browse, then File > Open
ROM in the same folder and press Open with nothing highlighted: the BIOS
selection is still `selected_idx` (the ROM dialog merely hides the row), so
Open loads gba_bios.bin as a GBA cartridge, replaces the running game, and
puts the BIOS at the top of Recent (so Reset reloads it). -/
def trFeStale : List Ev :=
  openSettingsGba ++ iter [.selectTab .bios] ++ iter [.biosBrowse] ++
    iter [.feSelect .biosBin, .feOpen] ++ iter [.ok] ++ iter [.menuOpenRom] ++ iter [.feOpen]

theorem bug_rom_dialog_opens_hidden_selection :
    ((run real init trFeStale).map fun s =>
      (s.core.map (·.kind), s.cfg.recent)) = some (some .junk, some .biosBin) := by
  decide

theorem regress_rom_dialog_opens_hidden_selection :
    ((run fixed init trFeStale).map fun s =>
      (s.core.map (·.kind), s.fe.dlg)) = some (some .gba, .rom) := by
  decide

/-! ## (d) Reset to Defaults -/

/-- The Nim: "Restore all settings to their defaults?" leaves Audio
interpolation off: its do_factory_reset did not list it. -/
theorem bug_reset_defaults_keeps_interp :
    ((run real init (openSettingsGba ++ iter [.menuInterp] ++
        iter [.resetDefaults] ++ iter [.resetConfirm])).map fun s =>
      s.cfg.interp) = some false := by
  decide

theorem regress_reset_defaults :
    ((run fixed init (openSettingsGba ++ iter [.menuInterp] ++
        iter [.resetDefaults] ++ iter [.resetConfirm])).map fun s =>
      (s.cfg.interp, s.core.map (·.interp))) = some (true, some true) := by
  decide

/-! ## Other observations -/

/-- The Nim: the X is Cancel: edits made before it are dropped at the next
open (the open edge's do_reset). No prompt; the Revert button does the same.
The Rust (`confirmDiscard`): `regress_close_discards_edits`. -/
theorem obs_close_discards_edits :
    ((run real init (openSettingsGba ++ iter [.selectTab .video] ++ iter [.setSgb true] ++
        iter [.winClose] ++ iter [.menuSettings])).map fun s =>
      (s.ed.vSgb, s.cfg.sgb)) = some (false, false) := by
  decide

/-- The Nim at a2e038f82: Emulation > Reset after File > Recent > Clear does
nothing, silently. The Rust: `regress_reset_after_clear`. -/
theorem obs_reset_noop_after_clear :
    ((run real init (keys [.drop .gbaRom] ++ iter [.menuClearRecent] ++ iter [.menuReset])).map
      fun s => (s.core.map (·.gen), s.gen)) = some (some 1, 1) := by
  decide

/-- The Rust: Reset reloads the running game whatever Recent holds. -/
theorem regress_reset_after_clear :
    ((run fixed init (keys [.drop .gbaRom] ++ iter [.menuClearRecent] ++ iter [.menuReset])).map
      fun s => (s.core.map (·.gen), s.gen, s.core.map (·.file), s.cfg.recent)) =
      some (some 2, 2, some .gbaRom, some .gbaRom) := by
  decide

/-- The Rust: a core's panic closes the game and nothing else here: the
settings and the file are as they were, and Reset has no game to reload
(`core_fault` clears `cur_path`). In the Nim the same panic ended the app. -/
theorem obs_fault_closes_game :
    ((run fixed init (keys [.drop .gbaRom] ++ iter [.menuVolume 40] ++ [.coreFault] ++
        iter [.menuReset])).map fun s =>
      (s.core.isSome, s.cheatsGen, s.cfg.volume, s.cfg.recent,
        match s.disk with | .ok c => c.volume | _ => 0)) =
      some (false, none, 40, some .gbaRom, 40) ∧
    (run real init (keys [.drop .gbaRom] ++ [.coreFault])).isNone := by
  decide

/-! ## What holds, for the Nim and the Rust alike -/

/-- (a)/(d): every setting applied live agrees with cfg: the colour
correction, and the running core's volume and (GBA) FIFO interpolation. This
holds through the menus, the Settings window's Apply/OK, a ROM load, a
relaunch, a core's panic and Reset to Defaults (live_sync). -/
def LiveOK (s : S) : Prop :=
  s.shaderColor = s.cfg.color ∧
  ∀ c, s.core = some c →
    c.volume = s.cfg.volume ∧ (c.kind = .gb ∨ c.interp = s.cfg.interp)

/-- The Cheats window edits the running core's engine. The Nim attached it in
every load; the Rust's widget keeps no engine (`cheat_engine!` finds the
running core's each frame), so this holds there by construction. -/
def CheatsOK (s : S) : Prop := s.cheatsGen = s.core.map (·.gen)

/-! ### Field lemmas -/

section fields
variable (s : S) (fx : Fix)
@[simp] theorem save_cfg : (save fx s).cfg = s.cfg := rfl
@[simp] theorem save_core : (save fx s).core = s.core := rfl
@[simp] theorem save_color : (save fx s).shaderColor = s.shaderColor := rfl
@[simp] theorem save_ed : (save fx s).ed = s.ed := rfl
@[simp] theorem save_fe : (save fx s).fe = s.fe := rfl
@[simp] theorem save_disk : (save fx s).disk = .ok s.cfg := rfl
@[simp] theorem save_cheats : (save fx s).cheatsGen = s.cheatsGen := rfl
@[simp] theorem applyVolume_cfg : (applyVolume s).cfg = s.cfg := rfl
@[simp] theorem applyVolume_color : (applyVolume s).shaderColor = s.shaderColor := rfl
@[simp] theorem applyVolume_ed : (applyVolume s).ed = s.ed := rfl
@[simp] theorem applyVolume_fe : (applyVolume s).fe = s.fe := rfl
@[simp] theorem applyVolume_disk : (applyVolume s).disk = s.disk := rfl
@[simp] theorem applyInterp_cfg : (applyInterp s).cfg = s.cfg := rfl
@[simp] theorem applyInterp_color : (applyInterp s).shaderColor = s.shaderColor := rfl
@[simp] theorem applyInterp_ed : (applyInterp s).ed = s.ed := rfl
@[simp] theorem applyInterp_fe : (applyInterp s).fe = s.fe := rfl
@[simp] theorem applyInterp_disk : (applyInterp s).disk = s.disk := rfl
@[simp] theorem applyColor_cfg : (applyColor s).cfg = s.cfg := rfl
@[simp] theorem applyColor_core : (applyColor s).core = s.core := rfl
@[simp] theorem applyColor_color : (applyColor s).shaderColor = s.cfg.color := rfl
@[simp] theorem applyColor_ed : (applyColor s).ed = s.ed := rfl
@[simp] theorem applyColor_fe : (applyColor s).fe = s.fe := rfl
@[simp] theorem applyColor_disk : (applyColor s).disk = s.disk := rfl

theorem core_applyVolume (c : Core) (h : (applyVolume s).core = some c) :
    ∃ c0, s.core = some c0 ∧ c = { c0 with volume := s.cfg.volume } := by
  cases h0 : s.core with
  | none => simp [applyVolume, h0] at h
  | some c0 => simp [applyVolume, h0] at h; exact ⟨c0, rfl, h.symm⟩

theorem core_applyInterp (c : Core) (h : (applyInterp s).core = some c) :
    ∃ c0, s.core = some c0 ∧
      c = if c0.kind = .gb then c0 else { c0 with interp := s.cfg.interp } := by
  cases h0 : s.core with
  | none => simp [applyInterp, h0] at h
  | some c0 => simp only [applyInterp, h0, Option.map_some, Option.some.injEq] at h; exact ⟨c0, rfl, h.symm⟩
end fields

/-! ### LiveOK -/

theorem liveOK_applyVolume (t : S) (hc : t.shaderColor = t.cfg.color)
    (h : ∀ c, t.core = some c → (c.kind = .gb ∨ c.interp = t.cfg.interp)) :
    LiveOK (applyVolume t) := by
  refine ⟨hc, ?_⟩
  intro c hc'
  obtain ⟨c0, h0, rfl⟩ := core_applyVolume t c hc'
  exact ⟨rfl, h c0 h0⟩

theorem liveOK_applyInterp (t : S) (hc : t.shaderColor = t.cfg.color)
    (h : ∀ c, t.core = some c → c.volume = t.cfg.volume) :
    LiveOK (applyInterp t) := by
  refine ⟨hc, ?_⟩
  intro c hc'
  obtain ⟨c0, h0, rfl⟩ := core_applyInterp t c hc'
  have a := h c0 h0
  by_cases hk : c0.kind = .gb
  · rw [ite_eq_left hk]; exact ⟨a, Or.inl hk⟩
  · rw [ite_eq_right hk]; exact ⟨a, Or.inr rfl⟩

theorem liveOK_applyColor (t : S)
    (h : ∀ c, t.core = some c → c.volume = t.cfg.volume ∧
      (c.kind = .gb ∨ c.interp = t.cfg.interp)) : LiveOK (applyColor t) :=
  ⟨rfl, h⟩

theorem liveOK_loadRom (fx : Fix) (s : S) (f : FileE) (hc : s.shaderColor = s.cfg.color) :
    LiveOK (loadRom fx s f) := by
  refine ⟨hc, ?_⟩
  intro c hc'
  simp only [loadRom, save, Option.some.injEq] at hc'
  subst hc'
  exact ⟨rfl, Or.inr rfl⟩

theorem liveOK_launch (fx : Fix) (d : Disk) (a : Cli) (g : Nat) (l y : Bool) :
    LiveOK (launch fx d a g l y) := by
  refine ⟨by simp only [launch], ?_⟩
  intro c hc; simp [launch] at hc

theorem liveOK_save {fx : Fix} {s : S} (h : LiveOK s) : LiveOK (save fx s) := h

/-- Changing nothing LiveOK reads keeps it. -/
theorem liveOK_of_eq {s t : S} (h : LiveOK s) (hc : t.shaderColor = s.shaderColor)
    (hcore : t.core = s.core) (h1 : t.cfg.color = s.cfg.color) (h2 : t.cfg.volume = s.cfg.volume)
    (h4 : t.cfg.interp = s.cfg.interp) : LiveOK t := by
  refine ⟨by rw [hc, h1]; exact h.1, ?_⟩
  intro c hc'
  rw [hcore] at hc'
  obtain ⟨a, d⟩ := h.2 c hc'
  exact ⟨by rw [h2]; exact a, by rw [h4]; exact d⟩

theorem onKey_shape (fx : Fix) (s : S) (k : Key) (d : Bool) :
    ∃ e m r, onKey fx s k d = { s with ed := e, modHeld := m, lastRoute := r } :=
  ⟨_, _, _, rfl⟩

theorem onPad_shape (fx : Fix) (s : S) (b : Nat) (d : Bool) :
    ∃ e, onPad fx s b d = { s with ed := e } := ⟨_, rfl⟩

theorem doApply_live (fx : Fix) (s : S) :
    (doApply fx s).core = s.core ∧ (doApply fx s).shaderColor = s.shaderColor ∧
    (doApply fx s).cfg.color = s.cfg.color ∧ (doApply fx s).cfg.volume = s.cfg.volume ∧
    (doApply fx s).cfg.interp = s.cfg.interp ∧ (doApply fx s).cheatsGen = s.cheatsGen :=
  ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩

theorem liveOK_factory (fx : Fix) (s : S) : LiveOK (factoryReset fx s) := by
  let s2 := doApply fx { s with cfg := factoryCfg fx s.cfg, ed := edLoad (factoryCfg fx s.cfg) s.ed }
  unfold factoryReset
  apply liveOK_of_eq (s := applyInterp (applyVolume (applyColor s2)))
  · apply liveOK_applyInterp
    · rfl
    · intro c hc
      obtain ⟨c0, _, rfl⟩ := core_applyVolume _ c hc
      rfl
  all_goals rfl

theorem liveOK_stepO (fx : Fix) {s t : S} (h : LiveOK s) (e : Ev) (he : stepO fx s e = some t) : LiveOK t := by
  have hc := h.1
  cases e <;> simp only [stepO] at he <;> (try split at he) <;> (try cases he) <;>
    first
    | exact h
    | exact liveOK_loadRom fx s _ hc
    | exact liveOK_factory fx s
    | exact liveOK_launch _ _ _ _ _ _
    | (obtain ⟨_, _, _, hk⟩ := onKey_shape fx s _ _; rw [hk]; exact h)
    | (obtain ⟨_, hk⟩ := onPad_shape fx s _ _; rw [hk]; exact h)
    | exact liveOK_save (liveOK_applyInterp _ hc (fun c hc' => (h.2 c hc').1))
    | exact liveOK_save (liveOK_applyColor _ (fun c hc' => h.2 c hc'))
    | exact liveOK_save (liveOK_applyVolume _ hc (fun c hc' => (h.2 c hc').2))
    | exact ⟨hc, fun c hc' => by cases hc'⟩
    | (split <;> first
        | exact h
        | exact liveOK_loadRom fx _ _ hc
        | (split <;> first | exact h | exact liveOK_loadRom fx _ _ hc))
    | skip
  all_goals done

theorem reachable_induct {P : S → Prop} (fx : Fix) (h0 : P init)
    (hs : ∀ s t e, P s → stepO fx s e = some t → P t) : ∀ s, Reachable fx s → P s := by
  intro s hr
  induction hr with
  | init => exact h0
  | step e _ ih =>
    simp only [step]
    cases h : stepO fx _ e with
    | none => simpa using ih
    | some t => exact hs _ _ _ ih h

theorem liveOK_init : LiveOK init := liveOK_launch _ _ _ _ _ _

/-- (a)/(d), proved: for the Nim and for the Rust, every live setting agrees
with cfg in every reachable state. The live side is consistent after Reset
to Defaults; what the Nim's Reset did not do is reset Audio interpolation
(`bug_reset_defaults_keeps_interp`). -/
theorem liveOK_reachable (fx : Fix) : ∀ s, Reachable fx s → LiveOK s :=
  reachable_induct fx liveOK_init fun _ _ e h he => liveOK_stepO fx h e he

theorem liveOK_real : ∀ s, Reachable real s → LiveOK s := liveOK_reachable real
theorem liveOK_fixed : ∀ s, Reachable fixed s → LiveOK s := liveOK_reachable fixed

/-! ### The Cheats window follows the core -/

section gens
variable (s : S) (fx : Fix)
theorem gen_applyVolume : (applyVolume s).core.map (·.gen) = s.core.map (·.gen) := by
  cases h : s.core <;> simp [applyVolume, h]
theorem gen_applyInterp : (applyInterp s).core.map (·.gen) = s.core.map (·.gen) := by
  cases h : s.core with
  | none => simp [applyInterp, h]
  | some c => simp only [applyInterp, h, Option.map_some]; split <;> rfl
end gens

theorem cheatsOK_factory (fx : Fix) (s : S) (h : CheatsOK s) : CheatsOK (factoryReset fx s) := by
  unfold factoryReset CheatsOK
  show s.cheatsGen = _
  rw [gen_applyInterp, gen_applyVolume]; exact h

theorem cheatsOK_save {fx : Fix} {t : S} (h : CheatsOK t) : CheatsOK (save fx t) := h
theorem cheatsOK_applyInterp {t : S} (h : CheatsOK t) : CheatsOK (applyInterp t) := by
  unfold CheatsOK; rw [gen_applyInterp]; exact h
theorem cheatsOK_applyVolume {t : S} (h : CheatsOK t) : CheatsOK (applyVolume t) := by
  unfold CheatsOK; rw [gen_applyVolume]; exact h

theorem cheatsOK_stepO (fx : Fix) {s t : S} (h : CheatsOK s) (e : Ev)
    (he : stepO fx s e = some t) : CheatsOK t := by
  cases e <;> simp only [stepO] at he <;> (try split at he) <;> (try cases he) <;>
    first
    | exact h
    | rfl
    | exact cheatsOK_factory fx s h
    | exact cheatsOK_save (cheatsOK_applyInterp h)
    | exact cheatsOK_save (cheatsOK_applyVolume h)
    | (split <;> first | exact h | rfl | (split <;> first | exact h | rfl))

/-- The Cheats window always edits (and on_change saves) the running core's
engine, across every ROM switch. -/
theorem cheatsOK_reachable (fx : Fix) : ∀ s, Reachable fx s → CheatsOK s :=
  reachable_induct fx rfl fun _ _ e h he => cheatsOK_stepO fx h e he

/-! ### The Settings window and the menus cannot overwrite each other -/

/-- do_apply writes only widget-owned fields, and the menus write only
theirs, so a menu change made while Settings is open survives its Apply,
and an Apply survives any later menu change, in either order. -/
theorem apply_menu_commute (e : Ed) (c : Cfg) (v : Nat) :
    edStore e { c with interp := !c.interp } = { edStore e c with interp := !(edStore e c).interp } ∧
    edStore e { c with color := !c.color } = { edStore e c with color := !(edStore e c).color } ∧
    edStore e { c with rewind := !c.rewind } = { edStore e c with rewind := !(edStore e c).rewind } ∧
    edStore e { c with volume := v } = { edStore e c with volume := v } ∧
    edStore e { c with recent := none } = { edStore e c with recent := none } :=
  ⟨rfl, rfl, rfl, rfl, rfl⟩

/-- The one writer of both sets is Reset to Defaults, on purpose. -/
theorem apply_keeps_menu_fields (e : Ed) (c : Cfg) :
    (edStore e c).interp = c.interp ∧
    (edStore e c).color = c.color ∧ (edStore e c).volume = c.volume ∧
    (edStore e c).rewind = c.rewind ∧ (edStore e c).recent = c.recent :=
  ⟨rfl, rfl, rfl, rfl, rfl⟩

/-! ## The Rust: what the fixes buy -/

/-- A key the capture accepts (`bindable_key`): any key `route_key` does not
take before the bindings. Unnamed keys are fine now that the file keeps
them. -/
def KbOk (k : Key) : Bool := !k.reserved

def CfgGood (c : Cfg) : Prop :=
  (∀ k i, c.kb k = some i → KbOk k = true) ∧ (∀ b i, c.pad b = some i → b < 15) ∧
  c.recent ≠ some .biosBin

def DiskGood : Disk → Prop
  | .ok c => CfgGood c
  | _ => True

def CoreGood (c : Core) : Prop :=
  (c.kind ≠ .junk ∧ c.file ≠ .biosBin) ∧
  (c.kind = .gb ∨ ((c.hle || c.afterBios || c.biosFile) = true ∧ (!c.runBios || c.biosFile) = true))

structure InvF (s : S) : Prop where
  cfg     : CfgGood s.cfg
  disk    : DiskGood s.disk
  kbEdit  : ∀ k i, s.ed.kbEdit k = some i → KbOk k = true
  padEdit : ∀ b i, s.ed.padEdit b = some i → b < 15
  fe      : s.fe.dlg = .rom → s.fe.sel ≠ some .biosBin
  core    : ∀ c, s.core = some c → CoreGood c

theorem cfgGood_defaults : CfgGood defaults := by
  refine ⟨?_, ?_, by simp [defaults]⟩
  · intro k i h
    cases k with
    | plain n => rfl
    | _ => simp [defaults, defaultKb] at h
  · intro b i h
    simp only [defaults] at h
    match b, h with
    | 0, _ | 1, _ | 2, _ | 3, _ | 4, _ | 6, _ | 9, _ | 10, _ | 11, _ | 12, _ | 13, _
    | 14, _ => decide

theorem cfgGood_persist (fx : Fix) (c : Cfg) (h : CfgGood c) : CfgGood (persist fx c) := by
  refine ⟨?_, ?_, h.2.2⟩
  · intro k i hk
    simp only [persist] at hk
    split at hk
    · exact h.1 k i hk
    · cases hk
  · intro b i hb
    simp only [persist] at hb
    split at hb
    · assumption
    · cases hb

theorem cliApply_keep (fx : Fix) (a : Cli) (c : Cfg) :
    (cliApply fx a c).kb = c.kb ∧ (cliApply fx a c).pad = c.pad ∧
    (cliApply fx a c).recent = c.recent := by
  unfold cliApply
  cases a with
  | mk h ab rb ba =>
    cases h <;> cases ab <;> rcases rb with _ | ⟨_ | _⟩ <;> cases ba <;> simp <;> split <;> simp

theorem cfgGood_cli (fx : Fix) (a : Cli) (c : Cfg) (h : CfgGood c) : CfgGood (cliApply fx a c) := by
  obtain ⟨h1, h2, h3⟩ := cliApply_keep fx a c
  exact ⟨by rw [h1]; exact h.1, by rw [h2]; exact h.2.1, by rw [h3]; exact h.2.2⟩

theorem cfgGood_loadDisk (fx : Fix) (d : Disk) (h : DiskGood d) : CfgGood (loadDisk fx d) := by
  cases d with
  | missing => exact cfgGood_defaults
  | ok c => exact cfgGood_persist fx c h
  | bad => exact cfgGood_defaults

/-- CfgGood does not read the fullscreen flag. -/
theorem cfgGood_fs {c : Cfg} (h : CfgGood c) (b : Bool) : CfgGood { c with fullscreen := b } := h

theorem cfgGood_launch0 (fx : Fix) (d : Disk) (a : Cli) (h : DiskGood d) :
    CfgGood (cfg0 fx d a) := by
  unfold cfg0; split
  · exact cfgGood_loadDisk fx d h
  · exact cfgGood_cli fx a _ (cfgGood_loadDisk fx d h)

theorem invF_launch (fx : Fix) (d : Disk) (a : Cli) (g : Nat) (l y : Bool) (h : DiskGood d) :
    InvF (launch fx d a g l y) := by
  have h0 := cfgGood_launch0 fx d a h
  have hc : CfgGood (launch fx d a g l y).cfg := by
    simp only [launch]; split
    · exact cfgGood_fs h0 false
    · exact h0
  refine ⟨hc, ?_, ?_, ?_, ?_, ?_⟩
  · simp only [launch]; split
    · exact cfgGood_fs h0 false
    · split
      · trivial
      · exact h
  · intro k i hk; simp [launch, initEd] at hk
  · intro b i hb; simp [launch, initEd] at hb
  · simp [launch]
  · intro c hc; simp [launch] at hc

theorem invF_init : InvF init := invF_launch _ _ _ _ _ _ trivial

/-- InvF reads only cfg, disk, the widgets' edits, the explorer and the core. -/
theorem invF_same {s t : S} (h : InvF s) (h1 : t.cfg = s.cfg) (h2 : t.disk = s.disk)
    (h3 : t.ed.kbEdit = s.ed.kbEdit) (h4 : t.ed.padEdit = s.ed.padEdit) (h5 : t.fe = s.fe)
    (h6 : t.core = s.core) : InvF t := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [h1]; exact h.cfg
  · rw [h2]; exact h.disk
  · rw [h3]; exact h.kbEdit
  · rw [h4]; exact h.padEdit
  · rw [h5]; exact h.fe
  · rw [h6]; exact h.core

theorem invF_save {s : S} (h : InvF s) : InvF (save fixed s) :=
  ⟨h.cfg, h.cfg, h.kbEdit, h.padEdit, h.fe, h.core⟩

theorem invF_applyVolume {s : S} (h : InvF s) : InvF (applyVolume s) := by
  refine ⟨h.cfg, h.disk, h.kbEdit, h.padEdit, h.fe, ?_⟩
  intro c hc
  obtain ⟨c0, h0, rfl⟩ := core_applyVolume s c hc
  exact h.core c0 h0

theorem invF_applyInterp {s : S} (h : InvF s) : InvF (applyInterp s) := by
  refine ⟨h.cfg, h.disk, h.kbEdit, h.padEdit, h.fe, ?_⟩
  intro c hc
  obtain ⟨c0, h0, rfl⟩ := core_applyInterp s c hc
  split
  · exact h.core c0 h0
  · exact h.core c0 h0

theorem invF_applyColor {s : S} (h : InvF s) : InvF (applyColor s) :=
  ⟨h.cfg, h.disk, h.kbEdit, h.padEdit, h.fe, h.core⟩

/-- The gate `boot_settings` ends with, for whatever the command line made
of cfg: something answers BIOS calls, and the intro runs only from an image. -/
theorem gate_ok (b : Cfg) :
    ((b.useHle || !b.biosFile) || b.afterBios || b.biosFile) = true ∧
    (!(b.runBios && b.biosFile) || b.biosFile) = true := by
  cases b.useHle <;> cases b.biosFile <;> cases b.runBios <;> cases b.afterBios <;> simp

theorem invF_loadRom {s : S} (h : InvF s) (f : FileE) (hf : f ≠ .biosBin) :
    InvF (loadRom fixed s f) where
  cfg := ⟨h.cfg.1, h.cfg.2.1, by simp [loadRom, save]; exact hf⟩
  disk := ⟨h.cfg.1, h.cfg.2.1, by simp; exact hf⟩
  kbEdit := h.kbEdit
  padEdit := h.padEdit
  fe := h.fe
  core := by
    intro c hc
    simp only [loadRom, save, Option.some.injEq] at hc
    subst hc
    refine ⟨⟨by cases f <;> simp_all [FileE.kind], hf⟩, ?_⟩
    cases f with
    | gbRom => exact Or.inl rfl
    | _ => exact Or.inr (gate_ok (cliApply fixed s.cli s.cfg))

def FeGood (s : S) : Prop := s.fe.dlg = .rom → s.fe.sel ≠ some .biosBin

theorem invF_mk' {s t : S} (h : InvF s) (h1 : CfgGood t.cfg) (h2 : DiskGood t.disk)
    (h3 : t.ed.kbEdit = s.ed.kbEdit) (h4 : t.ed.padEdit = s.ed.padEdit) (h5 : FeGood t)
    (h6 : t.core = s.core) : InvF t := by
  refine ⟨h1, h2, ?_, ?_, h5, ?_⟩
  · rw [h3]; exact h.kbEdit
  · rw [h4]; exact h.padEdit
  · rw [h6]; exact h.core

theorem invF_ceTop' {s t : S} (h : InvF s) (e : Ed)
    (he1 : ∀ k i, e.kbEdit k = some i → KbOk k = true)
    (he2 : ∀ b i, e.padEdit b = some i → b < 15)
    (ht : t.ed = ceTop fixed s.cfg e) (hc : t.cfg = s.cfg) (hd : t.disk = s.disk)
    (hf : t.fe = s.fe) (hco : t.core = s.core) : InvF t := by
  have key : (ceTop fixed s.cfg e).kbEdit = e.kbEdit ∨ (ceTop fixed s.cfg e).kbEdit = s.cfg.kb := by
    unfold ceTop; dsimp only; split
    · exact Or.inr rfl
    · exact Or.inl rfl
  have key2 : (ceTop fixed s.cfg e).padEdit = e.padEdit ∨
      (ceTop fixed s.cfg e).padEdit = s.cfg.pad := by
    unfold ceTop; dsimp only; split
    · exact Or.inr rfl
    · exact Or.inl rfl
  refine ⟨by rw [hc]; exact h.cfg, by rw [hd]; exact h.disk, ?_, ?_,
    by rw [hf]; exact h.fe, by rw [hco]; exact h.core⟩
  · intro k i hk
    rw [ht] at hk
    rcases key with k' | k'
    · exact he1 k i (by rw [← k']; exact hk)
    · exact h.cfg.1 k i (by rw [← k']; exact hk)
  · intro b i hb
    rw [ht] at hb
    rcases key2 with k' | k'
    · exact he2 b i (by rw [← k']; exact hb)
    · exact h.cfg.2.1 b i (by rw [← k']; exact hb)

theorem invF_ceTop {s : S} (h : InvF s) (e : Ed)
    (he1 : ∀ k i, e.kbEdit k = some i → KbOk k = true)
    (he2 : ∀ b i, e.padEdit b = some i → b < 15) :
    InvF { s with ed := ceTop fixed s.cfg e } := by
  have key : (ceTop fixed s.cfg e).kbEdit = e.kbEdit ∨ (ceTop fixed s.cfg e).kbEdit = s.cfg.kb := by
    unfold ceTop; dsimp only; split
    · exact Or.inr rfl
    · exact Or.inl rfl
  have key2 : (ceTop fixed s.cfg e).padEdit = e.padEdit ∨
      (ceTop fixed s.cfg e).padEdit = s.cfg.pad := by
    unfold ceTop; dsimp only; split
    · exact Or.inr rfl
    · exact Or.inl rfl
  refine ⟨h.cfg, h.disk, ?_, ?_, h.fe, h.core⟩
  · intro k i hk
    rcases key with k' | k'
    · exact he1 k i (by rw [← k']; exact hk)
    · exact h.cfg.1 k i (by rw [← k']; exact hk)
  · intro b i hb
    rcases key2 with k' | k'
    · exact he2 b i (by rw [← k']; exact hb)
    · exact h.cfg.2.1 b i (by rw [← k']; exact hb)

theorem invF_doApply {s : S} (h : InvF s) : InvF (doApply fixed s) := by
  have hc : CfgGood (edStore s.ed s.cfg) := ⟨h.kbEdit, h.padEdit, h.cfg.2.2⟩
  exact { cfg := hc, disk := hc, kbEdit := h.kbEdit, padEdit := h.padEdit, fe := h.fe,
          core := h.core }

theorem invF_factory {s : S} (h : InvF s) : InvF (factoryReset fixed s) := by
  have hf : CfgGood (factoryCfg fixed s.cfg) :=
    ⟨cfgGood_defaults.1, cfgGood_defaults.2.1, h.cfg.2.2⟩
  have h1 : InvF { s with cfg := factoryCfg fixed s.cfg, ed := edLoad (factoryCfg fixed s.cfg) s.ed } :=
    { cfg := hf, disk := h.disk, kbEdit := hf.1, padEdit := hf.2.1, fe := h.fe, core := h.core }
  have h4 := invF_applyInterp (invF_applyVolume (invF_applyColor (invF_doApply h1)))
  unfold factoryReset
  exact { h4 with }

theorem captureKey_good (e : Ed) (k : Key)
    (he : ∀ k i, e.kbEdit k = some i → KbOk k = true) :
    ∀ k' i, (captureKey fixed e k).kbEdit k' = some i → KbOk k' = true := by
  intro k' i hk
  unfold captureKey at hk
  split at hk
  · exact he k' i hk
  · simp only [fixed, Bool.true_and, Bool.not_true, Bool.false_and, Bool.or_false] at hk
    split at hk
    · exact he k' i hk
    · rename_i hno
      simp only at hk
      split at hk
      · rename_i hkk; subst hkk
        simp only [KbOk]
        revert hno; cases k'.reserved <;> simp
      · split at hk
        · cases hk
        · exact he k' i hk

theorem capturePad_good (e : Ed) (b : Nat)
    (he : ∀ b i, e.padEdit b = some i → b < 15) :
    ∀ b' i, (capturePad e b).padEdit b' = some i → b' < 15 := by
  intro b' i hb
  unfold capturePad at hb
  split at hb
  · exact he b' i hb
  · rename_i hlt
    split at hb
    · exact he b' i hb
    · simp only at hb
      split at hb
      · rename_i hbb; subst hbb; omega
      · split at hb
        · cases hb
        · exact he b' i hb

theorem captureKey_padEdit (fx : Fix) (e : Ed) (k : Key) :
    (captureKey fx e k).padEdit = e.padEdit := by
  unfold captureKey; split
  · rfl
  · split <;> rfl

theorem capturePad_kbEdit (e : Ed) (b : Nat) : (capturePad e b).kbEdit = e.kbEdit := by
  unfold capturePad; split
  · rfl
  · split <;> rfl

theorem invF_onKey {s : S} (h : InvF s) (k : Key) (d : Bool) : InvF (onKey fixed s k d) := by
  obtain ⟨b, hb⟩ : ∃ b : Bool,
      (onKey fixed s k d).ed = if b then captureKey fixed s.ed k else s.ed := ⟨_, rfl⟩
  refine ⟨h.cfg, h.disk, ?_, ?_, h.fe, h.core⟩
  · rw [hb]; cases b
    · exact h.kbEdit
    · exact captureKey_good s.ed k h.kbEdit
  · rw [hb]; cases b
    · exact h.padEdit
    · simp only [ite_true]; rw [captureKey_padEdit]; exact h.padEdit

theorem invF_onPad {s : S} (h : InvF s) (b : Nat) (d : Bool) : InvF (onPad fixed s b d) := by
  obtain ⟨c, hc⟩ : ∃ c : Bool,
      (onPad fixed s b d).ed = if c then capturePad s.ed b else s.ed := ⟨_, rfl⟩
  refine ⟨h.cfg, h.disk, ?_, ?_, h.fe, h.core⟩
  · rw [hc]; cases c
    · exact h.kbEdit
    · simp only [ite_true]; rw [capturePad_kbEdit]; exact h.kbEdit
  · rw [hc]; cases c
    · exact h.padEdit
    · exact capturePad_good s.ed b h.padEdit

theorem shown_rom {f : FileE} (h : shown .rom f = true) : f ≠ .biosBin := by
  cases f <;> simp_all [shown]

theorem invF_stepO {s t : S} (h : InvF s) (e : Ev) (he : stepO fixed s e = some t) : InvF t := by
  have same : InvF s → ∀ {t : S}, t.cfg = s.cfg → t.disk = s.disk → t.ed.kbEdit = s.ed.kbEdit →
      t.ed.padEdit = s.ed.padEdit → t.fe = s.fe → t.core = s.core → InvF t :=
    fun h _ h1 h2 h3 h4 h5 h6 => invF_same h h1 h2 h3 h4 h5 h6
  cases e with
  | restart a => simp only [stepO] at he; cases he; exact invF_launch _ _ _ _ _ _ h.disk
  | setSys b => simp only [stepO] at he; cases he; exact invF_same h rfl rfl rfl rfl rfl rfl
  | toggleFs =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_mk' h (cfgGood_fs h.cfg _) h.disk rfl rfl h.fe rfl)
  | corruptFile =>
    simp only [stepO] at he; cases he; exact ⟨h.cfg, trivial, h.kbEdit, h.padEdit, h.fe, h.core⟩
  | renderTop =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_ceTop' h _ h.kbEdit h.padEdit rfl rfl rfl rfl rfl
  | menuSettings =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_ceTop' h { s.ed with isOpen := true } h.kbEdit h.padEdit rfl rfl rfl rfl rfl
  | key k d => simp only [stepO] at he; split at he <;> cases he; exact invF_onKey h k d
  | padBtn b d => simp only [stepO] at he; split at he <;> cases he; exact invF_onPad h b d
  | drop f =>
    simp only [stepO] at he; split at he <;> cases he
    rename_i hc
    exact invF_loadRom h f (by simp at hc; exact hc.2)
  | menuInterp =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_applyInterp (invF_mk' h h.cfg h.disk rfl rfl h.fe rfl))
  | menuColor =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_applyColor (invF_mk' h h.cfg h.disk rfl rfl h.fe rfl))
  | menuVolume v =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_applyVolume (invF_mk' h h.cfg h.disk rfl rfl h.fe rfl))
  | menuRewind =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_mk' h h.cfg h.disk rfl rfl h.fe rfl)
  | menuClearRecent =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_mk' h ⟨h.cfg.1, h.cfg.2.1, by simp⟩ h.disk rfl rfl h.fe rfl)
  | menuOpenRom =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_mk' h h.cfg h.disk rfl rfl (by simp [FeGood, fixed]) rfl
  | menuReset =>
    simp only [stepO] at he; split at he <;> cases he
    split
    · rename_i f hf
      refine invF_loadRom h f ?_
      have hm : s.core.map (·.file) = some f := hf
      cases hc : s.core with
      | none => rw [hc] at hm; cases hm
      | some c => rw [hc] at hm; cases hm; exact (h.core c hc).1.2
    · exact same h rfl rfl rfl rfl rfl rfl
  | kbPresetDefault =>
    simp only [stepO] at he; split at he <;> cases he
    exact ⟨h.cfg, h.disk, cfgGood_defaults.1, h.padEdit, h.fe, h.core⟩
  | biosBrowse =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_mk' h h.cfg h.disk rfl rfl (by simp [FeGood]) rfl
  | apply =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_doApply h
  | ok =>
    simp only [stepO] at he; split at he <;> cases he
    have h' := invF_doApply h
    exact invF_mk' h' h'.cfg h'.disk rfl rfl h'.fe rfl
  | discardApply =>
    simp only [stepO] at he; split at he <;> cases he
    have h' := invF_doApply h
    exact invF_mk' h' h'.cfg h'.disk rfl rfl h'.fe rfl
  | revert =>
    simp only [stepO] at he; split at he <;> cases he
    exact ⟨h.cfg, h.disk, h.cfg.1, h.cfg.2.1, h.fe, h.core⟩
  | resetConfirm =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_factory h
  | feSelect f =>
    simp only [stepO] at he; split at he <;> cases he
    rename_i hc
    refine invF_mk' h h.cfg h.disk rfl rfl ?_ rfl
    intro hd
    simp only [Bool.and_eq_true] at hc
    have := shown_rom (hd ▸ hc.2)
    simpa using this
  | feNavigate =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_save (invF_mk' h h.cfg h.disk rfl rfl (by simp [FeGood]) rfl)
  | feOpen =>
    simp only [stepO] at he; split at he <;> cases he
    split
    · exact same h rfl rfl rfl rfl rfl rfl
    · rename_i f hsel
      split
      · rename_i hd
        refine invF_loadRom (s := { s with fe := { s.fe with dlg := .none } })
          (invF_mk' h h.cfg h.disk rfl rfl (by simp [FeGood]) rfl) f ?_
        intro hb; exact h.fe hd (hb ▸ hsel)
      · exact invF_mk' h h.cfg h.disk rfl rfl (by simp [FeGood]) rfl
  | feCancel =>
    simp only [stepO] at he; split at he <;> cases he
    exact invF_mk' h h.cfg h.disk rfl rfl (by simp [FeGood]) rfl
  | coreFault =>
    simp only [stepO] at he; split at he <;> cases he
    exact ⟨h.cfg, h.disk, h.kbEdit, h.padEdit, h.fe, fun c hc => by cases hc⟩
  | _ =>
    simp only [stepO] at he; split at he <;> cases he
    exact same h rfl rfl rfl rfl rfl rfl

theorem invF_reachable : ∀ s, Reachable fixed s → InvF s :=
  reachable_induct fixed invF_init fun _ _ e h he => invF_stepO h e he

/-- (b), fixed: whatever a user binds, save then load gives it back (the
file round trip is the identity on every reachable cfg). -/
theorem fixed_roundtrip (s : S) (hs : Reachable fixed s) :
    loadDisk fixed (.ok s.cfg) = s.cfg :=
  persist_id_of_named fixed s.cfg (Or.inr rfl) (invF_reachable s hs).cfg.2.1

/-- (c), fixed: with no capture, no ImGui modal and no modifier held, every
bound key reaches the game as its input. -/
theorem fixed_bound_key_reaches_game (s : S) (hs : Reachable fixed s) (k : Key) (i : Inp)
    (hk : s.cfg.kb k = some i) (hw : s.wck = false) (hc : wantsKb fixed s = false)
    (hcore : s.core.isSome = true) : keyRoute fixed s k false = .game i := by
  have hok := (invF_reachable s hs).cfg.1 k i hk
  cases hco : s.core with
  | none => simp [hco] at hcore
  | some c =>
    cases k <;> simp_all [keyRoute, KbOk, Key.reserved]

/-- (a), fixed: every GBA core has something to answer its BIOS calls, and
boots the intro only from a real image. -/
theorem fixed_bios (s : S) (hs : Reachable fixed s) (c : Core) (hc : s.core = some c) :
    c.kind = .gb ∨ ((c.hle || c.afterBios || c.biosFile) = true ∧ (!c.runBios || c.biosFile) = true) :=
  ((invF_reachable s hs).core c hc).2

/-- The explorer, fixed: nothing but a ROM is ever loaded as one. -/
theorem fixed_never_loads_bios_as_rom (s : S) (hs : Reachable fixed s) (c : Core)
    (hc : s.core = some c) : c.kind ≠ .junk :=
  ((invF_reachable s hs).core c hc).1.1

theorem lost_stepO {s t : S} (h : s.lostBad = false) (e : Ev) (he : stepO fixed s e = some t) :
    t.lostBad = false := by
  cases e <;> simp only [stepO] at he <;> (try split at he) <;> (try cases he) <;>
    first
    | exact h
    | (split <;> first | exact h | (split <;> exact h))

/-- (18), fixed: no save ever replaces a config file that does not parse. -/
theorem fixed_never_destroys_bad_file : ∀ s, Reachable fixed s → s.lostBad = false :=
  reachable_induct fixed rfl fun _ _ e h he => lost_stepO h e he

/-- (d), fixed: Reset to Defaults restores every modelled setting (and keeps
the BIOS path and the recents, as its popup says). -/
theorem fixed_reset_is_defaults (c : Cfg) :
    let r := factoryCfg fixed c
    r.kb = defaults.kb ∧ r.pad = defaults.pad ∧ r.useHle = defaults.useHle ∧
    r.afterBios = defaults.afterBios ∧ r.runBios = defaults.runBios ∧
    r.sgb = defaults.sgb ∧ r.volume = defaults.volume ∧
    r.color = defaults.color ∧ r.interp = defaults.interp ∧
    r.rewind = defaults.rewind ∧ r.biosFile = c.biosFile ∧ r.recent = c.recent :=
  ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩

/-- The same statement for the Nim fails exactly on that one. -/
theorem real_reset_keeps (c : Cfg) : (factoryCfg real c).interp = c.interp := rfl

/-! ## The Settings window's X

The Nim dropped the widgets' edits on the X without asking
(`obs_close_discards_edits`). In the Rust (`confirmDiscard`) the X asks
"Discard changes?" when Apply would change the file, and closes at once
otherwise. -/

/-- The edit, then the X: the window stays open behind the modal, the edit
still in the widget. Cancel goes back to it; Discard closes and the next
open shows the saved value; Apply saves it. With nothing edited the X
closes at once. -/
def trEditThenX : List Ev :=
  openSettingsGba ++ iter [.selectTab .video] ++ iter [.setSgb true] ++ iter [.winClose]

theorem regress_close_discards_edits :
    ((run fixed init trEditThenX).map fun s =>
      (s.ed.isOpen, s.ed.discardPopup, s.ed.vSgb, s.cfg.sgb)) = some (true, true, true, false) ∧
    ((run fixed init (trEditThenX ++ iter [.discardCancel])).map fun s =>
      (s.ed.isOpen, s.ed.discardPopup, s.ed.vSgb)) = some (true, false, true) ∧
    ((run fixed init (trEditThenX ++ iter [.discardConfirm] ++ iter [.menuSettings])).map fun s =>
      (s.ed.vSgb, s.cfg.sgb)) = some (false, false) ∧
    ((run fixed init (trEditThenX ++ iter [.discardApply])).map fun s =>
      (s.ed.isOpen, s.cfg.sgb, match s.disk with | .ok c => c.sgb | _ => false)) =
      some (false, true, true) ∧
    ((run fixed init (openSettingsGba ++ iter [.winClose])).map fun s =>
      (s.ed.isOpen, s.ed.discardPopup)) = some (false, false) := by
  decide

/-- While the modal is up nothing else in the window or the menus takes a
click, and a capture the X interrupted is over. -/
theorem fixed_x_ends_capture :
    ((run fixed init (openSettingsGba ++ iter [.kbPresetDefault] ++ iter [.bindKey 0, .winClose])).map
      fun s => (s.ed.discardPopup, s.ed.kbSel, wantsKb fixed s)) = some (true, none, false) ∧
    (run fixed init (trEditThenX ++ [.frame, .endInput, .renderTop, .menuSettings])).isNone := by
  decide

/-- The widget-owned fields of cfg, and what the widgets would write there. -/
def wf (c : Cfg) :=
  (c.kb, c.pad, c.useHle, c.afterBios, c.runBios, c.biosFile, c.sgb)
def wfE (e : Ed) :=
  (e.kbEdit, e.padEdit, e.bMode == 0, e.bMode == 2, e.bRun, e.bFile, e.vSgb)

theorem edStore_eq_iff (e : Ed) (c : Cfg) : edStore e c = c ↔ wfE e = wf c := by
  constructor
  · intro h; rw [← h]; rfl
  · intro h
    cases c
    simp only [wfE, wf, Prod.mk.injEq] at h
    obtain ⟨h1, h2, h3, h4, h5, h6, h7⟩ := h
    simp only [edStore, h1, h2, h3, h4, h5, h6, h7]

/-- No saved file holds both HLE and real-BIOS-then-HLE; edStore never
writes both. -/
def Norm (c : Cfg) : Prop := (c.useHle && c.afterBios) = false

theorem norm_edStore (e : Ed) (c : Cfg) : Norm (edStore e c) := by
  simp only [Norm, edStore]
  cases h : e.bMode == 0 <;> simp_all

theorem wfE_edLoad (c : Cfg) (e : Ed) (h : Norm c) : wfE (edLoad c e) = wf c := by
  simp only [wfE, wf, edLoad, Prod.mk.injEq, true_and]
  simp only [Norm] at h
  cases hu : c.useHle <;> cases ha : c.afterBios <;> simp_all

structure DiscOK (s : S) : Prop where
  norm  : Norm s.cfg
  disk  : ∀ c, s.disk = .ok c → Norm c
  /-- Once loaded (the window open, or closed but not yet drawn closed), a
  widget set with nothing edited holds exactly cfg. -/
  clean : (s.ed.isOpen || s.ed.prevOpen) = true → s.ed.edited = false → wfE s.ed = wf s.cfg

theorem discOK_init : DiscOK init :=
  ⟨rfl, (fun c hc => by cases hc), (fun h => by simp [init, launch, initEd] at h)⟩

theorem norm_persist (c : Cfg) (h : Norm c) : Norm (persist fixed c) := h

theorem discOK_launch (d : Disk) (a : Cli) (g : Nat) (l y : Bool) (hd : ∀ c, d = .ok c → Norm c) :
    DiscOK (launch fixed d a g l y) := by
  have h0 : Norm (cfg0 fixed d a) := by
    show Norm (loadDisk fixed d)
    cases d with
    | missing => rfl
    | ok c => exact norm_persist c (hd c rfl)
    | bad => rfl
  refine ⟨?_, ?_, fun h => by simp [launch, initEd] at h⟩
  · simp only [launch]; split
    · exact h0
    · exact h0
  · intro c hc
    simp only [launch] at hc
    split at hc
    · cases hc; exact h0
    · split at hc
      · cases hc
      · exact hd c hc

theorem discOK_save {s : S} (h : DiscOK s) : DiscOK (save fixed s) :=
  ⟨h.norm, (fun c hc => by cases hc; exact h.norm), h.clean⟩

theorem discOK_doApply {s : S} (h : DiscOK s) : DiscOK (doApply fixed s) :=
  discOK_save ⟨norm_edStore _ _, h.disk, fun _ _ => rfl⟩

/-- The top of render: an open edge loads the widgets from cfg. -/
theorem discOK_ceTop {s t : S} (h : DiscOK s) (e : Ed) (hw : wfE e = wfE s.ed)
    (hed : e.edited = s.ed.edited)
    (hop : e.isOpen = true → e.prevOpen = true → (s.ed.isOpen || s.ed.prevOpen) = true)
    (ht : t.ed = ceTop fixed s.cfg e) (hc : t.cfg = s.cfg) (hd : t.disk = s.disk) : DiscOK t := by
  refine ⟨hc ▸ h.norm, hd ▸ h.disk, ?_⟩
  intro ho he'
  rw [ht] at ho he' ⊢
  rw [hc]
  cases hA : e.isOpen <;> cases hB : e.prevOpen <;>
    simp only [ceTop, hA, hB, Bool.and_true, Bool.and_false, Bool.not_true, Bool.not_false,
      Bool.false_eq_true, ↓reduceIte, Bool.or_self] at ho he' ⊢
  · exact wfE_edLoad s.cfg e h.norm
  · exact hw.trans (h.clean (hop hA hB) (hed ▸ he'))

theorem captureKey_clean (e : Ed) (k : Key) (h : (captureKey fixed e k).edited = false) :
    captureKey fixed e k = e := by
  unfold captureKey at h ⊢
  cases hs : e.kbSel with
  | none => rfl
  | some sel =>
    simp only [hs] at h ⊢
    split
    · rfl
    · rename_i hn; simp [hn] at h

theorem capturePad_clean (e : Ed) (b : Nat) (h : (capturePad e b).edited = false) :
    capturePad e b = e := by
  unfold capturePad at h ⊢
  by_cases hb : b ≥ 15
  · simp [hb]
  · simp only [hb, ↓reduceIte] at h ⊢
    cases hs : e.padSel with
    | none => rfl
    | some sel => simp [hs] at h

theorem discOK_onKey {s : S} (h : DiscOK s) (k : Key) (d : Bool) : DiscOK (onKey fixed s k d) := by
  obtain ⟨b, hb⟩ : ∃ b : Bool,
      (onKey fixed s k d).ed = if b then captureKey fixed s.ed k else s.ed := ⟨_, rfl⟩
  refine ⟨h.norm, h.disk, ?_⟩
  intro ho hed
  rw [hb] at ho hed ⊢
  show _ = wf s.cfg
  cases b
  · exact h.clean ho hed
  · simp only [↓reduceIte] at ho hed ⊢
    have hc := captureKey_clean _ _ hed
    rw [hc] at ho hed ⊢
    exact h.clean ho hed

theorem discOK_onPad {s : S} (h : DiscOK s) (b : Nat) (d : Bool) : DiscOK (onPad fixed s b d) := by
  obtain ⟨c, hb⟩ : ∃ c : Bool,
      (onPad fixed s b d).ed = if c then capturePad s.ed b else s.ed := ⟨_, rfl⟩
  refine ⟨h.norm, h.disk, ?_⟩
  intro ho hed
  rw [hb] at ho hed ⊢
  show _ = wf s.cfg
  cases c
  · exact h.clean ho hed
  · simp only [↓reduceIte] at ho hed ⊢
    have hc := capturePad_clean _ _ hed
    rw [hc] at ho hed ⊢
    exact h.clean ho hed

theorem discOK_factory {s : S} (h : DiscOK s) : DiscOK (factoryReset fixed s) := by
  have h1 := discOK_doApply
    (s := { s with cfg := factoryCfg fixed s.cfg, ed := edLoad (factoryCfg fixed s.cfg) s.ed })
    ⟨rfl, h.disk, fun _ _ => wfE_edLoad _ _ rfl⟩
  exact ⟨h1.norm, h1.disk, h1.clean⟩

/-- Same cfg and disk (up to the widget fields), same widget contents. -/
theorem discOK_same {s t : S} (h : DiscOK s) (h1 : wf t.cfg = wf s.cfg)
    (hn : Norm t.cfg) (h2 : t.disk = s.disk ∨ t.disk = .ok t.cfg) (h3 : wfE t.ed = wfE s.ed)
    (h4 : (t.ed.isOpen || t.ed.prevOpen) = true → (s.ed.isOpen || s.ed.prevOpen) = true)
    (h5 : t.ed.edited = s.ed.edited) : DiscOK t := by
  refine ⟨hn, ?_, ?_⟩
  · intro c hc
    rcases h2 with h2 | h2
    · exact h.disk c (h2 ▸ hc)
    · rw [h2] at hc; cases hc; exact hn
  · intro ho hed
    rw [h3, h1]; exact h.clean (h4 ho) (h5 ▸ hed)

theorem discOK_stepO {s t : S} (h : DiscOK s) (e : Ev) (he : stepO fixed s e = some t) : DiscOK t := by
  cases e with
  | restart a => simp only [stepO] at he; cases he; exact discOK_launch _ _ _ _ _ h.disk
  | corruptFile =>
    simp only [stepO] at he; cases he; exact ⟨h.norm, (fun c hc => by cases hc), h.clean⟩
  | setSys b => simp only [stepO] at he; cases he; exact ⟨h.norm, h.disk, h.clean⟩
  | renderTop =>
    simp only [stepO] at he; split at he <;> cases he
    exact discOK_ceTop h s.ed rfl rfl (fun hA _ => by simp [hA]) rfl rfl rfl
  | menuSettings =>
    simp only [stepO] at he; split at he <;> cases he
    exact discOK_ceTop h { s.ed with isOpen := true } rfl rfl
      (fun _ hB => by simp only [Bool.or_eq_true]; exact Or.inr hB) rfl rfl rfl
  | key k d => simp only [stepO] at he; split at he <;> cases he; exact discOK_onKey h k d
  | padBtn b d => simp only [stepO] at he; split at he <;> cases he; exact discOK_onPad h b d
  | apply => simp only [stepO] at he; split at he <;> cases he; exact discOK_doApply h
  | ok =>
    simp only [stepO] at he; split at he <;> cases he
    have h' := discOK_doApply h
    exact ⟨h'.norm, h'.disk, fun _ _ => rfl⟩
  | discardApply =>
    simp only [stepO] at he; split at he <;> cases he
    have h' := discOK_doApply h
    exact ⟨h'.norm, h'.disk, fun _ _ => rfl⟩
  | discardConfirm =>
    simp only [stepO] at he; split at he <;> cases he
    exact discOK_same h rfl h.norm (Or.inl rfl) rfl (fun ho => by simp at ho; simp [ho]) rfl
  | revert =>
    simp only [stepO] at he; split at he <;> cases he
    exact ⟨h.norm, h.disk, fun _ _ => wfE_edLoad _ _ h.norm⟩
  | resetConfirm => simp only [stepO] at he; split at he <;> cases he; exact discOK_factory h
  | winClose =>
    simp only [stepO] at he; split at he <;> cases he
    rename_i hw
    simp only [inWin, Bool.and_eq_true] at hw
    exact discOK_same h rfl h.norm (Or.inl rfl) rfl (fun _ => by simp [hw.2]) rfl
  | _ =>
    simp only [stepO] at he <;> (try split at he) <;> (try cases he) <;>
    first
    | exact ⟨h.norm, h.disk, h.clean⟩
    | exact discOK_save ⟨h.norm, h.disk, h.clean⟩
    | exact ⟨h.norm, h.disk, fun _ hed => by simp at hed⟩
    | exact discOK_save ⟨h.norm, h.disk, fun _ hed => by simp at hed⟩
    | (split <;> first
        | exact ⟨h.norm, h.disk, h.clean⟩
        | exact discOK_save ⟨h.norm, h.disk, h.clean⟩
        | exact ⟨h.norm, h.disk, fun _ hed => by simp at hed⟩
        | (split <;> first
            | exact ⟨h.norm, h.disk, h.clean⟩
            | exact discOK_save ⟨h.norm, h.disk, h.clean⟩
            | exact ⟨h.norm, h.disk, fun _ hed => by simp at hed⟩))

theorem discOK_reachable : ∀ s, Reachable fixed s → DiscOK s :=
  reachable_induct fixed discOK_init fun _ _ e h he => discOK_stepO h e he

/-- The Rust: the X closes the window only when Apply would change nothing,
so no edit is dropped without the "Discard changes?" answer. -/
theorem fixed_close_drops_nothing (s t : S) (hs : Reachable fixed s)
    (he : stepO fixed s .winClose = some t) (hc : t.ed.isOpen = false) :
    edStore s.ed s.cfg = s.cfg := by
  simp only [stepO] at he
  split at he
  · rename_i hw
    cases he
    simp only [fixed, ite_true] at hc
    simp only [inWin, Bool.and_eq_true] at hw
    rw [edStore_eq_iff]
    exact (discOK_reachable s hs).clean (by simp [hw.2]) hc
  · cases he

/-! ## Fullscreen at start

The Nim at a2e038f82 never saved fullscreen: every start was windowed,
however dingbat quit. In the Rust (`fsRestore`) a start is fullscreen exactly
when the
last run was fullscreen and the platform restores windows: Windows and
Linux always (browsers' F11 and games' display mode come back as left); on
macOS when "Close windows when quitting an application" is off, as AppKit
apps restore a fullscreen window only then. -/

/-- Cmd/Ctrl+F, quit, start again: windowed. -/
theorem bug_fullscreen_forgotten :
    ((run real init (keys [.toggleFs])).map (·.fs)) = some true ∧
    ((run real init (keys [.toggleFs] ++ [.restart {}])).map (·.fs)) = some false := by
  decide

/-- The Rust: back fullscreen; not when the platform closes windows at quit;
and a flag that start did not honour is gone, so turning the macOS switch
off later brings back nothing stale. -/
theorem regress_fullscreen_forgotten :
    ((run fixed init (keys [.toggleFs] ++ [.restart {}])).map (·.fs)) = some true ∧
    ((run fixed init (keys [.toggleFs] ++ [.setSys false, .restart {}])).map (·.fs)) = some false ∧
    ((run fixed init (keys [.toggleFs] ++ [.setSys false, .restart {}, .setSys true, .restart {}])).map
      (·.fs)) = some false ∧
    ((run fixed init (keys [.toggleFs] ++ keys [.toggleFs] ++ [.restart {}])).map (·.fs)) =
      some false := by
  decide

/-- The saved flag and the file follow the window. -/
def FsOK (s : S) : Prop :=
  s.cfg.fullscreen = s.fs ∧ ∀ c, s.disk = .ok c → c.fullscreen = s.fs

theorem fsOK_of {s t : S} (h : FsOK s) (h1 : t.fs = s.fs)
    (h2 : t.cfg.fullscreen = s.cfg.fullscreen) (h3 : t.disk = s.disk ∨ t.disk = .ok t.cfg) :
    FsOK t := by
  refine ⟨by rw [h1, h2]; exact h.1, ?_⟩
  intro c hc
  rcases h3 with h3 | h3
  · rw [h1]; exact h.2 c (h3 ▸ hc)
  · rw [h3] at hc; cases hc; rw [h1, h2]; exact h.1

theorem cfg0_fullscreen {d : Disk} {c : Cfg} (a : Cli) (hd : d = .ok c) :
    (cfg0 fixed d a).fullscreen = c.fullscreen := by
  subst hd; rfl

/-- Whatever the file says, a fixed start leaves cfg, the file and the
window agreeing. -/
theorem fsOK_launch (d : Disk) (a : Cli) (g : Nat) (l y : Bool) :
    FsOK (launch fixed d a g l y) := by
  have hdisk : ∀ c, (if (fixed.moveAside && d.isBad) = true then Disk.missing else d) = .ok c →
      c.fullscreen = (cfg0 fixed d a).fullscreen := by
    intro c hc
    have : d = .ok c := by revert hc; cases d <;> simp [Disk.isBad, fixed]
    exact (cfg0_fullscreen a this).symm
  revert hdisk
  simp only [FsOK, launch]
  generalize cfg0 fixed d a = c0
  cases hb : c0.fullscreen <;> cases y <;> simp [fixed, hb]

theorem fsOK_stepO {s t : S} (h : FsOK s) (e : Ev) (he : stepO fixed s e = some t) : FsOK t := by
  cases e with
  | restart a => simp only [stepO] at he; cases he; exact fsOK_launch _ _ _ _ _
  | corruptFile =>
    simp only [stepO] at he; cases he
    exact ⟨h.1, fun c hc => by cases hc⟩
  | toggleFs =>
    simp only [stepO] at he; split at he <;> cases he
    exact ⟨rfl, fun c hc => by cases hc; rfl⟩
  | _ =>
    simp only [stepO] at he <;> (try split at he) <;> (try cases he) <;>
    first
    | exact fsOK_of h rfl rfl (Or.inl rfl)
    | exact fsOK_of h rfl rfl (Or.inr rfl)
    | (split <;> first
        | exact fsOK_of h rfl rfl (Or.inl rfl)
        | exact fsOK_of h rfl rfl (Or.inr rfl)
        | (split <;> first
            | exact fsOK_of h rfl rfl (Or.inl rfl)
            | exact fsOK_of h rfl rfl (Or.inr rfl)))

theorem fsOK_reachable : ∀ s, Reachable fixed s → FsOK s :=
  reachable_induct fixed ⟨rfl, fun c hc => by cases hc⟩ fun _ _ e h he => fsOK_stepO h e he

/-- The Rust, in general: a quit (or crash) and a start come back fullscreen
exactly when the window was fullscreen and the platform restores windows. -/
theorem fixed_restart_fullscreen (s : S) (hs : Reachable fixed s) (c : Cfg) (hd : s.disk = .ok c)
    (a : Cli) : (step fixed s (.restart a)).fs = (s.fs && s.sysRestore) := by
  have hc := (fsOK_reachable s hs).2 c hd
  show (fixed.fsRestore && (cfg0 fixed s.disk a).fullscreen && s.sysRestore) = (s.fs && s.sysRestore)
  rw [cfg0_fullscreen a hd, hc]; rfl

end DesktopState.Settings
