# The web home screen

What the home screen shows in each state, what its buttons do, and the
records behind them. Code: `web/index.js` (search the section names below),
`web/styles.css`, tests in `web/tests/home-current.test.mjs`,
`home-brand.test.mjs`, `game-switch.test.mjs` and `home-signin.test.mjs`.

## Two rules

**A fresh visit opens on the brand**: the big logo and slogan, with the
whole library under it (the last game played is first in the grid, which
is sorted by play). Scrolling hands the brand to the bar.

**Once a game is played in this visit, it heads the page, paused or not**
(the *hero*, `#hero`; `playedThisVisit`). Every other game is in the grid
below it. The hero's game is shown once: its tile stands down from the
grid (`.is-current`) except while a search or filter is running, and a
library of only that game folds the grid away (`body.home-solo`). Closing
a game changes the hero in place; nothing in the grid moves. The next
fresh visit opens on the brand again.

## The states

| Library | A fresh visit | A game played this visit, now paused (Menu › Library) | … then closed |
|---|---|---|---|
| empty | Logo, slogan, the drop box with **Add games**, and *Already playing on another device?* with Google's button | — | — |
| one game | Logo, slogan, the game's tile | The hero alone, paused, with the library head's **Add games** button under it | The hero alone, Last played |
| a few | Logo, slogan, the games | The hero, then the other games | the same, Last played |
| more than 8 | Logo, slogan, then search, chips and sort above the grid | The hero, then search, chips and sort above the grid | the same, Last played |

Search and filters appear only above 8 games (`LIB_BAR_MIN = 9`); a running
filter keeps them so it can always be cleared.

