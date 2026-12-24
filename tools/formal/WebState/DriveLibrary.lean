-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/index.js: addRecentRom allPerGameKeys applyRemoteRename settleRomClashes romDiffers moveClashAside bumpRecentIndex confirmTombstones convertStaleGame deleteGameAction deleteGameEverywhere deletedIn downloadGame downloadGameAction driveListAll driveListMap driveUploadFile fileGen flushSyncInner genBound genOf getRecentMeta hasAnyLocalRecord keepOldSave libGen libraryUnchanged localLibrary markUpload mergeLibrary pendingCount pullSyncInner readDriveLibrary renameGame restoreKeptSave runExclusive runFullSync runPool touchRecent updateRecent withGen writeDriveLibrary storeKeptRecord readSyncBytes writeSyncBytes keepReplacedSave hasDriveProgress restoreKey resetGameSaves queueSaveDataDeletes syncListing
-- @models web/index.js: dbMoveKeys restoreProgress

/-
# The cross-device library on Google Drive (web/index.js)

Model of the Drive "library" file and the code that reads, merges and writes
it. First written on top of 7ca348ebf (the Drive sync fix series); against
dd7ba741f the same model refuted the properties below with the `bug_*` traces
listed in tools/formal/FINDINGS.md (#6, #7), and each is now a `regress_*` theorem.
Re-audited against 03f88d6c (2026-10-05), and caught up to be44ad4c: every
line number below is web/index.js at be44ad4c. Since 03f88d6c, bfe5d5c5 keeps
`renamedAway`, the names this session renamed a game away from
(`renameGame` adds the old name after its collision checks and deletes the
new one, 4858-4859, and deletes the old one again on a rollback, 4960, not
modelled as the rename is atomic here), and the pull's write segment skips
them (4503). be44ad4c releases a name wherever a game comes to hold it:
`applyRemoteRename` releases its target as it starts (4051), and
`bumpRecentIndex` releases its name on every call (6452: an import, a
download, a launch), not only a fresh import's. To say what the skip does,
the model now has the download pass's save write (`pullScan`, `pullSave`,
field `away`; Layer 2b's last section): no pull writes under such a name
(`pullSave_skips_away`), a save downloading during a rename no longer lands
under the old name (`regress_pull_after_rename_orphans_save`), no name
renamed away from ever holds a record here (`away_vacant`), and so every
save a pull lists for a game held here is written unless its delete is
queued (`pullSave_writes_held`). Catching up to 5ea4d552 found the two ways
a name came back unreleased before be44ad4c (another device's rename, a
download), now `regress_remote_rename_into_away_name_skips_saves`,
`regress_download_into_away_name_skips_saves`, `regress_away_not_vacant`.
The other changes since (`runPool`, `libraryUnchanged`, the token broker)
were already followed at 03f88d6c.

* `mergeLibrary` (web/index.js 3423-3507): the pure join of two libraries,
  modelled line for line (`mergeLibrary` below), including JS `Map` insertion
  order and the stable sorts, because tie-breaking depends on both. Fixed: a
  marker's move claims its new name (`claim`: the entry at `to` carries
  `imp >= r.ts`, 3473-3474) and spends a processed marker *from* that name
  (`done`, 3475).
* the protocol around it: `flushSyncInner` (3812-4040), `pullSyncInner`
  (4251-4599), `deleteGameEverywhere` (4722-4746), `renameGame` (4843-4977),
  `applyRemoteRename` (4048-4130), `bumpRecentIndex` (6448-6480) via import
  (`addRecentRom` 6495) and play (`touchRecent` 6514), and `downloadGame`
  (4619-4679). Every `await` that matters is an event boundary. Fixed: both
  commits re-merge the library they adopt with the device's library as it is
  *now*, in the same segment, under `updateRecent` (6294, flush 4014, pull
  4537), the one lock every "recent" read-modify-write goes through;
  `renameGame` stamps the renamed entry `imp: ts` (4950).
* Fixed after a two-device UI run (the Sync button, `runFullSync` 4601, is
  the `syncTap` event): the flush's upload pass asks the library it merged
  (3924-3928) and leaves a deleted game's keys off Drive, a renamed game's
  queued for the pull to move; the pull's commit queues the deletion of every
  Drive file of a game the library it adopts has deleted (4549-4556). Before,
  a device that had not pulled a delete put the game back on Drive for good.
* Since 2026-10-01 (da1d7c55) neither sync writes the library when the merge
  leaves it, to the byte, as the one copy it read (`libraryUnchanged` 3373:
  `readDriveLibrary` 3357 keeps the text when the listing had one copy; the
  flush skips its second listing and the write at 4003-4005, the pull its
  write at 4583). Modelled: `seen` is what the read read, and `flushKeep` /
  `pullKeep` are the commits' paths with no write, enabled only when the
  library equals `seen`. Both write paths stay enabled too (a copy written in
  another key order, by an older build, differs in text though not in
  content), so the model only gains behaviours: every theorem below covers
  the skip. `keep_leaves_drive` / `keep_eq_write`: a skip never changes
  Drive, and when Drive still holds what was read it is the write.

Layer 1 (pure merge) proves what *is* a semilattice (the recents join, the
tombstone join, the rename-marker join, and the whole merge on libraries
without rename markers, on timestamps), what survives a merge (tombstones,
markers), where outputs come from (no tombstone or marker is invented), and
that the whole merge, markers included, is idempotent (Layer 1d).

Layer 2 (protocol) models two devices and Drive with no compare-and-swap
(`driveUploadFile` 2784 sends no If-Match / revision precondition), proves the
Drive lost-update race only delays a tombstone, that no step drops a
tombstone a device holds except for a newer play or the person's own rename
or delete, and replays every finding's trace against the fixed code.

Results in one place:
* semilattice, no markers: `merge_comm_noren`, `merge_idem_noren`,
  `merge_assoc_ts_noren`, `merge_absorb_ts_noren`; marker join:
  `joinN_assoc`, `joinN_idem`, `joinN_comm_of_noTie`, `buildRen_sem`.
* merge, markers included: `merge_idem` (idempotent on every input, the order
  of every list included), via `merge_settled_out` + `merge_settled`;
  `merge_tomb_sub`, `merge_ren_sub`, `merge_tomb_survives`. Still refuted
  (not fixed here): `bug_merge_tie_not_comm`, `bug_merge_imp_not_assoc`.
  The pre-fix merge, kept as `mergeLibraryV1`: `bug_mergeV1_not_idempotent`
  (the finding) and `bug_mergeV1_chain_not_idempotent` (found by this model:
  the `renameGame` claim alone was not enough).
* generations (Layer 3, a game deleted and loaded again): `mergeName_gen0`
  (at generation 0 the merge is Layers 1-2's), `mergeName_tomb_beside_newer`,
  `mergeName_entry_survives`, `pullG_applies_current_gen`,
  `flushG_uploads_current_gen`; the finding `bug_reimport_gets_deleted_save`
  and its fixed trace `regress_reimport_keeps_deleted_save_aside`, with
  `regress_reimport_before_sync`.
* uploads and orphans: `flush_uploads_only_live`, `step_flushFiles_live`
  (a flush uploads nothing the library it merged deletes or renames away),
  `pull_queues_orphans`; traces `regress_sync_tap_after_remote_delete`,
  `regress_sync_tap_after_remote_rename`, `regress_orphans_removed`.
* protocol: `step_tombs`, `tomb_origin`, `tomb_lost_forever`,
  `step_other_dev`, `step_keeps_tomb`, `resync_reasserts_tomb`, `run_flush`,
  `rename_moves_everything`, `race_delays_tomb`.
* the unchanged library left unwritten: `keep_leaves_drive`,
  `keep_eq_write`, `pullKeep_eq_write`, `keep_spares_newer_write`.
* the pull's save writes (bfe5d5c5, be44ad4c): `pullSave_skips_away`,
  `away_vacant`, `pullSave_writes_held`; traces
  `regress_pull_after_rename_orphans_save`,
  `regress_remote_rename_into_away_name_skips_saves`,
  `regress_download_into_away_name_skips_saves`, `regress_away_not_vacant`.
* the save a pull replaces (Layer 4, `Keep`, 2bd23963 and 53a5d16c):
  `pull_write_keeps`, `refused_only_touched`, `no_keep_when_loaded`;
  `regress_unsent_save_replaced`, `synced_save_not_kept`,
  `regress_keep_refused_still_writes`, `regress_keep_without_write_drops_first`;
  open: `bug_second_replace_drops_first`, `bug_open_during_keep_drops_first`,
  `bug_restore_then_pull_drops_switch_back`, `bug_restore_during_pull_lost`.
* saves on Drive this device has never had (9b4be01fb): `unseen_stays` (no flush
  replaces or deletes one, whatever is queued, but by a delete or a rename queued of
  the file itself), `step_unseen_stays`, `flush_unseen_stays`,
  `renamed_unseen_stays`; traces `regress_added_file_takes_drive_save`,
  `obs_restored_where_a_second_rename_lands`; outside it,
  `obs_reset_before_pull_takes_drive_save`.
* a game restored from an export (0b731986b, 2e59bd5e6, fcf0c77cd, 9b4be01fb):
  `settle_restored` (after either sync's settling it is clear of Drive's, or
  held), `restored_never_over_drive`, `flush_spares_drive_copy` (a flush leaves
  Drive's files of its old name as they were), `held_blocks_no_other`,
  `own_uploads_not_anothers`, `commit_drops_marker`, `marker_goes_when_sent`,
  `marks_only_leave`; traces `restored_moves_aside`, `restored_keeps_name`,
  `restored_held_alone`, `restored_aside_from_later_write`,
  `regress_half_failed_flush`, `regress_saved_during_first_sync`,
  `regress_held_delete_takes_drive_copy`,
  `regress_restored_after_delete_moves_aside`,
  `regress_restored_after_rom_flush_takes_drive_copy`,
  `regress_restored_where_a_rename_lands`,
  `regress_moved_aside_onto_deleted_name`, `regress_clash_moved_onto_deleted_name`,
  `regress_renamed_onto_drives_name`; observed:
  `obs_restore_over_pulled_save_replaces`, `obs_restored_after_rename_moves_aside`.
* a rename of a game that never synced (fcf0c77cd, 1d3a4f36c):
  `rename_unsynced_spares_drive`, `rename_unsynced_no_marker`,
  `rename_unsynced_forgets`; traces `regress_sig_left_by_rename_hides_clash`, `regress_rename_restored_takes_drive_copy`,
  `regress_rename_restored_after_pull_takes_drive_copy`,
  `regress_rename_held_after_pull_takes_drive_copy`, `rename_during_flush`.
* open at 1d3a4f36c: a save lost, `bug_tile_renamed_onto_new_name_takes_save`,
  `bug_renamed_onto_new_name_takes_save`; a name left over,
  `bug_rename_leaves_listed_name`, `bug_second_rename_leaves_first_name`.
* the findings' traces, fixed: `regress_delete_during_flush`,
  `regress_delete_during_pull`, `regress_import_during_pull`,
  `regress_rename_during_pull`, `regress_rename_undo_settles` (a sync cycle is
  then a fixed point of the whole state), `regress_rename_undo_keeps_save`,
  `regress_rename_undo_recency`, `regress_rename_into_retired_name`,
  `regress_revived_chain`, `regress_merge_rename_into_vacated`.

## Abstractions (and why they do not affect the stated properties)

* Game names, timestamps, blobs are `Nat`. `imp = 0` is "no imp field";
  JS `e.ts || 0` / `e.imp || 0` make absent and 0 the same.
* JSON null/garbage filtering (`!e?.name`, non-array fields) is dropped:
  every modelled record is well formed.
* All devices share one clock `now` (Date.now()); real skew only adds cases.
* Per-game keys are two Drive kinds: 0 = `rom:`, 1 = `save:` (the saves,
  state and statemeta keys all behave like `save:` in every modelled branch but
  the upload pass's guard, 9b4be01fb below;
  `art:`/`frame:`/`stateauto:` (the session)/cheats are not needed for any
  stated property). The flush's hold-back of a session another device wrote
  unseen (3951-3963) is `WebState/Handoff`'s: it only leaves a session key
  queued and unsent.
* A flush's three queue passes (renames 3862-3885, deletes 3886-3907,
  uploads 3910-4001) are one event, deciding against Drive as it is at that
  moment; the delete-stamp outrank (`delTs`) is not modelled (it only drops
  deletes, never adds tombstones). The upload pass now runs up to
  `SYNC_PARALLEL` keys at once (`runPool` 2823), each key's checks and
  bookkeeping touching only its own queue entry, `sigs`, `rmt` and delete
  stamp, so the one atomic pass stands for any order of them. A ROM Drive
  already holds at this generation and whose bytes this device knows
  (3945-3949) leaves the queue unread: what `upFile` does with a present ROM.
* A pull's rename pass (one `dbMoveKeys` transaction per marker, 4271-4299)
  is one event. Of the per-game download pass (its downloads started ahead,
  `downloadAhead` 2841) only the saves' writes are modelled: `pullScan` is its
  listing of the local keys (`localSyncFiles` + `romsHere`, 4413-4416), and
  `pullSave d g` is one save's write segment, which may run at any time
  after it and before the commit (the download awaited before it is folded
  in: Drive's file is the one the pull listed). It writes only for a game
  whose ROM was here at the scan, and skips a key queued for deletion (4499)
  and a name renamed away (4503); its other checks (the game loaded or
  loading, unchanged on Drive, an older generation, the same bytes) only drop
  writes. Pictures, sessions and kept saves (the same write, other kinds) and
  the ROM byte budget are not modelled; nor are the setting riding the pull (`syncSaveHook` 4265)
  and the hand-off of the game in memory (4364-4408, `WebState/Handoff`).
  `renPending` (a link session blocking a migration) is never set, as no
  link session is modelled.
* `deleteGameEverywhere`, `renameGame`, import and play are atomic events:
  each writes "recent" (and the sync state) inside one `updateRecent`
  section, which the commits also take, so no commit interleaves with them.
* The flush trigger guard (`pendingCount() || tomb || ren`, 3820) is
  dropped: any save a player makes queues an upload, so a flush can always
  be triggered.
* A battery or session write with no launch (the 5 s autosave, and the one
  `runFullSync` now makes of the game in memory before it queues, 4603-4608)
  touches only the store and the upload queue, never "recent", tombstones or
  markers; `play` (a launch plus a save) is the event that writes "recent",
  and no stated property depends on the store beyond what `play` exercises.
* The "removed on another device" modal (`confirmTombstones` 5169) is the
  `restore` flag of `pullTombs`; the traces take "Continue". The wrappers
  `deleteGameAction` (2154) and `downloadGameAction` (2115, now through
  `fetchTileGame` 7189, which signs in and calls `downloadGame` once however
  many taps join it) add only an unload, a tile's progress and toasts.
  "Remove from this device" (`removeGameFromDevice` 4685) raises no
  tombstone and does not touch the library, so it is not an event here.
* The Drive listing is taken as complete and as holding one "library" file:
  `driveListAll` (2703) follows `nextPageToken`, and `driveListMap` /
  `readDriveLibrary` / `writeDriveLibrary` (3328-3387) merge every copy two
  devices created, write the oldest and delete the ones they merged. With
  more than one copy `libraryText` is not kept and the write always runs.
* Sessions (sign out / in, another account) are `DriveSession`'s: here one
  account throughout.

## Caught up to fe41c8ab (2026-12-15)

Line numbers above are be44ad4c's; what follows cites function names. Since
the last stamp:

* ROM name clashes (27c92fa0). `settleRomClashes` runs in both syncs once the
  listing and the library are read (the pull after `syncSaveHook`), before the
  merge: a ROM here whose key is not in `syncState.sigs` (never synced by this
  device), under a name Drive lists a ROM of another size or SHA-256 by
  (`driveListAll` now asks for `sha256Checksum`), is another game. It moves
  (`applyRemoteRename`) to the first numbered name no Drive ROM or progress,
  "recent" entry, local record or `restore:` marker holds, its "recent" entries renamed, its sigs
  dropped, and `markGameUpload` queues it; a refused move leaves it in
  `romClashHeld` for the round. The flush leaves a held game's keys queued
  and unsent, and since fcf0c77cd its deletes too; the pull neither downloads
  into it nor queues it as missing.
  Modelled: `settleDev`, `moveAside`, fields `sigs`, `held`, `blocked`
  (the environment refusing moves: `blockMoves`), the skips in
  `flushFilesDev`, `pullSaveDev`, `pullCommitDev`; sigs are kept where the
  code keeps them (the flush's processed keys, the pull's writes, a
  download; moved by both renames). Proved: `settle_leaves_no_clash` (right
  after the settling no unsynced ROM here clashes with the listing unless
  held), `flush_uploads_only_live` (now: nor a held game's),
  `pullSave_skips_held`; traces `clash_moves_aside` (the intended case),
  `clash_held_stays_put`. Found: `bug_remote_rename_lands_on_clash`. The
  settling runs before the pull's rename pass, which could bring a
  never-synced game here onto a name Drive holds another game's files by;
  the download pass of the same pull then wrote that game's save over it.
  Fixed 2026-12-16: the rename pass asks the same question of the ROM under
  the old name against Drive's under the new one (`renClash`) and moves a
  different game aside as the settling does (`pullRename`; a refused move
  holds it; the JS also keeps the marker pending for it, `renPending`, whose
  reconcile skip and old-name library entry are not modelled):
  `regress_remote_rename_lands_on_clash`, and
  `remote_rename_same_rom_unsynced` (the same file, never synced, still
  takes the rename).
* Replace (f7c1f56c): `addRecentRom(..., { replace })` and
  `bumpRecentIndex`'s `next` start the next generation; Layer 3's `replaceG`,
  trace `replace_supersedes_old_file`.
* Not modelled, and why it does not touch the properties: DS games were
  kept off Drive (`driveExcluded`, `driveLibraryOf`) until 2bd23963, below.
  `dbMoveKeys` drops the boot-read cache; `touchRecent` and
  `addRecentRom` clear a picture's blank mark; the pull settles the first
  listing's promise and can mark the loaded game's picture seen, and the
  flush holds back a never-synced picture (pictures are `Handoff`'s and
  `Thumbnails`'); Drive reads time out (a failed sync, `DriveSession`'s).
* Abstractions of the settling: it is folded into the merge segment, the
  flush settling against Drive's files at that moment (the flush keeps no
  listing here) and the pull against the listing it read; its own awaits
  (the key scan, each ROM's read and digest, each move) are not split, and
  `blocked` refuses every move on the device at once, where the JS refuses
  one game's (open in a link, loading) or one transaction's. The free name
  is the model's largest name plus one, not "Game (n)": free by the same
  tests. Drive is a map from key to file, so two devices that each list
  before the other's upload and both create `rom:<name>` (Drive keeps both;
  the next listing shows one) are not modelled: found by reading, see
  FINDINGS.md.

## Caught up to 2bd23963 (2026-12-16, "DS games sync to Drive")

* `driveExcluded` and `driveLibraryOf` are gone: `markUpload`,
  `runFullSync` and `writeDriveLibrary` take every game, so a DS game is a
  game like any other here, and the library Drive gets is the merged one
  (`libraryUnchanged` compares it with the text it read, as for every
  device). The flush's upload pass sends a DS game's ROM after the rest and
  not while a DS game runs: it stays queued, unsent, which is
  `DriveSession`'s (`ds_rom_never_dropped`); here the files pass is one
  event, and a ROM it holds back is a ROM not yet sent, as a held game's.
* The pull's save write: a save here whose bytes are neither the last
  synced (`sigs`) nor Drive's is first kept aside (`keepOldSave`, why
  "replaced", `kept: now`), then replaced, with a toast. `pullSaveDev` is
  unchanged by it (the keep writes `oldsave:<game>`, not a kind here, in
  the segments before the write segment, whose checks are as before). What
  the keep buys is Layer 4, `Keep`, a model of one game's save, its kept
  record and Drive's copies, with the pull's iteration split at its awaits
  (the download, the save's read, the keep's reads and put, the write
  segment), Restore split at its puts, and another device's saves and kept
  records (stamped by its own clock) landing on Drive at any time. `Code`
  runs the pull as before 2bd23963 (`noKeep`), at 2bd23963 (`keepNow`) and
  at 53a5d16c (`keepMax`, below); the properties are of `keepMax`.

## Followed to 53a5d16c (2026-12-16, "a save kept aside is kept whatever the record there says")

* `keepReplacedSave` (the pull, and `resumeMoment`, not modelled here)
  reads the kept record and stamps the keep `max(now, its kept + 1)`
  (`pullCur`, `stampOver`): no record, a clock ahead's included, outranks
  it. The pull asks for no keep for a game loaded or loading when the
  download ends (`pullTook`), and the write segment's check in the same
  segment then skips the write.
* Proved (`Keep`, 53a5d16c):
  - `pull_write_keeps`: when the write segment runs over a save Drive never
    held, and nothing but the pull wrote the save or the kept record since
    the pull read it (`touched`), the save is still the game's or it is the
    kept record's. No "unless refused" any more:
  - `refused_only_touched`: a keep is refused only when something else
    wrote in the window: Restore's record (stamped by its own clock read)
    landing between the keep's read of the record and `storeKeptRecord`'s.
    No other record lands meanwhile: a kept record from Drive comes down in
    another iteration of the pull (`pullKept`, only between iterations);
  - `no_keep_when_loaded`; `regress_unsent_save_replaced` (with
    `bug_unsent_save_replaced_v1`, the code before 2bd23963: the
    never-synced save the DS finding exposed, a GBA game's too;
    web/tests/sync-ds.test.mjs), `synced_save_not_kept`.
* Fixed by 53a5d16c (web/tests/sync-ds.test.mjs):
  - `regress_keep_refused_still_writes` (`bug_keep_refused_still_writes_v1`
    at 2bd23963): a kept record stamped ahead of this clock refused the
    keep, and the write segment wrote over the save all the same, with no
    toast;
  - `regress_keep_without_write_drops_first`
    (`bug_keep_without_write_drops_first_v1`): the game opened during the
    download; the keep (which did not ask) dropped the kept save before,
    then the write segment skipped the loaded game.
* Still open, there being one kept record per game and a keep's stamp past
  whatever is there:
  - `bug_second_replace_drops_first`: a second replacement keeps the second
    unsent save over the first, which is then nowhere (here, nor on Drive
    once the record syncs); reproduced against web/index.js;
  - `bug_open_during_keep_drops_first`: what is left of the fixed case: the
    game opened during the keep's own IndexedDB requests (the save's read,
    the record's two reads, its put), after the check at the download's
    end, is seen only by the write segment, which skips the write after the
    keep has dropped the record before. A window of four requests; not
    reproduced;
  - `bug_restore_then_pull_drops_switch_back`: a Restore during the pull's
    download keeps the save it switched away from; the pull keeps the
    restored one over it; reproduced;
  - `bug_restore_during_pull_lost`: a Restore whose put of the save lands
    between the pull's read and its write: the write segment asks nothing
    of the save it read, and the restored save is gone (a window of two
    IndexedDB requests; not reproduced).
* Abstractions of `Keep`: bytes are numbers, a save's sig its bytes; the
  game is unloaded at the pull's first check, and asked again at the
  download's end (53a5d16c) and in the write segment (`loaded`); the pull's
  other skips (unchanged on Drive, an older generation, a delete queued,
  renamed away) only drop iterations or writes; the oldsave download
  (`pullKept`) and the flush's sends run only between pull iterations
  (`runExclusive`, one file at a time); Restore's reads are one event, its
  two puts two more; `convertStaleGame` and the older-generation path also
  keep a save ("deleted", stamped with a time from the past) and are not
  modelled: they run in other iterations or syncs, and a record they leave
  is one more record the next keep stamps past. Play in the window
  (`touched`) needs the game loaded and let go within the keep's requests.

## Followed to 0b731986b (Save Center restores), 2e59bd5e6 (`hasDriveProgress`'s `rmt`) and 62a2953bf

* `restoreProgress` puts an export's progress into a game whose ROM is here, and
  when this device has never synced that ROM (`rom:` not in `sigs`) a
  `restore:<game>` marker with it, in the same transaction. An export says
  nothing of the account, so the same ROM is no proof that Drive's progress is
  this game's. Events `restore`, and `reset` for the deletes a restore (or Reset
  Save Data) queues; field `marks`.
* `settleRomClashes` settles the marked games first. One whose name Drive holds
  progress by, or the library deletes, renames away or holds at a newer
  generation, or Drive holds another ROM by, moves aside as a clash does, its marker with it. One that cannot
  move is held for the round like any clash (`romClashHeld`), with a toast, and
  nothing else waits: the flush goes on.
* "Drive holds progress" leaves out a file whose `modifiedTime` is the one this
  device recorded (`syncState.rmt`): this device put it there, or took it from
  there and then asked the player before a restore replaced it. Without that, a
  flush that got the save up and not the state (`flushHalf`), or a save made
  while the first sync ran, left the marker up beside this game's own upload, and
  the next sync moved the game away from it. A numbered name is asked for without
  `rmt`: any file there takes it.
* The marker goes in the flush's commit, for a game the settling left clear, with
  something queued when the uploads began and nothing after (`rest`, `queued`).
  Never in a pull. `downloadGame` refuses a marked game.
* Proved, of Drive's files `j` of a marked game's name: one this device did not
  leave there is still there, bytes and all, after the flush's passes, whether
  the game moved, was held or kept its name (`restored_never_over_drive`,
  `flush_spares_drive_copy`). Premises: no queued rename names `j`, and, `j` a
  ROM, no queued delete.
* Abstractions: the generation test (`libGen`) is left out, as generations are
  Layer 3's; the restore is one event (it runs on the `runExclusive` chain, its
  put retried for room); a reset or restore over a game stands for a single
  delete of the save (`gone` are states, which behave like it here); a restore's
  kept save is `Keep`'s kind of record, no kind here; a queued save goes up
  whatever its `sigs` (`upFile`), where the code skips one it has sent before; a
  file renamed on Drive keeps its place in `rmt`, where the code records its new
  stamp.
* Both renames also end a session still being stored under the old name
  (`retireSession`, 62a2953bf): sessions are no kind here.

## Followed to fcf0c77cd (a game that never synced and the account's of its name)

* `renameGame` asks whether Drive's files of the old name are this game's (`ours`),
  as its transaction starts. If not, nothing of the rename goes to Drive: no
  `queueRen`, no marker, the tombstone of the old name kept; the queued uploads take
  the new name, the queued deletes of the old one go unless it is tombstoned here,
  and the old name leaves `renamedAway`. Modelled in `renameDev`, field `listing`.
  Proved: a rename that is not `ours` leaves every Drive file of the old name as it
  was (`rename_unsynced_spares_drive`) and raises no marker.
* The flush's delete pass passes by a held game's keys, which stay queued
  (`delNow`, `delKept`).
* `settleRomClashes` asks `stale` of the library read merged with this device's
  own, made once before the first game: an entry added since the delete or the
  rename overrules it.
* Abstractions: `listing` keeps the names alone, and takes on the flush's own
  changes once its passes are done (one event here).

## Followed to 9b4be01fb (no save on Drive is replaced by one that never saw it)

* `restoreProgress` sets the marker always (`restoreDev`).
* `ours` is that the device holds no record of the game, or `sigs` has its ROM and no
  marker stands, or `sigs` has some of its progress, or the listing of a sync under
  way has none of its names. `rmt` is not asked: a pull writes one for every ROM
  listed. Nor are pictures, which a pull brings down for games not here (no kind).
* `settleRomClashes` looks for progress in the listing as the queued renames will leave
  it (`renamedFiles`), and every move asks the merged library for its free name, the
  pull's own (`pullRename`) that pull's. The account's entry of the old name is added
  here by the move (`theirs`), so `renameGame` refuses the name before the next pull.
* `uploadOne` leaves queued a save under a key Drive has and neither `sigs` nor `rmt`
  knows (`unseen`), and a pull follows the flush (`DriveSession`'s `saveHeld`).
* Proved: `unseen_stays` and what follows it, above. Its premises are the exceptions:
  a delete queued of the file, a rename queued of it, a key `sigs` or `rmt` has.
* Open, both replayed: a name another device added since this one's last pull is no
  name for `renameGame`, which works offline, to refuse, and the flush's rename pass
  takes two names on Drive for the same rename made elsewhere and deletes the files of
  the old one: `bug_tile_renamed_onto_new_name_takes_save`,
  `bug_renamed_onto_new_name_takes_save`.
* Open: a reset is of the name, so one made before the first pull deletes the account's
  save, unseen here (`obs_reset_before_pull_takes_drive_save`): a delete asked for.
* Open: a rename that is not `ours` raises no marker, so a name the library had from
  here stays as a tile with no file (`bug_rename_leaves_listed_name`,
  `bug_second_rename_leaves_first_name`): nothing is lost.
* A save state is not held back. The guard asks of `save` and `save2`; `kind` 1 here
  stands for states too, so `unseen_stays` says more of a state than the code does.
  Replayed: the file of a game only on Drive is added, a state saved in a slot the
  account has one in, and the flush writes over the account's. Open: a pull keeps no
  copy of a state it replaces, so a state held back would only be lost here instead.
* Abstractions: `theirs`' generation is not kept (Layer 3's); the pull after the flush
  is the ordinary pull, free to come at any time; what it does with the save held
  (kept aside, or Switch offered in a game being played) is `Keep`'s and `Handoff`'s.

## Followed to 1d3a4f36c

* A rename that is not `ours` drops `sigs` and `rmt` of every key of the old name
  (`rename_unsynced_forgets`): they were of the account's game, and hid the clash with
  the next ROM added under that name (`regress_sig_left_by_rename_hides_clash`,
  replayed).
-/

namespace WebState.DriveLibrary

/-! ## Records -/

/-- A `recents` entry `{ name, ts, imp? }`. -/
structure Entry where
  name : Nat
  ts : Nat
  imp : Nat
deriving DecidableEq, Repr

/-- A tombstone `{ name, ts }`. -/
structure Tomb where
  name : Nat
  ts : Nat
deriving DecidableEq, Repr

/-- A rename marker `{ from, to, ts }`. -/
structure Ren where
  src : Nat
  dst : Nat
  ts : Nat
deriving DecidableEq, Repr

/-- The Drive file "library": `{ recents, tomb, ren }` (web/index.js 3360-3364, as `readDriveLibrary` reads it). -/
structure Lib where
  recents : List Entry
  tomb : List Tomb
  ren : List Ren
deriving DecidableEq, Repr

def Lib.empty : Lib := ⟨[], [], []⟩

/-! ## JS `Map` with insertion order -/

/-- A JS `Map` keyed by name: the key list in insertion order plus lookup. -/
structure JMap (V : Type) where
  keys : List Nat
  get : Nat → Option V

namespace JMap
variable {V : Type}

def empty : JMap V := ⟨[], fun _ => none⟩

/-- `Map.prototype.set`: an existing key keeps its position. -/
def set (m : JMap V) (k : Nat) (v : V) : JMap V :=
  ⟨if (m.get k).isSome then m.keys else m.keys ++ [k],
   fun n => if n = k then some v else m.get n⟩

/-- `Map.prototype.delete`. -/
def del (m : JMap V) (k : Nat) : JMap V :=
  ⟨m.keys.filter (fun n => n != k), fun n => if n = k then none else m.get n⟩

/-- `[...m.values()]`. -/
def values (m : JMap V) : List V := m.keys.filterMap m.get

@[simp] theorem get_empty (n : Nat) : (empty : JMap V).get n = none := rfl
@[simp] theorem get_set (m : JMap V) (k n : Nat) (v : V) :
    (m.set k v).get n = if n = k then some v else m.get n := rfl
@[simp] theorem get_del (m : JMap V) (k n : Nat) :
    (m.del k).get n = if n = k then none else m.get n := rfl

/-- Well formed: every bound key is listed once, every listed key is bound. -/
def WF (m : JMap V) : Prop :=
  m.keys.Nodup ∧ ∀ n, (m.get n).isSome = true ↔ n ∈ m.keys

theorem wf_empty : (empty : JMap V).WF := by
  refine ⟨List.nodup_nil, ?_⟩
  intro n; simp [empty]

theorem wf_set {m : JMap V} (h : m.WF) (k : Nat) (v : V) : (m.set k v).WF := by
  obtain ⟨hnd, hmem⟩ := h
  refine ⟨?_, ?_⟩
  · simp only [set]
    split
    · exact hnd
    · rename_i hk
      rw [List.nodup_append]
      refine ⟨hnd, List.nodup_cons.2 ⟨List.not_mem_nil, List.nodup_nil⟩, ?_⟩
      intro a ha b hb
      simp at hb
      subst hb
      intro hab; subst hab
      exact hk ((hmem a).2 ha)
  · intro n
    simp only [set]
    by_cases hn : n = k
    · subst hn; simp
      split
      · rename_i hs; exact (hmem n).1 hs
      · simp
    · simp [hn]
      split
      · exact hmem n
      · rw [hmem n]; simp [hn]

theorem wf_del {m : JMap V} (h : m.WF) (k : Nat) : (m.del k).WF := by
  obtain ⟨hnd, hmem⟩ := h
  refine ⟨hnd.filter _, ?_⟩
  intro n
  by_cases hn : n = k
  · subst hn; simp [del]
  · simp [del, hn, hmem n]

theorem mem_values {m : JMap V} {x : V} (hx : x ∈ m.values) : ∃ n, m.get n = some x := by
  simp only [values, List.mem_filterMap] at hx
  obtain ⟨n, _, h⟩ := hx
  exact ⟨n, h⟩

theorem values_of_get {m : JMap V} (h : m.WF) {n : Nat} {x : V} (hx : m.get n = some x) :
    x ∈ m.values := by
  simp only [values, List.mem_filterMap]
  exact ⟨n, (h.2 n).1 (by simp [hx]), hx⟩

end JMap

/-! ## Stable sorts (`Array.prototype.sort` is stable since ES2019) -/

/-- Insert for the descending sort `(x, y) => y.ts - x.ts` (web/index.js 3503). -/
def insDesc (x : Entry) : List Entry → List Entry
  | [] => [x]
  | y :: ys => if y.ts ≤ x.ts then x :: y :: ys else y :: insDesc x ys

def sortDesc (l : List Entry) : List Entry := l.foldr insDesc []

/-- Insert for the ascending sort `(x, y) => x.ts - y.ts` (web/index.js 3450). -/
def insAsc (x : Ren) : List Ren → List Ren
  | [] => [x]
  | y :: ys => if x.ts ≤ y.ts then x :: y :: ys else y :: insAsc x ys

def sortAsc (l : List Ren) : List Ren := l.foldr insAsc []

theorem mem_insDesc {x y : Entry} {l : List Entry} : y ∈ insDesc x l ↔ y = x ∨ y ∈ l := by
  induction l with
  | nil => simp [insDesc]
  | cons z zs ih =>
    simp only [insDesc]; split <;> simp [ih, or_left_comm]

theorem mem_sortDesc {y : Entry} {l : List Entry} : y ∈ sortDesc l ↔ y ∈ l := by
  induction l with
  | nil => simp [sortDesc]
  | cons z zs ih =>
    simp only [sortDesc, List.foldr] at *
    rw [mem_insDesc, ih]; simp

theorem mem_insAsc {x y : Ren} {l : List Ren} : y ∈ insAsc x l ↔ y = x ∨ y ∈ l := by
  induction l with
  | nil => simp [insAsc]
  | cons z zs ih =>
    simp only [insAsc]; split <;> simp [ih, or_left_comm]

theorem mem_sortAsc {y : Ren} {l : List Ren} : y ∈ sortAsc l ↔ y ∈ l := by
  induction l with
  | nil => simp [sortAsc]
  | cons z zs ih =>
    simp only [sortAsc, List.foldr] at *
    rw [mem_insAsc, ih]; simp

/-- A fold whose step is right-commutative does not see the descending sort. -/
theorem foldl_insDesc {β : Type} (f : β → Entry → β)
    (hf : ∀ b x y, f (f b x) y = f (f b y) x) (x : Entry) :
    ∀ (l : List Entry) (b : β), (insDesc x l).foldl f b = (x :: l).foldl f b := by
  intro l
  induction l with
  | nil => intro b; rfl
  | cons y ys ih =>
    intro b
    simp only [insDesc]
    split
    · rfl
    · simp only [List.foldl]
      rw [ih]; simp only [List.foldl]; rw [hf]

theorem foldl_sortDesc {β : Type} (f : β → Entry → β)
    (hf : ∀ b x y, f (f b x) y = f (f b y) x) :
    ∀ (l : List Entry) (b : β), (sortDesc l).foldl f b = l.foldl f b := by
  intro l
  induction l with
  | nil => intro b; rfl
  | cons y ys ih =>
    intro b
    show (insDesc y (sortDesc ys)).foldl f b = _
    rw [foldl_insDesc f hf]
    simp only [List.foldl]
    exact ih _

/-! ## `mergeLibrary` (web/index.js 3423-3507), line for line -/

/-- One pass of the recents loop (3425-3438): the newest play wins the entry;
the newest import claim from either side is kept alongside it. -/
def recStep (m : JMap Entry) (e : Entry) : JMap Entry :=
  let prev := m.get e.name
  let imp := max (match prev with | some p => p.imp | none => 0) e.imp
  let m1 := match prev with
    | none => m.set e.name ⟨e.name, e.ts, 0⟩
    | some p => if e.ts > p.ts then m.set e.name ⟨e.name, e.ts, 0⟩ else m
  if imp ≠ 0 then
    match m1.get e.name with
    | some x => m1.set e.name { x with imp := imp }
    | none => m1
  else m1

/-- The marker loop (3440-3447): newest marker per old name wins; a tie keeps
the one seen first. Self-renames are skipped. -/
def renStep (m : JMap Ren) (r : Ren) : JMap Ren :=
  if r.src = r.dst then m else
  match m.get r.src with
  | none => m.set r.src r
  | some p => if r.ts > p.ts then m.set r.src r else m

/-- The claim a rename makes on its new name: whatever holds `n` carries an
import mark no older than `ts` (`if (r.ts > (at.imp || 0)) at.imp = r.ts`). -/
def claim (m : JMap Entry) (n ts : Nat) : JMap Entry :=
  match m.get n with
  | some x => if ts > x.imp then m.set n { x with imp := ts } else m
  | none => m

/-- One marker applied, oldest first. The state is the entries, the surviving
markers, and the old names whose markers have been processed (`done`).
`reimported` spends the marker. A move claims the new name (`claim`) and
spends a processed marker *from* the new name: that rename's game left the
name before this one arrived. -/
def applyRen (st : JMap Entry × JMap Ren × List Nat) (r : Ren) : JMap Entry × JMap Ren × List Nat :=
  match st.1.get r.src with
  | none => (st.1, st.2.1, st.2.2 ++ [r.src])
  | some e =>
    if e.imp > r.ts then (st.1, st.2.1.del r.src, st.2.2 ++ [r.src])
    else
      let bn := st.1.del r.src
      let bn' := match bn.get r.dst with
        | none => bn.set r.dst ⟨r.dst, e.ts, e.imp⟩
        | some t => if t.ts < e.ts then bn.set r.dst ⟨r.dst, e.ts, e.imp⟩ else bn
      (claim bn' r.dst r.ts, if r.dst ∈ st.2.2 then st.2.1.del r.dst else st.2.1, st.2.2 ++ [r.src])

/-- The tombstone loop (3480-3489): newest per name, a tie keeps the first. -/
def tombStep (m : JMap Tomb) (t : Tomb) : JMap Tomb :=
  match m.get t.name with
  | none => m.set t.name t
  | some p => if t.ts > p.ts then m.set t.name t else m

/-- The prune loop (3490-3501): a newer entry supersedes the tombstone,
otherwise the tombstone removes the entry. -/
def pruneStep (st : JMap Entry × JMap Tomb) (n : Nat) : JMap Entry × JMap Tomb :=
  match st.2.get n with
  | none => st
  | some t =>
    match st.1.get n with
    | some e => if e.ts > t.ts then (st.1, st.2.del n) else (st.1.del n, st.2)
    | none => (st.1.del n, st.2)

def buildRecents (l : List Entry) : JMap Entry := l.foldl recStep JMap.empty
def buildRen (l : List Ren) : JMap Ren := l.foldl renStep JMap.empty
def buildTomb (l : List Tomb) : JMap Tomb := l.foldl tombStep JMap.empty

/-- The recents after the markers have been applied, and the surviving markers. -/
def afterRen (a b : Lib) : JMap Entry × JMap Ren :=
  let rm := buildRen (a.ren ++ b.ren)
  let res := (sortAsc rm.values).foldl applyRen (buildRecents (a.recents ++ b.recents), rm, [])
  (res.1, res.2.1)

def afterPrune (a b : Lib) : JMap Entry × JMap Tomb :=
  let tm := buildTomb (a.tomb ++ b.tomb)
  tm.keys.foldl pruneStep ((afterRen a b).1, tm)

/-- `mergeLibrary(a, b)`. -/
def mergeLibrary (a b : Lib) : Lib :=
  ⟨sortDesc (afterPrune a b).1.values, (afterPrune a b).2.values, (afterRen a b).2.values⟩


/-! ## Layer 1a: what the merge means, name by name

`semR l n` is what a list of recents entries says about name `n`: the newest
`ts` and the newest `imp` among entries named `n` (none if there are none).
`semT` is the same for tombstones. These are the *meanings* the JS maps
compute; the lemmas below show `recStep`/`tombStep` compute exactly them. -/

/-- Join of two `(ts, imp)` claims: componentwise max. -/
def joinO : Option (Nat × Nat) → Option (Nat × Nat) → Option (Nat × Nat)
  | none, y => y
  | x, none => x
  | some p, some q => some (max p.1 q.1, max p.2 q.2)

def semStep (n : Nat) (acc : Option (Nat × Nat)) (e : Entry) : Option (Nat × Nat) :=
  if e.name = n then joinO acc (some (e.ts, e.imp)) else acc

def semR (l : List Entry) (n : Nat) : Option (Nat × Nat) := l.foldl (semStep n) none

def projE (x : Option Entry) : Option (Nat × Nat) := x.map (fun e => (e.ts, e.imp))

/-- Join of two tombstone claims: max. -/
def joinT : Option Nat → Option Nat → Option Nat
  | none, y => y
  | x, none => x
  | some p, some q => some (max p q)

def semTStep (n : Nat) (acc : Option Nat) (t : Tomb) : Option Nat :=
  if t.name = n then joinT acc (some t.ts) else acc

def semT (l : List Tomb) (n : Nat) : Option Nat := l.foldl (semTStep n) none

def projT (x : Option Tomb) : Option Nat := x.map (·.ts)

theorem joinO_comm (x y : Option (Nat × Nat)) : joinO x y = joinO y x := by
  rcases x with _ | ⟨a, b⟩ <;> rcases y with _ | ⟨c, d⟩ <;> simp [joinO, Nat.max_comm]

theorem joinO_assoc (x y z : Option (Nat × Nat)) :
    joinO (joinO x y) z = joinO x (joinO y z) := by
  rcases x with _ | ⟨a, b⟩ <;> rcases y with _ | ⟨c, d⟩ <;> rcases z with _ | ⟨e, f⟩ <;>
    simp [joinO, Nat.max_assoc]

theorem joinO_idem (x : Option (Nat × Nat)) : joinO x x = x := by
  rcases x with _ | ⟨a, b⟩ <;> simp [joinO]

@[simp] theorem joinO_none_left (x : Option (Nat × Nat)) : joinO none x = x := by
  cases x <;> rfl
@[simp] theorem joinO_none_right (x : Option (Nat × Nat)) : joinO x none = x := by
  cases x <;> rfl

theorem joinT_comm (x y : Option Nat) : joinT x y = joinT y x := by
  rcases x with _ | a <;> rcases y with _ | c <;> simp [joinT, Nat.max_comm]

theorem joinT_assoc (x y z : Option Nat) : joinT (joinT x y) z = joinT x (joinT y z) := by
  rcases x with _ | a <;> rcases y with _ | c <;> rcases z with _ | e <;>
    simp [joinT, Nat.max_assoc]

theorem joinT_idem (x : Option Nat) : joinT x x = x := by
  rcases x with _ | a <;> simp [joinT]

@[simp] theorem joinT_none_left (x : Option Nat) : joinT none x = x := by cases x <;> rfl
@[simp] theorem joinT_none_right (x : Option Nat) : joinT x none = x := by cases x <;> rfl

/-- Names stored in a map match their keys. -/
def KeyOK {V : Type} (key : V → Nat) (m : JMap V) : Prop := ∀ k x, m.get k = some x → key x = k
abbrev NameOK (m : JMap Entry) : Prop := KeyOK Entry.name m

theorem keyOK_empty {V : Type} (key : V → Nat) : KeyOK key (JMap.empty : JMap V) := by
  intro k x h; simp at h

theorem keyOK_del {V : Type} {key : V → Nat} {m : JMap V} (h : KeyOK key m) (k : Nat) :
    KeyOK key (m.del k) := by
  intro n x hx
  by_cases hn : n = k <;> simp [hn] at hx
  exact h _ _ hx

theorem keyOK_set {V : Type} {key : V → Nat} {m : JMap V} (h : KeyOK key m) (k : Nat) (v : V)
    (hv : key v = k) : KeyOK key (m.set k v) := by
  intro n x hx
  by_cases hn : n = k <;> simp [hn] at hx
  · subst hx; exact hn ▸ hv
  · exact h _ _ hx

theorem recStep_get (m : JMap Entry) (e : Entry) (n : Nat) :
    projE ((recStep m e).get n) = semStep n (projE (m.get n)) e := by
  unfold recStep semStep
  cases hm : m.get e.name with
  | none =>
    by_cases hn : e.name = n
    · subst hn
      by_cases hi : e.imp = 0 <;> simp [hm, hi, projE, joinO]
    · have : n ≠ e.name := fun h => hn h.symm
      by_cases hi : e.imp = 0 <;> simp [hi, this, hn]
  | some p =>
    by_cases hn : e.name = n
    · subst hn
      by_cases hlt : e.ts > p.ts
      · by_cases hi : max p.imp e.imp = 0
        · simp [hm, hi, hlt, projE, joinO]; omega
        · simp [hm, hi, hlt, projE, joinO]; omega
      · by_cases hi : max p.imp e.imp = 0
        · simp [hm, hi, hlt, projE, joinO]; omega
        · simp [hm, hi, hlt, projE, joinO]; omega
    · have : n ≠ e.name := fun h => hn h.symm
      by_cases hlt : e.ts > p.ts <;> by_cases hi : max p.imp e.imp = 0 <;>
        simp [hm, hi, hlt, this, hn]

theorem recStep_nameOK {m : JMap Entry} (h : NameOK m) (e : Entry) : NameOK (recStep m e) := by
  intro k x hx
  unfold recStep at hx
  cases hm : m.get e.name with
  | none =>
    by_cases hi : e.imp = 0 <;> by_cases hk : k = e.name <;> simp [hm, hi, hk] at hx <;>
      first | (subst hx; simp [hk]) | exact h k x hx
  | some p =>
    by_cases hlt : e.ts > p.ts <;> by_cases hi : max p.imp e.imp = 0 <;>
      by_cases hk : k = e.name <;> simp [hm, hi, hlt, hk] at hx <;>
      first | (subst hx; simp [hk]) | exact h k x hx | (rw [← hx]; simp [hk]) |
        (subst hk; rw [← hx]; exact h _ _ hm) | (subst hk; exact h _ _ (hm ▸ hx ▸ rfl)) |
        (subst hk; obtain ⟨y, hy, rfl⟩ := hx; simp [h _ _ hy]) | exact h _ _ hm
    all_goals exact h _ _ hm

theorem recStep_wf {m : JMap Entry} (h : m.WF) (e : Entry) : (recStep m e).WF := by
  unfold recStep
  simp only
  repeat' split
  all_goals (repeat' apply JMap.wf_set)
  all_goals exact h

theorem foldl_recStep_get (l : List Entry) : ∀ (m : JMap Entry) (n : Nat),
    projE ((l.foldl recStep m).get n) = l.foldl (semStep n) (projE (m.get n)) := by
  induction l with
  | nil => intro m n; rfl
  | cons e l ih => intro m n; simp only [List.foldl]; rw [ih, recStep_get]

theorem foldl_recStep_wf (l : List Entry) : ∀ (m : JMap Entry), m.WF → NameOK m →
    (l.foldl recStep m).WF ∧ NameOK (l.foldl recStep m) := by
  induction l with
  | nil => intro m h1 h2; exact ⟨h1, h2⟩
  | cons e l ih => intro m h1 h2; exact ih _ (recStep_wf h1 e) (recStep_nameOK h2 e)

theorem foldl_semStep (n : Nat) (l : List Entry) :
    ∀ acc, l.foldl (semStep n) acc = joinO acc (semR l n) := by
  induction l with
  | nil => intro acc; simp [semR]
  | cons e l ih =>
    intro acc
    simp only [semR, List.foldl]
    rw [ih (semStep n acc e), ih (semStep n none e)]
    unfold semStep; split <;> simp [joinO_assoc]

theorem semR_append (a b : List Entry) (n : Nat) :
    semR (a ++ b) n = joinO (semR a n) (semR b n) := by
  simp only [semR, List.foldl_append]
  exact foldl_semStep n b _

theorem semStep_rc (n : Nat) (b : Option (Nat × Nat)) (x y : Entry) :
    semStep n (semStep n b x) y = semStep n (semStep n b y) x := by
  unfold semStep
  by_cases hx : x.name = n <;> by_cases hy : y.name = n <;> simp [hx, hy]
  rw [joinO_assoc, joinO_comm (some (x.ts, x.imp)), ← joinO_assoc]

theorem foldl_filterMap_semStep (g : Nat → Option Entry) (n : Nat) :
    ∀ (L : List Nat), L.Nodup → (∀ k x, g k = some x → x.name = k) → ∀ acc,
      (L.filterMap g).foldl (semStep n) acc = if n ∈ L then joinO acc (projE (g n)) else acc := by
  intro L
  induction L with
  | nil => intro _ _ acc; simp
  | cons k ks ih =>
    intro hnd hg acc
    have hk : k ∉ ks := (List.nodup_cons.1 hnd).1
    have hnd' := (List.nodup_cons.1 hnd).2
    cases hgk : g k with
    | none =>
      simp only [List.filterMap_cons, hgk]
      rw [ih hnd' hg]
      by_cases hn : n = k
      · subst hn; simp [hk, hgk, projE]
      · simp [hn]
    | some x =>
      simp only [List.filterMap_cons, hgk, List.foldl]
      rw [ih hnd' hg]
      have hxn := hg k x hgk
      by_cases hn : n = k
      · subst hn; simp [hk, hgk, projE, semStep, hxn]
      · have : x.name ≠ n := by rw [hxn]; exact fun h => hn h.symm
        simp [hn, semStep, this]

theorem semR_values {m : JMap Entry} (hw : m.WF) (hn : NameOK m) (n : Nat) :
    semR m.values n = projE (m.get n) := by
  unfold semR JMap.values
  rw [foldl_filterMap_semStep m.get n m.keys hw.1 hn]
  split
  · simp
  · rename_i hk
    have : m.get n = none := by
      cases h : m.get n with
      | none => rfl
      | some v => exact absurd ((hw.2 n).1 (by simp [h])) hk
    simp [this, projE]

theorem semR_sortDesc (l : List Entry) (n : Nat) : semR (sortDesc l) n = semR l n := by
  unfold semR
  exact foldl_sortDesc (semStep n) (semStep_rc n) l none

/-! ### Tombstones, the same way -/

theorem tombStep_get (m : JMap Tomb) (t : Tomb) (n : Nat) :
    projT ((tombStep m t).get n) = semTStep n (projT (m.get n)) t := by
  unfold tombStep semTStep
  cases hm : m.get t.name with
  | none =>
    by_cases hn : t.name = n
    · subst hn; simp [hm, projT]
    · have : n ≠ t.name := fun h => hn h.symm
      simp [this, hn]
  | some p =>
    by_cases hn : t.name = n
    · subst hn
      by_cases hlt : t.ts > p.ts
      · simp [hm, hlt, projT, joinT]; omega
      · simp [hm, hlt, projT, joinT]; omega
    · have : n ≠ t.name := fun h => hn h.symm
      by_cases hlt : t.ts > p.ts <;> simp [hlt, this, hn]

theorem tombStep_ok {m : JMap Tomb} (h1 : m.WF) (h2 : KeyOK Tomb.name m) (t : Tomb) :
    (tombStep m t).WF ∧ KeyOK Tomb.name (tombStep m t) := by
  unfold tombStep
  split
  · exact ⟨JMap.wf_set h1 _ _, keyOK_set h2 _ _ rfl⟩
  · split
    · exact ⟨JMap.wf_set h1 _ _, keyOK_set h2 _ _ rfl⟩
    · exact ⟨h1, h2⟩

theorem foldl_tombStep (l : List Tomb) : ∀ (m : JMap Tomb) (n : Nat),
    projT ((l.foldl tombStep m).get n) = l.foldl (semTStep n) (projT (m.get n)) := by
  induction l with
  | nil => intro m n; rfl
  | cons e l ih => intro m n; simp only [List.foldl]; rw [ih, tombStep_get]

theorem foldl_tombStep_ok (l : List Tomb) : ∀ (m : JMap Tomb), m.WF → KeyOK Tomb.name m →
    (l.foldl tombStep m).WF ∧ KeyOK Tomb.name (l.foldl tombStep m) := by
  induction l with
  | nil => intro m h1 h2; exact ⟨h1, h2⟩
  | cons e l ih =>
    intro m h1 h2
    obtain ⟨a, b⟩ := tombStep_ok h1 h2 e
    exact ih _ a b

theorem foldl_semTStep (n : Nat) (l : List Tomb) :
    ∀ acc, l.foldl (semTStep n) acc = joinT acc (semT l n) := by
  induction l with
  | nil => intro acc; simp [semT]
  | cons e l ih =>
    intro acc
    simp only [semT, List.foldl]
    rw [ih (semTStep n acc e), ih (semTStep n none e)]
    unfold semTStep; split <;> simp [joinT_assoc]

theorem semT_append (a b : List Tomb) (n : Nat) :
    semT (a ++ b) n = joinT (semT a n) (semT b n) := by
  simp only [semT, List.foldl_append]
  exact foldl_semTStep n b _

theorem foldl_filterMap_semTStep (g : Nat → Option Tomb) (n : Nat) :
    ∀ (L : List Nat), L.Nodup → (∀ k x, g k = some x → x.name = k) → ∀ acc,
      (L.filterMap g).foldl (semTStep n) acc = if n ∈ L then joinT acc (projT (g n)) else acc := by
  intro L
  induction L with
  | nil => intro _ _ acc; simp
  | cons k ks ih =>
    intro hnd hg acc
    have hk : k ∉ ks := (List.nodup_cons.1 hnd).1
    have hnd' := (List.nodup_cons.1 hnd).2
    cases hgk : g k with
    | none =>
      simp only [List.filterMap_cons, hgk]
      rw [ih hnd' hg]
      by_cases hn : n = k
      · subst hn; simp [hk, hgk, projT]
      · simp [hn]
    | some x =>
      simp only [List.filterMap_cons, hgk, List.foldl]
      rw [ih hnd' hg]
      have hxn := hg k x hgk
      by_cases hn : n = k
      · subst hn; simp [hk, hgk, projT, semTStep, hxn]
      · have : x.name ≠ n := by rw [hxn]; exact fun h => hn h.symm
        simp [hn, semTStep, this]

theorem semT_values {m : JMap Tomb} (hw : m.WF) (hn : KeyOK Tomb.name m) (n : Nat) :
    semT m.values n = projT (m.get n) := by
  unfold semT JMap.values
  rw [foldl_filterMap_semTStep m.get n m.keys hw.1 hn]
  split
  · simp
  · rename_i hk
    have : m.get n = none := by
      cases h : m.get n with
      | none => rfl
      | some v => exact absurd ((hw.2 n).1 (by simp [h])) hk
    simp [this, projT]

/-! ### The prune loop, name by name -/

def pruneAt (e : Option Entry) (t : Option Tomb) : Option Entry × Option Tomb :=
  match t with
  | none => (e, none)
  | some tt =>
    match e with
    | some x => if x.ts > tt.ts then (some x, none) else (none, some tt)
    | none => (none, some tt)

theorem pruneStep_get (st : JMap Entry × JMap Tomb) (k n : Nat) :
    ((pruneStep st k).1.get n, (pruneStep st k).2.get n) =
      if n = k then pruneAt (st.1.get n) (st.2.get n) else (st.1.get n, st.2.get n) := by
  unfold pruneStep
  by_cases hn : n = k
  · subst hn
    cases h2 : st.2.get n with
    | none => simp [h2, pruneAt]
    | some t =>
      cases h1 : st.1.get n with
      | none => simp [h2, pruneAt]
      | some e => by_cases hlt : e.ts > t.ts <;> simp [h1, h2, hlt, pruneAt]
  · cases h2 : st.2.get k with
    | none => simp [hn]
    | some t =>
      cases h1 : st.1.get k with
      | none => simp [hn]
      | some e => by_cases hlt : e.ts > t.ts <;> simp [hlt, hn]

theorem foldl_pruneStep_get (n : Nat) : ∀ (L : List Nat), L.Nodup →
    ∀ st : JMap Entry × JMap Tomb,
      ((L.foldl pruneStep st).1.get n, (L.foldl pruneStep st).2.get n) =
        if n ∈ L then pruneAt (st.1.get n) (st.2.get n) else (st.1.get n, st.2.get n) := by
  intro L
  induction L with
  | nil => intro _ st; simp
  | cons k ks ih =>
    intro hnd st
    have hk : k ∉ ks := (List.nodup_cons.1 hnd).1
    simp only [List.foldl]
    rw [ih (List.nodup_cons.1 hnd).2]
    have hs := pruneStep_get st k n
    by_cases hn : n = k
    · subst hn
      simp only [hk, ite_false, List.mem_cons, true_or, ite_true]
      simpa using hs
    · have hm : (n ∈ k :: ks) ↔ n ∈ ks := by simp [hn]
      simp only [hn, ite_false] at hs
      by_cases hin : n ∈ ks
      · simp only [hin, ite_true, hm]
        rw [Prod.mk.injEq] at hs
        rw [hs.1, hs.2]
      · simp only [hin, ite_false, hm]
        exact hs

theorem pruneStep_ok (st : JMap Entry × JMap Tomb) (k : Nat)
    (h : st.1.WF ∧ NameOK st.1 ∧ st.2.WF ∧ KeyOK Tomb.name st.2) :
    (pruneStep st k).1.WF ∧ NameOK (pruneStep st k).1 ∧ (pruneStep st k).2.WF ∧
      KeyOK Tomb.name (pruneStep st k).2 := by
  obtain ⟨a, b, c, d⟩ := h
  unfold pruneStep
  split
  · exact ⟨a, b, c, d⟩
  · split
    · split
      · exact ⟨a, b, JMap.wf_del c _, keyOK_del d _⟩
      · exact ⟨JMap.wf_del a _, keyOK_del b _, c, d⟩
    · exact ⟨JMap.wf_del a _, keyOK_del b _, c, d⟩

theorem foldl_pruneStep_ok : ∀ (L : List Nat) (st : JMap Entry × JMap Tomb),
    (st.1.WF ∧ NameOK st.1 ∧ st.2.WF ∧ KeyOK Tomb.name st.2) →
    ((L.foldl pruneStep st).1.WF ∧ NameOK (L.foldl pruneStep st).1 ∧
      (L.foldl pruneStep st).2.WF ∧ KeyOK Tomb.name (L.foldl pruneStep st).2) := by
  intro L
  induction L with
  | nil => intro st h; exact h
  | cons k ks ih => intro st h; exact ih _ (pruneStep_ok st k h)

/-! ### The merge without rename markers, name by name -/

/-- The prune rule on meanings: a newer play supersedes the tombstone,
otherwise the tombstone removes the entry. -/
def normP : Option (Nat × Nat) → Option Nat → Option (Nat × Nat) × Option Nat
  | some x, some t => if x.1 > t then (some x, none) else (none, some t)
  | e, t => (e, t)

/-- What a library says about one name: its recents claim and its tombstone. -/
def semL (L : Lib) (n : Nat) : Option (Nat × Nat) × Option Nat :=
  (semR L.recents n, semT L.tomb n)

theorem pruneAt_proj (e : Option Entry) (t : Option Tomb) :
    (projE (pruneAt e t).1, projT (pruneAt e t).2) = normP (projE e) (projT t) := by
  rcases t with _ | tt <;> rcases e with _ | x
  · rfl
  · rfl
  · rfl
  · by_cases h : x.ts > tt.ts <;> simp [pruneAt, projE, projT, normP, h]

theorem afterRen_noren (a b : Lib) (ha : a.ren = []) (hb : b.ren = []) :
    afterRen a b = (buildRecents (a.recents ++ b.recents), JMap.empty) := by
  simp [afterRen, ha, hb, buildRen, JMap.values, JMap.empty, sortAsc]

theorem merge_ren_noren (a b : Lib) (ha : a.ren = []) (hb : b.ren = []) :
    (mergeLibrary a b).ren = [] := by
  simp [mergeLibrary, afterRen_noren a b ha hb, JMap.values, JMap.empty]

theorem projE_buildRecents (l : List Entry) (n : Nat) :
    projE ((buildRecents l).get n) = semR l n := by
  unfold buildRecents semR
  rw [foldl_recStep_get]; rfl

theorem projT_buildTomb (l : List Tomb) (n : Nat) :
    projT ((buildTomb l).get n) = semT l n := by
  unfold buildTomb semT
  rw [foldl_tombStep]; rfl

/-- **The merge without markers, name by name**: join both sides' claims
(newest play, newest import, newest tombstone), then prune. -/
theorem merge_sem_noren (a b : Lib) (ha : a.ren = []) (hb : b.ren = []) (n : Nat) :
    semL (mergeLibrary a b) n =
      normP (joinO (semR a.recents n) (semR b.recents n))
            (joinT (semT a.tomb n) (semT b.tomb n)) := by
  have hR := foldl_recStep_wf (a.recents ++ b.recents) JMap.empty JMap.wf_empty (keyOK_empty _)
  have hT := foldl_tombStep_ok (a.tomb ++ b.tomb) JMap.empty JMap.wf_empty (keyOK_empty _)
  have hP := foldl_pruneStep_ok (buildTomb (a.tomb ++ b.tomb)).keys
    (buildRecents (a.recents ++ b.recents), buildTomb (a.tomb ++ b.tomb)) ⟨hR.1, hR.2, hT.1, hT.2⟩
  have hG := foldl_pruneStep_get n (buildTomb (a.tomb ++ b.tomb)).keys hT.1.1
    (buildRecents (a.recents ++ b.recents), buildTomb (a.tomb ++ b.tomb))
  have hAP : afterPrune a b = (buildTomb (a.tomb ++ b.tomb)).keys.foldl pruneStep
      (buildRecents (a.recents ++ b.recents), buildTomb (a.tomb ++ b.tomb)) := by
    simp [afterPrune, afterRen_noren a b ha hb]
  have key : (((buildTomb (a.tomb ++ b.tomb)).keys.foldl pruneStep
      (buildRecents (a.recents ++ b.recents), buildTomb (a.tomb ++ b.tomb))).1.get n,
      ((buildTomb (a.tomb ++ b.tomb)).keys.foldl pruneStep
      (buildRecents (a.recents ++ b.recents), buildTomb (a.tomb ++ b.tomb))).2.get n) =
      pruneAt ((buildRecents (a.recents ++ b.recents)).get n) ((buildTomb (a.tomb ++ b.tomb)).get n) := by
    rw [hG]
    split
    · rfl
    · rename_i hk
      have : (buildTomb (a.tomb ++ b.tomb)).get n = none := by
        cases h : (buildTomb (a.tomb ++ b.tomb)).get n with
        | none => rfl
        | some v => exact absurd ((hT.1.2 n).1 (Option.isSome_iff_exists.mpr ⟨v, h⟩)) hk
      simp [this, pruneAt]
  simp only [semL, mergeLibrary]
  rw [semR_sortDesc, hAP, semR_values hP.1 hP.2.1, semT_values hP.2.2.1 hP.2.2.2]
  have h2 := congrArg (fun p => (projE p.1, projT p.2)) key
  simp only at h2
  rw [h2, pruneAt_proj, projE_buildRecents, projT_buildTomb, semR_append, semT_append]

/-- Without rename markers the merge is **commutative**, name by name. -/
theorem merge_comm_noren (a b : Lib) (ha : a.ren = []) (hb : b.ren = []) (n : Nat) :
    semL (mergeLibrary a b) n = semL (mergeLibrary b a) n := by
  rw [merge_sem_noren a b ha hb, merge_sem_noren b a hb ha, joinO_comm, joinT_comm]

theorem normP_normal (e : Option (Nat × Nat)) (t : Option Nat) :
    normP (normP e t).1 (normP e t).2 = normP e t := by
  rcases e with _ | ⟨x, i⟩ <;> rcases t with _ | tt
  · rfl
  · rfl
  · rfl
  · by_cases h : x > tt <;> simp [normP, h]

/-- Without markers the merge is **idempotent** on what it outputs. -/
theorem merge_idem_noren (a b : Lib) (ha : a.ren = []) (hb : b.ren = []) (n : Nat) :
    semL (mergeLibrary (mergeLibrary a b) (mergeLibrary a b)) n = semL (mergeLibrary a b) n := by
  have hm := merge_ren_noren a b ha hb
  rw [merge_sem_noren _ _ hm hm, joinO_idem, joinT_idem]
  have e := merge_sem_noren a b ha hb n
  have h1 : semR (mergeLibrary a b).recents n = (normP (joinO (semR a.recents n) (semR b.recents n))
      (joinT (semT a.tomb n) (semT b.tomb n))).1 := congrArg Prod.fst e
  have h2 : semT (mergeLibrary a b).tomb n = (normP (joinO (semR a.recents n) (semR b.recents n))
      (joinT (semT a.tomb n) (semT b.tomb n))).2 := congrArg Prod.snd e
  rw [e, h1, h2, normP_normal]

/-- The timestamps a library states about a name: newest live play, tombstone. -/
def tsOf (p : Option (Nat × Nat) × Option Nat) : Option Nat × Option Nat :=
  (p.1.map Prod.fst, p.2)

/-- The prune rule on timestamps alone. -/
def nf : Option Nat → Option Nat → Option Nat × Option Nat
  | some x, some t => if x > t then (some x, none) else (none, some t)
  | e, t => (e, t)

theorem tsOf_normP (e : Option (Nat × Nat)) (t : Option Nat) :
    tsOf (normP e t) = nf (e.map Prod.fst) t := by
  rcases e with _ | ⟨x, i⟩ <;> rcases t with _ | tt
  · rfl
  · rfl
  · rfl
  · by_cases h : x > tt <;> simp [normP, nf, tsOf, h]

theorem map_fst_joinO (x y : Option (Nat × Nat)) :
    (joinO x y).map Prod.fst = joinT (x.map Prod.fst) (y.map Prod.fst) := by
  rcases x with _ | ⟨a, b⟩ <;> rcases y with _ | ⟨c, d⟩ <;> rfl

/-- `Option Nat` as `Nat`: none is 0, `some x` is `x + 1`. Under it
`joinT` is `max` and `nf` is a plain `if`. -/
def enc : Option Nat → Nat
  | none => 0
  | some x => x + 1

theorem enc_inj {A B : Option Nat} (h : enc A = enc B) : A = B := by
  rcases A with _ | a <;> rcases B with _ | b <;> simp_all [enc]

theorem enc_joinT (A B : Option Nat) : enc (joinT A B) = max (enc A) (enc B) := by
  rcases A with _ | a <;> rcases B with _ | b <;> simp [enc, joinT] <;> omega

def nfN (e t : Nat) : Nat × Nat := if e > t then (e, 0) else (0, t)

theorem enc_nf (A B : Option Nat) :
    (enc (nf A B).1, enc (nf A B).2) = nfN (enc A) (enc B) := by
  rcases A with _ | a <;> rcases B with _ | b
  · rfl
  · simp [nf, nfN, enc]
  · simp [nf, nfN, enc]
  · by_cases h : a > b <;> simp [nf, nfN, enc, h] <;> omega

theorem nfN_absorb (a b z u : Nat) :
    nfN (max (nfN a b).1 z) (max (nfN a b).2 u) = nfN (max a z) (max b u) := by
  unfold nfN
  by_cases h1 : a > b
  · simp only [h1, ite_true]
    split <;> split <;> simp only [Prod.mk.injEq, true_and] <;> omega
  · simp only [h1, ite_false]
    split <;> split <;> simp only [Prod.mk.injEq, and_true] <;> omega

theorem nf_absorb (A B Z u : Option Nat) :
    nf (joinT (nf A B).1 Z) (joinT (nf A B).2 u) = nf (joinT A Z) (joinT B u) := by
  have key : (enc (nf (joinT (nf A B).1 Z) (joinT (nf A B).2 u)).1,
              enc (nf (joinT (nf A B).1 Z) (joinT (nf A B).2 u)).2) =
             (enc (nf (joinT A Z) (joinT B u)).1, enc (nf (joinT A Z) (joinT B u)).2) := by
    rw [enc_nf, enc_nf, enc_joinT, enc_joinT, enc_joinT, enc_joinT]
    have e := enc_nf A B
    rw [Prod.mk.injEq] at e
    rw [e.1, e.2]
    exact nfN_absorb _ _ _ _
  rw [Prod.mk.injEq] at key
  exact Prod.ext (enc_inj key.1) (enc_inj key.2)

theorem nf_assoc (X Y Z s t u : Option Nat) :
    nf (joinT (nf (joinT X Y) (joinT s t)).1 Z) (joinT (nf (joinT X Y) (joinT s t)).2 u) =
    nf (joinT X (nf (joinT Y Z) (joinT t u)).1) (joinT s (nf (joinT Y Z) (joinT t u)).2) := by
  rw [nf_absorb, joinT_comm X (nf (joinT Y Z) (joinT t u)).1,
    joinT_comm s (nf (joinT Y Z) (joinT t u)).2, nf_absorb,
    joinT_comm (joinT Y Z) X, joinT_comm (joinT t u) s, joinT_assoc, joinT_assoc]

theorem normP_assoc_ts (x y z : Option (Nat × Nat)) (s t u : Option Nat) :
    tsOf (normP (joinO (normP (joinO x y) (joinT s t)).1 z) (joinT (normP (joinO x y) (joinT s t)).2 u)) =
    tsOf (normP (joinO x (normP (joinO y z) (joinT t u)).1) (joinT s (normP (joinO y z) (joinT t u)).2)) := by
  have h1 : ∀ e t, (normP e t).1.map Prod.fst = (nf (e.map Prod.fst) t).1 := fun e t =>
    congrArg Prod.fst (tsOf_normP e t)
  have h2 : ∀ e t, (normP e t).2 = (nf (e.map Prod.fst) t).2 := fun e t =>
    congrArg Prod.snd (tsOf_normP e t)
  rw [tsOf_normP, tsOf_normP, map_fst_joinO, map_fst_joinO, h1, h1, h2, h2, map_fst_joinO,
    map_fst_joinO]
  exact nf_assoc _ _ _ _ _ _

/-- Without markers the merge is **associative** on timestamps: which games
exist and which are deleted, and as of when, does not depend on the order in
which libraries meet. (The `imp` mark is not: `bug_merge_imp_not_assoc`.) -/
theorem merge_assoc_ts_noren (a b c : Lib) (ha : a.ren = []) (hb : b.ren = []) (hc : c.ren = [])
    (n : Nat) :
    tsOf (semL (mergeLibrary (mergeLibrary a b) c) n) =
      tsOf (semL (mergeLibrary a (mergeLibrary b c)) n) := by
  have hab := merge_ren_noren a b ha hb
  have hbc := merge_ren_noren b c hb hc
  rw [merge_sem_noren _ _ hab hc, merge_sem_noren _ _ ha hbc]
  have e1 := merge_sem_noren a b ha hb n
  have e2 := merge_sem_noren b c hb hc n
  have a1 : semR (mergeLibrary a b).recents n = _ := congrArg Prod.fst e1
  have a2 : semT (mergeLibrary a b).tomb n = _ := congrArg Prod.snd e1
  have b1 : semR (mergeLibrary b c).recents n = _ := congrArg Prod.fst e2
  have b2 : semT (mergeLibrary b c).tomb n = _ := congrArg Prod.snd e2
  rw [a1, a2, b1, b2]
  exact normP_assoc_ts _ _ _ _ _ _

/-- **Convergence without markers**: merging in a library whose content is
already in the result changes nothing (on timestamps). So once each device's
library has been merged into Drive's and read back, further syncs are no-ops;
with commutativity and associativity, the order of the exchanges does not
matter. -/
theorem merge_absorb_ts_noren (a b : Lib) (ha : a.ren = []) (hb : b.ren = []) (n : Nat) :
    tsOf (semL (mergeLibrary a (mergeLibrary a b)) n) = tsOf (semL (mergeLibrary a b) n) := by
  rw [← merge_assoc_ts_noren a a b ha ha hb]
  have haa := merge_ren_noren a a ha ha
  rw [merge_sem_noren _ _ haa hb, merge_sem_noren a b ha hb]
  have e := merge_sem_noren a a ha ha n
  have e1 : semR (mergeLibrary a a).recents n = _ := congrArg Prod.fst e
  have e2 : semT (mergeLibrary a a).tomb n = _ := congrArg Prod.snd e
  rw [e1, e2, joinO_idem, joinT_idem, tsOf_normP, tsOf_normP, map_fst_joinO, map_fst_joinO]
  have h1 : ∀ e t, (normP e t).1.map Prod.fst = (nf (e.map Prod.fst) t).1 := fun e t =>
    congrArg Prod.fst (tsOf_normP e t)
  have h2 : ∀ e t, (normP e t).2 = (nf (e.map Prod.fst) t).2 := fun e t =>
    congrArg Prod.snd (tsOf_normP e t)
  rw [h1, h2, nf_absorb]

/-! ### The rename-marker join -/

/-- Join of two marker claims `(to, ts)` for one old name: the newer wins,
a tie keeps the left one (`renStep`: `r.ts > prev.ts`). -/
def joinN : Option (Nat × Nat) → Option (Nat × Nat) → Option (Nat × Nat)
  | none, y => y
  | x, none => x
  | some p, some q => if q.2 > p.2 then some q else some p

theorem joinN_assoc (x y z : Option (Nat × Nat)) :
    joinN (joinN x y) z = joinN x (joinN y z) := by
  rcases x with _ | ⟨a, b⟩ <;> rcases y with _ | ⟨c, d⟩ <;> rcases z with _ | ⟨e, f⟩
  · rfl
  · rfl
  · rfl
  · rfl
  · rfl
  · rfl
  · by_cases h1 : d > b <;> simp [joinN, h1]
  · by_cases h1 : d > b <;> by_cases h2 : f > d <;> by_cases h3 : f > b <;>
      simp [joinN, h1, h2, h3] <;> omega

theorem joinN_idem (x : Option (Nat × Nat)) : joinN x x = x := by
  rcases x with _ | ⟨a, b⟩ <;> simp [joinN]

/-- Two claims that never tie on a timestamp with different targets. -/
def NoTie (x y : Option (Nat × Nat)) : Prop :=
  ∀ p q, x = some p → y = some q → p.2 = q.2 → p = q

theorem joinN_comm_of_noTie (x y : Option (Nat × Nat)) (h : NoTie x y) :
    joinN x y = joinN y x := by
  rcases x with _ | ⟨a, b⟩ <;> rcases y with _ | ⟨c, d⟩
  · rfl
  · rfl
  · rfl
  · simp only [joinN]
    by_cases h1 : d > b
    · have : ¬ b > d := by omega
      simp [h1, this]
    · by_cases h2 : b > d
      · simp [h1, h2]
      · have hbd : b = d := by omega
        have := h (a, b) (c, d) rfl rfl hbd
        simp [h1, h2, this]

/-- What a marker list says about one old name. -/
def semNStep (n : Nat) (acc : Option (Nat × Nat)) (r : Ren) : Option (Nat × Nat) :=
  if r.src = n ∧ r.src ≠ r.dst then joinN acc (some (r.dst, r.ts)) else acc

def semN (l : List Ren) (n : Nat) : Option (Nat × Nat) := l.foldl (semNStep n) none

def projN (x : Option Ren) : Option (Nat × Nat) := x.map (fun r => (r.dst, r.ts))

theorem renStep_get (m : JMap Ren) (r : Ren) (n : Nat) :
    projN ((renStep m r).get n) = semNStep n (projN (m.get n)) r := by
  unfold renStep semNStep
  by_cases hs : r.src = r.dst
  · simp [hs]
  · simp only [hs, ite_false]
    cases hm : m.get r.src with
    | none =>
      by_cases hn : r.src = n
      · subst hn; simp [hm, projN, joinN, hs]
      · have : n ≠ r.src := fun h => hn h.symm
        simp [this, hn]
    | some p =>
      by_cases hn : r.src = n
      · subst hn
        by_cases hlt : r.ts > p.ts <;> simp [hm, hlt, projN, joinN, hs]
      · have : n ≠ r.src := fun h => hn h.symm
        by_cases hlt : r.ts > p.ts <;> simp [hlt, this, hn]

theorem foldl_renStep (l : List Ren) : ∀ (m : JMap Ren) (n : Nat),
    projN ((l.foldl renStep m).get n) = l.foldl (semNStep n) (projN (m.get n)) := by
  induction l with
  | nil => intro m n; rfl
  | cons e l ih => intro m n; simp only [List.foldl]; rw [ih, renStep_get]

theorem foldl_semNStep (n : Nat) (l : List Ren) :
    ∀ acc, l.foldl (semNStep n) acc = joinN acc (semN l n) := by
  induction l with
  | nil => intro acc; cases acc <;> rfl
  | cons e l ih =>
    intro acc
    simp only [semN, List.foldl]
    rw [ih (semNStep n acc e), ih (semNStep n none e)]
    unfold semNStep
    split
    · rw [joinN_assoc]; rfl
    · cases acc <;> rfl

/-- The marker map built from `a ++ b` is the join of what each side says. -/
theorem buildRen_sem (a b : List Ren) (n : Nat) :
    projN ((buildRen (a ++ b)).get n) = joinN (semN a n) (semN b n) := by
  unfold buildRen
  rw [foldl_renStep, List.foldl_append]
  exact foldl_semNStep n b _

/-! ## Layer 1b: provenance and survival through the whole merge (markers included) -/

/-- Every value a map holds came from `S`. -/
def Prov {V : Type} (m : JMap V) (S : List V) : Prop := ∀ n x, m.get n = some x → x ∈ S

theorem prov_del {V : Type} {m : JMap V} {S : List V} (h : Prov m S) (k : Nat) : Prov (m.del k) S := by
  intro n x hx
  by_cases hn : n = k <;> simp [hn] at hx
  exact h _ _ hx

theorem prov_values {V : Type} {m : JMap V} {S : List V} (h : Prov m S) {x : V}
    (hx : x ∈ m.values) : x ∈ S := by
  obtain ⟨n, hn⟩ := JMap.mem_values hx
  exact h _ _ hn

theorem prov_buildTomb (l : List Tomb) : Prov (buildTomb l) l := by
  have : ∀ (l' : List Tomb) (m : JMap Tomb) (S : List Tomb), Prov m S → (∀ x ∈ l', x ∈ S) →
      Prov (l'.foldl tombStep m) S := by
    intro l'
    induction l' with
    | nil => intro m S h _; exact h
    | cons t ts ih =>
      intro m S h hs
      apply ih _ S _ (fun x hx => hs x (List.mem_cons_of_mem _ hx))
      intro n x hx
      unfold tombStep at hx
      split at hx
      · by_cases hn : n = t.name <;> simp [hn] at hx
        · subst hx; exact hs _ List.mem_cons_self
        · exact h _ _ hx
      · split at hx
        · by_cases hn : n = t.name <;> simp [hn] at hx
          · subst hx; exact hs _ List.mem_cons_self
          · exact h _ _ hx
        · exact h _ _ hx
  exact this l JMap.empty l (by intro n x h; simp at h) (fun x hx => hx)

theorem prov_buildRen (l : List Ren) : Prov (buildRen l) l := by
  have : ∀ (l' : List Ren) (m : JMap Ren) (S : List Ren), Prov m S → (∀ x ∈ l', x ∈ S) →
      Prov (l'.foldl renStep m) S := by
    intro l'
    induction l' with
    | nil => intro m S h _; exact h
    | cons t ts ih =>
      intro m S h hs
      apply ih _ S _ (fun x hx => hs x (List.mem_cons_of_mem _ hx))
      intro n x hx
      unfold renStep at hx
      split at hx
      · exact h _ _ hx
      · split at hx
        · by_cases hn : n = t.src <;> simp [hn] at hx
          · subst hx; exact hs _ List.mem_cons_self
          · exact h _ _ hx
        · split at hx
          · by_cases hn : n = t.src <;> simp [hn] at hx
            · subst hx; exact hs _ List.mem_cons_self
            · exact h _ _ hx
          · exact h _ _ hx
  exact this l JMap.empty l (by intro n x h; simp at h) (fun x hx => hx)

theorem claim_ok {m : JMap Entry} (h : m.WF ∧ NameOK m) (n ts : Nat) :
    (claim m n ts).WF ∧ NameOK (claim m n ts) := by
  obtain ⟨hw, hn⟩ := h
  unfold claim
  split
  · rename_i x hx
    split
    · exact ⟨JMap.wf_set hw _ _, keyOK_set hn _ _ (hn _ x hx)⟩
    · exact ⟨hw, hn⟩
  · exact ⟨hw, hn⟩

theorem applyRen_ok (st : JMap Entry × JMap Ren × List Nat) (r : Ren) (h : st.1.WF ∧ NameOK st.1) :
    (applyRen st r).1.WF ∧ NameOK (applyRen st r).1 := by
  obtain ⟨hw, hn⟩ := h
  unfold applyRen
  split
  · exact ⟨hw, hn⟩
  · split
    · exact ⟨hw, hn⟩
    · simp only
      apply claim_ok
      split
      · exact ⟨JMap.wf_set (JMap.wf_del hw _) _ _, keyOK_set (keyOK_del hn _) _ _ rfl⟩
      · split
        · exact ⟨JMap.wf_set (JMap.wf_del hw _) _ _, keyOK_set (keyOK_del hn _) _ _ rfl⟩
        · exact ⟨JMap.wf_del hw _, keyOK_del hn _⟩

theorem applyRen_prov (st : JMap Entry × JMap Ren × List Nat) (r : Ren) (S : List Ren)
    (h : Prov st.2.1 S) : Prov (applyRen st r).2.1 S := by
  unfold applyRen
  split
  · exact h
  · split
    · exact prov_del h _
    · simp only
      split
      · exact prov_del h _
      · exact h

theorem foldl_applyRen (L : List Ren) : ∀ (st : JMap Entry × JMap Ren × List Nat) (S : List Ren),
    (st.1.WF ∧ NameOK st.1) → Prov st.2.1 S →
    ((L.foldl applyRen st).1.WF ∧ NameOK (L.foldl applyRen st).1) ∧
      Prov (L.foldl applyRen st).2.1 S := by
  induction L with
  | nil => intro st S h1 h2; exact ⟨h1, h2⟩
  | cons r rs ih =>
    intro st S h1 h2
    exact ih _ S (applyRen_ok st r h1) (applyRen_prov st r S h2)

theorem afterRen_ok (a b : Lib) :
    ((afterRen a b).1.WF ∧ NameOK (afterRen a b).1) ∧ Prov (afterRen a b).2 (a.ren ++ b.ren) := by
  unfold afterRen
  exact foldl_applyRen _ _ _
    (foldl_recStep_wf _ JMap.empty JMap.wf_empty (keyOK_empty _)) (prov_buildRen _)

theorem prov_pruneStep (st : JMap Entry × JMap Tomb) (k : Nat) (S : List Tomb) (h : Prov st.2 S) :
    Prov (pruneStep st k).2 S := by
  unfold pruneStep
  split
  · exact h
  · split
    · split
      · exact prov_del h _
      · exact h
    · exact h

theorem prov_foldl_pruneStep (L : List Nat) : ∀ (st : JMap Entry × JMap Tomb) (S : List Tomb),
    Prov st.2 S → Prov (L.foldl pruneStep st).2 S := by
  induction L with
  | nil => intro st S h; exact h
  | cons k ks ih => intro st S h; exact ih _ S (prov_pruneStep st k S h)

/-- **No tombstone is invented**: every tombstone the merge outputs is one of
its inputs, verbatim. -/
theorem merge_tomb_sub (a b : Lib) {t : Tomb} (ht : t ∈ (mergeLibrary a b).tomb) :
    t ∈ a.tomb ++ b.tomb := by
  simp only [mergeLibrary, afterPrune] at ht
  exact prov_values (prov_foldl_pruneStep _ _ _ (prov_buildTomb _)) ht

/-- **No rename marker is invented**: every marker the merge outputs is one of
its inputs, verbatim. -/
theorem merge_ren_sub (a b : Lib) {r : Ren} (hr : r ∈ (mergeLibrary a b).ren) :
    r ∈ a.ren ++ b.ren := by
  simp only [mergeLibrary] at hr
  exact prov_values (afterRen_ok a b).2 hr

theorem semT_ge (n : Nat) (l : List Tomb) (t : Tomb) (ht : t ∈ l) (hn : t.name = n) :
    ∃ v, semT l n = some v ∧ t.ts ≤ v := by
  induction l with
  | nil => simp at ht
  | cons x xs ih =>
    have hs : semT (x :: xs) n = joinT (semTStep n none x) (semT xs n) := by
      simp only [semT, List.foldl]; exact foldl_semTStep n xs _
    rw [hs]
    rcases List.mem_cons.1 ht with h | h
    · subst h
      simp only [semTStep, hn, ite_true, joinT_none_left]
      cases semT xs n with
      | none => exact ⟨t.ts, rfl, Nat.le_refl _⟩
      | some w => exact ⟨max t.ts w, rfl, Nat.le_max_left _ _⟩
    · obtain ⟨v, hv, hle⟩ := ih h
      rw [hv]
      cases semTStep n none x with
      | none => exact ⟨v, rfl, hle⟩
      | some w => exact ⟨max w v, rfl, Nat.le_trans hle (Nat.le_max_right _ _)⟩

/-- **A tombstone survives the merge** — the same name keeps a tombstone at
least as new — unless the merged library holds a strictly newer entry under
that name (a later play or import, possibly one carried there by a rename
marker), which is the documented "a later play says the delete was not
meant". Holds for any inputs, markers included. -/
theorem merge_tomb_survives (a b : Lib) (t : Tomb) (ht : t ∈ a.tomb ++ b.tomb) :
    (∃ t' ∈ (mergeLibrary a b).tomb, t'.name = t.name ∧ t.ts ≤ t'.ts) ∨
    (∃ e ∈ (mergeLibrary a b).recents, e.name = t.name ∧ t.ts < e.ts) := by
  have hT := foldl_tombStep_ok (a.tomb ++ b.tomb) JMap.empty JMap.wf_empty (keyOK_empty _)
  have hR := (afterRen_ok a b).1
  obtain ⟨v, hv, hle⟩ := semT_ge t.name _ t ht rfl
  have hproj := projT_buildTomb (a.tomb ++ b.tomb) t.name
  rw [hv] at hproj
  obtain ⟨t0, ht0, ht0ts⟩ : ∃ t0, (buildTomb (a.tomb ++ b.tomb)).get t.name = some t0 ∧ t0.ts = v := by
    cases h : (buildTomb (a.tomb ++ b.tomb)).get t.name with
    | none => rw [h] at hproj; simp [projT] at hproj
    | some t0 => rw [h] at hproj; simp [projT] at hproj; exact ⟨t0, rfl, hproj⟩
  have hkey : t.name ∈ (buildTomb (a.tomb ++ b.tomb)).keys :=
    (hT.1.2 _).1 (Option.isSome_iff_exists.mpr ⟨t0, ht0⟩)
  have hP := foldl_pruneStep_ok (buildTomb (a.tomb ++ b.tomb)).keys
    ((afterRen a b).1, buildTomb (a.tomb ++ b.tomb)) ⟨hR.1, hR.2, hT.1, hT.2⟩
  have hG := foldl_pruneStep_get t.name (buildTomb (a.tomb ++ b.tomb)).keys hT.1.1
    ((afterRen a b).1, buildTomb (a.tomb ++ b.tomb))
  simp only [hkey, ite_true, ht0] at hG
  have hname0 : t0.name = t.name := hT.2 _ _ ht0
  simp only [mergeLibrary, afterPrune]
  cases he : (afterRen a b).1.get t.name with
  | none =>
    simp only [he, pruneAt, Prod.mk.injEq] at hG
    left
    exact ⟨t0, JMap.values_of_get hP.2.2.1 hG.2, hname0, by omega⟩
  | some e =>
    by_cases hlt : e.ts > t0.ts
    · simp only [he, pruneAt, hlt, ite_true, Prod.mk.injEq] at hG
      right
      refine ⟨e, mem_sortDesc.2 (JMap.values_of_get hP.1 hG.1), hR.2 _ _ he, by omega⟩
    · simp only [he, pruneAt, hlt, ite_false, Prod.mk.injEq] at hG
      left
      exact ⟨t0, JMap.values_of_get hP.2.2.1 hG.2, hname0, by omega⟩

/-! ## Layer 1c: the whole merge (markers included) is not a CRDT join

It is not commutative on a same-millisecond tie, nor associative on `imp`
(neither fixed here). It is idempotent since the fix (Layer 1d), which the
old merge was not (`bug_mergeV1_not_idempotent`, the finding).

Game names: 1, 2, 3 are the names "B", "A", "C" of the scenario in each
statement; timestamps are milliseconds. -/

def names (l : List Entry) : List Nat := l.map (·.name)

/-- The library on Drive after game "B" (1) was renamed to "C" (3) at t=10;
game "A" (2) was imported at t=5. -/
def libB2C : Lib := ⟨[⟨3, 10, 0⟩, ⟨2, 5, 0⟩], [], [⟨1, 3, 10⟩]⟩
/-- The same device after renaming "A" (2) to the freed name "B" (1) at t=20
(`renameGame` before the fix wrote the new entry with a fresh ts and no
`imp`, and dropped its own copy of the old 1→3 marker). -/
def libA2B : Lib := ⟨[⟨1, 20, 0⟩, ⟨3, 10, 0⟩], [], [⟨2, 1, 20⟩]⟩

/-- **Fixed: renaming into a vacated name keeps both games.** With the claim
`renameGame` now stamps (`imp` = the rename's time), the stale 1→3 marker is
spent by the renamed game and both B (the renamed A) and C survive, and the
result is a fixed point (`merge_idem`). The old merge on the old library
folded B into C on the second merge (`bug_mergeV1_not_idempotent`). -/
def libA2Bfix : Lib := ⟨[⟨1, 20, 20⟩, ⟨3, 10, 0⟩], [], [⟨2, 1, 20⟩]⟩

theorem regress_merge_rename_into_vacated :
    let m := mergeLibrary libB2C libA2Bfix
    names m.recents = [1, 3] ∧ mergeLibrary m m = m := by decide

/-- **Not commutative on a timestamp tie**: two devices renaming the same
game to different names in the same millisecond end on whichever marker the
merge saw first. -/
theorem bug_merge_tie_not_comm :
    names (mergeLibrary ⟨[⟨1, 1, 0⟩], [], [⟨1, 2, 5⟩]⟩ ⟨[], [], [⟨1, 3, 5⟩]⟩).recents = [2] ∧
    names (mergeLibrary ⟨[], [], [⟨1, 3, 5⟩]⟩ ⟨[⟨1, 1, 0⟩], [], [⟨1, 2, 5⟩]⟩).recents = [3] := by
  decide

/-- **Not associative on the `imp` mark.** An import at t=5 (a), a delete at
t=6 (b), a play at t=7 (c): grouped (a·b)·c the tombstone first kills the
imported entry and its `imp` with it; grouped a·(b·c) the `imp` survives. Met
with a rename marker 1→2 made at t=4, the two groupings then disagree on
whether game 1 is renamed. -/
theorem bug_merge_imp_not_assoc :
    let a : Lib := ⟨[⟨1, 5, 5⟩], [], []⟩
    let b : Lib := ⟨[], [⟨1, 6⟩], []⟩
    let c : Lib := ⟨[⟨1, 7, 0⟩], [], []⟩
    let d : Lib := ⟨[], [], [⟨1, 2, 4⟩]⟩
    names (mergeLibrary (mergeLibrary (mergeLibrary a b) c) d).recents = [2] ∧
    names (mergeLibrary (mergeLibrary a (mergeLibrary b c)) d).recents = [1] := by
  decide

/-! ### What the merge does in the cases the code's comments promise -/

/-- A chain A→B (t=10, one device) then B→C (t=20, another) lands on C. -/
theorem merge_chain_lands :
    names (mergeLibrary (mergeLibrary ⟨[⟨1, 5, 0⟩], [], []⟩ ⟨[⟨2, 10, 0⟩], [], [⟨1, 2, 10⟩]⟩)
      ⟨[⟨3, 20, 0⟩], [], [⟨2, 3, 20⟩]⟩).recents = [3] := by decide

/-- Two devices renaming the same game A→B (t=10) and A→C (t=11): the newer
marker wins, but the library keeps both names — the game forks into two
entries (no data is lost; the A→B marker is dropped). -/
theorem merge_concurrent_renames_fork :
    let m := mergeLibrary (mergeLibrary ⟨[⟨1, 5, 0⟩], [], []⟩ ⟨[⟨2, 10, 0⟩], [], [⟨1, 2, 10⟩]⟩)
      ⟨[⟨3, 11, 0⟩], [], [⟨1, 3, 11⟩]⟩
    names m.recents = [3, 2] ∧ m.ren = [⟨1, 3, 11⟩] := by decide

/-- Rename A→B (t=10) against a later delete of A (t=11) on a device that had
not seen the rename: the game lives on as B; the tombstone only names A. -/
theorem merge_rename_beats_delete_of_old_name :
    let m := mergeLibrary (mergeLibrary ⟨[⟨1, 5, 0⟩], [], []⟩ ⟨[⟨2, 10, 0⟩], [], [⟨1, 2, 10⟩]⟩)
      ⟨[], [⟨1, 11⟩], []⟩
    names m.recents = [2] ∧ m.tomb = [⟨1, 11⟩] := by decide

/-- Delete then re-add: an import after the tombstone revives the game and
retires the tombstone; one in the same millisecond does not (`>` at 3499). -/
theorem merge_readd_after_delete :
    (mergeLibrary ⟨[], [⟨1, 5⟩], []⟩ ⟨[⟨1, 7, 7⟩], [], []⟩) = ⟨[⟨1, 7, 7⟩], [], []⟩ ∧
    (mergeLibrary ⟨[], [⟨1, 5⟩], []⟩ ⟨[⟨1, 5, 5⟩], [], []⟩) = ⟨[], [⟨1, 5⟩], []⟩ := by decide

/-- A play of the old name by a device that has not pulled the rename is
migrated (it is not an argument about the name); a fresh import spends it. -/
theorem merge_play_vs_import_after_rename :
    names (mergeLibrary ⟨[⟨2, 10, 0⟩], [], [⟨1, 2, 10⟩]⟩ ⟨[⟨1, 12, 0⟩], [], []⟩).recents = [2] ∧
    (mergeLibrary ⟨[⟨2, 10, 0⟩], [], [⟨1, 2, 10⟩]⟩ ⟨[⟨1, 12, 12⟩], [], []⟩).ren = [] := by decide

/-! ## Layer 1d: the merge is idempotent, markers included

The fixed merge (a move claims its new name and spends a processed marker
from that name) is idempotent on everything: `merge_idem`. So a pull after a
flush (a re-merge of what was just written) changes nothing, which is what
`bug_mergeV1_not_idempotent` showed the old merge could not promise. The proof
shows that a merge's output is *settled* (no surviving marker has an entry at
its old name, no name has both an entry and a tombstone, names are unique and
the recents are sorted), and that merging a settled library with itself
rebuilds it verbatim, JS `Map` insertion order included. -/

namespace JMap
variable {V : Type}

theorem ext' {m m' : JMap V} (hk : m.keys = m'.keys) (hg : ∀ n, m.get n = m'.get n) : m = m' := by
  cases m; cases m'; simp only at hk hg; subst hk; rw [funext hg]

theorem set_same (m : JMap V) (k : Nat) (v : V) (hv : m.get k = some v) : m.set k v = m := by
  apply ext'
  · simp [set, hv]
  · intro n; by_cases hn : n = k <;> simp [hn, hv]

theorem set_set (m : JMap V) (k : Nat) (v w : V) : (m.set k v).set k w = m.set k w := by
  apply ext'
  · simp [set]
  · intro n; by_cases hn : n = k <;> simp [hn]

theorem del_absent (m : JMap V) (h : m.WF) (k : Nat) (hk : m.get k = none) : m.del k = m := by
  apply ext'
  · simp only [del]
    apply List.filter_eq_self.2
    intro n hn
    have : n ≠ k := by
      intro e; subst e
      have := (h.2 n).2 hn
      simp [hk] at this
    simpa using this
  · intro n; by_cases hn : n = k <;> simp [hn, hk]

/-- The values of a well-formed map whose keys are its values' keys, in order. -/
theorem values_map_key {m : JMap V} (key : V → Nat) (h : m.WF) (hk : ∀ n x, m.get n = some x → key x = n) :
    m.values.map key = m.keys := by
  unfold values
  have : ∀ L : List Nat, (∀ n ∈ L, (m.get n).isSome = true) → (L.filterMap m.get).map key = L := by
    intro L
    induction L with
    | nil => intro _; rfl
    | cons n ns ih =>
      intro hL
      obtain ⟨x, hx⟩ := Option.isSome_iff_exists.1 (hL n (by simp))
      simp only [List.filterMap_cons, hx, List.map_cons, hk n x hx]
      rw [ih (fun y hy => hL y (by simp [hy]))]
  exact this _ (fun n hn => (h.2 n).2 hn)

end JMap

/-! ### Building a map from a list with distinct keys -/

section build
variable {V : Type} (key : V → Nat) (f : JMap V → V → JMap V) (P : V → Prop)

/-- A step that inserts a value under a fresh key, and leaves a map alone that
already holds that very value. `recStep`, `tombStep` and `renStep` (on a
non-self rename) are all such steps. -/
def FreshStep : Prop :=
  (∀ m x, P x → m.get (key x) = none → f m x = m.set (key x) x) ∧
  (∀ m x, P x → m.WF → m.get (key x) = some x → f m x = m)

theorem build_fresh (hf : FreshStep key f P) :
    ∀ (l : List V) (m : JMap V), m.WF → (∀ x ∈ l, P x) → (l.map key).Nodup →
      (∀ x ∈ l, m.get (key x) = none) →
      (l.foldl f m).WF ∧ (l.foldl f m).keys = m.keys ++ l.map key ∧
      (∀ x ∈ l, (l.foldl f m).get (key x) = some x) ∧
      (∀ n, n ∉ l.map key → (l.foldl f m).get n = m.get n) := by
  intro l
  induction l with
  | nil => intro m hw _ _ _; simp [hw]
  | cons x xs ih =>
    intro m hw hP hnd hfr
    have hx := hfr x (by simp)
    rw [List.map_cons, List.nodup_cons] at hnd
    have hnd' := hnd.2
    have hxk : key x ∉ xs.map key := hnd.1
    simp only [List.foldl, hf.1 m x (hP x (by simp)) hx]
    have hw' := JMap.wf_set hw (key x) x
    obtain ⟨i1, i2, i3, i4⟩ := ih (m.set (key x) x) hw' (fun y hy => hP y (by simp [hy])) hnd'
      (by
        intro y hy
        have : key y ≠ key x := fun e => hxk (e ▸ List.mem_map_of_mem hy)
        simp [this, hfr y (by simp [hy])])
    refine ⟨i1, ?_, ?_, ?_⟩
    · rw [i2]; simp [JMap.set, hx]
    · intro y hy
      simp only [List.mem_cons] at hy
      rcases hy with rfl | hy
      · rw [i4 _ hxk]; simp
      · exact i3 y hy
    · intro n hn
      simp only [List.map_cons, List.mem_cons, not_or] at hn
      rw [i4 n hn.2]; simp [hn.1]

theorem build_again (hf : FreshStep key f P) :
    ∀ (l : List V) (m : JMap V), m.WF → (∀ x ∈ l, P x) → (∀ x ∈ l, m.get (key x) = some x) →
      l.foldl f m = m := by
  intro l
  induction l with
  | nil => intro _ _ _ _; rfl
  | cons x xs ih =>
    intro m hw hP hs
    simp only [List.foldl, hf.2 m x (hP x (by simp)) hw (hs x (by simp))]
    exact ih m hw (fun y hy => hP y (by simp [hy])) (fun y hy => hs y (by simp [hy]))

theorem values_build (hf : FreshStep key f P) (l : List V) (hP : ∀ x ∈ l, P x) (hnd : (l.map key).Nodup) :
    (l.foldl f JMap.empty).values = l := by
  obtain ⟨_, hk, hg, _⟩ := build_fresh key f P hf l JMap.empty JMap.wf_empty hP hnd (by simp)
  rw [JMap.values, hk]
  simp only [JMap.empty, List.nil_append, List.filterMap_map]
  have : ∀ L : List V, (∀ x ∈ L, (l.foldl f JMap.empty).get (key x) = some x) →
      L.filterMap ((l.foldl f JMap.empty).get ∘ key) = L := by
    intro L
    induction L with
    | nil => intro _; rfl
    | cons y ys ih =>
      intro h
      simp only [List.filterMap_cons, Function.comp, h y (by simp)]
      rw [ih (fun z hz => h z (by simp [hz]))]
  exact this l hg

/-- Building from a list twice over is building from it once. -/
theorem build_twice (hf : FreshStep key f P) (l : List V) (hP : ∀ x ∈ l, P x) (hnd : (l.map key).Nodup) :
    (l ++ l).foldl f JMap.empty = l.foldl f JMap.empty := by
  obtain ⟨hw, _, hg, _⟩ := build_fresh key f P hf l JMap.empty JMap.wf_empty hP hnd (by simp)
  rw [List.foldl_append]
  exact build_again key f P hf l _ hw hP hg

end build

theorem recStep_fresh : FreshStep Entry.name recStep (fun _ => True) := by
  refine ⟨?_, ?_⟩
  · intro m e _ h
    obtain ⟨n, ts, i⟩ := e
    unfold recStep
    by_cases hi : i = 0
    · subst hi; simp_all
    · simp_all [JMap.set_set]
  · intro m e _ hw h
    have hs : m.set e.name e = m := JMap.set_same m e.name _ h
    obtain ⟨n, ts, i⟩ := e
    unfold recStep
    simp_all

theorem tombStep_fresh : FreshStep Tomb.name tombStep (fun _ => True) := by
  refine ⟨?_, ?_⟩
  · intro m t _ h; unfold tombStep; simp [h]
  · intro m t _ _ h; unfold tombStep; simp [h]

theorem renStep_fresh : FreshStep Ren.src renStep (fun r => r.src ≠ r.dst) := by
  refine ⟨?_, ?_⟩
  · intro m r hr h; unfold renStep; simp [hr, h]
  · intro m r hr _ h; unfold renStep; simp [hr, h]

/-! ### The sorts are permutations; the descending sort's output is sorted -/

theorem perm_insDesc (x : Entry) : ∀ l : List Entry, (insDesc x l).Perm (x :: l) := by
  intro l
  induction l with
  | nil => exact List.Perm.refl _
  | cons y ys ih =>
    simp only [insDesc]
    split
    · exact List.Perm.refl _
    · exact (List.Perm.cons y ih).trans (List.Perm.swap x y ys)

theorem perm_sortDesc : ∀ l : List Entry, (sortDesc l).Perm l := by
  intro l
  induction l with
  | nil => exact List.Perm.refl _
  | cons y ys ih =>
    show (insDesc y (sortDesc ys)).Perm (y :: ys)
    exact (perm_insDesc y _).trans (List.Perm.cons y ih)

theorem perm_insAsc (x : Ren) : ∀ l : List Ren, (insAsc x l).Perm (x :: l) := by
  intro l
  induction l with
  | nil => exact List.Perm.refl _
  | cons y ys ih =>
    simp only [insAsc]
    split
    · exact List.Perm.refl _
    · exact (List.Perm.cons y ih).trans (List.Perm.swap x y ys)

theorem perm_sortAsc : ∀ l : List Ren, (sortAsc l).Perm l := by
  intro l
  induction l with
  | nil => exact List.Perm.refl _
  | cons y ys ih =>
    show (insAsc y (sortAsc ys)).Perm (y :: ys)
    exact (perm_insAsc y _).trans (List.Perm.cons y ih)

def DescTs (l : List Entry) : Prop := l.Pairwise (fun x y => y.ts ≤ x.ts)

theorem desc_insDesc (x : Entry) : ∀ l : List Entry, DescTs l → DescTs (insDesc x l) := by
  intro l
  induction l with
  | nil => intro _; simp [insDesc, DescTs]
  | cons y ys ih =>
    intro h
    simp only [DescTs, List.pairwise_cons] at h
    simp only [insDesc]
    split
    · rename_i hyx
      simp only [DescTs, List.pairwise_cons]
      refine ⟨?_, h.1, h.2⟩
      intro z hz
      simp only [List.mem_cons] at hz
      rcases hz with rfl | hz
      · exact hyx
      · exact Nat.le_trans (h.1 z hz) hyx
    · rename_i hyx
      simp only [DescTs, List.pairwise_cons]
      refine ⟨?_, ih h.2⟩
      intro z hz
      rcases mem_insDesc.1 hz with rfl | hz
      · omega
      · exact h.1 z hz

theorem desc_sortDesc : ∀ l : List Entry, DescTs (sortDesc l) := by
  intro l
  induction l with
  | nil => simp [sortDesc, DescTs]
  | cons y ys ih => exact desc_insDesc y _ ih

theorem sortDesc_of_desc : ∀ l : List Entry, DescTs l → sortDesc l = l := by
  intro l
  induction l with
  | nil => intro _; rfl
  | cons y ys ih =>
    intro h
    have h' := h
    simp only [DescTs, List.pairwise_cons] at h'
    show insDesc y (sortDesc ys) = y :: ys
    rw [ih h'.2]
    cases ys with
    | nil => rfl
    | cons z zs => simp [insDesc, h'.1 z (by simp)]

/-! ### Merging a settled library with itself rebuilds it -/

/-- What a merge's output looks like. -/
structure Settled (m : Lib) : Prop where
  rnodup : (m.recents.map Entry.name).Nodup
  rsorted : DescTs m.recents
  tnodup : (m.tomb.map Tomb.name).Nodup
  mnodup : (m.ren.map Ren.src).Nodup
  noself : ∀ r ∈ m.ren, r.src ≠ r.dst
  /-- no surviving marker has an entry at its old name -/
  renFree : ∀ r ∈ m.ren, ∀ x ∈ m.recents, x.name ≠ r.src
  /-- no name has both an entry and a tombstone -/
  tombFree : ∀ t ∈ m.tomb, ∀ x ∈ m.recents, x.name ≠ t.name

theorem foldl_applyRen_absent (E : JMap Entry) (rm : JMap Ren) :
    ∀ (L : List Ren) (d : List Nat), (∀ r ∈ L, E.get r.src = none) →
      L.foldl applyRen (E, rm, d) = (E, rm, d ++ L.map Ren.src) := by
  intro L
  induction L with
  | nil => intro d _; simp
  | cons r rs ih =>
    intro d h
    simp only [List.foldl]
    have : applyRen (E, rm, d) r = (E, rm, d ++ [r.src]) := by
      simp [applyRen, h r (by simp)]
    rw [this, ih _ (fun r' hr' => h r' (by simp [hr']))]
    simp

theorem foldl_pruneStep_absent (E : JMap Entry) (hE : E.WF) (tm : JMap Tomb) :
    ∀ (K : List Nat), (∀ n ∈ K, E.get n = none) → K.foldl pruneStep (E, tm) = (E, tm) := by
  intro K
  induction K with
  | nil => intro _; rfl
  | cons n ns ih =>
    intro h
    simp only [List.foldl]
    have : pruneStep (E, tm) n = (E, tm) := by
      unfold pruneStep
      simp only
      split
      · rfl
      · simp only [h n (by simp), JMap.del_absent E hE n (h n (by simp))]
    rw [this]
    exact ih (fun m hm => h m (by simp [hm]))

theorem merge_settled (m : Lib) (h : Settled m) : mergeLibrary m m = m := by
  have fR := build_fresh Entry.name recStep _ recStep_fresh m.recents JMap.empty JMap.wf_empty
    (fun _ _ => trivial) h.rnodup (by simp)
  have fT := build_fresh Tomb.name tombStep _ tombStep_fresh m.tomb JMap.empty JMap.wf_empty
    (fun _ _ => trivial) h.tnodup (by simp)
  have fM := build_fresh Ren.src renStep _ renStep_fresh m.ren JMap.empty JMap.wf_empty
    h.noself h.mnodup (by simp)
  have hE2 : buildRecents (m.recents ++ m.recents) = buildRecents m.recents :=
    build_twice Entry.name recStep _ recStep_fresh m.recents (fun _ _ => trivial) h.rnodup
  have hT2 : buildTomb (m.tomb ++ m.tomb) = buildTomb m.tomb :=
    build_twice Tomb.name tombStep _ tombStep_fresh m.tomb (fun _ _ => trivial) h.tnodup
  have hM2 : buildRen (m.ren ++ m.ren) = buildRen m.ren :=
    build_twice Ren.src renStep _ renStep_fresh m.ren h.noself h.mnodup
  have vR : (buildRecents m.recents).values = m.recents :=
    values_build Entry.name recStep _ recStep_fresh m.recents (fun _ _ => trivial) h.rnodup
  have vT : (buildTomb m.tomb).values = m.tomb :=
    values_build Tomb.name tombStep _ tombStep_fresh m.tomb (fun _ _ => trivial) h.tnodup
  have vM : (buildRen m.ren).values = m.ren :=
    values_build Ren.src renStep _ renStep_fresh m.ren h.noself h.mnodup
  -- a name no entry holds is absent from the rebuilt recents
  have absent : ∀ n, (∀ x ∈ m.recents, x.name ≠ n) → (buildRecents m.recents).get n = none := by
    intro n hn
    have : n ∉ m.recents.map Entry.name := by
      simp only [List.mem_map, not_exists, not_and]
      intro x hx e; exact hn x hx e
    rw [show buildRecents m.recents = m.recents.foldl recStep JMap.empty from rfl, fR.2.2.2 n this]
    rfl
  have hRen : afterRen m m = (buildRecents m.recents, buildRen m.ren) := by
    unfold afterRen
    simp only [hE2, hM2, vM]
    rw [foldl_applyRen_absent]
    intro r hr
    exact absent r.src (h.renFree r (mem_sortAsc.1 hr))
  have hPrune : afterPrune m m = (buildRecents m.recents, buildTomb m.tomb) := by
    unfold afterPrune
    rw [hRen, hT2]
    simp only
    apply foldl_pruneStep_absent _ fR.1
    intro n hn
    rw [show buildTomb m.tomb = m.tomb.foldl tombStep JMap.empty from rfl, fT.2.1] at hn
    simp only [JMap.empty, List.nil_append, List.mem_map] at hn
    obtain ⟨t, ht, rfl⟩ := hn
    exact absent t.name (h.tombFree t ht)
  unfold mergeLibrary
  rw [hPrune, hRen]
  simp only [vR, vT, vM, sortDesc_of_desc _ h.rsorted]

/-! ### Every merge output is settled -/

theorem JMap.get_none_of_not_mem {V : Type} {m : JMap V} (h : m.WF) {n : Nat} (hk : n ∉ m.keys) :
    m.get n = none := by
  cases hg : m.get n with
  | none => rfl
  | some v => exact absurd ((h.2 n).1 (by simp [hg])) hk

def NoSelf (m : JMap Ren) : Prop := ∀ n r, m.get n = some r → r.src ≠ r.dst

theorem noSelf_del {m : JMap Ren} (h : NoSelf m) (k : Nat) : NoSelf (m.del k) := by
  intro n r hr
  by_cases hn : n = k <;> simp [hn] at hr
  exact h n r hr

theorem renStep_ok {m : JMap Ren} (h1 : m.WF) (h2 : KeyOK Ren.src m) (h3 : NoSelf m) (r : Ren) :
    (renStep m r).WF ∧ KeyOK Ren.src (renStep m r) ∧ NoSelf (renStep m r) := by
  unfold renStep
  split
  · exact ⟨h1, h2, h3⟩
  · rename_i hs
    have hset : NoSelf (m.set r.src r) := by
      intro n x hx
      by_cases hn : n = r.src <;> simp [hn] at hx
      · subst hx; exact hs
      · exact h3 n x hx
    split
    · exact ⟨JMap.wf_set h1 _ _, keyOK_set h2 _ _ rfl, hset⟩
    · split
      · exact ⟨JMap.wf_set h1 _ _, keyOK_set h2 _ _ rfl, hset⟩
      · exact ⟨h1, h2, h3⟩

theorem buildRen_ok (l : List Ren) :
    (buildRen l).WF ∧ KeyOK Ren.src (buildRen l) ∧ NoSelf (buildRen l) := by
  have : ∀ (l : List Ren) (m : JMap Ren), m.WF → KeyOK Ren.src m → NoSelf m →
      (l.foldl renStep m).WF ∧ KeyOK Ren.src (l.foldl renStep m) ∧ NoSelf (l.foldl renStep m) := by
    intro l
    induction l with
    | nil => intro m a b c; exact ⟨a, b, c⟩
    | cons r rs ih =>
      intro m a b c
      obtain ⟨a', b', c'⟩ := renStep_ok a b c r
      exact ih _ a' b' c'
  exact this l JMap.empty JMap.wf_empty (keyOK_empty _) (by intro n r h; simp at h)

theorem claim_get_ne (m : JMap Entry) (k ts n : Nat) (hn : n ≠ k) : (claim m k ts).get n = m.get n := by
  unfold claim
  split
  · split
    · simp [hn]
    · rfl
  · rfl

/-- The marker loop's invariant: a processed marker still standing has no
entry at its old name. `done` is the processed prefix of `L`'s old names. -/
structure RenInv (L : List Ren) (rm : JMap Ren) (st : JMap Entry × JMap Ren × List Nat)
    (rest : List Ren) : Prop where
  free : ∀ n ∈ st.2.2, (st.2.1.get n).isSome = true → st.1.get n = none
  done : st.2.2 ++ rest.map Ren.src = L.map Ren.src
  sub : ∀ n, (st.2.1.get n).isSome = true → (rm.get n).isSome = true
  wf : st.2.1.WF
  key : KeyOK Ren.src st.2.1
  noself : NoSelf st.2.1

theorem renInv_step (L : List Ren) (rm : JMap Ren) (hnd : (L.map Ren.src).Nodup)
    (hself : ∀ r ∈ L, r.src ≠ r.dst) (st : JMap Entry × JMap Ren × List Nat) (r : Ren) (rest : List Ren)
    (hI : RenInv L rm st (r :: rest)) (hr : r ∈ L) : RenInv L rm (applyRen st r) rest := by
  obtain ⟨E, Mk, D⟩ := st
  obtain ⟨i1, i2, i3, iw, ik, isf⟩ := hI
  simp only at i1 i2 i3 iw ik isf
  have hnd' : (D ++ r.src :: rest.map Ren.src).Nodup := by
    rw [← List.map_cons, i2]; exact hnd
  have hrD : r.src ∉ D := by
    intro h; rw [List.nodup_append] at hnd'
    exact hnd'.2.2 r.src h r.src (by simp) rfl
  have hdone : D ++ [r.src] ++ rest.map Ren.src = L.map Ren.src := by
    rw [← i2]; simp
  have hsd : r.src ≠ r.dst := hself r hr
  unfold applyRen
  simp only
  split
  · rename_i he
    refine ⟨?_, hdone, i3, iw, ik, isf⟩
    intro n hn hs
    simp only [List.mem_append, List.mem_singleton] at hn
    rcases hn with hn | rfl
    · exact i1 n hn hs
    · exact he
  · rename_i e he
    split
    · refine ⟨?_, hdone, ?_, JMap.wf_del iw _, keyOK_del ik _, noSelf_del isf _⟩
      · intro n hn hs
        simp only [List.mem_append, List.mem_singleton] at hn
        by_cases hns : n = r.src
        · simp [hns] at hs
        · rcases hn with hn | hn
          · simp [hns] at hs; exact i1 n hn hs
          · exact absurd hn hns
      · intro n hs; by_cases hns : n = r.src <;> simp [hns] at hs; exact i3 n hs
    · have getE : ∀ n, n ≠ r.dst → (claim (match (E.del r.src).get r.dst with
            | none => (E.del r.src).set r.dst ⟨r.dst, e.ts, e.imp⟩
            | some t => if t.ts < e.ts then (E.del r.src).set r.dst ⟨r.dst, e.ts, e.imp⟩
                        else E.del r.src) r.dst r.ts).get n =
            if n = r.src then none else E.get n := by
        intro n hn
        rw [claim_get_ne _ _ _ _ hn]
        split
        · simp [hn]
        · split <;> simp [hn]
      have hMk : ∀ n, ((if r.dst ∈ D then Mk.del r.dst else Mk).get n).isSome = true →
          (Mk.get n).isSome = true ∧ (n = r.dst → r.dst ∉ D) := by
        intro n hs
        split at hs
        · by_cases hnd : n = r.dst <;> simp [hnd] at hs
          exact ⟨hs, fun e => absurd e hnd⟩
        · rename_i hdD
          exact ⟨hs, fun _ => hdD⟩
      refine ⟨?_, hdone, ?_, ?_, ?_, ?_⟩
      · intro n hn hs
        obtain ⟨hs', hnd⟩ := hMk n hs
        simp only [List.mem_append, List.mem_singleton] at hn
        by_cases hnt : n = r.dst
        · rcases hn with hn | hn
          · exact absurd (hnt ▸ hn) (hnd hnt)
          · exact absurd (hn ▸ hnt) hsd
        · rw [getE n hnt]
          split
          · rfl
          · rename_i hns
            rcases hn with hn | hn
            · exact i1 n hn hs'
            · exact absurd hn hns
      · intro n hs; exact i3 n (hMk n hs).1
      · dsimp only; split
        · exact JMap.wf_del iw _
        · exact iw
      · dsimp only; split
        · exact keyOK_del ik _
        · exact ik
      · dsimp only; split
        · exact noSelf_del isf _
        · exact isf

theorem renInv_fold (L : List Ren) (rm : JMap Ren) (hnd : (L.map Ren.src).Nodup)
    (hself : ∀ r ∈ L, r.src ≠ r.dst) :
    ∀ (rest : List Ren) (st : JMap Entry × JMap Ren × List Nat), (∀ r ∈ rest, r ∈ L) →
      RenInv L rm st rest → RenInv L rm (rest.foldl applyRen st) [] := by
  intro rest
  induction rest with
  | nil => intro st _ h; exact h
  | cons r rs ih =>
    intro st hsub h
    exact ih _ (fun x hx => hsub x (by simp [hx]))
      (renInv_step L rm hnd hself st r rs h (hsub r (by simp)))

/-- **After the marker loop, no surviving marker has an entry at its old name**
(each was moved away, and a later move into that name spent the marker). -/
theorem afterRen_free (a b : Lib) :
    (∀ n, ((afterRen a b).2.get n).isSome = true → (afterRen a b).1.get n = none) ∧
    (afterRen a b).2.WF ∧ KeyOK Ren.src (afterRen a b).2 ∧ NoSelf (afterRen a b).2 := by
  obtain ⟨rw', rk, rs⟩ := buildRen_ok (a.ren ++ b.ren)
  have hperm : ((sortAsc (buildRen (a.ren ++ b.ren)).values).map Ren.src).Perm
      (buildRen (a.ren ++ b.ren)).keys := by
    rw [← JMap.values_map_key Ren.src rw' rk]; exact (perm_sortAsc _).map _
  have hnd := hperm.nodup_iff.2 rw'.1
  have hself : ∀ r ∈ sortAsc (buildRen (a.ren ++ b.ren)).values, r.src ≠ r.dst := by
    intro r hr
    obtain ⟨n, hn⟩ := JMap.mem_values (mem_sortAsc.1 hr)
    exact rs n r hn
  have h0 : RenInv (sortAsc (buildRen (a.ren ++ b.ren)).values) (buildRen (a.ren ++ b.ren))
      (buildRecents (a.recents ++ b.recents), buildRen (a.ren ++ b.ren), [])
      (sortAsc (buildRen (a.ren ++ b.ren)).values) :=
    ⟨by simp, by simp, fun _ h => h, rw', rk, rs⟩
  have hF := renInv_fold _ _ hnd hself _ _ (fun _ h => h) h0
  obtain ⟨f1, f2, f3, f4, f5, f6⟩ := hF
  simp only [List.map_nil, List.append_nil] at f2
  refine ⟨?_, f4, f5, f6⟩
  intro n hs
  apply f1 n _ hs
  rw [f2]
  exact hperm.mem_iff.2 ((rw'.2 n).1 (f3 n hs))

theorem afterPrune_facts (a b : Lib) :
    (afterPrune a b).1.WF ∧ NameOK (afterPrune a b).1 ∧ (afterPrune a b).2.WF ∧
      KeyOK Tomb.name (afterPrune a b).2 ∧
    (∀ n x, (afterPrune a b).1.get n = some x → (afterRen a b).1.get n = some x) ∧
    (∀ n, (afterPrune a b).1.get n = none ∨ (afterPrune a b).2.get n = none) := by
  have hR := (afterRen_ok a b).1
  have hT := foldl_tombStep_ok (a.tomb ++ b.tomb) JMap.empty JMap.wf_empty (keyOK_empty _)
  have hP := foldl_pruneStep_ok (buildTomb (a.tomb ++ b.tomb)).keys
    ((afterRen a b).1, buildTomb (a.tomb ++ b.tomb)) ⟨hR.1, hR.2, hT.1, hT.2⟩
  refine ⟨hP.1, hP.2.1, hP.2.2.1, hP.2.2.2, ?_, ?_⟩
  · intro n x hx
    have hG := foldl_pruneStep_get n (buildTomb (a.tomb ++ b.tomb)).keys hT.1.1
      ((afterRen a b).1, buildTomb (a.tomb ++ b.tomb))
    simp only [afterPrune] at hx
    split at hG
    · rw [Prod.mk.injEq] at hG
      rw [hG.1] at hx
      revert hx
      unfold pruneAt
      split
      · exact id
      · split
        · split
          · rename_i e _ _; intro hx; simp at hx; subst hx; assumption
          · intro hx; simp at hx
        · intro hx; simp at hx
    · rw [Prod.mk.injEq] at hG
      rw [hG.1] at hx; exact hx
  · intro n
    have hG := foldl_pruneStep_get n (buildTomb (a.tomb ++ b.tomb)).keys hT.1.1
      ((afterRen a b).1, buildTomb (a.tomb ++ b.tomb))
    simp only [afterPrune]
    split at hG
    · rw [Prod.mk.injEq] at hG
      rw [hG.1, hG.2]
      unfold pruneAt
      split
      · right; rfl
      · split
        · split
          · right; rfl
          · left; rfl
        · left; rfl
    · rename_i hk
      rw [Prod.mk.injEq] at hG
      right; rw [hG.2]
      exact JMap.get_none_of_not_mem hT.1 hk

/-- **Every merge output is settled.** -/
theorem merge_settled_out (a b : Lib) : Settled (mergeLibrary a b) := by
  obtain ⟨free, mw, mk, ms⟩ := afterRen_free a b
  obtain ⟨p1w, p1k, p2w, p2k, pdel, pdis⟩ := afterPrune_facts a b
  have nameOf : ∀ x ∈ (afterPrune a b).1.values, (afterPrune a b).1.get x.name = some x := by
    intro x hx
    obtain ⟨n, hn⟩ := JMap.mem_values hx
    rw [← p1k n x hn] at hn; exact hn
  refine ⟨?_, desc_sortDesc _, ?_, ?_, ?_, ?_, ?_⟩
  · show ((sortDesc (afterPrune a b).1.values).map Entry.name).Nodup
    rw [((perm_sortDesc _).map Entry.name).nodup_iff, JMap.values_map_key Entry.name p1w p1k]
    exact p1w.1
  · show ((afterPrune a b).2.values.map Tomb.name).Nodup
    rw [JMap.values_map_key Tomb.name p2w p2k]; exact p2w.1
  · show ((afterRen a b).2.values.map Ren.src).Nodup
    rw [JMap.values_map_key Ren.src mw mk]; exact mw.1
  · intro r hr
    obtain ⟨n, hn⟩ := JMap.mem_values hr
    exact ms n r hn
  · intro r hr x hx hxr
    obtain ⟨n, hn⟩ := JMap.mem_values hr
    have hn' : (afterRen a b).2.get r.src = some r := by rw [← mk n r hn] at hn; exact hn
    have hnone := free r.src (by simp [hn'])
    have hx' := nameOf x (mem_sortDesc.1 hx)
    rw [hxr] at hx'
    rw [pdel _ _ hx'] at hnone
    cases hnone
  · intro t ht x hx hxt
    have hx' := nameOf x (mem_sortDesc.1 hx)
    obtain ⟨n, hn⟩ := JMap.mem_values ht
    have ht' : (afterPrune a b).2.get t.name = some t := by rw [← p2k n t hn] at hn; exact hn
    rw [hxt] at hx'
    rcases pdis t.name with h | h
    · rw [h] at hx'; cases hx'
    · rw [h] at ht'; cases ht'

/-- **The merge is idempotent, markers included**: merging a merge's output
with itself gives it back, entry for entry and in the same order. -/
theorem merge_idem (a b : Lib) :
    mergeLibrary (mergeLibrary a b) (mergeLibrary a b) = mergeLibrary a b :=
  merge_settled _ (merge_settled_out a b)

/-! ### The pre-fix merge, kept to state what it got wrong

`mergeLibraryV1` is `mergeLibrary` as it was at dd7ba741f: a move neither
claimed its new name nor spent a processed marker from it. -/

def applyRenV1 (st : JMap Entry × JMap Ren) (r : Ren) : JMap Entry × JMap Ren :=
  match st.1.get r.src with
  | none => st
  | some e =>
    if e.imp > r.ts then (st.1, st.2.del r.src)
    else
      let bn := st.1.del r.src
      let bn' := match bn.get r.dst with
        | none => bn.set r.dst ⟨r.dst, e.ts, e.imp⟩
        | some t => if t.ts < e.ts then bn.set r.dst ⟨r.dst, e.ts, e.imp⟩ else bn
      (bn', st.2)

def mergeLibraryV1 (a b : Lib) : Lib :=
  let rm := buildRen (a.ren ++ b.ren)
  let ar := (sortAsc rm.values).foldl applyRenV1 (buildRecents (a.recents ++ b.recents), rm)
  let tm := buildTomb (a.tomb ++ b.tomb)
  let ap := tm.keys.foldl pruneStep (ar.1, tm)
  ⟨sortDesc ap.1.values, ap.2.values, ar.2.values⟩

/-- **The old merge was not idempotent** (the finding, restated against the
kept copy): merging its output with itself folds the renamed game into C. -/
theorem bug_mergeV1_not_idempotent :
    let m := mergeLibraryV1 libB2C libA2B
    names m.recents = [3, 1] ∧ names (mergeLibraryV1 m m).recents = [3] := by decide

/-- **...and `imp` on the renamed entry alone did not make it so.** Found by
the model of `renameGame`'s claim without the merge fix (the trace is
`regress_revived_chain` below): device 0 renamed A (1) to B (2) at t=3;
device 1 renamed X (3) into the freed A at t=4 and deleted A at t=5; device 0,
not having pulled, played X at t=6. Device 0's flush merges Drive's library
`D` with its own `L`: X arrives at A by the 3→1 marker, after the older 1→2
marker has run, so the output holds both A and 1→2, and the next merge folds
X into B. -/
theorem bug_mergeV1_chain_not_idempotent :
    let D : Lib := ⟨[⟨2, 3, 3⟩], [⟨1, 5⟩], [⟨3, 1, 4⟩, ⟨1, 2, 3⟩]⟩
    let L : Lib := ⟨[⟨3, 6, 2⟩, ⟨2, 3, 3⟩], [], [⟨1, 2, 3⟩]⟩
    let m := mergeLibraryV1 D L
    names m.recents = [1, 2] ∧ names (mergeLibraryV1 m m).recents = [2] ∧
    names (mergeLibrary D L).recents = [1, 2] := by decide

/-! ## Layer 2: two devices, one Drive, no compare-and-swap -/

/-- One per-game IndexedDB record / Drive file: `rom:<game>` (kind 0) or
`save:<game>` (kind 1), holding bytes `blob`. -/
structure Item where
  game : Nat
  kind : Nat
  blob : Nat
deriving DecidableEq, Repr

abbrev Key := Nat × Nat

def Item.key (i : Item) : Key := (i.game, i.kind)

/-- The Drive-mirrored kinds of `allPerGameKeys` that the model keeps. -/
def kinds : List Nat := [0, 1]

def keysOf (g : Nat) : List Key := kinds.map (fun k => (g, k))

def addUniq {α : Type} [DecidableEq α] (l : List α) (x : α) : List α :=
  if x ∈ l then l else l ++ [x]

/-- `[...new Set(l)]`. -/
def dedup {α : Type} [DecidableEq α] (l : List α) : List α := l.foldl addUniq []

def hasKey (l : List Item) (k : Key) : Bool := l.any (fun i => i.key == k)

/-- Write one record / file, replacing any under the same key. -/
def putItem (l : List Item) (i : Item) : List Item := l.filter (fun j => j.key != i.key) ++ [i]

/-- The continuation a device's `runExclusive` chain has in flight. -/
inductive Pend where
  | idle
  /-- flushSyncInner after `driveListMap` + `readDriveLibrary` (3830-3833). -/
  | fRead (d : Lib)
  /-- ...after `localLibrary` and the merge; queues settled (3833-3860). -/
  | fMerged (lib : Lib) (revived : List Nat)
  /-- ...after the rename/delete/upload passes (3862-4001). -/
  | fFiles (lib : Lib) (revived : List Nat)
  /-- ...after `writeDriveLibrary` landed (4003-4005), or was skipped as
  unchanged (`flushKeep`). -/
  | fWritten (lib : Lib) (revived : List Nat)
  /-- pullSyncInner after `driveListMap` + `readDriveLibrary` (4263-4266). -/
  | pRead (d : Lib) (remote : List Item)
  | pMerged (lib : Lib) (remote : List Item)
  /-- ...after the remote-rename pass (4268-4299). -/
  | pRenamed (lib : Lib) (remote : List Item)
  /-- ...after the "removed on another device" modal (4301-4331). -/
  | pTombed (lib : Lib) (remote : List Item)
  /-- ...after tomb/ren/recent were adopted; `writeDriveLibrary` pending
  (4537-4583), or skipped as unchanged (`pullKeep`). -/
  | pCommitted (lib : Lib)
deriving DecidableEq, Repr

structure Dev where
  /-- IndexedDB "recent" (getRecentMeta). -/
  recent : List Entry
  /-- IndexedDB per-game records. -/
  store : List Item
  /-- syncState.tomb -/
  tomb : List Tomb
  /-- syncState.ren -/
  ren : List Ren
  /-- syncState.queueUp -/
  qUp : List Key
  /-- syncState.queueDel -/
  qDel : List Key
  /-- syncState.queueRen `[{ from, to }]` -/
  qRen : List (Key × Key)
  /-- the op in flight on `syncChain` -/
  pend : Pend
  /-- ghost: "…is now…— renamed on another device" toasts shown (4296) -/
  toasts : Nat
  /-- `libraryText` of the running sync's listing (3345, 3357): the library
  its read read, which `libraryUnchanged` (3373) compares the merge with -/
  seen : Lib
  /-- `renamedAway` (4841, bfe5d5c5): the names this session renamed a game
  away from, until a rename into one or a fresh import claims it again -/
  away : List Nat
  /-- the running pull's `romsHere` (4413-4416): the games whose ROM was here when
  its download pass listed the local keys; `none` until it has -/
  scan : Option (List Nat)
  /-- the keys of `syncState.sigs`: what this device has synced (a flush
  sent it, or found it on Drive; a pull or a download wrote it). The settling
  reads the ROM keys, `renameGame` all of a game's (`ours`), the upload pass the
  progress keys (`unseen`) -/
  sigs : List Key
  /-- `romClashHeld` (27c92fa0): the games the last clash settling could not
  move aside, kept out of the sync round -/
  held : List Nat
  /-- environment: a clash move would be refused now (`applyRemoteRename`
  returns null: the game open in a link, loading, or its IndexedDB
  transaction aborting) -/
  blocked : Bool
  /-- the `restore:` keys: the games whose progress came from an export and has
  not been sent whole to Drive yet -/
  marks : List Nat
  /-- `restored` of the running flush: the marked games its settling left clear
  of Drive's, by the names they then had -/
  rest : List Nat
  /-- `queued` of the running flush: the queue as its upload pass took it up -/
  queued : List Key
  /-- `syncState.rmt`, of the progress files: each as this device last left it on
  Drive or took it from there. The file stands for its `modifiedTime`: one
  another device wrote again with the same bytes counts as seen here, not in the
  code, which only makes the code move more games aside -/
  rmt : List Item
  /-- `syncListing`: the names Drive has files of, as the sync under way found
  them and has changed them since; `none` with no sync under way -/
  listing : Option (List Nat)
deriving DecidableEq, Repr

def Dev.empty : Dev :=
  ⟨[], [], [], [], [], [], [], .idle, 0, Lib.empty, [], none, [], [], false, [], [], [], [], none⟩

structure St where
  d0 : Dev
  d1 : Dev
  /-- the Drive file "library" -/
  lib : Lib
  /-- the per-game files in appDataFolder -/
  files : List Item
  /-- Date.now(), shared -/
  now : Nat
  /-- ghost: every tombstone `deleteGameEverywhere` ever raised -/
  deleted : List Tomb
deriving DecidableEq, Repr

def init : St := ⟨Dev.empty, Dev.empty, Lib.empty, [], 1, []⟩

def St.dev (s : St) : Bool → Dev
  | false => s.d0
  | true => s.d1

def St.setDev (s : St) : Bool → Dev → St
  | false, v => { s with d0 := v }
  | true, v => { s with d1 := v }

@[simp] theorem dev_setDev_same (s : St) (d : Bool) (v : Dev) : (s.setDev d v).dev d = v := by
  cases d <;> rfl
@[simp] theorem dev_setDev_other (s : St) (d d' : Bool) (v : Dev) (h : d' ≠ d) :
    (s.setDev d v).dev d' = s.dev d' := by
  cases d <;> cases d' <;> simp_all [St.setDev, St.dev]
@[simp] theorem setDev_lib (s : St) (d : Bool) (v : Dev) : (s.setDev d v).lib = s.lib := by
  cases d <;> rfl
@[simp] theorem setDev_files (s : St) (d : Bool) (v : Dev) : (s.setDev d v).files = s.files := by
  cases d <;> rfl
@[simp] theorem setDev_now (s : St) (d : Bool) (v : Dev) : (s.setDev d v).now = s.now := by
  cases d <;> rfl
@[simp] theorem setDev_deleted (s : St) (d : Bool) (v : Dev) :
    (s.setDev d v).deleted = s.deleted := by
  cases d <;> rfl

/-- `localLibrary()` (3509-3513). -/
def localLib (dv : Dev) : Lib := ⟨dv.recent, dv.tomb, dv.ren⟩

inductive Ev where
  | flushRead (d : Bool)
  | flushMerge (d : Bool)
  | flushFiles (d : Bool)
  /-- the upload pass fails (a request refused, the connection gone, the page
  closed) with these keys sent: the flush ends there, the rest still queued -/
  | flushHalf (d : Bool) (sent : List Key)
  | flushWrite (d : Bool)
  /-- `libraryUnchanged(lib, remote)` (4003): the merge is the library read,
  and neither the second listing nor the write is sent -/
  | flushKeep (d : Bool)
  | flushCommit (d : Bool)
  | pullRead (d : Bool)
  | pullMerge (d : Bool)
  | pullRenames (d : Bool)
  | pullTombs (d : Bool) (restore : Bool)
  | pullCommit (d : Bool)
  | pullWrite (d : Bool)
  /-- `libraryUnchanged(lib, remote)` (4583): no write -/
  | pullKeep (d : Bool)
  /-- the download pass lists the local keys (`localSyncFiles`, `romsHere`) -/
  | pullScan (d : Bool)
  /-- the download pass's write segment for `save:g` (the download itself
  awaited before it, any time after the scan) -/
  | pullSave (d : Bool) (g : Nat)
  | delete (d : Bool) (g : Nat)
  | rename (d : Bool) (a b : Nat)
  | importRom (d : Bool) (g blob : Nat)
  | play (d : Bool) (g blob : Nat)
  | download (d : Bool) (g : Nat)
  /-- the Sync button (`runFullSync`): every local file queued for upload;
  its flush and pull are the ordinary events -/
  | syncTap (d : Bool)
  /-- the environment: from now on a clash move on `d` is refused (`on`) or
  goes through -/
  | blockMoves (d : Bool) (on : Bool)
  /-- `restoreProgress`: an export's save into game `g`, whose ROM is here -/
  | restore (d : Bool) (g blob : Nat)
  /-- `resetGameSaves`: the save dropped here, its delete queued. It stands for
  every single-file delete `markDelete` queues for a game that stays: a state's,
  and those of the states a restore over a game leaves out (`gone`) -/
  | reset (d : Bool) (g : Nat)
deriving DecidableEq, Repr

/-! ### settleRomClashes (27c92fa0)

Both syncs, before they merge: a ROM here that this device has never synced
(its key not in `sigs`), under a name Drive holds a ROM of other bytes by
(size, else SHA-256), is another game of the same name. It moves, with every
record, queued intent and "recent" entry of the name, to a free name, and is
queued up as a game of its own; Drive's keeps the name. A move refused
(`applyRemoteRename` null: open in a link, loading, an aborted transaction)
leaves the game in `romClashHeld` for this sync round: nothing of it goes up,
comes down or is queued as missing. -/

/-- A ROM here never synced, under a name Drive holds other bytes by. -/
def clashing (dv : Dev) (remote : List Item) (i : Item) : Bool :=
  i.kind == 0 && !dv.sigs.contains i.key && remote.any (fun j => j.key == i.key && j.blob != i.blob)

def maxName (l : List Nat) : Nat := l.foldl max 0

/-- `files` of the settling: Drive's listing as the renames queued here will leave
it, the file under both names until they have run. A queued rename is looked up in
the listing itself, so the second of two in a chain adds nothing. -/
def renamedFiles (qRen : List (Key × Key)) (remote : List Item) : List Item :=
  qRen.foldl (fun fs q => match remote.find? (fun i => i.key == q.1) with
    | some i => if hasKey fs q.2 then fs else fs ++ [{ i with game := q.2.1, kind := q.2.2 }]
    | none => fs) remote

/-- Every name `moveClashAside` passes over: a game of Drive's (its ROM or any
progress), a "recent" entry, a record or a `restore:` marker here
(`hasAnyLocalRecord`), and a name the merged library (`M`) deletes, renames from
or to, or lists. -/
def takenNames (M : Lib) (dv : Dev) (files : List Item) : List Nat :=
  files.map (·.game) ++ (dv.recent.map (·.name) ++ (dv.store.map (·.game) ++ (dv.marks ++
    (M.tomb.map (·.name) ++ (M.ren.map (·.src) ++ (M.ren.map (·.dst) ++ M.recents.map (·.name)))))))

/-- The name a clashing game moves to (the code takes the first free
"Game (n)"; any name free by the same tests serves). -/
def freshName (M : Lib) (dv : Dev) (files : List Item) : Nat := maxName (takenNames M dv files) + 1

/-- `theirs(game)`: the account's game of the name as this device's library will
have it, the entry the library read (`D`) has or, with only files of it on Drive,
one of no age. -/
def theirs (D : Lib) (files : List Item) (g : Nat) : Option Entry :=
  match D.recents.find? (fun r => r.name == g) with
  | some r => some r
  | none => if files.any (fun i => i.game == g) then some ⟨g, 1, 0⟩ else none

/-- One game moved aside: `applyRemoteRename(game, to)` (records, queues,
sigs and the marker moved; `renamedAway.delete(to)`), then `moveClashAside`'s own
bookkeeping: no sig of the moved game kept, its "recent" entries renamed and the
account's game of the old name (`th`) listed at once, `markGameUpload(to)`.
Refused: held. -/
def moveAside (M : Lib) (files : List Item) (th : Option Entry) (dv : Dev) (g : Nat) : Dev :=
  if dv.blocked then { dv with held := addUniq dv.held g } else
  let t := freshName M dv files
  let mapKey : Key → Key := fun k => if k.1 == g then (t, k.2) else k
  let st := dv.store.map (fun i => if i.game == g then { i with game := t } else i)
  { dv with store := st,
            qUp := ((st.filter (fun i => i.game == t)).map Item.key).foldl addUniq
                     (dedup (dv.qUp.map mapKey)),
            qDel := dedup (dv.qDel.map mapKey),
            qRen := dv.qRen.map (fun q => (mapKey q.1, q.2)),
            sigs := dv.sigs.filter (fun k => k.1 != g && k.1 != t),
            recent := dv.recent.map (fun r => if r.name == g then { r with name := t } else r) ++ th.toList,
            away := dv.away.filter (· != t),
            marks := dv.marks.map (fun m => if m == g then t else m),
            rmt := dv.rmt.filter (fun i => i.game != g && i.game != t) }

/-- `hasDriveProgress(game, files, seen)`: Drive holds a save of the game (or a
session, a state, a kept save: kind 1 here), other than one still as this device
last left it. `moveClashAside` asks with no `seen`: any file takes the name. -/
def driveProgress (files seen : List Item) (g : Nat) : Bool :=
  files.any (fun j => j.game == g && j.kind != 0 && !seen.contains j)

/-- `stale`: a library deletes the game or renames it away. Asked of the library
read merged with this device's own (`M`), where an entry added after the delete
or the rename has overruled it. Its third test, a newer generation, is not here,
Layer 2 having none. -/
def stale (M : Lib) (g : Nat) : Bool :=
  M.tomb.any (fun t => t.name == g) || M.ren.any (fun r => r.src == g)

/-- Drive has the name for another game: progress of it that is not this
device's own, there now or once the queued renames have run (`files`), or another
ROM. An export carries no sync history, so the same ROM proves nothing about the
save. -/
def driveHolds (remote files : List Item) (dv : Dev) (g : Nat) : Bool :=
  driveProgress files dv.rmt g ||
  dv.store.any (fun i => i.key == (g, 0) && remote.any (fun j => j.key == (g, 0) && j.blob != i.blob))

/-- What makes a restored game another than the account's of that name. -/
def restConflict (M : Lib) (remote files : List Item) (dv : Dev) (g : Nat) : Bool :=
  stale M g || driveHolds remote files dv g

/-- One `restore:` marker of the settling: a conflict moves the game aside, or
holds it; the names left clear are `restored`. -/
def settleMark (D M : Lib) (remote files : List Item) (dv : Dev) (g : Nat) : Dev :=
  if restConflict M remote files dv g then
    if dv.blocked then moveAside M files (theirs D files g) dv g
    else { moveAside M files (theirs D files g) dv g with rest := addUniq dv.rest (freshName M dv files) }
  else { dv with rest := addUniq dv.rest g }

/-- The settling's first pass: `romClashHeld` cleared, then every marked game.
The merge and `files` are made once, before the first of them. -/
def settleMarks (D M : Lib) (remote files : List Item) (dv : Dev) : Dev :=
  dv.marks.foldl (settleMark D M remote files) { dv with held := [], rest := [] }

/-- The second pass's move of one clashing ROM. -/
def settleClash (D M : Lib) (files : List Item) (dv : Dev) (g : Nat) : Dev :=
  moveAside M files (theirs D files g) dv g

/-- `settleRomClashes(remote, live, library)`: the restored games, then every
other clashing ROM moved aside or held. -/
def settleDev (remote : List Item) (D : Lib) (dv : Dev) : Dev :=
  let M := mergeLibrary D (localLib dv)
  let files := renamedFiles dv.qRen remote
  let x := settleMarks D M remote files dv
  ((x.store.filter (clashing x remote)).map (·.game)).foldl (settleClash D M files) x

/-! ### flushSyncInner (3812-4040) -/

/-- 3833-3860: merge, then cancel the queued deletes of revived games and the
queued renames of spent markers. -/
def flushMergeDev (dv : Dev) (D : Lib) : Dev :=
  let lib := mergeLibrary D (localLib dv)
  let revived := (dv.tomb.filter (fun t => !lib.tomb.any (fun x => x.name == t.name))).map (·.name)
  let spent := (dv.ren.filter (fun r => !lib.ren.any (fun x => x.src == r.src))).map (·.src)
  { dv with qDel := dv.qDel.filter (fun k => !revived.contains k.1),
            qRen := dv.qRen.filter (fun q => !spent.contains q.1.1),
            pend := .fMerged lib revived }

/-- One queued file rename (3863-3884). -/
def renFile (acc : Dev × List Item) (q : Key × Key) : Dev × List Item :=
  let (dv, files) := acc
  if hasKey files q.1 then
    if hasKey files q.2 then (dv, files.filter (fun i => i.key != q.1))   -- raced: delete the old
    else (dv, files.map (fun i => if i.key == q.1 then { i with game := q.2.1, kind := q.2.2 } else i))
  else if !hasKey files q.2 && !dv.qUp.contains q.2 && hasKey dv.store q.2 then
    ({ dv with qUp := dv.qUp ++ [q.2] }, files)                            -- upload instead
  else (dv, files)

/-- One queued upload (3910-4001): a missing file uploads; a present ROM is
never re-sent; anything else re-uploads. -/
def upFile (dv : Dev) (files : List Item) (k : Key) : List Item :=
  match dv.store.find? (fun i => i.key == k) with
  | none => files
  | some it => if hasKey files k && k.2 == 0 then files else putItem files it

/-- The merged library overrules a queued key: its game is deleted (no later
play), or renamed and not yet migrated here. -/
def tombed (lib : Lib) (k : Key) : Bool := lib.tomb.any (fun t => t.name == k.1)
def renamedAway (lib : Lib) (k : Key) : Bool := lib.ren.any (fun r => r.src == k.1)

/-- A progress file sent is remembered as this device left it (`rmt`). -/
def noteSent (dv : Dev) (seen : List Item) (k : Key) : List Item :=
  match dv.store.find? (fun i => i.key == k) with
  | none => seen
  | some it => if k.2 == 0 then seen else putItem seen it

/-- The queued deletes the delete pass carries out, and those it passes by: of a
held game, whose files are waiting to move aside, Drive's of that name being
another's. -/
def delNow (dv1 : Dev) : List Key := dv1.qDel.filter (fun k => !dv1.held.contains k.1)
def delKept (dv1 : Dev) : List Key := dv1.qDel.filter (fun k => dv1.held.contains k.1)

/-- What `rmt` and `sigs` still know once the delete pass has run. -/
def rmtLeft (dv1 : Dev) : List Item := dv1.rmt.filter (fun i => !(delNow dv1).contains i.key)
def sigsLeft (dv1 : Dev) : List Key := dv1.sigs.filter (fun k => !(delNow dv1).contains k)

/-- `uploadOne`'s guard: progress queued under a key Drive has (`files`, after the
two passes before) and this device has never had, neither sent nor brought down.
It stays queued, and a pull follows the flush (`pullAfterFlush`: a pull's events,
which are free to come at any time here) and settles it. -/
def unseen (dv1 : Dev) (files : List Item) (k : Key) : Bool :=
  k.2 != 0 && hasKey dv1.store k && hasKey files k &&
    !(sigsLeft dv1).contains k && !(rmtLeft dv1).any (fun i => i.key == k)

/-- The queued keys an upload pass sends. -/
def goes (dv1 : Dev) (lib : Lib) (files : List Item) : List Key :=
  dv1.qUp.filter (fun k => !tombed lib k && !renamedAway lib k && !dv1.held.contains k.1 &&
                           !unseen dv1 files k)

/-- The rename and delete passes. -/
def flushPrePass (dv : Dev) (files : List Item) : Dev × List Item :=
  let (dv1, f1) := dv.qRen.foldl renFile (dv, files)
  (dv1, f1.filter (fun i => !(delNow dv1).contains i.key))

/-- 3862-4001 as one event: renames, then deletes, then uploads. The upload
pass asks the library the flush merged (`lib`): a deleted game's keys leave
the queue unsent, a renamed game's wait in it for the pull to move them, as does
progress Drive has that this device has never had for the pull to bring it down. -/
def flushFilesDev (dv : Dev) (files : List Item) (lib : Lib) : Dev × List Item :=
  let (dv1, f2) := flushPrePass dv files
  let go := goes dv1 lib f2
  let f3 := go.foldl (upFile dv1) f2
  ({ dv1 with qRen := [], qDel := delKept dv1, queued := dv1.qUp,
              qUp := dv1.qUp.filter (fun k => !tombed lib k && (renamedAway lib k || dv1.held.contains k.1 ||
                                                                  unseen dv1 f2 k)),
              -- "Either way Drive now holds these bytes, so record it"
              sigs := (go.filter (fun k => hasKey dv1.store k)).foldl addUniq (sigsLeft dv1),
              rmt := go.foldl (noteSent dv1) (rmtLeft dv1),
              listing := some (f3.map (·.game)) }, f3)

/-- The same pass failing once `sent` have gone up: their bookkeeping is done,
the rest stay queued, and nothing after the pass runs. (A deleted game's keys
that it had reached would be off the queue too; the next flush drops them.) -/
def flushHalfDev (dv : Dev) (files : List Item) (lib : Lib) (sent : List Key) : Dev × List Item :=
  let (dv1, f2) := flushPrePass dv files
  let go := (goes dv1 lib f2).filter (fun k => sent.contains k)
  ({ dv1 with qRen := [], qDel := delKept dv1, qUp := dv1.qUp.filter (fun k => !go.contains k),
              sigs := (go.filter (fun k => hasKey dv1.store k)).foldl addUniq (sigsLeft dv1),
              rmt := go.foldl (noteSent dv1) (rmtLeft dv1),
              listing := none, pend := .idle }, go.foldl (upFile dv1) f2)

/-- The commit (under `updateRecent`): merge the library the flush wrote with
this device's library *as it is now*, adopt that merge's tombstones and
markers, and put revived games back, all in one segment; then drop the
`restore:` marker of each game of `restored` that this flush took up and that has
nothing queued now. -/
def flushCommitDev (dv : Dev) (lib : Lib) (revived : List Nat) : Dev :=
  let L := mergeLibrary lib (localLib dv)
  let add := L.recents.filter (fun r => revived.contains r.name &&
                                        !dv.recent.any (fun h => h.name == r.name))
  { dv with tomb := L.tomb, ren := L.ren,
            recent := if revived.isEmpty || add.isEmpty then dv.recent else sortDesc (dv.recent ++ add),
            pend := .idle, listing := none,
            marks := dv.marks.filter (fun g => !(dv.rest.contains g && !dv.qUp.any (fun k => k.1 == g) &&
                                                 dv.queued.any (fun k => k.1 == g))),
            rest := [], queued := [] }

/-! ### pullSyncInner (4251-4599) -/

/-- One kind's move in `applyRemoteRename`'s `dbMoveKeys(..., { skipCollisions: true })`:
`(records, moved)`. -/
def mvKey (r : Ren) (acc : List Item × Nat) (k : Nat) : List Item × Nat :=
  if hasKey acc.1 (r.src, k) && !hasKey acc.1 (r.dst, k) then
    (acc.1.map (fun i => if i.key == (r.src, k) then { i with game := r.dst } else i), acc.2 + 1)
  else acc

/-- `applyRemoteRename(r.from, r.to)` (4048-4130) plus the queueing of
old-name Drive files that follows it (4278-4288). Since
be44ad4c it releases `r.to` from `away` as it starts: another device's game
claims the name. -/
def remoteRename (remote : List Item) (dv : Dev) (r : Ren) : Dev :=
  if !dv.store.any (fun i => i.game == r.src) then dv else           -- hasAnyLocalRecord
  -- dbMoveKeys(..., { skipCollisions: true })
  let res := kinds.foldl (mvKey r) (dv.store, 0)
  let st1 := res.1
  let moved := res.2
  -- collided pairs holding identical bytes: the old-name copy is dropped (4120-4128)
  let st2 := st1.filter (fun i => !(i.game == r.src &&
                st1.any (fun j => j.key == (r.dst, i.kind) && j.blob == i.blob)))
  let mapKey : Key → Key := fun k => if k.1 == r.src then (r.dst, k.2) else k
  let qRen1 := dv.qRen.map (fun q => (mapKey q.1, q.2))
  let qRen2 := kinds.foldl (fun q k =>
    if hasKey remote (r.src, k) && !q.any (fun x => x.1 == (r.src, k))
    then q ++ [((r.src, k), (r.dst, k))] else q) qRen1
  { dv with store := st2, qUp := dedup (dv.qUp.map mapKey), qDel := dedup (dv.qDel.map mapKey),
            qRen := qRen2, toasts := dv.toasts + (if moved > 0 then 1 else 0),
            sigs := dedup (dv.sigs.map mapKey),
            -- the `restore:` record is a per-game key: it moves unless the target has one
            marks := if dv.marks.contains r.dst then dv.marks
                     else dv.marks.map (fun m => if m == r.src then r.dst else m),
            rmt := dv.rmt.map (fun i => if i.game == r.src then { i with game := r.dst } else i),
            -- `renamedAway.delete(to)`, before its first await (be44ad4c)
            away := dv.away.filter (· != r.dst) }

/-- The rename pass's own clash test (2026-12-16): a ROM here this device
never synced, other bytes than Drive's ROM under the new name, is another
game than the one renamed. -/
def renClash (dv : Dev) (remote : List Item) (r : Ren) : Bool :=
  !dv.sigs.contains (r.src, 0) &&
  match dv.store.find? (fun i => i.key == (r.src, 0)), remote.find? (fun j => j.key == (r.dst, 0)) with
  | some mine, some theirs => mine.blob != theirs.blob
  | _, _ => false

/-- One marker of the pull's rename pass: a clash moves the game here aside,
as `settleRomClashes` does (`moveClashAside`, with the pull's merged library;
refused: held), and the rename passes it by; anything else is
`applyRemoteRename`. The old name is the account's no more, so none is listed for
it. -/
def pullRename (lib : Lib) (remote : List Item) (dv : Dev) (r : Ren) : Dev :=
  if renClash dv remote r then moveAside lib remote none dv r.src else remoteRename remote dv r

/-- 4301-4331: "Games removed on another device". -/
def pullTombsDev (dv : Dev) (lib : Lib) (remote : List Item) (restore : Bool) (now : Nat) : Dev :=
  let pending := (lib.tomb.filter (fun t => dv.store.any (fun i => i.game == t.name))).map (·.name)
  if pending.isEmpty then { dv with pend := .pTombed lib remote }
  else if restore then
    let lib' : Lib := { lib with
      tomb := lib.tomb.filter (fun t => !pending.contains t.name),
      recents := pending.foldl (fun rs g => ⟨g, now, 0⟩ :: rs.filter (fun r => r.name != g)) lib.recents }
    let ups := (dv.store.filter (fun i => pending.contains i.game)).map Item.key
    { dv with qUp := ups.foldl addUniq dv.qUp, pend := .pTombed lib' remote }
  else
    { dv with store := dv.store.filter (fun i => !pending.contains i.game),
              marks := dv.marks.filter (fun g => !pending.contains g), pend := .pTombed lib remote }

/-- Reconcile upward (a held game's files are not queued, 27c92fa0), then
(under `updateRecent`) merge the pull's library
with this device's library as it is now and adopt that merge: tombstones,
markers and "recent" in one segment. The merge is what is written to Drive. -/
def pullCommitDev (dv : Dev) (lib : Lib) (remote : List Item) : Dev :=
  let missing := (dv.store.filter (fun i => !hasKey remote i.key &&
                    !lib.tomb.any (fun t => t.name == i.game) && !dv.held.contains i.game)).map Item.key
  let L := mergeLibrary lib (localLib dv)
  -- Drive files of a game the adopted library has deleted: queued for
  -- deletion (`markDelete`, which also unqueues them)
  let orphans := (remote.filter (fun i => tombed L i.key)).map Item.key
  { dv with qUp := (missing.foldl addUniq dv.qUp).filter (fun k => !orphans.contains k),
            qDel := orphans.foldl addUniq dv.qDel, tomb := L.tomb, ren := L.ren,
            recent := L.recents, pend := .pCommitted L, rest := [] }

/-! ### The user's actions -/

/-- `deleteGameEverywhere` (4722-4746), signed in. -/
def deleteDev (dv : Dev) (g now : Nat) : Dev :=
  { dv with store := dv.store.filter (fun i => i.game != g),
            recent := dv.recent.filter (fun r => r.name != g),
            qDel := (keysOf g).foldl addUniq dv.qDel,
            qUp := dv.qUp.filter (fun k => k.1 != g),
            marks := dv.marks.filter (· != g),
            tomb := dv.tomb.filter (fun t => t.name != g) ++ [⟨g, now⟩] }

/-- `renameGame` (4843-4977) past its checks: one `dbMoveKeys` transaction
moves every record, writes "recent" and the new sync state. -/
def renameOk (dv : Dev) (a b : Nat) : Bool :=
  a != b && !dv.recent.any (fun r => r.name == b) && !dv.store.any (fun i => i.game == b)

/-- `ours`: Drive's files of the name are this game's to rename. The device holds
no record of it (a tile of the account's), or has synced its ROM and settled any
restore, or has synced some of its progress, or a sync is under way that found
none of its names on Drive. Asked as the move's transaction starts; false is a
game added here that has never synced, and Drive's of that name is another. -/
def ours (dv : Dev) (a : Nat) : Bool :=
  !dv.store.any (fun i => i.game == a) ||
  (dv.sigs.contains (a, 0) && !dv.marks.contains a) ||
  dv.sigs.any (fun k => k.1 == a && k.2 != 0) ||
  (match dv.listing with
   | some L => !L.contains a
   | none => false)

/-- Not `ours`: the queued uploads follow the game, the queued deletes of its old
name go (they were a reset of this game, unless the name is tombstoned here: then
the account's was deleted before this one was added), and Drive hears of no
rename: no file to rename, no marker, and no tombstone taken back. `sigs` and `rmt`
forget the old name: what synced under it is the account's game, not here now, and
the next file added under it has never synced. -/
def renameDev (dv : Dev) (a b now : Nat) : Dev :=
  let mirrored := (keysOf a).filter (fun k => !dv.qDel.contains k)
  let newOf : Key → Key := fun k => if mirrored.contains k then (b, k.2) else k
  let deleted := dv.tomb.any (fun t => t.name == a)
  { dv with
    store := dv.store.map (fun i => if i.game == a then { i with game := b } else i),
    -- the new entry claims its name at the rename's moment (`imp: ts`)
    recent := if dv.recent.any (fun r => r.name == a)
              then ⟨b, now, now⟩ :: dv.recent.filter (fun r => r.name != a) else dv.recent,
    qUp := dedup (dv.qUp.map (if ours dv a then newOf else fun k => if k.1 == a then (b, k.2) else k)),
    qDel := dv.qDel.filter (fun k => if ours dv a then !(mirrored.map newOf).contains k
                                     else k.1 != b && (deleted || k.1 != a)),
    qRen := dv.qRen ++ (if ours dv a then mirrored.map (fun k => (k, (b, k.2))) else []),
    sigs := if ours dv a then dedup (dv.sigs.map newOf) else dv.sigs.filter (fun k => k.1 != a),
    rmt := if ours dv a then dv.rmt.map (fun i => if mirrored.contains i.key then { i with game := b } else i)
           else dv.rmt.filter (fun i => i.game != a),
    tomb := dv.tomb.filter (fun t => (t.name != a || !ours dv a) && t.name != b),
    ren := dv.ren.filter (fun r => (r.src != a || !ours dv a) && r.src != b) ++
           (if ours dv a then [⟨a, b, now⟩] else []),
    marks := dv.marks.map (fun m => if m == a then b else m),
    -- `renamedAway.add(oldName); renamedAway.delete(newName)` (bfe5d5c5), and
    -- `delete(oldName)` as the transaction ends when it is not `ours`: the
    -- account's game of that name may come down
    away := if ours dv a then addUniq (dv.away.filter (· != b)) a
            else (dv.away.filter (· != b)).filter (· != a) }

/-- `bumpRecentIndex` (6448-6480). -/
def bump (dv : Dev) (g now : Nat) (fresh : Bool) : List Entry :=
  let prev := dv.recent.find? (fun r => r.name == g)
  let ts := if fresh then now else
    match dv.ren.find? (fun r => r.src == g) with
    | some m => if m.ts != 0 && now ≥ m.ts then m.ts - 1 else now
    | none => now
  let imp := if fresh then now else (prev.map (·.imp)).getD 0
  ⟨g, ts, imp⟩ :: dv.recent.filter (fun r => r.name != g)

/-- `addRecentRom` (6495-6511): ROM bytes, then a fresh import, then upload. -/
def importDev (dv : Dev) (g blob now : Nat) : Dev :=
  let st := putItem dv.store ⟨g, 0, blob⟩
  -- bumpRecentIndex's `renamedAway.delete(name)` (bfe5d5c5; on every call since be44ad4c)
  { dv with store := st, recent := bump dv g now true, away := dv.away.filter (· != g),
            qUp := ((st.filter (fun i => i.game == g)).map Item.key).foldl addUniq dv.qUp }

/-- A launch (`touchRecent`, whose `bumpRecentIndex` releases the name from
`away` since be44ad4c) and a battery save (`persistSave` + `markUpload`). -/
def playDev (dv : Dev) (g blob now : Nat) : Dev :=
  { dv with recent := bump dv g now false, store := putItem dv.store ⟨g, 1, blob⟩,
            qUp := addUniq dv.qUp (g, 1), away := dv.away.filter (· != g) }

/-- `downloadGame` (4619-4679). Its `bumpRecentIndex(game, { gen })` (4666)
releases the name from `away` since be44ad4c, on every call, `fresh` or not. A
game with a `restore:` marker refuses it: Drive's files would land on the
restored ones. -/
def downloadDev (dv : Dev) (files : List Item) (g now : Nat) : Dev :=
  let fs := files.filter (fun f => f.game == g)
  if fs.isEmpty || dv.marks.contains g then dv
  else { dv with store := fs.foldl putItem dv.store, recent := bump dv g now false,
                 away := dv.away.filter (· != g),
                 sigs := (fs.map Item.key).foldl addUniq dv.sigs,
                 rmt := (fs.filter (·.kind != 0)).foldl putItem dv.rmt }

/-- `romsHere` (4416): the games whose ROM key is here. -/
def romsHere (dv : Dev) : List Nat := dv.store.filterMap (fun i => if i.kind == 0 then some i.game else none)

/-- The download pass lists the local keys once its tomb pass is done. -/
def pullScanDev (dv : Dev) : Dev :=
  match dv.pend with
  | .pTombed _ _ => { dv with scan := some (romsHere dv) }
  | _ => dv

/-- The download pass's write of `save:g` (4429-4512): only a game whose ROM
was here at the scan (4457-4461), and in the segment that writes, not a key
queued for deletion (4499), since bfe5d5c5 (`fix`) not a name this
session renamed away from (4503), and since 27c92fa0 not a game a ROM name
clash holds (`romClashHeld`; the JS asks it in the loop's first segment,
and nothing between that and the write changes the set). Its other checks (the game loaded or
loading, unchanged on Drive, an older generation, the same bytes) only drop
writes. Drive's file is the one the pull listed (`remote`). -/
def pullSaveDev (fix : Bool) (dv : Dev) (g : Nat) : Dev :=
  match dv.pend, dv.scan with
  | .pTombed _ remote, some here =>
    match remote.find? (fun i => i.key == (g, 1)) with
    | some i =>
      if here.contains g && !dv.qDel.contains (g, 1) && !(fix && dv.away.contains g) &&
         !dv.held.contains g
      then { dv with store := putItem dv.store i, sigs := addUniq dv.sigs (g, 1), rmt := putItem dv.rmt i } else dv
    | none => dv
  | _, _ => dv

/-- `runFullSync`'s queueing: every key this device holds. -/
def syncTapDev (dv : Dev) : Dev := { dv with qUp := (dv.store.map Item.key).foldl addUniq dv.qUp }

/-- `restoreProgress`: the export's save over the game's, the game's files
queued, and the marker that says the progress is not known to Drive, whether or
not the game's ROM is. -/
def restoreDev (dv : Dev) (g blob : Nat) : Dev :=
  let st := putItem dv.store ⟨g, 1, blob⟩
  { dv with store := st, marks := addUniq dv.marks g,
            qUp := ((st.filter (fun i => i.game == g)).map Item.key).foldl addUniq dv.qUp }

/-- `resetGameSaves`: `markDelete` of the save (which unqueues it), then the wipe. -/
def resetDev (dv : Dev) (g : Nat) : Dev :=
  { dv with store := dv.store.filter (fun i => i.key != (g, 1)), qDel := addUniq dv.qDel (g, 1),
            qUp := dv.qUp.filter (· != (g, 1)) }

/-! ### The step function -/

def step (s : St) : Ev → St
  | .flushRead d =>
    match (s.dev d).pend with
    | .idle => s.setDev d { s.dev d with pend := .fRead s.lib, seen := s.lib,
                                         listing := some (s.files.map (·.game)) }
    | _ => s
  | .flushMerge d =>
    match (s.dev d).pend with
    | .fRead D => s.setDev d (flushMergeDev (settleDev s.files D (s.dev d)) D)
    | _ => s
  | .flushFiles d =>
    match (s.dev d).pend with
    | .fMerged lib rv =>
      let r := flushFilesDev (s.dev d) s.files lib
      { s.setDev d { r.1 with pend := .fFiles lib rv } with files := r.2 }
    | _ => s
  | .flushHalf d sent =>
    match (s.dev d).pend with
    | .fMerged lib _ =>
      let r := flushHalfDev (s.dev d) s.files lib sent
      { s.setDev d r.1 with files := r.2 }
    | _ => s
  | .flushWrite d =>
    match (s.dev d).pend with
    | .fFiles lib rv => { s.setDev d { s.dev d with pend := .fWritten lib rv } with lib := lib }
    | _ => s
  | .flushKeep d =>
    match (s.dev d).pend with
    | .fFiles lib rv =>
      if lib = (s.dev d).seen then s.setDev d { s.dev d with pend := .fWritten lib rv } else s
    | _ => s
  | .flushCommit d =>
    match (s.dev d).pend with
    | .fWritten lib rv => s.setDev d (flushCommitDev (s.dev d) lib rv)
    | _ => s
  | .pullRead d =>
    match (s.dev d).pend with
    | .idle => s.setDev d { s.dev d with pend := .pRead s.lib s.files, seen := s.lib, scan := none,
                                         listing := some (s.files.map (·.game)) }
    | _ => s
  | .pullMerge d =>
    match (s.dev d).pend with
    | .pRead D remote =>
      let dv := settleDev remote D (s.dev d)
      s.setDev d { dv with pend := .pMerged (mergeLibrary D (localLib dv)) remote }
    | _ => s
  | .pullRenames d =>
    match (s.dev d).pend with
    | .pMerged lib remote =>
      s.setDev d { (sortAsc lib.ren).foldl (pullRename lib remote) (s.dev d) with pend := .pRenamed lib remote }
    | _ => s
  | .pullTombs d restore =>
    match (s.dev d).pend with
    | .pRenamed lib remote => s.setDev d (pullTombsDev (s.dev d) lib remote restore s.now)
    | _ => s
  | .pullCommit d =>
    match (s.dev d).pend with
    | .pTombed lib remote => s.setDev d (pullCommitDev (s.dev d) lib remote)
    | _ => s
  | .pullWrite d =>
    match (s.dev d).pend with
    | .pCommitted lib => { s.setDev d { s.dev d with pend := .idle, listing := none } with lib := lib }
    | _ => s
  | .pullKeep d =>
    match (s.dev d).pend with
    | .pCommitted lib => if lib = (s.dev d).seen then s.setDev d { s.dev d with pend := .idle, listing := none } else s
    | _ => s
  | .delete d g =>
    { s.setDev d (deleteDev (s.dev d) g s.now) with
      now := s.now + 1, deleted := s.deleted ++ [⟨g, s.now⟩] }
  | .rename d a b =>
    if renameOk (s.dev d) a b then
      { s.setDev d (renameDev (s.dev d) a b s.now) with now := s.now + 1 }
    else s
  | .importRom d g blob => { s.setDev d (importDev (s.dev d) g blob s.now) with now := s.now + 1 }
  | .play d g blob =>
    if hasKey (s.dev d).store (g, 0) then
      { s.setDev d (playDev (s.dev d) g blob s.now) with now := s.now + 1 }
    else s
  | .download d g => { s.setDev d (downloadDev (s.dev d) s.files g s.now) with now := s.now + 1 }
  | .syncTap d => s.setDev d (syncTapDev (s.dev d))
  | .pullScan d => s.setDev d (pullScanDev (s.dev d))
  | .pullSave d g => s.setDev d (pullSaveDev true (s.dev d) g)
  | .blockMoves d on => s.setDev d { s.dev d with blocked := on }
  | .restore d g blob =>
    -- `runExclusive`: never while a sync runs
    if (s.dev d).pend = .idle ∧ hasKey (s.dev d).store (g, 0) = true then
      s.setDev d (restoreDev (s.dev d) g blob) else s
  | .reset d g => s.setDev d (resetDev (s.dev d) g)

def run (s : St) (es : List Ev) : St := es.foldl step s

inductive Reachable : St → Prop
  | init : Reachable init
  | step {s : St} (e : Ev) : Reachable s → Reachable (step s e)

/-- One uninterrupted sync of each kind. -/
def flush (d : Bool) : List Ev := [.flushRead d, .flushMerge d, .flushFiles d, .flushWrite d, .flushCommit d]
def pull (d : Bool) : List Ev :=
  [.pullRead d, .pullMerge d, .pullRenames d, .pullTombs d false, .pullCommit d, .pullWrite d]

/-! ## Layer 2a: what the protocol keeps -/

@[simp] theorem dev_with_lib (s : St) (L : Lib) (d : Bool) : ({ s with lib := L } : St).dev d = s.dev d := by
  cases d <;> rfl
@[simp] theorem dev_with_files (s : St) (F : List Item) (d : Bool) :
    ({ s with files := F } : St).dev d = s.dev d := by
  cases d <;> rfl
@[simp] theorem localLib_pend (dv : Dev) (p : Pend) : localLib { dv with pend := p } = localLib dv := rfl

/-- Tombstones a continuation carries (its snapshot or its merged library). -/
def pendTombs : Pend → List Tomb
  | .idle => []
  | .fRead D => D.tomb
  | .fMerged lib _ => lib.tomb
  | .fFiles lib _ => lib.tomb
  | .fWritten lib _ => lib.tomb
  | .pRead D _ => D.tomb
  | .pMerged lib _ => lib.tomb
  | .pRenamed lib _ => lib.tomb
  | .pTombed lib _ => lib.tomb
  | .pCommitted lib => lib.tomb

def devTombs (dv : Dev) : List Tomb := dv.tomb ++ pendTombs dv.pend

/-- Every tombstone anywhere: on Drive, in either device's sync state, and in
anything either device has in flight. -/
def allTombs (s : St) : List Tomb := s.lib.tomb ++ devTombs (s.dev false) ++ devTombs (s.dev true)

def noTombFor (g : Nat) (s : St) : Bool := (allTombs s).all (fun t => t.name != g)

theorem devTombs_sub (s : St) (d : Bool) {t : Tomb} (h : t ∈ devTombs (s.dev d)) :
    t ∈ allTombs s := by
  cases d <;> simp [allTombs, h]

theorem allTombs_setDev (s : St) (d : Bool) (v : Dev) (L : Lib)
    (hv : ∀ t ∈ devTombs v, t ∈ allTombs s) (hL : ∀ t ∈ L.tomb, t ∈ allTombs s) :
    ∀ t ∈ allTombs { s.setDev d v with lib := L }, t ∈ allTombs s := by
  intro t ht
  cases d <;> simp only [allTombs, St.setDev, St.dev, List.mem_append] at ht
  · rcases ht with (h | h) | h
    · exact hL t h
    · exact hv t h
    · exact devTombs_sub s true h
  · rcases ht with (h | h) | h
    · exact hL t h
    · exact devTombs_sub s false h
    · exact hv t h

theorem allTombs_setDev' (s : St) (d : Bool) (v : Dev)
    (hv : ∀ t ∈ devTombs v, t ∈ allTombs s) :
    ∀ t ∈ allTombs (s.setDev d v), t ∈ allTombs s := by
  have := allTombs_setDev s d v s.lib hv (fun t h => by simp [allTombs, h])
  cases d <;> exact this

theorem renFile_tomb (acc : Dev × List Item) (q : Key × Key) : (renFile acc q).1.tomb = acc.1.tomb := by
  unfold renFile
  repeat' split
  all_goals rfl

theorem foldl_renFile_tomb (L : List (Key × Key)) :
    ∀ acc : Dev × List Item, (L.foldl renFile acc).1.tomb = acc.1.tomb := by
  induction L with
  | nil => intro acc; rfl
  | cons q qs ih => intro acc; simp only [List.foldl]; rw [ih, renFile_tomb]

theorem flushFilesDev_tomb (dv : Dev) (files : List Item) (lib : Lib) :
    (flushFilesDev dv files lib).1.tomb = dv.tomb := by
  unfold flushFilesDev flushPrePass
  exact foldl_renFile_tomb dv.qRen (dv, files)

theorem flushHalfDev_tp (dv : Dev) (files : List Item) (lib : Lib) (sent : List Key) :
    (flushHalfDev dv files lib sent).1.tomb = dv.tomb ∧ (flushHalfDev dv files lib sent).1.pend = .idle := by
  unfold flushHalfDev flushPrePass
  exact ⟨foldl_renFile_tomb dv.qRen (dv, files), rfl⟩

/-- The file passes leave the device's library alone. -/
theorem renFile_lib (acc : Dev × List Item) (q : Key × Key) :
    localLib (renFile acc q).1 = localLib acc.1 := by
  unfold renFile
  repeat' split
  all_goals rfl

theorem foldl_renFile_lib (L : List (Key × Key)) :
    ∀ acc : Dev × List Item, localLib (L.foldl renFile acc).1 = localLib acc.1 := by
  induction L with
  | nil => intro acc; rfl
  | cons q qs ih => intro acc; simp only [List.foldl]; rw [ih, renFile_lib]

@[simp] theorem flushFilesDev_lib (dv : Dev) (files : List Item) (lib : Lib) :
    localLib (flushFilesDev dv files lib).1 = localLib dv := by
  have h := foldl_renFile_lib dv.qRen (dv, files)
  unfold flushFilesDev flushPrePass
  simp only [localLib] at h ⊢
  exact h

theorem remoteRename_tomb (remote : List Item) (dv : Dev) (r : Ren) :
    (remoteRename remote dv r).tomb = dv.tomb := by
  unfold remoteRename
  split
  · rfl
  · rfl

theorem pullRename_tomb (lib : Lib) (remote : List Item) (dv : Dev) (r : Ren) :
    (pullRename lib remote dv r).tomb = dv.tomb := by
  unfold pullRename
  split
  · unfold moveAside; split <;> rfl
  · exact remoteRename_tomb remote dv r

theorem foldl_pullRename_tomb (lib : Lib) (remote : List Item) (L : List Ren) :
    ∀ dv : Dev, (L.foldl (pullRename lib remote) dv).tomb = dv.tomb := by
  induction L with
  | nil => intro dv; rfl
  | cons r rs ih => intro dv; simp only [List.foldl]; rw [ih, pullRename_tomb]

/-! Per-device facts: which tombstones each device-level function leaves. -/

@[simp] theorem flushMergeDev_tomb (dv : Dev) (D : Lib) : (flushMergeDev dv D).tomb = dv.tomb := rfl
@[simp] theorem flushMergeDev_pendTombs (dv : Dev) (D : Lib) :
    pendTombs (flushMergeDev dv D).pend = (mergeLibrary D (localLib dv)).tomb := rfl
@[simp] theorem flushCommitDev_tomb (dv : Dev) (lib : Lib) (rv : List Nat) :
    (flushCommitDev dv lib rv).tomb = (mergeLibrary lib (localLib dv)).tomb := rfl
@[simp] theorem flushCommitDev_pend (dv : Dev) (lib : Lib) (rv : List Nat) :
    (flushCommitDev dv lib rv).pend = .idle := rfl
@[simp] theorem pullCommitDev_tomb (dv : Dev) (lib : Lib) (R : List Item) :
    (pullCommitDev dv lib R).tomb = (mergeLibrary lib (localLib dv)).tomb := rfl
@[simp] theorem pullCommitDev_pend (dv : Dev) (lib : Lib) (R : List Item) :
    (pullCommitDev dv lib R).pend = .pCommitted (mergeLibrary lib (localLib dv)) := rfl
@[simp] theorem deleteDev_tomb (dv : Dev) (g n : Nat) :
    (deleteDev dv g n).tomb = dv.tomb.filter (fun t => t.name != g) ++ [⟨g, n⟩] := rfl
@[simp] theorem deleteDev_pend (dv : Dev) (g n : Nat) : (deleteDev dv g n).pend = dv.pend := rfl
@[simp] theorem renameDev_tomb (dv : Dev) (a b n : Nat) :
    (renameDev dv a b n).tomb = dv.tomb.filter (fun t => (t.name != a || !ours dv a) && t.name != b) := rfl
@[simp] theorem renameDev_pend (dv : Dev) (a b n : Nat) : (renameDev dv a b n).pend = dv.pend := rfl
@[simp] theorem importDev_tomb (dv : Dev) (g b n : Nat) : (importDev dv g b n).tomb = dv.tomb := rfl
@[simp] theorem importDev_pend (dv : Dev) (g b n : Nat) : (importDev dv g b n).pend = dv.pend := rfl
@[simp] theorem playDev_tomb (dv : Dev) (g b n : Nat) : (playDev dv g b n).tomb = dv.tomb := rfl
@[simp] theorem playDev_pend (dv : Dev) (g b n : Nat) : (playDev dv g b n).pend = dv.pend := rfl
theorem downloadDev_tp (dv : Dev) (F : List Item) (g n : Nat) :
    (downloadDev dv F g n).tomb = dv.tomb ∧ (downloadDev dv F g n).pend = dv.pend := by
  dsimp only [downloadDev]; split <;> exact ⟨rfl, rfl⟩
@[simp] theorem downloadDev_tomb (dv : Dev) (F : List Item) (g n : Nat) :
    (downloadDev dv F g n).tomb = dv.tomb := (downloadDev_tp dv F g n).1
@[simp] theorem downloadDev_pend (dv : Dev) (F : List Item) (g n : Nat) :
    (downloadDev dv F g n).pend = dv.pend := (downloadDev_tp dv F g n).2

theorem pullScanDev_tp (dv : Dev) : (pullScanDev dv).tomb = dv.tomb ∧ (pullScanDev dv).pend = dv.pend := by
  unfold pullScanDev; split <;> exact ⟨rfl, rfl⟩
theorem pullSaveDev_tp (f : Bool) (dv : Dev) (g : Nat) :
    (pullSaveDev f dv g).tomb = dv.tomb ∧ (pullSaveDev f dv g).pend = dv.pend := by
  unfold pullSaveDev; split
  · split
    · split <;> exact ⟨rfl, rfl⟩
    · exact ⟨rfl, rfl⟩
  · exact ⟨rfl, rfl⟩

theorem pullTombsDev_sub (dv : Dev) (lib : Lib) (R : List Item) (r : Bool) (n : Nat) :
    ∀ t ∈ devTombs (pullTombsDev dv lib R r n), t ∈ dv.tomb ∨ t ∈ lib.tomb := by
  intro t ht
  dsimp only [pullTombsDev] at ht
  split at ht
  · simpa [devTombs, pendTombs] using ht
  · split at ht
    · simp only [devTombs, pendTombs, List.mem_append, List.mem_filter] at ht
      rcases ht with h | ⟨h, _⟩
      · exact Or.inl h
      · exact Or.inr h
    · simpa [devTombs, pendTombs] using ht

/-- `v`'s tombstones are among `dv`'s. -/
def DSub (v dv : Dev) : Prop := ∀ t ∈ devTombs v, t ∈ devTombs dv

theorem mem_allTombs_setDev (s : St) (d : Bool) (v : Dev) {t : Tomb}
    (ht : t ∈ allTombs (s.setDev d v)) : t ∈ allTombs s ∨ t ∈ devTombs v := by
  cases d <;> simp only [allTombs, St.setDev, St.dev, List.mem_append] at ht ⊢ <;> grind

theorem mem_allTombs_lib (s : St) (L : Lib) {t : Tomb}
    (ht : t ∈ allTombs { s with lib := L }) : t ∈ allTombs s ∨ t ∈ L.tomb := by
  simp only [allTombs, St.dev, List.mem_append] at ht ⊢; grind

theorem setDev_sub (s : St) (d : Bool) (v : Dev) (h : DSub v (s.dev d)) {t : Tomb}
    (ht : t ∈ allTombs (s.setDev d v)) : t ∈ allTombs s := by
  rcases mem_allTombs_setDev s d v ht with h1 | h1
  · exact h1
  · exact devTombs_sub s d (h t h1)

theorem pend_sub {dv : Dev} {t : Tomb} (h : t ∈ pendTombs dv.pend) : t ∈ devTombs dv := by
  simp [devTombs, h]

theorem tomb_sub {dv : Dev} {t : Tomb} (h : t ∈ dv.tomb) : t ∈ devTombs dv := by
  simp [devTombs, h]

theorem dsub_flushMerge (dv : Dev) (D : Lib) (hp : dv.pend = .fRead D) : DSub (flushMergeDev dv D) dv := by
  intro t ht
  simp only [devTombs, List.mem_append, flushMergeDev_tomb, flushMergeDev_pendTombs] at ht
  rcases ht with h | h
  · exact tomb_sub h
  · rcases List.mem_append.1 (merge_tomb_sub _ _ h) with h' | h'
    · exact pend_sub (by rw [hp]; exact h')
    · exact tomb_sub h'

theorem dsub_flushFiles (dv : Dev) (F : List Item) (lib : Lib) (rv : List Nat)
    (hp : dv.pend = .fMerged lib rv) : DSub { (flushFilesDev dv F lib).1 with pend := .fFiles lib rv } dv := by
  intro t ht
  simp only [devTombs, List.mem_append, flushFilesDev_tomb, pendTombs] at ht
  rcases ht with h | h
  · exact tomb_sub h
  · exact pend_sub (by rw [hp]; exact h)

theorem dsub_idle (dv : Dev) (l : Option (List Nat)) : DSub { dv with pend := .idle, listing := l } dv := by
  intro t ht
  simp only [devTombs, pendTombs, List.append_nil] at ht
  exact tomb_sub ht

theorem dsub_pend (dv : Dev) (p : Pend) (hp : ∀ t ∈ pendTombs p, t ∈ devTombs dv) :
    DSub { dv with pend := p } dv := by
  intro t ht
  simp only [devTombs, List.mem_append] at ht
  rcases ht with h | h
  · exact tomb_sub h
  · exact hp t h

/-- A commit's re-merge only draws on the continuation's library and the
device's own tombstones. -/
theorem remerge_tomb_sub (dv : Dev) (lib : Lib) {t : Tomb}
    (hlib : ∀ t ∈ lib.tomb, t ∈ devTombs dv) (ht : t ∈ (mergeLibrary lib (localLib dv)).tomb) :
    t ∈ devTombs dv := by
  rcases List.mem_append.1 (merge_tomb_sub _ _ ht) with h | h
  · exact hlib t h
  · exact tomb_sub h

theorem dsub_flushCommit (dv : Dev) (lib : Lib) (rv : List Nat) (hp : dv.pend = .fWritten lib rv) :
    DSub (flushCommitDev dv lib rv) dv := by
  intro t ht
  simp only [devTombs, List.mem_append, flushCommitDev_tomb, flushCommitDev_pend, pendTombs,
    List.not_mem_nil, or_false] at ht
  exact remerge_tomb_sub dv lib (fun t h => pend_sub (by rw [hp]; exact h)) ht

theorem dsub_pullMerge (dv : Dev) (D : Lib) (R : List Item) (hp : dv.pend = .pRead D R) :
    DSub { dv with pend := .pMerged (mergeLibrary D (localLib dv)) R } dv := by
  apply dsub_pend
  intro t h
  simp only [pendTombs] at h
  rcases List.mem_append.1 (merge_tomb_sub _ _ h) with h' | h'
  · exact pend_sub (by rw [hp]; exact h')
  · exact tomb_sub h'

theorem dsub_pullRenames (dv : Dev) (lib : Lib) (R : List Item) (hp : dv.pend = .pMerged lib R) :
    DSub { (sortAsc lib.ren).foldl (pullRename lib R) dv with pend := .pRenamed lib R } dv := by
  intro t ht
  simp only [devTombs, List.mem_append, foldl_pullRename_tomb, pendTombs] at ht
  rcases ht with h | h
  · exact tomb_sub h
  · exact pend_sub (by rw [hp]; exact h)

theorem dsub_pullTombs (dv : Dev) (lib : Lib) (R : List Item) (r : Bool) (n : Nat)
    (hp : dv.pend = .pRenamed lib R) : DSub (pullTombsDev dv lib R r n) dv := by
  intro t ht
  rcases pullTombsDev_sub dv lib R r n t ht with h | h
  · exact tomb_sub h
  · exact pend_sub (by rw [hp]; exact h)

theorem dsub_pullCommit (dv : Dev) (lib : Lib) (R : List Item) (hp : dv.pend = .pTombed lib R) :
    DSub (pullCommitDev dv lib R) dv := by
  intro t ht
  simp only [devTombs, List.mem_append, pullCommitDev_tomb, pullCommitDev_pend, pendTombs, or_self] at ht
  exact remerge_tomb_sub dv lib (fun t h => pend_sub (by rw [hp]; exact h)) ht

theorem dsub_rename (dv : Dev) (a b n : Nat) : DSub (renameDev dv a b n) dv := by
  intro t ht
  simp only [devTombs, List.mem_append, renameDev_tomb, renameDev_pend, List.mem_filter] at ht
  rcases ht with ⟨h, _⟩ | h
  · exact tomb_sub h
  · exact pend_sub h

theorem dsub_same (v dv : Dev) (h1 : v.tomb = dv.tomb) (h2 : v.pend = dv.pend) : DSub v dv := by
  intro t ht; simpa [devTombs, h1, h2] using ht

theorem dsub_trans {a b c : Dev} (h1 : DSub a b) (h2 : DSub b c) : DSub a c :=
  fun t ht => h2 t (h1 t ht)

/-- The clash settling touches no tombstone, marker or continuation. -/
theorem moveAside_fields (M : Lib) (F : List Item) (th : Option Entry) (dv : Dev) (g : Nat) :
    (moveAside M F th dv g).tomb = dv.tomb ∧ (moveAside M F th dv g).ren = dv.ren ∧
    (moveAside M F th dv g).pend = dv.pend ∧ (moveAside M F th dv g).blocked = dv.blocked := by
  unfold moveAside; split <;> exact ⟨rfl, rfl, rfl, rfl⟩

theorem foldl_settleClash_fields (D M : Lib) (F : List Item) : ∀ (L : List Nat) (dv : Dev),
    (L.foldl (settleClash D M F) dv).tomb = dv.tomb ∧ (L.foldl (settleClash D M F) dv).ren = dv.ren ∧
    (L.foldl (settleClash D M F) dv).pend = dv.pend ∧ (L.foldl (settleClash D M F) dv).blocked = dv.blocked := by
  intro L
  induction L with
  | nil => intro dv; exact ⟨rfl, rfl, rfl, rfl⟩
  | cons g gs ih =>
    intro dv
    obtain ⟨a, b, c, e⟩ := ih (settleClash D M F dv g)
    obtain ⟨a', b', c', e'⟩ := moveAside_fields M F (theirs D F g) dv g
    exact ⟨a.trans a', b.trans b', c.trans c', e.trans e'⟩

theorem settleMark_fields (D M : Lib) (R F : List Item) (dv : Dev) (g : Nat) :
    (settleMark D M R F dv g).tomb = dv.tomb ∧ (settleMark D M R F dv g).ren = dv.ren ∧
    (settleMark D M R F dv g).pend = dv.pend ∧ (settleMark D M R F dv g).blocked = dv.blocked := by
  unfold settleMark
  split
  · split
    · exact moveAside_fields M F _ dv g
    · exact moveAside_fields M F (theirs D F g) dv g
  · exact ⟨rfl, rfl, rfl, rfl⟩

theorem foldl_settleMark_fields (D M : Lib) (R F : List Item) : ∀ (L : List Nat) (dv : Dev),
    (L.foldl (settleMark D M R F) dv).tomb = dv.tomb ∧ (L.foldl (settleMark D M R F) dv).ren = dv.ren ∧
    (L.foldl (settleMark D M R F) dv).pend = dv.pend ∧
    (L.foldl (settleMark D M R F) dv).blocked = dv.blocked := by
  intro L
  induction L with
  | nil => intro dv; exact ⟨rfl, rfl, rfl, rfl⟩
  | cons g gs ih =>
    intro dv
    obtain ⟨a, b, c, e⟩ := ih (settleMark D M R F dv g)
    obtain ⟨a', b', c', e'⟩ := settleMark_fields D M R F dv g
    exact ⟨a.trans a', b.trans b', c.trans c', e.trans e'⟩

theorem settleDev_fields (R : List Item) (D : Lib) (dv : Dev) :
    (settleDev R D dv).tomb = dv.tomb ∧ (settleDev R D dv).ren = dv.ren ∧
    (settleDev R D dv).pend = dv.pend ∧ (settleDev R D dv).blocked = dv.blocked := by
  obtain ⟨a, b, c, e⟩ := foldl_settleClash_fields D (mergeLibrary D (localLib dv)) (renamedFiles dv.qRen R)
    (((settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv).store.filter
      (clashing (settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv) R)).map (·.game))
    (settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv)
  obtain ⟨a', b', c', e'⟩ := foldl_settleMark_fields D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R)
    dv.marks { dv with held := [], rest := [] }
  exact ⟨a.trans a', b.trans b', c.trans c', e.trans e'⟩

@[simp] theorem settleDev_tomb (R : List Item) (D : Lib) (dv : Dev) :
    (settleDev R D dv).tomb = dv.tomb := (settleDev_fields R D dv).1
@[simp] theorem settleDev_ren (R : List Item) (D : Lib) (dv : Dev) :
    (settleDev R D dv).ren = dv.ren := (settleDev_fields R D dv).2.1
@[simp] theorem settleDev_pend (R : List Item) (D : Lib) (dv : Dev) :
    (settleDev R D dv).pend = dv.pend := (settleDev_fields R D dv).2.2.1

/-- **Where tombstones come from.** One step never produces a tombstone that
was not already somewhere, except the one `deleteGameEverywhere` raises. -/
theorem step_tombs (s : St) (e : Ev) :
    ∀ t ∈ allTombs (step s e), t ∈ allTombs s ∨ ∃ d g, e = .delete d g ∧ t = ⟨g, s.now⟩ := by
  intro t ht
  cases e with
  | flushRead d =>
    left; dsimp only [step] at ht; split at ht
    · rcases mem_allTombs_setDev s d _ ht with h | h
      · exact h
      · simp only [devTombs, pendTombs, List.mem_append] at h
        rcases h with h | h
        · exact devTombs_sub s d (tomb_sub h)
        · simp [allTombs, h]
    · exact ht
  | flushMerge d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i D hp
      have hp' : (settleDev s.files D (s.dev d)).pend = .fRead D := by rw [settleDev_pend, hp]
      exact setDev_sub s d _ (dsub_trans (dsub_flushMerge _ _ hp')
        (dsub_same _ _ (settleDev_tomb _ _ _) (settleDev_pend _ _ _))) ht
    · exact ht
  | flushFiles d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib rv hp; exact setDev_sub s d _ (dsub_flushFiles _ _ _ _ hp) ht
    · exact ht
  | flushHalf d sent =>
    left; dsimp only [step] at ht; split at ht
    · refine setDev_sub s d _ ?_ ht
      intro t h
      simp only [devTombs, (flushHalfDev_tp _ _ _ _).1, (flushHalfDev_tp _ _ _ _).2, pendTombs,
        List.append_nil] at h
      exact tomb_sub h
    · exact ht
  | flushWrite d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib rv hp
      rcases mem_allTombs_lib _ _ ht with h | h
      · exact setDev_sub s d _ (dsub_pend _ _ (fun t h => pend_sub (by rw [hp]; simpa [pendTombs] using h))) h
      · exact devTombs_sub s d (pend_sub (by rw [hp]; exact h))
    · exact ht
  | flushKeep d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib rv hp
      split at ht
      · exact setDev_sub s d _ (dsub_pend _ _ (fun t h => pend_sub (by rw [hp]; simpa [pendTombs] using h))) ht
      · exact ht
    · exact ht
  | flushCommit d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib rv hp; exact setDev_sub s d _ (dsub_flushCommit _ _ _ hp) ht
    · exact ht
  | pullRead d =>
    left; dsimp only [step] at ht; split at ht
    · rcases mem_allTombs_setDev s d _ ht with h | h
      · exact h
      · simp only [devTombs, pendTombs, List.mem_append] at h
        rcases h with h | h
        · exact devTombs_sub s d (tomb_sub h)
        · simp [allTombs, h]
    · exact ht
  | pullMerge d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i D R hp
      have hp' : (settleDev R D (s.dev d)).pend = .pRead D R := by rw [settleDev_pend, hp]
      exact setDev_sub s d _ (dsub_trans (dsub_pullMerge _ _ _ hp')
        (dsub_same _ _ (settleDev_tomb _ _ _) (settleDev_pend _ _ _))) ht
    · exact ht
  | pullRenames d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib R hp; exact setDev_sub s d _ (dsub_pullRenames _ _ _ hp) ht
    · exact ht
  | pullTombs d restore =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib R hp; exact setDev_sub s d _ (dsub_pullTombs _ _ _ _ _ hp) ht
    · exact ht
  | pullCommit d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib R hp; exact setDev_sub s d _ (dsub_pullCommit _ _ _ hp) ht
    · exact ht
  | pullWrite d =>
    left; dsimp only [step] at ht; split at ht
    · rename_i lib hp
      rcases mem_allTombs_lib _ _ ht with h | h
      · exact setDev_sub s d _ (dsub_idle _ _) h
      · exact devTombs_sub s d (pend_sub (by rw [hp]; exact h))
    · exact ht
  | pullKeep d =>
    left; dsimp only [step] at ht; split at ht
    · split at ht
      · exact setDev_sub s d _ (dsub_idle _ _) ht
      · exact ht
    · exact ht
  | delete d g =>
    dsimp only [step] at ht
    have ht' : t ∈ allTombs (s.setDev d (deleteDev (s.dev d) g s.now)) := ht
    rcases mem_allTombs_setDev s d _ ht' with h | h
    · exact Or.inl h
    · simp only [devTombs, List.mem_append, deleteDev_tomb, deleteDev_pend, List.mem_filter,
        List.mem_singleton] at h
      rcases h with (⟨h, _⟩ | h) | h
      · exact Or.inl (devTombs_sub s d (tomb_sub h))
      · exact Or.inr ⟨d, g, rfl, h⟩
      · exact Or.inl (devTombs_sub s d (pend_sub h))
  | rename d a b =>
    left; dsimp only [step] at ht; split at ht
    · exact setDev_sub s d _ (dsub_rename _ _ _ _) ht
    · exact ht
  | importRom d g blob =>
    left; dsimp only [step] at ht
    exact setDev_sub s d (importDev (s.dev d) g blob s.now) (dsub_same _ _ rfl rfl) ht
  | play d g blob =>
    left; dsimp only [step] at ht; split at ht
    · exact setDev_sub s d (playDev (s.dev d) g blob s.now) (dsub_same _ _ rfl rfl) ht
    · exact ht
  | download d g =>
    left; dsimp only [step] at ht
    exact setDev_sub s d _ (dsub_same _ _ (downloadDev_tomb _ _ _ _) (downloadDev_pend _ _ _ _)) ht
  | syncTap d =>
    left; dsimp only [step] at ht
    exact setDev_sub s d (syncTapDev (s.dev d)) (dsub_same _ _ rfl rfl) ht
  | pullScan d =>
    left; dsimp only [step] at ht
    exact setDev_sub s d _ (dsub_same _ _ (pullScanDev_tp _).1 (pullScanDev_tp _).2) ht
  | pullSave d g =>
    left; dsimp only [step] at ht
    exact setDev_sub s d _ (dsub_same _ _ (pullSaveDev_tp _ _ _).1 (pullSaveDev_tp _ _ _).2) ht
  | blockMoves d on =>
    left; dsimp only [step] at ht
    exact setDev_sub s d { s.dev d with blocked := on } (dsub_same _ _ rfl rfl) ht
  | restore d g blob =>
    left; dsimp only [step] at ht; split at ht
    · exact setDev_sub s d (restoreDev (s.dev d) g blob) (dsub_same _ _ rfl rfl) ht
    · exact ht
  | reset d g =>
    left; dsimp only [step] at ht
    exact setDev_sub s d (resetDev (s.dev d) g) (dsub_same _ _ rfl rfl) ht

theorem step_deleted_sub (s : St) (e : Ev) : ∀ t ∈ s.deleted, t ∈ (step s e).deleted := by
  intro t ht
  cases e <;> dsimp only [step] <;> (try split) <;> (try split) <;> simp [ht]

/-- **Every tombstone anywhere was raised by a delete.** -/
theorem tomb_origin {s : St} (h : Reachable s) : ∀ t ∈ allTombs s, t ∈ s.deleted := by
  induction h with
  | init => intro t ht; simp [allTombs, init, Lib.empty, devTombs, Dev.empty, pendTombs, St.dev] at ht
  | @step s0 e _ ih =>
    intro t ht
    rcases step_tombs s0 e t ht with h | ⟨d, g, rfl, rfl⟩
    · exact step_deleted_sub s0 _ t (ih t h)
    · simp [step]

/-- **A tombstone gone from everywhere is gone for good**: once no copy is
left on Drive, in either device's sync state or in anything in flight, no
sequence of syncs, plays, imports, downloads or renames brings one back; only
deleting the game again does. -/
theorem tomb_lost_forever (g : Nat) : ∀ (es : List Ev) (s : St), noTombFor g s = true →
    (∀ e ∈ es, ∀ d, e ≠ .delete d g) → noTombFor g (run s es) = true := by
  intro es
  induction es with
  | nil => intro s h _; exact h
  | cons e es ih =>
    intro s h hes
    apply ih (step s e) _ (fun e' he' d => hes e' (List.mem_cons_of_mem _ he') d)
    simp only [noTombFor, List.all_eq_true, bne_iff_ne, ne_eq] at h ⊢
    intro t ht
    rcases step_tombs s e t ht with h1 | ⟨d, g', rfl, rfl⟩
    · exact h t h1
    · intro hg
      exact hes _ List.mem_cons_self d (by simp only at hg; rw [hg])

/-- The device an event runs on. -/
def Ev.dev : Ev → Bool
  | .flushRead d | .flushMerge d | .flushFiles d | .flushHalf d _ | .flushWrite d | .flushKeep d | .flushCommit d => d
  | .pullRead d | .pullMerge d | .pullRenames d | .pullTombs d _ | .pullCommit d | .pullWrite d
  | .pullKeep d => d
  | .delete d _ | .rename d _ _ | .importRom d _ _ | .play d _ _ | .download d _ => d
  | .syncTap d => d
  | .pullScan d | .pullSave d _ => d
  | .blockMoves d _ => d
  | .restore d _ _ | .reset d _ => d

/-- **The other device cannot touch this one's sync state**: in particular a
Drive lost update can take a tombstone or marker off Drive, never out of the
`syncState` of the device that holds it. -/
theorem step_other_dev (s : St) (e : Ev) (d : Bool) (h : e.dev ≠ d) : (step s e).dev d = s.dev d := by
  have h' : d ≠ e.dev := fun x => h x.symm
  cases e <;> simp only [Ev.dev] at h' <;> dsimp only [step] <;> (try split) <;> (try split) <;>
    first
    | rfl
    | (cases d <;> rename_i d' <;> cases d' <;> simp_all [St.setDev, St.dev])
    | (cases d <;> simp_all [St.setDev, St.dev])

/-! The steps of one flush, each from the continuation it resumes. -/

/-! ### No commit drops a tombstone the device holds

This is what the stale commits broke (`regress_delete_during_flush`,
`regress_delete_during_pull`): now, over every interleaving, a tombstone a
device holds is only ever given up for a newer play of that name in the
library the commit adopts ("a later play says the delete was not meant"),
or by the person renaming or deleting that game on this device. -/

/-- The library a commit about to run on this device would adopt: the
continuation's library re-merged with the device's library as it is now. -/
def adopting (dv : Dev) : Option Lib :=
  match dv.pend with
  | .fWritten lib _ => some (mergeLibrary lib (localLib dv))
  | .pTombed lib _ => some (mergeLibrary lib (localLib dv))
  | _ => none

theorem pullTombsDev_tomb (dv : Dev) (lib : Lib) (R : List Item) (r : Bool) (n : Nat) :
    (pullTombsDev dv lib R r n).tomb = dv.tomb := by
  unfold pullTombsDev; simp only; split
  · rfl
  · split <;> rfl

theorem step_keeps_tomb (s : St) (e : Ev) (d : Bool) (t : Tomb) (ht : t ∈ (s.dev d).tomb) :
    (∃ t' ∈ ((step s e).dev d).tomb, t'.name = t.name ∧ t.ts ≤ t'.ts) ∨
    (∃ L, adopting (s.dev d) = some L ∧ ∃ x ∈ L.recents, x.name = t.name ∧ t.ts < x.ts) ∨
    (∃ b, e = .rename d t.name b ∨ e = .rename d b t.name) ∨
    e = .delete d t.name := by
  have keep : ((step s e).dev d).tomb = (s.dev d).tomb →
      (∃ t' ∈ ((step s e).dev d).tomb, t'.name = t.name ∧ t.ts ≤ t'.ts) :=
    fun h => ⟨t, h ▸ ht, rfl, Nat.le_refl _⟩
  by_cases hd : e.dev ≠ d
  · exact Or.inl (keep (by rw [step_other_dev s e d hd]))
  have hd : e.dev = d := by simpa using hd
  have hmem : t ∈ (localLib (s.dev d)).tomb := ht
  cases e with
  | flushRead d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | flushMerge d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | flushFiles d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev, flushFilesDev_tomb])))
  | flushHalf d' sent =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev, (flushHalfDev_tp _ _ _ _).1])))
  | flushWrite d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | flushKeep d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      simp only [step]; split <;> (try split) <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | flushCommit d' =>
    simp only [Ev.dev] at hd; subst hd
    cases hp : (s.dev d').pend with
    | fWritten lib rv =>
      have hs : (step s (.flushCommit d')).dev d' = flushCommitDev (s.dev d') lib rv := by
        simp only [step, hp]; simp
      rcases merge_tomb_survives lib (localLib (s.dev d')) t (List.mem_append_right _ hmem) with h | h
      · left; rw [hs, flushCommitDev_tomb]; exact h
      · right; left; exact ⟨_, by simp [adopting, hp], h⟩
    | _ => exact Or.inl (keep (by simp [step, hp]))
  | pullRead d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | pullMerge d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | pullRenames d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev, foldl_pullRename_tomb])))
  | pullTombs d' restore =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev, pullTombsDev_tomb])))
  | pullCommit d' =>
    simp only [Ev.dev] at hd; subst hd
    cases hp : (s.dev d').pend with
    | pTombed lib R =>
      have hs : (step s (.pullCommit d')).dev d' = pullCommitDev (s.dev d') lib R := by
        simp only [step, hp]; simp
      rcases merge_tomb_survives lib (localLib (s.dev d')) t (List.mem_append_right _ hmem) with h | h
      · left; rw [hs, pullCommitDev_tomb]; exact h
      · right; left; exact ⟨_, by simp [adopting, hp], h⟩
    | _ => exact Or.inl (keep (by simp [step, hp]))
  | pullWrite d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | pullKeep d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      simp only [step]; split <;> (try split) <;> first | rfl | (cases d' <;> simp [St.setDev, St.dev])))
  | delete d' g =>
    simp only [Ev.dev] at hd; subst hd
    by_cases hg : g = t.name
    · subst hg; exact Or.inr (Or.inr (Or.inr rfl))
    · left
      refine ⟨t, ?_, rfl, Nat.le_refl _⟩
      have : ((step s (.delete d' g)).dev d') = deleteDev (s.dev d') g s.now := by
        cases d' <;> rfl
      rw [this, deleteDev_tomb]
      simp only [List.mem_append, List.mem_filter]
      left; exact ⟨ht, by simpa using fun h => hg h.symm⟩
  | rename d' a b =>
    simp only [Ev.dev] at hd; subst hd
    by_cases ha : a = t.name
    · subst ha; exact Or.inr (Or.inr (Or.inl ⟨b, Or.inl rfl⟩))
    by_cases hb : b = t.name
    · subst hb; exact Or.inr (Or.inr (Or.inl ⟨a, Or.inr rfl⟩))
    left
    refine ⟨t, ?_, rfl, Nat.le_refl _⟩
    simp only [step]
    split
    · have : (({ s.setDev d' (renameDev (s.dev d') a b s.now) with now := s.now + 1 } : St).dev d') =
          renameDev (s.dev d') a b s.now := by cases d' <;> rfl
      rw [this, renameDev_tomb, List.mem_filter]
      refine ⟨ht, ?_⟩
      simp only [Bool.and_eq_true, Bool.or_eq_true, bne_iff_ne, ne_eq]
      exact ⟨Or.inl fun h => ha h.symm, fun h => hb h.symm⟩
    · exact ht
  | importRom d' g blob =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      have : ((step s (.importRom d' g blob)).dev d') = importDev (s.dev d') g blob s.now := by
        cases d' <;> rfl
      rw [this]; rfl))
  | play d' g blob =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      simp only [step]; split
      · have : (({ s.setDev d' (playDev (s.dev d') g blob s.now) with now := s.now + 1 } : St).dev d') =
            playDev (s.dev d') g blob s.now := by cases d' <;> rfl
        rw [this]; rfl
      · rfl))
  | download d' g =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      have : ((step s (.download d' g)).dev d') = downloadDev (s.dev d') s.files g s.now := by
        cases d' <;> rfl
      rw [this, downloadDev_tomb]))
  | syncTap d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      have : ((step s (.syncTap d')).dev d') = syncTapDev (s.dev d') := by cases d' <;> rfl
      rw [this]; rfl))
  | pullScan d' =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      have : ((step s (.pullScan d')).dev d') = pullScanDev (s.dev d') := by cases d' <;> rfl
      rw [this]; exact (pullScanDev_tp _).1))
  | pullSave d' g =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by
      have : ((step s (.pullSave d' g)).dev d') = pullSaveDev true (s.dev d') g := by cases d' <;> rfl
      rw [this]; exact (pullSaveDev_tp _ _ _).1))
  | blockMoves d' on =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by cases d' <;> rfl))
  | restore d' g blob =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by simp only [step]; split <;> cases d' <;> rfl))
  | reset d' g =>
    simp only [Ev.dev] at hd; subst hd
    exact Or.inl (keep (by cases d' <;> rfl))


theorem step_flushRead_of (s : St) (d : Bool) (h : (s.dev d).pend = .idle) :
    (step s (.flushRead d)).dev d =
      { s.dev d with pend := .fRead s.lib, seen := s.lib, listing := some (s.files.map (·.game)) } ∧
    (step s (.flushRead d)).lib = s.lib ∧ (step s (.flushRead d)).files = s.files := by
  simp only [step, h]; exact ⟨by simp, by simp, by simp⟩
theorem step_flushMerge_of (s : St) (d : Bool) (D : Lib) (h : (s.dev d).pend = .fRead D) :
    (step s (.flushMerge d)).dev d = flushMergeDev (settleDev s.files D (s.dev d)) D ∧
    (step s (.flushMerge d)).lib = s.lib := by
  simp only [step, h]; exact ⟨by simp, by simp⟩
theorem step_flushFiles_of (s : St) (d : Bool) (lib : Lib) (rv : List Nat)
    (h : (s.dev d).pend = .fMerged lib rv) :
    (step s (.flushFiles d)).dev d = { (flushFilesDev (s.dev d) s.files lib).1 with pend := .fFiles lib rv } ∧
    (step s (.flushFiles d)).lib = s.lib := by
  simp only [step, h]; constructor <;> cases d <;> first | rfl | trivial
theorem step_flushWrite_of (s : St) (d : Bool) (lib : Lib) (rv : List Nat)
    (h : (s.dev d).pend = .fFiles lib rv) :
    (step s (.flushWrite d)).dev d = { s.dev d with pend := .fWritten lib rv } ∧
    (step s (.flushWrite d)).lib = lib := by
  simp only [step, h]; constructor <;> cases d <;> first | rfl | trivial
theorem step_flushCommit_of (s : St) (d : Bool) (lib : Lib) (rv : List Nat)
    (h : (s.dev d).pend = .fWritten lib rv) :
    (step s (.flushCommit d)).dev d = flushCommitDev (s.dev d) lib rv ∧
    (step s (.flushCommit d)).lib = s.lib := by
  simp only [step, h]; exact ⟨by simp, by simp⟩

theorem moveAside_ps (M : Lib) (F : List Item) (th : Option Entry) (dv : Dev) (g : Nat) (p : Pend) (x : Lib)
    (l : Option (List Nat)) :
    moveAside M F th { dv with pend := p, seen := x, listing := l } g =
      { moveAside M F th dv g with pend := p, seen := x, listing := l } := by
  unfold moveAside freshName takenNames; split <;> rfl

theorem foldl_settleClash_ps (D M : Lib) (F : List Item) (p : Pend) (x : Lib) (l : Option (List Nat)) :
    ∀ (L : List Nat) (dv : Dev), L.foldl (settleClash D M F) { dv with pend := p, seen := x, listing := l } =
      { L.foldl (settleClash D M F) dv with pend := p, seen := x, listing := l } := by
  intro L
  induction L with
  | nil => intro dv; rfl
  | cons g gs ih => intro dv; simp only [List.foldl]; unfold settleClash at ih ⊢; rw [moveAside_ps, ih]

theorem settleMark_ps (D M : Lib) (R F : List Item) (dv : Dev) (g : Nat) (p : Pend) (x : Lib)
    (l : Option (List Nat)) :
    settleMark D M R F { dv with pend := p, seen := x, listing := l } g =
      { settleMark D M R F dv g with pend := p, seen := x, listing := l } := by
  have hc : restConflict M R F { dv with pend := p, seen := x, listing := l } g = restConflict M R F dv g := rfl
  unfold settleMark
  rw [hc, moveAside_ps]
  by_cases h : restConflict M R F dv g = true <;> by_cases hb : dv.blocked = true <;> simp only [h, hb] <;> rfl

theorem foldl_settleMark_ps (D M : Lib) (R F : List Item) (p : Pend) (x : Lib) (l : Option (List Nat)) :
    ∀ (L : List Nat) (dv : Dev), L.foldl (settleMark D M R F) { dv with pend := p, seen := x, listing := l } =
      { L.foldl (settleMark D M R F) dv with pend := p, seen := x, listing := l } := by
  intro L
  induction L with
  | nil => intro dv; rfl
  | cons g gs ih => intro dv; simp only [List.foldl]; rw [settleMark_ps, ih]

/-- The settling reads neither the continuation nor what the sync read (`seen`, `listing`). -/
theorem settleDev_ps (R : List Item) (D : Lib) (dv : Dev) (p : Pend) (x : Lib) (l : Option (List Nat)) :
    settleDev R D { dv with pend := p, seen := x, listing := l } =
      { settleDev R D dv with pend := p, seen := x, listing := l } := by
  have h : settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R)
      { dv with pend := p, seen := x, listing := l } =
      { settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv with
        pend := p, seen := x, listing := l } :=
    foldl_settleMark_ps D _ R _ p x l dv.marks { dv with held := [], rest := [] }
  have h' : localLib { dv with pend := p, seen := x, listing := l } = localLib dv := rfl
  unfold settleDev
  simp only [h']
  rw [h]
  exact foldl_settleClash_ps D _ _ p x l _ (settleMarks D _ R _ dv)

/-- **An uninterrupted flush** writes the merge of Drive's library and the
device's (its ROM name clashes settled first), then commits it into a device
whose library is the settled one (the file passes do not touch it). -/
theorem run_flush (s : St) (d : Bool) (hidle : (s.dev d).pend = .idle) :
    (run s (flush d)).lib = mergeLibrary s.lib (localLib (settleDev s.files s.lib (s.dev d))) ∧
    ∃ dv' rv, (run s (flush d)).dev d =
        flushCommitDev dv' (mergeLibrary s.lib (localLib (settleDev s.files s.lib (s.dev d)))) rv ∧
      localLib dv' = localLib (settleDev s.files s.lib (s.dev d)) := by
  have e : run s (flush d) = step (step (step (step (step s (.flushRead d)) (.flushMerge d))
      (.flushFiles d)) (.flushWrite d)) (.flushCommit d) := rfl
  rw [e]
  obtain ⟨d1, l1, f1⟩ := step_flushRead_of s d hidle
  generalize step s (.flushRead d) = s1 at d1 l1 f1
  obtain ⟨d2, l2⟩ := step_flushMerge_of s1 d s.lib (by rw [d1])
  generalize step s1 (.flushMerge d) = s2 at d2 l2
  obtain ⟨rv, hrv⟩ : ∃ rv, (s2.dev d).pend =
      .fMerged (mergeLibrary s.lib (localLib (settleDev s.files s.lib (s.dev d)))) rv := by
    rw [d2, d1, f1, settleDev_ps]; exact ⟨_, rfl⟩
  have loc2 : localLib (s2.dev d) = localLib (settleDev s.files s.lib (s.dev d)) := by
    rw [d2, d1, f1, settleDev_ps]; rfl
  obtain ⟨d3, l3⟩ := step_flushFiles_of s2 d _ rv hrv
  generalize step s2 (.flushFiles d) = s3 at d3 l3
  obtain ⟨d4, l4⟩ := step_flushWrite_of s3 d _ rv (by rw [d3])
  generalize step s3 (.flushWrite d) = s4 at d4 l4
  obtain ⟨d5, l5⟩ := step_flushCommit_of s4 d _ rv (by rw [d4])
  generalize step s4 (.flushCommit d) = s5 at d5 l5
  refine ⟨by rw [l5, l4], _, rv, d5, ?_⟩
  rw [d4, localLib_pend, d3, localLib_pend, flushFilesDev_lib, loc2]

/-- **A device's next uninterrupted flush re-asserts every tombstone it
holds** (or the library now holds a newer entry for that name: a later play
revived the game). So a Drive lost update delays a tombstone, never loses it,
as long as it was in `syncState.tomb` when the flush merged. -/
theorem resync_reasserts_tomb (s : St) (d : Bool) (hidle : (s.dev d).pend = .idle)
    (t : Tomb) (ht : t ∈ (s.dev d).tomb) :
    ((∃ t' ∈ (run s (flush d)).lib.tomb, t'.name = t.name ∧ t.ts ≤ t'.ts) ∨
     (∃ e ∈ (run s (flush d)).lib.recents, e.name = t.name ∧ t.ts < e.ts)) ∧
    ((∃ t' ∈ ((run s (flush d)).dev d).tomb, t'.name = t.name ∧ t.ts ≤ t'.ts) ∨
     (∃ e ∈ (mergeLibrary (run s (flush d)).lib (localLib (settleDev s.files s.lib (s.dev d)))).recents,
        e.name = t.name ∧ t.ts < e.ts)) := by
  obtain ⟨hlib, dv', rv, hdev, hloc⟩ := run_flush s d hidle
  have hmem : t ∈ (localLib (settleDev s.files s.lib (s.dev d))).tomb := by simp [localLib, ht]
  refine ⟨?_, ?_⟩
  · rw [hlib]; exact merge_tomb_survives _ _ t (List.mem_append_right _ hmem)
  · rw [hdev, hlib, flushCommitDev_tomb, hloc]
    exact merge_tomb_survives _ _ t (List.mem_append_right _ hmem)

/-- **A rename moves everything, in one transaction**: every record under the
old name is under the new one, bytes unchanged, and nothing is left under the
old name. `dbMoveKeys` (621-668) is a single IndexedDB transaction that also
writes recent and the sync state, so a page that dies mid-rename leaves the
whole rename or none of it: no key can be orphaned by it. -/
theorem rename_moves_everything (s : St) (d : Bool) (a b : Nat) (h : renameOk (s.dev d) a b = true) :
    ((step s (.rename d a b)).dev d).store.map (·.blob) = (s.dev d).store.map (·.blob) ∧
    (∀ i ∈ ((step s (.rename d a b)).dev d).store, i.game ≠ a) ∧
    (∀ i ∈ (s.dev d).store, i.game = a → ⟨b, i.kind, i.blob⟩ ∈ ((step s (.rename d a b)).dev d).store) := by
  have hab : a ≠ b := by
    simp only [renameOk, Bool.and_eq_true, bne_iff_ne] at h; exact h.1.1
  have e1 : ((step s (.rename d a b)).dev d) = renameDev (s.dev d) a b s.now := by
    cases d <;> simp only [St.dev] at h <;> simp [step, h, St.setDev, St.dev]
  rw [e1]
  refine ⟨?_, ?_, ?_⟩
  · simp only [renameDev, List.map_map]
    congr 1; funext i; simp only [Function.comp]; split <;> rfl
  · intro i hi
    simp only [renameDev, List.mem_map] at hi
    obtain ⟨j, _, rfl⟩ := hi
    split
    · exact fun x => hab x.symm
    · rename_i hj; simpa using hj
  · intro i hi hg
    simp only [renameDev, List.mem_map]
    exact ⟨i, hi, by simp [hg]⟩

theorem run_reachable {s : St} (h : Reachable s) : ∀ es : List Ev, Reachable (run s es) := by
  intro es
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih (Reachable.step e h)

/-! ## Layer 2b: the findings' traces, run against the fixed code

Each trace is a list of events run from `init`; every event is one JS
segment between awaits, fired in an order a browser allows. Each was a
`bug_*` against dd7ba741f; each is now a `regress_*` showing the same trace
ends safely. The general statements behind them are `step_keeps_tomb`
(Layer 2a) and `merge_idem` (Layer 1d). -/

set_option maxRecDepth 8000

/-- Device 0 imports game 7 (ROM bytes 70) and syncs; device 1 pulls the
library and downloads the game. -/

def setupA : List Ev := [.importRom false 7 70] ++ flush false ++ pull true ++ [.download true 7]

/-- Device 0 plays 7 (save 71), which schedules a flush. While that flush is
still in flight (past its merge, while the save is uploading or the library
write is awaiting) the person taps Delete on 7. -/
def raceA : List Ev :=
  [.play false 7 71, .flushRead false, .flushMerge false, .flushFiles false,
   .delete false 7, .flushWrite false, .flushCommit false]

/-- Ordinary syncs afterwards (triggers: 2s debounce, visibilitychange, the
3-minute poll). -/
def settleA : List Ev := flush false ++ pull false ++ pull true ++ flush true ++ pull false

/-- **Fixed: a delete made while a flush is in flight sticks** (was
`bug_delete_during_flush_resurrects`, where the commit's stale merge dropped
the tombstone for good and ordinary syncs brought 7 back everywhere). The
commit's re-merge keeps the tombstone; the syncs carry it to Drive and to
device 1, which removes the game and its files. -/
theorem regress_delete_during_flush :
    let s1 := run init (setupA ++ raceA)
    let s2 := run s1 settleA
    s1.deleted = [⟨7, 4⟩] ∧ (⟨7, 4⟩ : Tomb) ∈ s1.d0.tomb ∧
    s2.lib.tomb = [⟨7, 4⟩] ∧ names s2.lib.recents = [] ∧ names s2.d0.recent = [] ∧
    names s2.d1.recent = [] ∧ s2.d1.store = [] ∧ s2.files = [] := by
  decide

/-- The trace is a run of the model. -/
theorem raceA_reachable : Reachable (run init (setupA ++ raceA ++ settleA)) :=
  run_reachable Reachable.init _

/-- A pull in flight on device 0; the person deletes 7 while it is downloading
saves/pictures, after its merge. -/
def raceB : List Ev :=
  [.pullRead false, .pullMerge false, .pullRenames false, .pullTombs false false,
   .delete false 7, .pullCommit false]

/-- **Fixed: a delete made while a pull is in flight stays deleted** (was
`bug_delete_during_pull_resurrects`): no tile comes back, the tombstone is
kept, and the pull's own library write already carries it to Drive. -/
theorem regress_delete_during_pull :
    let s := run init (setupA ++ raceB ++ [.pullWrite false])
    names s.d0.recent = [] ∧ s.d0.tomb = [⟨7, 3⟩] ∧ s.lib.tomb = [⟨7, 3⟩] := by
  decide

/-- A pull in flight on device 0; the person imports game 9 (ROM 90), e.g.
the file picker closing fires visibilitychange, whose flush-then-pull races
the import. -/
def raceC : List Ev :=
  [.pullRead false, .pullMerge false, .importRom false 9 90, .pullRenames false,
   .pullTombs false false, .pullCommit false, .pullWrite false]

/-- **Fixed: a game imported while a pull is in flight keeps its tile and
reaches the library** (was `bug_import_during_pull_orphans`). -/
theorem regress_import_during_pull :
    let s := run init (raceC ++ flush false ++ pull false)
    names s.d0.recent = [9] ∧ names s.lib.recents = [9] ∧ hasKey s.files (9, 0) = true := by
  decide

/-- Import game 1 (ROM 10, save 11); rename 1→2 and sync; rename it back
2→1 and flush. -/
def setupD : List Ev := [.importRom false 1 10, .play false 1 11] ++ flush false ++
  [.rename false 1 2] ++ flush false ++ pull false ++ [.rename false 2 1] ++ flush false

def cycleD : List Ev := pull false ++ flush false

/-- **Fixed: renaming a game back settles** (was `bug_rename_undo_oscillates`,
where every pull re-applied 1→2 then 2→1, toasting twice, and the Drive files
flipped names on every sync). The undo's entry claims name 1, which spends the
old 1→2 marker: after one sync cycle nothing changes any more. -/
theorem regress_rename_undo_settles :
    let s1 := run init (setupD ++ cycleD)
    run s1 cycleD = s1 ∧ s1.d0.toasts = 0 ∧ s1.files.map (·.game) = [1, 1] ∧
    names s1.lib.recents = [1] ∧ s1.d0.store.map (·.game) = [1, 1] := by
  decide +kernel

/-- **Fixed: a save made after the undo reaches Drive and stays** (was
`bug_rename_undo_loses_save`, where the churn deleted the newest save as a
"raced duplicate" and a second device downloaded the old one). -/
theorem regress_rename_undo_keeps_save :
    let s := run init (setupD ++ cycleD ++ [.play false 1 12] ++ flush false ++ cycleD ++
      [.download true 1])
    (⟨1, 1, 12⟩ : Item) ∈ s.d0.store ∧ (⟨1, 1, 12⟩ : Item) ∈ s.files ∧
    (⟨1, 1, 11⟩ : Item) ∉ s.files ∧ (⟨1, 1, 12⟩ : Item) ∈ s.d1.store := by
  decide

/-- **Fixed: after the undo, a play moves the game up again** (was
`bug_rename_undo_freezes_recency`: the never-retired 1→2 marker pinned every
play under it). -/
theorem regress_rename_undo_recency :
    let s1 := run init (setupD ++ cycleD ++ [.play false 1 12])
    let s2 := run s1 (flush false ++ pull false)
    s1.now = 6 ∧ s1.d0.recent = [⟨1, 5, 4⟩] ∧ s2.lib.recents = [⟨1, 5, 4⟩] := by
  decide

/-- Games "B" (1, ROM 10, no save) and "A" (2, ROM 20, save 21); rename B→C
(1→3) and sync. -/
def setupE : List Ev := [.importRom false 1 10, .importRom false 2 20, .play false 2 21] ++
  flush false ++ pull false ++ [.rename false 1 3] ++ flush false ++ pull false

/-- **Fixed: renaming a game into a name another game was renamed away from
keeps the two apart** (was `bug_rename_into_retired_name`, where the stale
B→C marker captured the renamed game and moved its save onto C's ROM). -/
theorem regress_rename_into_retired_name :
    let s1 := run init (setupE ++ [.rename false 2 1] ++ flush false ++ pull false)
    let s2 := run s1 (flush false)
    names s1.d0.recent = [1, 3] ∧ names s1.lib.recents = [1, 3] ∧
    (⟨1, 0, 20⟩ : Item) ∈ s1.d0.store ∧ (⟨1, 1, 21⟩ : Item) ∈ s1.d0.store ∧
    s2.files = [⟨3, 0, 10⟩, ⟨1, 0, 20⟩, ⟨1, 1, 21⟩] := by
  decide

/-- Device 0 imports 5 and syncs; device 1 pulls and downloads it. -/
def setupF : List Ev := [.importRom false 5 50] ++ flush false ++ pull true ++ [.download true 5]

/-- Device 1 reads the library; device 0 deletes 5 and flushes (Drive now
has the tombstone); device 1 finishes its flush and overwrites the library
with its stale merge. No If-Match / revision check on the library write. -/
def raceF : List Ev := [.flushRead true, .delete false 5] ++ flush false ++
  [.flushMerge true, .flushFiles true, .flushWrite true, .flushCommit true]

/-- **The Drive lost-update race only delays a tombstone.** Device 1's stale
write takes the tombstone off Drive, but device 0 still holds it
(`step_other_dev`) and its next flush puts it back (`resync_reasserts_tomb`);
device 1's next pull then removes the game. -/
theorem race_delays_tomb :
    let s1 := run init (setupF ++ raceF)
    let s2 := run s1 (flush false ++ pull true)
    s1.lib.tomb = [] ∧ s1.d0.tomb = [⟨5, 3⟩] ∧
    s2.lib.tomb = [⟨5, 3⟩] ∧ s2.d1.store = [] ∧ names s2.d1.recent = [] := by
  decide

/-! ### A library left unchanged is not written (`libraryUnchanged`, da1d7c55) -/

/-- **A skip never changes Drive**, and when Drive still holds what the sync
read, skipping is the write: the two paths reach the same state. -/
theorem keep_leaves_drive (s : St) (d : Bool) :
    (step s (.flushKeep d)).lib = s.lib ∧ (step s (.pullKeep d)).lib = s.lib := by
  constructor <;> simp only [step] <;> split <;> (try split) <;> simp

theorem keep_eq_write (s : St) (d : Bool) (lib : Lib) (rv : List Nat)
    (hp : (s.dev d).pend = .fFiles lib rv) (hs : (s.dev d).seen = lib) (hd : s.lib = lib) :
    step s (.flushKeep d) = step s (.flushWrite d) := by
  simp only [step, hp, hs, ite_true]
  cases d <;> cases s <;> simp_all [St.setDev, St.dev]

theorem pullKeep_eq_write (s : St) (d : Bool) (lib : Lib)
    (hp : (s.dev d).pend = .pCommitted lib) (hs : (s.dev d).seen = lib) (hd : s.lib = lib) :
    step s (.pullKeep d) = step s (.pullWrite d) := by
  simp only [step, hp, hs, ite_true]
  cases d <;> cases s <;> simp_all [St.setDev, St.dev]

/-- Both devices in step on game 5; device 1's flush reads the library, then
device 0 deletes the game and syncs. Device 1's merge is the library it read
(nothing new here), so it now skips the write, and device 0's tombstone stays
on Drive; the write it used to send put the stale library back over it
(`race_delays_tomb`'s lost update, for this case gone). -/
def setupK : List Ev := setupF ++ flush true ++ pull true ++ pull false
def raceK (last : Ev) : List Ev := [.flushRead true, .delete false 5] ++ flush false ++
  [.flushMerge true, .flushFiles true, last, .flushCommit true]

theorem keep_spares_newer_write :
    (run init (setupK ++ raceK (.flushKeep true))).lib.tomb = [⟨5, 3⟩] ∧
    (run init (setupK ++ raceK (.flushWrite true))).lib.tomb = [] := by
  decide

/-- A pull in flight; the person renames game 1 to 2 while it downloads. -/
def raceG : List Ev := [.importRom false 1 10] ++ flush false ++
  [.pullRead false, .pullMerge false, .rename false 1 2, .pullRenames false,
   .pullTombs false false, .pullCommit false, .pullWrite false]

/-- **Fixed: a rename made while a pull is in flight keeps its marker and its
tile** (was `bug_rename_during_pull_orphans`). -/
theorem regress_rename_during_pull :
    let s := run init (raceG ++ flush false ++ pull false)
    names s.d0.recent = [2] ∧ s.d0.store = [⟨2, 0, 10⟩] ∧ s.d0.ren = [⟨1, 2, 2⟩] ∧
    s.lib.ren = [⟨1, 2, 2⟩] ∧ s.files = [⟨2, 0, 10⟩] := by
  decide

/-! ### The pull's save writes and `renamedAway` (bfe5d5c5, be44ad4c)

The download pass's write segment (`pullSave`, `pullSaveDev`) skips a name
this session renamed a game away from (`away`). -/

/-- A pull with its download pass: the scan, then the save writes of `gs`. -/
def pullS (d : Bool) (gs : List Nat) : List Ev :=
  [.pullRead d, .pullMerge d, .pullRenames d, .pullTombs d false, .pullScan d] ++
  gs.map (fun g => Ev.pullSave d g) ++ [.pullCommit d, .pullWrite d]

/-- **No pull writes under a name this session renamed away from.** -/
theorem pullSave_skips_away (s : St) (d : Bool) (g : Nat) (h : g ∈ (s.dev d).away) :
    step s (.pullSave d g) = s := by
  have hd : pullSaveDev true (s.dev d) g = s.dev d := by
    unfold pullSaveDev
    split
    · split
      · simp [h]
      · rfl
    · rfl
  simp only [step, hd]
  cases d <;> cases s <;> rfl

/-- Device 0 imports 1 (ROM 10, save 11) and syncs; device 1 downloads it,
plays (save 12) and flushes. Device 0's pull lists its local keys, the person
renames 1 to 2 while the save downloads, and the write segment runs. -/
def setupS : List Ev := [.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
  [.download true 1, .play true 1 12] ++ flush true
def raceS : List Ev := [.pullRead false, .pullMerge false, .pullRenames false,
  .pullTombs false false, .pullScan false, .rename false 1 2]

/-- **Fixed (bfe5d5c5): a save downloading during a rename does not land
under the old name.** Before, the write put device 1's save under 1 beside the
moved game (an orphan, `pullSaveDev false`), and renaming 2 back to 1 was then
refused ("already exists"); the save form of Thumbnails'
`bug_pull_after_rename_orphans_frame`. Now nothing lands under 1, the rename
back is allowed, and the save stays on Drive under 1 for the rename's flush to
move. -/
theorem regress_pull_after_rename_orphans_save :
    let s := run init (setupS ++ raceS)
    let old := pullSaveDev false s.d0 1
    (⟨1, 1, 12⟩ : Item) ∈ old.store ∧ renameOk old 2 1 = false ∧
    let s2 := run s [.pullSave false 1, .pullCommit false, .pullWrite false]
    s2.d0.store.all (·.game != 1) ∧ renameOk s2.d0 2 1 = true ∧ (⟨1, 1, 12⟩ : Item) ∈ s2.files := by
  decide

/-- Found catching this model up to 5ea4d552, fixed in be44ad4c: before it,
`renamedAway` was cleared only by a rename into the name and by a fresh
import, but a game can come back under the name two other ways. Device 0
holds A (1) and X (3) and renames A to B (2); device 1 renames X into the
freed A, and device 0's pull applies that rename (`applyRemoteRename` 4048):
device 0 holds X under 1. Device 1 plays it (save 31) and syncs. -/
def setupRA : List Ev := [.importRom false 1 10, .importRom false 3 30] ++ flush false ++
  pull true ++ [.download true 3, .rename false 1 2] ++ flush false ++ pull true ++
  [.rename true 3 1] ++ flush true ++ pull false ++ [.play true 1 31] ++ flush true

/-- **Fixed (be44ad4c): a name another device's rename brings back is
released** (was `bug_remote_rename_into_away_name_skips_saves`: 1 stayed
renamed away, every pull of the session skipped its save, and device 0's
next play went up over device 1's 31). `applyRemoteRename` now releases its
target as it starts, so the next pull writes 31 here. -/
theorem regress_remote_rename_into_away_name_skips_saves :
    let s := run init (setupRA ++ pullS false [1])
    s.d0.away = [] ∧ hasKey s.d0.store (1, 0) = true ∧
    (⟨1, 1, 31⟩ : Item) ∈ s.d0.store ∧ (⟨1, 1, 31⟩ : Item) ∈ s.files := by
  decide

/-- The same through `downloadGame` (4619): device 0 renames 1 to 2; device
1 imports another game as 1 and plays it (save 21); device 0 downloads that
Drive-only tile, so it holds 1. Device 1 plays on (save 22) and syncs. -/
def setupRB0 : List Ev := [.importRom false 1 10] ++ flush false ++ [.rename false 1 2] ++
  flush false ++ pull true ++ [.importRom true 1 20, .play true 1 21] ++ flush true ++
  pull false ++ [.download false 1]
def setupRB : List Ev := setupRB0 ++ [.play true 1 22] ++ flush true

/-- **Fixed (be44ad4c): a downloaded game releases its name** (was
`bug_download_into_away_name_skips_saves`: the pull skipped 22 and device 0
kept 21). `bumpRecentIndex` now releases its name on every call, so the
download releases 1 and the next pull writes 22. -/
theorem regress_download_into_away_name_skips_saves :
    let s := run init (setupRB ++ pullS false [1])
    s.d0.away = [] ∧ (⟨1, 0, 20⟩ : Item) ∈ s.d0.store ∧ (⟨1, 1, 22⟩ : Item) ∈ s.d0.store ∧
    (⟨1, 1, 21⟩ : Item) ∉ s.d0.store := by
  decide

/-! #### No record is ever held under a name renamed away from

The rule bfe5d5c5 and be44ad4c implement: a name in `renamedAway` holds no
record on this device, so the skip only ever drops a write that would orphan
a file. Every way a record lands under a name (a rename into it, here or
from another device; an import, a download, a play; the pull's own write)
releases it or is skipped for it. -/

/-- A name renamed away from holds no record here (was `bug_away_not_vacant`
before be44ad4c, on both traces above). -/
def AwayVacant (dv : Dev) : Prop := ∀ g ∈ dv.away, ∀ i ∈ dv.store, i.game ≠ g

instance (dv : Dev) : Decidable (AwayVacant dv) := by unfold AwayVacant; infer_instance

theorem regress_away_not_vacant :
    AwayVacant (run init setupRA).d0 ∧ AwayVacant (run init setupRB0).d0 := by
  decide

theorem av_of {v dv : Dev} (h : AwayVacant dv) (hs : v.store = dv.store) (ha : v.away = dv.away) :
    AwayVacant v := by
  intro g hg i hi; rw [hs] at hi; rw [ha] at hg; exact h g hg i hi

theorem mem_putItem {l : List Item} {x i : Item} (h : i ∈ putItem l x) : i ∈ l ∨ i = x := by
  simp only [putItem, List.mem_append, List.mem_filter, List.mem_singleton] at h
  rcases h with ⟨h, _⟩ | h
  · exact Or.inl h
  · exact Or.inr h

theorem mem_foldl_putItem (fs : List Item) :
    ∀ (l : List Item) (i : Item), i ∈ fs.foldl putItem l → i ∈ l ∨ i ∈ fs := by
  induction fs with
  | nil => intro l i h; exact Or.inl h
  | cons x xs ih =>
    intro l i h
    simp only [List.foldl] at h
    rcases ih _ _ h with h | h
    · rcases mem_putItem h with h | h
      · exact Or.inl h
      · right; simp [h]
    · right; simp [h]

theorem mem_addUniq {l : List Nat} {x g : Nat} (h : g ∈ addUniq l x) : g ∈ l ∨ g = x := by
  unfold addUniq at h
  split at h
  · exact Or.inl h
  · simp only [List.mem_append, List.mem_singleton] at h; exact h

/-- A store with records added under `g` only, and `g` released. -/
theorem av_put {dv : Dev} (h : AwayVacant dv) (g : Nat) (st : List Item)
    (hst : ∀ i ∈ st, i ∈ dv.store ∨ i.game = g) (v : Dev) (hs : v.store = st)
    (ha : v.away = dv.away.filter (· != g)) : AwayVacant v := by
  intro g' hg i hi
  rw [ha, List.mem_filter] at hg
  rw [hs] at hi
  rcases hst i hi with hi | hi
  · exact h g' hg.1 i hi
  · rw [hi]; intro e; subst e; simp at hg

theorem renFile_sa (acc : Dev × List Item) (q : Key × Key) :
    (renFile acc q).1.store = acc.1.store ∧ (renFile acc q).1.away = acc.1.away := by
  unfold renFile
  repeat' split
  all_goals exact ⟨rfl, rfl⟩

theorem foldl_renFile_sa (L : List (Key × Key)) : ∀ acc : Dev × List Item,
    (L.foldl renFile acc).1.store = acc.1.store ∧ (L.foldl renFile acc).1.away = acc.1.away := by
  induction L with
  | nil => intro acc; exact ⟨rfl, rfl⟩
  | cons q qs ih =>
    intro acc
    simp only [List.foldl]
    rw [(ih _).1, (ih _).2, (renFile_sa _ _).1, (renFile_sa _ _).2]
    exact ⟨rfl, rfl⟩

theorem av_flushFiles {dv : Dev} (h : AwayVacant dv) (files : List Item) (lib : Lib) (p : Pend) :
    AwayVacant { (flushFilesDev dv files lib).1 with pend := p } := by
  have hf := foldl_renFile_sa dv.qRen (dv, files)
  exact av_of h hf.1 hf.2

theorem mvKey_mem (r : Ren) (S : List Item) (acc : List Item × Nat) (k : Nat)
    (h : ∀ i ∈ acc.1, i ∈ S ∨ i.game = r.dst) : ∀ i ∈ (mvKey r acc k).1, i ∈ S ∨ i.game = r.dst := by
  unfold mvKey
  split
  · intro i hi
    simp only [List.mem_map] at hi
    obtain ⟨j, hj, rfl⟩ := hi
    split
    · exact Or.inr rfl
    · exact h j hj
  · exact h

theorem foldl_mvKey_mem (r : Ren) (S : List Item) (L : List Nat) : ∀ acc : List Item × Nat,
    (∀ i ∈ acc.1, i ∈ S ∨ i.game = r.dst) → ∀ i ∈ (L.foldl (mvKey r) acc).1, i ∈ S ∨ i.game = r.dst := by
  induction L with
  | nil => intro acc h; exact h
  | cons k ks ih => intro acc h; exact ih _ (mvKey_mem r S acc k h)

theorem av_remoteRename (R : List Item) {dv : Dev} (h : AwayVacant dv) (r : Ren) :
    AwayVacant (remoteRename R dv r) := by
  unfold remoteRename
  split
  · exact h
  · apply av_put h r.dst _ _ _ rfl rfl
    intro i hi
    exact foldl_mvKey_mem r dv.store kinds (dv.store, 0) (fun i hi => Or.inl hi) i
      ((List.mem_filter.1 hi).1)


theorem av_pullTombs {dv : Dev} (h : AwayVacant dv) (lib : Lib) (R : List Item) (r : Bool) (n : Nat) :
    AwayVacant (pullTombsDev dv lib R r n) := by
  unfold pullTombsDev
  simp only
  split
  · exact h
  · split
    · exact h
    · intro g hg i hi
      exact h g hg i ((List.mem_filter.1 hi).1)

theorem av_pullScan {dv : Dev} (h : AwayVacant dv) : AwayVacant (pullScanDev dv) := by
  unfold pullScanDev; split <;> exact h

theorem av_pullSave {dv : Dev} (h : AwayVacant dv) (g : Nat) : AwayVacant (pullSaveDev true dv g) := by
  unfold pullSaveDev
  split
  · split
    · rename_i i hfind
      split
      · rename_i hc
        have hg : g ∉ dv.away := by
          intro hm; simp [hm] at hc
        have hig : i.game = g := by
          have := List.find?_some hfind
          simp only [beq_iff_eq, Item.key, Prod.mk.injEq] at this
          exact this.1
        intro g' hg' j hj
        rcases mem_putItem hj with hj | hj
        · exact h g' hg' j hj
        · rw [hj, hig]; intro e; subst e; exact hg hg'
      · exact h
    · exact h
  · exact h

theorem av_delete {dv : Dev} (h : AwayVacant dv) (g n : Nat) : AwayVacant (deleteDev dv g n) := by
  intro g' hg i hi
  exact h g' hg i ((List.mem_filter.1 hi).1)

theorem av_rename {dv : Dev} (h : AwayVacant dv) (a b n : Nat) (hab : a ≠ b) :
    AwayVacant (renameDev dv a b n) := by
  intro g hg i hi
  have hg' : (g ∈ dv.away ∧ g ≠ b) ∨ g = a := by
    simp only [renameDev] at hg
    split at hg
    · rcases mem_addUniq hg with hg | hg
      · exact Or.inl (by simpa using hg)
      · exact Or.inr hg
    · exact Or.inl (by simpa using (List.mem_filter.1 hg).1)
  simp only [renameDev, List.mem_map] at hi
  obtain ⟨j, hj, rfl⟩ := hi
  rcases hg' with ⟨hg, hgb⟩ | rfl
  · split
    · exact fun e => hgb e.symm
    · exact h g hg j hj
  · split
    · exact fun e => hab e.symm
    · rename_i hja; simpa using hja

theorem av_import {dv : Dev} (h : AwayVacant dv) (g blob n : Nat) : AwayVacant (importDev dv g blob n) := by
  apply av_put h g (putItem dv.store ⟨g, 0, blob⟩) _ _ rfl rfl
  intro i hi; rcases mem_putItem hi with hi | hi
  · exact Or.inl hi
  · exact Or.inr (by rw [hi])

theorem av_play {dv : Dev} (h : AwayVacant dv) (g blob n : Nat) : AwayVacant (playDev dv g blob n) := by
  apply av_put h g (putItem dv.store ⟨g, 1, blob⟩) _ _ rfl rfl
  intro i hi; rcases mem_putItem hi with hi | hi
  · exact Or.inl hi
  · exact Or.inr (by rw [hi])

theorem av_download {dv : Dev} (h : AwayVacant dv) (F : List Item) (g n : Nat) :
    AwayVacant (downloadDev dv F g n) := by
  unfold downloadDev
  simp only
  split
  · exact h
  · apply av_put h g _ _ _ rfl rfl
    intro i hi
    rcases mem_foldl_putItem _ _ _ hi with hi | hi
    · exact Or.inl hi
    · right; simp only [List.mem_filter, beq_iff_eq] at hi; exact hi.2

theorem av_moveAside (M : Lib) (F : List Item) (th : Option Entry) {dv : Dev} (h : AwayVacant dv) (g : Nat) :
    AwayVacant (moveAside M F th dv g) := by
  unfold moveAside
  split
  · exact av_of h rfl rfl
  · intro a ha i hi
    simp only [List.mem_filter, bne_iff_ne, ne_eq] at ha
    simp only [List.mem_map] at hi
    obtain ⟨j, hj, rfl⟩ := hi
    split
    · exact fun e => ha.2 e.symm
    · exact h a ha.1 j hj

theorem av_foldl_settleClash (D M : Lib) (F : List Item) : ∀ (L : List Nat) (dv : Dev), AwayVacant dv →
    AwayVacant (L.foldl (settleClash D M F) dv) := by
  intro L
  induction L with
  | nil => intro dv h; exact h
  | cons g gs ih => intro dv h; exact ih _ (av_moveAside M F _ h g)

theorem av_foldl_settleMark (D M : Lib) (R F : List Item) : ∀ (L : List Nat) (dv : Dev), AwayVacant dv →
    AwayVacant (L.foldl (settleMark D M R F) dv) := by
  intro L
  induction L with
  | nil => intro dv h; exact h
  | cons g gs ih =>
    intro dv h
    apply ih
    unfold settleMark
    split
    · split
      · exact av_moveAside M F _ h g
      · exact av_of (av_moveAside M F (theirs D F g) h g) rfl rfl
    · exact av_of h rfl rfl

theorem av_pullRename (lib : Lib) (R : List Item) {dv : Dev} (h : AwayVacant dv) (r : Ren) :
    AwayVacant (pullRename lib R dv r) := by
  unfold pullRename
  split
  · exact av_moveAside lib R none h _
  · exact av_remoteRename R h r

theorem av_foldl_pullRename (lib : Lib) (R : List Item) (L : List Ren) :
    ∀ dv : Dev, AwayVacant dv → AwayVacant (L.foldl (pullRename lib R) dv) := by
  induction L with
  | nil => intro dv h; exact h
  | cons r rs ih => intro dv h; exact ih _ (av_pullRename lib R h r)

/-- The clash settling moves records only to a name it takes out of `away`. -/
theorem av_settle (R : List Item) (D : Lib) {dv : Dev} (h : AwayVacant dv) : AwayVacant (settleDev R D dv) :=
  av_foldl_settleClash D _ _ _ _ (av_foldl_settleMark D _ R _ dv.marks _ (av_of h rfl rfl))

/-- One step keeps `AwayVacant` on every device. -/
theorem step_av (s : St) (e : Ev) (d : Bool) (h : AwayVacant (s.dev d)) :
    AwayVacant ((step s e).dev d) := by
  by_cases hd : e.dev ≠ d
  · rw [step_other_dev s e d hd]; exact h
  have hd : e.dev = d := by simpa using hd
  subst hd
  cases e with
  | flushRead d | flushWrite d | flushKeep d | flushCommit d
  | pullRead d | pullCommit d | pullWrite d | pullKeep d | syncTap d =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    repeat' split
    all_goals (cases d <;> exact h)
  | flushFiles d =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · cases d <;> exact av_flushFiles h _ _ _
    · exact h
  | flushHalf d sent =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · have hf := foldl_renFile_sa (s.dev d).qRen (s.dev d, s.files)
      cases d <;> exact av_of h hf.1 hf.2
    · exact h
  | pullRenames d =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · cases d <;> exact av_foldl_pullRename _ _ _ _ h
    · exact h
  | pullTombs d restore =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · cases d <;> exact av_pullTombs h _ _ _ _
    · exact h
  | pullScan d => simp only [Ev.dev] at h ⊢; cases d <;> exact av_pullScan h
  | pullSave d g => simp only [Ev.dev] at h ⊢; cases d <;> exact av_pullSave h g
  | delete d g => simp only [Ev.dev] at h ⊢; cases d <;> exact av_delete h _ _
  | rename d a b =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · rename_i hok
      have hab : a ≠ b := by
        simp only [renameOk, Bool.and_eq_true, bne_iff_ne] at hok; exact hok.1.1
      cases d <;> exact av_rename h _ _ _ hab
    · exact h
  | importRom d g blob => simp only [Ev.dev] at h ⊢; cases d <;> exact av_import h _ _ _
  | play d g blob =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · cases d <;> exact av_play h _ _ _
    · exact h
  | download d g => simp only [Ev.dev] at h ⊢; cases d <;> exact av_download h _ _ _
  | flushMerge d =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · cases d <;> exact av_of (av_settle _ _ h) rfl rfl
    · exact h
  | pullMerge d =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · cases d <;> exact av_of (av_settle _ _ h) rfl rfl
    · exact h
  | blockMoves d on => simp only [Ev.dev] at h ⊢; cases d <;> exact av_of h rfl rfl
  | restore d g blob =>
    simp only [Ev.dev] at h ⊢
    simp only [step]
    split
    · rename_i hc
      have hv : AwayVacant (restoreDev (s.dev d) g blob) := by
        intro g' hg' i hi
        rcases mem_putItem hi with hi | hi
        · exact h g' hg' i hi
        · -- the game's ROM is here, so its name is not one renamed away from
          obtain ⟨j, hj, hk⟩ := List.any_eq_true.1 hc.2
          simp only [Item.key, beq_iff_eq, Prod.mk.injEq] at hk
          rw [hi]; intro e; exact h g' hg' j hj (hk.1.trans e)
      cases d <;> exact hv
    · exact h
  | reset d g =>
    simp only [Ev.dev] at h ⊢
    have hv : AwayVacant (resetDev (s.dev d) g) := fun g' hg' i hi => h g' hg' i (List.mem_filter.1 hi).1
    cases d <;> exact hv

/-- **A name renamed away from never holds a record on this device**, in
every reachable state (be44ad4c). -/
theorem away_vacant {s : St} (hr : Reachable s) (d : Bool) : AwayVacant (s.dev d) := by
  induction hr with
  | init => intro g hg; cases d <;> simp [init, Dev.empty, St.dev] at hg
  | step e _ ih => exact step_av _ e d ih

/-- **Every save a pull lists for a game held here is written**, unless its
delete is queued or a ROM name clash holds the game this round (since
27c92fa0; and, in the JS, unless the game is loaded or loading, its Drive
copy unchanged, of an older generation, or the same bytes): the
`renamedAway` skip never drops the save of a game whose ROM is here. -/
theorem pullSave_writes_held {s : St} (hr : Reachable s) (d : Bool) (g : Nat) (lib : Lib)
    (remote : List Item) (here : List Nat) (i : Item)
    (hp : (s.dev d).pend = .pTombed lib remote) (hs : (s.dev d).scan = some here)
    (hh : g ∈ here) (hrom : hasKey (s.dev d).store (g, 0) = true)
    (hi : remote.find? (fun j => j.key == (g, 1)) = some i) (hq : (g, 1) ∉ (s.dev d).qDel)
    (hc : g ∉ (s.dev d).held) :
    ((step s (.pullSave d g)).dev d).store = putItem (s.dev d).store i := by
  have hav := away_vacant hr d
  have hg : g ∉ (s.dev d).away := by
    intro hm
    simp only [hasKey, List.any_eq_true, beq_iff_eq] at hrom
    obtain ⟨j, hj, hk⟩ := hrom
    simp only [Item.key, Prod.mk.injEq] at hk
    exact hav g hm j hj hk.1
  have e : (step s (.pullSave d g)).dev d = pullSaveDev true (s.dev d) g := by cases d <;> rfl
  rw [e]
  unfold pullSaveDev
  rw [hp, hs]
  simp [hi, hh, hq, hg, hc]

/-- Found by the model of the first fix (`renameGame`'s claim alone): device 0
renames A (1) to B (2); device 1 renames X (3) into the freed A, then deletes
A; device 0, not having pulled, plays X (a later play overrules the delete, so
X lives on as A). -/
def chainH : List Ev :=
  [.importRom false 1 10, .importRom false 3 30] ++ flush false ++ pull true ++
  [.rename false 1 2] ++ flush false ++ pull true ++
  [.rename true 3 1] ++ flush true ++ [.delete true 1] ++ flush true ++
  [.play false 3 31] ++ flush false

/-- **Fixed: the game renamed into a retired name by another device is not
folded on by the old marker.** With the claim on `renameGame` only, the next
merge applied the stale 1→2 marker to X (now A): the library lost X, and X's
save (31) was moved under B beside B's ROM (10) (`bug_mergeV1_chain_not_idempotent`
is the merge that did it). With the merge's claim, X stays A, with its own ROM
and save, on the device and on Drive. -/
theorem regress_revived_chain :
    let s := run init (chainH ++ pull false ++ flush false ++ pull false)
    names s.d0.recent = [1, 2] ∧ names s.lib.recents = [1, 2] ∧
    s.d0.store = [⟨2, 0, 10⟩, ⟨1, 0, 30⟩, ⟨1, 1, 31⟩] ∧
    s.files = [⟨2, 0, 10⟩, ⟨1, 1, 31⟩, ⟨1, 0, 30⟩] := by
  decide


/-! ### What a flush may put on Drive, and what a pull takes back down

Found by a two-device UI run: a device that had not pulled a delete re-uploaded
the deleted game on a Sync tap (its flush uploaded every queued key Drive
lacked, without asking the library it had just merged), and nothing ever took
those files down. -/

theorem upFile_mem (dv : Dev) (f : List Item) (k : Key) {i : Item} (h : i ∈ upFile dv f k) :
    i ∈ f ∨ i.key = k := by
  unfold upFile at h
  split at h
  · exact Or.inl h
  · rename_i it hit
    have hk : (it.key == k) = true := List.find?_some (p := fun (i : Item) => i.key == k) hit
    split at h
    · exact Or.inl h
    · rcases mem_putItem h with h | rfl
      · exact Or.inl h
      · exact Or.inr (by simpa using hk)

theorem foldl_upFile_mem (dv : Dev) (P : Key → Prop) : ∀ (ks : List Key) (f : List Item),
    (∀ k ∈ ks, P k) → ∀ i ∈ ks.foldl (upFile dv) f, i ∈ f ∨ P i.key := by
  intro ks
  induction ks with
  | nil => intro f _ i hi; exact Or.inl hi
  | cons k ks ih =>
    intro f hP i hi
    rcases ih (upFile dv f k) (fun k' hk' => hP k' (by simp [hk'])) i hi with h | h
    · rcases upFile_mem dv f k h with h | h
      · exact Or.inl h
      · exact Or.inr (h ▸ hP k (by simp))
    · exact Or.inr h

theorem renFile_held (acc : Dev × List Item) (q : Key × Key) : (renFile acc q).1.held = acc.1.held := by
  unfold renFile
  repeat' split
  all_goals rfl

theorem flushPrePass_held (dv : Dev) (files : List Item) : (flushPrePass dv files).1.held = dv.held := by
  have : ∀ (L : List (Key × Key)) (acc : Dev × List Item), (L.foldl renFile acc).1.held = acc.1.held := by
    intro L
    induction L with
    | nil => intro acc; rfl
    | cons q qs ih => intro acc; simp only [List.foldl]; rw [ih, renFile_held]
  exact this dv.qRen (dv, files)

/-- **A flush uploads nothing the library it merged overrules, nor anything
of a game a ROM name clash holds**: every file Drive holds after the flush's
file passes was there after its renames and deletes, or is a key whose game
the merged library neither deleted nor renamed away, and that is not held
(27c92fa0). -/
theorem flush_uploads_only_live (dv : Dev) (files : List Item) (lib : Lib) :
    ∀ i ∈ (flushFilesDev dv files lib).2,
      i ∈ (flushPrePass dv files).2 ∨ (tombed lib i.key = false ∧ renamedAway lib i.key = false ∧
        i.key.1 ∉ dv.held) := by
  intro i hi
  unfold flushFilesDev at hi
  simp only at hi
  rcases foldl_upFile_mem _ (fun k => tombed lib k = false ∧ renamedAway lib k = false ∧
      k.1 ∉ dv.held) _ _
      (by
        intro k hk
        simp only [goes, List.mem_filter, Bool.and_eq_true, Bool.not_eq_true'] at hk
        refine ⟨hk.2.1.1.1, hk.2.1.1.2, ?_⟩
        have h3 := hk.2.1.2
        rw [flushPrePass_held] at h3
        simpa using h3)
      i hi with h | h
  · exact Or.inl h
  · exact Or.inr h

/-- ...and in the protocol: the step's new Drive files are the pre-passes' or live. -/
theorem step_flushFiles_live (s : St) (d : Bool) (lib : Lib) (rv : List Nat)
    (h : (s.dev d).pend = .fMerged lib rv) :
    ∀ i ∈ (step s (.flushFiles d)).files,
      i ∈ (flushPrePass (s.dev d) s.files).2 ∨ (tombed lib i.key = false ∧ renamedAway lib i.key = false ∧
        i.key.1 ∉ (s.dev d).held) := by
  have e : (step s (.flushFiles d)).files = (flushFilesDev (s.dev d) s.files lib).2 := by
    simp only [step, h]
  rw [e]; exact flush_uploads_only_live _ _ _

/-- **A pull queues the deletion of every Drive file of a game the library it
adopts has deleted**, however it got there (a device that had not pulled the
delete, or a build without `flush_uploads_only_live`). -/
theorem pull_queues_orphans (dv : Dev) (lib : Lib) (remote : List Item) :
    ∀ i ∈ remote, tombed (mergeLibrary lib (localLib dv)) i.key = true →
      i.key ∈ (pullCommitDev dv lib remote).qDel := by
  intro i hi ht
  simp only [pullCommitDev]
  have : i.key ∈ (remote.filter (fun i => tombed (mergeLibrary lib (localLib dv)) i.key)).map Item.key :=
    List.mem_map.2 ⟨i, List.mem_filter.2 ⟨hi, ht⟩, rfl⟩
  generalize (remote.filter (fun i => tombed (mergeLibrary lib (localLib dv)) i.key)).map Item.key = os at this
  have hos := this
  have addUniq_mem : ∀ (l : List Key) (x y : Key), y ∈ l → y ∈ addUniq l x := by
    intro l x y hy; unfold addUniq; split
    · exact hy
    · exact List.mem_append_left _ hy
  have addUniq_self : ∀ (l : List Key) (x : Key), x ∈ addUniq l x := by
    intro l x; unfold addUniq; split
    · assumption
    · simp
  have : ∀ (os : List Key) (acc : List Key), i.key ∈ os ∨ i.key ∈ acc → i.key ∈ os.foldl addUniq acc := by
    intro os
    induction os with
    | nil => intro acc h; simpa using h
    | cons o os ih =>
      intro acc h
      apply ih
      rcases h with h | h
      · simp only [List.mem_cons] at h
        rcases h with rfl | h
        · exact Or.inr (addUniq_self _ _)
        · exact Or.inl h
      · exact Or.inr (addUniq_mem _ _ _ h)
  exact this os dv.qDel (Or.inl hos)

/-- Device 0 imports 7 and saves, syncs; device 1 pulls and downloads it;
device 0 then deletes 7 and flushes. Device 1 has not pulled since. -/
def setupT : List Ev := [.importRom false 7 70, .play false 7 71] ++ flush false ++ pull true ++
  [.download true 7, .delete false 7] ++ flush false

/-- **Fixed: a Sync tap on a device that missed a delete puts nothing back**
(the UI run's d2: its flush uploaded 7's ROM and save again, for good). The
tap queues every local file; the flush's merge knows 7 is deleted and leaves
them off Drive; the pull takes the delete here. -/
theorem regress_sync_tap_after_remote_delete :
    let s0 := run init setupT
    let s := run s0 ([.syncTap true] ++ flush true ++ pull true)
    s0.files = [] ∧ s.files = [] ∧ names s.d1.recent = [] ∧ s.d1.store = [] ∧
    s.lib.tomb.map (·.name) = [7] := by
  decide

/-- Files of a deleted game that are on Drive anyway (an old build put them
there): the next pull queues them and its flush deletes them. -/
theorem regress_orphans_removed :
    let s := run { init with files := [⟨7, 0, 70⟩, ⟨7, 1, 71⟩], lib := ⟨[], [⟨7, 1⟩], []⟩, now := 2 }
      (pull true ++ flush true)
    s.files = [] ∧ s.lib.tomb = [⟨7, 1⟩] := by
  decide

/-- Device 0 renames 1 to 2 after device 1 downloaded it. -/
def setupR : List Ev := [.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
  [.download true 1, .rename false 1 2] ++ flush false

/-- **Fixed: a Sync tap on a device that missed a rename uploads nothing under
the old name** (the UI run's d1); the pull then moves its files and nothing
is left to send. -/
theorem regress_sync_tap_after_remote_rename :
    let s1 := run init (setupR ++ [.syncTap true] ++ flush true)
    let s2 := run s1 (pull true ++ flush true)
    s1.files.map (·.game) = [2, 2] ∧ s2.files.map (·.game) = [2, 2] ∧
    s2.d1.store.map (·.game) = [2, 2] ∧ names s2.d1.recent = [2] ∧ s2.d1.qUp = [] := by
  decide


/-! ### ROM name clashes (`settleRomClashes`, `romClashHeld`, 27c92fa0)

Everything of a game hangs off its name, so two different games added under
one name on two devices would each take the other's save. Both syncs now
settle that first (`settleDev`): a ROM here that this device never synced,
under a name Drive holds other ROM bytes by, moves aside to a free name with
all it has, or (the move refused) is held out of the round. -/

theorem le_foldl_max (l : List Nat) : ∀ acc : Nat, acc ≤ l.foldl max acc ∧ ∀ x ∈ l, x ≤ l.foldl max acc := by
  induction l with
  | nil => intro acc; exact ⟨Nat.le_refl _, by simp⟩
  | cons y ys ih =>
    intro acc
    obtain ⟨h1, h2⟩ := ih (max acc y)
    refine ⟨Nat.le_trans (Nat.le_max_left _ _) h1, ?_⟩
    intro x hx
    simp only [List.mem_cons] at hx
    rcases hx with rfl | hx
    · exact Nat.le_trans (Nat.le_max_right _ _) h1
    · exact h2 x hx

theorem le_maxName {l : List Nat} {x : Nat} (h : x ∈ l) : x ≤ maxName l := (le_foldl_max l 0).2 x h

theorem fresh_ne {M : Lib} {dv : Dev} {F : List Item} {x : Nat} (h : x ∈ takenNames M dv F) :
    x ≠ freshName M dv F := by
  have := le_maxName h
  unfold freshName; omega

/-- The free name is no file's on Drive, there now or once the queued renames have
run, no record's here, and none the merged library deletes or renames away. -/
theorem freshName_free (M : Lib) (dv : Dev) (F : List Item) :
    (∀ j ∈ F, j.game ≠ freshName M dv F) ∧ (∀ i ∈ dv.store, i.game ≠ freshName M dv F) ∧
    (∀ m ∈ dv.marks, m ≠ freshName M dv F) ∧ stale M (freshName M dv F) = false := by
  refine ⟨fun j hj => fresh_ne ?_, fun i hi => fresh_ne ?_, fun m hm => fresh_ne ?_, ?_⟩
  · exact List.mem_append_left _ (List.mem_map_of_mem hj)
  · exact List.mem_append_right _ (List.mem_append_right _ (List.mem_append_left _ (List.mem_map_of_mem hi)))
  · exact List.mem_append_right _ (List.mem_append_right _ (List.mem_append_right _ (List.mem_append_left _ hm)))
  · have hM : ∀ y, y ∈ M.tomb.map (·.name) ∨ y ∈ M.ren.map (·.src) → y ≠ freshName M dv F := by
      intro y hy; apply fresh_ne; unfold takenNames; simp only [List.mem_append]; grind
    simp only [stale, Bool.or_eq_false_iff, List.any_eq_false, beq_iff_eq]
    exact ⟨fun t ht => hM _ (Or.inl (List.mem_map_of_mem ht)), fun r hr => hM _ (Or.inr (List.mem_map_of_mem hr))⟩

/-- `files` has all the listing has. -/
theorem renamedFiles_sub (R : List Item) : ∀ (L : List (Key × Key)), ∀ j ∈ R, j ∈ renamedFiles L R := by
  intro L j hj
  have : ∀ (L : List (Key × Key)) (fs : List Item), j ∈ fs → j ∈ L.foldl (fun fs q =>
      match R.find? (fun i => i.key == q.1) with
      | some i => if hasKey fs q.2 then fs else fs ++ [{ i with game := q.2.1, kind := q.2.2 }]
      | none => fs) fs := by
    intro L
    induction L with
    | nil => intro fs h; exact h
    | cons q qs ih =>
      intro fs h
      apply ih
      simp only
      split
      · split
        · exact h
        · exact List.mem_append_left _ h
      · exact h
  exact this L R hj

theorem clashing_iff (x : Dev) (R : List Item) (i : Item) :
    clashing x R i = true ↔ (i.kind = 0 ∧ i.key ∉ x.sigs) ∧ ∃ j ∈ R, j.key = i.key ∧ j.blob ≠ i.blob := by
  simp [clashing]

/-- What `settleDev` leaves: an unsynced ROM clashing with Drive's is held,
or is still to be settled (`L`). -/
def ClashOk (R : List Item) (L : List Nat) (x : Dev) : Prop :=
  ∀ i ∈ x.store, clashing x R i = true → i.game ∈ x.held ∨ i.game ∈ L

theorem clashOk_moveAside (M : Lib) (R F : List Item) (hF : ∀ j ∈ R, j ∈ F) (th : Option Entry) (g : Nat)
    (gs : List Nat) (x : Dev) (h : ClashOk R (g :: gs) x) : ClashOk R gs (moveAside M F th x g) := by
  unfold moveAside
  split
  · intro i hi hc
    rcases h i hi hc with h1 | h1
    · left; unfold addUniq; split
      · exact h1
      · exact List.mem_append_left _ h1
    · simp only [List.mem_cons] at h1
      rcases h1 with h1 | h1
      · left; rw [h1]; unfold addUniq; split
        · assumption
        · simp
      · exact Or.inr h1
  · rename_i hb
    obtain ⟨fR, fS, _⟩ := freshName_free M x F
    intro i hi hc
    simp only [List.mem_map] at hi
    obtain ⟨j, hj, rfl⟩ := hi
    by_cases hg : j.game = g
    · -- moved: Drive holds no ROM under the free name
      exfalso
      have hgb : (j.game == g) = true := by simpa using hg
      simp only [hgb, ↓reduceIte] at hc
      rw [clashing_iff] at hc
      obtain ⟨⟨hk, _⟩, k, hk1, hk2, _⟩ := hc
      simp only [Item.key, Prod.mk.injEq] at hk2
      exact fR k (hF k hk1) hk2.1
    · have hgb : (j.game == g) = false := by simpa using hg
      simp only [hgb, Bool.false_eq_true, ↓reduceIte] at hc ⊢
      have hc' : clashing x R j = true := by
        rw [clashing_iff] at hc ⊢
        refine ⟨⟨hc.1.1, ?_⟩, hc.2⟩
        intro hm
        apply hc.1.2
        simp only [List.mem_filter, Bool.and_eq_true, bne_iff_ne, ne_eq]
        exact ⟨hm, hg, fS j hj⟩
      rcases h j hj hc' with h1 | h1
      · exact Or.inl h1
      · simp only [List.mem_cons] at h1
        rcases h1 with h1 | h1
        · exact absurd h1 hg
        · exact Or.inr h1

theorem clashOk_foldl (D M : Lib) (R F : List Item) (hF : ∀ j ∈ R, j ∈ F) : ∀ (L : List Nat) (x : Dev),
    ClashOk R L x → ClashOk R [] (L.foldl (settleClash D M F) x) := by
  intro L
  induction L with
  | nil => intro x h; exact h
  | cons g gs ih => intro x h; exact ih _ (clashOk_moveAside M R F hF _ g gs x h)

/-- **Right after the settling, no ROM here that this device never synced
sits under a name Drive holds other ROM bytes by**, unless the game is held
out of the round. -/
theorem settle_leaves_no_clash (R : List Item) (D : Lib) (dv : Dev) :
    ∀ i ∈ (settleDev R D dv).store, clashing (settleDev R D dv) R i = true →
      i.game ∈ (settleDev R D dv).held := by
  intro i hi hc
  unfold settleDev at hi hc ⊢
  simp only at hi hc ⊢
  generalize settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv = x at *
  have h0 : ClashOk R ((x.store.filter (clashing x R)).map (·.game)) x := fun j hj hcj =>
    Or.inr (List.mem_map.2 ⟨j, List.mem_filter.2 ⟨hj, hcj⟩, rfl⟩)
  rcases clashOk_foldl D _ R _ (renamedFiles_sub R dv.qRen) _ _ h0 i hi hc with h | h
  · exact h
  · simp at h

/-- **A held game's save is never written by the pull.** -/
theorem pullSave_skips_held (s : St) (d : Bool) (g : Nat) (h : g ∈ (s.dev d).held) :
    step s (.pullSave d g) = s := by
  have hd : pullSaveDev true (s.dev d) g = s.dev d := by
    unfold pullSaveDev
    split
    · split
      · simp [h]
      · rfl
    · rfl
  simp only [step, hd]
  cases d <;> cases s <;> rfl

/-- Device 0 holds game 1 (ROM 10, save 11), synced; device 1 has its own,
different game under the same name (ROM 20, save 21), never synced. -/
def setupY : List Ev := [.importRom false 1 10, .play false 1 11] ++ flush false ++
  [.importRom true 1 20, .play true 1 21]

/-- **Two different games of one name stay apart** (the case 27c92fa0 is
for; web/tests/untrusted-input.test.mjs, "a device signing in with another
game of the same name"): device 1's first sync moves its game aside to a free
name (2) with its save and sends it up as a game of its own; Drive's game 1
and its save are untouched, and device 0 lists both. -/
theorem clash_moves_aside :
    let s := run init (setupY ++ pullS true [1] ++ flush true ++ pullS false [1])
    s.d1.store = [⟨2, 0, 20⟩, ⟨2, 1, 21⟩] ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 20⟩, ⟨2, 1, 21⟩] ∧
    s.d0.store = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] ∧ names s.lib.recents = [2, 1] ∧
    names s.d0.recent = [2, 1] := by
  decide

/-- **A move refused holds the game out of the round**: nothing of it goes
up, comes down or leaves the queue; once a move goes through, the next sync
moves it aside with its save. -/
theorem clash_held_stays_put :
    let s := run init (setupY ++ [.blockMoves true true] ++ pullS true [1] ++ flush true)
    let s2 := run s ([.blockMoves true false] ++ flush true)
    s.d1.store = [⟨1, 0, 20⟩, ⟨1, 1, 21⟩] ∧ s.d1.held = [1] ∧ s.d1.qUp = [(1, 0), (1, 1)] ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] ∧
    s2.d1.store = [⟨2, 0, 20⟩, ⟨2, 1, 21⟩] ∧ s2.d1.held = [] ∧ (⟨2, 1, 21⟩ : Item) ∈ s2.files := by
  decide

/-- Device 0 renames its game 1 to 2 and syncs: Drive holds 2 (ROM 10,
save 11) and the marker 1 → 2. Device 1 has held its own, different game 1
(ROM 20, save 21) since before the rename, never synced. -/
def setupX : List Ev := [.importRom false 1 10, .play false 1 11] ++ flush false ++
  [.importRom true 1 20, .play true 1 21, .rename false 1 2] ++ flush false

/-- Was `bug_remote_rename_lands_on_clash` (2026-12-15): device 1's pull
settles clashes against the listing, where Drive holds no ROM 1 any more:
none. Its merge takes the marker 1 → 2 (device 1's entry is older than the
rename, so no import claims the name), and the rename pass moved device 1's
game to 2, where the download pass wrote Drive's save 2 (device 0's 11) over
device 1's 21, and save 21 was lost everywhere. The rename pass now asks the
clash question itself (`renClash`): device 1's game, never synced and other
bytes than Drive's ROM 2, moves aside to a free name (3) with its own save,
and goes up as a game of its own; Drive's game 2 and its save are untouched,
and both devices list both games. -/
theorem regress_remote_rename_lands_on_clash :
    let s1 := run init (setupX ++ pullS true [2])
    let s2 := run s1 (flush true ++ pullS true [3])
    let s3 := run s2 (pullS false [2, 3])
    s1.d1.store = [⟨3, 0, 20⟩, ⟨3, 1, 21⟩] ∧
    s2.files = [⟨2, 0, 10⟩, ⟨2, 1, 11⟩, ⟨3, 0, 20⟩, ⟨3, 1, 21⟩] ∧
    s3.d0.store = [⟨2, 0, 10⟩, ⟨2, 1, 11⟩] ∧
    names s3.d0.recent = [2, 3] ∧ names s2.d1.recent = [2, 3] := by
  decide

/-- The rename still reaches a device holding the same ROM it never synced:
device 1's game 1 is device 0's file, so the rename moves it to 2 and the
pull brings the save down. -/
theorem remote_rename_same_rom_unsynced :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++
      [.importRom true 1 10, .rename false 1 2] ++ flush false ++ pullS true [2])
    s1.d1.store = [⟨2, 0, 10⟩, ⟨2, 1, 11⟩] ∧ names s1.d1.recent = [2] := by
  decide

/-! ### Restored games (`restore:`, `settleRomClashes`' first pass)

An export says nothing of what Drive holds, so a game restored from one is
marked, and the account's own copy of that name comes first: with progress of
that name on Drive that this device did not leave there (or a library that
deletes or renames it, or another ROM) the restored game moves aside with its
marker, or is held alone until it can. The marker goes in the flush that has
sent all the game had queued. -/

theorem mem_addUniq_of {α : Type} [DecidableEq α] {l : List α} {x y : α} (h : y ∈ l) : y ∈ addUniq l x := by
  unfold addUniq; split
  · exact h
  · exact List.mem_append_left _ h

theorem mem_dedup {α : Type} [DecidableEq α] {l : List α} {y : α} (h : y ∈ dedup l) : y ∈ l := by
  have : ∀ (l acc : List α), y ∈ l.foldl addUniq acc → y ∈ acc ∨ y ∈ l := by
    intro l
    induction l with
    | nil => intro acc h; exact Or.inl h
    | cons x xs ih =>
      intro acc h
      rcases ih _ h with h | h
      · unfold addUniq at h
        split at h
        · exact Or.inl h
        · rcases List.mem_append.1 h with h | h
          · exact Or.inl h
          · exact Or.inr (by simp only [List.mem_singleton] at h; simp [h])
      · exact Or.inr (List.mem_cons_of_mem _ h)
  exact (this l [] h).resolve_left (by simp)

theorem mem_addUniq_self {α : Type} [DecidableEq α] (l : List α) (x : α) : x ∈ addUniq l x := by
  unfold addUniq; split
  · assumption
  · simp

theorem progress_false_iff (F seen : List Item) (g : Nat) :
    driveProgress F seen g = false ↔ ∀ j ∈ F, j.game = g → j.kind ≠ 0 → j ∈ seen := by
  simp [driveProgress]

/-- What a name free of Drive's other games is: `driveHolds` false, spelled out. -/
theorem holds_false_iff (R F : List Item) (dv : Dev) (g : Nat) :
    driveHolds R F dv g = false ↔
      (∀ j ∈ F, j.game = g → j.kind ≠ 0 → j ∈ dv.rmt) ∧
      (∀ i ∈ dv.store, i.key = (g, 0) → ∀ j ∈ R, j.key = (g, 0) → j.blob = i.blob) := by
  rw [← progress_false_iff]
  simp only [driveHolds, Bool.or_eq_false_iff]
  have h4 : dv.store.any (fun i => i.key == (g, 0) && R.any (fun j => j.key == (g, 0) && j.blob != i.blob)) = false ↔
      ∀ i ∈ dv.store, i.key = (g, 0) → ∀ j ∈ R, j.key = (g, 0) → j.blob = i.blob := by
    simp
  rw [h4]

/-- A marked game a settling leaves to sync: Drive has its name for no other game,
now or once the queued renames have run, and the merged library keeps it. -/
def ClearOf (M : Lib) (R F : List Item) (x : Dev) (m : Nat) : Prop := restConflict M R F x m = false

/-- The free name is clear of Drive's. -/
theorem fresh_clear (M : Lib) (R F : List Item) (hF : ∀ j ∈ R, j ∈ F) (x v : Dev) :
    ClearOf M R F v (freshName M x F) := by
  obtain ⟨fF, _, _, fs⟩ := freshName_free M x F
  simp only [ClearOf, restConflict, fs, Bool.false_or]
  rw [holds_false_iff]
  refine ⟨fun j hj e => absurd e (fF j hj), fun i _ _ j hj e => ?_⟩
  simp only [Item.key, Prod.mk.injEq] at e
  exact absurd e.1 (fF j (hF j hj))

/-- Moving one game aside leaves another clear game clear. -/
theorem clear_moveAside (M : Lib) (R F : List Item) (th : Option Entry) (x : Dev) (g m : Nat) (hm : m ≠ g)
    (ht : m ≠ freshName M x F) (h : ClearOf M R F x m) : ClearOf M R F (moveAside M F th x g) m := by
  simp only [ClearOf, restConflict, Bool.or_eq_false_iff] at h ⊢
  refine ⟨h.1, ?_⟩
  have h := h.2
  unfold moveAside
  split
  · exact h
  · rw [holds_false_iff] at h ⊢
    refine ⟨fun j hj e hk => List.mem_filter.2 ⟨h.1 j hj e hk, by simp [e, hm, ht]⟩, ?_⟩
    intro i hi hk
    simp only [List.mem_map] at hi
    obtain ⟨j, hj, rfl⟩ := hi
    by_cases hg : (j.game == g) = true
    · simp only [hg, ↓reduceIte, Item.key, Prod.mk.injEq] at hk
      exact absurd hk.1.symm ht
    · simp only [hg] at hk ⊢
      exact h.2 j hj hk

/-- What `settleMarks` leaves: a marked game is held, clear, or still to come. -/
def MarkOk (M : Lib) (R F : List Item) (L : List Nat) (x : Dev) : Prop :=
  ∀ m ∈ x.marks, m ∈ x.held ∨ m ∈ L ∨ ClearOf M R F x m

theorem moveAside_marks (M : Lib) (F : List Item) (th : Option Entry) (x : Dev) (g : Nat)
    (hb : ¬ x.blocked = true) :
    (moveAside M F th x g).marks = x.marks.map (fun k => if k == g then freshName M x F else k) ∧
    (moveAside M F th x g).held = x.held := by
  unfold moveAside; rw [ite_eq_right hb]; exact ⟨rfl, rfl⟩

theorem markOk_settleMark (D M : Lib) (R F : List Item) (hF : ∀ j ∈ R, j ∈ F) (g : Nat) (gs : List Nat)
    (x : Dev) (h : MarkOk M R F (g :: gs) x) : MarkOk M R F gs (settleMark D M R F x g) := by
  unfold settleMark
  split
  · split
    · rename_i hb
      unfold moveAside; rw [ite_eq_left hb]
      intro m hm
      rcases h m hm with h1 | h1 | h1
      · exact Or.inl (mem_addUniq_of h1)
      · rcases List.mem_cons.1 h1 with rfl | h1
        · exact Or.inl (mem_addUniq_self _ _)
        · exact Or.inr (Or.inl h1)
      · exact Or.inr (Or.inr h1)
    · rename_i hc hb
      obtain ⟨hmv, hh⟩ := moveAside_marks M F (theirs D F g) x g hb
      intro m hm
      have hm' : m ∈ (moveAside M F (theirs D F g) x g).marks := hm
      rw [hmv, List.mem_map] at hm'
      obtain ⟨k, hk, rfl⟩ := hm'
      by_cases hg : k = g
      · right; right
        have e : (if (k == g) = true then freshName M x F else k) = freshName M x F := by simp [hg]
        rw [e]; exact fresh_clear M R F hF x _
      · have e : (if (k == g) = true then freshName M x F else k) = k := by simp [hg]
        rw [e]
        rcases h k hk with h1 | h1 | h1
        · exact Or.inl (by show k ∈ (moveAside M F (theirs D F g) x g).held; rw [hh]; exact h1)
        · rcases List.mem_cons.1 h1 with h1 | h1
          · exact absurd h1 hg
          · exact Or.inr (Or.inl h1)
        · exact Or.inr (Or.inr (clear_moveAside M R F _ x g k hg ((freshName_free M x F).2.2.1 k hk) h1))
  · rename_i hc
    intro m hm
    rcases h m hm with h1 | h1 | h1
    · exact Or.inl h1
    · rcases List.mem_cons.1 h1 with rfl | h1
      · exact Or.inr (Or.inr ((Bool.not_eq_true _).mp hc))
      · exact Or.inr (Or.inl h1)
    · exact Or.inr (Or.inr h1)

theorem markOk_foldl (D M : Lib) (R F : List Item) (hF : ∀ j ∈ R, j ∈ F) : ∀ (L : List Nat) (x : Dev),
    MarkOk M R F L x → MarkOk M R F [] (L.foldl (settleMark D M R F) x) := by
  intro L
  induction L with
  | nil => intro x h; exact h
  | cons g gs ih => intro x h; exact ih _ (markOk_settleMark D M R F hF g gs x h)

/-- While moves go through, nothing is held. -/
theorem foldl_settleMark_held (D M : Lib) (R F : List Item) : ∀ (L : List Nat) (x : Dev), x.blocked = false →
    (L.foldl (settleMark D M R F) x).held = x.held := by
  intro L
  induction L with
  | nil => intro x _; rfl
  | cons g gs ih =>
    intro x hb
    have hb' : ¬ x.blocked = true := by simp [hb]
    have e : (settleMark D M R F x g).held = x.held := by
      unfold settleMark; rw [ite_eq_right hb']; split
      · exact (moveAside_marks M F (theirs D F g) x g hb').2
      · rfl
    simp only [List.foldl]
    rw [ih _ ((settleMark_fields D M R F x g).2.2.2.trans hb), e]

/-- The second pass (games never restored) keeps the first one's work. -/
theorem second_pass_clear (D M : Lib) (R F : List Item) : ∀ (L : List Nat) (x : Dev),
    (∀ m ∈ x.marks, m ∈ x.held ∨ ClearOf M R F x m) →
    (x.blocked = true ∨ ∀ g ∈ L, g ∉ x.marks) →
    ∀ m ∈ (L.foldl (settleClash D M F) x).marks,
      m ∈ (L.foldl (settleClash D M F) x).held ∨ ClearOf M R F (L.foldl (settleClash D M F) x) m := by
  intro L
  induction L with
  | nil => intro x h _; exact h
  | cons g gs ih =>
    intro x h hL
    by_cases hb : x.blocked = true
    · apply ih
      · unfold settleClash moveAside; rw [ite_eq_left hb]
        intro m hm
        rcases h m hm with h1 | h1
        · exact Or.inl (mem_addUniq_of h1)
        · exact Or.inr h1
      · left; exact (moveAside_fields M F (theirs D F g) x g).2.2.2.trans hb
    · have hL' := hL.resolve_left hb
      have hg : g ∉ x.marks := hL' g List.mem_cons_self
      obtain ⟨hmv, hh⟩ := moveAside_marks M F (theirs D F g) x g hb
      have hid : (settleClash D M F x g).marks = x.marks := by
        unfold settleClash
        rw [hmv]
        conv => rhs; rw [← List.map_id x.marks]
        apply List.map_congr_left
        intro k hk
        have : k ≠ g := fun e => hg (e ▸ hk)
        simp [this]
      apply ih
      · intro m hm
        rw [hid] at hm
        rcases h m hm with h1 | h1
        · exact Or.inl (by unfold settleClash; rw [hh]; exact h1)
        · exact Or.inr (clear_moveAside M R F _ x g m (fun e => hg (e ▸ hm))
            ((freshName_free _ x F).2.2.1 m hm) h1)
      · right; intro k hk; rw [hid]; exact hL' k (List.mem_cons_of_mem _ hk)

/-- **After either sync's settling, a restored game is held out of the round or
is clear of Drive's**, moved or not: no progress of its name on Drive but what this
device left there, none about to be renamed to it, no other ROM, and a merged
library that neither deletes the name nor renames it away. -/
theorem settle_restored (R : List Item) (D : Lib) (dv : Dev) :
    ∀ m ∈ (settleDev R D dv).marks,
      m ∈ (settleDev R D dv).held ∨
      ClearOf (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) (settleDev R D dv) m := by
  have hF := renamedFiles_sub R dv.qRen
  have hb1 := (foldl_settleMark_fields D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv.marks
    { dv with held := [], rest := [] }).2.2.2
  have hh1 := foldl_settleMark_held D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv.marks
    { dv with held := [], rest := [] }
  have h1 : MarkOk (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) []
      (settleMarks D (mergeLibrary D (localLib dv)) R (renamedFiles dv.qRen R) dv) :=
    markOk_foldl D _ R _ hF dv.marks { dv with held := [], rest := [] } (fun k hk => Or.inr (Or.inl hk))
  unfold settleDev
  simp only
  change (settleMarks D _ R _ dv).blocked = _ at hb1
  change _ → (settleMarks D _ R _ dv).held = _ at hh1
  generalize renamedFiles dv.qRen R = F at *
  generalize mergeLibrary D (localLib dv) = M at *
  generalize settleMarks D M R F dv = x at *
  have h1 : ∀ m ∈ x.marks, m ∈ x.held ∨ ClearOf M R F x m := fun m hm => by
    rcases h1 m hm with h | h | h
    · exact Or.inl h
    · simp at h
    · exact Or.inr h
  apply second_pass_clear D M R F _ _ h1
  by_cases hb : x.blocked = true
  · exact Or.inl hb
  · right
    intro g hg hm
    have hh : x.held = [] := hh1 (by rw [hb1] at hb; simpa using hb)
    simp only [List.mem_map, List.mem_filter] at hg
    obtain ⟨i, ⟨hi, hc⟩, rfl⟩ := hg
    rcases h1 _ hm with h | h
    · rw [hh] at h; simp at h
    · rw [clashing_iff] at hc
      obtain ⟨⟨hk, _⟩, j, hj, hjk, hjb⟩ := hc
      have hik : i.key = (i.game, 0) := by simp [Item.key, hk]
      simp only [ClearOf, restConflict, Bool.or_eq_false_iff] at h
      exact hjb (((holds_false_iff _ _ _ _).1 h.2).2 i hi hik j hj (hjk.trans hik))

/-- A name Drive has a file of: once a marked game has moved off it, no record
here goes by it, no queued delete names it, and no later move lands on it. -/
def OffName (g : Nat) (x : Dev) : Prop :=
  g ∈ x.marks ∨ ((∀ i ∈ x.store, i.game ≠ g) ∧ ∀ k ∈ x.qDel, k.1 ≠ g)

theorem offName_moveAside (M : Lib) (F : List Item) (th : Option Entry) (g k : Nat) (x : Dev)
    (hR : ∃ j ∈ F, j.game = g) (h : OffName g x) : OffName g (moveAside M F th x k) := by
  obtain ⟨j, hj, hjg⟩ := hR
  have ht : freshName M x F ≠ g := fun e => (freshName_free M x F).1 j hj (hjg.trans e.symm)
  unfold moveAside
  split
  · exact h
  · by_cases hk : g ∈ x.marks ∧ g ≠ k
    · exact Or.inl (List.mem_map.2 ⟨g, hk.1, by simp [hk.2]⟩)
    · right
      -- `g` is the one that moves, or was off its name before
      have hoff : ∀ n, (n = g → n = k) ∨ (∀ i ∈ x.store, i.game ≠ g) ∧ ∀ q ∈ x.qDel, q.1 ≠ g := by
        intro n
        rcases h with h | h
        · exact Or.inl fun e => e.trans (Decidable.byContradiction fun hne => hk ⟨h, hne⟩)
        · exact Or.inr h
      constructor
      · intro i hi
        simp only [List.mem_map] at hi
        obtain ⟨i0, hi0, rfl⟩ := hi
        by_cases e : i0.game = k
        · simpa [e] using ht
        · have e' : (i0.game == k) = false := by simpa using e
          simp only [e', Bool.false_eq_true, ↓reduceIte]
          rcases hoff i0.game with h1 | h1
          · exact fun h2 => e (h1 h2)
          · exact h1.1 i0 hi0
      · intro q hq
        obtain ⟨q0, hq0, rfl⟩ := List.mem_map.1 (mem_dedup hq)
        by_cases e : q0.1 = k
        · simpa [e] using ht
        · have e' : (q0.1 == k) = false := by simpa using e
          simp only [e', Bool.false_eq_true, ↓reduceIte]
          rcases hoff q0.1 with h1 | h1
          · exact fun h2 => e (h1 h2)
          · exact h1.2 q0 hq0

theorem offName_settle (R : List Item) (D : Lib) (dv : Dev) (g : Nat) (hg : g ∈ dv.marks)
    (hR : ∃ j ∈ R, j.game = g) : OffName g (settleDev R D dv) := by
  have hR : ∃ j ∈ renamedFiles dv.qRen R, j.game = g :=
    hR.imp fun j h => ⟨renamedFiles_sub R dv.qRen j h.1, h.2⟩
  have f1 : ∀ (M : Lib) (F : List Item), (∃ j ∈ F, j.game = g) → ∀ (L : List Nat) (x : Dev), OffName g x →
      OffName g (L.foldl (settleMark D M R F) x) := by
    intro M F hF L
    induction L with
    | nil => intro x h; exact h
    | cons k ks ih =>
      intro x h
      apply ih
      unfold settleMark
      split
      · split
        · exact offName_moveAside M F _ g k x hF h
        · exact offName_moveAside M F (theirs D F k) g k x hF h
      · exact h
  have f2 : ∀ (M : Lib) (F : List Item), (∃ j ∈ F, j.game = g) → ∀ (L : List Nat) (x : Dev), OffName g x →
      OffName g (L.foldl (settleClash D M F) x) := by
    intro M F hF L
    induction L with
    | nil => intro x h; exact h
    | cons k ks ih => intro x h; exact ih _ (offName_moveAside M F _ g k x hF h)
  exact f2 _ _ hR _ _ (f1 _ _ hR dv.marks { dv with held := [], rest := [] } (Or.inl hg))

/-- What a settling may leave under a name Drive has a file of: records, queued
deletes and queued Drive renames that were there before it. `rmt` and `sigs` only
lose files. -/
def AddsNone (R : List Item) (v x : Dev) : Prop :=
  (∀ i ∈ v.store, (∃ j ∈ R, j.game = i.game) → i ∈ x.store) ∧
  (∀ k ∈ v.qDel, (∃ j ∈ R, j.game = k.1) → k ∈ x.qDel) ∧
  (∀ q ∈ v.qRen, (∃ j ∈ R, j.game = q.1.1) → ∃ q0 ∈ x.qRen, q0.1 = q.1) ∧
  (∀ j ∈ v.rmt, j ∈ x.rmt) ∧ (∀ k ∈ v.sigs, k ∈ x.sigs)

theorem addsNone_moveAside (M : Lib) (R F : List Item) (hF : ∀ j ∈ R, j ∈ F) (th : Option Entry) (x : Dev)
    (g : Nat) : AddsNone R (moveAside M F th x g) x := by
  have hf : ¬ ∃ j ∈ R, j.game = freshName M x F := fun ⟨j, hj, e⟩ => (freshName_free M x F).1 j (hF j hj) e
  unfold moveAside
  split
  · exact ⟨fun _ h _ => h, fun _ h _ => h, fun q h _ => ⟨q, h, rfl⟩, fun _ h => h, fun _ h => h⟩
  · refine ⟨fun i hi hR => ?_, fun k hk hR => ?_, fun q hq hR => ?_, fun j hj => (List.mem_filter.1 hj).1,
      fun k hk => (List.mem_filter.1 hk).1⟩
    · simp only [List.mem_map] at hi
      obtain ⟨i0, hi0, rfl⟩ := hi
      by_cases e : i0.game = g
      · exact absurd (by simpa [e] using hR) hf
      · have e' : (i0.game == g) = false := by simpa using e
        simpa only [e', Bool.false_eq_true, ↓reduceIte] using hi0
    · obtain ⟨k0, hk0, rfl⟩ := List.mem_map.1 (mem_dedup hk)
      by_cases e : k0.1 = g
      · exact absurd (by simpa [e] using hR) hf
      · have e' : (k0.1 == g) = false := by simpa using e
        simpa only [e', Bool.false_eq_true, ↓reduceIte] using hk0
    · simp only [List.mem_map] at hq
      obtain ⟨q0, hq0, rfl⟩ := hq
      by_cases e : q0.1.1 = g
      · exact absurd (by simpa [e] using hR) hf
      · have e' : (q0.1.1 == g) = false := by simpa using e
        exact ⟨q0, hq0, by simp [e']⟩

theorem addsNone_trans {R : List Item} {v w x : Dev} (h1 : AddsNone R v w) (h2 : AddsNone R w x) :
    AddsNone R v x :=
  ⟨fun i hi hR => h2.1 i (h1.1 i hi hR) hR, fun k hk hR => h2.2.1 k (h1.2.1 k hk hR) hR,
   fun q hq hR => by
     obtain ⟨q1, hq1, e1⟩ := h1.2.2.1 q hq hR
     obtain ⟨q2, hq2, e2⟩ := h2.2.2.1 q1 hq1 (by rw [e1]; exact hR)
     exact ⟨q2, hq2, e2.trans e1⟩,
   fun j hj => h2.2.2.2.1 j (h1.2.2.2.1 j hj), fun k hk => h2.2.2.2.2 k (h1.2.2.2.2 k hk)⟩

theorem addsNone_settle (R : List Item) (D : Lib) (dv : Dev) : AddsNone R (settleDev R D dv) dv := by
  have refl : ∀ x : Dev, AddsNone R x x :=
    fun x => ⟨fun _ h _ => h, fun _ h _ => h, fun q h _ => ⟨q, h, rfl⟩, fun _ h => h, fun _ h => h⟩
  have f1 : ∀ (M : Lib) (F : List Item), (∀ j ∈ R, j ∈ F) → ∀ (L : List Nat) (x : Dev),
      AddsNone R (L.foldl (settleMark D M R F) x) x := by
    intro M F hF L
    induction L with
    | nil => exact refl
    | cons k ks ih =>
      intro x
      refine addsNone_trans (ih _) ?_
      unfold settleMark
      split
      · split
        · exact addsNone_moveAside M R F hF _ x k
        · exact addsNone_moveAside M R F hF (theirs D F k) x k
      · exact refl x
  have f2 : ∀ (M : Lib) (F : List Item), (∀ j ∈ R, j ∈ F) → ∀ (L : List Nat) (x : Dev),
      AddsNone R (L.foldl (settleClash D M F) x) x := by
    intro M F hF L
    induction L with
    | nil => exact refl
    | cons k ks ih => intro x; exact addsNone_trans (ih _) (addsNone_moveAside M R F hF _ x k)
  have hF := renamedFiles_sub R dv.qRen
  exact addsNone_trans (f2 _ _ hF _ _) (f1 _ _ hF dv.marks { dv with held := [], rest := [] })

theorem renFile_queues (acc : Dev × List Item) (q : Key × Key) :
    (renFile acc q).1.qDel = acc.1.qDel ∧ (renFile acc q).1.store = acc.1.store ∧
    (renFile acc q).1.marks = acc.1.marks ∧ ∀ k ∈ acc.1.qUp, k ∈ (renFile acc q).1.qUp := by
  unfold renFile
  repeat' split
  all_goals first
    | exact ⟨rfl, rfl, rfl, fun k h => h⟩
    | exact ⟨rfl, rfl, rfl, fun k h => List.mem_append_left _ h⟩

theorem prePass_queues (dv : Dev) (F : List Item) :
    (flushPrePass dv F).1.qDel = dv.qDel ∧ (flushPrePass dv F).1.store = dv.store ∧
    (flushPrePass dv F).1.marks = dv.marks ∧ ∀ k ∈ dv.qUp, k ∈ (flushPrePass dv F).1.qUp := by
  have : ∀ (L : List (Key × Key)) (acc : Dev × List Item),
      (L.foldl renFile acc).1.qDel = acc.1.qDel ∧ (L.foldl renFile acc).1.store = acc.1.store ∧
      (L.foldl renFile acc).1.marks = acc.1.marks ∧ ∀ k ∈ acc.1.qUp, k ∈ (L.foldl renFile acc).1.qUp := by
    intro L
    induction L with
    | nil => intro acc; exact ⟨rfl, rfl, rfl, fun k h => h⟩
    | cons q qs ih =>
      intro acc
      obtain ⟨a, b, e, c⟩ := ih (renFile acc q)
      obtain ⟨a', b', e', c'⟩ := renFile_queues acc q
      exact ⟨a.trans a', b.trans b', e.trans e', fun k h => c k (c' k h)⟩
  exact this dv.qRen (dv, F)

/-- The rename and delete passes leave a file no queued rename names, nor any
queued delete but a held game's. -/
theorem prePass_keeps (dv : Dev) (F : List Item) (j : Item) (hj : j ∈ F) (hd : j.key ∉ delNow dv)
    (hr : ∀ q ∈ dv.qRen, q.1 ≠ j.key) : j ∈ (flushPrePass dv F).2 := by
  have : ∀ (L : List (Key × Key)) (acc : Dev × List Item), (∀ q ∈ L, q.1 ≠ j.key) → j ∈ acc.2 →
      j ∈ (L.foldl renFile acc).2 := by
    intro L
    induction L with
    | nil => intro acc _ h; exact h
    | cons q qs ih =>
      intro acc hL h
      apply ih _ (fun q' hq' => hL q' (List.mem_cons_of_mem _ hq'))
      have hq : j.key ≠ q.1 := fun e => hL q List.mem_cons_self e.symm
      unfold renFile
      repeat' split
      · exact List.mem_filter.2 ⟨h, by simpa using hq⟩
      · exact List.mem_map.2 ⟨j, h, by simp [hq]⟩
      · exact h
      · exact h
  have hq : delNow (flushPrePass dv F).1 = delNow dv := by
    unfold delNow; rw [(prePass_queues dv F).1, flushPrePass_held]
  unfold flushPrePass at hq ⊢
  simp only at hq ⊢
  refine List.mem_filter.2 ⟨this _ _ hr hj, ?_⟩
  rw [hq]; simpa using hd

theorem foldl_upFile_keeps (dv : Dev) (j : Item) : ∀ (ks : List Key) (f : List Item), j ∈ f →
    (∀ k ∈ ks, j.key = k → k.2 = 0 ∨ dv.store.find? (fun i => i.key == k) = none) →
    j ∈ ks.foldl (upFile dv) f := by
  intro ks
  induction ks with
  | nil => intro f h _; exact h
  | cons k ks ih =>
    intro f h hk
    apply ih _ _ (fun k' hk' => hk k' (List.mem_cons_of_mem _ hk'))
    unfold upFile
    split
    · exact h
    · rename_i it hit
      have hik : it.key = k := by simpa using List.find?_some (p := fun (i : Item) => i.key == k) hit
      split
      · exact h
      · rename_i hn
        refine List.mem_append_left _ (List.mem_filter.2 ⟨h, ?_⟩)
        simp only [bne_iff_ne, ne_eq]
        intro e
        rcases hk k List.mem_cons_self (e.trans hik) with h0 | h0
        · apply hn
          have : hasKey f k = true := List.any_eq_true.2 ⟨j, h, by simp [e, hik]⟩
          simp [this, h0]
        · rw [hit] at h0; cases h0

theorem run_merge_files (s : St) (d : Bool) (D : Lib) (hp : (s.dev d).pend = .fRead D) :
    (run s [.flushMerge d, .flushFiles d]).files =
      (flushFilesDev (flushMergeDev (settleDev s.files D (s.dev d)) D) s.files
        (mergeLibrary D (localLib (settleDev s.files D (s.dev d))))).2 := by
  have h1 := (step_flushMerge_of s d D hp).1
  have hf : (step s (.flushMerge d)).files = s.files := by simp [step, hp]
  show (step (step s (.flushMerge d)) (.flushFiles d)).files = _
  generalize step s (.flushMerge d) = s1 at h1 hf
  rw [← hf]; rw [← hf] at h1
  simp only [step, h1]
  rfl

theorem renFile_known (acc : Dev × List Item) (q : Key × Key) :
    (renFile acc q).1.sigs = acc.1.sigs ∧ (renFile acc q).1.rmt = acc.1.rmt := by
  unfold renFile
  repeat' split
  all_goals exact ⟨rfl, rfl⟩

theorem prePass_known (dv : Dev) (F : List Item) :
    (flushPrePass dv F).1.sigs = dv.sigs ∧ (flushPrePass dv F).1.rmt = dv.rmt := by
  have : ∀ (L : List (Key × Key)) (acc : Dev × List Item),
      (L.foldl renFile acc).1.sigs = acc.1.sigs ∧ (L.foldl renFile acc).1.rmt = acc.1.rmt := by
    intro L
    induction L with
    | nil => intro acc; exact ⟨rfl, rfl⟩
    | cons q qs ih =>
      intro acc
      exact ⟨(ih _).1.trans (renFile_known acc q).1, (ih _).2.trans (renFile_known acc q).2⟩
  exact this dv.qRen (dv, F)

/-- The upload pass leaves progress it finds on Drive under a key this device does
not know: with a record of its own under the key it is `unseen`, and stays queued;
with none there is nothing to send. -/
theorem unseen_not_sent (dv : Dev) (F : List Item) (lib : Lib) (j : Item) (hpre : j ∈ (flushPrePass dv F).2)
    (hk : j.kind ≠ 0) (hs : j.key ∉ dv.sigs) (hr : ∀ i ∈ dv.rmt, i.key ≠ j.key) :
    j ∈ (flushFilesDev dv F lib).2 ∧ ∀ sent, j ∈ (flushHalfDev dv F lib sent).2 := by
  obtain ⟨es, er⟩ := prePass_known dv F
  have hold : ∀ k ∈ goes (flushPrePass dv F).1 lib (flushPrePass dv F).2, j.key = k →
      k.2 = 0 ∨ (flushPrePass dv F).1.store.find? (fun i => i.key == k) = none := by
    intro k hkg e
    subst e
    right
    have hu := (List.mem_filter.1 hkg).2
    simp only [Bool.and_eq_true, Bool.not_eq_true'] at hu
    have hu := hu.2
    have h1 : hasKey (flushPrePass dv F).2 j.key = true := List.any_eq_true.2 ⟨j, hpre, by simp⟩
    have h2 : (sigsLeft (flushPrePass dv F).1).contains j.key = false := by
      simp only [sigsLeft, es, List.contains_eq_mem, decide_eq_false_iff_not]
      exact fun h => hs (List.mem_filter.1 h).1
    have h3 : (rmtLeft (flushPrePass dv F).1).any (fun i => i.key == j.key) = false := by
      simp only [rmtLeft, er, List.any_eq_false, beq_iff_eq]
      exact fun i hi => hr i (List.mem_filter.1 hi).1
    have h4 : (j.key.2 != 0) = true := by simpa [Item.key] using hk
    unfold unseen at hu
    rw [h1, h2, h3, h4] at hu
    have h5 : hasKey (flushPrePass dv F).1.store j.key = false := by simpa using hu
    rw [List.find?_eq_none]
    exact fun i hi hik => List.any_eq_false.1 h5 i hi hik
  constructor
  · exact foldl_upFile_keeps _ _ _ _ hpre hold
  · exact fun sent => foldl_upFile_keeps _ _ _ _ hpre fun k hk e => hold k (List.mem_filter.1 hk).1 e

/-- **Drive's copy of a game is never replaced by a restored one of its name**:
a flush that settles and sends against one listing leaves every Drive file of a
game marked here as it was, whether the restored game moved aside, was held or
had nothing to fear, and whatever of its own save is queued to go. Excepted is a
file still as this device last left or took it (`hown`): its own upload, or a
save the player saw here and chose to replace. A queued delete of the ROM
(`hdel`) is a delete of the whole game, made here before it was added again; a
queued rename of the file (`hren`) is one `renameGame` found to be of this
device's game: `rename_unsynced_spares_drive` is the other half. -/
theorem restored_never_over_drive (dv : Dev) (D lib : Lib) (F : List Item) (j : Item)
    (hg : j.game ∈ dv.marks) (hj : j ∈ F) (hown : j ∉ dv.rmt) (hdel : j.kind = 0 → j.key ∉ dv.qDel)
    (hren : ∀ q ∈ dv.qRen, q.1 ≠ j.key) :
    j ∈ (flushFilesDev (flushMergeDev (settleDev F D dv) D) F lib).2 := by
  have hR : ∃ i ∈ F, i.game = j.game := ⟨j, hj, rfl⟩
  have hoff := offName_settle F D dv j.game hg hR
  have hset := settle_restored F D dv
  obtain ⟨_, hqd, hqr, hrm, _⟩ := addsNone_settle F D dv
  have hown' : j ∉ (settleDev F D dv).rmt := fun h => hown (hrm j h)
  have hdel' : j.kind = 0 → j.key ∉ (settleDev F D dv).qDel := fun h0 h => hdel h0 (hqd _ h hR)
  have hren' : ∀ q ∈ (settleDev F D dv).qRen, q.1 ≠ j.key := by
    intro q hq e
    obtain ⟨q0, hq0, e0⟩ := hqr q hq (by rw [e]; exact hR)
    exact hren q0 hq0 (e0.trans e)
  have hjF := renamedFiles_sub F dv.qRen j hj
  generalize settleDev F D dv = x at *
  -- a marked game not held has nothing on Drive but a ROM and what is in `rmt`
  have hrom : j.game ∈ x.marks → j.game ∉ x.held → j.kind = 0 := fun hm hh =>
    Decidable.byContradiction fun hk0 => by
      have h := (hset _ hm).resolve_left hh
      simp only [ClearOf, restConflict, Bool.or_eq_false_iff] at h
      exact hown' (((holds_false_iff _ _ _ _).1 h.2).1 j hjF rfl hk0)
  have hpre : j ∈ (flushPrePass (flushMergeDev x D) F).2 := by
    apply prePass_keeps _ _ _ hj
    · intro h
      obtain ⟨hq, hh⟩ := List.mem_filter.1 h
      have hq : j.key ∈ x.qDel := (List.mem_filter.1 hq).1
      have hh : j.game ∉ x.held := by simpa [flushMergeDev, Item.key] using hh
      rcases hoff with hm | hm
      · exact hdel' (hrom hm hh) hq
      · exact hm.2 _ hq rfl
    · exact fun q hq => hren' q (List.mem_filter.1 hq).1
  unfold flushFilesDev
  simp only
  apply foldl_upFile_keeps _ _ _ _ hpre
  intro k hk e
  simp only [goes, List.mem_filter, Bool.and_eq_true, Bool.not_eq_true'] at hk
  have hnh : k.1 ∉ x.held := by
    have := hk.2.1.2; rw [flushPrePass_held] at this; simpa [flushMergeDev] using this
  have hkg : k.1 = j.game := by rw [← e]; rfl
  rw [(prePass_queues _ _).2.1]
  rcases hoff with hm | hm
  · left; rw [← e]; exact hrom hm (hkg ▸ hnh)
  · right
    rw [List.find?_eq_none]
    intro i hi hik
    simp only [beq_iff_eq] at hik
    exact hm.1 i hi (by rw [← hkg, ← hik]; rfl)

/-- ...in the protocol: the flush's merge and files pass, run together. -/
theorem flush_spares_drive_copy (s : St) (d : Bool) (D : Lib) (hp : (s.dev d).pend = .fRead D) (j : Item)
    (hg : j.game ∈ (s.dev d).marks) (hj : j ∈ s.files) (hown : j ∉ (s.dev d).rmt)
    (hdel : j.kind = 0 → j.key ∉ (s.dev d).qDel) (hren : ∀ q ∈ (s.dev d).qRen, q.1 ≠ j.key) :
    j ∈ (run s [.flushMerge d, .flushFiles d]).files := by
  rw [run_merge_files s d D hp]
  exact restored_never_over_drive _ _ _ _ _ hg hj hown hdel hren

/-- **A flush neither replaces nor deletes progress on Drive that this device has
never had.** A file whose key is in neither `sigs` nor `rmt` here is on Drive, bytes
and all, after the passes, those that fail half-way included, whatever is queued:
restored or not, marked or not, held or not. Excepted are a delete queued of the
file (`hd`: a delete or a reset asked for here, a delete another device made, or the
reset of a game that has since moved to the name) and a rename queued of it (`hq`),
which carries it to the new name unless that is taken (`renamed_unseen_stays`). -/
theorem unseen_stays (dv : Dev) (F : List Item) (lib : Lib) (j : Item) (hj : j ∈ F) (hk : j.kind ≠ 0)
    (hs : j.key ∉ dv.sigs) (hr : ∀ i ∈ dv.rmt, i.key ≠ j.key) (hd : j.key ∉ delNow dv)
    (hq : ∀ q ∈ dv.qRen, q.1 ≠ j.key) :
    j ∈ (flushFilesDev dv F lib).2 ∧ ∀ sent, j ∈ (flushHalfDev dv F lib sent).2 := by
  have hpre := prePass_keeps dv F j hj hd hq
  refine unseen_not_sent dv F lib j hpre hk hs hr

/-- ...in the protocol, of any step at all: only a flush's files pass touches the
files, and it leaves that one. -/
theorem step_unseen_stays (s : St) (e : Ev) (j : Item) (hj : j ∈ s.files) (hk : j.kind ≠ 0)
    (hs : j.key ∉ (s.dev e.dev).sigs) (hr : ∀ i ∈ (s.dev e.dev).rmt, i.key ≠ j.key)
    (hd : j.key ∉ delNow (s.dev e.dev)) (hq : ∀ q ∈ (s.dev e.dev).qRen, q.1 ≠ j.key) :
    j ∈ (step s e).files := by
  have h := fun lib => unseen_stays (s.dev e.dev) s.files lib j hj hk hs hr hd hq
  cases e with
  | flushFiles d =>
    simp only [step]; split
    · exact (h _).1
    · exact hj
  | flushHalf d sent =>
    simp only [step]; split
    · exact (h _).2 sent
    · exact hj
  | _ =>
    simp only [step]
    repeat' split
    all_goals simpa using hj

/-- ...and of a flush's settling and files pass together, asked of the device as it
was before them: the settling queues nothing for a name Drive has. -/
theorem flush_unseen_stays (s : St) (d : Bool) (D : Lib) (hp : (s.dev d).pend = .fRead D) (j : Item)
    (hj : j ∈ s.files) (hk : j.kind ≠ 0) (hs : j.key ∉ (s.dev d).sigs)
    (hr : ∀ i ∈ (s.dev d).rmt, i.key ≠ j.key) (hd : j.key ∉ (s.dev d).qDel)
    (hq : ∀ q ∈ (s.dev d).qRen, q.1 ≠ j.key) :
    j ∈ (run s [.flushMerge d, .flushFiles d]).files := by
  rw [run_merge_files s d D hp]
  have hR : ∃ i ∈ s.files, i.game = j.game := ⟨j, hj, rfl⟩
  obtain ⟨_, hqd, hqr, hrm, hsg⟩ := addsNone_settle s.files D (s.dev d)
  refine (unseen_stays (flushMergeDev (settleDev s.files D (s.dev d)) D) s.files _ j hj hk (fun h => hs (hsg _ h)) (fun i hi => hr i (hrm i hi)) ?_ ?_).1
  · exact fun h => hd (hqd _ (List.mem_filter.1 (List.mem_filter.1 h).1).1 hR)
  · intro q hq' e
    obtain ⟨q0, hq0, e0⟩ := hqr q (List.mem_filter.1 hq').1 (by rw [e]; exact hR)
    exact hq q0 hq0 (e0.trans e)

/-- **A queued rename carries such a file to its new name**, bytes and all, when Drive
has no file of that name and no other rename queued is to or from it. With one
there, the rename pass takes the file for a duplicate and deletes it
(`bug_tile_renamed_onto_new_name_takes_save`). -/
theorem renamed_unseen_stays (dv : Dev) (F : List Item) (lib : Lib) (j : Item) (b : Nat) (hj : j ∈ F)
    (hk : j.kind ≠ 0) (hb : b ≠ j.game) (hF : hasKey F (b, j.kind) = false)
    (hs : (b, j.kind) ∉ dv.sigs) (hr : ∀ i ∈ dv.rmt, i.key ≠ (b, j.kind)) (hd : (b, j.kind) ∉ delNow dv)
    (hq : (j.key, (b, j.kind)) ∈ dv.qRen)
    (ho : ∀ q ∈ dv.qRen, q.1 ≠ (b, j.kind) ∧ (q.1 = j.key ↔ q.2 = (b, j.kind))) :
    { j with game := b } ∈ (flushFilesDev dv F lib).2 := by
  let t : Item := { j with game := b }
  have htk : t.key = (b, j.kind) := rfl
  have htj : t.key ≠ j.key := by intro e; exact hb (congrArg Prod.fst e)
  have step1 : ∀ (acc : Dev × List Item) (q : Key × Key), q.1 ≠ t.key → t ∈ acc.2 → t ∈ (renFile acc q).2 := by
    intro acc q hq h
    have hq : t.key ≠ q.1 := fun e => hq e.symm
    unfold renFile
    repeat' split
    · exact List.mem_filter.2 ⟨h, by simpa using hq⟩
    · exact List.mem_map.2 ⟨t, h, by simp [hq]⟩
    · exact h
    · exact h
  have fold : ∀ (L : List (Key × Key)) (acc : Dev × List Item),
      (∀ q ∈ L, q.1 ≠ t.key ∧ (q.1 = j.key ↔ q.2 = t.key)) →
      (t ∈ acc.2 ∨ (j ∈ acc.2 ∧ hasKey acc.2 t.key = false ∧ (j.key, t.key) ∈ L)) →
      t ∈ (L.foldl renFile acc).2 := by
    intro L
    induction L with
    | nil => intro acc _ h; exact h.resolve_right (by simp)
    | cons q qs ih =>
      intro acc hL h
      obtain ⟨hq1, hq2⟩ := hL q List.mem_cons_self
      apply ih _ (fun q' hq' => hL q' (List.mem_cons_of_mem _ hq'))
      rcases h with h | ⟨h, hn, hm⟩
      · exact Or.inl (step1 acc q hq1 h)
      · by_cases e : q.1 = j.key
        · left
          have e2 := hq2.1 e
          have hh : hasKey acc.2 q.1 = true := List.any_eq_true.2 ⟨j, h, by simp [e]⟩
          unfold renFile
          simp only [hh, e2, hn, ↓reduceIte, Bool.false_eq_true]
          exact List.mem_map.2 ⟨j, h, by simp [e, htk, t]⟩
        · right
          have hj' : j.key ≠ q.1 := fun h => e h.symm
          have h2 : q.2 ≠ t.key := fun h => e (hq2.2 h)
          have hn' : ∀ i ∈ acc.2, i.key ≠ t.key := by simpa [hasKey] using hn
          have hm' : (j.key, t.key) ∈ qs := by
            rcases List.mem_cons.1 hm with h | h
            · exact absurd (by rw [← h]) e
            · exact h
          unfold renFile
          repeat' split
          · refine ⟨List.mem_filter.2 ⟨h, by simpa using hj'⟩, ?_, hm'⟩
            simp only [hasKey, List.any_eq_false, beq_iff_eq]
            exact fun i hi => hn' i (List.mem_filter.1 hi).1
          · refine ⟨List.mem_map.2 ⟨j, h, by simp [hj']⟩, ?_, hm'⟩
            simp only [hasKey, List.any_eq_false, beq_iff_eq]
            intro i hi
            obtain ⟨i0, hi0, rfl⟩ := List.mem_map.1 hi
            split
            · exact h2
            · exact hn' i0 hi0
          · exact ⟨h, hn, hm'⟩
          · exact ⟨h, hn, hm'⟩
  have hdn : delNow (dv.qRen.foldl renFile (dv, F)).1 = delNow dv := by
    show delNow (flushPrePass dv F).1 = delNow dv
    unfold delNow; rw [(prePass_queues dv F).1, flushPrePass_held]
  have hpre : t ∈ (flushPrePass dv F).2 := by
    unfold flushPrePass
    refine List.mem_filter.2 ⟨fold _ _ ho (Or.inr ⟨hj, hF, hq⟩), ?_⟩
    rw [hdn, htk]; simpa using hd
  exact (unseen_not_sent dv F lib t hpre hk hs hr).1

/-- **A game that has never synced leaves Drive's of its old name alone when it
is renamed**: `ours` false, the next flush keeps every Drive file `j` of the
name, whatever this device had queued for the game. Excepted are deletes from
before the game was added here (the name tombstoned, `ht`) and Drive renames
already queued for it (`hq`), of an earlier game of that name. No marker is
raised either (`rename_unsynced_no_marker`), so no other device's copy moves. -/
theorem rename_unsynced_spares_drive (dv : Dev) (a b now : Nat) (D lib : Lib) (F : List Item) (j : Item)
    (hab : a ≠ b) (ho : ours dv a = false) (hj : j ∈ F) (hg : j.game = a)
    (ht : ∀ t ∈ dv.tomb, t.name ≠ a) (hq : ∀ q ∈ dv.qRen, q.1.1 ≠ a) :
    j ∈ (flushFilesDev (flushMergeDev (settleDev F D (renameDev dv a b now)) D) F lib).2 := by
  subst hg
  have hR : ∃ i ∈ F, i.game = j.game := ⟨j, hj, rfl⟩
  obtain ⟨hst, hqd, hqr, _, _⟩ := addsNone_settle F D (renameDev dv j.game b now)
  have hst' : ∀ i ∈ (settleDev F D (renameDev dv j.game b now)).store, i.game ≠ j.game := by
    intro i hi e
    have h := hst i hi (by rw [e]; exact hR)
    simp only [renameDev, List.mem_map] at h
    obtain ⟨i0, _, rfl⟩ := h
    split at e
    · exact hab e.symm
    · rename_i hne; exact hne (by simpa using e)
  have hdt : dv.tomb.any (fun t => t.name == j.game) = false := by simpa using ht
  have hqd' : ∀ k ∈ (settleDev F D (renameDev dv j.game b now)).qDel, k.1 ≠ j.game := by
    intro k hk e
    have h := hqd k hk (by rw [e]; exact hR)
    simp [renameDev, ho, hdt, e] at h
  have hqr' : ∀ q ∈ (settleDev F D (renameDev dv j.game b now)).qRen, q.1.1 ≠ j.game := by
    intro q hq' e
    obtain ⟨q0, hq0, e0⟩ := hqr q hq' (by rw [e]; exact hR)
    simp only [renameDev, ho, Bool.false_eq_true, ↓reduceIte, List.append_nil] at hq0
    exact hq q0 hq0 (by rw [e0]; exact e)
  generalize settleDev F D (renameDev dv j.game b now) = x at *
  have hpre : j ∈ (flushPrePass (flushMergeDev x D) F).2 := by
    apply prePass_keeps _ _ _ hj
    · exact fun h => hqd' _ (List.mem_filter.1 (List.mem_filter.1 h).1).1 rfl
    · exact fun q hq e => hqr' q (List.mem_filter.1 hq).1 (by rw [e]; rfl)
  unfold flushFilesDev
  simp only
  apply foldl_upFile_keeps _ _ _ _ hpre
  intro k _ e
  right
  rw [(prePass_queues _ _).2.1, List.find?_eq_none]
  intro i hi hik
  simp only [beq_iff_eq] at hik
  exact hst' i hi (by rw [← hik] at e; exact (congrArg Prod.fst e).symm)

/-- ...and says nothing of the old name to other devices: no marker away from it,
no tombstone of it taken back. -/
theorem rename_unsynced_no_marker (dv : Dev) (a b now : Nat) (ho : ours dv a = false) :
    (renameDev dv a b now).ren = dv.ren.filter (fun r => r.src != b) ∧
    (renameDev dv a b now).tomb = dv.tomb.filter (fun t => t.name != b) := by
  constructor <;> simp [renameDev, ho]

/-- ...and forgets here what synced under the old name, so the next game of that name
is one that never synced: `settleRomClashes` tells it from the account's. -/
theorem rename_unsynced_forgets (dv : Dev) (a b now : Nat) (ho : ours dv a = false) :
    (∀ k ∈ (renameDev dv a b now).sigs, k.1 ≠ a) ∧ (∀ i ∈ (renameDev dv a b now).rmt, i.game ≠ a) := by
  simp [renameDev, ho]

/-- **A held game holds back only itself, and unseen progress only its own key**:
every other key queued, of a game the merged library neither deletes nor renames
away and with a record here, is off the queue after the files pass and on Drive,
with this device's bytes (a ROM Drive has already is not sent again). Nothing is
asked of the held games. -/
theorem held_blocks_no_other (dv : Dev) (F : List Item) (lib : Lib) (k : Key) (it : Item)
    (hq : k ∈ dv.qUp) (hs : dv.store.find? (fun i => i.key == k) = some it)
    (ht : tombed lib k = false) (hr : renamedAway lib k = false) (hh : k.1 ∉ dv.held)
    (hu : unseen (flushPrePass dv F).1 (flushPrePass dv F).2 k = false) :
    k ∉ (flushFilesDev dv F lib).1.qUp ∧
    ∃ f ∈ (flushFilesDev dv F lib).2, f.key = k ∧ (k.2 = 0 ∨ f.blob = it.blob) := by
  have hik : it.key = k := by simpa using List.find?_some (p := fun (i : Item) => i.key == k) hs
  obtain ⟨_, hst, _, hqu⟩ := prePass_queues dv F
  have hheld := flushPrePass_held dv F
  let P : List Item → Prop := fun f => ∃ x ∈ f, x.key = k ∧ (k.2 = 0 ∨ x.blob = it.blob)
  have keep : ∀ (v : Dev) (f : List Item) (k' : Key), v.store = dv.store → P f → P (upFile v f k') := by
    intro v f k' hv ⟨x, hx, hxk, hxb⟩
    unfold upFile
    split
    · exact ⟨x, hx, hxk, hxb⟩
    · rename_i it' hit'
      have hk' : it'.key = k' := by simpa using List.find?_some (p := fun (i : Item) => i.key == k') hit'
      split
      · exact ⟨x, hx, hxk, hxb⟩
      · by_cases e : k' = k
        · subst e; rw [hv, hs] at hit'; cases hit'
          exact ⟨it, List.mem_append_right _ (by simp), hik, Or.inr rfl⟩
        · refine ⟨x, List.mem_append_left _ (List.mem_filter.2 ⟨hx, ?_⟩), hxk, hxb⟩
          simp only [bne_iff_ne, ne_eq, hxk, hk']; exact fun h => e h.symm
  have hit : ∀ (v : Dev) (f : List Item), v.store = dv.store → P (upFile v f k) := by
    intro v f hv
    unfold upFile
    rw [hv, hs]
    simp only
    split
    · rename_i h
      simp only [Bool.and_eq_true, beq_iff_eq] at h
      obtain ⟨x, hx, hxk⟩ := List.any_eq_true.1 h.1
      exact ⟨x, hx, by simpa using hxk, Or.inl h.2⟩
    · exact ⟨it, List.mem_append_right _ (by simp), hik, Or.inr rfl⟩
  have fold : ∀ (v : Dev) (ks : List Key) (f : List Item), v.store = dv.store → (k ∈ ks ∨ P f) →
      P (ks.foldl (upFile v) f) := by
    intro v ks
    induction ks with
    | nil => intro f _ h; exact h.resolve_left (by simp)
    | cons k' ks ih =>
      intro f hv h
      apply ih _ hv
      rcases h with h | h
      · rcases List.mem_cons.1 h with rfl | h
        · exact Or.inr (hit v f hv)
        · exact Or.inl h
      · exact Or.inr (keep v f k' hv h)
  unfold flushFilesDev
  simp only
  constructor
  · simp [List.mem_filter, ht, hr, hheld, hh, hu]
  · exact fold _ _ _ hst (Or.inl (by
      unfold goes; exact List.mem_filter.2 ⟨hqu k hq, by simp [ht, hr, hheld, hh, hu]⟩))

/-- Files sent and what `rmt` keeps of them go together: a game with no progress
on Drive but this device's own has none after more of it is sent. -/
theorem foldl_sent_own (v : Dev) (g : Nat) : ∀ (ks : List Key) (f r : List Item),
    (∀ j ∈ f, j.game = g → j.kind ≠ 0 → j ∈ r) →
    ∀ j ∈ ks.foldl (upFile v) f, j.game = g → j.kind ≠ 0 → j ∈ ks.foldl (noteSent v) r := by
  intro ks
  induction ks with
  | nil => intro f r h; exact h
  | cons k ks ih =>
    intro f r h
    apply ih
    intro j hj hg hk0
    unfold upFile at hj
    unfold noteSent
    cases hit : v.store.find? (fun i => i.key == k) with
    | none => simp only [hit] at hj ⊢; exact h j hj hg hk0
    | some it =>
      simp only [hit] at hj ⊢
      have hik : it.key = k := by simpa using List.find?_some (p := fun (i : Item) => i.key == k) hit
      have hkind : it.kind = k.2 := by rw [← hik]; rfl
      by_cases hz : k.2 = 0
      · simp only [hz, beq_self_eq_true, ↓reduceIte]
        split at hj
        · exact h j hj hg hk0
        · rcases mem_putItem hj with hj | rfl
          · exact h j hj hg hk0
          · exact absurd (hkind.trans hz) hk0
      · have hzb : (k.2 == 0) = false := by simpa using hz
        simp only [hzb, Bool.and_false, Bool.false_eq_true, ↓reduceIte] at hj ⊢
        simp only [putItem, List.mem_append, List.mem_filter, List.mem_singleton] at hj ⊢
        rcases hj with ⟨hj, hne⟩ | hj
        · exact Or.inl ⟨h j hj hg hk0, hne⟩
        · exact Or.inr hj

/-- **A game's own uploads never make it another's.** With no progress of it on
Drive but this device's own when the upload pass starts, there is none when it
ends, nor when it fails with any part of the queue sent (`flushHalf`): the next
settling leaves the game under its name. -/
theorem own_uploads_not_anothers (dv : Dev) (F : List Item) (lib : Lib) (g : Nat) (sent : List Key)
    (h : driveProgress (flushPrePass dv F).2 (rmtLeft (flushPrePass dv F).1) g = false) :
    driveProgress (flushFilesDev dv F lib).2 (flushFilesDev dv F lib).1.rmt g = false ∧
    driveProgress (flushHalfDev dv F lib sent).2 (flushHalfDev dv F lib sent).1.rmt g = false := by
  rw [progress_false_iff] at h
  constructor <;> rw [progress_false_iff] <;> exact foldl_sent_own _ g _ _ _ h

/-- A commit drops a marker only of a game its own settling left clear, that its
upload pass took up, and that has nothing queued any more. -/
theorem commit_drops_marker (dv : Dev) (lib : Lib) (rv : List Nat) (g : Nat) (h : g ∈ dv.marks)
    (h' : g ∉ (flushCommitDev dv lib rv).marks) :
    g ∈ dv.rest ∧ (∀ k ∈ dv.qUp, k.1 ≠ g) ∧ ∃ k ∈ dv.queued, k.1 = g := by
  have hf : (dv.rest.contains g && !dv.qUp.any (fun k => k.1 == g) && dv.queued.any (fun k => k.1 == g)) = true := by
    cases hc : (dv.rest.contains g && !dv.qUp.any (fun k => k.1 == g) && dv.queued.any (fun k => k.1 == g)) with
    | true => rfl
    | false => exact absurd (List.mem_filter.2 ⟨h, by rw [hc]; rfl⟩) h'
  simp only [Bool.and_eq_true, Bool.not_eq_true'] at hf
  obtain ⟨⟨h1, h2⟩, h3⟩ := hf
  refine ⟨by simpa using h1, fun k hk e => ?_, ?_⟩
  · have := List.any_eq_false.1 h2 k hk; simp [e] at this
  · obtain ⟨k, hk, e⟩ := List.any_eq_true.1 h3; exact ⟨k, hk, by simpa using e⟩

/-- **The marker goes only once the game's uploads are done**: when a flush's
files pass and commit drop it, every record of the game that was queued is on
Drive with this device's bytes (unless the merged library deletes the game,
whose files then stay off Drive), and nothing of it is queued. -/
theorem marker_goes_when_sent (dv : Dev) (F : List Item) (lib lib' : Lib) (rv : List Nat) (g : Nat)
    (h : g ∈ dv.marks) (h' : g ∉ (flushCommitDev (flushFilesDev dv F lib).1 lib' rv).marks)
    (k : Key) (it : Item) (hkg : k.1 = g) (hq : k ∈ dv.qUp)
    (hs : dv.store.find? (fun i => i.key == k) = some it) (ht : tombed lib k = false) :
    ∃ f ∈ (flushFilesDev dv F lib).2, f.key = k ∧ (k.2 = 0 ∨ f.blob = it.blob) := by
  have hmk : (flushFilesDev dv F lib).1.marks = dv.marks := (prePass_queues dv F).2.2.1
  obtain ⟨_, hnone, _⟩ := commit_drops_marker _ lib' rv g (hmk ▸ h) h'
  have hnot : k ∉ (flushFilesDev dv F lib).1.qUp := fun hin => hnone k hin hkg
  have hq1 : k ∈ (flushPrePass dv F).1.qUp := (prePass_queues dv F).2.2.2 k hq
  have hfree : renamedAway lib k = false ∧ k.1 ∉ dv.held ∧
      unseen (flushPrePass dv F).1 (flushPrePass dv F).2 k = false := by
    refine ⟨?_, ?_, ?_⟩
    · cases hr : renamedAway lib k with
      | false => rfl
      | true => exact absurd (List.mem_filter.2 ⟨hq1, by simp [ht, hr]⟩) hnot
    · intro hh
      have hheld := flushPrePass_held dv F
      unfold flushPrePass at hheld
      simp only at hheld
      exact hnot (List.mem_filter.2 ⟨hq1, by simp [ht, hheld, hh]⟩)
    · cases hu : unseen (flushPrePass dv F).1 (flushPrePass dv F).2 k with
      | false => rfl
      | true => exact absurd (List.mem_filter.2 ⟨hq1, by
          simp only [Bool.and_eq_true, Bool.or_eq_true]
          exact ⟨by rw [ht]; rfl, Or.inr hu⟩⟩) hnot
  exact (held_blocks_no_other dv F lib k it hq hs ht hfree.1 hfree.2.1 hfree.2.2).2

/-- **Nothing else takes a marker away**: a step that leaves a device with fewer
of them is a flush's commit, a delete, or "Continue" on "removed on another
device". No pull, rename, settling or failed flush loses one (it moves with its
game). -/
theorem marks_only_leave (s : St) (e : Ev) (d : Bool) :
    (s.dev d).marks.length ≤ ((step s e).dev d).marks.length ∨
    e = .flushCommit d ∨ (∃ g, e = .delete d g) ∨ e = .pullTombs d false := by
  by_cases hd : e.dev ≠ d
  · exact Or.inl (by rw [step_other_dev s e d hd]; exact Nat.le_refl _)
  have hd : e.dev = d := by simpa using hd
  subst hd
  have mv : ∀ (M : Lib) (F : List Item) (th : Option Entry) (x : Dev) (g : Nat),
      (moveAside M F th x g).marks.length = x.marks.length := by
    intro M F th x g; unfold moveAside; split <;> simp
  have sc : ∀ (D M : Lib) (F : List Item) (L : List Nat) (x : Dev),
      (L.foldl (settleClash D M F) x).marks.length = x.marks.length := by
    intro D M F L
    induction L with
    | nil => intro x; rfl
    | cons g gs ih => intro x; simp only [List.foldl]; rw [ih]; exact mv M F _ x g
  have sm : ∀ (D M : Lib) (R F : List Item) (L : List Nat) (x : Dev),
      (L.foldl (settleMark D M R F) x).marks.length = x.marks.length := by
    intro D M R F L
    induction L with
    | nil => intro x; rfl
    | cons g gs ih =>
      intro x; simp only [List.foldl]; rw [ih]
      have h1 := mv M F (theirs D F g) x g
      unfold settleMark
      split
      · split
        · exact h1
        · exact h1
      · rfl
  have st : ∀ (R : List Item) (D : Lib) (x : Dev), (settleDev R D x).marks.length = x.marks.length := by
    intro R D x
    unfold settleDev; simp only; rw [sc]; exact sm D _ R _ x.marks { x with held := [], rest := [] }
  have pr : ∀ (lib : Lib) (R : List Item) (L : List Ren) (x : Dev),
      (L.foldl (pullRename lib R) x).marks.length = x.marks.length := by
    intro lib R L
    induction L with
    | nil => intro x; rfl
    | cons r rs ih =>
      intro x; simp only [List.foldl]; rw [ih]
      unfold pullRename; split
      · exact mv lib R none x r.src
      · unfold remoteRename; split
        · rfl
        · simp only; split <;> simp
  have pp := fun (x : Dev) (F : List Item) => (prePass_queues x F).2.2.1
  cases e with
  | flushCommit d => exact Or.inr (Or.inl rfl)
  | delete d g => exact Or.inr (Or.inr (Or.inl ⟨g, rfl⟩))
  | pullTombs d r =>
    cases r with
    | false => exact Or.inr (Or.inr (Or.inr rfl))
    | true =>
      left; simp only [Ev.dev, step]; split
      · rw [dev_setDev_same]; unfold pullTombsDev; simp only; split
        · exact Nat.le_refl _
        · exact Nat.le_refl _
      · exact Nat.le_refl _
  | flushMerge d =>
    left; simp only [Ev.dev, step]; split
    · rw [dev_setDev_same]; exact Nat.le_of_eq (st _ _ _).symm
    · exact Nat.le_refl _
  | pullMerge d =>
    left; simp only [Ev.dev, step]; split
    · rw [dev_setDev_same]; exact Nat.le_of_eq (st _ _ _).symm
    · exact Nat.le_refl _
  | pullRenames d =>
    left; simp only [Ev.dev, step]; split
    · rw [dev_setDev_same]; exact Nat.le_of_eq (pr _ _ _ _).symm
    · exact Nat.le_refl _
  | flushFiles d =>
    left; simp only [Ev.dev, step]; split
    · cases d <;> exact Nat.le_of_eq (congrArg List.length (pp _ s.files).symm)
    · exact Nat.le_refl _
  | flushHalf d sent =>
    left; simp only [Ev.dev, step]; split
    · cases d <;> exact Nat.le_of_eq (congrArg List.length (pp _ s.files).symm)
    · exact Nat.le_refl _
  | restore d g blob =>
    left; simp only [Ev.dev, step]; split
    · rw [dev_setDev_same]; unfold restoreDev; simp only; unfold addUniq; split <;> simp
    · exact Nat.le_refl _
  | rename d a b =>
    left; simp only [Ev.dev, step]; split
    · cases d <;> simp [St.setDev, St.dev, renameDev]
    · exact Nat.le_refl _
  | download d g =>
    left; simp only [Ev.dev, step]
    have dl : ∀ (x : Dev) (F : List Item) (g n : Nat), (downloadDev x F g n).marks = x.marks := by
      intro x F g n; dsimp only [downloadDev]; split <;> rfl
    cases d <;> exact Nat.le_of_eq (congrArg List.length (dl _ s.files g s.now).symm)
  | pullSave d g =>
    left; simp only [Ev.dev, step]; rw [dev_setDev_same]; unfold pullSaveDev
    repeat' split
    all_goals exact Nat.le_refl _
  | pullScan d =>
    left; simp only [Ev.dev, step]; rw [dev_setDev_same]; unfold pullScanDev; split <;> exact Nat.le_refl _
  | _ d =>
    left; simp only [Ev.dev, step]
    repeat' split
    all_goals first | exact Nat.le_refl _ | (cases d <;> exact Nat.le_refl _)

/-- The account's game 1 (ROM 10, save 11) is on Drive; device 1 has the same
ROM, never synced, and restores an export's save (21) into it. -/
def setupRest : List Ev := [.importRom false 1 10, .play false 1 11] ++ flush false ++
  [.importRom true 1 10, .restore true 1 21]

/-- **The same ROM restored beside the account's stays another game**
(web/tests/recovery.test.mjs, "restore into a device that has not pulled yet
preserves existing Drive progress"): it moves to a free name, goes up under it,
and its marker goes; Drive's game 1 and its save are untouched. -/
theorem restored_moves_aside :
    let s := run init (setupRest ++ flush true)
    s.d1.store = [⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ s.d1.marks = [] ∧ s.d1.qUp = [] ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩, ⟨2, 1, 21⟩] := by
  decide

/-- With nothing of that name on Drive it keeps its name. -/
theorem restored_keeps_name :
    let s := run init ([.importRom true 1 10, .restore true 1 21] ++ flush true)
    s.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s.d1.marks = [] ∧ s.files = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] := by
  decide

/-- **A restored game that cannot move yet is held alone** (recovery.test.mjs, "a
restored game that cannot move aside holds back only itself"): another game's
save goes up in the same flush; once it can move, the next flush moves it. -/
theorem restored_held_alone :
    let s := run init (setupRest ++ [.importRom true 5 50, .play true 5 51, .blockMoves true true] ++ flush true)
    let s2 := run s ([.blockMoves true false] ++ flush true)
    s.d1.held = [1] ∧ s.d1.marks = [1] ∧ s.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩, ⟨5, 0, 50⟩, ⟨5, 1, 51⟩] ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨5, 0, 50⟩, ⟨5, 1, 51⟩] ∧
    s2.d1.marks = [] ∧ s2.d1.store.map (·.game) = [6, 6, 5, 5] ∧ (⟨1, 1, 11⟩ : Item) ∈ s2.files ∧
    (⟨6, 1, 21⟩ : Item) ∈ s2.files := by
  decide

/-- **A first sync that fails half-way leaves the restored game under its name**
(recovery.test.mjs, "uploads that fail half-way leave the restored game under its
name"). Nothing of the name is on Drive; the flush gets the save up and dies
before the ROM. The marker stays, and the next flush finds on Drive a save it
left there itself, sends the rest and drops the marker. Asked without `rmt` the
same listing is a conflict: the game would move to a second name beside its own
save. -/
theorem regress_half_failed_flush :
    let s1 := run init [.importRom true 1 10, .restore true 1 21, .flushRead true, .flushMerge true,
      .flushHalf true [(1, 1)]]
    let s2 := run s1 (flush true)
    s1.files = [⟨1, 1, 21⟩] ∧ s1.d1.marks = [1] ∧ s1.d1.qUp = [(1, 0)] ∧
    restConflict s1.lib s1.files s1.files { s1.d1 with rmt := [] } 1 = true ∧
    s2.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s2.d1.marks = [] ∧
    s2.files = [⟨1, 1, 21⟩, ⟨1, 0, 10⟩] := by
  decide

/-- **Nor does a save made during its first sync move it**: the 5 s autosave of
the restored game, being played, queues again after its upload, so the marker
outlives a flush that sent everything; the pull and the flush after it find only
this device's own save. The failure above, with nothing failing. -/
theorem regress_saved_during_first_sync :
    let s1 := run init ([.importRom true 1 10, .restore true 1 21, .flushRead true, .flushMerge true,
      .flushFiles true, .play true 1 22, .flushWrite true, .flushCommit true])
    let s2 := run s1 (pull true ++ flush true)
    s1.d1.marks = [1] ∧ restConflict s1.lib s1.files s1.files { s1.d1 with rmt := [] } 1 = true ∧
    s2.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 22⟩] ∧ s2.d1.marks = [] ∧ s2.files = [⟨1, 0, 10⟩, ⟨1, 1, 22⟩] := by
  decide

/-- Another device's save landing after this one's upload is still another's:
the restored game moves aside, and Drive's save (99) stays. -/
theorem restored_aside_from_later_write :
    let s1 := run init [.importRom true 1 10, .restore true 1 21, .flushRead true, .flushMerge true,
      .flushHalf true [(1, 1)]]
    let s2 := run { s1 with files := putItem s1.files ⟨1, 1, 99⟩ } (flush true)
    s2.d1.store = [⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ (⟨1, 1, 99⟩ : Item) ∈ s2.files := by
  decide

/-- What `rmt` also lets through: the account's save (11) came down here before
the restore, so the player was asked and chose Replace. The restored save (21)
is then the game's newest, as any save would be; the one replaced is kept here
(`keptSaveKey`, not a kind here). -/
theorem obs_restore_over_pulled_save_replaces :
    let s := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ [.importRom true 1 10] ++
      pullS true [1] ++ [.restore true 1 21] ++ flush true)
    s.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s.files = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] := by
  decide

/-- **A held game's queued delete waits with it** (recovery.test.mjs, "a reset of
a restored game that cannot move aside yet spares the account's save"). The save
of the restored game is reset (or a restore over it left a state out), and at the
flush the game cannot move: the delete pass passes the key by, as the upload pass
does, and it stays queued. When the game can move, the delete goes with it and
Drive keeps the account's 11. -/
theorem regress_held_delete_takes_drive_copy :
    let s := run init (setupRest ++ [.reset true 1, .blockMoves true true] ++ flush true)
    let s2 := run s ([.blockMoves true false] ++ flush true)
    s.d1.held = [1] ∧ s.d1.qDel = [(1, 1)] ∧ s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] ∧
    s2.d1.qDel = [] ∧ s2.d1.store = [⟨2, 0, 10⟩] ∧ s2.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩] := by
  decide

/-- **A restored game renamed before its first sync leaves the account's own under
the old name** (recovery.test.mjs, the test of that name). Drive's game 1 is not
this device's (`ours` false): no Drive rename, no marker; the game goes up as 2,
and the pull after lists both. `rename_unsynced_spares_drive` is the general
statement. -/
theorem regress_rename_restored_takes_drive_copy :
    let s := run init (setupRest ++ [.rename true 1 2] ++ flush true)
    let s2 := run s (pullS true [1, 2])
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ s.d1.marks = [] ∧ s.lib.ren = [] ∧
    s2.d1.store = [⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ names s2.d1.recent = [2, 1] := by
  decide

/-- The same rename while a sync runs. Its listing has the account's game 1: not
this device's. With nothing of the name on Drive it is, and the rename goes to
Drive, the library that sync wrote having the old name. -/
theorem rename_during_flush :
    let race : List Ev := [.flushRead true, .flushMerge true, .rename true 1 2, .flushFiles true,
      .flushWrite true, .flushCommit true]
    let s := run init (setupRest ++ race ++ flush true)
    let s' := run init ([.importRom true 1 10] ++ race ++ flush true)
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ s.lib.ren = [] ∧
    s'.files = [⟨2, 0, 10⟩] ∧ names s'.lib.recents = [2] := by
  decide

/-- **A game deleted, added again and restored keeps its name** (recovery.test.mjs,
the test of that name), the delete synced or not: the entry added since
overrules the tombstone in the merge the settling asks. Asked of the library read
alone, it moved to 2 beside nothing. -/
theorem regress_restored_after_delete_moves_aside :
    let s1 := run init ([.importRom true 1 10, .play true 1 11] ++ flush true ++ [.delete true 1])
    let again : List Ev := [.importRom true 1 10, .restore true 1 21] ++ flush true
    let s := run s1 (flush true ++ again)
    let s' := run s1 again
    s.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s.files = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s.d1.marks = [] ∧
    s'.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s'.files = [⟨1, 0, 10⟩, ⟨1, 1, 21⟩] ∧ s'.d1.marks = [] := by
  decide

/-- **After a pull, a game never synced is still not `ours`** (recovery.test.mjs, "a game
added after a pull, restored and renamed leaves the account's own"). The pull lists
the account's game 1 here, and writes down its ROM's `modifiedTime` with every
other's; the file is added, an export restored into it, and it is renamed before the
next flush. Asked of `rmt` too, `ours` was true, and the restored save (21) went over
the account's (11). -/
theorem regress_rename_restored_after_pull_takes_drive_copy :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
      [.importRom true 1 10, .restore true 1 21])
    let s := run s1 ([.rename true 1 2] ++ flush true ++ pullS true [1, 2])
    ours s1.d1 1 = false ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ s.lib.ren = [] ∧
    names s.d1.recent = [2, 1] ∧ s.d1.store = [⟨2, 0, 10⟩, ⟨2, 1, 21⟩] := by
  decide

/-- **...nor is one held through the pull** ("another ROM of the same name, held through
a pull and then renamed, leaves the account's own"): both games are whole on Drive. -/
theorem regress_rename_held_after_pull_takes_drive_copy :
    let s := run init (setupY ++ [.blockMoves true true] ++ pull true ++
      [.blockMoves true false, .rename true 1 2] ++ flush true)
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 20⟩, ⟨2, 1, 21⟩] ∧ s.d1.store = [⟨2, 0, 20⟩, ⟨2, 1, 21⟩] ∧
    s.lib.ren = [] := by
  decide

/-- **A restore after the ROM's own flush is marked too** ("a restore after the ROM alone
has synced leaves the account's save"). The flush finds the ROM on Drive already,
which puts it in `sigs`; no pull has brought the save. The marker does not ask: the
restored game moves aside, or, renamed first (`s'`), is not `ours` while the marker
stands. -/
theorem regress_restored_after_rom_flush_takes_drive_copy :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ [.importRom true 1 10] ++
      flush true ++ [.restore true 1 21])
    let s := run s1 (flush true)
    let s' := run s1 ([.rename true 1 2] ++ flush true)
    (1, 0) ∈ s1.d1.sigs ∧ s1.d1.marks = [1] ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ s.d1.marks = [] ∧
    s'.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨2, 0, 10⟩, ⟨2, 1, 21⟩] ∧ s'.lib.ren = [] := by
  decide

/-- **The settling sees where the queued renames lead** ("a restore under a name one of
the account's games is being renamed to leaves that game's save"). The account's
game 1 is a tile here, renamed to 2; before that reaches Drive its file is added
under 2 and an export restored into it. Drive has nothing named 2 yet, `files` has:
the restored game moves to 3, and the rename brings the account's to 2. -/
theorem regress_restored_where_a_rename_lands :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
      [.rename true 1 2, .importRom true 2 10, .restore true 2 21])
    let s := run s1 (flush true)
    s1.d1.marks = [2] ∧ s1.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] ∧
    s.files = [⟨2, 0, 10⟩, ⟨2, 1, 11⟩, ⟨3, 0, 10⟩, ⟨3, 1, 21⟩] ∧ names s.d1.recent = [3, 2] := by
  decide

/-- **No game moves aside onto a name deleted here** (the test "a restored game moved
aside does not move onto a name that was deleted"): with the delete of game 2 still to be
sent, the restored game goes to 3, and keeps what it has. Moved to 2, it was older
than the tombstone, and went with it. -/
theorem regress_moved_aside_onto_deleted_name :
    let s := run init (setupRest ++ [.importRom true 2 20, .delete true 2] ++ flush true)
    let s2 := run s (pull true)
    s.d1.store = [⟨3, 0, 10⟩, ⟨3, 1, 21⟩] ∧
    s.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩, ⟨3, 0, 10⟩, ⟨3, 1, 21⟩] ∧ s2.d1.store = s.d1.store := by
  decide

/-- **...or on another device**, an ordinary clash asking the same library. -/
theorem regress_clash_moved_onto_deleted_name :
    let s := run init ([.importRom true 1 20, .play true 1 21, .importRom false 1 10, .importRom false 2 30] ++
      flush false ++ [.delete false 2] ++ flush false ++ flush true)
    let s2 := run s (pull true)
    s.d1.store = [⟨3, 0, 20⟩, ⟨3, 1, 21⟩] ∧ s.files = [⟨1, 0, 10⟩, ⟨3, 0, 20⟩, ⟨3, 1, 21⟩] ∧
    s2.d1.store = s.d1.store := by
  decide

/-- **The name a game moved aside from is the account's here at once** ("a restored
game moved aside cannot be renamed back over the account's"): listed by the move
itself, not by the next pull, so `renameGame` refuses it. Allowed, the flush dropped
the moved game's files as duplicates of the account's. -/
theorem regress_renamed_onto_drives_name :
    let s := run init (setupRest ++ flush true)
    names s.d1.recent = [2, 1] ∧ renameOk s.d1 2 1 = false ∧ step s (.rename true 2 1) = s := by
  decide

/-- **A save by the file of a game only on Drive does not replace the account's**
(recovery.test.mjs, the test of that name; no restore in it). The game is a tile
here, its file is added, and the flush after knows the ROM as Drive's. Its first
save (22) stays queued, Drive having one (11) this device has never had; the pull
brings that down (keeping 22 aside, `Keep`'s), and what is played from there goes up. -/
theorem regress_added_file_takes_drive_save :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
      [.importRom true 1 10] ++ flush true ++ [.play true 1 22] ++ flush true)
    let s2 := run s1 (pullS true [1])
    let s3 := run s2 ([.play true 1 23] ++ flush true)
    s1.files = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] ∧ s1.d1.qUp = [(1, 1)] ∧
    s2.d1.store = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] ∧
    s3.files = [⟨1, 0, 10⟩, ⟨1, 1, 23⟩] ∧ s3.d1.qUp = [] := by
  decide

/-- What `files` does not see, the upload pass holds back: of two renames queued one
after the other (1 to 2 to 3) it has the first alone, so a game restored under 3
keeps the name. Its save (21) is not sent over the account's, and the next pull
settles it with the files where they are. (A save state is not held back: see the
header.) -/
theorem obs_restored_where_a_second_rename_lands :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
      [.rename true 1 2, .rename true 2 3, .importRom true 3 10, .restore true 3 21] ++ flush true)
    let s := run s1 (pullS true [3, 4] ++ flush true)
    s1.files = [⟨3, 0, 10⟩, ⟨3, 1, 11⟩] ∧ s1.d1.marks = [3] ∧ s1.d1.qUp = [(3, 1)] ∧
    (⟨3, 1, 11⟩ : Item) ∈ s.files ∧ (⟨4, 1, 21⟩ : Item) ∈ s.files ∧ s.d1.marks = [] := by
  decide

/-- **Fixed (1d3a4f36c): a rename that is not `ours` forgets what synced under the
old name**, so the next file of that name is one that never synced. The ROM of game 1
goes up alone, an export is restored into it, and it is renamed; another game (ROM 20)
is then added under 1. The settling sees the clash and moves it to 3, and the
account's save (11) stays. Before, `sigs` still had `(1, 0)`: the pull put 11 under
the other ROM, and the next save there went over it on Drive. -/
theorem regress_sig_left_by_rename_hides_clash :
    let s1 := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ [.importRom true 1 10] ++
      flush true ++ [.restore true 1 21])
    let s2 := run s1 [.rename true 1 2]
    let s3 := run s2 ([.importRom true 1 20, .play true 1 22] ++ flush true ++ pullS true [1, 2, 3])
    let s4 := run s3 ([.play true 3 23] ++ flush true)
    (1, 0) ∈ s1.d1.sigs ∧ (1, 0) ∉ s2.d1.sigs ∧
    (⟨3, 0, 20⟩ : Item) ∈ s3.d1.store ∧ (⟨3, 1, 22⟩ : Item) ∈ s3.d1.store ∧
    (∀ i ∈ s3.d1.store, i.game ≠ 1) ∧
    (⟨1, 0, 10⟩ : Item) ∈ s4.files ∧ (⟨1, 1, 11⟩ : Item) ∈ s4.files ∧ (⟨3, 1, 23⟩ : Item) ∈ s4.files := by
  decide

/-! #### Still open -/

/-- **Counterexample: a tile renamed onto a name another device has just added loses its
save.** `renameGame` refuses the names this device knows, and it has not pulled since
device 0 added a game 2. The rename pass finds Drive holding both names, takes 1 for
the leftover of the same rename made elsewhere, and deletes it: the save 11 is not on
Drive, nor was it ever here. It is left only on a device that has played it. No
restore, and no unsynced game, is needed. -/
theorem bug_tile_renamed_onto_new_name_takes_save :
    let s := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++ pull true ++
      [.importRom false 2 30, .play false 2 31] ++ flush false ++ [.rename true 1 2] ++ flush true)
    s.files = [⟨2, 0, 30⟩, ⟨2, 1, 31⟩] ∧ s.d1.store = [] ∧ names s.lib.recents = [2] := by
  decide

/-- **Counterexample: a game of this device's own, renamed so, takes the other's save.**
Its `sigs` followed the rename, so the settling sees no clash and the upload pass a
save it has had: played on, it goes over device 0's (11), and Drive has one game's
ROM (10) with the other's save (22). Not played (`s'`), its own save (21) goes: the
rename pass deletes Drive's, and the pull writes device 0's over the one here, which
had synced, so none is kept. -/
theorem bug_renamed_onto_new_name_takes_save :
    let s1 := run init ([.importRom true 1 20, .play true 1 21] ++ flush true ++
      [.importRom false 2 10, .play false 2 11] ++ flush false ++ [.rename true 1 2])
    let s := run s1 ([.play true 2 22] ++ flush true)
    let s' := run s1 (flush true ++ pullS true [2])
    s.files = [⟨2, 0, 10⟩, ⟨2, 1, 22⟩] ∧
    s'.files = [⟨2, 0, 10⟩, ⟨2, 1, 11⟩] ∧ s'.d1.store = [⟨2, 0, 20⟩, ⟨2, 1, 11⟩] := by
  decide

/-- What `unseen_stays` leaves out, a delete asked for: the file of the account's game
is added, played and its save reset, all before a pull. The reset is of the name, so
the account's save (11), which the player never saw here, is what the flush deletes. -/
theorem obs_reset_before_pull_takes_drive_save :
    let s := run init ([.importRom false 1 10, .play false 1 11] ++ flush false ++
      [.importRom true 1 10, .play true 1 22, .reset true 1] ++ flush true)
    s.files = [⟨1, 0, 10⟩] := by
  decide

/-- **Counterexample: a rename that is not `ours` leaves the old name in the
library.** A pull writes the library with a game whose files have yet to go up;
renamed then, no marker says so, and the library keeps the old name (1) as a
second game with no file behind it, a tile on every device. Nothing is lost. -/
theorem bug_rename_leaves_listed_name :
    let s := run init ([.importRom true 1 10] ++ pull true ++ [.rename true 1 2] ++ flush true ++
      pull true ++ flush true)
    s.files = [⟨2, 0, 10⟩] ∧ names s.lib.recents = [2, 1] ∧ names s.d1.recent = [2, 1] := by
  decide

/-- ...and so does the second of two renames, the first of which was `ours` only
for the sync it ran in. (Where that sync's upload was on the wire, Drive also
keeps the ROM a second time, under the name between.) -/
theorem bug_second_rename_leaves_first_name :
    let s := run init ([.importRom true 1 10, .pullRead true, .pullMerge true, .rename true 1 2,
      .pullRenames true, .pullTombs true false, .pullCommit true, .pullWrite true, .rename true 2 3] ++
      flush true ++ pull true)
    s.files = [⟨3, 0, 10⟩] ∧ names s.lib.recents = [3, 2] ∧ names s.d1.recent = [3, 2] := by
  decide

/-- A synced game renamed away, then added again under the old name and restored
before a sync, moves aside from its own former files: Drive still has them under
the old name when the settling asks. The queued rename follows the moved game, so
Drive's stay under 1 too. Nothing is lost. -/
theorem obs_restored_after_rename_moves_aside :
    let s := run init ([.importRom true 1 10, .play true 1 11] ++ flush true ++
      [.rename true 1 2, .importRom true 1 10, .restore true 1 21] ++ flush true ++ pull true ++ flush true)
    s.d1.store = [⟨2, 0, 10⟩, ⟨2, 1, 11⟩, ⟨3, 0, 10⟩, ⟨3, 1, 21⟩] ∧ names s.lib.recents = [3, 2] ∧
    s.files.filter (·.game == 1) = [⟨1, 0, 10⟩, ⟨1, 1, 11⟩] := by
  decide

/-! ## Layer 3: generations (a game deleted and loaded again)

The UI pass left one question open (FINDINGS.md, "a deleted game loaded again
can get its deleted save back"): device 0 deletes a game and loads it again
from its file; device 1, which has not pulled the delete, syncs its save; and
device 0's next pull puts that save into the game it has just loaded again.
`mergeLibrary` drops a tombstone once a newer entry exists, and cannot tell a
fresh load from a play elsewhere; the pull's download pass (not in Layer 2)
then applies any newer save of a game held here. Matt's decision: respect the
delete, and keep the save from before it restorable for 30 days.

The fix (web/index.js, the block above `mergeLibrary` that starts with
`genOf`): every entry and tombstone has a generation (absent is 0); loading a
game again after its delete starts the next one (`bumpRecentIndex`); a
tombstone stands beside an entry of a newer generation (`mergeLibrary`); a
Drive file carries the generation it was written for (`appProperties.gen`,
`driveUploadFile`); a device never uploads a game's files while it holds the
game at an older generation than the library's (`flushSyncInner`); the pull
keeps aside, instead of applying, a save written for an older generation
(`pullSyncInner`, `keepOldSave`), and a device holding the older generation
gives way, keeping its save aside too (`convertStaleGame`); Restore swaps the
kept save with the game's (`restoreKeptSave`).

* Layer 3a, the merge name by name (the JS keeps one `Map` slot per name, so
  a name's result depends only on the records of that name): at generation 0
  it is Layer 1's merge (`mergeName_gen0`), so every property proved above
  holds of every library in which no deleted game was loaded again; and a
  tombstone stands beside a newer generation (`mergeName_tomb_beside_newer`).
* Layer 3b, a protocol small enough to run the finding: two devices, every
  flush and every pull one atomic event (Layer 2 has the interleavings), the
  download pass included, under the rules before (`gens := false`) and after
  (`gens := true`). `bug_reimport_gets_deleted_save` is the finding;
  `regress_reimport_keeps_deleted_save_aside` the same trace fixed, the save
  kept aside, reaching the deleting device and restorable there. In general
  (`pullG_applies_current_gen`, `flushG_uploads_current_gen`) a pull writes
  into a game's save only a Drive file written for the library's generation
  of it, and a flush sends a save only at the generation this device holds,
  never one the library has moved past.

Abstractions beyond Layer 2's: no rename markers (Layers 1-2 cover them; a
rename carries its generation to the new name, `mergeLibrary` 3459-3463); the
library's lists up to order; a kept save is the kind-2 file of its game
(`oldsave:`), synced like any other, its newer-wins rule (`storeKeptRecord`)
and the 30-day expiry (`expireKeptSaves`) not modelled (each trace keeps one
save, within the 30 days); no game is open while a pull runs (the pinned
generation of a running game is web/tests/deleted-save.test.mjs's). -/

/-- A `recents` entry with its generation (`gen` absent is 0). -/
structure EntryG where
  name : Nat
  ts : Nat
  imp : Nat
  gen : Nat
deriving DecidableEq, Repr

/-- A tombstone with the generation it deleted. -/
structure TombG where
  name : Nat
  ts : Nat
  gen : Nat
deriving DecidableEq, Repr

/-! ### Layer 3a: the merge with generations, name by name -/

/-- The recents loop, one name: a newer generation wins the entry outright,
within one the newest play; the newest `imp` from either is kept. -/
def recStepG (acc : Option EntryG) (e : EntryG) : Option EntryG :=
  match acc with
  | none => some e
  | some p =>
    let w := if e.gen > p.gen || (e.gen == p.gen && e.ts > p.ts) then e else p
    some { w with imp := max p.imp e.imp }

/-- The tombstone loop, one name: a newer generation, then the newest. -/
def tombStepG (acc : Option TombG) (t : TombG) : Option TombG :=
  match acc with
  | none => some t
  | some p => if t.gen > p.gen || (t.gen == p.gen && t.ts > p.ts) then some t else acc

/-- The prune loop, one name: an entry of a newer generation stands beside the
tombstone; within one, a newer play supersedes it; otherwise the tombstone
removes the entry. -/
def pruneG : Option EntryG → Option TombG → Option EntryG × Option TombG
  | some e, some t =>
    if e.gen > t.gen then (some e, some t)
    else if e.gen == t.gen && e.ts > t.ts then (some e, none)
    else (none, some t)
  | e, t => (e, t)

/-- `mergeLibrary` (markers aside) for the records of one name. -/
def mergeName (es : List EntryG) (ts : List TombG) : Option EntryG × Option TombG :=
  pruneG (es.foldl recStepG none) (ts.foldl tombStepG none)

def EntryG.old (e : EntryG) : Entry := ⟨e.name, e.ts, e.imp⟩
def TombG.old (t : TombG) : Tomb := ⟨t.name, t.ts⟩

def projEG (x : Option EntryG) : Option (Nat × Nat) := x.map (fun e => (e.ts, e.imp))
def projTG (x : Option TombG) : Option Nat := x.map (·.ts)

theorem foldl_recStepG_gen0 (n : Nat) : ∀ (es : List EntryG) (acc : Option EntryG),
    (∀ e ∈ es, e.gen = 0 ∧ e.name = n) → (∀ p, acc = some p → p.gen = 0) →
    projEG (es.foldl recStepG acc) = (es.map EntryG.old).foldl (semStep n) (projEG acc) ∧
    (∀ p, es.foldl recStepG acc = some p → p.gen = 0) := by
  intro es
  induction es with
  | nil => intro acc _ h; exact ⟨rfl, h⟩
  | cons e es ih =>
    intro acc hes hacc
    have he := hes e (List.mem_cons_self ..)
    have hes' : ∀ x ∈ es, x.gen = 0 ∧ x.name = n := fun x hx => hes x (List.mem_cons_of_mem _ hx)
    have hstep : projEG (recStepG acc e) = semStep n (projEG acc) e.old ∧
        (∀ p, recStepG acc e = some p → p.gen = 0) := by
      cases acc with
      | none =>
        refine ⟨?_, ?_⟩
        · simp [recStepG, projEG, semStep, EntryG.old, he.2]
        · intro p hp; simp [recStepG] at hp; subst hp; exact he.1
      | some p =>
        have hp := hacc p rfl
        refine ⟨?_, ?_⟩
        · by_cases hlt : e.ts > p.ts
          · simp [recStepG, projEG, semStep, EntryG.old, he.2, he.1, hp, hlt, joinO,
                  Nat.max_def]
            omega
          · simp [recStepG, projEG, semStep, EntryG.old, he.2, he.1, hp, hlt, joinO,
                  Nat.max_def]
            omega
        · intro q hq
          by_cases hlt : e.ts > p.ts
          · simp [recStepG, he.1, hp, hlt] at hq; subst hq; rfl
          · simp [recStepG, he.1, hp, hlt] at hq; subst hq; rfl
    simp only [List.foldl, List.map]
    have := ih (recStepG acc e) hes' hstep.2
    rw [this.1, hstep.1]
    exact ⟨rfl, this.2⟩

theorem foldl_tombStepG_gen0 (n : Nat) : ∀ (ts : List TombG) (acc : Option TombG),
    (∀ t ∈ ts, t.gen = 0 ∧ t.name = n) → (∀ p, acc = some p → p.gen = 0) →
    projTG (ts.foldl tombStepG acc) = (ts.map TombG.old).foldl (semTStep n) (projTG acc) ∧
    (∀ p, ts.foldl tombStepG acc = some p → p.gen = 0) := by
  intro ts
  induction ts with
  | nil => intro acc _ h; exact ⟨rfl, h⟩
  | cons t ts ih =>
    intro acc hts hacc
    have ht := hts t (List.mem_cons_self ..)
    have hts' : ∀ x ∈ ts, x.gen = 0 ∧ x.name = n := fun x hx => hts x (List.mem_cons_of_mem _ hx)
    have hstep : projTG (tombStepG acc t) = semTStep n (projTG acc) t.old ∧
        (∀ p, tombStepG acc t = some p → p.gen = 0) := by
      cases acc with
      | none =>
        refine ⟨?_, ?_⟩
        · simp [tombStepG, projTG, semTStep, TombG.old, ht.2]
        · intro p hp; simp [tombStepG] at hp; subst hp; exact ht.1
      | some p =>
        have hp := hacc p rfl
        refine ⟨?_, ?_⟩
        · by_cases hlt : t.ts > p.ts
          · simp [tombStepG, projTG, semTStep, TombG.old, ht.2, ht.1, hp, hlt, joinT,
                  Nat.max_def]
            omega
          · simp [tombStepG, projTG, semTStep, TombG.old, ht.2, ht.1, hp, hlt, joinT,
                  Nat.max_def]
            omega
        · intro q hq
          by_cases hlt : t.ts > p.ts
          · simp [tombStepG, ht.1, hp, hlt] at hq; subst hq; exact ht.1
          · simp [tombStepG, ht.1, hp, hlt] at hq; subst hq; exact hp
    simp only [List.foldl, List.map]
    have := ih (tombStepG acc t) hts' hstep.2
    rw [this.1, hstep.1]
    exact ⟨rfl, this.2⟩

/-- **At generation 0 the merge is Layer 1's**: for the records of one name,
none with a generation, the result is Layer 1's name-by-name meaning (join
both sides' newest play, newest import and newest tombstone, then prune;
`merge_sem_noren`). Libraries written before generations existed, and every
library in which no deleted game was loaded again, merge as they always did. -/
theorem mergeName_gen0 (n : Nat) (es : List EntryG) (ts : List TombG)
    (he : ∀ e ∈ es, e.gen = 0 ∧ e.name = n) (ht : ∀ t ∈ ts, t.gen = 0 ∧ t.name = n) :
    (projEG (mergeName es ts).1, projTG (mergeName es ts).2) =
      normP (semR (es.map EntryG.old) n) (semT (ts.map TombG.old) n) := by
  have hE := foldl_recStepG_gen0 n es none he (by intro p h; cases h)
  have hT := foldl_tombStepG_gen0 n ts none ht (by intro p h; cases h)
  have hE1 : projEG (es.foldl recStepG none) = (es.map EntryG.old).foldl (semStep n) none := hE.1
  have hT1 : projTG (ts.foldl tombStepG none) = (ts.map TombG.old).foldl (semTStep n) none := hT.1
  unfold mergeName semR semT
  rw [← hE1, ← hT1]
  have hE2 := hE.2
  have hT2 := hT.2
  generalize es.foldl recStepG none = x at hE2
  generalize ts.foldl tombStepG none = y at hT2
  rcases x with _ | e <;> rcases y with _ | t
  · rfl
  · rfl
  · rfl
  · have he0 := hE2 e rfl
    have ht0 := hT2 t rfl
    by_cases hlt : e.ts > t.ts <;> simp [pruneG, normP, projEG, projTG, he0, ht0, hlt]

/-- **A tombstone stands beside a newer generation**: whenever the winning
entry is of a newer generation than the winning tombstone, both survive the
merge. It is how a device holding the deleted game learns that it was. -/
theorem mergeName_tomb_beside_newer (es : List EntryG) (ts : List TombG) (e : EntryG) (t : TombG)
    (he : es.foldl recStepG none = some e) (ht : ts.foldl tombStepG none = some t)
    (hg : e.gen > t.gen) : mergeName es ts = (some e, some t) := by
  simp [mergeName, he, ht, pruneG, hg]

/-- **Nothing of a generation at or below a tombstone's outlives it**, unless
a later play of the very generation it deleted overruled it (as before). -/
theorem mergeName_entry_survives (es : List EntryG) (ts : List TombG) (e : EntryG) (t : TombG)
    (ht : ts.foldl tombStepG none = some t) (hr : (mergeName es ts).1 = some e) :
    e.gen > t.gen ∨ (e.gen = t.gen ∧ e.ts > t.ts) := by
  unfold mergeName at hr
  rw [ht] at hr
  generalize es.foldl recStepG none = x at hr
  rcases x with _ | x
  · simp [pruneG] at hr
  · simp only [pruneG] at hr
    split at hr
    · rename_i h1; simp at hr; subst hr; exact Or.inl h1
    · split at hr
      · rename_i h2; simp at hr; subst hr; simp at h2; exact Or.inr ⟨h2.1, h2.2⟩
      · simp at hr

/-- The cases web/tests/deleted-save.test.mjs's merge test runs. -/
theorem mergeName_cases :
    -- no generations: a newer play drops the tombstone, an older one is dropped
    mergeName [⟨1, 20, 0, 0⟩] [⟨1, 10, 0⟩] = (some ⟨1, 20, 0, 0⟩, none) ∧
    mergeName [⟨1, 5, 0, 0⟩] [⟨1, 10, 0⟩] = (none, some ⟨1, 10, 0⟩) ∧
    -- loaded again after the delete: both stand
    mergeName [⟨1, 20, 20, 1⟩] [⟨1, 10, 0⟩] = (some ⟨1, 20, 20, 1⟩, some ⟨1, 10, 0⟩) ∧
    -- a play of the deleted generation, however late, does not replace it
    mergeName [⟨1, 20, 20, 1⟩, ⟨1, 30, 0, 0⟩] [⟨1, 10, 0⟩] =
      (some ⟨1, 20, 20, 1⟩, some ⟨1, 10, 0⟩) ∧
    -- a delete of generation 1 supersedes generation 0's and removes either
    mergeName [⟨1, 20, 20, 1⟩] [⟨1, 10, 0⟩, ⟨1, 25, 1⟩] = (none, some ⟨1, 25, 1⟩) ∧
    mergeName [⟨1, 40, 0, 0⟩] [⟨1, 25, 1⟩] = (none, some ⟨1, 25, 1⟩) := by
  decide

/-! ### Layer 3b: two devices, one Drive, the download pass -/

/-- The Drive-side library, markers aside, up to order. -/
structure LibG where
  recents : List EntryG
  tomb : List TombG
deriving DecidableEq, Repr

/-- A per-game record or Drive file: kind 0 `rom:`, 1 `save:`, 2 `oldsave:`
(the kept save). `gen` is the Drive file's `appProperties.gen`; a local record
has none (0): what a device holds is of the generation its entry says. -/
structure FileG where
  game : Nat
  kind : Nat
  blob : Nat
  gen : Nat
deriving DecidableEq, Repr

def FileG.key (f : FileG) : Nat × Nat := (f.game, f.kind)

def putF (l : List FileG) (f : FileG) : List FileG := l.filter (fun j => j.key != f.key) ++ [f]
def findF (l : List FileG) (k : Nat × Nat) : Option FileG := l.find? (fun j => j.key == k)

/-- `mergeLibrary`, name by name. -/
def mergeG (a b : LibG) : LibG :=
  let es := a.recents ++ b.recents
  let ts := a.tomb ++ b.tomb
  let ns := dedup (es.map (·.name) ++ ts.map (·.name))
  let res := ns.map (fun n => mergeName (es.filter (·.name == n)) (ts.filter (·.name == n)))
  ⟨res.filterMap (·.1), res.filterMap (·.2)⟩

/-- `genOf` of a game's entry in a list (0 when absent). -/
def genIn (l : List EntryG) (g : Nat) : Nat := ((l.find? (·.name == g)).map (·.gen)).getD 0

/-- `deletedIn`: tombstoned, with no entry beside it. -/
def deadIn (L : LibG) (g : Nat) : Bool := L.tomb.any (·.name == g) && !L.recents.any (·.name == g)

structure DevG where
  /-- IndexedDB "recent" -/
  recent : List EntryG
  /-- syncState.tomb -/
  tomb : List TombG
  /-- the per-game records -/
  store : List FileG
  /-- syncState.queueUp -/
  qUp : List (Nat × Nat)
  /-- syncState.queueDel -/
  qDel : List (Nat × Nat)
deriving DecidableEq, Repr

def DevG.empty : DevG := ⟨[], [], [], [], []⟩

structure StG where
  d0 : DevG
  d1 : DevG
  lib : LibG
  files : List FileG
  now : Nat
deriving DecidableEq, Repr

def StG.init : StG := ⟨DevG.empty, DevG.empty, ⟨[], []⟩, [], 1⟩

def StG.dev (s : StG) : Bool → DevG
  | false => s.d0
  | true => s.d1

def StG.setDev (s : StG) : Bool → DevG → StG
  | false, v => { s with d0 := v }
  | true, v => { s with d1 := v }

def localLibG (dv : DevG) : LibG := ⟨dv.recent, dv.tomb⟩

/-- `bumpRecentIndex`: the entry to the front, its generation carried (or
raised to `atLeast`); with `gens`, a fresh import after this device deleted
the game starts the generation after the one deleted. -/
def bumpG (gens : Bool) (dv : DevG) (g now : Nat) (fresh : Bool) (atLeast : Nat) : List EntryG :=
  let prev := dv.recent.find? (·.name == g)
  let g0 := if gens then max ((prev.map (·.gen)).getD 0) atLeast else 0
  let gen := if gens && fresh then
      match dv.tomb.find? (·.name == g) with
      | some t => max g0 (t.gen + 1)
      | none => g0
    else g0
  let imp := if fresh then now else (prev.map (·.imp)).getD 0
  ⟨g, now, imp, gen⟩ :: dv.recent.filter (·.name != g)

def keysOfG (g : Nat) : List (Nat × Nat) := [(g, 0), (g, 1), (g, 2)]

/-- `addRecentRom` (+ `markGameUpload`, which queues every record of it). -/
def importG (gens : Bool) (dv : DevG) (g blob now : Nat) : DevG :=
  let st := putF dv.store ⟨g, 0, blob, 0⟩
  { dv with store := st, recent := bumpG gens dv g now true 0,
            qUp := ((st.filter (·.game == g)).map FileG.key).foldl addUniq dv.qUp }

/-- `addRecentRom(name, bytes, art, { replace: true })`, the same-name
question's Replace (f7c1f56c): another file put in the game's place starts
the next generation (`bumpRecentIndex`'s `next`), so it goes up over Drive's
and the other devices let go of the old one, as for a game deleted and
loaded again. -/
def replaceG (gens : Bool) (dv : DevG) (g blob now : Nat) : DevG :=
  let d1 := importG gens dv g blob now
  if gens && (dv.recent.find? (·.name == g)).isSome then
    { d1 with recent := d1.recent.map (fun e => if e.name == g then { e with gen := e.gen + 1 } else e) }
  else d1

/-- A launch and a battery save. -/
def playG (gens : Bool) (dv : DevG) (g blob now : Nat) : DevG :=
  { dv with recent := bumpG gens dv g now false 0, store := putF dv.store ⟨g, 1, blob, 0⟩,
            qUp := addUniq dv.qUp (g, 1) }

/-- `deleteGameEverywhere`: the tombstone records the generation deleted. -/
def deleteG (dv : DevG) (g now : Nat) : DevG :=
  { dv with store := dv.store.filter (·.game != g),
            recent := dv.recent.filter (·.name != g),
            qDel := (keysOfG g).foldl addUniq dv.qDel,
            qUp := dv.qUp.filter (·.1 != g),
            tomb := dv.tomb.filter (·.name != g) ++ [⟨g, now, genIn dv.recent g⟩] }

/-- One queued upload (`flushSyncInner`'s upload pass), against the merged
library `L`. With `gens`: a game held here at an older generation than the
library's sends nothing (its save is the deleted game's); a file goes up
stamped with the generation held here, and one on Drive stamped older is
replaced whatever its bytes. A ROM present on Drive is never re-sent; a
kept save (kind 2) is no generation's. -/
def upG (gens : Bool) (dv : DevG) (L : LibG) (files : List FileG) (k : Nat × Nat) : List FileG :=
  if deadIn L k.1 then files
  else if gens && k.2 == 1 && genIn L.recents k.1 > genIn dv.recent k.1 then files
  else match findF dv.store k with
    | none => files
    | some it =>
      let here := if gens then genIn dv.recent k.1 else 0
      match findF files k with
      | none => putF files { it with gen := here }
      | some r =>
        if (gens && r.gen < here) || (k.2 != 0 && r.blob != it.blob)
        then putF files { it with gen := here } else files

/-- `flushSyncInner` as one event: merge; cancel the queued deletes of games
a newer play revived; delete; upload; write the library; adopt its
tombstones (and put revived games back on the grid). -/
def flushG (gens : Bool) (dv : DevG) (lib : LibG) (files : List FileG) : DevG × LibG × List FileG :=
  let L := mergeG lib (localLibG dv)
  let revived := (dv.tomb.filter (fun t => !L.tomb.any (·.name == t.name))).map (·.name)
  let qDel := dv.qDel.filter (fun k => !revived.contains k.1)
  let f1 := files.filter (fun f => !qDel.contains f.key)
  let f2 := dv.qUp.foldl (upG gens dv L) f1
  let add := L.recents.filter (fun r => revived.contains r.name && !dv.recent.any (·.name == r.name))
  ({ dv with qDel := [], qUp := [], tomb := L.tomb, recent := dv.recent ++ add }, L, f2)

/-- `convertStaleGame`: the device holds `g` at an older generation than the
library's; its save is kept aside (kind 2) and queued up, the rest goes. -/
def convertG (dv : DevG) (g : Nat) : DevG :=
  let kept := match findF dv.store (g, 1) with
    | some s => [⟨g, 2, s.blob, 0⟩]
    | none => (dv.store.filter (fun f => f.key == (g, 2)))
  { dv with store := dv.store.filter (·.game != g) ++ kept,
            qUp := (dv.qUp.filter (·.1 != g)) ++ kept.map FileG.key }

/-- One Drive file in the download pass. A save or a kept save of a game this
device holds; with `gens`, a save written for an older generation than the
library's is kept aside (kind 2, queued up) and never applied, and Drive's
copy is queued to be replaced by this device's or taken down. -/
def downG (gens : Bool) (L : LibG) (dv : DevG) (f : FileG) : DevG :=
  if f.kind == 0 then dv
  -- a game held here; or a kept save held here, which follows Drive's
  else if findF dv.store (f.game, 0) == none &&
          !(f.kind == 2 && (findF dv.store f.key).isSome) then dv
  else if dv.qDel.contains f.key then dv
  else if gens && f.kind == 1 && f.gen < genIn L.recents f.game then
    let fix := if (findF dv.store f.key).isSome
      then { dv with qUp := addUniq dv.qUp f.key } else { dv with qDel := addUniq dv.qDel f.key }
    { fix with store := putF fix.store ⟨f.game, 2, f.blob, 0⟩, qUp := addUniq fix.qUp (f.game, 2) }
  else { dv with store := putF dv.store { f with gen := 0 } }

/-- `pullSyncInner` as one event: merge; the tombstone pass ("Continue");
with `gens`, the stale-generation pass; the download pass; reconcile
upward; queue the deleted games' Drive files for deletion; adopt the merge. -/
def pullG (gens : Bool) (dv : DevG) (lib : LibG) (files : List FileG) : DevG × LibG :=
  let L := mergeG lib (localLibG dv)
  let d1 := { dv with store := dv.store.filter (fun i => !deadIn L i.game) }
  let stale := if gens then (L.recents.filter (fun e => e.gen > genIn dv.recent e.name &&
                  d1.store.any (fun i => i.game == e.name && i.kind != 2))).map (·.name) else []
  let d2 := stale.foldl convertG d1
  let d3 := files.foldl (downG gens L) d2
  let missing := (d3.store.filter (fun i => !files.any (·.key == i.key) && !deadIn L i.game)).map FileG.key
  let orphans := (files.filter (fun f => deadIn L f.game)).map FileG.key
  ({ d3 with qUp := (missing.foldl addUniq d3.qUp).filter (fun k => !orphans.contains k),
             qDel := orphans.foldl addUniq d3.qDel, tomb := L.tomb, recent := L.recents }, L)

/-- `downloadGame`: every file of the game, at the newest generation any of
them was written for; with `gens`, a save of an older one is kept aside. -/
def downloadG (gens : Bool) (dv : DevG) (files : List FileG) (g now : Nat) : DevG :=
  let fs := files.filter (·.game == g)
  if fs.isEmpty then dv else
  let top := fs.foldl (fun m f => max m f.gen) (genIn dv.recent g)
  let st := fs.foldl (fun st f =>
    if gens && f.kind == 1 && f.gen < top then putF st ⟨g, 2, f.blob, 0⟩
    else putF st { f with gen := 0 }) dv.store
  { dv with store := st, recent := bumpG gens dv g now false (if gens then top else 0) }

/-- `restoreKeptSave` (3631-3664): the kept save and the game's save change
places (the session, which holds the save being replaced, is deleted here and
now on Drive too, `markDelete` 3654; sessions are not modelled). With
no save to put aside, the kept record becomes one that offers nothing (blob
0, the JS `data: null`), which replaces the older copies other devices hold. -/
def restoreG (dv : DevG) (g : Nat) : DevG :=
  match findF dv.store (g, 2) with
  | none => dv
  | some k =>
    if k.blob == 0 then dv else
    let cur := ((findF dv.store (g, 1)).map (·.blob)).getD 0
    let st := putF (putF dv.store ⟨g, 1, k.blob, 0⟩) ⟨g, 2, cur, 0⟩
    { dv with store := st, qUp := addUniq (addUniq dv.qUp (g, 1)) (g, 2) }

inductive EvG where
  | importRom (d : Bool) (g blob : Nat)
  | play (d : Bool) (g blob : Nat)
  | delete (d : Bool) (g : Nat)
  | flush (d : Bool)
  | pull (d : Bool)
  | download (d : Bool) (g : Nat)
  | restore (d : Bool) (g : Nat)
  | replace (d : Bool) (g blob : Nat)
deriving DecidableEq, Repr

def stepG (gens : Bool) (s : StG) : EvG → StG
  | .importRom d g blob => { s.setDev d (importG gens (s.dev d) g blob s.now) with now := s.now + 1 }
  | .play d g blob =>
    if (findF (s.dev d).store (g, 0)).isSome
    then { s.setDev d (playG gens (s.dev d) g blob s.now) with now := s.now + 1 } else s
  | .delete d g => { s.setDev d (deleteG (s.dev d) g s.now) with now := s.now + 1 }
  | .flush d =>
    let r := flushG gens (s.dev d) s.lib s.files
    { s.setDev d r.1 with lib := r.2.1, files := r.2.2 }
  | .pull d =>
    let r := pullG gens (s.dev d) s.lib s.files
    { s.setDev d r.1 with lib := r.2 }
  | .download d g => { s.setDev d (downloadG gens (s.dev d) s.files g s.now) with now := s.now + 1 }
  | .restore d g => s.setDev d (restoreG (s.dev d) g)
  | .replace d g blob => { s.setDev d (replaceG gens (s.dev d) g blob s.now) with now := s.now + 1 }

def runG (gens : Bool) (s : StG) (es : List EvG) : StG := es.foldl (stepG gens) s

/-- Device 0 imports game 1 and saves (11), syncs; device 1 pulls,
downloads it and plays on (12, not yet sent); device 0 deletes the game,
syncs, loads it again from its file (10) and syncs; device 1, not having
pulled, syncs; device 0 pulls. -/
def reimportTrace : List EvG :=
  [.importRom false 1 10, .play false 1 11, .flush false, .pull true, .download true 1,
   .play true 1 12, .delete false 1, .flush false, .importRom false 1 10, .flush false,
   .flush true, .pull false]

def saves (dv : DevG) (k : Nat) : List Nat := (dv.store.filter (·.kind == k)).map (·.blob)

/-- **The finding** (the UI pass; FINDINGS.md "a deleted game loaded again"): with the
rules before generations, device 0's game, loaded again after its delete,
gets the deleted game's save back from device 1. -/
theorem bug_reimport_gets_deleted_save :
    let s := runG false StG.init reimportTrace
    saves s.d0 1 = [12] ∧ s.lib.tomb = [] := by
  decide

/-- **Fixed.** The same trace starts the game loaded again without a save;
device 1's sync sent nothing, and Drive holds no save. Once device 1 pulls
(its copy gives way, its save kept aside) and syncs, device 0 pulls the kept
save, not applied, and Restore makes it the game's save, on Drive at the new
generation; the kept record then offers nothing, on either device. The
tombstone of the deleted generation stands beside the new one throughout. -/
theorem regress_reimport_keeps_deleted_save_aside :
    let s := runG true StG.init reimportTrace
    let s2 := runG true s [.pull true, .flush true, .pull false]
    let s3 := runG true s2 [.restore false 1, .flush false, .pull true, .pull false]
    saves s.d0 1 = [] ∧ (s.files.filter (·.kind == 1)) = [] ∧
    s.lib.tomb = [⟨1, 5, 0⟩] ∧ s.lib.recents.map (·.gen) = [1] ∧
    saves s2.d1 1 = [] ∧ saves s2.d1 2 = [12] ∧ saves s2.d1 0 = [] ∧
    saves s2.d0 1 = [] ∧ saves s2.d0 2 = [12] ∧
    saves s3.d0 1 = [12] ∧ saves s3.d0 2 = [0] ∧ saves s3.d1 2 = [0] ∧
    (s3.files.filter (·.kind == 1)).map (fun f => (f.blob, f.gen)) = [(12, 1)] ∧
    s3.lib.tomb = [⟨1, 5, 0⟩] := by
  decide

/-- Deleted and loaded again on one device before a sync: the old save still
leaves Drive (the flush used to read the newer entry as "the delete was not
meant" and cancel the queued deletes), and a device downloading the game
later gets no save. -/
theorem regress_reimport_before_sync :
    let es := [EvG.importRom false 1 10, .play false 1 11, .flush false,
               .delete false 1, .importRom false 1 10, .flush false,
               .pull true, .download true 1]
    let old := runG false StG.init es
    let s := runG true StG.init es
    saves old.d1 1 = [11] ∧
    s.files.map FileG.key = [(1, 0)] ∧ saves s.d1 1 = [] := by
  decide

/-- **Replace puts the new file over the old everywhere** (f7c1f56c's
same-name question, the next generation since): device 0 replaces game 1's
file (ROM 10) with another (20) and syncs; Drive's ROM is the new one at
generation 1, with device 0's save restamped, and device 1, which held the
old file and an unsent save (12), lets go of the old file and keeps that
save aside, restorable. -/
theorem replace_supersedes_old_file :
    let s := runG true StG.init [.importRom false 1 10, .play false 1 11, .flush false,
      .pull true, .download true 1, .play true 1 12, .replace false 1 20, .flush false, .pull true]
    s.files = [⟨1, 1, 11, 1⟩, ⟨1, 0, 20, 1⟩] ∧ s.lib.recents.map (·.gen) = [1] ∧
    saves s.d1 0 = [] ∧ saves s.d1 1 = [] ∧ saves s.d1 2 = [12] := by
  decide

/-! What the pull may write into a game's save, and what the flush may send. -/

theorem mem_putF {l : List FileG} {f i : FileG} (h : i ∈ putF l f) : i ∈ l ∨ i = f := by
  unfold putF at h
  rcases List.mem_append.1 h with h | h
  · exact Or.inl (List.mem_filter.1 h).1
  · exact Or.inr (List.mem_singleton.1 h)

theorem mem_filter_append_kept {l : List FileG} {p : FileG → Bool} {k : List FileG}
    (hk : ∀ x ∈ k, x.kind = 2) {i : FileG} (h : i ∈ l.filter p ++ k) (h1 : i.kind = 1) : i ∈ l := by
  rcases List.mem_append.1 h with h | h
  · exact (List.mem_filter.1 h).1
  · have := hk i h; omega

/-- A save of the conversion's output was in its input. -/
theorem convertG_save (dv : DevG) (g : Nat) (i : FileG) (hi : i ∈ (convertG dv g).store)
    (h1 : i.kind = 1) : i ∈ dv.store := by
  unfold convertG at hi
  simp only at hi
  apply mem_filter_append_kept _ hi h1
  intro x hx
  split at hx
  · simp at hx; subst hx; rfl
  · have := (List.mem_filter.1 hx).2
    simp [FileG.key] at this
    exact this.2

theorem foldl_convertG_save (L : List Nat) : ∀ (dv : DevG) (i : FileG),
    i ∈ (L.foldl convertG dv).store → i.kind = 1 → i ∈ dv.store := by
  induction L with
  | nil => intro dv i h _; exact h
  | cons g gs ih => intro dv i h h1; exact convertG_save dv g i (ih _ i h h1) h1

/-- The download pass writes a save only from a Drive file of this pass,
and, with generations, only one written for the library's generation of it. -/
theorem downG_save (L : LibG) (dv : DevG) (f : FileG) (i : FileG)
    (hi : i ∈ (downG true L dv f).store) (h1 : i.kind = 1) :
    i ∈ dv.store ∨ (i = { f with gen := 0 } ∧ f.gen ≥ genIn L.recents f.game) := by
  unfold downG at hi
  split at hi
  · exact Or.inl hi
  split at hi
  · exact Or.inl hi
  split at hi
  · exact Or.inl hi
  split at hi
  · simp only at hi
    rcases mem_putF hi with h | h
    · left; split at h <;> simpa using h
    · subst h; simp at h1
  · rename_i hold
    rcases mem_putF hi with h | h
    · exact Or.inl h
    · refine Or.inr ⟨h, ?_⟩
      subst h
      have hk : f.kind = 1 := by simpa using h1
      simp [hk] at hold
      omega

theorem foldl_downG_save (L : LibG) (files : List FileG) : ∀ (dv : DevG) (i : FileG),
    i ∈ (files.foldl (downG true L) dv).store → i.kind = 1 →
    i ∈ dv.store ∨ ∃ f ∈ files, i = { f with gen := 0 } ∧ f.gen ≥ genIn L.recents f.game := by
  induction files with
  | nil => intro dv i h _; exact Or.inl h
  | cons f fs ih =>
    intro dv i h h1
    rcases ih _ i h h1 with h | ⟨f', hf', he⟩
    · rcases downG_save L dv f i h h1 with h | h
      · exact Or.inl h
      · exact Or.inr ⟨f, List.mem_cons_self .., h⟩
    · exact Or.inr ⟨f', List.mem_cons_of_mem _ hf', he⟩

/-- **A pull writes into a game's save only a Drive file written for the
library's generation of that game** (the library it merges). Every save
after the pull was already here, or is such a file: a save written for an
older generation, the deleted game's, is never applied. -/
theorem pullG_applies_current_gen (dv : DevG) (lib : LibG) (files : List FileG) (i : FileG)
    (hi : i ∈ (pullG true dv lib files).1.store) (h1 : i.kind = 1) :
    i ∈ dv.store ∨ ∃ f ∈ files, i = { f with gen := 0 } ∧
      f.gen ≥ genIn (mergeG lib (localLibG dv)).recents f.game := by
  simp only [pullG] at hi
  rcases foldl_downG_save _ files _ i hi h1 with h | h
  · exact Or.inl (List.mem_filter.1 (foldl_convertG_save _ _ i h h1)).1
  · exact Or.inr h

theorem upG_save (dv : DevG) (L : LibG) (files : List FileG) (k : Nat × Nat) (i : FileG)
    (hi : i ∈ upG true dv L files k) :
    i ∈ files ∨ (i.gen = genIn dv.recent i.game ∧
      (i.kind = 1 → genIn L.recents i.game ≤ genIn dv.recent i.game)) := by
  unfold upG at hi
  split at hi
  · exact Or.inl hi
  split at hi
  · exact Or.inl hi
  rename_i hnot
  cases hit : findF dv.store k with
  | none => rw [hit] at hi; exact Or.inl hi
  | some it =>
  rw [hit] at hi
  have hkey : it.key = k := by
    have h' : dv.store.find? (fun j => j.key == k) = some it := hit
    simpa using List.find?_some h'
  have hg : it.game = k.1 := by rw [← hkey]; rfl
  have hkd : it.kind = k.2 := by rw [← hkey]; rfl
  have fresh : ∀ j, j = { it with gen := genIn dv.recent k.1 } →
      j.gen = genIn dv.recent j.game ∧
        (j.kind = 1 → genIn L.recents j.game ≤ genIn dv.recent j.game) := by
    intro j hj
    subst hj
    refine ⟨by simp [hg], fun hk1 => ?_⟩
    have : k.2 = 1 := by rw [← hkd]; exact hk1
    simp [this] at hnot
    simpa [hg] using hnot
  simp only [↓reduceIte] at hi
  cases hr : findF files k with
  | none =>
    rw [hr] at hi; dsimp only at hi
    rcases mem_putF hi with h | h
    · exact Or.inl h
    · exact Or.inr (fresh i h)
  | some r =>
    rw [hr] at hi; dsimp only at hi
    split at hi
    · rcases mem_putF hi with h | h
      · exact Or.inl h
      · exact Or.inr (fresh i h)
    · exact Or.inl hi

theorem foldl_upG_save (dv : DevG) (L : LibG) : ∀ (ks : List (Nat × Nat)) (files : List FileG) (i : FileG),
    i ∈ ks.foldl (upG true dv L) files →
    i ∈ files ∨ (i.gen = genIn dv.recent i.game ∧
      (i.kind = 1 → genIn L.recents i.game ≤ genIn dv.recent i.game)) := by
  intro ks
  induction ks with
  | nil => intro files i h; exact Or.inl h
  | cons k ks ih =>
    intro files i h
    rcases ih _ i h with h | h
    · exact upG_save dv L files k i h
    · exact Or.inr h

/-- **A flush sends a save only at the generation this device holds its game,
and only when the library has not moved past it**: every file on Drive after
the flush was there before, or is stamped with this device's generation of
its game, which for a save is no older than the merged library's. A device
that missed a delete and a reload elsewhere sends nothing of the deleted
game. -/
theorem flushG_uploads_current_gen (dv : DevG) (lib : LibG) (files : List FileG) (i : FileG)
    (hi : i ∈ (flushG true dv lib files).2.2) :
    i ∈ files ∨ (i.gen = genIn dv.recent i.game ∧
      (i.kind = 1 → genIn (mergeG lib (localLibG dv)).recents i.game ≤ genIn dv.recent i.game)) := by
  simp only [flushG] at hi
  rcases foldl_upG_save dv _ _ _ i hi with h | h
  · exact Or.inl (List.mem_filter.1 h).1
  · exact Or.inr h
end WebState.DriveLibrary

/-! ## Layer 4: the save a pull replaces (2bd23963, `Keep`)

`pullSyncInner`'s write of `save:<game>`, with the keep 2bd23963 put before
it: one game on this device, its save, its kept record (`oldsave:<game>`,
one per game: `storeKeptRecord` keeps the record whose `kept` stamp is
later), Drive's copies of both, Restore (`restoreKeptSave`), and the other
devices as an environment whose saves and kept records land on Drive at
any time. The header's last section says what is proved and found. -/

namespace WebState.DriveLibrary.Keep

/-- The code: before 2bd23963 (`noKeep`: no keep); 2bd23963 (`keepNow`:
`keepOldSave` stamped `kept: now`, asked whatever the game's state);
53a5d16c (`keepMax`: `keepReplacedSave`, stamped `max(now, cur.kept + 1)`
from its own read of the record, and nothing kept for a game loaded or
loading when the download ends). -/
inductive Code | noKeep | keepNow | keepMax
deriving DecidableEq, Repr

/-- `oldsave:<game>`: the kept save's bytes (`data`; 0 is null, a "restored"
record that offers nothing) and its `kept` stamp. -/
structure Rec where
  data : Nat
  kept : Nat
deriving DecidableEq, Repr

/-- What `keepOldSave` came back with: no keep asked (`none`), the record
stored (`stored`: `unsent` true), or refused by a record stamped no earlier
(`refused`: `storeKeptRecord` returned false). -/
inductive Res where
  | none | stored | refused
deriving DecidableEq, Repr

/-- The pull's iteration for `save:<game>`. -/
inductive Pc where
  | idle
  /-- past the loop's first checks (the game not loaded or loading, its ROM
  here, changed on Drive since seen): awaiting `ahead.take(f)`, Drive's `b` -/
  | dl (b : Nat)
  /-- awaiting `readSyncBytes(name)` -/
  | read (b : Nat)
  /-- `keepReplacedSave`: `now` taken (`n`), awaiting its `dbGet` of the
  kept record -/
  | cur (b mine n : Nat)
  /-- `storeKeptRecord(key, { data: mine, kept: st })` awaiting `dbGet(key)` -/
  | get (b mine st : Nat)
  /-- ...awaiting `dbPut(key, rec)` -/
  | put (b mine st : Nat)
  /-- `keepOldSave` resolved (or was not called): the write segment is next -/
  | write (b mine : Nat) (res : Res)
deriving DecidableEq, Repr

/-- `restoreKeptSave` past its reads (of the kept record and the save, and
`now`): awaiting its `dbPut` of the save (`save d cur st`: the kept save
`d` goes in, the save it read, `cur`, is kept stamped `st`), then, after
`deleteKeys`, its `dbPut` of the kept record (`kept cur st`). -/
inductive Rst where
  | none
  | save (d cur st : Nat)
  | kept (cur st : Nat)
deriving DecidableEq, Repr

structure St where
  /-- IndexedDB `save:<game>` (0: none) -/
  save : Nat
  /-- `syncState.sigs["save:<game>"]`, the bytes it stands for (0: none) -/
  sig : Nat
  /-- Drive's `save:<game>` (0: none) -/
  drive : Nat
  /-- IndexedDB `oldsave:<game>` -/
  kept : Option Rec
  /-- Drive's `oldsave:<game>` -/
  dkept : Option Rec
  /-- this device's `Date.now()` -/
  now : Nat
  /-- the next new save's bytes, made here or on another device -/
  fresh : Nat
  /-- `isRomLoaded(game) || loadingName === game` -/
  loaded : Bool
  pc : Pc
  /-- ghost: every save Drive's `save:<game>` has held -/
  synced : List Nat
  /-- ghost: since the pull read the save, something other than the pull
  wrote the save or the kept record (a Restore, or a play) -/
  touched : Bool
  /-- ghost: "has another device's save now. Restore yours" was shown -/
  toast : Bool
  /-- a Restore in flight -/
  rst : Rst
deriving DecidableEq, Repr

def init : St := ⟨0, 0, 0, none, none, 1, 1, false, .idle, [], false, false, .none⟩

inductive Ev where
  /-- the game boots here (`loadRom`), or lets go (`unloadGame`) -/
  | load | unload
  /-- the running game saves (`persistSave`, then `markUpload`) -/
  | play
  /-- this device's flush sends `save:<game>` (changed since it was synced) -/
  | flushSave
  /-- ...or `oldsave:<game>` -/
  | flushKept
  /-- another device's save of the game lands on Drive -/
  | remote
  /-- another device's kept record lands on Drive, stamped by its clock -/
  | remoteKept (d st : Nat)
  /-- a pull's iteration for `oldsave:<game>`: `writeSyncBytes` -> `storeKeptRecord` -/
  | pullKept
  /-- Restore in the game's menu (`restoreKeptSave`): its reads of the
  kept record and the save, `now` taken; then its `dbPut` of the save, and
  (after `deleteKeys`) its `dbPut` of the kept record -/
  | restore | restoreSave | restoreKept
  /-- the pull's iteration for `save:<game>`: its download started, taken
  (with 53a5d16c's check of the game), the save read, `keepReplacedSave`'s
  read of the record, `storeKeptRecord`'s two requests, the write segment -/
  | pullTake | pullTook | pullRead | pullCur | pullGet | pullPut | pullWrite
deriving DecidableEq, Repr

/-- `keepReplacedSave`'s stamp: `Math.max(now, (cur?.kept || 0) + 1)`. -/
def stampOver (k : Option Rec) (n : Nat) : Nat :=
  match k with
  | some c => max n (c.kept + 1)
  | none => n

def step (c : Code) (s : St) : Ev → St
  | .load => { s with loaded := true }
  | .unload => { s with loaded := false }
  | .play => if s.loaded then { s with save := s.fresh, fresh := s.fresh + 1, touched := true } else s
  -- runExclusive: not during a pull; sent only when changed (`sig !== sigs[name]`)
  | .flushSave =>
      if s.pc = .idle ∧ s.save ≠ 0 ∧ s.save ≠ s.sig then
        { s with drive := s.save, sig := s.save, synced := s.synced ++ [s.save] }
      else s
  | .flushKept =>
      match s.pc, s.kept with
      | .idle, some r => { s with dkept := some r }
      | _, _ => s
  | .remote => { s with drive := s.fresh, synced := s.synced ++ [s.fresh], fresh := s.fresh + 1 }
  | .remoteKept d st => { s with dkept := some ⟨d, st⟩ }
  -- storeKeptRecord: `if (cur && cur.kept >= rec.kept) return false`; only
  -- between the pull's iterations (one at a time, and not during a flush)
  | .pullKept =>
      match s.pc, s.dkept with
      | .idle, some r =>
          match s.kept with
          | some k => if k.kept ≥ r.kept then s else { s with kept := some r }
          | none => { s with kept := some r }
      | _, _ => s
  -- restoreKeptSave: the kept save becomes the save, the save is kept in its
  -- place stamped now (`kept: now`)
  | .restore =>
      match s.rst, s.kept with
      | .none, some r =>
          if r.data ≠ 0 then { s with rst := .save r.data s.save s.now, now := s.now + 1 }
          else s
      | _, _ => s
  | .restoreSave =>
      match s.rst with
      | .save d cur st => { s with save := d, touched := true, rst := .kept cur st }
      | _ => s
  | .restoreKept =>
      match s.rst with
      | .kept cur st => { s with kept := some ⟨cur, st⟩, touched := true, rst := .none }
      | _ => s
  | .pullTake =>
      if s.pc = .idle ∧ s.loaded = false ∧ s.drive ≠ 0 then { s with pc := .dl s.drive } else s
  -- 53a5d16c: `!isRomLoaded(p.game) && loadingName !== p.game` before the
  -- keep; with the game loaded the write segment's check, in the same
  -- segment, skips the write too
  | .pullTook =>
      match s.pc with
      | .dl b => if c = .keepMax ∧ s.loaded = true then { s with pc := .idle }
                 else { s with pc := .read b }
      | _ => s
  -- `mine && mySig !== sigs[name] && mySig !== sigOfBytes(bytes)`: kept aside
  | .pullRead =>
      match s.pc with
      | .read b =>
          if c ≠ .noKeep ∧ s.save ≠ 0 ∧ s.save ≠ s.sig ∧ s.save ≠ b then
            if c = .keepMax then { s with pc := .cur b s.save s.now, now := s.now + 1, touched := false }
            else { s with pc := .get b s.save s.now, now := s.now + 1, touched := false }
          else { s with pc := .write b s.save .none, touched := false }
      | _ => s
  | .pullCur =>
      match s.pc with
      | .cur b mine n => { s with pc := .get b mine (stampOver s.kept n) }
      | _ => s
  | .pullGet =>
      match s.pc with
      | .get b mine st =>
          match s.kept with
          | some k => if k.kept ≥ st then { s with pc := .write b mine .refused }
                      else { s with pc := .put b mine st }
          | none => { s with pc := .put b mine st }
      | _ => s
  | .pullPut =>
      match s.pc with
      | .put b mine st => { s with kept := some ⟨mine, st⟩, pc := .write b mine .stored }
      | _ => s
  -- the write segment: not for a game loaded or loading; written where it
  -- differs from what was last synced; the toast when the keep stored
  | .pullWrite =>
      match s.pc with
      | .write b _ res =>
          if s.loaded then { s with pc := .idle }
          else if b ≠ s.sig then
            { s with save := b, sig := b, pc := .idle, toast := s.toast || res == .stored }
          else { s with pc := .idle }
      | _ => s

def run (c : Code) (s : St) (es : List Ev) : St := es.foldl (step c) s

inductive Reachable : St → Prop
  | init : Reachable init
  | step {s : St} (e : Ev) : Reachable s → Reachable (step .keepMax s e)

/-! ### The invariant (53a5d16c) -/

/-- What holds while the pull's iteration is in flight. -/
def Win (s : St) : Prop :=
  match s.pc with
  | .idle => True
  | .dl b => b ∈ s.synced
  | .read b => b ∈ s.synced
  | .cur b mine _ => b ∈ s.synced ∧ (s.touched = false → s.save = mine)
  | .get b mine st => b ∈ s.synced ∧
      (s.touched = false → s.save = mine ∧ ∀ r, s.kept = some r → r.kept < st)
  | .put b mine _ => b ∈ s.synced ∧ (s.touched = false → s.save = mine)
  | .write b mine res => b ∈ s.synced ∧ (s.touched = false → s.save = mine) ∧
      match res with
      | .none => mine = 0 ∨ mine = s.sig ∨ mine = b
      | .stored => s.touched = false → s.kept.map Rec.data = some mine
      | .refused => s.touched = true

structure Inv (s : St) : Prop where
  sig : s.sig = 0 ∨ s.sig ∈ s.synced
  drive : s.drive = 0 ∨ s.drive ∈ s.synced
  win : Win s

theorem inv_init : Inv init := ⟨Or.inl rfl, Or.inl rfl, by simp [Win, init]⟩

theorem stampOver_gt (k : Option Rec) (n : Nat) (r : Rec) (h : k = some r) :
    r.kept < stampOver k n := by
  subst h; exact Nat.lt_of_lt_of_le (Nat.lt_succ_self _) (Nat.le_max_right _ _)

/-- Win only grows with `synced`, all else equal. -/
theorem win_frame {s s' : St} (h : Win s) (hp : s'.pc = s.pc) (hsv : s'.save = s.save)
    (hsg : s'.sig = s.sig) (hk : s'.kept = s.kept) (ht : s'.touched = s.touched)
    (hy : ∀ x ∈ s.synced, x ∈ s'.synced) : Win s' := by
  unfold Win at h ⊢
  rw [hp, hsv, hsg, hk, ht]
  revert h
  cases s.pc with
  | idle => intro _; trivial
  | dl b => exact hy b
  | read b => exact hy b
  | cur b mine n => intro ⟨a, c⟩; exact ⟨hy _ a, c⟩
  | get b mine st => intro ⟨a, c⟩; exact ⟨hy _ a, c⟩
  | put b mine st => intro ⟨a, c⟩; exact ⟨hy _ a, c⟩
  | write b mine res => intro ⟨a, b', c⟩; exact ⟨hy _ a, b', c⟩

/-- With the window touched, Win asks only what no writer of the save or
the kept record changes. -/
theorem win_touch {s s' : St} (h : Win s) (hp : s'.pc = s.pc) (hsg : s'.sig = s.sig)
    (ht : s'.touched = true) (hy : ∀ x ∈ s.synced, x ∈ s'.synced) : Win s' := by
  unfold Win at h ⊢
  rw [hp, hsg, ht]
  revert h
  cases s.pc with
  | idle => intro _; trivial
  | dl b => exact hy b
  | read b => exact hy b
  | cur b mine n => intro ⟨a, _⟩; exact ⟨hy _ a, by simp⟩
  | get b mine st => intro ⟨a, _⟩; exact ⟨hy _ a, by simp⟩
  | put b mine st => intro ⟨a, _⟩; exact ⟨hy _ a, by simp⟩
  | write b mine res =>
    intro ⟨a, _, c⟩
    refine ⟨hy _ a, by simp, ?_⟩
    cases res
    · exact c
    · simp
    · rfl

theorem inv_step (s : St) (e : Ev) (hI : Inv s) : Inv (step .keepMax s e) := by
  obtain ⟨i1, i2, i3⟩ := hI
  cases e with
  | load => exact ⟨i1, i2, win_frame i3 rfl rfl rfl rfl rfl (fun _ h => h)⟩
  | unload => exact ⟨i1, i2, win_frame i3 rfl rfl rfl rfl rfl (fun _ h => h)⟩
  | play =>
    simp only [step]; split
    · exact ⟨i1, i2, win_touch i3 rfl rfl rfl (fun _ h => h)⟩
    · exact ⟨i1, i2, i3⟩
  | flushSave =>
    simp only [step]; split
    · rename_i hc
      exact ⟨Or.inr (by simp), Or.inr (by simp), by simp [Win, hc.1]⟩
    · exact ⟨i1, i2, i3⟩
  | flushKept =>
    simp only [step]; split
    · exact ⟨i1, i2, win_frame i3 rfl rfl rfl rfl rfl (fun _ h => h)⟩
    · exact ⟨i1, i2, i3⟩
  | remote =>
    simp only [step]
    refine ⟨?_, Or.inr (by simp), win_frame i3 rfl rfl rfl rfl rfl (fun _ h => by simp [h])⟩
    rcases i1 with h | h
    · exact Or.inl h
    · exact Or.inr (by simp [h])
  | remoteKept d st => exact ⟨i1, i2, win_frame i3 rfl rfl rfl rfl rfl (fun _ h => h)⟩
  | pullKept =>
    simp only [step]; split
    · rename_i r hp hd
      have hw : ∀ k, Win { s with kept := k } := by intro k; simp [Win, hp]
      split
      · split
        · exact ⟨i1, i2, i3⟩
        · exact ⟨i1, i2, hw _⟩
      · exact ⟨i1, i2, hw _⟩
    · exact ⟨i1, i2, i3⟩
  | restore =>
    simp only [step]; split
    · split
      · exact ⟨i1, i2, win_frame i3 rfl rfl rfl rfl rfl (fun _ h => h)⟩
      · exact ⟨i1, i2, i3⟩
    · exact ⟨i1, i2, i3⟩
  | restoreSave =>
    simp only [step]; split
    · exact ⟨i1, i2, win_touch i3 rfl rfl rfl (fun _ h => h)⟩
    · exact ⟨i1, i2, i3⟩
  | restoreKept =>
    simp only [step]; split
    · exact ⟨i1, i2, win_touch i3 rfl rfl rfl (fun _ h => h)⟩
    · exact ⟨i1, i2, i3⟩
  | pullTake =>
    simp only [step]; split
    · rename_i hc
      refine ⟨i1, i2, ?_⟩
      simp only [Win]
      rcases i2 with h | h
      · exact absurd h hc.2.2
      · exact h
    · exact ⟨i1, i2, i3⟩
  | pullTook =>
    simp only [step]; split
    · rename_i b hp
      have hb : b ∈ s.synced := by simpa [Win, hp] using i3
      split
      · exact ⟨i1, i2, by simp [Win]⟩
      · exact ⟨i1, i2, by simp [Win, hb]⟩
    · exact ⟨i1, i2, i3⟩
  | pullRead =>
    simp only [step]; split
    · rename_i b hp
      have hb : b ∈ s.synced := by simpa [Win, hp] using i3
      split
      · simp only [ite_true]
        exact ⟨i1, i2, by simp [Win, hb]⟩
      · rename_i hc
        refine ⟨i1, i2, ?_⟩
        simp only [Win]
        refine ⟨hb, fun _ => by trivial, ?_⟩
        by_cases h0 : s.save = 0
        · exact Or.inl h0
        by_cases h1 : s.save = s.sig
        · exact Or.inr (Or.inl h1)
        by_cases h2 : s.save = b
        · exact Or.inr (Or.inr h2)
        · exact absurd ⟨by decide, h0, h1, h2⟩ hc
    · exact ⟨i1, i2, i3⟩
  | pullCur =>
    simp only [step]; split
    · rename_i b mine n hp
      have hw : b ∈ s.synced ∧ (s.touched = false → s.save = mine) := by
        simpa [Win, hp] using i3
      refine ⟨i1, i2, ?_⟩
      simp only [Win]
      exact ⟨hw.1, fun ht => ⟨hw.2 ht, fun r hr => stampOver_gt _ _ r hr⟩⟩
    · exact ⟨i1, i2, i3⟩
  | pullGet =>
    simp only [step]; split
    · rename_i b mine st hp
      have hw : b ∈ s.synced ∧
          (s.touched = false → s.save = mine ∧ ∀ r, s.kept = some r → r.kept < st) := by
        simpa [Win, hp] using i3
      obtain ⟨a1, a6⟩ := hw
      split
      · rename_i k hk
        split
        · rename_i hge
          refine ⟨i1, i2, ?_⟩
          simp only [Win]
          refine ⟨a1, fun ht => (a6 ht).1, ?_⟩
          cases ht : s.touched
          · exact absurd hge (Nat.not_le.2 ((a6 ht).2 k hk))
          · rfl
        · exact ⟨i1, i2, ⟨a1, fun ht => (a6 ht).1⟩⟩
      · exact ⟨i1, i2, ⟨a1, fun ht => (a6 ht).1⟩⟩
    · exact ⟨i1, i2, i3⟩
  | pullPut =>
    simp only [step]; split
    · rename_i b mine st hp
      have hw : b ∈ s.synced ∧ (s.touched = false → s.save = mine) := by
        simpa [Win, hp] using i3
      refine ⟨i1, i2, ?_⟩
      simp only [Win]; exact ⟨hw.1, hw.2, fun _ => rfl⟩
    · exact ⟨i1, i2, i3⟩
  | pullWrite =>
    simp only [step]; split
    · rename_i b mine res hp
      have hb : b ∈ s.synced := by
        have := i3; simp only [Win, hp] at this; exact this.1
      split
      · exact ⟨i1, i2, by simp [Win]⟩
      · split
        · exact ⟨Or.inr hb, i2, by simp [Win]⟩
        · exact ⟨i1, i2, by simp [Win]⟩
    · exact ⟨i1, i2, i3⟩

theorem reachable_inv {s : St} (h : Reachable s) : Inv s := by
  induction h with
  | init => exact inv_init
  | step e _ ih => exact inv_step _ e ih

/-! ### What the keep buys (53a5d16c) -/

/-- **A keep is refused only when something else wrote in the window**: a
Restore's record (stamped by Restore's own clock read) landing between
`keepReplacedSave`'s read and `storeKeptRecord`'s. A record from a clock
ahead no longer refuses it: the stamp is past whatever record was there,
and no other record lands while the pull's iteration runs (`pullKept` is
another iteration of the same pull, or another sync). -/
theorem refused_only_touched {s : St} (h : Reachable s) {b mine : Nat}
    (hc : s.pc = .write b mine .refused) : s.touched = true := by
  have hw := (reachable_inv h).win
  simp only [Win, hc] at hw
  exact hw.2.2

/-- **A save Drive never had is kept, unless something wrote meanwhile.**
When the pull's write segment runs over a save Drive never held (not
`synced`), with nothing but the pull writing the save or the kept record
since the pull read it (`touched = false`), the save is still the game's
after the write, or it is the kept record's. -/
theorem pull_write_keeps {s : St} (h : Reachable s) {b mine : Nat} {res : Res}
    (hc : s.pc = .write b mine res) (ht : s.touched = false) (hs0 : s.save ≠ 0)
    (hun : s.save ∉ s.synced) :
    (step .keepMax s .pullWrite).save = s.save ∨
      (step .keepMax s .pullWrite).kept.map Rec.data = some s.save := by
  have hI := reachable_inv h
  have hw := hI.win
  simp only [Win, hc] at hw
  obtain ⟨hb, hm, hres⟩ := hw
  have hsm := hm ht
  have hk : (step .keepMax s .pullWrite).kept = s.kept := by
    simp only [step, hc]; split
    · rfl
    · split <;> rfl
  rw [hk]
  cases res with
  | refused =>
    have h1 : s.touched = true := hres
    rw [ht] at h1; exact absurd h1 (by decide)
  | stored => right; rw [hsm]; exact hres ht
  | none =>
    exfalso
    rw [← hsm] at hres
    rcases hres with h0 | h1 | h2
    · exact hs0 h0
    · rcases hI.sig with hz | hz
      · exact hs0 (h1.trans hz)
      · exact hun (h1 ▸ hz)
    · exact hun (h2 ▸ hb)

/-- **Nothing is kept for a game loaded or loading when its download ends**
(53a5d16c): the iteration ends there, keeping and writing nothing. -/
theorem no_keep_when_loaded (s : St) (b : Nat) (hp : s.pc = .dl b) (hl : s.loaded = true) :
    step .keepMax s .pullTook = { s with pc := .idle } := by
  simp [step, hp, hl]

/-! ### Traces -/

/-- One device saves (1, never sent); another device's save (2) reaches
Drive; this device pulls. -/
def unsentPull : List Ev :=
  [.load, .play, .unload, .remote, .pullTake, .pullTook, .pullRead, .pullCur, .pullGet, .pullPut,
   .pullWrite]

/-- Before 2bd23963 the pull wrote Drive's save over it: the save was gone
(the never-synced case the DS finding hit; a GBA game's too). -/
theorem bug_unsent_save_replaced_v1 :
    let s := run .noKeep init unsentPull
    s.save = 2 ∧ s.kept = none ∧ 1 ∉ s.synced := by
  decide

/-- **Fixed (2bd23963)**: kept aside, with the toast. -/
theorem regress_unsent_save_replaced :
    let s := run .keepMax init unsentPull
    s.save = 2 ∧ s.kept = some ⟨1, 1⟩ ∧ s.toast = true ∧ 1 ∉ s.synced := by
  decide

/-- A save already on Drive is replaced with no copy kept. -/
theorem synced_save_not_kept :
    let s := run .keepMax init [.load, .play, .unload, .flushSave, .remote, .pullTake, .pullTook,
      .pullRead, .pullWrite]
    s.save = 2 ∧ s.kept = none ∧ s.toast = false := by
  decide

/-- **A second replacement drops the first.** After the first pull (save 1
kept, Drive's 2 written; the kept record also reaches Drive), the player
plays on from 2 (save 3) and another device's 4 reaches Drive before this
device's flush. The next pull keeps 3 in the game's one kept record,
stamped later, over 1; its flush sends that record over Drive's. Save 1,
never on Drive as a save, is nowhere. Open. -/
def secondReplace : List Ev :=
  unsentPull ++ [.flushKept, .load, .play, .unload, .remote,
    .pullTake, .pullTook, .pullRead, .pullCur, .pullGet, .pullPut, .pullWrite, .flushKept]

theorem bug_second_replace_drops_first :
    let s := run .keepMax init secondReplace
    s.save = 4 ∧ s.kept = some ⟨3, 2⟩ ∧ s.dkept = some ⟨3, 2⟩ ∧ 1 ∉ s.synced := by
  decide

/-- **A keep whose write is skipped dropped the first all the same**
(2bd23963). As `secondReplace`, but the game opens during the download of
4: the keep, which asked nothing of the game, put 3 over 1, then the write
segment, seeing the game loaded, left the save (3) alone. -/
def keepNoWrite : List Ev :=
  unsentPull ++ [.flushKept, .load, .play, .unload, .remote,
    .pullTake, .load, .pullTook, .pullRead, .pullCur, .pullGet, .pullPut, .pullWrite, .flushKept]

theorem bug_keep_without_write_drops_first_v1 :
    let s := run .keepNow init keepNoWrite
    s.save = 3 ∧ s.kept = some ⟨3, 2⟩ ∧ s.dkept = some ⟨3, 2⟩ ∧ 1 ∉ s.synced := by
  decide

/-- **Fixed (53a5d16c)**: the game loaded when the download ends, nothing is
kept; 1 stays kept, here and on Drive. -/
theorem regress_keep_without_write_drops_first :
    let s := run .keepMax init keepNoWrite
    s.save = 3 ∧ s.kept = some ⟨1, 1⟩ ∧ s.dkept = some ⟨1, 1⟩ := by
  decide

/-- **What is left of it: the game opened during the keep itself.** The
check is made once, as the download ends; the game opening during the
keep's IndexedDB requests (the save's read, the record's two reads, its
put) is seen only by the write segment, which then skips the write after
the keep has put 3 over 1. A window of four IndexedDB requests; not
reproduced. -/
def openDuringKeep : List Ev :=
  unsentPull ++ [.flushKept, .load, .play, .unload, .remote,
    .pullTake, .pullTook, .pullRead, .load, .pullCur, .pullGet, .pullPut, .pullWrite, .flushKept]

theorem bug_open_during_keep_drops_first :
    let s := run .keepMax init openDuringKeep
    s.save = 3 ∧ s.kept = some ⟨3, 2⟩ ∧ s.dkept = some ⟨3, 2⟩ ∧ 1 ∉ s.synced := by
  decide

/-- **A record stamped ahead refused the keep, and the write went on**
(2bd23963). Another device, its clock ahead of this one, restores the
game's kept save and stamps the record it leaves `kept: now` by its own
clock (100 here): "restored", nothing to offer (`data` 0). It comes down
here. This device's unsent save 1 then meets Drive's 2: `storeKeptRecord`
refused the keep (100 ≥ 1), and the write segment wrote 2 over 1 anyway,
with no toast. -/
def aheadTrace : List Ev :=
  [.remoteKept 0 100, .pullKept, .load, .play, .unload, .remote,
   .pullTake, .pullTook, .pullRead, .pullCur, .pullGet, .pullPut, .pullWrite]

theorem bug_keep_refused_still_writes_v1 :
    let s := run .keepNow init aheadTrace
    s.save = 2 ∧ s.kept = some ⟨0, 100⟩ ∧ s.toast = false ∧ 1 ∉ s.synced := by
  decide

/-- **Fixed (53a5d16c)**: stamped past the record there (101), 1 is kept. -/
theorem regress_keep_refused_still_writes :
    let s := run .keepMax init aheadTrace
    s.save = 2 ∧ s.kept = some ⟨1, 101⟩ ∧ s.toast = true := by
  decide

/-- **...and a Restore around the pull.** After a first replacement (1
kept), the player plays on (3) and another device's 4 reaches Drive. While
the pull downloads 4, Restore is tapped: 1 is the save again and 3 is kept
("Restore again to switch back"). The pull then reads 1, which Drive never
had, and keeps it, stamped later, over 3: 3 is nowhere. Open; reproduced
against web/index.js with the download held. -/
def restoreThenPull : List Ev :=
  unsentPull ++ [.load, .play, .unload, .remote, .pullTake, .restore, .restoreSave, .restoreKept,
    .pullTook, .pullRead, .pullCur, .pullGet, .pullPut, .pullWrite]

theorem bug_restore_then_pull_drops_switch_back :
    let s := run .keepMax init restoreThenPull
    s.save = 4 ∧ s.kept = some ⟨1, 3⟩ ∧ 3 ∉ s.synced := by
  decide

/-- **A Restore tapped as the pull reads the save is written over.** After
a first replacement (1 kept), the player plays on (3) and another device's
4 reaches Drive. Restore is tapped: it reads the kept record (1) and the
save (3); the pull reads the save (3) before Restore's put of 1 lands, and
keeps 3; Restore puts 1, then keeps 3 in its turn. The write segment, which
asks nothing of the save it read, writes 4 over the restored 1. Open. -/
def restoreRace : List Ev :=
  unsentPull ++ [.load, .play, .unload, .remote, .pullTake, .pullTook, .restore, .pullRead,
    .restoreSave, .pullCur, .pullGet, .pullPut, .restoreKept, .pullWrite]

theorem bug_restore_during_pull_lost :
    let s := run .keepMax init restoreRace
    s.save = 4 ∧ s.kept = some ⟨3, 2⟩ ∧ s.rst = .none ∧ 1 ∉ s.synced := by
  decide

end WebState.DriveLibrary.Keep
