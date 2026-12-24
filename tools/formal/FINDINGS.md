# Findings: web frontend state machines (models against dd7ba741f)

## Status after the fix round (2026-09-23)

Every High and Medium item below is fixed. Each fix has a regression test in
`web/tests/` that replays the trace against the real `web/index.js` and fails
on the code before it. The models now describe the fixed code: each fixed
`bug_*` is a `regress_*` theorem, and the safety invariants are proved over
every interleaving of the real `step`.

| # | Fixed in | Regression tests |
|---|---|---|
| 1, 2, 3, 9 | ceda0c0ab, 2a0ab74a2, 5ae072e5d, 7e20ac602 | game-switch, library-races |
| 4, 5 | 82828e847, a4884469b | game-switch |
| 6, 7 | a29fd75a9 | library-races, drive-listing |
| 8, 10, 11 | 2dfade3a9 | sync-queue-races, drive-session |
| 12, 14 | 6d3e1a42b, 5e3b4f8ec | run-pause, link-pause |
| 13, 16 | 5fdef0fc7 | update-flow, sw-install |
| 15 | 18ee44cc5 | game-switch |
| UI pass: Resume vs in-flight load, Tab on home | 263ab540d | game-switch, run-pause |
| UI pass: Sync re-uploading a deleted game, orphans left on Drive | 780ce08b9 | library-races |
| UI pass: account switch publishing Drive-only games | c9ed53745 | drive-session |

**Driven through the real UI.** Headless Chromium ran every serious and
medium item's scenario through the visible UI, with the real wasm core. Drive
ran on two browser profiles against a fake Google that answers like the
Drive v3 and GIS documentation. The pass found and fixed three bugs (the
last three rows).
- The local scenarios (game switch, resume, close, import, reset, update in
  another tab, home-screen keys, clip export, modals, double taps,
  thumbnails, rename, delete, state slots, rewind) all pass.
- Drive scenarios D0-D8 (baseline, rename back, delete during upload,
  account switch mid-sync, signed-out quiet, token expiry, paging and a
  duplicate library, mixed builds with origin/main, game switch) all pass.
- On origin/main, the same scripts fail where this file says they should.

**Low items fixed along the way:**
- Resume and saves: Resume over an unflushed save, and the quota retry.
- Remote pause, link end, link setup error, and a load under the Report or
  Link modal; the netplay wake-lock leak.
- The thumbnail load-gap pixels.
- Found by reading: Drive listing paging, the duplicate `library` file, and a
  delete outranked by its own upload.

**New bugs the models found while modelling the fixed code, now fixed:**
- A rename chain across devices folding one game into another
  (`bug_mergeV1_chain_not_idempotent`).
- A sign-in whose account check failed going on to sync the previous
  account's queues.
- A rename's stale copy of the sync state dropping a save queued while its
  transaction ran.
- A reset undone by a pull landing mid-download.
- A clip export begun during a load running on into the new game.
- A load landing while a rollback session is set up but not yet started.
- A save import lost to the outgoing persist, or reverted by Resume.
- Closing a game dropping a paused core's dirty battery RAM.
- The SIO link path naming its game before its save was in.
- A Drive-only tile's download overriding a later tap.
- Shortcuts on the home screen acting on the hidden game (Tab, F5, F8, F9 and
  Backquote).

**Proved after the fix round:**
- The merge is idempotent on every input, rename markers included
  (`DriveLibrary.merge_idem`).
- No sync crosses a sign-out or an account switch
  (`DriveSession.Session.Safe`), again with no assumption since 6367e296 and
  3bbe0d7f: see the 2026-10-05 re-audit at the end of this file.
- `save:<g>` only ever holds game g's battery
  (`SavePersistence.provenance`).
- The run/pause invariant holds for every event
  (`RunPause.inv_reachable`; flights included since fbdb7975, see below).

**Still open, all low:**
- The Drive spinner with no token and pending work, and one denied popup
  counting as two strikes (`DriveSession`).
- Modals: the nested focus trap, the orphaned suspect-ROM promise, and the
  swallowed rename error (`Modals`).
- The manual-code retry, and a cancelled dial marking the server down
  (`Netplay`).
- Orphan `frame:` records from the batch racing a tombstone delete, and the
  batch overwriting a pulled frame (`Thumbnails`). A delete racing the frame
  chain or a pull is no longer reachable, and a pull racing a rename is
  fixed (bfe5d5c5; see the re-audit at the end).
- ~~A force update's copy into the live cache is not atomic (`ServiceWorker`).~~
  Fixed on branch sw-limits: the commit goes into a cache of its own and a
  pointer moves (see "Three limits" at the end).
- The merge is still non-commutative on a same-millisecond rename tie and
  non-associative on `imp`.
- Two devices uploading the same save at once can leave duplicate save files
  on Drive.
- A set-up rollback session is not ended when 2P link mode starts; this is
  probably unreachable.
- **Fixed 2026-09-25 (c577df15, Matt's call: respect the delete, keep the
  old save restorable for 30 days): a deleted game loaded again got its
  deleted save back.**
  - Trace: device 1 deleted a game and loaded it again. Device 2, not yet
    pulled, uploaded its old save, and device 1 took it.
  - Cause: `mergeLibrary` dropped a tombstone once a newer entry existed.
  - Fix: library entries, tombstones and Drive files carry a generation
    (new on a re-import after a delete; absent = 0, so old libraries merge
    as before). A save from an older generation is never applied. It is
    kept as "a save from before you deleted this game", with Restore (a
    swap, so undoable) in the game's menu and Manage Saves, for 30 days,
    then dropped everywhere. Deleting and re-importing on one device before
    a sync no longer cancels the queued Drive deletes.
  - Model: `DriveLibrary` Layer 3 (`bug_reimport_gets_deleted_save`,
    `regress_reimport_keeps_deleted_save_aside`). Tests:
    `web/tests/deleted-save.test.mjs` (8 tests, all failing on the old
    code) and the two-device UI rig.
  - To do: the anchors of DriveSession, GameLifecycle, Modals,
    SavePersistence and Thumbnails now list functions this change touched.
    Re-model them at the next audit.
  - Kept aside, not lost: a new file an old build (no generation stamp)
    creates for a re-imported game, until that device's service worker
    updates.

## Re-audit at 03f88d6c (2026-10-05): GameLifecycle, RunPause, Modals

The three models follow the code at 03f88d6c (citations at that commit).

- **GameLifecycle.** Now modelled:
  - The paused card is the hero's paused mode. After a close it stays up,
    stale but inert, until the library re-renders.
  - A launch from the home screen can go back into the session at the boot
    (`launchRom`'s `resume`: the session read before `touchRecent`, applied
    in L4 only if taken with the battery just installed).
  - Going home stores the session and the save and dismisses the Resume
    offer. A hidden tab stores the save too.
  - The pull's hand-off lets the game in memory go (no flush, only when its
    live battery is the stored save) and lands Drive's save.
  - Checkpoints store the session every minute of play.

  Every property still holds over every interleaving. New:
  `boot_resume_keeps_battery`, `handoff_drops_only_stored`.
- **Modals.** The clip export's progress panel is a trap owner that closes
  itself when the export ends. Without nesting it returns focus where it was
  (`single_progress_returns`).
  - Found at 03f88d6c, **fixed in fbdb7975** (low): a file failing the ROM
    check, dropped during an export, put its prompt over the panel. After
    Cancel and the export's end, focus was on `<body>`. The drop is now
    refused while a clip records:
    `regress_drop_during_clip_export_loses_focus`; test "a file dropped while a
    clip records is refused (bug_drop_during_clip_export_loses_focus)" in
    `web/tests/run-pause.test.mjs`.
  - Still open, in the known nested-trap class: a sync begun before the
    export reaching its deleted-games prompt over the panel
    (`obs_tomb_over_progress_loses_focus`).