By size (`styles.css`; the brand's part is `brandProgress` in `index.js`):

| Window | What changes |
|---|---|
| under 360 px wide | Over a library the brand is one line (the mark at its bar size beside the name, no slogan). Tiles stay two across. |
| under 560 px wide | The hero is a column: the picture across the top, the words and buttons under it. |
| from 560 px | The hero is a row, the picture beside the words (three tiles across from 640). From 760 a hero that is the whole library is a centred block, a size up. |
| under 500 px tall (a phone held sideways) | A library's page has no big brand: the bar's copy is up from the start, the library head follows the bar, and tiles are four across (from 640 px wide). The empty state keeps its brand. |
| from 1440 px wide | The page starts 56 px under the bar whatever the library's size, instead of centred in the screen. A hero that is the whole library stays centred, and so does the empty state. |

## The hero's buttons

`data-mode` on `#hero` is `paused` or `closed`.

| Mode | Buttons | Resume does | The second button does |
|---|---|---|---|
| paused | **Resume** · Close · ⋯ | Goes back to the game still in memory | Close: flushes the save, keeps the session, turns the hero to closed |
| closed, with a session | **Resume** · Play · ⋯ | Boots the game and puts the session back in during the boot | Play: boots from the in-game save |
| closed, no session | **Play** · ⋯ | Boots from the in-game save | — |

A **session** is the `stateauto:<game>` snapshot, taken when the game is
left (Menu › Library, a switch, a close, the tab hidden or closed) and only when
it has moved since the last one (`sessionMoved`). It counts only while the
stored save is the one it was taken with (`saveSig`, `resumeSessionFor`): a
game that has saved since boots from that save, so a snapshot can never
roll a save back. The page reloaded, the hero is closed.

A game switch or close waits for an in-flight session write. On failure,
the latest snapshot becomes eligible for retry even without another frame.
If the retry also fails, the game stays in memory and a message explains
why. Only a committed session can publish its preview or queue an upload.

While the game runs, the session is also taken every minute of play
(`CHECKPOINT_PLAY_MS`, a **checkpoint**), so a browser that crashes or is
killed with the game on screen - no hide, no close, nothing to take it on -
resumes about a minute back rather than wherever the game was last left.
See *A game that keeps stopping* below.

## A game that keeps stopping

**Checkpoints.** Every minute of play (`maybeCheckpoint`, from the end of a
tick that has room: under `CKPT_SLACK_MS` spent, or `CKPT_WAIT_MS` overdue)
the session is taken again and a copy kept as an earlier moment. The
frame's thread only copies out the plain state image
(`wasm_state_plain_size`), the screen and the battery file, ~1 ms (~4 ms at
4x CPU throttling); `ckptworker.js` deflates the state into the stored
format (`pack_state`'s: header flagged, body zlib, via `CompressionStream`),
signs the battery and encodes the picture. Packing on the page cost
2.3 ms / 9.9 ms in game (FireRed), a dropped frame on a phone. Without a
worker (iOS 15) the page does it all, as before. A result that lands after
a newer snapshot (Menu › Library, a switch) or a delete of the session is
dropped (`sessionSnapTs`, `sessionEpoch`). Drive gets a checkpoint's session
at most every `SESSION_UPLOAD_MS` (5 min); leaving the game sends the newest
at once (`sessionUnsent`).

A checkpoint retries a transient battery write failure once. The transaction
that publishes it for Resume checks the stored battery signature. If the
two differ, the last session stays in place and the checkpoint is kept as an
earlier moment only. A later save never rolls back to the battery that
was sent to the compression worker.

Checkpoints are kept on this device only (`ckpts:<game>` index,
`ckpt<slot>:<game>` records, nine slots), spread over *play* time, which the
index carries (`play`), so a week away does not lump them into one bucket:
the newest, and the oldest within each of 3 min, 10 min, 30 min, 2 h, 8 h
and beyond behind it (`keepCheckpoints`). Older than 30 days, one goes.
They go with a reset, a delete and Remove from This Device; a rename moves
them. Other games' checkpoints are freed before any ROM when storage runs
out (`dbPutRoomy`).

**Crashes.** While its game runs in view a page records itself in the
`playing` IndexedDB record, and takes itself out when the game pauses, the
page is hidden or closed, or the game is left (`markPlaying`,
`clearPlaying`). A mark found at boot whose page holds no Web Lock
(`dingbat-page:<page>`) is a run that ended without any of those - a crash
(`noteCrashedRuns`) - and counts in `crashes` (per game: `{ streak, since }`;
`seen` keeps a mark from counting twice). IndexedDB, because Chrome writes
localStorage to disk seconds late: a SIGKILL soon after a relaunch lost the
count and brought back the mark it had counted. A core trap keeps its mark.
With a game open it also stops the game where it is - nothing more is run
or stored from that core, as after a crash of the whole browser - and a
card, *“Game” stopped* (*The emulator hit a bug.*, **Reload**), brings a
fresh core (`coreFault`). The trap, its stack and the core's last stderr
lines (a Rust panic's `panicked at file:line`) go in the log, and, kept in
`dingbat_fault:<page>`, into the next boot's.
A run counts toward the row only while it is short: once it has played
`CLEAN_RUN_MS` (1 min, `long` in its mark) a crash starts a new row at one,
and a normal end clears the count.

A quitting browser runs the close handlers but lands none of their
IndexedDB writes (Chrome; WebKit lands the first small one), measured with
Playwright closes: so the end of a run is also written to localStorage
synchronously (`dingbat_clean:<page>`; a mark with it is no crash), and the
close handlers leave the session, with a battery not yet stored, in
`dingbat_lastgasp`, which the next boot takes in when it is newer than the
stored session (`takeLastGasp`; `lastgasp` in IndexedDB is the newest taken
in, so one that comes back is not taken twice). Chrome closed mid-game then
resumes exactly; WebKit, whose localStorage writes there do not land
either, resumes at the last checkpoint. The close handlers clear the mark
first, then store the battery and the session.

The battery is stored once its file has stopped changing for
`SAVE_SETTLE_MS` (0.5 s; `FS.stat` mtime), not only at the 5 s autosave: a
crash 1.5 s after an in-game save kept it (it was lost before).

Checkpoint and session pictures are Blobs, which WebKit's private browsing
will not store: there they are skipped and the moment is kept without one.

After a crash, the checkpoints taken before it are frozen until the count
clears: what later runs take shares two places (`CKPT_CRASH_ROOM`), so a
checkpoint that crashes the game can be reopened any number of times and
the moments before it are still there.

**What the player sees.** After one crash, the next tap resumes the newest
checkpoint. After two in a row (`CRASH_ASK_STREAK`), `crashGate` opens
*“Game” stopped unexpectedly* instead: its moments, **Start from in-game
save** and **Resume**. The game's menu opens the same sheet as **Save
Center**, with the old save (`oldsave:`), **Export…** and **Restore from
ZIP…** below the moments.

A moment from before the last in-game save says so, and takes that save back
with it. Resume reads the moment, the battery and the old save again in one
transaction (`prepareMoment`): changed since the sheet was drawn, nothing
happens and the sheet opens afresh. The battery it replaces is kept for
**Restore Old Save** first; a launch that then fails puts the previous old
save back (`finishMoment`).

**Leaving a game that will not store.** Closing or switching stores the
session first, freeing other games' checkpoints for it but never a ROM
(`putSession`). If it still fails, *Leave without saving your place?* asks
(`flushOutgoingSession`): the player can always leave.

**Export and restore.** An export of more than one file is a ZIP whose
`info.json` gives, for each file of the game's progress, what kind of record
it is, its times and its battery's signature, and the ROM's size and SHA-256
(`exportPackage`). Adding that ZIP, or **Restore from ZIP…**, puts the
progress back (`restoreExport`): into the library's game with those ROM
bytes, whatever it is called; else with the ROM in the ZIP; else with the
file the player picks, zipped or not. A game with progress of its own asks
first: replace it, or keep both. Replacing takes over the kinds the export
has, in one transaction, and keeps the battery it replaces. Exports from
before the digest was added only bring their ROM and box art. The iOS app
writes and reads the same file (`ExportCore.swift`, `Restore.swift`).

A restore leaves a `restore:<game>` marker until a sync has uploaded it, so
progress Drive already has under that name, and this device has not seen, is
not replaced: the restored game moves to the next free name
(`settleRomClashes`), never one that was deleted or renamed away. Files Drive
holds as this device last wrote them are the restored game's own, left by an
upload that failed half-way. If it cannot move yet, only that game waits. The
rules for any game added here that the account has too
([below](#a-game-added-here-that-the-account-has-too)) hold for it as well.

The kicker over the name says where the game stands:

| Hero | Kicker |
|---|---|
| paused, signed out | Paused |
| paused, signed in | Paused · Syncing… → Paused · Synced (Not synced yet when Drive cannot be reached) |
| closed | Last played |
| closed, its session left on another device | On your iPhone · 5m ago (*your other Mac* when both are Macs) |

It is one line; a long one is cut short, never wrapped.

## Picking a game up on another device

The session is a Drive file (`stateauto:<game>`, its picture inside it:
`sessionBundle`), so it is the hand-off. **Menu › Library** stores the session
of that moment and the save it was taken with at once, not at the next 5 s
autosave, and queues both; the kicker says *Synced* once they are up. On
the other device a pull brings them down, and its hero (or tile) resumes at
that moment. *Sync now* stores the loaded game's save and session before it
sends anything.

A game left paused on a device while another played on is a stale copy.
When a pull finds another device's newer save or session for the game in
memory (`handoffNews`):

- **On the home screen, everything of it already sent** (`heldGameIsSent`:
  no move since its session, its save stored and sent): the copy in memory
  is let go, nothing of it written (`takeHandoff`), and the newer files
  land. The hero turns closed, shows the other device's picture, says
  where it was, and Resume goes there. A toast: *“Game” was played on your
  iPhone since — Resume picks up there.*
- **Being played, or with work here not yet sent:** nothing is yanked. A
  toast offers *Switch* (*“Game” was played on your iPhone since you opened
  it here*), once per newer copy. Switch drops the copy here and lands the
  bytes the pull already downloaded (`handoffStash`), then sends them up
  again so they are Drive's copy too.

A session another device wrote since this one last saw Drive's copy is not
written over unseen: the flush holds it back and the pull after it decides.
Once the offer has been made the other session counts as seen, so a player
who keeps the copy here sends theirs, the later moment, at the next flush.
Saves keep the older rule: the last device to send one wins, bar the first
one from a device that has never had Drive's (below).

### A game added here that the account has too

Until this device has sent or fetched some of it, a game added here from its
file is not taken for the one Drive holds under its name:

- **Its save** does not go over the account's: it stays queued for the pull,
  which lands Drive's and keeps this one to restore, or, with the game in
  memory, offers *Switch* (`uploadOne`; the kicker says *Not synced yet*).
- **Renamed**, it goes up under its new name, and Drive's keeps its own name
  and files (`renameGame`'s `ours`).
- **Another ROM** of the same name moves to the first free numbered name
  (`settleRomClashes`), never one that was deleted or renamed away. Until it
  can move, its queued deletes wait with its uploads.

## Opening a game from a tile

Settings → Controls → *Opening a game from the library* (`library-open`):

- **Resume** (default): as the hero's Resume, where a session still counts.
- **From save**: boots from the in-game save, then offers the session in a
  toast (*Last session saved … Resume*).

Either way, the top bar's reset, or closing the game and choosing Play,
boots from the save. A file dropped on the page always boots from the save
and offers the session.

Several files picked or dropped at once (`addGameFiles`) all go into the
library and none is opened. A save named as a game of the same batch goes
in as that game's, if the game has none. No question is asked on the way: a
file whose name is another game's, or that fails the file check, waits in
the list of what stayed out (*N files not added*, each with its reason),
behind a **Review** button that asks the usual question. A save that was
waiting for that game goes in with it.

### A game that is only on Drive

Its tile is dashed, its picture and name dimmed, with ↓ in the corner. The
dimming is on the picture and the name, not the tile, and the hover that
lifts it is mouse-only: on touch the hover stuck after the tap and the tile
looked ready while it was still coming down. While it comes down
(`fetchTileGame`, painted by `paintTileLoad`), the tile says so over the
picture:

| | Over the picture | Bar | Corner |
|---|---|---|---|
| Tapped, not signed in | *Signing in…* / Google Drive | — | spinner |
| Tapped | *Opening…* / 3.1 of 8.0 MB, accent ring | bytes | spinner |
| Downloaded, player coming | *Starting…* | full | spinner |
| ↓ or the menu's Download | *Downloading…* / bytes, no ring | bytes | spinner |
| ↓ finished | nothing; a check for 2 s | — | ✓ |
| Failed | *Couldn't download* / Tap to try again, until the next tap | red | ↓ |

The total is the Drive listing's sizes of the files it fetches, so the bytes
are real from the first one. A tap elsewhere while one is opening is the
later tap and wins (`loadGen`): the first tile turns back into *Downloading…*
and gets its check instead of opening. A tap on the picture during a ↓
download joins it and opens it when it lands; nothing is fetched twice.
The hero's game has its tile stood down, so when the hero shows a
Drive-only game its button says it instead: *Signing in…*, *Checking Drive…*, *Opening… 38%*,
*Starting…*, *Try again*.

## Pictures

- `frame:<game>` is the library's picture: the last screen stored (a slow
  tick while running, every pause, close and switch). Mirrored on Drive, so
  it may be another device's. A screen of one colour (a boot's white, a
  fade) is never stored: the picture already there, or the cartridge, stays,
  and Add pictures runs on to the next real screen or leaves the cartridge.
- `sessionpic:<game>` = `{ ts, blob }` is the session's own picture, written
  after the snapshot and stamped with its `ts`. It counts only while its
  `ts` is the snapshot's. In the session group of `perGameKeys`, so it
  moves and goes with the snapshot, and it reaches Drive inside the
  session's file rather than as one of its own.

The closed hero shows the session's picture where there is one, else the
library's, else the box art, else the game's cartridge (`buildCart`, two
initials from the tidied title, `cartLabelFor`).

## Flights

Going home, the screen shrinks into the hero's frame while the page rises
in under it. Opening a game, the picture flies from the hero or the tile
onto the screen, and the game is held (`body.home-flying`, `paused`) until
it lands. A picture lands intact only when it is the frame the game will
show: the paused game, or a session going back in whose picture is known
(a tile's picture turns into the session's on the way). Otherwise it goes
dark on the way and the screen powers on from black. Touch controls slide
up as the game opens. Nothing animates under reduced motion.

Web Animations here never fill forwards: every element made for a flight
is removed when it lands, and every animation is tagged (`home-flight`,
`hero-swap`). A CSS entrance animation is never switched off with `none`
and back: putting the name back restarts it (the arrival sets
`#home-inner`'s duration to 0 instead).

## Motion

Everything else that moves uses one scale: `--t-press` 90 ms, `--t-quick`
140, `--t-base` 220, `--t-move` 300 (`styles.css` `:root`; `MOTION` in
`index.js` holds the same numbers for timers and Web Animations), arriving
on `--ease-out` and leaving on `--ease-in`, one step faster than it came.
The flights, the home arrival and the loops keep their own timings.

A menu, popover or dialog closes by `hidden` or a dropped `.open`, at once:
that is the state the script and the tests read. Its exit is CSS only (a
transition that includes `display`), so the box is painted, taking no taps,
for the exit and nothing has to wait for it. Entrances are named on the
element's base rule, not its open state, so opening again mid-exit turns
the exit round instead of starting over.

The library's changes are played the same way round (`lib-move`): the grid
is already as it will be, and tiles slide from where they were. A tile that
left is `hidden` and out of the flow while it fades; one whose game is gone
fades as a copy outside the grid, removed when it ends.

## The first picture

The library is read from IndexedDB a few frames after the page first
paints. So that a returning player does not see the empty state's drop box
under the brand first, the page keeps a hint in localStorage
(`dingbat_library`: `games` or `empty`, written on every library render).
Where it says `games`, a script in `index.html`'s head adds
`html.home-pending`: the brand paints at once, and what goes under it is
hidden until the first render has its tiles' pictures (at most 400 ms
more), then fades in. No hint, or `empty`, and nothing waits. `libraryEmpty` is `null` until the
first read, so nothing before it (the boot sync refresh) decides either way.

While it waits the page is already the library's, not the empty state's:

- A script at the top of `<body>` adds `body.lib-has-games` (which shows
  the account slot in the bar) instead of leaving it to `index.js`. That
  file is most of a megabyte, and the bar's buttons used to shift over
  when it ran.
- The slot is in the markup unhidden, with the signed-out outline. The
  hint in "The first sync" below draws the signed-in account over it.
- `#home-inner` keeps the height it had at the last first picture
  (`dingbat_home_h`: `{ w, px }`, noted by `revealHome` and used only at
  the same width, since the columns follow the width). The height is capped
  at the screen's height, which looks the same with the brand at the top.
  Without it, the brand started out centred alone and was pushed up when
  the tiles came in.

The reads before that first render come out of IndexedDB in one
transaction (`prefetchBootReads`, `BOOT_READ_KEYS`) rather than two dozen
transactions one after another. Each read is a round trip to the browser's
storage process. `dbGet` hands each prefetched value out once, and a write
to a key drops it. `web/tests/boot-reads.test.mjs` fails when a setting
`initStorage` reads is missing from the list.

## The first sync

The account slot says how the boot's Drive pull stands from the first
frame, not the tick over a library Drive has not been asked about yet. A
second hint, `dingbat_drive` (`{ i, exp, rt }`: the account's initial, the
saved token's expiry, and whether a refresh token can renew it through the
broker), is written whenever the sync state is saved. A script right after
`#account-slot` in `index.html` draws the signed-in slot from it before
`index.js` runs, with the ring turning when this boot will reach Drive
without a tap (a token still good, or a refresh token) and the browser is
not offline (`driveBootSyncs`). The slot keeps that drawing until
`initStorage` has read this boot's own state; `resumeDriveOnBoot` then sets
`syncing` in the same tick, and the boot pull, no longer silent, ends it
with the tick or offline. A boot that needs a tap for its token shows no
ring. Nothing leaves the ring turning for good: tokeninfo gives up after
8 s (taken as offline; the token is kept), and a Drive read whose answer
has not begun in 20 s fails the pull to offline (uploads have no such
deadline: their answer comes after the whole body). Under reduced motion
the ring turns slowly, as the other sync spinners do. The iOS app starts
`DriveSync.status` at `syncing` in the same cases and ends it the same
way. `web/tests/boot-sync-status.test.mjs` runs `index.html`'s script on
the hint the app wrote and holds it to `driveBootSyncs`.

A game tapped while that pull is out (`holdForBootPull`) waits for the
pull's listing, its tile saying "Checking Drive…". If Drive holds a newer
save or session of it than this device last saw, it waits on for the pull
to bring them, so the game opens on the other device's moment rather than
on the older copy here with a Switch offered over play. Six seconds at
most; then it opens as it is and the hand-off covers the rest. A later tap
elsewhere takes the open from it. The iOS app does the same
(`DriveSync.holdForBootPull`, from `AppModel.tapGame`; the tile and the
hero's button say "Checking Drive…"). `web/e2e/boot-sync.e2e.mjs` plays
this out in two browsers on one fake Drive, the second booting with Google
held back; `ios/e2e/boot-hold.mjs` does it with the app as the second
device.

The update check (`checkForUpdate`) also runs at every boot, beside the
pull: the Update button can show before the new service worker has
downloaded the build. A boot that was offline asks again when the network
comes back. Only the check on a tab coming back into view keeps the daily
cap.

## Account

The bar's account slot (`#account-slot`, home screen only, not in the empty
state). Signed out: a dim outline of a person; it opens a menu holding
Google's own button (`google-signin-dark.svg` / `-light.svg`, from Google's
sign-in assets, unaltered). Signed in: the email's initial with a sync
badge (a tick, a turning ring, an accent mark); its menu has the sync status,
Sync now, Sign out, and Sign out everywhere (two taps; it signs every
device out).
