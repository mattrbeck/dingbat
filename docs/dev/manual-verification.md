# Manual verification list

Things that shipped with unit-test coverage but still need a hands-on check
the harnesses cannot provide (live Google account, deployed https build,
real devices). Delete an item once it has been seen working; add one
whenever something lands that needs the same treatment.

## "Clip that!" — range-based clip export

Gated: replay determinism (`rust/crates/dingbat-tests/src/bin/clip_replay_test.rs`), range arithmetic
and the strip drag (`web/tests/clip-range.test.mjs`), the MP4 writer
(`web/tests/clipmux.test.mjs`). Measured headless (Chromium + WebKit,
2026-10-05): a 10 s clip encodes in ~2.7 s, audio sample-aligned to the
picture after the AAC priming edit list, and bit-for-bit the game's own
samples up to the codec. Not gated: real devices.

- [ ] **The file is the range.** Pick a range around a level transition;
      the .mp4 starts on the in marker's frame and ends on the out marker's,
      no leading live frames, no tail to "now".
- [ ] **Nothing plays while it records**: no picture, no sound, just the
      "Recording clip" panel counting to 100 %; Cancel gives the game back
      where it was; a full minute exports.
- [ ] **The .mp4 plays** in QuickTime / Photos (iPhone), with sound, in sync.
- [ ] **Phone (LAN https).** Each bound follows the finger; a bound held at
      the strip's end scrolls the film; no momentum after lift; portrait,
      landscape, rotate with the picker open.
- [ ] **Rewind off**: the picker still shows a full strip.
- [ ] **iOS memory**: several minutes with the 6 MB clip cap, no reload or
      JIT demotion; oldest frame still ~a minute back on a GB game.
- [ ] **Rewind scrubber** (shared film-strip component, the scrolling kind):
      drag, tap, two-stage confirm, save-loss warning.

## Input display overlay

Settings → Controls → "Show inputs on screen" (`I` key);
`web/tests/input-display.test.mjs`.

- [ ] **iPhone LAN test.** With touch controls up the overlay is absent — no
      reserved space, touch buttons unchanged. Pair a Bluetooth controller:
      overlay bottom-left inside the safe area.
- [ ] **OBS capture** shows the overlay; the app's own Record Clip does not
      (canvas.captureStream — deliberate).
- [ ] **Legible at stream size**; **device themes** (`--pad-*` /
      `--btn-ab-*` / `--pill-*` tokens) spot-checked on two loud ones.
- [ ] **L/R present for .gba, gone for GB/GBC** with no gap.

## Library tiles and their menu

Gated: which items appear per game state and why each is blocked
(`web/tests/tile-menu.test.mjs`), the grid and its filters
(`web/tests/library-filter.test.mjs`). Not gated: touch, and anything that
needs a second real device.

- [ ] **The long press** on a phone: about half a second opens the sheet,
      the finger lifting afterwards does not launch the game, and a press
      that turns into a scroll opens nothing. iOS shows no text callout or
      selection under the finger.
- [ ] **Right-click** on desktop opens the menu at the pointer and the
      browser's own menu never appears. Near the bottom edge the popover
      flips above the glyph rather than off-screen.
- [ ] **The size is real.** A tile's menu shows the cartridge size, and it
      is right for a 4 MB and a 32 MB game. A game that has never been on
      this device shows no size until it is downloaded.
- [ ] **Remove closes the game.** With a game paused, Remove asks "Remove from
      this device?" over "Closes the game; Drive keeps a copy", closes it,
      frees the space, and the save survives the close.
- [ ] **An online link holds everything.** Mid-session, every item is
      greyed with "Exit the online session first" — no item accepts a
      confirming tap and then refuses.
- [ ] **Add pictures** appears above the library only while a game lacks
      one, and is gone once the run finishes.
- [ ] **An empty library** shows the hero alone: Load a game beside Sign
      in, and no library section at all. The first game loaded brings the
      section in and takes Sign in away.
- [ ] **A small library does not strand its head.** With one, two and three
      games on a wide desktop window, the head, the search bar and the tiles
      are one centred block, not a rule across the screen with a tile in the
      corner. With two games and every filter chip showing, the chips take
      their own row rather than scrolling sideways.
