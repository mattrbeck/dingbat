-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/index.js: anyModalOpen askRomWarn buildSyncModal closeRomWarnModal closeSettingsModal closeUpdateModal confirmSuspectRom confirmTombstones endClipExport handleRomFile openExportModal openRenameModal openSettingsModal releaseFocus renameGame renameInventory runFullSync settleRomWarn startClipExport trapFocus on:popstate on:drop askConfirm settleConfirm askRomClash settleRomClash placeRom oneRomAdd claimRomName addGameFiles handleZipFile reviewNotAdded closeNotAddedModal takeFiles settingsRouteNow on:keydown askReplaceOrBoth openMomentsModal closeMomentsModal pickRestore restoreExport askRestoreRom restoreWithRom restoreInto flushOutgoingSession

/-
# Modal focus management and modal plumbing (web/index.js)

Followed to 0b731986b (the Save Center and its restore), last section but one
of this header. Written against dd7ba741f and remodelled at 03f88d6c, where the clip
export's banner has become a progress panel (`#clip-progress-modal`) that
takes the focus trap and closes itself when the export ends. `step` follows
the code as fixed in fbdb7975 (a drop while a clip records is refused in the
drop handler); the 03f88d6c counterexample it fixed is replayed as
`regress_drop_during_clip_export_loses_focus`. Caught up to 5ea4d552
(`renameGame`'s `renamedAway` bookkeeping, no modal state; nor is there any in
what it asks of Drive's files since fcf0c77cd).

Fixed 2026-12-16: `buildSyncModal`'s `dismiss` takes the "open" class off
(`classOpen` is now `isOpen`), and `placeRom` adds one file at a time from its
name's claim to its put, claiming again after the question (`KeepBoth`'s
`keepBoth`); the two counterexamples found at fe41c8ab are `regress_*` below.

Caught up to fe41c8ab (2026-12-15). What changed in the code since 5ea4d552:

* 36e6c123: the app's own question, `askConfirm`, replaces confirm(). It
  opens over any other modal: it keeps that modal's trap (`confirmUnder`:
  owner, handler, return target), takes the trap, and on its answer
  (`settleConfirm`) releases its own and hands the kept one back if that
  overlay's class still says "open". A second question answers the first
  "no" before it opens. The global Escape handler answers the question on
  top and does nothing else. Modelled: overlay `confirm`, events
  `confirmAsk` (enabled over anything: the online link's "Different game
  files" opens it unasked) and `confirmAnswer`.
* f7c1f56c: a file under a name another game holds asks which game the name
  is for (`placeRom` -> `askRomClash`, from `handleRomFile`, `handleZipFile`
  and the not-added list's Review). A second question answers the first
  null. Escape does not answer it. Modelled: overlay `romClash`, events
  `clashAsk`, `clashAnswer`; and its name claim in the section `KeepBoth`.
* 36e6c123 / dedd2e46: several files picked or dropped at once
  (`takeFiles` -> `addGameFiles`) go into the library with no question; what
  stayed out is listed in `#not-added-modal`, opened with the trap when the
  batch ends (over whatever is open), closed by Done or Escape. Modelled:
  overlay `notAdded`, events `batchStart`, `batchEnd`, `notAddedDone`.
* 1769c676 / ea285115 / a3bf2813: Settings has an address per pane. Back
  out of it closes it (popstate -> `settingsRouteNow` -> `closeSettingsModal`,
  the `closeSettings` event as before); Forward onto one of its entries, or
  a link to a pane, opens it (`openSettingsModal(pane, adopted)`) whatever
  else is open: event `routeSettings`. `closeSettingsModal` now steps
  history back itself (`settingsHistSkip`), no modal state.
* `releaseFocus` falls back from a hidden return target to the first shown
  of the menu button and the home screen's own way in (`homeFocusFallback`),
  and to nothing if none is shown. The model takes `menuBtn` as always shown
  and stands it for that first shown fallback.
* `handleRomFile` puts the file in the library (storage, `placeRom`,
  `addRecentRom`) before the boot, and refuses while an update reloads
  (`appUpdating`, not modelled). `buildSyncModal`'s backdrop is now a press
  that began on it (`backdropPress`); `openRenameModal`/`openExportModal`
  changed only text; `runFullSync` left DS files off Drive (until
  2bd23963, below); none touch modal state. `openSettingsModal` focuses a row of its own after
  `trapFocus`: still inside it.

Checked again against 2bd23963 (2026-12-16, DS games sync to Drive):
`runFullSync` queues every game's files, DS games' too (`driveExcluded`
gone); its Sync dialog and its question are as before.

What the code has (there is no modal *stack*, but the question keeps one
level):

* ONE focus-trap slot: `modalTrapOverlay` (owner), `modalReturnFocus` (where
  focus goes back), `modalTrapHandler`. `trapFocus` overwrites all three;
  `releaseFocus` is a no-op unless its argument is the owner, else it
  restores `modalReturnFocus` if it is still shown, falling back to `menuBtn`.
* Static overlays with their own open flag: settings (`openSettingsModal`,
  `closeSettingsModal`, also closed by Back), update, the ROM-check prompt
  (`askRomWarn`, `settleRomWarn`, `closeRomWarnModal`), the same-name
  or Replace / Keep both question (`askReplaceOrBoth`, `settleRomClash`), the
  Save Center (`openMomentsModal`, `closeMomentsModal`), the question (`askConfirm`,
  `settleConfirm`), the not-added list (`closeNotAddedModal`), and the clip
  export's progress panel (opened by `startClipExport`; closed by
  `endClipExport`).
* Dynamic "sync" overlays built by `buildSyncModal`: their Escape listener is
  document-*capture* and calls `stopPropagation`, so while one is up the
  global Escape handler (document bubble) does not run. Their `dismiss`
  removes the overlay from the DOM and leaves its "open" class on it
  (`classOpen` below). Users: `openRenameModal` (guarded by
  `renameModalOpen`), `openExportModal` (the same shape; rename stands for
  it) and `confirmTombstones`.
* The global Escape handler: the question if one is up, and nothing else;
  else, with the not-added list up under a file's question, the ROM-check
  prompt only; else every static modal blindly, except the progress panel
  and the same-name question.
* Promise-returning modals: `confirmTombstones`, `askRomWarn`,
  `askReplaceOrBoth` (`askRomClash`, `restoreInto`), `askConfirm`.
* `anyModalOpen()` is computed from the DOM (`.modal-overlay.open`, which a
  removed sync overlay is not in); the model's `anyOpen` is the same.

## Abstractions

* Elements are `page` (whatever had focus outside any modal), `menuBtn`, the
  control that opened overlay `o` (`opener o`), "something inside `o`"
  (`inside o`) and `body` (focus lost: `document.activeElement === body`).
  `visible (inside o)` iff `o` is open; `page`/`menuBtn`/`opener` are taken as
  visible (an invisible one only turns a restore into the fallback). With no
  fallback shown at all, `releaseFocus` now leaves focus where it was; not
  modelled.
* Focus fix-up: when an overlay closes while focus is inside it, the browser
  moves focus to `body` (`fixup`, applied at the end of every event).
* Every overlay has a focusable element, so `trapFocus` always focuses inside.
* Saves/states/cheats/report/rewind/clip/thumbs/tile-menu modals are
  the same pattern as settings/update (flag + trapFocus/releaseFocus + closed
  by Escape); settings and update stand for them. The clip range picker's
  Save closes the picker and then opens the progress panel: `clipStart`,
  from nothing open.
* `openRenameModal`'s two storage reads are one await (`renameLoaded` /
  `renameLoadFail`); `renameGame` is one await (`renameResult`).
  `handleRomFile`'s FileReader + `confirmSuspectRom` is one event
  (`dropSuspect`), its `placeRom` question another (`clashAsk`); the storage
  awaits between them touch no modal state. Which file and which game a
  question is about is not modal state either: the `KeepBoth` section
  models the one place where it matters for the files.
* `addGameFiles`' awaits (reading, unzipping, storing each file) touch no
  modal state: `batchStart` (it closes the list it may have left up) and
  `batchEnd` (the list opens, or a toast says all went in). A drop while a
  batch runs is refused with a toast (`batchBusy`). The list's Review
  (`reviewNotAdded`) releases the list's trap, asks, and traps it again: not
  modelled.
* The questions' callers: `confirmAsk` is enabled everywhere, standing for
  Update now (the menu), Sign Out Everywhere and Reset all settings (in
  Settings), Load save (the saves modal or a dropped save), a state's Delete
  (the states modal) and the online link's question (any time). `clashAsk`
  and `batchStart` stand for a file opened, picked or dropped: refused while
  a clip records, as `dropSuspect`.
* A pending `runFullSync` is one flag; it reaches `confirmTombstones` at most
  once per sync (`syncTomb`) and finishes when the promise settles.
* Escape with two sync overlays up fires both capture listeners; the model
  lets `escSync o` close one at a time (an over-approximation, sound for the
  invariants).
* User clicks inside an overlay are enabled whenever it is open (the model
  does not track z-order), again an over-approximation. The export's end
  (`clipEnd`) is not a click.

## Followed to 0b731986b (Save Center backups, restore, leaving unsaved)

* `askRomClash` is `askReplaceOrBoth` with its words; `restoreInto` asks through
  it too when the game an export is restored into is loaded or has progress
  here. One modal and one resolver for both, so either answers the other null
  (Cancel): the restore stops with nothing written, the file is not added.
* The restore flow: the picked or dropped ZIP is read (`zipGame`,
  `readProgress`), and only then `restoreExport` closes the Save Center and
  looks for the game (`findRom`, long: it digests ROMs). Events `restoreStart`,
  `restoreAsk` (Replace / Keep both / Cancel), `restoreEnd` (the Save Center
  opens on the game when a place was restored, over whatever is open; else a
  toast or a notice). `restoring` counts them: nothing stops a second ZIP.
  Its other questions are events the model had: `confirmAsk` for the export's
  game file (`askRestoreRom`, asked again for a wrong file; its picker is
  opened by the answer and awaited by no one, so a dismissed picker leaves no
  promise waiting) and for a loaded game that will not store on Replace
  (`closeKeepingSave`), `clashAsk` for that file's name (`restoreWithRom` ->
  `placeRom`). What the restore writes is `SavePersistence`'s.
* `flushOutgoingSession`: a close or a load whose game's session will not store
  asks Leave / Stay through `askConfirm`. As a modal it is `confirmAsk`; what
  each answer comes to, with load tokens and overlapping taps, is `Leave`.
  Escape, the backdrop and another question mean Stay.
* `openMomentsModal` / `closeMomentsModal` have an overlay of their own
  (`moments`), since the restore opens and closes it around its questions.
* `buildSyncModal` says what it is to a screen reader; `openExportModal`'s
  receipt is `showDownloadReceipt`, inside the same overlay; `addGameFiles`
  lists an export among a batch as not added and asks nothing. No modal state.

## Results (fe41c8ab, the fixes of 2026-12-16, and 0b731986b)

* Hold: `owner_open` (the trap's owner is an open overlay, again since
  2026-12-16: see below), `tomb_settles_once`,
  `confirm_never_orphaned` and `clash_never_orphaned` (a second question
  answers the first, so none waits forever, unlike `askRomWarn`'s, whose
  `orphan_forever` still holds), and without nesting `single_focus_never_lost`,
  `single_open_trapped`, `single_settings_restores` (now: to where focus was
  when Settings opened, the gear's own control for the gear:
  `openSettings_from`), `single_progress_returns`; with nesting, the
  question's hand-back: `confirm_round_trip`.
* Found at fe41c8ab, fixed 2026-12-16 (each replayed against web/index.js,
  failing before the fix: web/tests/confirm.test.mjs,
  web/tests/untrusted-input.test.mjs):
  `bug_confirm_hands_trap_to_removed_overlay` (Low: a sync overlay dismissed
  under the question kept its "open" class, so the answer handed the trap
  back to an overlay no longer in the page; `buildSyncModal`'s `dismiss` now
  takes the class off): `regress_confirm_hands_trap_to_removed_overlay`.
  `bug_keep_both_takes_claimed_name` (Medium, `KeepBoth`: Keep both added the
  file under the name `placeRom` chose before asking, over whatever came to
  hold that name while the question was up; `placeRom` now adds one file at a
  time from claim to put and claims again after the answer):
  `regress_keep_both_takes_claimed_name`, `keepBoth_name_free`.
* Followed to 0b731986b: `asked_settles_once` (each question asked through
  `askConfirm` or `askReplaceOrBoth` is waiting on screen or was resolved, one
  time), `settled_stays`, `settleConfirm_settles`, `settleClash_settles`;
  `restore_asks_alone` (a restore from the Save Center asks over nothing and
  gives focus back to where the sheet was opened from); `Leave`:
  `leave_told_once`, `left_only_on_yes` (a game whose place could not be stored
  goes only on Leave, to the latest tap), `leave_after_a_second_tap`.
  `askRomWarn` is the one question whose promise can still be left waiting.
* `obs_sheet_reopened_under_restore_question`: the Save Center opened again
  while a restore looks for its game is under the restore's question; closing
  both loses focus to `<body>`, the known nested-trap class.
* `obs_route_settings_over_update_loses_focus`: Forward onto a Settings
  entry opens it over another modal, the known nested-trap class.
* `obs_escape_leaves_clash`: Escape does not answer the same-name question, nor
  a restore's, which is the same modal.
-/
namespace WebState.Modals

inductive Ov where
  | settings | update | romWarn
  | progress           -- #clip-progress-modal
  | confirm            -- #confirm-modal (askConfirm)
  | romClash           -- #rom-clash-modal (askReplaceOrBoth: askRomClash, restoreInto)
  | notAdded           -- #not-added-modal (addGameFiles)
  | moments            -- #moments-modal (the Save Center)
  | rename (i : Nat)   -- the i-th overlay built by openRenameModal
  | tomb (i : Nat)     -- the i-th overlay built by confirmTombstones
  deriving DecidableEq, Repr

inductive El where
  | page | menuBtn | opener (o : Ov) | inside (o : Ov) | body
  deriving DecidableEq, Repr

inductive RPhase where
  | idle     -- not created
  | loading  -- openRenameModal awaiting libraryNames/renameInventory
  | shown    -- overlay in the DOM
  | gone     -- dismissed (or the load failed)
  deriving DecidableEq, Repr

structure RInst where
  phase    : RPhase := .idle
  inflight : Bool := false   -- the Rename button's `await renameGame`
  deriving DecidableEq, Repr

/-- A question's promise. `twice`: its `resolve` called again once settled (JS
ignores the second answer, so the asker would act on one and the player have
given another). -/
inductive PSt where
  | none | pending | settled | twice
  deriving DecidableEq, Repr

/-- `resolve(answer)`. -/
def PSt.resolve : PSt → PSt
  | .pending => .settled
  | _ => .twice

@[simp] theorem resolve_pending : PSt.resolve .pending = .settled := rfl

structure TInst where
  shown   : Bool := false    -- overlay in the DOM
  settles : Nat := 0         -- times `resolve` took effect
  deriving DecidableEq, Repr

