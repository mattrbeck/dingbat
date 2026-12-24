-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/index.js: autoStateMatchesSave currentSnapshot flushSyncInner handoffNews handoffLive heldGameIsSent launchRom liveSaveSig loadRom markUpload moveClashAside persistAutoState persistSave pullSyncInner putMatchingSession refreshHero renderClosedHero resumeGame resumeSessionFor retrySnapshot runFullSync sessionBundle sessionFromBundle showMainMenu framePictured storeLastFrame switchToHandoff takeHandoff unloadGame maybeCheckpoint takeCheckpoint storeCheckpoint noteCrashedRuns coreFault settleRomClashes applyRemoteRename retireSession on:visibilitychange

/-
# Picking a game up on another device (web/index.js)

Model of the cross-device hand-off as shipped in 43b30d1c (main 11025707),
and of the fixes this model led to, followed to 03f88d6c (`Code.audited`),
where the crash checkpoints (6ee01e88..096edd3e) became a second writer of
the session: while a game runs, every 60 s of play a checkpoint takes the
session again from a worker's callback. The re-audit there found two races
in them, fixed in 87eea59f and bfe5d5c5; `Code.fixed` is the code at
62a2953bf: a session is put only over the battery it was taken with, and a
game held by a name clash is let past and moves once it can. Two devices share one game and one Google Drive appDataFolder. What
travels for the game is three Drive files:

* `save:<game>`, the in-game battery save;
* `stateauto:<game>`, the session: the Resume snapshot, its `saveSig` (the
  battery it was taken with), the device that took it, and its picture, all
  in one file (`sessionBundle` / `sessionFromBundle`);
* `frame:<game>`, the library tile's picture (`storeLastFrame`).

The code modelled, by function:

* the game's life on one device: `launchRom` + `loadRom` (a tap on the tile
  or the hero: back into the session where `resumeSessionFor` offers one,
  else boot from the save), the RAF tick (`sessionMoved`), the in-game save
  (the core writes its FS .sav) and the 5 s `persistSave`, `showMainMenu`,
  `resumeGame`, the hero's Close (`unloadGame`), `pagehide` /
  `visibilitychange` (hidden), and a page killed and opened again;
* `persistAutoState` with its `sessionMoved` / `sessionSnapFor` /
  `ckptInFlight` gate and `sessionUnsent`, `persistSave` with `lastSaveSig`,
  `storeLastFrame` with `lastFrameSig`, `markUpload` with `syncRemarked`;
* the checkpoints: `maybeCheckpoint` / `takeCheckpoint` at the end of a
  running tick, then `storeCheckpoint` segment by segment (its newest check,
  `await persistSave`, the session put over a battery that matches
  (`putMatchingSession`) or the moment to the history alone, queued or left
  in `sessionUnsent` under `SESSION_UPLOAD_MS`, `addCheckpoint`); the page's `playing` mark
  (`markPlaying` / `clearPlaying`) and the boot's `noteCrashedRuns`, which
  queues the session of a game whose page died with it running;
* the sync engine, one segment per event between awaits that matter:
  `runFullSync` (Sync now), `flushSyncInner` (the listing, then per queued
  file: read + the session hold-back + start the upload; then the upload
  lands), `pullSyncInner` (the listing, `handoffNews`, the decision after
  `heldGameIsSent`'s read, `takeHandoff` or the Switch offer with its
  `handoffStash`, then the files pass), and `switchToHandoff`;
* what the home screen shows for the game: the paused hero (the screen in
  memory), the closed hero (`renderClosedHero`: the session's picture where
  the session is resumable, else the library picture, cached by
  `heroDrawnFor`), or, on a visit where no game has been played yet, the
  tile (the library picture).

## Abstractions (and why they do not affect the stated properties)

* One game; both devices hold its ROM (the same ROM, unless `clashHold`:
  see the section on fe41c8ab below). Library merges, tombstones, renames
  (but for what one does to a checkpoint in flight, `renameAway`),
  generations and ROM bytes are `DriveLibrary`'s; sign-in and the token are
  `DriveSession`'s. Here the account is signed in throughout.
* Bytes are opaque: a battery is a `Nat` (0 = no save), a moment of play is
  a `Nat` (0 = the boot screen, where a game booted from its save starts),
  and a session is `{ m, sig, dev }`. Content signatures are the contents
  themselves, so `sigOfBytes` equality is equality. Whether the bytes are
  compressed on the way is invisible at this level.
* A session's picture is the picture of its moment and always rides with it.
  (`persistAutoState` writes the picture after the record and queues the
  file again when it lands; a session sent in between goes up without a
  picture and is sent again with it, which ends in the same Drive file.)
* `clock` gives every fresh moment, battery and Drive modifiedTime.
* Drive has no compare-and-swap (`driveUploadFile` sends no precondition),
  modelled as is: an upload writes whatever Drive holds.
* A pull reads a file's bytes at the listing; Drive serving newer bytes to
  the later download only means the next pull fetches the file once more.
* The sync state (`gdrive_sync`: the queue, `sigs`, `rmt`) survives a page
  reload as it stood; `saveSyncState` writes it at every change that matters
  here. In-memory state (`syncRemarked`, `handoffForce`, `handoffStash`,
  the game in memory, a flush or pull in flight) does not.
* A load is one event: `launchRom`'s awaits race pulls through
  `loadingName`, which `DriveLibrary` and `GameLifecycle` model.
* The Sync button is on the home screen, so Sync now is not taken while
  the game runs. A sync asked for while a job runs is queued behind it
  (`runExclusive`) as one flush-then-pull (`chained`); a pull asked for
  behind a job collapses into it the same way (`pullQueued`), which here
  adds a flush before it - a flush with nothing queued sends nothing.
* The toast's Switch is offered once per newer file (`handoffOffered`, a set of
  "key@modifiedTime" since 1d3a4f36c): a pull raises it only where one of the files
  it found is not in the set, so the save found alone after an offer marked its
  session seen is no new offer. Switch clears the set, and so does a page load.
  Here only whether a toast went up since is kept (`offered`), which no step asks.
  Switch is the `switch` event, available while the stash is held, and timing the
  toast out is not tapping it.
* The game here is a GB/GBA game (`markUpload` and `runFullSync` take DS
  games' files too since 2bd23963; a DS game's own branches are not
  modelled: below).
* Both devices run one build, so no session is refused as too new:
  `sessionHeldFor` (`refuseState`, 7881-7891) stays null, and its gates in
  `persistAutoState`, `storeLastFrame`, `maybeCheckpoint` and
  `storeCheckpoint` never fire. A held game only writes less.
* This device's own session and battery writes land, so `persistAutoState`'s
  session, put once its battery is, is put at once here, no
  `unstoredSnap` ever holds a hand-off back (`heldGameIsSent`), and a close or
  a load never asks "Leave without saving your place?"
  (`flushOutgoingSession`: SavePersistence, GameLifecycle).
* The close handlers' writes land. In a quitting browser they reach
  IndexedDB at the next boot through the last gasp (`leaveLastGasp` /
  `takeLastGasp`, 8672-8715, from localStorage, before anything reads the
  session), which ends in the same records.
* Save Center's Resume of a moment (`launchRom`'s `session` with `force`, from
  the local checkpoint history, which keeps the newer save aside first) is
  the player's explicit rollback (SavePersistence's); it is not modelled
  here, and `tap_never_rolls_back_save` is about the tap.
* A checkpoint's `ts`/`play` and the picture it carries are not modelled
  (its picture is its moment's, as a session's is); the history it adds to
  (`addCheckpoint`) is local, and is only the last segment's wait. The
  `SESSION_UPLOAD_MS` throttle is a free choice per checkpoint (`send`).
  `noteCrashedRuns` counts a page whose `playing` mark outlived it; here a
  `reload` with the mark standing.

In web/index.js at 62a2953bf: `launchRom` 8293, `loadRom` 14779,
`persistAutoState` 10538, `putMatchingSession` 10522, `maybeCheckpoint` 10761,
`takeCheckpoint` 10771, `storeCheckpoint` 10798, `noteCrashedRuns` 11065,
`persistSave` 9461, `storeLastFrame` 7909, `showMainMenu` 17195, `unloadGame`
17920, `takeHandoff` 4979, `switchToHandoff` 5005, `heldGameIsSent` 4964,
`handoffNews` 4940, `pullSyncInner` 5063, `flushSyncInner` 4567,
`markUpload` 4512, `runFullSync` 5468, `settleRomClashes` 8050, `moveClashAside`
8110, `renderClosedHero` 17610, `refreshHero` 17663, `resumeGame` 17227,
`applyRemoteRename` 4838, `retireSession` 10486,
`resumeSessionFor` 11356. A line number elsewhere in the text is at bfe5d5c5.

## Results

* Matt's fourteen steps (`fourteen_steps`): for each of the four ways the
  second device opens, saving in game or not, device 2 shows device 1's
  picture, resumes device 1's moment on device 1's save, and device 1 then
  shows and resumes device 2's. The shipped code keeps them too
  (`fourteen_steps_shipped`): the story has no race in it.
* Safety, over every state and event:
  - `tap_never_rolls_back_save`, `tap_resumes`: a tap runs the core on the
    save stored now, going back into the session only where it was taken
    with that save, so no snapshot ever puts an older battery back;
  - `flush_holds_back_unseen_session`, `session_upload_was_approved`,
    `drive_session_written_only_by_upload`: Drive's session changes only
    when an upload lands, and an upload starts only from a flush's read of
    these bytes whose listing showed no copy this device had not seen
    (unless Switch waived it);
  - `pull_unloads_only_a_sent_game` (fixed code): besides Close, Switch and
    the page going, the game in memory is let go only by a pull, and only
    at home, unmoved, with nothing of its save or session waiting to go up
    and its battery the stored save - so a hand-off never discards play;
  - `handed_off_when_sent` + `take_lands` (fixed code): such a game is
    always handed over, every downloaded file landing as downloaded;
  - `pull_redraws_hero`: a pull that lands a file redraws the closed hero
    from what is stored now.
* Convergence (`converges_a_b_a`, `converges_b_a_b`): from each of the 686
  histories of three moves (sync stopped mid-pull, play, play and save,
  Close, Sync, page killed and reopened, Switch; alternating devices),
  syncing each device in turn leaves both resuming the same moment on the
  same save as Drive's copy, each hero showing where its tap goes. With a
  checkpoint's move added (a checkpoint past its check when Main Menu is
  tapped, landing later; 1024 histories), the code converges too
  (`converges_ckpt_*`); at 03f88d6c it did not
  (`audited_diverges_with_checkpoints`).
* The shipped code's counterexamples (each reproduced against the real
  web/index.js by a test in web/tests/handoff.test.mjs, failing before the
  fix): `bug_switch_during_upload`, `bug_close_during_handoff`,
  `bug_resume_during_handoff`; the same traces end safely in the fixed code
  (`regress_*`).
* Open by design, when two devices played without syncing in between:
  `edge_concurrent_play_held_wins`, `edge_closed_copy_yields` (since
  2bd23963 the copy that yields is kept aside on its device),
  `edge_listing_race`; and the picture with the session,
  `edge_closed_picture_yields`.
* A checkpoint's session goes in only where it resumes
  (`checkpoint_session_resumes`), one whose battery is not stored leaves the
  session there and the game due another snapshot
  (`unstored_checkpoint_keeps_session`), and Main Menu's and a hidden page's
  resumes (`snapshot_after_save_resumes`).
* A game held by a name clash, one restored from a ZIP before this device
  first synced included: the sync goes past it to its end
  (`sync_goes_past_a_held_game`), open it waits (`open_game_waits_to_move`),
  and closed it moves aside whole and Drive's takes the name
  (`held_game_moves_aside_whole`). Renamed, open or closed, it leaves no
  session under the old name, a checkpoint in flight included
  (`renamed_game_leaves_no_session`).
* Pictures, clashes and faults (the section on fe41c8ab below): `flush_holds_back_unseen_picture`,
  `held_picture_goes_up`, `pullFiles_clash`, `flush_skips_clash`,
  `faulted_stores_nothing`; the counterexamples found at fe41c8ab,
  `bug_clash_held_switch_takes_other_game` (Switch landed another game's
  save on a game held by a ROM name clash) and
  `bug_fault_checkpoint_unresumable` (a checkpoint landing after a core
  fault stored a session no stored save matched), fixed 2026-12-16: the same
  traces end safely (`regress_*`, with `switch_clash` and
  `fault_checkpoint_stored_battery`), each replayed against the real
  web/index.js (web/tests/handoff.test.mjs, web/tests/ckpt-store.test.mjs),
  failing before the fix.
* The checkpoints at 03f88d6c (`audited`): `bug_checkpoint_after_switch`
  (Switch tapped while a checkpoint packs: the turned-down moment lands back
  over the chosen one and goes up with Switch's re-send) and
  `bug_checkpoint_over_main_menu` (Main Menu tapped while a checkpoint
  awaits `persistSave`: the older moment lands over the newer snapshot).
  Both traces end safely in the fixed code (`regress_*`), each replayed
  against the real web/index.js (web/tests/handoff-ckpt.test.mjs,
  web/tests/ckpt-store.test.mjs), failing before the fix.

## The fixes (`Code.fixed`; the first three already in `audited`)

* `switchToHandoff` re-marks what it re-queues (`syncRemarked`): a flush
  sending this device's own copy when Switch is tapped no longer takes the
  chosen copy off the queue as it lands.
* `pullSyncInner`'s hand-off section acts only on a game still held by the
  player's leave (`stillHeld`: not closed or closing since the section
  began, `loadGen` unmoved unless the game runs); a game closed during the
  downloads is left to the files pass, as any closed game.
* `heldGameIsSent` asks after its read, and the caller checks `running` and
  `loadGen` again in the run that takes the hand-off.

* `takeHandoff` moves the game's session epoch before its first await
  (`sessionEpochs`, as `deleteKeys` does for a delete; bfe5d5c5, 4148), so a
  checkpoint of the copy let go is history wherever it is.
* `storeCheckpoint` asks its question (`currentSnapshot`: `sessionSnapTs` and
  the epoch) again after `await persistSave`, and in the session put's own
  transaction, which also compares the stored battery with the session's.

## Followed to fe41c8ab (2026-12-15)

Line numbers above are bfe5d5c5's; the code since, by function:

* Pictures (`flushSyncInner`, `pullSyncInner`): the flush leaves a picture
  this device has never synced (`!sigs[name]`) queued and unread while its
  listing shows one on Drive this device has not seen (`rmt`); the pull
  brings Drive's down over a closed game's and the flush after drops the
  entry (`queuedMissing`). The game in memory's picture is never brought
  down, so the pull marks Drive's seen instead, once the game has stored a
  picture this session (`framePictured`, `lastFrameSig`), it is queued, and
  no Switch is on offer (`handoffLive`): the flush after sends this one.
  Modelled (`fileStep`, the flush's `unseenPic`); results
  `flush_holds_back_unseen_picture`, `held_picture_goes_up`,
  `edge_closed_picture_yields`.
* ROM name clashes (27c92fa0): both syncs start with `settleRomClashes`,
  which moves a game here that is another game than Drive's of its name to
  a numbered name, or, where the move fails, holds it (`romClashHeld`); the
  flush and the files pass skip every file of a held game. Here the one game
  is the same ROM on both devices, so nothing is moved or held, unless the
  `clashHold` event says otherwise: the device's game is then another game,
  Drive's files another's (`clash`), until a sync moves it (`clashMove`).
  A game restored from a ZIP is settled the same way whatever its ROM, where
  Drive holds progress of its name other than what this device last left there
  (`restore:` markers; which games those are,
  the rename and the ROM comparison are `DriveLibrary`'s). The code can also
  move a game that is open here, which then plays on under its new name:
  out of this model, so `clashMove` takes a closed one. The hand-off section did not ask `romClashHeld`:
  `bug_clash_held_switch_takes_other_game`, fixed 2026-12-16 (the section
  and `switchToHandoff` ask it); what asks is proved (`pullFiles_clash`,
  `flush_skips_clash`, `switch_clash`).
* The core fault (472515f7, `coreFault`): `persistSave`, `persistAutoState`
  and `storeLastFrame` return on `faultStopped`, the frame loop stops, the
  card offers only Reload, and `clearPlaying` keeps the mark so the next
  boot's `noteCrashedRuns` counts the run (it also logs the trace, not
  modelled). The `fault` event and `faulted`; `faulted_stores_nothing`, and
  the one store that still went ahead, a checkpoint already in flight:
  `bug_fault_checkpoint_unresumable`, fixed (`putMatchingSession`; under a
  fault the moment does not join the history either). Over-approximated: the Main Menu, Close,
  Sync and Switch stay enabled under the card (their stores return).
* DS games were local-only (`driveExcluded`) until 2bd23963, which syncs
  them as any game: a DS game can now be handed off, and this model does
  not check that it is (the game here is a GB/GBA game). The DS branches of `loadRom`,
  `persistSave` (its dirty-flag shortcut stores what the signature check
  would, where writes land), `liveSaveSig`, `takeCheckpoint`, `unloadGame`
  and `renderClosedHero`, and `ndsOffFor` in `persistAutoState` /
  `framePictured`, are not modelled.
* Not modelled, writing less or nothing here: `launchRom`'s return while an
  update's reload is coming (`appUpdating`, `WebState/ServiceWorker`);
  `storeLastFrame` skipping a blank screen (a moment here is never blank;
  one skipped leaves `lastFrameSig` as it was) and clearing the picture
  batch's blank mark (`WebState/Thumbnails`); the relay pause in
  `showMainMenu` / `resumeGame` and the dimmed flight home
  (`WebState/RunPause`); `firstListingSettled` (the home screen's tiles).

## Followed to 2bd23963 (2026-12-16, "DS games sync to Drive")

* The files pass keeps a save here that is neither the last synced
  (`sigs`) nor Drive's aside before it writes Drive's over it
  (`keepOldSave`, with a toast): `keepOld` in `fileStep`, field `old` (the
  kept record; its own sync, a keep refused, and a second keep dropping the
  first are `DriveLibrary.Keep`'s: here one device's clock stamps every
  record, so every keep stores). `kept` counts it, so
  `edge_closed_copy_yields`, where the boot pull lands the other device's
  save over an unsent one, now finds the unsent one kept aside (before, it
  was gone everywhere). `edge_concurrent_play_held_wins` keeps its
  statement: device 1's save there had reached Drive.
* The flush sends a DS game's ROM last and not while a DS game runs, and
  `unloadGame` of a DS game schedules a flush: no ROM and no DS game is
  modelled here. `loadRom` no longer toasts that DS games stay here.
* 53a5d16c: the keep is stamped past the record there
  (`keepReplacedSave`), so every keep stores, as `keepOld` already had it;
  and nothing is kept for a game loaded or loading when its download ends,
  as `keepOld` already sits in `fileStep`'s closed-game branch (the files
  pass never writes an open game's save).

## Not followed: the save held back (9b4be01fb)

`uploadOne` leaves queued a save Drive has and this device has never had (neither
`sigs` nor `rmt`), and a pull follows the flush. Here the flush still sends it
(`tick`), so a history in which both devices saved before either had synced ends here
with the later flush's save on Drive, where the code keeps the closed copy aside or
offers Switch. `DriveLibrary` has the hold (`unseen_stays`).
-/

namespace WebState.Handoff

/-! ## Values -/

inductive Dev | a | b
  deriving DecidableEq, Repr

inductive Key | save | sess | frame
  deriving DecidableEq, Repr

/-- One value per Drive file of the game. -/
structure KMap (α : Type) where
  save : α
  sess : α
  frame : α
  deriving DecidableEq, Repr

namespace KMap
def get {α : Type} (m : KMap α) : Key → α
  | .save => m.save
  | .sess => m.sess
  | .frame => m.frame
def set {α : Type} (m : KMap α) (k : Key) (v : α) : KMap α :=
  match k with
  | .save => { m with save := v }
  | .sess => { m with sess := v }
  | .frame => { m with frame := v }
def all {α : Type} (v : α) : KMap α := ⟨v, v, v⟩
end KMap

/-- A session (`stateauto:<game>`): the moment, `saveSig` (0 = taken with no
save, which counts: `sessionBundle` keeps `null`), and `by`/`dev`. -/
structure Sess where
  m : Nat
  sig : Nat
  dev : Dev
  deriving DecidableEq, Repr

/-- A Drive file's bytes. -/
inductive Blob
  | save (v : Nat)
  | sess (s : Sess)
  | frame (m : Nat)
  deriving DecidableEq, Repr

/-- One entry of `handoffNews`: a file, the newer bytes, Drive's modifiedTime. -/
structure News where
  k : Key
  b : Blob
  mt : Nat
  deriving DecidableEq, Repr

abbrev Listing := KMap (Option (Blob × Nat))

/-- Where the game is on the device: not loaded (the closed hero or the
tile), held paused at the Main Menu (`body.paused`), or running. -/
inductive Mode | closed | home | running
  deriving DecidableEq, Repr

/-- The sync engine of one device (`runExclusive` runs one job at a time). -/
inductive Eng
  | idle
  /-- A flush asked for (`flushSync`); `thenPull` when a pull follows it. -/
  | flushReady (thenPull : Bool)
  /-- `flushSyncInner` after `driveListMap`: the keys still to go through. -/
  | flushing (list : Listing) (todo : List Key) (thenPull : Bool)
  /-- An upload on the wire (`driveUploadFile`). -/
  | sending (list : Listing) (todo : List Key) (thenPull : Bool) (k : Key) (b : Blob)
  | pullReady
  /-- `pullSyncInner` after `driveListMap`, at the hand-off section. -/
  | pullHand (list : Listing)
  /-- `handoffNews` has downloaded; `g0` is `loadGen` as the section began. -/
  | pullNews (list : Listing) (news : List News) (g0 : Nat)
  /-- `heldGameIsSent` awaiting its `dbGet`; `sent1` is what it checked first. -/
  | pullCheck (list : Listing) (news : List News) (sent1 : Bool) (g0 : Nat)
  /-- The files pass. -/
  | pullFiles (list : Listing)
  deriving Repr

/-- Which code: as shipped in 43b30d1c; with the first audit's fixes, the
code at 03f88d6c (`audited`); or the code at 62a2953bf (`fixed`), where also
`takeHandoff` moves the session's epoch, the hand-off and Switch leave a game
held by a name clash alone, and `storeCheckpoint` asks again after its
`await persistSave` and puts only a session whose battery is the one stored.
The checkpoints are 03f88d6c's in `shipped`
and `audited`; the traces on `shipped` take none. -/
inductive Code | shipped | audited | fixed
  deriving DecidableEq, Repr

/-- A checkpoint in flight (`ckptInFlight`, one per page): `takeCheckpoint`
copied the moment and the battery (`packing`, the worker packs them); then
`storeCheckpoint` checked it is still the newest snapshot and is awaiting
its `persistSave` (`saving`), has put the session and awaits the put
(`storing`), and has queued it or not and awaits `addCheckpoint`, the local
history (`indexing`); the `finally` lets it go. -/
inductive Ck
  | none
  | packing (x : Sess)
  | saving (x : Sess)
  | storing
  | indexing
  deriving DecidableEq, Repr

/-- No checkpoint in flight (`!ckptInFlight`). -/
def Ck.idle : Ck → Bool
  | .none => true
  | _ => false

/-- One device. -/
structure Dv where
  mode : Mode := .closed
  /-- The core's moment (meaningful while the game is loaded). -/
  moment : Nat := 0
  /-- The battery in the core's FS .sav (`liveSaveSig`); 0 = none. -/
  battery : Nat := 0
  /-- `sessionMoved`. -/
  moved : Bool := true
  /-- `sessionSnapFor === game`. -/
  snapped : Bool := false
  /-- `lastSaveSig` (0 = null). -/
  lastSave : Nat := 0
  /-- `lastFrameSig`. -/
  lastFrame : Option Nat := none
  /-- `loadGen`. -/
  gen : Nat := 0
  /-- IndexedDB: `save:`, `stateauto:` (+ `sessionpic:`), `frame:`. -/
  files : KMap (Option Blob) := KMap.all none
  /-- `syncState.queueUp`. -/
  queued : KMap Bool := KMap.all false
  /-- `syncRemarked`. -/
  remarked : KMap Bool := KMap.all false
  /-- `syncState.sigs`. -/
  sigs : KMap (Option Blob) := KMap.all none
  /-- `syncState.rmt` (0 = none). -/
  rmt : KMap Nat := KMap.all 0
  /-- `handoffForce` holds the session key. -/
  force : Bool := false
  /-- `handoffStash` (its news). -/
  stash : List News := []
  /-- The Switch toast was put up since the last Switch or page load
  (`handoffOffered` holds something). -/
  offered : Bool := false
  /-- `playedThisVisit`: the hero is up (else the library opens on its tiles). -/
  heroUp : Bool := false
  /-- The closed hero's picture (a moment) and `heroDrawnFor === game`. -/
  drawn : Nat := 0
  drawnFor : Bool := false
  eng : Eng := .idle
  /-- A flush and a pull queued behind the running job (`runExclusive`). -/
  chained : Bool := false
  /-- `ckptInFlight`, and where it stands. -/
  ckpt : Ck := .none
  /-- The checkpoint in flight is still the newest snapshot of the game:
  `sessionSnapTs.get(game)` is its `ts` and `sessionEpoch(game)` its epoch. -/
  newest : Bool := false
  /-- `sessionUnsent.has(game)`: a checkpoint's session stored, not queued. -/
  unsent : Bool := false
  /-- `playingMarked`: the page's mark that its game is running in view, which
  a page killed with it standing leaves for the next boot (`noteCrashedRuns`). -/
  playing : Bool := false
  /-- `faultStopped`: the core trapped with the game open (`coreFault`). The
  game stops where it is, the card offers only Reload, and nothing more is
  stored from that core; the `playing` mark stays (`clearPlaying` returns on
  `coreFaulted`), so the next boot counts the run as a crash. -/
  faulted : Bool := false
  /-- The game here is another game than Drive's of the same name, and
  `settleRomClashes` could not move it to a numbered name yet (being loaded,
  in a link, or its transaction failed): `romClashHeld` holds it, and the
  flush and the files pass skip every file of it. -/
  clash : Bool := false
  /-- What moved to a numbered name when a held game was let go of: that
  game's files, each as it was here (`moveClashAside`, `applyRemoteRename`). -/
  aside : KMap (Option Blob) := KMap.all none
  /-- IndexedDB `oldsave:<game>`: the save a pull kept aside (0: none).
  Local here: the kept record's own sync is `DriveLibrary.Keep`'s. -/
  old : Nat := 0
  deriving Repr

structure S where
  a : Dv := {}
  b : Dv := {}
  drv : Listing := KMap.all none
  clock : Nat := 0
  deriving Repr

def init : S := {}

def S.dev (s : S) : Dev → Dv
  | .a => s.a
  | .b => s.b
def S.setDev (s : S) (d : Dev) (v : Dv) : S :=
  match d with
  | .a => { s with a := v }
  | .b => { s with b := v }

/-! ## What the device holds and shows -/

def saveVal : Option Blob → Nat
  | some (.save v) => v
  | _ => 0
def sessOf : Option Blob → Option Sess
  | some (.sess x) => some x
  | _ => none
def frameOf : Option Blob → Nat
  | some (.frame m) => m
  | _ => 0

/-- `resumeSessionFor` / `autoStateMatchesSave`: the session, while the save
stored now is the one it was taken with. -/
def resumable (v : Dv) : Option Sess :=
  match sessOf (v.files.get .sess) with
  | some x => if x.sig = saveVal (v.files.get .save) then some x else none
  | none => none

/-- The closed hero's picture as `renderClosedHero` draws it fresh: the
session's where it can be resumed, else the library picture. -/
def heroPic (v : Dv) : Nat :=
  match resumable v with
  | some x => x.m
  | none => frameOf (v.files.get .frame)

/-- What the home screen shows for the game: the paused screen, the closed
hero (as last drawn), or the tile's library picture. -/
def shown (v : Dv) : Nat :=
  if v.mode ≠ .closed then v.moment
  else if v.heroUp then v.drawn
  else frameOf (v.files.get .frame)

/-- Where a tap on the game goes: the game in memory, else the session's
moment where it is resumable, else the boot (0). -/
def resumePoint (v : Dv) : Nat :=
  if v.mode ≠ .closed then v.moment
  else match resumable v with
    | some x => x.m
    | none => 0

/-! ## The device's own writes -/

/-- `markUpload`: queued, or re-marked when already queued. -/
def mark (v : Dv) (k : Key) : Dv :=
  if v.queued.get k then { v with remarked := v.remarked.set k true }
  else { v with queued := v.queued.set k true }

/-- `persistAutoState`: the snapshot is skipped when the game has not moved
since the last one (a checkpoint's counts) and no checkpoint is in flight;
then a checkpoint's session still unsent is queued (`sessionUnsent`; the
`checkpointLanded()` it waits on has resolved, so the queueing is a microtask
away). A snapshot taken is the newest (`sessionSnapTs`), so a checkpoint in
flight is history. -/
def persistAutoState (v : Dv) (d : Dev) : Dv :=
  if v.mode = .closed || v.faulted then v
  else if !v.moved && v.snapped && v.ckpt.idle then
    if v.unsent then mark { v with unsent := false } .sess else v
  else mark { v with files := v.files.set .sess (some (.sess ⟨v.moment, v.battery, d⟩)),
                     moved := false, snapped := true, newest := false, unsent := false } .sess

/-- `persistSave`: the FS .sav into `save:<game>` when it changed since
`lastSaveSig`; an empty .sav is no save. -/
def persistSave (v : Dv) : Dv :=
  if v.mode = .closed || v.faulted || v.battery = 0 || v.battery = v.lastSave then v
  else mark { v with files := v.files.set .save (some (.save v.battery)),
                     lastSave := v.battery } .save

/-- `storeLastFrame({ force })`. -/
def storeFrame (force : Bool) (v : Dv) : Dv :=
  if v.mode = .closed || v.faulted then v
  else if !force && v.lastFrame = some v.moment then v
  else mark { v with lastFrame := some v.moment,
                     files := v.files.set .frame (some (.frame v.moment)) } .frame

/-- `refreshHomeRecent` -> `refreshHero` -> `renderClosedHero`: redraws only
when `heroDrawnFor` is not this game. -/
def refresh (v : Dv) : Dv :=
  if v.mode = .closed && v.heroUp && !v.drawnFor then
    { v with drawn := heroPic v, drawnFor := true }
  else v

/-! ## User events -/

/-- A tap on the tile or the hero (`openLibraryGame` / `heroPrimary`): the
game in memory carries on (`resumeGame`); otherwise `launchRom` with
`resume`, and `loadRom` installs the stored save, boots, and puts the
session back in the same run where its `saveSig` is the battery installed.
Applying a state restores the battery RAM it carries. -/
def tap (v : Dv) : Dv :=
  match v.mode with
  | .running => v
  | .home => { v with mode := .running, gen := v.gen + 1 }
  | .closed =>
    let bat := saveVal (v.files.get .save)
    let base : Dv := { v with mode := .running, gen := v.gen + 1, battery := bat,
                              lastSave := bat, lastFrame := none, moved := true,
                              heroUp := true, moment := 0 }
    match resumable v with
    | some x => if x.sig = bat then { base with moment := x.m, battery := x.sig } else base
    | none => base

/-- `showMainMenu` (the paused tick's `clearPlaying` with it). -/
def mainMenu (v : Dv) (d : Dev) : Dv :=
  if v.mode ≠ .running then v
  else
    let v := persistAutoState (persistSave (storeFrame true v)) d
    { v with mode := .home, drawn := v.moment, drawnFor := true, heroUp := true,
             playing := false }

/-- `pagehide` (and `visibilitychange` hidden): `clearPlaying`, the save, the
session, and the picture where the screen changed since the last one. A
faulted page does none of them: its stores return on `faultStopped`, and
`clearPlaying` on `coreFaulted`, so the mark stays for the next boot. -/
def hide (v : Dv) (d : Dev) : Dv :=
  if v.faulted then v
  else { storeFrame false (persistAutoState (persistSave v) d) with playing := false }

/-- The hero's Close (`unloadGame`): shown only for the game paused at home. -/
def close (v : Dv) (d : Dev) : Dv :=
  if v.mode ≠ .home then v
  else
    let v := persistSave (storeFrame true (persistAutoState { v with gen := v.gen + 1 } d))
    refresh { v with mode := .closed, battery := 0, playing := false }

/-- The page is killed and opened again: what IndexedDB and the sync state
hold survives, nothing in memory does. A page killed with its game running
in view left its `playing` mark, and the next boot (`noteCrashedRuns`)
queues the game's session: its last checkpoint may not have been. -/
def reload (v : Dv) : Dv :=
  let w : Dv :=
    { v with mode := .closed, moment := 0, battery := 0, moved := true, snapped := false,
             lastSave := 0, lastFrame := none, gen := v.gen + 1,
             remarked := KMap.all false, force := false, stash := [], offered := false,
             heroUp := false, drawnFor := false, eng := .idle, chained := false,
             ckpt := .none, newest := false, unsent := false, playing := false,
             faulted := false }
  if v.playing && (v.files.get .sess).isSome then mark w .sess else w

/-! ## Checkpoints -/

/-- `maybeCheckpoint` -> `takeCheckpoint`, at the end of a running tick: the
moment and the battery (`flushSoloSave`, then the file) copied, the game
counted as not moved, and this the newest snapshot. -/
def ckptTake (v : Dv) (d : Dev) : Dv :=
  if v.mode = .running && v.ckpt.idle && !v.faulted then
    { v with moved := false, snapped := true, newest := true,
             ckpt := .packing ⟨v.moment, v.battery, d⟩ }
  else v

/-- The checkpoint's next segment. `send` is `storeCheckpoint`'s
`SESSION_UPLOAD_MS` throttle: queued for Drive, or left in `sessionUnsent`. -/
def ckptStep (c : Code) (send : Bool) (v : Dv) : Dv :=
  match v.ckpt with
  | .none => v
  | .packing x =>
    -- `storeCheckpoint`'s first check; then the battery it carries is stored,
    -- where the game is still loaded and that battery is not already (`fixed`:
    -- and the checkpoint carries one).
    if !v.newest then { v with ckpt := .none }
    else
      let v := if v.mode ≠ .closed && x.sig ≠ v.lastSave && (c ≠ .fixed || x.sig ≠ 0)
        then persistSave v else v
      { v with ckpt := .saving x }
  | .saving x =>
    -- After `await persistSave`: the session put. `fixed` (`putMatchingSession`)
    -- asks again, and compares the stored battery, in the put's transaction; with
    -- another one there the session stays as it was, the game counts as moved
    -- (`retrySnapshot`), and the moment only joins the history.
    if c ≠ .fixed then { v with files := v.files.set .sess (some (.sess x)), ckpt := .storing }
    else if !v.newest then { v with ckpt := .none }
    else if x.sig = saveVal (v.files.get .save) then
      { v with files := v.files.set .sess (some (.sess x)), ckpt := .storing }
    else { v with moved := v.moved || v.mode ≠ .closed,
                  ckpt := if v.faulted then .none else .indexing }
  | .storing =>
    -- `fixed`: overtaken since the put, it leaves the queueing to what did.
    if c = .fixed && !v.newest then { v with ckpt := .none }
    else
      let v := if send then mark { v with unsent := false } .sess else { v with unsent := true }
      { v with ckpt := .indexing }
  | .indexing => { v with ckpt := .none }

/-- A flush then a pull: started now, or queued behind the running job. -/
def startSync (v : Dv) : Dv :=
  match v.eng with
  | .idle => { v with eng := .flushReady true }
  | _ => { v with chained := true }

/-- `runFullSync`: the game in memory stored now, every local file queued,
then a flush and a pull. -/
def syncNow (v : Dv) (d : Dev) : Dv :=
  if v.mode = .running then v
  else
    let v := persistSave (persistAutoState v d)
    let q (k : Key) := v.queued.get k || (v.files.get k).isSome
    startSync { v with queued := ⟨q .save, q .sess, q .frame⟩ }

/-! ## The hand-off -/

/-- `takeHandoff`: `unloadGame({ flushSave: false, picture: false })` - the
copy in memory goes and nothing of it is written - then the news lands, and
the closed hero is due a redraw. -/
def land (v : Dv) (n : News) : Dv :=
  { v with files := v.files.set n.k (some n.b), sigs := v.sigs.set n.k (some n.b),
           rmt := v.rmt.set n.k n.mt }
def take (v : Dv) (news : List News) : Dv :=
  news.foldl land { v with mode := .closed, battery := 0, gen := v.gen + 1, drawnFor := false,
                           playing := false }
/-- `fixed` (bfe5d5c5): `takeHandoff` also moves the session's epoch before its
first await, as `deleteKeys` does, so a checkpoint of the copy let go is
history. -/
def takeC (c : Code) (v : Dv) (news : List News) : Dv :=
  if c = .fixed then take { v with newest := false } news else take v news

/-- The offer (`handoffStash`, the session marked seen, the toast). -/
def markSeen (v : Dv) (n : News) : Dv :=
  if n.k = .sess then { v with rmt := v.rmt.set .sess n.mt } else v
def offer (v : Dv) (news : List News) : Dv :=
  let kept := v.stash.filter (fun o => !news.any (fun n => n.k == o.k))
  news.foldl markSeen { v with stash := kept ++ news, offered := true }

/-- `handoffNews`: Drive's save and session where they changed since this
device saw them and differ from what it holds (the same bytes are marked
seen instead). -/
def newsStep (list : Listing) (acc : Dv × List News) (k : Key) : Dv × List News :=
  let (v, news) := acc
  match list.get k with
  | none => (v, news)
  | some (b, mt) =>
    if v.rmt.get k = mt then (v, news)
    else if v.files.get k = some b then
      ({ v with sigs := v.sigs.set k (some b), rmt := v.rmt.set k mt }, news)
    else (v, news ++ [⟨k, b, mt⟩])
def handoffNews (v : Dv) (list : Listing) : Dv × List News :=
  [Key.save, Key.sess].foldl (newsStep list) (v, [])

/-- The synchronous half of `heldGameIsSent`, before its `dbGet`. -/
def sentBefore (v : Dv) : Bool :=
  !v.moved && v.snapped && !v.queued.get .save && !v.queued.get .sess

/-- The fixed code's "still the game in memory, by the player's leave": not
unloaded or being unloaded, and no load or Resume since - unless that was a
Resume and the game runs (the offer is for exactly that game). -/
def stillHeld (v : Dv) (g0 : Nat) : Bool :=
  v.mode != .closed && (v.gen == g0 || v.mode == .running)

/-- Switch's re-send of one file: queued again, its sig forgotten, the
session's hold-back waived (`handoffForce`); fixed: re-marked. -/
def resend (c : Code) (v : Dv) (n : News) : Dv :=
  let v := mark { v with sigs := v.sigs.set n.k none, force := v.force || n.k == .sess } n.k
  if c ≠ .shipped then { v with remarked := v.remarked.set n.k true } else v

/-- `switchToHandoff`: the stash lands as the hand-off does, and is sent up
again over whatever this device sent meanwhile. Fixed: also re-marked, so a
flush that is sending this device's older copy right now keeps it queued;
and nothing for a game held by a name clash since its offer. -/
def switch (c : Code) (v : Dv) : Dv :=
  if v.mode = .closed || v.stash.isEmpty || (c = .fixed && v.clash) then v
  else
    let news := v.stash
    let v : Dv := { v with stash := [], offered := false,
                           queued := (v.queued.set .save false).set .sess false }
    startSync (refresh (news.foldl (resend c) (takeC c v news)))

/-! ## The engine -/

/-- `handoffLive`: a Switch to another device's moment is still on offer,
Drive (this pull's listing) still holding a file the stash offered. -/
def handoffLive (v : Dv) (list : Listing) : Bool :=
  v.stash.any fun n => match list.get n.k with
    | some (_, mt) => mt == n.mt
    | none => false

/-- 2bd23963: before the files pass writes Drive's save `b` here, a save
here that is neither the last synced nor Drive's is kept aside
(`keepOldSave`, stamped now; one device's clock stamps every record here,
so the keep always stores). -/
def keepOld (v : Dv) (k : Key) (b : Blob) : Nat :=
  let mine := v.files.get .save
  if k == .save && mine.isSome && mine ≠ v.sigs.get .save && mine ≠ some b then
    saveVal mine else v.old

/-- The files pass of `pullSyncInner`: per Drive file, unless the game is
held by a name clash (`romClashHeld`), in memory or unchanged since seen,
the bytes are written where they differ from what this device last agreed
(`sigs`); then anything held here that Drive lacks is queued, unless the
game is held by a clash; then the home screen renders. The game in memory's
picture, queued here and stored this session (`framePictured`,
`lastFrameSig` not null), marks Drive's seen unless a Switch is on offer
(`handoffLive`), so the flush after sends this device's over it. A picture
written here while queued sets `queuedMissing`: the flush that follows
(`scheduleFlush`, here any `trigger`) finds it synced and drops it. -/
def fileStep (list : Listing) (v : Dv) (k : Key) : Dv :=
  match list.get k with
  | none => v
  | some (b, mt) =>
    if v.clash then v
    else if v.mode ≠ .closed then
      if k == .frame && v.lastFrame.isSome && !handoffLive v list && v.queued.get .frame &&
          v.rmt.get .frame != mt then { v with rmt := v.rmt.set .frame mt }
      else v
    else if v.rmt.get k = mt then v
    else
      let w := if v.sigs.get k ≠ some b then
          { v with files := v.files.set k (some b), sigs := v.sigs.set k (some b),
                   drawnFor := false }
        else v
      { w with rmt := w.rmt.set k mt, old := keepOld v k b }
def pullFiles (v : Dv) (list : Listing) : Dv :=
  let v := [Key.save, Key.sess, Key.frame].foldl (fileStep list) v
  let up (k : Key) := v.queued.get k || (!v.clash && (list.get k).isNone && (v.files.get k).isSome)
  refresh { v with queued := ⟨up .save, up .sess, up .frame⟩,
                   eng := if v.chained then .flushReady true else .idle, chained := false }

/-- One segment of the device's engine. -/
def tick (c : Code) (s : S) (d : Dev) : S :=
  let v := s.dev d
  match v.eng with
  | .idle => s
  | .flushReady tp => s.setDev d { v with eng := .flushing s.drv [.save, .sess, .frame] tp }
  | .flushing _ [] tp =>
    s.setDev d { v with eng := if tp then .pullReady else if v.chained then .flushReady true else .idle,
                        chained := if tp then v.chained else false }
  | .flushing list (k :: rest) tp =>
    if !v.queued.get k then s.setDev d { v with eng := .flushing list rest tp }
    -- A game held by a name clash: left queued, untouched (`romClashHeld`).
    else if v.clash then s.setDev d { v with eng := .flushing list rest tp }
    else
      -- `syncRemarked.delete`, `readSyncBytes`, `handoffForce.delete`.
      let forced := k == .sess && v.force
      let v : Dv := { v with remarked := v.remarked.set k false,
                             force := if k == .sess then false else v.force }
      let next := Eng.flushing list rest tp
      -- A picture this device has never synced does not go over one on
      -- Drive it has not seen: it stays queued, unread, for the pull to
      -- bring Drive's down (or, the game in memory, to mark it seen).
      let unseenPic := match list.get k with
        | some (_, mt) => k == Key.frame && v.sigs.get k == none && v.rmt.get k != mt
        | none => false
      if unseenPic then s.setDev d { v with eng := next } else
      match v.files.get k with
      | none => s.setDev d { v with queued := v.queued.set k false, eng := next }
      | some b =>
        -- The session another device wrote since this one saw Drive's copy.
        let unseen := match list.get k with
          | some (_, mt) => v.rmt.get k != mt
          | none => false
        if k == .sess && unseen && v.sigs.get k != some b && !forced then
          s.setDev d { v with eng := next }
        else if (list.get k).isNone || v.sigs.get k != some b then
          s.setDev d { v with eng := .sending list rest tp k b }
        else
          s.setDev d { v with sigs := v.sigs.set k (some b),
                              queued := v.queued.set k false, eng := next }
  | .sending list rest tp k b =>
    let mt := s.clock + 1
    let v : Dv := { v with rmt := v.rmt.set k mt, sigs := v.sigs.set k (some b),
                           queued := if v.remarked.get k then v.queued else v.queued.set k false,
                           eng := .flushing list rest tp }
    { (s.setDev d v) with drv := s.drv.set k (some (b, mt)), clock := mt }
  | .pullReady => s.setDev d { v with eng := .pullHand s.drv }
  | .pullHand list =>
    -- `fixed`: not a game held by a name clash (2026-12-16).
    if v.mode = .closed || (c = .fixed && v.clash) then s.setDev d { v with eng := .pullFiles list }
    else
      let (v, news) := handoffNews v list
      s.setDev d { v with eng := .pullNews list news v.gen }
  | .pullNews list news g0 =>
    if news.isEmpty then s.setDev d { v with eng := .pullFiles list }
    else match c with
    | .shipped =>
      -- `onHome` and `heldGameIsSent`'s first checks, then its `dbGet`.
      if v.mode ≠ .running then s.setDev d { v with eng := .pullCheck list news (sentBefore v) g0 }
      else s.setDev d { (offer v news) with eng := .pullFiles list }
    | .audited | .fixed =>
      if !stillHeld v g0 then s.setDev d { v with eng := .pullFiles list }
      else if v.mode ≠ .running then s.setDev d { v with eng := .pullCheck list news true g0 }
      else s.setDev d { (offer v news) with eng := .pullFiles list }
  | .pullCheck list news sent1 g0 =>
    match c with
    | .shipped =>
      let sent := sent1 && v.battery == saveVal (v.files.get .save)
      if sent && v.mode != .closed then s.setDev d { (take v news) with eng := .pullFiles list }
      else s.setDev d { (offer v news) with eng := .pullFiles list }
    | .audited | .fixed =>
      -- Asked again in the run that acts: nothing changed since the read.
      let sent := sentBefore v && v.battery == saveVal (v.files.get .save) &&
                  v.mode == .home && v.gen == g0
      if sent then s.setDev d { (takeC c v news) with eng := .pullFiles list }
      else if stillHeld v g0 then s.setDev d { (offer v news) with eng := .pullFiles list }
      else s.setDev d { v with eng := .pullFiles list }
  | .pullFiles list => s.setDev d (pullFiles v list)

/-! ## Events -/

inductive Ev
  | tap (d : Dev)
  /-- Frames run (the RAF tick): a new moment. -/
  | frames (d : Dev)
  /-- The game saves in game: the core writes its FS .sav. -/
  | gameSaves (d : Dev)
  /-- The 5 s `persistSave`. -/
  | autosave (d : Dev)
  | mainMenu (d : Dev)
  | hide (d : Dev)
  | close (d : Dev)
  | reload (d : Dev)
  | syncNow (d : Dev)
  /-- A flush then a pull (the debounce, the 3 min poll, the tab coming back). -/
  | trigger (d : Dev)
  /-- A pull alone (boot; the poll with nothing queued). -/
  | pull (d : Dev)
  | switch (d : Dev)
  /-- The device's engine runs its next segment. -/
  | tick (d : Dev)
  /-- A running tick takes a checkpoint (every 60 s of play). -/
  | ckptTake (d : Dev)
  /-- The checkpoint in flight runs its next segment. -/
  | ckpt (d : Dev) (send : Bool)
  /-- The core traps with the game open (`coreFault`): the game stops where
  it is (no more frames, saves or checkpoints taken; `stopFaultedGame`), and
  the card's Reload is the way on (`reload`). -/
  | fault (d : Dev)
  /-- A sync's `settleRomClashes` finds that the game here is another game
  than Drive's of the same name, and cannot move it aside: until it can,
  `romClashHeld` holds it. -/
  | clashHold (d : Dev)
  /-- A later sync moves it: closed here, it goes to a numbered name with all
  it has (`moveClashAside`), and Drive's game has the name. -/
  | clashMove (d : Dev)
  deriving DecidableEq, Repr

def onDev (s : S) (d : Dev) (f : Dv → Dv) : S := s.setDev d (f (s.dev d))

/-- A tap, which the fault card covers. -/
def tapLive (v : Dv) : Dv := if v.faulted then v else tap v
/-- `coreFault`: only with a game open. -/
def faultAt (v : Dv) : Dv := if v.mode ≠ .closed then { v with faulted := true } else v
def clashAt (v : Dv) : Dv := { v with clash := true }
/-- What a rename (`applyRemoteRename`, `renameGame`) does to the name left
behind: its records go, and its session epoch moves (`retireSession`), so a
checkpoint in flight is history. A game open then plays on under its new name,
out of this model. -/
def renameAway (v : Dv) : Dv := { v with files := KMap.all none, newest := false }
/-- `moveClashAside`: nothing of this name is left here, sync state included. -/
def moveAside (v : Dv) : Dv :=
  if v.clash && v.mode = .closed then
    { renameAway v with
             clash := false, aside := v.files, old := 0,
             queued := KMap.all false, remarked := KMap.all false, sigs := KMap.all none,
             rmt := KMap.all 0, force := false, stash := [], offered := false,
             snapped := false, unsent := false, drawnFor := false }
  else v

def step (c : Code) (s : S) : Ev → S
  | .tap d => onDev s d tapLive
  | .frames d =>
    if (s.dev d).mode = .running ∧ (s.dev d).faulted = false then
      { onDev s d (fun v => { v with moment := s.clock + 1, moved := true, playing := true })
        with clock := s.clock + 1 }
    else s
  | .gameSaves d =>
    if (s.dev d).mode = .running ∧ (s.dev d).faulted = false then
      { onDev s d (fun v => { v with battery := s.clock + 1 }) with clock := s.clock + 1 }
    else s
  | .autosave d => onDev s d persistSave
  | .mainMenu d => onDev s d (fun v => mainMenu v d)
  | .hide d => onDev s d (fun v => hide v d)
  | .close d => onDev s d (fun v => close v d)
  | .reload d => onDev s d reload
  | .syncNow d => onDev s d (fun v => syncNow v d)
  | .trigger d => onDev s d startSync
  | .pull d => onDev s d (fun v => match v.eng with
      | .idle => { v with eng := .pullReady }
      | _ => startSync v)
  | .switch d => onDev s d (switch c)
  | .tick d => tick c s d
  | .ckptTake d => onDev s d (fun v => ckptTake v d)
  | .ckpt d send => onDev s d (ckptStep c send)
  | .fault d => onDev s d faultAt
  | .clashHold d => onDev s d clashAt
  | .clashMove d => onDev s d moveAside

def run (c : Code) (s : S) (es : List Ev) : S := es.foldl (step c) s

inductive Reachable (c : Code) : S → Prop
  | init : Reachable c init
  | step {s} (e : Ev) : Reachable c s → Reachable c (step c s e)

theorem reachable_run (c : Code) (es : List Ev) :
    ∀ s, Reachable c s → Reachable c (run c s es) := by
  induction es with
  | nil => intro s h; exact h
  | cons e es ih => intro s h; exact ih _ (Reachable.step e h)

/-! ## Stories -/

/-- Run the device's engine to idle: a flush and a pull take at most
1 + 2·3 + 1 + 4 segments here, and one more may be queued behind. -/
def settle (d : Dev) : List Ev := List.replicate 26 (.tick d)
def sync (d : Dev) : List Ev := .syncNow d :: settle d

/-- The moment `d` resumes, and Drive's session moment. -/
def driveMoment (s : S) : Nat :=
  match s.drv.get .sess with
  | some (.sess x, _) => x.m
  | _ => 0

/-! ## Matt's fourteen steps -/

/-- How device 2 comes to step 4 (web/e2e/fourteen-steps.e2e.mjs's four):
a browser that never opened the game; one that played it before and is
opened again; a tab left open on the library; a tab left open with the game
paused in memory at an older moment. -/
inductive Opening | new | reopened | tabOpen | tabPaused
  deriving DecidableEq, Repr

/-- Device 2's history before the story, and step 4 itself. -/
def before : Opening → List Ev
  | .new => []
  | .reopened => [.tap .b, .frames .b, .mainMenu .b] ++ sync .b ++ [.close .b] ++ sync .b
  | .tabOpen => [.tap .b, .frames .b, .mainMenu .b] ++ sync .b ++ [.close .b] ++ sync .b
  | .tabPaused => [.tap .b, .frames .b, .mainMenu .b] ++ sync .b
def opens : Opening → List Ev
  | .new => .pull .b :: settle .b ++ [.trigger .b] ++ settle .b      -- resumeDriveOnBoot
  | .reopened => [.hide .b, .reload .b, .pull .b] ++ settle .b ++ [.trigger .b] ++ settle .b
  | .tabOpen | .tabPaused => .trigger .b :: settle .b                -- the tab comes back

/-- Play on `d`: frames, an in-game save when `saving`, more frames. -/
def play (d : Dev) (saving : Bool) : List Ev :=
  [.frames d] ++ (if saving then [.gameSaves d, .autosave d] else []) ++ [.frames d]

/-- Steps 1-3 (device 2's history first, then device 1 picks the game up
from Drive as it stands). -/
def steps1to3 (o : Opening) (saving : Bool) : List Ev :=
  before o ++ sync .a ++ [.tap .a] ++ play .a saving ++ [.mainMenu .a] ++ sync .a
def steps4to5 (o : Opening) : List Ev := opens o ++ sync .b
def steps7to11 (saving : Bool) : List Ev :=
  [.tap .b] ++ play .b saving ++ [.mainMenu .b] ++ sync .b ++ sync .a

/-- Every SHOULD of the fourteen steps, checked on one run. -/
def fourteen (c : Code) (o : Opening) (saving : Bool) : Bool :=
  let s3 := run c init (steps1to3 o saving)
  let m1 := s3.a.moment
  let bat1 := s3.a.battery
  let s5 := run c s3 (steps4to5 o)
  let s7 := step c s5 (.tap .b)
  let s11 := run c s5 (steps7to11 saving)
  let s13 := step c s11 (.tap .a)
  -- step 2: device 1 paused at a moment of its own
  m1 != 0 &&
  -- step 6: device 2 shows device 1's picture
  shown s5.b == m1 &&
  -- step 7: device 2 resumes there, on device 1's save
  s7.b.mode == .running && s7.b.moment == m1 && s7.b.battery == bat1 &&
  -- step 12: device 1 shows device 2's picture
  shown s11.a == s11.b.moment && s11.b.moment != m1 &&
  -- step 14: device 1 picks up where device 2 left off, on its save
  s13.a.mode == .running && s13.a.moment == s11.b.moment &&
  s13.a.battery == s11.b.battery

/-- **Matt's fourteen steps hold**, for every way device 2 opens, saving in
game or not. -/
theorem fourteen_steps (o : Opening) (saving : Bool) : fourteen .fixed o saving = true := by
  cases o <;> cases saving <;> decide +kernel

/-- The shipped code keeps them too: the story has no race in it. -/
theorem fourteen_steps_shipped (o : Opening) (saving : Bool) :
    fourteen .shipped o saving = true := by
  cases o <;> cases saving <;> decide +kernel

/-! ## Safety, over every state -/


@[simp] theorem dev_setDev (s : S) (d : Dev) (v : Dv) : (s.setDev d v).dev d = v := by
  cases d <;> rfl
@[simp] theorem dev_setDev_ne (s : S) {d d' : Dev} (v : Dv) (h : d' ≠ d) :
    (s.setDev d v).dev d' = s.dev d' := by
  cases d <;> cases d' <;> simp_all [S.setDev, S.dev]
@[simp] theorem setDev_drv (s : S) (d : Dev) (v : Dv) : (s.setDev d v).drv = s.drv := by
  cases d <;> rfl
@[simp] theorem setDev_clock (s : S) (d : Dev) (v : Dv) : (s.setDev d v).clock = s.clock := by
  cases d <;> rfl

/-- **A Resume never rolls the save back**: the core runs on the save stored
now, whether it boots or goes back into a session. -/
theorem tap_never_rolls_back_save (v : Dv) (h : v.mode = .closed) :
    (tap v).battery = saveVal (v.files.get .save) := by
  unfold tap; rw [h]
  cases hr : resumable v with
  | none => rfl
  | some x => simp only; split <;> simp_all

/-- What a tap goes back into: the session where `resumeSessionFor` offers
it, else the boot. -/
theorem tap_resumes (v : Dv) (h : v.mode = .closed) :
    (tap v).moment = (match resumable v with | some x => x.m | none => 0) := by
  unfold tap; rw [h]
  cases hr : resumable v with
  | none => rfl
  | some x =>
    have : x.sig = saveVal (v.files.get .save) := by
      unfold resumable at hr
      split at hr <;> (try split at hr) <;> simp_all
    simp [this]

theorem tick_drv (c : Code) (s : S) (d : Dev) :
    (tick c s d).drv = (match (s.dev d).eng with
      | .sending _ _ _ k b => s.drv.set k (some (b, s.clock + 1))
      | _ => s.drv) := by
  simp only [tick]
  split <;> rename_i heq <;> simp only [heq] <;> (repeat' split) <;> simp

/-- **A flush never starts a session upload over a copy its listing shows and
this device has not seen** (the hold-back), unless Switch forced it: the key
stays queued and Drive is untouched. -/
theorem flush_holds_back_unseen_session (c : Code) (s : S) (d : Dev) (list : Listing)
    (rest : List Key) (tp : Bool) (b b0 : Blob) (mt : Nat)
    (he : (s.dev d).eng = .flushing list (.sess :: rest) tp)
    (hq : (s.dev d).queued.sess = true) (hf : (s.dev d).files.sess = some b)
    (hl : list.sess = some (b0, mt)) (hr : (s.dev d).rmt.sess ≠ mt)
    (hs : (s.dev d).sigs.sess ≠ some b) (hfo : (s.dev d).force = false) :
    (tick c s d).drv = s.drv ∧ ((tick c s d).dev d).eng = .flushing list rest tp ∧
    ((tick c s d).dev d).queued.sess = true := by
  simp only [tick, he]
  by_cases hc : (s.dev d).clash = true <;> simp [KMap.get, KMap.set, hq, hf, hl, hr, hs, hfo, hc]

/-- **Drive's session changes only when an upload of it lands**, and what lands
is what the flush read. -/
theorem drive_session_written_only_by_upload (c : Code) (s : S) (e : Ev)
    (h : (step c s e).drv.sess ≠ s.drv.sess) :
    ∃ d list rest tp b, e = .tick d ∧ (s.dev d).eng = .sending list rest tp .sess b ∧
      (step c s e).drv.sess = some (b, s.clock + 1) := by
  cases e with
  | tick d =>
    simp only [step, tick_drv] at h ⊢
    cases he : (s.dev d).eng with
    | sending list rest tp k b =>
      simp only at h ⊢
      cases k with
      | sess => exact ⟨d, list, rest, tp, b, rfl, he, rfl⟩
      | save => simp [KMap.set, he] at h
      | frame => simp [KMap.set, he] at h
    | _ => simp [he] at h
  | frames d => exfalso; apply h; simp only [step]; split <;> simp [onDev]
  | gameSaves d => exfalso; apply h; simp only [step]; split <;> simp [onDev]
  | _ => exfalso; apply h; simp [step, onDev]

/-! ### What the user's own events leave alone -/

@[simp] theorem mark_eng (v : Dv) (k : Key) : (mark v k).eng = v.eng := by
  unfold mark; split <;> rfl
@[simp] theorem persistAutoState_eng (v : Dv) (d : Dev) : (persistAutoState v d).eng = v.eng := by
  unfold persistAutoState; repeat' split
  all_goals simp
@[simp] theorem persistSave_eng (v : Dv) : (persistSave v).eng = v.eng := by
  unfold persistSave; split <;> simp
@[simp] theorem storeFrame_eng (f : Bool) (v : Dv) : (storeFrame f v).eng = v.eng := by
  unfold storeFrame; split <;> (try split) <;> simp
@[simp] theorem refresh_eng (v : Dv) : (refresh v).eng = v.eng := by
  unfold refresh; split <;> rfl
theorem foldl_eng {β : Type} (f : Dv → β → Dv) (hf : ∀ v x, (f v x).eng = v.eng) :
    ∀ (l : List β) (w : Dv), (l.foldl f w).eng = w.eng := by
  intro l; induction l with
  | nil => intro w; rfl
  | cons x l ih => intro w; simp only [List.foldl]; rw [ih, hf]
@[simp] theorem land_eng (v : Dv) (n : News) : (land v n).eng = v.eng := rfl
@[simp] theorem resend_eng (c : Code) (v : Dv) (n : News) : (resend c v n).eng = v.eng := by
  unfold resend; split <;> simp
@[simp] theorem take_eng (v : Dv) (news : List News) : (take v news).eng = v.eng := by
  unfold take; rw [foldl_eng _ land_eng]
@[simp] theorem takeC_eng (c : Code) (v : Dv) (news : List News) : (takeC c v news).eng = v.eng := by
  unfold takeC; split <;> simp
@[simp] theorem takeC_audited (v : Dv) (news : List News) : takeC .audited v news = take v news := rfl
@[simp] theorem tap_eng (v : Dv) : (tap v).eng = v.eng := by
  unfold tap; split <;> simp only [] <;> (repeat' split) <;> rfl
@[simp] theorem tapLive_eng (v : Dv) : (tapLive v).eng = v.eng := by
  unfold tapLive; split <;> simp
@[simp] theorem faultAt_eng (v : Dv) : (faultAt v).eng = v.eng := by
  unfold faultAt; split <;> rfl
@[simp] theorem clashAt_eng (v : Dv) : (clashAt v).eng = v.eng := rfl
@[simp] theorem moveAside_eng (v : Dv) : (moveAside v).eng = v.eng := by
  unfold moveAside; split <;> rfl
@[simp] theorem mainMenu_eng (v : Dv) (d : Dev) : (mainMenu v d).eng = v.eng := by
  unfold mainMenu; split <;> simp
@[simp] theorem hide_eng (v : Dv) (d : Dev) : (hide v d).eng = v.eng := by
  unfold hide; split <;> simp
@[simp] theorem close_eng (v : Dv) (d : Dev) : (close v d).eng = v.eng := by
  unfold close; split <;> simp
@[simp] theorem reload_eng (v : Dv) : (reload v).eng = .idle := by
  unfold reload; split <;> simp
@[simp] theorem ckptTake_eng (v : Dv) (d : Dev) : (ckptTake v d).eng = v.eng := by
  unfold ckptTake; split <;> rfl
@[simp] theorem ckptStep_eng (c : Code) (b : Bool) (v : Dv) : (ckptStep c b v).eng = v.eng := by
  unfold ckptStep; repeat' split
  all_goals simp

@[simp] theorem dev_with (t : S) (d : Dev) (x : Listing) (y : Nat) :
    ({ t with drv := x, clock := y } : S).dev d = t.dev d := by cases d <;> rfl

theorem pullFiles_eng (v : Dv) (list : Listing) :
    (pullFiles v list).eng = .idle ∨ (pullFiles v list).eng = .flushReady true := by
  unfold pullFiles; simp only [refresh_eng]; split <;> simp

/-- A session upload starts only from a flush's read of it whose listing
showed no unseen copy (or Switch forced it). -/
theorem tick_starts_upload (c : Code) (s : S) (d : Dev) (list : Listing) (rest : List Key)
    (tp : Bool) (b : Blob)
    (h : ((tick c s d).dev d).eng = .sending list rest tp .sess b) :
    (s.dev d).eng = .flushing list (.sess :: rest) tp ∧ (s.dev d).files.sess = some b ∧
      ∀ b0 mt, list.sess = some (b0, mt) → (s.dev d).rmt.sess = mt ∨ (s.dev d).force = true := by
  simp only [tick] at h
  split at h <;> rename_i heq
  all_goals (try simp only [dev_setDev, dev_with] at h)
  all_goals (repeat' (split at h))
  all_goals (try (simp_all; done))
  all_goals (try (exfalso; rcases pullFiles_eng (s.dev d) ‹Listing› with e | e <;> rw [e] at h <;> simp at h; done))
  all_goals
    rw [dev_setDev] at h
    simp only [Eng.sending.injEq] at h
    obtain ⟨rfl, rfl, rfl, rfl, rfl⟩ := h
    refine ⟨?_, ?_, ?_⟩
    · simp_all
    · simp_all [KMap.get]
    · intro b0 mt hl
      by_cases hf : (s.dev d).force = true
      · exact Or.inr hf
      · by_cases hr : (s.dev d).rmt.sess = mt
        · exact Or.inl hr
        · exfalso; simp_all [KMap.get]

theorem tick_other (c : Code) (s : S) {d d' : Dev} (hd : d ≠ d') :
    (tick c s d').dev d = s.dev d := by
  simp only [tick]
  split <;> (repeat' split) <;> simp [dev_setDev_ne _ _ hd]

theorem startSync_eng (v : Dv) : (startSync v).eng = v.eng ∨ (startSync v).eng = .flushReady true := by
  unfold startSync; split <;> simp
theorem switch_eng (c : Code) (v : Dv) :
    (switch c v).eng = v.eng ∨ (switch c v).eng = .flushReady true := by
  unfold switch; split
  · simp
  · simp only []
    refine (startSync_eng _).imp (fun h => ?_) id
    rw [h, refresh_eng, foldl_eng _ (resend_eng c)]; simp
theorem syncNow_eng (v : Dv) (d : Dev) :
    (syncNow v d).eng = v.eng ∨ (syncNow v d).eng = .flushReady true := by
  unfold syncNow startSync; split
  · simp
  · simp only [persistSave_eng, persistAutoState_eng]; split <;> simp

/-- **Every session upload began as a flush's approved read**: no event puts a
device into sending its session except the flush segment that read it, saw
no unseen copy in its listing (or had Switch's leave), and read these bytes. -/
theorem session_upload_was_approved (c : Code) (s : S) (e : Ev) (d : Dev) (list : Listing)
    (rest : List Key) (tp : Bool) (b : Blob)
    (h : ((step c s e).dev d).eng = .sending list rest tp .sess b) :
    (s.dev d).eng = .sending list rest tp .sess b ∨
    (e = .tick d ∧ (s.dev d).eng = .flushing list (.sess :: rest) tp ∧
      (s.dev d).files.sess = some b ∧
      ∀ b0 mt, list.sess = some (b0, mt) → (s.dev d).rmt.sess = mt ∨ (s.dev d).force = true) := by
  cases e with
  | tick d' =>
    by_cases hd : d' = d
    · subst hd; exact Or.inr ⟨rfl, tick_starts_upload c s d' list rest tp b h⟩
    · left; simp only [step] at h; rwa [tick_other c s (Ne.symm hd)] at h
  | frames d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; split at h <;> simpa [onDev] using h
    · split at h <;> simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | gameSaves d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; split at h <;> simpa [onDev] using h
    · split at h <;> simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | reload d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simp [onDev] at h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | syncNow d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simp only [onDev, dev_setDev] at h
      rcases syncNow_eng (s.dev d') d' with e | e <;> rw [e] at h
      · exact h
      · simp at h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | trigger d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simp only [onDev, dev_setDev] at h
      rcases startSync_eng (s.dev d') with e | e <;> rw [e] at h
      · exact h
      · simp at h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | pull d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simp only [onDev, dev_setDev] at h
      split at h
      · simp at h
      · rcases startSync_eng (s.dev d') with e | e <;> rw [e] at h
        · exact h
        · simp at h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | switch d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simp only [onDev, dev_setDev] at h
      rcases switch_eng c (s.dev d') with e | e <;> rw [e] at h
      · exact h
      · simp at h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | ckpt d' b =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simpa [onDev] using h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h
  | _ d' =>
    left; simp only [step] at h
    by_cases hd : d' = d
    · subst hd; simpa [onDev] using h
    · simpa [onDev, dev_setDev_ne _ _ (Ne.symm hd)] using h

/-! ### Where the game is -/

theorem foldl_pres {α β : Type} (P : Dv → α) (f : Dv → β → Dv) (hf : ∀ v x, P (f v x) = P v) :
    ∀ (l : List β) (w : Dv), P (l.foldl f w) = P w := by
  intro l; induction l with
  | nil => intro w; rfl
  | cons x l ih => intro w; simp only [List.foldl]; rw [ih, hf]

@[simp] theorem mark_mode (v : Dv) (k : Key) : (mark v k).mode = v.mode := by
  unfold mark; split <;> rfl
@[simp] theorem persistAutoState_mode (v : Dv) (d : Dev) : (persistAutoState v d).mode = v.mode := by
  unfold persistAutoState; repeat' split
  all_goals simp
@[simp] theorem persistSave_mode (v : Dv) : (persistSave v).mode = v.mode := by
  unfold persistSave; split <;> simp
@[simp] theorem storeFrame_mode (f : Bool) (v : Dv) : (storeFrame f v).mode = v.mode := by
  unfold storeFrame; split <;> (try split) <;> simp
@[simp] theorem refresh_mode (v : Dv) : (refresh v).mode = v.mode := by
  unfold refresh; split <;> rfl
@[simp] theorem markSeen_mode (v : Dv) (n : News) : (markSeen v n).mode = v.mode := by
  unfold markSeen; split <;> rfl
@[simp] theorem offer_mode (v : Dv) (news : List News) : (offer v news).mode = v.mode := by
  unfold offer; rw [foldl_pres Dv.mode _ markSeen_mode]
theorem newsStep_mode (list : Listing) (acc : Dv × List News) (k : Key) :
    (newsStep list acc k).1.mode = acc.1.mode := by
  unfold newsStep; split <;> (try split) <;> (try split) <;> (try split) <;> rfl
@[simp] theorem handoffNews_mode (v : Dv) (list : Listing) : (handoffNews v list).1.mode = v.mode := by
  simp [handoffNews, List.foldl, newsStep_mode]
@[simp] theorem fileStep_mode (list : Listing) (v : Dv) (k : Key) : (fileStep list v k).mode = v.mode := by
  unfold fileStep; repeat' split
  all_goals simp
@[simp] theorem pullFiles_mode (v : Dv) (list : Listing) : (pullFiles v list).mode = v.mode := by
  unfold pullFiles; simp only [refresh_mode]; rw [foldl_pres Dv.mode _ (fileStep_mode list)]
@[simp] theorem land_mode (v : Dv) (n : News) : (land v n).mode = v.mode := rfl
@[simp] theorem take_mode (v : Dv) (news : List News) : (take v news).mode = .closed := by
  unfold take; rw [foldl_pres Dv.mode _ land_mode]

@[simp] theorem startSync_mode (v : Dv) : (startSync v).mode = v.mode := by
  unfold startSync; split <;> rfl
@[simp] theorem ckptTake_mode (v : Dv) (d : Dev) : (ckptTake v d).mode = v.mode := by
  unfold ckptTake; split <;> rfl
@[simp] theorem ckptStep_mode (c : Code) (b : Bool) (v : Dv) : (ckptStep c b v).mode = v.mode := by
  unfold ckptStep; repeat' split
  all_goals simp
theorem tap_not_closed (v : Dv) (h : v.mode ≠ .closed) : (tap v).mode ≠ .closed := by
  unfold tap; split <;> simp_all
theorem tapLive_not_closed (v : Dv) (h : v.mode ≠ .closed) : (tapLive v).mode ≠ .closed := by
  unfold tapLive; split
  · exact h
  · exact tap_not_closed v h
@[simp] theorem faultAt_mode (v : Dv) : (faultAt v).mode = v.mode := by
  unfold faultAt; split <;> rfl
@[simp] theorem clashAt_mode (v : Dv) : (clashAt v).mode = v.mode := rfl
@[simp] theorem moveAside_mode (v : Dv) : (moveAside v).mode = v.mode := by
  unfold moveAside; split <;> rfl
@[simp] theorem hide_mode (v : Dv) (d : Dev) : (hide v d).mode = v.mode := by
  unfold hide; split <;> simp

/-- **A pull lets the game in memory go only at home, unmoved, with its save
and session sent** (the fixed code). The other ways a game closes are the
player's: Close, Switch, or the page going. -/
theorem pull_unloads_only_a_sent_game (s : S) (e : Ev) (d : Dev)
    (h0 : (s.dev d).mode ≠ .closed) (h1 : ((step .fixed s e).dev d).mode = .closed) :
    e = .close d ∨ e = .reload d ∨ e = .switch d ∨
    (e = .tick d ∧ (s.dev d).mode = .home ∧ (s.dev d).moved = false ∧
      (s.dev d).queued.save = false ∧ (s.dev d).queued.sess = false ∧
      (s.dev d).battery = saveVal ((s.dev d).files.get .save)) := by
  cases e with
  | tick d' =>
    by_cases hd : d' = d
    · subst hd
      right; right; right; refine ⟨rfl, ?_⟩
      simp only [step, tick] at h1
      split at h1 <;> rename_i heq
      all_goals (try simp only [dev_setDev, dev_with] at h1)
      all_goals (repeat' (split at h1))
      all_goals (try (simp_all; done))
      all_goals
        rename_i hs
        clear h1
        simp only [sentBefore, Bool.and_eq_true, beq_iff_eq, Bool.not_eq_true'] at hs
        simp_all [KMap.get]
    · exfalso; simp only [step] at h1; rw [tick_other _ _ (Ne.symm hd)] at h1; exact h0 h1
  | close d' =>
    by_cases hd : d' = d
    · subst hd; left; rfl
    · exfalso; simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | reload d' =>
    by_cases hd : d' = d
    · subst hd; right; left; rfl
    · exfalso; simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | switch d' =>
    by_cases hd : d' = d
    · subst hd; right; right; left; rfl
    · exfalso; simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | tap d' =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp only [step, onDev, dev_setDev] at h1; exact tapLive_not_closed _ h0 h1
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | frames d' | gameSaves d' =>
    exfalso; simp only [step] at h1
    by_cases hd : d' = d
    · subst hd; split at h1 <;> simp_all [onDev]
    · split at h1 <;> simp_all [onDev, dev_setDev_ne _ _ (Ne.symm hd)]
  | mainMenu d' =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp only [step, onDev, dev_setDev, mainMenu] at h1; split at h1 <;> simp_all
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | syncNow d' =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp only [step, onDev, dev_setDev, syncNow] at h1; split at h1 <;> simp_all
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | trigger d' =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp_all [step, onDev]
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | pull d' =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp only [step, onDev, dev_setDev] at h1; split at h1 <;> simp_all
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | ckpt d' b =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp_all [step, onDev]
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1
  | _ d' =>
    exfalso
    by_cases hd : d' = d
    · subst hd; simp_all [step, onDev]
    · simp [step, onDev, dev_setDev_ne _ _ (Ne.symm hd)] at h1; exact h0 h1

/-! ### The hand-off lands -/

theorem KMap.get_set_same {α : Type} (m : KMap α) (k : Key) (x : α) : (m.set k x).get k = x := by
  cases k <;> rfl
theorem KMap.get_set_ne {α : Type} (m : KMap α) {k k' : Key} (x : α) (h : k' ≠ k) :
    (m.set k x).get k' = m.get k' := by
  cases k <;> cases k' <;> simp_all [KMap.set, KMap.get]

theorem foldl_land_other (l : List News) (k : Key) (hl : ∀ m ∈ l, m.k ≠ k) :
    ∀ w : Dv, (l.foldl land w).files.get k = w.files.get k := by
  induction l with
  | nil => intro w; rfl
  | cons n l ih =>
    intro w; simp only [List.foldl]
    rw [ih (fun m hm => hl m (List.mem_cons_of_mem _ hm))]
    simp only [land]; exact KMap.get_set_ne _ _ (Ne.symm (hl n (List.mem_cons_self ..)))

/-- What `takeHandoff` writes: every file of the news, as downloaded (the
news holds one entry per file). -/
theorem take_lands (v : Dv) (news : List News) (hd : news.Pairwise (fun x y => x.k ≠ y.k)) :
    ∀ n ∈ news, (take v news).files.get n.k = some n.b := by
  unfold take
  generalize ({ v with mode := .closed, battery := 0, gen := v.gen + 1, drawnFor := false,
                       playing := false } : Dv) = w
  induction news generalizing w with
  | nil => intro n hn; cases hn
  | cons x l ih =>
    intro n hn
    rw [List.pairwise_cons] at hd
    simp only [List.foldl]
    rcases List.mem_cons.mp hn with rfl | hn
    · rw [foldl_land_other l n.k (fun m hm => Ne.symm (hd.1 m hm))]
      exact KMap.get_set_same _ _ _
    · exact ih hd.2 _ n hn

theorem foldl_land_eng (l : List News) :
    ∀ (w : Dv) (e : Eng), l.foldl land { w with eng := e } = { (l.foldl land w) with eng := e } := by
  induction l with
  | nil => intro w e; rfl
  | cons n l ih => intro w e; simp only [List.foldl]; exact ih (land w n) e

theorem take_with_eng (v : Dv) (news : List News) (e e' : Eng) :
    ({ (take { v with eng := e } news) with eng := e' } : Dv) = { (take v news) with eng := e' } := by
  unfold take
  show ({ (List.foldl land ({ ({ v with mode := .closed, battery := 0, gen := v.gen + 1, drawnFor := false,
                                         playing := false } : Dv) with eng := e } : Dv) news)
          with eng := e' } : Dv) = _
  rw [foldl_land_eng]

theorem takeC_with_eng (c : Code) (v : Dv) (news : List News) (e e' : Eng) :
    ({ (takeC c { v with eng := e } news) with eng := e' } : Dv) =
      { (takeC c v news) with eng := e' } := by
  unfold takeC; split
  · exact take_with_eng { v with newest := false } news e e'
  · exact take_with_eng v news e e'

/-- **A game held at home, unmoved, its save and session sent, is always
handed over** (fixed code): with nothing done in between, the pull's next
two segments let the copy in memory go (its checkpoint, if any, history:
`takeC`) and land the other device's files. -/
theorem handed_off_when_sent (s : S) (d : Dev) (list : Listing) (news : List News) (g0 : Nat)
    (he : (s.dev d).eng = .pullNews list news g0) (hn : news ≠ [])
    (hm : (s.dev d).mode = .home) (hg : (s.dev d).gen = g0) (hs : sentBefore (s.dev d) = true)
    (hb : (s.dev d).battery = saveVal ((s.dev d).files.get .save)) :
    (tick .fixed (tick .fixed s d) d).dev d =
      { (takeC .fixed (s.dev d) news) with eng := .pullFiles list } := by
  have hne : news.isEmpty = false := by cases news <;> simp_all
  have h1 : tick .fixed s d = s.setDev d { s.dev d with eng := .pullCheck list news true g0 } := by
    simp only [tick, he, hne, stillHeld]
    simp [hm, hg]
  rw [h1]
  simp only [tick, dev_setDev]
  have hc : (sentBefore { s.dev d with eng := .pullCheck list news true g0 } &&
      (s.dev d).battery == saveVal ((s.dev d).files.get .save) && (s.dev d).mode == .home &&
      (s.dev d).gen == g0) = true := by
    simp only [sentBefore] at hs ⊢; simp [hs, hb, hm, hg]
  simp only [hc, ↓reduceIte]
  simp only [dev_setDev, takeC_with_eng]

/-! ### The picture follows -/

theorem fileStep_drawn (list : Listing) (w : Dv) (k : Key) :
    ((fileStep list w k).files ≠ w.files → (fileStep list w k).drawnFor = false) ∧
    (w.drawnFor = false → (fileStep list w k).drawnFor = false) := by
  unfold fileStep
  repeat' split
  all_goals simp_all

theorem foldl_fileStep_drawn (list : Listing) (l : List Key) :
    ∀ w : Dv, ((l.foldl (fileStep list) w).files ≠ w.files ∨ w.drawnFor = false) →
      (l.foldl (fileStep list) w).drawnFor = false := by
  induction l with
  | nil => intro w h; simp_all
  | cons k l ih =>
    intro w h
    simp only [List.foldl] at h ⊢
    apply ih
    by_cases hf : (fileStep list w k).files = w.files
    · rcases h with h | h
      · left; rwa [hf]
      · right; exact (fileStep_drawn list w k).2 h
    · right; exact (fileStep_drawn list w k).1 hf

/-- **A pull that lands a file redraws the closed hero from what is stored
now** (`heroDrawnFor` let go in the same run): the session's picture where
it can be resumed, else the library picture. -/
theorem pull_redraws_hero (v : Dv) (list : Listing) (hm : v.mode = .closed) (hu : v.heroUp = true)
    (hf : (pullFiles v list).files ≠ v.files) :
    shown (pullFiles v list) = heroPic (pullFiles v list) := by
  have hd := foldl_fileStep_drawn list [Key.save, Key.sess, Key.frame] v
  have hmode := foldl_pres Dv.mode (fileStep list) (fileStep_mode list) [Key.save, Key.sess, Key.frame] v
  have hhero := foldl_pres Dv.heroUp (fileStep list) (by
    intro w k; unfold fileStep; repeat' split
    all_goals rfl)
    [Key.save, Key.sess, Key.frame] v
  unfold pullFiles at hf ⊢
  simp only [refresh] at hf ⊢
  generalize hw : List.foldl (fileStep list) v [Key.save, Key.sess, Key.frame] = w at hd hmode hhero hf ⊢
  have hdf : w.drawnFor = false := hd (Or.inl (by
    intro h; apply hf; split <;> simp_all))
  simp [hdf, hmode, hhero, hm, hu, shown, heroPic, resumable]

/-! ## The shipped code's counterexamples, and the fixed code on the same traces -/

/-- Device 1 pauses and syncs; device 2 picks it up, plays on, pauses and
syncs. Device 1 still holds its older moment, paused at home. -/
def handPrefix : List Ev :=
  [.tap .a, .frames .a, .mainMenu .a] ++ sync .a ++
  sync .b ++ [.tap .b, .frames .b, .mainMenu .b] ++ sync .b

/-- Device 1 plays on from its own copy and pauses, unsent; its Sync holds
the session back and offers Switch (`sync .a`); the flush the offer
schedules starts sending device 1's session (`trigger`, three segments)... -/
def switchPre : List Ev :=
  handPrefix ++ [.tap .a, .frames .a, .mainMenu .a] ++ sync .a ++
  [.trigger .a, .tick .a, .tick .a, .tick .a]
/-- ...and the player taps Switch while it is on the wire. Then both sync. -/
def switchTrace : List Ev := switchPre ++ [.switch .a] ++ settle .a ++ sync .b

/-- The player chose device 2's moment, and device 1 resumes it; but Drive
ends up holding the moment turned down, and device 2 picks that up. -/
theorem bug_switch_during_upload :
    let s := run .shipped init switchTrace
    let chosen := (run .shipped init handPrefix).b.moment
    let turnedDown := (run .shipped init switchPre).a.moment
    turnedDown ≠ chosen ∧ resumePoint s.a = chosen ∧ driveMoment s = turnedDown ∧
    resumePoint s.b = turnedDown := by
  decide +kernel

/-- **Fixed** (`syncRemarked` in `switchToHandoff`): the chosen copy goes up
after the turned-down one lands, and both devices resume it. -/
theorem regress_switch_during_upload :
    let s := run .fixed init switchTrace
    let chosen := (run .fixed init handPrefix).b.moment
    resumePoint s.a = chosen ∧ driveMoment s = chosen ∧ resumePoint s.b = chosen := by
  decide +kernel

/-- Device 1, paused at home with everything sent, taps Sync; the pull is
downloading device 2's newer session (`pullNews`) when the player taps the
hero's Close. Then both sync again. -/
def closeTrace : List Ev :=
  handPrefix ++ [.syncNow .a] ++ List.replicate 7 (.tick .a) ++ [.close .a] ++ settle .a ++
  sync .a ++ sync .b

/-- The pull went on as if the game were still held: it offered Switch and
marked device 2's session seen, so the files pass skipped it. Device 1
resumes its own older moment for good. -/
theorem bug_close_during_handoff :
    let s := run .shipped init closeTrace
    let p := run .shipped init handPrefix
    p.a.moment ≠ p.b.moment ∧ resumePoint s.a = p.a.moment ∧ shown s.a = p.a.moment ∧
    driveMoment s = p.b.moment ∧ resumePoint s.b = p.b.moment ∧ s.a.offered = true := by
  decide +kernel

/-- **Fixed** (`stillHeld` in `pullSyncInner`): a game closed during the
download is a closed game, and the files pass lands the newer copy. -/
theorem regress_close_during_handoff :
    let s := run .fixed init closeTrace
    let p := run .fixed init handPrefix
    resumePoint s.a = p.b.moment ∧ shown s.a = p.b.moment ∧
    driveMoment s = p.b.moment ∧ s.a.offered = false := by
  decide +kernel

/-- Device 1, paused at home with everything sent, syncs; while
`heldGameIsSent` reads the stored save (`pullCheck`), the player taps Resume
and frames run; then the pull goes on. -/
def resumePre : List Ev :=
  handPrefix ++ [.syncNow .a] ++ List.replicate 8 (.tick .a) ++ [.tap .a, .frames .a]

/-- The pull had decided "at home" before the read, and unloads the game the
player went back into: the moment just played is in no file anywhere. -/
theorem bug_resume_during_handoff :
    let p := run .shipped init resumePre
    let s := step .shipped p (.tick .a)
    p.a.mode = .running ∧ s.a.mode = .closed ∧
    resumePoint s.a ≠ p.a.moment ∧ driveMoment s ≠ p.a.moment := by
  decide +kernel

/-- **Fixed** (`heldGameIsSent` asks after its read; the caller checks
`running` and `loadGen` in the run that acts): play goes on, with the offer. -/
theorem regress_resume_during_handoff :
    let s := run .fixed init (resumePre ++ [.tick .a])
    s.a.mode = .running ∧ s.a.offered = true := by
  decide +kernel

/-! ## Open by design: two devices played without syncing in between

Each device's save and session follow one rule: what Drive holds and this
device has not seen beats what this device has not sent, except for the
game held in memory, whose copy is kept (Switch offered) and goes up next.
Two copies made apart cannot both survive under it; these traces show which
one goes. Drive has no compare-and-swap, so a flush can also write over a
copy uploaded after its listing. -/

/-- Both devices play on from the same moment and save in game, without
syncing in between; then each syncs in turn. -/
def concurrentPre : List Ev :=
  [.tap .a, .frames .a, .mainMenu .a] ++ sync .a ++ sync .b ++
  [.tap .a, .frames .a, .gameSaves .a, .autosave .a, .mainMenu .a] ++
  [.tap .b, .frames .b, .gameSaves .b, .autosave .b, .mainMenu .b]
def concurrentPost : List Ev :=
  sync .a ++ sync .b ++ [.trigger .b] ++ settle .b ++ sync .a ++ sync .b

/-- A battery value is still somewhere: in a device's store, core or kept
record (since 2bd23963), or on Drive. -/
def kept (s : S) (bat : Nat) : Bool :=
  [s.a, s.b].any (fun v => saveVal (v.files.get .save) == bat || v.battery == bat || v.old == bat) ||
  saveVal ((s.drv.get .save).map (·.1)) == bat

/-- The device that syncs last while holding the game wins: device 1's in-game
save is gone from both devices and from Drive. -/
theorem edge_concurrent_play_held_wins :
    let p := run .fixed init concurrentPre
    let s := run .fixed p concurrentPost
    kept s p.a.battery = false ∧ kept s p.b.battery = true ∧
    resumePoint s.a = p.b.moment ∧ resumePoint s.b = p.b.moment := by
  decide +kernel

/-- Device 1 saves in game and its page is killed before the flush; device 2,
from the older copy, saves and syncs; device 1 opens again. The boot pull
lands device 2's save over device 1's unsent one. Before 2bd23963 device 1's
save was then gone from both devices and from Drive (`kept ... = false`);
now the pull keeps it aside first (`old`, Restore in the game's menu). -/
def closedYieldsPre : List Ev :=
  [.tap .a, .frames .a, .mainMenu .a] ++ sync .a ++ sync .b ++
  [.tap .a, .frames .a, .gameSaves .a, .autosave .a, .hide .a, .reload .a] ++
  [.tap .b, .frames .b, .gameSaves .b, .autosave .b, .mainMenu .b] ++ sync .b
def closedYieldsPost : List Ev := [.pull .a] ++ settle .a ++ [.trigger .a] ++ settle .a

theorem edge_closed_copy_yields :
    let p := run .fixed init closedYieldsPre
    let s := run .fixed p closedYieldsPost
    p.a.queued.save = true ∧ saveVal (s.a.files.get .save) = saveVal (p.b.files.get .save) ∧
    saveVal (p.a.files.get .save) ≠ saveVal (p.b.files.get .save) ∧
    s.a.old = saveVal (p.a.files.get .save) ∧ kept s (saveVal (p.a.files.get .save)) = true := by
  decide +kernel

/-- Device 1's flush lists Drive; device 2 then syncs its newer session; device
1's upload lands over it, unseen. -/
def listingRacePre : List Ev :=
  [.tap .a, .frames .a, .mainMenu .a] ++ sync .a ++ sync .b ++
  [.tap .a, .frames .a, .mainMenu .a, .tap .b, .frames .b, .mainMenu .b] ++
  [.trigger .a, .tick .a] ++ sync .b

theorem edge_listing_race :
    let p := run .fixed init listingRacePre
    let s := run .fixed p (settle .a)
    driveMoment p = p.b.moment ∧ driveMoment s = p.a.moment := by
  decide +kernel

/-! ## Checkpoints: what the re-audit found at 03f88d6c, fixed in 87eea59f / bfe5d5c5

A checkpoint (every 60 s of play) writes the session from a worker's
callback, seconds' worth of awaits after the moment it copied. At 03f88d6c
(`audited`) it gave way to a newer snapshot or a delete (`sessionSnapTs`,
`sessionEpoch`), asked once, before `await persistSave`, and two writers it
did not give way to. Now (`fixed`) `takeHandoff` moves the epoch before its
first await (bfe5d5c5, 4148), and `storeCheckpoint` asks again right after
`await persistSave` (87eea59f, 8363-8373). -/

/-- Device 1 holds its older copy and goes back into it; a pull while it runs
offers Switch. It plays on; a running tick takes a checkpoint... -/
def ckptSwitchPre : List Ev :=
  handPrefix ++ [.tap .a, .frames .a, .trigger .a] ++ settle .a ++ [.frames .a, .ckptTake .a]
/-- ...and the player taps Switch while the worker packs it (a GBA state:
tens to hundreds of ms). The checkpoint lands, then both sync. -/
def ckptSwitchTrace : List Ev :=
  ckptSwitchPre ++ [.switch .a] ++ List.replicate 4 (.ckpt .a true) ++ settle .a ++ sync .b

/-- **The checkpoint lands over the copy the player switched to** (03f88d6c):
`takeHandoff` moved neither `sessionSnapTs` nor the epoch, so the checkpoint
was still "the newest" and puts the turned-down moment back in `stateauto:`; Switch's own
re-send (the key queued again, its `sigs` forgotten) sends it to Drive. Both devices
resume the moment the player turned down. -/
theorem bug_checkpoint_after_switch :
    let s := run .audited init ckptSwitchTrace
    let chosen := (run .audited init handPrefix).b.moment
    let turnedDown := (run .audited init ckptSwitchPre).a.moment
    turnedDown ≠ chosen ∧ resumePoint s.a = turnedDown ∧ driveMoment s = turnedDown ∧
    resumePoint s.b = turnedDown := by
  decide +kernel

/-- **Fixed** (bfe5d5c5: `takeHandoff` moves the session's epoch): the
checkpoint is history, and the chosen copy is the copy everywhere. Replayed
against the real web/index.js by web/tests/handoff-ckpt.test.mjs. -/
theorem regress_checkpoint_after_switch :
    let s := run .fixed init ckptSwitchTrace
    let chosen := (run .fixed init handPrefix).b.moment
    resumePoint s.a = chosen ∧ driveMoment s = chosen ∧ resumePoint s.b = chosen := by
  decide +kernel

/-- Device 1 plays, saves in game, and a checkpoint is taken before the 5 s
autosave stored that save; `storeCheckpoint` passes its check and awaits
`persistSave`. Frames run on, and the player taps Main Menu, which takes the
newest snapshot. -/
def ckptMenuPre : List Ev :=
  [.tap .a, .frames .a, .mainMenu .a] ++ sync .a ++
  [.tap .a, .frames .a, .gameSaves .a, .frames .a, .ckptTake .a, .ckpt .a true,
   .frames .a, .mainMenu .a]
/-- The checkpoint goes on; then each device syncs. -/
def ckptMenuTrace : List Ev := ckptMenuPre ++ List.replicate 3 (.ckpt .a true) ++ sync .a ++ sync .b

/-- **The checkpoint lands over the snapshot Main Menu took after it**
(03f88d6c): it asked before its `await persistSave` and not after. The session stored, sent and
picked up on device 2 is the older moment; device 1, unmoved, never takes
the newer one again, and after Close resumes the older moment too. -/
theorem bug_checkpoint_over_main_menu :
    let left := (run .audited init ckptMenuPre).a.moment
    let s := run .audited init ckptMenuTrace
    let s' := step .audited s (.close .a)
    s.a.mode = .home ∧ s.a.moment = left ∧ driveMoment s ≠ left ∧ resumePoint s.b ≠ left ∧
    resumePoint s'.a ≠ left := by
  decide +kernel

/-- **Fixed** (87eea59f: `storeCheckpoint` asks again after `await
persistSave`; web/tests/ckpt-store.test.mjs): the moment left is the moment
everywhere. -/
theorem regress_checkpoint_over_main_menu :
    let left := (run .fixed init ckptMenuPre).a.moment
    let s := run .fixed init ckptMenuTrace
    let s' := step .fixed s (.close .a)
    driveMoment s = left ∧ resumePoint s.b = left ∧ resumePoint s'.a = left := by
  decide +kernel

/-- **A checkpoint's session goes in only where it resumes**: whatever the
device did since the moment was copied, a checkpoint that changes the stored
session leaves one taken with the stored battery, no newer snapshot having
been taken. -/
theorem checkpoint_session_resumes (send : Bool) (v : Dv)
    (h : (ckptStep .fixed send v).files.sess ≠ v.files.sess) :
    ∃ x, v.ckpt = .saving x ∧ v.newest = true ∧ resumable (ckptStep .fixed send v) = some x := by
  unfold ckptStep at h ⊢
  split at h
  · exact absurd rfl h
  · exfalso; apply h
    split
    · rfl
    · dsimp only
      split
      · unfold persistSave
        split
        · rfl
        · unfold mark; split <;> rfl
      · rfl
  · rename_i x hx
    simp only [ne_eq, not_true_eq_false, ↓reduceIte] at h ⊢
    split at h
    · exact absurd rfl h
    · rename_i hn
      split at h
      · rename_i hs
        refine ⟨x, hx, by simpa using hn, ?_⟩
        have hs' : x.sig = saveVal v.files.save := hs
        simp only [hn, hs, ↓reduceIte, resumable, sessOf, KMap.get, KMap.set]
        simp [hs']
      · exact absurd rfl h
  · exfalso; apply h
    split
    · rfl
    · dsimp only
      split
      · unfold mark; split <;> rfl
      · rfl
  · exact absurd rfl h

/-- **A checkpoint whose battery is not the stored one leaves the session
alone**, and the game to be snapshotted again: the next Main Menu, hide or
close takes the moment afresh. -/
theorem unstored_checkpoint_keeps_session (send : Bool) (v : Dv) (x : Sess)
    (hx : v.ckpt = .saving x) (hn : v.newest = true) (hs : x.sig ≠ saveVal (v.files.get .save)) :
    (ckptStep .fixed send v).files = v.files ∧
      (v.mode ≠ .closed → (ckptStep .fixed send v).moved = true) := by
  unfold ckptStep
  simp only [hx, hn, hs, ne_eq, not_true_eq_false, ↓reduceIte, Bool.not_true, Bool.false_eq_true]
  exact ⟨trivial, fun h => by simp [h]⟩

theorem mark_files (v : Dv) (k : Key) : (mark v k).files = v.files := by
  unfold mark; split <;> rfl

/-- Main Menu and a hidden page store the battery before the session taken
with it: where a snapshot is taken, it resumes. (`lastSaveSig` names the
stored save, and a core with no battery has none stored: a boot installs the
stored one.) -/
theorem snapshot_after_save_resumes (v : Dv) (d : Dev) (hm : v.mode ≠ .closed)
    (hf : v.faulted = false) (hl : v.battery = v.lastSave → saveVal (v.files.get .save) = v.battery)
    (h0 : v.battery = 0 → saveVal (v.files.get .save) = 0) (hmv : v.moved = true) :
    resumable (persistAutoState (persistSave v) d) = some ⟨v.moment, v.battery, d⟩ := by
  have hp : saveVal (persistSave v).files.save = v.battery ∧ (persistSave v).battery = v.battery ∧
      (persistSave v).moment = v.moment ∧ (persistSave v).moved = true ∧
      (persistSave v).faulted = false := by
    unfold persistSave
    split
    · rename_i h
      refine ⟨?_, rfl, rfl, hmv, hf⟩
      simp only [Bool.or_eq_true, decide_eq_true_eq, hf, Bool.false_eq_true, or_false] at h
      rcases h with (h | h) | h
      · exact absurd h hm
      · rw [h]; exact h0 h
      · exact hl h
    · refine ⟨by rw [mark_files]; rfl, ?_, ?_, ?_, ?_⟩ <;> unfold mark <;> split <;>
        first | rfl | exact hmv | exact hf
  have hmode : (persistSave v).mode ≠ .closed := by rw [persistSave_mode]; exact hm
  generalize persistSave v = w at hp hmode ⊢
  obtain ⟨h1, h2, h3, h4, h5⟩ := hp
  unfold persistAutoState
  simp only [hmode, h5, h4, decide_false, Bool.or_self, Bool.false_eq_true, ↓reduceIte,
    Bool.not_true, Bool.false_and]
  simp only [resumable, mark_files, KMap.get, KMap.set, sessOf, h1, h2, h3, ↓reduceIte]

/-- Where Drive's copy resumes: its session where it was taken with Drive's save. -/
def driveResume (s : S) : Nat :=
  match s.drv.get .sess with
  | some (.sess x, _) => if x.sig = saveVal ((s.drv.get .save).map (·.1)) then x.m else 0
  | _ => 0

/-! ## Pictures this device never synced (the flush's hold-back, the pull's mark) -/

/-- **A flush never sends a picture this device has never synced over one its
listing shows and it has not seen**: the key stays queued, unread, and Drive
is untouched. -/
theorem flush_holds_back_unseen_picture (c : Code) (s : S) (d : Dev) (list : Listing)
    (rest : List Key) (tp : Bool) (b0 : Blob) (mt : Nat)
    (he : (s.dev d).eng = .flushing list (.frame :: rest) tp)
    (hq : (s.dev d).queued.frame = true) (hc : (s.dev d).clash = false)
    (hl : list.frame = some (b0, mt)) (hr : (s.dev d).rmt.frame ≠ mt)
    (hs : (s.dev d).sigs.frame = none) :
    (tick c s d).drv = s.drv ∧ ((tick c s d).dev d).eng = .flushing list rest tp ∧
    ((tick c s d).dev d).queued.frame = true := by
  simp only [tick, he]
  simp [KMap.get, KMap.set, hq, hc, hl, hr, hs]

def driveFrame (s : S) : Nat := frameOf ((s.drv.get .frame).map (·.1))

/-- Device 2 plays and syncs first; then device 1, which has never synced the
game's picture, plays and goes to the Main Menu with the game in memory. -/
def picPre : List Ev :=
  [.tap .b, .frames .b, .mainMenu .b] ++ sync .b ++ [.tap .a, .frames .a, .mainMenu .a]

/-- **The picture of the game in memory still goes up**: held back at the
first flush (device 2's, unseen, is on Drive), and while the Switch to device
2's session is on offer; once device 1's own session has gone up over that
one (the offer no longer live), the pull marks Drive's picture seen and the
next flush sends device 1's. -/
theorem held_picture_goes_up :
    let s0 := run .fixed init picPre
    let s1 := run .fixed s0 (sync .a)
    let s3 := run .fixed s1 (sync .a ++ sync .a)
    s0.a.mode = .home ∧ driveFrame s0 = s0.b.moment ∧ s0.a.moment ≠ s0.b.moment ∧
    driveFrame s1 = s0.b.moment ∧ driveFrame s3 = s0.a.moment := by
  decide +kernel

/-- **Open by design: closed first, the picture yields** as the session does
(`edge_closed_copy_yields`): Close before any pull, and the flush holds the
never-synced picture back, the pull brings device 2's down over it, and the
entry drops. -/
theorem edge_closed_picture_yields :
    let s0 := run .fixed init picPre
    let s := run .fixed s0 ([.close .a] ++ sync .a)
    frameOf (s.a.files.get .frame) = s0.b.moment ∧ driveFrame s = s0.b.moment ∧
    s.a.queued.frame = true ∧
    (run .fixed s (sync .a)).a.queued.frame = false := by
  decide +kernel

/-! ## A game held by a ROM name clash (27c92fa0)

Here the device's game is another game than the one Drive holds under its
name, and `settleRomClashes` could not move it aside (`clashHold`). The
flush and the files pass leave it alone; since 2026-12-16 the hand-off
section and Switch do too. -/

@[simp] theorem refresh_files (v : Dv) : (refresh v).files = v.files := by
  unfold refresh; split <;> rfl
@[simp] theorem refresh_queued (v : Dv) : (refresh v).queued = v.queued := by
  unfold refresh; split <;> rfl

theorem fileStep_clash (list : Listing) (v : Dv) (k : Key) (h : v.clash = true) :
    fileStep list v k = v := by
  unfold fileStep; split <;> simp [h]

theorem foldl_fileStep_clash (list : Listing) (l : List Key) :
    ∀ v : Dv, v.clash = true → l.foldl (fileStep list) v = v := by
  induction l with
  | nil => intro v _; rfl
  | cons k l ih => intro v h; simp only [List.foldl]; rw [fileStep_clash list v k h]; exact ih v h

/-- **The files pass lands nothing on a game held by a clash, and queues
nothing new of it.** -/
theorem pullFiles_clash (v : Dv) (list : Listing) (h : v.clash = true) :
    (pullFiles v list).files = v.files ∧ (pullFiles v list).queued = v.queued := by
  unfold pullFiles
  rw [foldl_fileStep_clash list _ v h]
  refine ⟨by simp, ?_⟩
  simp only [refresh_queued]
  cases hq : v.queued
  simp [KMap.get, h]

/-- **A flush sends nothing of a game held by a clash**: each of its queued
keys stays queued, and Drive is untouched. -/
theorem flush_skips_clash (c : Code) (s : S) (d : Dev) (list : Listing) (k : Key)
    (rest : List Key) (tp : Bool)
    (he : (s.dev d).eng = .flushing list (k :: rest) tp) (hc : (s.dev d).clash = true) :
    (tick c s d).drv = s.drv ∧ ((tick c s d).dev d).eng = .flushing list rest tp ∧
    ((tick c s d).dev d).queued = (s.dev d).queued := by
  simp only [tick, he]
  split <;> simp [hc]

/-- Device 1 plays, saves in game and syncs. Device 2 holds another game of
that name, held by the clash; it plays it, saves in game, goes to the Main
Menu, and syncs: its files stay queued. -/
def clashPre : List Ev :=
  [.tap .a, .frames .a, .gameSaves .a, .autosave .a, .mainMenu .a] ++ sync .a ++
  [.clashHold .b, .tap .b, .frames .b, .gameSaves .b, .autosave .b, .mainMenu .b] ++
  [.trigger .b] ++ settle .b

/-- Was `bug_clash_held_switch_takes_other_game` (fe41c8ab): the pull's
hand-off section, which did not ask `romClashHeld`, compared device 1's
files with device 2's own and offered Switch, and Switch landed device 1's
save over device 2's, which never left device 2. The pull now makes no offer
for a held game, so Switch has nothing to land; the code before the fix
(`audited`) still does. -/
theorem regress_clash_held_switch_takes_other_game :
    let s0 := run .fixed init clashPre
    let s := step .fixed s0 (.switch .b)
    s0.b.offered = false ∧ s0.b.clash = true ∧ saveVal (s0.b.files.get .save) ≠ 0 ∧
    s.b.files.get .save = s0.b.files.get .save ∧
    (step .audited (run .audited init clashPre) (.switch .b)).b.files.get .save ≠
      (run .audited init clashPre).b.files.get .save := by
  decide +kernel

/-- **Switch lands nothing on a game held by a clash**, whenever its offer
was made: the game here and what it stores stay as they are. -/
theorem switch_clash (v : Dv) (h : v.clash = true) : switch .fixed v = v := by
  simp [switch, h]

/-- **A held game does not hold the sync up**: the flush and the pull go through
all of its files to their end (the account's other games go on), Drive is
untouched, and what is stored and queued of it stays. -/
theorem sync_goes_past_a_held_game (s : S) (d : Dev) (hc : (s.dev d).clash = true)
    (he : (s.dev d).eng = .flushReady true) (hch : (s.dev d).chained = false) :
    let t := run .fixed s (List.replicate 8 (.tick d))
    (t.dev d).eng = .idle ∧ t.drv = s.drv ∧ (t.dev d).files = (s.dev d).files ∧
      (t.dev d).queued = (s.dev d).queued ∧ (t.dev d).clash = true := by
  have skip : ∀ (t : S) (l : Listing) (k : Key) (rest : List Key), (t.dev d).clash = true →
      (t.dev d).eng = .flushing l (k :: rest) true →
      tick .fixed t d = t.setDev d { t.dev d with eng := .flushing l rest true } := by
    intro t l k rest hc he
    simp only [tick, he, hc, ↓reduceIte]
    split <;> rfl
  have set2 : ∀ (t : S) (v w : Dv), (t.setDev d v).setDev d w = t.setDev d w := by
    intro t v w; cases d <;> rfl
  have h1 : tick .fixed s d =
      s.setDev d { s.dev d with eng := .flushing s.drv [.save, .sess, .frame] true } := by
    simp only [tick, he]
  have h2 := skip (s.setDev d { s.dev d with eng := .flushing s.drv [.save, .sess, .frame] true })
    s.drv .save [.sess, .frame] (by rw [dev_setDev]; exact hc) (by rw [dev_setDev])
  simp only [dev_setDev, set2] at h2
  have h3 := skip (s.setDev d { s.dev d with eng := .flushing s.drv [.sess, .frame] true })
    s.drv .sess [.frame] (by rw [dev_setDev]; exact hc) (by rw [dev_setDev])
  simp only [dev_setDev, set2] at h3
  have h4 := skip (s.setDev d { s.dev d with eng := .flushing s.drv [.frame] true })
    s.drv .frame [] (by rw [dev_setDev]; exact hc) (by rw [dev_setDev])
  simp only [dev_setDev, set2] at h4
  have h5 : tick .fixed (s.setDev d { s.dev d with eng := .flushing s.drv [] true }) d =
      s.setDev d { s.dev d with eng := .pullReady } := by
    simp only [tick, dev_setDev, set2, hch, ↓reduceIte]
  have h6 : tick .fixed (s.setDev d { s.dev d with eng := .pullReady }) d =
      s.setDev d { s.dev d with eng := .pullHand s.drv } := by
    simp only [tick, dev_setDev, set2, setDev_drv]
  have h7 : tick .fixed (s.setDev d { s.dev d with eng := .pullHand s.drv }) d =
      s.setDev d { s.dev d with eng := .pullFiles s.drv } := by
    simp [tick, dev_setDev, set2, hc]
  have h8 : tick .fixed (s.setDev d { s.dev d with eng := .pullFiles s.drv }) d =
      s.setDev d (pullFiles { s.dev d with eng := .pullFiles s.drv } s.drv) := by
    simp only [tick, dev_setDev, set2]
  have hr : run .fixed s (List.replicate 8 (.tick d)) =
      s.setDev d (pullFiles { s.dev d with eng := .pullFiles s.drv } s.drv) := by
    simp only [run, List.replicate, List.foldl, step, h1, h2, h3, h4, h5, h6, h7, h8]
  have hp := pullFiles_clash { s.dev d with eng := .pullFiles s.drv } s.drv hc
  simp only [hr, dev_setDev, setDev_drv, hp, true_and]
  unfold pullFiles
  rw [foldl_fileStep_clash _ _ _ (by exact hc)]
  constructor
  · simp [hch]
  · simp only [refresh]; split <;> exact hc

/-- **Closed, it moves with all it has, and Drive's game takes the name**:
device 2's next sync moves it aside, brings device 1's game down, and a tap
resumes where device 1 left off, on its save. -/
theorem held_game_moves_aside_whole :
    let s0 := run .fixed init (clashPre ++ [.close .b])
    let s := run .fixed s0 ([.clashMove .b] ++ sync .b)
    s0.b.clash = true ∧ s.b.clash = false ∧ s.b.aside = s0.b.files ∧
    saveVal (s0.b.files.get .save) ≠ 0 ∧ (s0.b.files.get .sess).isSome = true ∧
    resumePoint s.b = s.a.moment ∧ (s.b.files.get .save) = (s.a.files.get .save) ∧
    driveMoment s = s.a.moment := by
  decide +kernel

/-- A checkpoint something overtook stores nothing and queues nothing. -/
theorem overtaken_checkpoint_stores_nothing (send : Bool) (v : Dv) (h : v.newest = false) :
    ckptStep .fixed send v = { v with ckpt := .none } := by
  cases hk : v.ckpt <;> simp [ckptStep, hk, h]
  cases v; simp_all

/-- **A renamed game leaves no session under its old name**: open or closed,
with a save or none, whatever a checkpoint in flight had still to do. -/
theorem renamed_game_leaves_no_session (v : Dv) (sends : List Bool) :
    (sends.foldl (fun v send => ckptStep .fixed send v) (renameAway v)).files = KMap.all none := by
  have h : ∀ (l : List Bool) (v : Dv), v.newest = false →
      (l.foldl (fun v send => ckptStep .fixed send v) v).files = v.files := by
    intro l
    induction l with
    | nil => intro v _; rfl
    | cons b l ih =>
      intro v hv
      simp only [List.foldl]
      rw [overtaken_checkpoint_stores_nothing b v hv]
      exact ih { v with ckpt := .none } hv
  exact h sends _ rfl

/-- A game with no save is renamed while the worker packs its checkpoint.
Without the epoch, no save under the old name matches the checkpoint's no
save, and another game added under that name would be offered it. -/
theorem regress_renamed_game_leaves_session :
    let v := (run .fixed init [.tap .b, .frames .b, .ckptTake .b]).b
    let land := fun v => [true, true, true, true].foldl (fun v send => ckptStep .fixed send v) v
    v.ckpt.idle = false ∧ v.mode = .running ∧
    resumable (land (renameAway v)) = none ∧ (land (renameAway v)).queued.sess = false ∧
    (resumable (land { renameAway v with newest := true })).isSome = true := by
  decide +kernel

/-- Open, it stays held where it is. -/
theorem open_game_waits_to_move (v : Dv) (h : v.mode ≠ .closed) : moveAside v = v := by
  simp [moveAside, h]

/-! ## The core fault (472515f7) -/

theorem persistSave_faulted (v : Dv) (h : v.faulted = true) : persistSave v = v := by
  simp [persistSave, h]
theorem persistAutoState_faulted (v : Dv) (d : Dev) (h : v.faulted = true) :
    persistAutoState v d = v := by
  simp [persistAutoState, h]
theorem storeFrame_faulted (f : Bool) (v : Dv) (h : v.faulted = true) : storeFrame f v = v := by
  simp [storeFrame, h]
@[simp] theorem startSync_files (v : Dv) : (startSync v).files = v.files := by
  unfold startSync; split <;> rfl

/-- **A faulted page stores nothing of its own**: no event of the page itself
(its taps, its frames and saves, the Main Menu, Close, a hide, Sync, the
timers' syncs, a checkpoint taken) changes what the device stores. What
still does: the engine (a pull landing Drive's files), Switch (another
device's), the reload, and a checkpoint already in flight, whose session put
goes ahead only with the battery it carries stored
(`regress_fault_checkpoint_unresumable`). -/
theorem faulted_stores_nothing (c : Code) (s : S) (d : Dev) (e : Ev)
    (hf : (s.dev d).faulted = true)
    (he : e ∈ [Ev.tap d, .frames d, .gameSaves d, .autosave d, .mainMenu d, .hide d, .close d,
               .syncNow d, .trigger d, .pull d, .ckptTake d, .fault d, .clashHold d]) :
    ((step c s e).dev d).files = (s.dev d).files := by
  simp only [List.mem_cons, List.not_mem_nil, or_false] at he
  rcases he with rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl
  all_goals simp only [step, onDev, dev_setDev]
  · simp [tapLive, hf]
  · simp [hf]
  · simp [hf]
  · simp [persistSave, hf]
  · simp only [mainMenu]; split
    · rfl
    · simp [persistSave, persistAutoState, storeFrame, hf]
  · simp [hide, hf]
  · simp only [close]; split
    · rfl
    · simp [persistSave, persistAutoState, storeFrame, hf]
  · simp only [syncNow]; split
    · rfl
    · simp [persistSave, persistAutoState, hf]
  · simp
  · split <;> simp
  · simp [ckptTake, hf]
  · simp only [faultAt]; split <;> rfl
  · rfl

/-- A session stored (Main Menu), then play, an in-game save and a checkpoint
taken with that battery. -/
def faultPre : List Ev :=
  [.tap .a, .frames .a, .mainMenu .a, .tap .a, .frames .a, .gameSaves .a, .ckptTake .a]

/-- Was `bug_fault_checkpoint_unresumable` (fe41c8ab): the core traps while
the checkpoint packs; `storeCheckpoint`'s `await persistSave` stores nothing
(`faultStopped`), and the session put went ahead with the battery the
checkpoint carries, which no stored save matched: after the card's Reload a
tap booted from the in-game save stored before, and the next sync sent Drive
a session no device could resume. The put is now refused: the session stored
at the Main Menu still resumes (1) here and from Drive, as without the
checkpoint; without the fault the checkpoint does (2). -/
theorem regress_fault_checkpoint_unresumable :
    let s := run .fixed init (faultPre ++ [.fault .a] ++ List.replicate 4 (.ckpt .a true) ++
                              [.reload .a])
    resumePoint s.a = 1 ∧
    driveResume (run .fixed s (sync .a)) = 1 ∧
    resumePoint (run .fixed init (faultPre ++ [.fault .a, .reload .a])).a = 1 ∧
    resumePoint (run .fixed init (faultPre ++ List.replicate 4 (.ckpt .a true) ++
                                  [.reload .a])).a = 2 := by
  decide +kernel

/-- A checkpoint landing after a core fault whose battery was stored already
(the 5 s autosave ran before the trap) goes in, and resumes. -/
theorem fault_checkpoint_stored_battery :
    let pre := [Ev.tap .a, .frames .a, .mainMenu .a, .tap .a, .frames .a, .gameSaves .a,
                .autosave .a, .ckptTake .a]
    resumePoint (run .fixed init (pre ++ [.fault .a] ++ List.replicate 4 (.ckpt .a true) ++
                                  [.reload .a])).a = 2 := by
  decide +kernel

/-! ## Convergence -/

/-- One move of one device: sync and stop mid-pull (at the hand-off), play,
play and save in game, Close, a full Sync, the page killed and opened again,
Switch; and (7) play and save in game with a checkpoint taken and past its
check when Main Menu is tapped, landing later. -/
def move (d : Dev) : Fin 8 → List Ev
  | 0 => [.syncNow d] ++ List.replicate 7 (.tick d)
  | 1 => [.tap d, .frames d, .mainMenu d]
  | 2 => [.tap d, .frames d, .gameSaves d, .autosave d, .mainMenu d]
  | 3 => [.close d]
  | 4 => sync d
  | 5 => [.hide d, .reload d, .pull d] ++ settle d
  | 6 => [.switch d]
  | 7 => [.tap d, .frames d, .gameSaves d, .ckptTake d, .ckpt d true, .frames d, .mainMenu d]

/-- A checkpoint still in flight lands; then each device syncs in turn, three
times: enough for a held copy that was offered Switch to go up, and the other
device to take it. -/
def finalRound : List Ev :=
  List.replicate 3 (.ckpt .a true) ++ List.replicate 3 (.ckpt .b true) ++
  sync .a ++ sync .b ++ sync .a ++ sync .b ++ sync .a ++ sync .b


/-- The hero, where it is up, shows where a tap goes. -/
def truePicture (v : Dv) : Bool :=
  v.mode != .closed || !v.heroUp || resumePoint v == 0 || shown v == resumePoint v

def agree (s : S) : Bool :=
  resumePoint s.a == resumePoint s.b && resumePoint s.a == driveResume s &&
  saveVal (s.a.files.get .save) == saveVal (s.b.files.get .save) &&
  truePicture s.a && truePicture s.b

/-- The moves of the first audit, and with the checkpoint's. -/
def moves : List (Fin 8) := [0, 1, 2, 3, 4, 5, 6]
def movesCkpt : List (Fin 8) := moves ++ [7]

def converges (c : Code) (ms : List (Fin 8)) (d e : Dev) : Bool :=
  ms.all fun x => ms.all fun y => ms.all fun z =>
    agree (run c init (move d x ++ move e y ++ move d z ++ finalRound))

/-- **Both devices end up agreeing**: from all 343 histories of three moves
(device 1, device 2, device 1), syncing each in turn leaves both resuming the
same moment, on the same save, as Drive holds, each hero showing where its
tap goes. -/
theorem converges_a_b_a : converges .fixed moves .a .b = true := by decide +kernel
/-- The same, device 2 first. -/
theorem converges_b_a_b : converges .fixed moves .b .a = true := by decide +kernel

/-- With the checkpoint's move too (512 histories each way), the code
converges; at 03f88d6c it did not (`bug_checkpoint_over_main_menu`). -/
theorem converges_ckpt_a_b_a : converges .fixed movesCkpt .a .b = true := by decide +kernel
theorem converges_ckpt_b_a_b : converges .fixed movesCkpt .b .a = true := by decide +kernel
theorem audited_diverges_with_checkpoints : converges .audited movesCkpt .a .b = false := by
  decide +kernel

end WebState.Handoff