- [ ] **A search does not move the bar.** Typing into the search field with
      a dozen games leaves the field and the chips exactly where they were,
      whatever the result count.
- [ ] **A game past the byte budget keeps everything but its file.** The
      budget is half of what the browser says this origin may hold, and the
      library head only shows a figure once the device is nearly full, so
      read the allowance from the console (`navigator.storage.estimate()`)
      and halve it, then load GBA games past it. The oldest
      tile is still there, still showing its picture, dashed like a
      Drive-only tile, and its menu offers Find the File… rather than
      Download to This Device. Twenty small GB games evict nothing at all.
- [ ] **The allowance is not the same everywhere.** Check
      `navigator.storage.estimate()` on the phone, on the desktop and in a
      private window: the three differ, and the budget moves with them. A
      device reporting no figure at all falls back to 2 GB.
- [ ] **The storage line climbs in three steps.** With room to spare the
      library head shows no figure at all, only Sign in / Sync / Add
      pictures. Past 80% the figure appears in the head's own grey; past 90%
      the same words turn red; past 95% the figures give way to the reason,
      which must say that saves are kept. Freeing space
      walks back down. On a phone the 95% line takes two rows and pushes the
      links below it — check that reads as deliberate rather than broken.
- [ ] **A full device gives up files, not saves.** Hardest to stage and the
      most worth staging: fill the origin's storage (Safari's allowance is
      the easiest to reach, and a private window's is smaller again), then
      import one more game. A toast says how many games gave up their files,
      those tiles go dashed, every save is still there, and the imported
      game plays. With nothing left to give, the import says there is no
      room and adds no tile — it does not leave one offering to find a file
      you are holding.
- [ ] **Finding the file again reunites it with its save.** Tap that tile,
      pick the same ROM from disk, and the game launches with its save
      intact. Picking a file of a different size asks first; picking one
      with the wrong extension is refused.

## Phone and tablet layouts (web)

Measured in headless Chromium at each size, with a touch viewport standing
in for the phone. Not gated by a test in the repo, and never seen on a real
phone's Safari, where the safe areas, the toolbar and the keyboard are.

- [ ] **The game menu upright** on a phone is a sheet over the touch
      controls: handle, the four quick buttons with their captions, the
      rows two across, the volume row. The picture stays in view above it,
      and the d-pad and buttons have not moved when it closes. A tap on the
      dimmed controls or on the picture closes it and presses nothing in the
      game. Capture opens its three items under both columns: the sheet
      grows over a beat rather than jumping, and folds the same way. A DS
      game's sheet has no Link Cable and no hole where it was.
- [ ] **The game menu held sideways** drops from the bar with the rows two
      across, and with Capture open it scrolls its items into view rather
      than running off the bottom.
