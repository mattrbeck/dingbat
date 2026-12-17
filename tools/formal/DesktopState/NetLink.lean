-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models rust/crates/dingbat-desktop/src/app_load.rs: load_rom reset_game process_pending_state load_state_slot
-- @models rust/crates/dingbat-desktop/src/app_input.rs: handle_input open_dropped
-- @models rust/crates/dingbat-desktop/src/app_ui.rs: render_imgui
-- @models rust/crates/dingbat-desktop/src/app_fault.rs: caught guard_core core_fault
-- @models rust/crates/dingbat-desktop/src/app_netlink.rs: render_link_window render_netlink_linked render_link_local render_link_network teardown_netlink linked_now establish_netlink link_ready link_cancel_setup link_auto_stop link_mid_frame service_netlink service_link_setup update_link_auto
-- @models rust/crates/dingbat-desktop/src/main.rs: main new on_load
-- @models rust/crates/dingbat-desktop/src/link_tabs.rs: new ask begin
-- @models rust/crates/dingbat-desktop/src/link_cable.rs: init_link_cable close_server close_conn drop_pending cancel_setup begin_connecting auto_start auto_stop start_host start_join auto_listen begin_handshake poll_handshake connect_state connect_timeout start_connect service_setup update_auto teardown parse_host_port start_cli
-- @models rust/crates/dingbat-core/src/gba/netlink.rs: poll_socket advance step_frame_for set_paused_net_link idle_net_link begin_net_link poll_hello abandon close shutdown
-- @models rust/crates/dingbat-core/src/gba/netcore.rs: try_advance handle_msg handle_hello finish_unanswered master_complete remote_sio_driver_detached set_paused mid_frame new_net_core

/-
# The desktop network link cable

Models the desktop app's Link Cable (`rust/crates/dingbat-desktop/src/`) at
879966bdb (2026-12-16). Written in 2026-09 against the Nim frontend at
a2e038f82: `step`, `pstep`, `rstep` and every `bug_*` on them are the record
of that code. The fixed side (`stepF`, `pstepF`, `rstepF`) followed the fix
rounds as shipped; this pass checked it against the Rust and brought it in
line (the tabs, `core_fault`, `service_netlink`, the order inside
`load_rom`).

Checked again against 25fa12b58 (2026-12-16, the Rust cleanup): pure moves
for this machine. `main` reads `--listen`, `--connect` and the rest
through dingbat-util's `Opts` (the same forms: `--k=v`, `--k:v`, the value
as the next word); `parse_host_port` takes its port through dingbat-util's
`parse_int`, which accepts what link_cable.rs's own did (a sign, digits,
`_` after a digit). `load_rom` passes no frozen GB clock to `build_core`;
`load_state_slot` is refused while linked as before, and thaws a GBA clock
only after a load. No state, event or step changed.

879966bdb: the window's tab is `LinkTabs` (link_tabs.rs). `ask` (the
command line's `--listen`, `--connect`, `--link-auto`) sets the tab and a
pick; `begin` passes SetSelected for the picked tab, ends the pick when that
tab draws, and while the pick holds a tab drawn before it (a new bar's
first, Online) no longer changes the tab (`pick`, `drawF`). `stepR` is the
fixed side as it was at 7d69f19a, kept for
`bug_cli_link_cancelled_by_first_draw`. The pending flags are one `Pending`
(`process_pending_state` and `core_fault` as before for this machine).

Checked again against 017af9e56 (2026-12-16): after its loop `main` writes
the saves still pending (`guard_core(app, process_pending_saves)`), after
`teardown_netlink` has sent BYE and finished a torn frame, so a Save the
window queued while parked is written from a whole frame; `on_delete` drops
a queued Save of its slot first. Neither touches the link or this
machine's state (the saves are `SavePersistence`'s). No state, event or
step changed.

| Rust | what the model takes from it |
|---|---|
| main.rs `main` | the CLI, the loop's phases, what runs after the loop |
| main.rs `new` (App) | the window closed on the Online tab |
| main.rs `on_load` | the Save States window's Load: `load_state_slot` |
| app_fault.rs `caught`, `guard_core`, `core_fault` | a core panic closes the game, ends the link with a BYE |
| app_load.rs `load_rom`, `reset_game` | a new game ends the link or pairing first |
| app_load.rs `load_state_slot`, `process_pending_state` | refused while linked |
| app_input.rs `handle_input`, `open_dropped` | Ctrl+R/P/L/Q, rewind key, drop, quit |
| app_ui.rs `render_imgui` | File > Open/Recent/Quick Load/Exit, Emulation > Reset/Pause/Link Cable... |
| app_netlink.rs `render_link_window` and its tabs | the drawn tab; Disconnect; Cancel, Host, Join, the address box |
| app_netlink.rs `update_link_auto` | leaving a tab ends its pairing; auto-pair runs on the Local tab |
| app_netlink.rs `service_link_setup`, `linked_now` | one poll of the pairing; a link drops rewind |
| app_netlink.rs `service_netlink`, `link_mid_frame`, `teardown_netlink` | BYE or loss while paused; states wait mid-frame; BYE, then finish a torn frame |
| app_netlink.rs `establish_netlink` | `--listen` / `--connect`: `start_cli`, window on the Network tab |
| link_cable.rs | sockets: accept, connect (never waits), HELLO polled, cancel, teardown |
| gba/netlink.rs `step_frame_for`, `advance` | a parked frame hands back after `LINK_FRAME_BUDGET_MS`; the stall clock |
| gba/netlink.rs `poll_hello`, `abandon`, `shutdown`, `close` | the handshake; BYE; the 3 s close drain |
| gba/netcore.rs `handle_msg`, `finish_unanswered`, `remote_sio_driver_detached` | BYE and unplugging complete a parked exchange |

The desktop app is one thread. `main`'s `while app.running` loop runs the
same phases in the same order every iteration:

1. emulate, under `caught`: rewind pop (only with `netlink` None), else one
   frame unless paused. A linked GBA frame is
   `netlink.step_frame_for(LINK_FRAME_BUDGET_MS)`: parked on the peer it
   hands back after 8 ms with the frame unfinished; an `Err` ends in
   `teardown_netlink`. Then `service_netlink` (guarded): our pause to the
   peer, while paused an idle pump, and a BYE read ends the link. The model
   folds both into one `emu` event.
2. `process_pending_state` (guarded), skipped while `link_mid_frame`
   (`pendHeld`).
3. `handle_input` (guarded): every queued SDL event.
4. `update_link_auto`, then `service_link_setup` (neither runs the core).
5. present: `render_imgui`. The Link Cable window draws one tab (`draw`),
   then menu clicks and the window's buttons run.
6. After the loop: `link_auto_stop`, `link_cancel_setup`,
   `teardown_netlink` (BYE), online `quitting`, the pending saves
   (`guard_core(app, process_pending_saves)`), `flush_saves`.

So the model is a program counter over those phases. User events are only
accepted where the code receives them (SDL events in phase 3, ImGui clicks in
phase 5); the network and the other process act only where the code touches a
socket (phase 1, phase 4, Disconnect), as the parameter of that phase's event.

## Three parts

* **Part A, one process** (`St`, `step`): the frontend state plus the
  protocol state visible to it. The peer is the environment: every outcome
  it can cause at a socket touch is a constructor of `LinkOut` / `SvcOut` /
  `Hs`. This is where properties (a)-(e) live.
* **Part B, two processes over one socket** (`Pair`, `pstep`): the emulated
  clocks, the bounded lead, a frame parked on the peer, pause, quit and BYE.
* **Part C, the zero-config auto-pair race** (`Race`, `rstep`): two
  instances probing 127.0.0.1:47810 and binding it.

Each part has the a2e038f82 code (`step`, `pstep`, `rstep`) with its
counterexample traces, and the code as it is now (`stepF`, `pstepF`,
`rstepF`) with the broken properties proved for every reachable state.

## Abstractions (and why they do not affect the properties)

* A core is `gba g` / `gb g`, `g` = which `load_rom` call built it, so "the
  core on screen" and "the core `app.netlink` drives" can be compared. The
  home screen is `none`; only `core_fault` returns to it.
* `load_rom`'s refusals (file missing, bad zip, the game lock, a core that
  will not build) come before it touches the link, change nothing here and
  are omitted. Reset (Ctrl+R, the menu) reloads `cur_path`: a fresh core of
  the same kind, modelled as a load of kind `k`. A DS game is not modelled
  (no link; `load_rom` ends the link the same way).
* The connect and probe pacing (`LINK_PROBE_INTERVAL_MS`,
  `LINK_JOIN_GIVE_UP_MS`, wall time) only decides *when* an outcome happens:
  `SvcOut.idle` is a poll with nothing to do; `refused limit ..` says
  whether the give-up point was reached. Port numbers are not modelled.
* The linked frame's protocol (CLOCK/TRANSFER/REPLY, netcore.rs) is the
  outcome of the phase-1 event: nothing new (`frame`), a BYE read
  (`frameBye`), or a `NetLinkError` (EOF, reset, bad data, the stall
  timeout), with whether the core was parked at S+D of an exchange
  (`reply_wait`) when it raised. Part B models the clocks behind that.
* The tabs: `tab` is `app.link_tabs.tab`, the tab showing; `pick` is
  `app.link_tabs.pick`, set by `ask` until the asked-for tab draws;
  `tabShown` is `app.link_tab_shown`, what `update_link_auto` last saw. The
  window draws any tab (`draw t`): ImGui changes it only after a click in
  the frame before, or on a SetSelected, and the model allows every
  sequence. A new tab bar draws its first tab (Online) once before it takes
  a SetSelected (run headless against the vendored ImGui 1.92.4: the picked
  tab from the second frame). At 7d69f19a `render_link_window` set
  `link_tab` to each tab it drew, so Online's draw cleared the pick before
  the picked tab was reached (`stepR`).
* The online link (app_online.rs, online_link.rs) is another machine and is
  taken as never active. With it active, the Local and Network tabs show
  only "Off while linked online" and `update_auto` starts nothing.
* ImGui's skip condition is abstracted to: a menu item needs the menu bar
  (`menu`, set by mouse movement in phase 3) or the home screen; a Link
  Cable button needs the window open on its tab. ImGui always draws while
  the window is open.
* Pending save, frame advance, turbo and fast forward inside Part A: they do
  not touch the link state, and the desktop greys all of them out while
  linked anyway. They cannot desync the link: a frame is bounded by the
  peer's clock whatever the pacing (Part B `lead_bounded`, proved for every
  `ff` setting).
* Freezes (the UI thread blocked on the network) are a ghost `freeze` naming
  the last blocking wait. The one left in the Rust is `NetLink::close`'s
  drain of up to 3 s for the peer's EOF, on every teardown; the model
  records it on Disconnect only (`wDisconnect slow`).
* A core panic in a guarded phase (emulate with `service_netlink`, pending
  states, input) is `fault`: `core_fault` saves the battery, ends any
  pairing and the link (BYE), and drops the core. That is the `desktop`
  build profile, which CI and packaging build; other profiles abort. The
  `unwrap`s in link_cable.rs rest on `setup` naming the socket it holds:
  the listener for `listening` (proved, `serverOwn`), `conn` for
  `connecting` and the pending link for `handshake` (read, not modelled).
  `crashed` is the a2e038f82 code's uncaught exceptions and nil
  dereferences.

## Results

The a2e038f82 code, proved: rewind never runs while linked
(`rewind_gated`); frame advance and fast forward keep the two clocks within
one frame of each other (`lead_bounded`); two auto-pairing instances never
both host and never pair as the same unit (`race_inv`).

The a2e038f82 code, refuted (`bug_*`, Part A):
(a) Reset or a new GBA game while linked leaves the link driving the old,
    hidden core (`bug_reset_while_linked_drives_hidden_core`); a GB game keeps
    a dead link with no way to disconnect (`bug_gb_switch_keeps_dead_link`).
(b) A GB game dropped while the Link Cable window is still pairing crashes the
    process when the peer arrives (`bug_gb_switch_during_setup_crashes`,
    manual-host variant `bug_manual_host_gb_switch_crashes`).
(c) File > Quick Load and the Save States window load into a linked core
    (`bug_menu_quick_load_while_linked`, `bug_slot_load_while_linked`); so does
    Ctrl+L in the iteration the link completes (`bug_ctrl_l_races_link`).
(d) A failed accept leaks the listening socket, which the next auto probe then
    connects to (`bug_accept_error_leaks_listener`).
(e) A peer lost mid-exchange leaves the SIO transfer busy forever
    (`bug_lost_peer_leaves_transfer_busy`); the window keeps saying "Linked as
    ..." (`bug_link_lost_ui_says_linked`); Quit sends no BYE
    (`bug_quit_while_linked_sends_no_bye`).
Also: a failed auto handshake strands "Waiting to pair..."
(`bug_handshake_fail_strands_auto`); auto-pair probes whatever the Join box
last held (`bug_auto_probes_typed_host`); a manual Host keeps listening after
the window is closed (`bug_manual_host_survives_window_close`); a vanished ROM
file or a bad `--connect` port crashes (`bug_rom_file_gone_crashes`,
`bug_cli_bad_port_crashes`).
Part B: pausing freezes the *other* player's whole window, then drops the link
after 30 s (`bug_peer_pause_freezes_other_window`,
`bug_peer_pause_ends_link`); a quit ends the peer's link through the error
path (`bug_quit_ends_peer_link_without_bye`).
Part C: after a session the port stays in TIME_WAIT (31 s measured on macOS)
and nobody can auto-host (`bug_repair_waits_for_time_wait`); the leaked
listener freezes both probers for 30 s (`bug_leaked_listener_freezes_both`).

The Rust (`stepF`, `pstepF`, `rstepF`) keeps every one of those properties
in every reachable state: `safeF_reachable` (Part A's (a)-(e) plus an honest
window, and no crash, a core panic included), `pairF_reachable` (lead kept,
no pause-kill, every end a BYE) with `pairF_responsive` (Quit and Pause work
while waiting on the peer), `raceF_reachable` (the port is held exactly by
the listener, nobody frozen or stranded). `regress_partA`,
`regress_partA_rest`, `regress_peer_pause` and `regress_race` replay the
traces on it. Nothing waits on the network but the 3 s close drain
(`noNetWaitF_reachable`, `regress_net_waits`).

Fixed in 879966bdb: at 7d69f19a `--listen`, `--connect` and `--link-auto`
opened the window asking for the Network or Local tab, but the new tab bar
drew the Online tab, and the next `update_link_auto` took that for the
player leaving the asked-for tab and cancelled the Host, the Join or the
auto-pairing (`bug_cli_link_cancelled_by_first_draw`, on `stepR`). Now no
tab the window draws of its own accord cancels them (`cli_link_kept`,
`cli_auto_kept`, for every run; `regress_cli_link_kept`).

## Found by reading, not modelled

* `new_net_core` turns the core's `wl_cross_events` off when a handshake
  begins and nothing turns it back on: after a link ends, or a handshake
  fails or is cancelled, the same core keeps the narrower idle-loop skip
  until a game is loaded again. Emulation is identical; the cost is host
  time only.
* `teardown_netlink` finishes a torn frame with `run_until_frame`. Reached
  from `render_imgui` (Disconnect, File > Open or Recent, Emulation > Reset
  through `load_rom`) or after the loop, that frame runs outside `caught`:
  a core panic there ends the app instead of closing the game.
* Fixed in 879966bdb: the Save States window's Save (`on_save`) was not
  held back by `link_mid_frame` as `process_pending_state` is, and could
  write a state of a linked core parked inside a frame. It now waits
  (`Pending::slot_save`; `SavePersistence.mid_ok`).
* The Local tab shows nothing of a handshake in progress: `auto` is off
  once a peer answers, so for that moment (up to the 30 s HELLO deadline)
  it reads "Open this tab in another dingbat window to link the two.".
-/
namespace DesktopState.NetLink

set_option linter.unusedVariables false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 8000

/-! ## Part A: one process -/

inductive Kind where
  | gba | gb
  deriving DecidableEq, Repr

/-- `app.emu_kind` with the core object (`app.gba_emu` / `app.gb_emu`). -/
inductive Core where
  | none
  | gba (g : Nat)
  | gb (g : Nat)
  deriving DecidableEq, Repr

