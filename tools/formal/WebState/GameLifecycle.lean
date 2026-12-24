-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/index.js: addRecentRom applyStateBytes autoStateMatchesSave captureStateBytes dbPutRoomy dismissGameToasts drawPausedHero ensureRuntimeReady flushOutgoingSession flushSoloSave getRomBytes handleRomFile handleZipFile heldGameIsSent installSave isRomLoaded launchRom liveSaveSig loadRom markUpload maybeCheckpoint nextLoadGen offerAutoResume openLibraryGame persistAutoState persistSave pullSyncInner putMatchingSession putSession refreshHero resumeGame resumeSessionFor showMainMenu storeCheckpoint storeLastFrame takeCheckpoint takeHandoff touchRecent unloadGame writeSyncBytes on:drop on:visibilitychange
-- @models web/netplay.js: launchNetRom
-- @models rust/crates/dingbat-em/src/dingbat_wasm.rs: init_from_emscripten wasm_flush_save
-- @models rust/crates/dingbat-core/src/gb/gb.rs: handle_saves mbc_save mbc_load
-- @models rust/crates/dingbat-core/src/gb/mbc/mbc.rs: load_cartridge
-- @models rust/crates/dingbat-core/src/gba/gba.rs: handle_saves new_storage
-- @models rust/crates/dingbat-core/src/gba/storage.rs: write_save
-- @models rust/crates/dingbat-core/src/solo.rs: write_save

/-
# The game lifecycle: loading, switching, closing and resuming a game

Models `web/index.js` at 62a2953bf: the table's line numbers are at that
commit, a line number in the text or on a branch of `step` at 5ea4d552. A
switch or a close waits for the outgoing game's session
(`flushOutgoingSession`): two tries, then the player is asked, and Leave gets
them out whatever fails (`leave_always_loads`, `leave_always_closes`), Stay
leaves everything as it was (`stay_loses_nothing`). A session goes in only
over the battery it was taken with (`session_put_matches`,
`persistAuto_battery`). A game boots on the save stored as it boots, one it
stored itself while being started again included (`boot_on_stored_save`), and
a battery `lastSaveSig` calls stored is (`sig_names_stored`).

What changed between 03f88d6c and 53a5d16c is listed below. The model
was written at dd7ba741f, re-checked against the fix round ending "web: flush
the solo core wherever its file is read; Reset, Delete and Import retire a
waiting quota retry", and remodelled at 03f88d6c, where the paused card has
become the hero (its paused mode), a launch from the home screen can go back
into the game's session at the boot (`launchRom`'s `resume`), going home
stores the session and the save at once, a hidden tab stores the save too, a
pull can hand the game in memory over to a newer copy from another device,
and a checkpoint stores the session every minute of play. The eight
dd7ba741f counterexamples are replayed here against the code as `regress_*`
theorems.

Caught up to 5ea4d552. The modelled functions that changed since 03f88d6c,
none of which changes a behaviour this model describes (no state, event or
step changed):
* `dbPutRoomy` (6235-6262, 87eea59f): any quota retry asks `superseded()`
  before it puts again (`retried`); the quota path is not modelled here.
* `on:drop` (12128-12140, fbdb7975): a file dropped while a clip records is
  refused with a toast; clips are not modelled, and the refusal only removes
  an `openFile`.
* `pullSyncInner`'s write segment (4500, bfe5d5c5) skips a game this session
  renamed away from (`renamedAway`); renames are not modelled, so the set is
  always empty here, and a skip only removes a `pullW` write.
* `storeCheckpoint` (8409-8437, 87eea59f) asks its `stale()` check again
  after `await persistSave` (8422), and `takeHandoff` (4184-4188, bfe5d5c5)
  raises the game's session epoch before its first await, so a checkpoint
  packing at a Switch is dropped. Both only drop session writes, which this
  model takes all of (see "The session gates"); which session wins is
  Handoff's and SavePersistence's.

Checked again 2026-12-15 (the core is Rust now; every modelled function that
changed since 5ea4d552). None changes a behaviour modelled here:
* The DS core (`isNdsRomName`, `ndsGameLoaded`): `loadRom`, `installSave`,
  `unloadGame`, `persistSave`, `liveSaveSig`, `takeCheckpoint`,
  `applyStateBytes`, `captureStateBytes` and `drawPausedHero` take a DS
  game's battery and states from the DS core, not `rom.sav`. DS games are
  not modelled: every game here is a GB/GBA `rom.<ext>`. A DS boot neither
  writes nor reads `rom.sav` (`installSave` skips it; the GB/GBA game before
  it was unloaded as before, its file unlinked), and nothing reads that file
  under a DS game's name (`persistSave`, `liveSaveSig` and `takeCheckpoint`
  read the DS core for one).
* A faulted core (`faultStopped`) skips `persistSave`, `persistAutoState`
  and `storeLastFrame`; an update's reload (`appUpdating`) refuses
  `launchRom` and a file. Each only removes writes or launches.
* `handleRomFile` / `handleZipFile`: storage, `placeRom` (a name clash is
  renamed or replaced, renames not modelled) and `addRecentRom` before
  `ensureRuntimeReady`; the token is still taken at the call and checked
  once after the awaits, before `loadRom`. `openLibraryGame` may wait for a
  boot pull first (`holdForBootPull`, taking the token at the tap when it
  waits); `on:drop` takes several files (`takeFiles`). Same shape: `openFile`.
* `addRecentRom`, `touchRecent`, `storeLastFrame`: thumbnail bookkeeping
  (`clearThumbsBlank`, a blank frame not stored); `markUpload` skipped DS
  games (`driveExcluded`, until 2bd23963: below); `pullSyncInner` settles ROM name clashes
  (renames, not modelled) and may queue the loaded game's picture (not
  its save); `dbPutRoomy` frees a held link ROM first (quota not modelled);
  `resumeGame` / `showMainMenu` hold a relay pause (RunPause);
  `ensureRuntimeReady`, `writeSyncBytes`: UI and record cleaning.

