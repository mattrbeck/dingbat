-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/index.js: addCheckpoint applyImportedSave applyStateBytes autoStateMatchesSave currentSnapshot dbPutRoomy deleteGameAction deleteGameEverywhere deleteKeys deleteSaveData detachLoadedGame evictCheckpoints evictOldestRom flushOutgoingSession flushSoloSave installSave isRomLoaded launchRom liveSaveSig loadFromSlot loadRom markDelete markUpload maybeCheckpoint nextSessionTime offerAutoResume persistAutoState persistSave putMatchingSession putRoomy putSession queueSaveDataDeletes resetCurrentSaveFile resetGameAction resetGameSaves resumeGame resumeMoment resumeSessionFor retireSavePuts saveToSlot showMainMenu sigOfSave storeCheckpoint storeLastFrame takeCheckpoint unloadGame writeSyncBytes on:visibilitychange
-- @models web/index.js: prepareMoment finishMoment keptVersion dbSnapshot
-- @models rust/crates/dingbat-em/src/dingbat_wasm.rs: init_from_emscripten wasm_flush_save wasm_load_state
-- @models rust/crates/dingbat-core/src/gb/gb.rs: handle_saves mbc_save mbc_load
-- @models rust/crates/dingbat-core/src/gb/mbc/mbc.rs: load_cartridge
-- @models rust/crates/dingbat-core/src/gb/savestate.rs: load_mbc_state
-- @models rust/crates/dingbat-core/src/gba/gba.rs: handle_saves new_storage
-- @models rust/crates/dingbat-core/src/gba/storage.rs: write_save
-- @models rust/crates/dingbat-core/src/gba/savestate.rs: load_storage_state
-- @models rust/crates/dingbat-core/src/solo.rs: write_save load_state
-- @models rust/crates/dingbat-core/src/common/scrub.rs: load_state

/-
# Battery-save and save-state persistence (web/index.js)

What a game's battery save goes through on its way from the wasm core to the
IndexedDB key `save:<game>` (and from there to Drive's upload queue), and back;
and the session snapshot (`stateauto:<game>`) and checkpoints that carry it.

`step` models the code at 62a2953bf. Line numbers there: `persistSave` 9461,
`installSave` 9528, `flushOutgoingSession` 10504, `putMatchingSession` 10522,
`putSession` 10535, `persistAutoState` 10538, `takeCheckpoint` 10771,
`storeCheckpoint` 10798, `resumeMoment` 11835, `loadRom` 14779, `showMainMenu`
17195, `unloadGame` 17920, `putRoomy` 7730; web/recovery.js `prepareMoment` 61,
`finishMoment` 91. A line number in the text or on a branch of `step` that is
not one of these is at 87eea59f. What holds of the sessions and moments:

* `published_session_matches_battery`, `checkpoint_matches_battery`: a session
  is put only over the battery it was taken with, compared in the put's own
  transaction, or captured while `lastSaveSig` said that battery was stored
  (`capture_direct`);
* `leave_always_loads`, `leave_always_closes`, `leave_always_prepares`: a
  session that will not store never keeps a player who answers Leave;
  `stay_loses_nothing`, `stay_keeps_the_closing_game`;
* `moment_keeps_replaced_battery`, `moment_boots_as_shown`,
  `applied_moment_leaves_kept`, `failed_moment_owes_old`,
  `failed_moment_restores_old`;
* `persist_marks_upload`: every save stored is queued for Drive, unless it was
  deleted, reset or imported over while its put ran
  (`regress_passed_save_not_queued`, `retired_put_not_queued`);
* `overtaken_read_is_made_again`: a game started again while it runs boots on
  no save older than one it stored since the read
  (`regress_relaunch_overwrites_newer_save`).

What `capture_direct` rests on, `lastSaveSig` naming the stored save, is proved
in GameLifecycle (`sig_names_stored`), which has no failed put, no slot and no
moment. A state loaded from a slot between a persist's put and its answer can
bring back the battery `lastSaveSig` still names while `save:<game>` holds the
newer one: a session taken in that instant is one its Resume refuses.

The machine at dd7ba741f, and its seven counterexamples, are in this file's
history; each trace is replayed against `step` as a `regress_*` theorem. The
re-audit at 03f88d6c added the checkpoints (6ee01e88: `takeCheckpoint`,
`storeCheckpoint`, `addCheckpoint`, `evictCheckpoints`, the moments sheet's
`resumeMoment`), the hero's Resume that boots straight into the session
(`launchRom`'s `resume`, `loadRom`'s `opts.resume`), the session epochs, the
Saves panel's Reset as its own path, and the Drive pull's re-check of the
delete queue; it found three new counterexamples, fixed in 87eea59f and
replayed below as `regress_*` theorems.

Checked again 2026-12-15, against the Rust core and every modelled function
that changed since 87eea59f. One change broke a property:
`applyImportedSave` awaits its dialog (`askConfirm`, 36e6c123) before it
detaches the loaded game, and at 7d69f19a a game loaded behind the dialog
took the import (`bug_import_lands_on_other_game`). Caught up to fe41c8ab,
which fixed it: the import takes `asked`, the game loaded when it asks, and
refuses unless that game is still loaded after the answer (`importSave` is
the ask, the pending `importAsk` its answer, `importTail` the rest). The
trace is now `regress_import_lands_on_other_game`, and `provenance` covers
every import again, its dialog included. The same commit makes the Save
States window's Delete take its keys before its own dialog; modelled as
`slotDelete` / `slotDel` (`slotDel_deletes_asked`,
`regress_slot_delete_behind_dialog`). The rest model nothing
new: the DS core's path through `persistSave`, `installSave`, `loadRom`,
`unloadGame`, `liveSaveSig`, `takeCheckpoint`, the state functions and the
slots (DS games are not modelled; a DS game's battery is the DS core's, a
DS boot neither writes nor reads `rom.sav`, and no reader of `rom.sav` takes
it under a DS game's name); a
faulted core skipping persists and snapshots, an update refusing a launch,
DS games kept off Drive (`markUpload`, `markDelete`, until 2bd23963:
below): each only removes writes. `dbPutRoomy` frees a friend's ROM held from a link before
checkpoints: one more await, then the same `superseded()` check and put as
after the checkpoint eviction, so `evictCk` stands for both.

Checked again against 2bd23963 (2026-12-16, DS games sync to Drive):
`markUpload` and `markDelete` queue every game's keys (`driveExcluded`
gone; DS games are not modelled, and queueing for Drive writes nothing
here); `loadRom` no longer toasts that DS games stay here; `unloadGame` of a
DS game schedules a flush when files are queued (a DS game's battery is the
DS core's). The pull's keep of a save it replaces (`keepOldSave`) is
`DriveLibrary.Keep`'s and `Handoff`'s.
Checked again against 25fa12b58 (2026-12-16, the Rust cleanup): the solo
machine is one enum (dingbat-core solo.rs `Solo`). `wasm_flush_save` is
`Solo::write_save` (GB `mbc_save`, GBA `write_save`, as before).
`wasm_load_state` is scrub.rs `load_state` -> solo.rs `load_state` -> the
core's `load_state_bytes` (serialize.rs `StateCore`; still `load_mbc_state`
/ `load_storage_state` for the battery), refused mid-link as before; an
applied load now also empties the clip ring, starts the GB printer over and
thaws a GBA clock frozen by an online session. None of those is state here,
and the battery goes as before: no state, event or step changed.

* The core (Rust, dingbat-core) keeps the cart's battery RAM in memory and
  marks it dirty when the game writes it (gb `ram_dirty`, gba
  `storage.dirty`). Once per emulated frame (a scheduler event) the dirty RAM
  is written to the emscripten MEMFS file next to the ROM (`handle_saves`:
  gb.rs -> `mbc_save`, gba.rs -> storage.rs `write_save`; each clears the
  flag only once the write succeeds); a paused core runs no frames, so a
  state loaded while paused leaves its RAM in the core only.
  `wasm_flush_save` (dingbat-em dingbat_wasm.rs) writes it on demand: `flushSoloSave` (7440) calls it for the loaded solo
  game, and every reader of that game's file calls `flushSoloSave` first.
  Every solo ROM is the FS file `rom.<ext>` (written at the boot, loadRom
  11700), so there is ONE battery file, `rom.sav`, shared by every game.
* `persistSave(romName, originalName)` (7447) flushes the solo core when
  `romName` is the loaded game's (7450), reads that file synchronously, skips
  if its signature equals `lastSaveSig` for the same name (7454), else takes
  the next number in `persistSeq` (7433, 7455-7456) and
  `await dbPutRoomy("save:" + originalName, ...)` (6169; the put is issued in
  the same segment). On a QuotaExceededError dbPutRoomy first frees other
  games' checkpoints (`evictCheckpoints` 8460, 6188-6191) and puts again; if
  none were freed (or the put fails again) it evicts a ROM (`evictOldestRom`,
  6192). Before every retry it asks `superseded()` (6177, `retried` 6186):
  something that took a later number for the same save meanwhile wins, and
  the retry gives way. A put that went in while a later number was taken is
  "superseded" too: remembering the save is the later writer's, and it is
  queued for Drive unless what took a number since is a delete or an import
  (`saveRetired`). Else it remembers the signature and calls
  `markUpload("save:" + originalName)`; no room
  ("full") or an aborted transaction ("failed") forgets the signature, so the
  next persist tries again. A later persist, and a
  delete (`retireSavePuts` 7434: deleteKeys 1700, resetCurrentSaveFile 1728)
  or an import (7599) of the same save, each take a number.
  Callers: the 5 s `setInterval` (15933), the settle watch, `beforeunload`
  (15943), `visibilitychange` (15969), `pagehide` (15984) and Main Menu
  (`showMainMenu` 13503-13506) with the *current* names; `loadRom` (11684)
  for the outgoing game; `unloadGame` (14204) for the game it closes, before
  its names are nulled; `storeCheckpoint` (8350-8356) and `resumeMoment`
  (9110) for the loaded game.
* `loadRom`: outgoing game: `await flushOutgoingSession(gen)` (two tries of
  persistAutoState; still not stored, it asks "Leave without saving your
  place?", and Stay ends the load), `await storeLastFrame()`,
  `await persistSave(...)`; then `loadingName = g` and
  `await dbGet("save:" + g)`, again for as long as something took a number for
  that save meanwhile, or `prepareMoment` for a moment; then ONE segment
  writes the ROM, `installSave` (7484: writes the FS `.sav`, or unlinks it
  when there is no stored save, and sets `lastSaveSig` to what it wrote), `initFromEmscripten` (builds the new core, which reads
  `rom.sav` if it exists: gba `new_storage`, gb `load_cartridge` ->
  `mbc_load`; `init_from_emscripten` flushes no outgoing core), clears `loadingName`, names the game, puts back the
  session the launch chose (`opts.resume`: unless `force`, a moment, only
  when its `saveSig` is the battery just installed, `liveSaveSig`), and sets
  `paused = false`. Then `offerAutoResume` (11776, 8803) unless the launch
  chose (`skipResumeOffer`).
* Resume snapshot: `persistAutoState` captures the state with the FS `.sav`
  signature (`liveSaveSig`, which flushes first: the signature is the battery
  the state carries) and stamps `sessionSnapTs`, all at once; then `write`
  puts `stateauto:<game>`: at once where `lastSaveSig` is that signature (or
  there is no battery), else after a persist of the battery, in a transaction
  that puts it only over a `save:<game>` of that signature
  (`putMatchingSession`). A newer capture or a delete meanwhile
  (`currentSnapshot`) drops it; a put that fails answers false, and the
  session counts as not taken. `offerAutoResume` and the toast's tap re-check it against
  `save:<game>` (`autoStateMatchesSave` 8764), and the tap also against the
  live battery (8818-8819) before `applyStateBytes` (7930), which marks the
  cart RAM dirty when it changed (`wasm_load_state` -> scrub.rs / solo.rs `load_state` -> gb savestate.rs
  `load_mbc_state`, gba savestate.rs `load_storage_state`). The hero's Resume (`launchRom(name, {resume: true})` 6463 ->
  `resumeSessionFor` 8772, the same check) hands the session to `loadRom`.
* Checkpoints: every minute of play `maybeCheckpoint` (8309) runs
  `takeCheckpoint` (8319): flush, capture, stamp `sessionSnapTs` and note the
  session epoch, pack in a worker. `storeCheckpoint` (8342) drops it if a
  newer snapshot was taken or the session deleted (or held) since (`stale`
  8345-8347; the epoch is bumped by `deleteKeys` 1702-1705 where it deletes
  `stateauto:`); else, if the battery it carries is not the stored one,
  `await persistSave` (once more after an aborted transaction) and the same
  check again; then `putMatchingSession`. With the battery not stored the
  session stays as it was, and the moment only joins the history:
  `addCheckpoint` (read the index, re-check the epoch, write the moment).
* Save Center's `resumeMoment` launches with an earlier moment, `force`: its
  battery goes back with it. `prepareMoment` takes the boot's read: in one
  transaction it checks that the moment, the battery and the kept record are
  what the panel showed, and puts a battery the moment does not carry under
  `oldsave:<game>`. After the launch, `finishMoment` queues that record for
  Drive if the moment went in, else puts back what it replaced, unless
  another writer has been there.
* Slots: `saveToSlot` (7992), `loadFromSlot` (8032); the Save States
  window's Delete (`statesDeleteBtn`) takes the slot's keys, asks, and
  deletes them. Import: `applyImportedSave` takes the game loaded (`asked`),
  asks, refuses if another game is loaded by the answer, else detaches the
  game (as Reset), retires waiting puts, puts the imported bytes,
  `markUpload`s them and reboots. Delete:
  `deleteGameAction` (2154) -> `unloadGame({flushSave:false})` (14185) ->
  `deleteGameEverywhere` (4671: queues every key's Drive delete first, 4678).
  Close: `unloadGame`: `flushOutgoingSession` as a switch (Stay leaves the game
  loaded), the picture, then, if no later load or close has taken the token,
  flush, detach and unlink in one segment. Reset: `resetGameAction` (2080) detaches a loaded game first
  (`detachLoadedGame` 1748: the token, unlink the FS .sav, null the names),
  then `resetGameSaves` (4662: queues the Drive deletes, 4668, then deletes,
  `deleteSaveData` 1712), then reboots it with `loadRom`. The Saves panel's
  Reset (`resetCurrentSaveFile` 1723) detaches, deletes the save, the session
  and the checkpoints (slots stay), having queued its Drive deletes before
  the first await (1732-1734), then reboots. Drive pull (`pullSyncInner` 4204):
  the `isRomLoaded || loadingName` guard before the download (4417) and again
  after it (4445), the delete queue (4452), then `writeSyncBytes` (4454,
  3218). Pulls and flushes run one at a time (`runExclusive` 3756).

## Model

Games are `Nat`s. A save image is `Bytes`: the game whose cart produced it and
a logical version stamp (a global clock, starting at 1). Byte equality stands
for signature equality (`saveSignature` collisions ignored).

Every `await` is a pending continuation in `pend`; `resume i ok` runs the
`i`-th one whenever the scheduler likes. IndexedDB requests take effect at the
moment they are issued, and a `dbGet` captures its value then: the blobs store
is one object store and IndexedDB runs transactions with overlapping scope in
creation order, so this is exact for ordering. A persist whose put resolves
and the `await persistSave(...)` that waits on it are one event (the chain of
promise resolutions runs in one microtask checkpoint).

## Abstractions (and why they do not affect the properties)

* One slot (slot 0) stands for all nine, and one moment (`ckpt`) for the
  nine checkpoint slots and their index; a state's Delete removes the slot
  (its `markDelete`s, Drive's business, are not modelled; its handler is a
  click listener on `statesDeleteBtn`, which the anchors cannot name apart
  from every other top-level click listener, so no `@models` line covers it); `-p2` link saves, 2P link mode,
  rollback/netplay (all refuse or bypass `persistSave` and the snapshots),
  rename and the thumbnail batch
  (scratch FS names) are not modelled. (A rename stores the battery under the
  old name, then detaches it and bumps its session epoch, `retireSession`,
  before the records move; the checkpoint in flight is Handoff's,
  `renamed_game_leaves_no_session`.) Neither is a page's restart (the last
  gasp taken in at boot, `takeLastGasp`, and the crash marks): the model is
  one page's lifetime.
* The load token (`loadGen`) is not modelled here (GameLifecycle has it): any
  number of loads may be in flight and each may boot. That is a superset of
  the JS, where only the latest does; `unloadGame`'s token check is modelled
  as "the game it set out to close is still the one named". The session a
  load carries (`opts.resume`) is kept per game (`boot`), set by the load's
  first segment: the latest load of a game is the one that boots in the JS,
  and it reads its own.
* `storeLastFrame`, cheats, art, `recent`, the session's picture, Drive's own
  queue processing: no effect on the modelled keys; their awaits are merged
  with adjacent awaits (merging two awaits between which only effect-free
  code runs loses no behaviour of the modelled state). `launchRom`'s awaits
  before `loadRom` are merged likewise.
* A persist that something else awaits (persistAutoState's `write`,
  storeCheckpoint's retry, `resumeMoment`'s of the running game) is a `tick`:
  each is a persist of the loaded game, under its current names, in the
  segment that begins the wait. The scheduler may leave it out, which is a
  persist that failed: what waits then finds the battery not stored.
* A session's put, and a checkpoint's, is made when its continuation resumes.
  A put issued at once is one resumed first; the delay is a quota retry's.
  Its own quota path (`putSession`: checkpoints, no ROMs) is that delay, and
  no room at all is `ok = false`.
* A put takes effect when it is issued and `ok` then says whether it holds: a
  transaction that aborts later undoes it before any later request reads it.
  "failed" goes the way of "full" (one forgets only this game's signature, the
  other any: one unneeded persist more).
* The moments are the checkpoint's (a session chosen in Save Center differs in
  the key `prepareMoment` reads). Other writers of `oldsave:<g>` (a pull's
  keep, a Save Center restore, Delete) are `keepOther`; `keptVersion` is the
  record itself, its stamp unique. A Save Center restore of `save:<g>` runs
  with the game not loaded, as a pull's write, and is not modelled.
* `persistAutoState`'s skips are not modelled: with no frame, state load or
  boot since the last snapshot and no checkpoint in flight (8140) the record
  it would write is the one already stored (but for its ts); a session held
  after a refused too-new state (`sessionHeldFor`) only writes less. The
  snapshot always writes here.
* `markUpload` is recorded with the bytes the persist wrote (`uploads`); what
  Drive does with its queue is the Drive machine's business. `markDelete` of
  a save is recorded as `deletes`, and the delete queue's `save:<g>` entry as
  `queued g`, cleared by `driveFlush g`, which cannot run while a pull is in
  flight (`runExclusive`).
* Every cart is modelled as having a battery. A save-less cart only narrows
  the core-side paths; `persistSave` reads `rom.sav` whatever the cart is.
* The frame loop is allowed whenever `!paused` and a core exists (rAF is
  throttled when hidden; allowing more frames only adds behaviours), and so
  is a checkpoint.