def Core.isGba : Core → Bool
  | .gba _ => true
  | _ => false

/-- `app.link.setup` (`LinkSetup`). `handshake` is `lsHandshake`: connected,
    the peer's HELLO polled once per iteration (not in a2e038f82). -/
inductive Setup where
  | none | listening | connecting | handshake
  deriving DecidableEq, Repr

/-- Where `main` is: before the loop (`boot`), the loop's phases, after it
    (`exited`), or dead (`crashed`, the a2e038f82 code only). `draw` is the
    start of `render_imgui`, before any click: the Link Cable window picks
    its tab. -/
inductive Phase where
  | boot | emu | pend | input | svc | draw | ui | exited | crashed
  deriving DecidableEq, Repr

/-- `app.link.status`, by which sentence it holds. `ended` is "Link ended:
    ..."; `cliBad` is "--connect wants HOST:PORT". -/
inductive Status where
  | empty | linked | hsFailed | reachFail | acceptFail | hostFail | ended | cliBad
  deriving DecidableEq, Repr

/-- `app.link.host_buf`: the default "127.0.0.1" or anything typed. -/
inductive Host where
  | localhost | other
  deriving DecidableEq, Repr

/-- `LinkTab`: Online, This computer (`ltLocal`), Over the network. -/
inductive Tab where
  | online | computer | network
  deriving DecidableEq, Repr

/-- Ghost: the last time the UI thread blocked on the network (no events, no
    redraw, the OS "not responding" cursor). All but `closeDrain` are the
    a2e038f82 code's. -/
inductive Freeze where
  | none
  | cliWait      -- --listen / --connect waited before the loop, up to 120 s
  | helloWait    -- the HELLO handshake waited, up to 30 s
  | connectHang  -- a blocking connect() to a host that drops SYNs: ~75 s on macOS
  | stallWait    -- a linked frame parked on the peer, up to 30 s
  | closeDrain   -- `NetLink::close` waits up to 3 s for the peer's EOF
  deriving DecidableEq, Repr

structure St where
  pc        : Phase := .boot
  core      : Core := .none        -- app.emu_kind + app.gba_emu / app.gb_emu
  gen       : Nat := 0             -- ghost: load_rom calls so far (names the next core)
  nl        : Option Nat := none   -- app.netlink; some g = the link drives core g
  setup     : Setup := .none       -- app.link.setup
  auto      : Bool := false        -- app.link.auto
  win       : Bool := false        -- app.link_window
  winPrev   : Bool := false        -- app.link.window_prev (the window showed the Local tab
                                   -- when update_auto last ran)
  server    : Bool := false        -- app.link.server is an open listening socket
  host      : Host := .localhost   -- app.link.host_buf
  status    : Status := .empty     -- app.link.status
  paused    : Bool := false        -- app.paused
  pendLoad  : Bool := false        -- app.pending_load
  rewinding : Bool := false        -- app.rewinding
  running   : Bool := true         -- app.running
  menu      : Bool := false        -- show_menu_bar(): the mouse moved recently
  tab       : Tab := .online       -- app.link_tabs.tab
  pick      : Bool := false        -- app.link_tabs.pick (the Rust at 879966bdb): `tab` was asked
                                   -- for and has not been drawn yet
  tabShown  : Tab := .online       -- app.link_tab_shown
  -- ghosts
  desync    : Bool := false        -- the linked core's state was replaced outside the link protocol
  stuck     : Option Nat := none   -- core g's SIOCNT busy was left set by a teardown mid-exchange
  byeOwed   : Bool := false        -- the process exited holding a live link without sending BYE
  freeze    : Freeze := .none
  deriving DecidableEq, Repr

/-- The HELLO handshake's outcome. -/
inductive Hs where
  | ok        -- the peer's HELLO arrived and was accepted
  | rejected  -- refused (version/system/unit), a BYE, or the peer hung up
  | timeout   -- no HELLO yet (a2e038f82: none within the 30 s it waited)
  | romGone   -- the ROM file can't be read: it moved since it was loaded
  deriving DecidableEq, Repr

/-- What phase 1 reads from a link. -/
inductive LinkOut where
  | frame                                   -- nothing new: a frame, or a pump with nothing in it
  | frameBye                                -- a BYE arrived: `peer_done`
  | lost (parked : Bool) (stalled : Bool)   -- NetLinkError: EOF/reset/bad data, or (stalled) the
                                            -- 30 s stall timeout; parked = reply_wait when it raised
  deriving DecidableEq, Repr

/-- Outcome of one poll of the pairing (`service_link_setup`). -/
inductive SvcOut where
  | idle                                             -- nothing to accept, or no attempt due
  | accept (h : Hs)                                  -- accept ok, handshake h
  | acceptErr                                        -- accept failed
  | connect (h : Hs)                                 -- connect ok, handshake h
  | refused (limit : Bool) (bindOk : Bool) (hung : Bool)
      -- the connect failed; limit = the give-up point was reached (auto: the
      -- third refused probe; Join: 5 s); bindOk = the auto listener's bind
      -- succeeded; hung = the attempt went unanswered
  | hello (h : Hs)
      -- lsHandshake's poll: the peer's HELLO arrived (ok), a refusal or
      -- hang-up (rejected), or its 30 s deadline passed (timeout)
  deriving DecidableEq, Repr

/-- What `main` does before the loop. -/
inductive Boot where
  | none
  | rom (k : Kind)
  | link (k : Kind) (peer : Bool) (h : Hs)   -- --listen PORT / --connect HOST:PORT
  | auto (k : Kind)                          -- --link-auto
  | badPort                                  -- --connect HOST:x
  | cli (k : Kind) (listen : Bool)           -- --listen PORT (listen) / --connect HOST:PORT, with
                                             -- nobody there yet
  deriving DecidableEq, Repr

inductive Ev where
  | boot (b : Boot)
  -- phase 1
  | emu (o : LinkOut)
  | emuSkip                     -- no frame due, or paused, and nothing read
  -- phase 2
  | pend (ok : Bool)            -- ok = load_state_slot(0) would load
  | pendHeld                    -- linked and parked mid-frame: states wait
  -- phases 1-3: a core panic
  | fault
  -- phase 3: SDL events (handle_input)
  | keyPause                    -- Ctrl+P
  | keyQuickLoad                -- Ctrl+L
  | keyRewind (down : Bool)     -- the rewind key
  | keyReset (k : Kind)         -- Ctrl+R
  | drop (k : Kind)             -- a ROM dropped on the window
  | quit                        -- window close, Ctrl+Q
  | mouse (active : Bool)       -- mouse motion / idle: the menu bar shows or hides
  | endInput
  -- phase 4
  | svc (o : SvcOut)
  -- phase 5: the tab drawn, then ImGui clicks (render_imgui)
  | draw (t : Tab)
  | mOpen (k : Kind)            -- File > Open ROM / Recent
  | mReset (k : Kind)           -- Emulation > Reset
  | mQuickLoad                  -- File > Quick Load
  | mSlotLoad (ok : Bool)       -- Save States window > Load
  | mPause                      -- Emulation > Pause
  | mLinkMenu                   -- Emulation > Link Cable...
  | mQuit                       -- File > Exit
  | wClose                      -- the Link Cable window's close box
  | wDisconnect (slow : Bool)   -- Disconnect; slow = the peer is not reading
  | wCancel                     -- Cancel
  | wHost (bindOk : Bool)       -- Host game
  | wJoin                       -- Join game
  | wEditHost (h : Host)        -- the address box
  | endUi
  deriving DecidableEq, Repr

def ready (s : St) : Bool := s.core.isGba   -- link_ready

def menuOk (s : St) : Bool := s.menu || s.core == .none

def Kind.mk : Kind → Nat → Core
  | .gba, g => .gba g
  | .gb, g => .gb g

/-- The GBA a `NetLink` built on this core would drive. -/
def linkOf : Core → Option Nat
  | .gba g => some g
  | _ => none

-- The helpers below are written field by field (each field an `if`), which is
-- the same function as the code's branch-by-branch shape and keeps the proofs
-- about single fields small. The `decide` traces pin the behaviour.

/-- `load_rom`'s core swap: a fresh core; rewind, pause and pending states
    reset. In a2e038f82 nothing link-related. -/
def loadRom (s : St) (k : Kind) : St :=
  { s with core := k.mk s.gen, gen := s.gen + 1, rewinding := false, paused := false,
           pendLoad := false }

/-- a2e038f82 `teardown_netlink`: BYE, close, nil; the status untouched. -/
def teardown (s : St) : St := { s with nl := none }

/-- `cancel_setup` (a2e038f82: closed the listener only from listening, the
    same here as the listener exists only then). -/
def cancelSetup (s : St) : St :=
  { s with server := (if s.setup = .listening then false else s.server), setup := .none }

/-- `auto_stop`: under auto, `cancel_setup`; auto off. -/
def autoStop (s : St) : St :=
  { s with server := (if s.auto = true ∧ s.setup = .listening then false else s.server),
           setup := (if s.auto = true then .none else s.setup), auto := false }

/-- `auto_start`'s guard. -/
def startsAuto (s : St) : Prop :=
  s.core.isGba = true ∧ s.nl = none ∧ s.auto = false ∧ s.setup = .none

instance (s : St) : Decidable (startsAuto s) := by unfold startsAuto; infer_instance

/-- `auto_start`. In a2e038f82 `host_buf` was not reset and the probe
    connected to whatever it held. -/
def autoStart (s : St) : St :=
  { s with auto := (if startsAuto s then true else s.auto),
           setup := (if startsAuto s then .connecting else s.setup),
           status := (if startsAuto s then .empty else s.status) }

/-- a2e038f82 `update_link_auto`: edge-triggered on the window. The open
    edge started auto-pairing when nothing was in progress; the close edge
    stopped only auto. -/
def opens (s : St) : Prop := s.win = true ∧ s.winPrev = false ∧ startsAuto s
def closes (s : St) : Prop := s.win = false ∧ s.winPrev = true ∧ s.auto = true

instance (s : St) : Decidable (opens s) := by unfold opens; infer_instance
instance (s : St) : Decidable (closes s) := by unfold closes; infer_instance

def updateAuto (s : St) : St :=
  { s with auto := (if opens s then true else if closes s then false else s.auto),
           setup := (if opens s then .connecting else if closes s then .none else s.setup),
           server := (if closes s ∧ s.setup = .listening then false else s.server),
           status := (if opens s then .empty else s.status),
           winPrev := s.win }

/-- `app.netlink` drives the loaded core. -/
def linkedHere (s : St) : Prop := s.nl.isSome = true ∧ linkOf s.core = s.nl

instance (s : St) : Decidable (linkedHere s) := by unfold linkedHere; infer_instance

/-- A state load succeeded on the loaded core. -/
def loadState (s : St) : St := { s with desync := (if linkedHere s then true else s.desync) }

/-- a2e038f82 `finish_link`: read the ROM file first (an IOError escaped if
    it was gone), then a blocking handshake on `app.gba_emu`, which was nil
    for a GB core (a nil dereference). Only `NetLinkError` was caught. -/
def finishLink (s : St) (h : Hs) : St :=
  { s with pc := (if s.core.isGba = false ∨ h = .romGone then .crashed else s.pc),
           nl := (if s.core.isGba = true ∧ h = .ok then linkOf s.core else s.nl),
           rewinding := (if s.core.isGba = true ∧ h = .ok then false else s.rewinding),
           status := (if s.core.isGba = true ∧ h = .ok then .linked
                      else if s.core.isGba = true ∧ (h = .rejected ∨ h = .timeout) then .hsFailed
                      else s.status),
           auto := (if s.core.isGba = true ∧ h = .ok then false else s.auto),
           freeze := (if s.core.isGba = true ∧ h = .timeout then .helloWait else s.freeze) }

/-- A connect failure; under auto, at the limit, the auto listener's bind,
    which (a2e038f82) failed while our own listener held the port. -/
def refusedStep (s : St) (limit bindOk hung : Bool) : St :=
  { s with freeze := (if hung = true ∧ s.host = .other then .connectHang else s.freeze),
           server := (if s.auto = true ∧ limit = true ∧ bindOk = true ∧ s.server = false then true
                      else s.server),
           setup := (if s.auto = true ∧ limit = true ∧ bindOk = true ∧ s.server = false then .listening
                     else if s.auto = false ∧ limit = true then .none else s.setup),
           status := (if s.auto = false ∧ limit = true then .reachFail else s.status) }

/-- a2e038f82 `service_link_setup`. Nothing re-checked `link_ready()`. -/
def serviceSetup (s : St) (o : SvcOut) : St :=
  match s.setup, o with
  | .listening, .accept h => finishLink { s with server := false, setup := .none } h
  | .listening, .acceptErr =>
      -- the listener was not closed on either branch
      { s with setup := (if s.auto = true then .connecting else .none),
               status := (if s.auto = true then s.status else .acceptFail) }
  | .connecting, .connect h => finishLink { s with setup := .none } h
  | .connecting, .refused limit bindOk hung => refusedStep s limit bindOk hung
  | _, _ => s

/-- a2e038f82: phase 1 stepped the link only when not paused, a GBA loaded
    and linked. It drove the link's core, whichever that was; a GB core never
    stepped the link. -/
def linkActive (s : St) : Prop := s.paused = false ∧ s.core.isGba = true ∧ s.nl.isSome = true

instance (s : St) : Decidable (linkActive s) := by unfold linkActive; infer_instance

def emuStep (s : St) (o : LinkOut) : St :=
  if linkActive s then
    match o with
    | .frame => s
    | .frameBye => teardown s
    | .lost parked stalled =>
        { s with nl := none,
                 stuck := (if parked = true ∧ linkedHere s then s.nl else s.stuck),
                 freeze := (if stalled = true then .stallWait else s.freeze) }
  else s

/-- a2e038f82 `process_pending_state`. -/
def pendStep (s : St) (ok : Bool) : St :=
  { s with pendLoad := (if s.pendLoad = true ∧ s.core ≠ .none then false else s.pendLoad),
           desync := (if s.pendLoad = true ∧ s.core ≠ .none ∧ ok = true ∧ linkedHere s then true
                      else s.desync) }

/-- `start_host` after the caller's cancel. -/
def hostStart (s : St) (ok : Bool) : St :=
  { s with server := (if ok = true then true else s.server),
           setup := (if ok = true then .listening else s.setup),
           status := (if ok = true then .empty else .hostFail) }

def toEmu (t : St) : St := { t with pc := (if t.pc = .crashed then .crashed else .emu) }
def toDraw (t : St) : St := { t with pc := (if t.pc = .crashed then .crashed else .draw) }

/-- a2e038f82 `main`'s start and `establish_netlink`. -/
def bootStep (s : St) : Boot → St
  | .none => { s with pc := .emu }
  | .rom k => { loadRom s k with pc := .emu }
  | .link .gb _ _ => { loadRom s .gb with pc := .emu }             -- "needs a GBA ROM"
  | .link .gba peer h =>
      -- the window exists but no events are pumped
      if peer = true then toEmu (finishLink { loadRom s .gba with freeze := .cliWait } h)
      else { loadRom s .gba with freeze := .cliWait, pc := .emu }  -- 120 s / 40 tries: single-player
  | .auto k => { loadRom s k with win := (k.mk s.gen).isGba, pc := .emu }
  | .badPort => { s with pc := .crashed }               -- parseInt's ValueError escaped
  | .cli .gb _ => { loadRom s .gb with pc := .emu }
  | .cli .gba _ => { loadRom s .gba with freeze := .cliWait, pc := .emu }   -- 120 s / 40 tries