- [ ] **Settings held sideways** on a phone 760 px or wider on its side
      (a narrower one keeps the phone's page): edge to edge, the list down
      the left, the pane's name and the close on a line over the pane, and
      the pane scrolling on its own. The list stays clear of the notch.
- [ ] **Save States held sideways**: five slots across, Delete, Load and
      Save beside the close in the title's row, nothing off the bottom.
      Upright, a slot's date is under its name; on a narrow phone the date
      and the time take a line each and neither is cut.
- [ ] **Home on a 320 px phone** (a first iPhone SE): the brand is one line
      and the tiles two across. While games arrive over a link the bat
      flaps in that line, over the mark.
- [ ] **Home held sideways**: the brand is in the bar from the start, the
      library head is right under the bar, tiles four across. Turning the
      phone upright brings the big brand back.
- [ ] **A paused game on a small tablet** (744 px, an iPad mini upright):
      the picture beside the title and the three buttons, the library three
      across under it. A download running on the hero ("Downloading… 53%")
      still leaves its buttons on the screen.
- [ ] **A tile's menu on a small tablet** is a sheet 480 px wide, centred,
      not a row the width of the screen.
- [ ] **Small buttons take a thumb.** A dialog's buttons, a toast's Undo and
      a tile's ⋯ are 36 px drawn and take a tap a little outside the
      drawing. The bar's five playback segments are 36 px wide on a 375 px
      phone and narrow again when the fps readout is showing; each takes a
      tap from 4 px above the bar's drawing to 4 px below it (44 px), and a
      lit one at either end keeps the bar's rounded corner.
- [ ] **A DS game's bar on a 375 px phone** ends with Fullscreen wholly on
      the screen. On a 320 px phone it does too: Swap is not in the bar
      there, and Screens still has Swap screens.

## Drive sync: away from the account

Gated: what is queued and how conflicts settle
(`web/tests/offline-queue.test.mjs`, `web/tests/sync-conflicts.test.mjs`),
against a fake Drive. Not gated: a live account, two real devices, and
real clock skew between them.

- [ ] **Signed out, then back in.** Delete a game while signed out; sign
      back in; it goes from Drive and from the other device.
- [ ] **Offline, then back on.** Same again with the network off rather
      than signed out; nothing is lost while the flush keeps failing.
- [ ] **A play beats an older delete.** Delete on A while signed out, play
      the game on B, then sign A back in: the game survives whole — its ROM
      is still downloadable on a third device, not just listed — and A gets
      its tile back.
- [ ] **A play does not beat a rename.** Rename on A while signed out, play
      under the old name on B, then sign A back in: both ends take the new
      name, and B migrates on its next sync rather than pushing the old
      name back for good. Expect it to settle after at most one extra sync.
- [ ] **A fresh import keeps the freed name.** Rename A→B on one device,
      import a different game as A on the other: both exist, and the new A
      is never renamed to B.
- [ ] **Reset reaches Drive.** Wipe a save while signed out; sign back in;
      the other device's copy is wiped too and does not come back.
- [ ] **A newer save beats an older reset.** Reset on A while signed out,
      play on B, then sign A back in: B's save survives.
- [ ] **Two accounts, one browser.** Queue a delete while signed out, sign
      in as a different Google account: that account's library is untouched
      and shows none of the first account's games. Sign back in as the
      first: the toast names the resumed work and the delete lands.
- [ ] **Mixed builds.** While one device is still on the deployed build, a
      sync from it drops the import marks this build writes, so a rename can
      steal a fresh import. Check once both devices run the new build, and
      do not judge the rename cases until they do.

## Drive sync: picking a game up on another device

Gated: `web/tests/handoff.test.mjs` against a fake Drive, and
`web/e2e/handoff.e2e.mjs` (CI job `web-e2e`): the real build in two
browsers - WebKit as an iPhone, Chromium as a Mac, and an iPhone in private
browsing - against one fake Drive, with a test ROM that writes its battery
save while A is held. Not gated: a live account, Safari on a real iPhone, a
phone's tab really being suspended.

- [ ] **Pause, sync, pick up.** Play on the phone, save in game, Menu > Library:
      the kicker goes *Paused · Syncing…* then *Paused · Synced*. On the
      Mac, Sync now: the hero (or the first tile) shows the phone's screen,
      *On your iPhone · …*, and Resume lands exactly there with the save.
- [ ] **Back again, left paused.** Pause on the Mac, then open the phone,
      which still had the game paused from before: within a moment of the
      tab coming back (or a Sync now) its hero turns to the Mac's screen
      with *On your Mac · …* and the toast; Resume goes to the Mac's
      moment, not the phone's old one.
- [ ] **Resumed too soon.** On the phone tap Resume before that sync
      lands: the toast offers Switch, and Switch brings the Mac's moment in.
      Ignore it instead and keep playing: nothing is lost on the phone,
      and its session is the one the Mac picks up next.

## iOS: the game stopped (a core fault)

Gated: `rust/crates/dingbat-tests/src/bin/ios_api_test.rs` "a core fault stays in the core" (an
injected IndexDefect faults the core instead of escaping; the exports read
sanely after it; going back, the same-frame repeat, both kinds of report
replaying the player's frames exactly, reset and unload). Not gated: the
sheets themselves, on a phone. A DEBUG build takes `-fault-after N` (Xcode ›
Scheme › Arguments): the game faults N frames after it opens, and again
whenever play reaches that frame, until it closes.

- [ ] **The sheet.** With `-fault-after 900`, open a GB game and play: about
      15 s in it pauses under *“Game” stopped*, the motor (a rumble cart) stops,
      the picture holds, and swiping the sheet down does nothing. Technical
      details shows the injected IndexDefect and the frame.
- [ ] **Go back.** *Go back 10 seconds*: the game plays on from about 10 s
      earlier with a “Back 10 seconds” toast; at the same moment it stops
      again, now as *It stopped again* with *Send a bug report* first.
- [ ] **The report.** Send a bug report: the title is filled in, *A replay of
      this session* reads “From power-on to the stop”; Share report hands a
      .json to the share sheet. Saving it (to Files, say) swaps the buttons
      for a green “Report saved to Files” with *Share again* and *Done*, and
      a success tap; cancelling the share sheet changes nothing; editing the
      description after takes the confirmation away. On a Mac, `rust/crates/dingbat-tools/src/bin/replay_report.rs` with the
      same ROM (built without the injection it cannot fault) reports every
      state check matching.
- [ ] **The other ways out.** Choose an earlier moment (Rewind on) opens the
      scrubber, and committing there plays on; cancelling it brings the stop
      back. Restart the game restarts it. Back to the library closes it, and
      opening it again resumes from the last checkpoint before the stop.

## iOS: the Supporter unlock

Gated: `ios/e2e/storekit` (SKTestSession: every tier unlocks, the extras
follow a purchase and a refund, Ask to Buy approved, a failed purchase, a
relaunch). Checked on simulators: the sheet and Settings in five themes, the
iPad sidebar, app icon and holiday switching, a simulated controller, and a
browser showing an iOS supporter's crown. Not gated: the App Store itself
and a real controller. Needs the three products in App Store Connect and a
TestFlight build with a sandbox account.

- [ ] **Buy.** Settings › Support dingbat, pick a price, buy: the sandbox
      sheet shows that tier's price; afterwards the thank-you view, the
      banner reads "Supporter since …", and every lock in Settings is gone.
- [ ] **Restore.** Delete the app, reinstall from TestFlight: everything is
      locked until StoreKit answers, then unlocked without a tap. On a second
      device with the same Apple Account, Restore in the sheet unlocks it.
- [ ] **Refund.** Refund the purchase (App Store Connect sandbox, or Settings
      › App Store › Sandbox Account on the phone): on the next launch the
      extras lock and fall back (Night, Night Flyer, no filter), and picking
      the paid ones again opens the sheet.
- [ ] **Family.** A family member's device unlocks without buying.
- [ ] **Ask to Buy.** A child account's purchase waits; declining leaves it
      locked (the test session cannot show this: it keeps a declined request).
- [ ] **A controller.** With a real pad: Settings panes, back to the row that
      opened them, the sheet starting on the buy button, its cards paging
      with left/right, B closing it back to the banner; on an iPad, B from a
      pane to the sidebar row.
- [ ] **The crown over the link.** A supporter's phone linked to a free
      phone and to a browser: each shows the supporter's bat crowned on the
      transfer scene, the free player's bat plain.

## iOS: native touches (pauses, edges, haptics, VoiceOver)

Not gated in CI. The app's side of most of it runs in the simulator:
`node ios/e2e/native-touches.mjs <derivedData>` (ios/e2e/uitest/
NativeTouchesUITests.swift; 32 tests, 28 passing and 4 skipped (the three
iPhone Duo ones and AddPicturesSkipsBlank, which needs its knobs)
2026-11-22, on the iPhone 17 simulator the runner defaults to. An iPhone
Air's fails MenuScrollsInLandscape and ToastsInPlay: its bar leads with
the logo, and its touches land wrong held sideways). It covers:
- an audio interruption (began, ended with and without shouldResume, the
  player's own pause winning);
- the background and back;
- the deferred top edge (the first swipe shows the grabber, the game plays
  on) and Control Center pausing;
- headphones out opening the menu;
- a GCVirtualController's disconnect (the pad going is no longer listed
  when its notification comes);
- the sheet close's 44 pt target;
- Settings' switches as accessibility switches;
- the accent on the text cursor;
- the pull to sync, against the fake Drive;
- a toast raised under a sheet showing once, on the sheet (under a short
  one the root view's copy used to show above it too);
- the bar with the in-game menu open (Pause pauses and the menu goes, the
  hamburger toggles it, a tap on the game only closes it);
- the menu held sideways stopping above the bottom edge and scrolling to
  Report a Bug;
- the home screen held sideways with a game paused: the picture on the
  left, its name and buttons beside it (as the web at 760 px, the whole
  screen's width);
- the game's one menu (OneMenuPerGame: the paused hero's Play group, the
  armed Delete and its line, a Play row's sheet, closed without Play, the
  ×) and held sideways (GameMenuCloseHeldSideways: scrolled to Delete,
  the head's × still there and closing it);
- the armed look in Night, Light, Indigo and Famicom (ArmedLookPerTheme),
  and Sign out everywhere armed in place, one line, in Settings and the
  account popover (SignOutEverywhereArmed, a fake account at a closed
  port);
- the in-game bar in fast-forward (TopBarFits: no overlap, the readout
  says fps; knobs DB_BAR_ARGS, DB_MUTE, DB_TIGHT, DB_GAME + DB_ROMS for
  the sync icon, the mute pill, the tightest row and a tilt cart);
- a game's toasts under the bar, under the open menu, and held sideways
  between the shoulder columns (ToastsInPlay);
- the library head's Add pictures, 44 pt to touch (AddPicturesButton), and
  the run keeping no blank screen (AddPicturesSkipsBlank, on its own:
  DB_ROMS=tests/roms/gbedge.gb
  DB_PICTURES="1 picture added — 1 blank, skipped until played"), and a
  blank game leaving Add pictures until it is played
  (BlankGameLeavesAddPictures);
- the in-game menu drawn part-way on its way in and out, growing from its
  corner only without Reduce Motion (MenuAnimatesInAndOut; on its own with
  DB_REDUCE_MOTION=1 for the simulator's Reduce Motion), and a paused
  game's picture dimmed, but not while frames are stepped or under a sheet
  (PauseDimsThePicture);
- the home screen's rise ending after a game (HomeArrivalEnds), so tiles
  scrolled in later show at once;
- Save a Clip's strip (ClipStripDrags, 2026-11-21): a drag on the film
  scrolls it and moves neither marker, a tap moves the nearer one, a drag
  on a marker carries it, and one held at the strip's end scrolls on to
  the oldest picture.

The interruptions and route change are the notifications AVAudioSession
posts, sent by the `-debug-events` hook, so iOS's own delivery of them, the
sound stopping, haptics, VoiceOver's reading and a real pad's battery dying
still need the phone (docs/dev/ios-app.md, Native differences).

- [ ] **Stops when the app is not in front.** In a game, pull down Control
      Center: the game (and its sound) stops under it, and plays on when it
      closes. The same for Notification Center, the app switcher held
      halfway, and Siri. Pause first, then pull it down: it stays paused
      after.
- [ ] **Alarm or call.** A timer going off (Clock) stops the game; it plays
      on when the alert is dismissed.
- [ ] **Headphones and pads.** With AirPods or wired headphones in, take them
      out: the game stops with the menu open and stays silent; closing the
      menu plays on. Turn the only controller off mid-play: the same. The
      pad's player light shows player 1.
- [ ] **Edges.** Hold the d-pad and slide down off the bottom edge, or swipe
      up from Start/Select: the home indicator shows and the app stays; a
      second swipe goes home. The top edge does the same for Notification
      Center.
- [ ] **Accent.** On a non-blue theme, a system alert (Load Anyway on a bad
      ROM, the delete in Save States) and the search cursor wear the theme's
      accent, not blue.
- [ ] **Haptics.** Quick Save: a success tap. Delete in a tile's menu,
      Manage Saves' Reset, Disconnect: a warning tap when it turns to its
      question ("Delete this game?", "Reset save file?", "Disconnect?").
      A Settings switch ticks. Haptic feedback off: none of them.
- [ ] **Small buttons.** The toast's ×, the search's ×, the sheet's close ×
      and Settings' back and section arrows take a tap a little outside the
      drawn icon; nothing moved.
- [ ] **Pull to sync.** Signed in to Drive, pull down on the home screen: the
      bat's wings draw in with the pull, "Release to sync" comes with one
      tick, and let go it flaps under "Syncing…" (the cloud says so too),
      settles under "Synced" and the page closes. With a game heading the
      page the bat comes out from under the bar; with none the big logo is
      the bat. Signed out, the pull only bounces.
- [ ] **VoiceOver.** A Settings switch reads as "switch button, on". With the
      game menu open, swiping never reaches the game behind it; the
      two-finger scrub closes it. Quick Save is announced "State saved"; an
      offer toast stays until it is taken or dismissed.

## A game that keeps stopping (checkpoints)

Gated: `web/tests/checkpoints.test.mjs` (retention, the crash count, the
clean-exit note, the last gasp, late results, pictures that will not store,
the battery watcher, going back past a save); `web/e2e/crash-recovery.e2e.mjs`
(the browser SIGKILLed or closed with the test ROM on screen, in Chromium
and WebKit: where each relaunch resumes, what counts as a crash, the sheet
after two); `web/e2e/sw-updates.e2e.mjs` (the worker and page stay one build
across deploys, Force update, no network, an old sw.js, what each install
downloads). Both run locally with the rest (`node --test e2e/*.e2e.mjs`)
and gate CI in test.yml's crash recovery shards (Linux WebKit; the Mac's
Chromium and Apple WebKit, where the update suite's download half runs: Linux
WebKit sends the worker's only-if-cached lookups to the network).
Not gated: a real
Android Chrome crash, Safari's own Cmd-Q, a phone's frame pacing.

- [ ] **Crash, pick up.** On the phone play a few minutes without saving in
      game, then kill the browser from the app switcher *with the game on
      screen*. Reopen and tap the game: it resumes within about a minute of
      where it was.
- [ ] **No hitch.** Play a slow-phone GBA game for a few minutes with the
      log open: no audible or visible stutter on the minute.
- [ ] **Twice and it asks.** Kill it twice in a row just after it resumes:
      the third tap opens *“Game” stopped unexpectedly*. Pick an earlier
      moment: it resumes there. Kill it again and the earlier moments are
      still listed.
- [ ] **Save Center, past a save.** Save in game, play a minute, then
      open Save Center from the game's menu. Pick a moment marked *Before
      your last save* and tap Resume. The menu offers Restore Old Save
      (*The save you replaced*), which brings the newer save back.
- [ ] **Export and restore on a phone.** Export a game, delete it, then
      Restore from ZIP… on the empty library: both pickers open, the ZIP
      and the game can be chosen from Files, and Save Center lists the same
      moments with their pictures. In Safari and in the iOS app, and an
      export of each restored in the other.

## State-machine fix round (tools/formal/FINDINGS.md)

Driven through the real UI in headless Chromium: the local scenarios, and
Drive on two browser profiles against a fake Google that follows the Drive v3
and GIS documentation (see FINDINGS.md). What only a real Google account can
settle, because the fake assumes it:

- [ ] **Renewal popup**: after the token's hour, the first tap renews silently
      (`prompt: ""` with `login_hint`) and a queued save goes up.
- [ ] **Account switch**: a browser signed in to two Google accounts. Sign out
      of one, sign in as the other: the second account's Drive gets only this
      device's own games, and switching back brings the first account's
      Drive-only tiles back.

## Drive sync: renames

Engine paths unit-tested (`web/tests/sync.test.mjs`, `rename.test.mjs`).

- [ ] **Drive-only rename**: immediate, still downloads after the flush,
      saves intact. **No re-upload**: a large ROM's rename flushes instantly.
- [ ] **Two-device migration**: rename on A; B's next sync toasts "renamed
      on another device", no delete modal, ROM/saves/states/cheats answer to
      the new name.
- [ ] **Rename while playing elsewhere**: B mid-game, A renames; B's next
      sync migrates live — one installed tile, quick save intact, no
      old-name files left on Drive.

## Drive sync: original ship

- [ ] **Two-device delete/tombstone round-trip** against a live account:
      delete on A, B shows "removed on another device", Restore re-uploads.