- **RunPause.** The off-screen export: Cancel and a load landing mid-encode
  both restore `paused` once, and the encode's tail does not touch it again
  (`clip_cancel_restores_pause`, `clip_load_mid_encode`,
  `clip_cancel_then_tail`). **Found at 03f88d6c, fixed in fbdb7975 (low-medium):
  a flight's hold was a plain `paused = true`.** `holdForFlight` (resume from
  the hero, or a launch from the home screen, for the 460 ms the picture
  flies) wrote the global that every pausing surface snapshots as the
  player's choice. `releaseFlight` unpaused whenever `body.running` and the
  button was unlit. So:
  - An overlay opened during the flight (Rewind double-tap, Report a Bug,
    Clip that!) recorded the flight's pause. The landing ran the game behind
    it, and closing it froze the game under a Pause icon
    (`bug_overlay_in_flight_runs_behind`, `bug_overlay_in_flight_sticks_paused`).
  - The Link Cable modal opened during the flight did not freeze the game,
    which then ran behind it (`bug_link_modal_in_flight_runs_behind`).
  - Pause / Space / Period during the flight unpaused (Period frame-stepped)
    instead of pausing (`bug_pause_in_flight_lost`).

  The fix: `playerPaused()` reads the pause button while a flight holds the
  game, and `takePlayerPause()` also takes the run state over from the
  flight. Every snapshot and toggle uses them (`openReportModal`,
  `openRewindScrubber`, `openClipScrubber`, `startClipExport`, `togglePause`,
  netplay's `netFrozeGame`), and Period asks `playerPaused()`. The model
  follows the fix. The invariant holds over every reachable state again
  (`inv_reachable`, `pause_tap_flips`), and the traces are
  `regress_overlay_in_flight_runs_behind`,
  `regress_overlay_in_flight_sticks_paused`,
  `regress_link_modal_in_flight_runs_behind`, `regress_pause_in_flight_lost`.

  Tests in `web/tests/run-pause.test.mjs`: "Report a Bug opened mid-flight
  keeps the game frozen, and closing it runs it (bug_overlay_in_flight_runs_behind,
  bug_overlay_in_flight_sticks_paused)", "Pause pressed mid-flight pauses, and
  the landing keeps it (bug_pause_in_flight_lost)", "Period mid-flight pauses
  rather than stepping the held game". The Link Cable case
  (`netplay.js`) has the model's regression only, no browser test.

The rest of this file is the original audit, as found at dd7ba741f.

---

Every item below is a `bug_*` theorem in `WebState/`: a concrete event trace from
the initial state, run through the model and checked by `decide`. Each trace was
then re-read against the JS for browser ordering (IndexedDB issue order, the
`frameStoreChain`, microtask vs task), and model-only orders were dropped. The
items marked *hand-checked* were also re-read by the coordinating session. Where
a file has a `fix`/`stepF` variant, the proposed fix is proved to close the bug
under every interleaving, not just on the one trace.

Functions are in `web/index.js` unless marked. No JS was changed.

## High: saves and library data lost or cross-contaminated

1. **All games share one `rom.sav`, and switching games never clears it.**
   *Hand-checked.* `SavePersistence.bug_switch_writes_other_games_save`,
   `GameLifecycle.bug_stale_sav_inherited`.
   - Trace: play A (it saves), go home, tap B, which has no save on this
     device.
   - Why it happens: `launchRom` writes every ROM as `rom.<ext>`, and
     `restoreSave` returns early when there is no `save:B`. So B boots
     on A's battery RAM, including its RTC trailer.
   - Result: the next 5 s tick writes A's bytes to `save:B` and uploads them to
     Drive. Sibling games (Gold/Silver, Ruby/Sapphire) load each other's save.
   - Fix: `restoreSave` unlinks `rom.sav` when there is no stored save.

2. **The outgoing GB core flushes over the incoming game's save.** *Hand-checked.*
   `SavePersistence.bug_gb_init_flush_replaces_save`.
   - Why it happens: `initFromEmscripten` (src/dingbat_wasm.nim) calls
     `stateGb.cartridge.mbc_save()` after `restoreSave` has written B's save to
     `rom.sav`.
   - When it triggers: A's GB cart RAM is dirty when you switch, for instance
     after any state load while paused.
   - Result: B boots on A's RAM, and the next tick makes that permanent,
     including on Drive.
   - Fix: drop that `mbc_save`, since JS has already persisted A.

3. **A Drive pull that lands during a load gets overwritten by the stale local
   save, and Drive loses the newer copy.**
   `SavePersistence.bug_pull_overwritten_by_stale_flush`,
   `GameLifecycle.bug_pull_mid_load_loses_remote_save`.
   - Why it happens: the pull checks `isRomLoaded` before
     `await driveDownload`, not after it. Meanwhile the boot reads the old
     save, and the first tick writes it back.
   - Result: `flushSyncInner` then uploads that stale save over the other
     device's newer one.
   - Fix: re-check after the download; set `lastSaveSig` in `restoreSave`.

4. **Launching a game during a rollback link session writes the session's
   save into the new game.** `Netplay.bug_launch_during_rollback_corrupts_save`.
   - Why it happens: `loadRom` only tears down `if (netMode)`, and
     `netMode` is false once rollback starts. On disconnect, `rbTeardown` runs
     `persistSave(rbrom, currentOriginalName)`, and by then that name belongs to
     the new game.
   - Fix: `if (netMode || rollbackMode)` at all three guards.

5. **Closing the tab during a rollback session loses that session's saves.**
   `Netplay.bug_pagehide_in_rollback_loses_progress`. It has the same guard as
   #4 and the same fix.

6. **Renaming a game and then renaming it back makes its Drive files flip
   names on every sync, and a save can be lost.**
   `DriveLibrary.bug_rename_undo_oscillates`, `bug_rename_undo_loses_save`,
   `bug_rename_into_retired_name`, root cause `bug_merge_not_idempotent`.
   - Why it happens: rename markers never retire. `renameGame` writes the new
     entry without `imp`, and `imp` is the only thing that spends a
     marker. Renaming another game into a previously vacated name drops that
     game from the library and moves its save onto the wrong ROM.
   - Fix: `list.unshift({ name: newName, ts, imp: ts })`.

7. **A delete, import or rename made during an in-flight sync is undone.**
   `DriveLibrary.bug_delete_during_flush_resurrects` (and `_permanent`),
   `bug_delete_during_pull_resurrects`, `bug_import_during_pull_orphans`,
   `bug_rename_during_pull_orphans`.
   - Why it happens: `syncState.tomb/ren = lib.*` and
     `dbPut("recent", …)` assign a library that was merged before the
     awaits.
   - Result: a "Deleted from all your devices" game comes back, and no
     tombstone remains anywhere. On iOS, closing the file picker fires
     visibilitychange, which syncs mid-import.
   - Fix: re-merge with the current local state in the same synchronous
     segment as the assignment.

## Medium

8. **A second save of a key during that key's own upload never reaches Drive.**
   *Hand-checked.* `DriveSession.bug_redirty_dropped`.
   - Why it happens: `markUpload` is a no-op while the name is queued,
     and the flush filters the name out after the upload.
   - Fix: a `syncRemarked` set that keeps the name queued (proved with
     `fix_no_lost_upload`).
9. **Close during a switch, and double taps.**
   - **Close during a switch:** `GameLifecycle.bug_unload_race_writes_incoming_save`
     (critical when it hits, narrow window). Tapping the card's × while
     another game is loading writes the incoming save into the outgoing key.
   - **Double taps:** `bug_double_tap_boots_wrong_rom`,
     `bug_double_tap_resume_point_of_other_rom` and
     `bug_double_tap_overwrites_resume_point` (the same tile tapped twice
     replaces the real resume point).
   - **Page closed mid-switch:** `bug_pagehide_in_load_gap` and
     `SavePersistence.bug_switch_window_overwrites_save`.
   - Fix set, proved in `stepF`: a `loadGen` token checked after every await;
     name the game in the same segment as `initFromEmscripten`; unload detaches
     synchronously.
10. **A signed-out tab keeps syncing.** `DriveSession.bug_renewal_resurrects_token`,
    `bug_signed_out_tab_keeps_syncing`.
    - Why it happens: a renewal popup armed before "Sign out" grants a token
      afterwards, and nothing checks `connected`. The poll gates on
      `syncActive()`, not `driveLinked()`.
11. **One flush writes across two accounts.** `DriveSession.bug_flush_crosses_accounts`.
    Sign out and in as a different account during the first upload, and the
    old flush writes account 1's library and tombstones into account 2. Fix:
    a session epoch checked after each await.
12. **Space on the home screen unpauses the hidden game.** *Hand-checked.*
    `RunPause.bug_space_on_home_runs_game`. `shortcutKeyHandler` never checks
    `body.running`.
13. **Updating in one tab reloads another tab mid-game.**
    `ServiceWorker.bug_update_in_one_tab_reloads_the_other_midgame`. The
    `controllerchange` handler reloads unconditionally.
14. **Clip export leaves the game running with the Resume icon showing.**
    `RunPause.bug_clip_export_drops_pause`. `startClipExport` sets
    `paused = false`, and nothing restores it.
15. **Reset save is undone by a flush in its gap.** `SavePersistence.bug_reset_undone_by_flush`.
    Fix: detach before deleting.
16. **The service-worker install can cache a mix of two builds.**
    `ServiceWorker.bug_install_across_deploy_mixes_cache`. A deploy (or CDN
    lag) lands between asset fetches.

## Low

- **Resume and saves.** Resume over an unflushed in-game save:
  `SavePersistence.bug_resume_over_unflushed_save`,
  `GameLifecycle.bug_resume_restores_older_battery`. It compares against
  IndexedDB, not the live `rom.sav`. The quota retry re-puts an older save:
  `bug_quota_retry_writes_older_save`.
- **Remote and link pause** (`RunPause`): remote resume under the report modal
  or on home; link end keeps the Resume icon or unpauses on home; a link setup
  error thaws the game under the modal; `loadRom` under the report or Link
  modal. The netplay wake lock can leak (`bug_link_modal_wake_lock_leak`).
  **`index.js`'s own wake lock is proved correct.**
- **Drive lamp and renewal** (`DriveSession`): the spinner turns forever with
  no token and pending work (a gamepad-only player past one hour). One denied
  popup counts as two strikes.
- **Thumbnails** (`Thumbnails`):
  - During a switch, a tab switch files the old core's pixels as `frame:<new>`
    (`bug_switch_files_old_pixels_under_new_name`).
  - A delete racing a store, a pull or the batch leaves an orphan `frame:`
    record, which then blocks renaming to that name.
  - The batch overwrites a frame just pulled from Drive.
  - The menu can revoke a displayed URL.
- **Modals** (`Modals`):
  - A nested modal (the tombstone prompt over Settings) steals the single
    focus trap, so Settings loses Tab containment and focus return.
  - A second suspect-ROM drop orphans the first promise.
  - Escape during "Renaming…" swallows the rename's error.
- **Netplay** (`Netplay`):
  - A manual-code retry closes its own channel.
  - A cancelled dial's `onerror` marks the server down.
- **Service worker:** a force update serves a half-written cache (fixed on
  sw-limits for this design's worker; older workers do it until they update).
- **Merge algebra:** the merge is non-commutative on a same-millisecond
  rename tie and non-associative on `imp` across a delete (both very low).

## Found by reading, not modelled

- `driveListAll` reads one page of 1000 files and ignores
  `nextPageToken`. *Hand-checked.* A large library (up to about 22 Drive files
  per game) can miss the `library` file, and then `writeDriveLibrary` creates a
  second one.
- Two devices syncing for the first time can each create a `library` file.
- `markDelete` during an in-flight upload of the same key: the delete is then
  "outranked" and dropped.

## What is proved to hold

Each file lists its theorems. The headline ones:

- **Thumbnails:** a tile never shows another game's picture; stale fetches
  paint nothing; object URLs are revoked at most once and never while on
  screen; nothing leaks.
- **Drive:** at most one sync job runs at a time; a failed upload stays queued;
  popup renewals never outnumber user gestures, and every broker renewal is
  paid for by an armDriveRenewOnGesture call no renewal makes (so the old offline microtask
  loop cannot recur); the lamp is not spinning when the queue is quiet.
  Tombstones are never invented, and the Drive lost-update race only delays a
  tombstone, never loses it. `renameGame`'s key move is atomic. The merge is
  commutative, idempotent and associative without rename markers.
- **Run/pause:** the wake lock is held iff running and visible, and a late
  grant is released.
- **Netplay:** at most one live signaling socket; the redial ladder is bounded
  and never faster than 1 s; every channel that loses the race is closed.
- **Service worker:** it never reloads without a click and shows the prompt at
  most once per page.
- **Modals:** the tombstone prompt settles exactly once on every exit path.

## Picking a game up on another device (2026-10-01, `WebState/Handoff`)

Models the hand-off added in 43b30d1c (main 11025707): the session as a
Drive file, the flush's hold-back of a session another device wrote unseen,
the pull's hand-off of the game held in memory (taken at home when fully
sent, else offered as Switch), `switchToHandoff`, and what the home screen
shows. Two devices, one game, one Drive. Every await that matters is an
event boundary, and a Sync tapped while a job runs queues behind it.

**Proved** (the file's header lists every theorem):
- Matt's fourteen steps, for all four ways device 2 opens (never opened,
  reopened, tab open on the library, tab paused on an older moment), saving
  in game or not: device 2 shows and resumes device 1's moment on device
  1's save, then device 1 shows and resumes device 2's. This also holds on
  11025707: the story itself has no race.
- Over every state:
  - A tap never rolls the save back (a session is resumed only where it was
    taken with the stored save).
  - Drive's session changes only when an upload lands. An upload starts only
    from a read whose listing showed nothing this device had not seen (or
    Switch waived it).
  - A pull lets the game in memory go only at home, unmoved, with nothing
    waiting to go up (fixed code), and then always does, landing every file
    as downloaded.
  - A pull that lands a file redraws the closed hero from what is stored.
- Convergence over 686 histories (three moves, alternating devices, out of:
  sync stopped mid-pull, play, play and save, Close, Sync, page killed and
  reopened, Switch): syncing each device in turn, both resume the same
  moment on the same save as Drive's copy, each hero showing where a tap
  goes.

**Found and fixed.** Each trace is a `bug_*` theorem on 11025707 and
a `regress_*` theorem on the fixed code, and each has a test in
`web/tests/handoff.test.mjs` that fails on 11025707:

| # | Severity | What happened | Fix |
|---|---|---|---|
| H1 | Medium | **Switch tapped while this device's own session was uploading.** The offer schedules that upload 2 s later and a GBA session is ~500 KB, so a tap a few seconds in lands mid-upload. The upload's completion took the key off the queue, so the chosen copy never went up. Drive kept the moment the player had turned down, the other device picked *that* up, and the two diverged until a later Sync. | `switchToHandoff` marks what it re-queues as saved again (`syncRemarked`). |
| H2 | Medium | **Close tapped while a Sync downloaded the other device's session.** The pull went on as if the game were still held: it offered Switch (a no-op by then) and marked the session seen, so the files pass skipped it. The closed device resumed its own older moment until the other device uploaded again. No conflict needed: one player, paused on device 1, played on device 2, came back, tapped Sync then Close. | The hand-off section acts only on a game still held by the player's leave (`stillHeld`); a game closed meanwhile is left to the files pass. |
| H3 | Low | **Resume tapped during `heldGameIsSent`'s read** (an IndexedDB get, a few ms). The pull had decided "at home" before it, and unloaded the game the player had just gone back into. | `heldGameIsSent` asks after its read; the caller checks `running` and `loadGen` in the run that takes the hand-off. |

**Open, by design** (two devices made progress without syncing in between;
proved as traces so the behaviour is stated, not implied):
- `edge_concurrent_play_held_wins`: the device that syncs last while holding
  the game wins; the other's in-game save is gone everywhere.
- `edge_closed_copy_yields`: a save made just before the page was killed
  (queued, unsent) is overwritten by the boot pull when the other device
  saved and synced meanwhile.
- `edge_listing_race`: Drive has no compare-and-swap, so a flush can write
  over a session uploaded after its listing (both devices flushing within
  the same second).

Keeping the overwritten save aside (the 30-day `oldsave:` mechanism) would
make all three recoverable.

**Found by reading, fixed (2026-10-01):** a session file on Drive written
for an older generation of the game (a delete and re-import racing another
device's upload) was never marked seen. The flush held this device's
session back on every pass and the lamp stayed on "Syncing…". The hold-back
now applies only when `fileGen(r0) >= gen`; regression test "a session from
a deleted generation of the game does not hold this one back" in
web/tests/handoff.test.mjs. The model has no generations, so this one is
guarded by the test alone.

**Parallel sync (2026-10-01), re-checked against the model, not re-modelled:**
the flush now sends up to `SYNC_PARALLEL` keys at once (`runPool`) and the
pull starts its downloads ahead (`downloadAhead`), still checking and
writing each file in listing order.
- No new states: each key's flush segment touches only that key's queue
  entry, `sigs`, `rmt` and delete stamp, and the model already lets any
  event fall between a key's read, its upload and its landing. A prefetched
  download is read nearer its listing, which the abstraction ("a pull reads
  a file's bytes at the listing") already assumes.
- Two unit tests that pinned one-at-a-time order now check the end state: a
  key saved again or deleted while the flush sends others is on Drive with
  its newest bytes, or off it, after the next flush.
- The library is no longer written when the merge leaves its text unchanged
  (`libraryUnchanged`); `DriveLibrary`'s anchors were stale before this.
- Both Drive models were re-modelled against the parallel code on 2026-10-05
  (below).

**Abstractions:** listed in the file's header. Bytes are opaque (compression
is invisible here), one game, both devices hold its ROM, loads are atomic.

## Re-audit at 03f88d6c (2026-10-05): SavePersistence, ServiceWorker, Netplay

The three models follow 03f88d6c again; SavePersistence follows the fix of its three new findings, 87eea59f (line numbers at that commit).

- **SavePersistence** now models the checkpoints (`takeCheckpoint`,
  `storeCheckpoint` and its guard, `addCheckpoint`'s epoch re-check, the
  moments sheet's forced resume), the hero's Resume that boots straight into
  the session (`loadRom`'s `opts.resume`), the session epochs, quota
  evictions that free checkpoints before ROMs, the Saves panel's Reset as its
  own path, and the Drive pull's delete-queue check.
  - Still holding over every interleaving: `provenance`,
    `resume_only_on_sig_match` (the boot-time resume included) and
    `persist_marks_upload`.
  - `open_pull_resurrects_reset_save` was already fixed by 6dd57564 (the
    pull checks the delete queue); it is now
    `regress_pull_resurrects_reset_save`.
  - New on the fixed code, for every reachable state: the stored session is
    the newest snapshot ever stored for its game and was taken since the
    session was last deleted (`session_newest_and_current`, which C2 broke).
  - New, for every state: a quota retry writes only if nothing took a later
    number for the save (`retry_gives_way`, with `persistCall_seq_mono` and
    the `*_takes_number` lemmas; C1).
  - New, for every state: a pull skips a save whose delete is queued, both
    Resets queue it as they wipe, and the queue is not sent mid-pull
    (`pull_respects_queue`, `reset_queues_at_once`, `flush_waits_for_pulls`;
    C3).
  - `NoResurrect` is not claimed for every state. The model stamps a pull's
    bytes when it starts, so a pull begun after a Drive flush sent a
    Delete's queued delete looks like a resurrection when it lands, where in
    the JS it is another device's newer save.
- **ServiceWorker** adds the update a save state from a newer build asks for
  (`updateForNewerState`: `applyUpdate` with the game loaded and no
  confirm). `no_forced_midgame` and `no_reload_without_a_click` still hold,
  with that load counted as the player's ask; another tab's game is still
  never reloaded (`newer_state_update_reloads_only_its_tab`). The new
  `ASSETS` (clipmux.js, flap.png, ckptworker.js) change nothing modelled.
- **Netplay**: citations only. `loadRom`'s resume runs in the solo commit,
  after any session has ended, and keeps the solo core on its own game.

**New, all Low (narrow windows), all fixed in 87eea59f.** Each was reproduced against the real `web/index.js` (C1's Import variant from the model only), and each `bug_*` below is now a `regress_*` theorem whose trace ends safely:

| # | What happened | Trace (now `regress_*`) | Fix (87eea59f) | Tests |
|---|---|---|---|---|
| C1 | **A quota retry after a checkpoint eviction puts the old save back.** `dbPutRoomy` frees other games' checkpoints first and retries at once, but asked `superseded()` only `if (freed && …)`, and `freed` counts ROMs. A newer persist, a Reset, a Delete or an Import landing while the checkpoints are deleted is overwritten. After Reset or Import the reboot boots on the old save; after Delete the deleted save is back and queued for Drive. | `SavePersistence.bug_ckpt_evict_retry_writes_older_save`, `bug_ckpt_evict_retry_undoes_reset`, `bug_ckpt_evict_retry_resurrects_deleted_save`, `bug_ckpt_evict_retry_over_import` | `retried`, set in the `catch` before either eviction, replaces `freed` in the `superseded()` check. | web/tests/ckpt-evict.test.mjs |
| C2 | **A checkpoint's session lands over a newer one, or after a Reset.** `storeCheckpoint` checked `sessionSnapTs`/the epoch, then (battery not yet stored) `await persistSave`, then put the session without checking again. A session stored by Main Menu, a hide, a close or a switch in that await is replaced by the older moment. A Reset or Delete gets the pre-reset session back (carrying the wiped battery's signature; `addCheckpoint` re-checks, so the moment itself stays out). | `bug_ckpt_store_over_newer_session`, `bug_ckpt_store_undoes_session_reset` | `stale()` (ts, epoch, `sessionHeldFor`) checked at entry and again right after `await persistSave`. | web/tests/ckpt-store.test.mjs |
| C3 | **The Saves panel's Reset is undone by a pull landing in it.** `resetCurrentSaveFile` detaches and deletes, but queued its Drive deletes (`markDelete`) only after its awaits. A pull that started downloading the save before the game was tapped passes all three of its checks (not loaded, not loading, not queued), writes it back, and the reboot boots on it. `resetGameAction` queues first and is safe (`reset_game_action_holds_off_pull`). | `bug_file_reset_undone_by_pull` | The three `markDelete`s run right after `retireSavePuts`, before the first await. | web/tests/reset-pull.test.mjs |

## Re-audit at 03f88d6c (2026-10-05): `Handoff` and `Thumbnails`

**Handoff.** The crash checkpoints (6ee01e88..096edd3e) made a second writer
of the session. While a game runs, every 60 s of play `takeCheckpoint`
copies the moment and `storeCheckpoint` writes it from the worker's
callback. It gave way only to a newer snapshot or a delete (`sessionSnapTs`,
the session epoch), asked once, before its `await persistSave`.

The model now has the checkpoint segment by segment, `sessionUnsent`, the
`ckptInFlight` gate in `persistAutoState`, the `playing` mark and
`noteCrashedRuns`' re-queue at boot. Every earlier theorem still holds on
the code at 03f88d6c (`Code.audited`), including both convergence checks
over the first audit's moves. Two new counterexamples, both now fixed; the
model follows the fixed code (`Code.fixed`, bfe5d5c5), where every theorem
holds and each trace is a `regress_*`:

| # | Severity | What happened | Fix | Fixed in, test |
|---|---|---|---|---|
| H4 | Medium | **Switch tapped while a checkpoint packs** (`bug_checkpoint_after_switch`). `takeHandoff` moved neither `sessionSnapTs` nor the epoch, so the checkpoint, still "the newest", landed after the hand-off and wrote the turned-down moment over the chosen session. Switch's own re-send (the key queued again, its `sigs` forgotten) then sent it to Drive. Both devices resume the moment the player turned down. Needs the tap within the pack (tens to hundreds of ms after a checkpoint, once per minute of play). | `takeHandoff` moves the session epoch (`sessionEpochs.set(game, sessionEpoch(game) + 1)`, as `deleteKeys` does) before its first await; with H5's re-check, which catches a checkpoint already past its first check. | bfe5d5c5; web/tests/handoff-ckpt.test.mjs |
| H5 | Low | **Main Menu (or a hide, or Close) while a checkpoint awaits `persistSave`** (`bug_checkpoint_over_main_menu`). The checkpoint asked before that await and wrote its older moment over the snapshot just taken. The game, unmoved, never takes the newer one again, so that moment goes to Drive, the other device and the next Resume. The lost play is what ran between the checkpoint and the tap (well under a second), and only when the game had saved in game within about a second before the checkpoint. | `storeCheckpoint` asks again (`sessionSnapTs`, epoch, `sessionHeldFor`) after `await persistSave`, right before its session put. | 87eea59f; web/tests/ckpt-store.test.mjs |

In the fixed code the two traces end safely (`regress_checkpoint_after_switch`,
`regress_checkpoint_over_main_menu`), Matt's fourteen steps and the 686
histories still hold, and with a checkpoint move added to the convergence
check (1024 histories) it converges (`converges_ckpt_*`) where 03f88d6c did
not (`audited_diverges_with_checkpoints`). Each test fails with its fix
reverted.

**Thumbnails.** Re-modelled from its stamp (43e81209). Since 43b30d1c the
hide stores only a changed screen, now its own event; `deleteGameEverywhere`
queues its Drive deletes before its wipe and the pull skips a file whose
delete is queued (6dd57564, which the model had not followed).
- No longer reachable, now `regress_*`: a delete racing the frame chain
  (Delete starts from home, where the game is paused on the screen Main Menu
  stored, so a hide during the unload stores nothing), and a delete racing a
  pull's frame download.
- Still open: the batch racing a pull's tombstone delete
  (`bug_thumbs_resurrects_frame`), the batch overwriting a pulled frame,
  the menu revoking a displayed URL.
- New, low, fixed in bfe5d5c5: **a pull racing a rename**
  (`bug_pull_after_rename_orphans_frame`, now
  `regress_pull_after_rename_orphans_frame`). The pull's write segment asked
  about the delete queue and the game in memory, not a rename. A frame
  (or a save, or a session) downloading while its game was renamed landed
  under the old name: an orphan that made a later rename to that name fail.
  renameGame now puts the old name in `renamedAway` right after its
  collision checks (out again on rollback, a rename back into it, or a fresh
  import), and the pull's write segment skips a game in it.
  web/tests/rename-pull.test.mjs replays it for a frame and a save; both
  fail with the check reverted.

## Re-audit of the Drive models (2026-10-05, 03f88d6c, `WebState/DriveLibrary`, `WebState/DriveSession`)

Both models follow the code at 03f88d6c again: the token broker (92c9e49c,
6961bab6, b7ddc0be), the parallel flush and prefetching pull (da1d7c55),
driveFetch's 429/5xx retries (fdc02cf1), the unchanged library left unwritten
(`libraryUnchanged`), `runFullSync` saving the game in memory first, and the
Drive-only tile download (`fetchTileGame`). Every earlier theorem still
holds, re-proved over the new events, except the cross-account guarantee,
which at 03f88d6c had an assumption and two counterexamples. (D1-D3 below are all fixed since.)

**DriveLibrary.** New: `seen` (the library a sync read) and the `flushKeep` /
`pullKeep` paths that skip the write.
- A skip never changes Drive and, when Drive still holds what was read, is
  the write (`keep_leaves_drive`, `keep_eq_write`).
- In `race_delays_tomb`'s lost update, a flush whose merge added nothing now
  leaves the other device's tombstone in place (`keep_spares_newer_write`).
- The parallel upload pass, the ROM skip and the download prefetch change no
  library behaviour (header).

**DriveSession.** The `Session` model now has the refresh token, the broker's
shared refresh, the consent screen (as a renewal's upgrade, a sign-in, and
driveFetch's 401 re-grant), armDriveRenewOnGesture's broker path and
armDriveRenewListener, and the retries. Proved:
- A signed-out tab sends nothing, now with no assumption
  (`send_only_signed_in`).
- Popup renewals never outnumber gestures. Every broker renewal is paid for
  by an armDriveRenewOnGesture call that no renewal, refresh or grant makes
  (`silent_le_arms`, `renewal_never_arms`).
- One GIS request and one refresh, no orphaned waiter.
- `no_cross_account` and `active_is_own_account` hold in every reachable
  state where no grant a sign-in did not ask for was adopted for another
  account (the ghost `stray`).

Both ways such a grant could be adopted were reachable:

| # | Severity | Finding | Fix |
|---|---|---|---|
| D1 | Medium (real, needs the person to pick another account); **fixed in 6367e296** | **A consent re-grant can bring another account's token into the running session** (`bug_consent_regrant_crosses_accounts`, `bug_consent_renewal_crosses_accounts`). On a popup-flow device (no refresh token), once the broker answers, an upload's 401 with activation, or the first tap (the upgrade), opens Google's consent screen through `driveRegrantPopup` -> `driveCodeGrant`, hinted with the loaded account. If the person grants another account (the hinted one is not signed in to Google in this browser and they sign in with another), `driveCodeGrant` checked only that the session was the one that asked, and adopted that account's token and refresh token. The running flush replays and writes on with it. On driveFetch's path nothing ever calls gdriveFetchEmail, so the loaded account's queues, tombstones and library keep syncing into the other account's Drive, and renewals keep refreshing the other grant. | In `driveCodeGrant`, for a re-grant (`connect` false), learn the granted account (tokeninfo on `j.access_token`) before adopting anything, re-check the session after that await, and refuse (no token, no refresh token stored) when its `sub` is not `syncState.acct`. |
| D2 | Very low; **fixed in 6367e296** | **A broker refresh started during a sign-in that is then refused adopts that sign-in's account** (`bug_refresh_of_refused_signin`). Two sign-ins at once: the first finishes as account 1; the second's grant, account 2, lands and stores its refresh token. A refresh starts in that session (a Drive-only tile's ensureDriveSignedIn). The second sign-in's tokeninfo then fails and it is refused without a new session, so the refresh lands as current: account 2's token is adopted with account 1 loaded and nothing identifying. | `driveSession++` in gdriveConnect's refusal branch, so anything that started during the refused sign-in is stale when it answers. |
| D3 | Very low; **fixed in 3bbe0d7f** | **A broker sign-in can keep a refresh token for an account other than the one it confirms** (`bug_refresh_token_outlives_its_account`, found modelling the fix). Two sign-ins at once: the token flow's finishes as account 1; the broker's grant, account 2, lands with its refresh token. In that window a flush from before the sign-out gets 401, the forced refresh fails (broker down) and, with activation, the token flow re-grants account 1 in the current session. The broker sign-in's tokeninfo then confirms the token the tab holds now (account 1's), so it completes as account 1 keeping account 2's refresh token (gdriveConnect clears `syncState.refresh` only on the token flow or on refusal). Every later broker renewal adopts account 2's token with account 1 loaded, and the next sync crosses. | Tie the refresh token to the account it was granted for: in gdriveConnect's broker path, keep `syncState.refresh` only if the token tokeninfo confirmed is the one `driveCodeGrant` adopted (else null it); or store the grant's `sub` beside the refresh token and have `driveRefreshSilently` use it only when it equals `syncState.acct`. |

**After 6367e296** (`DriveSession` follows it):
- D1 is `regress_consent_regrant_refused` and
  `regress_consent_renewal_refused` (+ `consent_regrant_same_account`: the
  upgrade for the linked account is still adopted). D2 is
  `regress_refresh_of_refused_signin`.
- `codeAccept_stray_same` proves a consent re-grant can no longer be stray.
- Regression tests in web/tests/drive-session.test.mjs ("a consent re-grant
  that comes back as another account is refused...", "a consent re-grant for
  the linked account is adopted...") fail on the code before 6367e296 and
  pass on it.

**After 3bbe0d7f** (`DriveSession` follows it): D3 is
`regress_refresh_token_outlives_its_account`.
- A refresh token is sent only when granted for the loaded account
  (`usable`), and an account change always takes a new session, so a current
  refresh answer is for the loaded account. `NoStray` / `never_stray` prove
  no stray grant is ever adopted, and `no_cross_account` /
  `active_is_own_account` hold again with no assumption.
- That proof does not use D2's new session (a refused sign-in's refresh
  token is another account's, or the loaded one's own), so since 3bbe0d7f
  the D2 line is defence in depth.
- Tests (drive-session):
  - "a broker sign-in confirmed as another account keeps no refresh token
    for the first" and "a refresh token granted for another account than the
    loaded one is never used" fail with 3bbe0d7f reverted.
  - "a broker refresh started during a sign-in that is then refused lands in
    a session that is over" (the second sign-in being account 1 again) fails
    with only D2's `driveSession++` reverted.
  - "...does not adopt that account" (the second sign-in account 2) fails
    only with both D2 and 3bbe0d7f reverted.
- Left as it was:
  - A refresh token stored before 3bbe0d7f has no `refreshAcct` and is
    trusted, so a device that hit D3 earlier keeps that token until it signs
    out.
  - `driveWantsUpgrade` asks `!syncState.refresh`, not
    `driveRefreshUsable()`, so a device holding an unusable refresh token is
    never offered the consent screen again and renews by popup. Reachable
    only where no account is recorded (an old build's device): a sign-in
    drops a mismatched token, and a re-grant for another or an unknown
    account is refused. Closed by 0865de24 (next section).

Still open from before: `bug_spinner_without_work` /
`bug_spinner_after_renewal` (now only without a refresh token or with the
broker down) and `bug_one_popup_two_strikes` (popup flow only).

## Caught up to 5ea4d552 (2026-10-05): GameLifecycle, Modals, Netplay, DriveSession, DriveLibrary

Each model now cites web/index.js (and web/netplay.js, src/dingbat_wasm.nim)
at 5ea4d552.

- **Re-checked, no change** (citations only; no state, event or step
  changed, every property holds as before): **GameLifecycle** (from
  03f88d6c), **Modals** (from fbdb7975), **Netplay** (from 03f88d6c). The
  fixes in between only drop a write or an `openFile`, or touch state these
  models do not have:
  - `dbPutRoomy`'s retry check (87eea59f): quota errors.
  - The drop refused while a clip records (fbdb7975): clips.
  - The pull's `renamedAway` skip and `renameGame`'s bookkeeping (bfe5d5c5):
    renames.
  - `storeCheckpoint`'s second `stale()` check and `takeHandoff`'s epoch
    bump (87eea59f, bfe5d5c5): the session epoch.
  - `openNetConnect`'s `netFrozeGame = !!currentRomName &&
    !takePlayerPause()`: pause state, which RunPause has.
- **DriveSession** (from 3bbe0d7f). `wantsUpgrade` follows 0865de24: a linked
  device whose refresh token it may not use is offered the consent screen
  (`upgrade_offered_unusable_refresh`), which closes the `driveWantsUpgrade`
  item above. 5ea4d552 trusts a refresh token on a device with no account
  recorded (`!syncState.acct`). The model's `acct` is always an account, so
  `usable` is unchanged and `no_cross_account`, `active_is_own_account` and
  `never_stray` still hold with no assumption. Outside the model, as before:
  a device with no account recorded adopts a re-grant for whichever account
  it is (the re-grant check tests only a known `acct`), so it has no loaded account to
  cross from.
- **DriveLibrary** (from 03f88d6c). New: the pull's save writes (`pullScan`,
  `pullSave`) and `renamedAway` (field `away`). `pullSave_skips_away`; the
  save form of Thumbnails' rename race is now
  `regress_pull_after_rename_orphans_save` (the pre-fix write orphans the
  save and refuses the rename back; the fixed one does neither). One new
  counterexample, **fixed in be44ad4c** (DriveLibrary and Thumbnails follow
  be44ad4c, their citations at that commit):

| # | Severity | Finding | Fix |
|---|---|---|---|
| L1 | Low-medium (needs a name reused within one page session; loses another device's save) | **A name renamed away stays skipped after a game comes back under it** (`bug_remote_rename_into_away_name_skips_saves`, `bug_download_into_away_name_skips_saves`, `bug_away_not_vacant`). `renamedAway` was cleared only by `renameGame` into the name and by a fresh import (`bumpRecentIndex`'s `fresh`). Two other paths land a game under a name: another device's rename into it, applied by the pull (`applyRemoteRename`), and a Drive-only tile's download (`downloadGame`, `bumpRecentIndex(game, { gen })`, not fresh). Trace: device 0 renames A to B; device 1 renames X into the freed A (or imports another game as A, which device 0 then downloads). A is still in device 0's `renamedAway`, so every pull for the rest of the session skips that game's save, session and picture (the skip records no `rmt`). Device 0 never gets device 1's save. A play on device 0 starts from its own save (none, or older), and its flush, blind for saves, puts it over device 1's on Drive. A reload clears the set. | **Fixed in be44ad4c:** the name is claimed wherever a game lands under it. `applyRemoteRename` releases its target as it starts and `bumpRecentIndex` releases its name on every call (every caller's game is under that name by then). The traces are `regress_remote_rename_into_away_name_skips_saves`, `regress_download_into_away_name_skips_saves`, `regress_away_not_vacant`. Proved for every reachable state: no name renamed away from holds a record here (`away_vacant`), so every save a pull lists for a game held here is written unless its delete is queued (`pullSave_writes_held`). Thumbnails needs no change (a name enters its library only by an import or as a rename's target, both already released). Tests in web/tests/rename-pull.test.mjs, "a name another device's rename brings back is written by the pull again" and "a Drive-only game downloaded under a name renamed away from is written by the pull again": both fail on 5ea4d552, and each fails with only its own half of be44ad4c reverted. |

## Two players on one code (2026-10-05, 29172ad4, `WebState/LinkPairing`)

Matt: linking with friends "fails on the first try consistently, but we can
connect the second or third time". `Netplay` folds the server into "a reply
arrives". `LinkPairing` models both browsers, the signaling server and the
network between them (FIFO sockets, sockets that die without the server
hearing, iOS suspending a page, the timers).

Four traces from a fresh start with an open peer-to-peer path each fail the
first pairing on both sides and leave a retry, with both players now in the
foreground, to succeed. Which of them bit is not known (the device log's
`netplay:` lines would say). The first needs no fault at all. The next two
need only a player who switches apps (to text the code) while waiting.

| # | Severity | Finding | Fix |
|---|---|---|---|
| P1 | High (no fault needed; depends on the geometry of the three paths) | **The friend's channel opening first fails ours** (`bug_linked_close_fails_both`). When a DataChannel opens, that side closes its signaling socket; the server tells the other `peer-closed`, and `onSigMessage` failed "The other side left" unless `rtcConnected`. The creator's channel opens about half a round trip before the answerer's. So whenever the path through the server is shorter than the direct one, the guest fails and closes its pc, and the host's freshly open channel drops: "Connection lost during setup". | With the friend's description in hand (`sdpIn`), `peer-closed` is ignored and the channel (or the deadline) decides. `regress_linked_close` (with either server); test "a friend whose channel opened first and left the server doesn't fail ours". |
| P2 | High (a phone that suspends the page while waiting) | **Paired with its own ghost** (`bug_paired_with_own_ghost`). A waits; iOS suspends the page and the socket dies without the server hearing (the reaper takes 90 s). Back in the foreground A's `onclose` redials, and the server pairs the new socket as guest of A's own dead seat. A waits 20 s for an offer from itself and blames a strict NAT, while B is told "that code is already in use". | The rendezvous carries a per-page id (`NET_PAGE_ID`). Both servers drop a seat held by the same id (`evict`) and seat the arrival, telling a friend paired with the stale socket `peer-closed`. server.js now funnels every close through `leave`, which ignores a socket that no longer holds a seat. `regress_paired_with_own_ghost`; proved: the fixed server never says "in use" to two players (`no_in_use`) nor seats one page twice (`seats_distinct`). The client half alone recovers when B arrives after A's deadline (`regress_own_ghost_client_only`) but not during it (`client_only_ghost_still_in_use`): **deploy the server.** Tests in web/signaling/server.test.mjs (Node and Nim), which fail on the old server. |
| P3 | High (same trigger, socket survives) | **A frozen host fails both** (`bug_frozen_host_fails_both`). A waits, the page is suspended with the socket alive; B pairs and waits for an offer A cannot make; B's 20 s deadline says "strict NAT"; A wakes to `paired` then `peer-closed`: "The other side left". | `rtcGaveUp`: a deadline (or ICE `failed`) with no description from the friend sends us back to waiting on the code (`sigRewait`: close pc and socket, rendezvous again, one redial-ladder step); `peer-closed` with no description does the same. The NAT verdict needs two pairings in a row that exchanged descriptions and still never opened (`nat_after_two_strikes`). `regress_frozen_host`; tests "a friend gone before the descriptions crossed sends us back to waiting", "a friend who never answers sends us back to waiting at 20 s", "two pairings that exchanged descriptions and never opened are the NAT verdict". |
| P4 | Medium (a slow first dial) | **The fallback strands the friend** (`bug_fallback_after_pairing_fails_friend`). The 2 s "server didn't respond" timer was armed at the click and so covered DNS + TCP + TLS + upgrade + reply. When it fired after the rendezvous reached the server, B left for the manual exchange and A failed "The other side left". | A goes back to waiting instead (`regress_fallback_after_pairing`). The fallback now gives the dial 4 s (the probe's verdict) and the reply 2 s from the socket opening, which the model cannot see (its timers fire whenever armed). |

Also proved for the fixed client: it never shows "The other side left"
(`no_peer_left`). Not proved: that a link which opened only drops on a
Cancel (it needs pc and message-ordering invariants the model does not carry
yet), and liveness in general (the `regress_*` traces show recovery for each
counterexample, not for every run).

`Netplay` follows the fixed code too: the pairing deadline's verdict is a
free Bool there (NAT verdict or `rewait`), a `peer-closed` before any
description is `peerLeft`, and a failed reconnect dial lands in the ladder,
not `netFail`. Its socket, timer, ladder (`redial_bounded`: the rewait dial
counts as a ladder step), channel-race and save theorems all still hold;
`rewait_on_deadline`, `rewait_on_peer_left`, `rewait_dial_failure_redials`
and `nat_verdict_fails` witness the new paths.

Real browsers: web/e2e/link-pairing.e2e.mjs (two Chromium contexts, real
WebRTC, server.js) links two players, and links them again with no press
after a first pairing that can never open; the second case fails on
29172ad4. It is not in CI's e2e shards, which run WebKit only, and WebKit
never pairs two of its own contexts (it filters host candidates).

## Resuming a dropped link (2026-10-19, d22e0527, `WebState/LinkResume`, `WebState/LinkRedial`)

Matt: "Verify this formally with Lean. This behavior is complicated and even
the happy case has design tradeoffs that might confuse users." Two models:
- `LinkResume` is the data plane: inputs, RESUME, pause, BYE, the give-up
  clock, what each screen shows. Any redial failure is one `restart` event.
- `LinkRedial` is the control plane: the retry-code rendezvous on the
  server, sockets, the pairing/answer/re-rendezvous timers, suspension.

Both have a `Cfg` for the prototype (fd7b0432) where the review changed
things, and reproduce the review's bugs there (`bug_dead_end`,
`bug_linked_close`, `bug_early_resume_lost`), which is some evidence the
models can see what matters.

**Proved** (every reachable state):
- `inputs_exact`: an input a side reads is exactly the next frame it needs,
  never past it, never one it has, through any drops, channel deaths,
  restarts, early messages and one-sided resumes. With deterministic cores,
  this is why the games stay byte-identical after a resume.
- `log_covers_gap`: the friend's gap at a RESUME is at most 2 × the 12-frame
  window = 24 inputs, so the 128-entry log always covers it ("Couldn't resume
  the link" is unreachable).
- `no_dead_end` (`LinkRedial`): a redialing side always has an armed timer
  or a live server socket; nothing ever waits on the 180 s give-up alone.
- `resume_agrees` (with the fix below): once both are live on one channel,
  with no Pause press or background change since, they agree on pause.
- `bye_reason_heard` (R8): a side ending on its friend's BYE shows "Peer
  disconnected" exactly when the friend left, "Couldn't reconnect" when the
  friend's session failed. `relaunch_heard_next` (R9): a killed side's
  goodbye, posted when it starts again, ends the friend's next attempt.
- `presses_agree` (R7, numbered presses): whenever both are live on one
  working channel with no pause press on its way either way, they agree on
  pause, whatever presses crossed before, on a live link or across any
  number of resumes. At every moment the two will hold the same winning
  press once they have read what is in flight (`SCore.conv`).
- `quit_heard` (R6): a side that ended (anything but killed) while its friend
  is still redialing has always left a goodbye note on the retry code;
  `quit_heard_next`: with the server keeping notes, the friend's next attempt
  is answered with it. `heard_only_after_end` (`LinkRedial`): a goodbye only
  ever reaches a side whose friend has ended.

| # | Severity | Finding | Fix |
|---|---|---|---|
| R1 | Medium (a drop while the iPhone is in the background, or a Pause press in the round trip after a channel opens) | **Pause swaps across a resume** (`bug_resume_pause_swap_ios`, `bug_resume_pause_swap_web`). Each side answered the friend's RESUME by sending its own pause state, and the friend applied it, so two answers that differ cross and swap. On the iPhone path, its background pause is lost with the connection. The app, which won't unpause in the background, says paused; the browser says running. They swap: the browser ends paused, the app running (in the background, and still after it returns). One sees the pause screen, the other a stall, until someone presses Pause twice. | Both sides keep the flags their RESUME carried and set pause and 2x from the two RESUMEs (`rbResumeState` / `NetLink.resumeState`, Lean `finalPause`), sending nothing more. Running wins, except that a side paused and away (hidden tab, app in the background) keeps both paused; slow wins for 2x. A pause change after a side's own RESUME went out (a press, the app going to or coming back from the background) is newer than that decision: it holds and is relayed as an ordinary press (`bug_bg_after_open_ios` → `regress_bg_after_open_ios`: on d22e0527 an app backgrounded in that window ended unpaused in the background). `regress_resume_pause_swap_*`, `resume_agrees`; web/tests/link-resume-pause.test.mjs (6 of its 10 fail on d22e0527); ios/e2e/link-resume.mjs "the app paused in the background across a drop". Builds without the fix still converge with ones with it: only the old side answers, after its RESUME, and the new side takes its answer. |
| R3 | Medium (paused together, or stalled, for 3 minutes, then a network blip) | **A long quiet link reads as given up** (`bug_long_quiet_then_drop_ends`). `rbBeginResume` ends at once when the friend has been silent longer than its 180 s give-up, but nothing crosses a link while both are paused. A drop after a 3-minute pause (the trade lobby, a snack) ended both sessions with no redial. | A keepalive: `RB_PING` (15) every 20 s while started and not redialing, on both platforms; older builds ignore the kind. `regress_long_quiet_keepalive`; unit test "a ping keeps the friend's silence clock fresh". |
| R4 | Low (a close or BYE arriving in a few milliseconds) | **The friend's close during our own Disconnect redialed** (found by the review, not the model: `finish` is atomic there). `netShutdown` puts `net` back for `await rbTeardown()` with the channel still open. Its `onclose` (or a BYE) then ran `rbDropped`: a rendezvous socket on the retry code nothing closed, and "Reconnecting…" over a game that had just left the link. iOS clears its session first. | The ending session is marked (`s.ending`); `rbDropped` and `rbMessage` ignore it. Unit test "the friend's close during our own Disconnect's teardown doesn't redial" (fails on d22e0527). |
| R5 | Hardening | The first channel's `onmessage` (`wireChannel`) had no `net.dc === dc` guard; it relied on browsers dropping messages after `close()`. | Guarded. |
| R6 | Medium (the moment people give up: Disconnect, or closing the tab, while "Reconnecting…") | **Disconnect while redialing wasn't heard** (`bug_quit_while_redialing_unheard`, `bug_quit_unheard`; trade-off 1 below, before 2026-10-20). With no channel open there was nothing to say BYE on. The friend's card said "Both games are paused and pick up where they left off" for up to 3 minutes, then "Couldn't reconnect", which reads as a network failure. | **A goodbye note** (Matt chose the server change). Every session end of a side that holds the retry code, other than on the friend's own goodbye, posts `POST /bye {code, id, why}` to the signaling server: a beacon on the web (it survives the tab closing), a background-task request on iOS, waited on briefly at app termination. Both servers (server.js and server.nim) keep the note for 10 minutes, on retry codes only (16 characters, never a typed code). A friend waiting on the code is told `{"t":"bye"}` at once, and its later rendezvous gets the same. Seats held by the leaver's page id are dropped silently, and the leaver's own late rendezvous isn't turned away. An empty page id never counts as the leaver's (the model showed that would leave the friend waiting). The friend ends with "Peer disconnected", or "Couldn't reconnect" for a give-up. `regress_quit_while_redialing_heard`, `regress_quit_heard` (the waiting friend, a later rendezvous, the note beating the leaver's own socket close), `witness_quit_mid_pairing`, `quit_heard`, `heard_only_after_end`. web/signaling/server.test.mjs "goodbye notes" (both servers), web/tests/link-bye-note.test.mjs, the e2e cases. Older clients ignore `bye` (they redial until their give-up, as before); an older server answers the POST with its health line. |
| R7 | Low (two presses within a round trip) | **Crossing presses split the pause** (`bug_pause_presses_cross`; trade-off 7 below, before 2026-10-20). Pause and 2x went as "now" messages and each side took whichever arrived last. Two quick presses on one side and one on the other, within a round trip, crossed, and each side's last message was the other's. One side showed the pause screen, the other stalled on "waiting for friend" until someone pressed again. Game inputs never had this: they are tagged with their frame. | **Numbered presses** (Matt chose them over tying pause to a frame: frames stand still while paused, so an unpause can't be tied to one). Each press carries a number one past the highest its side has seen. Both sides keep the highest, the host's on a tie (`rbPress`/`rbPressIn`, iOS `NetLink.press`/`pressIn`), so they end on the same press whatever order the messages arrive in. A press that loses a crossing is dropped, as if the winner had come a moment later. A resume restarts both counters from the shared decision as the host's press 0. 2x has its own counter. `regress_pause_presses_cross`, `presses_agree`; web/tests/link-press-seq.test.mjs (6 of its 7 fail on 8362053b). Wire: `[kind][on][n u32]`; an older build reads byte 1 only, and its 2-byte messages are applied as before. |
| R8 | Low (a give-up in the instant after a new channel opens) | **A give-up read as a Disconnect** (`bug_give_up_reads_as_disconnect`; trade-off 5). The BYE carried no reason, so a friend that had just resumed showed "Peer disconnected" for a session that had failed. | **The BYE says why** (Matt, 2026-10-20): `[14][0 left / 1 gave up]` from `netShutdown`'s `why` (iOS `shutdown(why:)`), the same split as the goodbye note; a gave-up BYE ends the friend with "Couldn't reconnect". `bye_reason_heard` (`QInv.byeWhy`: every BYE in flight says how its sender ended), `regress_give_up_reads_as_gave_up`. An old build's bare `[14]` reads as left; an old build ignores the byte. |
| R9 | Medium (a killed app, e.g. swiped away while suspended) | **A killed side strands its friend for 3 minutes** (`kill_strands_friend`, the leftover of R6), behind a card that read like a network fault. | **The goodbye on relaunch, and an honest card.** Each side keeps its session's retry code and page id (the tab's sessionStorage; iOS UserDefaults), refreshed when it goes to the background, a reconnect starts or a resume completes, and dropped at any end its own code runs. Started again within 10 minutes with one left over, it posts the "left" goodbye note; on the web only if no live tab answers for that code and id (a duplicated tab copies sessionStorage). `Event.relaunch`, `relaunch_heard_next`, `regress_kill_heard_on_relaunch`. A friend who was away (hidden tab, app in the background) when the link dropped shows "Friend switched away … Waiting for m:ss" instead of "Reconnecting… Trying for m:ss" (display only). Never started again, the friend still waits its 180 s. |
| R2 | Low (inefficiency) | **iOS: back in the foreground mid-pairing restarts it** (`LinkRedial` iOS note). `redialNowIfWaiting` restarted whenever the channel wasn't open, tearing down a pairing about to open (the friend then restarts too). | Only with no pairing (`rsPeer == nil`); a stale pairing is left to its 20 s deadline. |

**Trade-offs a player can see** (by design, each shown by a trace; ranked by
how confusing they are):

1. *Disconnect while "Reconnecting…" isn't heard*: **fixed** by the goodbye
   note (R6). What is left: a page or app killed outright runs nothing and
   leaves no note (`kill_strands_friend`). On iOS, swiping away a suspended
   app is such a kill. Since R9 the goodbye goes out as soon as the killed
   side starts again (`regress_kill_heard_on_relaunch`), and a friend who
   was away when the link dropped is shown as away, not as a network fault.
   Never started again, the friend still waits its 180 s.
2. *The two give-up clocks drift* (`give_up_clocks_drift`). If a side
   resumes and the new channel dies before its own RESUME lands, that side
   starts a fresh 180 s while the friend's runs on. Since R6 the friend's
   give-up leaves a "gave-up" note, so this side is told at its next
   rendezvous ("Couldn't reconnect") instead of waiting alone for up to 3
   more minutes (`regress_give_up_clocks_drift`).
3. *A Pause pressed during the drop is undone*: **fixed** (2026-10-20,
   Matt: "Should we even allow users to press Pause or other buttons during
   the link-dropped period?"). The "Reconnecting…" card covers only the
   picture, so Pause, 2x and the game's buttons worked during the drop, and
   a Pause pressed then was undone at the reconnect if the friend kept
   running (`pause_in_drop_undone`). Now the game is held while redialing,
   as link setup already held it behind a full-screen modal (web) / sheet
   (iOS): the frame loop doesn't tick and Pause and 2x are off (greyed;
   Space and Shift+Tab do nothing, the pad's menu opens without pausing).
   Disconnect, Menu and Home stay usable. `no_press_in_drop`,
   `regress_no_press_in_drop` (`Cfg.freeze`). The reconnect still decides
   pause from both RESUMEs, for what isn't a press: the iPhone's own pause
   for the background, a hidden tab, a pause message lost with the
   connection (`fix_paused_and_away_stays_paused`).
4. *A drop in the first round trip is one-sided* (`start_window_one_sided`).
   The host deals the retry code when the session starts; until the guest's
   echo is back, only the guest can resume: the host ends at once. Since R6
   the host, which holds the code it dealt, leaves a "gave-up" note, and the
   guest's first rendezvous ends it ("Couldn't reconnect") instead of 180 s
   alone (`regress_start_window_heard`).
5. *Giving up after the new channel opened reads as a Disconnect*:
   **fixed** by the BYE's reason byte (R8;
   `bug_give_up_reads_as_disconnect`).
6. *The "Trying for m:ss" clocks differ* (`reconnect_clocks_differ`): each
   counts from its own side's notice of the drop, up to ~16 s apart (WebRTC's
   disconnected → failed).
7. *Crossing presses split the pause*: **fixed** by numbered presses (R7;
   `bug_pause_presses_cross`). Both sides now end on the highest-numbered
   press; the press that lost is dropped (`presses_agree`).

Also from the review, left as they are:
- `paused` includes holds (the picture flight, Report a Bug), so a remote
  unpause during a hold flips the player's own choice. That predates the
  resume and affects a live link too.
- One run in four of the iOS "roles swapped" case still took a 10 s
  answer-timer detour before resuming (liveness, not safety; `no_dead_end`
  covers it).

Not modelled: real-device iOS suspension timing, the server's rendezvous
rate limits, the away card's own clock, and liveness in general (the
`regress_*` and witness traces show recovery for each case, not for every
schedule; two sides can keep restarting each other until the give-up).

## One download, not two (2026-11-09, branch sw-dedupe on e3dbc604, `WebState/ServiceWorker`)

sw.js's install no longer downloads every asset again. deploy-pages.yml
writes asset-manifest.json (each precached file's SHA-256, under the build's
version); the install fetches it fresh, refuses it unless it is its own
build's, and takes each asset from the first copy whose bytes hash to its
digest: any `dingbat-*` cache (an old worker's included, which holds bare
URLs and no digests), then the HTTP cache (only-if-cached), then the network.
Force update downloads everything again, checked against the manifest the
origin serves now. The probes are gone: the digests do their job.

The model now holds both designs side by side (`Env.N`, the first build with
the manifest; the page protocol is unchanged, so old and new pages and
workers pair freely), the bytes of each asset per build (`Env.C`, so assets
may be unchanged across builds), the digest (`Env.H`, assumed injective
where a theorem needs it), the HTTP cache (anything at all, as far as the
install is concerned), e3dbc604's registration timing (an uncontrolled page
registers once its core is in), and a reinstall that fails (ok:false, the
asking tab's full reset). Proved:

- **Consistency** (`cache_is_its_build`, H injective, no Force update): every
  cache `dingbat-<v>` holds exactly build v's bytes, for every interleaving
  of deploys, stale edges (a new install's manifest and downloads may come
  from any build up to the deployed one), older caches, the HTTP cache and
  installs of both designs. Hence `no_mixed_boot_without_force`: a page boots
  exactly the build it boots from. With Force update, `cache_holds_builds`
  (every cache entry is some build's copy of that asset, and only deployed
  builds have caches) and `force_stage_one_build` (what a reinstall stages is
  one build's bytes before it goes live; old design by its probes, new by the
  digests). `bug_force_update_serves_half_written_cache` stands: the commit
  is still one put per asset.
- **No double download**: a lookup takes a held copy whenever one has the
  digest (`lookup_takes_held`), only a lookup that found none marks an asset
  for download (`net_only_after_a_miss`), and an asset downloads at most once
  (`downloaded_once`). Traces: a first visit's install downloads nothing
  (`first_visit_downloads_nothing_twice`; and it cannot register before the
  core is in, `first_visit_registers_after_the_core`); an old worker's
  update to the first new build downloads index.js alone
  (`old_to_new_update_downloads_only_what_changed`); after an old worker's
  Force update has put the new build in its cache, the new worker installs
  with no download at all (`old_worker_force_then_new_worker_reuses`).
- **The old guarantees, across the pairings**: `no_forced_midgame`,
  `no_reload_without_a_click`, `shows_at_most_once`, and the old traces
  (`regress_update_in_one_tab_*`, `newer_state_update_reloads_only_its_tab`,
  `old_page_force_under_new_worker`). New: `watching_has_install` (an
  applyUpdate watching an install always has it under way, so it ends in
  skipWaiting or the full reset).
- **Deploys mid-install** fail the install in both designs
  (`regress_install_across_deploy_mixes_cache`, `regress_new_install_across_deploy`,
  and the retries); a stale sw.js's install is refused before downloading
  (`stale_worker_refuses_the_manifest`); a Force update straddling a deploy
  fails in both (`regress_force_update_straddle_not_verified`,
  `regress_new_force_update_straddle_fails`).
- **Liveness** (`stable_deploy_installs`, H injective): from any state with a
  worker active and the deployed build neither active nor waiting, a run with
  no deploy (sources answering the deployed build) leaves it waiting over a
  cache of exactly its bytes, in either design.

**Found while modelling (pre-existing, narrowed, not closed).** Another
worker's activation deletes every `dingbat-*` cache but its own, including
one an install is still filling. Build 1 waiting, build 2 installing (an
Update click's own `update()` starts it), the click's skipWaiting activates
build 1: build 2's cache goes, and on origin/main its later puts land in the
orphaned Cache object, so build 2 "installs" over nothing and, once active,
serves every asset off the network (mixed builds possible, nothing offline).
The new `commit` keeps every response in memory, puts them all at the end and
then checks the cache under that name holds them, failing the install
otherwise (`regress_activation_mid_commit_fails_install`). Left: activate's
`caches.keys()` and its `caches.delete()` are two steps, and a commit and
check landing between them (a cache that already existed, e.g. a failed
attempt's, listed before the commit) is not caught; the model's activation
is atomic, so it does not show this window. Closing it would need activation
to delete only caches it knows to be older (a build sequence in the manifest).

**Found in the e2e, not modelled:** after Force update, Chromium's reload can
run the index.js the page before it ran, from its memory cache, when that
copy is younger than its max-age (Pages sends ten minutes) and the worker is
the same; the worker's cache does hold the new bytes (a fresh navigation
shows them). Reproduced with origin/main's sw.js as well. It bites only a
Force update within ten minutes of that worker's install.

Not modelled: the dev build (no manifest), `collect`'s digest groups ("./"
and "./index.html" share one copy), the lookups' per-source awaits (one
event here; a copy appearing or going mid-lookup is downloaded, never kept
wrong), and the old design's Cache-handle orphaning.

## Three limits (2026-11-10, branch sw-limits on 0b7f1b57, `WebState/ServiceWorker`)

Three things 0b7f1b57's worker could not do, now done, and the model brought
to a third design beside the two before it (`Env.M`, the first sw-limits
build; `E5` is the rollout now due, a 0b7f1b57 worker updating to one of
these):

1. **A load with a query string** (`?2p`, `?gpu3d=1`) missed the cache (the
   handler matched the exact URL): offline nothing loaded, and online
   index.html came off the network beside the cache's scripts and em.wasm,
   a mixed build right after a deploy (`legacy_query_navigation_mixes_builds`).
   Every navigation to "./" or index.html, whatever its query, is now
   answered with the live cache's "./". Proved: such a load is the bare load
   step for step (`navigation_query_is_the_shell`), never reaches the
   network while a cache is live (`navigation_never_net_while_live`), and the
   consistency theorems cover it (`regress_query_navigation_after_deploy`).
2. **The DS core** (nds.js, nds.wasm, gpu3d.js) was cached as the network
   answered it, outside the manifest: every update threw it away (a DS
   player downloaded it again) and nothing checked it, so a stale edge could
   pair a new nds.js with an old nds.wasm (`legacy_lazy_unchecked`). The
   manifest now lists its digests under `lazy`, apart from `files`, which
   0b7f1b57's workers check against their ASSETS and still find exact. Each
   cache keeps the manifest it was filled under; a DS core file is served
   from the cache or downloaded (the bare URL, then once under a fresh one),
   checked against that manifest, and kept only in the cache whose manifest
   it matched. An install carries a held copy over when its digest is the new
   build's and never downloads one. Proved: every DS core file served is its
   cache's build (`lazy_served_is_its_build`), every one kept is
   (`cache_is_one_build`), an install's DS core files are only held copies
   (`lazy_never_downloaded`) and the lookup finds one whenever it is held
   (`lookupLz_takes_held`); traces: a 0b7f1b57 worker's DS core carried over
   with only index.js downloaded (`old_worker_ds_core_carried_over`), a wrong
   nds.wasm refused and the next try kept (`regress_tampered_lazy_refused`),
   Force update bringing the held DS core again
   (`force_update_brings_held_ds_core_again`).
3. **Force update** wrote into the live cache one put at a time. It now
   commits into `dingbat-<v>-<nonce>` and moves a pointer (one put into the
   `dingbat-live` cache, which the fetch handler reads the live cache's name
   from, again when the worker starts cold); the old cache goes after a
   10 s grace, during which a page booting from it keeps it (pinned by
   client id). Proved, unconditionally for this design's caches (H
   injective): each holds one build, its kept manifest's, whatever point the
   worker is stopped at (`cache_is_one_build`; `rFail` is enabled throughout),
   and nothing but the pointer's move changes a cache while one runs
   (`force_leaves_live_cache_until_pointer`). `no_mixed_boot` drops "without
   Force update": it holds with this design's Force update and query loads
   in, leaving out only an older worker's Force update and its answer to a
   query load. `bug_force_update_serves_half_written_cache` is
   `regress_force_update_serves_half_written_cache`, with
   `force_commit_switches_whole` and `force_kill_mid_commit_old_cache_serves`;
   the older designs' behaviour stays as `legacy_*` traces (a browser runs it
   until its worker updates).

The old guarantees hold across all three designs: `no_forced_midgame`,
`no_reload_without_a_click`, `shows_at_most_once`, `watching_has_install`,
`cache_is_its_build` and `no_mixed_boot_without_force` (no Force update at
all), `cache_holds_builds`, `force_stage_one_build`, `lookup_takes_held`,
`net_only_after_a_miss`, `downloaded_once`, `stable_deploy_installs`, and the
pairings (`v1_worker_force_then_cur_worker_reuses`,
`old_page_force_under_cur_worker`, with the earlier ones).

**Compatibility.** A 0b7f1b57 worker reads the new manifest's `files` and
finds them exact, so its install and Force update still pass; it never reads
`dingbat-live`, and deletes it with every other dingbat-* cache if it ever
activates again (a rollback). The page protocol is unchanged (index.js is
untouched), so a 0b7f1b57 page's Force update under either worker gets its
"reinstalled" reply. A rollback to a manifest without `lazy` fails this
design's Force update (ok:false: the page's full reset).

**Not modelled / left open.** A page booting across an activation's claim
(rather than a pointer move) still has its later requests served by the new
worker, as in every design. A page from an older build under this design's
worker (left by another tab's Update, mid-game) gets the current cache's DS
core, which its own index.js may not match (as before). A worker stopped in
the grace leaves the old cache until the next Force update or activation.
The HTTP cache is a DS core source in sw.js (`heldCopy`) but not in the
model. A tab still controlled by a worker whose caches another tab's full
reset deleted gets its assets off the network (as before) and its DS core
loads fail (no manifest to check them against) until it reloads.

**Headers, outside the model.** The model's caches hold bytes; a response's
headers are not in it. One mattered: the copies kept Pages' max-age=600, and
Chromium's memory cache honours it for a response a worker served, so the
reload after a Force update (the same worker still in charge) ran the
index.js the page had already run while the worker served the new one
(reproduced 3/3 in Chromium; the e2e held that one assertion back for
Chromium). The worker now keeps every copy, and every DS core file it serves,
as `Cache-Control: no-cache` (sw.js `asked`): the bytes and where they live
are unchanged, so every theorem here stands as stated, and the e2e asserts
the reloaded page runs the new build in every engine.

## The updating card (2026-11-11, branch update-ui at 2243d6d9, `WebState/ServiceWorker`)

What changed on the page side (febce5a0, b22ed55c, 2243d6d9), and how the
model follows:

1. **Force update's failure.** A "reinstalled" ok:false never takes the full
   reset now, however often in a row and online or not (2243d6d9 dropped
   the "second failure while online" reset: on Matt's phone, with the
   server's manifest missing, it threw away a working offline copy). With
   no update's reload coming in the tab it shows the failed card with
   nothing changed: appUpdating back to false, no cache touched, no reload;
   Close or Try Again. With one coming (updateReloadComing, set by
   applyUpdate and reloadAfterUpdate, never cleared) the tab goes on
   updating: shield up, appUpdating on, no card. No reply and no progress
   for forceSilenceMs, and no controller, still take the full reset.
   Modelled per tab (`failTab`, `coming`, `forceRetry`, `failClose`), the
   worker's silence apart from its ok:false (`rStop` beside `rFail`).
2. **The wingbeat's wait.** Every reload an update ends in goes through
   reloadAfterUpdate, which may wait up to 667 ms for the logo's flap to
   land. Modelled as a pending reload (`pend`) on every such reload, landed
   by its own step (`landReload`), with anything allowed between.
3. **The shield.** From the tap, #updating holds every tap, and launchRom,
   handleRomFile and handleDroppedFile refuse while appUpdating.
4. **Progress messages.** sw.js's `tell`/`tracker`/`countInto` read a clone
   of each download and post to pages; they touch no cache and steer
   nothing, so they add no state. On the page they re-arm forceUpdate's
   silence timer, which the model leaves untimed (a timeout may come at
   any point of a run).

**Found and fixed on the branch.** The first version (febce5a0) set
appUpdating back to false on any first failure, even when the same tab's
own Update was on its way to a reload
(`bug_force_failure_mid_update_reloads_midgame`): Force update tapped while
updateForNewerState awaited its writes, applyUpdate then running anyway,
the Force update failing ("Nothing has changed"), the person closing the
card and starting a game, and the Update's failed install ending in
fullResetReload, which deleted every cache and reloaded the new game away.
A milder form: another tab's Update claims a tab whose Force update then
fails inside the wingbeat's wait, which showed the failed card and then
reloaded anyway. 2243d6d9's updateReloadComing closes both: the traces are
`regress_force_failure_mid_update_keeps_updating`,
`regress_force_failure_mid_update_no_close` (no Close, no game start, and
the reload takes only the game the update was agreed in),
`regress_force_failure_in_wingbeat_wait` and `..._lands`.

**Proved** with all of it in, for every reachable state (no restriction):
`no_forced_midgame`, `pending_is_asked` (a pending reload is the tab's own
update's, with updateReloadComing set), `no_reload_without_a_click`,
`shows_at_most_once`, `watching_has_install`, `cache_is_one_build`,
`lazy_served_is_its_build`, `no_mixed_boot`, `cache_is_its_build`,
`no_mixed_boot_without_force`, `cache_holds_builds`,
`force_stage_one_build`, `force_leaves_live_cache_until_pointer` (with
`rStop`), the navigation and no-double-download theorems,
`stable_deploy_installs`, and every trace and pairing. **New:**
`force_failure_changes_nothing` (any failure step moves no cache, manifest,
DS core file, worker or install and reloads nothing; the failed card with
no reload coming, updating on with one), `force_failure_no_reload` (a
failure that shows the card leaves no reload coming in that tab),
`pending_reload_one_build` (a reload that waited boots one build, whatever
landed in the wait: `wingbeat_wait_spans_activation`),
`no_game_start_while_updating`; traces `force_failure_close_then_play`,
`force_failure_never_resets`, `no_game_behind_force_update`.

**Not modelled.** The card's half-second delay for Update, its placement
and the flap itself (no property reads them); a key or pad press under the
shield reaching anything but launchRom; a slow worker outliving the silence
timer and committing after the page's full reset (`rStop` ends the run, as
before); the manifest's `sizes` (only the bar reads them).

## Nim to Rust (2026-12-15, 7d69f19a)

The models that cited deleted Nim now cite the Rust that replaced it, and
their `@models` lines name it. `LinkPairing` and `LinkRedial`: the Rust
server (`dingbat-signaling` `hub.rs`, `conn.rs`, `http.rs`) and server.js
agree on every modelled transition, and match the models. Twin differences
outside the models: a socket with no rendezvous after 30 s is dropped
silently (Rust) or told "no rendezvous" (server.js); the reaper drops a
silent socket at 90 s (Rust) or 90 to 120 s (server.js); a server close is
a TCP shutdown (Rust) or a close frame (server.js). `GameLifecycle`,
`SavePersistence`, `Netplay`, `LinkSync`, `LinkResume`: the Rust core keeps
the behaviour the Nim had for each one cited (the per-frame battery flush,
the flush on demand, no flush of the outgoing core, dirty RAM after a state
load, the rollback window and fingerprints, the session's own core promoted
with its save).

**New (Medium): an import lands on another game.** `applyImportedSave` awaits
its dialog (web/index.js:9577, since 36e6c123) and then detaches whatever
game is loaded (9588). The dialog does not stop a file drop (15276), and
`loadRom` does not close it. Load A; Saves, Load save…, pick A's file; with
"Replace this game's save?" up, drop B's ROM on the page (B boots behind
it); press Replace Save. A's file replaces `save:B` and is queued for Drive,
and B reboots on it: B's own save is gone here and, after the next upload,
on the other devices. `SavePersistence.bug_import_lands_on_other_game`;
`provenance` now covers only an import whose dialog's game is still loaded.
The same pattern, found by reading and not modelled: the Save States
window's Delete (`statesDeleteBtn`, 11358-11363) deletes the slot of
whatever game is loaded when Delete is pressed.

## The web models caught up (2026-12-15, fe41c8ab)

`DriveLibrary`, `DriveSession`, `Handoff`, `RunPause`, `Thumbnails`,
`ServiceWorker`, `Modals` and `SavePersistence` were re-read against the
code at fe41c8ab, function by function since each model's stamp (most
around 8204ca16, 2026-11-17), and are stamped again: `anchors.mjs` lists no
stale model. Each file's header has a dated section saying what changed and
what is left out. New counterexamples, most serious first; none is fixed,
and each failing test is kept out of the repo. (All but the DS one were fixed
on 2026-12-16: the next section.)

**New (Medium): another device's rename brings its save onto a different
game of the same name.** `settleRomClashes` (27c92fa0) runs at the start of
`pullSyncInner`, before the rename pass. Two devices each hold a different
"Game.gba"; the first, synced, renames its game to "Better.gba"; the second
signs in later (its entry older than the rename, so the marker is not
spent). Its pull settles against a listing with no `rom:Game.gba`: no
clash. The rename pass (`applyRemoteRename`) moves its own game to
"Better.gba", and the same pull's download pass, finding that ROM here,
writes the first device's `save:Better.gba` over it. The next sync's
settling moves the game aside to "Better (2).gba" with the other game's
save. The second device's own save, never uploaded, is gone everywhere.
`DriveLibrary.bug_remote_rename_lands_on_clash`; reproduced against
web/index.js. A fix could settle again after the rename pass, or have the
rename pass leave a never-synced ROM (`rom:<from>` not in `sigs`) under its
name when Drive's ROM at the new name differs.

**New (Medium): a DS game's files go to Drive, and its save comes down over
another device's.** The pull's reconcile pass (`pullSyncInner`, "Reconcile
upward") queues every local key the listing lacks without asking
`driveExcluded`, so the flush uploads a DS game's ROM (up to 512 MB), save,
states and picture. A second device with the same DS game then pulls that
save over its own unsent progress. `DriveSession.Queue.bug_ds_files_reach_drive`;
reproduced. Closed by 2bd23963, which syncs DS games (below).

**New (Medium): Keep both writes over a game added under its name meanwhile.**
`placeRom` / `askRomClash` choose the numbered name before the same-name
question, and `handleRomFile`, `handleZipFile` and `reviewNotAdded` add the
file under it after the answer without checking it is still free. The
question does not stop a drop. Open a different "Pocket.gba"; with "Keep
both" offering "Pocket (2)", drop "Pocket (2).gba" (another game) and its
.sav; press Keep both: the first file replaces "Pocket (2).gba", which then
boots on, and writes over, the other game's save.
`Modals.KeepBoth.bug_keep_both_takes_claimed_name`; reproduced.

**New (Medium): a pause given back over the home screen.** Two writers of
`paused` from 196d4d24, never modelled before, give their pause back with
`togglePause` without asking what holds the game now. A lost controller
(`stopForLostPad`) pauses and opens the game menu, whose MutationObserver
plays on when the menu hides unless a dialog is open: pick Main Menu, and
the game runs unseen behind the library (`RunPause.bug_lost_pad_home_runs_game`;
reproduced). On an iPhone the end of an audio interruption (`initAudio`'s
statechange listener, `audioHold`) does the same behind the home screen
(`bug_audio_hold_home_runs_game`; reproduced), behind Report a Bug
(`bug_audio_hold_under_report`, `bug_audio_hold_report_sticks_paused`) and
behind the Link Cable modal (`bug_audio_hold_under_link_modal`); during a
clip export it leaves the game running under the Resume icon
(`bug_audio_interrupt_export_label`, Low). `inv_reachable` now covers the
states reached without such a step (`SafeReachable`).

**New (Low; a save lost): Switch hands a clash-held game another game's
save.** `pullSyncInner`'s hand-off section, `handoffNews`, `takeHandoff` and
`switchToHandoff` do not ask `romClashHeld`. With a clash whose move was
refused (an aborted IndexedDB transaction, as on a full device) and that
game paused in memory, the pull offers "Switch"; taking it lands the other
game's save and session under this game's name, and its own unsent save is
gone. `Handoff.bug_clash_held_switch_takes_other_game`; reproduced with a
forced abort.

**New (Low): a checkpoint landing after a core fault takes the Resume
away.** `storeCheckpoint` awaits `persistSave`, which stores nothing once
`faultStopped`, then stores the session anyway, with a battery no stored
save matches: after the card's Reload a tap boots the older in-game save,
and the next sync sends that session over the other devices'.
`Handoff.bug_fault_checkpoint_unresumable`; reproduced.

**New (Low): a faulted game can keep the screen awake.** `emulationActive`
does not ask `faultStopped`, and the tick that re-syncs the lock stops at a
fault; a flight's end (`releaseFlight`) after a fault unpauses, and the next
return to the tab takes the lock. `RunPause.bug_fault_wakes_screen`;
reproduced.

**New (Low): the boot's ring outlives a token lost during tokeninfo.**
`resumeDriveOnBoot` shows "syncing" (eccf3b10); a 401 elsewhere clears the
token while tokeninfo hangs to its deadline, the boot takes that as
offline, and its pull returns at `!syncActive()` without a status: the ring
turns over nothing. `DriveSession.Queue.bug_boot_ring_outlives_token`;
reproduced.

**New (Low, nothing visible found): the app's question hands the focus trap
to a removed overlay.** `settleConfirm` hands the trap back to the overlay
under it if its class says "open"; a sync overlay's `dismiss`
(`buildSyncModal`) removes it from the page and keeps the class.
`Modals.bug_confirm_hands_trap_to_removed_overlay`; `owner_open` now allows
that overlay. Reproduced in the node harness.

Found by reading, not modelled: two devices that each hold a different,
never-synced game of one name and flush at the same moment both list Drive
before the other's upload, both create `rom:<name>` (Drive keeps two files
of one name; `driveListMap` shows one) and both record its sig, so neither
settling ever runs for it and their saves cross (Low). A clash whose move is
refused is still subject to the pull's tombstone and stale-generation passes
(`convertStaleGame` drops a held game's ROM when the other game's library
entry is of a newer generation), which skip only a game loaded or loading
(Low, needs an aborted move). The first `loadThumbsBlank` of a page has no
lock, so a blank mark can be lost in memory and the game tried again (Low).

Fixed and now regressions: `SavePersistence.regress_import_lands_on_other_game`
(fe41c8ab: the answer lands only on the game asked of; `provenance` covers
every import again) and `regress_slot_delete_behind_dialog` (the Save States
Delete takes its keys before asking). `ServiceWorker.regress_replaced_waiting_worker_is_asked`
is a3bf2813's CI case, and `asked_takes_over` proves an asked worker always
takes over; the old model had the hole and no theorem looking at it.

Properties restated because the code changed, not weakened to build:
`DriveSession.lamp_not_spinning_when_quiet` excepts the boot's ring, and
`no_lost_upload` / `quiet_means_synced` speak of non-DS keys (of every key
again since 2bd23963);
`DriveLibrary.pullSave_writes_held` excepts a clash-held game, and
`run_flush` / `resync_reasserts_tomb` speak of the settled library;
`Thumbnails.GInv.menuUrlOpen` allows a closed menu's URL until its exit
timer; `Modals.single_settings_restores` returns focus to where Settings
opened from (it can open by address, with no opener);
`RunPause.wake_tick_converges` assumes no fault. Still holding unchanged:
`ServiceWorker.cache_is_its_build`, `lazy_served_is_its_build`,
`cache_is_one_build`, `no_mixed_boot` (the moved rust/ copies are
digest-checked like the rest), `Handoff`'s fourteen steps, and
`Thumbnails`' three open traces.

## Fixed (2026-12-16)

Every counterexample of the section above but the DS one
(`bug_ds_files_reach_drive`, closed by 2bd23963: next section) is fixed in web/index.js, and its
failing test is now in web/tests/, failing before the fix. Each model
follows its code, its `bug_*` is a `regress_*` on the same trace (where the
fix makes a step of the trace impossible, the trace stops before it and says
so), and the models are stamped again.

- **A rename passes a different game by.** `pullSyncInner`'s rename pass
  asks the clash question of a ROM here never synced (`rom:<from>` not in
  `sigs`) against Drive's ROM under the new name (`romDiffers`); another
  game moves aside to a numbered name as a clash does (`moveClashAside`,
  shared with `settleRomClashes`; refused: held, the marker pending), and
  the same file still takes the rename. `DriveLibrary.regress_remote_rename_lands_on_clash`,
  `remote_rename_same_rom_unsynced`; web/tests/untrusted-input.test.mjs
  (also with the flush before the first pull).
- **Keep both takes a free name.** `placeRom` adds the file itself, one add
  at a time from the name's claim to the put (`oneRomAdd`), and claims again
  after the answer; `handleRomFile`, `handleZipFile`, `reviewNotAdded` and
  `addGameFiles` go through it. `Modals.KeepBoth.regress_keep_both_takes_claimed_name`,
  `keepBoth_name_free`; untrusted-input.test.mjs (also: two different files
  of one new name at once, the second asked).
- **A pause given back only over nothing.** `giveBackHold`: the end of an
  audio interruption plays on only with the game in view and nothing over
  it; under Report a Bug or a scrubber that surface gives it back on close,
  under the Link Cable modal the modal freezes it, on the home screen Resume
  does, in a link session nothing (the hold is stale there: the session
  started the game; `audio_hold_session_peer_wins`). The lost controller's
  observer also asks `body.running`. An interruption during a clip export
  holds the export's restore, so the export runs on and ends paused under
  the Resume icon. `RunPause.regress_audio_hold_*`,
  `regress_lost_pad_home_runs_game`, `regress_audio_interrupt_export_label`;
  web/tests/run-pause.test.mjs, link-pause.test.mjs.
- **No hand-off for a clash-held game**: the pull's hand-off section and
  Switch ask `romClashHeld`. `Handoff.regress_clash_held_switch_takes_other_game`,
  `switch_clash`; handoff.test.mjs.
- **No session over an unstored battery after a fault**: `storeCheckpoint`
  under `faultStopped` puts a session only with the battery it carries the
  stored one (a game with none stored refuses too). `Handoff.regress_fault_checkpoint_unresumable`,
  `fault_checkpoint_stored_battery`; ckpt-store.test.mjs.
- **A faulted game keeps no screen awake**: `emulationActive` asks
  `!faultStopped`. `RunPause.regress_fault_wakes_screen`, `fault_no_wake`;
  core-fault.test.mjs.
- **The boot's ring comes down**: the boot pull's `.then` takes down a ring
  nothing ended, as the no-token path does. `DriveSession.Queue.regress_boot_ring_outlives_token`;
  boot-sync-status.test.mjs.
- **The question keeps no removed overlay's trap**: `buildSyncModal`'s
  `dismiss` takes the "open" class off. `Modals.regress_confirm_hands_trap_to_removed_overlay`;
  confirm.test.mjs.

Properties restored: `RunPause.inv_reachable`, `frozen_reachable`,
`label_reachable` and `pause_tap_flips` hold for every `Reachable` state
again (`holdBreaks`, `SafeReachable` gone; `discipline_kept`), and
`wake_tick_converges` needs no fault premise; `Modals.owner_open` says
"always an open overlay" again. New: `DriveSession.Queue.lamp_quiet_after_boot`
(the ring never outlives the boot, via `RingLive`); the `ring = false`
premise of `lamp_not_spinning_when_quiet` stays, as the ring during the
boot's own awaits is by design. `label_reachable` still excepts a faulted
game (the card covers it; the icon is not the core's any more).

## DS games sync (2026-12-16, 2bd23963)

2bd23963 closes the DS finding by syncing DS games as any game, rather than
keeping them off Drive: `driveExcluded` and `driveLibraryOf` are gone. What
the finding showed underneath it, a save Drive never had lost to another
device's, was not a DS case: a GBA game's never-synced save went the same
way, and the pull now keeps such a save aside before writing Drive's over
it (`keepOldSave`, "has another device's save now. Restore yours from the
game's menu."). web/tests/sync-ds.test.mjs covers both, for a .nds and a
.gba game. The flush sends a DS game's ROM (up to 512 MB) after everything
else, one at a time, and not while a DS game runs: it stays queued, and
closing the DS game schedules a flush.

Models followed (each re-read and stamped): `DriveSession`, `DriveLibrary`
and `Handoff` changed, the other six (`GameLifecycle`, `Modals`, `Netplay`,
`RunPause`, `SavePersistence`, `Thumbnails`) say why they do not.

- `DriveSession.Queue`: the DS exclusion is gone, so `no_lost_upload` and
  `quiet_means_synced` are about every key again (no premise added; the
  old `ds i = false` one removed). `bug_ds_files_reach_drive` is
  `regress_ds_files_reach_drive`. The held-back ROM is modelled (`order`:
  DS ROMs last; `nextItem` passes one by while `dsLoaded`; `dsUnload`):
  `ds_rom_never_dropped` (a held ROM stays queued until its own upload
  lands), `nextItem_no_ds_start`, `dsUnload_arms_flush`; traces
  `ds_rom_last`, `ds_rom_held_while_ds_runs`, `ds_rom_up_after_close`. Noted,
  not counted as a finding: while a DS game runs with its ROM queued, each
  flush still ends at "done" (the lamp's check, then idle) with the ROM
  unsent, and the 3-minute poll flushes again to pass it by again.
- `DriveLibrary.Keep` (new, Layer 4): one game's save, its kept record
  (`oldsave:<game>`, one per game; `storeKeptRecord` keeps the later `kept`
  stamp), Drive's copies, Restore, and other devices' saves and records
  landing at any time; the pull's iteration split at each await. `Code` runs
  the pull before 2bd23963, at it, and at 53a5d16c (below); proved of
  53a5d16c: `pull_write_keeps` (when the write segment runs over a save
  Drive never had, untouched since the pull read it, the save survives or
  is the kept record), `refused_only_touched` (a keep is refused only when
  a Restore's record lands inside the keep's own requests),
  `no_keep_when_loaded`; `regress_unsent_save_replaced` against
  `bug_unsent_save_replaced_v1` (the code before), `synced_save_not_kept`.
- `Handoff`: the files pass keeps the save aside (`keepOld`, field `old`,
  counted by `kept`); `edge_closed_copy_yields` changes meaning: device 1's
  unsent save, which Drive's copy replaces at its boot pull, used to be
  gone everywhere (`kept ... = false`) and is now kept aside on device 1
  (`s.a.old`, `kept ... = true`).

**New (Low): one kept save per game, and a keep drops the one before.**
The keep holds one record per game and a new keep wins, so the keep's
guarantee lasts until the next keep. Ways to lose a save Drive never had,
each a `DriveLibrary.Keep` trace, those marked reproduced against
web/index.js with scratch tests (two devices on the fake Drive):
1. `bug_second_replace_drops_first` (open; reproduced): a save kept by one
   pull (1); the player plays on from Drive's (3) and another device's save
   lands before this device's flush; the next pull keeps 3 over 1. The kept
   record has reached Drive by then, and its flush sends 3 over it: 1 is
   nowhere.
2. `bug_keep_without_write_drops_first_v1` (fixed by 53a5d16c; reproduced):
   the same, but the game is opened during the download. The keep did not
   ask; the write segment then skipped the loaded game: 3 was both the save
   and the kept record, nothing was replaced, and 1 was gone. Now
   `regress_keep_without_write_drops_first`. What is left:
   `bug_open_during_keep_drops_first` (open; not reproduced): the game
   opened during the keep's own four IndexedDB requests, after the check at
   the download's end, still drops the record before.
3. `bug_restore_then_pull_drops_switch_back` (open; reproduced): Restore
   during the pull's download puts 1 back and keeps 3 ("Restore again to
   switch back"); the pull reads 1, which Drive never had, keeps it over 3,
   and writes Drive's save: 3 is gone.
4. `bug_restore_during_pull_lost` (open; not reproduced): a Restore whose
   save put lands between the pull's read and its write: the write segment
   does not re-read the save, so the restored save is written over (a
   two-request window).

**New (Low), fixed by 53a5d16c: a refused keep still wrote, with no
toast.** `bug_keep_refused_still_writes_v1`: a kept record from a device
whose clock is ahead of this one (a Restore there leaves a "restored"
record stamped by its clock) made `storeKeptRecord` refuse this device's
keep; `keepOldSave` returning false only stopped the toast, and the write
went on. Reproduced with one device an hour ahead.

## Fixed (2026-12-16, 53a5d16c)

`keepReplacedSave` (the pull, and `resumeMoment`) stamps a keep
`max(now, the record's kept + 1)`, and the pull keeps nothing for a game
loaded or loading when its download ends. web/tests/sync-ds.test.mjs ("an
unsent save is kept over a record stamped by a clock ahead", "a game opened
while Drive's save comes down keeps its save and its kept record").
`DriveLibrary.Keep.regress_keep_refused_still_writes` and
`regress_keep_without_write_drops_first`, on the traces of their `_v1`
bugs; `pull_write_keeps` lost its "unless refused" premise
(`refused_only_ahead` and `pull_write_keeps_unsent` gave way to
`refused_only_touched`: what can still refuse a keep is a Restore's record
landing inside the keep's requests, which `touched` already excepts). Open
as they were: `bug_second_replace_drops_first`,
`bug_restore_then_pull_drops_switch_back`, `bug_restore_during_pull_lost`,
and the narrowed `bug_open_during_keep_drops_first`. The models of
`pullSyncInner` and `resumeMoment` (DriveSession, GameLifecycle, Handoff,
SavePersistence, Thumbnails) say why the fix changes nothing of theirs.

## The link caught up (2026-12-16, f95db3657: 4e9531920, d2ca419e1)

`LinkPairing` and `LinkRedial` now have the rooms' time (`expire`: hub.rs
`room_until` / `expire_room`). A waiting room ends after 10 minutes; since
4e9531920 a paired one 2 minutes after its pairing (`PAIRED_TTL`, the Rust
server only): an `error` to the seat whose task ran out, `peer-closed` to
the other. Each pairing starts its own 2 minutes (the join sets them at
hub.rs:355; `end`, `evict_stale_seat`, `leave_note` and the expiry each
remove the room, so a redial, a rewait or a dropped stale seat makes a new
one). A page whose JavaScript runs is off a pairing well inside them: 20 s
to its channel (`RTC_CONNECT_DEADLINE`, `RB_RESUME_PAIR_MS`), then the
socket closes at once (first link) or after at most 10 s more (a redial,
until the friend's RESUME). So the TTL only meets a pair whose pages are
both stopped, with sockets that still answer pings (a frozen socket is the
90 s reaper's first). Every theorem of both models holds with it.

**Low, fixed (model; read in the code too): both pages frozen past the 2
minutes, one player must press Connect.** `LinkPairing.bug_ttl_fails_frozen_pair`:
A waits, B pairs, both phones lock. The seat that runs out reads "the link
never connected — try again", and `onSigMessage`'s `error` branch is
`netFail` (web/netplay.js:525-528), so that player's modal shows the error;
the friend, told `peer-closed`, goes back to waiting on the code for it
(hub.rs:459-470). `witness_frozen_pair_links`: the same freeze woken
earlier links with no press, as the reaper's silent end would. Either end
could heal it: a paired expiry that closes both seats with `peer-closed`
and no `error`, or that message taken as `sigRewait`. A redial was not hurt
(`LinkRedial.witness_ttl_redials`: its `error` is `rsRestart`, both
redial and resume). Fixed on the server: a paired expiry now tells both
seats `peer-closed`, so both wait on the code again and link with no press
(`LinkPairing.regress_ttl_frozen_pair`); a redial's open channels ignore it
and resume with no redial at all (`LinkRedial.regress_ttl_no_redial`). The
error trace stays on `Cfg.loudTtl`.

**Low, fixed (read, not modelled): one more ROM after the start.**
d2ca419e1's guard on RB_ROM_BEGIN (web/netplay.js:1814) is `!rb.needRom ||
rb.romBuf || rb.remoteRom`, and `rbStartIfReady` sets `rb.remoteRom` and
`rb.romBuf` to null at the start (web/netplay.js:1915-1916). In a
cross-game session a friend can then send one more ROM_BEGIN: up to
`RB_ROM_MAX` (48 MB) is allocated, and a ROM that matches the announced
one is kept in `rb.remoteRom` and, if the first came from the library (no
`heldKey`), held in IndexedDB. Still at most one held ROM a session and
only the agreed game; an honest friend never sends it. The iPhone's guard
also needs `remoteRomLen == 0`, which the start does not clear; the web's
could test `rb.remoteRomLen` the same way. Fixed: web, iOS and desktop all
refuse a ROM_BEGIN once `remoteRomLen` is set or the session is `inited`
(`web/tests/link-held-rom.test.mjs`).

The one-HELLO rule drops nothing an honest friend sends: a HELLO goes once
a session (`rbConnect`), and a resume or redial carries RESUME on the new
channel, never HELLO, state or ROM (`LinkResume`'s header).

## Save Center and the account's saves (2026-12-23, 1d3a4f36c)

The nine web models that name `persistSave`, the sync passes or the sheets
follow the Save Center branch (24b397872..1d3a4f36c). `DriveLibrary` gained
the restore marker, the settling's look at Drive, `ours` and the hold.

**High, fixed: a save on Drive replaced by one that never saw it.** The file
of a game that is only on Drive is added here and saved in; the pull had left
that save alone (Drive-only: on demand), so the flush sent this one over it.
On main too. `uploadOne` holds such a save for the pull
(`regress_added_file_takes_drive_save`; web/e2e/handoff.e2e.mjs, "the game's
own file added and saved in"). Proved: `unseen_stays`, no flush, whole or
half failed, replaces or deletes a file on Drive this device has never had,
but for a delete or a rename queued of it. The code holds `save` and `save2`
only; the model's `kind` 1 stands for states too, and says more of them than
the code does.

**High, fixed: a restored or never-synced game taken for the account's.**
`regress_rename_restored_takes_drive_copy`,
`regress_rename_restored_after_pull_takes_drive_copy`,
`regress_rename_held_after_pull_takes_drive_copy`,
`regress_restored_after_rom_flush_takes_drive_copy`,
`regress_restored_where_a_rename_lands`,
`regress_renamed_onto_drives_name`, `regress_held_delete_takes_drive_copy`,
`regress_sig_left_by_rename_hides_clash`; moved onto a name whose tombstone
then takes it, `regress_moved_aside_onto_deleted_name`,
`regress_clash_moved_onto_deleted_name`,
`regress_restored_after_delete_moves_aside`. Tests: web/tests/recovery.test.mjs,
rename.test.mjs, library-races.test.mjs; ios/e2e/restore.mjs.

**High, fixed: two saves lost to a race, one session left behind.**
`SavePersistence.regress_passed_save_not_queued` (a save stored but passed by
a later put was never queued), `regress_relaunch_overwrites_newer_save` and
`GameLifecycle.regress_relaunch_session_off_battery` (a reset re-read the save
while a newer one was landing), `Handoff.regress_renamed_game_leaves_session`
(a checkpoint packing through a rename wrote a session under the old name).
Tests: web/tests/saves.test.mjs, game-switch.test.mjs, ckpt-store.test.mjs.

**Low, fixed: a held save kept the lamp on.** It counted as pending, so the
status stayed "syncing" and Sync now disabled:
`DriveSession.lamp_not_spinning_over_held`. And one copy was offered twice,
the pull after finding the save without the session marked seen
(web/tests/handoff.test.mjs; read, not modelled).

**Open: a save lost.**
- `bug_tile_renamed_onto_new_name_takes_save`,
  `bug_renamed_onto_new_name_takes_save`: a game renamed onto a name another
  device added since this one's last pull. The rename pass finds both on
  Drive and takes the renamed files for duplicates.
- Save states are not held: one saved before the first pull goes over the
  account's in that slot. Held, the pull would write over this device's
  instead, there being no kept state (replayed, no theorem).
- A held `save2` gives way to Drive's with no copy kept: the pull keeps
  `save:` aside alone (read).
- `obs_reset_before_pull_takes_drive_save`: Reset Save Data before the first
  pull deletes the account's save, never shown here. The player asked for a
  delete, of what they could see.
- As they were: `bug_second_replace_drops_first`,
  `bug_open_during_keep_drops_first`, `bug_restore_then_pull_drops_switch_back`,
  `bug_restore_during_pull_lost`.

**Open: nothing lost.** `bug_rename_leaves_listed_name` and
`bug_second_rename_leaves_first_name` leave an empty tile;
`obs_restored_after_rename_moves_aside` and
`obs_restored_where_a_second_rename_lands` number a name that was free;
`obs_restore_over_pulled_save_replaces` is the player's own answer;
`Modals.obs_sheet_reopened_under_restore_question` loses keyboard focus.
`Handoff` does not model the hold; `DriveLibrary` does.