/-- a2e038f82 phase 5 clicks. -/
def uiStep (s : St) : Ev → St
  | .mOpen k => if menuOk s = true then loadRom s k else s
  | .mReset k => if menuOk s = true then loadRom s k else s
  | .mQuickLoad =>                                                                 -- no link gate
      if menuOk s = true ∧ s.core ≠ .none then { s with pendLoad := true } else s
  | .mSlotLoad ok => if s.core ≠ .none ∧ ok = true then loadState s else s          -- no link gate
  | .mPause => if menuOk s = true then { s with paused := !s.paused } else s
  | .mLinkMenu =>                                                                  -- GBA only
      if menuOk s = true ∧ s.core.isGba = true then { s with win := !s.win } else s
  | .mQuit => if menuOk s = true then { s with running := false } else s
  | .wClose => if s.win = true then { s with win := false } else s
  | .wDisconnect slow =>
      if s.win = true ∧ s.nl.isSome = true then
        { s with nl := none, status := .empty,
                 freeze := (if slow = true then .closeDrain else s.freeze) }
      else s
  | .wCancel =>
      if s.win = true ∧ s.nl = none ∧ ready s = true ∧ s.auto = false ∧ s.setup ≠ .none then
        cancelSetup s
      else s
  | .wHost ok =>
      if s.win = true ∧ s.nl = none ∧ ready s = true then hostStart (cancelSetup (autoStop s)) ok
      else s
  | .wJoin =>
      if s.win = true ∧ s.nl = none ∧ ready s = true then
        { cancelSetup (autoStop s) with setup := .connecting, status := .empty }
      else s
  | .wEditHost h =>
      if s.win = true ∧ s.nl = none ∧ ready s = true then { s with host := h } else s
  | .endUi =>
      -- after the loop nothing touched the link
      if s.running = true then { s with pc := .emu }
      else { s with pc := .exited, byeOwed := s.nl.isSome }
  | _ => s

/-- The a2e038f82 code. It had no tabs (`draw` only moves on) and no
    `pendHeld`; a core panic (`fault`) is not modelled for it. -/
def step (s : St) (e : Ev) : St :=
  match e with
  | .boot b => if s.pc = .boot then bootStep s b else s
  | .emu o => if s.pc = .emu then { emuStep s o with pc := .pend } else s
  | .emuSkip => if s.pc = .emu then { s with pc := .pend } else s
  | .pend ok => if s.pc = .pend then { pendStep s ok with pc := .input } else s
  | .keyPause => if s.pc = .input then { s with paused := !s.paused } else s
  | .keyQuickLoad =>                                                  -- gated when pressed
      if s.pc = .input ∧ s.core ≠ .none ∧ s.nl = none then { s with pendLoad := true } else s
  | .keyRewind d =>
      if s.pc = .input then
        { s with rewinding := (if d = true ∧ s.core ≠ .none ∧ s.nl = none then true else false) }
      else s
  | .keyReset k => if s.pc = .input then loadRom s k else s
  | .drop k => if s.pc = .input then loadRom s k else s
  | .quit => if s.pc = .input then { s with running := false } else s
  | .mouse b => if s.pc = .input then { s with menu := b } else s
  | .endInput => if s.pc = .input then { s with pc := .svc } else s
  | .svc o => if s.pc = .svc then toDraw (serviceSetup (updateAuto s) o) else s
  | .draw _ => if s.pc = .draw then { s with pc := .ui } else s
  | e => if s.pc = .ui then uiStep s e else s

def run (s : St) (es : List Ev) : St := es.foldl step s

def init : St := {}

inductive Reachable : St → Prop where
  | init : Reachable init
  | step {s} (e : Ev) : Reachable s → Reachable (step s e)

/-- One main-loop iteration: phase 1, phase 2, SDL events, phase 4, the tab
    drawn, clicks. -/
def it (emu : Ev) (pendOk : Bool) (inp : List Ev) (o : SvcOut) (ui : List Ev)
    (t : Tab := .computer) : List Ev :=
  [emu, .pend pendOk] ++ inp ++ [.endInput, .svc o, .draw t] ++ ui ++ [.endUi]

/-- A GBA game; the user opens Emulation > Link Cable...; next iteration the
    auto-pair probe of 127.0.0.1:47810 finds the other instance hosting. -/
def tLinked : List Ev :=
  [.boot (.rom .gba)] ++
  it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
  it .emuSkip false [] (.connect .ok) []

theorem linked_ok :
    let s := run init tLinked
    s.nl = some 0 ∧ s.core = .gba 0 ∧ s.status = .linked ∧ s.pc = .emu := by decide

/-- The link drives a core that is not the one on screen. -/
def hiddenLink (s : St) : Bool :=
  match s.nl with
  | some n => s.core != .gba n
  | none => false

/-! ### Proved for the a2e038f82 code -/

/-- Never rewinding while linked. -/
def RG (s : St) : Prop := s.nl.isSome = true → s.rewinding = false

/-- Rewind is gated correctly: it never runs while linked. -/
theorem rewind_gated_step {s : St} (h : RG s) (e : Ev) : RG (step s e) := by
  unfold RG at *
  cases e <;> simp only [step, uiStep, bootStep, serviceSetup, emuStep] <;> (repeat' split) <;>
    simp_all [loadRom, teardown, cancelSetup, autoStop, autoStart, updateAuto, loadState,
      finishLink, refusedStep, pendStep, hostStart, toEmu, toDraw] <;>
    (repeat' split) <;> simp_all

theorem rewind_gated {s : St} (h : Reachable s) : RG s := by
  induction h with
  | init => simp [RG, init]
  | step e _ ih => exact rewind_gated_step ih e

/-- A GBA -> GBA switch while hosting is fine: the peer links to the new game. -/
theorem ok_gba_switch_while_hosting_links_new_game :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] (.refused true true false) [] ++       -- nobody answered: auto hosts
      it .emuSkip false [.drop .gba] (.accept .ok) [])
    s.nl = some 1 ∧ s.core = .gba 1 := by decide

/-! ### Counterexamples (a2e038f82) -/

/-- (a) Ctrl+R while linked: `load_rom` builds core 1, `app.netlink` still
    drives core 0. Core 1 never runs (phase 1 takes the linked branch), so
    the screen freezes on its first frame; keys go to core 1; core 0 keeps
    playing, linked to the peer, and queues its audio on the shared audio
    device, which also paces phase 1. -/
theorem bug_reset_while_linked_drives_hidden_core :
    let s := run init (tLinked ++ it (.emu .frame) false [.keyReset .gba] .idle [] ++
                        it (.emu .frame) false [] .idle [])
    hiddenLink s = true ∧ s.nl = some 0 ∧ s.core = .gba 1 := by decide

/-- (a) Dropping a GB game while linked: the GB core runs, `app.netlink`
    stays set forever (never stepped), no BYE is sent, the peer stalls 30 s.
    Ctrl+L and rewind stay disabled in the GB game, and Emulation > Link
    Cable... was greyed out for GB, so once the window is closed there is no
    Disconnect. -/
theorem bug_gb_switch_keeps_dead_link :
    let s := run init (tLinked ++ it (.emu .frame) false [.drop .gb] .idle [.wClose] ++
                        it (.emu .frame) false [.keyQuickLoad] .idle [.mLinkMenu])
    s.nl = some 0 ∧ s.core = .gb 1 ∧ s.pendLoad = false ∧ s.win = false := by decide

/-- (b) The Link Cable window is pairing (auto-pair fell back to hosting);
    the user drops a .gb ROM and leaves the window open. The listener is
    still polled; the other instance's probe is accepted, and the handshake
    runs on a nil GBA core: crash. -/
theorem bug_gb_switch_during_setup_crashes :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] (.refused true true false) [] ++
      it .emuSkip false [.drop .gb] (.accept .ok) [])
    s.pc = .crashed := by decide

/-- (b) The same with the window closed: a manual Host kept listening. -/
theorem bug_manual_host_gb_switch_crashes :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] .idle [.wHost true, .wClose] ++
      it .emuSkip false [.drop .gb] .idle [] ++
      it .emuSkip false [] (.accept .ok) [])
    s.pc = .crashed := by decide

/-- (c) File > Quick Load was not gated on the link; only Ctrl+L was. -/
theorem bug_menu_quick_load_while_linked :
    let s := run init (tLinked ++ it (.emu .frame) false [] .idle [.mQuickLoad] ++
                        [.emu .frame, .pend true])
    s.desync = true := by decide

/-- (c) The Save States window's Load was not gated either. -/
theorem bug_slot_load_while_linked :
    let s := run init (tLinked ++ it (.emu .frame) false [] .idle [.mSlotLoad true])
    s.desync = true := by decide

/-- (c) Ctrl+L was gated when pressed, not when serviced: pressed in the
    iteration the link completes, it loads into the linked core next
    iteration. Window: one loop iteration (about 1 ms). -/
theorem bug_ctrl_l_races_link :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [.keyQuickLoad] (.connect .ok) [] ++
      [.emu .frame, .pend true])
    s.desync = true := by decide

/-- (d) An accept that raised left the listener open on both branches.
    Under auto-pair the next bind fails on our own listener, and the next
    probe connects to it: nobody accepts, so the handshake blocks the UI
    30 s, fails, and auto-pair is stranded (see below). -/
theorem bug_accept_error_leaks_listener :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] (.refused true true false) [] ++
      it .emuSkip false [] .acceptErr [] ++
      it .emuSkip false [] (.refused true true false) [] ++
      it .emuSkip false [] (.connect .timeout) [])
    s.server = true ∧ s.setup = .none ∧ s.auto = true ∧ s.nl = none ∧
      s.freeze = .helloWait := by decide

/-- A failed handshake under auto-pair left auto set with nothing in
    progress: the window showed "Waiting to pair..." forever, and the open
    edge never re-fired. E.g. two builds with different protocol versions. -/
theorem bug_handshake_fail_strands_auto :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] (.connect .rejected) [] ++
      it .emuSkip false [] .idle [])
    s.auto = true ∧ s.setup = .none ∧ s.nl = none ∧ s.win = true := by decide

/-- (e) A NetLinkError while parked at S+D (`reply_wait`) tore the link down
    with the exchange unfinished: the BYE path completed it as a yanked
    cable, the error path did not, and the no-cable driver never saw the
    completion that already fired. SIOCNT stays busy. -/
theorem bug_lost_peer_leaves_transfer_busy :
    let s := run init (tLinked ++ it (.emu (.lost true false)) false [] .idle [])
    s.stuck = some 0 ∧ s.core = .gba 0 ∧ s.nl = none := by decide

/-- After a lost link the window still said "Linked as guest (unit 1)". -/
theorem bug_link_lost_ui_says_linked :
    let s := run init (tLinked ++ it (.emu (.lost false false)) false [] .idle [])
    s.status = .linked ∧ s.nl = none := by decide

/-- Quit (window close, Ctrl+Q, File > Exit) while linked: the loop ends and
    nothing sent BYE; the OS closes the socket and the peer takes the error
    path (Part B). -/
theorem bug_quit_while_linked_sends_no_bye :
    let s := run init (tLinked ++ it (.emu .frame) false [.quit] .idle [])
    s.pc = .exited ∧ s.byeOwed = true := by decide

/-- Auto-pair probed the Join box, not 127.0.0.1: after a Join to another
    address, reopening the window auto-paired against that address, and a
    host that drops SYNs blocked connect() (~75 s) with the UI frozen. -/
theorem bug_auto_probes_typed_host :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] .idle [.wEditHost .other, .wJoin, .wCancel, .wClose] ++
      it .emuSkip false [] .idle [.mLinkMenu] ++
      it .emuSkip false [] (.refused false false true) [])
    s.auto = true ∧ s.setup = .connecting ∧ s.host = .other ∧ s.freeze = .connectHang := by decide

/-- A manual Host survived closing the window (only auto stopped on close),
    and a peer later linked with the window closed. -/
theorem bug_manual_host_survives_window_close :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] .idle [.wHost true, .wClose] ++
      it .emuSkip false [] .idle [] ++
      it .emuSkip false [] (.accept .ok) [])
    s.nl = some 0 ∧ s.win = false := by decide

/-- The ROM file moved or deleted after loading: reading it for the
    handshake raised IOError, which only a NetLinkError handler surrounded. -/
theorem bug_rom_file_gone_crashes :
    let s := run init ([.boot (.rom .gba)] ++
      it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
      it .emuSkip false [] (.connect .romGone) [])
    s.pc = .crashed := by decide

/-- `--connect host:x`: the port's ValueError escaped. -/
theorem bug_cli_bad_port_crashes : (run init [.boot .badPort]).pc = .crashed := by decide

/-- `--listen` blocked before the loop with the window already open (up to
    120 s + 30 s): no events, no redraw, Quit ignored. -/
theorem cli_link_freezes_window :
    (run init [.boot (.link .gba false .ok)]).freeze = .cliWait := by decide

/-! ### The code as it is (Rust, 7d69f19a)

The fix rounds of 2026-09 and 2026-10, and the tabs that came after, as the
Rust has them:

1. `load_rom`: "Link ended: another game was loaded." over a pairing in
   progress, then `link_auto_stop`, `link_cancel_setup`,
   `teardown_netlink`. A new game, GBA or GB, or a Reset, ends the link and
   any pairing (`loadRomF`).
2. `load_state_slot` refuses while linked, so the pending Quick Load and the
   Save States window's Load do nothing to a linked core; File > Quick Load
   and Ctrl+L are off while linked. `process_pending_state` waits while the
   linked core is parked mid-frame (`pendHeld`).
3. `service_setup`: an accept error closes the listener first.
4. `begin_handshake`: refuses with no GBA core, reads the ROM file with a
   `Result`, and sets `auto` false on every outcome, so the window shows the
   outcome rather than "Waiting to pair...". `service_setup` cancels a
   pairing whose game is no longer a GBA one.
5. `teardown`: `NetLink::shutdown` (BYE, close, the no-cable driver, whose
   detach completes a `reply_wait` round as a BYE does) and "Link ended:
   <why>"; `teardown_netlink` then finishes a torn frame.
6. After the loop: `link_auto_stop`, `link_cancel_setup`, `teardown_netlink`,
   so the peer gets its BYE.
7. The window has three tabs. Auto-pairing runs while the window shows the
   Local tab (`update_auto`, edge-triggered on showing it); leaving a tab
   ends the pairing it started; closing the window ends every pairing.
   Host, Join, Cancel and the address box are the Network tab's, drawn only
   with nothing linked; Host, Join and the box only with nothing pairing.
8. Auto-pair connects to `LINK_AUTO_HOST` = "127.0.0.1", not the Join box.
9. `start_cli`: `parse_host_port` refuses `HOST:x` with a status line.
10. `step_frame_for` hands back to the loop while parked on the peer
    (Part B), so a stall timeout is a teardown but never a freeze.
11. Nothing waits on the network before or in the loop: `--listen` and
    `--connect` are Host and Join begun before the loop with the window open
    (`cliF`); a connect is non-blocking and polled; `begin_handshake` sends
    our HELLO and moves to `lsHandshake`, which `poll_handshake` services
    each iteration until the HELLO, a refusal, or the 30 s deadline
    (`helloF`). Cancel, closing the window or the tab and `load_rom` end it
    with a BYE. The core runs single-player until the HELLO is in.
12. A core panic in a guarded phase is `core_fault` (`coreFaultF`).
-/

/-- `teardown`: "Link ended: ..." when there was a link. -/
def teardownF (s : St) : St :=
  { s with nl := none, status := (if s.nl.isSome = true then .ended else s.status) }

/-- `load_rom`, once the new core is built: the status line over a pairing,
    `link_auto_stop`, `link_cancel_setup`, `teardown_netlink`, the swap. -/
def loadRomF (s : St) (k : Kind) : St :=
  loadRom (teardownF { cancelSetup (autoStop s) with
    status := (if s.nl = none ∧ s.setup ≠ .none then .ended else s.status) }) k

def loadStateF (s : St) : St := if s.nl = none then loadState s else s

/-- `begin_handshake` and, in the same service call, its first
    `poll_handshake`. `h` is that poll: `ok` = the HELLO was already in,
    `rejected` = refused or hung up, `timeout` = not in yet, so the wait goes
    on in `.handshake` (its deadline is a later `hello .timeout`), `romGone` =
    the ROM file can't be read, refused at once. Nothing here waits. -/
def finishLinkF (s : St) (h : Hs) : St :=
  { s with nl := (if s.core.isGba = true ∧ h = .ok then linkOf s.core else s.nl),
           rewinding := (if s.core.isGba = true ∧ h = .ok then false else s.rewinding),
           setup := (if s.core.isGba = true ∧ h = .timeout then .handshake else s.setup),
           status := (if s.core.isGba = true ∧ h = .ok then .linked
                      else if s.core.isGba = true ∧ h = .timeout then .empty else .hsFailed),
           auto := false }

