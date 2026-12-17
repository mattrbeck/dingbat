# Lean models of the frontends' state machines

Each file in `WebState/` models one state machine in `web/` (mostly
`web/index.js`), and each file in `DesktopState/` one in the native desktop
app (`rust/crates/dingbat-desktop/src/`). Each states the
properties the code is meant to keep, and proves them, or proves by a
concrete trace that the code does not keep them.

Check everything with `lake build` from this directory (Lean 4.34, no Mathlib),
then `lake env lean AxiomAudit.lean`, which fails if any theorem rests on
`sorry`, `native_decide` or an axiom beyond Lean's standard three. CI runs both
(`.github/workflows/lean.yml`). Check one file with
`lake env lean WebState/<File>.lean`.

### Web (`WebState/`)

| File | Machine |
|---|---|
| `GameLifecycle` | launchRom / loadRom / resumeGame / unloadGame, the hero, resume toast and resuming launches, the hand-off's unload, checkpoints |
| `Handoff` | picking a game up on another device: the session on Drive, the hold-back, the pull's hand-off and Switch, the hero's picture, the checkpoints; Matt's fourteen steps |
| `RunPause` | `paused`, pausing overlays, clip export, picture flights, remote pause, Screen Wake Lock, AudioContext |
| `SavePersistence` | `rom.sav` ↔ `save:<game>`, persistSave, auto-state, checkpoints, the hero's Resume, slots, reset, import |
| `DriveSession` | token renewal (popup and refresh-token broker), sign in/out, the upload queue, the sync lamp |
| `DriveLibrary` | mergeLibrary algebra, tombstones, renames, pull/flush commits across two devices, ROM name clashes between them |
| `Thumbnails` | storeLastFrame, grid picture fetches, object URLs, the picture batch |
| `Modals` | the focus trap, promise-returning prompts, the clip export's progress panel |
| `Netplay` | web/netplay.js signaling, redial ladder, channel race, rollback entry/exit |
| `LinkConsent` | what crosses before the different-game yes, with the friend sending anything at all: the player's state only to a friend on the same game or after the yes, their game only after the yes, the friend's game kept or booted only after it, one HELLO's verdict (proved); the state sent with the HELLO before, and a second HELLO releasing it without the gate (traces). Web, iOS and desktop run the same protocol |
| `LinkPairing` | two players on one code: both clients, the signaling server (dingbat-signaling / server.js) and the network between them; suspension, unseen socket deaths, the pairing deadline |
| `LinkResume` | a dropped link resuming: inputs, the input log and RESUME, pause and 2x across a resume, numbered pause presses agreeing, BYE and the goodbye note, the give-up clock, what each player sees |
| `LinkRedial` | the redial on the retry code: both clients, the server (and its goodbye notes), sockets, the pairing/answer/re-rendezvous timers, suspension |
| `LinkSync` | the sync checks on an online link: fingerprints, a re-sync's proposals, the stop frame, the two states and the restart; an older friend sent nothing new, own games untouched, no frame past the stop (proved), a re-sync back in step and a restart that waits feeding the friend's new input into the old session (traces) |
| `ServiceWorker` | update check, web/sw.js install (the version-probed design, the manifest one and the pointer one, side by side) / activate / fetch (query loads, the DS core's checked lazy files) / Force update (into its own cache, then the pointer; its failed card and Try Again; a failure under an update's coming reload), the updating shield, the wingbeat's wait before every update reload, reload on controllerchange, the update a too-new save state asks for |

`FINDINGS.md` ranks every counterexample the web models found.

### Desktop (`DesktopState/`)

| File | Machine |
|---|---|
| `GameLifecycle` | load_rom and its callers, zip cache, flush on switch/quit, what leaks between games |
| `RunInput` | pause, frame advance, rewind, fast forward, keyboard + pad held state, ImGui capture |
| `SavePersistence` | .sav / .state / .cht / config writes, Save States window, two processes on one file system, torn writes |
| `NetLink` | Link Cable setup, auto-pair race, two processes on one socket, pause/quit/BYE |
| `Settings` | config editor, key/pad capture, BIOS selection, file dialog, config round trip |

