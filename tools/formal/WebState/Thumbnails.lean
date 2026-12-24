-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/index.js: addRecentRom applyLibFilter buildTileMenuHead closeThumbsModal closeTileMenu emptyTileMenu framePictured thumbsCandidates thumbsAdvance deleteGameEverywhere deleteGameLocalData deleteKeys frameBlobFromFb getRomArt getRomFrame launchRom loadRom openThumbsOffer openTileMenu persistAutoState refreshHomeRecent removeGameFromDevice renameGame runThumbnailBatch setRomsSort showMainMenu storeLastFrame thumbsPictureOne togglePause unloadGame drawPausedHero copyFramebuffer pullSyncInner writeSyncBytes on:visibilitychange on:contextmenu

/-
# Thumbnails and library pictures (web/index.js)

The library tile's picture: the last screen a game showed ("frame:<name>",
a JPEG Blob) or its box art ("art:<name>"), fetched lazily by the grid and
by the per-game menu's head, shown through object URLs.

Modelled at dd7ba741f, with the load path as fixed by "web: a game is named
only once its core and save are in; loads and closes take a token"
(fd2dfd79); re-audited at 03f88d6c, and following the fix it led to
(bfe5d5c5); caught up to be44ad4c, at whose web/index.js every line number
is. What moved since the model was stamped (43e81209), and how the model
follows:
* the hide (`visibilitychange`, `pagehide`, `beforeunload`) stores the
  picture unforced since 43b30d1c: only a screen that changed since the last
  capture (`lastFrameSig`). That is the `hide` event, apart from `forced`
  (now only `saveToSlot`);
* `deleteGameEverywhere` queues every key's Drive delete before its wipe,
  and the pull skips, in the run that writes, a file whose delete is queued
  or whose game is in memory (6dd57564, before the stamp but not modelled
  then): `delQ`, `delSent`, and `pullWrite`'s checks;
* since bfe5d5c5 renameGame puts the name it renames away from in
  `renamedAway` (4858; out again on its rollback, 4960, a rename back into
  it, 4859, or a fresh import, 6452) and the pull's write segment skips a
  game in it (4503): `ren`;
* since be44ad4c a name also leaves `renamedAway` when another device's
  rename into it is applied (`applyRemoteRename` 4051) and at every
  `bumpRecentIndex` (6452: a download or a launch, not only an import). The
  model has neither a remote rename nor a download, and needs no change for
  the launch: a name enters `lib` only by `importGame` (which releases it)
  or as a rename's target (released at `renBegin`), and a renamed-away name
  leaves `lib` at `renMove` or is released by its rollback, so outside a
  rename no library game is in `ren`, and a launch (`loadBegin`, which needs
  `sess = .idle` and the game in `lib`) would release nothing. The case the
  release exists for, a game coming back under the name from Drive, is
  DriveLibrary's (`away_vacant`, `pullSave_writes_held`);
* `unloadGame({ picture: false })` (`takeHandoff`, a hand-off) captures
  nothing; `storeLastFrame` bails for a game whose session was refused as
  too new (`sessionHeldFor`, a boot screen). Both only remove a write (see
  Abstractions);
* `updatePausedCard` became the hero's paused mode, `drawPausedHero`
  (14003–14025), the same paint under the same label; the closed hero
  (`renderClosedHero`, 14033–14079) is a new reader, see Abstractions;
* behaviour-neutral here: the grid's add tile went, a tile's picture is
  decoded before the first render shows (`img.decode()`, `revealHome`), the
  tile menu reads two more things in its one `Promise.all`, `launchRom`
  awaits the session and its picture before `loadRom`, `deleteKeys` moves a
  session's epoch, `removeGameFromDevice` drops the checkpoints too,
  `writeSyncBytes` swallows a frame write that fails (a dropped write), and
  `persistAutoState` / the checkpoints write the session's picture
  ("sessionpic:"), which the grid and the menu never read.