structure State where
  settingsOpen : Bool          -- settingsModal.classList "open"
  updateOpen   : Bool          -- updateModal.classList "open"
  romWarnOpen  : Bool          -- romWarnModal.classList "open"
  progressOpen : Bool          -- clipProgressModal.classList "open"
  owner        : Option Ov     -- modalTrapOverlay
  ret          : Option El     -- modalReturnFocus
  focus        : El            -- document.activeElement
  warnResolve  : Option Nat    -- romWarnResolve: which promise it resolves
  warnP        : Nat → PSt     -- the promises askRomWarn returned
  nextWarn     : Nat
  renameFlag   : Bool          -- renameModalOpen
  ren          : Nat → RInst
  nextRen      : Nat
  syncPending  : Bool          -- a runFullSync in flight
  tombWaiting  : Bool          -- that sync is awaiting confirmTombstones
  tomb         : Nat → TInst
  nextTomb     : Nat
  errorLost    : Bool          -- a rename failure rendered into a detached overlay
  confirmOpen  : Bool          -- confirmModal.classList "open"
  confRes      : Option Nat    -- confirmResolve
  confP        : Nat → PSt     -- the promises askConfirm returned
  nextConf     : Nat
  under        : Option (Ov × Option El)  -- confirmUnder: [modalTrapOverlay, _, modalReturnFocus]
  clashOpen    : Bool          -- romClashModal.classList "open"
  clashRes     : Option Nat    -- romClashResolve
  clashP       : Nat → PSt     -- the promises askReplaceOrBoth returned
  nextClash    : Nat
  notAddedOpen : Bool          -- notAddedModal.classList "open"
  batchBusy    : Bool          -- batchBusy (addGameFiles)
  settingsFrom : El            -- ghost: where focus was when Settings last opened
  momentsOpen  : Bool          -- momentsModal.classList "open"
  restoring    : Nat           -- restores under way: past the read of the ZIP, not yet done

def init : State where
  settingsOpen := false
  updateOpen := false
  romWarnOpen := false
  progressOpen := false
  owner := none
  ret := none
  focus := .page
  warnResolve := none
  warnP := fun _ => .none
  nextWarn := 0
  renameFlag := false
  ren := fun _ => {}
  nextRen := 0
  syncPending := false
  tombWaiting := false
  tomb := fun _ => {}
  nextTomb := 0
  errorLost := false
  confirmOpen := false
  confRes := none
  confP := fun _ => .none
  nextConf := 0
  under := none
  clashOpen := false
  clashRes := none
  clashP := fun _ => .none
  nextClash := 0
  notAddedOpen := false
  batchBusy := false
  settingsFrom := .page
  momentsOpen := false
  restoring := 0

def isOpen (s : State) : Ov → Bool
  | .settings => s.settingsOpen
  | .update => s.updateOpen
  | .romWarn => s.romWarnOpen
  | .progress => s.progressOpen
  | .confirm => s.confirmOpen
  | .romClash => s.clashOpen
  | .notAdded => s.notAddedOpen
  | .moments => s.momentsOpen
  | .rename i => (s.ren i).phase == .shown
  | .tomb i => (s.tomb i).shown

def isSyncOv : Ov → Bool
  | .rename _ | .tomb _ => true
  | _ => false

/-- `overlay.classList.contains("open")`, what `settleConfirm` asks of the
    modal it would hand the trap back to. A sync overlay's `dismiss` used to
    remove it from the DOM and leave the class, so once built it said "open"
    for good; since 2026-12-16 `dismiss` takes the class off first, and the
    class says what is open. -/
def classOpen (s : State) (o : Ov) : Bool := isOpen s o

def anySync (s : State) : Bool :=
  (List.range s.nextRen).any (fun i => (s.ren i).phase == .shown) ||
  (List.range s.nextTomb).any (fun i => (s.tomb i).shown)

/-- anyModalOpen(). -/
def anyOpen (s : State) : Bool :=
  s.settingsOpen || s.updateOpen || s.romWarnOpen || s.progressOpen ||
  s.confirmOpen || s.clashOpen || s.notAddedOpen || s.momentsOpen || anySync s

/-- `focusShown`: in the document and laid out. -/
def visible (s : State) : El → Bool
  | .inside o => isOpen s o
  | .body => false
  | _ => true

/-- trapFocus. -/
def trapFocus (o : Ov) (s : State) : State :=
  { s with owner := some o, ret := some s.focus, focus := .inside o }

/-- releaseFocus: the return target if shown, else the first shown fallback
    (`menuBtn` stands for it). -/
def releaseFocus (o : Ov) (s : State) : State :=
  if s.owner = some o then
    { s with owner := none, ret := none,
             focus := match s.ret with
               | some e => if visible s e then e else .menuBtn
               | none => s.focus }
  else s

/-- The browser's focus fix-up for a focused element that stopped being rendered. -/
def fixup (s : State) : State :=
  match s.focus with
  | .inside o => if isOpen s o then s else { s with focus := .body }
  | _ => s

def setRen (i : Nat) (r : RInst) (s : State) : State :=
  { s with ren := fun j => if j = i then r else s.ren j }

def setTomb (i : Nat) (t : TInst) (s : State) : State :=
  { s with tomb := fun j => if j = i then t else s.tomb j }

/-- closeSettingsModal: remove "open", then releaseFocus. -/
def closeSettings (s : State) : State :=
  releaseFocus .settings { s with settingsOpen := false }

/-- closeUpdateModal. -/
def closeUpdate (s : State) : State :=
  releaseFocus .update { s with updateOpen := false }

/-- endClipExport's close of the progress panel. -/
def closeProgress (s : State) : State :=
  if s.progressOpen then releaseFocus .progress { s with progressOpen := false } else s

/-- settleRomWarn: take the resolver, clear it, close, release, resolve. -/
def settleRomWarn (s : State) : State :=
  let r := s.warnResolve
  let s := releaseFocus .romWarn { s with warnResolve := none, romWarnOpen := false }
  match r with
  | some n => { s with warnP := fun j => if j = n then (s.warnP j).resolve else s.warnP j }
  | none => s

/-- closeRomWarnModal. -/
def closeRomWarn (s : State) : State :=
  if s.warnResolve.isSome then settleRomWarn s else s

/-- askRomWarn: a new promise; the resolver slot is overwritten. -/
def askRomWarn (s : State) : State :=
  let n := s.nextWarn
  trapFocus .romWarn
    { s with warnP := fun j => if j = n then .pending else s.warnP j,
             nextWarn := n + 1, warnResolve := some n, romWarnOpen := true }

/-- settleConfirm: nothing without a resolver; else clear it, close, release
    its own trap, hand back the kept one if that overlay still says "open",
    forget it, resolve. -/
def settleConfirm (s : State) : State :=
  match s.confRes with
  | none => s
  | some n =>
    let s1 := releaseFocus .confirm { s with confRes := none, confirmOpen := false }
    let s2 := match s.under with
      | some (o, r) => if classOpen s1 o then { s1 with owner := some o, ret := r } else s1
      | none => s1
    { s2 with under := none, confP := fun j => if j = n then (s.confP j).resolve else s.confP j }

/-- askConfirm: answer a question still up "no", then keep the trap of what
    is under (`confirmUnder`), open, trap. -/
def askConfirm (s : State) : State :=
  let s := settleConfirm s
  let n := s.nextConf
  trapFocus .confirm
    { s with confP := fun j => if j = n then .pending else s.confP j,
             nextConf := n + 1, confRes := some n, confirmOpen := true,
             under := s.owner.map (fun o => (o, s.ret)) }

/-- settleRomClash: take the resolver, clear it, close, release, resolve. -/
def settleClash (s : State) : State :=
  let r := s.clashRes
  let s := releaseFocus .romClash { s with clashRes := none, clashOpen := false }
  match r with
  | some n => { s with clashP := fun j => if j = n then (s.clashP j).resolve else s.clashP j }
  | none => s

/-- askReplaceOrBoth: a question still up is answered null first. -/
def askClash (s : State) : State :=
  let s := if s.clashRes.isSome then settleClash s else s
  let n := s.nextClash
  trapFocus .romClash
    { s with clashP := fun j => if j = n then .pending else s.clashP j,
             nextClash := n + 1, clashRes := some n, clashOpen := true }

/-- closeNotAddedModal. -/
def closeNotAdded (s : State) : State :=
  if s.notAddedOpen then releaseFocus .notAdded { s with notAddedOpen := false } else s

/-- closeMomentsModal. -/
def closeMoments (s : State) : State :=
  if s.momentsOpen then releaseFocus .moments { s with momentsOpen := false } else s

/-- The rename modal's `close`: clear the flag, then `m.dismiss()`
    (remove the Escape listener, releaseFocus, the "open" class off,
    overlay.remove()). -/
def renameClose (i : Nat) (s : State) : State :=
  let s := { s with renameFlag := false }
  let s := setRen i { s.ren i with phase := .gone } s
  releaseFocus (.rename i) s

/-- confirmTombstones' `done`: dismiss, then resolve. The sync resumes. -/
def tombDone (i : Nat) (s : State) : State :=
  let s := setTomb i { shown := false, settles := (s.tomb i).settles + 1 } s
  let s := releaseFocus (.tomb i) s
  { s with syncPending := false, tombWaiting := false }

/-- The global Escape handler (document keydown, bubble). -/
def escGlobal (s : State) : State :=
  if s.confRes.isSome then settleConfirm s
  else if s.notAddedOpen && (s.warnResolve.isSome || s.clashRes.isSome) then closeRomWarn s
  else closeNotAdded (closeRomWarn (closeMoments (closeUpdate (closeSettings s))))