`DESKTOP-FINDINGS.md` ranks what they found and maps each web finding to its
desktop form, if any.

## How a model is built

- **One file per machine**, namespace `WebState.<File>`. No imports beyond
  Lean core, so files build independently.
- **State** is a `structure` holding exactly the JS variables (module `let`s,
  IndexedDB keys, DOM flags) the machine reads or writes. Each field's comment
  names the JS variable.
- **Events** are an `inductive`. An `async` function is split at every `await`:
  each segment between awaits is one atomic event, because JS runs a segment
  to completion but anything can run between segments. A call in flight is a
  value in the state (a pending continuation carrying the locals it
  captured), and its resumption is a separate event the scheduler may fire
  at any time, including after other user taps, timers, `visibilitychange`,
  `pagehide`, network responses and other in-flight continuations. Modelling
  an `await` as instantaneous hides exactly the bugs worth finding here.
- **`step : State → Event → State`** (or a `Step` relation when the JS is
  nondeterministic, e.g. a fetch that may succeed or fail). Every branch
  carries a comment with the JS function name and line numbers at the commit
  the model was written against.
- **`Reachable`** is the inductive closure of `step` from `init`.
- **The desktop has no awaits.** Its one loop runs fixed phases (emulate,
  pending states, SDL events, link service, present with ImGui), so a desktop
  model is a program counter over those phases: SDL events land only in the
  input phase, ImGui clicks only when ImGui draws. The nondeterminism moves
  to the environment (a write that fails, stops part-way or is cut by power
  loss; a peer that sends anything or vanishes; a second dingbat process
  sharing the files). In the packaged build a panic in a core's work closes
  that game (`app_fault.rs` `core_fault`, a fault event in the models); one
  anywhere else ends the app. The crash states the models keep are the
  deleted Nim's uncaught exceptions, the record of their `bug_*` traces.

## What gets proved

- **Invariants**: `Inv init`, `Inv s → Inv (step s e)`, hence
  `Reachable s → Safety s`. Safety properties are the ones the code's
  comments, commit messages or user-facing behaviour promise.
- **Progress**, where it matters, as a state property: e.g. "with nothing in
  flight, the sync lamp is not spinning".
- **Refutations**: when the code does not keep a property it means to, the
  file proves a concrete counterexample: an explicit `List Event` whose run
  from `init` reaches a bad state, checked by `decide`/`rfl`, and named
  `bug_<what>`. The report says whether that trace is reachable in a browser
  and how to reproduce it.
- **Regressions**: once the JS is fixed, the model's `step` follows the fixed
  code (the header names the commit), the invariant the bug broke is proved
  for every reachable state where the model allows, and each `bug_*` trace
  becomes a `regress_*` theorem showing the same trace now ends safely.

No `sorry`, `axiom`, `native_decide` or `admit` anywhere: `lake build` must be
clean for the proofs to mean anything.

## Staying honest

A model is only as good as its match with the JS. Each file's header lists
what it abstracts away and why that does not affect the stated properties.

The models are an audit's snapshot, not a contract every commit keeps; the
regression tests are that. Every bug these models found has a test in
`web/tests/` that replays its trace against the real `web/index.js`, and those
run on every push. `lean.yml` only builds the proofs when `formal/` changes.

To start the next audit, run `node tools/formal/anchors.mjs`. Each model's
`-- @models` lines name the JS functions or Rust items it describes, and `anchors.json`
holds a token hash of each one as it was when the model last matched the
code; comments and whitespace do not count. The script lists the models whose
functions have changed since. Model those machines again from the current
code with the method above, turn any new counterexample into a fix and a test,
then `node tools/formal/anchors.mjs --update <Dir>/<Model>`.