Checked again 2026-12-16 (the fixes of FINDINGS.md's "Fixed (2026-12-16)").
None changes a behaviour modelled here: `handleRomFile` / `handleZipFile`
add the file through `placeRom`, which waits its turn behind other adds
(`oneRomAdd`) and calls `addRecentRom` itself: more awaits before the same
token check, still `openFile`; `pullSyncInner`'s rename pass may move a
different game here aside (renames not modelled) and its hand-off skips a
game held by a name clash (one hand-off fewer); `storeCheckpoint` under a
core fault puts no session whose battery is not stored (one write fewer).

Checked again against 2bd23963 (2026-12-16, DS games sync to Drive). None
changes a behaviour modelled here: `markUpload` takes every game's keys
(DS games are not modelled); `loadRom` no longer toasts that DS games stay
here; `unloadGame` of a DS game schedules a flush when files are queued
(DS games are not modelled). `pullSyncInner` keeps a save here that is
neither the last synced nor Drive's aside before its write segment
(`keepOldSave`: two IndexedDB requests and the `oldsave:` record, not a
file here); the write segment's checks (the game neither loaded nor
loading, then the write) are as before, so `pullW` stands for it. What the
keep buys and misses is `DriveLibrary.Keep`'s.
Checked again against 53a5d16c (2026-12-16): the pull keeps nothing for a
game loaded or loading when its download ends (no awaits then before the
write segment's check, which skips the write in the same segment), and
stamps a keep past the record there (`keepReplacedSave`): a write fewer, and
the same `pullW` otherwise.
Checked again against 25fa12b58 (2026-12-16, the Rust cleanup): the solo
machine is one enum (dingbat-core solo.rs `Solo`), so `wasm_flush_save` is
`Solo::write_save`, which is GB `mbc_save` or GBA `write_save` as before. A
pure move: no state, event or step changed.

| JS                                             | lines        |
|------------------------------------------------|--------------|
| `launchRom` (takes the load token; W after     | 8293-8325    |
|   `getRomBytes`; the session                   |              |
|   `resumeSessionFor`: dbGet stateauto, then    | 11356-11365  |
|   `autoStateMatchesSave`'s dbGet save;         | 11348-11350  |
|   L after `touchRecent`)                       |              |
| library tile click -> `openLibraryGame`        | 8902-8911    |
|   (resume-if-loaded shortcut; `resume` is the  |              |
|   "library-open" setting; a Drive-only tile    |              |
|   takes the token at the tap, `fetchTileGame`, | 9094-9150    |
|   and launches after its download only if no   |              |
|   later tap took it)                           |              |
| the hero: Resume / picture (`heroPrimary`,     | 17677-17683  |
|   paused mode -> resumeFromHero -> resumeGame, |              |
|   closed mode -> launchRom resume), X          |              |
| `handleZipFile` / `handleRomFile` (open, drop) | 15211-15268  |
| `loadGen` / `loadingName` / `nextLoadGen`      | 14633-14641  |
| `loadRom`: L0 (flushOutgoingSession, then      | 14779-14979  |
|   storeLastFrame), L2 persistSave, L3          |              |
|   (loadingName 14835, dbGet save:), L4 (ROM +  |              |
|   installSave + init + names + the chosen      |              |
|   session, one segment), L5 (after             |              |
|   restoreCheats)                               |              |
| `flushOutgoingSession`                         | 10504-10518  |
| `putMatchingSession` / `putSession`            | 10522-10536  |
| `flushSoloSave` / `persistSave` /              | 9452-9540    |
|   `installSave`                                |              |
| `persistAutoState` / `liveSaveSig`             | 10538-10608, |
|                                                | 11339-11345  |
| `offerAutoResume` + the Resume toast action    | 11387-11410  |
| `pushToast` (an offer's tap handler);          | 9718-9772,   |
|   `dismissGameToasts`                          | 9795-9797    |
| `maybeCheckpoint` / `takeCheckpoint` /         | 10761-10842  |
|   `storeCheckpoint`                            |              |
| `showMainMenu` (go home) / `resumeGame`        | 17195-17239  |
| `drawPausedHero` / `refreshHero` (from         | 17581-17602, |
|   `refreshHomeRecent` after its awaits)        | 17663-17674  |
| `unloadGame`: U0 (flushOutgoingSession, then   | 17920-17974  |
|   storeLastFrame), U2 (flush, detach, unlink:  |              |
|   one segment)                                 |              |
| 5 s autosave and `watchBattery`, `beforeunload`, | 21891-21953 |
|   `visibilitychange` (hidden), `pagehide`      |              |
| `pullSyncInner` (its hand-off: the check after | 5063-5466,   |
|   `heldGameIsSent`'s read, then `takeHandoff`; | 4964-4992    |
|   its per-save download: checks before and     |              |
|   after, then the write)                       |              |
| `flushSyncInner`'s upload (blind for saves: no | 4567-4830    |
|   remote modifiedTime check)                   |              |
| RAF `tick` (runs the core whenever !paused)    |              |
| core: `initFromEmscripten` (dingbat-em `init_from_emscripten`) reads        |
|   `rom.<ext>` and `rom.sav` (gb `load_cartridge` -> `mbc_load`, gba          |
|   `new_storage`) and flushes no outgoing core; the cores flush dirty cart    |
|   RAM to `rom.sav` once per frame (`handle_saves` -> gb `mbc_save`, gba      |
|   `write_save`), and on demand (`wasm_flush_save` -> solo.rs `write_save`)   |

## State

Exactly the variables these functions read or write (see the field comments).

## Abstractions, and why they do not affect the stated properties

* **Games**: three names `A B C`, all with the same extension. Every game is
  the one FS file `"rom" + ext`, and `stripExt` maps `rom.gba`, `rom.gb` and
  `rom.gbc` all to the one battery file **`rom.sav`**, so `fsSav` is one slot
  for every game (true for mixed systems too); `fsRom` is one slot per
  extension, modelled as one slot. The ROM is written at the boot (loadRom's
  `opts.rom`), with the save, in the segment that builds the core.
* **Save bytes** are a `Sav` = (the game whose code produced them, a version
  number that is fresh at each production). Two saves are equal iff their bytes
  are, so `saveSignature` is the identity (no FNV collisions).
* **Cart RAM = `rom.sav`.** The cores flush dirty RAM to `rom.sav` once per
  frame, but a paused core runs no frames (a state loaded while paused leaves
  its RAM in the core only). Every reader of the loaded game's `rom.sav`
  flushes the core first (`flushSoloSave` 7507 -> `wasm_flush_save`:
  persistSave 7514, `liveSaveSig` 8824 for persistAutoState's signature, the
  Resume check and the boot's session check, `takeCheckpoint` 8389), and
  unloadGame's flush runs while the game is still named, so what every one of
  them reads is the core's RAM. The model therefore writes the file at the RAM
  write (`gameSave`) and at a snapshot apply (restoring marks RAM dirty);
  SavePersistence models the dirty flag and the flush themselves
  (`switch_persists_dirty_ram`, `close_persists_dirty_ram`).
* **IndexedDB**: every `dbGet`/`dbPut` is a one-request transaction on one store,
  so IDB runs them in issue order: a request's effect is taken at the segment
  that issues it, and the `await` on it is a separate event. `dbPutRoomy`'s
  quota path (checkpoints evicted first, then ROMs, a retry dropped once
  superseded) is not modelled (SavePersistence has it).
* **Toasts** never expire (the offer lasts 8 s) and are never de-duplicated:
  that only adds behaviour (safety proofs stay sound). Going home dismisses
  the game's toasts (`dismissGameToasts`, 13627), the Resume offer among them.
* **Scheduling is free**: any pending continuation may fire next. That is a
  superset of what a browser does, so the proofs cover every real order.
* **The outgoing session.** A switch or a close waits for the session's put
  (`Pend.out`), and `fail` is that put refused: no room after `putSession`'s
  evictions, an aborted transaction, or a battery that is not the stored one
  (which the model also finds for itself). Main Menu and a page being hidden
  wait for nothing: their session is taken as put with its battery, and one
  that fails is one write fewer (it is tried again at the switch, whose
  capture the model takes afresh where the code may wait for the same put,
  `unstoredSnap`). The question's own wait is `Pend.ask`, `fire` its Leave
  and `fail` its Stay. `persistSave`'s own failures are SavePersistence's:
  neither a load nor a close looks at its answer. Nor are the deletes and
  imports that take a number for a save (`retireSavePuts`) here: every
  number is a put's, and every put marks its save for Drive.
* **The session gates.** `persistAutoState` skips the capture when nothing
  ran since its last snapshot of this game (`sessionMoved` / `sessionSnapFor`,
  with no checkpoint in flight: the capture would equal the last
  one taken of this game, already stored) or the game is a held
  boot screen (`sessionHeldFor`, set by `refuseState` for a session too new
  for this build, which this model's core never refuses); `storeCheckpoint`
  drops a checkpoint a newer snapshot, a delete, a reset, a rename or a
  hand-off overtook (`currentSnapshot`, asked before its battery persist,
  after it, and in the session put's own transaction). Each only removes writes. The model
  takes every write, and folds the checkpoint's persist and session write
  into one segment.
* **The last gasp** (`leaveLastGasp` 8721 at hide/pagehide/beforeunload,
  `takeLastGasp` 8737 at a later boot) is a localStorage copy of the snapshot
  `persistAutoState` just took and of the battery it was taken with, both of
  the game in memory, written back under that game's name: the writes it
  copies are modelled, and its later copy writes the same game's bytes under
  the same game's name.
* **Moments** (Save Center's `resumeMoment`: an earlier moment forced in at
  the boot with its battery, `prepareMoment` first keeping the newer save
  aside) and a too-new session (`refuseState`) are separate entry points, not
  modelled: a moment is a snapshot of the same game (`rom`/`ram`/`sig` its
  own), so its boot keeps `cur_coherent`, and it is not the Resume
  `resume_keeps_battery` speaks of. The launch and its transaction are
  SavePersistence's (`moment_keeps_replaced_battery`), which reaches it
  through the same `flushOutgoingSession`.
* **Frames / pictures / cheats / audio / clips / brand and picture flights**:
  no state these properties read. A flight holds `paused` for the animation
  after `resumeGame` or the boot and then lets it go (RunPause); that only
  delays frames. `storeLastFrame`'s await is kept as an interleaving point;
  `restoreCheats`' await is the L5 split; `sessionPicFor`'s await is folded
  into `touchRecent`'s.
* **The reset button** is `openFile` of the game in memory without the Resume
  offer (`loadRom` of the same name).
* **Link, rollback, netplay**, save import, the per-game
  menu's Delete/Remove/Reset, "library pictures" and renames are not modelled:
  every persist path returns early in the link modes (and loadRom abandons a
  load a link session overtook, Netplay.lean), and the others are separate
  entry points (Reset and import detach the game and take the load token
  too; SavePersistence models them). The SIO link path's boot (`launchNetRom`,
  netplay.js) mirrors loadRom's L3/L4: it takes the token, reads the save, and
  names its game only in the segment that installs the save and inits the core.
* **Drive**: one remote copy of `save:g` and the per-file `syncState.sigs`
  (`synced`); another device writing a newer save is `remoteSave`. A page load
  (`reload`) keeps IndexedDB and Drive and drops everything else. The
  hand-off (`handRead` + its continuation) is the pull letting the game in
  memory go, at home, with its battery the stored save (`heldGameIsSent`),
  and landing Drive's save in its place: `takeHandoff` -> `unloadGame({
  flushSave: false, picture: false })` reaches its detach with no await, and
  the save is the first file `handoffNews` lists (`HANDOFF_KEYS` 4141), so
  its put is issued in the same run. Its other checks (`sessionMoved`, the
  upload queue, `stillHeld`) only remove behaviours; the session it lands is
  Handoff.lean's.
* `fresh`, `gFlow`, `gIsLoad` are proof-only (ghost) fields.

## Contents

* `step`: the code. Kept, for every reachable state (`Reachable`, arbitrary
  interleavings): `save_owner`, `auto_owner`, `cur_coherent`, `ui_agree`,
  `resume_keeps_battery`, `boot_resume_keeps_battery`,
  `boot_on_stored_save`, `sig_names_stored`,
  `pull_blocked_during_load`, `stale_noop`, `stale_out`, `every_trace`; what
  leaving a game does (above); and the one-step
  facts `tap_loaded_resumes`, `unload_flush_keyed_by_outgoing`,
  `resume_applies_only_matched`, `handoff_drops_only_stored`.
* The dd7ba741f counterexamples, now safe: `regress_stale_sav_inherited`,
  `regress_unload_race_writes_incoming_save`, `regress_double_tap_boots_wrong_rom`,
  `regress_double_tap_resume_point_of_other_rom`,
  `regress_double_tap_overwrites_resume_point`, `regress_pagehide_in_load_gap`,
  `regress_pull_mid_load_loses_remote_save`, `regress_resume_restores_older_battery`.
* `regress_relaunch_session_off_battery`: the game in memory started again,
  and a battery stored between the read and the boot.
-/

namespace WebState.GameLifecycle

inductive G | A | B | C
  deriving DecidableEq, Repr

/-- Battery-save bytes: who wrote them, and which production. -/
structure Sav where
  owner : G
  ver : Nat
  deriving DecidableEq, Repr

/-- A save state (`captureStateBytes`) as `persistAutoState` stores it. -/
structure Snap where
  rom : G              -- the ROM whose core it is (the core's header check)
  ram : Option Sav     -- the cart RAM inside it
  sig : Option Sav     -- `saveSig`: signature of FS rom.sav at capture
  fresh : Bool         -- ghost: the core had not run a frame since boot
  deriving DecidableEq, Repr

/-- What an awaited `persistSave` resumes into. -/
inductive After
  | none
  | l3 (g : G) (t : Nat)
  deriving DecidableEq, Repr

/-- What the outgoing game is being left for. -/
inductive Dest
  | load (g : G) (t : Nat)
  | close (g : G) (t : Nat)
  deriving DecidableEq, Repr

/-- A call in flight, with the locals it captured; `t` is its load token. -/
inductive Pend
  | launchW (g : G) (t : Nat)                 -- launchRom after ensureRuntimeReady/getRomBytes
  | launchR (g : G) (t : Nat)                 -- ...the same, for a launch that resumes (`resume`)
  | sess1 (g : G) (t : Nat) (a : Option Snap) -- resumeSessionFor after its dbGet(stateauto:) (8841)
  | sess2 (g : G) (t : Nat) (a : Snap) (v : Option Sav) -- after autoStateMatchesSave's dbGet (8833)
  | launchL (g : G) (t : Nat)                 -- after touchRecent/addRecentRom: calls loadRom
  | out (x : Dest) (o : G) (a : Snap) (d again : Bool)
      -- flushOutgoingSession awaiting persistAutoState: `a`, of game `o`, still to be put; `d`:
      -- lastSaveSig named its battery at the capture; `again`: one more try is left
  | ask (x : Dest)                            -- "Leave without saving your place?"
  | l2 (g : G) (t : Nat)                      -- after `await storeLastFrame`
  | l3 (g : G) (t : Nat)                      -- after `await persistSave(outgoing)`
  | l4 (g : G) (t : Nat) (v : Option Sav) (q : Nat)
      -- after the dbGet of save:g (value v), read when `persistSeq` was q
  | l5 (g : G) (t : Nat)                      -- after `await restoreCheats()`
  | offer1 (n : G) (a : Option Snap)          -- offerAutoResume after dbGet(stateauto:)
  | offer2 (n : G) (a : Snap) (v : Option Sav) -- after autoStateMatchesSave's dbGet
  | res1 (n : G) (a : Snap) (v : Option Sav)  -- the Resume tap, after its dbGet
  | u2 (g : G) (t : Nat)                      -- after `await storeLastFrame`
  | psDone (g : G) (d : Sav) (k : After) (n : Nat)
      -- persistSave after its dbPutRoomy, which took the number n
  | pullW (g : G) (d : Sav)                   -- pull: driveDownload came back with d
  | hand (g : G) (t : Nat) (v : Option Sav)   -- the pull's hand-off after heldGameIsSent's dbGet
  | ckpt (g : G) (a : Snap)                   -- a checkpoint, packed in the worker, landing
  deriving DecidableEq, Repr

structure St where
  cur : Option G           -- currentOriginalName (currentRomName is non-null iff this is)
  paused : Bool            -- paused
  hasGame : Bool           -- body.has-game
  running : Bool           -- body.running (hides #home: tiles, card, hero)
  card : Option G          -- the hero in its paused mode (heroCard.dataset.mode "paused"),
                           --   naming heroName
  fsRom : Option G         -- FS "rom.<ext>"
  fsSav : Option Sav       -- FS "rom.sav" (= the core's cart RAM, see header)
  core : Option G          -- the ROM the core was last initFromEmscripten'd with
  coreRam : Option Sav     -- the core's cart RAM
  fresh : Bool             -- ghost: no frame run since the last init
  idb : G → Option Sav     -- IndexedDB "save:<g>"
  auto : G → Option Snap   -- IndexedDB "stateauto:<g>"
  lastSig : Option (G × Sav) -- lastSaveSigKey / lastSaveSig
  seq : G → Nat            -- persistSeq: the last number a put of save:<g> took
  drive : G → Option Sav   -- Drive's "save:<g>"
  synced : G → Option Sav  -- syncState.sigs["save:<g>"]
  dirty : G → Bool         -- markUpload("save:<g>") queued
  toasts : List (G × Snap) -- live "Last session saved — Resume" offers
  pend : List Pend         -- continuations in flight
  clock : Nat              -- source of fresh save versions
  loadGen : Nat            -- loadGen
  loading : Option G       -- loadingName
  gFlow : G                -- ghost: the game of the flow holding the current token
  gIsLoad : Bool           -- ghost: ...and whether that flow is a load
  ldSess : Option Snap     -- that load's `session` (launchRom's local, loadRom's opts.resume)
  ldSkip : Bool            -- ...and its `skipResumeOffer`

def init : St where
  cur := none
  paused := false
  hasGame := false
  running := false
  card := none
  fsRom := none
  fsSav := none
  core := none
  coreRam := none
  fresh := false
  idb := fun _ => none
  auto := fun _ => none
  lastSig := none
  seq := fun _ => 0
  drive := fun _ => none
  synced := fun _ => none
  dirty := fun _ => false
  toasts := []
  pend := []
  clock := 0
  loadGen := 0
  loading := none
  gFlow := .A
  gIsLoad := false
  ldSess := none
  ldSkip := false

inductive Ev
  | tap (g : G)        -- library tile tap, "library-open" = "save" (#home visible)
  | tapResume (g : G)  -- the same with "resume" (the default), or the closed hero
  | openFile (g : G)   -- file picker, drag-drop, add tile, zip (handleRomFile)
  | goHome             -- showMainMenu
  | resume             -- the hero's Resume / picture in its paused mode (resumeGame)
  | closeCard          -- the hero's X: unloadGame()
  | heroRender         -- refreshHomeRecent reaches refreshHero (after its awaits)
  | frame              -- RAF tick runs a frame
  | gameSave           -- the running cart writes its battery RAM
  | tick               -- the 5 s autosave interval
  | hide               -- visibilitychange to hidden
  | pagehide           -- pagehide / beforeunload
  | toastTap (i : Nat) -- tap the i-th Resume offer
  | remoteSave (g : G) -- another device uploads a newer save:g
  | pullCheck (g : G)  -- pullSyncInner reaches Drive's save:g
  | upload (g : G)     -- flushSyncInner uploads save:g
  | reload             -- a new page load: IDB and Drive survive
  | handRead (g : G)   -- the pull's hand-off reads save:g (heldGameIsSent's dbGet)
  | ckpt               -- maybeCheckpoint from a running tick: takeCheckpoint
  | fire (i : Nat)     -- the scheduler resumes the i-th continuation (Leave, to the question)
  | fail (i : Nat)     -- ...the i-th's session was not stored; Stay, to the question
  deriving DecidableEq, Repr

/-! ## Shared segments -/

def upd {β : Type} (f : G → β) (g : G) (v : β) : G → β :=
  fun h => if h = g then v else f h

def push (s : St) (p : Pend) : St := { s with pend := s.pend ++ [p] }

def pushAfter (s : St) : After → St
  | .none => s
  | .l3 g t => push s (.l3 g t)

/-- `persistSave(romName, g)` up to its first await (7514-7524): read FS
rom.sav synchronously; nothing, or the signature last written for `g`, returns;
otherwise it takes the next number and the dbPutRoomy is issued; markUpload
follows its await, and lastSig too unless a later put has a newer number. -/
def persistSave (s : St) (g : G) (k : After) : St :=
  match s.fsSav with
  | none => pushAfter s k
  | some d =>
    if s.lastSig = some (g, d) then pushAfter s k
    else push { s with idb := upd s.idb g (some d), seq := upd s.seq g (s.seq g + 1) }
      (.psDone g d k (s.seq g + 1))

/-- `persistAutoState(persistSave(...))` where nobody waits for it (Main Menu,
a page being hidden or closed): no name or no core returns; the snapshot, with
the signature of FS rom.sav, is put once its battery is
(`persistAuto_battery`). -/
def persistAuto (s : St) : St :=
  match s.cur, s.core with
  | some g, some r =>
    let a : Snap := { rom := r, ram := s.coreRam, sig := s.fsSav, fresh := s.fresh }
    { s with auto := upd s.auto g (some a) }
  | _, _ => s

/-- `resumeGame`: a choice of game like a tap, so it takes the load token
(`nextLoadGen`), and a load another tile started stands down. -/
def resumeGame (s : St) : St :=
  if s.cur.isSome then
    { s with paused := false, running := true, loadGen := s.loadGen + 1, loading := none }
  else s

/-- `offerAutoResume` up to its first await (8870-8876). -/
def offerStart (s : St) : St :=
  match s.cur with
  | none => s
  | some n => push s (.offer1 n (s.auto n))

/-- `x`, or `y` when `x` is nothing. -/
def orKeep (x y : Option Sav) : Option Sav :=
  match x with
  | some d => some d
  | none => y

/-- `applyStateBytes`; the core rejects a state for another ROM (WRONG_ROM).
Restored cart RAM is dirty, so it reaches rom.sav. -/
def applyState (s : St) (a : Snap) : St :=
  if s.core = some a.rom then
    { s with coreRam := a.ram, fsSav := orKeep a.ram s.fsSav, fresh := a.fresh }
  else s

/-- `showMainMenu`: the game's toasts go, the save and the session it was
taken with are stored at once, and `drawPausedHero` puts the hero in its
paused mode. -/
def goHome (s : St) : St :=
  match s.cur with
  | none => s
  | some c =>
    let s1 := persistAuto (persistSave { s with paused := true, toasts := [] } c .none)
    { s1 with running := false, card := if s.core.isSome then some c else none }

/-- The RAF tick runs the core whenever `!paused`. -/
def frame (s : St) : St :=
  if !s.paused && s.core.isSome then { s with fresh := false } else s

def gameSave (s : St) : St :=
  match s.paused, s.core with
  | false, some r =>
    let d : Sav := ⟨r, s.clock⟩
    { s with coreRam := some d, fsSav := some d, clock := s.clock + 1, fresh := false }
  | _, _ => s

/-- The 5 s interval (16065-16071). -/
def tick (s : St) : St :=
  match s.cur with
  | some g => persistSave s g .none
  | none => s

/-- `pagehide` / `beforeunload` / `visibilitychange` to hidden: persistSave, and
persistAutoState waiting for it. -/
def pagehide (s : St) : St :=
  match s.cur with
  | some g => persistAuto (persistSave s g .none)
  | none => s

def remoteSave (s : St) (g : G) : St :=
  { s with drive := upd s.drive g (some ⟨g, s.clock⟩), clock := s.clock + 1 }

/-- `flushSyncInner`'s upload of save:g (3963-3975): re-uploads whenever the
bytes differ from the last synced signature. No remote-version check. -/
def upload (s : St) (g : G) : St :=
  if s.dirty g then
    match s.idb g with
    | some d =>
      if some d ≠ s.synced g then
        { s with drive := upd s.drive g (some d), synced := upd s.synced g (some d),
                 dirty := upd s.dirty g false }
      else { s with dirty := upd s.dirty g false }
    | none => { s with dirty := upd s.dirty g false }
  else s

/-- A new page load: the JS heap, the MEMFS and every continuation are gone. -/
def reload (s : St) : St :=
  { init with idb := s.idb, auto := s.auto, drive := s.drive, synced := s.synced,
              dirty := s.dirty, clock := s.clock, loadGen := s.loadGen }

/-- The pull's per-save write (4501-4503): written when its signature differs
from the last synced one. -/
def pullWrite (s : St) (g : G) (d : Sav) : St :=
  if some d ≠ s.synced g then
    { s with idb := upd s.idb g (some d), synced := upd s.synced g (some d) }
  else s

def toastTap (s : St) (i : Nat) : St :=
  match s.toasts[i]? with
  | none => s
  | some (n, a) =>
    -- pushToast's onclick: dismiss, then fn(); fn checks the name and awaits
    -- autoStateMatchesSave (8881-8885)
    let s := { s with toasts := s.toasts.eraseIdx i }
    if s.cur = some n then push s (.res1 n a (s.idb n)) else s

/-! ## The code (`step`)

1. **Load token.** A tile tap, a file open and a close take `nextLoadGen()`
   synchronously (which also clears `loadingName`); every continuation of
   launchRom/handleRomFile/loadRom/unloadGame returns when `gen !== loadGen`.
2. **The game is named only when the core holds it.** loadRom sets
   `loadingName` and reads `save:<g>`, then in one synchronous segment writes
   the ROM, installs the save (writes `rom.sav`, or unlinks it when there is
   none; `lastSaveSig` := what was read), runs `initFromEmscripten` (which no
   longer flushes the outgoing GB core), clears `loadingName` and names the
   game, `paused = false`, `has-game running`.
3. **unloadGame** calls persistSave (its flush and FS read are synchronous,
   and run while the game is still named), then detaches and unlinks, in the
   same segment.
4. **Resume** re-checks the snapshot's signature against FS rom.sav, the live
   battery, synchronously just before `applyStateBytes`.
5. **The pull** treats `loadingName` as loaded, and re-checks after the
   download, just before writeSyncBytes.
6. **A launch that resumes** reads the session and checks it against the
   stored save before its boot, and the boot applies it only if it was taken
   with the battery it just installed (`liveSaveSig`, 11782).
7. **The hand-off** lets the game in memory go only at home and with its
   live battery the stored save, without a flush, and lands Drive's save.
-/

def bump (s : St) (g : G) (isLoad : Bool) (skip : Bool := false) : St :=
  { s with loadGen := s.loadGen + 1, loading := none, gFlow := g, gIsLoad := isLoad,
           ldSess := none, ldSkip := skip }

/-- loadRom L3 (11752-11758): `loadingName = name`, dbGet(save:name) issued. -/
def l3Seg (s : St) (g : G) (t : Nat) : St :=
  push { s with loading := some g } (.l4 g t (s.idb g) (s.seq g))

def Dest.tok : Dest → Nat
  | .load _ t | .close _ t => t

/-- `flushOutgoingSession` said yes: the last picture is on its way, unless a
later load or close has taken the token. -/
def goOn (s : St) (x : Dest) : St :=
  if x.tok = s.loadGen then
    push s (match x with | .load g t => .l2 g t | .close g t => .u2 g t)
  else s

/-- One try of `flushOutgoingSession`: persistAutoState captures, and persists
the battery first unless `lastSaveSig` says it is stored. -/
def flushOut (s : St) (x : Dest) (again : Bool) : St :=
  match s.cur, s.core with
  | some o, some r =>
    let d := decide (s.fsSav = none ∨ s.lastSig = s.fsSav.map (fun b => (o, b)))
    push (if d then s else persistSave s o .none)
      (.out x o { rom := r, ram := s.coreRam, sig := s.fsSav, fresh := s.fresh } d again)
  | _, _ => goOn s x

/-- The try failed: once more, then the player is asked. -/
def outFailed (s : St) (x : Dest) (again : Bool) : St :=
  if x.tok = s.loadGen then (if again then flushOut s x false else push s (.ask x)) else s

/-- loadRom L0: with a game in, flushOutgoingSession; else straight to L3. -/
def loadStart (s : St) (g : G) (t : Nat) : St :=
  if s.cur.isSome then flushOut s (.load g t) true else l3Seg s g t

/-- loadRom L4 (11759-11828): ROM, save, core, names, and the session the
launch chose (11781-11789: applied only if taken with the battery just
installed): one segment. -/
def l4Boot (s : St) (g : G) (v : Option Sav) : St :=
  { s with fsRom := some g, fsSav := v, core := some g, coreRam := v, fresh := true,
           lastSig := v.map (fun d => (g, d)), loading := none, cur := some g,
           paused := false, hasGame := true, running := true }

def l4Seg (s : St) (g : G) (t : Nat) (v : Option Sav) : St :=
  let s2 := match s.ldSess with
    | some a => if a.sig = v then applyState (l4Boot s g v) a else l4Boot s g v
    | none => l4Boot s g v
  push s2 (.l5 g t)

/-- unloadGame U2 (14341-14372): flush, detach, unlink, pause, one segment. The
hero keeps its paused mode until the library's next render (`heroRender`). -/
def u2Seg (s : St) (g : G) : St :=
  let s1 := persistSave s g .none
  { s1 with cur := none, fsSav := none, paused := true, hasGame := false, running := false }

/-- The pull's hand-off (4378-4380 -> takeHandoff 4184 -> unloadGame with no
flush and no picture, which takes the token, 14331, and detaches with no
await, then the save's put): the game in memory is let go and Drive's save
lands in its place. -/
def handSeg (s : St) (g : G) : St :=
  let s1 := { bump s g false with cur := none, fsSav := none, paused := true, hasGame := false,
                                  running := false }
  match s.drive g with
  | some d => { s1 with idb := upd s1.idb g (some d), synced := upd s1.synced g (some d) }
  | none => s1

def fire (s : St) : Pend → St
  | .launchW g t => if t = s.loadGen then push s (.launchL g t) else s
  | .launchR g t => if t = s.loadGen then push s (.sess1 g t (s.auto g)) else s  -- 8841
  | .sess1 g t a =>                                                 -- no check inside (8842-8843)
    match a with
    | none => if t = s.loadGen then push s (.launchL g t) else s    -- 6531
    | some a => push s (.sess2 g t a (s.idb g))                     -- 8833
  | .sess2 g t a v =>                                               -- 8843, 6531
    if t = s.loadGen then push { s with ldSess := if a.sig = v then some a else none } (.launchL g t)
    else s
  | .launchL g t => if t = s.loadGen then loadStart s g t else s
  | .out x o a d again =>           -- the session goes in only over its own battery
    if d = true ∨ s.idb o = a.sig then goOn { s with auto := upd s.auto o (some a) } x
    else outFailed s x again
  | .ask x => goOn s x
  | .l2 g t =>                                                      -- 11751: args read now
    if t = s.loadGen then
      match s.cur with
      | none => s
      | some c => persistSave s c (.l3 g t)
    else s
  | .l3 g t => if t = s.loadGen then l3Seg s g t else s
  | .l4 g t v q =>                  -- a put of it was issued since the read: read again
    if t = s.loadGen then (if s.seq g = q then l4Seg s g t v else push s (.l4 g t (s.idb g) (s.seq g)))
    else s
  | .l5 _ t =>                                                       -- 11829-11830, 11843
    if t = s.loadGen then (if s.ldSkip then s else offerStart s) else s
  | .offer1 n a =>                                                  -- 8877
    match a with
    | none => s
    | some a => if s.cur = some n then push s (.offer2 n a (s.idb n)) else s
  | .offer2 n a v =>                                                -- 8878-8879
    if a.sig = v ∧ s.cur = some n then { s with toasts := s.toasts ++ [(n, a)] } else s
  | .res1 n a v =>                                                  -- 8885-8891
    if a.sig = v ∧ s.cur = some n ∧ a.sig = s.fsSav then applyState s a else s
  | .u2 g t => if t = s.loadGen then u2Seg s g else s               -- 14341
  | .psDone g d k n =>
    pushAfter { s with lastSig := if s.seq g = n then some (g, d) else s.lastSig,
                       dirty := upd s.dirty g true } k
  | .pullW g d => if s.cur = some g ∨ s.loading = some g then s else pullWrite s g d -- 4489 (4496, 4500 only drop it)
  | .hand g t v =>                                                  -- 4171-4174, 4378-4380
    if t = s.loadGen ∧ s.cur = some g ∧ s.running = false ∧ s.fsSav = v then handSeg s g else s
  | .ckpt g a =>                    -- storeCheckpoint (its stale() checks only drop the write)
    let s1 := if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
      then persistSave s g .none else s
    if s1.idb g = a.sig then { s1 with auto := upd s1.auto g (some a) } else s1

/-- The answer a continuation dreads. Stay ends the switch or the close where
it stood; the others are not modelled failing. -/
def failP (s : St) : Pend → St
  | .out x _ _ _ again => outFailed s x again
  | .ask _ => s
  | p => fire s p

def step (s : St) : Ev → St
  | .tap g =>
    if s.running then s                                   -- #home hidden: no tile
    else if s.cur = some g then resumeGame s              -- 7051
    else push (bump s g true) (.launchW g (s.loadGen + 1)) -- launchRom 6520
  | .tapResume g =>
    if s.running then s
    else if s.cur = some g then resumeGame s              -- 7051 / 14093
    else push (bump s g true true) (.launchR g (s.loadGen + 1)) -- 7053 / 14095-14097
  | .openFile g => push (bump s g true) (.launchW g (s.loadGen + 1))
  | .goHome => goHome s
  | .resume => if s.running then s else resumeGame s
  | .closeCard =>
    if s.running || s.card.isNone then s
    else match s.cur with                                 -- unloadGame
      | none => s
      | some g => flushOut (bump s g false) (.close g (s.loadGen + 1)) true
  | .heroRender =>                                        -- refreshHero 14079: none in memory
    if s.cur = none ∧ s.loading = none then { s with card := none } else s
  | .frame => frame s
  | .gameSave => gameSave s
  | .tick => tick s
  | .hide => pagehide s                                   -- 16101-16111
  | .pagehide => pagehide s
  | .toastTap i => toastTap s i
  | .remoteSave g => remoteSave s g
  | .pullCheck g =>                                       -- 4461 (and the prefetch's 4422)
    match s.drive g with
    | some d =>
      if s.cur ≠ some g ∧ s.loading ≠ some g ∧ some d ≠ s.synced g then push s (.pullW g d) else s
    | none => s
  | .upload g => upload s g
  | .reload => reload s
  | .handRead g => push s (.hand g s.loadGen (s.idb g))   -- 4367 (g0), then the read (4171)
  | .ckpt =>                                              -- takeCheckpoint 8386-8407
    match s.cur, s.core with
    | some g, some r =>
      if s.paused then s                                  -- only from a running tick (16428)
      else push s (.ckpt g { rom := r, ram := s.coreRam, sig := s.fsSav, fresh := s.fresh })
    | _, _ => s
  | .fire i =>
    match s.pend[i]? with
    | none => s
    | some p => fire { s with pend := s.pend.eraseIdx i } p
  | .fail i =>
    match s.pend[i]? with
    | none => s
    | some p => failP { s with pend := s.pend.eraseIdx i } p

def run (s : St) (es : List Ev) : St := es.foldl step s

inductive Reachable : St → Prop
  | init : Reachable init
  | step {s} (e : Ev) : Reachable s → Reachable (step s e)

theorem reachable_run (es : List Ev) : ∀ s, Reachable s → Reachable (run s es) := by
  induction es with
  | nil => intro s h; exact h
  | cons e es ih => intro s h; exact ih _ (Reachable.step e h)

/-! ## Properties the code means to keep -/

/-- Every stored `save:<g>` is bytes that game `g` wrote. -/
def SaveOwner (s : St) : Prop := ∀ g d, s.idb g = some d → d.owner = g

/-- Every `stateauto:<g>` is a state of game `g`, taken with `g`'s battery. -/
def AutoOwner (s : St) : Prop :=
  ∀ g a, s.auto g = some a → a.rom = g ∧ a.ram = a.sig ∧ ∀ d, a.sig = some d → d.owner = g

/-- The current game is the game in the core, with its own battery. -/
def CurCoherent (s : St) : Prop :=
  ∀ g, s.cur = some g → s.core = some g ∧ s.coreRam = s.fsSav ∧ ∀ d, s.fsSav = some d → d.owner = g

/-- body.has-game, body.running and the hero agree with the current game: on
the home screen the hero's paused mode names the game in memory, or one just
let go (its mode turns at the next render; its Resume and X then find no game
and do nothing, 13648, 14330). -/
def UIAgree (s : St) : Prop :=
  (s.hasGame = true ↔ s.cur.isSome) ∧ (s.running = true → s.cur.isSome) ∧
  ∀ c, s.card = some c → s.running = false → s.cur = some c ∨ s.cur = none

/-- Snapshots and pending payloads that belong to game `n`. -/
def SnapOK (n : G) (a : Snap) : Prop :=
  a.rom = n ∧ a.ram = a.sig ∧ ∀ d, a.sig = some d → d.owner = n

/-- A `Resume` never changes the battery: the snapshot carries the live save. -/
def ResumeKeepsBattery (stp : St → Ev → St) (s : St) : Prop :=
  ∀ i n a v, s.pend[i]? = some (.res1 n a v) → (stp s (.fire i)).fsSav = s.fsSav

/-! ## One-step facts -/

/-- Tapping the tile of the game in memory resumes it: no load starts, the
core is untouched, it runs, and it takes the token from any load in flight. -/
theorem tap_loaded_resumes (s : St) (g : G) (hr : s.running = false) (hc : s.cur = some g) :
    step s (.tap g) =
      { s with paused := false, running := true, loadGen := s.loadGen + 1, loading := none } := by
  simp [step, hr, hc, resumeGame]

/-- unloadGame's final flush is addressed to the outgoing game's key: every
other `save:` key is untouched (14348). -/
theorem unload_flush_keyed_by_outgoing (s : St) (g h : G) (hne : h ≠ g) :
    (u2Seg s g).idb h = s.idb h := by
  simp only [u2Seg, persistSave]
  split
  · simp [pushAfter]
  · split
    · simp [pushAfter]
    · simp [push, upd, hne]

/-- The Resume action applies a snapshot only to the game still current, and
only when both the stored save and the live battery match its signature
(8885-8891). -/
theorem resume_applies_only_matched (s : St) (n : G) (a : Snap) (v : Option Sav)
    (h : fire s (.res1 n a v) ≠ s) : a.sig = v ∧ s.cur = some n ∧ a.sig = s.fsSav := by
  simp only [fire] at h
  split at h
  · assumption
  · exact absurd rfl h

/-! ## The invariant -/

/-- The part of the state the pending continuations' claims read. -/
structure K where
  loadGen : Nat
  gFlow : G
  gIsLoad : Bool
  cur : Option G
  fsSav : Option Sav
  paused : Bool
  loading : Option G

def St.kv (s : St) : K :=
  ⟨s.loadGen, s.gFlow, s.gIsLoad, s.cur, s.fsSav, s.paused, s.loading⟩

def SavOK (g : G) (v : Option Sav) : Prop := ∀ d, v = some d → d.owner = g

/-- A load holding the current token is the current flow. -/
def LoadClaim (k : K) (g : G) (t : Nat) : Prop :=
  t ≤ k.loadGen ∧ (t = k.loadGen → k.gIsLoad = true ∧ k.gFlow = g)

/-- An unload holding the current token: its game is still current, or it
has already detached it. -/
def UnloadClaim (k : K) (g : G) (t : Nat) : Prop :=
  t ≤ k.loadGen ∧ (t = k.loadGen → k.gIsLoad = false ∧ k.gFlow = g ∧
    (k.cur = some g ∨ (k.cur = none ∧ k.fsSav = none ∧ k.paused = true)))

def DestOK (k : K) : Dest → Prop
  | .load g t => LoadClaim k g t
  | .close g t => UnloadClaim k g t

def AfterOK (k : K) : After → Prop
  | .none => True
  | .l3 g t => LoadClaim k g t

def PendOK (k : K) : Pend → Prop
  | .launchW g t => LoadClaim k g t
  | .launchR g t => LoadClaim k g t
  | .sess1 g t a => LoadClaim k g t ∧ ∀ a', a = some a' → SnapOK g a'
  | .sess2 g t a _ => LoadClaim k g t ∧ SnapOK g a
  | .launchL g t => LoadClaim k g t
  | .out x o a _ _ => DestOK k x ∧ SnapOK o a
  | .ask x => DestOK k x
  | .l2 g t => LoadClaim k g t
  | .l3 g t => LoadClaim k g t
  | .l4 g t v _ => SavOK g v ∧ LoadClaim k g t ∧ (t = k.loadGen → k.loading = some g ∨ k.cur = some g)
  | .l5 _ _ => True
  | .offer1 n a => ∀ a', a = some a' → SnapOK n a'
  | .offer2 n a _ => SnapOK n a
  | .res1 n a _ => SnapOK n a
  | .u2 g t => UnloadClaim k g t
  | .psDone _ _ a _ => AfterOK k a
  | .pullW g d => d.owner = g
  | .hand _ _ _ => True
  | .ckpt g a => SnapOK g a

structure Inv (s : St) : Prop where
  save : SaveOwner s
  auto : AutoOwner s
  drive : ∀ g d, s.drive g = some d → d.owner = g
  coh : CurCoherent s
  ui : UIAgree s
  toasts : ∀ x ∈ s.toasts, SnapOK x.1 x.2
  pend : ∀ p ∈ s.pend, PendOK s.kv p
  sess : ∀ a, s.ldSess = some a → SnapOK s.gFlow a

/-! ### Shapes of the shared segments -/

def afterList : After → List Pend
  | .none => []
  | .l3 g t => [.l3 g t]

theorem pushAfter_eq (s : St) (a : After) :
    pushAfter s a = { s with pend := s.pend ++ afterList a } := by
  cases a <;> simp [pushAfter, push, afterList]

theorem persistSave_shape (s : St) (g : G) (a : After) :
    ∃ I Q P, persistSave s g a = { s with idb := I, seq := Q, pend := s.pend ++ P } ∧
      (∀ h d, I h = some d → s.idb h = some d ∨ (h = g ∧ s.fsSav = some d)) ∧
      (∀ q ∈ P, (∃ d n, q = .psDone g d a n) ∨ q ∈ afterList a) := by
  unfold persistSave
  split
  · exact ⟨s.idb, s.seq, afterList a, by rw [pushAfter_eq], fun h d hd => .inl hd,
      fun q hq => .inr hq⟩
  · rename_i d hd
    split
    · exact ⟨s.idb, s.seq, afterList a, by rw [pushAfter_eq], fun h d hd => .inl hd,
        fun q hq => .inr hq⟩
    · refine ⟨upd s.idb g (some d), _, [.psDone g d a (s.seq g + 1)], rfl, ?_, ?_⟩
      · intro h d' h'
        simp only [upd] at h'
        split at h'
        · subst_vars; exact .inr ⟨rfl, hd ▸ h'.symm ▸ rfl⟩
        · exact .inl h'
      · intro q hq
        simp at hq
        exact .inl ⟨d, _, hq⟩

theorem persistAuto_shape (s : St) :
    ∃ A, persistAuto s = { s with auto := A } ∧
      ∀ h a, A h = some a → s.auto h = some a ∨
        (s.cur = some h ∧ s.core = some a.rom ∧ a.ram = s.coreRam ∧ a.sig = s.fsSav) := by
  unfold persistAuto
  split
  · rename_i g r hg hr
    refine ⟨upd s.auto g (some { rom := r, ram := s.coreRam, sig := s.fsSav, fresh := s.fresh }),
      rfl, ?_⟩
    intro h a ha
    simp only [upd] at ha
    split at ha
    · subst_vars
      simp only [Option.some.injEq] at ha
      subst ha
      exact .inr ⟨hg, hr, rfl, rfl⟩
    · exact .inl ha
  · exact ⟨s.auto, rfl, fun h a ha => .inl ha⟩

/-! ### Invariant lemmas for the shared segments -/

theorem snap_of_capture {s : St} (hI : Inv s) {h : G} {a : Snap} (hc : s.cur = some h)
    (hr : s.core = some a.rom) (hram : a.ram = s.coreRam) (hsig : a.sig = s.fsSav) :
    SnapOK h a := by
  obtain ⟨hcore, hram', hown⟩ := hI.coh h hc
  refine ⟨?_, ?_, ?_⟩
  · rw [hcore] at hr; exact (Option.some.inj hr).symm
  · rw [hram, hsig, hram']
  · intro d hd; rw [hsig] at hd; exact hown d hd

theorem inv_persistAuto {s : St} (hI : Inv s) : Inv (persistAuto s) := by
  obtain ⟨A, heq, hA⟩ := persistAuto_shape s
  rw [heq]
  refine ⟨hI.save, ?_, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
  intro h a ha
  rcases hA h a ha with h1 | ⟨hc, hr, hram, hsig⟩
  · exact hI.auto h a h1
  · exact snap_of_capture hI hc hr hram hsig

theorem inv_persistSave {s : St} {g : G} {a : After} (hI : Inv s) (hg : SavOK g s.fsSav)
    (ha : AfterOK s.kv a) : Inv (persistSave s g a) := by
  obtain ⟨I, Q, P, heq, hIdb, hP⟩ := persistSave_shape s g a
  rw [heq]
  refine ⟨?_, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, ?_, hI.sess⟩
  · intro h d hd
    rcases hIdb h d hd with h1 | ⟨rfl, h2⟩
    · exact hI.save h d h1
    · exact hg d h2
  · intro q hq
    simp only [List.mem_append] at hq
    rcases hq with hq | hq
    · exact hI.pend q hq
    · rcases hP q hq with ⟨d, n, rfl⟩ | hq'
      · exact ha
      · cases a <;> simp [afterList] at hq' <;> subst hq' <;> exact ha

theorem inv_push {s : St} {p : Pend} (hI : Inv s) (hp : PendOK s.kv p) : Inv (push s p) := by
  refine ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, ?_, hI.sess⟩
  intro q hq
  simp only [push, List.mem_append, List.mem_singleton] at hq
  rcases hq with hq | rfl
  · exact hI.pend q hq
  · exact hp

theorem inv_erase {s : St} (i : Nat) (hI : Inv s) : Inv { s with pend := s.pend.eraseIdx i } :=
  ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts,
   fun q hq => hI.pend q (List.mem_of_mem_eraseIdx hq), hI.sess⟩

/-- A capture of game `g`'s own snapshot stored under `g`. -/
theorem inv_setAuto {s : St} {g : G} {a : Snap} (hI : Inv s) (ha : SnapOK g a) :
    Inv { s with auto := upd s.auto g (some a) } := by
  refine ⟨hI.save, ?_, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
  intro h a' ha'
  simp only [upd] at ha'
  split at ha'
  · subst_vars; simp only [Option.some.injEq] at ha'; subst ha'; exact ha
  · exact hI.auto h a' ha'

/-- A snapshot taken with the live battery, applied: the battery stays. -/
theorem inv_applyState_matched {s : St} (hI : Inv s) (a : Snap) (hram : a.ram = a.sig)
    (hsig : a.sig = s.fsSav) (hc : s.coreRam = s.fsSav) : Inv (applyState s a) := by
  have e1 : a.ram = s.coreRam := by rw [hram, hsig, hc]
  have e2 : orKeep a.ram s.fsSav = s.fsSav := by
    rw [hram, hsig]; cases s.fsSav <;> rfl
  unfold applyState
  split
  · rw [e2, e1]
    exact ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
  · exact hI

theorem applyState_fsSav_matched (s : St) (a : Snap) (hram : a.ram = a.sig)
    (hsig : a.sig = s.fsSav) : (applyState s a).fsSav = s.fsSav := by
  unfold applyState
  split
  · show orKeep a.ram s.fsSav = s.fsSav
    rw [hram, hsig]; cases s.fsSav <;> rfl
  · rfl

/-! ### Transfer of the pending claims across a change of `kv` -/

theorem loadClaim_bump {k k' : K} {g : G} {t : Nat} (h : LoadClaim k g t)
    (hlt : k.loadGen < k'.loadGen) : LoadClaim k' g t :=
  ⟨by have := h.1; omega, fun h' => absurd h' (by have := h.1; omega)⟩

theorem unloadClaim_bump {k k' : K} {g : G} {t : Nat} (h : UnloadClaim k g t)
    (hlt : k.loadGen < k'.loadGen) : UnloadClaim k' g t :=
  ⟨by have := h.1; omega, fun h' => absurd h' (by have := h.1; omega)⟩

theorem destOK_bump {k k' : K} {x : Dest} (h : DestOK k x) (hlt : k.loadGen < k'.loadGen) :
    DestOK k' x := by
  cases x with
  | load => exact loadClaim_bump h hlt
  | close => exact unloadClaim_bump h hlt

/-- A token bump retires every claim. -/
theorem pendOK_bump {k k' : K} {q : Pend} (hq : PendOK k q) (hlt : k.loadGen < k'.loadGen) :
    PendOK k' q := by
  cases q with
  | launchW g t => exact loadClaim_bump hq hlt
  | launchR g t => exact loadClaim_bump hq hlt
  | sess1 g t a => exact ⟨loadClaim_bump hq.1 hlt, hq.2⟩
  | sess2 g t a v => exact ⟨loadClaim_bump hq.1 hlt, hq.2⟩
  | launchL g t => exact loadClaim_bump hq hlt
  | out x o a d again => exact ⟨destOK_bump hq.1 hlt, hq.2⟩
  | ask x => exact destOK_bump hq hlt
  | l2 g t => exact loadClaim_bump hq hlt
  | l3 g t => exact loadClaim_bump hq hlt
  | l4 g t v q =>
    exact ⟨hq.1, loadClaim_bump hq.2.1 hlt, fun h => absurd h (by have := hq.2.1.1; omega)⟩
  | l5 => trivial
  | offer1 => exact hq
  | offer2 => exact hq
  | res1 => exact hq
  | u2 g t => exact unloadClaim_bump hq hlt
  | psDone g d a n =>
    cases a with
    | none => trivial
    | l3 g t => exact loadClaim_bump hq hlt
  | pullW => exact hq
  | hand => trivial
  | ckpt => exact hq

/-- The current load names its game in `loading`. -/
theorem pendOK_loading {k : K} {g : G} {q : Pend} (hq : PendOK k q)
    (hf : k.gIsLoad = true ∧ k.gFlow = g) : PendOK { k with loading := some g } q := by
  cases q with
  | l4 g' t v q =>
    refine ⟨hq.1, hq.2.1, fun ht => .inl ?_⟩
    obtain ⟨_, h2⟩ := hq.2.1.2 ht
    simp only; rw [← h2, hf.2]
  | _ => exact hq

/-- The current load's boot: a current unload cannot exist beside it, and
every current load claim is about the game it names. -/
theorem pendOK_l4 {k : K} {g : G} {v : Option Sav} {q : Pend} (hq : PendOK k q)
    (hl : k.gIsLoad = true) (hf : k.gFlow = g) :
    PendOK { k with cur := some g, fsSav := v, paused := false, loading := none } q := by
  have uc : ∀ g' t, UnloadClaim k g' t →
      UnloadClaim { k with cur := some g, fsSav := v, paused := false, loading := none } g' t :=
    fun g' t h => ⟨h.1, fun ht => by
      have := (h.2 ht).1
      rw [hl] at this
      exact absurd this (by decide)⟩
  cases q with
  | l4 g' t v' q =>
    refine ⟨hq.1, hq.2.1, fun ht => .inr ?_⟩
    obtain ⟨_, h2⟩ := hq.2.1.2 ht
    simp only; rw [← h2, hf]
  | out x o a d again => exact ⟨by cases x with | load => exact hq.1 | close g' t => exact uc g' t hq.1, hq.2⟩
  | ask x => cases x with | load => exact hq | close g' t => exact uc g' t hq
  | u2 g' t => exact uc g' t hq
  | _ => exact hq

/-- The current unload's detach: a current load cannot exist beside it. -/
theorem pendOK_u2 {k : K} {q : Pend} (hq : PendOK k q) (hl : k.gIsLoad = false) :
    PendOK { k with cur := none, fsSav := none, paused := true } q := by
  have uc : ∀ g' t, UnloadClaim k g' t →
      UnloadClaim { k with cur := none, fsSav := none, paused := true } g' t :=
    fun g' t h => ⟨h.1, fun ht => by
      obtain ⟨h1, h2, _⟩ := h.2 ht
      exact ⟨h1, h2, .inr ⟨rfl, rfl, rfl⟩⟩⟩
  cases q with
  | out x o a d again => exact ⟨by cases x with | load => exact hq.1 | close g' t => exact uc g' t hq.1, hq.2⟩
  | ask x => cases x with | load => exact hq | close g' t => exact uc g' t hq
  | u2 g' t => exact uc g' t hq
  | l4 g' t v q =>
    refine ⟨hq.1, hq.2.1, fun ht => ?_⟩
    have := (hq.2.1.2 ht).1
    rw [hl] at this
    exact absurd this (by decide)
  | _ => exact hq

/-- The running cart writes rom.sav: nothing is paused, so no unload has
detached its game yet. -/
theorem pendOK_fsSav_running {k : K} {x : Option Sav} {q : Pend} (hq : PendOK k q)
    (hp : k.paused = false) : PendOK { k with fsSav := x } q := by
  have uc : ∀ g' t, UnloadClaim k g' t → UnloadClaim { k with fsSav := x } g' t :=
    fun g' t h => ⟨h.1, fun ht => by
      obtain ⟨h1, h2, h3⟩ := h.2 ht
      refine ⟨h1, h2, ?_⟩
      rcases h3 with h3 | ⟨_, _, h3⟩
      · exact .inl h3
      · rw [hp] at h3; exact absurd h3 (by decide)⟩
  cases q with
  | out x o a d again => exact ⟨by cases x with | load => exact hq.1 | close g' t => exact uc g' t hq.1, hq.2⟩
  | ask x => cases x with | load => exact hq | close g' t => exact uc g' t hq
  | u2 g' t => exact uc g' t hq
  | _ => exact hq

theorem pendOK_pause {k : K} {q : Pend} (hq : PendOK k q) : PendOK { k with paused := true } q := by
  have uc : ∀ g' t, UnloadClaim k g' t → UnloadClaim { k with paused := true } g' t :=
    fun g' t h => ⟨h.1, fun ht => by
      obtain ⟨h1, h2, h3⟩ := h.2 ht
      refine ⟨h1, h2, ?_⟩
      rcases h3 with h3 | ⟨h3, h4, _⟩
      · exact .inl h3
      · exact .inr ⟨h3, h4, rfl⟩⟩
  cases q with
  | out x o a d again => exact ⟨by cases x with | load => exact hq.1 | close g' t => exact uc g' t hq.1, hq.2⟩
  | ask x => cases x with | load => exact hq | close g' t => exact uc g' t hq
  | u2 g' t => exact uc g' t hq
  | _ => exact hq

theorem pendOK_unpause {k : K} {q : Pend} (hq : PendOK k q) (hc : k.cur.isSome = true) :
    PendOK { k with paused := false } q := by
  have uc : ∀ g' t, UnloadClaim k g' t → UnloadClaim { k with paused := false } g' t :=
    fun g' t h => ⟨h.1, fun ht => by
      obtain ⟨h1, h2, h3⟩ := h.2 ht
      refine ⟨h1, h2, ?_⟩
      rcases h3 with h3 | ⟨h3, _, _⟩
      · exact .inl h3
      · rw [h3] at hc; exact absurd hc (by decide)⟩
  cases q with
  | out x o a d again => exact ⟨by cases x with | load => exact hq.1 | close g' t => exact uc g' t hq.1, hq.2⟩
  | ask x => cases x with | load => exact hq | close g' t => exact uc g' t hq
  | u2 g' t => exact uc g' t hq
  | _ => exact hq

/-! ### Preservation -/

theorem persistAuto_kv (s : St) : (persistAuto s).kv = s.kv := by
  obtain ⟨A, heq, _⟩ := persistAuto_shape s
  rw [heq]; rfl

theorem persistSave_kv (s : St) (g : G) (a : After) : (persistSave s g a).kv = s.kv := by
  obtain ⟨I, Q, P, heq, _, _⟩ := persistSave_shape s g a
  rw [heq]; rfl

theorem savOK_cur {s : St} (hI : Inv s) {g : G} (hc : s.cur = some g) : SavOK g s.fsSav :=
  (hI.coh g hc).2.2

theorem inv_bump {s : St} (hI : Inv s) (g : G) (b k : Bool) : Inv (bump s g b k) :=
  ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts,
   fun q hq => pendOK_bump (hI.pend q hq) (by simp [bump, St.kv]),
   fun _ h => by simp [bump] at h⟩

theorem inv_resumeGame {s : St} (hI : Inv s) : Inv (resumeGame s) := by
  unfold resumeGame
  split
  · rename_i hc
    exact ⟨hI.save, hI.auto, hI.drive, hI.coh, ⟨hI.ui.1, fun _ => hc, fun _ _ h => by simp at h⟩,
      hI.toasts, fun q hq => pendOK_bump (hI.pend q hq) (by simp [St.kv]), hI.sess⟩
  · exact hI

theorem inv_l3Seg {s : St} {g : G} {t : Nat} (hI : Inv s) (hp : LoadClaim s.kv g t)
    (ht : t = s.loadGen) : Inv (l3Seg s g t) := by
  obtain ⟨hl, hf⟩ := hp.2 ht
  have h1 : Inv { s with loading := some g } :=
    ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts,
     fun q hq => pendOK_loading (hI.pend q hq) ⟨hl, hf⟩, hI.sess⟩
  exact inv_push h1 ⟨fun d hd => hI.save g d hd, hp, fun _ => .inl rfl⟩

theorem inv_goOn {s : St} {x : Dest} (hI : Inv s) (hx : DestOK s.kv x) : Inv (goOn s x) := by
  unfold goOn
  split
  · refine inv_push hI ?_
    cases x <;> exact hx
  · exact hI

theorem inv_flushOut {s : St} {x : Dest} (again : Bool) (hI : Inv s) (hx : DestOK s.kv x) :
    Inv (flushOut s x again) := by
  unfold flushOut
  split
  · rename_i o r ho hr
    have hs : SnapOK o { rom := r, ram := s.coreRam, sig := s.fsSav, fresh := s.fresh } :=
      snap_of_capture hI ho hr rfl rfl
    dsimp only
    split
    · exact inv_push hI ⟨hx, hs⟩
    · refine inv_push (inv_persistSave hI (savOK_cur hI ho) trivial) ⟨?_, hs⟩
      rw [persistSave_kv]; exact hx
  · exact inv_goOn hI hx

theorem inv_outFailed {s : St} {x : Dest} (again : Bool) (hI : Inv s) (hx : DestOK s.kv x) :
    Inv (outFailed s x again) := by
  unfold outFailed
  split
  · split
    · exact inv_flushOut false hI hx
    · exact inv_push hI hx
  · exact hI

/-- The boot of the load holding the token (gIsLoad, gFlow = g). -/
theorem inv_l4Boot {s : St} {g : G} {v : Option Sav} (hI : Inv s) (hv : SavOK g v)
    (hl : s.gIsLoad = true) (hf : s.gFlow = g) : Inv (l4Boot s g v) := by
  refine ⟨hI.save, hI.auto, hI.drive, ?_, ?_, hI.toasts, ?_, hI.sess⟩
  · intro g' hg'
    simp only [l4Boot, Option.some.injEq] at hg'
    subst hg'
    exact ⟨rfl, rfl, hv⟩
  · exact ⟨by simp [l4Boot], fun _ => rfl, fun _ _ h => by simp [l4Boot] at h⟩
  · exact fun q hq => pendOK_l4 (hI.pend q hq) hl hf

/-- The hand-off's detach, before its write: the token moves on, no game. -/
theorem inv_handDetach {s : St} (hI : Inv s) (g : G) :
    Inv { bump s g false with cur := none, fsSav := none, paused := true, hasGame := false,
                              running := false } := by
  refine ⟨hI.save, hI.auto, hI.drive, fun _ h => absurd h (by simp), ?_, hI.toasts, ?_, ?_⟩
  · exact ⟨by simp, fun h => by simp at h, fun _ _ _ => .inr rfl⟩
  · exact fun q hq => pendOK_bump (hI.pend q hq) (by simp [bump, St.kv])
  · intro _ h; simp [bump] at h

/-- The game's own toasts dismissed and the game held: the first run of `goHome`. -/
theorem inv_holdHome {s : St} (hI : Inv s) : Inv { s with paused := true, toasts := [] } :=
  ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, fun _ h => by simp at h,
   fun q hq => pendOK_pause (hI.pend q hq), hI.sess⟩

theorem inv_fire {s : St} {p : Pend} (hI : Inv s) (hp : PendOK s.kv p) : Inv (fire s p) := by
  cases p with
  | launchW g t =>
    simp only [fire]
    split
    · exact inv_push hI hp
    · exact hI
  | launchR g t =>
    simp only [fire]
    split
    · exact inv_push hI ⟨hp, fun a' ha' => hI.auto g a' ha'⟩
    · exact hI
  | sess1 g t a =>
    cases a with
    | none =>
      simp only [fire]
      split
      · exact inv_push hI hp.1
      · exact hI
    | some a' =>
      simp only [fire]
      exact inv_push hI ⟨hp.1, hp.2 a' rfl⟩
  | sess2 g t a v =>
    simp only [fire]
    split
    · rename_i ht
      obtain ⟨_, hf⟩ := hp.1.2 ht
      refine inv_push ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, ?_⟩ hp.1
      intro a' ha'
      split at ha'
      · simp only [Option.some.injEq] at ha'; subst ha'
        have hf' : s.gFlow = g := hf
        show SnapOK s.gFlow _; rw [hf']; exact hp.2
      · simp at ha'
    · exact hI
  | launchL g t =>
    simp only [fire]
    split
    · rename_i ht
      unfold loadStart
      split
      · exact inv_flushOut true hI hp
      · exact inv_l3Seg hI hp ht
    · exact hI
  | out x o a d again =>
    simp only [fire]
    split
    · exact inv_goOn (inv_setAuto hI hp.2) hp.1
    · exact inv_outFailed again hI hp.1
  | ask x => exact inv_goOn hI hp
  | l2 g t =>
    simp only [fire]
    split
    · split
      · exact hI
      · rename_i c hc
        exact inv_persistSave hI (savOK_cur hI hc) hp
    · exact hI
  | l3 g t =>
    simp only [fire]
    split
    · rename_i ht; exact inv_l3Seg hI hp ht
    · exact hI
  | l4 g t v q =>
    simp only [fire]
    split
    · rename_i ht
      obtain ⟨hv, hlc, hld⟩ := hp
      split
      · obtain ⟨hl, hf⟩ := hlc.2 ht
        have h1 := inv_l4Boot (v := v) hI hv hl hf
        unfold l4Seg
        refine inv_push ?_ trivial
        split
        · rename_i a ha
          split
          · rename_i hsv
            exact inv_applyState_matched h1 a (hI.sess a ha).2.1 hsv rfl
          · exact h1
        · exact h1
      · exact inv_push hI ⟨fun d hd => hI.save g d hd, hlc, hld⟩
    · exact hI
  | l5 g t =>
    simp only [fire]
    split
    · split
      · exact hI
      · simp only [offerStart]
        split
        · exact hI
        · exact inv_push hI (fun a' ha' => hI.auto _ a' ha')
    · exact hI
  | offer1 n a =>
    simp only [fire]
    split
    · exact hI
    · split
      · exact inv_push hI (hp _ rfl)
      · exact hI
  | offer2 n a v =>
    simp only [fire]
    split
    · refine ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, ?_, hI.pend, hI.sess⟩
      intro x hx
      simp only [List.mem_append, List.mem_singleton] at hx
      rcases hx with hx | rfl
      · exact hI.toasts x hx
      · exact hp
    · exact hI
  | res1 n a v =>
    simp only [fire]
    split
    · rename_i h
      obtain ⟨_, hc, hsig⟩ := h
      obtain ⟨_, hram, _⟩ := hp
      obtain ⟨_, hcr, _⟩ := hI.coh n hc
      exact inv_applyState_matched hI a hram hsig hcr
    · exact hI
  | u2 g t =>
    simp only [fire]
    split
    · rename_i ht
      obtain ⟨hl, _, hcur⟩ := hp.2 ht
      have hg : SavOK g s.fsSav := by
        rcases hcur with hc | ⟨_, hn, _⟩
        · exact savOK_cur hI hc
        · intro d hd; change s.fsSav = none at hn; rw [hn] at hd; exact absurd hd (by simp)
      unfold u2Seg
      obtain ⟨I, Q, P, heq, hIdb, hP⟩ := persistSave_shape s g .none
      rw [heq]
      refine ⟨?_, hI.auto, hI.drive, fun _ h => absurd h (by simp), ?_, hI.toasts, ?_, hI.sess⟩
      · intro h d hd
        rcases hIdb h d hd with h1 | ⟨rfl, h2⟩
        · exact hI.save h d h1
        · exact hg d h2
      · exact ⟨by simp, fun h => by simp at h, fun _ _ _ => .inr rfl⟩
      · intro q hq
        simp only [List.mem_append] at hq
        rcases hq with hq | hq
        · exact pendOK_u2 (hI.pend q hq) hl
        · rcases hP q hq with ⟨d, n, rfl⟩ | hq'
          · trivial
          · simp [afterList] at hq'
    · exact hI
  | psDone g d a n =>
    simp only [fire]
    rw [pushAfter_eq]
    refine ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, ?_, hI.sess⟩
    intro q hq
    simp only [List.mem_append] at hq
    rcases hq with hq | hq
    · exact hI.pend q hq
    · cases a with
      | none => simp [afterList] at hq
      | l3 g t => simp [afterList] at hq; subst hq; exact hp
  | pullW g d =>
    simp only [fire]
    split
    · exact hI
    · unfold pullWrite
      split
      · refine ⟨?_, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
        intro h d' hd'
        simp only [upd] at hd'
        split at hd'
        · rename_i hh; subst hh; simp only [Option.some.injEq] at hd'; subst hd'; exact hp
        · exact hI.save h d' hd'
      · exact hI
  | hand g t v =>
    simp only [fire]
    split
    · have h1 := inv_handDetach hI g
      unfold handSeg
      split
      · rename_i d hd
        refine ⟨?_, h1.auto, h1.drive, h1.coh, h1.ui, h1.toasts, h1.pend, h1.sess⟩
        intro h d' hd'
        simp only [upd] at hd'
        split at hd'
        · rename_i hh; subst hh; simp only [Option.some.injEq] at hd'; subst hd'
          exact hI.drive _ _ hd
        · exact h1.save h d' hd'
      · exact h1
    · exact hI
  | ckpt g a =>
    simp only [fire]
    have h1 : Inv (if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
        then persistSave s g .none else s) := by
      split
      · rename_i hc; exact inv_persistSave hI (savOK_cur hI hc.1) trivial
      · exact hI
    generalize (if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
        then persistSave s g .none else s) = s1 at h1 ⊢
    split
    · exact inv_setAuto h1 hp
    · exact h1

theorem inv_failP {s : St} {p : Pend} (hI : Inv s) (hp : PendOK s.kv p) : Inv (failP s p) := by
  cases p with
  | out x o a d again => exact inv_outFailed again hI hp.1
  | ask x => exact hI
  | _ => exact inv_fire hI hp

/-- Leaving the game for the home screen with the hero naming it. -/
theorem inv_leaveHome {s : St} (hI : Inv s) {c : G} (hc : s.cur = some c) (k : Option G)
    (hk : ∀ c', k = some c' → c' = c) : Inv { s with running := false, card := k } := by
  refine ⟨hI.save, hI.auto, hI.drive, hI.coh, ⟨hI.ui.1, fun h => by simp at h, ?_⟩,
    hI.toasts, hI.pend, hI.sess⟩
  intro c' hc' _
  exact .inl (by rw [hk c' hc']; exact hc)

theorem inv_step {s : St} (e : Ev) (hI : Inv s) : Inv (step s e) := by
  cases e with
  | tap g =>
    simp only [step]
    split
    · exact hI
    · split
      · exact inv_resumeGame hI
      · exact inv_push (inv_bump hI g true false) ⟨by simp [bump, St.kv], fun _ => ⟨rfl, rfl⟩⟩
  | tapResume g =>
    simp only [step]
    split
    · exact hI
    · split
      · exact inv_resumeGame hI
      · exact inv_push (inv_bump hI g true true) ⟨by simp [bump, St.kv], fun _ => ⟨rfl, rfl⟩⟩
  | openFile g =>
    exact inv_push (inv_bump hI g true false) ⟨by simp [bump, St.kv], fun _ => ⟨rfl, rfl⟩⟩
  | goHome =>
    simp only [step, goHome]
    split
    · exact hI
    · rename_i c hc
      have h0 := inv_holdHome hI
      have h2 := inv_persistAuto (inv_persistSave (g := c) (a := .none) h0 (savOK_cur h0 hc) trivial)
      have hc2 : (persistAuto (persistSave { s with paused := true, toasts := [] } c .none)).kv.cur =
          some c := by
        rw [persistAuto_kv, persistSave_kv]; exact hc
      refine inv_leaveHome h2 hc2 _ ?_
      intro c' hc'
      split at hc'
      · simp only [Option.some.injEq] at hc'; exact hc'.symm
      · simp at hc'
  | resume =>
    simp only [step]
    split
    · exact hI
    · exact inv_resumeGame hI
  | closeCard =>
    simp only [step]
    split
    · exact hI
    · split
      · exact hI
      · rename_i g hg
        exact inv_flushOut true (inv_bump hI g false false)
          ⟨by simp [bump, St.kv], fun _ => ⟨rfl, rfl, .inl hg⟩⟩
  | heroRender =>
    simp only [step]
    split
    · exact ⟨hI.save, hI.auto, hI.drive, hI.coh, ⟨hI.ui.1, hI.ui.2.1, fun _ h => by simp at h⟩,
        hI.toasts, hI.pend, hI.sess⟩
    · exact hI
  | frame =>
    simp only [step, frame]
    split
    · exact ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
    · exact hI
  | gameSave =>
    simp only [step, gameSave]
    split
    · rename_i r hp hr
      refine ⟨hI.save, hI.auto, hI.drive, ?_, hI.ui, hI.toasts,
        fun q hq => pendOK_fsSav_running (hI.pend q hq) hp, hI.sess⟩
      intro g hg
      obtain ⟨hcore, _, _⟩ := hI.coh g hg
      rw [hr] at hcore
      simp only [Option.some.injEq] at hcore
      subst hcore
      exact ⟨hr, rfl, fun d hd => by simp only [Option.some.injEq] at hd; subst hd; rfl⟩
    · exact hI
  | tick =>
    simp only [step, tick]
    split
    · rename_i g hg; exact inv_persistSave hI (savOK_cur hI hg) trivial
    · exact hI
  | hide =>
    simp only [step, pagehide]
    split
    · rename_i g hg
      exact inv_persistAuto (inv_persistSave hI (savOK_cur hI hg) trivial)
    · exact hI
  | pagehide =>
    simp only [step, pagehide]
    split
    · rename_i g hg
      exact inv_persistAuto (inv_persistSave hI (savOK_cur hI hg) trivial)
    · exact hI
  | toastTap i =>
    simp only [step, toastTap]
    split
    · exact hI
    · rename_i n a hx
      have hsnap : SnapOK n a := hI.toasts (n, a) (List.mem_of_getElem? hx)
      have h1 : Inv { s with toasts := s.toasts.eraseIdx i } :=
        ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui,
         fun x hx' => hI.toasts x (List.mem_of_mem_eraseIdx hx'), hI.pend, hI.sess⟩
      split
      · exact inv_push h1 hsnap
      · exact h1
  | remoteSave g =>
    refine ⟨hI.save, hI.auto, ?_, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
    intro h d hd
    simp only [step, remoteSave, upd] at hd
    split at hd
    · subst_vars; simp only [Option.some.injEq] at hd; subst hd; rfl
    · exact hI.drive h d hd
  | pullCheck g =>
    simp only [step]
    split
    · rename_i d hd
      split
      · exact inv_push hI (hI.drive g d hd)
      · exact hI
    · exact hI
  | upload g =>
    simp only [step, upload]
    split
    · split
      · rename_i d hd
        split
        · refine ⟨hI.save, hI.auto, ?_, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
          intro h d' hd'
          simp only [upd] at hd'
          split at hd'
          · subst_vars; simp only [Option.some.injEq] at hd'; subst hd'; exact hI.save _ _ hd
          · exact hI.drive h d' hd'
        · exact ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
      · exact ⟨hI.save, hI.auto, hI.drive, hI.coh, hI.ui, hI.toasts, hI.pend, hI.sess⟩
    · exact hI
  | reload =>
    refine ⟨hI.save, hI.auto, hI.drive, fun _ h => absurd h (by simp [step, reload, init]),
      ?_, fun _ h => absurd h (by simp [step, reload, init]),
      fun _ h => absurd h (by simp [step, reload, init]),
      fun _ h => absurd h (by simp [step, reload, init])⟩
    simp [UIAgree, step, reload, init]
  | handRead g =>
    exact inv_push hI trivial
  | ckpt =>
    simp only [step]
    split
    · rename_i g r hg hr
      split
      · exact hI
      · exact inv_push hI (snap_of_capture hI hg hr rfl rfl)
    · exact hI
  | fire i =>
    simp only [step]
    split
    · exact hI
    · rename_i p hp
      exact inv_fire (inv_erase i hI) (hI.pend p (List.mem_of_getElem? hp))
  | fail i =>
    simp only [step]
    split
    · exact hI
    · rename_i p hp
      exact inv_failP (inv_erase i hI) (hI.pend p (List.mem_of_getElem? hp))

theorem inv_init : Inv init :=
  ⟨fun _ _ h => absurd h (by simp [init]), fun _ _ h => absurd h (by simp [init]),
   fun _ _ h => absurd h (by simp [init]), fun _ h => absurd h (by simp [init]),
   by simp [UIAgree, init], fun _ h => absurd h (by simp [init]),
   fun _ h => absurd h (by simp [init]), fun _ h => absurd h (by simp [init])⟩

theorem reachable_inv {s : St} (h : Reachable s) : Inv s := by
  induction h with
  | init => exact inv_init
  | step e _ ih => exact inv_step e ih

/-! ## What the code keeps, under every interleaving -/

/-- No `save:<g>` ever holds another game's battery. -/
theorem save_owner {s : St} (h : Reachable s) : SaveOwner s := (reachable_inv h).save

/-- No `stateauto:<g>` is ever a state of another game, or carries RAM other
than the battery its signature names. -/
theorem auto_owner {s : St} (h : Reachable s) : AutoOwner s := (reachable_inv h).auto

/-- The named game is the game in the core, running on its own battery. -/
theorem cur_coherent {s : St} (h : Reachable s) : CurCoherent s := (reachable_inv h).coh

/-- body.has-game, body.running and the visible paused card agree with it. -/
theorem ui_agree {s : St} (h : Reachable s) : UIAgree s := (reachable_inv h).ui

/-- A Resume never changes the battery: it can only restore a snapshot whose
RAM is the live save. -/
theorem resume_keeps_battery {s : St} (h : Reachable s) : ResumeKeepsBattery step s := by
  intro i n a v hi
  have hI := reachable_inv h
  have hp : SnapOK n a := hI.pend _ (List.mem_of_getElem? hi)
  obtain ⟨_, hram, _⟩ := hp
  simp only [step, hi, fire]
  split
  · rename_i hc
    obtain ⟨_, _, hsig⟩ := hc
    unfold applyState
    split
    · show orKeep a.ram s.fsSav = s.fsSav
      rw [hram, hsig]; cases s.fsSav <;> rfl
    · rfl
  · rfl

/-- A launch that goes back into the session boots on the battery it read:
the session is applied only if it was taken with that battery, so no session
ever puts an older battery back (11781-11789). -/
theorem boot_resume_keeps_battery {s : St} (h : Reachable s) {i : Nat} {g : G} {t : Nat}
    {v : Option Sav} {q : Nat} (hi : s.pend[i]? = some (.l4 g t v q)) (ht : t = s.loadGen)
    (hq : s.seq g = q) : (step s (.fire i)).fsSav = v := by
  have hI := reachable_inv h
  subst ht hq
  simp only [step, hi, fire, ↓reduceIte, l4Seg, push]
  split
  · rename_i a ha
    split
    · rename_i hsv
      exact applyState_fsSav_matched _ a (hI.sess a ha).2.1 hsv
    · rfl
  · rfl

/-- The hand-off lets go of the game in memory only when its live battery is
the save it read from IndexedDB (`heldGameIsSent`, 4174): nothing unstored is
dropped. -/
theorem handoff_drops_only_stored (s : St) (g : G) (t : Nat) (v : Option Sav)
    (h : fire s (.hand g t v) ≠ s) : s.fsSav = v ∧ s.cur = some g ∧ s.running = false := by
  simp only [fire] at h
  split at h
  · rename_i hc; exact ⟨hc.2.2.2, hc.2.1, hc.2.2.1⟩
  · exact absurd rfl h

/-- While the current load of `g` is between reading `save:g` and booting
it, a Drive pull cannot write `save:g`. -/
theorem pull_blocked_during_load {s : St} (h : Reachable s) {g : G} {t : Nat}
    {v : Option Sav} {q : Nat} (hl : Pend.l4 g t v q ∈ s.pend) (ht : t = s.loadGen) {i : Nat} {d : Sav}
    (hi : s.pend[i]? = some (.pullW g d)) : (step s (.fire i)).idb g = s.idb g := by
  have hload : s.loading = some g ∨ s.cur = some g := ((reachable_inv h).pend _ hl).2.2 ht
  rcases hload with hload | hload <;> simp [step, hi, fire, hload]

def tokOf : Pend → Option Nat
  | .launchW _ t | .launchR _ t | .sess2 _ t _ _ | .launchL _ t | .l2 _ t | .l3 _ t
  | .l4 _ t _ _ | .l5 _ t | .u2 _ t | .hand _ t _ => some t
  | .ask x => some x.tok
  | _ => none

/-- A superseded load, close or hand-off does nothing when it resumes. (The
session read of a superseded resuming launch, `sess1`, still issues its second
read, and the outgoing game's session still goes in, `stale_out`: the token is
checked after each.) -/
theorem stale_noop (s : St) (i : Nat) (p : Pend) (t : Nat) (hp : s.pend[i]? = some p)
    (ht : tokOf p = some t) (hne : t ≠ s.loadGen) :
    step s (.fire i) = { s with pend := s.pend.eraseIdx i } := by
  simp only [step, hp]
  cases p <;> simp only [tokOf, Option.some.injEq, reduceCtorEq] at ht <;> subst ht <;>
    simp [fire, goOn, hne]

/-- A superseded load or close whose session is still being stored puts it, or
drops it, and asks nothing. -/
theorem stale_out (s : St) (i : Nat) (x : Dest) (o : G) (a : Snap) (d again : Bool)
    (hp : s.pend[i]? = some (.out x o a d again)) (hne : x.tok ≠ s.loadGen) :
    (step s (.fire i) = { s with pend := s.pend.eraseIdx i } ∨
      step s (.fire i) = { s with pend := s.pend.eraseIdx i, auto := upd s.auto o (some a) }) ∧
    step s (.fail i) = { s with pend := s.pend.eraseIdx i } := by
  simp only [step, hp, fire, failP, goOn, outFailed, hne, ↓reduceIte, and_true]
  split
  · exact .inr rfl
  · exact .inl rfl

/-- Whatever the user, the timers, the page and Drive do, in whatever order. -/
theorem every_trace (es : List Ev) :
    SaveOwner (run init es) ∧ AutoOwner (run init es) ∧ CurCoherent (run init es) ∧
    UIAgree (run init es) := by
  have h := reachable_run es init .init
  exact ⟨save_owner h, auto_owner h, cur_coherent h, ui_agree h⟩

/-! ## The boot's battery, and what `lastSaveSig` names -/

/-- Neither a read of a save nor a put of one. -/
def plain : Pend → Bool
  | .l4 .. | .psDone .. | .pullW .. => false
  | _ => true

/-- What the reads and puts of the saves in flight are worth. -/
structure Disk (s : St) : Prop where
  /-- The current load's read is the stored save, unless a put has taken a number since. -/
  read : ∀ g t v q, Pend.l4 g t v q ∈ s.pend → q ≤ s.seq g ∧ t ≤ s.loadGen ∧
    (t = s.loadGen → q = s.seq g → v = s.idb g)
  /-- The newest put of the game in memory's battery is the stored save. -/
  put : ∀ g d k n, Pend.psDone g d k n ∈ s.pend → n ≤ s.seq g ∧ d.ver < s.clock ∧
    (s.cur = some g → n = s.seq g → s.fsSav = some d → s.idb g = some d)
  sig : ∀ g d, s.lastSig = some (g, d) → d.ver < s.clock ∧
    (s.cur = some g → s.fsSav = some d → s.idb g = some d)
  fs : ∀ d, s.fsSav = some d → d.ver < s.clock
  idb : ∀ g d, s.idb g = some d → d.ver < s.clock
  drive : ∀ g d, s.drive g = some d → d.ver < s.clock
  pull : ∀ g d, Pend.pullW g d ∈ s.pend → d.ver < s.clock

/-- A segment that stores no battery, reads none, and leaves the game in
memory on its own (or lets it go). -/
theorem disk_of {s s' : St} (h : Disk s) (hi : s'.idb = s.idb) (hq : s'.seq = s.seq)
    (hl : s'.lastSig = s.lastSig) (hd : s'.drive = s.drive) (hk : s'.clock = s.clock)
    (hg : s.loadGen ≤ s'.loadGen) (hc : s'.cur = none ∨ s'.cur = s.cur)
    (hf : s'.fsSav = none ∨ s'.fsSav = s.fsSav)
    (hp : ∀ p ∈ s'.pend, p ∈ s.pend ∨ plain p = true) : Disk s' := by
  have cur : ∀ g, s'.cur = some g → s.cur = some g := by
    intro g h1; rcases hc with h2 | h2 <;> rw [h2] at h1
    · cases h1
    · exact h1
  have fsv : ∀ d, s'.fsSav = some d → s.fsSav = some d := by
    intro d h1; rcases hf with h2 | h2 <;> rw [h2] at h1
    · cases h1
    · exact h1
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro g t v q hm
    rcases hp _ hm with hm | hm
    · obtain ⟨h1, h2, h3⟩ := h.read g t v q hm
      rw [hq, hi]
      exact ⟨h1, Nat.le_trans h2 hg, fun ht => h3 (Nat.le_antisymm h2 (ht ▸ hg))⟩
    · simp [plain] at hm
  · intro g d k n hm
    rcases hp _ hm with hm | hm
    · obtain ⟨h1, h2, h3⟩ := h.put g d k n hm
      rw [hq, hi, hk]
      exact ⟨h1, h2, fun hc' hn hs => h3 (cur g hc') hn (fsv d hs)⟩
    · simp [plain] at hm
  · intro g d hs
    rw [hl] at hs
    obtain ⟨h1, h2⟩ := h.sig g d hs
    rw [hi, hk]
    exact ⟨h1, fun hc' hs' => h2 (cur g hc') (fsv d hs')⟩
  · intro d hs; rw [hk]; exact h.fs d (fsv d hs)
  · intro g d hs; rw [hk]; rw [hi] at hs; exact h.idb g d hs
  · intro g d hs; rw [hk]; rw [hd] at hs; exact h.drive g d hs
  · intro g d hm
    rcases hp _ hm with hm | hm
    · rw [hk]; exact h.pull g d hm
    · simp [plain] at hm

theorem disk_push {s : St} (h : Disk s) {p : Pend} (hp : plain p = true) : Disk (push s p) :=
  disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) (by
    intro q hq
    simp only [push, List.mem_append, List.mem_singleton] at hq
    exact hq.imp id fun e => by rw [e]; exact hp)

theorem disk_pushAfter {s : St} (h : Disk s) (a : After) : Disk (pushAfter s a) := by
  cases a
  · exact h
  · exact disk_push h rfl

theorem disk_erase {s : St} (i : Nat) (h : Disk s) : Disk { s with pend := s.pend.eraseIdx i } :=
  disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl)
    fun _ hq => .inl (List.mem_of_mem_eraseIdx hq)

theorem disk_persistSave {s : St} (h : Disk s) {g : G} (a : After)
    (hc : s.cur = some g ∨ s.fsSav = none) : Disk (persistSave s g a) := by
  unfold persistSave
  split
  · exact disk_pushAfter h a
  · rename_i d hd
    split
    · exact disk_pushAfter h a
    · rename_i hne
      have hc : s.cur = some g := hc.resolve_right (by rw [hd]; simp)
      have other : ∀ g', s.cur = some g' → g' = g := fun g' h' => by
        rw [hc] at h'; exact (Option.some.inj h').symm
      refine ⟨?_, ?_, ?_, h.fs, ?_, h.drive, ?_⟩
      · intro g' t v q hm
        simp only [push, List.mem_append, List.mem_singleton, reduceCtorEq, or_false] at hm
        obtain ⟨h1, h2, h3⟩ := h.read g' t v q hm
        simp only [push, upd]
        split
        · rename_i hg; subst hg
          exact ⟨by omega, h2, fun _ hq => by omega⟩
        · exact ⟨h1, h2, h3⟩
      · intro g' d' k n hm
        simp only [push, List.mem_append, List.mem_singleton, Pend.psDone.injEq] at hm
        simp only [push, upd]
        rcases hm with hm | ⟨rfl, rfl, rfl, rfl⟩
        · obtain ⟨h1, h2, h3⟩ := h.put g' d' k n hm
          split
          · rename_i hg; subst hg
            exact ⟨by omega, h2, fun _ hn => by omega⟩
          · exact ⟨h1, h2, h3⟩
        · simp only [↓reduceIte, Nat.le_refl, true_and]
          exact ⟨h.fs d' hd, fun _ _ _ => trivial⟩
      · intro g' d' hs
        obtain ⟨h1, _⟩ := h.sig g' d' hs
        refine ⟨h1, fun hc' hs' => ?_⟩
        have hg := other g' hc'
        subst hg
        have hs2 : s.fsSav = some d' := hs'
        rw [hd] at hs2; cases hs2
        exact absurd hs hne
      · intro g' d' hs
        simp only [push, upd] at hs
        split at hs
        · cases hs; exact h.fs d hd
        · exact h.idb g' d' hs
      · intro g' d' hm
        simp only [push, List.mem_append, List.mem_singleton, reduceCtorEq, or_false] at hm
        exact h.pull g' d' hm

theorem disk_persistAuto {s : St} (h : Disk s) : Disk (persistAuto s) := by
  obtain ⟨A, heq, _⟩ := persistAuto_shape s
  rw [heq]
  exact disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) fun _ hq => .inl hq

theorem disk_goOn {s : St} (h : Disk s) (x : Dest) : Disk (goOn s x) := by
  unfold goOn
  split
  · cases x <;> exact disk_push h rfl
  · exact h

theorem disk_flushOut {s : St} (h : Disk s) (x : Dest) (again : Bool) : Disk (flushOut s x again) := by
  unfold flushOut
  split
  · rename_i o r ho _
    dsimp only
    split
    · exact disk_push h rfl
    · exact disk_push (disk_persistSave h .none (.inl ho)) rfl
  · exact disk_goOn h x

theorem disk_outFailed {s : St} (h : Disk s) (x : Dest) (again : Bool) :
    Disk (outFailed s x again) := by
  unfold outFailed
  split
  · split
    · exact disk_flushOut h x false
    · exact disk_push h rfl
  · exact h

/-- The read of a save, issued now. -/
theorem disk_read {s : St} (h : Disk s) (L : Option G) (g : G) (t : Nat) (ht : t ≤ s.loadGen) :
    Disk (push { s with loading := L } (.l4 g t (s.idb g) (s.seq g))) := by
  refine ⟨?_, ?_, h.sig, h.fs, h.idb, h.drive, ?_⟩
  · intro g' t' v q hm
    simp only [push, List.mem_append, List.mem_singleton, Pend.l4.injEq] at hm
    rcases hm with hm | ⟨rfl, rfl, rfl, rfl⟩
    · exact h.read g' t' v q hm
    · exact ⟨Nat.le_refl _, ht, fun _ _ => rfl⟩
  · intro g' d k n hm
    simp only [push, List.mem_append, List.mem_singleton, reduceCtorEq, or_false] at hm
    exact h.put g' d k n hm
  · intro g' d hm
    simp only [push, List.mem_append, List.mem_singleton, reduceCtorEq, or_false] at hm
    exact h.pull g' d hm

theorem disk_applyState {s : St} (h : Disk s) (a : Snap) (hram : a.ram = a.sig)
    (hsig : a.sig = s.fsSav) : Disk (applyState s a) := by
  have e := applyState_fsSav_matched s a hram hsig
  revert e
  unfold applyState
  split
  · intro e
    exact disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr e) fun _ hq => .inl hq
  · exact fun _ => h

/-- The boot, on the stored save. -/
theorem disk_l4Boot {s : St} (h : Disk s) (g : G) : Disk (l4Boot s g (s.idb g)) := by
  refine ⟨h.read, ?_, ?_, fun d hd => h.idb g d hd, h.idb, h.drive, h.pull⟩
  · intro g' d k n hm
    obtain ⟨h1, h2, _⟩ := h.put g' d k n hm
    refine ⟨h1, h2, fun hc _ hs => ?_⟩
    cases (Option.some.inj hc : g = g')
    exact hs
  · intro g' d hs
    simp only [l4Boot, Option.map_eq_some_iff, Prod.mk.injEq] at hs
    obtain ⟨d', h1, rfl, rfl⟩ := hs
    exact ⟨h.idb _ _ h1, fun _ _ => h1⟩

theorem disk_fire {s : St} {p : Pend} (hI : Inv s) (hp : PendOK s.kv p) (h : Disk s)
    (hr : ∀ g t v q, p = .l4 g t v q → t = s.loadGen → q = s.seq g → v = s.idb g)
    (hn : ∀ g d k n, p = .psDone g d k n → d.ver < s.clock ∧
      (s.cur = some g → n = s.seq g → s.fsSav = some d → s.idb g = some d))
    (hw : ∀ g d, p = .pullW g d → d.ver < s.clock) : Disk (fire s p) := by
  cases p with
  | launchW g t => simp only [fire]; split <;> first | exact disk_push h rfl | exact h
  | launchR g t => simp only [fire]; split <;> first | exact disk_push h rfl | exact h
  | sess1 g t a =>
    cases a <;> simp only [fire]
    · split <;> first | exact disk_push h rfl | exact h
    · exact disk_push h rfl
  | sess2 g t a v =>
    simp only [fire]
    split
    · have h1 : Disk { s with ldSess := if a.sig = v then some a else none } :=
        disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) fun _ hq => .inl hq
      exact disk_push h1 rfl
    · exact h
  | launchL g t =>
    simp only [fire]
    split
    · unfold loadStart
      split
      · exact disk_flushOut h _ true
      · exact disk_read h _ g t hp.1
    · exact h
  | out x o a d again =>
    simp only [fire]
    split
    · have h1 : Disk { s with auto := upd s.auto o (some a) } :=
        disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) fun _ hq => .inl hq
      exact disk_goOn h1 x
    · exact disk_outFailed h x again
  | ask x => exact disk_goOn h x
  | l2 g t =>
    simp only [fire]
    split
    · split
      · exact h
      · rename_i c hc; exact disk_persistSave h _ (.inl hc)
    · exact h
  | l3 g t =>
    simp only [fire]
    split
    · exact disk_read h _ g t hp.1
    · exact h
  | l4 g t v q =>
    simp only [fire]
    split
    · rename_i ht
      split
      · rename_i hq
        have hv := hr g t v q rfl ht hq.symm
        subst hv
        have h1 := disk_l4Boot h g
        unfold l4Seg
        refine disk_push ?_ rfl
        split
        · rename_i a ha
          split
          · rename_i hsv; exact disk_applyState h1 a (hI.sess a ha).2.1 hsv
          · exact h1
        · exact h1
      · exact disk_read h s.loading g t hp.2.1.1
    · exact h
  | l5 g t =>
    simp only [fire]
    split
    · split
      · exact h
      · unfold offerStart; split
        · exact h
        · exact disk_push h rfl
    · exact h
  | offer1 n a =>
    simp only [fire]
    split
    · exact h
    · split <;> first | exact disk_push h rfl | exact h
  | offer2 n a v =>
    simp only [fire]
    split
    · exact disk_of h rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) fun _ hq => .inl hq
    · exact h
  | res1 n a v =>
    simp only [fire]
    split
    · rename_i hc; exact disk_applyState h a hp.2.1 hc.2.2
    · exact h
  | u2 g t =>
    simp only [fire]
    split
    · rename_i ht
      have h1 := disk_persistSave h (g := g) .none
        ((hp.2 ht).2.2.imp id fun h => h.2.1)
      exact disk_of h1 rfl rfl rfl rfl rfl (Nat.le_refl _) (.inl rfl) (.inl rfl) fun _ hq => .inl hq
    · exact h
  | psDone g d a n =>
    obtain ⟨h1, h2⟩ := hn g d a n rfl
    simp only [fire]
    have h3 : Disk { s with lastSig := if s.seq g = n then some (g, d) else s.lastSig,
                            dirty := upd s.dirty g true } := by
      refine ⟨h.read, h.put, ?_, h.fs, h.idb, h.drive, h.pull⟩
      intro g' d' hs
      simp only at hs
      split at hs
      · rename_i hq
        cases hs
        exact ⟨h1, fun hc hf => h2 hc hq.symm hf⟩
      · exact h.sig g' d' hs
    exact disk_pushAfter h3 a
  | pullW g d =>
    simp only [fire]
    split
    · exact h
    · rename_i hno
      unfold pullWrite
      split
      · have hv := hw g d rfl
        have hc : s.cur ≠ some g := fun hc => hno (.inl hc)
        refine ⟨?_, ?_, ?_, h.fs, ?_, h.drive, h.pull⟩
        · intro g' t v q hm
          obtain ⟨h1, h2, h3⟩ := h.read g' t v q hm
          refine ⟨h1, h2, fun ht hq => ?_⟩
          have hl : s.loading = some g' ∨ s.cur = some g' := (hI.pend _ hm).2.2 ht
          simp only [upd]
          split
          · rename_i hg; subst hg; exact absurd hl.symm hno
          · exact h3 ht hq
        · intro g' d' k n hm
          obtain ⟨h1, h2, h3⟩ := h.put g' d' k n hm
          refine ⟨h1, h2, fun hc' hn' hf => ?_⟩
          simp only [upd]
          split
          · rename_i hg; subst hg; exact absurd hc' hc
          · exact h3 hc' hn' hf
        · intro g' d' hs
          obtain ⟨h1, h2⟩ := h.sig g' d' hs
          refine ⟨h1, fun hc' hf => ?_⟩
          simp only [upd]
          split
          · rename_i hg; subst hg; exact absurd hc' hc
          · exact h2 hc' hf
        · intro g' d' hs
          simp only [upd] at hs
          split at hs
          · cases hs; exact hv
          · exact h.idb g' d' hs
      · exact h
  | hand g t v =>
    simp only [fire]
    split
    · have h1 : Disk { bump s g false with cur := none, fsSav := none, paused := true,
                                           hasGame := false, running := false } :=
        disk_of h rfl rfl rfl rfl rfl (Nat.le_succ _) (.inl rfl) (.inl rfl) fun _ hq => .inl hq
      unfold handSeg
      split
      · rename_i d hd
        refine ⟨?_, ?_, ?_, h1.fs, ?_, h1.drive, h1.pull⟩
        · intro g' t' v' q hm
          obtain ⟨h2, h3, _⟩ := h.read g' t' v' q hm
          refine ⟨h2, Nat.le_succ_of_le h3, fun ht => ?_⟩
          have ht : t' = s.loadGen + 1 := ht
          omega
        · intro g' d' k n hm
          obtain ⟨h2, h3, _⟩ := h1.put g' d' k n hm
          exact ⟨h2, h3, fun hc => by cases hc⟩
        · intro g' d' hs
          exact ⟨(h1.sig g' d' hs).1, fun hc => by cases hc⟩
        · intro g' d' hs
          simp only [upd] at hs
          split at hs
          · cases hs; exact h.drive g d hd
          · exact h.idb g' d' hs
      · exact h1
    · exact h
  | ckpt g a =>
    simp only [fire]
    have h1 : Disk (if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
        then persistSave s g .none else s) := by
      split
      · rename_i hc; exact disk_persistSave h _ (.inl hc.1)
      · exact h
    generalize (if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
        then persistSave s g .none else s) = s1 at h1 ⊢
    split
    · exact disk_of h1 rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) fun _ hq => .inl hq
    · exact h1

theorem disk_failP {s : St} {p : Pend} (hI : Inv s) (hp : PendOK s.kv p) (h : Disk s)
    (hr : ∀ g t v q, p = .l4 g t v q → t = s.loadGen → q = s.seq g → v = s.idb g)
    (hn : ∀ g d k n, p = .psDone g d k n → d.ver < s.clock ∧
      (s.cur = some g → n = s.seq g → s.fsSav = some d → s.idb g = some d))
    (hw : ∀ g d, p = .pullW g d → d.ver < s.clock) : Disk (failP s p) := by
  cases p with
  | out x o a d again => exact disk_outFailed h x again
  | ask x => exact h
  | _ => exact disk_fire hI hp h hr hn hw

theorem disk_step {s : St} (e : Ev) (hI : Inv s) (h : Disk s) : Disk (step s e) := by
  have same : ∀ s' : St, s'.idb = s.idb → s'.seq = s.seq → s'.lastSig = s.lastSig →
      s'.drive = s.drive → s'.clock = s.clock → s.loadGen ≤ s'.loadGen → s'.cur = s.cur →
      s'.fsSav = s.fsSav → s'.pend = s.pend → Disk s' := fun s' h1 h2 h3 h4 h5 h6 h7 h8 h9 =>
    disk_of h h1 h2 h3 h4 h5 h6 (.inr h7) (.inr h8) fun _ hq => .inl (h9 ▸ hq)
  have hres : Disk (resumeGame s) := by
    unfold resumeGame
    split
    · exact same _ rfl rfl rfl rfl rfl (Nat.le_succ _) rfl rfl rfl
    · exact h
  have hb : ∀ g b k, Disk (bump s g b k) := fun g b k =>
    same _ rfl rfl rfl rfl rfl (Nat.le_succ _) rfl rfl rfl
  have hhide : Disk (pagehide s) := by
    unfold pagehide
    split
    · rename_i g hg; exact disk_persistAuto (disk_persistSave h _ (.inl hg))
    · exact h
  cases e with
  | tap g =>
    simp only [step]
    split
    · exact h
    · split
      · exact hres
      · exact disk_push (hb ..) rfl
  | tapResume g =>
    simp only [step]
    split
    · exact h
    · split
      · exact hres
      · exact disk_push (hb ..) rfl
  | openFile g => exact disk_push (hb ..) rfl
  | goHome =>
    simp only [step, goHome]
    split
    · exact h
    · rename_i c hc
      have h0 : Disk { s with paused := true, toasts := [] } :=
        same _ rfl rfl rfl rfl rfl (Nat.le_refl _) rfl rfl rfl
      exact disk_of (disk_persistAuto (disk_persistSave h0 (g := c) .none (.inl hc)))
        rfl rfl rfl rfl rfl (Nat.le_refl _) (.inr rfl) (.inr rfl) fun _ hq => .inl hq
  | resume =>
    simp only [step]
    split
    · exact h
    · exact hres
  | closeCard =>
    simp only [step]
    split
    · exact h
    · split
      · exact h
      · exact disk_flushOut (hb ..) _ true
  | heroRender =>
    simp only [step]
    split
    · exact same _ rfl rfl rfl rfl rfl (Nat.le_refl _) rfl rfl rfl
    · exact h
  | frame =>
    simp only [step, frame]
    split
    · exact same _ rfl rfl rfl rfl rfl (Nat.le_refl _) rfl rfl rfl
    · exact h
  | gameSave =>
    simp only [step, gameSave]
    split
    · have lt : ∀ {n}, n < s.clock → n < s.clock + 1 := fun h => Nat.lt_succ_of_lt h
      refine ⟨h.read, ?_, ?_, ?_, fun g d hd => lt (h.idb g d hd),
        fun g d hd => lt (h.drive g d hd), fun g d hd => lt (h.pull g d hd)⟩
      · intro g d k n hm
        obtain ⟨h1, h2, _⟩ := h.put g d k n hm
        refine ⟨h1, lt h2, fun _ _ hf => ?_⟩
        cases hf; exact absurd h2 (Nat.lt_irrefl _)
      · intro g d hs
        have h2 := (h.sig g d hs).1
        refine ⟨lt h2, fun _ hf => ?_⟩
        cases hf; exact absurd h2 (Nat.lt_irrefl _)
      · intro d hd; cases hd; exact Nat.lt_succ_self _
    · exact h
  | tick =>
    simp only [step, tick]
    split
    · rename_i g hg; exact disk_persistSave h _ (.inl hg)
    · exact h
  | hide => exact hhide
  | pagehide => exact hhide
  | toastTap i =>
    simp only [step, toastTap]
    split
    · exact h
    · rename_i n a _
      have h1 : Disk { s with toasts := s.toasts.eraseIdx i } :=
        same _ rfl rfl rfl rfl rfl (Nat.le_refl _) rfl rfl rfl
      split
      · exact disk_push h1 rfl
      · exact h1
  | remoteSave g =>
    have lt : ∀ {n}, n < s.clock → n < s.clock + 1 := fun h => Nat.lt_succ_of_lt h
    refine ⟨h.read, fun g d k n hm => ?_, fun g d hs => ?_, fun d hd => lt (h.fs d hd),
      fun g d hd => lt (h.idb g d hd), ?_, fun g d hd => lt (h.pull g d hd)⟩
    · obtain ⟨h1, h2, h3⟩ := h.put g d k n hm; exact ⟨h1, lt h2, h3⟩
    · obtain ⟨h1, h2⟩ := h.sig g d hs; exact ⟨lt h1, h2⟩
    · intro g' d hd
      simp only [step, remoteSave, upd] at hd
      split at hd
      · cases hd; exact Nat.lt_succ_self _
      · exact lt (h.drive g' d hd)
  | pullCheck g =>
    simp only [step]
    split
    · rename_i d hd
      split
      · refine ⟨?_, ?_, h.sig, h.fs, h.idb, h.drive, ?_⟩
        · intro g' t v q hm
          simp only [push, List.mem_append, List.mem_singleton, reduceCtorEq, or_false] at hm
          exact h.read g' t v q hm
        · intro g' d' k n hm
          simp only [push, List.mem_append, List.mem_singleton, reduceCtorEq, or_false] at hm
          exact h.put g' d' k n hm
        · intro g' d' hm
          simp only [push, List.mem_append, List.mem_singleton, Pend.pullW.injEq] at hm
          rcases hm with hm | ⟨rfl, rfl⟩
          · exact h.pull g' d' hm
          · exact h.drive _ _ hd
      · exact h
    · exact h
  | upload g =>
    simp only [step, upload]
    split
    · split
      · rename_i d hd
        split
        · refine ⟨h.read, h.put, h.sig, h.fs, h.idb, ?_, h.pull⟩
          intro g' d' hs
          simp only [upd] at hs
          split at hs
          · cases hs; exact h.idb g d hd
          · exact h.drive g' d' hs
        · exact same _ rfl rfl rfl rfl rfl (Nat.le_refl _) rfl rfl rfl
      · exact same _ rfl rfl rfl rfl rfl (Nat.le_refl _) rfl rfl rfl
    · exact h
  | reload =>
    refine ⟨?_, ?_, ?_, ?_, h.idb, h.drive, ?_⟩ <;> simp [step, reload, init]
  | handRead g => exact disk_push h rfl
  | ckpt =>
    simp only [step]
    split
    · split
      · exact h
      · exact disk_push h rfl
    · exact h
  | fire i =>
    simp only [step]
    split
    · exact h
    · rename_i p hp
      have hm := List.mem_of_getElem? hp
      exact disk_fire (inv_erase i hI) (hI.pend p hm) (disk_erase i h)
        (fun g t v q e ht hq => (h.read g t v q (e ▸ hm)).2.2 ht hq)
        (fun g d k n e => (h.put g d k n (e ▸ hm)).2) (fun g d e => h.pull g d (e ▸ hm))
  | fail i =>
    simp only [step]
    split
    · exact h
    · rename_i p hp
      have hm := List.mem_of_getElem? hp
      exact disk_failP (inv_erase i hI) (hI.pend p hm) (disk_erase i h)
        (fun g t v q e ht hq => (h.read g t v q (e ▸ hm)).2.2 ht hq)
        (fun g d k n e => (h.put g d k n (e ▸ hm)).2) (fun g d e => h.pull g d (e ▸ hm))

theorem reachable_disk {s : St} (h : Reachable s) : Disk s := by
  induction h with
  | init => constructor <;> simp [init]
  | step e hr ih => exact disk_step e (reachable_inv hr) ih

/-- **A game boots on the save stored as it boots**, whatever it, played on
until then, or a hidden page stored while `save:<g>` was being read: the
file is that save and `lastSaveSig` names it. -/
theorem boot_on_stored_save {s : St} (h : Reachable s) {i : Nat} {g : G} {t : Nat}
    {v : Option Sav} {q : Nat} (hi : s.pend[i]? = some (.l4 g t v q)) (ht : t = s.loadGen)
    (hq : s.seq g = q) :
    (step s (.fire i)).fsSav = s.idb g ∧ (step s (.fire i)).idb g = s.idb g ∧
      (step s (.fire i)).lastSig = (s.idb g).map (fun d => (g, d)) := by
  have hv : v = s.idb g := ((reachable_disk h).read g t v q (List.mem_of_getElem? hi)).2.2 ht hq.symm
  refine ⟨(boot_resume_keeps_battery h hi ht hq).trans hv, ?_⟩
  subst ht hq hv
  simp only [step, hi, fire, ↓reduceIte, l4Seg, push]
  split
  · split
    · unfold applyState; split <;> exact ⟨rfl, rfl⟩
    · exact ⟨rfl, rfl⟩
  · exact ⟨rfl, rfl⟩

/-- **A battery `lastSaveSig` calls stored is stored**: where it names the
battery the game in memory holds, `save:<g>` is that battery. This is what
lets a session taken then go in with no check (`d` in `session_put_matches`,
SavePersistence's `capture_direct`). -/
theorem sig_names_stored {s : St} (h : Reachable s) {g : G} {d : Sav} (hc : s.cur = some g)
    (hf : s.fsSav = some d) (hs : s.lastSig = some (g, d)) : s.idb g = some d :=
  ((reachable_disk h).sig g d hs).2 hc hf

/-! ## Leaving the game in memory

`flushOutgoingSession`: two tries at the session, then the question. Leave
always gets the player out, Stay leaves the game as it was, and no answer
matters once a later choice has the token. -/

/-- The newest continuation resumes, or fails. -/
def fireLast (s : St) : St := step s (.fire (s.pend.length - 1))
def failLast (s : St) : St := step s (.fail (s.pend.length - 1))

def isOut : Pend → Bool
  | .out .. => true
  | _ => false

/-- `P` is reached by resuming the newest continuation finitely often, whether
the session is stored or not, with the question answered Leave. -/
inductive Ends (P : St → Prop) : St → Prop
  | here {s : St} : P s → Ends P s
  | await {s : St} {p : Pend} : s.pend.getLast? = some p → Ends P (fireLast s) →
      (isOut p = true → Ends P (failLast s)) → (∀ x, p ≠ .ask x) → Ends P s
  | leave {s : St} {x : Dest} : s.pend.getLast? = some (.ask x) → Ends P (fireLast s) → Ends P s

theorem fireLast_push (s : St) (p : Pend) : fireLast (push s p) = fire s p := by
  simp [fireLast, step, push, List.eraseIdx_append_of_length_le]

theorem failLast_push (s : St) (p : Pend) : failLast (push s p) = failP s p := by
  simp [failLast, step, push, List.eraseIdx_append_of_length_le]

theorem ends_push {P : St → Prop} {s : St} {p : Pend} (h : Ends P (fire s p))
    (hf : isOut p = true → Ends P (failP s p)) (hn : ∀ x, p ≠ .ask x) : Ends P (push s p) :=
  .await (p := p) (by simp [push]) (by rw [fireLast_push]; exact h)
    (fun hp => by rw [failLast_push]; exact hf hp) hn

/-- What a persist leaves for whoever reads the token and the game. -/
theorem persistSave_cur (s : St) (g : G) (a : After) :
    (persistSave s g a).cur = s.cur ∧ (persistSave s g a).core = s.core ∧
      (persistSave s g a).loadGen = s.loadGen := by
  obtain ⟨I, Q, P, heq, _, _⟩ := persistSave_shape s g a
  rw [heq]; exact ⟨rfl, rfl, rfl⟩

/-- Whatever becomes of either try, the move the game is being left for goes
on. -/
theorem ends_flushOut {P : St → Prop} {o r : G} {x : Dest}
    (hg : ∀ s, s.cur = some o → s.core = some r → s.loadGen = x.tok → Ends P (goOn s x)) :
    ∀ again s, s.cur = some o → s.core = some r → s.loadGen = x.tok → Ends P (flushOut s x again) := by
  have key : ∀ again, (∀ s, s.cur = some o → s.core = some r → s.loadGen = x.tok →
      Ends P (outFailed s x again)) →
      ∀ s, s.cur = some o → s.core = some r → s.loadGen = x.tok → Ends P (flushOut s x again) := by
    intro again hf s hc hr ht
    have hp : ∀ (s : St) (a : Snap) (d : Bool), s.cur = some o → s.core = some r →
        s.loadGen = x.tok → Ends P (push s (.out x o a d again)) := by
      intro s a d hc hr ht
      refine ends_push ?_ (fun _ => hf s hc hr ht) (by simp)
      simp only [fire]
      split
      · exact hg _ hc hr ht
      · exact hf s hc hr ht
    unfold flushOut
    simp only [hc, hr]
    split
    · exact hp _ _ _ hc hr ht
    · obtain ⟨h1, h2, h3⟩ := persistSave_cur s o .none
      exact hp _ _ _ (h1.trans hc) (h2.trans hr) (h3.trans ht)
  have h0 := key false fun s hc hr ht => by
    simp only [outFailed, ht, ↓reduceIte, Bool.false_eq_true]
    exact .leave (x := x) (by simp [push]) (by rw [fireLast_push]; exact hg s hc hr ht)
  intro again
  cases again
  · exact h0
  · refine key true fun s hc hr ht => ?_
    simp only [outFailed, ht, ↓reduceIte]
    exact h0 s hc hr ht

/-- **A player who answers Leave gets to the game they chose**, with the load's
token still the newest: from `loadRom` on, whatever fails. -/
theorem leave_always_loads (s : St) (o r g : G) (hc : s.cur = some o) (hr : s.core = some r) :
    Ends (fun t => t.cur = some g ∧ t.core = some g) (loadStart s g s.loadGen) := by
  have h4 : ∀ (s : St) (v : Option Sav), Ends (fun t => t.cur = some g ∧ t.core = some g)
      (push s (.l4 g s.loadGen v (s.seq g))) := by
    intro s v
    refine ends_push (.here ?_) (by simp [isOut]) (by simp)
    simp only [fire, ↓reduceIte, l4Seg, push]
    split
    · split
      · unfold applyState; split <;> exact ⟨rfl, rfl⟩
      · exact ⟨rfl, rfl⟩
    · exact ⟨rfl, rfl⟩
  have h3 : ∀ s : St, Ends (fun t => t.cur = some g ∧ t.core = some g)
      (push s (.l3 g s.loadGen)) := by
    intro s
    refine ends_push ?_ (by simp [isOut]) (by simp)
    simp only [fire, ↓reduceIte, l3Seg]
    exact h4 { s with loading := some g } _
  simp only [loadStart, hc, Option.isSome_some, ↓reduceIte]
  refine ends_flushOut (o := o) (r := r) (fun s' hc' hr' ht' => ?_) true s hc hr rfl
  have ht : s'.loadGen = s.loadGen := ht'
  simp only [goOn, Dest.tok, ht, ↓reduceIte]
  rw [← ht]
  refine ends_push ?_ (by simp [isOut]) (by simp)
  simp only [fire, ↓reduceIte, hc']
  unfold persistSave
  split
  · exact h3 s'
  · rename_i d _
    split
    · exact h3 s'
    · refine ends_push ?_ (by simp [isOut]) (by simp)
      simp only [fire, pushAfter]
      exact h3 _

/-- **And out of a game they close.** -/
theorem leave_always_closes (s : St) (o r : G) (hc : s.cur = some o) (hr : s.core = some r)
    (hrun : s.running = false) (hcard : s.card.isSome) :
    Ends (fun t => t.cur = none ∧ t.hasGame = false) (step s .closeCard) := by
  have hn : s.card.isNone = false := by cases h : s.card <;> simp_all
  simp only [step, hrun, hn, hc, Bool.or_self, Bool.false_eq_true, ↓reduceIte]
  refine ends_flushOut (o := o) (r := r) (fun s' hc' hr' ht' => ?_) true _ hc hr rfl
  have ht : s'.loadGen = s.loadGen + 1 := ht'
  simp only [goOn, Dest.tok, ht, ↓reduceIte]
  refine ends_push (.here ?_) (by simp [isOut]) (by simp)
  simp [fire, ht, u2Seg]

/-- What Stay must leave alone. -/
def Kept (s t : St) : Prop :=
  t.cur = s.cur ∧ t.core = s.core ∧ t.coreRam = s.coreRam ∧ t.fsSav = s.fsSav ∧ t.fresh = s.fresh ∧
  t.paused = s.paused ∧ t.running = s.running ∧ t.hasGame = s.hasGame ∧ t.card = s.card ∧
  t.auto = s.auto ∧ t.drive = s.drive ∧ ∀ g d, t.idb g = some d → s.idb g = some d ∨
    (s.cur = some g ∧ s.fsSav = some d)

theorem persistSave_kept (s : St) (o : G) (hc : s.cur = some o) : Kept s (persistSave s o .none) := by
  obtain ⟨I, Q, P, heq, hI, _⟩ := persistSave_shape s o .none
  rw [heq]
  exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, fun g d h =>
    (hI g d h).imp_right fun ⟨h1, h2⟩ => ⟨h1 ▸ hc, h2⟩⟩

theorem Kept.trans {s t u : St} (h1 : Kept s t) (h2 : Kept t u) : Kept s u := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12⟩ := h1
  obtain ⟨b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12⟩ := h2
  refine ⟨b1.trans a1, b2.trans a2, b3.trans a3, b4.trans a4, b5.trans a5, b6.trans a6, b7.trans a7,
    b8.trans a8, b9.trans a9, b10.trans a10, b11.trans a11, fun g d h => ?_⟩
  rcases b12 g d h with h | ⟨h, h'⟩
  · exact a12 g d h
  · exact .inr ⟨a1 ▸ h, a4 ▸ h'⟩

theorem flushOut_kept (s : St) (x : Dest) (again : Bool) (o r : G) (hc : s.cur = some o)
    (hr : s.core = some r) :
    ∃ t a d, flushOut s x again = push t (.out x o a d again) ∧ Kept s t ∧ t.loadGen = s.loadGen := by
  unfold flushOut
  simp only [hc, hr]
  split
  · exact ⟨_, _, _, rfl, ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, fun _ _ h => .inl h⟩, rfl⟩
  · exact ⟨_, _, _, rfl, persistSave_kept s o hc, (persistSave_cur s o .none).2.2⟩

/-- **Stay loses nothing**: both tries failed and the player stays. The game
is where it was, playing or paused, no session is touched, and `save:` has at
most gained the battery the game holds. -/
theorem stay_loses_nothing (s : St) (x : Dest) (o r : G) (hc : s.cur = some o)
    (hr : s.core = some r) (ht : x.tok = s.loadGen) :
    Kept s (failLast (failLast (failLast (flushOut s x true)))) := by
  obtain ⟨t, a, d, h1, k1, g1⟩ := flushOut_kept s x true o r hc hr
  have hc1 : t.cur = some o := k1.1.trans hc
  have hr1 : t.core = some r := k1.2.1.trans hr
  obtain ⟨u, b, e, h2, k2, g2⟩ := flushOut_kept t x false o r hc1 hr1
  rw [h1, failLast_push]
  simp only [failP, outFailed, ht, g1, ↓reduceIte]
  rw [h2, failLast_push]
  simp only [failP, outFailed, ht, g1, g2, ↓reduceIte, Bool.false_eq_true]
  rw [failLast_push]
  exact k1.trans k2

/-- The session Main Menu, a hidden or a closing page stores is taken with the
battery in `save:<g>`, or with the one `lastSaveSig` calls stored, or with
none. -/
theorem persistAuto_battery (s : St) (g : G) :
    let t := persistSave s g .none
    t.fsSav = none ∨ t.lastSig = t.fsSav.map (fun b => (g, b)) ∨ t.idb g = t.fsSav := by
  unfold persistSave
  split
  · rename_i h; exact .inl h
  · rename_i d hd
    split
    · rename_i h; exact .inr (.inl (by simpa [pushAfter, hd] using h))
    · exact .inr (.inr (by simp [push, upd, hd]))

/-- A checkpoint's session, and one a switch or a close waits for, goes in only
over its own battery; the one exception is a battery `lastSaveSig` named (or
none) at the capture (`d`). -/
theorem session_put_matches (s : St) (g : G) (a : Snap) (hn : s.auto g ≠ some a) :
    ((fire s (.ckpt g a)).auto g = some a → (fire s (.ckpt g a)).idb g = a.sig) ∧
    ∀ x again, (fire s (.out x g a false again)).auto g = some a → s.idb g = a.sig := by
  have ha : ∀ s : St, ∀ k, (persistSave s g k).auto = s.auto := by
    intro s k; obtain ⟨I, Q, P, heq, _, _⟩ := persistSave_shape s g k; rw [heq]
  constructor
  · simp only [fire]
    have h1 : (if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
        then persistSave s g .none else s).auto = s.auto := by
      split
      · exact ha s _
      · rfl
    generalize (if s.cur = some g ∧ a.sig ≠ none ∧ s.lastSig ≠ a.sig.map (fun b => (g, b))
        then persistSave s g .none else s) = s1 at h1 ⊢
    split
    · rename_i h; exact fun _ => h
    · intro h; rw [h1] at h; exact absurd h hn
  · intro x again h
    simp only [fire, Bool.false_eq_true, false_or] at h
    split at h
    · assumption
    · exfalso; apply hn
      have hf : ∀ (s : St) x b, (flushOut s x b).auto = s.auto := by
        intro s x b
        unfold flushOut goOn
        repeat' split
        all_goals first | rfl | (simp only [push]; split <;> first | rfl | (obtain ⟨I, Q, P, heq, _, _⟩ := persistSave_shape s _ .none; rw [heq]))
      unfold outFailed at h
      split at h
      · split at h
        · rwa [hf] at h
        · exact h
      · exact h

/-! ## The code still loads, switches and closes games -/

def boot (g : G) : List Ev := [.openFile g, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0]

/-- Opening a file loads it. -/
example : (run init (boot .A)).cur = some .A ∧ (run init (boot .A)).core = some .A := by
  decide

/-- Double-tapping two tiles: the later tap wins, the earlier load is dropped,
and B is never named or booted. -/
example :
    let s := run init (boot .A ++ [.gameSave, .goHome, .tap .B, .tap .C, .fire 0, .fire 0,
                                    .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0])
    s.cur = some .C ∧ s.core = some .C ∧ s.fsSav = none ∧ s.pend = [.l5 .C 3] := by
  decide

/-- Closing the paused game while a tile's load is in flight: the close
supersedes the load, and A's save is A's. -/
example :
    let s := run init (boot .A ++ [.gameSave, .goHome, .tap .B, .fire 0, .fire 0, .closeCard,
                                    .fire 0, .fire 0, .fire 0, .fire 0, .fire 0])
    s.cur = none ∧ s.idb .A = some ⟨.A, 0⟩ ∧ s.hasGame = false := by
  decide

/-- A launch that resumes, after the page was reloaded: the boot goes back into
the session it was left in (the snapshot's `fresh` is false: a played moment),
on the same battery, and offers nothing. -/
example :
    let s := run init ([.openFile .A, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .gameSave,
                        .tick, .fire 0, .hide, .reload, .tapResume .A] ++ List.replicate 8 (.fire 0))
    s.cur = some .A ∧ s.fresh = false ∧ s.fsSav = some ⟨.A, 0⟩ ∧ s.toasts = [] := by
  decide

/-- The game saved after its session was taken: the launch's check refuses the
session, and the boot runs on the newer save. -/
example :
    let s := run init ([.openFile .A, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .gameSave,
                        .tick, .fire 0, .hide, .gameSave, .tick, .fire 0, .reload, .tapResume .A] ++
                       List.replicate 8 (.fire 0))
    s.cur = some .A ∧ s.fresh = true ∧ s.fsSav = some ⟨.A, 1⟩ := by
  decide

/-- The hand-off: A at home, another device saved since; the pull lets A go
and lands the newer save. -/
example :
    let s := run init ([.openFile .A, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .gameSave,
                        .goHome, .fire 0, .remoteSave .A, .handRead .A, .fire 0])
    s.cur = none ∧ s.idb .A = some ⟨.A, 1⟩ ∧ s.hasGame = false := by
  decide

/-! ## The dd7ba741f counterexamples, replayed against the code

Each trace below reached a bad state at dd7ba741f (its comment says how). Run
through `step`, the same events end in a good state: `every_trace` covers the
properties, and each theorem pins what now happens instead. -/

def playA : List Ev := boot .A ++ [.gameSave, .tick, .fire 0]
def abHome : List Ev :=
  boot .B ++ [.gameSave, .tick, .fire 0, .goHome, .closeCard, .fire 0, .fire 0, .fire 0] ++
  boot .A ++ [.gameSave, .tick, .fire 0, .goHome]
def sessionA : List Ev := playA ++ [.hide, .reload]

/-- Play A (it saves), go home, tap B, which has never saved. At dd7ba741f
`restoreSave` returned without touching FS `rom.sav`, B booted on A's battery,
and the next 5 s autosave wrote A's bytes to `save:B`. Now B boots with no
battery file, and `save:B` stays empty. -/
def trStaleSav : List Ev :=
  playA ++ [.goHome, .tap .B, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0,
            .fire 0, .tick]

theorem regress_stale_sav_inherited :
    let s := run init trStaleSav
    s.cur = some .B ∧ s.core = some .B ∧ s.fsSav = none ∧ s.idb .B = none ∧
      s.idb .A = some ⟨.A, 0⟩ ∧ SaveOwner s :=
  ⟨by decide, by decide, by decide, by decide, by decide, (every_trace _).1⟩

/-- Close the paused game while another tile's load is in flight. At
dd7ba741f the load's L3 named B and put B's save in `rom.sav` before the
close's flush read it into `save:A`. The close now supersedes the load: A is
closed with its own save, and B never boots. -/
def trUnloadRace : List Ev :=
  abHome ++ [.tap .B, .fire 0, .fire 0, .closeCard, .fire 0, .fire 0, .fire 0, .fire 1, .fire 1,
             .fire 0]

theorem regress_unload_race_writes_incoming_save :
    let s := run init trUnloadRace
    s.cur = none ∧ s.idb .A = some ⟨.A, 1⟩ ∧ s.idb .B = some ⟨.B, 0⟩ ∧ SaveOwner s :=
  ⟨by decide, by decide, by decide, (every_trace _).1⟩

/-- Double-tap two tiles. At dd7ba741f both launches wrote the one FS file
`rom.gba`, B booted C's ROM under B's name, and C's load then snapshotted it
as B's resume point. Now C's tap supersedes B's load: C boots under its own
name, and `stateauto:B` is untouched. -/
def trDoubleTapTwo : List Ev :=
  abHome ++ [.tap .B, .tap .C, .fire 0, .fire 0, .fire 0, .fire 1, .fire 1, .fire 1, .fire 1]

theorem regress_double_tap_boots_wrong_rom :
    let s := run init (trDoubleTapTwo ++ [.fire 0, .fire 0, .fire 0, .fire 0, .fire 0])
    s.cur = some .C ∧ s.core = some .C ∧ CurCoherent s :=
  ⟨by decide, by decide, (every_trace _).2.2.1⟩

theorem regress_double_tap_resume_point_of_other_rom :
    (run init (trDoubleTapTwo ++ [.fire 0])).auto .B =
      some ⟨.B, some ⟨.B, 0⟩, some ⟨.B, 0⟩, false⟩ ∧
    AutoOwner (run init (trDoubleTapTwo ++ [.fire 0])) :=
  ⟨by decide, (every_trace _).2.1⟩

/-- Double-tap the same tile from a fresh page, over a real resume point. At
dd7ba741f the second load found A named (by the first's L3) and snapshotted
the fresh boot over the real resume point. Now the second tap supersedes the
first before it names anything, and the resume point survives. -/
def trDoubleTapSame : List Ev :=
  sessionA ++ [.tap .A, .tap .A, .fire 0, .fire 0, .fire 0, .fire 1, .fire 0]

theorem regress_double_tap_overwrites_resume_point :
    (run init sessionA).auto .A = some ⟨.A, some ⟨.A, 0⟩, some ⟨.A, 0⟩, false⟩ ∧
    (run init (trDoubleTapSame ++ [.fire 0, .fire 0, .fire 0])).auto .A =
      some ⟨.A, some ⟨.A, 0⟩, some ⟨.A, 0⟩, false⟩ ∧
    (run init (trDoubleTapSame ++ [.fire 0, .fire 0, .fire 0])).cur = some .A := by
  decide

/-- The page going away between a load's L3 and its boot. At dd7ba741f L3
had already named B while `rom.sav` still held A's battery: pagehide wrote
A's battery to `save:B` and A's core state to `stateauto:B`. Now A is still
named until the boot, so pagehide persists A under A. -/
def trPagehideGap : List Ev :=
  abHome ++ [.tap .B, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .pagehide]

theorem regress_pagehide_in_load_gap :
    let s := run init trPagehideGap
    s.cur = some .A ∧ s.idb .B = some ⟨.B, 0⟩ ∧ s.auto .B = some ⟨.B, some ⟨.B, 0⟩, some ⟨.B, 0⟩, false⟩ ∧
      s.auto .A = some ⟨.A, some ⟨.A, 1⟩, some ⟨.A, 1⟩, false⟩ ∧ SaveOwner s ∧ AutoOwner s :=
  ⟨by decide, by decide, by decide, by decide, (every_trace _).1, (every_trace _).2.1⟩

/-- A Drive pull lands mid-load. At dd7ba741f the pull checked
`isRomLoaded(A)` only before its download; the load booted version 0, the
download wrote version 1, the first autosave wrote version 0 back and the
upload replaced Drive's version 1. Now the pull re-checks after the download
and skips the loaded game, and the boot remembers the signature it
installed, so the first autosave writes nothing: Drive keeps version 1. -/
def trPullRace : List Ev :=
  playA ++ [.upload .A, .reload, .remoteSave .A, .pullCheck .A, .tap .A, .fire 1, .fire 1, .fire 1,
            .fire 0, .tick, .fire 1, .upload .A]

theorem regress_pull_mid_load_loses_remote_save :
    (run init (playA ++ [.upload .A, .reload, .remoteSave .A])).drive .A = some ⟨.A, 1⟩ ∧
    (run init trPullRace).drive .A = some ⟨.A, 1⟩ ∧
    (run init trPullRace).idb .A = some ⟨.A, 0⟩ ∧
    (run init trPullRace).dirty .A = false := by
  decide

/-- Resume after an unflushed in-game save. At dd7ba741f the tap's check
compared the snapshot with IndexedDB `save:A`, which lags the live battery by
up to one autosave, and restored version 0 over version 1. The check now also
reads FS rom.sav, and refuses. -/
def trResumeUnflushed : List Ev :=
  sessionA ++ [.tap .A, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0, .gameSave,
               .toastTap 0]

theorem regress_resume_restores_older_battery :
    (run init trResumeUnflushed).fsSav = some ⟨.A, 1⟩ ∧
    (step (run init trResumeUnflushed) (.fire 0)).fsSav = some ⟨.A, 1⟩ ∧
    ResumeKeepsBattery step (run init trResumeUnflushed) :=
  ⟨by decide, by decide, resume_keeps_battery (reachable_run _ _ .init)⟩

/-- Found driving the UI: with A paused behind the home screen, tap B's tile
and then, before B's load boots, tap back to A (its tile or the card's
Resume). Resume is the later choice, so it takes the load token like a tap:
B's load stands down and A is still the game, running. -/
def trResumeBeatsLoad : List Ev :=
  abHome ++ [.tap .B, .fire 0, .resume] ++ List.replicate 12 (.fire 0)

theorem regress_resume_beats_inflight_load :
    let s := run init trResumeBeatsLoad
    s.cur = some .A ∧ s.core = some .A ∧ s.running = true ∧ CurCoherent s :=
  ⟨by decide, by decide, by decide, (every_trace _).2.2.1⟩

/-! ## Leave and Stay, played through -/

/-- A is loaded with a save and its session will not store; B's file is
opened. Stay: A plays on, nothing of B, and A's older session is still its
Resume. Leave: B boots. -/
def trWontStore : List Ev :=
  playA ++ [.goHome, .resume, .gameSave, .tick, .fire 0, .openFile .B, .fire 0, .fire 0,
            .fail 0, .fail 0]

theorem leave_and_stay_play_out :
    let s := run init trWontStore
    s.pend = [.ask (.load .B 3)] ∧
    (step s (.fail 0)).cur = some .A ∧ (step s (.fail 0)).fsSav = some ⟨.A, 1⟩ ∧
      (step s (.fail 0)).pend = [] ∧
      ((step s (.fail 0)).auto .A).map Snap.sig = some (some ⟨.A, 0⟩) ∧
    (run s (List.replicate 4 (.fire 0))).cur = some .B ∧
    (run s (List.replicate 4 (.fire 0))).idb .A = some ⟨.A, 1⟩ := by
  decide

/-- The question is up when the player taps Resume (or another tile): the later
choice has the token, and a Leave afterwards does nothing. -/
theorem late_leave_does_nothing :
    let s := run init (playA ++ [.goHome, .tap .B, .fire 0, .fire 0, .fail 0, .fail 0, .resume])
    s.pend = [.ask (.load .B 2)] ∧ (step s (.fire 0)).cur = some .A ∧
      (step s (.fire 0)).running = true ∧ (step s (.fire 0)).pend = [] := by
  decide

/-! ## A game started again while it runs

`loadRom` of the game in memory (the reset button, its file dropped again)
reads `save:<g>`, and the game plays on until that read answers. A battery
stored in between takes a number, and the read is made again
(`boot_on_stored_save`). -/

/-- A runs with save 0 stored and is started again; between the read and the
boot it saves (1), and an autosave stores that. -/
def trRelaunch : List Ev :=
  playA ++ [.openFile .A, .fire 0, .fire 0, .fire 0, .fire 0, .fire 0,  -- up to the read of save 0
            .gameSave, .tick,                                         -- save 1 is on its way in
            .fire 0]                                                  -- the read, made again

/-- The game plays on until it boots on save 1, whichever of the put and the
second read answers first; the session a page hidden then stores is taken
with save 1, and the next autosave leaves save 1 there. -/
theorem regress_relaunch_session_off_battery :
    let s := run init trRelaunch
    let hid := run s [.fire 1, .hide]
    let late := run s [.fire 1, .fire 0, .tick]
    let inOrder := run s [.fire 0, .fire 0, .tick]
    s.cur = some .A ∧ s.fsSav = some ⟨.A, 1⟩ ∧ s.pend.length = 2 ∧
      hid.fsSav = some ⟨.A, 1⟩ ∧ hid.idb .A = some ⟨.A, 1⟩ ∧
      (hid.auto .A).map Snap.sig = some (some ⟨.A, 1⟩) ∧
      late.idb .A = some ⟨.A, 1⟩ ∧ late.lastSig = some (.A, ⟨.A, 1⟩) ∧
      inOrder.fsSav = some ⟨.A, 1⟩ ∧ inOrder.idb .A = some ⟨.A, 1⟩ := by
  decide

end WebState.GameLifecycle