inductive Event where
  | openSettings          -- #settings-btn / #open-settings click
  | routeSettings         -- popstate (Forward) or a link onto a Settings address while it is
                          --   closed: settingsRouteNow -> openSettingsModal(pane, adopted)
  | closeSettings         -- close button, swipe, or Back (popstate -> settingsRouteNow)
  | openUpdate            -- #update-btn with a game loaded
  | closeUpdate           -- Not now / x / backdrop
  | dropSuspect           -- a file failing looksLikeValidRom opened or dropped (no modal guard,
                          --   but refused with a toast while a clip records)
  | romWarnLoad           -- "Load anyway"
  | romWarnCancel         -- Cancel / x / backdrop
  | escGlobal             -- Escape reaching the document-bubble handler
  | escSync (o : Ov)      -- Escape caught by a sync overlay's capture listener
  | syncStart             -- Sync in Settings, the account menu or on the home screen
  | syncTomb              -- that sync's pull reaches confirmTombstones
  | tombChoose (i : Nat)  -- Restore / Continue / x / backdrop on tomb overlay i
  | renameMenu            -- tile menu "Rename" -> openRenameModal, first segment
  | renameLoaded (i : Nat)  -- its storage reads resolve: build the overlay
  | renameLoadFail (i : Nat)
  | renameGo (i : Nat)      -- "Rename" in the confirm pane
  | renameResult (i : Nat) (ok : Bool)  -- `await renameGame` resumes
  | renameCancel (i : Nat)  -- Cancel / Close / x / backdrop
  | clipStart             -- the clip range picker's Save: the progress panel opens
  | clipEnd               -- the export ends (done, failed, Cancel, or a load's abort)
  | confirmAsk            -- askConfirm (Update now, Sign Out Everywhere, Reset all settings,
                          --   Load save, a state's Delete, the online link's question, leaving
                          --   a game whose session will not store, an export's game file)
  | confirmAnswer         -- its OK / Cancel / backdrop
  | clashAsk              -- placeRom's question (a file under another game's name)
  | clashAnswer           -- Replace / Keep both / Cancel / backdrop
  | batchStart            -- several files picked or dropped: addGameFiles begins
  | batchEnd (shown : Bool)  -- it ends: the not-added list opens (shown) or a toast
  | notAddedDone          -- the list's Done / backdrop
  | openMoments           -- Save Center, from a game's menu
  | closeMoments          -- its x / backdrop / Resume / Export
  | restoreStart          -- the picked ZIP read as an export: restoreExport closes the sheet
  | restoreAsk            -- restoreInto: replace what is here, or keep both
  | restoreEnd (shown : Bool)  -- restored: the sheet opens on the game (shown), or a toast
  deriving DecidableEq, Repr

/-- Only the settings modal is up (its own buttons are reachable). -/
def onlySettings (s : State) : Bool :=
  s.settingsOpen && !s.updateOpen && !s.romWarnOpen && !s.progressOpen &&
  !s.confirmOpen && !s.clashOpen && !s.notAddedOpen && !s.momentsOpen && !anySync s

def en (s : State) : Event → Bool
  | .openSettings => !anyOpen s
  | .routeSettings => !s.settingsOpen
  | .closeSettings => s.settingsOpen
  | .openUpdate => !anyOpen s
  | .closeUpdate => s.updateOpen
  | .dropSuspect => !s.progressOpen
  | .romWarnLoad => s.romWarnOpen
  | .romWarnCancel => s.romWarnOpen
  | .escGlobal => !anySync s
  | .escSync o => isSyncOv o && isOpen s o
  | .syncStart => !s.syncPending && (!anyOpen s || onlySettings s)
  | .syncTomb => s.syncPending && !s.tombWaiting
  | .tombChoose i => (s.tomb i).shown
  | .renameMenu => !anyOpen s
  | .renameLoaded i => (s.ren i).phase == .loading
  | .renameLoadFail i => (s.ren i).phase == .loading
  | .renameGo i => (s.ren i).phase == .shown && !(s.ren i).inflight
  | .renameResult i _ => (s.ren i).inflight
  | .renameCancel i => (s.ren i).phase == .shown
  | .clipStart => !anyOpen s
  | .clipEnd => s.progressOpen
  | .confirmAsk => true
  | .confirmAnswer => s.confirmOpen
  | .clashAsk => !s.progressOpen
  | .clashAnswer => s.clashOpen
  | .batchStart => !s.progressOpen && !s.batchBusy
  | .batchEnd _ => s.batchBusy
  | .notAddedDone => s.notAddedOpen
  | .openMoments => !anyOpen s
  | .closeMoments => s.momentsOpen
  | .restoreStart => true
  | .restoreAsk | .restoreEnd _ => decide (0 < s.restoring)

def step (s : State) : Event → State
  | .openSettings => fixup (trapFocus .settings
      { s with settingsOpen := true, focus := .opener .settings, settingsFrom := .opener .settings })
  | .routeSettings => fixup (trapFocus .settings { s with settingsOpen := true, settingsFrom := s.focus })
  | .closeSettings => fixup (closeSettings s)
  | .openUpdate => fixup (trapFocus .update { s with updateOpen := true, focus := .opener .update })
  | .closeUpdate => fixup (closeUpdate s)
  | .dropSuspect => fixup (askRomWarn s)
  | .romWarnLoad => fixup (settleRomWarn s)
  | .romWarnCancel => fixup (closeRomWarn s)
  | .escGlobal => fixup (escGlobal s)
  | .escSync o => match o with
    | .rename i => fixup (renameClose i s)
    | .tomb i => fixup (tombDone i s)
    | _ => s
  | .syncStart => { s with syncPending := true }
  | .syncTomb =>
    let n := s.nextTomb
    fixup (trapFocus (.tomb n)
      (setTomb n { shown := true, settles := 0 } { s with nextTomb := n + 1, tombWaiting := true }))
  | .tombChoose i => fixup (tombDone i s)
  -- openRenameModal: if (renameModalOpen) return; renameModalOpen = true; ...await
  | .renameMenu =>
    if s.renameFlag then s
    else setRen s.nextRen { phase := .loading } { s with renameFlag := true, nextRen := s.nextRen + 1 }
  | .renameLoaded i => fixup (trapFocus (.rename i) (setRen i { s.ren i with phase := .shown } s))
  | .renameLoadFail i => setRen i { s.ren i with phase := .gone } { s with renameFlag := false }
  | .renameGo i => setRen i { s.ren i with inflight := true } s
  -- let res = await renameGame(...); if (!res.ok) { showErrorStep(...); return; } close(); ...
  | .renameResult i ok =>
    let s' := setRen i { s.ren i with inflight := false } s
    if ok then fixup (renameClose i s')
    else if (s.ren i).phase == .shown then s' else { s' with errorLost := true }
  | .renameCancel i => fixup (renameClose i s)
  -- startClipExport: classList.add("open"); trapFocus(clipProgressModal)
  | .clipStart => fixup (trapFocus .progress { s with progressOpen := true })
  | .clipEnd => fixup (closeProgress s)
  | .confirmAsk => fixup (askConfirm s)
  | .confirmAnswer => fixup (settleConfirm s)
  | .clashAsk => fixup (askClash s)
  | .clashAnswer => fixup (settleClash s)
  -- addGameFiles: batchBusy = true; closeNotAddedModal(); ...
  | .batchStart => fixup { closeNotAdded s with batchBusy := true }
  -- ... batchBusy = false; ... notAddedModal.classList.add("open"); trapFocus(notAddedModal)
  | .batchEnd shown =>
    if shown then fixup (trapFocus .notAdded { s with batchBusy := false, notAddedOpen := true })
    else { s with batchBusy := false }
  | .notAddedDone => fixup (closeNotAdded s)
  | .openMoments => fixup (trapFocus .moments { s with momentsOpen := true, focus := .opener .moments })
  | .closeMoments => fixup (closeMoments s)
  -- closeMomentsModal(); await storageReady; await findRom(saved); ...
  | .restoreStart => fixup { closeMoments s with restoring := s.restoring + 1 }
  | .restoreAsk => fixup (askClash s)
  -- openMomentsModal(name), whatever is open
  | .restoreEnd shown =>
    if shown then fixup (trapFocus .moments { s with restoring := s.restoring - 1, momentsOpen := true })
    else { s with restoring := s.restoring - 1 }

inductive Reachable : State → Prop
  | init : Reachable init
  | step {s : State} (e : Event) : Reachable s → en s e = true → Reachable (step s e)

/-- Run a trace, failing (none) at the first disabled event. -/
def run (s : State) : List Event → Option State
  | [] => some s
  | e :: es => if en s e then run (step s e) es else none

theorem run_reachable {s : State} (h : Reachable s) :
    ∀ {es : List Event} {t : State}, run s es = some t → Reachable t := by
  intro es
  induction es generalizing s with
  | nil => intro t ht; simp [run] at ht; subst ht; exact h
  | cons e es ih =>
    intro t ht
    simp only [run] at ht
    split at ht
    · exact ih (Reachable.step e h (by assumption)) ht
    · cases ht

def witnesses (es : List Event) (bad : State → Bool) : Bool :=
  match run init es with
  | some t => bad t
  | none => false

theorem witness_sound {es : List Event} {bad : State → Bool}
    (h : witnesses es bad = true) : ∃ s, Reachable s ∧ bad s = true := by
  unfold witnesses at h
  split at h
  · exact ⟨_, run_reachable Reachable.init (by assumption), h⟩
  · cases h

/-! ## Invariants that hold -/

/-- What the trap's owner can be: an open overlay, or (since 36e6c123) a sync
    overlay dismissed under the question and handed the trap back by its
    answer (`bug_confirm_hands_trap_to_removed_overlay`). -/
def ownerOK (s : State) (o : Ov) : Prop :=
  isOpen s o = true ∨ (isSyncOv o = true ∧ classOpen s o = true)

structure Inv (s : State) : Prop where
  ownerOpen : ∀ o, s.owner = some o → ownerOK s o
  renFresh  : ∀ i, s.nextRen ≤ i → s.ren i = {}
  tombFresh : ∀ i, s.nextTomb ≤ i → s.tomb i = {}
  /-- Every tombstone promise settles at most once, and is pending exactly
      while its overlay (whose buttons and Escape all call `done`) is up. -/
  tombOnce  : ∀ i, i < s.nextTomb → (s.tomb i).settles ≤ 1 ∧
                ((s.tomb i).shown = true ↔ (s.tomb i).settles = 0)
  tombWait  : s.tombWaiting = true → s.syncPending = true
  warnFresh : ∀ n, s.nextWarn ≤ n → s.warnP n = .none
  /-- romWarnResolve always resolves a live promise, and the prompt is up iff it is held. -/
  warnRes   : ∀ n, s.warnResolve = some n → s.warnP n = .pending ∧ n < s.nextWarn
  warnOpen  : s.romWarnOpen = true ↔ s.warnResolve.isSome = true
  confFresh : ∀ n, s.nextConf ≤ n → s.confP n = .none
  confRes   : ∀ n, s.confRes = some n → s.confP n = .pending ∧ n < s.nextConf
  confOpen  : s.confirmOpen = true ↔ s.confRes.isSome = true
  /-- No question is left waiting: the one pending is the one held. -/
  confOnly  : ∀ n, s.confP n = .pending → s.confRes = some n
  clashFresh : ∀ n, s.nextClash ≤ n → s.clashP n = .none
  clashRes  : ∀ n, s.clashRes = some n → s.clashP n = .pending ∧ n < s.nextClash
  clashOpen : s.clashOpen = true ↔ s.clashRes.isSome = true
  clashOnly : ∀ n, s.clashP n = .pending → s.clashRes = some n
  /-- No promise is resolved a second time. -/
  warnOnce  : ∀ n, s.warnP n ≠ .twice
  confOnce  : ∀ n, s.confP n ≠ .twice
  clashOnce : ∀ n, s.clashP n ≠ .twice
  confAsked  : ∀ n, n < s.nextConf → s.confP n ≠ .none
  clashAsked : ∀ n, n < s.nextClash → s.clashP n ≠ .none

theorem inv_init : Inv init := by
  constructor <;> simp [init]

@[simp] theorem isOpen_settings (s : State) : isOpen s .settings = s.settingsOpen := rfl
@[simp] theorem isOpen_update (s : State) : isOpen s .update = s.updateOpen := rfl
@[simp] theorem isOpen_romWarn (s : State) : isOpen s .romWarn = s.romWarnOpen := rfl
@[simp] theorem isOpen_progress (s : State) : isOpen s .progress = s.progressOpen := rfl
@[simp] theorem isOpen_confirm (s : State) : isOpen s .confirm = s.confirmOpen := rfl
@[simp] theorem isOpen_romClash (s : State) : isOpen s .romClash = s.clashOpen := rfl
@[simp] theorem isOpen_notAdded (s : State) : isOpen s .notAdded = s.notAddedOpen := rfl
@[simp] theorem isOpen_moments (s : State) : isOpen s .moments = s.momentsOpen := rfl
@[simp] theorem isOpen_rename (s : State) (i) : isOpen s (.rename i) = ((s.ren i).phase == .shown) := rfl
@[simp] theorem isOpen_tomb (s : State) (i) : isOpen s (.tomb i) = (s.tomb i).shown := rfl

/-- The fields `isOpen`, `classOpen` and `ownerOK` read. -/
structure SameOpen (s t : State) : Prop where
  st : s.settingsOpen = t.settingsOpen
  up : s.updateOpen = t.updateOpen
  rw : s.romWarnOpen = t.romWarnOpen
  pr : s.progressOpen = t.progressOpen
  cf : s.confirmOpen = t.confirmOpen
  cl : s.clashOpen = t.clashOpen
  na : s.notAddedOpen = t.notAddedOpen
  mm : s.momentsOpen = t.momentsOpen
  rn : s.ren = t.ren
  tb : s.tomb = t.tomb

theorem isOpen_congr {s t : State} (h : SameOpen s t) (o : Ov) : isOpen s o = isOpen t o := by
  obtain ⟨_, _, _, _, _, _, _, _, _, _⟩ := h
  cases o <;> simp [isOpen, *]

theorem classOpen_congr {s t : State} (h : SameOpen s t) (o : Ov) : classOpen s o = classOpen t o := by
  obtain ⟨_, _, _, _, _, _, _, _, _, _⟩ := h
  cases o <;> simp [classOpen, isOpen, *]

theorem ownerOK_congr {s t : State} (h : SameOpen s t) (o : Ov) : ownerOK s o ↔ ownerOK t o := by
  simp [ownerOK, isOpen_congr h, classOpen_congr h]

theorem ownerOK_of_open {s : State} {o : Ov} (h : isOpen s o = true) : ownerOK s o := Or.inl h

theorem ownerOK_of_class {s : State} {o : Ov} (h : classOpen s o = true) : ownerOK s o := by
  cases o <;> simp_all [ownerOK, classOpen, isSyncOv, isOpen]

/-- `fixup` and `releaseFocus` change only focus/owner/ret. -/
theorem fixup_eq (s : State) : ∃ f, fixup s = { s with focus := f } := by
  unfold fixup
  split
  · split
    · exact ⟨s.focus, rfl⟩
    · exact ⟨_, rfl⟩
  · exact ⟨s.focus, rfl⟩

/-- Inv reads no focus. -/
theorem inv_focus {s : State} (f : El) (h : Inv s) : Inv { s with focus := f } :=
  ⟨fun o ho => (ownerOK_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o).2 (h.ownerOpen o ho),
   h.renFresh, h.tombFresh, h.tombOnce, h.tombWait, h.warnFresh, h.warnRes, h.warnOpen,
   h.confFresh, h.confRes, h.confOpen, h.confOnly, h.clashFresh, h.clashRes, h.clashOpen, h.clashOnly,
   h.warnOnce, h.confOnce, h.clashOnce, h.confAsked, h.clashAsked⟩

theorem inv_fixup {s : State} (h : Inv s) : Inv (fixup s) := by
  obtain ⟨f, hf⟩ := fixup_eq s
  rw [hf]; exact inv_focus f h

/-! ### Field lemmas: fixup / releaseFocus / trapFocus touch only focus, owner, ret -/

section fields
variable (s : State) (o : Ov)

@[simp] theorem fixup_owner : (fixup s).owner = s.owner := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_ret : (fixup s).ret = s.ret := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_settings : (fixup s).settingsOpen = s.settingsOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_update : (fixup s).updateOpen = s.updateOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_romWarn : (fixup s).romWarnOpen = s.romWarnOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_progress : (fixup s).progressOpen = s.progressOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_ren : (fixup s).ren = s.ren := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_nextRen : (fixup s).nextRen = s.nextRen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_tomb : (fixup s).tomb = s.tomb := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_nextTomb : (fixup s).nextTomb = s.nextTomb := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_tombWaiting : (fixup s).tombWaiting = s.tombWaiting := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_syncPending : (fixup s).syncPending = s.syncPending := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_warnP : (fixup s).warnP = s.warnP := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_nextWarn : (fixup s).nextWarn = s.nextWarn := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_warnResolve : (fixup s).warnResolve = s.warnResolve := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_renameFlag : (fixup s).renameFlag = s.renameFlag := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_errorLost : (fixup s).errorLost = s.errorLost := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_confirmOpen : (fixup s).confirmOpen = s.confirmOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_confRes : (fixup s).confRes = s.confRes := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_confP : (fixup s).confP = s.confP := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_nextConf : (fixup s).nextConf = s.nextConf := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_under : (fixup s).under = s.under := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_clashOpen : (fixup s).clashOpen = s.clashOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_clashRes : (fixup s).clashRes = s.clashRes := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_clashP : (fixup s).clashP = s.clashP := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_nextClash : (fixup s).nextClash = s.nextClash := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_notAddedOpen : (fixup s).notAddedOpen = s.notAddedOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_batchBusy : (fixup s).batchBusy = s.batchBusy := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_momentsOpen : (fixup s).momentsOpen = s.momentsOpen := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_restoring : (fixup s).restoring = s.restoring := by
  unfold fixup; split <;> (try split) <;> rfl
@[simp] theorem fixup_settingsFrom : (fixup s).settingsFrom = s.settingsFrom := by
  unfold fixup; split <;> (try split) <;> rfl

@[simp] theorem rel_owner :
    (releaseFocus o s).owner = if s.owner = some o then none else s.owner := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_settings : (releaseFocus o s).settingsOpen = s.settingsOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_update : (releaseFocus o s).updateOpen = s.updateOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_romWarn : (releaseFocus o s).romWarnOpen = s.romWarnOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_progress : (releaseFocus o s).progressOpen = s.progressOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_ren : (releaseFocus o s).ren = s.ren := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_nextRen : (releaseFocus o s).nextRen = s.nextRen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_tomb : (releaseFocus o s).tomb = s.tomb := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_nextTomb : (releaseFocus o s).nextTomb = s.nextTomb := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_tombWaiting : (releaseFocus o s).tombWaiting = s.tombWaiting := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_syncPending : (releaseFocus o s).syncPending = s.syncPending := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_warnP : (releaseFocus o s).warnP = s.warnP := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_nextWarn : (releaseFocus o s).nextWarn = s.nextWarn := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_warnResolve : (releaseFocus o s).warnResolve = s.warnResolve := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_renameFlag : (releaseFocus o s).renameFlag = s.renameFlag := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_errorLost : (releaseFocus o s).errorLost = s.errorLost := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_confirmOpen : (releaseFocus o s).confirmOpen = s.confirmOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_confRes : (releaseFocus o s).confRes = s.confRes := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_confP : (releaseFocus o s).confP = s.confP := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_nextConf : (releaseFocus o s).nextConf = s.nextConf := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_under : (releaseFocus o s).under = s.under := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_clashOpen : (releaseFocus o s).clashOpen = s.clashOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_clashRes : (releaseFocus o s).clashRes = s.clashRes := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_clashP : (releaseFocus o s).clashP = s.clashP := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_nextClash : (releaseFocus o s).nextClash = s.nextClash := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_notAddedOpen : (releaseFocus o s).notAddedOpen = s.notAddedOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_batchBusy : (releaseFocus o s).batchBusy = s.batchBusy := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_momentsOpen : (releaseFocus o s).momentsOpen = s.momentsOpen := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_restoring : (releaseFocus o s).restoring = s.restoring := by
  unfold releaseFocus; split <;> rfl
@[simp] theorem rel_settingsFrom : (releaseFocus o s).settingsFrom = s.settingsFrom := by
  unfold releaseFocus; split <;> rfl

end fields

theorem sameOpen_refl (s : State) : SameOpen s s := ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩

@[simp] theorem isOpen_fixup (s : State) (o : Ov) : isOpen (fixup s) o = isOpen s o :=
  isOpen_congr ⟨by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp⟩ o

@[simp] theorem isOpen_rel (s : State) (o o' : Ov) : isOpen (releaseFocus o' s) o = isOpen s o :=
  isOpen_congr ⟨by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp⟩ o

@[simp] theorem classOpen_rel (s : State) (o o' : Ov) : classOpen (releaseFocus o' s) o = classOpen s o :=
  classOpen_congr ⟨by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp, by simp⟩ o

/-- `ownerOpen` is handled by cases on the overlay; everything else by simp + grind. -/
syntax "inv_tac" "[" Lean.Parser.Tactic.simpLemma,* "]" : tactic
macro_rules
  | `(tactic| inv_tac [$ls,*]) => `(tactic| (
      obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16, h17, h18, h19, h20, h21⟩ := ‹Inv _›
      constructor
      case ownerOpen =>
        intro o ho
        simp [$ls,*] at ho ⊢
        cases o <;> (repeat' split at ho) <;> simp_all [ownerOK, isOpen, classOpen, isSyncOv] <;> grind
      all_goals (simp [$ls,*] <;> (repeat' split) <;> simp_all <;> grind)))

theorem settleClash_res (s : State) : (settleClash s).clashRes = none := by
  unfold settleClash
  cases h : s.clashRes <;> simp

theorem settleConfirm_res (s : State) : (settleConfirm s).confRes = none := by
  unfold settleConfirm
  cases hc : s.confRes with
  | none => simpa using hc
  | some n =>
    cases hu : s.under with
    | none => simp
    | some p =>
      obtain ⟨o, r⟩ := p
      simp only []
      split <;> simp

/-- The held resolver's promise is still waiting, so its `resolve` settles it. -/
theorem resolve_held {P : Nat → PSt} {n : Nat} (h : P n = .pending) :
    (fun j => if j = n then (P j).resolve else P j) = fun j => if j = n then .settled else P j := by
  funext j; split
  · subst_vars; rw [h]; rfl
  · rfl

section helpers
variable {s : State} (h : Inv s)
include h

theorem inv_closeSettings : Inv (closeSettings s) := by inv_tac [closeSettings]
theorem inv_closeUpdate : Inv (closeUpdate s) := by inv_tac [closeUpdate]
theorem inv_closeProgress : Inv (closeProgress s) := by
  unfold closeProgress; split
  · inv_tac []
  · exact h
theorem inv_closeNotAdded : Inv (closeNotAdded s) := by
  unfold closeNotAdded; split
  · inv_tac []
  · exact h
theorem inv_closeMoments : Inv (closeMoments s) := by
  unfold closeMoments; split
  · inv_tac []
  · exact h
theorem inv_openMoments (f : El) (b : Nat) :
    Inv (trapFocus .moments { s with restoring := b, momentsOpen := true, focus := f }) := by
  inv_tac [trapFocus]
theorem inv_restoring (b : Nat) : Inv { s with restoring := b } := by inv_tac []
theorem inv_clipStart : Inv (trapFocus .progress { s with progressOpen := true }) := by
  inv_tac [trapFocus]
theorem inv_settleRomWarn : Inv (settleRomWarn s) := by
  unfold settleRomWarn
  cases hc : s.warnResolve with
  | none => inv_tac [hc]
  | some n =>
    have hp := (h.warnRes n hc).1
    simp only [rel_warnP, resolve_held hp]
    inv_tac [hc]
theorem inv_closeRomWarn : Inv (closeRomWarn s) := by
  unfold closeRomWarn; split
  · exact inv_settleRomWarn h
  · exact h
theorem inv_askRomWarn : Inv (askRomWarn s) := by inv_tac [askRomWarn, trapFocus]
theorem inv_settleClash : Inv (settleClash s) := by
  unfold settleClash
  cases hc : s.clashRes with
  | none => inv_tac [hc]
  | some n =>
    have hp := (h.clashRes n hc).1
    simp only [rel_clashP, resolve_held hp]
    inv_tac [hc]
theorem inv_askClash : Inv (askClash s) := by
  have h' : Inv (if s.clashRes.isSome then settleClash s else s) := by
    split
    · exact inv_settleClash h
    · exact h
  have hn : (if s.clashRes.isSome then settleClash s else s).clashRes = none := by
    split
    · exact settleClash_res s
    · rename_i hc; simpa using hc
  unfold askClash
  generalize (if s.clashRes.isSome then settleClash s else s) = t at h' hn
  inv_tac [trapFocus]
set_option maxHeartbeats 1000000 in
theorem inv_settleConfirm : Inv (settleConfirm s) := by
  unfold settleConfirm
  cases hc : s.confRes with
  | none => exact h
  | some n =>
    have hp := (h.confRes n hc).1
    cases hu : s.under with
    | none =>
      simp only [resolve_held hp]
      inv_tac [hc, hu]
    | some p =>
      obtain ⟨o, r⟩ := p
      simp only [rel_confP, resolve_held hp]
      split
      · inv_tac [hc, hu]
      · inv_tac [hc, hu]
theorem inv_askConfirm : Inv (askConfirm s) := by
  have h' := inv_settleConfirm h
  have hn : (settleConfirm s).confRes = none := settleConfirm_res s
  unfold askConfirm
  generalize settleConfirm s = t at h' hn
  inv_tac [trapFocus]
theorem inv_openSettings :
    Inv (trapFocus .settings { s with settingsOpen := true, focus := .opener .settings,
                                      settingsFrom := .opener .settings }) := by
  inv_tac [trapFocus]
theorem inv_routeSettings :
    Inv (trapFocus .settings { s with settingsOpen := true, settingsFrom := s.focus }) := by
  inv_tac [trapFocus]
theorem inv_openUpdate : Inv (trapFocus .update { s with updateOpen := true, focus := .opener .update }) := by
  inv_tac [trapFocus]
theorem inv_renameClose (i : Nat) (hi : i < s.nextRen) : Inv (renameClose i s) := by
  inv_tac [renameClose, setRen]
theorem inv_tombDone (i : Nat) (hs : (s.tomb i).shown = true) : Inv (tombDone i s) := by
  inv_tac [tombDone, setTomb]
theorem inv_syncStart : Inv { s with syncPending := true } := by inv_tac []
theorem inv_syncTomb (hp : s.syncPending = true) :
    Inv (trapFocus (.tomb s.nextTomb)
      (setTomb s.nextTomb { shown := true, settles := 0 } { s with nextTomb := s.nextTomb + 1, tombWaiting := true })) := by
  inv_tac [trapFocus, setTomb]
theorem inv_renameMenu : Inv (step s .renameMenu) := by inv_tac [step, setRen]
theorem inv_renameLoaded (i : Nat) (hl : (s.ren i).phase = .loading) :
    Inv (trapFocus (.rename i) (setRen i { s.ren i with phase := .shown } s)) := by
  inv_tac [trapFocus, setRen]
theorem inv_renameLoadFail (i : Nat) (hl : (s.ren i).phase = .loading) :
    Inv (step s (.renameLoadFail i)) := by inv_tac [step, setRen]
theorem inv_renameGo (i : Nat) (hl : (s.ren i).phase = .shown) :
    Inv (step s (.renameGo i)) := by inv_tac [step, setRen]
theorem inv_setInflight (i : Nat) (hf : (s.ren i).inflight = true) :
    Inv (setRen i { s.ren i with inflight := false } s) := by inv_tac [setRen]
theorem inv_batchStart : Inv { closeNotAdded s with batchBusy := true } := by
  have := inv_closeNotAdded h
  inv_tac []
theorem inv_batchShow : Inv (trapFocus .notAdded { s with batchBusy := false, notAddedOpen := true }) := by
  inv_tac [trapFocus]
theorem inv_batchQuiet : Inv { s with batchBusy := false } := by inv_tac []
theorem inv_escGlobal : Inv (escGlobal s) := by
  unfold escGlobal
  split
  · exact inv_settleConfirm h
  · split
    · exact inv_closeRomWarn h
    · exact inv_closeNotAdded (inv_closeRomWarn (inv_closeMoments (inv_closeUpdate (inv_closeSettings h))))
end helpers

theorem ren_lt {s : State} {i : Nat} (h : Inv s) (hne : s.ren i ≠ {}) : i < s.nextRen := by
  rcases Nat.lt_or_ge i s.nextRen with hl | hl
  · exact hl
  · exact absurd (h.renFresh i hl) hne

theorem inv_step {s : State} {e : Event} (h : Inv s) (he : en s e = true) : Inv (step s e) := by
  cases e with
  | openSettings => exact inv_fixup (inv_openSettings h)
  | routeSettings => exact inv_fixup (inv_routeSettings h)
  | closeSettings => exact inv_fixup (inv_closeSettings h)
  | openUpdate => exact inv_fixup (inv_openUpdate h)
  | closeUpdate => exact inv_fixup (inv_closeUpdate h)
  | dropSuspect => exact inv_fixup (inv_askRomWarn h)
  | romWarnLoad => exact inv_fixup (inv_settleRomWarn h)
  | romWarnCancel => exact inv_fixup (inv_closeRomWarn h)
  | escGlobal => exact inv_fixup (inv_escGlobal h)
  | escSync o =>
    cases o <;> simp [en, isSyncOv] at he
    · exact inv_fixup (inv_renameClose h _ (ren_lt h (by intro hc; simp [hc] at he)))
    · exact inv_fixup (inv_tombDone h _ he)
  | syncStart => exact inv_syncStart h
  | syncTomb =>
    simp [en] at he
    exact inv_fixup (inv_syncTomb h he.1)
  | tombChoose i =>
    simp [en] at he
    exact inv_fixup (inv_tombDone h i he)
  | renameMenu => exact inv_renameMenu h
  | renameLoaded i =>
    simp [en] at he
    exact inv_fixup (inv_renameLoaded h i he)
  | renameLoadFail i =>
    simp [en] at he
    exact inv_renameLoadFail h i he
  | renameGo i =>
    simp [en] at he
    exact inv_renameGo h i he.1
  | renameResult i ok =>
    simp [en] at he
    have h' := inv_setInflight h i he
    simp only [step]
    split
    · exact inv_fixup (inv_renameClose h' i (by simpa [setRen] using ren_lt h (by intro hc; simp [hc] at he)))
    · split
      · exact h'
      · exact ⟨fun o ho => (ownerOK_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o).2 (h'.ownerOpen o ho),
          h'.renFresh, h'.tombFresh, h'.tombOnce, h'.tombWait, h'.warnFresh, h'.warnRes, h'.warnOpen,
          h'.confFresh, h'.confRes, h'.confOpen, h'.confOnly, h'.clashFresh, h'.clashRes, h'.clashOpen,
          h'.clashOnly, h'.warnOnce, h'.confOnce, h'.clashOnce, h'.confAsked, h'.clashAsked⟩
  | renameCancel i =>
    simp [en] at he
    exact inv_fixup (inv_renameClose h i (ren_lt h (by intro hc; simp [hc] at he)))
  | clipStart => exact inv_fixup (inv_clipStart h)
  | clipEnd => exact inv_fixup (inv_closeProgress h)
  | confirmAsk => exact inv_fixup (inv_askConfirm h)
  | confirmAnswer => exact inv_fixup (inv_settleConfirm h)
  | clashAsk => exact inv_fixup (inv_askClash h)
  | clashAnswer => exact inv_fixup (inv_settleClash h)
  | batchStart => exact inv_fixup (inv_batchStart h)
  | batchEnd b =>
    simp only [step]; split
    · exact inv_fixup (inv_batchShow h)
    · exact inv_batchQuiet h
  | notAddedDone => exact inv_fixup (inv_closeNotAdded h)
  | openMoments => exact inv_fixup (inv_openMoments h (.opener .moments) s.restoring)
  | closeMoments => exact inv_fixup (inv_closeMoments h)
  | restoreStart => exact inv_fixup (inv_restoring (inv_closeMoments h) _)
  | restoreAsk => exact inv_fixup (inv_askClash h)
  | restoreEnd b =>
    simp only [step]; split
    · exact inv_fixup (inv_openMoments h s.focus _)
    · exact inv_restoring h _

theorem inv_reachable {s : State} (h : Reachable s) : Inv s := by
  induction h with
  | init => exact inv_init
  | step e _ he ih => exact inv_step ih he

/-- Every tombstone prompt's promise settles exactly once, and it is pending
    exactly while its overlay (all of whose exits call `done`) is up. -/
theorem tomb_settles_once {s : State} (h : Reachable s) (i : Nat) (hi : i < s.nextTomb) :
    (s.tomb i).settles ≤ 1 ∧ ((s.tomb i).settles = 0 ↔ (s.tomb i).shown = true) := by
  have := (inv_reachable h).tombOnce i hi
  exact ⟨this.1, this.2.symm⟩

/-- **The trap owner is always an open overlay**, as at 5ea4d552. From
    36e6c123 until 2026-12-16 it could be a sync overlay dismissed under the
    question and handed the trap back by its answer
    (`regress_confirm_hands_trap_to_removed_overlay`). -/
theorem owner_open {s : State} (h : Reachable s) (o : Ov) (ho : s.owner = some o) :
    isOpen s o = true := by
  rcases (inv_reachable h).ownerOpen o ho with h' | ⟨_, h'⟩
  · exact h'
  · simpa [classOpen] using h'

/-- A question is never left waiting with nothing able to answer it: a
    second one answers the first "no" before it opens. -/
theorem confirm_never_orphaned {s : State} (h : Reachable s) (n : Nat) (hp : s.confP n = .pending) :
    s.confRes = some n ∧ s.confirmOpen = true := by
  have hi := inv_reachable h
  have := hi.confOnly n hp
  exact ⟨this, hi.confOpen.2 (by simp [this])⟩

/-- The same for Replace / Keep both: a second one answers the first null. -/
theorem clash_never_orphaned {s : State} (h : Reachable s) (n : Nat) (hp : s.clashP n = .pending) :
    s.clashRes = some n ∧ s.clashOpen = true := by
  have hi := inv_reachable h
  have := hi.clashOnly n hp
  exact ⟨this, hi.clashOpen.2 (by simp [this])⟩

/-- **Every question's promise settles exactly once**: one asked (`askConfirm`,
`askReplaceOrBoth`) is waiting, and then it is the one on screen, whose every
button settles it; or it has been resolved, one time. Cancel, the backdrop,
Escape and a second question all go through the one `settle`, which lets go of
the resolver before it calls it. Answered, it stays so (`settled_stays`), and an
answer settles the one waiting (`settleConfirm_settles`, `settleClash_settles`). -/
theorem asked_settles_once {s : State} (h : Reachable s) (n : Nat) :
    (n < s.nextConf → (s.confP n = .pending ∧ s.confRes = some n ∧ s.confirmOpen = true) ∨ s.confP n = .settled) ∧
    (n < s.nextClash → (s.clashP n = .pending ∧ s.clashRes = some n ∧ s.clashOpen = true) ∨ s.clashP n = .settled) := by
  have hi := inv_reachable h
  constructor
  · intro hn
    cases hp : s.confP n with
    | none => exact absurd hp (hi.confAsked n hn)
    | pending => exact Or.inl ⟨rfl, confirm_never_orphaned h n hp⟩
    | settled => exact Or.inr rfl
    | twice => exact absurd hp (hi.confOnce n)
  · intro hn
    cases hp : s.clashP n with
    | none => exact absurd hp (hi.clashAsked n hn)
    | pending => exact Or.inl ⟨rfl, clash_never_orphaned h n hp⟩
    | settled => exact Or.inr rfl
    | twice => exact absurd hp (hi.clashOnce n)

section kept
variable {s : State}
theorem closeSettings_P : (closeSettings s).confP = s.confP ∧ (closeSettings s).clashP = s.clashP := by
  simp [closeSettings]
theorem closeUpdate_P : (closeUpdate s).confP = s.confP ∧ (closeUpdate s).clashP = s.clashP := by
  simp [closeUpdate]
theorem closeProgress_P : (closeProgress s).confP = s.confP ∧ (closeProgress s).clashP = s.clashP := by
  unfold closeProgress; split <;> simp
theorem closeNotAdded_P : (closeNotAdded s).confP = s.confP ∧ (closeNotAdded s).clashP = s.clashP := by
  unfold closeNotAdded; split <;> simp
theorem closeMoments_P : (closeMoments s).confP = s.confP ∧ (closeMoments s).clashP = s.clashP := by
  unfold closeMoments; split <;> simp
theorem settleRomWarn_P : (settleRomWarn s).confP = s.confP ∧ (settleRomWarn s).clashP = s.clashP := by
  unfold settleRomWarn; cases s.warnResolve <;> simp
theorem closeRomWarn_P : (closeRomWarn s).confP = s.confP ∧ (closeRomWarn s).clashP = s.clashP := by
  unfold closeRomWarn; split
  · exact settleRomWarn_P
  · exact ⟨rfl, rfl⟩
end kept

/-- The answer settles the promise on screen and no other. -/
theorem settleConfirm_settles {s : State} (h : Inv s) (n : Nat) :
    (s.confP n = .pending → (settleConfirm s).confP n = .settled) ∧
    (s.confP n = .settled → (settleConfirm s).confP n = .settled) ∧
    (settleConfirm s).clashP = s.clashP := by
  cases hc : s.confRes with
  | none =>
    simp only [settleConfirm, hc]
    refine ⟨fun hp => ?_, fun hp => hp, trivial⟩
    have := h.confOnly n hp; rw [hc] at this; cases this
  | some m =>
    have hm := (h.confRes m hc).1
    have key : (if n = m then (s.confP n).resolve else s.confP n) = .settled ↔ (n = m ∨ s.confP n = .settled) := by
      by_cases hn : n = m
      · subst hn; simp [hm]
      · simp [hn]
    have hp' : s.confP n = .pending → n = m := fun hp => by
      have := h.confOnly n hp; rw [hc] at this; exact (Option.some.inj this).symm
    have cf : (settleConfirm s).confP = (fun j => if j = m then (s.confP j).resolve else s.confP j) ∧
        (settleConfirm s).clashP = s.clashP := by
      simp only [settleConfirm, hc]
      cases s.under with
      | none => simp
      | some p => simp only []; split <;> simp
    rw [cf.1, cf.2]
    exact ⟨fun hp => key.2 (Or.inl (hp' hp)), fun hp => key.2 (Or.inr hp), rfl⟩

theorem settleClash_settles {s : State} (h : Inv s) (n : Nat) :
    (s.clashP n = .pending → (settleClash s).clashP n = .settled) ∧
    (s.clashP n = .settled → (settleClash s).clashP n = .settled) ∧
    (settleClash s).confP = s.confP := by
  unfold settleClash
  cases hc : s.clashRes with
  | none =>
    refine ⟨fun hp => ?_, fun hp => by simpa using hp, by simp⟩
    have := h.clashOnly n hp; rw [hc] at this; cases this
  | some m =>
    have hm := (h.clashRes m hc).1
    simp only [rel_confP, rel_clashP]
    refine ⟨fun hp => ?_, fun hp => ?_, trivial⟩
    · have := h.clashOnly n hp; rw [hc] at this
      have e := Option.some.inj this
      subst e; simp [hp]
    · by_cases hn : n = m
      · subst hn; rw [hm] at hp; cases hp
      · simp [hn, hp]

/-- An answered question's promise stays answered, whatever happens next. -/
theorem settled_stays {s : State} {e : Event} (hi : Inv s) (n : Nat) :
    (s.confP n = .settled → (step s e).confP n = .settled) ∧
    (s.clashP n = .settled → (step s e).clashP n = .settled) := by
  have c1 : s.confP n = .settled → n ≠ s.nextConf := by
    intro h e; have := hi.confFresh n (by omega); rw [h] at this; cases this
  have c2 : s.clashP n = .settled → n ≠ s.nextClash := by
    intro h e; have := hi.clashFresh n (by omega); rw [h] at this; cases this
  have same : ∀ t : State, t.confP = s.confP → t.clashP = s.clashP →
      (s.confP n = .settled → (fixup t).confP n = .settled) ∧
      (s.clashP n = .settled → (fixup t).clashP n = .settled) := by
    intro t h1 h2; simp [h1, h2]
  have clash : (s.confP n = .settled → (fixup (askClash s)).confP n = .settled) ∧
      (s.clashP n = .settled → (fixup (askClash s)).clashP n = .settled) := by
    have hs := settleClash_settles hi n
    have hx : (settleClash s).nextClash = s.nextClash := by
      unfold settleClash; cases s.clashRes <;> simp
    constructor
    · intro h; simp only [fixup_confP, askClash, trapFocus]; split
      · rw [hs.2.2]; exact h
      · exact h
    · intro h; simp only [fixup_clashP, askClash, trapFocus]
      split
      · rw [hx]; simp only [c2 h, ↓reduceIte]; exact hs.2.1 h
      · simp only [c2 h, ↓reduceIte]; exact h
  have hsc := settleConfirm_settles hi n
  cases e with
  | confirmAsk =>
    have hx : (settleConfirm s).nextConf = s.nextConf := by
      unfold settleConfirm; cases s.confRes with
      | none => rfl
      | some m => cases s.under with
        | none => simp
        | some p => simp only []; split <;> simp
    constructor
    · intro h; simp only [step, fixup_confP, askConfirm, trapFocus, hx, c1 h, ↓reduceIte]; exact hsc.2.1 h
    · intro h; simp only [step, fixup_clashP, askConfirm, trapFocus]; rw [hsc.2.2]; exact h
  | confirmAnswer =>
    exact ⟨fun h => by simp only [step, fixup_confP]; exact hsc.2.1 h,
           fun h => by simp only [step, fixup_clashP]; rw [hsc.2.2]; exact h⟩
  | clashAsk => exact clash
  | restoreAsk => exact clash
  | clashAnswer =>
    have hs := settleClash_settles hi n
    exact ⟨fun h => by simp only [step, fixup_confP]; rw [hs.2.2]; exact h,
           fun h => by simp only [step, fixup_clashP]; exact hs.2.1 h⟩
  | escGlobal =>
    simp only [step, fixup_confP, fixup_clashP, escGlobal]
    split
    · exact ⟨hsc.2.1, fun h => by rw [hsc.2.2]; exact h⟩
    · split
      · rw [closeRomWarn_P.1, closeRomWarn_P.2]; exact ⟨id, id⟩
      · rw [closeNotAdded_P.1, closeNotAdded_P.2, closeRomWarn_P.1, closeRomWarn_P.2, closeMoments_P.1,
          closeMoments_P.2, closeUpdate_P.1, closeUpdate_P.2, closeSettings_P.1, closeSettings_P.2]
        exact ⟨id, id⟩
  | closeSettings => exact same _ closeSettings_P.1 closeSettings_P.2
  | closeUpdate => exact same _ closeUpdate_P.1 closeUpdate_P.2
  | clipEnd => exact same _ closeProgress_P.1 closeProgress_P.2
  | notAddedDone => exact same _ closeNotAdded_P.1 closeNotAdded_P.2
  | batchStart => exact same _ closeNotAdded_P.1 closeNotAdded_P.2
  | closeMoments => exact same _ closeMoments_P.1 closeMoments_P.2
  | restoreStart => exact same _ closeMoments_P.1 closeMoments_P.2
  | romWarnLoad => exact same _ settleRomWarn_P.1 settleRomWarn_P.2
  | romWarnCancel => exact same _ closeRomWarn_P.1 closeRomWarn_P.2
  | escSync o =>
    cases o <;> simp only [step] <;> first
      | exact ⟨id, id⟩
      | (apply same <;> simp [renameClose, tombDone, setRen, setTomb])
  | _ =>
    simp only [step]
    (repeat' split) <;> first
      | exact ⟨id, id⟩
      | (apply same <;> simp [trapFocus, renameClose, tombDone, setRen, setTomb])
      | simp [setRen]

/-- An askRomWarn promise that is pending but not held by `romWarnResolve`
    can never be settled: no event resolves it. -/
def Orphan (s : State) (n : Nat) : Prop :=
  s.warnP n = .pending ∧ s.warnResolve ≠ some n ∧ n < s.nextWarn

theorem orph_congr {s t : State} {n : Nat} (h : Orphan s n) (h1 : t.warnP = s.warnP)
    (h2 : t.warnResolve = s.warnResolve) (h3 : t.nextWarn = s.nextWarn) : Orphan t n := by
  obtain ⟨a, b, c⟩ := h; exact ⟨by rw [h1]; exact a, by rw [h2]; exact b, by rw [h3]; exact c⟩

section orphan
variable {s : State} {n : Nat} (h : Orphan s n)
include h

theorem orph_fixup : Orphan (fixup s) n := orph_congr h (by simp) (by simp) (by simp)
theorem orph_rel (o : Ov) : Orphan (releaseFocus o s) n := orph_congr h (by simp) (by simp) (by simp)
theorem orph_settle : Orphan (settleRomWarn s) n := by
  obtain ⟨a, b, c⟩ := h
  cases hr : s.warnResolve with
  | none => simp [settleRomWarn, hr, Orphan, a, c]
  | some m =>
    have : m ≠ n := by intro hm; subst hm; exact b hr
    simp [settleRomWarn, hr, Orphan, a, c, Ne.symm this]
theorem orph_closeRomWarn : Orphan (closeRomWarn s) n := by
  unfold closeRomWarn; split
  · exact orph_settle h
  · exact h
theorem orph_closeSettings : Orphan (closeSettings s) n :=
  orph_congr h (by simp [closeSettings]) (by simp [closeSettings]) (by simp [closeSettings])
theorem orph_closeUpdate : Orphan (closeUpdate s) n :=
  orph_congr h (by simp [closeUpdate]) (by simp [closeUpdate]) (by simp [closeUpdate])
theorem orph_closeProgress : Orphan (closeProgress s) n := by
  unfold closeProgress; split
  · exact orph_congr h (by simp) (by simp) (by simp)
  · exact h
theorem orph_closeNotAdded : Orphan (closeNotAdded s) n := by
  unfold closeNotAdded; split
  · exact orph_congr h (by simp) (by simp) (by simp)
  · exact h
theorem orph_closeMoments : Orphan (closeMoments s) n := by
  unfold closeMoments; split
  · exact orph_congr h (by simp) (by simp) (by simp)
  · exact h
theorem orph_settleConfirm : Orphan (settleConfirm s) n := by
  unfold settleConfirm
  cases s.confRes with
  | none => exact h
  | some m =>
    cases s.under with
    | none => exact orph_congr h (by simp) (by simp) (by simp)
    | some p => simp only []; split <;> exact orph_congr h (by simp) (by simp) (by simp)
theorem orph_settleClash : Orphan (settleClash s) n := by
  unfold settleClash
  cases s.clashRes with
  | none => exact orph_congr h (by simp) (by simp) (by simp)
  | some m => exact orph_congr h (by simp) (by simp) (by simp)
theorem orph_escGlobal : Orphan (escGlobal s) n := by
  unfold escGlobal
  split
  · exact orph_settleConfirm h
  · split
    · exact orph_closeRomWarn h
    · exact orph_closeNotAdded (orph_closeRomWarn (orph_closeMoments (orph_closeUpdate (orph_closeSettings h))))
end orphan

theorem orphan_stable {s : State} {n : Nat} (ho : Orphan s n) (e : Event) :
    Orphan (step s e) n := by
  have ho' := ho
  obtain ⟨a, b, c⟩ := ho'
  cases e with
  | dropSuspect =>
    simp only [step]
    apply orph_fixup
    simp only [askRomWarn, trapFocus, Orphan]
    refine ⟨?_, ?_, ?_⟩
    · simp [Nat.ne_of_lt c, a]
    · simp; omega
    · omega
  | romWarnLoad => exact orph_fixup (orph_settle ho)
  | romWarnCancel => exact orph_fixup (orph_closeRomWarn ho)
  | escGlobal => exact orph_fixup (orph_escGlobal ho)
  | closeSettings => exact orph_fixup (orph_closeSettings ho)
  | closeUpdate => exact orph_fixup (orph_closeUpdate ho)
  | escSync o =>
    cases o <;> simp only [step]
    all_goals first
      | exact ho
      | (apply orph_fixup; unfold renameClose; apply orph_rel; exact orph_congr ho rfl rfl rfl)
      | (apply orph_fixup; unfold tombDone; exact orph_congr ho (by simp [setTomb]) (by simp [setTomb]) (by simp [setTomb]))
  | renameMenu =>
    simp only [step]; split
    · exact ho
    · exact orph_congr ho rfl rfl rfl
  | renameResult i ok =>
    simp only [step]; split
    · apply orph_fixup; unfold renameClose; apply orph_rel; exact orph_congr ho rfl rfl rfl
    · split
      · exact orph_congr ho rfl rfl rfl
      · exact orph_congr ho rfl rfl rfl
  | renameCancel i =>
    apply orph_fixup; unfold renameClose; apply orph_rel; exact orph_congr ho rfl rfl rfl
  | tombChoose i =>
    apply orph_fixup; unfold tombDone; exact orph_congr ho (by simp [setTomb]) (by simp [setTomb]) (by simp [setTomb])
  | clipEnd => exact orph_fixup (orph_closeProgress ho)
  | confirmAsk =>
    simp only [step]; apply orph_fixup; unfold askConfirm
    have := orph_settleConfirm ho
    exact orph_congr this (by simp [trapFocus]) (by simp [trapFocus]) (by simp [trapFocus])
  | confirmAnswer => exact orph_fixup (orph_settleConfirm ho)
  | clashAsk | restoreAsk =>
    simp only [step]; apply orph_fixup; unfold askClash
    have : Orphan (if s.clashRes.isSome then settleClash s else s) n := by
      split
      · exact orph_settleClash ho
      · exact ho
    exact orph_congr this (by simp [trapFocus]) (by simp [trapFocus]) (by simp [trapFocus])
  | clashAnswer => exact orph_fixup (orph_settleClash ho)
  | batchStart => exact orph_fixup (orph_congr (orph_closeNotAdded ho) rfl rfl rfl)
  | batchEnd b =>
    simp only [step]; split
    · exact orph_fixup (orph_congr ho rfl rfl rfl)
    · exact orph_congr ho rfl rfl rfl
  | notAddedDone => exact orph_fixup (orph_closeNotAdded ho)
  | closeMoments => exact orph_fixup (orph_closeMoments ho)
  | restoreStart => exact orph_fixup (orph_congr (orph_closeMoments ho) rfl rfl rfl)
  | restoreEnd b =>
    simp only [step]; split
    · exact orph_fixup (orph_congr ho rfl rfl rfl)
    · exact orph_congr ho rfl rfl rfl
  | _ =>
    simp only [step]
    all_goals first
      | exact ho
      | (apply orph_fixup; exact orph_congr ho rfl rfl rfl)
      | (apply orph_fixup; exact orph_congr ho (by simp [setRen, setTomb]) (by simp [setRen, setTomb]) (by simp [setRen, setTomb]))
      | exact orph_congr ho (by simp [setRen]) (by simp [setRen]) (by simp [setRen])

/-- Hence an orphaned `askRomWarn` promise stays pending forever. -/
theorem orphan_forever {s : State} {n : Nat} (ho : Orphan s n) (es : List Event) :
    Orphan (es.foldl step s) n := by
  induction es generalizing s with
  | nil => exact ho
  | cons e es ih => exact ih (orphan_stable ho e)

/-! ## Focus restore holds when modals do not nest

The single trap slot is correct as long as no overlay opens while another is
up. `nests` names the events that can open an overlay over another one (a
file's ROM check or same-name question, a sync reaching the tombstone
prompt, a rename modal finishing its load, the question, a batch's list,
Settings opened by its address, a restore's question and its sheet); every other opener is only reachable with
nothing open (the overlay covers the page). With those excluded, a modal is
open only while it owns the trap, and closing it always returns focus to an
element outside any modal: the one focused when it opened (for Update: its
opener; for Settings: `settingsFrom`). The question's own nesting, which
keeps one level, is `confirm_round_trip` below. -/

def nests (s : State) : Event → Bool
  | .dropSuspect | .syncTomb | .renameLoaded _ | .confirmAsk | .clashAsk | .routeSettings
  | .restoreAsk => anyOpen s
  | .batchEnd b | .restoreEnd b => b && anyOpen s
  | _ => false

inductive Reach1 : State → Prop
  | init : Reach1 init
  | step {s : State} (e : Event) : Reach1 s → en s e = true → nests s e = false → Reach1 (step s e)

theorem reach1_reachable {s : State} (h : Reach1 s) : Reachable s := by
  induction h with
  | init => exact .init
  | step e _ he _ ih => exact .step e ih he

def outside : El → Bool
  | .page | .menuBtn | .opener _ => true
  | _ => false

theorem anyOpen_false {s : State} (h : Inv s) (ha : anyOpen s = false) (o : Ov) :
    isOpen s o = false := by
  simp [anyOpen, anySync] at ha
  cases o with
  | rename i =>
    by_cases hl : i < s.nextRen
    · simp_all
    · simp [h.renFresh i (by omega)]
  | tomb i =>
    by_cases hl : i < s.nextTomb
    · simp_all
    · simp [h.tombFresh i (by omega)]
  | _ => simp_all

theorem classOpen_of_open {s : State} {o : Ov} (h : isOpen s o = true) : classOpen s o = true := by
  cases o <;> simp_all [classOpen, isOpen]

structure Inv1 (s : State) : Prop where
  /-- Whatever is open owns the trap (so at most one overlay is open). -/
  openOwns : ∀ o, isOpen s o = true → s.owner = some o
  /-- And the trap's owner is open. -/
  ownOpen  : ∀ o, s.owner = some o → isOpen s o = true
  /-- The saved return target is outside every modal. -/
  retOut   : ∀ o, s.owner = some o → ∃ e, s.ret = some e ∧ outside e = true
  /-- Settings returns to where focus was when it opened; Update to its opener. -/
  retSettings : s.owner = some .settings → s.ret = some s.settingsFrom
  retUpdate   : s.owner = some .update → s.ret = some (.opener .update)
  /-- Focus is inside the trap owner, or (no trap) outside every modal: never lost. -/
  focusIn  : ∀ o, s.owner = some o → s.focus = .inside o
  focusOut : s.owner = none → outside s.focus = true
  /-- No question keeps a trap to hand back. -/
  underNone : s.under = none

theorem inv1_init : Inv1 init := by
  constructor <;> (try intro o) <;> (try cases o) <;> simp [init, isOpen, outside]

theorem inv1_congr {u v : State} (h : Inv1 u) (ho : v.owner = u.owner) (hr : v.ret = u.ret)
    (hf : v.focus = u.focus) (hsf : v.settingsFrom = u.settingsFrom) (hun : v.under = u.under)
    (hopen : ∀ o, isOpen v o = isOpen u o) : Inv1 v := by
  obtain ⟨a1, a0, a2, a3, a4, a5, a6, a7⟩ := h
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro o hv; rw [ho]; exact a1 o (by rw [← hopen]; exact hv)
  · intro o hv; rw [hopen]; exact a0 o (by rw [← ho]; exact hv)
  · intro o hv; rw [hr]; exact a2 o (by rw [← ho]; exact hv)
  · intro hv; rw [hr, hsf]; exact a3 (by rw [← ho]; exact hv)
  · intro hv; rw [hr]; exact a4 (by rw [← ho]; exact hv)
  · intro o hv; rw [hf]; exact a5 o (by rw [← ho]; exact hv)
  · intro hv; rw [hf]; exact a6 (by rw [← ho]; exact hv)
  · rw [hun]; exact a7

theorem fixup_id {u : State} (h : Inv1 u) : fixup u = u := by
  unfold fixup
  split
  · rename_i o hfo
    cases hown : u.owner with
    | none => have := h.focusOut hown; rw [hfo] at this; simp [outside] at this
    | some o' =>
      have h1 := h.focusIn o' hown
      rw [hfo] at h1
      cases h1
      simp [h.ownOpen o hown]
  · rfl

theorem outside_visible (s : State) (e : El) (h : outside e = true) : visible s e = true := by
  cases e <;> simp_all [outside, visible]

/-- Closing overlay `x` (its flag already cleared in `t`) and releasing it keeps Inv1. -/
theorem inv1_close {s t : State} (i1 : Inv1 s) (x : Ov)
    (hx : isOpen t x = false) (hoth : ∀ o, o ≠ x → isOpen t o = isOpen s o)
    (hown : t.owner = s.owner) (hret : t.ret = s.ret) (hfoc : t.focus = s.focus)
    (hsf : t.settingsFrom = s.settingsFrom) (hun : t.under = s.under) :
    Inv1 (releaseFocus x t) := by
  by_cases hsx : s.owner = some x
  · obtain ⟨e, he, heo⟩ := i1.retOut x hsx
    have hr : releaseFocus x t =
        { t with owner := none, ret := none, focus := if visible t e then e else .menuBtn } := by
      unfold releaseFocus; simp [hown, hsx, hret, he]
    rw [hr]
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
    · intro o ho
      have ho' : isOpen t o = true := by
        rw [← ho]; exact isOpen_congr (sameOpen_refl _) o
      by_cases hox : o = x
      · subst hox; rw [hx] at ho'; cases ho'
      · have := i1.openOwns o (by rw [← hoth o hox]; exact ho')
        rw [hsx] at this; cases this; exact absurd rfl hox
    · intro o h; cases h
    · intro o h; cases h
    · intro h; cases h
    · intro h; cases h
    · intro o h; cases h
    · intro _
      simp [outside_visible t e heo, heo]
    · show t.under = none; rw [hun]; exact i1.underNone
  · have hr : releaseFocus x t = t := by
      unfold releaseFocus; simp [hown, hsx]
    rw [hr]
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
    · intro o ho
      by_cases hox : o = x
      · subst hox; rw [hx] at ho; cases ho
      · rw [hown]; exact i1.openOwns o (by rw [← hoth o hox]; exact ho)
    · intro o ho
      by_cases hox : o = x
      · subst hox; rw [hown] at ho; exact absurd ho hsx
      · rw [hoth o hox]; exact i1.ownOpen o (by rw [← hown]; exact ho)
    · intro o h; rw [hret]; exact i1.retOut o (by rw [← hown]; exact h)
    · intro h; rw [hret, hsf]; exact i1.retSettings (by rw [← hown]; exact h)
    · intro h; rw [hret]; exact i1.retUpdate (by rw [← hown]; exact h)
    · intro o h; rw [hfoc]; exact i1.focusIn o (by rw [← hown]; exact h)
    · intro h; rw [hfoc]; exact i1.focusOut (by rw [← hown]; exact h)
    · rw [hun]; exact i1.underNone

/-- Everything closed: the precondition of every opener in Reach1. -/
theorem closed_facts {s : State} (hi : Inv s) (i1 : Inv1 s) (ha : anyOpen s = false) :
    s.owner = none ∧ outside s.focus = true := by
  have hc := anyOpen_false hi ha
  have hown : s.owner = none := by
    cases h : s.owner with
    | none => rfl
    | some o => have := i1.ownOpen o h; rw [hc o] at this; cases this
  exact ⟨hown, i1.focusOut hown⟩

/-- Opening overlay `x` over nothing (trapFocus from an outside focus `f`). -/
theorem inv1_open {s t : State} (hi : Inv s) (ha : anyOpen s = false) (x : Ov)
    (f : El) (hf : outside f = true)
    (hx : isOpen t x = true) (hoth : ∀ o, o ≠ x → isOpen t o = isOpen s o)
    (hS : x = .settings → t.settingsFrom = f) (hU : x = .update → f = .opener .update)
    (hun : t.under = none) :
    Inv1 (trapFocus x { t with focus := f }) := by
  have hc := anyOpen_false hi ha
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro o ho
    by_cases hox : o = x
    · subst hox; rfl
    · have : isOpen t o = true := by
        rw [← ho]; exact (isOpen_congr (sameOpen_refl _) o).symm
      rw [hoth o hox, hc o] at this; cases this
  · intro o h; simp [trapFocus] at h; subst h
    exact (isOpen_congr (s := trapFocus _ { t with focus := f }) (t := t)
      ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ _).trans hx
  · intro o _; exact ⟨f, rfl, hf⟩
  · intro h; simp [trapFocus] at h; subst h; simp [trapFocus, hS rfl]
  · intro h; simp [trapFocus] at h; subst h; simp [trapFocus, hU rfl]
  · intro o h; simp [trapFocus] at h; subst h; rfl
  · intro h; simp [trapFocus] at h
  · exact hun

section single
variable {s : State} (i1 : Inv1 s)
include i1

theorem inv1_closeSettings : Inv1 (closeSettings s) :=
  inv1_close i1 .settings (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) rfl rfl rfl rfl rfl
theorem inv1_closeUpdate : Inv1 (closeUpdate s) :=
  inv1_close i1 .update (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) rfl rfl rfl rfl rfl
theorem inv1_closeProgress : Inv1 (closeProgress s) := by
  unfold closeProgress; split
  · exact inv1_close i1 .progress (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen])
      rfl rfl rfl rfl rfl
  · exact i1
theorem inv1_closeNotAdded : Inv1 (closeNotAdded s) := by
  unfold closeNotAdded; split
  · exact inv1_close i1 .notAdded (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen])
      rfl rfl rfl rfl rfl
  · exact i1
theorem inv1_closeMoments : Inv1 (closeMoments s) := by
  unfold closeMoments; split
  · exact inv1_close i1 .moments (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen])
      rfl rfl rfl rfl rfl
  · exact i1
theorem inv1_settle : Inv1 (settleRomWarn s) := by
  have h := inv1_close i1 .romWarn (t := { s with warnResolve := none, romWarnOpen := false })
    (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) rfl rfl rfl rfl rfl
  unfold settleRomWarn
  cases s.warnResolve with
  | none => exact h
  | some n => exact inv1_congr h rfl rfl rfl rfl rfl (fun o => isOpen_congr (sameOpen_refl _) o)
theorem inv1_closeRomWarn : Inv1 (closeRomWarn s) := by
  unfold closeRomWarn; split
  · exact inv1_settle i1
  · exact i1
theorem inv1_settleClash : Inv1 (settleClash s) := by
  have h := inv1_close i1 .romClash (t := { s with clashRes := none, clashOpen := false })
    (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) rfl rfl rfl rfl rfl
  unfold settleClash
  cases s.clashRes with
  | none => exact h
  | some n => exact inv1_congr h rfl rfl rfl rfl rfl (fun o => isOpen_congr (sameOpen_refl _) o)
theorem inv1_settleConfirm : Inv1 (settleConfirm s) := by
  have hu := i1.underNone
  have h := inv1_close i1 .confirm (t := { s with confRes := none, confirmOpen := false, under := none })
    (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) rfl rfl rfl rfl hu.symm
  unfold settleConfirm
  cases hc : s.confRes with
  | none => exact i1
  | some n =>
    rw [hu]
    have hun : (releaseFocus .confirm { s with confRes := none, confirmOpen := false, under := none }).under
        = none := by unfold releaseFocus; split <;> rfl
    exact inv1_congr h rfl rfl rfl rfl hun.symm (fun o => by cases o <;> rfl)
theorem inv1_renameClose (i : Nat) : Inv1 (renameClose i s) :=
  inv1_close i1 (.rename i) (by simp [isOpen, setRen])
    (by intro o ho; cases o <;> simp_all [isOpen, setRen]) rfl rfl rfl rfl rfl
theorem inv1_tombDone (i : Nat) : Inv1 (tombDone i s) := by
  have h := inv1_close i1 (.tomb i) (t := setTomb i { shown := false, settles := (s.tomb i).settles + 1 } s)
    (by simp [isOpen, setTomb]) (by intro o ho; cases o <;> simp_all [isOpen, setTomb]) rfl rfl rfl rfl rfl
  exact inv1_congr h rfl rfl rfl rfl rfl (fun o => isOpen_congr (sameOpen_refl _) o)
theorem inv1_escGlobal : Inv1 (escGlobal s) := by
  unfold escGlobal
  split
  · exact inv1_settleConfirm i1
  · split
    · exact inv1_closeRomWarn i1
    · exact inv1_closeNotAdded (inv1_closeRomWarn (inv1_closeMoments (inv1_closeUpdate (inv1_closeSettings i1))))
end single

theorem fx {u : State} (b : Inv1 u) : Inv1 (fixup u) := by rw [fixup_id b]; exact b

theorem inv1_step {s : State} {e : Event} (hi : Inv s) (i1 : Inv1 s) (he : en s e = true)
    (hn : nests s e = false) : Inv1 (step s e) := by
  cases e with
  | openSettings =>
    simp [en] at he
    exact fx (inv1_open hi he .settings (.opener .settings) rfl
      (t := { s with settingsOpen := true, settingsFrom := .opener .settings })
      (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (fun _ => rfl) (by intro h; cases h)
      i1.underNone)
  | routeSettings =>
    simp [nests] at hn
    have hc := closed_facts hi i1 hn
    exact fx (inv1_open hi hn .settings s.focus hc.2
      (t := { s with settingsOpen := true, settingsFrom := s.focus })
      (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (fun _ => rfl) (by intro h; cases h)
      i1.underNone)
  | openUpdate =>
    simp [en] at he
    exact fx (inv1_open hi he .update (.opener .update) rfl (t := { s with updateOpen := true })
      (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (fun _ => rfl)
      i1.underNone)
  | dropSuspect =>
    simp [nests] at hn
    have hc := closed_facts hi i1 hn
    exact fx (inv1_open hi hn .romWarn s.focus hc.2
      (t := { s with warnP := fun j => if j = s.nextWarn then .pending else s.warnP j,
                     nextWarn := s.nextWarn + 1, warnResolve := some s.nextWarn, romWarnOpen := true })
      (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (by intro h; cases h)
      i1.underNone)
  | syncTomb =>
    simp [nests] at hn
    have hc := closed_facts hi i1 hn
    have := inv1_open hi hn (.tomb s.nextTomb) s.focus hc.2
      (t := setTomb s.nextTomb { shown := true, settles := 0 } { s with nextTomb := s.nextTomb + 1, tombWaiting := true })
      (by simp [isOpen, setTomb]) (by intro o ho; cases o <;> simp_all [isOpen, setTomb]) (by intro h; cases h) (by intro h; cases h)
      i1.underNone
    exact fx this
  | renameLoaded i =>
    simp [nests] at hn
    have hc := closed_facts hi i1 hn
    have := inv1_open hi hn (.rename i) s.focus hc.2
      (t := setRen i { s.ren i with phase := .shown } s)
      (by simp [isOpen, setRen]) (by intro o ho; cases o <;> simp_all [isOpen, setRen]) (by intro h; cases h) (by intro h; cases h)
      i1.underNone
    exact fx this
  | confirmAsk =>
    simp [nests] at hn
    have hc := closed_facts hi i1 hn
    have hco : s.confirmOpen = false := anyOpen_false hi hn .confirm
    have hcr : s.confRes = none := by
      cases h : s.confRes with
      | none => rfl
      | some n => have := hi.confOpen.2 (by simp [h]); rw [hco] at this; cases this
    have e1 : askConfirm s = trapFocus .confirm
        { { s with confP := fun j => if j = s.nextConf then .pending else s.confP j,
                   nextConf := s.nextConf + 1, confRes := some s.nextConf, confirmOpen := true,
                   under := none } with focus := s.focus } := by
      simp [askConfirm, settleConfirm, hcr, hc.1]
    simp only [step]; rw [e1]
    exact fx (inv1_open hi hn .confirm s.focus hc.2 (by simp [isOpen])
      (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (by intro h; cases h) rfl)
  | clashAsk | restoreAsk =>
    simp [nests] at hn
    have hc := closed_facts hi i1 hn
    have hco : s.clashOpen = false := anyOpen_false hi hn .romClash
    have hcr : s.clashRes = none := by
      cases h : s.clashRes with
      | none => rfl
      | some n => have := hi.clashOpen.2 (by simp [h]); rw [hco] at this; cases this
    have e1 : askClash s = trapFocus .romClash
        { { s with clashP := fun j => if j = s.nextClash then .pending else s.clashP j,
                   nextClash := s.nextClash + 1, clashRes := some s.nextClash, clashOpen := true }
          with focus := s.focus } := by
      simp [askClash, hcr]
    simp only [step]; rw [e1]
    exact fx (inv1_open hi hn .romClash s.focus hc.2 (by simp [isOpen])
      (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (by intro h; cases h) i1.underNone)
  | batchEnd b =>
    simp only [step]
    split
    · rename_i hb
      simp [nests, hb] at hn
      have hc := closed_facts hi i1 hn
      exact fx (inv1_open hi hn .notAdded s.focus hc.2
        (t := { s with batchBusy := false, notAddedOpen := true })
        (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (by intro h; cases h)
        i1.underNone)
    · exact inv1_congr i1 rfl rfl rfl rfl rfl (fun o => isOpen_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o)
  | closeSettings => exact fx (inv1_closeSettings i1)
  | closeUpdate => exact fx (inv1_closeUpdate i1)
  | romWarnLoad => exact fx (inv1_settle i1)
  | romWarnCancel => exact fx (inv1_closeRomWarn i1)
  | escGlobal => exact fx (inv1_escGlobal i1)
  | escSync o =>
    cases o <;> simp [en, isSyncOv] at he
    · exact fx (inv1_renameClose i1 _)
    · exact fx (inv1_tombDone i1 _)
  | syncStart => exact inv1_congr i1 rfl rfl rfl rfl rfl (fun o => isOpen_congr (sameOpen_refl _) o)
  | tombChoose i => exact fx (inv1_tombDone i1 i)
  | renameMenu =>
    simp only [step]; split
    · exact i1
    · refine inv1_congr i1 rfl rfl rfl rfl rfl (fun o => ?_)
      cases o <;> simp [isOpen, setRen]
      split
      · subst_vars; simp [hi.renFresh _ (Nat.le_refl _)] <;> decide
      · rfl
  | renameLoadFail i =>
    simp [en] at he
    refine inv1_congr i1 rfl rfl rfl rfl rfl (fun o => ?_)
    cases o <;> simp [step, isOpen, setRen]
    split
    · subst_vars; simp [he] <;> decide
    · rfl
  | renameGo i =>
    refine inv1_congr i1 rfl rfl rfl rfl rfl (fun o => ?_)
    cases o <;> simp [step, isOpen, setRen]
    split
    · subst_vars; rfl
    · rfl
  | renameResult i ok =>
    simp [en] at he
    have hs' : Inv1 (setRen i { s.ren i with inflight := false } s) := by
      refine inv1_congr i1 rfl rfl rfl rfl rfl (fun o => ?_)
      cases o <;> simp [isOpen, setRen]
      split
      · subst_vars; rfl
      · rfl
    simp only [step]
    split
    · exact fx (inv1_renameClose hs' i)
    · split
      · exact hs'
      · exact inv1_congr hs' rfl rfl rfl rfl rfl (fun o => isOpen_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o)
  | renameCancel i => exact fx (inv1_renameClose i1 i)
  | clipStart =>
    simp [en] at he
    exact fx (inv1_open hi he .progress s.focus (closed_facts hi i1 he).2
      (t := { s with progressOpen := true })
      (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h)
      (by intro h; cases h) i1.underNone)
  | clipEnd => exact fx (inv1_closeProgress i1)
  | confirmAnswer => exact fx (inv1_settleConfirm i1)
  | clashAnswer => exact fx (inv1_settleClash i1)
  | batchStart =>
    exact fx (inv1_congr (inv1_closeNotAdded i1) rfl rfl rfl rfl rfl
      (fun o => isOpen_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o))
  | notAddedDone => exact fx (inv1_closeNotAdded i1)
  | openMoments =>
    simp [en] at he
    exact fx (inv1_open hi he .moments (.opener .moments) rfl (t := { s with momentsOpen := true })
      (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (by intro h; cases h)
      i1.underNone)
  | closeMoments => exact fx (inv1_closeMoments i1)
  | restoreStart =>
    exact fx (inv1_congr (inv1_closeMoments i1) rfl rfl rfl rfl rfl
      (fun o => isOpen_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o))
  | restoreEnd b =>
    simp only [step]
    split
    · rename_i hb
      simp [nests, hb] at hn
      have hc := closed_facts hi i1 hn
      exact fx (inv1_open hi hn .moments s.focus hc.2
        (t := { s with restoring := s.restoring - 1, momentsOpen := true })
        (by simp [isOpen]) (by intro o ho; cases o <;> simp_all [isOpen]) (by intro h; cases h) (by intro h; cases h)
        i1.underNone)
    · exact inv1_congr i1 rfl rfl rfl rfl rfl
        (fun o => isOpen_congr ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩ o)

theorem inv1_reach {s : State} (h : Reach1 s) : Inv s ∧ Inv1 s := by
  induction h with
  | init => exact ⟨inv_init, inv1_init⟩
  | step e _ he hn ih => exact ⟨inv_step ih.1 he, inv1_step ih.1 ih.2 he hn⟩

/-- Without nesting, focus is never lost: with no modal open it is on an element
    outside every modal, and every open modal holds the trap. -/
theorem single_focus_never_lost {s : State} (h : Reach1 s) (hc : anyOpen s = false) :
    outside s.focus = true := by
  have ⟨hi, i1⟩ := inv1_reach h
  exact (closed_facts hi i1 hc).2

theorem single_open_trapped {s : State} (h : Reach1 s) (o : Ov) (ho : isOpen s o = true) :
    s.owner = some o := (inv1_reach h).2.openOwns o ho

/-- Without nesting, closing Settings returns focus to where it was when
    Settings opened: the control that opened it (`openSettings_from`), or,
    for Settings opened by its address (Forward, a link), whatever had focus
    then. At 5ea4d552 this said "the control that opened it"; Settings had no
    other way to open. -/
theorem single_settings_restores {s : State} (h : Reach1 s) (ho : s.settingsOpen = true) :
    (step s .closeSettings).focus = s.settingsFrom := by
  have ⟨_, i1⟩ := inv1_reach h
  have hown : s.owner = some .settings := i1.openOwns .settings (by simp [ho])
  have hret := i1.retSettings hown
  obtain ⟨e, he, heo⟩ := i1.retOut .settings hown
  rw [hret] at he; cases he
  have h1 := inv1_closeSettings i1
  simp only [step]
  rw [fixup_id h1]
  simp [closeSettings, releaseFocus, hown, hret, outside_visible _ _ heo]

/-- The gear (or the menu's Settings) opens Settings from its own control. -/
theorem openSettings_from (s : State) : (step s .openSettings).settingsFrom = .opener .settings := by
  simp [step, trapFocus]

/-! ## The question (36e6c123): one level kept and handed back -/

/-- Over any modal state where the trap is sound (Inv1: whatever is open owns
    it, focus inside the owner or outside every modal), a question asked and
    answered leaves the trap's owner, the focus, the return target and every
    modal as they were: the modal under it has its trap back, focus back on
    what was focused in it. -/
theorem confirm_round_trip {s : State} (hi : Inv s) (i1 : Inv1 s) (hc : s.confirmOpen = false) :
    (step (step s .confirmAsk) .confirmAnswer).owner = s.owner ∧
    (step (step s .confirmAsk) .confirmAnswer).focus = s.focus ∧
    (s.owner.isSome = true → (step (step s .confirmAsk) .confirmAnswer).ret = s.ret) ∧
    (∀ o, isOpen (step (step s .confirmAsk) .confirmAnswer) o = isOpen s o) := by
  have hcr : s.confRes = none := by
    cases h : s.confRes with
    | none => rfl
    | some n => have := hi.confOpen.2 (by simp [h]); rw [hc] at this; cases this
  cases hown : s.owner with
  | none =>
    have hfo := i1.focusOut hown
    cases hf : s.focus <;> simp [hf, outside] at hfo <;>
      refine ⟨?_, ?_, ?_, ?_⟩ <;> (try intro o) <;> (try cases o) <;>
      simp [step, askConfirm, settleConfirm, hcr, hown, hf, trapFocus, fixup, releaseFocus, visible,
        isOpen, hc]
  | some o =>
    have hoo := i1.ownOpen o hown
    have hfi := i1.focusIn o hown
    cases o <;> simp [isOpen] at hoo <;> (try simp [hoo] at hc) <;>
      refine ⟨?_, ?_, ?_, ?_⟩ <;> (try intro o') <;> (try cases o') <;>
      simp [step, askConfirm, settleConfirm, hcr, hown, hfi, trapFocus, fixup, releaseFocus, visible,
        isOpen, classOpen, hoo, hc]

/-! ## Restoring an export over the Save Center

`#rom-clash-modal` sits below the sheets in the page and gives no trap back, so
the restore flow closes the Save Center before it asks (`restoreExport`). -/

/-- **From the Save Center, a restore's question has the page to itself**: with no
modal nested, the picked ZIP closes the sheet, the question then opens over
nothing and holds the trap, and its answer leaves nothing open and focus where
it was before the sheet opened. -/
theorem restore_asks_alone {s : State} (h : Reach1 s) (ho : s.momentsOpen = true) :
    anyOpen (step s .restoreStart) = false ∧
    (step (step s .restoreStart) .restoreAsk).owner = some .romClash ∧
    anyOpen (step (step (step s .restoreStart) .restoreAsk) .clashAnswer) = false ∧
    s.ret = some (step (step (step s .restoreStart) .restoreAsk) .clashAnswer).focus := by
  have ⟨hi, i1⟩ := inv1_reach h
  have hown : s.owner = some .moments := i1.openOwns .moments (by simp [ho])
  obtain ⟨e, he, heo⟩ := i1.retOut .moments hown
  have hcl : ∀ o, o ≠ .moments → isOpen s o = false := by
    intro o hne
    cases hb : isOpen s o with
    | false => rfl
    | true => have := i1.openOwns o hb; rw [hown] at this; cases this; exact absurd rfl hne
  have a1 := hcl .settings (by simp)
  have a2 := hcl .update (by simp)
  have a3 := hcl .romWarn (by simp)
  have a4 := hcl .progress (by simp)
  have a5 := hcl .confirm (by simp)
  have a6 := hcl .romClash (by simp)
  have a7 := hcl .notAdded (by simp)
  have a8 : anySync s = false := by
    simp only [anySync, Bool.or_eq_false_iff, List.any_eq_false]
    exact ⟨fun i _ => by simpa [isOpen] using hcl (.rename i) (by simp),
           fun i _ => by simpa [isOpen] using hcl (.tomb i) (by simp)⟩
  simp only [isOpen] at a1 a2 a3 a4 a5 a6 a7
  have hcr : s.clashRes = none := by
    cases h : s.clashRes with
    | none => rfl
    | some n => have := hi.clashOpen.2 (by simp [h]); rw [a6] at this; cases this
  have sy : ∀ t : State, t.ren = s.ren → t.nextRen = s.nextRen → t.tomb = s.tomb → t.nextTomb = s.nextTomb →
      anySync t = false := by
    intro t h1 h2 h3 h4; unfold anySync at a8 ⊢; rw [h1, h2, h3, h4]; exact a8
  cases e <;> simp [outside] at heo <;>
    refine ⟨?_, ?_, ?_, ?_⟩ <;>
    simp [step, closeMoments, ho, releaseFocus, hown, he, visible, fixup, askClash, settleClash, hcr, trapFocus,
      isOpen, anyOpen, a1, a2, a3, a4, a5, a6, a7] <;>
    exact sy _ rfl rfl rfl rfl

/-- What that buys: the sheet opened again while the export's game is looked for
(`findRom` reads and digests ROMs) is under the question, which gives no trap
back: closing both then loses focus to `<body>`, the known nested-trap class. -/
theorem obs_sheet_reopened_under_restore_question :
    witnesses [.openMoments, .restoreStart, .openMoments, .restoreAsk, .clashAnswer, .closeMoments]
      (fun s => s.focus == .body && !anyOpen s) = true := by
  decide

/-! ## The clip export's progress panel (fa62cc6b) -/

/-- Without nesting, the export's end (done, failed, or its Cancel) gives focus
back to where it was when the export started, outside every modal. -/
theorem single_progress_returns {s : State} (h : Reach1 s) (ho : s.progressOpen = true) :
    ∃ e, s.ret = some e ∧ outside e = true ∧ (step s .clipEnd).focus = e := by
  have ⟨_, i1⟩ := inv1_reach h
  have hown : s.owner = some .progress := i1.openOwns .progress (by simp [ho])
  obtain ⟨e, he, heo⟩ := i1.retOut .progress hown
  refine ⟨e, he, heo, ?_⟩
  simp only [step, closeProgress, ho, ↓reduceIte, releaseFocus, hown, he]
  cases e <;> simp_all [outside, fixup, visible]

/-- Was `bug_drop_during_clip_export_loses_focus`: a file failing the ROM
check, dropped while a clip recorded, put its prompt over the progress panel;
its Cancel handed focus back into the panel with no trap, and the export's end
then lost focus to `<body>`. The drop is now refused while a clip records:
no prompt opens over the panel, which keeps the trap. -/
theorem regress_drop_during_clip_export_loses_focus :
    witnesses [.clipStart]
      (fun s => !en s .dropSuspect && !en s .clashAsk && !en s .batchStart &&
                s.owner == some .progress) = true ∧
    witnesses [.clipStart, .clipEnd] (fun s => s.focus == .page && s.owner.isNone) = true := by
  decide

/-- Still open, the known nested-trap class: a Drive sync begun before the
export can reach its deleted-games prompt (`confirmTombstones`) while the
panel is up; the prompt takes the trap, and after it the export's end loses
focus to `<body>`, as for the tombstone prompt over Settings. -/
theorem obs_tomb_over_progress_loses_focus :
    witnesses [.syncStart, .clipStart, .syncTomb, .tombChoose 0, .clipEnd]
      (fun s => s.focus == .body && !anyOpen s) = true := by
  decide

/-- The question over Settings (Sign Out Everywhere, Reset all settings):
Escape answers it alone, and Settings has its trap and focus back. -/
theorem confirm_over_settings_escape :
    witnesses [.openSettings, .confirmAsk, .escGlobal]
      (fun s => s.settingsOpen && !s.confirmOpen && s.owner == some .settings &&
                s.focus == .inside .settings && s.ret == some (.opener .settings)) = true := by
  decide

/-- Was `bug_confirm_hands_trap_to_removed_overlay` (Low, found at
fe41c8ab): the question keeps the trap of the modal under it and hands it
back if that overlay's class still says "open" (`settleConfirm`). A sync
overlay's `dismiss` removed it from the page and left the class, so one
dismissed under the question got the trap back when the question was
answered (Escape did this by itself: the overlay's capture listener takes
Escape first and dismisses it). `dismiss` now takes the class off: the
answer keeps the trap for nothing. -/
theorem regress_confirm_hands_trap_to_removed_overlay :
    witnesses [.renameMenu, .renameLoaded 0, .confirmAsk, .escSync (.rename 0), .confirmAnswer]
      (fun s => s.owner == none && !anyOpen s) = true := by
  decide

/-- Settings opened by its address (Forward onto one of its history entries,
after Back closed it; or a link to a pane) opens over whatever is up and
takes the trap: closing both then loses focus to `<body>`, the known
nested-trap class (`nests`). -/
theorem obs_route_settings_over_update_loses_focus :
    witnesses [.openUpdate, .routeSettings, .closeSettings, .closeUpdate]
      (fun s => s.focus == .body && !anyOpen s) = true := by
  decide

/-- Escape does not answer the same-name question (the global handler has no
closer for it, and over the not-added list it closes only the ROM check). -/
theorem obs_escape_leaves_clash :
    witnesses [.clashAsk, .escGlobal] (fun s => s.clashOpen && s.owner == some .romClash) = true ∧
    witnesses [.batchStart, .batchEnd true, .clashAsk, .escGlobal]
      (fun s => s.clashOpen && s.notAddedOpen) = true := by
  decide

/-! ## Keep both: the name chosen before the question, used after it

`placeRom` asks `claimRomName` for the name a file goes under: the asked
name, or the first numbered one ("Game (2).gba") that is free or already
holds these bytes. When the asked name is another game's and the numbered
one is free, it asks (`askRomClash`), and "Keep both" adds the file under the
numbered name it chose before asking. Nothing was checked again after the
question, and the question does not stop a drop: several files dropped while
it is up go in at once (`addGameFiles`, which asks nothing and takes a free
name as its own). Since 2026-12-16 `placeRom` adds the file itself, one add
at a time from claim to put (`oneRomAdd`), and Keep both claims the name
again after the answer. Names: 0 is the asked name,
`k + 1` its numbered ones. Files: their bytes, as numbers. Only the ROM
records are modelled; a save goes by its name, so it follows whichever file
holds the name. -/

namespace KeepBoth

structure KS where
  lib : List (Nat × Nat)       -- rom:<name> -> the file whose bytes it holds
  ask : Option (Nat × Nat)     -- the question up: (the file, the name Keep both will use)
  deriving DecidableEq, Repr

/-- The library holds one game, under the asked name: file 1. -/
def kinit : KS := { lib := [(0, 1)], ask := none }

def holds (s : KS) (n : Nat) : Option Nat := (s.lib.find? (·.1 == n)).map (·.2)

def put (s : KS) (n f : Nat) : List (Nat × Nat) := (n, f) :: s.lib.filter (·.1 != n)

/-- The numbered names tried (eight stand for 999). -/
def cands : List Nat := (List.range 8).map (· + 1)

/-- A name these bytes may take: free, or already holding them. -/
def free (s : KS) (f n : Nat) : Bool := holds s n == none || holds s n == some f

/-- claimRomName: the first numbered name free, or already holding these
    bytes; with none, the asked name (0). -/
def claim (s : KS) (f : Nat) : Nat := (cands.find? (free s f)).getD 0

/-- What Keep both's second `claimRomName` gives: the asked name when it is
    free or holds these bytes, else the first numbered one that does. -/
def keepName (s : KS) (f : Nat) : Nat := if free s f 0 then 0 else claim s f

inductive KE where
  | drop (f : Nat)          -- a file under the asked name, opened or dropped on its own
  | batchAdd (n f : Nat)    -- addGameFiles: file f, whose own name is n
  | keepBoth                -- the question's Keep both
  | cancel                  -- its Cancel (or a second file's question answering it null)
  deriving DecidableEq, Repr

def ken (s : KS) : KE → Bool
  | .keepBoth | .cancel => s.ask.isSome
  | _ => true

def kstep (s : KS) : KE → KS
  -- placeRom: the asked name if free or the same bytes; the numbered name if it already
  -- holds these bytes; else the question (a question up is answered null first)
  | .drop f =>
    if holds s 0 == none || holds s 0 == some f then { s with lib := put s 0 f }
    else
      let n := claim s f
      if holds s n == some f then s else { s with ask := some (f, n) }
  -- claimRomName gives a free name back as itself; a taken one is held back for Review
  | .batchAdd n f => if holds s n == none then { s with lib := put s n f } else s
  -- Keep both: claimRomName again (the asked name first), then the put
  | .keepBoth => match s.ask with
    | some (f, _) => { lib := put s (keepName s f) f, ask := none }
    | none => s
  | .cancel => { s with ask := none }

def krun (s : KS) : List KE → Option KS
  | [] => some s
  | e :: es => if ken s e then krun (kstep s e) es else none

def kwitness (es : List KE) (bad : KS → Bool) : Bool :=
  match krun kinit es with
  | some t => bad t
  | none => false

theorem claim_spec (s : KS) (f : Nat) (h : claim s f ≠ 0) : free s f (claim s f) = true := by
  unfold claim at *
  cases hf : cands.find? (free s f) with
  | none => simp [hf] at h
  | some m => simp only [Option.getD_some]; exact List.find?_some hf

/-- When it asks, the name Keep both will use is free (when a numbered name
    is free at all: with none, `claimRomName` gives the asked name back). -/
theorem drop_claims_free (s : KS) (f f' n : Nat) (h : (kstep s (.drop f)).ask = some (f', n))
    (hs : s.ask = none) (hn : n ≠ 0) : holds s n = none := by
  simp only [kstep] at h
  split at h
  · simp [hs] at h
  · split at h
    · simp [hs] at h
    · rename_i hne
      simp at h
      obtain ⟨rfl, rfl⟩ := h
      have := claim_spec s f hn
      simp only [free, Bool.or_eq_true, beq_iff_eq] at this hne
      rcases this with h1 | h1
      · exact h1
      · exact absurd h1 hne

/-- Was `bug_keep_both_takes_claimed_name` (Medium, found at fe41c8ab): the
library has "Pocket.gba" (file 1). A different "Pocket.gba" (file 2) is
opened: the question offers "Pocket (2).gba". While it is up, two files are
dropped on the page, "Pocket (2).gba" (file 3, another game) and
"Pocket (2).sav": they go in with no question, the save as file 3's. Keep
both used to write file 2 over "Pocket (2).gba", taking file 3's place and
its save. It now claims again: file 3 keeps its name, file 2 goes to
"Pocket (3).gba". -/
theorem regress_keep_both_takes_claimed_name :
    kwitness [.drop 2, .batchAdd 1 3, .keepBoth]
      (fun s => holds s 0 == some 1 && holds s 1 == some 3 && holds s 2 == some 2) = true := by
  decide

/-- **Keep both writes only a name free for its file** (or already holding
it) at the moment it writes, whatever went in while the question was up:
unless all of the numbered names are taken, when `claimRomName` gives the
asked name back (a limit of 999 names in the code, 8 here; not changed). -/
theorem keepBoth_name_free (s : KS) (f : Nat) (hc : free s f 0 = true ∨ claim s f ≠ 0) :
    free s f (keepName s f) = true := by
  unfold keepName
  split
  · assumption
  · rename_i h0
    rcases hc with hc | hc
    · exact absurd hc h0
    · exact claim_spec s f hc

end KeepBoth

/-! ## Leaving a game whose session will not store (`flushOutgoingSession`)

A close or a load takes a load token (`nextLoadGen`), tries twice to store the
outgoing game's session, and, both refused, asks "Leave without saving your
place?". Only Leave, with the token still the latest, lets the game go; Stay
(Cancel, the backdrop, Escape, or another question taking the screen) keeps it;
a later close or load drops the earlier one whatever is answered. -/

namespace Leave

inductive Out where
  | stored   -- the session went in: the game goes, nothing asked
  | left     -- the player's Leave: the game goes without it
  | stayed   -- unloadGame null
  | dropped  -- a later close or load has the token: unloadGame false
  deriving DecidableEq, Repr

structure LS where
  gen    : Nat                -- loadGen
  trying : List Nat           -- attempts storing the session, by their token
  asked  : Option Nat         -- the attempt whose question is up
  out    : List (Nat × Out)   -- what each attempt came to
  deriving DecidableEq, Repr

def linit : LS := ⟨0, [], none, []⟩

inductive LE where
  | tap              -- a close or a load begins: nextLoadGen()
  | stored (g : Nat)   -- one of attempt g's two stores went in
  | refused (g : Nat)  -- attempt g's second store refused (or the first, its token gone)
  | answer (leave : Bool)
  | other            -- another askConfirm opens: this one is answered no
  deriving DecidableEq, Repr

/-- `settleConfirm(yes)` and the attempt's `leave && gen === loadGen`. -/
def settle (s : LS) (leave : Bool) : LS :=
  match s.asked with
  | none => s
  | some g => { s with asked := none,
                       out := s.out ++ [(g, if g ≠ s.gen then .dropped else if leave then .left else .stayed)] }

/-- Attempt `g`, still storing, comes to `o`. -/
def finish (s : LS) (g : Nat) (o : Out) : LS :=
  { s with trying := s.trying.filter (· != g), out := s.out ++ [(g, o)] }

def lstep (s : LS) : LE → LS
  | .tap => { s with gen := s.gen + 1, trying := s.trying ++ [s.gen + 1] }
  | .stored g =>
    if g ∈ s.trying then finish s g (if g ≠ s.gen then .dropped else .stored) else s
  | .refused g =>
    if g ∈ s.trying then
      if g ≠ s.gen then finish s g .dropped   -- gen !== loadGen: no question
      else { settle { s with trying := s.trying.filter (· != g) } false with asked := some g }
    else s
  | .answer b => settle s b
  | .other => settle s false

inductive LReach : LS → Prop
  | init : LReach linit
  | step {s : LS} (e : LE) : LReach s → LReach (lstep s e)

/-- An attempt is storing, asked about, or done, in one of the three only. -/
structure LInv (s : LS) : Prop where
  tryLe   : ∀ g ∈ s.trying, g ≤ s.gen
  tryND   : s.trying.Nodup
  askLe   : ∀ g, s.asked = some g → g ≤ s.gen ∧ g ∉ s.trying
  outLe   : ∀ p ∈ s.out, p.1 ≤ s.gen ∧ p.1 ∉ s.trying ∧ s.asked ≠ some p.1
  outND   : (s.out.map (·.1)).Nodup

theorem linv_settle {s : LS} (h : LInv s) (b : Bool) : LInv (settle s b) := by
  unfold settle
  cases ha : s.asked with
  | none => exact h
  | some g =>
    have hg := h.askLe g ha
    refine ⟨h.tryLe, h.tryND, (by intro g h; cases h), ?_, ?_⟩
    · intro p hp
      simp only [List.mem_append, List.mem_singleton] at hp
      rcases hp with hp | rfl
      · exact ⟨(h.outLe p hp).1, (h.outLe p hp).2.1, by simp⟩
      · exact ⟨hg.1, hg.2, by simp⟩
    · simp only [List.map_append, List.map_cons, List.map_nil]
      rw [List.nodup_append]
      refine ⟨h.outND, by simp, ?_⟩
      intro a ha' c hc
      simp only [List.mem_singleton] at hc
      obtain ⟨p, hp, rfl⟩ := List.mem_map.1 ha'
      intro e; exact (h.outLe p hp).2.2 (by rw [ha, e, hc])

theorem settle_same (s : LS) (b : Bool) : (settle s b).gen = s.gen ∧ (settle s b).trying = s.trying ∧
    (settle s b).asked = none := by
  unfold settle; cases h : s.asked <;> simp [h]

theorem linv_untry {s : LS} (h : LInv s) (g : Nat) :
    LInv { s with trying := s.trying.filter (· != g) } := by
  refine ⟨fun x hx => h.tryLe x (List.mem_filter.1 hx).1, h.tryND.filter _, ?_, ?_, h.outND⟩
  · intro x hx; exact ⟨(h.askLe x hx).1, fun hm => (h.askLe x hx).2 (List.mem_filter.1 hm).1⟩
  · intro p hp
    exact ⟨(h.outLe p hp).1, fun hm => (h.outLe p hp).2.1 (List.mem_filter.1 hm).1, (h.outLe p hp).2.2⟩

theorem linv_finish {s : LS} (h : LInv s) (g : Nat) (o : Out) (hg : g ∈ s.trying) : LInv (finish s g o) := by
  have h1 := linv_untry h g
  have hout : g ∉ s.out.map (·.1) := by
    intro hm; obtain ⟨p, hp, e⟩ := List.mem_map.1 hm; exact (h.outLe p hp).2.1 (e ▸ hg)
  refine ⟨h1.tryLe, h1.tryND, h1.askLe, ?_, ?_⟩
  · intro p hp
    simp only [finish, List.mem_append, List.mem_singleton] at hp
    rcases hp with hp | rfl
    · exact h1.outLe p hp
    · refine ⟨h.tryLe g hg, by simp [finish], ?_⟩
      intro e; exact (h.askLe g e).2 hg
  · simp only [finish, List.map_append, List.map_cons, List.map_nil]
    rw [List.nodup_append]
    refine ⟨h.outND, by simp, ?_⟩
    intro a ha c hc e
    simp only [List.mem_singleton] at hc
    exact hout (hc ▸ e ▸ ha)

theorem linv_step {s : LS} (h : LInv s) (e : LE) : LInv (lstep s e) := by
  cases e with
  | tap =>
    refine ⟨?_, ?_, ?_, ?_, h.outND⟩
    · intro g hg
      simp only [lstep, List.mem_append, List.mem_singleton] at hg ⊢
      rcases hg with hg | rfl
      · have := h.tryLe g hg; omega
      · omega
    · simp only [lstep]
      rw [List.nodup_append]
      refine ⟨h.tryND, by simp, ?_⟩
      intro a ha b hb e
      simp only [List.mem_singleton] at hb
      have := h.tryLe a ha; omega
    · intro g hg
      have := h.askLe g hg
      simp only [lstep, List.mem_append, List.mem_singleton, not_or]
      exact ⟨by omega, this.2, by omega⟩
    · intro p hp
      have := h.outLe p hp
      simp only [lstep, List.mem_append, List.mem_singleton, not_or]
      exact ⟨by omega, ⟨this.2.1, by omega⟩, this.2.2⟩
  | stored g =>
    simp only [lstep]
    split
    · rename_i hg; exact linv_finish h g _ hg
    · exact h
  | refused g =>
    simp only [lstep]
    split
    · rename_i hg
      have hout : g ∉ s.out.map (·.1) := by
        intro hm; obtain ⟨p, hp, e⟩ := List.mem_map.1 hm; exact (h.outLe p hp).2.1 (e ▸ hg)
      split
      · exact linv_finish h g _ hg
      · have h2 := linv_settle (linv_untry h g) false
        obtain ⟨sg, st, _⟩ := settle_same { s with trying := s.trying.filter (· != g) } false
        refine ⟨h2.tryLe, h2.tryND, ?_, ?_, h2.outND⟩
        · intro x hx
          cases hx
          refine ⟨by show g ≤ (settle _ false).gen; rw [sg]; exact h.tryLe g hg, ?_⟩
          show g ∉ (settle _ false).trying
          rw [st]; simp
        · intro p hp
          refine ⟨(h2.outLe p hp).1, (h2.outLe p hp).2.1, ?_⟩
          intro e
          have e' : g = p.1 := by simpa using e
          have hp' : p ∈ (settle { s with trying := s.trying.filter (· != g) } false).out := hp
          unfold settle at hp'
          cases ha : s.asked with
          | none => simp only [ha] at hp'; exact hout (List.mem_map.2 ⟨p, hp', e'.symm⟩)
          | some k =>
            simp only [ha, List.mem_append, List.mem_singleton] at hp'
            rcases hp' with hp' | hp'
            · exact hout (List.mem_map.2 ⟨p, hp', e'.symm⟩)
            · have : p.1 = k := by rw [hp']
              exact (h.askLe k ha).2 (by rw [← this, ← e']; exact hg)
    · exact h
  | answer b => exact linv_settle h b
  | other => exact linv_settle h false

theorem linv_reach {s : LS} (h : LReach s) : LInv s := by
  induction h with
  | init => constructor <;> simp [linit]
  | step e _ ih => exact linv_step ih e

/-- **Each close or load is told once what became of it**, and none waits behind
another's question: the one asked about has no outcome yet, and the next
question gives it one. -/
theorem leave_told_once {s : LS} (h : LReach s) :
    (s.out.map (·.1)).Nodup ∧ ∀ g, s.asked = some g → g ∉ s.out.map (·.1) := by
  have hi := linv_reach h
  refine ⟨hi.outND, fun g hg hm => ?_⟩
  obtain ⟨p, hp, e⟩ := List.mem_map.1 hm
  exact (hi.outLe p hp).2.2 (by rw [hg, e])

/-- **A game whose place could not be stored goes only on Leave**: the step that
lets it go is the player's yes, to the question of the latest close or load. -/
theorem left_only_on_yes (s : LS) (e : LE) (g : Nat) (h : (g, Out.left) ∈ (lstep s e).out)
    (h' : (g, Out.left) ∉ s.out) : e = .answer true ∧ s.asked = some g ∧ g = s.gen := by
  have no : ∀ t : LS, (g, Out.left) ∈ (settle t false).out → (g, Out.left) ∈ t.out := by
    intro t ht; unfold settle at ht; split at ht
    · exact ht
    · simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq] at ht
      rcases ht with ht | ⟨_, ht⟩
      · exact ht
      · split at ht <;> simp at ht
  cases e with
  | tap => exact absurd h h'
  | stored k =>
    simp only [lstep] at h
    split at h
    · simp only [finish, List.mem_append, List.mem_singleton, Prod.mk.injEq] at h
      rcases h with h | ⟨_, h⟩
      · exact absurd h h'
      · split at h <;> cases h
    · exact absurd h h'
  | refused k =>
    simp only [lstep] at h
    split at h
    · split at h
      · simp [finish] at h; exact absurd h h'
      · exact absurd (no { s with trying := s.trying.filter (· != k) } h) h'
    · exact absurd h h'
  | other => exact absurd (no s h) h'
  | answer b =>
    cases b with
    | false => exact absurd (no s h) h'
    | true =>
      simp only [lstep, settle] at h
      cases ha : s.asked with
      | none => simp only [ha] at h; exact absurd h h'
      | some k =>
        simp only [ha, List.mem_append, List.mem_singleton, Prod.mk.injEq] at h
        rcases h with h | ⟨rfl, h⟩
        · exact absurd h h'
        · by_cases hk : g = s.gen
          · exact ⟨rfl, rfl, hk⟩
          · simp [hk] at h

/-- Leave, answered after another tap took the token, lets nothing go: the later
tap asks for itself. -/
theorem leave_after_a_second_tap :
    ([.tap, .refused 1, .tap, .answer true, .refused 2, .answer false] : List LE).foldl lstep linit =
      ⟨2, [], none, [(1, .dropped), (2, .stayed)]⟩ := by
  decide

end Leave

end WebState.Modals