/-- `poll_handshake` in `.handshake`: the link (`linked_now` drops rewind),
    or `hsFailed` with the socket closed. -/
def helloF (s : St) (h : Hs) : St :=
  { s with nl := (if s.core.isGba = true ∧ h = .ok then linkOf s.core else s.nl),
           rewinding := (if s.core.isGba = true ∧ h = .ok then false else s.rewinding),
           setup := .none,
           status := (if s.core.isGba = true ∧ h = .ok then .linked else .hsFailed) }

/-- `establish_netlink` / `start_cli`: `--listen` is Host, `--connect` Join,
    begun before the loop with the Link Cable window open and asked to show
    the Network tab (`link_tabs.ask(ltNetwork)`). The peer, its connect and
    its handshake are later phase-4 events. (A refused bind leaves only a
    status line, as `wHost false` does.) -/
def cliF (s : St) (listen : Bool) : St :=
  { loadRom s .gba with pc := .emu, win := true, tab := .network, pick := true, status := .empty,
                        setup := (if listen = true then .listening else .connecting),
                        server := listen }

/-- `update_auto(window = w)`: the edge onto the Local tab starts
    auto-pairing when nothing is in progress; off it, auto stops and any
    pairing ends. -/
def updAuto (s : St) (w : Bool) : St :=
  if w = true then
    (if s.winPrev = false then { autoStart s with winPrev := true } else s)
  else { cancelSetup (autoStop s) with winPrev := false }

/-- `update_link_auto`'s "leaving a tab": the Local tab stops auto-pairing,
    the Network tab cancels its Host or Join. -/
def leaveTab (s : St) : St :=
  match s.tabShown with
  | .computer => updAuto s false
  | .network => cancelSetup s
  | .online => s

/-- The rest of `update_link_auto`, after leaving a tab: the tab seen; off
    the Network tab, `update_auto`. -/
def tabsAfter (s s1 : St) : St :=
  if s.win = true ∧ s.tab = .network then { s1 with tabShown := s.tab }
  else updAuto { s1 with tabShown := s.tab } (s.win && s.tab == .computer)

/-- `update_link_auto`. -/
def updateLinkAutoF (s : St) : St :=
  tabsAfter s (if s.win = true ∧ s.nl = none ∧ s.tab ≠ s.tabShown then leaveTab s else s)

/-- A connect never blocks (`start_connect`, `connect_state`); an unanswered
    one is abandoned like a refused one. -/
def refusedStepF (s : St) (limit bindOk hung : Bool) : St :=
  { refusedStep s limit bindOk hung with freeze := s.freeze }

/-- `service_link_setup` / `service_setup`. -/
def serviceSetupF (s : St) (o : SvcOut) : St :=
  if s.nl.isSome = true then s
  else if s.core.isGba = false then
    (if s.setup ≠ .none then cancelSetup (autoStop s) else s)   -- the pairing outlived its game
  else
    match s.setup, o with
    | .listening, .accept h => finishLinkF { s with server := false, setup := .none } h
    | .listening, .acceptErr =>
        { s with server := false, setup := (if s.auto = true then .connecting else .none),
                 status := (if s.auto = true then s.status else .acceptFail) }
    | .connecting, .connect h => finishLinkF { s with setup := .none } h
    | .connecting, .refused limit bindOk hung => refusedStepF s limit bindOk hung
    | .handshake, .hello h => helloF s h
    | _, _ => s

/-- Phase 1 with a link: the frame (`step_frame_for`), then
    `service_netlink`, which also reads the socket while paused. A loss or a
    BYE ends the link through `teardown_netlink`. -/
def emuStepF (s : St) (o : LinkOut) : St :=
  if s.nl.isSome = true then
    match o with
    | .frame => s
    | .frameBye => teardownF s
    | .lost _ _ => teardownF s
  else s

/-- `process_pending_state`: `load_state_slot` refuses while linked, so the
    pending load is consumed and, linked, does nothing. -/
def pendStepF (s : St) (ok : Bool) : St :=
  if s.pendLoad = true ∧ s.core ≠ .none then
    (if ok = true then loadStateF { s with pendLoad := false } else { s with pendLoad := false })
  else s