Caught up to fe41c8ab (2026-12-15) from its last stamp (be44ad4c); the
line numbers elsewhere in this file are still be44ad4c's, and what follows
cites function names. What moved, and how the model follows:
* the batch (`runThumbnailBatch`, `thumbsPictureOne`, `thumbsAdvance`;
  c7f81957, e1212c91):
  the run starts at a second `coreTaken()` check, after its awaits (a
  Drive sign-in among them), refusing a game named or loading
  (`loadingName`); a DS load sets `loadingName` only after awaiting its
  core, BIOS and ROM, so `thumbStart` is allowed under a `.loadRestore`
  with nothing named (a superset). It sets `paused := true` (the frame loop
  keeps off the core the run steps). Candidates (`thumbsCandidates`) leave
  out DS games, games a run came up blank on and games with no ROM here or
  on Drive: `thumbStart skip`. A screen still blank after the boot and as
  long again gives no picture (`markThumbsBlank`): `thumbBlank`. The check
  before the framebuffer copy is now the last segment of `thumbsAdvance`,
  and the copy (`grab`) runs after `thumbsPictureOne` resumes from awaiting
  it: one microtask hop, in the same checkpoint (the segment ran from a
  MessageChannel message, an IndexedDB request's event or a download's
  resolution, none of which queues another chain's job), so no task, and no
  load's boot segment, runs between them;
  `thumbCapture` keeps them one event. The put still re-checks nothing, so
  `bug_thumbs_resurrects_frame` and `bug_thumbs_overwrites_frame` stand.
* the tile menu (f70bb721, caf1213f): `closeTileMenu` hides the menu and
  nulls `tileMenuFor` at once, but keeps the head and `tileMenuPicUrl` for
  its exit; `emptyTileMenu` revokes and clears them, from a timer
  (`menuArmed`, `menuEmpty`) or from `openTileMenu` once its reads are in
  (`openDone`). Every open now builds the head, the paused card's too (f70bb721). So
  `GInv.menuUrlOpen` is now "an unrevoked menu URL belongs to an open menu
  or to one whose emptying is armed": the property changed with the code
  (no URL outlives the exit, `no_url_leak` unchanged), it was not weakened
  to build. `bug_menu_revokes_displayed_url` stands (the menu trace's second
  open empties the first head before building its own).
* `loadRom` boots a DS game on the DS core (`ndsStart`) in the same segment
  that names it; `copyFramebuffer` (and `drawPausedHero`, which now uses it)
  reads the DS top screen while a DS game is named. `core` is the screen
  `copyFramebuffer` returns: a DS game's at its boot, the GB/GBA core's
  otherwise; with nothing named `core` is read only by the batch, which
  steps the GB/GBA core after its own `thumbInit`. A DS load that fails
  (the core, `ndsStart`, a ROM no longer stored) returns with nothing
  booted: `loadFail`.
* `refreshHomeRecent` leaves DS games out while DS beta is off
  (`renderStart hide`), and awaits `loadThumbsBlank` with one more gen
  check after `loadRomSizes`: no picture is read or painted between, so
  `.sizes g` stands for both waits and `renderCommit`'s check is the last.
* removing a write only: `storeLastFrame` bails on a blank screen, a DS
  switched off (`framePictured`'s `ndsOffFor`) and a faulted core
  (`faultStopped`), and awaits `clearThumbsBlank` after `markUpload`
  before its link settles (nothing between reads the chain but the
  `ready` waits and the head's `encodeDone`, both of which only wait);
  `persistAutoState` likewise; the pull skips games held back by a ROM
  name clash (`romClashHeld`) and, until 2bd23963, DS games (none on
  Drive; since then a DS game's picture comes down as any game's, one
  more instance of the pull's write), and may mark
  Drive's picture of the loaded game seen so the flush sends this
  device's (Drive's side, DriveLibrary/Handoff: the frame here does not
  change); the flush holds back a never-synced picture (Drive's side).
* behaviour-neutral here: `togglePause` and `showMainMenu` add the link
  redial's pause relay (no link session is modelled), `launchRom` returns
  during an update's reload, `addRecentRom` takes a `replace` flag (the
  same name, the same records: `importGame` already keeps the frame) and
  clears the blank mark, `applyLibFilter` animates, `openThumbsOffer` reads
  the Drive switch, `writeSyncBytes` cleans a state's metadata.
Not modelled: the blank marks themselves ("thumbsblank"), which only
decide candidates.

Checked again against 2bd23963 (2026-12-16, DS games sync to Drive):
`loadRom` no longer toasts that DS games stay here; `unloadGame` of a DS
game schedules a flush when files are queued (no picture work); the pull
writes a DS game's picture as any library game's (its write of
`frame:<name>`, for any name), and keeps a replaced save aside before its
save write (no picture work). None changes a writer, reader or object URL
modelled here.
Checked again against 53a5d16c (2026-12-16): the pull keeps no save aside
for a game loaded or loading when its download ends, and stamps a keep past
the record there: no picture work.
Followed to 0b731986b (the Save Center) and 62a2953bf. No event or step changed:
* `loadRom` and `unloadGame` store the outgoing session, and ask if it will not
  store (`flushOutgoingSession`), before the outgoing picture is taken: the
  segments `loadBegin` and `unloadBegin` start at are after the answer, while
  `currentOriginalName` is still the outgoing game's (a later load or close drops
  this one). A player who stays is a load or a close that never begins, and
  "Remove from this device" and a restore's Replace then stop too.
* `persistAutoState` writes the session's picture ("sessionpic:") only once the
  session is in, `showMainMenu` and the hide store the battery first, and a
  restore writes "sessionpic:" and the states' own thumbnails: no "frame:" or
  "art:" key (it queues the picture that is here for upload with the rest, as the
  Sync button does: `upQ` follows only pictures stored). A copy a restore makes takes the game's box art (`placeRom`), as an
  import does.
* `renameGame` ends a session still being stored under the old name
  (`retireSession`), as `deleteKeys` does: no picture of the library's.
* `openTileMenu` reads one record fewer in its one `Promise.all`; the row it was
  for is always there, as Save Center.
* `pullSyncInner` reads the library before it settles name clashes, and settles
  restored games too: one moves to a numbered name with its picture, or is held
  and its pictures skipped, as a clash (DriveLibrary).
Followed to fcf0c77cd. No event or step changed: a renamed game that never synced
gives its old name back once it has moved (out of `renamedAway`, its queued
deletes dropped), since a file of that name on Drive is another game's. The model
keeps the name in `ren` and `delQ`, which stops a picture of it from being written.
The code writes one a pull is downloading then: that of the account's game, whose
tile the same pull adds, so not an orphan.
Followed to 9b4be01fb. No event or step changed: a move aside also lists the
account's game of the old name here at once (a tile, as a pull adds), and a synced
picture no longer makes a rename one Drive hears of.

## Writers of "frame:<name>"
* `storeLastFrame` (6383–6405): copies the wasm framebuffer
  (`copyFramebuffer`, 6376–6382) and the name `currentOriginalName`
  synchronously, then on `frameStoreChain` (a FIFO promise chain) awaits
  `frameBlobFromFb` (canvas `toBlob`, 6348–6365) and then
  `dbPut(frameKey(name))` + `markUpload`. Callers: the 60 s tick (6408,
  only `!paused`), `visibilitychange` (16117), `pagehide` (16134),
  `beforeunload` (16103), unforced; `togglePause` (12158), `showMainMenu`
  (13638), `saveToSlot` (8074), `loadRom`'s outgoing capture (11756),
  `unloadGame` (14347), forced.
* `thumbsPictureOne` (14499–14546), one game of the "Library pictures, in
  one go" batch (`runThumbnailBatch`, 14548–14591).
* The Drive pull (4421–4510 → `writeSyncBytes`, 3267–3272), for every
  library game whose remote frame changed.

## Readers / object URLs
* `refreshHomeRecent` (7260–7467): `homeRenderGen` (6614) generation,
  `homeArtUrls` (6611) array of the committed render's URLs, per-tile
  `getRomFrame(..) → showPicture || getRomArt(..) → showPicture` (7353–7369),
  one `replaceChildren` commit then revoke the old array (7449–7457). Sort
  (`setRomsSort`, 1829) re-renders; the filter (`applyLibFilter`, 1925) only
  toggles `hidden` and never touches a picture, so it is not an event here.
* The menu head `buildTileMenuHead`: `tileMenuPicUrl`, guarded by
  `tileMenuFor !== name`; `emptyTileMenu` revokes it (its timer after
  `closeTileMenu`, or `openTileMenu`); `openTileMenu` closes, awaits,
  empties, then sets `tileMenuFor`.
* The paused hero `drawPausedHero` (14003–14025) paints the framebuffer
  synchronously under `currentOriginalName`'s label (no URL).

## How the model follows the method
Every `await` above is a split point; pending work is state:
`chain` (the frame store chain), `sess` (loadRom / unloadGame / renameGame
suspended at an await), `pulls` (Drive downloads in flight), `tJob` (the
batch's game in flight), `renders` (refreshHomeRecent suspended at one of its
three awaits), each tile's `fetch` stage (its IndexedDB read in flight), the
menu's `opens` and each menu picture element's `fetch`.

**IndexedDB.** `dbGet` / `dbPut` / `dbDelete` each open their own
transaction synchronously (561–585), all on the one store "blobs". A
read-only transaction sees every read-write transaction created before it
and none created after, so a read is modelled as taking its value *when it
is issued* (the snapshot is carried in the pending continuation) and a write
as taking effect *when it is issued*; the resolutions then fire in any order.
Arbitrary order over-approximates the browser (which in practice delivers in
issue order), so every invariant below holds a fortiori; every `bug_*` trace
was checked by hand to also respect issue order (see the report per bug).

**Pixels.** A picture is `Pic`: `owner` = the game whose screen the pixels
are, `stamp` = unique capture order. `core` is the game whose framebuffer
`wasm_fb_ptr` returns (the core `initFromEmscripten` last loaded; it is left
in place by `unloadGame` and by the batch, 14330–14332, 14395). A rename
relabels `owner` (the same game under a new name) – a modelling device only.

**Fixes.** `step` takes `fix : Bool`. `fix = false` is the code as it is;
`fix = true` adds the three smallest changes proposed in the report:
(1) `storeLastFrame`/`drawPausedHero` bail unless the core holds
`currentOriginalName` (a JS `fbGame` set right after `initFromEmscripten`)
-- no longer needed: loadRom now names a game only in the segment that
boots it (the load events of `step`, both `fix`), and `fix1_redundant`
proves the guard never fires;
(2) a synchronous `goneNames` set, filled at the start of delete and rename,
emptied by an import / a rename onto the name, checked right before every
frame `dbPut` (the chain, the batch, the pull; the pull's check of the
delete queue covers a delete, `renamedAway` a rename, so the code now does
this for the pull: `regress_pull_after_rename_orphans_frame`);
(3) the batch writes with `store.add` (fails if a frame already exists), and
the menu paints only into a still-connected `pic`.
`gone` is maintained in both models but only consulted when `fix`.

## Abstractions (and why they do not affect the properties)
* Game names are `Nat`; the IndexedDB value is abstracted to its `Pic`.
* `lastFrameSig` (the unforced stores' "unchanged" skip) is kept only where
  it decides: an unforced store (`tick`, `hide`) happens while not `paused`
  (frames run, so the screen moves) and not while paused, because the
  player's pause (`pause`: Main Menu, the pause button) force-stores the
  screen it stops on and no frame runs until `resume`. Running, a store of
  an unchanged screen is kept (more stores = more behaviours). Pausing
  overlays that set `paused` without a store (modals, the update's wait)
  are not modelled: here the game runs on under them, which stores more.
* `frameBlobFromFb` resolving `null`, quota aborts, a frame write
  `writeSyncBytes` swallows, `storeLastFrame`'s bail for a held session
  (`sessionHeldFor`) and `takeHandoff`'s `unloadGame({ picture: false })`
  (an `unloadBegin` whose capture writes nothing) are dropped: they only
  remove a write.
* `sess` allows one of loadRom / unloadGame / renameGame at a time (the UI
  runs them one after another); `delKeys`/`importGame`/`thumbStart` need it
  idle. `loadBegin b` needs `b` in the library and not mid-delete (the ROM
  record is deleted first — `perGameKeys` lists it first, 1685 — so
  `launchRom` finds no bytes).
* The thumbs modal is focus-trapped over the library and the paused hero
  (`openThumbsOffer` 14437–14444, `trapFocus`); closing it cancels the run
  (`closeThumbsModal` 14429–14433). So `unloadBegin`, `renBegin`, `openStart` need the modal
  down (`modalUp`). `loadBegin` and `delKeys` are NOT gated (a Drive download
  finishing launches; a pull's tombstone deletes).
* `renameGame`'s reads before its detach are merged into `renBegin`
  (captures before it are equivalent); a collision at `dbMoveKeys` time
  rolls back whole (`dbMoveKeys` aborts on an occupied target, 621–668).
* `deleteGameEverywhere` = `delKeys` (`markDelete` of every key, then the
  `deleteKeys` loop; a write landing between its individual deletes is
  deleted anyway) then `delRecent` (the "recent" put with the tombstone).
  The pull's tombstone path (4326) wipes without queueing deletes, but it
  runs inside a pull before that pull's frames pass, which skips a game no
  longer in the merged library, and pulls run one at a time
  (`runExclusive`): no frame download of that game is in flight, so the
  delete queue it sets here never stops a write a browser would make.
* Drive: the frame upload queue `upQ` (`syncState.queueUp ∋ frame:n`), to
  show what a resurrected frame does next, and the delete queue `delQ`,
  which the pull reads; a flush sends a delete (`delSent`) only with no pull
  download in flight (flush and pull are exclusive). The pull's own
  library commit (4537) belongs to the Drive-library machine; its frame
  loop is modelled with the local library standing in for `lib.recents`.
* The batch's per-chunk checks (14528) are merged into the one in the capture
  segment (14535): one check instead of many allows more interleavings.
* Every menu open builds a head, the paused card's too (since f70bb721 the
  code does the same).
* The closed hero (`renderClosedHero`) draws a `createImageBitmap` of the
  session's picture, the frame or the art onto a canvas (no object URL),
  read by its own name under its own generation (`heroGen`); what it shows
  is `Handoff`'s. Its reads are of the game's own keys, so
  `fixed_frame_is_its_game` carries over to it.
* A revoked blob URL on an <img> that already decoded may keep painting in
  some engines; "shown while revoked" is the property, not "broken image".

Checked again 2026-12-16: `pullSyncInner`'s rename pass may move a game here
that is another game than the one renamed to a numbered name, as the
clash settling does (its picture with it; Drive's side, DriveLibrary), and
its hand-off skips a game held by a name clash (Handoff): no picture this
model follows is written differently.
-/

namespace WebState.Thumbnails

/-! ## Values -/

/-- A picture's pixels: whose screen, and when captured. -/
structure Pic where
  owner : Nat
  stamp : Nat
  deriving DecidableEq, Repr

/-- The IndexedDB key a picture was read from. -/
inductive Key where
  | frame (n : Nat)
  | art (n : Nat)
  deriving DecidableEq, Repr

def Key.game : Key → Nat
  | .frame n => n
  | .art n => n

/-- Which array an object URL was pushed to: a render's `artUrls` (which
becomes `homeArtUrls` on commit), or `tileMenuPicUrl`. -/
inductive Arr where
  | grid (g : Nat)
  | menu
  deriving DecidableEq, Repr

structure Url where
  pic : Pic
  key : Key
  arr : Arr
  revoked : Nat   -- how many times URL.revokeObjectURL was called on it
  deriving DecidableEq, Repr

/-- A picture element's lazy fetch: `getRomFrame` in flight (with the value
its transaction will return), then `getRomArt` in flight, then settled. -/
inductive Fetch where
  | frameWait (snap : Option Pic)
  | artWait (snap : Option Pic)
  | done
  deriving DecidableEq, Repr

/-- A `.home-tile` built by one render (7319–7443). -/
structure Tile where
  gen : Nat           -- the closure's `gen`
  name : Nat          -- the closure's `romName`
  img : Option Nat    -- the URL its <img> shows
  fetch : Fetch
  deriving DecidableEq, Repr

/-- A `.tile-menu-pic` span built by `buildTileMenuHead` (6879–6899). -/
structure MPic where
  name : Nat
  img : Option Nat
  fetch : Fetch
  deriving DecidableEq, Repr

/-- `refreshHomeRecent` suspended at `getRecentMeta` (7262, before `++gen`),
at `dbKeys` (7298) or at `loadRomSizes` (7308). -/
inductive RStage where
  | pending
  | keys (g : Nat)
  | sizes (g : Nat)
  deriving DecidableEq, Repr

structure Render where
  roms : List Nat
  stage : RStage
  deriving DecidableEq, Repr

/-- A `frameStoreChain` link: name + pixels copied at call time; `put` once
`toBlob` called back and `dbPut` was issued. -/
structure Job where
  name : Nat
  pic : Pic
  put : Bool
  deriving DecidableEq, Repr

/-- The session transition in flight. `Option Nat` is the stamp of the
frame capture it awaits (`none`: storeLastFrame bailed, nothing awaited). -/
inductive Sess where
  | idle
  | loadOut (b : Nat) (w : Option Nat)   -- loadRom, awaiting outgoing store (11754–11758)
  | loadRestore (b : Nat)                -- loadRom, awaiting dbGet(save:b) (11765)
  | unloading (w : Option Nat)           -- unloadGame, awaiting its store (14347)
  | renaming (x y : Nat) (loaded : Bool) -- renameGame, awaiting dbMoveKeys (4955)
  deriving DecidableEq, Repr

/-- loadRom awaiting `dbGet(save:b)` (or, for a DS game, its core, BIOS
and ROM before that). -/
def Sess.restoring : Sess → Bool
  | .loadRestore _ => true
  | _ => false

/-- The batch's game in flight: booting/stepping (`enc = none`) or encoded. -/
structure TJob where
  name : Nat
  enc : Option Pic
  deriving DecidableEq, Repr

/-! ## State -/

structure State where
  -- IndexedDB
  lib : List Nat                       -- "recent" (names only)
  frame : Nat → Option Pic             -- "frame:<n>"
  art : Nat → Option Pic               -- "art:<n>"
  upQ : Nat → Bool                     -- syncState.queueUp ∋ "frame:<n>"
  delQ : Nat → Bool                    -- syncState.queueDel ∋ "frame:<n>"
  ren : Nat → Bool                     -- renamedAway ∋ n
  -- the session
  cur : Option Nat                     -- currentOriginalName (∧ currentRomName)
  core : Option Nat                    -- whose framebuffer wasm_fb_ptr returns
  paused : Bool                        -- paused
  card : Option (Nat × Nat)            -- #home-paused: (label, pixel owner)
  sess : Sess
  chain : List Job                     -- frameStoreChain
  clock : Nat                          -- capture stamps
  gone : Nat → Bool                    -- (fix) goneNames
  delPending : List Nat                -- deleteGameEverywhere between its deletes and its "recent" put
  -- Drive pull: frame downloads in flight (4421–4510)
  pulls : Nat → Option (Nat × Pic)
  nPulls : Nat
  -- the batch (thumbsRun, 14413)
  tRun : Bool
  tCancel : Bool                       -- run.cancelled
  tCands : List Nat                    -- cands, from the index i on
  tJob : Option TJob
  clobbered : Bool                     -- ghost: the batch overwrote an existing frame
  -- the grid
  gen : Nat                            -- homeRenderGen
  shown : Nat                          -- gen of the tiles in #home-recent
  homeGen : Nat                        -- gen of the artUrls array homeArtUrls is
  renders : Nat → Option Render
  nRenders : Nat
  tiles : Nat → Option Tile
  nTiles : Nat
  urls : Nat → Option Url              -- every object URL ever created
  nUrls : Nat
  wsc : Bool                           -- ghost: a frame/art record changed since the last commit
  -- the per-game menu
  menuOpen : Bool                      -- !tileMenu.hidden
  menuFor : Option Nat                 -- tileMenuFor
  menuHead : Option Nat                -- the .tile-menu-pic attached in #tile-menu-head
  menuUrl : Option Nat                 -- tileMenuPicUrl
  menuArmed : Bool                     -- tileMenuEmptyTimer armed (closeTileMenu → emptyTileMenu)
  opens : Nat → Option Nat             -- openTileMenu awaiting Promise.all (6954)
  nOpens : Nat
  mpics : Nat → Option MPic
  nPics : Nat

def init : State where
  lib := []
  frame := fun _ => none
  art := fun _ => none
  upQ := fun _ => false
  delQ := fun _ => false
  ren := fun _ => false
  cur := none
  core := none
  paused := false
  card := none
  sess := .idle
  chain := []
  clock := 0
  gone := fun _ => false
  delPending := []
  pulls := fun _ => none
  nPulls := 0
  tRun := false
  tCancel := false
  tCands := []
  tJob := none
  clobbered := false
  gen := 0
  shown := 0
  homeGen := 0
  renders := fun _ => none
  nRenders := 0
  tiles := fun _ => none
  nTiles := 0
  urls := fun _ => none
  nUrls := 0
  wsc := false
  menuOpen := false
  menuFor := none
  menuHead := none
  menuUrl := none
  menuArmed := false
  opens := fun _ => none
  nOpens := 0
  mpics := fun _ => none
  nPics := 0

/-! ## Events -/

inductive Ev where
  -- session and frame capture
  | loadBegin (b : Nat)   -- loadRom 11732–11756 (to the outgoing store's await)
  | loadOutDone           -- loadRom 11757–11765: outgoing store and save awaited; dbGet(save:b) issued
  | loadInit              -- loadRom 11766–11834: dbGet resolved, initFromEmscripten, names
  | loadFail              -- loadRom: a DS game whose core, BIOS read or ROM fails (or ndsStart refuses): returns
  | unloadBegin           -- unloadGame 14336–14347 (Close, and Delete/Remove of the loaded game)
  | unloadFinish          -- unloadGame 14348–14381
  | tick                  -- setInterval 6408
  | hide                  -- visibilitychange 16117 / pagehide 16134 / beforeunload 16103 (unforced)
  | forced                -- saveToSlot 8074
  | pause                 -- showMainMenu 13625–13652 / togglePause 12156–12158 (+ drawPausedHero)
  | resume                -- resumeGame
  | encodeDone            -- chain head: toBlob called back → dbPut issued (6397–6399)
  | putDone               -- chain head: dbPut resolved → markUpload (6400)
  -- library
  | importGame (n : Nat)  -- addRecentRom 6495–6510 (ROM, art, index)
  | delKeys (n : Nat)     -- deleteGameEverywhere 4729–4730 (markDelete each key, deleteGameLocalData) / pull tombstone 4326
  | delRecent (n : Nat)   -- deleteGameEverywhere 4733–4745 ("recent" put, the tombstone)
  | delSent (n : Nat)     -- flushSyncInner 3886–3906: a flush sends the delete
  | renBegin (x y : Nat)  -- renameGame 4843–4866
  | renMove               -- renameGame 4938–4976 (dbMoveKeys, one transaction)
  | removeLocal (n : Nat) -- removeGameFromDevice 4705–4707 (art goes, frame stays)
  | pullList (n : Nat)    -- pull 4421–4428, 4455–4463: frame listed, download issued
  | pullWrite (i : Nat)   -- pull 4488–4510: download resolved, checks, writeSyncBytes
  -- the batch
  | thumbStart (skip : List Nat) -- runThumbnailBatch, its second coreTaken check: thumbsRun, paused := true
  | thumbInit             -- thumbsPictureOne 14499–14519 (check, initFromEmscripten)
  | thumbCapture          -- thumbsPictureOne 14520–14540 (last check, framebuffer copy, toBlob issued)
  | thumbPut              -- thumbsPictureOne 14541–14545 (dbPut, markUpload)
  | thumbBlank            -- thumbsPictureOne: still blank after the boot and as long again (markThumbsBlank)
  | thumbCancel           -- closeThumbsModal 14429 / Stop 14594
  | thumbEnd              -- runThumbnailBatch finally 14580–14584
  -- the grid
  | renderStart (hide : List Nat) -- refreshHomeRecent (getRecentMeta issued; `hide`: DS games, DS beta off)
  | renderMeta (i : Nat)  -- 7263–7298 (++homeRenderGen; empty-library branch; dbKeys issued)
  | renderKeys (i : Nat)  -- 7300–7308 (gen check; refreshHero; loadRomSizes)
  | renderCommit (i : Nat) -- 7309–7466 (gen check; tiles + fetches; commit; revoke old array)
  | fetchFrame (t : Nat)  -- 7365–7367: getRomFrame resolved → showPicture || getRomArt
  | fetchArt (t : Nat)    -- 7367: getRomArt resolved → showPicture
  -- the menu
  | openStart (n : Nat)   -- openTileMenu 6952–6955 (closeTileMenu, Promise.all issued)
  | openDone (i : Nat)    -- openTileMenu 6956–6982 (tileMenuFor, buildTileMenuHead issues getRomFrame)
  | menuClose             -- closeTileMenu: hidden, tileMenuFor := null, emptyTileMenu's timer armed
  | menuEmpty             -- emptyTileMenu from its timer (MOTION.base after the close)
  | mFetchFrame (e : Nat) -- 6888: getRomFrame resolved → frame || getRomArt
  | mFetchArt (e : Nat)   -- 6889–6898: blob → revoke old, create, paint
  deriving DecidableEq, Repr

/-! ## Step -/

def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α :=
  fun m => if m = k then v else f m

theorem ifn {c : Prop} [Decidable c] (h : ¬c) {α : Sort _} {t e : α} :
    (if c then t else e) = e := by simp [h]

theorem ifp {c : Prop} [Decidable c] (h : c) {α : Sort _} {t e : α} :
    (if c then t else e) = t := by simp [h]

@[simp] theorem upd_apply {α : Type} (f : Nat → α) (k : Nat) (v : α) (m : Nat) :
    upd f k v m = if m = k then v else f m := rfl

def modalUp (s : State) : Bool := s.tRun && !s.tCancel

/-- `storeLastFrame` (6383–6405), the synchronous part: copy the framebuffer
and the name, append a link to the chain. Returns the stamp awaited. -/
def storeFrame (fix : Bool) (s : State) : State × Option Nat :=
  match s.cur, s.core with
  | some g, some c =>
    if fix && c != g then (s, none)
    else ({ s with chain := s.chain ++ [⟨g, ⟨c, s.clock⟩, false⟩], clock := s.clock + 1 },
          some s.clock)
  | _, _ => (s, none)

/-- The awaited chain promise has settled: no link at or before it is left. -/
def ready (s : State) : Option Nat → Bool
  | none => true
  | some v => s.chain.all (fun j => decide (v < j.pic.stamp))

/-- `drawPausedHero` (14003–14025). -/
def cardOf (fix : Bool) (s : State) : Option (Nat × Nat) :=
  match s.cur, s.core with
  | some g, some c => if fix && c != g then none else some (g, c)
  | _, _ => none

/-- Revoke every URL in the array `a` (`homeArtUrls.forEach(revoke)`). -/
def revokeArr (a : Arr) (urls : Nat → Option Url) : Nat → Option Url :=
  fun u => (urls u).map (fun r => if r.arr = a then { r with revoked := r.revoked + 1 } else r)

/-- Revoke one URL, if any (`if (tileMenuPicUrl) URL.revokeObjectURL(..)`). -/
def revokeOne (o : Option Nat) (urls : Nat → Option Url) : Nat → Option Url :=
  fun u => if o = some u then (urls u).map (fun r => { r with revoked := r.revoked + 1 }) else urls u

/-- `closeTileMenu`: since caf1213f the menu hides at once and keeps its
rows (the head included) and `tileMenuPicUrl` for its exit; the timer
`tileMenuEmptyTimer` empties it `MOTION.base` later. -/
def closeMenu (s : State) : State :=
  if s.menuOpen then
    { s with menuOpen := false, menuFor := none, menuArmed := true }
  else s

/-- `emptyTileMenu`: the timer cleared, the head emptied, `tileMenuPicUrl`
revoked (if any) and cleared. Run by the timer and by `openTileMenu` once
its reads are in. -/
def emptyMenu (s : State) : State :=
  { s with menuHead := none, menuUrl := none, menuArmed := false,
           urls := revokeOne s.menuUrl s.urls }

def relabel (x y : Nat) (m : Nat) : Nat := if m = x then y else m

/-- The tiles one render builds, at indices `base ..< base + roms.length`,
each with its `getRomFrame` issued now (7365). -/
def mkTiles (s : State) (g : Nat) (roms : List Nat) : Nat → Option Tile :=
  fun t =>
    if s.nTiles ≤ t ∧ t < s.nTiles + roms.length then
      some ⟨g, roms.getD (t - s.nTiles) 0, none, .frameWait (s.frame (roms.getD (t - s.nTiles) 0))⟩
    else s.tiles t

/-- `showPicture` succeeding (7353–7364): a URL into this render's array,
the tile's <img>. -/
def paintTile (s : State) (t : Nat) (tile : Tile) (p : Pic) (k : Key) : State :=
  { s with urls := upd s.urls s.nUrls (some ⟨p, k, .grid tile.gen, 0⟩),
           nUrls := s.nUrls + 1,
           tiles := upd s.tiles t (some { tile with img := some s.nUrls, fetch := .done }) }

/-- The menu head's `.then((blob) => ..)` (6889–6898). -/
def paintMenu (fix : Bool) (s : State) (e : Nat) (mp : MPic) (p : Pic) (k : Key) : State :=
  let s1 := { s with mpics := upd s.mpics e (some { mp with fetch := .done }) }
  if s.menuFor = some mp.name ∧ (fix = false ∨ s.menuHead = some e) then
    { s1 with urls := upd (revokeOne s.menuUrl s.urls) s.nUrls (some ⟨p, k, .menu, 0⟩),
              menuUrl := some s.nUrls, nUrls := s.nUrls + 1,
              mpics := upd s.mpics e (some { mp with img := some s.nUrls, fetch := .done }) }
  else s1

def step (fix : Bool) (s : State) : Ev → State
  -- loadRom 11732–11756: with a game in, persistAutoState then storeLastFrame
  -- (the outgoing picture) is awaited; with none, straight to 11763. (The load
  -- path, loadBegin/loadOutDone/loadInit, is as of the commit "web: a game is
  -- named only once its core and save are in; loads and closes take a token";
  -- at dd7ba741f the names switched before `await restoreSave`.)
  | .loadBegin b =>
    if s.sess = .idle ∧ b ∈ s.lib ∧ b ∉ s.delPending then
      match s.cur with
      | some _ => let r := storeFrame fix s; { r.1 with sess := .loadOut b r.2 }
      | none => { s with sess := .loadRestore b }
    else s
  -- loadRom 11757–11765: persistSave awaited; `await dbGet(save:b)`. The
  -- outgoing game stays named (and paused as it was) until the boot.
  | .loadOutDone =>
    match s.sess with
    | .loadOut b w => if ready s w then { s with sess := .loadRestore b } else s
    | _ => s
  -- loadRom 11766–11834: initFromEmscripten, and in the same segment
  -- currentRomName/currentOriginalName := b, lastFrameSig := null, paused := false.
  | .loadInit =>
    match s.sess with
    | .loadRestore b => { s with core := some b, cur := some b, paused := false, sess := .idle }
    | _ => s
  -- loadRom, a DS game: `loadNdsCore` throws, `ndsStart` refuses, or the ROM
  -- is no longer stored; it returns with nothing booted or named (the
  -- outgoing game, if any, stays named on its own core).
  | .loadFail =>
    match s.sess with
    | .loadRestore _ => { s with sess := .idle }
    | _ => s
  -- unloadGame 14336–14347: await storeLastFrame({force:true}).
  | .unloadBegin =>
    if s.sess = .idle ∧ s.cur.isSome ∧ modalUp s = false then
      let r := storeFrame fix s; { r.1 with sess := .unloading r.2 }
    else s
  -- unloadGame 14348–14381: names := null, paused := true; the core stays.
  | .unloadFinish =>
    match s.sess with
    | .unloading w => if ready s w then { s with cur := none, paused := true, sess := .idle } else s
    | _ => s
  -- 6408: setInterval(() => { if (!paused) storeLastFrame(); }, FRAME_TICK_MS)
  | .tick => if s.paused = false then (storeFrame fix s).1 else s
  -- visibilitychange 16108–16118 / pagehide 16123–16141 / beforeunload
  -- 16082–16105: storeLastFrame() unforced (since 43b30d1c), which skips a
  -- screen unchanged since the last capture: a paused one (see Abstractions).
  | .hide => if s.paused = false then (storeFrame fix s).1 else s
  -- saveToSlot 8074: storeLastFrame({force:true}) whatever `paused` says.
  | .forced => (storeFrame fix s).1
  -- showMainMenu 13625–13652 / togglePause 12156–12158.
  | .pause =>
    if s.cur.isSome then
      let s2 := (storeFrame fix { s with paused := true }).1
      { s2 with card := cardOf fix s2 }
    else s
  | .resume => if s.cur.isSome then { s with paused := false } else s
  -- 6397–6399: the head link's toBlob called back; dbPut issued.
  -- (fix: skip the write if the name has gone.)
  | .encodeDone =>
    match s.chain with
    | j :: rest =>
      if j.put then s
      else if fix && s.gone j.name then { s with chain := rest }
      else { s with frame := upd s.frame j.name (some j.pic), wsc := true,
                    chain := { j with put := true } :: rest }
    | [] => s
  -- 6400: markUpload(frameKey(name)); the link settles.
  | .putDone =>
    match s.chain with
    | j :: rest => if j.put then { s with chain := rest, upQ := upd s.upQ j.name true } else s
    | [] => s
  -- addRecentRom 6495–6510 (bumpRecentIndex: renamedAway loses n, 6452).
  | .importGame n =>
    if s.sess = .idle ∧ n ∉ s.delPending then
      { s with lib := if n ∈ s.lib then s.lib else n :: s.lib,
               art := upd s.art n (some ⟨n, s.clock⟩), clock := s.clock + 1,
               gone := upd s.gone n false, ren := upd s.ren n false, wsc := true }
    else s
  -- deleteGameEverywhere 4729–4730: markDelete of every key (queueUp loses
  -- it, queueDel gains it), then deleteGameLocalData → deleteKeys (rom, art,
  -- frame, ...). deleteGameAction (2154) unloads a loaded game first; the
  -- pull's tombstone path (4324–4326, no markDelete) skips a loaded one.
  | .delKeys n =>
    if s.sess = .idle ∧ s.cur ≠ some n ∧ n ∉ s.delPending then
      { s with frame := upd s.frame n none, art := upd s.art n none, wsc := true,
               gone := upd s.gone n true, delPending := n :: s.delPending,
               upQ := upd s.upQ n false, delQ := upd s.delQ n true }
    else s
  -- deleteGameEverywhere 4733–4745: "recent" without it, and the tombstone.
  | .delRecent n =>
    if n ∈ s.delPending then
      { s with lib := s.lib.filter (· ≠ n), delPending := s.delPending.filter (· ≠ n) }
    else s
  | .delSent n =>
    if (List.range s.nPulls).all (fun i => (s.pulls i).isNone) then
      { s with delQ := upd s.delQ n false }
    else s
  -- renameGame 4843–4866: renamedAway gains x and loses y (4858–4859); a
  -- loaded game is detached (currentOriginalName := null).
  | .renBegin x y =>
    if s.sess = .idle ∧ modalUp s = false ∧ x ∈ s.lib ∧ x ≠ y ∧ x ∉ s.delPending ∧ y ∉ s.delPending then
      let l := decide (s.cur = some x)
      { s with cur := if l then none else s.cur, gone := upd s.gone x true,
               ren := upd (upd s.ren x true) y false, sess := .renaming x y l }
    else s
  -- renameGame 4938–4976: dbMoveKeys moves every key and "recent" in one
  -- transaction; a collision aborts it whole, the session is put back and x
  -- leaves renamedAway (4960).
  | .renMove =>
    match s.sess with
    | .renaming x y l =>
      if y ∈ s.lib ∨ (s.frame y).isSome ∨ (s.art y).isSome then
        { s with cur := if l then some x else s.cur, gone := upd s.gone x false,
                 ren := upd s.ren x false, sess := .idle }
      else
        let rl := relabel x y
        { s with
          frame := upd (upd s.frame y ((s.frame x).map fun p => { p with owner := rl p.owner })) x none,
          art := upd (upd s.art y ((s.art x).map fun p => { p with owner := rl p.owner })) x none,
          lib := y :: s.lib.filter (· ≠ x),
          core := s.core.map rl,
          card := s.card.map (fun c => (rl c.1, rl c.2)),
          cur := if l then some y else s.cur,
          gone := upd s.gone y false,
          upQ := upd (upd s.upQ y (s.upQ x)) x false,
          wsc := true, sess := .idle }
    | _ => s
  -- removeGameFromDevice 4705–4707: bytes (not the frame), session, checkpoints go.
  | .removeLocal n =>
    if n ∈ s.lib then { s with art := upd s.art n none, wsc := true } else s
  -- pull 4421–4428, 4455–4463: a library game's remote frame, not the loaded game.
  | .pullList n =>
    if n ∈ s.lib ∧ s.cur ≠ some n then
      { s with pulls := upd s.pulls s.nPulls (some (n, ⟨n, s.clock⟩)),
               nPulls := s.nPulls + 1, clock := s.clock + 1 }
    else s
  -- pull 4488–4510: the download resolved; in the run that writes, skip a game
  -- in memory (4492), a file whose delete is queued (4499) or a game renamed
  -- away from (4503); writeSyncBytes → dbPut (3267–3272).
  | .pullWrite i =>
    match s.pulls i with
    | some (n, p) =>
      let s1 := { s with pulls := upd s.pulls i none }
      if (fix && s.gone n) || s.delQ n || s.cur == some n || s.ren n then s1
      else { s1 with frame := upd s.frame n (some p), wsc := true }
    | none => s
  -- runThumbnailBatch: the run starts at its second `coreTaken()` check
  -- (after `thumbsCandidates` and a Drive sign-in were awaited), refusing
  -- while a game is named (currentRomName) or loading (loadingName). A DS
  -- load sets loadingName only after awaiting its core, BIOS and ROM, so a
  -- run may start under a load still in those awaits: `.loadRestore` (with
  -- nothing named) is allowed here, a superset. Candidates: library games
  -- with no frame, less `skip` (thumbsCandidates: DS games, games marked
  -- blank, games with no ROM here or on Drive). `paused := true`: the frame
  -- loop keeps off the core the run steps.
  | .thumbStart skip =>
    if s.tRun = false ∧ s.cur = none ∧ (s.sess = .idle ∨ s.sess.restoring = true) then
      { s with tRun := true, tCancel := false, paused := true,
               tCands := s.lib.filter (fun n => (s.frame n).isNone && !(skip.contains n)),
               tJob := none }
    else s
  -- thumbsPictureOne 14513–14519: `if (run.cancelled || currentRomName ..)
  -- return false`, then initFromEmscripten(thumb.<ext>).
  | .thumbInit =>
    if s.tRun ∧ s.tJob = none then
      match s.tCands with
      | n :: rest =>
        if s.tCancel ∨ s.cur ≠ none then { s with tCands := rest }
        else { s with core := some n, tJob := some ⟨n, none⟩ }
      | [] => s
    else s
  -- thumbsPictureOne 14527–14540: the stepping loop's checks, the last one in
  -- the same segment as the framebuffer copy; frameBlobFromFb issued.
  | .thumbCapture =>
    match s.tJob, s.core with
    | some ⟨n, none⟩, some c =>
      if s.tCancel ∨ s.cur ≠ none then { s with tJob := none, tCands := s.tCands.tail }
      else { s with tJob := some ⟨n, some ⟨c, s.clock⟩⟩, clock := s.clock + 1 }
    | some ⟨_, none⟩, none => { s with tJob := none, tCands := s.tCands.tail }
    | _, _ => s
  -- thumbsPictureOne 14541–14545: dbPut(frameKey(name)), markUpload — no
  -- re-check of anything. (fix: add-only, and skip a gone name.)
  | .thumbPut =>
    match s.tJob with
    | some ⟨n, some p⟩ =>
      let s1 := { s with tJob := none, tCands := s.tCands.tail }
      if fix && (s.gone n || (s.frame n).isSome) then s1
      else { s1 with frame := upd s.frame n (some p), clobbered := s.clobbered || (s.frame n).isSome,
                     upQ := upd s.upQ n true, wsc := true }
    | _ => s
  -- thumbsPictureOne: the screen still blank after the boot and as long
  -- again; no picture, markThumbsBlank, return false.
  | .thumbBlank =>
    match s.tJob with
    | some ⟨_, none⟩ => { s with tJob := none, tCands := s.tCands.tail }
    | _ => s
  | .thumbCancel => if s.tRun then { s with tCancel := true } else s
  | .thumbEnd =>
    if s.tRun ∧ s.tJob = none ∧ (s.tCands = [] ∨ s.tCancel) then { s with tRun := false } else s
  -- refreshHomeRecent: getRecentMeta issued (gen NOT yet taken); DS games
  -- are left out while DS beta is off (`hide`).
  | .renderStart hide =>
    { s with renders := upd s.renders s.nRenders (some ⟨s.lib.filter (fun n => !(hide.contains n)), .pending⟩),
             nRenders := s.nRenders + 1 }
  -- 7263–7298: gen = ++homeRenderGen. Empty library: commit nothing,
  -- revoke homeArtUrls, homeArtUrls = artUrls (7266–7284).
  | .renderMeta i =>
    match s.renders i with
    | some ⟨roms, .pending⟩ =>
      if roms = [] then
        { s with gen := s.gen + 1, shown := s.gen + 1, homeGen := s.gen + 1,
                 urls := revokeArr (.grid s.homeGen) s.urls, renders := upd s.renders i none,
                 wsc := false }
      else { s with gen := s.gen + 1, renders := upd s.renders i (some ⟨roms, .keys (s.gen + 1)⟩) }
    | _ => s
  -- 7300: `if (gen !== homeRenderGen) return;`
  | .renderKeys i =>
    match s.renders i with
    | some ⟨roms, .keys g⟩ =>
      if g = s.gen then { s with renders := upd s.renders i (some ⟨roms, .sizes g⟩) }
      else { s with renders := upd s.renders i none }
    | _ => s
  -- 7309–7457: gen check; build every tile and issue its getRomFrame;
  -- replaceChildren; revoke homeArtUrls; homeArtUrls = artUrls.
  | .renderCommit i =>
    match s.renders i with
    | some ⟨roms, .sizes g⟩ =>
      if g = s.gen then
        { s with tiles := mkTiles s g roms, nTiles := s.nTiles + roms.length,
                 urls := revokeArr (.grid s.homeGen) s.urls, homeGen := g, shown := g,
                 wsc := false, renders := upd s.renders i none }
      else { s with renders := upd s.renders i none }
    | _ => s
  -- 7353–7367: showPicture(frame, ..) — `if (!blob || gen !== homeRenderGen)
  -- return null` — else getRomArt issued.
  | .fetchFrame t =>
    match s.tiles t with
    | some tile =>
      match tile.fetch with
      | .frameWait (some p) =>
        if tile.gen = s.gen then paintTile s t tile p (.frame tile.name)
        else { s with tiles := upd s.tiles t (some { tile with fetch := .artWait (s.art tile.name) }) }
      | .frameWait none =>
        { s with tiles := upd s.tiles t (some { tile with fetch := .artWait (s.art tile.name) }) }
      | _ => s
    | none => s
  | .fetchArt t =>
    match s.tiles t with
    | some tile =>
      match tile.fetch with
      | .artWait (some p) =>
        if tile.gen = s.gen then paintTile s t tile p (.art tile.name)
        else { s with tiles := upd s.tiles t (some { tile with fetch := .done }) }
      | .artWait none => { s with tiles := upd s.tiles t (some { tile with fetch := .done }) }
      | _ => s
    | none => s
  -- openTileMenu 6952–6955 (the long-press timer 7034 calls it with no
  -- tileMenuFor check).
  | .openStart n =>
    if modalUp s = false then
      let s1 := closeMenu s
      { s1 with opens := upd s1.opens s1.nOpens (some n), nOpens := s1.nOpens + 1 }
    else s
  -- openTileMenu after its Promise.all: emptyTileMenu (the last menu's
  -- rows and URL, if its exit is still running); tileMenuFor := name;
  -- buildTileMenuHead (every open, the paused card's too since caf1213f): a
  -- new pic span, getRomFrame issued, tileMenuHead.replaceChildren(pic, text).
  | .openDone i =>
    match s.opens i with
    | some n =>
      let s0 := emptyMenu s
      { s0 with opens := upd s0.opens i none, menuOpen := true, menuFor := some n,
                menuHead := some s0.nPics,
                mpics := upd s0.mpics s0.nPics (some ⟨n, none, .frameWait (s0.frame n)⟩),
                nPics := s0.nPics + 1 }
    | none => s
  | .menuClose => closeMenu s
  | .menuEmpty => if s.menuArmed then emptyMenu s else s
  | .mFetchFrame e =>
    match s.mpics e with
    | some mp =>
      match mp.fetch with
      | .frameWait (some p) => paintMenu fix s e mp p (.frame mp.name)
      | .frameWait none => { s with mpics := upd s.mpics e (some { mp with fetch := .artWait (s.art mp.name) }) }
      | _ => s
    | none => s
  | .mFetchArt e =>
    match s.mpics e with
    | some mp =>
      match mp.fetch with
      | .artWait (some p) => paintMenu fix s e mp p (.art mp.name)
      | .artWait none => { s with mpics := upd s.mpics e (some { mp with fetch := .done }) }
      | _ => s
    | none => s

def run (fix : Bool) (s : State) : List Ev → State
  | [] => s
  | e :: es => run fix (step fix s e) es

inductive Reachable (fix : Bool) : State → Prop
  | init : Reachable fix init
  | step {s} (e : Ev) : Reachable fix s → Reachable fix (step fix s e)

theorem reachable_run (fix : Bool) (es : List Ev) :
    ∀ s, Reachable fix s → Reachable fix (run fix s es) := by
  induction es with
  | nil => intro s h; exact h
  | cons e es ih => intro s h; exact ih _ (Reachable.step e h)

/-! ## Counterexamples (the code as it is, `fix = false`) -/

/-- A tile on screen shows pixels that are not its game's. -/
def tileShowsForeign (s : State) (t : Nat) : Bool :=
  match s.tiles t with
  | some tile =>
    tile.gen == s.shown &&
    match tile.img with
    | some u => match s.urls u with
      | some url => url.pic.owner != tile.name
      | none => false
    | none => false
  | none => false

/-- Game 0 running; launch game 1 (a file dropped on the running game). At
dd7ba741f its names were set before its core was loaded, and the tab hidden
during `await restoreSave` (visibilitychange → storeLastFrame) filed game 0's
framebuffer as "frame:1": the grid showed game 0's screen on game 1's tile.
Game 1 is now named only in the segment that boots it, so the capture in
that window files game 0's screen under game 0. (`cur_is_core` below: for
every reachable state, whatever `fix`, the named game is the one in the core.) -/
def switchTrace : List Ev :=
  [.importGame 0, .importGame 1, .loadBegin 0, .loadInit,   -- game 0 running
   .loadBegin 1,                  -- launch game 1: outgoing capture of 0 queued
   .encodeDone, .putDone,         -- game 0's picture filed as frame:0
   .loadOutDone,                  -- await dbGet(save:1): game 0 still named
   .hide,                         -- visibilitychange: files game 0's screen as 0's
   .loadInit,                     -- initFromEmscripten(game 1), names := 1
   .encodeDone, .putDone,
   .renderStart [], .renderMeta 0, .renderKeys 0, .renderCommit 0,
   .fetchFrame 0, .fetchFrame 1]

theorem regress_switch_files_old_pixels_under_new_name :
    (run false init switchTrace).frame 1 = none ∧
    ((run false init switchTrace).frame 0).map Pic.owner = some 0 ∧
    (run false init switchTrace).upQ 1 = false ∧
    tileShowsForeign (run false init switchTrace) 0 = false ∧
    tileShowsForeign (run false init switchTrace) 1 = false := by decide

/-- The same window from a closed game: the core keeps the closed game
(unloadGame), and at dd7ba741f the next launch named game 1 at once, so the
60 s tick filed game 0's screen as "frame:1". The launch no longer names
anything before its boot, and the closed game stays paused. -/
def switchAfterCloseTrace : List Ev :=
  [.importGame 0, .importGame 1, .loadBegin 0, .loadInit,
   .unloadBegin, .encodeDone, .putDone, .unloadFinish,       -- Close game 0
   .loadBegin 1,                                           -- await dbGet(save:1)
   .tick,                                                  -- the 60 s tick
   .encodeDone]

theorem regress_switch_after_close :
    (run false init switchAfterCloseTrace).frame 1 = none := by decide

/-- At dd7ba741f the paused card could be labelled with one game and painted
with another in the same window; now it is game 0's, both ways. -/
theorem regress_card_label_mismatch :
    (run false init [.importGame 0, .importGame 1, .loadBegin 0, .loadInit,
       .loadBegin 1, .encodeDone, .putDone, .loadOutDone, .pause]).card = some (0, 0) := by
  decide

/-- An orphan frame: a picture record for a game that is not in the library
and not being deleted or renamed. -/
def orphan (s : State) (n : Nat) : Bool :=
  (s.frame n).isSome && !(s.lib.contains n) && !(s.delPending.contains n)

/-- Delete the loaded game: unloadGame awaits the chain promise as it was
when it captured. At dd7ba741f a visibilitychange during that encode
appended a second link it did not await (`storeLastFrame({force:true})`),
and its dbPut wrote "frame:0" back after deleteGameEverywhere's deletes,
once the game had left the library. Since 43b30d1c the hide stores only a
screen that changed since the last capture, and Delete starts from the home
screen, where the game is paused on the screen Main Menu stored: the hide
stores nothing. No other store reaches the chain during the unload: the
60 s tick skips a paused game, and `saveToSlot` (the one other forced store,
`.forced` here) is the game's own menu's, with F5 swallowed on the home
screen (13387), so a `.forced` in this window is an order the model allows
and a browser does not produce. -/
def deleteTrace : List Ev :=
  [.importGame 0, .loadBegin 0, .loadInit, .pause,
   .encodeDone, .putDone,                  -- the pause's picture
   .unloadBegin,                           -- Delete → unloadGame: link J1 awaited
   .hide,                                  -- visibilitychange: the screen J1 has
   .encodeDone, .putDone,                  -- J1 settles
   .unloadFinish,                          -- names := null
   .delKeys 0,                             -- markDelete each key; deleteKeys
   .encodeDone, .putDone,                  -- (no second link)
   .delRecent 0]                           -- "recent" without it, the tombstone

theorem regress_delete_resurrects_frame :
    orphan (run false init deleteTrace) 0 = false := by decide

/-- A Drive pull downloading a library game's frame while the user deletes it
wrote the frame back afterwards. Since 6dd57564 deleteGameEverywhere queues
every key's Drive delete before its wipe, and the pull skips, in the run
that writes, a file whose delete is queued. -/
theorem regress_pull_resurrects_frame :
    orphan (run false init [.importGame 0, .pullList 0, .delKeys 0, .delRecent 0, .pullWrite 0]) 0
      = false := by decide

/-- The same download with a rename instead. At 03f88d6c renameGame moved the
game's keys (and its `sigs`/`rmt`) to the new name and queued nothing for
the old one, and the pull's write segment asked only about the delete queue
and the game in memory: the picture landed under the old name, an orphan
that made a later rename of any game to that name fail ("already exists in
your library"). Since bfe5d5c5 renameGame puts the old name in
`renamedAway` right after its collision checks (4858), and the pull's write segment
skips a game in it (4503): the picture comes down under the new name once
the rename reaches Drive. Replayed by web/tests/rename-pull.test.mjs. -/
theorem regress_pull_after_rename_orphans_frame :
    let s := run false init [.importGame 0, .pullList 0, .renBegin 0 1, .renMove, .pullWrite 0]
    orphan s 0 = false ∧ s.lib = [1] := by decide

/-- The batch pictures a game that a delete (the pull's tombstone path, not
behind the modal) removes while it is being stepped; its dbPut has no
re-check. -/
theorem bug_thumbs_resurrects_frame :
    let s := run false init [.importGame 0, .thumbStart [], .thumbInit,
                             .delKeys 0, .delRecent 0, .thumbCapture, .thumbPut]
    orphan s 0 = true ∧ s.upQ 0 = true := by decide

/-- The batch's candidate list is read once at the start; a frame that
arrives for a candidate before its turn (a Drive pull) is overwritten by the
batch's boot/title picture, and that is queued to overwrite Drive's. -/
theorem bug_thumbs_overwrites_frame :
    let s := run false init [.importGame 0, .thumbStart [], .pullList 0, .pullWrite 0,
                             .thumbInit, .thumbCapture, .thumbPut]
    s.clobbered = true ∧ s.upQ 0 = true := by decide

/-- The menu shows a revoked URL: two opens of one game overlap (the
long-press timer at 450 ms, then Android's contextmenu, while the first
open's Promise.all is pending — the contextmenu guard reads tileMenuFor,
still null). The first head's getRomFrame misses, a frame lands (a pull),
the second head's getRomFrame hits and paints; then the first head's
getRomArt resolves, passes `tileMenuFor === name`, revokes the URL the
second head is showing and paints a detached span. -/
def menuTrace : List Ev :=
  [.importGame 0,                 -- art:0 exists, frame:0 does not
   .openStart 0, .openStart 0,    -- two openTileMenu(0) in flight
   .openDone 0,                   -- head pic 0, getRomFrame issued (none)
   .pullList 0, .pullWrite 0,     -- frame:0 lands
   .openDone 1,                   -- head pic 1 (pic 0 detached), getRomFrame issued (some)
   .mFetchFrame 0,                -- miss → getRomArt issued
   .mFetchFrame 1,                -- hit → URL 0 into pic 1
   .mFetchArt 0]                  -- revokes URL 0, URL 1 into detached pic 0

def menuShowsRevoked (s : State) : Bool :=
  match s.menuHead with
  | some e => match s.mpics e with
    | some mp => match mp.img with
      | some u => match s.urls u with
        | some url => decide (url.revoked ≥ 1)
        | none => false
      | none => false
    | none => false
  | none => false

theorem bug_menu_revokes_displayed_url :
    menuShowsRevoked (run false init menuTrace) = true := by decide

/-! ## The grid and its object URLs (any `fix`) -/

def RStage.gen? : RStage → Option Nat
  | .pending => none
  | .keys g => some g
  | .sizes g => some g

/-- An on-screen tile agrees with the database: its read in flight carries
the current record, and a settled tile shows the frame, else the art. -/
def FreshTile (s : State) (tile : Tile) : Prop :=
  match tile.fetch with
  | .frameWait snap => snap = s.frame tile.name
  | .artWait snap => s.frame tile.name = none ∧ snap = s.art tile.name
  | .done =>
    match s.frame tile.name with
    | some p => ∃ u url, tile.img = some u ∧ s.urls u = some url ∧ url.pic = p
    | none =>
      match s.art tile.name with
      | some p => ∃ u url, tile.img = some u ∧ s.urls u = some url ∧ url.pic = p
      | none => tile.img = none

structure GInv (s : State) : Prop where
  shownLe : s.shown ≤ s.gen
  home : s.homeGen = s.shown
  rendersFresh : ∀ i, s.nRenders ≤ i → s.renders i = none
  rendGen : ∀ i r g, s.renders i = some r → r.stage.gen? = some g → g ≤ s.gen ∧ (g = s.gen → s.shown < g)
  rendUniq : ∀ i j ri rj g, s.renders i = some ri → s.renders j = some rj →
    ri.stage.gen? = some g → rj.stage.gen? = some g → i = j
  live : s.shown = s.gen ∨ ∃ i r, s.renders i = some r ∧ r.stage.gen? = some s.gen
  tilesFresh : ∀ t, s.nTiles ≤ t → s.tiles t = none
  tileGen : ∀ t tile, s.tiles t = some tile → tile.gen ≤ s.shown
  urlsFresh : ∀ u, s.nUrls ≤ u → s.urls u = none
  tileImg : ∀ t tile u, s.tiles t = some tile → tile.img = some u →
    ∃ url, s.urls u = some url ∧ url.arr = .grid tile.gen ∧
      (url.key = .frame tile.name ∨ url.key = .art tile.name)
  urlGrid : ∀ u url g, s.urls u = some url → url.arr = .grid g →
    g ≤ s.shown ∧ (g = s.shown → url.revoked = 0) ∧ (g < s.shown → url.revoked = 1)
  menuUrlOk : ∀ u, s.menuUrl = some u → ∃ url, s.urls u = some url ∧ url.arr = .menu ∧ url.revoked = 0
  menuUrlOpen : s.menuUrl.isSome → s.menuOpen = true ∨ s.menuArmed = true
  menuForOpen : s.menuFor.isSome → s.menuOpen = true
  urlMenu : ∀ u url, s.urls u = some url → url.arr = .menu →
    url.revoked ≤ 1 ∧ (url.revoked = 0 → s.menuUrl = some u)
  mpicsFresh : ∀ e, s.nPics ≤ e → s.mpics e = none
  mpicImg : ∀ e mp u, s.mpics e = some mp → mp.img = some u →
    ∃ url, s.urls u = some url ∧ url.arr = .menu ∧ (url.key = .frame mp.name ∨ url.key = .art mp.name)
  fresh : s.wsc = false → s.shown = s.gen → ∀ t tile, s.tiles t = some tile →
    tile.gen = s.shown → FreshTile s tile
  tilePend : ∀ t tile, s.tiles t = some tile → tile.fetch ≠ .done → tile.img = none
  mpicPend : ∀ e mp, s.mpics e = some mp → mp.fetch ≠ .done → mp.img = none

theorem ginv_init : GInv init := by
  constructor <;> simp [init, RStage.gen?]

/-- Everything `GInv` reads except the records and `wsc`. -/
def gview (s : State) :=
  (s.gen, s.shown, s.homeGen, s.renders, s.nRenders, s.tiles, s.nTiles, s.urls, s.nUrls,
   s.menuOpen, s.menuFor, s.menuUrl, s.mpics, s.nPics, s.menuArmed)

theorem ginv_same {s s' : State} (h : GInv s) (hv : gview s' = gview s)
    (hw : s'.wsc = true ∨ (s'.wsc = s.wsc ∧ s'.frame = s.frame ∧ s'.art = s.art)) : GInv s' := by
  simp only [gview, Prod.mk.injEq] at hv
  obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15⟩ := hv
  have hf : s'.wsc = false → s'.shown = s'.gen → ∀ t tile, s'.tiles t = some tile →
      tile.gen = s'.shown → FreshTile s' tile := by
    rcases hw with hw | ⟨hw, hf, ha⟩
    · intro h0; simp [hw] at h0
    · intro h0 hsg t tile ht htg
      have := h.fresh (by rw [← hw]; exact h0) (by rw [← h1, ← h2]; exact hsg) t tile
        (by rw [← h6]; exact ht) (by rw [← h2]; exact htg)
      unfold FreshTile at this ⊢
      rw [hf, ha, h8]; exact this
  exact {
    shownLe := by rw [h1, h2]; exact h.shownLe
    home := by rw [h3, h2]; exact h.home
    rendersFresh := by rw [h4, h5]; exact h.rendersFresh
    rendGen := by rw [h4, h1, h2]; exact h.rendGen
    rendUniq := by rw [h4]; exact h.rendUniq
    live := by rw [h4, h1, h2]; exact h.live
    tilesFresh := by rw [h6, h7]; exact h.tilesFresh
    tileGen := by rw [h6, h2]; exact h.tileGen
    urlsFresh := by rw [h8, h9]; exact h.urlsFresh
    tileImg := by rw [h6, h8]; exact h.tileImg
    urlGrid := by rw [h8, h2]; exact h.urlGrid
    menuUrlOk := by rw [h12, h8]; exact h.menuUrlOk
    menuUrlOpen := by rw [h12, h10, h15]; exact h.menuUrlOpen
    menuForOpen := by rw [h11, h10]; exact h.menuForOpen
    urlMenu := by rw [h8, h12]; exact h.urlMenu
    mpicsFresh := by rw [h13, h14]; exact h.mpicsFresh
    mpicImg := by rw [h13, h8]; exact h.mpicImg
    fresh := hf
    tilePend := by rw [h6]; exact h.tilePend
    mpicPend := by rw [h13]; exact h.mpicPend }

theorem gview_storeFrame (fix : Bool) (s : State) : gview (storeFrame fix s).1 = gview s := by
  unfold storeFrame; split
  · split <;> rfl
  · rfl

theorem storeFrame_db (fix : Bool) (s : State) :
    (storeFrame fix s).1.wsc = s.wsc ∧ (storeFrame fix s).1.frame = s.frame ∧
    (storeFrame fix s).1.art = s.art := by
  unfold storeFrame; split
  · split <;> exact ⟨rfl, rfl, rfl⟩
  · exact ⟨rfl, rfl, rfl⟩

theorem freshTile_transfer {s s' : State} (tile : Tile) (hf : s'.frame = s.frame) (ha : s'.art = s.art)
    (hu : ∀ u url, s.urls u = some url → ∃ url', s'.urls u = some url' ∧ url'.pic = url.pic)
    (h : FreshTile s tile) : FreshTile s' tile := by
  unfold FreshTile at h ⊢
  rw [hf, ha]
  split at h
  · exact h
  · exact h
  · split at h
    · obtain ⟨u, url, h1, h2, h3⟩ := h
      obtain ⟨url', h4, h5⟩ := hu u url h2
      exact ⟨u, url', h1, h4, h5.trans h3⟩
    · split at h
      · obtain ⟨u, url, h1, h2, h3⟩ := h
        obtain ⟨url', h4, h5⟩ := hu u url h2
        exact ⟨u, url', h1, h4, h5.trans h3⟩
      · exact h

theorem revokeArr_some {a : Arr} {urls : Nat → Option Url} {u : Nat} {url' : Url}
    (h : revokeArr a urls u = some url') :
    ∃ url, urls u = some url ∧ url'.pic = url.pic ∧ url'.key = url.key ∧ url'.arr = url.arr ∧
      url'.revoked = (if url.arr = a then url.revoked + 1 else url.revoked) := by
  unfold revokeArr at h
  cases hu : urls u with
  | none => simp [hu] at h
  | some url =>
    simp only [hu, Option.map_some, Option.some.injEq] at h
    refine ⟨url, rfl, ?_⟩
    split at h <;> subst h <;> simp_all

theorem revokeArr_of {a : Arr} {urls : Nat → Option Url} {u : Nat} {url : Url}
    (h : urls u = some url) : ∃ url', revokeArr a urls u = some url' ∧ url'.pic = url.pic := by
  unfold revokeArr; rw [h]; simp only [Option.map_some, Option.some.injEq, exists_eq_left']
  split <;> rfl

theorem revokeArr_none {a : Arr} {urls : Nat → Option Url} {u : Nat}
    (h : urls u = none) : revokeArr a urls u = none := by
  unfold revokeArr; rw [h]; rfl

theorem revokeOne_some {o : Option Nat} {urls : Nat → Option Url} {u : Nat} {url' : Url}
    (h : revokeOne o urls u = some url') :
    ∃ url, urls u = some url ∧ url'.pic = url.pic ∧ url'.key = url.key ∧ url'.arr = url.arr ∧
      url'.revoked = (if o = some u then url.revoked + 1 else url.revoked) := by
  unfold revokeOne at h
  split at h
  · cases hu : urls u with
    | none => simp [hu] at h
    | some url =>
      simp only [hu, Option.map_some, Option.some.injEq] at h
      subst h; exact ⟨url, rfl, rfl, rfl, rfl, by simp_all⟩
  · exact ⟨url', h, rfl, rfl, rfl, by simp_all⟩

theorem revokeOne_of {o : Option Nat} {urls : Nat → Option Url} {u : Nat} {url : Url}
    (h : urls u = some url) : ∃ url', revokeOne o urls u = some url' ∧ url'.pic = url.pic := by
  unfold revokeOne; split
  · rw [h]; exact ⟨_, rfl, rfl⟩
  · exact ⟨url, h, rfl⟩

theorem revokeOne_none {o : Option Nat} {urls : Nat → Option Url} {u : Nat}
    (h : urls u = none) : revokeOne o urls u = none := by
  unfold revokeOne; rw [h]; split <;> rfl

section revoke
variable {s : State} (h : GInv s)
include h

theorem rv_urlGrid (g : Nat) (hlt : s.shown < g) :
    ∀ u url g', revokeArr (.grid s.homeGen) s.urls u = some url → url.arr = .grid g' →
      g' ≤ g ∧ (g' = g → url.revoked = 0) ∧ (g' < g → url.revoked = 1) := by
  intro u url' g' hu ha
  obtain ⟨url, h1, -, -, h3, h4⟩ := revokeArr_some hu
  rw [h3] at ha
  obtain ⟨g1, g2, g3⟩ := h.urlGrid u url g' h1 ha
  rw [h4, ha, h.home]
  refine ⟨by omega, by omega, fun _ => ?_⟩
  split
  · rename_i hg; cases hg; simp [g2 rfl]
  · rename_i hg; exact g3 (by
      have : g' ≠ s.shown := fun e => hg (by rw [e]); omega)

theorem rv_tileImg (t : Nat) (tile : Tile) (u : Nat) (ht : s.tiles t = some tile) (hi : tile.img = some u) :
    ∃ url, revokeArr (.grid s.homeGen) s.urls u = some url ∧ url.arr = .grid tile.gen ∧
      (url.key = .frame tile.name ∨ url.key = .art tile.name) := by
  obtain ⟨url, h1, h2, h3⟩ := h.tileImg t tile u ht hi
  obtain ⟨url', h4, -⟩ := revokeArr_of (a := .grid s.homeGen) h1
  refine ⟨url', h4, ?_⟩
  obtain ⟨url0, h6, -, h7, h8, -⟩ := revokeArr_some h4
  rw [h1] at h6; cases h6; rw [h7, h8]; exact ⟨h2, h3⟩

theorem rv_menuUrlOk : ∀ u, s.menuUrl = some u →
    ∃ url, revokeArr (.grid s.homeGen) s.urls u = some url ∧ url.arr = .menu ∧ url.revoked = 0 := by
  intro u hu
  obtain ⟨url, h1, h2, h3⟩ := h.menuUrlOk u hu
  obtain ⟨url', h4, -⟩ := revokeArr_of (a := .grid s.homeGen) h1
  obtain ⟨url0, h6, -, -, h8, h9⟩ := revokeArr_some h4
  rw [h1] at h6; cases h6
  exact ⟨url', h4, by rw [h8, h2], by rw [h9, h2]; simp [h3]⟩

theorem rv_urlMenu : ∀ u url, revokeArr (.grid s.homeGen) s.urls u = some url → url.arr = .menu →
    url.revoked ≤ 1 ∧ (url.revoked = 0 → s.menuUrl = some u) := by
  intro u url' hu ha
  obtain ⟨url, h1, -, -, h3, h4⟩ := revokeArr_some hu
  rw [h3] at ha
  rw [h4, ha]; simp only [reduceCtorEq, ite_false]
  exact h.urlMenu u url h1 ha

theorem rv_mpicImg : ∀ e mp u, s.mpics e = some mp → mp.img = some u →
    ∃ url, revokeArr (.grid s.homeGen) s.urls u = some url ∧ url.arr = .menu ∧
      (url.key = .frame mp.name ∨ url.key = .art mp.name) := by
  intro e mp u he hi
  obtain ⟨url, h1, h2, h3⟩ := h.mpicImg e mp u he hi
  obtain ⟨url', h4, -⟩ := revokeArr_of (a := .grid s.homeGen) h1
  obtain ⟨url0, h6, -, h7, h8, -⟩ := revokeArr_some h4
  rw [h1] at h6; cases h6
  exact ⟨url', h4, by rw [h8, h2], by rw [h7]; exact h3⟩

end revoke

local macro "om" : tactic => `(tactic| ((try dsimp only at *); omega))

theorem ginv_renderStart (fix : Bool) (s : State) (h : GInv s) (hide : List Nat) : GInv (step fix s (.renderStart hide)) := by
  simp only [step]
  have hfr := h.rendersFresh s.nRenders (Nat.le_refl _)
  exact { h with
    rendersFresh := by
      intro i hi; simp only [upd_apply]
      rw [ifn (by om)]; exact h.rendersFresh i (by om)
    rendGen := by
      intro i r g hr hg; simp only [upd_apply] at hr
      split at hr
      · simp at hr; subst hr; simp [RStage.gen?] at hg
      · exact h.rendGen i r g hr hg
    rendUniq := by
      intro i j ri rj g hi hj gi gj; simp only [upd_apply] at hi hj
      split at hi
      · simp at hi; subst hi; simp [RStage.gen?] at gi
      · split at hj
        · simp at hj; subst hj; simp [RStage.gen?] at gj
        · exact h.rendUniq i j ri rj g hi hj gi gj
    live := by
      rcases h.live with hl | ⟨i, r, hr, hg⟩
      · exact Or.inl hl
      · refine Or.inr ⟨i, r, ?_, hg⟩
        simp only [upd_apply]; rw [ifn]; exact hr
        intro hi; subst hi; rw [hfr] at hr; cases hr }

theorem ginv_renderMeta (fix : Bool) (s : State) (h : GInv s) (i : Nat) :
    GInv (step fix s (.renderMeta i)) := by
  simp only [step]
  split
  · rename_i roms hri
    have hsl := h.shownLe
    split
    · -- the empty library: commit nothing, revoke homeArtUrls
      exact {
        shownLe := Nat.le_refl _
        home := rfl
        rendersFresh := by
          intro j hj; simp only [upd_apply]; split
          · rfl
          · exact h.rendersFresh j hj
        rendGen := by
          intro j r g hr hg; simp only [upd_apply] at hr
          split at hr
          · cases hr
          · have := h.rendGen j r g hr hg; om
        rendUniq := by
          intro j k rj rk g hj hk gj gk; simp only [upd_apply] at hj hk
          split at hj
          · cases hj
          · split at hk
            · cases hk
            · exact h.rendUniq j k rj rk g hj hk gj gk
        live := Or.inl rfl
        tilesFresh := h.tilesFresh
        tileGen := by intro t tile ht; have := h.tileGen t tile ht; om
        urlsFresh := fun u hu => revokeArr_none (h.urlsFresh u hu)
        tileImg := by
          intro t tile u ht hi
          obtain ⟨url, h1, h2, h3⟩ := h.tileImg t tile u ht hi
          obtain ⟨url', h4, h5⟩ := revokeArr_of (a := .grid s.homeGen) h1
          refine ⟨url', h4, ?_⟩
          obtain ⟨url0, h6, -, h7, h8, -⟩ := revokeArr_some h4
          rw [h1] at h6; cases h6; rw [h7, h8]; exact ⟨h2, h3⟩
        urlGrid := rv_urlGrid h _ (by om)
        menuUrlOk := by
          intro u hu
          obtain ⟨url, h1, h2, h3⟩ := h.menuUrlOk u hu
          obtain ⟨url', h4, -⟩ := revokeArr_of (a := .grid s.homeGen) h1
          obtain ⟨url0, h6, -, -, h8, h9⟩ := revokeArr_some h4
          rw [h1] at h6; cases h6
          exact ⟨url', h4, by rw [h8, h2], by rw [h9, h2]; simp [h3]⟩
        menuUrlOpen := h.menuUrlOpen
        menuForOpen := h.menuForOpen
        urlMenu := by
          intro u url' hu ha
          obtain ⟨url, h1, -, -, h3, h4⟩ := revokeArr_some hu
          rw [h3] at ha
          rw [h4, ha]; simp only [reduceCtorEq, ite_false]
          exact h.urlMenu u url h1 ha
        mpicsFresh := h.mpicsFresh
        mpicImg := by
          intro e mp u he hi
          obtain ⟨url, h1, h2, h3⟩ := h.mpicImg e mp u he hi
          obtain ⟨url', h4, -⟩ := revokeArr_of (a := .grid s.homeGen) h1
          obtain ⟨url0, h6, -, h7, h8, -⟩ := revokeArr_some h4
          rw [h1] at h6; cases h6
          exact ⟨url', h4, by rw [h8, h2], by rw [h7]; exact h3⟩
        fresh := by
          intro _ _ t tile ht hg
          have := h.tileGen t tile ht; simp only at hg; om
        tilePend := h.tilePend
        mpicPend := h.mpicPend }
    · -- dbKeys issued with gen = ++homeRenderGen
      exact { h with
        shownLe := by simp only; om
        rendersFresh := by
          intro j hj; simp only [upd_apply]; rw [ifn]; exact h.rendersFresh j hj
          intro hji; subst hji; rw [h.rendersFresh _ hj] at hri; cases hri
        rendGen := by
          intro j r g hr hg; simp only [upd_apply] at hr
          split at hr
          · cases hr; simp [RStage.gen?] at hg; om
          · have := h.rendGen j r g hr hg; om
        rendUniq := by
          intro j k rj rk g hj hk gj gk; simp only [upd_apply] at hj hk
          split at hj
          · split at hk
            · subst_vars; rfl
            · cases hj; simp [RStage.gen?] at gj
              have := h.rendGen k rk g hk gk; om
          · split at hk
            · cases hk; simp [RStage.gen?] at gk
              have := h.rendGen j rj g hj gj; om
            · exact h.rendUniq j k rj rk g hj hk gj gk
        live := Or.inr ⟨i, ⟨roms, .keys (s.gen + 1)⟩, by simp, rfl⟩
        fresh := by intro _ hg; simp only at hg; om }
  · exact h

theorem ginv_renderKeys (fix : Bool) (s : State) (h : GInv s) (i : Nat) :
    GInv (step fix s (.renderKeys i)) := by
  simp only [step]
  split
  · rename_i roms g hri
    split
    · exact { h with
        rendersFresh := by
          intro j hj; simp only [upd_apply]; rw [ifn]; exact h.rendersFresh j hj
          intro hji; subst hji; rw [h.rendersFresh _ hj] at hri; cases hri
        rendGen := by
          intro j r g' hr hg; simp only [upd_apply] at hr
          split at hr
          · cases hr; subst_vars; exact h.rendGen _ _ _ hri (by simp [RStage.gen?] at hg ⊢; exact hg)
          · exact h.rendGen j r g' hr hg
        rendUniq := by
          intro j k rj rk g' hj hk gj gk; simp only [upd_apply] at hj hk
          have hgi : (Render.mk roms (.keys g)).stage.gen? = some g := rfl
          by_cases hji : j = i <;> by_cases hki : k = i
          · rw [hji, hki]
          · rw [ifp hji] at hj; rw [ifn hki] at hk; cases hj; simp [RStage.gen?] at gj; subst gj
            exact hji ▸ h.rendUniq i k _ rk g hri hk hgi gk
          · rw [ifp hki] at hk; rw [ifn hji] at hj; cases hk; simp [RStage.gen?] at gk; subst gk
            exact hki ▸ h.rendUniq j i rj _ g hj hri gj hgi
          · rw [ifn hji] at hj; rw [ifn hki] at hk
            exact h.rendUniq j k rj rk g' hj hk gj gk
        live := by
          rcases h.live with hl | ⟨j, r, hr, hg⟩
          · exact Or.inl hl
          · refine Or.inr ?_
            by_cases hji : j = i
            · subst hji; exact ⟨j, ⟨roms, .sizes g⟩, by simp, by simp [RStage.gen?]; assumption⟩
            · exact ⟨j, r, by simp [hji, hr], hg⟩ }
    · exact { h with
        rendersFresh := by
          intro j hj; simp only [upd_apply]; split
          · rfl
          · exact h.rendersFresh j hj
        rendGen := by
          intro j r g' hr hg; simp only [upd_apply] at hr
          split at hr
          · cases hr
          · exact h.rendGen j r g' hr hg
        rendUniq := by
          intro j k rj rk g' hj hk gj gk; simp only [upd_apply] at hj hk
          split at hj
          · cases hj
          · split at hk
            · cases hk
            · exact h.rendUniq j k rj rk g' hj hk gj gk
        live := by
          rcases h.live with hl | ⟨j, r, hr, hg⟩
          · exact Or.inl hl
          · refine Or.inr ⟨j, r, ?_, hg⟩
            simp only [upd_apply]; rw [ifn]; exact hr
            intro hji; subst hji; rw [hri] at hr; cases hr; simp [RStage.gen?] at hg
            contradiction }
  · exact h


theorem ginv_renderCommit (fix : Bool) (s : State) (h : GInv s) (i : Nat) :
    GInv (step fix s (.renderCommit i)) := by
  simp only [step]
  split
  · rename_i roms g hri
    have hgi : (Render.mk roms (.sizes g)).stage.gen? = some g := rfl
    split
    · rename_i hg
      have hrg := h.rendGen i _ g hri hgi
      have hlt : s.shown < g := hrg.2 hg
      exact {
        shownLe := by om
        home := rfl
        rendersFresh := by
          intro j hj; simp only [upd_apply]; split
          · rfl
          · exact h.rendersFresh j hj
        rendGen := by
          intro j r g' hr hgj; simp only [upd_apply] at hr
          split at hr
          · cases hr
          · rename_i hji
            have := h.rendGen j r g' hr hgj
            refine ⟨by om, fun e => ?_⟩
            exact absurd (h.rendUniq j i r _ g hr hri (by rw [hgj]; simp only at e; rw [e, hg]) hgi) hji
        rendUniq := by
          intro j k rj rk g' hj hk gj gk; simp only [upd_apply] at hj hk
          split at hj
          · cases hj
          · split at hk
            · cases hk
            · exact h.rendUniq j k rj rk g' hj hk gj gk
        live := Or.inl hg
        tilesFresh := by
          intro t ht; simp only [mkTiles]; rw [ifn (by om)]; exact h.tilesFresh t (by om)
        tileGen := by
          intro t tile ht; simp only [mkTiles] at ht
          split at ht
          · cases ht; exact Nat.le_refl _
          · have := h.tileGen t tile ht; om
        urlsFresh := fun u hu => revokeArr_none (h.urlsFresh u hu)
        tileImg := by
          intro t tile u ht hi; simp only [mkTiles] at ht
          split at ht
          · cases ht; cases hi
          · exact rv_tileImg h t tile u ht hi
        urlGrid := rv_urlGrid h g hlt
        menuUrlOk := rv_menuUrlOk h
        menuUrlOpen := h.menuUrlOpen
        menuForOpen := h.menuForOpen
        urlMenu := rv_urlMenu h
        mpicsFresh := h.mpicsFresh
        mpicImg := rv_mpicImg h
        fresh := by
          intro _ _ t tile ht htg; simp only [mkTiles] at ht
          split at ht
          · cases ht; simp [FreshTile]
          · have := h.tileGen t tile ht; simp only at htg; om
        tilePend := by
          intro t tile ht; simp only [mkTiles] at ht
          split at ht
          · cases ht; intro; rfl
          · exact h.tilePend t tile ht
        mpicPend := h.mpicPend }
    · rename_i hg
      exact { h with
        rendersFresh := by
          intro j hj; simp only [upd_apply]; split
          · rfl
          · exact h.rendersFresh j hj
        rendGen := by
          intro j r g' hr hgj; simp only [upd_apply] at hr
          split at hr
          · cases hr
          · exact h.rendGen j r g' hr hgj
        rendUniq := by
          intro j k rj rk g' hj hk gj gk; simp only [upd_apply] at hj hk
          split at hj
          · cases hj
          · split at hk
            · cases hk
            · exact h.rendUniq j k rj rk g' hj hk gj gk
        live := by
          rcases h.live with hl | ⟨j, r, hr, hgj⟩
          · exact Or.inl hl
          · refine Or.inr ⟨j, r, ?_, hgj⟩
            simp only [upd_apply]; rw [ifn]; exact hr
            intro hji; subst hji; rw [hri] at hr; cases hr; simp [RStage.gen?] at hgj
            exact hg hgj }
  · exact h

theorem ginv_paintTile {s : State} (h : GInv s) {t : Nat} {tile : Tile} (ht : s.tiles t = some tile)
    (hgen : tile.gen = s.gen) (p : Pic) (k : Key) (hk : k = .frame tile.name ∨ k = .art tile.name)
    (hf : s.wsc = false → s.shown = s.gen →
      s.frame tile.name = some p ∨ (s.frame tile.name = none ∧ s.art tile.name = some p)) :
    GInv (paintTile s t tile p k) := by
  have hn := h.urlsFresh s.nUrls (Nat.le_refl _)
  have hlt : ∀ u url, s.urls u = some url → u ≠ s.nUrls := by
    intro u url hu e; subst e; rw [hn] at hu; cases hu
  have hts := h.tileGen t tile ht
  have hsl := h.shownLe
  have htl : t < s.nTiles := by
    apply Classical.byContradiction; intro hc
    rw [h.tilesFresh t (by omega)] at ht; cases ht
  unfold paintTile
  exact {
    shownLe := h.shownLe
    home := h.home
    rendersFresh := h.rendersFresh
    rendGen := h.rendGen
    rendUniq := h.rendUniq
    live := h.live
    tilesFresh := by
      intro t' ht'; simp only [upd_apply]; rw [ifn (by om)]; exact h.tilesFresh t' ht'
    tileGen := by
      intro t' tile' ht'; simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; exact hts
      · exact h.tileGen _ _ ht'
    urlsFresh := by
      intro u hu; simp only [upd_apply]; rw [ifn (by om)]; exact h.urlsFresh u (by om)
    tileImg := by
      intro t' tile' u ht' hi; simp only [upd_apply] at ht' ⊢
      split at ht'
      · cases ht'; simp at hi; subst hi; simp; exact hk
      · obtain ⟨url, h1, h2⟩ := h.tileImg t' tile' u ht' hi
        rw [ifn (hlt u url h1)]; exact ⟨url, h1, h2⟩
    urlGrid := by
      intro u url g hu ha; simp only [upd_apply] at hu
      split at hu
      · cases hu; simp at ha; subst ha; exact ⟨hts, fun _ => rfl, fun hl => absurd hl (by om)⟩
      · exact h.urlGrid u url g hu ha
    menuUrlOk := by
      intro u hu; obtain ⟨url, h1, h2⟩ := h.menuUrlOk u hu
      simp only [upd_apply]; rw [ifn (hlt u url h1)]; exact ⟨url, h1, h2⟩
    menuUrlOpen := h.menuUrlOpen
    menuForOpen := h.menuForOpen
    urlMenu := by
      intro u url hu ha; simp only [upd_apply] at hu
      split at hu
      · cases hu; cases ha
      · exact h.urlMenu u url hu ha
    mpicsFresh := h.mpicsFresh
    mpicImg := by
      intro e mp u he hi; obtain ⟨url, h1, h2⟩ := h.mpicImg e mp u he hi
      simp only [upd_apply]; rw [ifn (hlt u url h1)]; exact ⟨url, h1, h2⟩
    fresh := by
      intro hw hs t' tile' ht' htg
      dsimp only at hw hs htg
      simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; unfold FreshTile; simp only
        rcases hf hw hs with h1 | ⟨h1, h2⟩
        · rw [h1]; exact ⟨s.nUrls, ⟨p, k, .grid tile.gen, 0⟩, rfl, by simp, rfl⟩
        · rw [h1, h2]; exact ⟨s.nUrls, ⟨p, k, .grid tile.gen, 0⟩, rfl, by simp, rfl⟩
      · refine freshTile_transfer (s := s) tile' rfl rfl ?_ (h.fresh hw hs t' tile' ht' htg)
        intro u url hu
        exact ⟨url, by simp only [upd_apply]; rw [ifn (hlt u url hu)]; exact hu, rfl⟩
    tilePend := by
      intro t' tile' ht'; simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; intro hc; exact absurd rfl hc
      · exact h.tilePend _ _ ht'
    mpicPend := h.mpicPend }

theorem ginv_setFetch {s : State} (h : GInv s) {t : Nat} {tile : Tile} (ht : s.tiles t = some tile)
    (f : Fetch) (hp : f ≠ .done → tile.img = none)
    (hf : s.wsc = false → s.shown = s.gen → tile.gen = s.shown → FreshTile s { tile with fetch := f }) :
    GInv { s with tiles := upd s.tiles t (some { tile with fetch := f }) } := by
  have htl : t < s.nTiles := by
    apply Classical.byContradiction; intro hc
    rw [h.tilesFresh t (by omega)] at ht; cases ht
  exact { h with
    tilesFresh := by
      intro t' ht'; simp only [upd_apply]; rw [ifn (by om)]; exact h.tilesFresh t' ht'
    tileGen := by
      intro t' tile' ht'; simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; exact h.tileGen t tile ht
      · exact h.tileGen _ _ ht'
    tileImg := by
      intro t' tile' u ht' hi; simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; exact h.tileImg t tile u ht hi
      · exact h.tileImg t' tile' u ht' hi
    fresh := by
      intro hw hs t' tile' ht' htg
      simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; exact hf hw hs htg
      · exact h.fresh hw hs t' tile' ht' htg
    tilePend := by
      intro t' tile' ht'; simp only [upd_apply] at ht'
      split at ht'
      · cases ht'; exact hp
      · exact h.tilePend _ _ ht' }

theorem ginv_fetchFrame (fix : Bool) (s : State) (h : GInv s) (t : Nat) :
    GInv (step fix s (.fetchFrame t)) := by
  simp only [step]
  split
  · rename_i tile ht
    have hpend := h.tilePend t tile ht
    have hsl := h.shownLe
    have htg := h.tileGen t tile ht
    split
    · rename_i p hfe
      split
      · rename_i hg
        apply ginv_paintTile h ht hg p _ (Or.inl rfl)
        intro hw hs; left
        have := h.fresh hw hs t tile ht (by om)
        unfold FreshTile at this; rw [hfe] at this; exact this.symm
      · rename_i hg
        apply ginv_setFetch h ht
        · intro _; exact hpend (by rw [hfe]; simp)
        · intro _ hs hts; exact absurd (hts.trans hs) hg
    · rename_i hfe
      apply ginv_setFetch h ht
      · intro _; exact hpend (by rw [hfe]; simp)
      · intro hw hs hts
        have := h.fresh hw hs t tile ht hts
        unfold FreshTile at this ⊢; rw [hfe] at this; simp only
        exact ⟨this.symm, by trivial⟩
    · exact h
  · exact h

theorem ginv_fetchArt (fix : Bool) (s : State) (h : GInv s) (t : Nat) :
    GInv (step fix s (.fetchArt t)) := by
  simp only [step]
  split
  · rename_i tile ht
    have hpend := h.tilePend t tile ht
    split
    · rename_i p hfe
      split
      · rename_i hg
        apply ginv_paintTile h ht hg p _ (Or.inr rfl)
        intro hw hs; right
        have := h.fresh hw hs t tile ht (by have := h.tileGen t tile ht; have := h.shownLe; om)
        unfold FreshTile at this; rw [hfe] at this; exact ⟨this.1, this.2.symm⟩
      · rename_i hg
        apply ginv_setFetch h ht
        · intro hc; exact absurd rfl hc
        · intro _ hs hts; exact absurd (hts.trans hs) hg
    · rename_i hfe
      apply ginv_setFetch h ht
      · intro hc; exact absurd rfl hc
      · intro hw hs hts
        have := h.fresh hw hs t tile ht hts
        unfold FreshTile at this ⊢; rw [hfe] at this; simp only
        rw [this.1, ← this.2]
        exact hpend (by rw [hfe]; simp)
    · exact h
  · exact h

theorem ginv_closeMenu {s : State} (h : GInv s) : GInv (closeMenu s) := by
  unfold closeMenu; split
  · exact { h with
      menuUrlOpen := fun _ => Or.inr rfl
      menuForOpen := by simp }
  · exact h

theorem ginv_emptyMenu {s : State} (h : GInv s) : GInv (emptyMenu s) := by
  unfold emptyMenu
  exact {
      shownLe := h.shownLe
      home := h.home
      rendersFresh := h.rendersFresh
      rendGen := h.rendGen
      rendUniq := h.rendUniq
      live := h.live
      tilesFresh := h.tilesFresh
      tileGen := h.tileGen
      urlsFresh := fun u hu => revokeOne_none (h.urlsFresh u hu)
      tileImg := by
        intro t tile u ht hi
        obtain ⟨url, h1, h2, h3⟩ := h.tileImg t tile u ht hi
        obtain ⟨url', h4, -⟩ := revokeOne_of (o := s.menuUrl) h1
        obtain ⟨url0, h6, -, h7, h8, -⟩ := revokeOne_some h4
        rw [h1] at h6; cases h6
        exact ⟨url', h4, by rw [h8]; exact h2, by rw [h7]; exact h3⟩
      urlGrid := by
        intro u url' g hu ha
        obtain ⟨url, h1, -, -, h3, h4⟩ := revokeOne_some hu
        rw [h3] at ha
        split at h4
        · rename_i he
          obtain ⟨url2, h5, h6, -⟩ := h.menuUrlOk u he
          rw [h1] at h5; cases h5; rw [h6] at ha; cases ha
        · rw [h4]; exact h.urlGrid u url g h1 ha
      menuUrlOk := by intro u hu; cases hu
      menuUrlOpen := by simp
      menuForOpen := h.menuForOpen
      urlMenu := by
        intro u url' hu ha
        obtain ⟨url, h1, -, -, h3, h4⟩ := revokeOne_some hu
        rw [h3] at ha
        obtain ⟨r1, r2⟩ := h.urlMenu u url h1 ha
        split at h4
        · rename_i he
          obtain ⟨url2, h5, -, h7⟩ := h.menuUrlOk u he
          rw [h1] at h5; cases h5; rw [h4, h7]; simp
        · rename_i he; rw [h4]; exact ⟨r1, fun h0 => absurd (r2 h0) he⟩
      mpicsFresh := h.mpicsFresh
      mpicImg := by
        intro e mp u he hi
        obtain ⟨url, h1, h2, h3⟩ := h.mpicImg e mp u he hi
        obtain ⟨url', h4, -⟩ := revokeOne_of (o := s.menuUrl) h1
        obtain ⟨url0, h6, -, h7, h8, -⟩ := revokeOne_some h4
        rw [h1] at h6; cases h6
        exact ⟨url', h4, by rw [h8]; exact h2, by rw [h7]; exact h3⟩
      fresh := by
        intro hw hs t tile ht htg
        exact freshTile_transfer (s := s) tile rfl rfl (fun u url hu => revokeOne_of hu)
          (h.fresh hw hs t tile ht htg)
      tilePend := h.tilePend
      mpicPend := h.mpicPend }

theorem ginv_setMFetch {s : State} (h : GInv s) {e : Nat} {mp : MPic} (he : s.mpics e = some mp)
    (f : Fetch) (hp : f ≠ .done → mp.img = none) :
    GInv { s with mpics := upd s.mpics e (some { mp with fetch := f }) } := by
  have hel : e < s.nPics := by
    apply Classical.byContradiction; intro hc
    rw [h.mpicsFresh e (by omega)] at he; cases he
  exact { h with
    mpicsFresh := by
      intro e' he'; simp only [upd_apply]; rw [ifn (by om)]; exact h.mpicsFresh e' he'
    mpicImg := by
      intro e' mp' u he' hi; simp only [upd_apply] at he'
      split at he'
      · cases he'; exact h.mpicImg e mp u he hi
      · exact h.mpicImg e' mp' u he' hi
    mpicPend := by
      intro e' mp' he'; simp only [upd_apply] at he'
      split at he'
      · cases he'; exact hp
      · exact h.mpicPend _ _ he' }

theorem ginv_paintMenu {s : State} (h : GInv s) (fix : Bool) {e : Nat} {mp : MPic}
    (he : s.mpics e = some mp) (p : Pic) (k : Key) (hk : k = .frame mp.name ∨ k = .art mp.name) :
    GInv (paintMenu fix s e mp p k) := by
  have hn := h.urlsFresh s.nUrls (Nat.le_refl _)
  have hlt : ∀ u url, s.urls u = some url → u ≠ s.nUrls := by
    intro u url hu e; subst e; rw [hn] at hu; cases hu
  have hel : e < s.nPics := by
    apply Classical.byContradiction; intro hc
    rw [h.mpicsFresh e (by omega)] at he; cases he
  -- the old URLs, seen through revokeOne and the new slot
  have hold : ∀ u url, s.urls u = some url →
      ∃ url', upd (revokeOne s.menuUrl s.urls) s.nUrls (some ⟨p, k, .menu, 0⟩) u = some url' ∧
        url'.pic = url.pic ∧ url'.key = url.key ∧ url'.arr = url.arr := by
    intro u url hu
    obtain ⟨url', h4, -⟩ := revokeOne_of (o := s.menuUrl) hu
    obtain ⟨url0, h6, h7, h8, h9, -⟩ := revokeOne_some h4
    rw [hu] at h6; cases h6
    exact ⟨url', by simp only [upd_apply]; rw [ifn (hlt u _ hu)]; exact h4, h7, h8, h9⟩
  unfold paintMenu; dsimp only
  split
  · rename_i hc
    exact {
      shownLe := h.shownLe
      home := h.home
      rendersFresh := h.rendersFresh
      rendGen := h.rendGen
      rendUniq := h.rendUniq
      live := h.live
      tilesFresh := h.tilesFresh
      tileGen := h.tileGen
      urlsFresh := by
        intro u hu; simp only [upd_apply]; rw [ifn (by om)]
        exact revokeOne_none (h.urlsFresh u (by om))
      tileImg := by
        intro t tile u ht hi
        obtain ⟨url, h1, h2, h3⟩ := h.tileImg t tile u ht hi
        obtain ⟨url', h4, -, h7, h8⟩ := hold u url h1
        exact ⟨url', h4, by rw [h8]; exact h2, by rw [h7]; exact h3⟩
      urlGrid := by
        intro u url' g hu ha; simp only [upd_apply] at hu
        split at hu
        · cases hu; cases ha
        · obtain ⟨url, h1, -, -, h3, h4⟩ := revokeOne_some hu
          rw [h3] at ha
          split at h4
          · rename_i he'
            obtain ⟨url2, h5, h6, -⟩ := h.menuUrlOk u he'
            rw [h1] at h5; cases h5; rw [h6] at ha; cases ha
          · rw [h4]; exact h.urlGrid u url g h1 ha
      menuUrlOk := by
        intro u hu; cases hu; exact ⟨⟨p, k, .menu, 0⟩, by simp, rfl, rfl⟩
      menuUrlOpen := fun _ => Or.inl (h.menuForOpen (by rw [hc.1]; rfl))
      menuForOpen := h.menuForOpen
      urlMenu := by
        intro u url' hu ha; simp only [upd_apply] at hu
        split at hu
        · rename_i hu0; cases hu; subst hu0; exact ⟨by simp, fun _ => rfl⟩
        · rename_i hu0
          obtain ⟨url, h1, -, -, h3, h4⟩ := revokeOne_some hu
          rw [h3] at ha
          obtain ⟨r1, r2⟩ := h.urlMenu u url h1 ha
          split at h4
          · rename_i he'
            obtain ⟨url2, h5, -, h7⟩ := h.menuUrlOk u he'
            rw [h1] at h5; cases h5; rw [h4, h7]; simp
          · rename_i he'; rw [h4]; exact ⟨r1, fun h0 => absurd (r2 h0) he'⟩
      mpicsFresh := by
        intro e' he'; simp only [upd_apply]; rw [ifn (by om)]; exact h.mpicsFresh e' he'
      mpicImg := by
        intro e' mp' u he' hi; simp only [upd_apply] at he'
        split at he'
        · cases he'; simp at hi; subst hi
          exact ⟨⟨p, k, .menu, 0⟩, by simp, rfl, hk⟩
        · obtain ⟨url, h1, h2, h3⟩ := h.mpicImg e' mp' u he' hi
          obtain ⟨url', h4, -, h7, h8⟩ := hold u url h1
          exact ⟨url', h4, by rw [h8]; exact h2, by rw [h7]; exact h3⟩
      fresh := by
        intro hw hs t tile ht htg
        refine freshTile_transfer (s := s) tile rfl rfl ?_ (h.fresh hw hs t tile ht htg)
        intro u url hu; obtain ⟨url', h4, h5, -⟩ := hold u url hu; exact ⟨url', h4, h5⟩
      tilePend := h.tilePend
      mpicPend := by
        intro e' mp' he'; simp only [upd_apply] at he'
        split at he'
        · cases he'; intro hc'; exact absurd rfl hc'
        · exact h.mpicPend _ _ he' }
  · exact ginv_setMFetch h he .done (fun hc => absurd rfl hc)

theorem ginv_step (fix : Bool) (s : State) (h : GInv s) (e : Ev) : GInv (step fix s e) := by
  cases e
  case renderStart hide => exact ginv_renderStart fix s h hide
  case renderMeta i => exact ginv_renderMeta fix s h i
  case renderKeys i => exact ginv_renderKeys fix s h i
  case renderCommit i => exact ginv_renderCommit fix s h i
  case fetchFrame t => exact ginv_fetchFrame fix s h t
  case fetchArt t => exact ginv_fetchArt fix s h t
  case openStart n =>
    simp only [step]; split
    · exact ginv_same (ginv_closeMenu h) rfl (Or.inr ⟨rfl, rfl, rfl⟩)
    · exact h
  case openDone i =>
    simp only [step]; split
    · rename_i n _
      have h0 := ginv_emptyMenu h
      exact { h0 with
        menuUrlOpen := fun _ => Or.inl rfl
        menuForOpen := fun _ => rfl
        mpicsFresh := by
          intro e he; simp only [upd_apply]; rw [ifn (by om)]; exact h0.mpicsFresh e (by om)
        mpicImg := by
          intro e mp u he hi; simp only [upd_apply] at he
          split at he
          · cases he; cases hi
          · exact h0.mpicImg e mp u he hi
        mpicPend := by
          intro e mp he; simp only [upd_apply] at he
          split at he
          · cases he; intro; rfl
          · exact h0.mpicPend e mp he }
    · exact h
  case menuClose => exact ginv_closeMenu h
  case menuEmpty =>
    simp only [step]; split
    · exact ginv_emptyMenu h
    · exact h
  case mFetchFrame e =>
    simp only [step]; split
    · rename_i mp he
      have hp := h.mpicPend e mp he
      split
      · exact ginv_paintMenu h fix he _ _ (Or.inl rfl)
      · rename_i hf; exact ginv_setMFetch h he _ (fun _ => hp (by rw [hf]; simp))
      · exact h
    · exact h
  case mFetchArt e =>
    simp only [step]; split
    · rename_i mp he
      split
      · exact ginv_paintMenu h fix he _ _ (Or.inr rfl)
      · exact ginv_setMFetch h he .done (fun hc => absurd rfl hc)
      · exact h
    · exact h
  all_goals
    apply ginv_same h
    all_goals
      simp only [step]
      repeat' split
      all_goals
        first
        | rfl
        | (left; rfl)
        | (right; exact ⟨rfl, rfl, rfl⟩)
        | exact gview_storeFrame _ _
        | (right; exact storeFrame_db _ _)
        | skip


theorem ginv_reachable {fix : Bool} {s : State} (h : Reachable fix s) : GInv s := by
  induction h with
  | init => exact ginv_init
  | step e _ ih => exact ginv_step fix _ ih e

/-! ### Grid and URL theorems (hold for the code as it is) -/

/-- A tile's picture was read from its own game's keys, into the URL array
of the render that built it (the fetch continuation paints only the tile its
closure built; `showPicture` checks `gen`). -/
theorem tile_reads_own_keys {fix : Bool} {s : State} (h : Reachable fix s)
    (t : Nat) (tile : Tile) (u : Nat) (ht : s.tiles t = some tile) (hi : tile.img = some u) :
    ∃ url, s.urls u = some url ∧ url.arr = .grid tile.gen ∧
      (url.key = .frame tile.name ∨ url.key = .art tile.name) :=
  (ginv_reachable h).tileImg t tile u ht hi

/-- Every object URL (grid or menu) is revoked at most once. -/
theorem url_revoked_at_most_once {fix : Bool} {s : State} (h : Reachable fix s)
    (u : Nat) (url : Url) (hu : s.urls u = some url) : url.revoked ≤ 1 := by
  have g := ginv_reachable h
  cases ha : url.arr with
  | grid g' =>
    obtain ⟨g1, g2, g3⟩ := g.urlGrid u url g' hu ha
    rcases Nat.lt_or_eq_of_le g1 with hl | hl
    · rw [g3 hl]; exact Nat.le_refl _
    · rw [g2 hl]; exact Nat.zero_le _
  | menu => exact (g.urlMenu u url hu ha).1

/-- No tile in the committed grid shows a revoked URL. -/
theorem grid_shown_url_live {fix : Bool} {s : State} (h : Reachable fix s)
    (t : Nat) (tile : Tile) (u : Nat) (ht : s.tiles t = some tile) (hs : tile.gen = s.shown)
    (hi : tile.img = some u) : ∃ url, s.urls u = some url ∧ url.revoked = 0 := by
  have g := ginv_reachable h
  obtain ⟨url, h1, h2, -⟩ := g.tileImg t tile u ht hi
  exact ⟨url, h1, ((g.urlGrid u url _ h1 h2).2.1 hs)⟩

/-- No leak: an unrevoked grid URL is in `homeArtUrls` (the next commit, or
the empty-library branch, revokes it); an unrevoked menu URL is
`tileMenuPicUrl` (the next paint or emptyTileMenu revokes it). -/
theorem no_url_leak {fix : Bool} {s : State} (h : Reachable fix s)
    (u : Nat) (url : Url) (hu : s.urls u = some url) (h0 : url.revoked = 0) :
    url.arr = .grid s.homeGen ∨ (url.arr = .menu ∧ s.menuUrl = some u) := by
  have g := ginv_reachable h
  cases ha : url.arr with
  | grid g' =>
    left
    obtain ⟨g1, -, g3⟩ := g.urlGrid u url g' hu ha
    rw [g.home]; congr 1
    rcases Nat.lt_or_eq_of_le g1 with hl | hl
    · rw [g3 hl] at h0; cases h0
    · exact hl
  | menu => exact Or.inr ⟨rfl, (g.urlMenu u url hu ha).2 h0⟩


/-- A fetch issued by a render that is no longer the newest (a re-render,
re-sort, rename or delete started another) creates no URL and paints
nothing: `showPicture`'s `gen !== homeRenderGen` check. -/
theorem stale_fetch_paints_nothing (fix : Bool) (s : State) (t : Nat) (tile : Tile)
    (ht : s.tiles t = some tile) (hg : tile.gen ≠ s.gen) :
    (step fix s (.fetchFrame t)).urls = s.urls ∧ (step fix s (.fetchArt t)).urls = s.urls ∧
    ((step fix s (.fetchFrame t)).tiles t).map Tile.img = some tile.img ∧
    ((step fix s (.fetchArt t)).tiles t).map Tile.img = some tile.img := by
  refine ⟨?_, ?_, ?_, ?_⟩ <;> simp only [step, ht] <;> split <;> (try split) <;> simp_all

/-- Once nothing is in flight (no render, every on-screen tile settled) and
no picture record changed since the grid was committed, every on-screen
tile shows exactly what the database holds for its game: the frame, else
the art, else nothing. No older fetch can have overwritten a newer one. -/
theorem grid_settled_shows_db {fix : Bool} {s : State} (h : Reachable fix s)
    (hr : ∀ i, s.renders i = none)
    (hd : ∀ t tile, s.tiles t = some tile → tile.gen = s.shown → tile.fetch = .done)
    (hw : s.wsc = false) (t : Nat) (tile : Tile) (ht : s.tiles t = some tile)
    (hs : tile.gen = s.shown) :
    match s.frame tile.name with
    | some p => ∃ u url, tile.img = some u ∧ s.urls u = some url ∧ url.pic = p
    | none =>
      match s.art tile.name with
      | some p => ∃ u url, tile.img = some u ∧ s.urls u = some url ∧ url.pic = p
      | none => tile.img = none := by
  have g := ginv_reachable h
  have hsg : s.shown = s.gen := by
    rcases g.live with hl | ⟨i, r, hri, -⟩
    · exact hl
    · rw [hr i] at hri; cases hri
  have hf := g.fresh hw hsg t tile ht hs
  unfold FreshTile at hf
  rw [hd t tile ht hs] at hf
  exact hf


/-! ## The fixed model (`fix = true`): pixels, orphans, the batch -/

structure FCore (s : State) : Prop where
  ownFrame : ∀ n p, s.frame n = some p → p.owner = n
  ownArt : ∀ n p, s.art n = some p → p.owner = n
  ownChain : ∀ j ∈ s.chain, j.pic.owner = j.name
  ownPull : ∀ i n p, s.pulls i = some (n, p) → p.owner = n
  ownTJob : ∀ n p, s.tJob = some ⟨n, some p⟩ → p.owner = n
  thumbCore : s.tRun = true → s.tCancel = false → ∀ n, s.tJob = some ⟨n, none⟩ →
    s.cur = none → s.core = some n
  tjobRun : s.tJob.isSome → s.tRun = true
  modalSess : s.tRun = true → s.tCancel = false →
    (∀ w, s.sess ≠ .unloading w) ∧ (∀ x y l, s.sess ≠ .renaming x y l)
  curCore : ∀ g, s.cur = some g → s.core = some g
  card : ∀ g c, s.card = some (g, c) → g = c
  libFrame : ∀ n, (s.frame n).isSome → n ∈ s.lib ∨ n ∈ s.delPending
  delGone : ∀ n ∈ s.delPending, s.frame n = none ∧ s.gone n = true
  curLib : ∀ n, s.cur = some n → n ∈ s.lib ∧ n ∉ s.delPending
  outLib : ∀ b w, s.sess = .loadOut b w → b ∈ s.lib ∧ b ∉ s.delPending
  restLib : ∀ b, s.sess = .loadRestore b → b ∈ s.lib ∧ b ∉ s.delPending
  renLib : ∀ x y l, s.sess = .renaming x y l → x ∈ s.lib ∧ s.gone x = true ∧ x ∉ s.delPending ∧
    y ∉ s.delPending ∧ (l = true → s.cur = none ∧ s.core = some x) ∧ (l = false → s.cur ≠ some x)
  wChain : ∀ j ∈ s.chain, s.gone j.name = false → j.name ∈ s.lib
  wPull : ∀ i n p, s.pulls i = some (n, p) → s.gone n = false → n ∈ s.lib
  wTJob : ∀ n e, s.tJob = some ⟨n, e⟩ → s.gone n = false → n ∈ s.lib
  wCands : ∀ n ∈ s.tCands, s.gone n = false → n ∈ s.lib
  noClobber : s.clobbered = false

theorem fcore_init : FCore init := by
  constructor <;> simp [init]

theorem fcore_storeFrame {s : State} (h : FCore s) : FCore (storeFrame true s).1 := by
  unfold storeFrame
  split
  · rename_i g c hcur hcore
    split
    · exact h
    · rename_i hne
      have hgc : c = g := by simpa using hne
      exact { h with
        ownChain := by
          intro j hj; simp only [List.mem_append, List.mem_singleton] at hj
          rcases hj with hj | hj
          · exact h.ownChain j hj
          · subst hj; simp [hgc]
        wChain := by
          intro j hj; simp only [List.mem_append, List.mem_singleton] at hj
          rcases hj with hj | hj
          · exact h.wChain j hj
          · subst hj; intro _; exact (h.curLib g hcur).1 }
  · exact h

theorem storeFrame_fields (fix : Bool) (s : State) :
    (storeFrame fix s).1.cur = s.cur ∧ (storeFrame fix s).1.sess = s.sess ∧
    (storeFrame fix s).1.tRun = s.tRun ∧ (storeFrame fix s).1.tCancel = s.tCancel ∧
    (storeFrame fix s).1.core = s.core ∧ (storeFrame fix s).1.card = s.card := by
  unfold storeFrame; split
  · split <;> exact ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
  · exact ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩

theorem storeFrame_eq (fix : Bool) (s : State) :
    ∃ c k, (storeFrame fix s).1 = { s with chain := c, clock := k } := by
  unfold storeFrame; split
  · split
    · exact ⟨s.chain, s.clock, rfl⟩
    · exact ⟨_, _, rfl⟩
  · exact ⟨s.chain, s.clock, rfl⟩

theorem mem_import {l : List Nat} {n m : Nat} (h : m ∈ l ∨ m = n) :
    m ∈ (if n ∈ l then l else n :: l) := by
  split
  · rcases h with h | h
    · exact h
    · subst h; assumption
  · rcases h with h | h
    · exact List.mem_cons_of_mem _ h
    · subst h; exact List.mem_cons_self

theorem fcore_step (s : State) (h : FCore s) (e : Ev) : FCore (step true s e) := by
  cases e
  case loadBegin b =>
    simp only [step]
    split
    · rename_i hg
      obtain ⟨hidle, hb, hbd⟩ := hg
      split
      · have h1 := fcore_storeFrame h
        obtain ⟨c, k, hsf⟩ := storeFrame_eq true s
        rw [hsf] at h1 ⊢
        exact { h1 with
          modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
          outLib := by intro b' w hb'; simp at hb'; obtain ⟨rfl, -⟩ := hb'; exact ⟨hb, hbd⟩
          restLib := by intro b' hb'; simp at hb'
          renLib := by intro x y l hr; simp at hr }
      · exact { h with
          modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
          outLib := by intro b' w hb'; simp at hb'
          restLib := by intro b' hb'; simp at hb'; subst hb'; exact ⟨hb, hbd⟩
          renLib := by intro x y l hr; simp at hr }
    · exact h
  case loadOutDone =>
    simp only [step]
    split
    · rename_i b w hs
      split
      · have hb := h.outLib b w hs
        exact { h with
          modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
          outLib := by intro b' w' hb'; simp at hb'
          restLib := by intro b' hb'; simp at hb'; subst hb'; exact hb
          renLib := by intro x y l hr; simp at hr }
      · exact h
    · exact h
  case loadInit =>
    simp only [step]
    split
    · rename_i b hs
      have hb := h.restLib b hs
      exact { h with
        thumbCore := by intro _ _ n _ hc; simp at hc
        modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
        curCore := by intro g hg; simp at hg; subst hg; rfl
        curLib := by intro n hn; simp at hn; subst hn; exact hb
        outLib := by intro b' w hb'; simp at hb'
        restLib := by intro b' hb'; simp at hb'
        renLib := by intro x y l hr; simp at hr }
    · exact h
  case unloadBegin =>
    simp only [step]
    split
    · rename_i hg
      obtain ⟨hidle, -, hm⟩ := hg
      have h1 := fcore_storeFrame h
      obtain ⟨c, k, hsf⟩ := storeFrame_eq true s
      rw [hsf] at h1 ⊢
      exact { h1 with
        modalSess := by
          intro ht hc; simp only [modalUp] at hm; dsimp only at ht hc; simp [ht, hc] at hm
        outLib := by intro b' w hb'; simp at hb'
        restLib := by intro b' hb'; simp at hb'
        renLib := by intro x y l hr; simp at hr }
    · exact h
  case unloadFinish =>
    simp only [step]
    split
    · rename_i w hs
      split
      · exact { h with
          thumbCore := by intro ht hc; exact absurd hs ((h.modalSess ht hc).1 w)
          modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
          curCore := by intro g hg; simp at hg
          curLib := by intro n hn; simp at hn
          outLib := by intro b' w hb'; simp at hb'
          restLib := by intro b' hb'; simp at hb'
          renLib := by intro x y l hr; simp at hr }
      · exact h
    · exact h
  case tick =>
    simp only [step]; split
    · exact fcore_storeFrame h
    · exact h
  case hide =>
    simp only [step]; split
    · exact fcore_storeFrame h
    · exact h
  case forced => exact fcore_storeFrame h
  case pause =>
    simp only [step]; split
    · have h1 : FCore (storeFrame true { s with paused := true }).1 := fcore_storeFrame { h with }
      exact { h1 with
        card := by
          intro g c hc; simp only [cardOf] at hc
          split at hc
          · split at hc
            · cases hc
            · rename_i hne; cases hc; exact (by simpa using hne : _ = _).symm
          · cases hc }
    · exact h
  case resume =>
    simp only [step]; split
    · exact { h with }
    · exact h
  case encodeDone =>
    simp only [step]
    split
    · rename_i j rest hch
      have hj := h.ownChain j (by rw [hch]; exact List.mem_cons_self)
      have hjw := h.wChain j (by rw [hch]; exact List.mem_cons_self)
      split
      · exact h
      · split
        · exact { h with
            ownChain := by intro j' hj'; exact h.ownChain j' (by rw [hch]; exact List.mem_cons_of_mem _ hj')
            wChain := by intro j' hj'; exact h.wChain j' (by rw [hch]; exact List.mem_cons_of_mem _ hj') }
        · rename_i _ hgone
          have hg : s.gone j.name = false := by simpa using hgone
          have hnl := hjw hg
          exact { h with
            ownFrame := by
              intro n p hp; simp only [upd_apply] at hp
              split at hp
              · cases hp; subst_vars; exact hj
              · exact h.ownFrame n p hp
            libFrame := by
              intro n hn; simp only [upd_apply] at hn
              split at hn
              · subst_vars; exact Or.inl hnl
              · exact h.libFrame n hn
            delGone := by
              intro n hn; simp only [upd_apply]
              split
              · subst_vars; rw [(h.delGone _ hn).2] at hg; cases hg
              · exact h.delGone n hn
            ownChain := by
              intro j' hj'; simp only [List.mem_cons] at hj'
              rcases hj' with hj' | hj'
              · subst hj'; exact hj
              · exact h.ownChain j' (by rw [hch]; exact List.mem_cons_of_mem _ hj')
            wChain := by
              intro j' hj'; simp only [List.mem_cons] at hj'
              rcases hj' with hj' | hj'
              · subst hj'; exact hjw
              · exact h.wChain j' (by rw [hch]; exact List.mem_cons_of_mem _ hj') }
    · exact h
  case putDone =>
    simp only [step]
    split
    · rename_i j rest hch
      split
      · exact { h with
          ownChain := by intro j' hj'; exact h.ownChain j' (by rw [hch]; exact List.mem_cons_of_mem _ hj')
          wChain := by intro j' hj'; exact h.wChain j' (by rw [hch]; exact List.mem_cons_of_mem _ hj') }
      · exact h
    · exact h
  case importGame n =>
    simp only [step]
    split
    · rename_i hg
      obtain ⟨hidle, hnd⟩ := hg
      exact { h with
        ownArt := by
          intro m p hp; simp only [upd_apply] at hp
          split at hp
          · cases hp; subst_vars; rfl
          · exact h.ownArt m p hp
        libFrame := by
          intro m hm; rcases h.libFrame m hm with hl | hl
          · exact Or.inl (mem_import (Or.inl hl))
          · exact Or.inr hl
        delGone := by
          intro m hm; simp only [upd_apply]
          split
          · subst_vars; exact absurd hm hnd
          · exact h.delGone m hm
        curLib := by
          intro m hm; obtain ⟨h1, h2⟩ := h.curLib m hm; exact ⟨mem_import (Or.inl h1), h2⟩
        outLib := by intro b w hb; rw [hidle] at hb; cases hb
        restLib := by intro b hb; rw [hidle] at hb; cases hb
        renLib := by intro x y l hr; rw [hidle] at hr; cases hr
        wChain := by
          intro j hj; simp only [upd_apply]; split
          · intro _; subst_vars; exact mem_import (Or.inr rfl)
          · intro hg; exact mem_import (Or.inl (h.wChain j hj hg))
        wPull := by
          intro i m p hp; simp only [upd_apply]; split
          · intro _; subst_vars; exact mem_import (Or.inr rfl)
          · intro hg; exact mem_import (Or.inl (h.wPull i m p hp hg))
        wTJob := by
          intro m e hm; simp only [upd_apply]; split
          · intro _; subst_vars; exact mem_import (Or.inr rfl)
          · intro hg; exact mem_import (Or.inl (h.wTJob m e hm hg))
        wCands := by
          intro m hm; simp only [upd_apply]; split
          · intro _; subst_vars; exact mem_import (Or.inr rfl)
          · intro hg; exact mem_import (Or.inl (h.wCands m hm hg)) }
    · exact h
  case delKeys n =>
    simp only [step]
    split
    · rename_i hg
      obtain ⟨hidle, hcur, hnd⟩ := hg
      exact { h with
        ownFrame := by
          intro m p hp; simp only [upd_apply] at hp
          split at hp
          · cases hp
          · exact h.ownFrame m p hp
        ownArt := by
          intro m p hp; simp only [upd_apply] at hp
          split at hp
          · cases hp
          · exact h.ownArt m p hp
        libFrame := by
          intro m hm; simp only [upd_apply] at hm
          split at hm
          · cases hm
          · rcases h.libFrame m hm with hl | hl
            · exact Or.inl hl
            · exact Or.inr (List.mem_cons_of_mem _ hl)
        delGone := by
          intro m hm; simp only [List.mem_cons] at hm; simp only [upd_apply]
          rcases hm with hm | hm
          · subst hm; simp
          · split
            · simp
            · exact h.delGone m hm
        curLib := by
          intro m hm; obtain ⟨h1, h2⟩ := h.curLib m hm
          refine ⟨h1, ?_⟩; simp only [List.mem_cons, not_or]
          exact ⟨fun e => hcur (e ▸ hm), h2⟩
        outLib := by intro b w hb; rw [hidle] at hb; cases hb
        restLib := by intro b hb; rw [hidle] at hb; cases hb
        renLib := by intro x y l hr; rw [hidle] at hr; cases hr
        wChain := by
          intro j hj; simp only [upd_apply]; split
          · intro hc; cases hc
          · exact h.wChain j hj
        wPull := by
          intro i m p hp; simp only [upd_apply]; split
          · intro hc; cases hc
          · exact h.wPull i m p hp
        wTJob := by
          intro m e hm; simp only [upd_apply]; split
          · intro hc; cases hc
          · exact h.wTJob m e hm
        wCands := by
          intro m hm; simp only [upd_apply]; split
          · intro hc; cases hc
          · exact h.wCands m hm }
    · exact h
  case delRecent n =>
    simp only [step]
    split
    · rename_i hnd
      have hng := (h.delGone n hnd).2
      have hnf := (h.delGone n hnd).1
      have keep : ∀ m, m ∈ s.lib → m ≠ n → m ∈ s.lib.filter (· ≠ n) := by
        intro m hm hmn; simp [List.mem_filter, hm, hmn]
      have gonel : ∀ m, s.gone m = false → m ∈ s.lib → m ∈ s.lib.filter (· ≠ n) := by
        intro m hg hm; apply keep m hm; intro e; subst e; rw [hng] at hg; cases hg
      exact { h with
        libFrame := by
          intro m hm
          rcases h.libFrame m hm with hl | hl
          · left; apply keep m hl; intro e; subst e; rw [hnf] at hm; cases hm
          · by_cases hmn : m = n
            · subst hmn; rw [hnf] at hm; cases hm
            · right; simp [List.mem_filter, hl, hmn]
        delGone := by
          intro m hm; simp only [List.mem_filter] at hm; exact h.delGone m hm.1
        curLib := by
          intro m hm; obtain ⟨h1, h2⟩ := h.curLib m hm
          have hmn : m ≠ n := fun e => h2 (e ▸ hnd)
          refine ⟨keep m h1 hmn, ?_⟩; simp only [List.mem_filter, not_and]; intro hc; exact absurd hc h2
        outLib := by
          intro b w hb; obtain ⟨h1, h2⟩ := h.outLib b w hb
          have hbn : b ≠ n := fun e => h2 (e ▸ hnd)
          refine ⟨keep b h1 hbn, ?_⟩; simp only [List.mem_filter, not_and]; intro hc; exact absurd hc h2
        restLib := by
          intro b hb; obtain ⟨h1, h2⟩ := h.restLib b hb
          have hbn : b ≠ n := fun e => h2 (e ▸ hnd)
          refine ⟨keep b h1 hbn, ?_⟩; simp only [List.mem_filter, not_and]; intro hc; exact absurd hc h2
        renLib := by
          intro x y l hr; obtain ⟨h1, h2, h3, h4, h5, h6⟩ := h.renLib x y l hr
          have hxn : x ≠ n := fun e => h3 (e ▸ hnd)
          refine ⟨keep x h1 hxn, h2, ?_, ?_, h5, h6⟩
          · simp only [List.mem_filter, not_and]; intro hc; exact absurd hc h3
          · simp only [List.mem_filter, not_and]; intro hc; exact absurd hc h4
        wChain := fun j hj hg => gonel _ hg (h.wChain j hj hg)
        wPull := fun i m p hp hg => gonel _ hg (h.wPull i m p hp hg)
        wTJob := fun m e hm hg => gonel _ hg (h.wTJob m e hm hg)
        wCands := fun m hm hg => gonel _ hg (h.wCands m hm hg) }
    · exact h
  case renBegin x y =>
    simp only [step]
    split
    · rename_i hg
      obtain ⟨hidle, hm, hx, hxy, hxd, hyd⟩ := hg
      have hmod : ¬ (s.tRun = true ∧ s.tCancel = false) := by
        intro ⟨a, b⟩; simp [modalUp, a, b] at hm
      have gonex : ∀ m, (upd s.gone x true) m = false → s.gone m = false ∧ m ≠ x := by
        intro m hg; simp only [upd_apply] at hg; split at hg
        · cases hg
        · rename_i hmx; exact ⟨hg, hmx⟩
      exact { h with
        thumbCore := by intro a b; exact absurd ⟨a, b⟩ hmod
        modalSess := by intro a b; exact absurd ⟨a, b⟩ hmod
        curCore := by
          intro m hc; dsimp only at hc; split at hc
          · cases hc
          · exact h.curCore m hc
        delGone := by
          intro m hmd; dsimp only at hmd; refine ⟨(h.delGone m hmd).1, ?_⟩
          simp only [upd_apply]; split
          · rfl
          · exact (h.delGone m hmd).2
        curLib := by
          intro m hc; dsimp only at hc; split at hc
          · cases hc
          · exact h.curLib m hc
        outLib := by intro b w hb; simp at hb
        restLib := by intro b hb; simp at hb
        renLib := by
          intro x' y' l hr; simp only [Sess.renaming.injEq] at hr
          obtain ⟨rfl, rfl, rfl⟩ := hr
          refine ⟨hx, by simp, hxd, hyd, ?_, ?_⟩
          · intro hl; dsimp only; rw [ifp hl]
            exact ⟨rfl, h.curCore x (of_decide_eq_true hl)⟩
          · intro hl; dsimp only; rw [ifn (by simp [hl])]; exact of_decide_eq_false hl
        wChain := fun j hj hg => h.wChain j hj (gonex _ hg).1
        wPull := fun i m p hp hg => h.wPull i m p hp (gonex _ hg).1
        wTJob := fun m e hm hg => h.wTJob m e hm (gonex _ hg).1
        wCands := fun m hm hg => h.wCands m hm (gonex _ hg).1 }
    · exact h
  case renMove =>
    simp only [step]
    split
    · rename_i x y l hs
      obtain ⟨hx, hgx, hxd, hyd, hl1, hl0⟩ := h.renLib x y l hs
      have hnomod : s.tRun = true → s.tCancel = false → False :=
        fun a b => (h.modalSess a b).2 x y l hs
      split
      · -- collision: rolled back whole
        exact { h with
          thumbCore := fun a b => (hnomod a b).elim
          modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
          curCore := by
            intro m hc; dsimp only at hc; split at hc
            · rename_i hlt; cases hc; exact (hl1 hlt).2
            · exact h.curCore m hc
          delGone := by
            intro m hmd; dsimp only at hmd; refine ⟨(h.delGone m hmd).1, ?_⟩
            simp only [upd_apply]; rw [ifn (fun (e : m = x) => hxd (e ▸ hmd))]; exact (h.delGone m hmd).2
          curLib := by
            intro m hc; dsimp only at hc; split at hc
            · cases hc; exact ⟨hx, hxd⟩
            · exact h.curLib m hc
          outLib := by intro b w hb; simp at hb
          restLib := by intro b hb; simp at hb
          renLib := by intro x' y' l' hr; simp at hr
          wChain := by
            intro j hj; simp only [upd_apply]; split
            · intro _; subst_vars; exact hx
            · exact h.wChain j hj
          wPull := by
            intro i m p hp; simp only [upd_apply]; split
            · intro _; subst_vars; exact hx
            · exact h.wPull i m p hp
          wTJob := by
            intro m e hm; simp only [upd_apply]; split
            · intro _; subst_vars; exact hx
            · exact h.wTJob m e hm
          wCands := by
            intro m hm; simp only [upd_apply]; split
            · intro _; subst_vars; exact hx
            · exact h.wCands m hm }
      · -- dbMoveKeys: every record moves to the new name
        have inl : ∀ m, m ∈ s.lib → m ≠ x → m ∈ y :: s.lib.filter (· ≠ x) := by
          intro m hm hmx; exact List.mem_cons_of_mem _ (by simp [List.mem_filter, hm, hmx])
        have goney : ∀ m, (upd s.gone y false) m = false → (m ≠ y → m ∈ s.lib) →
            m ∈ y :: s.lib.filter (· ≠ x) := by
          intro m hg hm; simp only [upd_apply] at hg; split at hg
          · subst_vars; exact List.mem_cons_self
          · rename_i hmy
            apply inl m (hm hmy); intro e; subst e; rw [hgx] at hg; cases hg
        have goney' : ∀ m, (upd s.gone y false) m = false → m ≠ y → s.gone m = false := by
          intro m hg hmy; simp only [upd_apply] at hg; rw [ifn hmy] at hg; exact hg
        exact { h with
          ownFrame := by
            intro m p hp; simp only [upd_apply] at hp
            split at hp
            · cases hp
            · split at hp
              · rename_i _ hmy; subst hmy
                cases hfx : s.frame x with
                | none => rw [hfx] at hp; cases hp
                | some p0 =>
                  rw [hfx] at hp; simp only [Option.map_some, Option.some.injEq] at hp; subst hp
                  simp [relabel, h.ownFrame x p0 hfx]
              · exact h.ownFrame m p hp
          ownArt := by
            intro m p hp; simp only [upd_apply] at hp
            split at hp
            · cases hp
            · split at hp
              · rename_i _ hmy; subst hmy
                cases hfx : s.art x with
                | none => rw [hfx] at hp; cases hp
                | some p0 =>
                  rw [hfx] at hp; simp only [Option.map_some, Option.some.injEq] at hp; subst hp
                  simp [relabel, h.ownArt x p0 hfx]
              · exact h.ownArt m p hp
          thumbCore := fun a b => (hnomod a b).elim
          modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
          curCore := by
            intro m hc; dsimp only at hc; split at hc
            · rename_i hlt; cases hc; rw [(hl1 hlt).2]; simp [relabel]
            · rename_i hlf
              have hmx : m ≠ x := fun e => hl0 (by simpa using hlf) (e ▸ hc)
              rw [h.curCore m hc]; simp [relabel, hmx]
          card := by
            intro g c hc
            cases hcd : s.card with
            | none => rw [hcd] at hc; cases hc
            | some gc =>
              rw [hcd] at hc; simp only [Option.map_some, Option.some.injEq, Prod.mk.injEq] at hc
              obtain ⟨rfl, rfl⟩ := hc
              rw [h.card gc.1 gc.2 (by rw [hcd])]
          libFrame := by
            intro m hm; simp only [upd_apply] at hm
            split at hm
            · cases hm
            · rename_i hmx
              split at hm
              · rename_i hmy; subst hmy; exact Or.inl List.mem_cons_self
              · rcases h.libFrame m hm with hl | hl
                · exact Or.inl (inl m hl hmx)
                · exact Or.inr hl
          delGone := by
            intro m hmd; dsimp only at hmd
            have hmx : m ≠ x := fun e => hxd (e ▸ hmd)
            have hmy : m ≠ y := fun e => hyd (e ▸ hmd)
            simp only [upd_apply, hmx, hmy, ite_false]
            exact h.delGone m hmd
          curLib := by
            intro m hc; dsimp only at hc
            cases l
            · rw [ifn (by simp)] at hc
              obtain ⟨h1, h2⟩ := h.curLib m hc
              exact ⟨inl m h1 (fun e => hl0 rfl (e ▸ hc)), h2⟩
            · rw [ifp rfl] at hc; cases hc; exact ⟨List.mem_cons_self, hyd⟩
          outLib := by intro b w hb; simp at hb
          restLib := by intro b hb; simp at hb
          renLib := by intro x' y' l' hr; simp at hr
          wChain := fun j hj hg => goney _ hg (fun hy => h.wChain j hj (goney' _ hg hy))
          wPull := fun i m p hp hg => goney _ hg (fun hy => h.wPull i m p hp (goney' _ hg hy))
          wTJob := fun m e hm hg => goney _ hg (fun hy => h.wTJob m e hm (goney' _ hg hy))
          wCands := fun m hm hg => goney _ hg (fun hy => h.wCands m hm (goney' _ hg hy)) }
    · exact h
  case removeLocal n =>
    simp only [step]; split
    · exact { h with
        ownArt := by
          intro m p hp; simp only [upd_apply] at hp
          split at hp
          · cases hp
          · exact h.ownArt m p hp }
    · exact h
  case pullList n =>
    simp only [step]; split
    · rename_i hg
      exact { h with
        ownPull := by
          intro i m p hp; simp only [upd_apply] at hp
          split at hp
          · cases hp; rfl
          · exact h.ownPull i m p hp
        wPull := by
          intro i m p hp; simp only [upd_apply] at hp
          split at hp
          · cases hp; intro _; exact hg.1
          · exact h.wPull i m p hp }
    · exact h
  case pullWrite i =>
    simp only [step]; split
    · rename_i n p hp
      have hpo := h.ownPull i n p hp
      have hpw := h.wPull i n p hp
      have hs1 : FCore { s with pulls := upd s.pulls i none } := { h with
        ownPull := by
          intro i' m q hq; simp only [upd_apply] at hq
          split at hq
          · cases hq
          · exact h.ownPull i' m q hq
        wPull := by
          intro i' m q hq; simp only [upd_apply] at hq
          split at hq
          · cases hq
          · exact h.wPull i' m q hq }
      split
      · exact hs1
      · rename_i hgone
        have hg : s.gone n = false := by simp at hgone; exact hgone.1.1.1
        exact { hs1 with
          ownFrame := by
            intro m q hq; simp only [upd_apply] at hq
            split at hq
            · rename_i hmn; cases hq; rw [hmn]; exact hpo
            · exact h.ownFrame m q hq
          libFrame := by
            intro m hm; simp only [upd_apply] at hm
            split at hm
            · subst_vars; exact Or.inl (hpw hg)
            · exact h.libFrame m hm
          delGone := by
            intro m hm; simp only [upd_apply]
            split
            · subst_vars; rw [(h.delGone _ hm).2] at hg; cases hg
            · exact h.delGone m hm }
    · exact h
  case thumbStart skip =>
    simp only [step]; split
    · rename_i hg
      obtain ⟨-, -, hidle⟩ := hg
      exact { h with
        ownTJob := by intro n p hp; cases hp
        thumbCore := by intro _ _ n hn; cases hn
        tjobRun := fun _ => rfl
        modalSess := fun _ _ =>
          ⟨fun w hc => by rw [hc] at hidle; simp [Sess.restoring] at hidle,
           fun x y l hc => by rw [hc] at hidle; simp [Sess.restoring] at hidle⟩
        wTJob := by intro n e hn; cases hn
        wCands := by
          intro n hn _; simp only [List.mem_filter] at hn; exact hn.1 }
    · exact h
  case thumbInit =>
    simp only [step]; split
    · rename_i hg
      obtain ⟨hrun, hnone⟩ := hg
      split
      · rename_i n rest hc
        split
        · exact { h with
            wCands := by
              intro m hm; exact h.wCands m (by rw [hc]; exact List.mem_cons_of_mem _ hm) }
        · rename_i hnc
          have hcn : s.cur = none := by
            cases hcur : s.cur with
            | none => rfl
            | some _ => exact absurd (Or.inr (by simp [hcur])) hnc
          have htc : s.tCancel = false := by
            cases hh : s.tCancel with
            | false => rfl
            | true => exact absurd (Or.inl hh) hnc
          exact { h with
            ownTJob := by intro m p hp; simp at hp
            thumbCore := by intro _ _ m hm _; simp at hm; subst hm; rfl
            tjobRun := fun _ => hrun
            curCore := by intro g hg'; simp only [hcn] at hg'; cases hg'
            renLib := by
              intro x y l hr
              exact absurd hr ((h.modalSess hrun htc).2 x y l)
            wTJob := by
              intro m e hm; simp at hm; obtain ⟨rfl, -⟩ := hm
              exact h.wCands _ (by rw [hc]; exact List.mem_cons_self) }
      · exact h
    · exact h
  case thumbCapture =>
    simp only [step]; split
    · rename_i n c htj hcore
      split
      · exact { h with
          ownTJob := by intro m p hp; cases hp
          thumbCore := by intro _ _ m hm; cases hm
          tjobRun := by intro hc; cases hc
          wTJob := by intro m e hm; cases hm
          wCands := by intro m hm; exact h.wCands m (List.mem_of_mem_tail hm) }
      · rename_i hc
        have hrun := h.tjobRun (by rw [htj]; rfl)
        have hcn : s.tCancel = false ∧ s.cur = none := by
          simp only [not_or] at hc; exact ⟨by simpa using hc.1, by simpa using hc.2⟩
        have hcore' := h.thumbCore hrun hcn.1 n htj hcn.2
        rw [hcore] at hcore'; cases hcore'
        exact { h with
          ownTJob := by intro m p hp; simp at hp; obtain ⟨rfl, rfl⟩ := hp; rfl
          thumbCore := by intro _ _ m hm; simp at hm
          tjobRun := fun _ => hrun
          wTJob := by intro m e hm; simp at hm; obtain ⟨rfl, -⟩ := hm; exact h.wTJob _ _ htj }
    · rename_i n htj hcore
      exact { h with
        ownTJob := by intro m p hp; cases hp
        thumbCore := by intro _ _ m hm; cases hm
        tjobRun := by intro hc; cases hc
        wTJob := by intro m e hm; cases hm
        wCands := by intro m hm; exact h.wCands m (List.mem_of_mem_tail hm) }
    · exact h
  case thumbPut =>
    simp only [step]; split
    · rename_i n p htj
      have hpo := h.ownTJob n p htj
      have hpw := h.wTJob n (some p) htj
      have hs1 : FCore { s with tJob := none, tCands := s.tCands.tail } := { h with
          ownTJob := by intro m q hq; cases hq
          thumbCore := by intro _ _ m hm; cases hm
          tjobRun := by intro hc; cases hc
          wTJob := by intro m e hm; cases hm
          wCands := by intro m hm; exact h.wCands m (List.mem_of_mem_tail hm) }
      split
      · exact hs1
      · rename_i hgone
        have hg : s.gone n = false ∧ s.frame n = none := by
          constructor
          · cases h1 : s.gone n <;> simp_all
          · cases h2 : s.frame n <;> simp_all
        exact { hs1 with
          ownFrame := by
            intro m q hq; simp only [upd_apply] at hq
            split at hq
            · rename_i hmn; cases hq; rw [hmn]; exact hpo
            · exact h.ownFrame m q hq
          libFrame := by
            intro m hm; simp only [upd_apply] at hm
            split at hm
            · subst_vars; exact Or.inl (hpw hg.1)
            · exact h.libFrame m hm
          delGone := by
            intro m hm; simp only [upd_apply]
            split
            · subst_vars; rw [(h.delGone _ hm).2] at hg; cases hg.1
            · exact h.delGone m hm
          noClobber := by simp [h.noClobber, hg.2] }
    · exact h
  case thumbBlank =>
    simp only [step]; split
    · exact { h with
        ownTJob := by intro m p hp; cases hp
        thumbCore := by intro _ _ m hm; cases hm
        tjobRun := by intro hc; cases hc
        wTJob := by intro m e hm; cases hm
        wCands := by intro m hm; exact h.wCands m (List.mem_of_mem_tail hm) }
    · exact h
  case loadFail =>
    simp only [step]; split
    · exact { h with
        modalSess := fun _ _ => ⟨fun _ => by simp, fun _ _ _ => by simp⟩
        outLib := by intro b' w hb'; simp at hb'
        restLib := by intro b' hb'; simp at hb'
        renLib := by intro x y l hr; simp at hr }
    · exact h
  case thumbCancel =>
    simp only [step]; split
    · exact { h with
        thumbCore := by intro _ hc; cases hc
        modalSess := by intro _ hc; cases hc }
    · exact h
  case thumbEnd =>
    simp only [step]; split
    · rename_i hg
      exact { h with
        thumbCore := by intro hc; cases hc
        tjobRun := by intro hc; rw [hg.2.1] at hc; cases hc
        modalSess := by intro hc; cases hc }
    · exact h
  all_goals
    simp only [step]
    repeat' split
    all_goals first
      | exact h
      | exact { h with }
      | (unfold paintTile; exact { h with })
      | (unfold paintMenu; dsimp only; split <;> exact { h with })
      | (unfold closeMenu; split <;> exact { h with })
      | (unfold emptyMenu; exact { h with })

/-- What the grid and the menu hold is some game's pixels under that game's
key. -/
structure FView (s : State) : Prop where
  ownUrl : ∀ u url, s.urls u = some url → url.pic.owner = url.key.game
  ownTile : ∀ t tile p, s.tiles t = some tile →
    (tile.fetch = .frameWait (some p) ∨ tile.fetch = .artWait (some p)) → p.owner = tile.name
  ownMPic : ∀ e mp p, s.mpics e = some mp →
    (mp.fetch = .frameWait (some p) ∨ mp.fetch = .artWait (some p)) → p.owner = mp.name

/-- The menu head (fixed): the attached picture shows `tileMenuPicUrl`. -/
structure MInv (s : State) : Prop where
  head : ∀ e mp u, s.menuHead = some e → s.mpics e = some mp → mp.img = some u → s.menuUrl = some u

theorem fview_init : FView init := by constructor <;> simp [init]
theorem minv_init : MInv init := by constructor; simp [init]

theorem fview_setFetch {s : State} (h : FView s) {t : Nat} {tile : Tile} (f : Fetch)
    (hf : ∀ p, (f = .frameWait (some p) ∨ f = .artWait (some p)) → p.owner = tile.name) :
    FView { s with tiles := upd s.tiles t (some { tile with fetch := f }) } := { h with
  ownTile := by
    intro t' tile' p ht' hp; simp only [upd_apply] at ht'
    split at ht'
    · cases ht'; exact hf p hp
    · exact h.ownTile t' tile' p ht' hp }

theorem fview_setMFetch {s : State} (h : FView s) {e : Nat} {mp : MPic} (f : Fetch)
    (hf : ∀ p, (f = .frameWait (some p) ∨ f = .artWait (some p)) → p.owner = mp.name) :
    FView { s with mpics := upd s.mpics e (some { mp with fetch := f }) } := { h with
  ownMPic := by
    intro e' mp' p he' hp; simp only [upd_apply] at he'
    split at he'
    · cases he'; exact hf p hp
    · exact h.ownMPic e' mp' p he' hp }

theorem fview_revokeArr {s : State} (h : FView s) (a : Arr) :
    ∀ u url, revokeArr a s.urls u = some url → url.pic.owner = url.key.game := by
  intro u url hu
  obtain ⟨url0, h1, h2, h3, -⟩ := revokeArr_some hu
  rw [h2, h3]; exact h.ownUrl u url0 h1

theorem fview_revokeOne {s : State} (h : FView s) (o : Option Nat) :
    ∀ u url, revokeOne o s.urls u = some url → url.pic.owner = url.key.game := by
  intro u url hu
  obtain ⟨url0, h1, h2, h3, -⟩ := revokeOne_some hu
  rw [h2, h3]; exact h.ownUrl u url0 h1

theorem fview_closeMenu {s : State} (h : FView s) : FView (closeMenu s) := by
  unfold closeMenu; split
  · exact { h with }
  · exact h

theorem fview_emptyMenu {s : State} (h : FView s) : FView (emptyMenu s) := by
  unfold emptyMenu
  exact { h with ownUrl := fview_revokeOne h _ }

theorem fview_storeFrame {s : State} (h : FView s) : FView (storeFrame true s).1 := by
  unfold storeFrame; split
  · split
    · exact h
    · exact { h with }
  · exact h

theorem fview_step (s : State) (hc : FCore s) (h : FView s) (e : Ev) : FView (step true s e) := by
  cases e
  case renderMeta i =>
    simp only [step]; split
    · split
      · exact { h with ownUrl := fview_revokeArr h _ }
      · exact { h with }
    · exact h
  case renderCommit i =>
    simp only [step]; split
    · split
      · exact { h with
          ownUrl := fview_revokeArr h _
          ownTile := by
            intro t tile p ht hp; simp only [mkTiles] at ht
            split at ht
            · cases ht; simp at hp; exact hc.ownFrame _ p hp
            · exact h.ownTile t tile p ht hp }
      · exact { h with }
    · exact h
  case fetchFrame t =>
    simp only [step]; split
    · rename_i tile ht
      split
      · rename_i p hfe
        have hpo := h.ownTile t tile p ht (Or.inl hfe)
        split
        · unfold paintTile
          exact {
            ownUrl := by
              intro u url hu; simp only [upd_apply] at hu
              split at hu
              · cases hu; exact hpo
              · exact h.ownUrl u url hu
            ownTile := by
              intro t' tile' q ht' hq; simp only [upd_apply] at ht'
              split at ht'
              · cases ht'; simp at hq
              · exact h.ownTile t' tile' q ht' hq
            ownMPic := h.ownMPic }
        · exact fview_setFetch h _ (by
            intro q hq; simp at hq; exact hc.ownArt _ q hq)
      · exact fview_setFetch h _ (by
          intro q hq; simp at hq; exact hc.ownArt _ q hq)
      · exact h
    · exact h
  case fetchArt t =>
    simp only [step]; split
    · rename_i tile ht
      split
      · rename_i p hfe
        have hpo := h.ownTile t tile p ht (Or.inr hfe)
        split
        · unfold paintTile
          exact {
            ownUrl := by
              intro u url hu; simp only [upd_apply] at hu
              split at hu
              · cases hu; exact hpo
              · exact h.ownUrl u url hu
            ownTile := by
              intro t' tile' q ht' hq; simp only [upd_apply] at ht'
              split at ht'
              · cases ht'; simp at hq
              · exact h.ownTile t' tile' q ht' hq
            ownMPic := h.ownMPic }
        · exact fview_setFetch h _ (by intro q hq; simp at hq)
      · exact fview_setFetch h _ (by intro q hq; simp at hq)
      · exact h
    · exact h
  case openStart n =>
    simp only [step]; split
    · exact { fview_closeMenu h with }
    · exact h
  case openDone i =>
    simp only [step]; split
    · rename_i n _
      have h0 := fview_emptyMenu h
      exact { h0 with
        ownMPic := by
          intro e mp p he hp; simp only [upd_apply] at he
          split at he
          · cases he; simp at hp; exact hc.ownFrame _ p hp
          · exact h0.ownMPic e mp p he hp }
    · exact h
  case menuClose => exact fview_closeMenu h
  case menuEmpty =>
    simp only [step]; split
    · exact fview_emptyMenu h
    · exact h
  case mFetchFrame e =>
    simp only [step]; split
    · rename_i mp he
      split
      · rename_i p hfe
        have hpo := h.ownMPic e mp p he (Or.inl hfe)
        unfold paintMenu; dsimp only; split
        · exact {
            ownUrl := by
              intro u url hu; simp only [upd_apply] at hu
              split at hu
              · cases hu; exact hpo
              · exact fview_revokeOne h _ u url hu
            ownTile := h.ownTile
            ownMPic := by
              intro e' mp' q he' hq; simp only [upd_apply] at he'
              split at he'
              · cases he'; simp at hq
              · exact h.ownMPic e' mp' q he' hq }
        · exact fview_setMFetch h _ (by intro q hq; simp at hq)
      · exact fview_setMFetch h _ (by
          intro q hq; simp at hq; exact hc.ownArt _ q hq)
      · exact h
    · exact h
  case mFetchArt e =>
    simp only [step]; split
    · rename_i mp he
      split
      · rename_i p hfe
        have hpo := h.ownMPic e mp p he (Or.inr hfe)
        unfold paintMenu; dsimp only; split
        · exact {
            ownUrl := by
              intro u url hu; simp only [upd_apply] at hu
              split at hu
              · cases hu; exact hpo
              · exact fview_revokeOne h _ u url hu
            ownTile := h.ownTile
            ownMPic := by
              intro e' mp' q he' hq; simp only [upd_apply] at he'
              split at he'
              · cases he'; simp at hq
              · exact h.ownMPic e' mp' q he' hq }
        · exact fview_setMFetch h _ (by intro q hq; simp at hq)
      · exact fview_setMFetch h _ (by intro q hq; simp at hq)
      · exact h
    · exact h
  all_goals
    simp only [step]
    repeat' split
    all_goals first
      | exact h
      | exact { h with }
      | exact { fview_storeFrame h with }
      | exact { fview_storeFrame (s := { s with paused := true }) { h with } with }

theorem minv_storeFrame {s : State} (h : MInv s) : MInv (storeFrame true s).1 := by
  unfold storeFrame; split
  · split
    · exact h
    · exact { h with }
  · exact h

theorem minv_setMFetch {s : State} (h : MInv s) {e : Nat} {mp : MPic} (he : s.mpics e = some mp)
    (f : Fetch) : MInv { s with mpics := upd s.mpics e (some { mp with fetch := f }) } := ⟨by
  intro e' mp' u hh he' hi; simp only [upd_apply] at he'
  split at he'
  · cases he'; exact h.head _ mp u hh (by rename_i hee; rw [hee]; exact he) hi
  · exact h.head e' mp' u hh he' hi⟩

theorem minv_closeMenu {s : State} (h : MInv s) : MInv (closeMenu s) := by
  unfold closeMenu; split
  · exact { h with }
  · exact h

theorem minv_emptyMenu {s : State} : MInv (emptyMenu s) := by
  unfold emptyMenu
  exact ⟨by intro e mp u hh; cases hh⟩

theorem minv_step (s : State) (h : MInv s) (e : Ev) : MInv (step true s e) := by
  cases e
  case openStart n =>
    simp only [step]; split
    · exact { minv_closeMenu h with }
    · exact h
  case openDone i =>
    simp only [step]; split
    · exact ⟨by
        intro e mp u hh he hi; simp only [Option.some.injEq] at hh; subst hh
        simp only [upd_apply, ifp] at he; cases he; cases hi⟩
    · exact h
  case menuClose => exact minv_closeMenu h
  case menuEmpty =>
    simp only [step]; split
    · exact minv_emptyMenu
    · exact h
  case mFetchFrame e =>
    simp only [step]; split
    · rename_i mp he
      split
      · unfold paintMenu; dsimp only; split
        · rename_i hc
          have hh : s.menuHead = some e := by simpa using hc.2
          exact ⟨by
            intro e' mp' u hh' he' hi
            rw [hh] at hh'; cases hh'
            simp only [upd_apply, ifp] at he'; cases he'; cases hi; rfl⟩
        · exact minv_setMFetch h he _
      · exact minv_setMFetch h he _
      · exact h
    · exact h
  case mFetchArt e =>
    simp only [step]; split
    · rename_i mp he
      split
      · unfold paintMenu; dsimp only; split
        · rename_i hc
          have hh : s.menuHead = some e := by simpa using hc.2
          exact ⟨by
            intro e' mp' u hh' he' hi
            rw [hh] at hh'; cases hh'
            simp only [upd_apply, ifp] at he'; cases he'; cases hi; rfl⟩
        · exact minv_setMFetch h he _
      · exact minv_setMFetch h he _
      · exact h
    · exact h
  all_goals
    simp only [step]
    repeat' split
    all_goals first
      | exact h
      | exact { h with }
      | exact { minv_storeFrame h with }
      | exact { minv_storeFrame (s := { s with paused := true }) { h with } with }
      | (unfold paintTile; exact { h with })

theorem fixed_inv {s : State} (h : Reachable true s) : FCore s ∧ FView s ∧ MInv s := by
  induction h with
  | init => exact ⟨fcore_init, fview_init, minv_init⟩
  | step e _ ih => exact ⟨fcore_step _ ih.1 e, fview_step _ ih.1 ih.2.1 e, minv_step _ ih.2.2 e⟩

/-! ### Theorems of the fixed model -/

/-- Every stored frame is its own game's screen. -/
theorem fixed_frame_is_its_game {s : State} (h : Reachable true s) (n : Nat) (p : Pic)
    (hp : s.frame n = some p) : p.owner = n :=
  (fixed_inv h).1.ownFrame n p hp

/-- A tile never shows another game's picture — on screen or not, however
its fetch interleaved with re-renders, re-sorts, renames, deletes, pulls,
the batch or game switches. -/
theorem fixed_tile_never_foreign {s : State} (h : Reachable true s) (t : Nat) (tile : Tile) (u : Nat)
    (ht : s.tiles t = some tile) (hi : tile.img = some u) :
    ∃ url, s.urls u = some url ∧ url.pic.owner = tile.name := by
  obtain ⟨url, h1, -, h3⟩ := (ginv_reachable h).tileImg t tile u ht hi
  refine ⟨url, h1, ?_⟩
  rw [(fixed_inv h).2.1.ownUrl u url h1]
  rcases h3 with h3 | h3 <;> rw [h3] <;> rfl

theorem fixed_no_foreign_tile {s : State} (h : Reachable true s) (t : Nat) :
    tileShowsForeign s t = false := by
  unfold tileShowsForeign
  split
  · rename_i tile ht
    cases hi : tile.img with
    | none => simp
    | some u =>
      obtain ⟨url, h1, h2⟩ := fixed_tile_never_foreign h t tile u ht hi
      simp [h1, h2]
  · rfl

/-- The menu's picture is never another game's either. -/
theorem fixed_menu_never_foreign {s : State} (h : Reachable true s) (e : Nat) (mp : MPic) (u : Nat)
    (he : s.mpics e = some mp) (hi : mp.img = some u) :
    ∃ url, s.urls u = some url ∧ url.pic.owner = mp.name := by
  obtain ⟨url, h1, -, h3⟩ := (ginv_reachable h).mpicImg e mp u he hi
  refine ⟨url, h1, ?_⟩
  rw [(fixed_inv h).2.1.ownUrl u url h1]
  rcases h3 with h3 | h3 <;> rw [h3] <;> rfl

/-- The paused card's label names the game whose screen it paints. -/
theorem fixed_card_consistent {s : State} (h : Reachable true s) (g c : Nat)
    (hc : s.card = some (g, c)) : g = c :=
  (fixed_inv h).1.card g c hc

/-- No frame record outlives its game: every stored frame belongs to a
library game, or to one whose delete is still running. -/
theorem fixed_no_orphan {s : State} (h : Reachable true s) (n : Nat) : orphan s n = false := by
  have hc := (fixed_inv h).1
  unfold orphan
  cases hf : (s.frame n).isSome
  · rfl
  · rcases hc.libFrame n hf with hl | hl <;> simp [hl]

/-- The batch never overwrites a frame that exists. -/
theorem fixed_no_clobber {s : State} (h : Reachable true s) : s.clobbered = false :=
  (fixed_inv h).1.noClobber

/-- The menu head never shows a revoked URL. -/
theorem fixed_menu_shown_live {s : State} (h : Reachable true s) (e : Nat) (mp : MPic) (u : Nat)
    (hh : s.menuHead = some e) (he : s.mpics e = some mp) (hi : mp.img = some u) :
    ∃ url, s.urls u = some url ∧ url.revoked = 0 := by
  have hm := (fixed_inv h).2.2.head e mp u hh he hi
  obtain ⟨url, h1, -, h3⟩ := (ginv_reachable h).menuUrlOk u hm
  exact ⟨url, h1, h3⟩

theorem fixed_no_menu_revoked {s : State} (h : Reachable true s) : menuShowsRevoked s = false := by
  unfold menuShowsRevoked
  split
  · rename_i e hh
    split
    · rename_i mp he
      split
      · rename_i u hi
        obtain ⟨url, h1, h2⟩ := fixed_menu_shown_live h e mp u hh he hi
        simp [h1, h2]
      · rfl
    · rfl
  · rfl

/-! ### The store chain writes in capture order (any `fix`) -/

def ChainOk (c : List Job) (k : Nat) : Prop :=
  c.Pairwise (fun a b => a.pic.stamp < b.pic.stamp) ∧ ∀ j ∈ c, j.pic.stamp < k

theorem chainOk_mono {c : List Job} {k k' : Nat} (h : ChainOk c k) (hk : k ≤ k') : ChainOk c k' :=
  ⟨h.1, fun j hj => Nat.lt_of_lt_of_le (h.2 j hj) hk⟩

theorem chainOk_storeFrame (fix : Bool) (s : State) (h : ChainOk s.chain s.clock) :
    ChainOk (storeFrame fix s).1.chain (storeFrame fix s).1.clock := by
  unfold storeFrame; split
  · split
    · exact h
    · refine ⟨?_, ?_⟩
      · rw [List.pairwise_append]
        refine ⟨h.1, List.pairwise_singleton _ _, ?_⟩
        intro a ha b hb; simp at hb; subst hb; exact h.2 a ha
      · intro j hj; simp only [List.mem_append, List.mem_singleton] at hj
        rcases hj with hj | hj
        · exact Nat.lt_succ_of_lt (h.2 j hj)
        · subst hj; exact Nat.lt_succ_self _
  · exact h

theorem chainOk_step (fix : Bool) (s : State) (h : ChainOk s.chain s.clock) (e : Ev) :
    ChainOk (step fix s e).chain (step fix s e).clock := by
  cases e
  case encodeDone =>
    simp only [step]; split
    · rename_i j rest hch
      rw [hch] at h
      split
      · rw [hch]; exact h
      · split
        · exact ⟨(List.pairwise_cons.mp h.1).2, fun j' hj' => h.2 j' (List.mem_cons_of_mem _ hj')⟩
        · obtain ⟨h1, h2⟩ := h
          refine ⟨?_, ?_⟩
          · dsimp only; rw [List.pairwise_cons] at h1 ⊢; exact h1
          · intro j' hj'; dsimp only at hj'; simp only [List.mem_cons] at hj'
            rcases hj' with hj' | hj'
            · subst hj'; exact h2 j List.mem_cons_self
            · exact h2 j' (List.mem_cons_of_mem _ hj')
    · exact h
  case putDone =>
    simp only [step]; split
    · rename_i j rest hch
      rw [hch] at h
      split
      · exact ⟨(List.pairwise_cons.mp h.1).2, fun j' hj' => h.2 j' (List.mem_cons_of_mem _ hj')⟩
      · rw [hch]; exact h
    · exact h
  all_goals
    simp only [step]
    repeat' split
    all_goals first
      | exact h
      | exact chainOk_storeFrame fix s h
      | exact chainOk_storeFrame fix { s with paused := true } h
      | exact chainOk_mono h (Nat.le_succ _)
      | (unfold paintTile; exact h)
      | (unfold paintMenu; dsimp only; split <;> exact h)
      | (unfold closeMenu; split <;> exact h)
      | (unfold emptyMenu; exact h)

theorem chainOk_reachable {fix : Bool} {s : State} (h : Reachable fix s) : ChainOk s.chain s.clock := by
  induction h with
  | init => exact ⟨List.Pairwise.nil, fun j hj => by cases hj⟩
  | step e _ ih => exact chainOk_step fix _ ih e

/-- The link `toBlob` resolves for and writes next is the oldest capture
still pending: a forced capture landing during the tick's encode stores
last (the comment at 6367–6373 holds). -/
theorem chain_writes_in_capture_order {fix : Bool} {s : State} (h : Reachable fix s)
    (j : Job) (rest : List Job) (hc : s.chain = j :: rest) :
    ∀ j' ∈ rest, j.pic.stamp < j'.pic.stamp := by
  have := (chainOk_reachable h).1
  rw [hc, List.pairwise_cons] at this
  exact this.1

/-! ### The named game is the game in the core (any `fix`)

loadRom names the new game in the segment that boots it (the load path of
`step`, as fixed), a close nulls the name, a rename relabels both, and the
batch boots its games only with no game named. So whenever a game is named,
the framebuffer is its own: `storeLastFrame` and `drawPausedHero` file and
paint the named game's pixels under its name, and fix (1) above, the `fbGame`
guard, never fires (`fix1_redundant`). -/

structure CInv (s : State) : Prop where
  cc : ∀ g, s.cur = some g → s.core = some g
  renT : ∀ x y, s.sess = .renaming x y true → s.cur = none ∧ s.core = some x
  renF : ∀ x y, s.sess = .renaming x y false → s.cur ≠ some x
  modal : s.tRun = true → s.tCancel = false → ∀ x y l, s.sess ≠ .renaming x y l

theorem cinv_of {s t : State} (h : CInv s) (hc : t.cur = s.cur) (hk : t.core = s.core)
    (hs : t.sess = s.sess) (hr : t.tRun = s.tRun) (hx : t.tCancel = s.tCancel) : CInv t :=
  ⟨by rw [hc, hk]; exact h.cc, by rw [hs, hc, hk]; exact h.renT, by rw [hs, hc]; exact h.renF,
   by rw [hr, hx, hs]; exact h.modal⟩

/-- A state whose session is no rename and whose named game is in the core. -/
theorem cinv_noRen {t : State} (hc : ∀ g, t.cur = some g → t.core = some g)
    (hs : ∀ x y l, t.sess ≠ .renaming x y l) : CInv t :=
  ⟨hc, fun x y h => absurd h (hs x y true), fun x y h => absurd h (hs x y false),
   fun _ _ => hs⟩

theorem cinv_storeFrame {s : State} (fix : Bool) (h : CInv s) : CInv (storeFrame fix s).1 := by
  obtain ⟨h1, h2, h3, h4, h5, -⟩ := storeFrame_fields fix s
  exact cinv_of h h1 h5 h2 h3 h4

theorem cinv_step (fix : Bool) (s : State) (h : CInv s) (e : Ev) : CInv (step fix s e) := by
  cases e
  case loadBegin b =>
    simp only [step]
    split
    · rename_i hg
      split
      · have h1 := cinv_storeFrame fix h
        obtain ⟨-, -, -, -, h5, -⟩ := storeFrame_fields fix s
        exact cinv_noRen (fun g hg' => h1.cc g hg') (fun _ _ _ => by simp)
      · exact cinv_noRen h.cc (fun _ _ _ => by simp)
    · exact h
  case loadOutDone =>
    simp only [step]
    split
    · split
      · exact cinv_noRen h.cc (fun _ _ _ => by simp)
      · exact h
    · exact h
  case loadInit =>
    simp only [step]
    split
    · exact cinv_noRen (fun g hg => by simp at hg; subst hg; rfl) (fun _ _ _ => by simp)
    · exact h
  case unloadBegin =>
    simp only [step]
    split
    · have h1 := cinv_storeFrame fix h
      exact cinv_noRen (fun g hg' => h1.cc g hg') (fun _ _ _ => by simp)
    · exact h
  case unloadFinish =>
    simp only [step]
    split
    · split
      · exact cinv_noRen (fun g hg => by simp at hg) (fun _ _ _ => by simp)
      · exact h
    · exact h
  case tick =>
    simp only [step]; split
    · exact cinv_storeFrame fix h
    · exact h
  case hide =>
    simp only [step]; split
    · exact cinv_storeFrame fix h
    · exact h
  case forced => exact cinv_storeFrame fix h
  case pause =>
    simp only [step]; split
    · have h1 := cinv_storeFrame fix (s := { s with paused := true }) (cinv_of h rfl rfl rfl rfl rfl)
      exact cinv_of h1 rfl rfl rfl rfl rfl
    · exact h
  case renBegin x y =>
    simp only [step]
    split
    · rename_i hg
      obtain ⟨hidle, hm, -, -, -, -⟩ := hg
      refine ⟨?_, ?_, ?_, ?_⟩
      · intro m hc; dsimp only at hc; split at hc
        · cases hc
        · exact h.cc m hc
      · intro x' y' hr; simp only [Sess.renaming.injEq] at hr
        obtain ⟨rfl, rfl, hl⟩ := hr
        dsimp only; rw [ifp hl]; exact ⟨rfl, h.cc x (of_decide_eq_true hl)⟩
      · intro x' y' hr; simp only [Sess.renaming.injEq] at hr
        obtain ⟨rfl, rfl, hl⟩ := hr
        dsimp only; rw [ifn (by simp [hl])]; exact of_decide_eq_false hl
      · intro ht hc; dsimp only at ht hc; simp [modalUp, ht, hc] at hm
    · exact h
  case renMove =>
    simp only [step]
    split
    · rename_i x y l hs
      split
      · refine cinv_noRen ?_ (fun _ _ _ => by simp)
        intro m hc; dsimp only at hc; split at hc
        · rename_i hlt; cases hc; subst hlt; exact (h.renT x y hs).2
        · exact h.cc m hc
      · refine cinv_noRen ?_ (fun _ _ _ => by simp)
        intro m hc; dsimp only at hc; split at hc
        · rename_i hlt; cases hc; subst hlt; rw [(h.renT x y hs).2]; simp [relabel]
        · rename_i hlf
          have hl : l = false := by simpa using hlf
          subst hl
          have hmx : m ≠ x := fun e => h.renF x y hs (e ▸ hc)
          rw [h.cc m hc]; simp [relabel, hmx]
    · exact h
  case thumbStart skip =>
    simp only [step]; split
    · rename_i hg
      obtain ⟨-, -, hidle⟩ := hg
      exact cinv_noRen h.cc (fun x y l hc => by rw [hc] at hidle; simp [Sess.restoring] at hidle)
    · exact h
  case loadFail =>
    simp only [step]; split
    · exact cinv_noRen h.cc (fun _ _ _ => by simp)
    · exact h
  case thumbInit =>
    simp only [step]; split
    · rename_i hg
      obtain ⟨hrun, -⟩ := hg
      split
      · split
        · exact cinv_of h rfl rfl rfl rfl rfl
        · rename_i hnc
          have hcn : s.cur = none := by
            cases hcur : s.cur with
            | none => rfl
            | some _ => exact absurd (Or.inr (by simp [hcur])) hnc
          have htc : s.tCancel = false := by
            cases hh : s.tCancel with
            | false => rfl
            | true => exact absurd (Or.inl hh) hnc
          exact cinv_noRen (fun g hg' => by simp only [hcn] at hg'; cases hg')
            (h.modal hrun htc)
      · exact h
    · exact h
  case thumbCancel =>
    simp only [step]; split
    · exact ⟨h.cc, h.renT, h.renF, fun _ hc => by simp at hc⟩
    · exact h
  case thumbEnd =>
    simp only [step]; split
    · exact ⟨h.cc, h.renT, h.renF, fun hr => by simp at hr⟩
    · exact h
  all_goals
    simp only [step]
    repeat' split
    all_goals first
      | exact h
      | exact cinv_of h rfl rfl rfl rfl rfl
      | (unfold paintTile; exact cinv_of h rfl rfl rfl rfl rfl)
      | (unfold paintMenu; dsimp only; split <;> exact cinv_of h rfl rfl rfl rfl rfl)
      | (unfold closeMenu; split <;> exact cinv_of h rfl rfl rfl rfl rfl)
      | (unfold emptyMenu; exact cinv_of h rfl rfl rfl rfl rfl)

theorem cinv_reachable {fix : Bool} {s : State} (h : Reachable fix s) : CInv s := by
  induction h with
  | init => exact ⟨fun _ h => by simp [init] at h, fun _ _ h => by simp [init] at h,
      fun _ _ h => by simp [init] at h, fun h => by simp [init] at h⟩
  | step e _ ih => exact cinv_step fix _ ih e

/-- Whatever `fix`: whenever a game is named, the core holds it. -/
theorem cur_is_core {fix : Bool} {s : State} (h : Reachable fix s) (g : Nat)
    (hc : s.cur = some g) : s.core = some g :=
  (cinv_reachable h).cc g hc

/-- ... so fix (1), the `fbGame` guard in `storeLastFrame` and
`drawPausedHero`, never fires: in every reachable state of the code as it
is, the capture and the card are what the guarded code would produce, and
every capture files the named game's own pixels, every card paints its
label's. -/
theorem fix1_redundant {fix : Bool} {s : State} (h : Reachable fix s) :
    storeFrame false s = storeFrame true s ∧ cardOf false s = cardOf true s ∧
    (∀ g c, cardOf fix s = some (g, c) → g = c) := by
  have hcc := cur_is_core h
  refine ⟨?_, ?_, ?_⟩
  · unfold storeFrame
    split
    · rename_i g c hg hco
      rw [hcc g hg] at hco; cases hco; simp
    · rfl
  · unfold cardOf
    split
    · rename_i g c hg hco
      rw [hcc g hg] at hco; cases hco; simp
    · rfl
  · intro g c hgc
    unfold cardOf at hgc
    split at hgc
    · rename_i g' c' hg hco
      rw [hcc g' hg] at hco; cases hco
      split at hgc
      · cases hgc
      · simp at hgc; obtain ⟨rfl, rfl⟩ := hgc; rfl
    · cases hgc

end WebState.Thumbnails