* The core's state-header check (`stateRejectMessage`) is modelled as
  "a state applies only to a core of the same game", and for a moment as
  `refuse`, whatever the state (a newer build's); a state load marks the
  RAM dirty always (the cores do when it changed: a flush of unchanged RAM
  writes what the file holds, or what a dirty core would have flushed anyway).
* A Resume toast never expires in the model (it lives 8 s in the page); the
  first check of the hero's Resume (`resumeSessionFor`) is the `ok` of its
  continuation (passed: the session goes to the load; failed: none).
* `pullStart g` is the Drive pull reaching `save:<g>` (the other device's
  newer save, a fresh version); only its interaction with `save:<g>` is modelled.
* The Saves panel's Reset keeps the slots; `resetGameAction` deletes them.
-/
namespace WebState.SavePersistence

/-- `f` with `k ↦ v`. -/
def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α :=
  fun x => if x = k then v else f x

@[simp] theorem upd_same {α : Type} (f : Nat → α) (k : Nat) (v : α) : upd f k v k = v := by
  simp [upd]

theorem upd_apply {α : Type} (f : Nat → α) (k : Nat) (v : α) (x : Nat) :
    upd f k v x = if x = k then v else f x := rfl

/-- A battery-save image: the game whose cart produced it, and when. -/
structure Bytes where
  game : Nat
  ver  : Nat
deriving DecidableEq, Repr

/-- The wasm core (`stateGb`/`stateGba`). -/
structure Core where
  game  : Nat
  gb    : Bool          -- a GB/GBC core
  ram   : Option Bytes  -- cart battery RAM; none = never written
  dirty : Bool          -- gb `cart.ram_dirty` / gba `storage.dirty`
deriving DecidableEq, Repr

/-- A `stateauto:<game>` record (persistAutoState 8164), or a checkpoint's
    (takeCheckpoint 8323-8326): the captured core and `saveSig`. -/
structure Snap where
  core    : Core
  saveSig : Option Bytes   -- sigOfSave(FS .sav at capture); none = no .sav
deriving DecidableEq, Repr

/-- What the awaiting caller of a `persistSave` does when it returns. -/
inductive After where
  | none                      -- the setInterval / page handlers / unloadGame call
  | load (g : Nat) (gb : Bool) -- loadRom, once the outgoing battery is written: the rest of it
deriving DecidableEq, Repr

/-- IndexedDB `oldsave:<game>`: a battery kept aside. `stamp` is unique to the
    put (`kept` past the record there, with `at` and `why`): `keptVersion`. -/
structure Kept where
  data  : Bytes
  stamp : Nat
deriving DecidableEq, Repr

/-- The state a load carries (`opts.resume`): the session `resumeSessionFor`
    offered, or a moment picked in Save Center with what the panel saw when it
    was shown (`m.expected`: the stored battery and the kept record). -/
inductive Boot where
  | sess (a : Snap)
  | mom (a : Snap) (sig : Option Bytes) (kept : Option Kept)
deriving DecidableEq, Repr

def Boot.snap : Boot → Snap
  | .sess a => a
  | .mom a _ _ => a

/-- What the outgoing game is being left for (`flushOutgoingSession`'s callers). -/
inductive Out where
  | load (g : Nat) (gb : Bool)  -- loadRom
  | close (g : Nat)             -- unloadGame
deriving DecidableEq, Repr

/-- Who awaits a session write: nobody (Main Menu, a hidden page), or
    `flushOutgoingSession`, with a try left or not. -/
inductive Wait where
  | none
  | out (o : Out) (again : Bool)
deriving DecidableEq, Repr

inductive Pending where
  /-- persistSave: `dbPutRoomy`'s put issued and accepted, under number `t`;
      awaiting it. -/
  | persist (g : Nat) (b : Bytes) (k : After) (t : Nat)
  /-- persistAutoState's `write`: the session captured under stamp `n` and
      epoch `e`, its put to come. `d`: its battery is one `lastSaveSig` holds
      (or none), so it goes in as it is (`putSession`); else only over the
      battery it names (`putMatchingSession`), once the persist it awaits has
      stored that. Resumed `ok`: IndexedDB takes the put. -/
  | autoPut (g : Nat) (a : Snap) (n e : Nat) (d : Bool) (w : Wait)
  /-- flushOutgoingSession: two tries failed; awaiting its question ("Leave
      without saving your place?"). Resumed `ok`: Leave; else Stay. -/
  | askLeave (o : Out)
  /-- dbPutRoomy 6185-6190: the put failed with QuotaExceededError
      (`retried` 6186); awaiting `evictCheckpoints` (or, first,
      `expireHeldRoms`: the same check and put follow). Resumed `ok`: a
      checkpoint was freed (`continue`), and unless something has taken a
      number for this save past `t` (6177) the put, issued again, is
      accepted. Otherwise (nothing freed, or the put failed again) on to a
      ROM: `evict`. -/
  | evictCk (g : Nat) (b : Bytes) (k : After) (t : Nat)
  /-- dbPutRoomy 6192: awaiting `evictOldestRom`, after which the same bytes
      are put again, unless something has taken a number for this save past
      `t` (6177). -/
  | evict (g : Nat) (b : Bytes) (k : After) (t : Nat)
  /-- loadRom: the outgoing session settled; awaiting storeLastFrame. -/
  | loadPre (g : Nat) (gb : Bool)
  /-- loadRom 11691: awaiting `dbGet("save:"+g)` (= v). -/
  | loadRestore (g : Nat) (gb : Bool) (v : Option Bytes) (q : Nat)
  /-- offerAutoResume 8808: awaiting `dbGet(stateauto)` (= a). -/
  | offerGet (g : Nat) (a : Option Snap)
  /-- offerAutoResume 8811 / autoStateMatchesSave: awaiting `dbGet(save)`. -/
  | offerCheck (g : Nat) (a : Snap) (v : Option Bytes)
  /-- the Resume toast's handler 8818: awaiting `dbGet(save)`. -/
  | tapCheck (g : Nat) (a : Snap) (v : Option Bytes)
  /-- unloadGame: the session settled (with `flush`); awaiting storeLastFrame. -/
  | unloadPre (g : Nat) (flush : Bool) (thenDelete : Bool)
  /-- deleteGameEverywhere 4679 -> deleteKeys: awaiting the rom/art/frame deletes. -/
  | delSaves (g : Nat)
  /-- ... save:g deleted; awaiting the slot, session and checkpoint deletes. -/
  | delRest (g : Nat)
  /-- resetGameAction 2084 / resetCurrentSaveFile 1735: save:g deleted; awaiting
      the other deletes. `loaded`: the game was loaded and has been detached;
      `gb`: its core's kind; `file`: the Saves panel's Reset. -/
  | resetRest (g : Nat) (loaded : Bool) (gb : Bool) (file : Bool)
  /-- loadFromSlot: awaiting `dbGet(state:g)` (= v). -/
  | slotGet (g : Nat) (v : Option Core)
  /-- applyImportedSave: awaiting `dbPut(save:g)` of the imported bytes. -/
  | importPut (g : Nat) (gb : Bool)
  /-- applyImportedSave: awaiting its question ("Replace this game's save?",
      `askConfirm`), having taken `asked`, the game loaded then (g). Resumed
      `ok`: "Replace Save". -/
  | importAsk (g : Nat)
  /-- The Save States window's Delete: awaiting its question ("Delete the
      state in ...?"), having taken the keys of game g's slot (fe41c8ab).
      Resumed `ok`: "Delete". -/
  | slotDel (g : Nat)
  /-- Drive pull 4417-4441: passed the guard, awaiting the download. -/
  | pull (g : Nat) (b : Bytes)
  /-- takeCheckpoint 8334: the worker packing; then storeCheckpoint's first
      segment. `n`: the `sessionSnapTs` it stamped; `e`: the epoch it noted. -/
  | ckStore (g : Nat) (a : Snap) (n e : Nat)
  /-- storeCheckpoint: awaiting persistSave (or room for the put); then
      `stale()` again and `putMatchingSession`. Resumed `ok`: IndexedDB takes
      the put. -/
  | ckPut (g : Nat) (a : Snap) (n e : Nat)
  /-- storeCheckpoint 8358-8370 -> addCheckpoint 8424: awaiting the puts and
      readCheckpointIndex; then the epoch re-check (8425) and the write. -/
  | ckAdd (g : Nat) (a : Snap) (e : Nat)
  /-- launchRom 6455-6463 with `resume`: awaiting resumeSessionFor (its
      `dbGet(stateauto)` read `a`) and the ROM. -/
  | heroGet (g : Nat) (gb : Bool) (a : Option Snap)
  /-- A moment shown in Save Center (`recoveryMoments` read it, with the
      battery and the kept record); then resumeMoment: launchRom with it. -/
  | momGet (g : Nat) (gb : Bool) (m : Option Boot)
  /-- loadRom: prepareMoment committed. It read battery `v`, found `prev`
      under `oldsave:<g>` and put `r` there (none: nothing to keep). Resumed
      `ok`: the boot; else the load is abandoned. -/
  | momRestore (g : Nat) (gb : Bool) (a : Snap) (v : Option Bytes) (prev r : Option Kept)
  /-- resumeMoment's `finally` for a moment that did not go in: finishMoment,
      to put `prev` back. -/
  | momFinish (g : Nat) (prev : Option Kept) (r : Kept)
deriving DecidableEq, Repr

def Pending.isPull : Pending → Bool
  | .pull _ _ => true
  | _ => false

structure St where
  clock   : Nat
  idb     : Nat → Option Bytes   -- IndexedDB "save:<g>"
  auto    : Nat → Option Snap    -- IndexedDB "stateauto:<g>"
  slot    : Nat → Option Core    -- IndexedDB "state:<g>"
  fs      : Option Bytes         -- MEMFS "rom.sav" (every solo ROM is rom.<ext>)
  core    : Option Core          -- stateGb / stateGba
  paused  : Bool                 -- paused
  cur     : Option Nat           -- currentRomName && currentOriginalName
  lastSig : Option (Nat × Bytes) -- lastSaveSigKey / lastSaveSig
  seq     : Nat → Nat            -- persistSeq: the last number taken for save:g
  retired : Nat → Nat            -- saveRetired: the last one a delete or an import took (0: none)
  loading : Option Nat           -- loadingName
  pend    : List Pending         -- in-flight continuations
  toast   : Option (Nat × Snap)  -- the Resume action toast
  ckpt    : Nat → Option Snap    -- IndexedDB "ckpt<slot>:<g>" + "ckpts:<g>" (one moment)
  snapTs  : Nat → Nat            -- sessionSnapTs (8129): the newest snapshot's stamp
  epoch   : Nat → Nat            -- sessionEpochs (8130)
  boot    : Nat → Option Boot    -- the state g's load carries (opts.resume)
  old     : Nat → Option Kept    -- IndexedDB "oldsave:<g>"
  queued  : Nat → Bool           -- syncState.queueDel holds "save:<g>"
  -- ghost state (not in the JS; for stating properties)
  writes  : List (Nat × Bytes)   -- every persist put of save:g accepted by IDB
  uploads : List (Nat × Bytes)   -- markUpload("save:"+g), with the bytes persist wrote
  passed  : List (Nat × Bytes)   -- stored, but deleted or imported over by then: not marked
  resumes : List (Nat × Snap × Option Bytes) -- applied Resumes: game, snapshot, save seen by the check
  deletes : List Nat             -- markDelete("save:"+g)
  wiped   : Nat → Option Nat     -- clock when save:g was last deleted by the user
  floor   : Nat → Nat            -- newest version of g's save ever written to rom.sav or save:g
  sessAt  : Nat → Nat × Nat      -- the stored session's (sessionSnapTs stamp, epoch) when taken
  sessMax : Nat → Nat            -- the newest stamp ever stored as g's session

def init : St :=
  { clock := 1, idb := fun _ => none, auto := fun _ => none, slot := fun _ => none,
    fs := none, core := none, paused := false, cur := none, lastSig := none, seq := fun _ => 0,
    retired := fun _ => 0,
    loading := none, pend := [], toast := none, ckpt := fun _ => none, snapTs := fun _ => 0,
    epoch := fun _ => 0, boot := fun _ => none, old := fun _ => none, queued := fun _ => false,
    writes := [], uploads := [], passed := [], resumes := [],
    deletes := [], wiped := fun _ => none, floor := fun _ => 0,
    sessAt := fun _ => (0, 0), sessMax := fun _ => 0 }

inductive Ev where
  | play                    -- the running game writes its cart battery RAM
  | frame                   -- handle_saves: dirty RAM -> rom.sav (once per frame)
  | pause                   -- showMainMenu (home) / pause button
  | unpause                 -- resumeGame (13515): needs a loaded game
  | tick (ok : Bool)        -- setInterval 15933 / pagehide 15984 / beforeunload 15943 /
                            -- Main Menu 13505: persistSave(current names); ok = the put is accepted
  | hide                    -- visibilitychange / pagehide / Main Menu: persistAutoState(batteryWrite);
                            --   the persist issued just before it is a `tick`
  | launch (g : Nat) (gb : Bool) -- loadRom("rom.<ext>", g): tile tap (launchRom 6451), file drop, restart
  | resume (i : Nat) (ok : Bool) -- the i-th pending continuation runs
  | close                   -- "Close" on the paused card: unloadGame() (14185)
  | delete (g : Nat)        -- deleteGameAction(g) (2154)
  | reset (g : Nat) (file : Bool) -- resetGameAction(g) (2080); file: the Saves panel's resetCurrentSaveFile (1723)
  | tapResume               -- tap "Resume" on the toast
  | slotSave                -- saveToSlot(0)
  | slotLoad                -- loadFromSlot(0)
  | importSave              -- a save file picked (Load save) or dropped for the loaded game:
                            --   applyImportedSave up to its question (importAsk)
  | slotDelete              -- the Save States window's Delete on a slot holding a state:
                            --   up to its question (slotDel)
  | pullStart (g : Nat)     -- Drive pull reaches save:g (4417)
  | ckpt                    -- maybeCheckpoint (8309) -> takeCheckpoint (8319), from a running tick
  | hero (g : Nat) (gb : Bool)   -- the hero's Resume: launchRom(g, {resume: true}) (6451)
  | moment (g : Nat) (gb : Bool) -- Save Center shows g's moment; its Resume is the `momGet` continuation
  | refuse (i : Nat)        -- the i-th continuation, a moment's boot, goes on, but the core
                            --   refuses the state (`refuseState`: a newer build's)
  | keepOther (g : Nat) (put : Bool) -- another writer of oldsave:<g> (a pull's keep, a restore from
                            --   Save Center, Delete): a new record, or none
  | driveFlush (g : Nat)    -- a Drive flush sends save:g's queued delete (flushSyncInner)
deriving DecidableEq, Repr

def push (s : St) (p : Pending) : St := { s with pend := s.pend ++ [p] }

/-- ghost: g's save at version b.ver has been written somewhere durable-ish. -/
def raise (s : St) (b : Bytes) : St :=
  { s with floor := upd s.floor b.game (max (s.floor b.game) b.ver) }

/-- `flushSoloSave` (7440) -> `wasm_flush_save`: with a game loaded, the core's
    dirty battery RAM into `rom.sav`, now. -/
def flushCore (s : St) : St :=
  match s.cur, s.core with
  | some _, some c =>
    if c.dirty then
      match c.ram with
      | some r => raise { s with fs := some r, core := some { c with dirty := false } } r
      | none => s
    else s
  | _, _ => s

/-- What prepareMoment puts under `oldsave:<g>`: the stored battery, where the
    moment carries another. -/
def replaces (a : Snap) (v : Option Bytes) (t : Nat) : Option Kept :=
  match v with
  | some d => if a.saveSig = some d then none else some ⟨d, t⟩
  | none => none

/-- prepareMoment, one transaction in place of the boot's
    `dbGet`: nothing, if the moment, the battery or the kept record is not
    what the panel showed, or if the game is loaded with a battery not stored
    (`liveSaveSig`); else the battery about to be replaced goes under
    `oldsave:<g>`. A refusal leaves `loadingName` set only while the
    transaction runs, when all it does is hold a pull off. -/
def prepare (s : St) (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes) (kept : Option Kept) :
    St :=
  let s := if s.cur = some g then flushCore s else s
  if s.ckpt g = some a ∧ sig = s.idb g ∧ kept = s.old g ∧ (s.cur = some g → s.fs = s.idb g) then
    let r := replaces a (s.idb g) s.clock
    push { s with loading := some g, clock := s.clock + 1,
                  old := if r = none then s.old else upd s.old g r }
      (.momRestore g gb a (s.idb g) (s.old g) r)
  else { s with loading := none }

/-- loadRom after the outgoing persist: `loadingName = g`, the read of the
    incoming save. Nothing is switched yet: the outgoing game stays named, on
    its own `rom.sav`, until the boot (`l4`). -/
def l3 (s : St) (g : Nat) (gb : Bool) : St :=
  match s.boot g with
  | some (.mom a sig kept) => prepare s g gb a sig kept
  | _ => push { s with loading := some g } (.loadRestore g gb (s.idb g) (s.seq g))

def finish (s : St) : After → St
  | .none => s
  | .load g gb => l3 s g gb

/-- persistSave 7447-7458, its synchronous first segment: the flush (for the
    loaded game's file), then the read. -/
def persistCall (s : St) (g : Nat) (ok : Bool) (k : After) : St :=
  let s := if s.cur = some g then flushCore s else s        -- 7450
  match s.fs with
  | none => finish s k                                     -- 7451-7452 no FS file
  | some b =>
    if s.lastSig = some (g, b) then finish s k              -- 7454 unchanged
    else
      let t := s.seq g + 1                                  -- 7455-7456 persistSeq
      let s := { s with seq := upd s.seq g t }
      if ok then                                            -- 7457-7458 put issued, accepted
        push (raise { s with idb := upd s.idb g (some b), writes := s.writes ++ [(g, b)] } b)
          (.persist g b k t)
      else push s (.evictCk g b k t)                        -- quota: checkpoints first

/-- A session record goes in, under its stamp and epoch. -/
def sessPut (s : St) (g : Nat) (a : Snap) (n e : Nat) : St :=
  { s with auto := upd s.auto g (some a), sessAt := upd s.sessAt g (n, e),
           sessMax := upd s.sessMax g (max (s.sessMax g) n) }

/-- A session write that did not fail: flushOutgoingSession answers true, and
    the load or the close goes on (to storeLastFrame's await). -/
def sessDone (s : St) : Wait → St
  | .none => s
  | .out (.load g gb) _ => push s (.loadPre g gb)
  | .out (.close g) _ => push s (.unloadPre g true false)

/-- persistAutoState, its synchronous part: the state captured, `liveSaveSig`
    (which flushes first: the signature is the battery the state carries), the
    stamp; then `write` begins. A battery not stored is persisted first, in
    the same segment: a `tick`, whose failure is one that never comes. -/
def autoSnap (s : St) (w : Wait) : St :=
  match s.cur, s.core with
  | some g, some c =>
    let s1 := flushCore s
    let d : Bool := match s1.fs with
      | some b => decide (s1.lastSig = some (g, b))
      | none => true
    push { s1 with snapTs := upd s1.snapTs g (s1.snapTs g + 1) }
      (.autoPut g ⟨c, s1.fs⟩ (s1.snapTs g + 1) (s1.epoch g) d w)
  | _, _ => sessDone s w

/-- A session write that failed (`false`): the outgoing game's is tried once
    more, captured again, then the player is asked. -/
def sessFailed (s : St) : Wait → St
  | .none => s
  | .out o true => autoSnap s (.out o false)
  | .out o false => push s (.askLeave o)

/-- loadRom 11658-11680, first segment: the load token (which clears
    `loadingName`), the session it carries (`opts.resume`, `r`), then the
    outgoing game's snapshot and await. -/
def launchCall (s : St) (g : Nat) (gb : Bool) (r : Option Boot) : St :=
  let s := { s with loading := none, boot := upd s.boot g r }
  match s.cur with
  | some _ => autoSnap s (.out (.load g gb) true)
  | none => l3 s g gb          -- nothing loaded: straight to the dbGet

/-- offerAutoResume 8803-8808: first segment. -/
def offerStart (s : St) : St :=
  match s.cur with
  | some n => push s (.offerGet n (s.auto n))
  | none => s

/-- applyStateBytes with the core's header check. -/
def applyState (s : St) (sc : Core) : St :=
  match s.core with
  | some c => if sc.game = c.game then { s with core := some { sc with dirty := true } } else s
  | none => s

/-- An explicit state load is the user's choice of save: a fresh version. -/
def restamp (t : Nat) (sc : Core) : Core :=
  { sc with ram := sc.ram.map (fun r => ⟨r.game, t⟩) }

/-- loadRom's boot, one segment: installSave replaces `rom.sav` by exactly
    the incoming save (unlinks it when there is none) and remembers its
    signature; initFromEmscripten builds the new core on it (and flushes no
    outgoing core); `loadingName` is cleared and the game named. -/
def bootOn (s : St) (g : Nat) (gb : Bool) (v : Option Bytes) : St :=
  { s with fs := v, cur := some g, paused := false, core := some ⟨g, gb, v, false⟩,
           loading := none, lastSig := v.map (fun b => (g, b)) }

/-- The boot, and in the same segment the session the launch chose, only when
    its `saveSig` is the battery just installed (`liveSaveSig`: the new core
    is clean, so the file is `v`). With none, offerAutoResume's start. A
    moment boots from its own read (`momRestore`). -/
def l4 (s : St) (g : Nat) (gb : Bool) (v : Option Bytes) : St :=
  let s1 := bootOn s g gb v
  match s1.boot g with
  | some (.sess a) =>
    if a.saveSig = v then applyState { s1 with resumes := s1.resumes ++ [(g, a, v)] } a.core
    else s1
  | _ => offerStart s1

/-- resumeMoment's `finally` where the moment did not go in. -/
def undoKeep (s : St) (g : Nat) (prev : Option Kept) : Option Kept → St
  | some r => push s (.momFinish g prev r)
  | none => s

def gbOf (s : St) : Bool := match s.core with | some c => c.gb | none => false

/-- A delete or an import of save:g takes a `persistSeq` number
    (`retireSavePuts`): a put waiting on an eviction gives way, and one
    already in, whose answer comes later, is Drive's business no more. -/
def retire (s : St) (g : Nat) : St :=
  { s with seq := upd s.seq g (s.seq g + 1), retired := upd s.retired g (s.seq g + 1) }

/-- storeCheckpoint: the battery the checkpoint carries is not the stored one,
    so it awaits persistSave first. (Its one retry after an abort is the same
    call again, with the same live battery: a `tick`.) -/
def ckNeeds (s : St) (g : Nat) (a : Snap) : Bool :=
  decide (s.cur = some g) &&
    (match a.saveSig with
     | some b => decide (s.lastSig ≠ some (g, b))
     | none => false)

/-- A checkpoint's session, by `putMatchingSession`: one transaction compares
    the stored battery and puts the record. Where it does not match (or there
    is no room), the session stays as it was and only the history gets the
    moment. Then addCheckpoint's awaits. -/
def ckSession (s : St) (g : Nat) (a : Snap) (n e : Nat) (ok : Bool) : St :=
  push (if ok = true ∧ s.idb g = a.saveSig then sessPut s g a n e else s) (.ckAdd g a e)

/-- applyImportedSave after "Replace Save": refused (a toast) unless the game
    loaded is still `asked`, the game the question named (fe41c8ab); then
    detached (as Reset), the persistSeq number, the put issued. The bytes are
    `asked`'s save. -/
def importTail (s : St) (asked : Nat) : St :=
  match s.cur, s.core with
  | some g, some c =>
    if g = asked then
      let b : Bytes := ⟨asked, s.clock⟩
      push (raise (retire { s with fs := none, cur := none, loading := none,
                                   idb := upd s.idb g (some b), clock := s.clock + 1 } g) b)
        (.importPut g c.gb)
    else s
  | _, _ => s

def resumeP (s : St) (p : Pending) (ok : Bool) : St :=
  match p with
  | .persist g b k t =>
      if s.seq g ≠ t then                                   -- "superseded": the later writer's to
        -- remember, but queued here, unless a delete or an import took the number
        if t < s.retired g then finish { s with passed := s.passed ++ [(g, b)] } k
        else finish { s with uploads := s.uploads ++ [(g, b)] } k
      else finish { s with lastSig := some (g, b), uploads := s.uploads ++ [(g, b)] } k
  | .evictCk g b k t =>
      if ok then                                            -- 6190 `continue`
        if s.seq g ≠ t then finish s k                      -- 6177 (retried), 7459: taken over
        else                                                -- 6182: put again
          push (raise { s with idb := upd s.idb g (some b), writes := s.writes ++ [(g, b)] } b)
            (.persist g b k t)
      else push s (.evict g b k t)                          -- a ROM next
  | .evict g b k t =>
      if ok then                                            -- 6192-6193: evicted one
        if s.seq g ≠ t then finish s k                      -- 6177, 7459: taken over
        else                                                -- 6182: put again
          push (raise { s with idb := upd s.idb g (some b), writes := s.writes ++ [(g, b)] } b)
            (.persist g b k t)
      else if s.seq g ≠ t then finish s k                    -- "superseded"
      else finish { s with lastSig := none } k               -- "full", "failed": not remembered as stored
  | .autoPut g a n e d w =>
      if s.snapTs g = n ∧ s.epoch g = e then
        if ok = true ∧ (d = true ∨ s.idb g = a.saveSig) then sessDone (sessPut s g a n e) w
        else sessFailed s w
      else sessDone s w                                      -- history: dropped, and not a failure
  | .askLeave o => if ok then sessDone s (.out o false) else s
  | .loadPre g gb =>                                        -- 11684 (names re-read here)
      match s.cur with
      | some a => persistCall s a ok (.load g gb)
      | none => s
  | .loadRestore g gb v q =>                                -- a persist (or a delete) of it since: read again
      if s.seq g = q then l4 s g gb v else push s (.loadRestore g gb (s.idb g) (s.seq g))
  | .offerGet g a =>                                        -- 8810-8811
      match a with
      | some a' => if s.cur = some g then push s (.offerCheck g a' (s.idb g)) else s
      | none => s
  | .offerCheck g a v =>                                    -- 8811-8813
      if a.saveSig = v ∧ s.cur = some g then { s with toast := some (g, a) } else s
  | .tapCheck g a v =>                                      -- 8818-8823: stored and live save
      if a.saveSig = v ∧ s.cur = some g then
        let s := flushCore s                                -- liveSaveSig flushes first
        if a.saveSig = s.fs then applyState { s with resumes := s.resumes ++ [(g, a, v)] } a.core
        else s
      else s
  | .unloadPre g flush thenDelete =>
      -- 14193-14197: a later load or close has taken the token: the game it
      -- set out to close is no longer the one named.
      if s.cur != some g then s
      else if flush then
        -- 14204-14207: the flush (the core's RAM, then the file), while the
        -- name still says the core is g's; then detach and unlink, one segment
        let s2 := persistCall s g ok .none
        { s2 with cur := none, fs := none, paused := true }
      else
        let s2 := { s with cur := none, fs := none, paused := true }  -- 14205-14212
        -- 2163 deleteGameEverywhere: the Drive deletes queued first (4678)
        if thenDelete then push { s2 with queued := upd s2.queued g true } (.delSaves g) else s2
  | .delSaves g =>                                          -- deleteKeys 1700, 1706
      push (retire { s with idb := upd s.idb g none, wiped := upd s.wiped g (some s.clock),
                            floor := upd s.floor g 0 } g) (.delRest g)
  | .delRest g =>                                           -- the slots, the session (the
      { s with slot := upd s.slot g none, auto := upd s.auto g none,  -- epoch, 1702-1705),
               epoch := upd s.epoch g (s.epoch g + 1), ckpt := upd s.ckpt g none, -- checkpoints
               deletes := s.deletes ++ [g] }
  | .resetRest g loaded gb file =>
      -- 1736-1739 / 4669 -> deleteSaveData 1714: the slots (resetGameAction
      -- only), the session (with its epoch) and the checkpoints
      let s1 := { s with slot := if file then s.slot else upd s.slot g none,
                         auto := upd s.auto g none,
                         epoch := upd s.epoch g (s.epoch g + 1), ckpt := upd s.ckpt g none,
                         deletes := s.deletes ++ [g] }
      if loaded then launchCall s1 g gb none else s1        -- 2086 / 1739 the reboot: loadRom
  | .slotGet _ v =>                                         -- loadFromSlot (no name re-check)
      match v with
      | some sc => applyState { s with clock := s.clock + 1 } (restamp s.clock sc)
      | none => s
  | .importPut g gb =>                                      -- markUpload, reboot
      launchCall s g gb none
  | .importAsk g => if ok then importTail s g else s
  | .slotDel g =>                                           -- the keys taken before the question
      if ok then { s with slot := upd s.slot g none } else s
  | .pull g b =>                                            -- 4445, 4452-4454: re-checked, written
      if s.cur = some g ∨ s.loading = some g ∨ s.queued g = true then s
      else raise { s with idb := upd s.idb g (some b) } b
  | .ckStore g a n e =>
      -- 8347: a newer snapshot, or a delete, since: dropped
      if s.snapTs g = n ∧ s.epoch g = e then
        if ckNeeds s g a then push (persistCall s g ok .none) (.ckPut g a n e)  -- 8350-8352
        else push s (.ckPut g a n e)
      else s
  | .ckPut g a n e =>                                       -- `stale()` again, then the put
      if s.snapTs g = n ∧ s.epoch g = e then ckSession s g a n e ok else s
  | .ckAdd g a e =>                                         -- 8425: re-checked, 8435-8445
      if s.epoch g = e then { s with ckpt := upd s.ckpt g (some a) } else s
  | .heroGet g gb a =>                                      -- 6463-6479: the session, if it passed
      launchCall s g gb (if ok then a.map .sess else none)
  | .momGet g gb m =>                                       -- its Resume tapped: resumeMoment
      match m with
      | some x => launchCall s g gb (some x)
      | none => s
  | .momRestore g gb a v prev r =>
      if ok then
        let s1 := bootOn s g gb v
        if a.core.game = g then                             -- forced: the moment is the user's
          applyState { s1 with clock := s1.clock + 1 } (restamp s1.clock a.core) -- choice of save
        else undoKeep s1 g prev r
      else undoKeep s g prev r                              -- abandoned: a later load or close
  | .momFinish g prev r =>                                  -- never over a later writer
      if s.old g = some r then { s with old := upd s.old g prev } else s

def step (s : St) : Ev → St
  | .play =>
      if s.paused then s else
      match s.core with
      | some c => { s with core := some { c with ram := some ⟨c.game, s.clock⟩, dirty := true },
                           clock := s.clock + 1 }
      | none => s
  | .frame =>
      if s.paused then s else
      match s.core with
      | some c =>
        if c.dirty then
          match c.ram with
          | some r => raise { s with fs := some r, core := some { c with dirty := false } } r
          | none => s
        else s
      | none => s
  | .pause => { s with paused := true }
  | .unpause => if s.cur.isSome then { s with paused := false } else s
  | .tick ok =>
      match s.cur with
      | some g => persistCall s g ok .none
      | none => s
  | .hide => autoSnap s .none
  | .launch g gb => launchCall s g gb none
  | .resume i ok =>
      match s.pend[i]? with
      | some p => resumeP { s with pend := s.pend.eraseIdx i } p ok
      | none => s
  | .close =>                                               -- 14185-14192: the token, then
      match s.cur with
      | some g => autoSnap { s with loading := none } (.out (.close g) true)
      | none => s
  | .delete g =>                                            -- 2155-2163
      if s.cur = some g then push { s with loading := none } (.unloadPre g false true)
      else push { s with queued := upd s.queued g true } (.delSaves g)   -- 4678 queued first
  | .reset g file =>
      -- resetGameAction 2081-2084: a loaded game is detached first
      -- (detachLoadedGame 1748-1756: the token, unlink the FS .sav, null the
      -- names), in the same segment as the queue (4668) and the first delete
      -- (deleteSaveData -> deleteKeys 1700, 1706: the persistSeq number, then
      -- save:g). resetCurrentSaveFile 1725-1735: the same for the loaded game
      -- (none loaded: it returns), its queue (1732-1734) before the first
      -- await since 87eea59f.
      let loaded := decide (s.cur = some g)
      if file && !loaded then s else
      let s0 := if loaded then { s with fs := none, cur := none, loading := none } else s
      let s0 := { s0 with queued := upd s0.queued g true }
      push (retire { s0 with idb := upd s0.idb g none, wiped := upd s0.wiped g (some s0.clock),
                             floor := upd s0.floor g 0 } g) (.resetRest g loaded (gbOf s) file)
  | .tapResume =>
      match s.toast with
      | some (g, a) =>
        let s1 := { s with toast := none }
        if s.cur = some g then push s1 (.tapCheck g a (s.idb g)) else s1   -- 8814-8818
      | none => s
  | .slotSave =>
      match s.cur, s.core with
      | some g, some c => { s with slot := upd s.slot g (some c) }
      | _, _ => s
  | .slotLoad =>
      match s.cur with
      | some g => push s (.slotGet g (s.slot g))
      | none => s
  | .importSave =>
      -- `asked = currentOriginalName`, then `await askConfirm(...)`
      match s.cur with
      | some g => push s (.importAsk g)
      | none => s
  | .slotDelete =>
      -- statesDeleteBtn: `if (!currentOriginalName || !slotHasState[...]) return;`, the keys,
      -- then `await askConfirm(...)`
      match s.cur with
      | some g => if s.slot g = none then s else push s (.slotDel g)
      | none => s
  | .pullStart g =>
      if s.cur = some g ∨ s.loading = some g then s         -- 4417
      else push { s with clock := s.clock + 1 } (.pull g ⟨g, s.clock⟩)
  | .ckpt =>
      -- takeCheckpoint 8320-8338: flush, capture, read the file, the stamp
      -- and the epoch; the pack goes to the worker
      if s.paused then s else
      match s.cur, s.core with
      | some g, some c =>
        let s1 := flushCore s
        let n := s1.snapTs g + 1
        push { s1 with snapTs := upd s1.snapTs g n } (.ckStore g ⟨c, s1.fs⟩ n (s1.epoch g))
      | _, _ => s
  | .hero g gb => push s (.heroGet g gb (s.auto g))          -- resumeSessionFor 8773
  | .moment g gb => push s (.momGet g gb ((s.ckpt g).map (fun a => .mom a (s.idb g) (s.old g))))
  | .refuse i =>
      match s.pend[i]? with
      | some (.momRestore g gb _ v prev r) =>
        undoKeep (bootOn { s with pend := s.pend.eraseIdx i } g gb v) g prev r
      | _ => s
  | .keepOther g put =>
      if put then { s with old := upd s.old g (some ⟨⟨g, s.clock⟩, s.clock⟩), clock := s.clock + 1 }
      else { s with old := upd s.old g none }
  | .driveFlush g =>                                        -- runExclusive: not mid-pull
      if s.pend.any Pending.isPull then s else { s with queued := upd s.queued g false }

inductive Reachable : St → Prop
  | init : Reachable init
  | step {s : St} (e : Ev) : Reachable s → Reachable (step s e)

def run (s : St) : List Ev → St
  | [] => s
  | e :: es => run (step s e) es

theorem run_reachable (s : St) (es : List Ev) (h : Reachable s) :
    Reachable (run s es) := by
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih _ (Reachable.step e h)
/-! ## Properties -/

/-- `save:<g>` only ever holds bytes produced by game `g`'s cart. -/
def Prov (s : St) : Prop := ∀ g b, s.idb g = some b → b.game = g

/-- After the user deletes `save:<g>`, only saves produced after the delete
    may appear under it. -/
def NoResurrect (s : St) : Prop :=
  ∀ g b t, s.idb g = some b → s.wiped g = some t → t ≤ b.ver

/-- The version of `g`'s save in a slot (0 = none, or another game's bytes). -/
def verOf (g : Nat) : Option Bytes → Nat
  | some b => if b.game = g then b.ver else 0
  | none => 0

/-- The newest save `g` has written (to `rom.sav` or `save:<g>`) is still
    held: in `save:<g>`, or in `rom.sav` while `g` is loaded (the next
    persist carries it over). -/
def Durable (s : St) (g : Nat) : Prop :=
  s.floor g ≤ verOf g (s.idb g) ∨ (s.cur = some g ∧ s.floor g ≤ verOf g s.fs)

/-! ## Provenance, under every interleaving

What it rests on: (1) loadRom fetches the incoming save before it switches
anything, and then, in the one synchronous segment that switches the names and
runs initFromEmscripten, replaces `rom.sav` by exactly that save (unlinking it
when there is none); (2) initFromEmscripten no longer `mbc_save`s the outgoing
GB core into the file; (3) unloadGame re-checks after its awaits that the game
it is closing is still the loaded one, and detaches, flushes and unlinks in one
segment; (4) Reset detaches before its deletes. -/

def WF (c : Core) : Prop := ∀ r, c.ram = some r → r.game = c.game

def POK : Pending → Prop
  | .persist g b _ _ => b.game = g
  | .autoPut _ a _ _ _ _ => WF a.core
  | .evictCk g b _ _ => b.game = g
  | .evict g b _ _ => b.game = g
  | .loadRestore g _ v _ => ∀ b, v = some b → b.game = g
  | .offerGet _ a => ∀ a', a = some a' → WF a'.core
  | .offerCheck _ a _ => WF a.core
  | .tapCheck _ a _ => WF a.core
  | .slotGet _ v => ∀ c, v = some c → WF c
  | .pull g b => b.game = g
  | .ckStore _ a _ _ => WF a.core
  | .ckPut _ a _ _ => WF a.core
  | .ckAdd _ a _ => WF a.core
  | .heroGet _ _ a => ∀ a', a = some a' → WF a'.core
  | .momGet _ _ m => ∀ x, m = some x → WF x.snap.core
  | .momRestore g _ a v prev r => WF a.core ∧ (∀ b, v = some b → b.game = g) ∧
      (∀ k, prev = some k → k.data.game = g) ∧ (∀ k, r = some k → k.data.game = g)
  | .momFinish g prev _ => ∀ k, prev = some k → k.data.game = g
  | _ => True

structure FInv (s : St) : Prop where
  idb   : ∀ g b, s.idb g = some b → b.game = g
  fs    : ∀ b, s.fs = some b → ∃ c, s.core = some c ∧ c.game = b.game
  cur   : ∀ g, s.cur = some g → ∃ c, s.core = some c ∧ c.game = g
  core  : ∀ c, s.core = some c → WF c
  auto  : ∀ g a, s.auto g = some a → WF a.core
  slot  : ∀ g c, s.slot g = some c → WF c
  toast : ∀ g a, s.toast = some (g, a) → WF a.core
  pend  : ∀ p ∈ s.pend, POK p
  ckpt  : ∀ g a, s.ckpt g = some a → WF a.core
  boot  : ∀ g x, s.boot g = some x → WF x.snap.core
  old   : ∀ g k, s.old g = some k → k.data.game = g

theorem finv_congr {s s' : St} (h : FInv s) (h1 : s'.idb = s.idb) (h2 : s'.fs = s.fs)
    (h3 : s'.cur = s.cur) (h4 : s'.core = s.core) (h5 : s'.auto = s.auto)
    (h6 : s'.slot = s.slot) (h7 : s'.toast = s.toast) (h8 : s'.pend = s.pend)
    (h9 : s'.ckpt = s.ckpt) (h10 : s'.boot = s.boot) (h11 : s'.old = s.old) : FInv s' := by
  constructor
  · rw [h1]; exact h.idb
  · rw [h2, h4]; exact h.fs
  · rw [h3, h4]; exact h.cur
  · rw [h4]; exact h.core
  · rw [h5]; exact h.auto
  · rw [h6]; exact h.slot
  · rw [h7]; exact h.toast
  · rw [h8]; exact h.pend
  · rw [h9]; exact h.ckpt
  · rw [h10]; exact h.boot
  · rw [h11]; exact h.old

theorem finv_init : FInv init := by
  constructor <;> simp [init]

theorem push_inv {s : St} {p : Pending} (h : FInv s) (hp : POK p) : FInv (push s p) := by
  constructor
  · exact h.idb
  · exact h.fs
  · exact h.cur
  · exact h.core
  · exact h.auto
  · exact h.slot
  · exact h.toast
  · intro q hq
    simp only [push, List.mem_append, List.mem_singleton] at hq
    rcases hq with hq | rfl
    · exact h.pend q hq
    · exact hp
  · exact h.ckpt
  · exact h.boot
  · exact h.old

theorem raise_inv {s : St} (b : Bytes) (h : FInv s) : FInv (raise s b) :=
  finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl

theorem fs_of_cur {s : St} (h : FInv s) {g : Nat} (hc : s.cur = some g) :
    ∀ b, s.fs = some b → b.game = g := by
  intro b hb
  obtain ⟨c, hc1, hc2⟩ := h.fs b hb
  obtain ⟨c', hc1', hc2'⟩ := h.cur g hc
  rw [hc1] at hc1'
  cases hc1'
  omega

/-- Detached: no name, the FS .sav unlinked, paused (unloadGame). -/
theorem finv_detach {s : St} (h : FInv s) :
    FInv { s with cur := none, fs := none, paused := true } := by
  constructor
  · exact h.idb
  · intro b hb; simp at hb
  · intro g' hg'; simp at hg'
  · exact h.core
  · exact h.auto
  · exact h.slot
  · exact h.toast
  · exact h.pend
  · exact h.ckpt
  · exact h.boot
  · exact h.old

/-- The FS .sav unlinked and the game paused (unloadGame, detachLoadedGame). -/
theorem finv_unlink {s : St} (h : FInv s) : FInv { s with fs := none, paused := true } := by
  constructor
  · exact h.idb
  · intro b hb; simp at hb
  · exact h.cur
  · exact h.core
  · exact h.auto
  · exact h.slot
  · exact h.toast
  · exact h.pend
  · exact h.ckpt
  · exact h.boot
  · exact h.old

/-- The flush touches `rom.sav`, the core's dirty flag and the ghost floor only. -/
theorem flushCore_eq (s : St) :
    ∃ f c fl, flushCore s = { s with fs := f, core := c, floor := fl } := by
  unfold flushCore
  split
  · split
    · split
      · exact ⟨_, _, _, rfl⟩
      · exact ⟨s.fs, s.core, s.floor, rfl⟩
    · exact ⟨s.fs, s.core, s.floor, rfl⟩
  · exact ⟨s.fs, s.core, s.floor, rfl⟩

theorem flushCore_cur (s : St) : (flushCore s).cur = s.cur := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s; rw [e]

theorem flushCore_inv {s : St} (h : FInv s) : FInv (flushCore s) := by
  unfold flushCore
  split
  · rename_i g c _ hc
    split
    · split
      · rename_i r hr
        apply raise_inv
        have hw : r.game = c.game := h.core c hc r hr
        constructor
        · exact h.idb
        · intro b hb; simp only [Option.some.injEq] at hb; subst hb
          exact ⟨_, rfl, hw.symm⟩
        · intro g' hg'
          obtain ⟨c', hc', hg⟩ := h.cur g' hg'
          rw [hc] at hc'; cases hc'
          exact ⟨_, rfl, hg⟩
        · intro c' hc'; simp only [Option.some.injEq] at hc'; subst hc'
          exact h.core c hc
        · exact h.auto
        · exact h.slot
        · exact h.toast
        · exact h.pend
        · exact h.ckpt
        · exact h.boot
        · exact h.old
      · exact h
    · exact h
  · exact h

/-- The record prepareMoment keeps is the game's own battery. -/
theorem replaces_game {a : Snap} {v : Option Bytes} {t g : Nat} (hv : ∀ b, v = some b → b.game = g) :
    ∀ k, replaces a v t = some k → k.data.game = g := by
  intro k hk
  unfold replaces at hk
  split at hk
  · split at hk
    · cases hk
    · cases hk; exact hv _ rfl
  · cases hk

theorem prepare_inv {s : St} (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes)
    (kept : Option Kept) (h : FInv s) (ha : WF a.core) : FInv (prepare s g gb a sig kept) := by
  unfold prepare
  have h' : FInv (if s.cur = some g then flushCore s else s) := by
    split
    · exact flushCore_inv h
    · exact h
  generalize (if s.cur = some g then flushCore s else s) = s at h' ⊢
  dsimp only
  split
  · have hr := replaces_game (a := a) (t := s.clock) (h'.idb g)
    refine push_inv (p := .momRestore g gb a (s.idb g) (s.old g) (replaces a (s.idb g) s.clock)) ?_
      ⟨ha, h'.idb g, h'.old g, hr⟩
    refine ⟨h'.idb, h'.fs, h'.cur, h'.core, h'.auto, h'.slot, h'.toast, h'.pend, h'.ckpt, h'.boot, ?_⟩
    intro g' k hk
    split at hk
    · exact h'.old g' k hk
    · simp only [upd_apply] at hk
      split at hk
      · rename_i hgg; rw [hgg]; exact hr k hk
      · exact h'.old g' k hk
  · exact finv_congr h' rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl

theorem l3_inv {s : St} (g : Nat) (gb : Bool) (h : FInv s) : FInv (l3 s g gb) := by
  unfold l3
  split
  · rename_i a sig kept hb
    exact prepare_inv g gb a sig kept h (h.boot g _ hb)
  · exact push_inv (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) (fun b hb => h.idb g b hb)

theorem finish_inv {s : St} (k : After) (h : FInv s) : FInv (finish s k) := by
  cases k with
  | none => exact h
  | load g gb => exact l3_inv g gb h

theorem persistCall_inv {s : St} (g : Nat) (ok : Bool) (k : After) (h : FInv s)
    (hfs : ∀ b, s.fs = some b → b.game = g) : FInv (persistCall s g ok k) := by
  unfold persistCall
  have key : FInv (if s.cur = some g then flushCore s else s) ∧
      ∀ b, (if s.cur = some g then flushCore s else s).fs = some b → b.game = g := by
    split
    · rename_i hc
      have h1 := flushCore_inv h
      exact ⟨h1, fs_of_cur h1 (by rw [flushCore_cur]; exact hc)⟩
    · exact ⟨h, hfs⟩
  generalize (if s.cur = some g then flushCore s else s) = s at key ⊢
  obtain ⟨h, hfs⟩ := key
  dsimp only
  split
  · exact finish_inv k h
  · rename_i b hb
    have hbg := hfs b hb
    split
    · exact finish_inv k h
    · split
      · refine push_inv ?_ (show POK (.persist g b k _) from hbg)
        apply raise_inv
        constructor
        · intro g' b' hb'
          simp only [upd_apply] at hb'
          split at hb'
          · rename_i hgg; cases hb'; rw [hgg]; exact hbg
          · exact h.idb g' b' hb'
        · exact h.fs
        · exact h.cur
        · exact h.core
        · exact h.auto
        · exact h.slot
        · exact h.toast
        · exact h.pend
        · exact h.ckpt
        · exact h.boot
        · exact h.old
      · exact push_inv (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) hbg

/-- A session put of game `g`'s state under `stateauto:<g>`. -/
theorem sessPut_inv {s : St} (g : Nat) (a : Snap) (n e : Nat) (h : FInv s) (ha : WF a.core) :
    FInv (sessPut s g a n e) := by
  constructor
  · exact h.idb
  · exact h.fs
  · exact h.cur
  · exact h.core
  · intro g' a' ha'
    simp only [sessPut, upd_apply] at ha'
    split at ha'
    · cases ha'; exact ha
    · exact h.auto g' a' ha'
  · exact h.slot
  · exact h.toast
  · exact h.pend
  · exact h.ckpt
  · exact h.boot
  · exact h.old

theorem sessDone_inv {s : St} (w : Wait) (h : FInv s) : FInv (sessDone s w) := by
  unfold sessDone
  split
  · exact h
  · exact push_inv h trivial
  · exact push_inv h trivial

theorem autoSnap_inv {s : St} (w : Wait) (h : FInv s) : FInv (autoSnap s w) := by
  unfold autoSnap
  split
  · rename_i g c _ hc
    exact push_inv (finv_congr (flushCore_inv h) rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) (h.core c hc)
  · exact sessDone_inv w h

theorem sessFailed_inv {s : St} (w : Wait) (h : FInv s) : FInv (sessFailed s w) := by
  unfold sessFailed
  split
  · exact h
  · exact autoSnap_inv _ h
  · exact push_inv h trivial

theorem launchCall_inv {s : St} (g : Nat) (gb : Bool) (r : Option Boot) (h : FInv s)
    (hr : ∀ x, r = some x → WF x.snap.core) : FInv (launchCall s g gb r) := by
  have h' : FInv { s with loading := none, boot := upd s.boot g r } := by
    constructor
    · exact h.idb
    · exact h.fs
    · exact h.cur
    · exact h.core
    · exact h.auto
    · exact h.slot
    · exact h.toast
    · exact h.pend
    · exact h.ckpt
    · intro g' x hx
      simp only [upd_apply] at hx
      split at hx
      · exact hr x hx
      · exact h.boot g' x hx
    · exact h.old
  unfold launchCall
  dsimp only
  split
  · exact autoSnap_inv _ h'
  · exact l3_inv g gb h'

theorem offerStart_inv {s : St} (h : FInv s) : FInv (offerStart s) := by
  unfold offerStart
  split
  · rename_i n _
    exact push_inv h (fun a' ha => h.auto n a' ha)
  · exact h

theorem applyState_inv {s : St} (sc : Core) (h : FInv s) (hsc : WF sc) :
    FInv (applyState s sc) := by
  unfold applyState
  split
  · rename_i c hc
    split
    · rename_i hg
      constructor
      · exact h.idb
      · intro b hb
        obtain ⟨c', hc', hg'⟩ := h.fs b hb
        rw [hc] at hc'; cases hc'
        exact ⟨_, rfl, by simp; omega⟩
      · intro g' hg2
        obtain ⟨c', hc', hg'⟩ := h.cur g' hg2
        rw [hc] at hc'; cases hc'
        exact ⟨_, rfl, by simp; omega⟩
      · intro c' hc'
        simp only [Option.some.injEq] at hc'
        subst hc'
        intro r hr
        exact hsc r hr
      · exact h.auto
      · exact h.slot
      · exact h.toast
      · exact h.pend
      · exact h.ckpt
      · exact h.boot
      · exact h.old
    · exact h
  · exact h

theorem restamp_wf (t : Nat) (sc : Core) (h : WF sc) : WF (restamp t sc) := by
  intro r hr
  simp only [restamp, Option.map_eq_some_iff] at hr
  obtain ⟨r0, h0, rfl⟩ := hr
  exact h r0 h0

theorem bootOn_inv {s : St} (g : Nat) (gb : Bool) (v : Option Bytes) (h : FInv s)
    (hv : ∀ b, v = some b → b.game = g) : FInv (bootOn s g gb v) := by
  unfold bootOn
  constructor
  · exact h.idb
  · intro b hb
    exact ⟨_, rfl, (hv b hb).symm⟩
  · intro g' hg
    simp only [Option.some.injEq] at hg
    exact ⟨_, rfl, hg⟩
  · intro c hc
    simp only [Option.some.injEq] at hc
    subst hc
    intro r hr
    exact hv r hr
  · exact h.auto
  · exact h.slot
  · exact h.toast
  · exact h.pend
  · exact h.ckpt
  · exact h.boot
  · exact h.old

theorem l4_inv {s : St} (g : Nat) (gb : Bool) (v : Option Bytes) (h : FInv s)
    (hv : ∀ b, v = some b → b.game = g) : FInv (l4 s g gb v) := by
  have h1 := bootOn_inv g gb v h hv
  simp only [l4]
  split
  · rename_i a hb
    split
    · exact applyState_inv _ (finv_congr h1 rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) (h1.boot g _ hb)
    · exact h1
  · exact offerStart_inv h1

theorem undoKeep_inv {s : St} (g : Nat) (prev r : Option Kept) (h : FInv s)
    (hp : ∀ k, prev = some k → k.data.game = g) : FInv (undoKeep s g prev r) := by
  unfold undoKeep
  split
  · exact push_inv h hp
  · exact h

theorem mem_eraseIdx_or {α : Type} {l : List α} {i : Nat} {p q : α}
    (hi : l[i]? = some p) (hq : q ∈ l) : q ∈ l.eraseIdx i ∨ q = p := by
  obtain ⟨j, hj⟩ := List.mem_iff_getElem?.mp hq
  by_cases hji : j = i
  · subst hji; rw [hi] at hj; cases hj; exact Or.inr rfl
  · exact Or.inl (List.mem_eraseIdx_iff_getElem?.mpr ⟨j, hji, hj⟩)

/-- A put of game `g`'s own bytes under `save:<g>`. -/
theorem finv_put {s : St} (h : FInv s) (g : Nat) (b : Bytes) (hb : b.game = g)
    (w : List (Nat × Bytes)) : FInv { s with idb := upd s.idb g (some b), writes := w } := by
  constructor
  · intro g' b' hb'
    simp only [upd_apply] at hb'
    split at hb'
    · rename_i hgg; cases hb'; rw [hgg]; exact hb
    · exact h.idb g' b' hb'
  · exact h.fs
  · exact h.cur
  · exact h.core
  · exact h.auto
  · exact h.slot
  · exact h.toast
  · exact h.pend
  · exact h.ckpt
  · exact h.boot
  · exact h.old

/-- The slots (or not), the session and the checkpoints of `g` deleted. -/
theorem finv_drop {s : St} (h : FInv s) (g : Nat) (sl : Nat → Option Core)
    (hsl : ∀ g c, sl g = some c → WF c) (ep : Nat → Nat) (q : Nat → Bool) (d : List Nat) :
    FInv { s with slot := sl, auto := upd s.auto g none, epoch := ep,
                  ckpt := upd s.ckpt g none, queued := q, deletes := d } := by
  constructor
  · exact h.idb
  · exact h.fs
  · exact h.cur
  · exact h.core
  · intro g' a ha
    simp only [upd_apply] at ha
    split at ha
    · cases ha
    · exact h.auto g' a ha
  · exact hsl
  · exact h.toast
  · exact h.pend
  · intro g' a ha
    simp only [upd_apply] at ha
    split at ha
    · cases ha
    · exact h.ckpt g' a ha
  · exact h.boot
  · exact h.old

theorem ckSession_inv {s : St} (g : Nat) (a : Snap) (n e : Nat) (ok : Bool) (h : FInv s)
    (ha : WF a.core) : FInv (ckSession s g a n e ok) := by
  unfold ckSession
  split
  · exact push_inv (sessPut_inv g a n e h ha) ha
  · exact push_inv h ha

theorem importTail_inv {s : St} (asked : Nat) (h : FInv s) : FInv (importTail s asked) := by
  unfold importTail
  split
  · rename_i g c hg hc
    split
    · rename_i hga
      subst hga
      refine push_inv (p := .importPut g c.gb) ?_ trivial
      apply raise_inv
      simp only [retire]
      constructor
      · intro g' b' hb'
        simp only [upd_apply] at hb'
        split at hb'
        · rename_i hgg; cases hb'; exact hgg.symm
        · exact h.idb g' b' hb'
      · intro b hb; simp at hb
      · intro g' hg'; simp at hg'
      · exact h.core
      · exact h.auto
      · exact h.slot
      · exact h.toast
      · exact h.pend
      · exact h.ckpt
      · exact h.boot
      · exact h.old
    · exact h
  · exact h

theorem resumeP_inv {s : St} (p : Pending) (ok : Bool) (h : FInv s) (hp : POK p) :
    FInv (resumeP s p ok) := by
  cases p with
  | importAsk g =>
    simp only [resumeP]
    split
    · exact importTail_inv g h
    · exact h
  | slotDel g =>
    simp only [resumeP]
    split
    · refine ⟨h.idb, h.fs, h.cur, h.core, h.auto, ?_, h.toast, h.pend, h.ckpt, h.boot, h.old⟩
      intro g' c hc
      simp only [upd_apply] at hc
      split at hc
      · cases hc
      · exact h.slot g' c hc
    · exact h
  | persist g b k t =>
    simp only [resumeP]
    repeat' split
    all_goals exact finish_inv k (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl)
  | autoPut g a n e d w =>
    simp only [resumeP]
    split
    · split
      · exact sessDone_inv w (sessPut_inv g a n e h hp)
      · exact sessFailed_inv w h
    · exact sessDone_inv w h
  | askLeave o =>
    simp only [resumeP]
    split
    · exact sessDone_inv _ h
    · exact h
  | evictCk g b k t =>
    simp only [resumeP]
    split
    · split
      · exact finish_inv k h
      exact push_inv (raise_inv b (finv_put h g b hp _)) (show POK (.persist g b k t) from hp)
    · exact push_inv h (show POK (.evict g b k t) from hp)
  | evict g b k t =>
    simp only [resumeP]
    split
    · split
      · exact finish_inv k h
      exact push_inv (raise_inv b (finv_put h g b hp _)) (show POK (.persist g b k t) from hp)
    · split
      · exact finish_inv k h
      · exact finish_inv k (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl)
  | loadPre g gb =>
    simp only [resumeP]
    split
    · rename_i a ha
      exact persistCall_inv a ok _ h (fs_of_cur h ha)
    · exact h
  | loadRestore g gb v q =>
    simp only [resumeP]
    split
    · exact l4_inv g gb v h hp
    · exact push_inv h (show POK (.loadRestore g gb (s.idb g) (s.seq g)) from fun b hb => h.idb g b hb)
  | offerGet g a =>
    simp only [resumeP]
    split
    · rename_i a'
      split
      · exact push_inv h (hp a' rfl)
      · exact h
    · exact h
  | offerCheck g a v =>
    simp only [resumeP]
    split
    · constructor
      · exact h.idb
      · exact h.fs
      · exact h.cur
      · exact h.core
      · exact h.auto
      · exact h.slot
      · intro g' a' ht
        simp only [Option.some.injEq, Prod.mk.injEq] at ht
        obtain ⟨_, rfl⟩ := ht
        exact hp
      · exact h.pend
      · exact h.ckpt
      · exact h.boot
      · exact h.old
    · exact h
  | tapCheck g a v =>
    simp only [resumeP]
    split
    · have h1 := flushCore_inv h
      split
      · exact applyState_inv _ (finv_congr h1 rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) hp
      · exact h1
    · exact h
  | unloadPre g flush thenDelete =>
    simp only [resumeP]
    split
    · exact h
    · rename_i hne
      have hc : s.cur = some g := by
        simpa using hne
      have hfs := fs_of_cur h hc
      split
      · exact finv_detach (persistCall_inv g ok _ h hfs)
      · have h2 := finv_detach h
        split
        · exact push_inv (p := .delSaves g)
            (finv_congr h2 rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) trivial
        · exact h2
  | delSaves g =>
    simp only [resumeP, retire]
    refine push_inv (p := .delRest g) ?_ trivial
    constructor
    · intro g' b' hb'
      simp only [upd_apply] at hb'
      split at hb'
      · cases hb'
      · exact h.idb g' b' hb'
    · exact h.fs
    · exact h.cur
    · exact h.core
    · exact h.auto
    · exact h.slot
    · exact h.toast
    · exact h.pend
    · exact h.ckpt
    · exact h.boot
    · exact h.old
  | delRest g =>
    simp only [resumeP]
    refine finv_drop h g _ (fun g' c hc => ?_) _ _ _
    simp only [upd_apply] at hc
    split at hc
    · cases hc
    · exact h.slot g' c hc
  | resetRest g loaded gb file =>
    simp only [resumeP]
    have h1 := finv_drop h g (if file then s.slot else upd s.slot g none)
      (fun g' c hc => by
        split at hc
        · exact h.slot g' c hc
        · simp only [upd_apply] at hc
          split at hc
          · cases hc
          · exact h.slot g' c hc)
      (upd s.epoch g (s.epoch g + 1)) s.queued
      (s.deletes ++ [g])
    split
    · exact launchCall_inv g gb none h1 (fun _ hr => by cases hr)
    · exact h1
  | slotGet g v =>
    simp only [resumeP]
    split
    · rename_i sc
      exact applyState_inv _ (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl)
        (restamp_wf _ _ (hp sc rfl))
    · exact h
  | importPut g gb =>
    exact launchCall_inv _ _ none h (fun _ hr => by cases hr)
  | pull g b =>
    simp only [resumeP]
    split
    · exact h
    exact raise_inv b (finv_put h g b hp _)
  | ckStore g a n e =>
    simp only [resumeP]
    split
    · split
      · have hfs : ∀ b, s.fs = some b → b.game = g := by
          intro b hb
          rename_i hn
          simp only [ckNeeds, Bool.and_eq_true, decide_eq_true_eq] at hn
          exact fs_of_cur h hn.1 b hb
        exact push_inv (persistCall_inv g ok .none h hfs) (show POK (.ckPut g a n e) from hp)
      · exact push_inv h (show POK (.ckPut g a n e) from hp)
    · exact h
  | ckPut g a n e =>
    simp only [resumeP]
    split
    · exact ckSession_inv g a n e ok h hp
    · exact h
  | ckAdd g a e =>
    simp only [resumeP]
    split
    · constructor
      · exact h.idb
      · exact h.fs
      · exact h.cur
      · exact h.core
      · exact h.auto
      · exact h.slot
      · exact h.toast
      · exact h.pend
      · intro g' a' ha'
        simp only [upd_apply] at ha'
        split at ha'
        · cases ha'; exact hp
        · exact h.ckpt g' a' ha'
      · exact h.boot
      · exact h.old
    · exact h
  | heroGet g gb a =>
    simp only [resumeP]
    apply launchCall_inv g gb _ h
    intro x hr
    split at hr
    · cases a with
      | none => cases hr
      | some a0 =>
        simp only [Option.map_some, Option.some.injEq] at hr
        subst hr
        exact hp a0 rfl
    · cases hr
  | momGet g gb m =>
    cases m with
    | none => exact h
    | some x0 =>
      simp only [resumeP]
      apply launchCall_inv g gb _ h
      intro x hr
      simp only [Option.some.injEq] at hr
      subst hr
      exact hp x0 rfl
  | momRestore g gb a v prev r =>
    obtain ⟨ha, hv, hprev, _⟩ := hp
    have h1 := bootOn_inv g gb v h hv
    simp only [resumeP]
    split
    · split
      · exact applyState_inv _ (finv_congr h1 rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) (restamp_wf _ _ ha)
      · exact undoKeep_inv g prev r h1 hprev
    · exact undoKeep_inv g prev r h hprev
  | momFinish g prev r =>
    simp only [resumeP]
    split
    · refine ⟨h.idb, h.fs, h.cur, h.core, h.auto, h.slot, h.toast, h.pend, h.ckpt, h.boot, ?_⟩
      intro g' k hk
      simp only [upd_apply] at hk
      split at hk
      · rename_i hgg; rw [hgg]; exact hp k hk
      · exact h.old g' k hk
    · exact h

theorem step_inv {s : St} (e : Ev) (h : FInv s) : FInv (step s e) := by
  cases e with
  | play =>
    simp only [step]
    split
    · exact h
    · split
      · rename_i c hc
        constructor
        · exact h.idb
        · intro b hb
          obtain ⟨c', hc', hg'⟩ := h.fs b hb
          rw [hc] at hc'; cases hc'
          exact ⟨_, rfl, hg'⟩
        · intro g hg
          obtain ⟨c', hc', hg'⟩ := h.cur g hg
          rw [hc] at hc'; cases hc'
          exact ⟨_, rfl, hg'⟩
        · intro c' hc'
          simp only [Option.some.injEq] at hc'
          subst hc'
          intro r hr
          simp only [Option.some.injEq] at hr
          subst hr
          rfl
        · exact h.auto
        · exact h.slot
        · exact h.toast
        · exact h.pend
        · exact h.ckpt
        · exact h.boot
        · exact h.old
      · exact h
  | frame =>
    simp only [step]
    split
    · exact h
    · split
      · rename_i c hc
        split
        · split
          · rename_i r hr
            apply raise_inv
            have hw := h.core c hc r hr
            constructor
            · exact h.idb
            · intro b hb
              simp only [Option.some.injEq] at hb
              subst hb
              exact ⟨_, rfl, hw.symm⟩
            · intro g hg
              obtain ⟨c', hc', hg'⟩ := h.cur g hg
              rw [hc] at hc'; cases hc'
              exact ⟨_, rfl, hg'⟩
            · intro c' hc'
              simp only [Option.some.injEq] at hc'
              subst hc'
              exact h.core c hc
            · exact h.auto
            · exact h.slot
            · exact h.toast
            · exact h.pend
            · exact h.ckpt
            · exact h.boot
            · exact h.old
          · exact h
        · exact h
      · exact h
  | pause => exact finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl
  | unpause =>
    simp only [step]
    split
    · exact finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl
    · exact h
  | tick ok =>
    simp only [step]
    split
    · rename_i g hg
      exact persistCall_inv g ok _ h (fs_of_cur h hg)
    · exact h
  | hide => exact autoSnap_inv _ h
  | launch g gb => exact launchCall_inv g gb none h (fun _ hr => by cases hr)
  | resume i ok =>
    simp only [step]
    split
    · rename_i p hp
      apply resumeP_inv p ok _ (h.pend p (List.mem_of_getElem? hp))
      constructor
      · exact h.idb
      · exact h.fs
      · exact h.cur
      · exact h.core
      · exact h.auto
      · exact h.slot
      · exact h.toast
      · intro q hq
        exact h.pend q (List.mem_of_mem_eraseIdx hq)
      · exact h.ckpt
      · exact h.boot
      · exact h.old
    · exact h
  | close =>
    simp only [step]
    split
    · exact autoSnap_inv _ (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl)
    · exact h
  | delete g =>
    simp only [step]
    split
    · exact push_inv (p := .unloadPre g false true) (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) trivial
    · exact push_inv (p := .delSaves g) (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) trivial
  | reset g file =>
    simp only [step]
    have h0 : FInv (if decide (s.cur = some g) = true then { s with fs := none, cur := none, loading := none }
                    else s) := by
      split
      · constructor
        · exact h.idb
        · intro b hb; simp at hb
        · intro g' hg'; simp at hg'
        · exact h.core
        · exact h.auto
        · exact h.slot
        · exact h.toast
        · exact h.pend
        · exact h.ckpt
        · exact h.boot
        · exact h.old
      · exact h
    split
    · exact h
    generalize (if decide (s.cur = some g) = true then { s with fs := none, cur := none, loading := none }
                else s) = s0 at h0 ⊢
    have h1 : FInv { s0 with queued := upd s0.queued g true } :=
      finv_congr h0 rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl
    refine push_inv ?_ trivial
    simp only [retire]
    constructor
    · intro g' b' hb'
      simp only [upd_apply] at hb'
      split at hb'
      · cases hb'
      · exact h1.idb g' b' hb'
    · exact h1.fs
    · exact h1.cur
    · exact h1.core
    · exact h1.auto
    · exact h1.slot
    · exact h1.toast
    · exact h1.pend
    · exact h1.ckpt
    · exact h1.boot
    · exact h1.old
  | tapResume =>
    simp only [step]
    split
    · rename_i g a ht
      have ha := h.toast g a ht
      have h1 : FInv { s with toast := none } := by
        constructor
        · exact h.idb
        · exact h.fs
        · exact h.cur
        · exact h.core
        · exact h.auto
        · exact h.slot
        · intro g' a' ht'; simp at ht'
        · exact h.pend
        · exact h.ckpt
        · exact h.boot
        · exact h.old
      split
      · exact push_inv h1 ha
      · exact h1
    · exact h
  | slotSave =>
    simp only [step]
    split
    · rename_i g c _ hc
      constructor
      · exact h.idb
      · exact h.fs
      · exact h.cur
      · exact h.core
      · exact h.auto
      · intro g' c' hc'
        simp only [upd_apply] at hc'
        split at hc'
        · cases hc'; exact h.core c hc
        · exact h.slot g' c' hc'
      · exact h.toast
      · exact h.pend
      · exact h.ckpt
      · exact h.boot
      · exact h.old
    · exact h
  | slotLoad =>
    simp only [step]
    split
    · rename_i g _
      exact push_inv h (fun c hc => h.slot g c hc)
    · exact h
  | importSave =>
    simp only [step]
    split
    · exact push_inv h trivial
    · exact h
  | slotDelete =>
    simp only [step]
    split
    · split
      · exact h
      · exact push_inv h trivial
    · exact h
  | pullStart g =>
    simp only [step]
    split
    · exact h
    · exact push_inv (finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) (show (⟨g, s.clock⟩ : Bytes).game = g from rfl)
  | ckpt =>
    simp only [step]
    split
    · exact h
    · split
      · rename_i g c hg hc
        have h1 := flushCore_inv h
        refine push_inv (finv_congr h1 rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl) ?_
        exact h.core c hc
      · exact h
  | hero g gb => exact push_inv h (fun a ha => h.auto g a ha)
  | moment g gb =>
    refine push_inv h (fun x hx => ?_)
    simp only [Option.map_eq_some_iff] at hx
    obtain ⟨a, ha, rfl⟩ := hx
    exact h.ckpt g a ha
  | refuse i =>
    simp only [step]
    split
    · rename_i g gb a v prev r hp
      obtain ⟨_, hv, hprev, _⟩ := h.pend _ (List.mem_of_getElem? hp)
      refine undoKeep_inv g prev r (bootOn_inv g gb v ?_ hv) hprev
      exact ⟨h.idb, h.fs, h.cur, h.core, h.auto, h.slot, h.toast,
        fun q hq => h.pend q (List.mem_of_mem_eraseIdx hq), h.ckpt, h.boot, h.old⟩
    · exact h
  | keepOther g put =>
    simp only [step]
    split
    · refine ⟨h.idb, h.fs, h.cur, h.core, h.auto, h.slot, h.toast, h.pend, h.ckpt, h.boot, ?_⟩
      intro g' k hk
      simp only [upd_apply] at hk
      split at hk
      · rename_i hgg; cases hk; exact hgg.symm
      · exact h.old g' k hk
    · refine ⟨h.idb, h.fs, h.cur, h.core, h.auto, h.slot, h.toast, h.pend, h.ckpt, h.boot, ?_⟩
      intro g' k hk
      simp only [upd_apply] at hk
      split at hk
      · cases hk
      · exact h.old g' k hk
  | driveFlush g =>
    simp only [step]
    split
    · exact h
    · exact finv_congr h rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl rfl

theorem reachable_inv {s : St} (h : Reachable s) : FInv s := by
  induction h with
  | init => exact finv_init
  | step e _ ih => exact step_inv e ih

/-- `save:<g>` never receives another game's bytes, under every interleaving
    of timers, page events, taps and awaits, the import's dialog included
    (fe41c8ab; at 7d69f19a this held only for an import whose dialog's game
    was still loaded: `regress_import_lands_on_other_game`). -/
theorem provenance {s : St} (h : Reachable s) : Prov s :=
  (reachable_inv h).idb

/-! ## The Resume guard and the upload queue

Both held at dd7ba741f too, and hold under every interleaving. -/

/-- The Resume guard (74a92a845): every applied Resume passed the check that
    its `saveSig` equals the `save:<g>` read after the tap, with `g` still
    loaded at the moment it applied. -/
def ResumeGuard (s : St) : Prop := ∀ x ∈ s.resumes, x.2.1.saveSig = x.2.2

/-- Every save persistSave got into IndexedDB has had `markUpload` for the
    same game with the same bytes, or that call is still in flight (the
    continuation after the put), or by the time the put was done the save had
    been retired (`passed`): deleted, reset or imported over, whose business
    Drive then is. -/
def UploadInv (s : St) : Prop :=
  ∀ x ∈ s.writes, x ∈ s.uploads ∨ (x ∈ s.passed ∧ s.retired x.1 ≠ 0) ∨
    ∃ k t, Pending.persist x.1 x.2 k t ∈ s.pend

structure GInv (s : St) : Prop where
  guard  : ResumeGuard s
  upload : UploadInv s

theorem ginv_congr {s s' : St} (h : GInv s) (h1 : s'.resumes = s.resumes)
    (h2 : s'.writes = s.writes) (h3 : s'.uploads = s.uploads) (h5 : s'.passed = s.passed)
    (h4 : ∀ p ∈ s.pend, p ∈ s'.pend)
    (h6 : ∀ g, s.retired g ≠ 0 → s'.retired g ≠ 0 := by
      first
        | exact fun _ h => h
        | (intro g h; simp only [push, raise, retire, upd_apply]; split
           · exact Nat.succ_ne_zero _
           · exact h)) : GInv s' := by
  constructor
  · unfold ResumeGuard; rw [h1]; exact h.guard
  · intro x hx
    rw [h2] at hx
    rcases h.upload x hx with hu | hu | ⟨k, t, hk⟩
    · exact Or.inl (h3 ▸ hu)
    · exact Or.inr (Or.inl ⟨h5 ▸ hu.1, h6 _ hu.2⟩)
    · exact Or.inr (Or.inr ⟨k, t, h4 _ hk⟩)

theorem ginv_push {s : St} (p : Pending) (h : GInv s) : GInv (push s p) :=
  ginv_congr h rfl rfl rfl rfl (fun q hq => by simp [push, hq])

theorem ginv_write {s : St} (g : Nat) (b : Bytes) (k : After) (t : Nat) (h : GInv s) (s' : St)
    (h1 : s'.resumes = s.resumes) (h2 : s'.writes = s.writes ++ [(g, b)])
    (h3 : s'.uploads = s.uploads) (h5 : s'.passed = s.passed)
    (h4 : s'.pend = s.pend ++ [.persist g b k t]) (h6 : s'.retired = s.retired := by rfl) :
    GInv s' := by
  constructor
  · unfold ResumeGuard; rw [h1]; exact h.guard
  · intro x hx
    rw [h2, List.mem_append, List.mem_singleton] at hx
    rcases hx with hx | rfl
    · rcases h.upload x hx with hu | hu | ⟨k', t', hk⟩
      · exact Or.inl (h3 ▸ hu)
      · exact Or.inr (Or.inl ⟨h5 ▸ hu.1, h6 ▸ hu.2⟩)
      · exact Or.inr (Or.inr ⟨k', t', by rw [h4]; exact List.mem_append_left _ hk⟩)
    · exact Or.inr (Or.inr ⟨k, t, by rw [h4]; simp⟩)

theorem ginv_flushCore {s : St} (h : GInv s) : GInv (flushCore s) := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s
  rw [e]; exact ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)

theorem ginv_prepare {s : St} (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes)
    (kept : Option Kept) (h : GInv s) : GInv (prepare s g gb a sig kept) := by
  unfold prepare
  have h' : GInv (if s.cur = some g then flushCore s else s) := by
    split
    · exact ginv_flushCore h
    · exact h
  generalize (if s.cur = some g then flushCore s else s) = s at h' ⊢
  dsimp only
  split
  · exact ginv_push _ (ginv_congr h' rfl rfl rfl rfl (fun _ hq => hq))
  · exact ginv_congr h' rfl rfl rfl rfl (fun _ hq => hq)

theorem ginv_l3 {s : St} (g : Nat) (gb : Bool) (h : GInv s) : GInv (l3 s g gb) := by
  unfold l3
  split
  · exact ginv_prepare _ _ _ _ _ h
  · exact ginv_push _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))

theorem ginv_finish {s : St} (k : After) (h : GInv s) : GInv (finish s k) := by
  cases k with
  | none => exact h
  | load g gb => exact ginv_l3 g gb h

theorem ginv_persistCall {s : St} (g : Nat) (ok : Bool) (k : After) (h : GInv s) :
    GInv (persistCall s g ok k) := by
  unfold persistCall
  have h' : GInv (if s.cur = some g then flushCore s else s) := by
    split
    · exact ginv_flushCore h
    · exact h
  generalize (if s.cur = some g then flushCore s else s) = s at h' ⊢
  dsimp only
  split
  · exact ginv_finish k h'
  · rename_i b _
    split
    · exact ginv_finish k h'
    · split
      · exact ginv_write g b k _ h' _ rfl rfl rfl rfl rfl
      · exact ginv_push _ (ginv_congr h' rfl rfl rfl rfl (fun _ hq => hq))

theorem ginv_sessDone {s : St} (w : Wait) (h : GInv s) : GInv (sessDone s w) := by
  unfold sessDone
  split
  · exact h
  · exact ginv_push _ h
  · exact ginv_push _ h

theorem ginv_autoSnap {s : St} (w : Wait) (h : GInv s) : GInv (autoSnap s w) := by
  unfold autoSnap
  split
  · exact ginv_push _ (ginv_congr (ginv_flushCore h) rfl rfl rfl rfl (fun _ hq => hq))
  · exact ginv_sessDone w h

theorem ginv_sessFailed {s : St} (w : Wait) (h : GInv s) : GInv (sessFailed s w) := by
  unfold sessFailed
  split
  · exact h
  · exact ginv_autoSnap _ h
  · exact ginv_push _ h

theorem ginv_undoKeep {s : St} (g : Nat) (prev r : Option Kept) (h : GInv s) :
    GInv (undoKeep s g prev r) := by
  unfold undoKeep
  split
  · exact ginv_push _ h
  · exact h

theorem ginv_launchCall {s : St} (g : Nat) (gb : Bool) (r : Option Boot) (h : GInv s) :
    GInv (launchCall s g gb r) := by
  have h' : GInv { s with loading := none, boot := upd s.boot g r } :=
    ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
  unfold launchCall
  dsimp only
  split
  · exact ginv_autoSnap _ h'
  · exact ginv_l3 g gb h'

theorem ginv_offerStart {s : St} (h : GInv s) : GInv (offerStart s) := by
  unfold offerStart
  split
  · exact ginv_push _ h
  · exact h

theorem ginv_applyState {s : St} (sc : Core) (h : GInv s) : GInv (applyState s sc) := by
  unfold applyState
  split
  · split
    · exact ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
    · exact h
  · exact h

theorem ginv_l4 {s : St} (g : Nat) (gb : Bool) (v : Option Bytes) (h : GInv s) :
    GInv (l4 s g gb v) := by
  have h1 : GInv (bootOn s g gb v) := ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
  simp only [l4]
  split
  · split
    · rename_i a _ hsig
      apply ginv_applyState
      constructor
      · intro x hx
        rw [List.mem_append, List.mem_singleton] at hx
        rcases hx with hx | rfl
        · exact h1.guard x hx
        · exact hsig
      · exact h1.upload
    · exact h1
  · exact ginv_offerStart h1

theorem ginv_resumeP {s : St} (p : Pending) (ok : Bool) (s0 : St) (i : Nat)
    (hs : s = { s0 with pend := s0.pend.eraseIdx i }) (hi : s0.pend[i]? = some p)
    (h0 : GInv s0) : GInv (resumeP s p ok) := by
  -- first: s itself, minus the resumed persist
  have hpend : ∀ q ∈ s0.pend, q ∈ s.pend ∨ q = p := by
    intro q hq; rw [hs]; exact mem_eraseIdx_or hi hq
  have hbase : ∀ x ∈ s.writes, x ∈ s.uploads ∨ (x ∈ s.passed ∧ s.retired x.1 ≠ 0) ∨
      (∃ k t, Pending.persist x.1 x.2 k t ∈ s.pend) ∨ (∃ k t, p = .persist x.1 x.2 k t) := by
    intro x hx
    rw [hs] at hx
    rcases h0.upload x hx with hu | hu | ⟨k, t, hk⟩
    · exact Or.inl (by rw [hs]; exact hu)
    · exact Or.inr (Or.inl (by rw [hs]; exact hu))
    · rcases hpend _ hk with hk' | hk'
      · exact Or.inr (Or.inr (Or.inl ⟨k, t, hk'⟩))
      · exact Or.inr (Or.inr (Or.inr ⟨k, t, hk'.symm⟩))
  have hguard : ResumeGuard s := by rw [hs]; exact h0.guard
  -- a continuation that is no persist's leaves s as good as s0
  have hrest : (∀ g b k t, p ≠ .persist g b k t) → GInv s := by
    intro hp
    refine ⟨hguard, fun x hx => ?_⟩
    rcases hbase x hx with hu | hu | hk | ⟨k, t, hk⟩
    · exact Or.inl hu
    · exact Or.inr (Or.inl hu)
    · exact Or.inr (Or.inr hk)
    · exact absurd hk (hp _ _ _ _)
  cases p with
  | persist g b k t =>
    simp only [resumeP]
    have hmark : ∀ s' : St, s'.writes = s.writes → s'.uploads = s.uploads ++ [(g, b)] →
        s'.passed = s.passed → s'.retired = s.retired → s'.pend = s.pend →
        s'.resumes = s.resumes → GInv s' := by
      intro s' h1 h2 h3 h4 h5 h6
      refine ⟨by unfold ResumeGuard; rw [h6]; exact hguard, fun x hx => ?_⟩
      rw [h1] at hx; rw [h2, h3, h4, h5]
      rcases hbase x hx with hu | hu | hk | ⟨k', t', hk'⟩
      · exact Or.inl (List.mem_append_left _ hu)
      · exact Or.inr (Or.inl hu)
      · exact Or.inr (Or.inr hk)
      · cases hk'; exact Or.inl (by simp)
    split
    · split
      · rename_i ht
        apply ginv_finish
        refine ⟨hguard, fun x hx => ?_⟩
        rcases hbase x hx with hu | hu | hk | ⟨k', t', hk'⟩
        · exact Or.inl hu
        · exact Or.inr (Or.inl ⟨List.mem_append_left _ hu.1, hu.2⟩)
        · exact Or.inr (Or.inr hk)
        · cases hk'; exact Or.inr (Or.inl ⟨by simp, Nat.ne_of_gt (Nat.lt_of_le_of_lt (Nat.zero_le _) ht)⟩)
      · exact ginv_finish k (hmark _ rfl rfl rfl rfl rfl rfl)
    · exact ginv_finish k (hmark _ rfl rfl rfl rfl rfl rfl)
  | tapCheck g a v =>
    have h : GInv s := hrest (fun _ _ _ _ => by simp)
    simp only [resumeP]
    split
    · rename_i hc
      have h1 := ginv_flushCore h
      split
      · apply ginv_applyState
        constructor
        · intro x hx
          rw [List.mem_append, List.mem_singleton] at hx
          rcases hx with hx | rfl
          · exact h1.guard x hx
          · exact hc.1
        · exact h1.upload
      · exact h1
    · exact h
  | unloadPre g flush thenDelete =>
    have h : GInv s := hrest (fun _ _ _ _ => by simp)
    simp only [resumeP]
    split
    · exact h
    · split
      · exact ginv_congr (s := persistCall s g ok .none) (ginv_persistCall g ok .none h)
          rfl rfl rfl rfl (fun _ hq => hq)
      · split
        · exact ginv_push _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
        · exact ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
  | momRestore g gb a v prev r =>
    have h : GInv s := hrest (fun _ _ _ _ => by simp)
    have h1 : GInv (bootOn s g gb v) := ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
    simp only [resumeP]
    split
    · split
      · exact ginv_applyState _ (ginv_congr h1 rfl rfl rfl rfl (fun _ hq => hq))
      · exact ginv_undoKeep g prev r h1
    · exact ginv_undoKeep g prev r h
  | autoPut g a n e d w =>
    have h : GInv s := hrest (fun _ _ _ _ => by simp)
    simp only [resumeP]
    split
    · split
      · exact ginv_sessDone w (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      · exact ginv_sessFailed w h
    · exact ginv_sessDone w h
  | ckPut g a n e =>
    have h : GInv s := hrest (fun _ _ _ _ => by simp)
    simp only [resumeP]
    split
    · unfold ckSession
      split
      · exact ginv_push _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      · exact ginv_push _ h
    · exact h
  | _ =>
    have h : GInv s := hrest (fun _ _ _ _ => by simp)
    simp only [resumeP]
    repeat' first
      | exact ginv_finish _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | exact ginv_persistCall _ ok _ h
      | exact ginv_persistCall _ ok _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | exact ginv_l4 _ _ _ h
      | exact ginv_sessDone _ h
      | exact ginv_push _ h
      | exact h
      | exact ginv_launchCall _ _ _ h
      | exact ginv_push _ (ginv_persistCall _ ok _ h)
      | exact ginv_applyState _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | exact ginv_write _ _ _ _ h _ rfl rfl rfl rfl rfl
      | exact ginv_push _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | exact ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
      | exact ginv_launchCall _ _ _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | simp only [importTail]
      | split

theorem ginv_init : GInv init := by
  constructor
  · intro x hx; simp [init] at hx
  · intro x hx; simp [init] at hx

theorem ginv_step {s : St} (e : Ev) (h : GInv s) : GInv (step s e) := by
  cases e with
  | resume i ok =>
    simp only [step]
    split
    · rename_i p hp
      exact ginv_resumeP p ok s i rfl hp h
    · exact h
  | tick ok =>
    simp only [step]
    split
    · exact ginv_persistCall _ ok _ h
    · exact h
  | launch g gb => exact ginv_launchCall g gb none h
  | hide => exact ginv_autoSnap _ h
  | ckpt =>
    simp only [step]
    split
    · exact h
    · split
      · exact ginv_push _ (ginv_congr (ginv_flushCore h) rfl rfl rfl rfl (fun _ hq => hq))
      · exact h
  | refuse i =>
    simp only [step]
    split
    · rename_i g gb a v prev r hp
      have h2 : GInv { s with pend := s.pend.eraseIdx i } := by
        refine ⟨h.guard, fun x hx => ?_⟩
        rcases h.upload x hx with hu | hu | ⟨k, t, hk⟩
        · exact Or.inl hu
        · exact Or.inr (Or.inl hu)
        · rcases mem_eraseIdx_or hp hk with hk' | hk'
          · exact Or.inr (Or.inr ⟨k, t, hk'⟩)
          · cases hk'
      exact ginv_undoKeep g prev r (ginv_congr h2 rfl rfl rfl rfl (fun _ hq => hq))
    · exact h
  | _ =>
    simp only [step]
    repeat' first
      | exact h
      | exact ginv_push _ h
      | exact ginv_autoSnap _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | exact ginv_push _ (ginv_congr h rfl rfl rfl rfl (fun _ hq => hq))
      | exact ginv_congr h rfl rfl rfl rfl (fun _ hq => hq)
      | split

theorem reachable_ginv {s : St} (h : Reachable s) : GInv s := by
  induction h with
  | init => exact ginv_init
  | step e _ ih => exact ginv_step e ih

/-- A Resume is applied only when its `saveSig` matched the
    stored `save:<g>` read by a check issued after the tap. -/
theorem resume_only_on_sig_match {s : St} (h : Reachable s) : ResumeGuard s :=
  (reachable_ginv h).guard

/-- Every save `persistSave` wrote to `save:<g>` reaches
    `markUpload("save:"+g)` with the same bytes (or is about to: the
    continuation after the put is still pending), whatever later persist took
    a number meanwhile (`regress_passed_save_not_queued`). The one exception
    is a save deleted, reset or imported over while its put ran. -/
theorem persist_marks_upload {s : St} (h : Reachable s) : UploadInv s :=
  (reachable_ginv h).upload

/-! ## The stored session is the newest one taken, and taken since its last delete

The checkpoint's session put (fixed in 87eea59f) asks again, after its
persist's await, whether a newer snapshot was taken or the session deleted
since. With that, every `stateauto:<g>` record is the newest snapshot of `g`
ever stored, and was taken after the session's last delete (its epoch is the
current one), under every interleaving of checkpoints, Main Menu, hides,
closes, switches, Resets and Deletes. At 03f88d6c this failed:
`regress_ckpt_store_over_newer_session`, `regress_ckpt_store_undoes_session_reset`
replay the traces. -/

/-- The session bookkeeping a state carries. -/
def SP (s : St) := (s.auto, s.snapTs, s.epoch, s.sessAt, s.sessMax)

def SessInv (s : St) : Prop :=
  ∀ g, s.sessMax g ≤ s.snapTs g ∧ (s.auto g ≠ none → s.sessAt g = (s.sessMax g, s.epoch g))

theorem sinv_of_sp {s s' : St} (h : SessInv s) (e : SP s' = SP s) : SessInv s' := by
  simp only [SP, Prod.mk.injEq] at e
  obtain ⟨e1, e2, e3, e4, e5⟩ := e
  intro g
  rw [e1, e2, e3, e4, e5]
  exact h g

theorem flushCore_sp (s : St) : SP (flushCore s) = SP s := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s
  rw [e]; rfl

theorem prepare_sp (s : St) (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes)
    (kept : Option Kept) : SP (prepare s g gb a sig kept) = SP s := by
  unfold prepare
  have e0 : SP (if s.cur = some g then flushCore s else s) = SP s := by
    split
    · exact flushCore_sp s
    · rfl
  generalize (if s.cur = some g then flushCore s else s) = s' at e0 ⊢
  rw [← e0]
  dsimp only
  split <;> rfl

theorem finish_sp (s : St) (k : After) : SP (finish s k) = SP s := by
  cases k with
  | none => rfl
  | load g gb =>
    simp only [finish, l3]
    split
    · exact prepare_sp ..
    · rfl

theorem sessDone_sp (s : St) (w : Wait) : SP (sessDone s w) = SP s := by
  unfold sessDone
  split <;> rfl

theorem undoKeep_sp (s : St) (g : Nat) (prev r : Option Kept) : SP (undoKeep s g prev r) = SP s := by
  unfold undoKeep
  split <;> rfl

theorem persistCall_sp (s : St) (g : Nat) (ok : Bool) (k : After) :
    SP (persistCall s g ok k) = SP s := by
  unfold persistCall
  have e0 : SP (if s.cur = some g then flushCore s else s) = SP s := by
    split
    · exact flushCore_sp s
    · rfl
  generalize (if s.cur = some g then flushCore s else s) = s' at e0 ⊢
  dsimp only
  split
  · rw [finish_sp]; exact e0
  · split
    · rw [finish_sp]; exact e0
    · split
      · exact e0
      · exact e0

theorem applyState_sp (s : St) (sc : Core) : SP (applyState s sc) = SP s := by
  unfold applyState
  split
  · split <;> rfl
  · rfl

theorem offerStart_sp (s : St) : SP (offerStart s) = SP s := by
  unfold offerStart
  split <;> rfl

theorem l4_sp (s : St) (g : Nat) (gb : Bool) (v : Option Bytes) : SP (l4 s g gb v) = SP s := by
  simp only [l4]
  split
  · split
    · rw [applyState_sp]; rfl
    · rfl
  · exact offerStart_sp _

/-- A new stamp: the session stored is still the newest one stored. -/
theorem sinv_stamp {s : St} (h : SessInv s) (g : Nat) (p : Pending) :
    SessInv (push { s with snapTs := upd s.snapTs g (s.snapTs g + 1) } p) := by
  intro g'
  simp only [push, upd_apply]
  by_cases hg : g' = g
  · subst hg
    have := h g'
    simp only [↓reduceIte]
    exact ⟨by omega, this.2⟩
  · simp only [hg, ↓reduceIte]
    exact h g'

theorem sinv_autoSnap {s : St} (w : Wait) (h : SessInv s) : SessInv (autoSnap s w) := by
  unfold autoSnap
  split
  · exact sinv_stamp (sinv_of_sp h (flushCore_sp s)) _ _
  · exact sinv_of_sp h (sessDone_sp s w)

theorem sinv_sessFailed {s : St} (w : Wait) (h : SessInv s) : SessInv (sessFailed s w) := by
  unfold sessFailed
  split
  · exact h
  · exact sinv_autoSnap _ h
  · exact sinv_of_sp h rfl

theorem sinv_launchCall {s : St} (g : Nat) (gb : Bool) (r : Option Boot)
    (h : SessInv s) : SessInv (launchCall s g gb r) := by
  have h' : SessInv { s with loading := none, boot := upd s.boot g r } := sinv_of_sp h rfl
  unfold launchCall
  dsimp only
  split
  · exact sinv_autoSnap _ h'
  · exact sinv_of_sp h' (finish_sp _ (.load g gb))

/-- A session put as persistAutoState and storeCheckpoint make it: only while
    its stamp is the newest taken and its epoch the current one. -/
theorem sinv_sessPut {s : St} (g : Nat) (a : Snap) (n e : Nat) (h : SessInv s)
    (hn : s.snapTs g = n) (he : s.epoch g = e) : SessInv (sessPut s g a n e) := by
  intro g'
  simp only [sessPut, upd_apply]
  by_cases hg : g' = g
  · subst hg
    have := (h g').1
    simp only [↓reduceIte]
    refine ⟨by omega, fun _ => ?_⟩
    simp only [Prod.mk.injEq]
    exact ⟨by omega, he.symm⟩
  · simp only [hg, ↓reduceIte]
    exact h g'

theorem sinv_ckSession {s : St} (g : Nat) (a : Snap) (n e : Nat) (ok : Bool) (h : SessInv s)
    (hn : s.snapTs g = n) (he : s.epoch g = e) : SessInv (ckSession s g a n e ok) := by
  unfold ckSession
  split
  · exact sinv_of_sp (sinv_sessPut g a n e h hn he) rfl
  · exact sinv_of_sp h rfl

/-- The session of `g` deleted, its epoch bumped (deleteKeys), and other
    records alongside. -/
theorem sinv_drop {s : St} (h : SessInv s) (g : Nat) (sl : Nat → Option Core)
    (d : List Nat) :
    SessInv { s with slot := sl, auto := upd s.auto g none,
                     epoch := upd s.epoch g (s.epoch g + 1), ckpt := upd s.ckpt g none,
                     deletes := d } := by
  intro g'
  simp only [upd_apply]
  by_cases hg : g' = g
  · subst hg
    simp only [↓reduceIte, ne_eq, not_true_eq_false, false_implies, and_true]
    exact (h g').1
  · simp only [hg, ↓reduceIte]
    exact h g'

theorem sinv_resumeP {s : St} (p : Pending) (ok : Bool) (h : SessInv s) :
    SessInv (resumeP s p ok) := by
  cases p with
  | persist g b k t =>
    simp only [resumeP]
    repeat' split
    all_goals exact sinv_of_sp h (by rw [finish_sp]; rfl)
  | autoPut g a n e d w =>
    simp only [resumeP]
    split
    · rename_i hg
      split
      · exact sinv_of_sp (sinv_sessPut g a n e h hg.1 hg.2) (sessDone_sp _ w)
      · exact sinv_sessFailed w h
    · exact sinv_of_sp h (sessDone_sp s w)
  | askLeave o =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h (sessDone_sp _ _)
    · exact h
  | momRestore g gb a v prev r =>
    simp only [resumeP]
    split
    · split
      · exact sinv_of_sp h (by rw [applyState_sp]; rfl)
      · exact sinv_of_sp h (by rw [undoKeep_sp]; rfl)
    · exact sinv_of_sp h (undoKeep_sp ..)
  | momFinish g prev r =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | evictCk g b k t =>
    simp only [resumeP]
    split
    · split
      · exact sinv_of_sp h (finish_sp _ _)
      · exact sinv_of_sp h rfl
    · exact sinv_of_sp h rfl
  | evict g b k t =>
    simp only [resumeP]
    split
    · split
      · exact sinv_of_sp h (finish_sp _ _)
      · exact sinv_of_sp h rfl
    · split
      · exact sinv_of_sp h (finish_sp _ _)
      · exact sinv_of_sp h (by rw [finish_sp]; rfl)
  | loadPre g gb =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h (persistCall_sp _ _ _ _)
    · exact h
  | loadRestore g gb v q =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h (l4_sp _ _ _ _)
    · exact sinv_of_sp h rfl
  | offerGet g a =>
    simp only [resumeP]
    split
    · split
      · exact sinv_of_sp h rfl
      · exact h
    · exact h
  | offerCheck g a v =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | tapCheck g a v =>
    simp only [resumeP]
    split
    · have h1 : SessInv (flushCore s) := sinv_of_sp h (flushCore_sp s)
      split
      · exact sinv_of_sp h1 (by rw [applyState_sp]; rfl)
      · exact h1
    · exact h
  | unloadPre g flush thenDelete =>
    simp only [resumeP]
    split
    · exact h
    · split
      · exact sinv_of_sp h (by
          show SP (persistCall s g ok .none) = SP s
          exact persistCall_sp _ _ _ _)
      · split
        · exact sinv_of_sp h rfl
        · exact sinv_of_sp h rfl
  | delSaves g => exact sinv_of_sp h rfl
  | delRest g => exact sinv_drop h g _ _
  | resetRest g loaded gb file =>
    simp only [resumeP]
    have h1 := sinv_drop h g (if file then s.slot else upd s.slot g none) (s.deletes ++ [g])
    split
    · exact sinv_launchCall g gb none h1
    · exact h1
  | slotGet g v =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h (by rw [applyState_sp]; rfl)
    · exact h
  | importPut g gb => exact sinv_launchCall g gb none h
  | importAsk g =>
    simp only [resumeP, importTail]
    repeat' first
      | exact h
      | exact sinv_of_sp h rfl
      | split
  | slotDel g =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | pull g b =>
    simp only [resumeP]
    split
    · exact h
    · exact sinv_of_sp h rfl
  | ckStore g a n e =>
    simp only [resumeP]
    split
    · split
      · exact sinv_of_sp h (by
          show SP (push (persistCall s g ok .none) (.ckPut g a n e)) = SP s
          exact persistCall_sp _ _ _ _)
      · exact sinv_of_sp h rfl
    · exact h
  | ckPut g a n e =>
    simp only [resumeP]
    split
    · rename_i hg
      exact sinv_ckSession g a n e ok h hg.1 hg.2
    · exact h
  | ckAdd g a e =>
    simp only [resumeP]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | heroGet g gb a => exact sinv_launchCall g gb _ h
  | momGet g gb m =>
    simp only [resumeP]
    split
    · exact sinv_launchCall g gb _ h
    · exact h

theorem sinv_step {s : St} (e : Ev) (h : SessInv s) : SessInv (step s e) := by
  cases e with
  | play =>
    simp only [step]
    split
    · exact h
    · split
      · exact sinv_of_sp h rfl
      · exact h
  | frame =>
    simp only [step]
    split
    · exact h
    · split
      · split
        · split
          · exact sinv_of_sp h rfl
          · exact h
        · exact h
      · exact h
  | pause => exact sinv_of_sp h rfl
  | unpause =>
    simp only [step]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | tick ok =>
    simp only [step]
    split
    · exact sinv_of_sp h (persistCall_sp _ _ _ _)
    · exact h
  | hide => exact sinv_autoSnap _ h
  | launch g gb => exact sinv_launchCall g gb none h
  | resume i ok =>
    simp only [step]
    split
    · exact sinv_resumeP _ ok (sinv_of_sp h rfl)
    · exact h
  | close =>
    simp only [step]
    split
    · have h1 : SessInv { s with loading := none } := sinv_of_sp h rfl
      exact sinv_autoSnap _ h1
    · exact h
  | delete g =>
    simp only [step]
    split
    · exact sinv_of_sp h rfl
    · exact sinv_of_sp h rfl
  | reset g file =>
    simp only [step]
    split
    · exact h
    · split
      · exact sinv_of_sp h rfl
      · exact sinv_of_sp h rfl
  | tapResume =>
    simp only [step]
    split
    · split
      · exact sinv_of_sp h rfl
      · exact sinv_of_sp h rfl
    · exact h
  | slotSave =>
    simp only [step]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | slotLoad =>
    simp only [step]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | importSave =>
    simp only [step]
    split
    · exact sinv_of_sp h rfl
    · exact h
  | slotDelete =>
    simp only [step]
    repeat' first
      | exact h
      | exact sinv_of_sp h rfl
      | split
  | pullStart g =>
    simp only [step]
    split
    · exact h
    · exact sinv_of_sp h rfl
  | ckpt =>
    simp only [step]
    split
    · exact h
    · split
      · rename_i g c _ _
        exact sinv_stamp (sinv_of_sp h (flushCore_sp s)) _ _
      · exact h
  | hero g gb => exact sinv_of_sp h rfl
  | moment g gb => exact sinv_of_sp h rfl
  | refuse i =>
    simp only [step]
    split
    · exact sinv_of_sp h (by rw [undoKeep_sp]; rfl)
    · exact h
  | keepOther g put =>
    simp only [step]
    split <;> exact sinv_of_sp h rfl
  | driveFlush g =>
    simp only [step]
    split
    · exact h
    · exact sinv_of_sp h rfl

theorem sinv_init : SessInv init := fun _ => ⟨Nat.le_refl _, fun h => absurd rfl h⟩

/-- **The stored session is the newest snapshot of the game ever stored, and
    was taken since the session was last deleted**, in every reachable state. -/
theorem session_newest_and_current {s : St} (h : Reachable s) : SessInv s := by
  induction h with
  | init => exact sinv_init
  | step e _ ih => exact sinv_step e ih

/-! ## What writes a session and a kept record

Every other step leaves `stateauto:<g>` and `oldsave:<g>` as they are, so what
these few writers check is what the records keep. -/

/-- `s'` has `s`'s sessions, and its kept records but for the battery a
    moment's launch put aside: the one `save:<g>` holds. -/
def Frame (s s' : St) : Prop :=
  s'.auto = s.auto ∧
    ∀ g, s'.old g = s.old g ∨ ∃ d t, s'.old g = some ⟨d, t⟩ ∧ s'.idb g = some d

theorem Frame.rfl' (s : St) : Frame s s := ⟨rfl, fun _ => Or.inl rfl⟩

theorem frame_of {s s' : St} (h1 : s'.auto = s.auto) (h2 : s'.old = s.old) : Frame s s' :=
  ⟨h1, fun g => Or.inl (by rw [h2])⟩

theorem Frame.of {s s1 s' : St} (h : Frame s1 s') (h1 : s1.auto = s.auto) (h2 : s1.old = s.old) :
    Frame s s' :=
  ⟨h.1.trans h1, fun g => by rw [← h2]; exact h.2 g⟩

theorem flushCore_frame (s : St) : (flushCore s).auto = s.auto ∧ (flushCore s).old = s.old := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s
  rw [e]; exact ⟨rfl, rfl⟩

theorem frame_prepare (s : St) (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes)
    (kept : Option Kept) : Frame s (prepare s g gb a sig kept) := by
  unfold prepare
  have e0 : (if s.cur = some g then flushCore s else s).auto = s.auto ∧
      (if s.cur = some g then flushCore s else s).old = s.old := by
    split
    · exact flushCore_frame s
    · exact ⟨rfl, rfl⟩
  generalize (if s.cur = some g then flushCore s else s) = s1 at e0 ⊢
  refine Frame.of ?_ e0.1 e0.2
  dsimp only
  split
  · refine ⟨rfl, fun g' => ?_⟩
    simp only [push]
    split
    · exact Or.inl rfl
    · rename_i hr
      simp only [upd_apply]
      split
      · rename_i hgg
        subst hgg
        right
        unfold replaces at hr ⊢
        split at hr
        · rename_i d hd
          split at hr
          · exact absurd rfl hr
          · rename_i hne
            exact ⟨d, s1.clock, by simp [hne], hd⟩
        · exact absurd rfl hr
      · exact Or.inl rfl
  · exact frame_of rfl rfl

theorem frame_l3 (s : St) (g : Nat) (gb : Bool) : Frame s (l3 s g gb) := by
  unfold l3
  split
  · exact frame_prepare ..
  · exact frame_of rfl rfl

theorem frame_finish (s : St) (k : After) : Frame s (finish s k) := by
  cases k with
  | none => exact Frame.rfl' s
  | load g gb => exact frame_l3 s g gb

theorem frame_persistCall (s : St) (g : Nat) (ok : Bool) (k : After) :
    Frame s (persistCall s g ok k) := by
  unfold persistCall
  have e0 : (if s.cur = some g then flushCore s else s).auto = s.auto ∧
      (if s.cur = some g then flushCore s else s).old = s.old := by
    split
    · exact flushCore_frame s
    · exact ⟨rfl, rfl⟩
  generalize (if s.cur = some g then flushCore s else s) = s1 at e0 ⊢
  refine Frame.of ?_ e0.1 e0.2
  dsimp only
  split
  · exact frame_finish _ _
  · split
    · exact frame_finish _ _
    · split <;> exact frame_of rfl rfl

theorem frame_sessDone (s : St) (w : Wait) : Frame s (sessDone s w) := by
  unfold sessDone
  split <;> exact frame_of rfl rfl

theorem frame_autoSnap (s : St) (w : Wait) : Frame s (autoSnap s w) := by
  unfold autoSnap
  split
  · exact frame_of (flushCore_frame s).1 (flushCore_frame s).2
  · exact frame_sessDone s w

theorem frame_sessFailed (s : St) (w : Wait) : Frame s (sessFailed s w) := by
  unfold sessFailed
  split
  · exact Frame.rfl' s
  · exact frame_autoSnap _ _
  · exact frame_of rfl rfl

theorem frame_launchCall (s : St) (g : Nat) (gb : Bool) (r : Option Boot) :
    Frame s (launchCall s g gb r) := by
  unfold launchCall
  dsimp only
  split
  · exact Frame.of (frame_autoSnap _ _) rfl rfl
  · exact Frame.of (frame_l3 _ g gb) rfl rfl

theorem applyState_frame (s : St) (sc : Core) :
    (applyState s sc).auto = s.auto ∧ (applyState s sc).old = s.old := by
  unfold applyState
  split
  · split <;> exact ⟨rfl, rfl⟩
  · exact ⟨rfl, rfl⟩

theorem offerStart_frame (s : St) :
    (offerStart s).auto = s.auto ∧ (offerStart s).old = s.old := by
  unfold offerStart
  split <;> exact ⟨rfl, rfl⟩

theorem undoKeep_frame (s : St) (g : Nat) (prev r : Option Kept) :
    (undoKeep s g prev r).auto = s.auto ∧ (undoKeep s g prev r).old = s.old := by
  unfold undoKeep
  split <;> exact ⟨rfl, rfl⟩

theorem frame_l4 (s : St) (g : Nat) (gb : Bool) (v : Option Bytes) : Frame s (l4 s g gb v) := by
  simp only [l4]
  split
  · split
    · exact Frame.of (frame_of (applyState_frame _ _).1 (applyState_frame _ _).2) rfl rfl
    · exact frame_of rfl rfl
  · exact Frame.of (frame_of (offerStart_frame _).1 (offerStart_frame _).2) rfl rfl

/-- What one continuation may do to `g`'s session: nothing, delete it, or put
    a snapshot over the battery it was taken with (or over what `lastSaveSig`
    called stored when it was captured: `d`). -/
theorem resumeP_auto (s : St) (p : Pending) (ok : Bool) (g : Nat) (a : Snap)
    (h : (resumeP s p ok).auto g = some a) :
    s.auto g = some a ∨ (resumeP s p ok).idb g = a.saveSig ∨
      ∃ n e w, p = .autoPut g a n e true w := by
  have same : ∀ {s'}, Frame s s' → s'.auto g = some a → s.auto g = some a :=
    fun hf h => by rwa [hf.1] at h
  have dropped : ∀ {f : Nat → Option Snap} {x}, upd f x none g = some a → f g = some a := by
    intro f x h
    simp only [upd_apply] at h
    split at h
    · cases h
    · exact h
  cases p with
  | autoPut g' a' n e d w =>
    simp only [resumeP] at h ⊢
    split at h
    · rename_i hc
      split at h
      · rename_i hm
        rw [(frame_sessDone _ w).1] at h
        simp only [sessPut, upd_apply] at h
        split at h
        · rename_i hgg
          cases h; subst hgg
          rcases hm.2 with hd | hd
          · exact Or.inr (Or.inr ⟨n, e, w, by rw [hd]⟩)
          · refine Or.inr (Or.inl ?_)
            simp only [hc, hm, and_self, ↓reduceIte]
            rw [← hd]
            unfold sessDone; split <;> rfl
        · exact Or.inl h
      · exact Or.inl (same (frame_sessFailed s w) h)
    · exact Or.inl (same (frame_sessDone s w) h)
  | ckPut g' a' n e =>
    simp only [resumeP] at h ⊢
    split at h
    · rename_i hc
      simp only [ckSession, push] at h
      split at h
      · rename_i hm
        simp only [sessPut, upd_apply] at h
        split at h
        · rename_i hgg
          cases h; subst hgg
          refine Or.inr (Or.inl ?_)
          simp only [hc, and_self, ↓reduceIte, ckSession, hm, push, sessPut]
        · exact Or.inl h
      · exact Or.inl h
    · exact Or.inl h
  | delRest g' => exact Or.inl (dropped h)
  | resetRest g' loaded gb file =>
    simp only [resumeP] at h
    split at h
    · rw [(frame_launchCall _ g' gb none).1] at h
      exact Or.inl (dropped h)
    · exact Or.inl (dropped h)
  | persist g' b k t =>
    simp only [resumeP] at h
    repeat' (split at h)
    all_goals (rw [(frame_finish _ k).1] at h; exact Or.inl h)
  | evictCk g' b k t =>
    simp only [resumeP] at h
    repeat' (split at h)
    all_goals first
      | exact Or.inl h
      | (rw [(frame_finish _ k).1] at h; exact Or.inl h)
  | evict g' b k t =>
    simp only [resumeP] at h
    repeat' (split at h)
    all_goals first
      | exact Or.inl h
      | (rw [(frame_finish _ k).1] at h; exact Or.inl h)
  | askLeave o =>
    simp only [resumeP] at h
    split at h
    · exact Or.inl (same (frame_sessDone s _) h)
    · exact Or.inl h
  | loadPre g' gb =>
    simp only [resumeP] at h
    split at h
    · exact Or.inl (same (frame_persistCall ..) h)
    · exact Or.inl h
  | loadRestore g' gb v q =>
    simp only [resumeP] at h
    split at h
    · exact Or.inl (same (frame_l4 ..) h)
    · exact Or.inl h
  | tapCheck g' a' v =>
    simp only [resumeP] at h
    split at h
    · split at h
      · rw [(applyState_frame _ _).1] at h
        exact Or.inl (by rw [← (flushCore_frame s).1]; exact h)
      · exact Or.inl (by rw [← (flushCore_frame s).1]; exact h)
    · exact Or.inl h
  | unloadPre g' flush thenDelete =>
    simp only [resumeP] at h
    split at h
    · exact Or.inl h
    · split at h
      · exact Or.inl (same (frame_persistCall s g' ok .none) h)
      · split at h <;> exact Or.inl h
  | ckStore g' a' n e =>
    simp only [resumeP] at h
    split at h
    · split at h
      · exact Or.inl (same (frame_persistCall s g' ok .none) h)
      · exact Or.inl h
    · exact Or.inl h
  | slotGet g' v =>
    simp only [resumeP] at h
    split at h
    · rw [(applyState_frame _ _).1] at h; exact Or.inl h
    · exact Or.inl h
  | importPut g' gb => exact Or.inl (same (frame_launchCall ..) h)
  | heroGet g' gb a' => exact Or.inl (same (frame_launchCall ..) h)
  | momGet g' gb m =>
    simp only [resumeP] at h
    split at h
    · exact Or.inl (same (frame_launchCall ..) h)
    · exact Or.inl h
  | momRestore g' gb a' v prev r =>
    simp only [resumeP] at h
    repeat' (split at h)
    · rw [(applyState_frame _ _).1] at h; exact Or.inl h
    · rw [(undoKeep_frame _ _ _ _).1] at h; exact Or.inl h
    · rw [(undoKeep_frame _ _ _ _).1] at h; exact Or.inl h
  | importAsk g' =>
    simp only [resumeP, importTail] at h
    repeat' (split at h)
    all_goals exact Or.inl h
  | _ =>
    simp only [resumeP] at h
    repeat' (split at h)
    all_goals exact Or.inl h

/-- What one step may do to `oldsave:<g>`, apart from another writer
    (`keepOther`): nothing, put the stored battery there (a moment's launch),
    or take its own record back. -/
def OldStep (s s' : St) (g : Nat) : Prop :=
  s'.old g = s.old g ∨ ∃ d t, s'.old g = some ⟨d, t⟩ ∧ s'.idb g = some d

theorem oldStep_of {s s1 s' : St} {g : Nat} (h : Frame s1 s') (h2 : s1.old = s.old) :
    OldStep s s' g := by
  unfold OldStep; rw [← h2]; exact h.2 g

theorem resumeP_old (s : St) (p : Pending) (ok : Bool) (g : Nat) :
    OldStep s (resumeP s p ok) g ∨
      ∃ prev r, p = .momFinish g prev r ∧ s.old g = some r ∧ (resumeP s p ok).old g = prev := by
  have eq : ∀ {s' : St}, s'.old = s.old → OldStep s s' g := fun h => Or.inl (by rw [h])
  cases p with
  | momFinish g' prev r =>
    simp only [resumeP]
    split
    · rename_i hr
      by_cases hgg : g = g'
      · subst hgg
        exact Or.inr ⟨prev, r, rfl, hr, by simp⟩
      · exact Or.inl (Or.inl (by simp [upd_apply, hgg]))
    · exact Or.inl (Or.inl rfl)
  | _ =>
    left
    simp only [resumeP, importTail, ckSession]
    repeat' first
      | exact eq rfl
      | exact oldStep_of (frame_sessDone _ _) rfl
      | exact oldStep_of (frame_sessFailed _ _) rfl
      | exact oldStep_of (frame_finish _ _) rfl
      | exact oldStep_of (frame_persistCall _ _ _ _) rfl
      | exact oldStep_of (frame_launchCall _ _ _ _) rfl
      | exact oldStep_of (frame_l4 _ _ _ _) rfl
      | exact eq (applyState_frame _ _).2
      | exact eq (undoKeep_frame _ _ _ _).2
      | exact eq ((applyState_frame _ _).2.trans (flushCore_frame s).2)
      | exact eq (flushCore_frame s).2
      | split

/-- **A session is published only over the battery it was taken with**: a
    step that changes `stateauto:<g>` to a record leaves `save:<g>` holding
    exactly the record's `saveSig` (none for none), or put a capture whose
    battery `lastSaveSig` called stored (`d`, see `capture_direct`). -/
theorem published_session_matches_battery (s : St) (e : Ev) (g : Nat) (a : Snap)
    (h : (step s e).auto g = some a) (hn : s.auto g ≠ some a) :
    (step s e).idb g = a.saveSig ∨
      ∃ i ok n ep w, e = .resume i ok ∧ s.pend[i]? = some (.autoPut g a n ep true w) := by
  have no : ∀ {s'}, Frame s s' → s'.auto g = some a → False := fun hf h => hn (by rwa [hf.1] at h)
  cases e with
  | resume i ok =>
    simp only [step] at h ⊢
    split at h
    · rename_i p hp
      rcases resumeP_auto _ p ok g a h with h' | h' | ⟨n, ep, w, rfl⟩
      · exact absurd h' hn
      · exact Or.inl h'
      · exact Or.inr ⟨i, ok, n, ep, w, rfl, hp⟩
    · exact absurd h hn
  | tick ok =>
    exfalso; simp only [step] at h
    split at h
    · exact no (frame_persistCall ..) h
    · exact hn h
  | hide => exact (no (frame_autoSnap ..) h).elim
  | launch g' gb => exact (no (frame_launchCall ..) h).elim
  | close =>
    exfalso; simp only [step] at h
    split at h
    · exact hn (by rwa [(frame_autoSnap { s with loading := none } _).1] at h)
    · exact hn h
  | refuse i =>
    exfalso; simp only [step] at h
    split at h
    · rw [(undoKeep_frame _ _ _ _).1] at h; exact hn h
    · exact hn h
  | ckpt =>
    exfalso; simp only [step] at h
    repeat' (split at h)
    all_goals first
      | exact hn h
      | exact hn (by rw [← (flushCore_frame s).1]; exact h)
  | _ =>
    exfalso; simp only [step] at h
    repeat' (split at h)
    all_goals exact hn h

/-- What `d` says of a capture: there was no battery, or it was the one
    `lastSaveSig` held: the last this page stored, or booted on. -/
theorem capture_direct (s : St) (w : Wait) (g : Nat) (c : Core) (hc : s.cur = some g)
    (hcore : s.core = some c) :
    ∃ n ep d, (autoSnap s w).pend = s.pend ++ [.autoPut g ⟨c, (flushCore s).fs⟩ n ep d w] ∧
      (d = true → (flushCore s).fs = none ∨
        ∃ b, (flushCore s).fs = some b ∧ s.lastSig = some (g, b)) := by
  obtain ⟨f, co, fl, e⟩ := flushCore_eq s
  simp only [autoSnap, hc, hcore, e, push]
  refine ⟨_, _, _, rfl, ?_⟩
  cases f <;> simp

/-- A checkpoint's session has no such way round: it is compared always. -/
theorem checkpoint_matches_battery (s : St) (g : Nat) (a : Snap) (n e : Nat) (ok : Bool)
    (hn : s.auto g ≠ some a) (h : (resumeP s (.ckPut g a n e) ok).auto g = some a) :
    s.idb g = a.saveSig := by
  rcases resumeP_auto s _ ok g a h with h' | h' | ⟨_, _, _, h'⟩
  · exact absurd h' hn
  · rw [← h']
    simp only [resumeP, ckSession, push, sessPut]
    split
    · split <;> rfl
    · rfl
  · cases h'

/-! ## A moment, and the save it replaces

A moment boots with its own battery. The stored one it differs from goes
under `oldsave:<g>` in the transaction that reads what to boot on, and comes
off again only where the moment did not go in. -/

/-- **A moment past a save keeps that save first**: the launch either changes
    nothing and stands down, or leaves the stored battery under
    `oldsave:<g>` (and in `save:<g>`) before it boots. -/
theorem moment_keeps_replaced_battery (s : St) (g : Nat) (gb : Bool) (a : Snap)
    (sig : Option Bytes) (kept : Option Kept) (d : Bytes) (hd : s.idb g = some d)
    (hne : a.saveSig ≠ some d) :
    let t := prepare s g gb a sig kept
    t.idb = s.idb ∧ t.cur = s.cur ∧
    ((t.old g = some ⟨d, s.clock⟩ ∧
        t.pend = s.pend ++ [.momRestore g gb a (some d) (s.old g) (some ⟨d, s.clock⟩)]) ∨
      (t.old = s.old ∧ t.pend = s.pend ∧ t.loading = none)) := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s
  unfold prepare
  simp only [e]
  split <;> split <;> simp [replaces, hd, hne, push]

/-- A moment is booted only as the panel showed it, over the battery it
    showed, and never over play that is not stored. -/
theorem moment_boots_as_shown (s : St) (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes)
    (kept : Option Kept) (hp : (prepare s g gb a sig kept).pend ≠ s.pend) :
    s.ckpt g = some a ∧ s.idb g = sig ∧ s.old g = kept ∧
      (s.cur = some g → (flushCore s).fs = s.idb g) := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s
  unfold prepare at hp
  simp only [e] at hp ⊢
  split at hp <;> split at hp <;> simp_all

/-- **Once the moment is in, the record stays**: nothing is left to take it
    back. -/
theorem applied_moment_leaves_kept (s : St) (g : Nat) (gb : Bool) (a : Snap) (v : Option Bytes)
    (prev r : Option Kept) (hg : a.core.game = g) :
    let t := resumeP s (.momRestore g gb a v prev r) true
    t.old = s.old ∧ t.pend = s.pend ∧ t.cur = some g ∧
      t.core = some { restamp s.clock a.core with dirty := true } := by
  simp [resumeP, bootOn, applyState, hg, restamp]

/-- **A launch abandoned, or whose state the core refuses, owes the old copy
    back.** -/
theorem failed_moment_owes_old (s : St) (i g : Nat) (gb : Bool) (a : Snap) (v : Option Bytes)
    (prev : Option Kept) (r : Kept) (hi : s.pend[i]? = some (.momRestore g gb a v prev (some r))) :
    .momFinish g prev r ∈ (step s (.resume i false)).pend ∧
      .momFinish g prev r ∈ (step s (.refuse i)).pend ∧
      (step s (.resume i false)).old = s.old ∧ (step s (.refuse i)).old = s.old := by
  simp [step, hi, resumeP, undoKeep, push, bootOn]

/-- **And puts it back**, unless someone else wrote the record since: then
    theirs stays. -/
theorem failed_moment_restores_old (s : St) (g : Nat) (prev : Option Kept) (r : Kept) (ok : Bool) :
    (s.old g = some r → (resumeP s (.momFinish g prev r) ok).old g = prev) ∧
      (s.old g ≠ some r → (resumeP s (.momFinish g prev r) ok).old = s.old) := by
  constructor <;> intro h <;> simp [resumeP, h]

/-! ## Quota retries and pulls give way (87eea59f)

For every state, not only reachable ones: a retry waiting on an eviction
(checkpoints or a ROM) writes `save:<g>` only if no persist, delete or
import has taken a number for the save since (`retry_gives_way`), and the
number only grows (a persist adds one, `persistCall_seq_mono`); every wipe and import takes one
(`reset_takes_number`, `delete_takes_number`, `import_takes_number`). A
pull's write is skipped while the save's delete is queued
(`pull_respects_queue`), both Resets queue it in the segment that wipes
(`reset_queues_at_once`), and the queue is not sent while a pull is in
flight (`flush_waits_for_pulls`). `NoResurrect` itself is not claimed for
every state: a pull's bytes are stamped when it starts, so one started after
a Drive flush sent a Delete's queued delete (a save another device uploaded
since) and landing after the local wipe looks like a resurrection here,
while in the JS it is that device's newer save. -/

/-- What prepareMoment and loadRom's read leave alone. -/
theorem finish_keeps (s : St) (k : After) : (finish s k).idb = s.idb ∧ (finish s k).seq = s.seq ∧
    (finish s k).cur = s.cur := by
  cases k with
  | none => exact ⟨rfl, rfl, rfl⟩
  | load g gb =>
    simp only [finish, l3]
    split
    · unfold prepare
      obtain ⟨f, c, fl, e⟩ := flushCore_eq s
      rw [e]
      split <;> dsimp only <;> split <;> exact ⟨rfl, rfl, rfl⟩
    · exact ⟨rfl, rfl, rfl⟩

theorem retry_gives_way (s : St) (i : Nat) (ok : Bool) {g t : Nat} {b : Bytes} {k : After}
    (hi : s.pend[i]? = some (.evictCk g b k t) ∨ s.pend[i]? = some (.evict g b k t))
    (hs : s.seq g ≠ t) : (step s (.resume i ok)).idb = s.idb := by
  rcases hi with hi | hi <;> simp only [step, hi, resumeP] <;> cases ok <;>
    simp only [Bool.false_eq_true, ↓reduceIte, hs, ne_eq, not_false_eq_true] <;>
    first | rfl | exact (finish_keeps _ _).1

theorem finish_seq (s : St) (k : After) : (finish s k).seq = s.seq := (finish_keeps s k).2.1

theorem persistCall_seq_mono (s : St) (g : Nat) (ok : Bool) (k : After) (x : Nat) :
    s.seq x ≤ (persistCall s g ok k).seq x := by
  unfold persistCall
  have e0 : (if s.cur = some g then flushCore s else s).seq = s.seq := by
    split
    · obtain ⟨f, c, fl, e⟩ := flushCore_eq s; rw [e]
    · rfl
  generalize (if s.cur = some g then flushCore s else s) = s' at e0 ⊢
  rw [← e0]
  dsimp only
  split
  · rw [finish_seq]; exact Nat.le_refl _
  · split
    · rw [finish_seq]; exact Nat.le_refl _
    · split <;> (simp only [push, raise, upd_apply]; split <;> (try subst_vars) <;> omega)

theorem reset_takes_number (s : St) (g : Nat) (file : Bool)
    (hl : file = false ∨ s.cur = some g) :
    (step s (.reset g file)).seq g = s.seq g + 1 ∧ (step s (.reset g file)).queued g = true ∧
      (step s (.reset g file)).idb g = none := by
  rcases hl with hl | hl
  · subst hl; simp only [step]; split <;> simp_all [push, retire] <;> split <;> simp
  · cases file <;> simp only [step, hl] <;> simp [push, retire]

theorem delete_takes_number (s : St) (i g : Nat) (ok : Bool) (hi : s.pend[i]? = some (.delSaves g)) :
    (step s (.resume i ok)).seq g = s.seq g + 1 ∧ (step s (.resume i ok)).idb g = none := by
  simp [step, hi, resumeP, push, retire]

theorem import_takes_number (s : St) (g : Nat) (c : Core) (hc : s.cur = some g)
    (hcore : s.core = some c) :
    (resumeP s (.importAsk g) true).seq g = s.seq g + 1 := by
  simp [resumeP, importTail, hc, hcore, push, raise, retire]

theorem pull_respects_queue (s : St) (i g : Nat) (b : Bytes) (ok : Bool)
    (hi : s.pend[i]? = some (.pull g b)) (hq : s.queued g = true) :
    (step s (.resume i ok)).idb = s.idb := by
  simp [step, hi, resumeP, hq]

theorem reset_queues_at_once (s : St) (g : Nat) (file : Bool)
    (hl : file = false ∨ s.cur = some g) : (step s (.reset g file)).queued g = true :=
  (reset_takes_number s g file hl).2.1

theorem flush_waits_for_pulls (s : St) (g : Nat) (hp : s.pend.any Pending.isPull = true) :
    step s (.driveFlush g) = s := by
  simp [step, hp]

/-! ## Leaving a game whose session will not store

`flushOutgoingSession` tries twice, then asks. Leave always gets the player
out, whatever every later await answers; Stay leaves the game as it was. -/

/-- The newest continuation resumes. -/
def last (s : St) (ok : Bool) : St := step s (.resume (s.pend.length - 1) ok)

/-- `P` is reached by resuming the newest continuation finitely often,
    whichever way each await goes, with the question answered Leave. -/
inductive Ends (P : St → Prop) : St → Prop
  | here {s : St} : P s → Ends P s
  | await {s : St} : (∀ ok, Ends P (last s ok)) → Ends P s
  | leave {s : St} (o : Out) : s.pend.getLast? = some (.askLeave o) → Ends P (last s true) → Ends P s

theorem last_push (s : St) (p : Pending) (ok : Bool) : last (push s p) ok = resumeP s p ok := by
  simp [last, step, push, List.eraseIdx_append_of_length_le]

theorem flushCore_boot (s : St) : (flushCore s).boot = s.boot := by
  obtain ⟨f, c, fl, e⟩ := flushCore_eq s; rw [e]

theorem applyState_cur (s : St) (sc : Core) : (applyState s sc).cur = s.cur := by
  unfold applyState
  split
  · split <;> rfl
  · rfl

theorem offerStart_cur (s : St) : (offerStart s).cur = s.cur := by
  unfold offerStart; split <;> rfl

theorem l4_cur (s : St) (g : Nat) (gb : Bool) (v : Option Bytes) :
    (l4 s g gb v).cur = some g := by
  simp only [l4]
  split
  · split
    · rw [applyState_cur]; rfl
    · rfl
  · rw [offerStart_cur]; rfl

/-- No outcome of the outgoing game's last persist holds a load back. -/
theorem ends_persistCall {P : St → Prop} {bt : Nat → Option Boot} {g : Nat} {gb : Bool}
    (hl : ∀ s, s.boot = bt → Ends P (l3 s g gb)) (s : St) (a : Nat) (ok : Bool)
    (hb : s.boot = bt) : Ends P (persistCall s a ok (.load g gb)) := by
  have hp : ∀ (s : St) (x : Nat) (b : Bytes) (t : Nat), s.boot = bt →
      Ends P (push s (.persist x b (.load g gb) t)) := by
    intro s x b t hb
    refine .await fun ok => ?_
    rw [last_push]
    simp only [resumeP]
    repeat' split
    all_goals exact hl _ hb
  have he : ∀ (s : St) (x : Nat) (b : Bytes) (t : Nat), s.boot = bt →
      Ends P (push s (.evict x b (.load g gb) t)) := by
    intro s x b t hb
    refine .await fun ok => ?_
    rw [last_push]
    simp only [resumeP]
    split
    · split
      · exact hl _ hb
      · exact hp _ x b t hb
    · split <;> exact hl _ hb
  have hc : ∀ (s : St) (x : Nat) (b : Bytes) (t : Nat), s.boot = bt →
      Ends P (push s (.evictCk x b (.load g gb) t)) := by
    intro s x b t hb
    refine .await fun ok => ?_
    rw [last_push]
    simp only [resumeP]
    split
    · split
      · exact hl _ hb
      · exact hp _ x b t hb
    · exact he _ x b t hb
  unfold persistCall
  have hb' : (if s.cur = some a then flushCore s else s).boot = bt := by
    split
    · rw [flushCore_boot]; exact hb
    · exact hb
  generalize (if s.cur = some a then flushCore s else s) = s at hb' ⊢
  dsimp only
  split
  · exact hl _ hb'
  · split
    · exact hl _ hb'
    · split
      · exact hp _ a _ _ hb'
      · exact hc _ a _ _ hb'

/-- Both tries and the question: whatever becomes of the session's put, what
    the game is being left for goes on. -/
theorem ends_autoSnap {P : St → Prop} {bt : Nat → Option Boot} {a : Nat} {o : Out}
    (hd : ∀ s b, s.cur = some a → s.boot = bt → Ends P (sessDone s (.out o b))) :
    ∀ again s, s.cur = some a → s.boot = bt → Ends P (autoSnap s (.out o again)) := by
  have key : ∀ again,
      (∀ s, s.cur = some a → s.boot = bt → Ends P (sessFailed s (.out o again))) →
      ∀ s, s.cur = some a → s.boot = bt → Ends P (autoSnap s (.out o again)) := by
    intro again hf s hc hb
    have hp : ∀ (s : St) (x : Nat) (y : Snap) (n e : Nat) (d : Bool), s.cur = some a → s.boot = bt →
        Ends P (push s (.autoPut x y n e d (.out o again))) := by
      intro s x y n e d hc hb
      refine .await fun ok => ?_
      rw [last_push]
      simp only [resumeP]
      split
      · split
        · exact hd _ _ hc hb
        · exact hf _ hc hb
      · exact hd _ _ hc hb
    unfold autoSnap
    split
    · exact hp _ _ _ _ _ _ (by rw [flushCore_cur]; exact hc) (by rw [flushCore_boot]; exact hb)
    · exact hd _ _ hc hb
  have h0 := key false fun s hc hb => by
    refine .leave o (by simp [sessFailed, push]) ?_
    simp only [sessFailed]
    rw [last_push]
    exact hd s false hc hb
  intro again
  cases again
  · exact h0
  · exact key true fun s hc hb => h0 s hc hb

theorem ends_launchCall {P : St → Prop} (s : St) (g : Nat) (gb : Bool) (r : Option Boot)
    (hl : ∀ t, t.boot = upd s.boot g r → Ends P (l3 t g gb)) : Ends P (launchCall s g gb r) := by
  unfold launchCall
  dsimp only
  split
  · rename_i a hc
    refine ends_autoSnap (a := a) (bt := upd s.boot g r) (fun t b hc hb => ?_) true _ hc rfl
    refine .await fun ok => ?_
    simp only [sessDone]
    rw [last_push]
    simp only [resumeP, hc]
    exact ends_persistCall hl t a ok hb
  · exact hl _ rfl

/-- **A player who chooses Leave gets to the other game**: from every state,
    however often the session's put fails and whatever becomes of the
    outgoing battery's. -/
theorem leave_always_loads (s : St) (g : Nat) (gb : Bool) :
    Ends (fun t => t.cur = some g) (step s (.launch g gb)) := by
  refine ends_launchCall s g gb none fun t hb => ?_
  simp only [l3, hb, upd_same]
  refine .await fun ok => ?_
  rw [last_push]
  refine .here ?_
  simp only [resumeP, ↓reduceIte]
  exact l4_cur _ g gb _

/-- **And out of a game they close.** -/
theorem leave_always_closes (s : St) (g : Nat) (hc : s.cur = some g) :
    Ends (fun t => t.cur = none) (step s .close) := by
  simp only [step, hc]
  refine ends_autoSnap (a := g) (bt := s.boot) (fun t b hc _ => ?_) true _ rfl rfl
  refine .await fun ok => ?_
  simp only [sessDone]
  rw [last_push]
  exact .here (by simp [resumeP, hc])

/-- A launch with a moment reaches its transaction the same way
    (`prepareMoment` may then refuse it, and the player stays). -/
theorem leave_always_prepares (s : St) (g : Nat) (gb : Bool) (a : Snap) (sig : Option Bytes)
    (kept : Option Kept) :
    Ends (fun t => ∃ u, t = prepare u g gb a sig kept) (launchCall s g gb (some (.mom a sig kept))) := by
  refine ends_launchCall s g gb _ fun t hb => .here ⟨t, ?_⟩
  simp only [l3, hb, upd_same]

/-- **Stay loses nothing**: a switch whose session failed twice, answered
    Stay, leaves every stored record, the game loaded, its RAM and its pause
    as they were, and nothing of the switch in flight. -/
theorem stay_loses_nothing (s : St) (a g : Nat) (gb : Bool) (c : Core) (hc : s.cur = some a)
    (hcore : s.core = some c) :
    let t := last (last (last (step s (.launch g gb)) false) false) false
    t.idb = s.idb ∧ t.auto = s.auto ∧ t.slot = s.slot ∧ t.ckpt = s.ckpt ∧ t.old = s.old ∧
      t.cur = s.cur ∧ t.paused = s.paused ∧ t.pend = s.pend ∧
      t.core.map Core.ram = s.core.map Core.ram ∧ t.fs = (flushCore s).fs := by
  cases hd : c.dirty <;> cases hr : c.ram <;>
    simp [step, launchCall, autoSnap, flushCore, hc, hcore, hd, hr, last_push, resumeP, sessFailed,
      raise, upd]

/-- The same for a close. -/
theorem stay_keeps_the_closing_game (s : St) (a : Nat) (c : Core) (hc : s.cur = some a)
    (hcore : s.core = some c) :
    let t := last (last (last (step s .close) false) false) false
    t.idb = s.idb ∧ t.auto = s.auto ∧ t.slot = s.slot ∧ t.ckpt = s.ckpt ∧ t.old = s.old ∧
      t.cur = s.cur ∧ t.paused = s.paused ∧ t.pend = s.pend ∧
      t.core.map Core.ram = s.core.map Core.ram ∧ t.fs = (flushCore s).fs := by
  cases hd : c.dirty <;> cases hr : c.ram <;>
    simp [step, autoSnap, flushCore, hc, hcore, hd, hr, last_push, resumeP, sessFailed, raise, upd]

/-! ## The dd7ba741f counterexamples, replayed against the code

Game 0 and game 1 are two library games; `false`/`true` after `launch` is
GBA/GB. Pending indices are positions in `pend` (new continuations are
appended), so an index a trace names may now point elsewhere or nowhere: each
theorem states what the same events do now. `provenance` covers every one of
them; these pin the particular outcome. -/

open Ev in
/-- Play A (0) and save in game; go home; tap B (1), which has no save on
    this device. At dd7ba741f `rom.sav` still held A's save, B's core booted
    on it, and the next 5 s flush wrote it to `save:B` (and queued it for
    Drive). Now the boot unlinks `rom.sav`: B starts with no battery and
    `save:B` stays empty. -/
def trSwitch : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,     -- A boots (no save yet)
   play, frame, tick true, resume 0 true,             -- A saves; flushed to save:A
   pause,                                             -- home screen
   launch 1 false, resume 0 true,                     -- tap B: A's session stored
   resume 0 true,                                     -- outgoing persist; dbGet save:B
   resume 0 true,                                     -- the boot: no save, no rom.sav
   tick true, resume 1 true]                          -- the 5 s flush

theorem regress_switch_writes_other_games_save :
    let s := run init trSwitch
    Reachable s ∧ s.idb 1 = none ∧ s.uploads = [(0, ⟨0, 1⟩)] ∧
      s.core = some ⟨1, false, none, false⟩ ∧ s.fs = none ∧ Prov s :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide,
   provenance (run_reachable _ _ .init)⟩

open Ev in
/-- B (1) has its own save (from an earlier Drive pull). At dd7ba741f the
    names switched to B before restoreSave's dbGet resolved, and the page
    hidden in that window (pagehide: persistSave with the CURRENT names)
    wrote A's `rom.sav` to `save:B`. A now stays named until the boot, and
    the flush in the window is A's, to `save:A`. -/
def trSwitchWindow : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,     -- A boots
   pullStart 1, resume 0 true,                        -- B's save arrives from Drive
   play, frame, tick true, resume 0 true,             -- A saves; flushed
   pause,
   launch 1 false, resume 0 true, resume 0 true,      -- tap B: dbGet save:B in flight
   tick true]                                         -- pagehide / the 5 s tick lands here

theorem regress_switch_window_overwrites_save :
    (run init (trSwitchWindow.take 13)).idb 1 = some ⟨1, 1⟩ ∧
    let s := run init trSwitchWindow
    Reachable s ∧ s.cur = some 0 ∧ s.idb 1 = some ⟨1, 1⟩ ∧ s.idb 0 = some ⟨0, 2⟩ ∧ Prov s :=
  ⟨by decide, run_reachable _ _ .init, by decide, by decide, by decide,
   provenance (run_reachable _ _ .init)⟩

open Ev in
/-- A (0) is a GB game whose cart RAM is dirty when it is left (written after
    the frame's `handle_saves`, or a state loaded while paused). B (1) has a
    save. At dd7ba741f restoreSave wrote B's save to `rom.sav`,
    initFromEmscripten then `mbc_save`d the outgoing GB core over it, B booted
    on A's RAM, and the next flush replaced `save:B` for good. The outgoing
    core is no longer flushed at init; the switch's own persist of A flushes
    it instead (`flushSoloSave`), into A's file, while A is still named: A's
    RAM is A's save, and B boots on its own. -/
def trGbInitFlush : List Ev :=
  [launch 0 true, resume 0 true, resume 0 true,      -- A (GB) boots
   pullStart 1, resume 0 true,                        -- B's save arrives from Drive
   play, frame, tick true, resume 0 true,             -- A saves; flushed
   play, pause,                                       -- A writes cart RAM; home before the next flush
   launch 1 false, tick true,                         -- tap B: A's snapshot (flushes), and the
                                                      --   persist its session waits for: RAM to save:A
   resume 1 true, resume 0 true,                      -- both land
   resume 0 true,                                     -- the outgoing persist: unchanged; dbGet save:B
   resume 0 true,                                     -- the boot
   tick true]

theorem regress_gb_init_flush_replaces_save :
    let s := run init trGbInitFlush
    Reachable s ∧ s.idb 1 = some ⟨1, 1⟩ ∧ s.idb 0 = some ⟨0, 3⟩ ∧ s.fs = some ⟨1, 1⟩ ∧
      s.core = some ⟨1, false, some ⟨1, 1⟩, false⟩ ∧ Prov s ∧ Durable s 0 ∧ Durable s 1 := by
  refine ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide,
    provenance (run_reachable _ _ .init), ?_, ?_⟩ <;> simp only [Durable] <;> decide

open Ev in
/-- Reset save data for the loaded game, with an in-game save from the last
    few seconds not yet flushed. At dd7ba741f resetGameAction deleted
    `save:<g>` first and detached the game only after all its deletes; the 5 s
    tick in between wrote the FS bytes back, and the reboot restored them.
    The game is now detached before the first delete: the tick finds no game
    named, the reboot finds neither a save nor an FS file, and the game starts
    fresh. -/
def trResetUndone : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true, resume 0 true,             -- save v1 flushed
   play, frame,                                       -- in-game save v2, in rom.sav only
   reset 0 false,                                     -- detached; save:0 deleted (clock 3)
   tick true, resume 1 true,                          -- the 5 s tick mid-deletes: no name
   resume 0 true,                                     -- rest of the deletes; the reboot
   resume 0 true]                                     -- the boot finds nothing

theorem regress_reset_undone_by_flush :
    let s := run init trResetUndone
    Reachable s ∧ s.idb 0 = none ∧ s.wiped 0 = some 3 ∧ s.cur = some 0 ∧
      s.core = some ⟨0, false, none, false⟩ ∧ 0 ∈ s.deletes ∧ NoResurrect s := by
  have hw : (run init trResetUndone).wiped = upd (fun _ => none) 0 (some 3) := rfl
  have hi : (run init trResetUndone).idb 0 = none := by decide
  refine ⟨run_reachable _ _ .init, hi, by rw [hw]; rfl, by decide, by decide, by decide, ?_⟩
  intro g b t hb ht
  rw [hw, upd_apply] at ht
  split at ht
  · subst_vars; rw [hi] at hb; cases hb
  · cases ht

open Ev in
/-- Close A, relaunch it: Resume is offered (the snapshot matches save:A).
    Within the toast's 8 s the player saves in game (rom.sav only; the 5 s
    flush has not run) and then taps Resume. At dd7ba741f the check compared
    with `save:A` alone, which still matched, so the older RAM was applied,
    marked dirty, and flushed over the newer save. The tap now also checks the
    live battery, `rom.sav`, and refuses: the newer save stays. -/
def trResumeOverUnflushed : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true, resume 0 true,             -- save v1 persisted
   close, resume 0 true, resume 0 true,               -- Close: snapshot (saveSig v1), persist, unlink
   launch 0 false, resume 0 true, resume 0 true, resume 0 true, -- relaunch; offer checks; toast
   play, frame,                                       -- in-game save v2 (rom.sav only)
   tapResume, resume 0 true,                          -- the tap's check: rom.sav is v2: refused
   frame]

theorem regress_resume_over_unflushed_save :
    let s := run init trResumeOverUnflushed
    Reachable s ∧ s.floor 0 = 2 ∧ s.idb 0 = some ⟨0, 1⟩ ∧ s.fs = some ⟨0, 2⟩ ∧
      s.resumes = [] ∧ Durable s 0 := by
  refine ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide, ?_⟩
  simp only [Durable]; decide

open Ev in
/-- Two persists of the same game race a full disk: the first put fails with
    QuotaExceededError; no other game has a checkpoint to give up, so
    dbPutRoomy awaits evictOldestRom; a newer save is persisted meanwhile; the
    eviction completes. At dd7ba741f the OLD bytes were then put again, over
    the newer ones (and uploaded); the retry now sees the later persist's
    number and gives way. (When a checkpoint is what gave way it did not,
    until 87eea59f: `regress_ckpt_evict_retry_writes_older_save`.) -/
def trQuotaPre : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick false,                           -- v1: put rejected (quota) -> evict
   play, frame, tick true, resume 1 true]             -- v2 persisted
open Ev in
def trQuotaPost : List Ev :=
  [resume 0 false,                                    -- no checkpoint freed: a ROM next
   resume 0 true]                                     -- eviction done: gives way

theorem regress_quota_retry_writes_older_save :
    (run init trQuotaPre).idb 0 = some ⟨0, 2⟩ ∧
    let s := run init (trQuotaPre ++ trQuotaPost)
    Reachable s ∧ s.idb 0 = some ⟨0, 2⟩ ∧ s.uploads = [(0, ⟨0, 2⟩)] ∧ s.pend = [] :=
  ⟨by decide, run_reachable _ _ .init, by decide, by decide, by decide⟩

open Ev in
/-- App start on a second device: a Drive pull is downloading game 0's newer
    save (it checked the guard before `await driveDownload`) when the player
    taps game 0. At dd7ba741f the game booted on the stale local save, the
    download landed in `save:0`, and the first 5 s flush (lastSaveSig was null
    at page start) wrote the stale bytes over it and queued them for Drive.
    Now the pull re-checks after the download and leaves the loaded game's
    save alone (Drive keeps the newer copy for the next pull), and the boot
    remembers the signature it installed, so the first flush writes nothing. -/
def trPullUnderLoaded : List Ev :=
  [pullStart 0, resume 0 true,                        -- an earlier sync left v1 here
   pullStart 0,                                       -- boot pull: v2 downloading
   launch 0 false, resume 1 true, resume 1 true,      -- tap game 0: boots on v1
   resume 0 true,                                     -- download lands: game 0 is loaded
   tick true, resume 0 true]                          -- first flush: nothing to write

theorem regress_pull_overwritten_by_stale_flush :
    let s := run init trPullUnderLoaded
    Reachable s ∧ s.idb 0 = some ⟨0, 1⟩ ∧ s.uploads = [] ∧ s.lastSig = some (0, ⟨0, 1⟩) ∧
      Durable s 0 := by
  refine ⟨run_reachable _ _ .init, by decide, by decide, by decide, ?_⟩
  simp only [Durable]; decide

/-! ## Unflushed RAM across a switch or a close

A paused core runs no frames, so RAM a state load gave it is dirty in the core
and not in `rom.sav`. The outgoing persist of a switch and the flush of a
close run while the game is still named, and flush the core first: that RAM
is what they store, under its own game. -/

/-- A switch's outgoing persist (loadRom 8038) stores the core's unflushed RAM
    under the outgoing game. -/
theorem switch_persists_dirty_ram {s : St} {i g a : Nat} {gb : Bool} {c : Core} {r : Bytes}
    (hi : s.pend[i]? = some (.loadPre g gb)) (hc : s.cur = some a) (hcore : s.core = some c)
    (hd : c.dirty = true) (hr : c.ram = some r) (hls : s.lastSig ≠ some (a, r)) :
    (step s (.resume i true)).idb a = some r ∧ (a, r) ∈ (step s (.resume i true)).writes := by
  simp [step, hi, resumeP, hc, persistCall, flushCore, hcore, hd, hr, hls, raise, push, upd]

/-- A close (unloadGame 9856) stores the core's unflushed RAM under its game. -/
theorem close_persists_dirty_ram {s : St} {i a : Nat} {td : Bool} {c : Core} {r : Bytes}
    (hi : s.pend[i]? = some (.unloadPre a true td)) (hc : s.cur = some a)
    (hcore : s.core = some c) (hd : c.dirty = true) (hr : c.ram = some r)
    (hls : s.lastSig ≠ some (a, r)) :
    (step s (.resume i true)).idb a = some r ∧ (a, r) ∈ (step s (.resume i true)).writes ∧
      (step s (.resume i true)).cur = none := by
  simp [step, hi, resumeP, hc, persistCall, flushCore, hcore, hd, hr, hls, raise, push, upd]

open Ev in
/-- Play A, save (persisted), save again, pause before the frame flushes it,
    close. The close's snapshot and flush write that RAM to `rom.sav` while A
    is still named, and the close stores it: `save:0` is the newest save. -/
def trCloseDirty : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true, resume 0 true,             -- v1 persisted
   play, pause,                                       -- v2 in the core only
   close, tick true,                                  -- the snapshot, and the persist it waits for
   resume 1 true, resume 0 true,                      -- both land
   resume 0 true]                                     -- the close

theorem regress_close_drops_dirty_ram :
    let s := run init trCloseDirty
    Reachable s ∧ s.idb 0 = some ⟨0, 2⟩ ∧ s.cur = none ∧ Prov s ∧ Durable s 0 := by
  refine ⟨run_reachable _ _ .init, by decide, by decide,
    provenance (run_reachable _ _ .init), ?_⟩
  simp only [Durable]; decide

/-! ## Import

`applyImportedSave` detaches the game (as Reset) before its put, and the reboot
installs the import. Before (and at dd7ba741f), the reboot first persisted
"the outgoing game": with the flush, the core's own RAM went over the
imported file and into `save:<g>`; and without it, the outgoing snapshot was
taken under the imported save's signature with the replaced battery in its
state, so Resume offered, and applied, the save just replaced. -/

open Ev in
def trImport : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true, resume 0 true,             -- v1 persisted
   hide, resume 0 true,                               -- a snapshot (v1)
   play, pause,                                       -- v2 in the core only
   importSave, resume 0 true,                         -- the import (v3): asked, Replace Save:
                                                      --   detached, put
   resume 0 true, resume 0 true,                      -- the reboot: dbGet, boot on v3
   resume 0 true, resume 0 true]                      -- the offer: v1's snapshot is not v3

theorem regress_import_survives_reboot :
    let s := run init trImport
    Reachable s ∧ s.idb 0 = some ⟨0, 3⟩ ∧ s.fs = some ⟨0, 3⟩ ∧ s.cur = some 0 ∧
      s.toast = none ∧ s.pend = [] ∧ Prov s :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide, by decide,
   provenance (run_reachable _ _ .init)⟩

/-! ## Import over a game loaded behind its dialog (found 2026-12-15, fixed in fe41c8ab)

Since 36e6c123 (the app's own dialog in place of `confirm()`),
`applyImportedSave` asks "Replace this game's save?" with `await askConfirm`.
The dialog does not stop a file drop, and `loadRom` does not close it: a ROM
dropped behind it boots. At 7d69f19a "Replace Save" then detached whatever
game was loaded and put the file under its name
(`bug_import_lands_on_other_game`). fe41c8ab takes `asked`, the game loaded
when it asks, and refuses the import unless that game is still the one
loaded (`importTail`); the same trace now ends with game 1's save untouched,
and `provenance` covers every import, its dialog included.
Test: web/tests/game-switch.test.mjs. -/

open Ev in
/-- Game 1 has a save. Game 0 runs, and the player picks a save file for it:
    the dialog names game 0. Behind it they drop game 1's ROM, which boots on
    its save; then they press "Replace Save". -/
def trImportBehind : List Ev :=
  [launch 1 false, resume 0 true, resume 0 true,      -- game 1 boots
   play, frame, tick true, resume 0 true,              -- and saves: save:1
   launch 0 false, resume 0 true, resume 0 true,       -- game 0 boots
   resume 0 true, resume 0 true,
   importSave,                                         -- the dialog asks (pend 0)
   launch 1 false, resume 1 true, resume 1 true,       -- game 1 dropped,
   resume 1 true, resume 1 true,                       -- boots behind it
   resume 0 true]                                      -- "Replace Save"

/-- Was `bug_import_lands_on_other_game`: game 0's file went into `save:1`,
    over game 1's own save (queued for Drive, and game 1 rebooted on it). Now
    the answer finds game 1 loaded, not game 0, and changes nothing (what
    is left waiting is game 1's own save-offer check). -/
theorem regress_import_lands_on_other_game :
    let s := run init (trImportBehind.take 13)
    let t := run init trImportBehind
    Reachable s ∧ s.cur = some 0 ∧ s.pend = [.importAsk 0] ∧
      Reachable t ∧ t.cur = some 1 ∧ t.idb 1 = some ⟨1, 1⟩ ∧ t.idb 0 = none ∧
      t.pend.length = 1 ∧ Prov t :=
  ⟨run_reachable _ _ .init, by decide, by decide, run_reachable _ _ .init, by decide, by decide,
    by decide, by decide, provenance (run_reachable _ _ .init)⟩

/-- The same answer with the game it named still loaded imports, as before. -/
theorem importAsk_named (s : St) (g : Nat) (c : Core) (h : s.cur = some g) (hc : s.core = some c) :
    (resumeP s (.importAsk g) true).idb g = some ⟨g, s.clock⟩ := by
  simp [resumeP, importTail, h, hc, push, raise, retire]

/-! ## A state's Delete behind its dialog (found by reading 2026-12-15, fixed in fe41c8ab)

The Save States window's Delete asks too, and at 7d69f19a deleted the slot of
whatever game was loaded by the answer. fe41c8ab takes the keys before it
asks (`slotDel`): the answer deletes the state it asked about. The model has
one slot per game (slot 0 stands for all nine). -/

/-- The answer deletes the asked game's state, and no other, whatever is loaded. -/
theorem slotDel_deletes_asked (s : St) (g g' : Nat) (hg : g' ≠ g) :
    (resumeP s (.slotDel g) true).slot g = none ∧
    (resumeP s (.slotDel g) true).slot g' = s.slot g' := by
  simp [resumeP, upd_apply, hg]

open Ev in
/-- Game 1 has a state in its slot; game 0 runs and has one too. Delete on
    game 0's slot asks; behind the question game 1 is dropped and boots; then
    "Delete". Game 1's state stays; game 0's goes. -/
def trSlotDelBehind : List Ev :=
  [launch 1 false, resume 0 true, resume 0 true, slotSave,   -- state:1
   launch 0 false, resume 0 true, resume 0 true, resume 0 true, resume 0 true, slotSave, -- state:0
   slotDelete,                                               -- asks about game 0 (pend 0)
   launch 1 false, resume 1 true, resume 1 true, resume 1 true, resume 1 true, -- game 1 boots behind it
   resume 0 true]                                            -- "Delete"

theorem regress_slot_delete_behind_dialog :
    let t := run init trSlotDelBehind
    Reachable t ∧ t.cur = some 1 ∧ t.slot 1 ≠ none ∧ t.slot 0 = none :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide⟩

/-! ## Reset, Delete and Import against a waiting quota retry

A persist waiting on a ROM eviction re-puts its bytes unless a later number
has been taken for the save (`persistSeq`). A delete of the save (Reset,
Delete) and an import take one. In each trace below no other game has a
checkpoint, so the first eviction frees nothing (`resume 0 false`) and the
ROM eviction is the one that waits. -/

open Ev in
/-- A persist of game 0's save is waiting on a quota eviction when the player
    resets game 0. The Reset took no number before, so the retry found itself
    the latest and put the wiped save back (`NoResurrect` failed); now it gives
    way. -/
def trQuotaReset : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true, play, frame, tick false,  -- v1: quota
   reset 0 false,                                     -- save:0 deleted, a number taken
   resume 0 false,                                    -- no checkpoint freed: a ROM next
   resume 1 true]                                     -- eviction done: gives way

theorem regress_quota_retry_resurrects_reset_save :
    let s := run init trQuotaReset
    Reachable s ∧ s.idb 0 = none ∧ s.wiped 0 = some 2 ∧ NoResurrect s := by
  have hw : (run init trQuotaReset).wiped = upd (fun _ => none) 0 (some 2) := rfl
  have hi : (run init trQuotaReset).idb 0 = none := by decide
  refine ⟨run_reachable _ _ .init, hi, by rw [hw]; rfl, ?_⟩
  intro g b t hb ht
  rw [hw, upd_apply] at ht
  split at ht
  · subst_vars; rw [hi] at hb; cases hb
  · cases ht

open Ev in
/-- The same with Delete (the game loaded: unloadGame, then the deletes). -/
theorem regress_quota_retry_resurrects_deleted_save :
    let s := run init [launch 0 false, resume 0 true, resume 0 true, play, frame, tick false,
                       delete 0, resume 1 true, resume 1 true, resume 0 false, resume 1 true]
    Reachable s ∧ s.idb 0 = none ∧ s.wiped 0 = some 2 :=
  ⟨run_reachable _ _ .init, by decide, by decide⟩

open Ev in
/-- ...and with an import: the import stands. -/
theorem regress_quota_retry_over_import :
    let s := run init [launch 0 false, resume 0 true, resume 0 true, play, frame, tick false,
                       importSave, resume 1 true, resume 0 false, resume 1 true]
    Reachable s ∧ s.idb 0 = some ⟨0, 2⟩ :=
  ⟨run_reachable _ _ .init, by decide⟩

/-! ## A quota retry after a checkpoint gave way (found at 03f88d6c, fixed in 87eea59f)

dbPutRoomy gives up other games' checkpoints before any ROM (6188-6191), and
puts again straight after (`continue`). At 03f88d6c its `superseded()` check
was asked only `if (freed && ...)`, and `freed` counts ROMs: the retry after a
checkpoint eviction put the old bytes back unasked. Now it is asked before
every retry (`retried`, 6174-6186), and each trace below, which ended with the
old save in `save:0`, ends safely (`retry_gives_way` covers every state).
Tests: web/tests/ckpt-evict.test.mjs. -/

open Ev in
/-- Was `bug_ckpt_evict_retry_writes_older_save`: as
    `regress_quota_retry_writes_older_save`, but the eviction the first put
    waits on frees another game's checkpoints. At 03f88d6c the older save went
    back over the newer one in `save:0` and was queued for Drive after it; now
    the retry gives way. -/
theorem regress_ckpt_evict_retry_writes_older_save :
    let s := run init (trQuotaPre ++ [resume 0 true])
    Reachable s ∧ s.idb 0 = some ⟨0, 2⟩ ∧ s.uploads = [(0, ⟨0, 2⟩)] ∧ s.pend = [] :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide⟩

open Ev in
/-- Was `bug_ckpt_evict_retry_undoes_reset`: a Reset while the first put
    waits on the checkpoint eviction. The retry used to put the wiped save
    back, and the Reset's reboot booted on it; now the game starts fresh. -/
def trCkReset : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true, play, frame, tick false,  -- v1: quota
   reset 0 false,                                     -- detached, save:0 deleted
   resume 0 true,                                     -- a checkpoint freed: gives way
   resume 0 true,                                     -- the rest of the deletes; the reboot
   resume 0 true]                                     -- the boot reads save:0

theorem regress_ckpt_evict_retry_undoes_reset :
    let s := run init trCkReset
    Reachable s ∧ s.idb 0 = none ∧ s.wiped 0 = some 2 ∧
      s.core = some ⟨0, false, none, false⟩ ∧ NoResurrect s := by
  have hw : (run init trCkReset).wiped = upd (fun _ => none) 0 (some 2) := rfl
  have hi : (run init trCkReset).idb 0 = none := by decide
  refine ⟨run_reachable _ _ .init, hi, by rw [hw]; rfl, by decide, ?_⟩
  intro g b t hb ht
  rw [hw, upd_apply] at ht
  split at ht
  · subst_vars; rw [hi] at hb; cases hb
  · cases ht

open Ev in
/-- Was `bug_ckpt_evict_retry_resurrects_deleted_save`: the same with Delete.
    The deleted game's save used to come back (and be queued for Drive). -/
theorem regress_ckpt_evict_retry_resurrects_deleted_save :
    let s := run init [launch 0 false, resume 0 true, resume 0 true, play, frame, tick false,
                       delete 0, resume 1 true, resume 1 true, resume 0 true]
    Reachable s ∧ s.idb 0 = none ∧ s.wiped 0 = some 2 ∧ (0, ⟨0, 1⟩) ∉ s.uploads :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide⟩

open Ev in
/-- Was `bug_ckpt_evict_retry_over_import`: the replaced save used to go back
    over the imported one, and the import's reboot booted on it. -/
theorem regress_ckpt_evict_retry_over_import :
    let s := run init [launch 0 false, resume 0 true, resume 0 true, play, frame, tick false,
                       importSave, resume 1 true, resume 0 true, resume 0 true, resume 0 true]
    Reachable s ∧ s.idb 0 = some ⟨0, 2⟩ ∧ s.core = some ⟨0, false, some ⟨0, 2⟩, false⟩ :=
  ⟨run_reachable _ _ .init, by decide, by decide⟩

/-! ## A checkpoint's session after its battery's persist (found at 03f88d6c, fixed in 87eea59f)

storeCheckpoint checks that no newer snapshot was taken and the session was
not deleted (`stale`, 8345-8347), then, when the battery it carries is not
stored yet, `await persistSave(...)` (8352). At 03f88d6c it then put the
session without asking again; a Main Menu, a hide, a close, a switch, a Reset
or a Delete in that await was overwritten or undone by the older moment. It
now asks again (8355). `session_newest_and_current` covers every state.
Tests: web/tests/ckpt-store.test.mjs. -/

open Ev in
/-- A checkpoint is taken a few seconds after an in-game save; its persist is
    in flight when the player goes to Main Menu (`hide`: persistAutoState
    takes the newer session, v2). Was `bug_ckpt_store_over_newer_session`:
    the checkpoint's session (v1) used to land over it. Now it is dropped. -/
def trCkOverNewer : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame,                                       -- in-game save v1, not yet persisted
   ckpt,                                              -- takeCheckpoint: the session at v1
   resume 0 true,                                     -- storeCheckpoint: v1 unstored: persist
   play, frame,                                       -- the game moves on (v2)
   tick true, hide,                                   -- Main Menu / hide: v2 persisted, the session at v2
   resume 1 true,                                     -- the checkpoint goes on: stale, dropped
   resume 1 true, resume 1 true]                      -- v2 stored, then its session

theorem regress_ckpt_store_over_newer_session :
    let s := run init trCkOverNewer
    Reachable s ∧ (s.auto 0).map Snap.saveSig = some (some ⟨0, 2⟩) ∧ s.snapTs 0 = 2 ∧
      SessInv s :=
  ⟨run_reachable _ _ .init, by decide, by decide,
   session_newest_and_current (run_reachable _ _ .init)⟩

open Ev in
/-- The same await against a Reset (the Reset deletes the session and bumps
    its epoch). Was `bug_ckpt_store_undoes_session_reset`: the checkpoint's
    put used to bring back the session from before the Reset. -/
def trCkReset2 : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, ckpt, resume 0 true,                  -- the checkpoint's persist in flight
   reset 0 false,                                     -- detached, save:0 deleted
   resume 2 true,                                     -- the session and checkpoints deleted; reboot
   resume 1 true]                                     -- the persist resolves: epoch moved, dropped

theorem regress_ckpt_store_undoes_session_reset :
    let s := run init trCkReset2
    Reachable s ∧ 0 ∈ s.deletes ∧ s.epoch 0 = 1 ∧ s.auto 0 = none ∧ s.ckpt 0 = none :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide⟩

/-- Taken and stored with nothing in between, a checkpoint's session and
    moment land (the common case). -/
theorem ckpt_stores_session_and_moment :
    let s := run init [.launch 0 false, .resume 0 true, .resume 0 true, .play, .frame,
                       .tick true, .resume 0 true, .ckpt, .resume 0 true, .resume 0 true,
                       .resume 0 true]
    Reachable s ∧ (s.auto 0).map Snap.saveSig = some (some ⟨0, 1⟩) ∧
      (s.ckpt 0).map Snap.saveSig = some (some ⟨0, 1⟩) :=
  ⟨run_reachable _ _ .init, by decide, by decide⟩

/-- ...and so does one whose battery had to be persisted first, with nothing
    landing in that await. -/
theorem ckpt_stores_after_its_persist :
    let s := run init [.launch 0 false, .resume 0 true, .resume 0 true, .play, .frame,
                       .ckpt, .resume 0 true, .resume 1 true, .resume 1 true]
    Reachable s ∧ s.idb 0 = some ⟨0, 1⟩ ∧ (s.auto 0).map Snap.saveSig = some (some ⟨0, 1⟩) ∧
      (s.ckpt 0).map Snap.saveSig = some (some ⟨0, 1⟩) :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide⟩

/-! ## Moments, played through -/

open Ev in
/-- Game 0 saves (v1), a checkpoint keeps that moment, and it saves again
    (v2). Save Center shows the moment; the player resumes it. -/
def trMoment : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true, resume 0 true,             -- v1 stored
   ckpt, resume 0 true, resume 0 true, resume 0 true, -- the moment, at v1
   play, frame, tick true, resume 0 true,             -- v2 stored
   moment 0 false, resume 0 true,                     -- shown, picked: the running game's session
   resume 0 true, resume 0 true]                      -- stored; prepareMoment

/-- The moment goes in with its own battery (a fresh version), and v2 is
    under `oldsave:0`. -/
theorem moment_resumed_past_a_save :
    let s := run init (trMoment ++ [.resume 0 true])
    Reachable s ∧ s.old 0 = some ⟨⟨0, 2⟩, 3⟩ ∧ s.idb 0 = some ⟨0, 2⟩ ∧
      s.core = some ⟨0, false, some ⟨0, 4⟩, true⟩ ∧ s.pend = [] :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide⟩

/-- Abandoned, or refused by the core: nothing under `oldsave:0`, as before,
    and v2 where it was. -/
theorem moment_abandoned_or_refused :
    let s := run init (trMoment ++ [.resume 0 false, .resume 0 true])
    let t := run init (trMoment ++ [.refuse 0, .resume 0 true])
    Reachable s ∧ s.old 0 = none ∧ s.idb 0 = some ⟨0, 2⟩ ∧ s.pend = [] ∧
      Reachable t ∧ t.old 0 = none ∧ t.idb 0 = some ⟨0, 2⟩ ∧ t.fs = some ⟨0, 2⟩ ∧ t.pend = [] :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, run_reachable _ _ .init, by decide,
    by decide, by decide, by decide⟩

/-- Abandoned after a pull kept a save of its own there: the pull's stays. -/
theorem moment_abandoned_after_other_writer :
    let s := run init (trMoment ++ [.keepOther 0 true, .resume 0 false, .resume 0 true])
    Reachable s ∧ s.old 0 = some ⟨⟨0, 4⟩, 4⟩ :=
  ⟨run_reachable _ _ .init, by decide⟩

/-! ## A stored save a later persist has passed

`persistSave` stops at "superseded" when a later number was taken while its
put ran, even though that put went in. The later writer is to remember its own
save, but if it is a persist that finds no room, the one stored is what Drive
is to have: so it is queued before it stops, unless a delete or an import took
the number. -/

open Ev in
/-- The 5 s autosave is storing v1 when the game saves again and the page is
    hidden: that persist (v2) finds no room, whatever gives way. -/
def trPassed : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true,                            -- v1: put accepted, awaiting it
   play, frame, tick false,                           -- v2: no room
   resume 0 true,                                     -- v1 is in, but v2 took the later number
   resume 0 false, resume 0 false]                    -- v2: nothing left to give: "full"

/-- `save:0` holds v1, and it is queued; the signature is forgotten, so the
    next autosave tries v2 again. -/
theorem regress_passed_save_not_queued :
    let s := run init trPassed
    Reachable s ∧ s.idb 0 = some ⟨0, 1⟩ ∧ s.uploads = [(0, ⟨0, 1⟩)] ∧ s.passed = [] ∧
      s.lastSig = none ∧ s.pend = [] :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide, by decide⟩

open Ev in
/-- The same put, and a Reset before it answers: the save is gone, its delete
    is Drive's, and nothing puts it back in the upload queue. -/
theorem retired_put_not_queued :
    let s := run init (trPassed.take 6 ++ [reset 0 false, resume 0 true])
    Reachable s ∧ s.idb 0 = none ∧ s.queued 0 = true ∧ s.uploads = [] ∧ s.passed = [(0, ⟨0, 1⟩)] :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide⟩

/-! ## A game started again while it runs

It plays on until the boot, and may store a save while `save:<g>` is read for
it. The read is made again until no number was taken during it. -/

/-- The boot happens only on a read no persist, delete or import of the save
    took a number during; else the save is read again, and nothing else
    moves. -/
theorem overtaken_read_is_made_again (s : St) (g : Nat) (gb : Bool) (v : Option Bytes) (q : Nat)
    (ok : Bool) :
    resumeP s (.loadRestore g gb v q) ok =
      if s.seq g = q then l4 s g gb v else push s (.loadRestore g gb (s.idb g) (s.seq g)) := rfl

open Ev in
/-- Game 0 runs on v1 and is started again; between the read and the boot it
    saves v2, which the settle watch stores. -/
def trRelaunch : List Ev :=
  [launch 0 false, resume 0 true, resume 0 true,
   play, frame, tick true, resume 0 true,             -- v1 stored
   launch 0 false, resume 0 true, resume 0 true,      -- started again: v1 read
   play, frame, tick true]                            -- v2's put issued

open Ev in
/-- It boots on v2, whichever of the two answers comes first, and the next
    autosave has nothing to write. -/
theorem regress_relaunch_overwrites_newer_save :
    let s := run init (trRelaunch ++ [resume 0 true])
    let a := run s [resume 0 true, resume 0 true, tick true]
    let b := run s [resume 1 true, resume 0 true, tick true]
    Reachable s ∧ s.idb 0 = some ⟨0, 2⟩ ∧ s.cur = some 0 ∧
      a.fs = some ⟨0, 2⟩ ∧ a.idb 0 = some ⟨0, 2⟩ ∧ a.lastSig = some (0, ⟨0, 2⟩) ∧
      b.fs = some ⟨0, 2⟩ ∧ b.idb 0 = some ⟨0, 2⟩ ∧ b.lastSig = some (0, ⟨0, 2⟩) :=
  ⟨run_reachable _ _ .init, by decide, by decide, by decide, by decide, by decide, by decide,
   by decide, by decide⟩

/-! ## The Drive pull against a Reset or a Delete

The pull's per-save write issues its put after an await. It re-checks that
the game is not loaded or loading (4445) and, since 6dd57564, that no delete
of the save is queued for Drive (4452): `resetGameSaves`,
`deleteGameEverywhere` and (since 87eea59f) `resetCurrentSaveFile` queue
theirs before they wipe. -/

open Ev in
/-- A Drive pull is downloading game 1's save when the player resets game 1
    (not loaded, so nothing to detach); the download lands. Before 6dd57564
    it wrote the old save back (the Drive deletes that Reset queued then
    removed Drive's copy, and the next sync's reconcile uploaded the
    resurrected local one). Now the write sees the queued delete and skips. -/
theorem regress_pull_resurrects_reset_save :
    let s := run init [pullStart 1, reset 1 false, resume 0 true, resume 0 true]
    Reachable s ∧ s.idb 1 = none ∧ s.wiped 1 = some 2 ∧ NoResurrect s := by
  have hw : (run init [pullStart 1, reset 1 false, resume 0 true, resume 0 true]).wiped =
      upd (fun _ => none) 1 (some 2) := rfl
  have hi : (run init [pullStart 1, reset 1 false, resume 0 true, resume 0 true]).idb 1 = none := by
    decide
  refine ⟨run_reachable _ _ .init, hi, by rw [hw]; rfl, ?_⟩
  intro g b t hb ht
  rw [hw, upd_apply] at ht
  split at ht
  · subst_vars; rw [hi] at hb; cases hb
  · cases ht

open Ev in
/-- The Saves panel's Reset (`resetCurrentSaveFile`) while a pull that started
    before the game was loaded is downloading its save. Was
    `bug_file_reset_undone_by_pull`: it queued its Drive deletes only after
    its awaits, during which the game is detached, so the download passed all
    three checks, was written back, and the Reset's reboot booted on it. The
    queue now goes in before the first await (1732-1734): the download is
    skipped and the game starts fresh. Test: web/tests/reset-pull.test.mjs. -/
def trFileResetPull : List Ev :=
  [pullStart 0,                                       -- a pull is downloading save:0
   launch 0 false, resume 1 true, resume 1 true,      -- the player taps game 0: it boots
   reset 0 true,                                      -- Saves panel: Reset (detached, queued, deleted)
   resume 0 true,                                     -- the download lands: skipped
   resume 0 true,                                     -- the deletes; the reboot
   resume 0 true]                                     -- the boot reads save:0

theorem regress_file_reset_undone_by_pull :
    let s := run init trFileResetPull
    Reachable s ∧ s.wiped 0 = some 2 ∧ s.idb 0 = none ∧
      s.core = some ⟨0, false, none, false⟩ ∧ NoResurrect s := by
  have hw : (run init trFileResetPull).wiped = upd (fun _ => none) 0 (some 2) := rfl
  have hi : (run init trFileResetPull).idb 0 = none := by decide
  refine ⟨run_reachable _ _ .init, by rw [hw]; rfl, hi, by decide, ?_⟩
  intro g b t hb ht
  rw [hw, upd_apply] at ht
  split at ht
  · subst_vars; rw [hi] at hb; cases hb
  · cases ht

open Ev in
/-- The game menu's Reset (`resetGameAction`) on the same trace was already
    safe: its queue goes in with the detach. -/
theorem reset_game_action_holds_off_pull :
    let s := run init [pullStart 0, launch 0 false, resume 1 true, resume 1 true,
                       reset 0 false, resume 0 true, resume 0 true, resume 0 true]
    Reachable s ∧ s.idb 0 = none ∧ s.core = some ⟨0, false, none, false⟩ :=
  ⟨run_reachable _ _ .init, by decide, by decide⟩

end WebState.SavePersistence