/-- `core_fault`: `link_auto_stop`, `link_cancel_setup`, `teardown` ("Link
    ended: the game stopped"), the core dropped, pause, pending states and
    rewind cleared. The window stays as it was. -/
def coreFaultF (s : St) : St :=
  { teardownF (cancelSetup (autoStop s)) with
      core := .none, paused := false, pendLoad := false, rewinding := false }

def bootStepF (s : St) : Boot → St
  | .none => { s with pc := .emu }
  | .rom k => { loadRom s k with pc := .emu }
  | .link .gb _ _ => { loadRom s .gb with pc := .emu }            -- start_cli: "needs a GBA ROM"
  | .link .gba _ _ => cliF s true
  | .auto k =>
      { loadRom s k with win := (k.mk s.gen).isGba,
                         tab := (if (k.mk s.gen).isGba = true then .computer else s.tab),
                         pick := (if (k.mk s.gen).isGba = true then true else s.pick),
                         pc := .emu }
  | .badPort =>
      { loadRom s .gba with pc := .emu, win := true, tab := .network, pick := true,
                            status := .cliBad }
  | .cli .gb _ => { loadRom s .gb with pc := .emu }
  | .cli .gba listen => cliF s listen

/-- Phase 5 clicks (`render_imgui`, `render_link_window`). -/
def uiStepF (s : St) : Ev → St
  | .mOpen k => if menuOk s = true then loadRomF s k else s
  | .mReset k => if menuOk s = true then loadRomF s k else s
  | .mQuickLoad =>
      if menuOk s = true ∧ s.core ≠ .none ∧ s.nl = none then { s with pendLoad := true } else s
  | .mSlotLoad ok => if s.core ≠ .none ∧ ok = true then loadStateF s else s
  | .mPause => if menuOk s = true then { s with paused := !s.paused } else s
  | .mLinkMenu =>                                                    -- GB or GBA (the Online tab)
      if menuOk s = true ∧ s.core ≠ .none then { s with win := !s.win } else s
  | .mQuit => if menuOk s = true then { s with running := false } else s
  | .wClose => if s.win = true then { s with win := false } else s
  | .wDisconnect slow =>                                             -- render_netlink_linked
      if s.win = true ∧ s.tab ≠ .online ∧ s.nl.isSome = true then
        { teardownF s with status := .empty,
                           freeze := (if slow = true then .closeDrain else s.freeze) }
      else s
  | .wCancel =>
      if s.win = true ∧ s.tab = .network ∧ s.nl = none ∧ ready s = true ∧ s.setup ≠ .none then
        cancelSetup s
      else s
  | .wHost ok =>
      if s.win = true ∧ s.tab = .network ∧ s.nl = none ∧ ready s = true ∧ s.setup = .none then
        hostStart (cancelSetup s) ok
      else s
  | .wJoin =>
      if s.win = true ∧ s.tab = .network ∧ s.nl = none ∧ ready s = true ∧ s.setup = .none then
        { cancelSetup s with setup := .connecting, status := .empty }
      else s
  | .wEditHost h =>
      if s.win = true ∧ s.tab = .network ∧ s.nl = none ∧ ready s = true ∧ s.setup = .none then
        { s with host := h }
      else s
  | .endUi =>
      if s.running = true then { s with pc := .emu }
      else { teardownF (cancelSetup (autoStop s)) with pc := .exited }
  | _ => s

/-- The window draws tab `t` (`render_link_window`; nothing while it is
    closed). The Rust (`LinkTabs::begin`): drawing the tab asked for ends
    the pick; another tab drawn while the pick holds (a new bar's first tab)
    leaves `tab` as asked; with no pick, `tab` is the tab drawn. `old`: the
    Rust at 7d69f19a, where `render_link_window` set `link_tab` to every tab
    it drew. -/
def drawF (old : Bool) (s : St) (t : Tab) : St :=
  if s.win = false then s
  else if old = true then { s with tab := t }
  else if t = s.tab then { s with pick := false }
  else if s.pick = true then s
  else { s with tab := t }

/-- `old = false` is the Rust; `old = true` is it at 7d69f19a (`drawF`). -/
def stepFX (old : Bool) (s : St) (e : Ev) : St :=
  match e with
  | .boot b => if s.pc = .boot then bootStepF s b else s
  | .emu o => if s.pc = .emu then { emuStepF s o with pc := .pend } else s
  | .emuSkip => if s.pc = .emu then { s with pc := .pend } else s
  | .pend ok => if s.pc = .pend then { pendStepF s ok with pc := .input } else s
  | .pendHeld => if s.pc = .pend ∧ s.nl.isSome = true then { s with pc := .input } else s
  | .fault =>
      if s.core = .none then s
      else if s.pc = .emu then { coreFaultF s with pc := .pend }
      else if s.pc = .pend then { coreFaultF s with pc := .input }
      else if s.pc = .input then { coreFaultF s with pc := .svc }
      else s
  | .keyPause => if s.pc = .input then { s with paused := !s.paused } else s
  | .keyQuickLoad =>
      if s.pc = .input ∧ s.core ≠ .none ∧ s.nl = none then { s with pendLoad := true } else s
  | .keyRewind d =>
      if s.pc = .input then
        { s with rewinding := (if d = true ∧ s.core ≠ .none ∧ s.nl = none then true else false) }
      else s
  | .keyReset k => if s.pc = .input then loadRomF s k else s
  | .drop k => if s.pc = .input then loadRomF s k else s
  | .quit => if s.pc = .input then { s with running := false } else s
  | .mouse b => if s.pc = .input then { s with menu := b } else s
  | .endInput => if s.pc = .input then { s with pc := .svc } else s
  | .svc o => if s.pc = .svc then { serviceSetupF (updateLinkAutoF s) o with pc := .draw } else s
  | .draw t => if s.pc = .draw then { drawF old s t with pc := .ui } else s
  | e => if s.pc = .ui then uiStepF s e else s

/-- The Rust. -/
def stepF : St → Ev → St := stepFX false
/-- The Rust at 7d69f19a (through 25fa12b58): the tabs as they were. -/
def stepR : St → Ev → St := stepFX true

def runF (s : St) (es : List Ev) : St := es.foldl stepF s
def runR (s : St) (es : List Ev) : St := es.foldl stepR s

inductive ReachableF : St → Prop where
  | init : ReachableF init
  | step {s} (e : Ev) : ReachableF s → ReachableF (stepF s e)

/-- (a)-(e), plus the window telling the truth. -/
structure Inv (s : St) : Prop where
  onScreen   : ∀ n, s.nl = some n → s.core = .gba n                 -- (a)
  setupGba   : s.setup ≠ .none → s.core.isGba = true                -- (b)
  noDesync   : s.desync = false                                     -- (c)
  serverOwn  : s.server = true ↔ s.setup = .listening               -- (d)
  noStuck    : s.stuck = none                                       -- (e)
  statusTrue : s.status = .linked → s.nl.isSome = true              -- "Linked as ..." is true
  -- "Waiting for another window..." is true: auto-pairing has something in
  -- progress, except between a Network-tab Cancel in the first frame that tab
  -- shows and the next update_link_auto, which ends auto (the Local tab is
  -- not showing meanwhile; with `autoShown`, `tab ≠ tabShown` means that).
  autoLive   : s.auto = true → s.setup ≠ .none ∨ s.tab ≠ s.tabShown
  byeSent    : s.byeOwed = false                                    -- the peer always gets a BYE
  noRewind   : s.nl.isSome = true → s.rewinding = false
  hsNotAuto  : s.setup = .handshake → s.auto = false               -- auto is over once a peer answers
  autoShown  : s.auto = true → s.tabShown = .computer                 -- auto-pairing is the Local tab's
  linkedNoAuto : s.nl.isSome = true → s.auto = false

structure Safe (s : St) : Prop where
  inv        : Inv s
  noCrash    : s.pc ≠ .crashed
  exitClean  : s.pc = .exited → s.nl = none ∧ s.server = false      -- (d) at exit
  bootClean  : s.pc = .boot → s.nl = none ∧ s.setup = .none ∧ s.server = false ∧ s.auto = false
  drawSynced : s.pc = .draw → s.tab = s.tabShown                    -- update_link_auto just ran

@[simp] theorem linkOf_eq_some {c : Core} {n : Nat} : linkOf c = some n ↔ c = .gba n := by
  cases c <;> simp [linkOf]

@[simp] theorem isSome_linkOf {c : Core} : (linkOf c).isSome = c.isGba := by
  cases c <;> rfl

@[simp] theorem Kind.mk_ne_none {k : Kind} {g : Nat} : k.mk g ≠ .none := by
  cases k <;> simp [Kind.mk]

theorem Inv.congr {s t : St} (h : Inv s) (h1 : t.nl = s.nl) (h2 : t.core = s.core)
    (h3 : t.setup = s.setup) (h4 : t.desync = s.desync) (h5 : t.server = s.server)
    (h6 : t.stuck = s.stuck) (h7 : t.status = s.status) (h8 : t.auto = s.auto)
    (h9 : t.byeOwed = s.byeOwed) (h10 : t.rewinding = s.rewinding) (h11 : t.tab = s.tab)
    (h12 : t.tabShown = s.tabShown) : Inv t := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp_all

/-- Fields the invariant does not read. -/
theorem Inv.frame {s t : St} (h : Inv s)
    (e : t = { s with pc := t.pc, paused := t.paused, pendLoad := t.pendLoad, running := t.running,
                      menu := t.menu, win := t.win, winPrev := t.winPrev, host := t.host,
                      freeze := t.freeze, gen := t.gen, pick := t.pick }) : Inv t := by
  rw [e]; exact h.congr rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl

theorem Inv.withStatus {s : St} (h : Inv s) (st : Status) (hst : st ≠ .linked) :
    Inv { s with status := st } := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp_all

theorem inv_teardownF {s : St} (h : Inv s) : Inv (teardownF s) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [teardownF] <;> (repeat' split) <;> simp_all

theorem inv_autoStop {s : St} (h : Inv s) : Inv (autoStop s) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [autoStop] <;> (repeat' split) <;> simp_all

theorem inv_cancel {s : St} (h : Inv s) (ha : s.auto = false ∨ s.tab ≠ s.tabShown) :
    Inv (cancelSetup s) := by
  have hb : s.auto = true → s.tab ≠ s.tabShown := fun hx => by
    rcases ha with ha | ha
    · simp_all
    · exact ha
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [cancelSetup] <;> (repeat' split) <;> simp_all

theorem cancel_autoStop_clean (s : St) (h : Inv s) :
    (cancelSetup (autoStop s)).setup = .none ∧ (cancelSetup (autoStop s)).server = false ∧
    (cancelSetup (autoStop s)).auto = false ∧ (cancelSetup (autoStop s)).nl = s.nl ∧
    (cancelSetup (autoStop s)).core = s.core ∧ (cancelSetup (autoStop s)).pc = s.pc := by
  have := h.serverOwn
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩ <;> simp only [cancelSetup, autoStop] <;> (repeat' split) <;>
    simp_all

theorem inv_cancel_autoStop {s : St} (h : Inv s) : Inv (cancelSetup (autoStop s)) :=
  inv_cancel (inv_autoStop h) (by simp [autoStop])

theorem inv_loadRom {s : St} (h : Inv s) (hn : s.nl = none) (hs : s.setup = .none) (k : Kind) :
    Inv (loadRom s k) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp_all [loadRom]

/-- Every pairing and link ended, the status not "Linked". -/
theorem inv_ended {s : St} (h : Inv s) :
    Inv (teardownF (cancelSetup (autoStop s))) ∧
    (teardownF (cancelSetup (autoStop s))).nl = none ∧
    (teardownF (cancelSetup (autoStop s))).setup = .none ∧
    (teardownF (cancelSetup (autoStop s))).server = false := by
  have hc := cancel_autoStop_clean s h
  exact ⟨inv_teardownF (inv_cancel_autoStop h), rfl, hc.1, hc.2.1⟩

theorem inv_loadRomF {s : St} (h : Inv s) (k : Kind) : Inv (loadRomF s k) := by
  have hc := cancel_autoStop_clean s h
  have hi := inv_cancel_autoStop h
  have hw : Inv { cancelSetup (autoStop s) with
      status := (if s.nl = none ∧ s.setup ≠ .none then .ended else s.status) } := by
    split
    · exact hi.withStatus .ended (by simp)
    · exact hi.congr rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl
  exact inv_loadRom (inv_teardownF hw) rfl hc.1 k

theorem loadRomF_pc (s : St) (k : Kind) : (loadRomF s k).pc = s.pc := by
  simp [loadRomF, loadRom, cancelSetup, autoStop, teardownF]

theorem inv_retab {t : St} (h : Inv t) (ha : t.auto = false) (x : Tab) :
    Inv { t with tabShown := x } := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp_all

theorem inv_stop_retab {t : St} (h : Inv t) (x : Tab) :
    Inv { cancelSetup (autoStop { t with tabShown := x }) with winPrev := false } := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [cancelSetup, autoStop] <;> (repeat' split) <;> simp_all

/-- Leaving a tab ends auto-pairing: only the Local tab has it. -/
theorem inv_leaveTab {s : St} (h : Inv s) :
    Inv (leaveTab s) ∧ (leaveTab s).auto = false ∧ (leaveTab s).tab = s.tab := by
  have hs := h.autoShown
  unfold leaveTab
  split
  · exact ⟨(inv_cancel_autoStop h).frame rfl, by simp [updAuto, cancelSetup, autoStop],
      by simp [updAuto, cancelSetup, autoStop]⟩
  · have ha : s.auto = false := by
      cases hx : s.auto
      · rfl
      · have := hs hx; simp_all
    exact ⟨inv_cancel h (Or.inl ha), by simp [cancelSetup, ha], rfl⟩
  · have ha : s.auto = false := by
      cases hx : s.auto
      · rfl
      · have := hs hx; simp_all
    exact ⟨h, ha, rfl⟩

/-- `update_auto` on the edge onto the Local tab. -/
theorem inv_updAuto_true {t : St} (h : Inv t) (hs : t.tabShown = .computer)
    (hl : t.auto = true → t.setup ≠ .none) :
    Inv (updAuto t true) ∧ ((updAuto t true).auto = true → (updAuto t true).setup ≠ .none) := by
  unfold updAuto
  simp only [ite_true]
  split
  · by_cases hst : startsAuto t
    · have e : ({ autoStart t with winPrev := true } : St) =
          { t with auto := true, setup := .connecting, status := .empty, winPrev := true } := by
        simp [autoStart, hst]
      rw [e]
      obtain ⟨hg, hn, ha, hsu⟩ := hst
      obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
      refine ⟨?_, by simp⟩
      constructor <;> simp_all
    · have e : ({ autoStart t with winPrev := true } : St) = { t with winPrev := true } := by
        simp [autoStart, hst]
      rw [e]
      exact ⟨h.frame rfl, hl⟩
  · exact ⟨h, hl⟩

theorem inv_tabsAfter {s s1 : St} (i1 : Inv s1) (t1 : s1.tab = s.tab)
    (a1 : s.win = true → s1.auto = true → s1.setup ≠ .none ∧ s.tab = .computer) :
    Inv (tabsAfter s s1) ∧ ((tabsAfter s s1).auto = true → (tabsAfter s s1).setup ≠ .none) := by
  unfold tabsAfter
  split
  · rename_i hc
    have ha : s1.auto = false := by
      cases hx : s1.auto
      · rfl
      · have := (a1 hc.1 hx).2; rw [hc.2] at this; cases this
    exact ⟨inv_retab i1 ha s.tab, by simp [ha]⟩
  · cases hw : (s.win && s.tab == .computer)
    · exact ⟨inv_stop_retab i1 s.tab, by simp [updAuto, cancelSetup, autoStop]⟩
    · have hw' : s.win = true ∧ s.tab = .computer := by simpa using hw
      have i2 : Inv { s1 with tabShown := s.tab } := by
        have l1 := a1 hw'.1
        obtain ⟨b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12⟩ := i1
        constructor <;> simp_all
      exact inv_updAuto_true i2 (by simp [hw'.2]) (fun ha => (a1 hw'.1 ha).1)

/-- `update_link_auto` keeps `Inv`, and afterwards auto-pairing always has
    something in progress. -/
theorem inv_updateLinkAutoF {s : St} (h : Inv s) :
    Inv (updateLinkAutoF s) ∧
      ((updateLinkAutoF s).auto = true → (updateLinkAutoF s).setup ≠ .none) := by
  obtain ⟨hL, hLa, hLt⟩ := inv_leaveTab h
  unfold updateLinkAutoF
  split
  · exact inv_tabsAfter hL hLt (fun _ ha => by simp_all)
  · rename_i hc
    refine inv_tabsAfter h rfl (fun hw ha => ?_)
    have hn := h.linkedNoAuto
    have hs := h.autoShown ha
    have hv := h.autoLive ha
    cases hnl : s.nl with
    | some _ => simp_all
    | none =>
      have he : s.tab = s.tabShown := by
        apply Classical.byContradiction
        intro hne
        exact hc ⟨hw, hnl, hne⟩
      rw [← he] at hs hv
      exact ⟨by simpa using hv, hs⟩

theorem updAuto_tabs (t : St) (w : Bool) :
    (updAuto t w).tab = t.tab ∧ (updAuto t w).tabShown = t.tabShown := by
  unfold updAuto
  split
  · split <;> exact ⟨rfl, rfl⟩
  · exact ⟨rfl, rfl⟩

theorem updateLinkAutoF_tabs (s : St) :
    (updateLinkAutoF s).tab = s.tab ∧ (updateLinkAutoF s).tabShown = s.tab := by
  have h1 : (if s.win = true ∧ s.nl = none ∧ s.tab ≠ s.tabShown then leaveTab s else s).tab =
      s.tab := by
    split
    · unfold leaveTab
      split
      · exact (updAuto_tabs s false).1
      · rfl
      · rfl
    · rfl
  unfold updateLinkAutoF tabsAfter
  split
  · exact ⟨h1, rfl⟩
  · exact ⟨(updAuto_tabs _ _).1.trans h1, (updAuto_tabs _ _).2⟩

theorem serviceSetupF_tabs (s : St) (o : SvcOut) :
    (serviceSetupF s o).tab = s.tab ∧ (serviceSetupF s o).tabShown = s.tabShown := by
  simp only [serviceSetupF, finishLinkF, helloF, refusedStepF, refusedStep, cancelSetup, autoStop] <;>
    (repeat' split) <;> simp_all

theorem inv_finishLinkF_accept {s : St} (h : Inv s) (hh : Hs) :
    Inv (finishLinkF { s with server := false, setup := .none } hh) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [finishLinkF] <;> (repeat' split) <;> simp_all

theorem inv_helloF {s : St} (h : Inv s) (hs : s.setup = .handshake) (hh : Hs) :
    Inv (helloF s hh) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [helloF] <;> (repeat' split) <;> simp_all

/-- One poll of the pairing keeps `Inv`, given (as after `update_link_auto`)
    that auto-pairing has something in progress, and keeps that too. -/
theorem inv_serviceSetupF {s : St} (h : Inv s) (hl : s.auto = true → s.setup ≠ .none)
    (o : SvcOut) : Inv (serviceSetupF s o) ∧
      ((serviceSetupF s o).auto = true → (serviceSetupF s o).setup ≠ .none) := by
  unfold serviceSetupF
  split
  · exact ⟨h, hl⟩
  split
  · split
    · exact ⟨inv_cancel_autoStop h, by simp [cancelSetup, autoStop]⟩
    · exact ⟨h, hl⟩
  split
  · exact ⟨inv_finishLinkF_accept h _, by simp [finishLinkF]⟩
  · refine ⟨?_, ?_⟩
    · obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
      constructor <;> (repeat' split) <;> simp_all
    · (repeat' split) <;> simp_all
  · have e : ({ s with setup := .none } : St) = { s with server := false, setup := .none } := by
      have := h.serverOwn; cases s; simp_all
    rw [e]; exact ⟨inv_finishLinkF_accept h _, by simp [finishLinkF]⟩
  · refine ⟨?_, ?_⟩
    · obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
      constructor <;> simp only [refusedStepF, refusedStep] <;> (repeat' split) <;> simp_all
    · simp only [refusedStepF, refusedStep] <;> (repeat' split) <;> simp_all
  · exact ⟨inv_helloF h (by assumption) _, by have := h.hsNotAuto; simp_all [helloF]⟩
  · exact ⟨h, hl⟩

theorem inv_emuStepF {s : St} (h : Inv s) (o : LinkOut) : Inv (emuStepF s o) := by
  unfold emuStepF
  split
  · split
    · exact h
    · exact inv_teardownF h
    · exact inv_teardownF h
  · exact h

theorem inv_loadStateF {s : St} (h : Inv s) : Inv (loadStateF s) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [loadStateF, loadState] <;> (repeat' split) <;> simp_all [linkedHere]

theorem inv_pendStepF {s : St} (h : Inv s) (ok : Bool) : Inv (pendStepF s ok) := by
  unfold pendStepF
  split
  · split
    · exact inv_loadStateF (h.frame rfl)
    · exact h.frame rfl
  · exact h

theorem loadStateF_pc (s : St) : (loadStateF s).pc = s.pc := by
  unfold loadStateF; split <;> rfl

theorem inv_coreFaultF {s : St} (h : Inv s) : Inv (coreFaultF s) := by
  have he := inv_ended h
  obtain ⟨⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩, hn, hs, hv⟩ := he
  constructor <;> simp only [coreFaultF] <;> simp_all

theorem inv_host {s : St} (h : Inv s) (hg : s.core.isGba = true) (hs : s.setup = .none) (ok : Bool) :
    Inv (hostStart (cancelSetup s) ok) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [hostStart, cancelSetup] <;> (repeat' split) <;> simp_all

theorem inv_join {s : St} (h : Inv s) (hg : s.core.isGba = true) (hs : s.setup = .none) :
    Inv { cancelSetup s with setup := .connecting, status := .empty } := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [cancelSetup] <;> (repeat' split) <;> simp_all

theorem inv_rewindKey {s : St} (h : Inv s) (d : Bool) :
    Inv { s with rewinding := (if d = true ∧ s.core ≠ .none ∧ s.nl = none then true else false) } := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> (repeat' split) <;> simp_all

/-- `cliF` keeps `Inv` on a freshly loaded GBA game with nothing pairing. -/
theorem inv_cliF {s : St} (h : Inv (loadRom s .gba)) (ha : (loadRom s .gba).auto = false)
    (listen : Bool) : Inv (cliF s listen) := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h
  constructor <;> simp only [cliF] <;> (repeat' split) <;>
    simp_all [loadRom, Kind.mk, Core.isGba]

theorem safe_init : Safe init := by
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · constructor <;> simp [init]
  all_goals simp [init]

/-- Anything that keeps `Inv` and lands in a loop phase other than `draw`
    is safe. -/
theorem safe_of_inv {t : St} (hi : Inv t) (hp : t.pc = .emu ∨ t.pc = .pend ∨ t.pc = .input ∨
    t.pc = .svc ∨ t.pc = .ui) : Safe t := by
  refine ⟨hi, ?_, ?_, ?_, ?_⟩ <;> rcases hp with hp | hp | hp | hp | hp <;> simp [hp]

theorem safe_bootStepF {s : St} (h : Safe s) (hb : s.pc = .boot) (b : Boot) : Safe (bootStepF s b) := by
  obtain ⟨hi, _, _, hbc, _⟩ := h
  obtain ⟨n0, s0, v0, a0⟩ := hbc hb
  have hl : ∀ k, Inv (loadRom s k) := fun k => inv_loadRom hi n0 s0 k
  cases b with
  | none => exact safe_of_inv (hi.frame rfl) (by simp [bootStepF])
  | rom k => exact safe_of_inv ((hl k).frame rfl) (by simp [bootStepF])
  | link k peer hh =>
    cases k with
    | gb => exact safe_of_inv ((hl .gb).frame rfl) (by simp [bootStepF])
    | gba => exact safe_of_inv (inv_cliF (hl .gba) (by simp [loadRom, a0]) _) (by simp [bootStepF, cliF])
  | auto k =>
    have hk := hl k
    refine safe_of_inv ?_ (by simp [bootStepF])
    obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := hk
    constructor <;> simp only [bootStepF] <;> (repeat' split) <;> simp_all [loadRom]
  | badPort =>
    have hk := hl .gba
    refine safe_of_inv ?_ (by simp [bootStepF])
    obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := hk
    constructor <;> simp only [bootStepF] <;> simp_all [loadRom]
  | cli k listen =>
    cases k with
    | gb => exact safe_of_inv ((hl .gb).frame rfl) (by simp [bootStepF])
    | gba => exact safe_of_inv (inv_cliF (hl .gba) (by simp [loadRom, a0]) _) (by simp [bootStepF, cliF])

theorem safe_uiStepF {s : St} (h : Safe s) (hu : s.pc = .ui) (e : Ev) : Safe (uiStepF s e) := by
  have hi := h.inv
  cases e <;> simp only [uiStepF] <;> (try exact h) <;> split <;> (try exact h)
  -- mOpen, mReset
  · exact safe_of_inv (inv_loadRomF hi _) (by simp [loadRomF_pc, hu])
  · exact safe_of_inv (inv_loadRomF hi _) (by simp [loadRomF_pc, hu])
  -- mQuickLoad
  · exact safe_of_inv (hi.frame rfl) (by simp [hu])
  -- mSlotLoad
  · exact safe_of_inv (inv_loadStateF hi) (by simp [loadStateF_pc, hu])
  -- mPause, mLinkMenu, mQuit, wClose
  · exact safe_of_inv (hi.frame rfl) (by simp [hu])
  · exact safe_of_inv (hi.frame rfl) (by simp [hu])
  · exact safe_of_inv (hi.frame rfl) (by simp [hu])
  · exact safe_of_inv (hi.frame rfl) (by simp [hu])
  -- wDisconnect
  · exact safe_of_inv (((inv_teardownF hi).withStatus .empty (by simp)).frame rfl)
      (by simp [teardownF, hu])
  -- wCancel: on the Network tab; auto-pairing, if any, is the Local tab's
  · rename_i hc
    refine safe_of_inv (inv_cancel hi ?_) (by simp [cancelSetup, hu])
    cases ha : s.auto
    · exact Or.inl rfl
    · exact Or.inr (by rw [hi.autoShown ha, hc.2.1]; simp)
  -- wHost
  · rename_i hc
    exact safe_of_inv (inv_host hi (by simpa [ready] using hc.2.2.2.1) hc.2.2.2.2 _)
      (by simp [hostStart, cancelSetup, hu])
  -- wJoin
  · rename_i hc
    exact safe_of_inv (inv_join hi (by simpa [ready] using hc.2.2.2.1) hc.2.2.2.2)
      (by simp [cancelSetup, hu])
  -- wEditHost
  · exact safe_of_inv (hi.frame rfl) (by simp [hu])
  -- endUi
  · exact safe_of_inv (hi.frame rfl) (by simp)
  · have he := inv_ended hi
    refine ⟨he.1.frame rfl, by simp, ?_, by simp, by simp⟩
    intro _
    exact ⟨he.2.1, he.2.2.2⟩

theorem safe_stepF {s : St} (h : Safe s) (e : Ev) : Safe (stepF s e) := by
  have hi := h.inv
  cases e <;> simp only [stepF, stepFX] <;> (try split) <;> (try exact h)
  · exact safe_bootStepF h (by assumption) _
  · exact safe_of_inv ((inv_emuStepF hi _).frame rfl) (by simp)
  · exact safe_of_inv (hi.frame rfl) (by simp)
  · exact safe_of_inv ((inv_pendStepF hi _).frame rfl) (by simp)
  · exact safe_of_inv (hi.frame rfl) (by simp)
  -- fault
  · split
    · exact safe_of_inv ((inv_coreFaultF hi).frame rfl) (by simp)
    split
    · exact safe_of_inv ((inv_coreFaultF hi).frame rfl) (by simp)
    split
    · exact safe_of_inv ((inv_coreFaultF hi).frame rfl) (by simp)
    · exact h
  · exact safe_of_inv (hi.frame rfl) (by simp_all)
  · exact safe_of_inv (hi.frame rfl) (by simp_all)
  · exact safe_of_inv (inv_rewindKey hi _) (by simp_all)
  · exact safe_of_inv (inv_loadRomF hi _) (by simp_all [loadRomF_pc])
  · exact safe_of_inv (inv_loadRomF hi _) (by simp_all [loadRomF_pc])
  · exact safe_of_inv (hi.frame rfl) (by simp_all)
  · exact safe_of_inv (hi.frame rfl) (by simp_all)
  · exact safe_of_inv (hi.frame rfl) (by simp)
  -- svc: then the window draws, `tab = tabShown`
  · have hu := inv_updateLinkAutoF hi
    rename_i o _
    have hs := inv_serviceSetupF hu.1 hu.2 o
    have ht := updateLinkAutoF_tabs s
    have ht2 := serviceSetupF_tabs (updateLinkAutoF s) o
    refine ⟨hs.1.frame rfl, by simp, by simp, by simp, ?_⟩
    intro _
    exact ht2.1.trans (ht.1.trans (ht.2.symm.trans ht2.2.symm))
  -- draw: the tab the window shows may change; auto-pairing has something in progress
  · rename_i t hd
    have hsy := h.drawSynced hd
    refine safe_of_inv ?_ (by simp)
    obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := hi
    constructor <;> simp only [drawF] <;> (repeat' split) <;> simp_all
  all_goals exact safe_uiStepF h (by assumption) _

theorem safeF_reachable {s : St} (h : ReachableF s) : Safe s := by
  induction h with
  | init => exact safe_init
  | step e _ ih => exact safe_stepF ih e

/-- The way into auto-pairing: Emulation > Link Cable... opens the window
    (first iteration) and the user picks the Local tab (drawn in the
    second; the very first time, an Online frame comes before it); the next
    `update_link_auto` starts the probe. -/
def openLocal : List Ev :=
  [.boot (.rom .gba)] ++ it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
  it .emuSkip false [] .idle []

/-- The same onto the Network tab. -/
def openNet : List Ev :=
  [.boot (.rom .gba)] ++ it .emuSkip false [.mouse true] .idle [.mLinkMenu] ++
  it .emuSkip false [] .idle [] .network

def tLinkedF : List Ev := openLocal ++ it .emuSkip false [] (.connect .ok) []

theorem linkedF_ok :
    let s := runF init tLinkedF
    s.nl = some 0 ∧ s.core = .gba 0 ∧ s.status = .linked ∧ s.pc = .emu := by decide

/-- Every Part A counterexample, replayed on the Rust, ends safely. -/
theorem regress_partA :
    (runF init (tLinkedF ++ it (.emu .frame) false [.keyReset .gba] .idle [])).nl = none ∧
    (runF init (openLocal ++
      it .emuSkip false [] (.refused true true false) [] ++
      it .emuSkip false [.drop .gb] (.accept .ok) [])).pc = .emu ∧
    (runF init (tLinkedF ++ it (.emu .frame) false [] .idle [.mQuickLoad] ++
                [.emu .frame, .pend true])).desync = false ∧
    (runF init (tLinkedF ++ it (.emu (.lost true false)) false [] .idle [])).stuck = none ∧
    (runF init (tLinkedF ++ it (.emu (.lost false false)) false [] .idle [])).status = .ended ∧
    (runF init (tLinkedF ++ it (.emu .frame) false [.quit] .idle [])).byeOwed = false := by
  decide

/-- The rest of Part A's counterexamples on the Rust: each ends with the
    property the bug broke restored. -/
theorem regress_partA_rest :
    -- bug_gb_switch_keeps_dead_link: the GB game ends the link
    (runF init (tLinkedF ++ it (.emu .frame) false [.drop .gb] .idle [.wClose] ++
                it (.emu .frame) false [.keyQuickLoad] .idle [.mLinkMenu])).nl = none ∧
    -- bug_manual_host_gb_switch_crashes: no crash, nothing linked
    (let s := runF init (openNet ++
      it .emuSkip false [] .idle [.wHost true, .wClose] .network ++
      it .emuSkip false [.drop .gb] .idle [] ++
      it .emuSkip false [] (.accept .ok) [])
     s.pc = .emu ∧ s.nl = none) ∧
    -- bug_slot_load_while_linked
    (runF init (tLinkedF ++ it (.emu .frame) false [] .idle [.mSlotLoad true])).desync = false ∧
    -- bug_ctrl_l_races_link
    (runF init (openLocal ++
      it .emuSkip false [.keyQuickLoad] (.connect .ok) [] ++
      [.emu .frame, .pend true])).desync = false ∧
    -- bug_accept_error_leaks_listener: the port is held only by the listener
    (let s := runF init (openLocal ++
      it .emuSkip false [] (.refused true true false) [] ++
      it .emuSkip false [] .acceptErr [] ++
      it .emuSkip false [] (.refused true true false) [] ++
      it .emuSkip false [] (.connect .timeout) [])
     (s.server = true ↔ s.setup = .listening) ∧ s.freeze = .none) ∧
    -- bug_handshake_fail_strands_auto
    (let s := runF init (openLocal ++
      it .emuSkip false [] (.connect .rejected) [] ++
      it .emuSkip false [] .idle [])
     s.auto = false ∧ s.status = .hsFailed) ∧
    -- bug_auto_probes_typed_host: auto never connects to the typed host
    (let s := runF init (openNet ++
      it .emuSkip false [] .idle [.wEditHost .other, .wJoin, .wCancel, .wClose] .network ++
      it .emuSkip false [] .idle [.mLinkMenu] ++
      it .emuSkip false [] .idle [] ++
      it .emuSkip false [] (.refused false false true) [])
     s.auto = true ∧ s.setup = .connecting ∧ s.host = .other ∧ s.freeze = .none) ∧
    -- bug_manual_host_survives_window_close
    (runF init (openNet ++
      it .emuSkip false [] .idle [.wHost true, .wClose] .network ++
      it .emuSkip false [] .idle [] ++
      it .emuSkip false [] (.accept .ok) [])).nl = none ∧
    -- bug_rom_file_gone_crashes
    (let s := runF init (openLocal ++ it .emuSkip false [] (.connect .romGone) [])
     s.pc = .emu ∧ s.status = .hsFailed) ∧
    -- bug_cli_bad_port_crashes
    (let s := runF init [.boot .badPort]
     s.pc = .emu ∧ s.status = .cliBad ∧ s.setup = .none) ∧
    -- a stall timeout ends the link without freezing the window first
    (runF init (tLinkedF ++ it (.emu (.lost false true)) false [] .idle [])).freeze = .none := by
  decide

/-- A BYE read while paused (`service_netlink`'s idle pump) ends the link;
    a core panic while linked ends it too, with the game. -/
theorem ok_bye_while_paused_and_fault :
    (let s := runF init (tLinkedF ++ it .emuSkip false [.keyPause] .idle [] ++
                          it (.emu .frameBye) false [] .idle [])
     s.paused = true ∧ s.nl = none ∧ s.status = .ended) ∧
    (let s := runF init (tLinkedF ++ [.fault, .pend false, .endInput, .svc .idle, .draw .computer,
                          .endUi])
     s.core = .none ∧ s.nl = none ∧ s.status = .ended ∧ s.pc = .emu) := by
  decide

/-! ### Nothing waits on the network

The only wait left is the 3 s close drain: no CLI wait before the loop, no
HELLO wait, no blocking connect, no stall. -/

def NoNetWait (s : St) : Prop := s.freeze = .none ∨ s.freeze = .closeDrain

theorem freeze_updateLinkAutoF (s : St) : (updateLinkAutoF s).freeze = s.freeze := by
  have hu : ∀ t w, (updAuto t w).freeze = t.freeze := by
    intro t w
    unfold updAuto
    split
    · split <;> rfl
    · rfl
  have h1 : (if s.win = true ∧ s.nl = none ∧ s.tab ≠ s.tabShown then leaveTab s else s).freeze =
      s.freeze := by
    split
    · unfold leaveTab
      split
      · exact hu s false
      · rfl
      · rfl
    · rfl
  unfold updateLinkAutoF tabsAfter
  split
  · exact h1
  · exact (hu _ _).trans h1

theorem freeze_serviceSetupF (s : St) (o : SvcOut) : (serviceSetupF s o).freeze = s.freeze := by
  unfold serviceSetupF
  split
  · rfl
  split
  · split <;> rfl
  split <;> rfl

theorem freeze_emuStepF (s : St) (o : LinkOut) : (emuStepF s o).freeze = s.freeze := by
  unfold emuStepF
  split
  · split <;> rfl
  · rfl

theorem freeze_pendStepF (s : St) (ok : Bool) : (pendStepF s ok).freeze = s.freeze := by
  unfold pendStepF loadStateF
  split
  · split
    · split <;> rfl
    · rfl
  · rfl

theorem freeze_bootStepF (s : St) (b : Boot) : (bootStepF s b).freeze = s.freeze := by
  rcases b with _ | k | ⟨k, _, _⟩ | k | _ | ⟨k, _⟩ <;> (try cases k) <;> rfl

theorem freeze_uiStepF (s : St) (e : Ev) :
    (uiStepF s e).freeze = s.freeze ∨ (uiStepF s e).freeze = .closeDrain := by
  cases e <;> simp only [uiStepF] <;> (repeat' split) <;>
    first
    | exact Or.inl rfl
    | exact Or.inr rfl
    | exact Or.inl trivial
    | exact Or.inl (by unfold loadStateF; split <;> rfl)

theorem freeze_drawF (o : Bool) (s : St) (t : Tab) : (drawF o s t).freeze = s.freeze := by
  unfold drawF; (repeat' split) <;> rfl

theorem freeze_stepF (s : St) (e : Ev) :
    (stepF s e).freeze = s.freeze ∨ (stepF s e).freeze = .closeDrain := by
  cases e <;> simp only [stepF, stepFX] <;> (repeat' split) <;>
    first
    | exact Or.inl rfl
    | exact Or.inl (freeze_bootStepF s _)
    | exact Or.inl ((freeze_serviceSetupF (updateLinkAutoF s) _).trans (freeze_updateLinkAutoF s))
    | exact Or.inl (freeze_emuStepF s _)
    | exact Or.inl (freeze_pendStepF s _)
    | exact Or.inl (freeze_drawF false s _)
    | exact freeze_uiStepF s _

theorem noNetWait_stepF {s : St} (h : NoNetWait s) (e : Ev) : NoNetWait (stepF s e) := by
  unfold NoNetWait at *
  rcases freeze_stepF s e with h' | h' <;> rw [h']
  · exact h
  · exact Or.inr rfl

theorem noNetWaitF_reachable {s : St} (h : ReachableF s) : NoNetWait s := by
  induction h with
  | init => simp [NoNetWait, init]
  | step e _ ih => exact noNetWait_stepF ih e

/-- The waits the a2e038f82 code had, on the Rust: `--listen` and
    `--connect` start the loop at once with the window up
    (`cli_link_freezes_window`); a peer that never says HELLO is waited for
    in `.handshake`, the loop running, until its deadline, the window
    closes or (Network tab) Cancel; a manual Join to a host that drops SYNs
    (`bug_auto_probes_typed_host`'s address) does not hang. -/
theorem regress_net_waits :
    (let s := runF init [.boot (.link .gba false .ok)]
     s.freeze = .none ∧ s.pc = .emu ∧ s.setup = .listening ∧ s.win = true) ∧
    (let s := runF init [.boot (.cli .gba false)]
     s.freeze = .none ∧ s.pc = .emu ∧ s.setup = .connecting ∧ s.win = true) ∧
    (let s := runF init (openLocal ++ it .emuSkip false [] (.connect .timeout) [])
     s.freeze = .none ∧ s.setup = .handshake ∧ s.status = .empty ∧ s.nl = none) ∧
    (let s := runF init (openLocal ++
       it .emuSkip false [] (.connect .timeout) [] ++
       it (.emu .frame) false [] .idle [] ++
       it (.emu .frame) false [] (.hello .timeout) [])
     s.freeze = .none ∧ s.setup = .none ∧ s.status = .hsFailed ∧ s.auto = false) ∧
    (let s := runF init (openLocal ++
       it .emuSkip false [] (.connect .timeout) [.wClose] ++
       it .emuSkip false [] (.hello .ok) [])
     s.setup = .none ∧ s.nl = none) ∧
    (let s := runF init (openNet ++
       it .emuSkip false [] .idle [.wJoin] .network ++
       it .emuSkip false [] (.connect .timeout) [.wCancel] .network ++
       it .emuSkip false [] (.hello .ok) [] .network)
     s.setup = .none ∧ s.nl = none) ∧
    (let s := runF init (openLocal ++
       it .emuSkip false [] (.connect .timeout) [] ++
       it .emuSkip false [] (.hello .ok) [])
     s.nl = some 0 ∧ s.status = .linked ∧ s.setup = .none) ∧
    (runF init (openNet ++
      it .emuSkip false [] .idle [.wEditHost .other, .wJoin] .network ++
      it .emuSkip false [] (.refused false false true) [] .network)).freeze = .none := by
  decide

/-! ### The command line's tab

At 7d69f19a (`stepR`) `--listen`, `--connect` and `--link-auto` were
cancelled by the window's own first frame; 879966bdb keeps the asked-for tab
until it has been drawn (`LinkTabs`, `pick`). -/

/-- **Fixed in 879966bdb.** At 7d69f19a `--listen PORT` opened the window
    asking for the Network tab (`establish_netlink`: `link_tab = ltNetwork`,
    `link_tab_pick`). The new tab bar draws Online first, which set
    `link_tab` to Online before the loop reached the Network tab, so no
    SetSelected was passed (run headless against the vendored ImGui). So the
    second `update_link_auto` saw the Network tab left for Online and
    cancelled the Host. `--connect` lost its Join the same way, and a
    handshake already begun was abandoned with a BYE. `--link-auto`
    (`main`: `link_tab = ltLocal`, `link_tab_pick`) probed for one
    iteration, then stopped. -/
theorem bug_cli_link_cancelled_by_first_draw :
    (let s := runR init ([.boot (.link .gba false .ok)] ++
       it .emuSkip false [] .idle [] .online ++ it .emuSkip false [] .idle [] .online)
     s.setup = .none ∧ s.server = false ∧ s.nl = none ∧ s.win = true ∧ s.tab = .online ∧
       s.status = .empty) ∧
    (let s := runR init ([.boot (.cli .gba false)] ++
       it .emuSkip false [] .idle [] .online ++ it .emuSkip false [] .idle [] .online)
     s.setup = .none ∧ s.nl = none ∧ s.win = true ∧ s.status = .empty) ∧
    (let s := runR init ([.boot (.auto .gba)] ++ it .emuSkip false [] .idle [] .online)
     s.auto = true ∧ s.setup = .connecting) ∧
    (let s := runR init ([.boot (.auto .gba)] ++
       it .emuSkip false [] .idle [] .online ++ it .emuSkip false [] .idle [] .online ++
       it .emuSkip false [] .idle [] .online)
     s.auto = false ∧ s.setup = .none ∧ s.nl = none ∧ s.win = true) := by
  decide

/-- At 7d69f19a, had the first frame drawn the Network tab, the Host would
    have stayed up. -/
theorem ok_cli_link_kept_if_network_drawn :
    let s := runR init ([.boot (.link .gba false .ok)] ++
      it .emuSkip false [] .idle [] .network ++ it .emuSkip false [] .idle [] .network)
    s.setup = .listening ∧ s.server = true := by
  decide

/-- The Rust: the same frames, Online drawn every time, keep the Host, the
    Join and the auto-pairing, and the window on the tab asked for; once
    ImGui draws that tab the pick is over. -/
theorem regress_cli_link_kept :
    (let s := runF init ([.boot (.link .gba false .ok)] ++
       it .emuSkip false [] .idle [] .online ++ it .emuSkip false [] .idle [] .online)
     s.setup = .listening ∧ s.server = true ∧ s.tab = .network ∧ s.pick = true) ∧
    (let s := runF init ([.boot (.cli .gba false)] ++
       it .emuSkip false [] .idle [] .online ++ it .emuSkip false [] .idle [] .network)
     s.setup = .connecting ∧ s.tab = .network ∧ s.pick = false) ∧
    (let s := runF init ([.boot (.auto .gba)] ++
       it .emuSkip false [] .idle [] .online ++ it .emuSkip false [] .idle [] .online ++
       it .emuSkip false [] .idle [] .computer ++ it .emuSkip false [] .idle [] .computer)
     s.auto = true ∧ s.setup = .connecting ∧ s.tab = .computer ∧ s.pick = false) := by
  decide

/-- An event that only the window itself could make end a pairing: the loop
    runs (a frame with nothing from a link, the pending check, input done,
    the mouse, the end of the iteration), the network has nothing new
    (`svc .idle`), and ImGui draws a tab of its own accord: any tab while the
    pick holds (a new bar draws its first tab before it takes the pick), the
    tab showing after it. A click on another tab, Cancel, a menu item or a
    game load is the player's and is left out. -/
def ownEv (s : St) : Ev → Bool
  | .emu .frame => true
  | .emuSkip => true
  | .pend _ => true
  | .pendHeld => true
  | .endInput => true
  | .mouse _ => true
  | .svc .idle => true
  | .endUi => true
  | .draw t => s.pick || t == s.tab
  | _ => false

/-- Every event of a run is `ownEv` where it happens. -/
def OwnRun : St → List Ev → Prop
  | _, [] => True
  | s, e :: es => ownEv s e = true ∧ OwnRun (stepF s e) es

/-- The window open on the tab `T` it was asked for, a GBA game, no link. -/
structure Asked (T : Tab) (s : St) : Prop where
  win     : s.win = true
  nl      : s.nl = none
  gba     : s.core.isGba = true
  tab     : s.tab = T
  shown   : s.tabShown = .online ∨ s.tabShown = T
  running : s.running = true
  local'  : T = .computer → s.winPrev = true ∧ s.tabShown = .computer
  either  : T = .network ∨ T = .computer

theorem serviceSetupF_idle (s : St) (h1 : s.nl = none) (h2 : s.core.isGba = true) :
    serviceSetupF s .idle = s := by
  unfold serviceSetupF
  split
  · simp_all
  · split
    · simp_all
    · split <;> simp_all

theorem updateLinkAutoF_asked {T : Tab} {s : St} (h : Asked T s) :
    updateLinkAutoF s = { s with tabShown := T } := by
  obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩ := h
  rcases h8 with rfl | rfl
  · rcases h5 with h5 | h5
    · simp [updateLinkAutoF, tabsAfter, leaveTab, h1, h2, h4, h5]
    · simp [updateLinkAutoF, tabsAfter, h1, h4, h5]
  · obtain ⟨h7a, h7b⟩ := h7 rfl
    simp [updateLinkAutoF, tabsAfter, updAuto, h1, h4, h7a, h7b]

theorem asked_step {T : Tab} {s : St} (h : Asked T s) {e : Ev} (he : ownEv s e = true) :
    Asked T (stepF s e) ∧ (stepF s e).setup = s.setup ∧ (stepF s e).auto = s.auto ∧
    (stepF s e).server = s.server := by
  have hs := h
  obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩ := h
  cases e
  case svc o =>
    cases o <;> simp [ownEv] at he
    have hu := updateLinkAutoF_asked hs
    have hv := serviceSetupF_idle { s with tabShown := T } h2 h3
    simp only [stepF, stepFX]
    split
    · rw [hu, hv]
      exact ⟨⟨h1, h2, h3, h4, Or.inr rfl, h6, fun hT => ⟨(h7 hT).1, hT⟩, h8⟩, rfl, rfl, rfl⟩
    · exact ⟨hs, rfl, rfl, rfl⟩
  case draw t =>
    simp only [ownEv, Bool.or_eq_true, beq_iff_eq] at he
    simp only [stepF, stepFX]
    split
    · unfold drawF
      split
      · rename_i hw; rw [h1] at hw; cases hw
      · split
        · rename_i ho; cases ho
        · split
          · exact ⟨⟨h1, h2, h3, h4, h5, h6, h7, h8⟩, rfl, rfl, rfl⟩
          · split
            · exact ⟨⟨h1, h2, h3, h4, h5, h6, h7, h8⟩, rfl, rfl, rfl⟩
            · rename_i ht hp
              rcases he with he | he
              · exact absurd he hp
              · exact absurd he ht
    · exact ⟨hs, rfl, rfl, rfl⟩
  case emu o =>
    cases o <;> simp [ownEv] at he
    have he' : emuStepF s .frame = s := by simp [emuStepF, h2]
    simp only [stepF, stepFX]
    split
    · rw [he']
      exact ⟨⟨h1, h2, h3, h4, h5, h6, h7, h8⟩, rfl, rfl, rfl⟩
    · exact ⟨hs, rfl, rfl, rfl⟩
  case pend ok =>
    simp only [stepF, stepFX]
    split
    · have hp : pendStepF s ok = s ∨ pendStepF s ok = { s with pendLoad := false } := by
        unfold pendStepF loadStateF loadState
        (repeat' split) <;> simp_all [linkedHere]
      rcases hp with hp | hp <;> rw [hp] <;>
        exact ⟨⟨h1, h2, h3, h4, h5, h6, h7, h8⟩, rfl, rfl, rfl⟩
    · exact ⟨hs, rfl, rfl, rfl⟩
  case endUi =>
    have hu : uiStepF s .endUi = { s with pc := .emu } := by simp [uiStepF, h6]
    simp only [stepF, stepFX]
    split
    · rw [hu]; exact ⟨⟨h1, h2, h3, h4, h5, h6, h7, h8⟩, rfl, rfl, rfl⟩
    · exact ⟨hs, rfl, rfl, rfl⟩
  all_goals simp [ownEv] at he
  all_goals simp only [stepF, stepFX]
  all_goals (repeat' split) <;> exact ⟨⟨h1, h2, h3, h4, h5, h6, h7, h8⟩, rfl, rfl, rfl⟩

theorem asked_run {T : Tab} : ∀ (es : List Ev) (s : St), Asked T s → OwnRun s es →
    Asked T (runF s es) ∧ (runF s es).setup = s.setup ∧ (runF s es).auto = s.auto ∧
    (runF s es).server = s.server
  | [], _, h, _ => ⟨h, rfl, rfl, rfl⟩
  | e :: es, s, h, ⟨he, hr⟩ => by
    obtain ⟨h', e1, e2, e3⟩ := asked_step h he
    obtain ⟨h'', f1, f2, f3⟩ := asked_run es (stepF s e) h' hr
    exact ⟨h'', f1.trans e1, f2.trans e2, f3.trans e3⟩

/-- **The Rust: a command-line Host or Join is never cancelled by the
    window's own drawing.** After `--listen PORT` or `--connect HOST:PORT`,
    however many frames run and whatever tabs ImGui draws of its own accord,
    the Host keeps listening, the Join keeps connecting, and the window keeps
    the Network tab, until the network or the player does something. -/
theorem cli_link_kept (listen : Bool) (es : List Ev)
    (h : OwnRun (runF init [.boot (.cli .gba listen)]) es) :
    (runF (runF init [.boot (.cli .gba listen)]) es).setup =
      (if listen then .listening else .connecting) ∧
    (runF (runF init [.boot (.cli .gba listen)]) es).server = listen ∧
    (runF (runF init [.boot (.cli .gba listen)]) es).tab = .network := by
  have h0 : Asked .network (runF init [.boot (.cli .gba listen)]) := by
    cases listen <;> constructor <;> decide
  obtain ⟨h1, e1, _, e3⟩ := asked_run es _ h0 h
  refine ⟨?_, ?_, h1.tab⟩
  · rw [e1]; cases listen <;> decide
  · rw [e3]; cases listen <;> decide

/-- **The Rust: `--link-auto`'s pairing is never cancelled by the window's
    own drawing.** The first `update_link_auto` starts it; from there,
    whatever tabs ImGui draws of its own accord, it keeps probing and the
    window keeps the Local tab. -/
theorem cli_auto_kept (es : List Ev)
    (h : OwnRun (runF init [.boot (.auto .gba), .emuSkip, .pend false, .endInput, .svc .idle]) es) :
    let s0 := runF init [.boot (.auto .gba), .emuSkip, .pend false, .endInput, .svc .idle]
    (runF s0 es).auto = true ∧ (runF s0 es).setup = .connecting ∧ (runF s0 es).tab = .computer := by
  intro s0
  have h0 : Asked .computer s0 := by constructor <;> decide
  obtain ⟨h1, e1, e2, _⟩ := asked_run es _ h0 h
  refine ⟨?_, ?_, h1.tab⟩
  · rw [e2]; decide
  · rw [e1]; decide

/-! ## Part B: two processes over one socket

Both processes have linked (Part A's `tLinked` on each side). What is left
is the clock discipline (netcore.rs): each side free-runs but never more
than `NETLINK_LEAD` (16384 cycles, ~1 ms) past the newest peer clock it has
heard. That lead is far below one frame (280896 cycles), so in frames: a
side may start a frame only while its clock is not ahead of the peer's.

In a2e038f82 a linked frame did not return while the core was parked on
the peer: it pumped the socket until the peer's clock moved, a BYE arrived,
EOF/reset raised, or 30 s passed. The whole main loop, input, ImGui and
present included, waited with it: `blocked`.

Fast forward and 2x speed only make frames due more often; they are `ff`
here and change nothing else. The desktop now greys out all three ways in
while linked (Tab, the menu, the right trigger), for the friend's sake: a
side running ahead only stalls. `lead_bounded` shows sync never depended on
that. -/

structure Side where
  linked  : Bool := true    -- app.netlink is Some
  paused  : Bool := false   -- app.paused: phase 1 does not run the frame
  blocked : Bool := false   -- parked on the peer inside a frame (a2e038f82: the main loop stopped)
  clock   : Nat := 0        -- link frames emulated (NetCore::now in frames)
  ff      : Bool := false   -- apu.sync = false or turbo
  bye     : Bool := false   -- our BYE is on the wire (teardown sends it)
  gone    : Bool := false   -- the process has exited; the OS closed the socket
  deriving DecidableEq, Repr

structure Pair where
  a : Side := {}
  b : Side := {}
  pauseKill : Bool := false  -- ghost: a stall timeout ended the link while the peer was only paused
  eofKill   : Bool := false  -- ghost: a link ended on EOF with no BYE (the error path)
  deriving DecidableEq, Repr

inductive PEv where
  | frame (i : Bool)               -- i's phase 1 with a linked frame due
  | wake (i : Bool)                -- i's parked frame sees the peer's clock, BYE or EOF
  | timeout (i : Bool)             -- i's 30 s stall clock runs out
  | pause (i : Bool)               -- Ctrl+P / Emulation > Pause
  | setFF (i : Bool) (on : Bool)   -- fast forward / 2x speed
  | quit (i : Bool)                -- window close / Ctrl+Q / File > Exit
  | disconnect (i : Bool)          -- Link Cable > Disconnect
  deriving DecidableEq, Repr

def PEv.side : PEv → Bool
  | .frame i | .wake i | .timeout i | .pause i | .setFF i _ | .quit i | .disconnect i => i

/-- One side's effect: its new state, and the ghosts it raises. -/
structure Out where
  me  : Side
  eof : Bool
  pk  : Bool

/-- The link ends on this side: teardown sends BYE and drops it. -/
def Side.down (me : Side) : Side := { me with linked := false, blocked := false, bye := true }

/-- Phase 1 with a linked frame due: the frame, the peer's BYE
    (`peer_done`), EOF ("your friend disconnected"), or a park on the peer. -/
def frameS (me o : Side) : Out :=
  if me.linked = false ∨ me.gone = true ∨ me.paused = true ∨ me.blocked = true then ⟨me, false, false⟩
  else if o.bye = true then ⟨me.down, false, false⟩
  else if o.gone = true then ⟨me.down, true, false⟩
  else if me.clock ≤ o.clock then ⟨{ me with clock := me.clock + 1 }, false, false⟩
  else ⟨{ me with blocked := true }, false, false⟩

/-- A parked frame's pump. A BYE sets the peer's clock to infinity
    (`handle_msg`), so the frame completes and the link is torn down. -/
def wakeS (me o : Side) : Out :=
  if me.blocked = false then ⟨me, false, false⟩
  else if o.bye = true then ⟨me.down, false, false⟩
  else if o.gone = true then ⟨me.down, true, false⟩
  else if me.clock ≤ o.clock then ⟨{ me with blocked := false, clock := me.clock + 1 }, false, false⟩
  else ⟨me, false, false⟩

/-- a2e038f82: a blocked process took no input: every user event needs
    `blocked = false`. -/
def evS (e : PEv) (me o : Side) : Out :=
  match e with
  | .frame _ => frameS me o
  | .wake _ => wakeS me o
  | .timeout _ => if me.blocked = true then ⟨me.down, false, o.paused⟩ else ⟨me, false, false⟩
  | .pause _ =>
      if me.blocked = true ∨ me.gone = true then ⟨me, false, false⟩
      else ⟨{ me with paused := !me.paused }, false, false⟩
  | .setFF _ on =>
      if me.blocked = true ∨ me.gone = true then ⟨me, false, false⟩
      else ⟨{ me with ff := on }, false, false⟩
  | .quit _ =>                                                  -- no BYE
      if me.blocked = true ∨ me.gone = true then ⟨me, false, false⟩
      else ⟨{ me with gone := true }, false, false⟩
  | .disconnect _ =>
      if me.blocked = true ∨ me.gone = true ∨ me.linked = false then ⟨me, false, false⟩
      else ⟨me.down, false, false⟩

def upd (p : Pair) (i : Bool) (r : Out) : Pair :=
  match i with
  | false => { p with a := r.me, eofKill := p.eofKill || r.eof, pauseKill := p.pauseKill || r.pk }
  | true => { p with b := r.me, eofKill := p.eofKill || r.eof, pauseKill := p.pauseKill || r.pk }

def pstep (p : Pair) (e : PEv) : Pair :=
  match e.side with
  | false => upd p false (evS e p.a p.b)
  | true => upd p true (evS e p.b p.a)

def prun (p : Pair) (es : List PEv) : Pair := es.foldl pstep p

inductive PReach : Pair → Prop where
  | init : PReach {}
  | step {p} (e : PEv) : PReach p → PReach (pstep p e)

/-- The clocks stay within one frame of each other. -/
def Lead (p : Pair) : Prop := p.a.clock ≤ p.b.clock + 1 ∧ p.b.clock ≤ p.a.clock + 1

theorem lead_step {p : Pair} (h : Lead p) (e : PEv) : Lead (pstep p e) := by
  unfold Lead at *
  obtain ⟨h1, h2⟩ := h
  rcases e with ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i, on⟩ | ⟨i⟩ | ⟨i⟩ <;> cases i <;>
    simp only [pstep, PEv.side, upd, evS, frameS, wakeS, Side.down] <;>
    (repeat' split) <;> simp_all <;> omega

/-- Frame advance and fast forward never let one side run more than a frame
    ahead: they cannot desync the link. -/
theorem lead_bounded {p : Pair} (h : PReach p) : Lead p := by
  induction h with
  | init => simp [Lead]
  | step e _ ih => exact lead_step ih e

/-- A pauses. B runs one frame ahead and parks: B's whole window stopped (no
    input, no redraw, macOS's spinning cursor). Quit, Pause and Disconnect
    on B did nothing until A unpaused. Anything else that stopped A's loop
    did the same: dragging A's window on macOS, A's own blocking connect or
    handshake, A's 3 s close drain. -/
theorem bug_peer_pause_freezes_other_window :
    let p := prun {} [.pause false, .frame true, .frame true]
    p.a.paused = true ∧ p.b.blocked = true ∧
      pstep p (.quit true) = p ∧ pstep p (.disconnect true) = p ∧ pstep p (.pause true) = p := by
  decide

/-- ...and after 30 s B dropped the link ("stalled waiting for your
    friend"), though A only paused. A reads the BYE when it unpauses. -/
theorem bug_peer_pause_ends_link :
    let p := prun {} [.pause false, .frame true, .frame true, .timeout true]
    p.pauseKill = true ∧ p.b.linked = false ∧ p.a.linked = true := by decide

/-- A quits while linked: no BYE (Part A `bug_quit_while_linked_sends_no_bye`),
    so B's link ended on the error path, where a parked exchange was left busy
    (Part A `bug_lost_peer_leaves_transfer_busy`). -/
theorem bug_quit_ends_peer_link_without_bye :
    (prun {} [.quit false, .frame true]).eofKill = true := by decide

/-! ### The code as it is (Rust)

* The desktop steps a linked frame with `step_frame_for(8 ms)`: parked on
  the peer, it returns to the main loop with the frame still in progress
  (`try_advance` resumes it) and the stall deadline kept in the `NetLink`
  across calls. The loop keeps handling input and drawing; the Link Cable
  window says "Waiting for your friend...". So a blocked side takes input:
  `evSF` lets Pause, Quit and Disconnect act while `blocked`.
* While paused the loop still pumps the socket (`service_netlink`:
  `idle_net_link`), and CLOCK carries a "paused" bit (`set_paused`); `advance`
  re-arms the stall deadline while the peer's bit is set. Builds without the
  bit ignore it, so they time out as before.
* Part A fix 6: a quit sends BYE. -/

def evSF (e : PEv) (me o : Side) : Out :=
  match e with
  | .frame _ => frameS me o
  | .wake _ => wakeS me o
  | .timeout _ =>
      if me.blocked = true ∧ o.paused = false then ⟨me.down, false, o.paused⟩ else ⟨me, false, false⟩
  | .pause _ => if me.gone = true then ⟨me, false, false⟩ else ⟨{ me with paused := !me.paused }, false, false⟩
  | .setFF _ on => if me.gone = true then ⟨me, false, false⟩ else ⟨{ me with ff := on }, false, false⟩
  | .quit _ =>
      if me.gone = true then ⟨me, false, false⟩
      else ⟨{ me with gone := true, blocked := false, linked := false, bye := me.bye || me.linked },
            false, false⟩
  | .disconnect _ => if me.gone = true ∨ me.linked = false then ⟨me, false, false⟩ else ⟨me.down, false, false⟩

def pstepF (p : Pair) (e : PEv) : Pair :=
  match e.side with
  | false => upd p false (evSF e p.a p.b)
  | true => upd p true (evSF e p.b p.a)

inductive PReachF : Pair → Prop where
  | init : PReachF {}
  | step {p} (e : PEv) : PReachF p → PReachF (pstepF p e)

def PSafe (p : Pair) : Prop :=
  Lead p ∧ p.pauseKill = false ∧ p.eofKill = false ∧
  (p.a.gone = true → p.a.bye = true) ∧ (p.b.gone = true → p.b.bye = true) ∧
  (p.a.linked = false → p.a.bye = true) ∧ (p.b.linked = false → p.b.bye = true)

theorem psafeF_step {p : Pair} (h : PSafe p) (e : PEv) : PSafe (pstepF p e) := by
  unfold PSafe Lead at *
  obtain ⟨⟨h1, h2⟩, h3, h4, h5, h6, h7, h8⟩ := h
  rcases e with ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i, on⟩ | ⟨i⟩ | ⟨i⟩ <;> cases i <;>
    simp only [pstepF, PEv.side, upd, evSF, frameS, wakeS, Side.down] <;>
    (repeat' split) <;> simp_all <;> (try omega) <;>
    (by_cases hx : p.a.linked = true <;> by_cases hy : p.b.linked = true <;> simp_all)

/-- On the Rust: the clocks stay in lead, a pause never ends the link, and
    every end reaches the peer as a BYE. -/
theorem pairF_reachable {p : Pair} (h : PReachF p) : PSafe p := by
  induction h with
  | init => simp [PSafe, Lead]
  | step e _ ih => exact psafeF_step ih e

/-- On the Rust, Quit and Pause always act on B, blocked or not. -/
theorem pairF_responsive (p : Pair) (h : p.b.gone = false) :
    (pstepF p (.quit true)).b.gone = true ∧ (pstepF p (.pause true)).b.paused = !p.b.paused := by
  simp [pstepF, PEv.side, upd, evSF, h]

theorem regress_peer_pause :
    let q := [PEv.pause false, .frame true, .frame true, .timeout true, .quit true].foldl pstepF {}
    q.b.blocked = false ∧ q.pauseKill = false ∧ q.b.gone = true ∧ q.b.bye = true ∧
      q.a.linked = true := by decide

/-! ## Part C: the zero-config auto-pair race

Two instances on one machine, both auto-pairing (the Link Cable window on
the Local tab, or `--link-auto`). Each probes 127.0.0.1:47810
(`service_setup`, lsConnecting); after `LINK_AUTO_CONNECT_TRIES` = 3
refused probes it binds 47810 and listens (`auto_listen`); if the bind fails
it goes back to probing. In a2e038f82 the bind had no SO_REUSEADDR.

Kernel facts, measured on this Mac (macOS, 2026-09-23, Python sockets):
* a bind without SO_REUSEADDR fails (EADDRINUSE) while the port has a
  listener, an established connection's endpoint, or a TIME_WAIT endpoint;
* TIME_WAIT on 47810 lasts 30.9 s when the host side closes first;
* with SO_REUSEADDR the bind succeeds during TIME_WAIT or an established
  connection, and STILL fails while another socket listens on the port
  (with or without SO_REUSEADDR). Windows differs: there SO_REUSEADDR allows
  a second bind and SO_EXCLUSIVEADDRUSE prevents it.

A connect succeeds whenever some socket listens on the port, whether or not
anything will ever `accept` it: the kernel completes the handshake into the
backlog. -/

inductive AP where
  | off              -- not pairing
  | probe (n : Nat)  -- lsConnecting under auto; n refused probes since the last reset
  | listen           -- lsListening under auto
  | linked (unit : Nat)
  | frozen           -- a2e038f82: in the handshake with nobody on the other end (UI frozen, 30 s)
  | stuck            -- a2e038f82: the handshake failed: auto, lsNone, "Waiting to pair..." forever
  deriving DecidableEq, Repr

structure Race where
  a    : AP := .off
  b    : AP := .off
  port : Option Bool := none  -- which process holds a listening socket on 47810 (false = a)
  held : Bool := false        -- an established connection's endpoint is on 47810
  tw   : Bool := false        -- a TIME_WAIT endpoint is on 47810
  deriving DecidableEq, Repr

inductive REv where
  | open (i : Bool)               -- auto-pairing starts: auto_start
  | probe (i : Bool)              -- one probe
  | bind (i : Bool)               -- auto_listen after 3 refusals
  | acceptErr (i : Bool)          -- accept failed
  | helloTimeout (i : Bool)       -- the HELLO deadline
  | close (i : Bool)              -- the window closes (or leaves the tab): auto_stop
  | endSession (hostFirst : Bool) -- the pair unlinks; the side that closes first keeps TIME_WAIT
  | twExpire
  deriving DecidableEq, Repr

/-- `rprobe me other theirs portFree`: one probe by `me`. `theirs` = the
    other process holds the listener. Returns the new (me, other, port
    cleared and held). -/
def rprobe (me o : AP) (theirs : Bool) (portFree : Bool) : AP × AP × Bool :=
  match me with
  | .probe n =>
      if theirs = true ∧ o = .listen then (.linked 1, .linked 0, true)  -- accept + both handshakes
      else if portFree = true then (.probe (n + 1), o, false)          -- refused
      else (.frozen, o, false)                                         -- into a backlog nobody accepts
  | _ => (me, o, false)

/-- The a2e038f82 code. -/
def rstep (r : Race) : REv → Race
  | .open false => if r.a = .off then { r with a := .probe 0 } else r
  | .open true => if r.b = .off then { r with b := .probe 0 } else r
  | .probe false =>
      let x := rprobe r.a r.b (r.port == some true) (r.port == none)
      if x.2.2 = true then { r with a := x.1, b := x.2.1, port := none, held := true }
      else { r with a := x.1 }
  | .probe true =>
      let x := rprobe r.b r.a (r.port == some false) (r.port == none)
      if x.2.2 = true then { r with b := x.1, a := x.2.1, port := none, held := true }
      else { r with b := x.1 }
  | .bind false =>
      match r.a with
      | .probe n =>
          if n ≥ 3 then
            if r.port = none ∧ r.held = false ∧ r.tw = false then { r with a := .listen, port := some false }
            else { r with a := .probe 0 }
          else r
      | _ => r
  | .bind true =>
      match r.b with
      | .probe n =>
          if n ≥ 3 then
            if r.port = none ∧ r.held = false ∧ r.tw = false then { r with b := .listen, port := some true }
            else { r with b := .probe 0 }
          else r
      | _ => r
  | .acceptErr false => if r.a = .listen then { r with a := .probe 0 } else r   -- the listener stays open
  | .acceptErr true => if r.b = .listen then { r with b := .probe 0 } else r
  | .helloTimeout false => if r.a = .frozen then { r with a := .stuck } else r
  | .helloTimeout true => if r.b = .frozen then { r with b := .stuck } else r
  | .close false =>
      match r.a with
      | .probe _ | .stuck => { r with a := .off }                  -- a leaked listener stays open
      | .listen => { r with a := .off, port := none }
      | _ => r
  | .close true =>
      match r.b with
      | .probe _ | .stuck => { r with b := .off }
      | .listen => { r with b := .off, port := none }
      | _ => r
  | .endSession hostFirst =>
      match r.a, r.b with
      | .linked _, .linked _ => { r with a := .off, b := .off, held := false, tw := r.tw || hostFirst }
      | _, _ => r
  | .twExpire => { r with tw := false }

def rrun (r : Race) (es : List REv) : Race := es.foldl rstep r

inductive RReach : Race → Prop where
  | init : RReach {}
  | step {r} (e : REv) : RReach r → RReach (rstep r e)

def AP.isLinked : AP → Bool
  | .linked _ => true
  | _ => false

def AP.unit : AP → Nat
  | .linked u => u
  | _ => 0

/-- At most one listener, and it holds the port; pairs are unit 0 + unit 1. -/
def RInv (r : Race) : Prop :=
  (r.a = .listen → r.port = some false) ∧ (r.b = .listen → r.port = some true) ∧
  r.a.isLinked = r.b.isLinked ∧ (r.a.isLinked = true → r.a.unit ≠ r.b.unit)

theorem rinv_step {r : Race} (h : RInv r) (e : REv) : RInv (rstep r e) := by
  unfold RInv at *
  obtain ⟨ha, hb, hl, hu⟩ := h
  rcases e with ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨hf⟩ | ⟨⟩ <;> (try cases i) <;>
    simp only [rstep, rprobe] <;>
    (repeat' split) <;> simp_all [AP.isLinked, AP.unit] <;>
    (repeat' split) <;> simp_all [AP.isLinked, AP.unit]

/-- a2e038f82: two instances never both host and never pair as the same unit. -/
theorem race_inv {r : Race} (h : RReach r) : RInv r := by
  induction h with
  | init => simp [RInv, AP.isLinked]
  | step e _ ih => exact rinv_step ih e

/-- Symmetric start: both probe, both reach the bind; the loser's bind fails
    on the winner's listener and its next probe pairs. -/
theorem ok_symmetric_start_pairs :
    let r := rrun {} [.open false, .open true, .probe false, .probe true, .probe false, .probe true,
                      .probe false, .probe true, .bind false, .bind true, .probe true]
    r.a = .linked 0 ∧ r.b = .linked 1 := by decide

/-- After a session the host's end of 47810 sat in TIME_WAIT (30.9 s
    measured), so neither instance could auto-host: both showed "Waiting to
    pair..." until it expired. A delay, not a deadlock
    (`ok_repair_after_time_wait`). -/
theorem bug_repair_waits_for_time_wait :
    let r := rrun {} [.open false, .open true, .probe false, .probe false, .probe false, .bind false,
                      .probe true, .endSession true,
                      .open false, .open true, .probe false, .probe false, .probe false,
                      .probe true, .probe true, .probe true, .bind false, .bind true]
    r.a = .probe 0 ∧ r.b = .probe 0 ∧ r.port = none ∧ r.tw = true := by decide

theorem ok_repair_after_time_wait :
    let r := rrun {} [.open false, .open true, .probe false, .probe false, .probe false, .bind false,
                      .probe true, .endSession true,
                      .open false, .open true, .twExpire, .probe false, .probe false, .probe false,
                      .bind false, .probe true]
    r.a = .linked 0 ∧ r.b = .linked 1 := by decide

/-- An accept error left A's listener open while A probed again (Part A
    `bug_accept_error_leaks_listener`). A's own probe and B's both connect
    into that backlog, nobody accepts, both windows froze 30 s, and both
    were then stranded on "Waiting to pair...". -/
theorem bug_leaked_listener_freezes_both :
    let r := rrun {} [.open false, .probe false, .probe false, .probe false, .bind false,
                      .acceptErr false, .open true, .probe true, .probe false]
    r.a = .frozen ∧ r.b = .frozen ∧
      (rrun r [.helloTimeout false, .helloTimeout true]).a = .stuck ∧
      (rrun r [.helloTimeout false, .helloTimeout true]).b = .stuck := by decide

/-! ### The code as it is (Rust)

* An accept error closes the listener (`service_setup`).
* `auto_listen` binds with SO_REUSEADDR on POSIX (a second listener is still
  refused, measured above, so the race is still broken, but TIME_WAIT and a
  live session's endpoint no longer block it), and with SO_EXCLUSIVEADDRUSE
  on Windows. -/

def rstepF (r : Race) : REv → Race
  | .bind false =>
      match r.a with
      | .probe n => if n ≥ 3 then (if r.port = none then { r with a := .listen, port := some false }
                                   else { r with a := .probe 0 }) else r
      | _ => r
  | .bind true =>
      match r.b with
      | .probe n => if n ≥ 3 then (if r.port = none then { r with b := .listen, port := some true }
                                   else { r with b := .probe 0 }) else r
      | _ => r
  | .acceptErr false => if r.a = .listen then { r with a := .probe 0, port := none } else r
  | .acceptErr true => if r.b = .listen then { r with b := .probe 0, port := none } else r
  | e => rstep r e

inductive RReachF : Race → Prop where
  | init : RReachF {}
  | step {r} (e : REv) : RReachF r → RReachF (rstepF r e)

/-- The port is held exactly by the listening side; nobody is frozen or stranded. -/
def RSafe (r : Race) : Prop :=
  (r.port = some false ↔ r.a = .listen) ∧ (r.port = some true ↔ r.b = .listen) ∧
  r.a.isLinked = r.b.isLinked ∧ (r.a.isLinked = true → r.a.unit ≠ r.b.unit) ∧
  r.a ≠ .frozen ∧ r.b ≠ .frozen ∧ r.a ≠ .stuck ∧ r.b ≠ .stuck

theorem rsafeF_step {r : Race} (h : RSafe r) (e : REv) : RSafe (rstepF r e) := by
  unfold RSafe at *
  obtain ⟨ha, hb, hl, hu, hfa, hfb, hsa, hsb⟩ := h
  rcases e with ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨i⟩ | ⟨hf⟩ | ⟨⟩ <;> (try cases i) <;>
    simp only [rstepF, rstep, rprobe] <;>
    (repeat' split) <;> simp_all [AP.isLinked, AP.unit] <;>
    (repeat' split) <;> (try simp_all [AP.isLinked, AP.unit]) <;>
    (cases hp : r.port with
     | none => simp_all
     | some x => cases x <;> simp_all)

theorem raceF_reachable {r : Race} (h : RReachF r) : RSafe r := by
  induction h with
  | init => simp [RSafe, AP.isLinked]
  | step e _ ih => exact rsafeF_step ih e

theorem regress_race :
    let r := [REv.open false, .open true, .probe false, .probe false, .probe false, .bind false,
              .probe true, .endSession true,
              .open false, .open true, .probe false, .probe false, .probe false, .bind false,
              .probe true].foldl rstepF {}
    r.a = .linked 0 ∧ r.b = .linked 1 := by decide

end DesktopState.NetLink
