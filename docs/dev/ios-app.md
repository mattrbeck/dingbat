# The iOS app

`ios/` is a native SwiftUI app around the core (`libdingbat.a`, the Rust
core's `rust/crates/dingbat-ios`). It follows the web front-end (`web/`):
the same screens, labels, settings and defaults, so a player moving between
dingbat.gg and the app finds the same thing. This page says what the app
has, where it differs from the web, and what it leaves off.

The C API is `ios/include/dingbat.h`, implemented by `rust/crates/dingbat-ios`.
Bug reports and the diagnostics line name the core (`rust`), so a report
from 10 or 11 says which one it came from.

Build: `rust/tools/build-ios-core.sh` and `ios/build-webrtc.sh` (both
slices, or `sim` / `device`; the second fetches libdatachannel and mbedTLS
at pinned tags into `ios/deps` and needs CMake and Ninja), then
`xcodegen generate --spec ios/project.yml` and build the `Dingbat` scheme:

    rust/tools/build-ios-core.sh sim
    xcodegen generate --spec ios/project.yml
    xcodebuild -project ios/Dingbat.xcodeproj -scheme Dingbat -configuration Debug \
      -destination 'generic/platform=iOS Simulator' -derivedDataPath <dd> build

The project links `ios/lib-rust/<platform>/libdingbat.a` by path and
`libwebrtcdc.a` from `ios/lib/<platform>`; no build setting picks a core.
The presenter's Metal shader is compiled at launch (`PresentShader.swift`),
so the build needs no Metal toolchain. The C API is tested on the desktop
by `rust/tools/ci.sh ios` (a panic faults the game) and by `ios_api_test`
(`rust/tools/ci.sh unit`, on Linux, macOS).

Release (a profile-guided device library, then the archive; bump
`CURRENT_PROJECT_VERSION` in `ios/project.yml` first):

    rust/tools/ios-pgo.sh <out.profdata> <rom>...
    PGO=<out.profdata> rust/tools/build-ios-core.sh device
    xcodegen generate --spec ios/project.yml
    xcodebuild -project ios/Dingbat.xcodeproj -scheme Dingbat -configuration Release \
      -destination generic/platform=iOS -archivePath <Dingbat.xcarchive> \
      -allowProvisioningUpdates archive

then `xcodebuild -exportArchive -archivePath <Dingbat.xcarchive>
-exportOptionsPlist <plist> -exportPath <dir> -allowProvisioningUpdates`,
the plist's `method` `app-store-connect`, `destination` `upload` and
`teamID` the project's. A profile fits the core it was recorded from:
record again after core changes (`build-ios-core.sh` counts the functions
it no longer fits).

Tests against the real web build, on a headless simulator (both muted):
`node ios/e2e/drive-sync.mjs <Dingbat.app>` (one Drive library across the
app and a browser, through a fake Drive) and `node ios/e2e/link.mjs
<Dingbat.app>` (an online link between the app and Chromium through a local
signaling server; both must hold byte-identical states for both players at
the same frame). `ios/e2e/drive-big.mjs` brings three 32 MB ROMs down from a fake Drive at
once and holds the app to staying responsive (the main thread never waits
over 250 ms), within memory, alive, and byte for byte. `ios/e2e/boot-hold.mjs`
relaunches the app holding an older moment than Drive, with the fake Drive
held back, and taps it into the game: it waits ("Checking Drive…") and opens
on the browser's newer save. `ios/e2e/pictures-hold.mjs` holds Add pictures
to Drive's own pictures: with the boot's pull held back no offer comes, a
run waits ("Waiting for Drive…") and its Stop ends it at once, and Drive's
picture comes down with nothing sent; with Drive down at boot, a run's
boot screen does not go up over Drive's picture when the app comes back to
the front; and with Drive down while a game is open, the game's own picture
does go up over Drive's once Drive is back, the game still open.
`ios/e2e/trade.mjs` plays a whole Pokémon trade, FireRed
in Chromium against LeafGreen in the app from save states at the Cable Club
counter, over a relay that delays, jitters and drops the WebRTC packets
(`ios/e2e/netem.mjs`, no root needed); it needs the real games, so it is
not in CI (usage in the file). `ios/e2e/native-touches.mjs` drives the
native touches (Native differences) as an XCUITest: the system pauses
through the `-debug-events` hook (DebugEvents.swift, debug builds only),
the deferred edges, the 44 pt targets, the switches, the accent and the
pull to sync against the fake Drive.
`ios/e2e/drive-ds.mjs`: a DS game's files go up, and a save Drive never had is
kept aside when Drive's replaces it.
`ios/e2e/drive-clash.mjs`: another device's rename passes a different game
of the old name by, Keep both takes a name still free, a game in memory
held by a name clash is offered no hand-off, the boot's ring comes down
after quiet pulls, and a game added here that the account has too leaves the
account's save alone: saved in, renamed, reset or moved aside.
`ios/e2e/restore.mjs`: the web's exports added back, what each answer leaves
on disk, a clash with Drive's copy, and a moment resumed from the app's own
export. `ios/e2e/pause-hold.mjs`: an audio interruption's end
leaves the game to a sheet opened during it, and one during a clip export
keeps the game paused after it.

## What matches the web

| Web | iOS |
|---|---|
| Home: brand, hero (paused / closed, Resume · Play · Close · ⋯), library grid with pictures (a GB, GBC or DS one fills its tile's side bars with the same picture, blurred and dimmed) and cartridge labels, search / system chips / sort from 9 games, the game's one menu, wherever its ⋯ is (the head; Play while the hero is paused on it; Game: Rename, Export, Reset Save Data and the rest; Delete; its items in Title Case, as the game's own menu), Add games (ROMs, or .zips with box art): one file opens; several all go into the library and none opens, a save named as a game of the same batch going in as that game's if the game has none, and no question asked on the way: a file whose name is another game's, or that fails the file check, waits in "N Files Not Added" with every other file left out and its reason, behind a Review button that asks the usual question; a save that was waiting for that game goes in with it. A picked file is read off the main thread through a file coordinator (`PickedRead`), so one still in iCloud comes down first: a slow read shows "Opening Game.gba" with Cancel, several show "Adding games: 3 of 12" with Stop | `HomeView`, `HeroView`, `LibraryGrid`, `Cartridge`, `TileMenu`, `AppModel.addPicked`, `BatchAdd` + `NotAddedView` |
| Sessions: the `stateauto` snapshot on leaving a game and every minute of play, valid only while the save it carries is the stored one; "Opening a game from the library" (Resume / From save) and the "Last session saved … Resume" offer | `GameSession.persistSession`, `RomLibrary.resumableSession`, `AppModel.launch` |
| In-game top bar: menu, reset (Undo), rewind (hold; double tap opens the scrubber), pause, frame step while paused, 2x, fast-forward, tilt recenter, camera, fps when unusual / SLEEPING, muted-channels pill, enhanced-music note, volume | `PlayView.swift` (`TopBar`) |
| Phone landscape: see-through pads (Outline / Bold / Solid), chevron d-pad, Select/Start pills inboard, a tap on the picture shows and hides the bar | `PlayLayout`, `TouchControls`, `GameStage` |
| Portrait, tablet rails, Large controls, joystick (fixed / floating), Game Boy games without L/R; controls fixed-size, the picture yields | `PlayLayout`, `TouchControls` |
| Menu: Quick Save / Quick Load / Rewind to a Moment / Slow Motion (a row of four buttons, each a glyph over Save / Load / Rewind / Slow), Library, Save States, Manage Saves, Capture (Screenshot, Record, Clip that!, Printed Photos), Link Cable, Cheats, Settings, Report a Bug. On a phone held upright it is a sheet over the touch controls (a handle to pull it down by, the quick row, the rows in two columns, the volume last), the picture in view above it; held sideways it drops from the bar with the same two columns, so nothing scrolls until Capture is opened; on a phone Capture's items open two across under both columns, uncovered as the rows part; on iPad it drops from the bar as one list | `GameMenu` (`Form`) and the sheets |
| Local 2P (the web's debug rig behind `?2p`; here the `-2p` launch argument shows each tile's 2P): two cores of one game on the emulated cable, both screens at once; touch drives the screen tapped last, a controller player 2; player 1's battery is the game's save, player 2's its own (`save:<name>-p2`, a copy of player 1's the first time); rewind, states, cheats, speed and capture stand down | `TwoPlayer`, `dingbat_link_*` |
| Add pictures: every game with no picture booted in the core without becoming the loaded game (its session put back, or its boot run toward a title, bounded), the screen kept as its library picture, never a one-colour one (the run waits up to 600 more frames for a real screen; still blank, the tile keeps its cartridge and the game is left out of later runs and of the button until it is played, gets a new file or a picture from play; the picture a game leaves on pause or Library skips a blank screen too); offered once (after the boot's Drive pull, up to 15 s, so it never pictures a boot screen over a picture still coming down; the run waits for that pull too and keeps any picture that arrives meanwhile), then from the library head while any game lacks one a run would open; signed in, Drive-only games too, fetched and not kept, counted toward the button only with the sheet's Drive switch (remembered) on | `AddPictures` |
| Crash recovery: the session taken every minute of play, kept as checkpoints too (nine, spread over play time, the ones from before a crash frozen); runs that end unseen counted per game, and after two in a row a tap on the game opens "… stopped unexpectedly" (Resume an earlier moment, or Start from in-game save); Save Center (the game's menu, and Manage Saves while playing): those moments, the kept save with its Restore, Export… and Restore from ZIP…. A moment from before the last in-game save takes its battery back, the newer save kept for Restore Old Save. Nothing slow runs on the display tick: battery saves the core writes mid-frame go to its writer thread (`rust/crates/dingbat-ios/src/writer.rs`; a failed write leaves the save dirty for the next flush), and every call that reads or replaces a save waits for it (`dingbat_flush_save`, load, reset, unload, the link and rollback exits, and so going to the background); a checkpoint queues the flush (`dingbat_flush_save_queued`) and copies the state out (`dingbat_state_open`), then on the session I/O queue waits for the file (`dingbat_writer_drain`), reads the save's signature and hashes and deflates the state (`dingbat_state_seal`). The Taptic Engine is woken when a game opens and when the app returns, so the first press does not start it (`Peripherals.warmTap`) | `Checkpoints`, `CrashWatch`, `MomentsView` |
| Google Drive: sign in through the browser (the web's broker flow), one library with dingbat.gg (saves, states, sessions, pictures, the library file, renames, deletions with the "removed on another device" sheet), Drive-only tiles that download on tap, hand-off between devices, kept saves, the sync indicator and Sync now | `DriveAuth`, `DriveClient`, `DriveSync`, `DriveViews` |
| Record and "Clip that!": the last minute replayed frame-exact from the clip ring into an MP4 (H.264 at 4x, AAC), with the "Save a Clip" range picker and progress; Record captures play as it happens. The file goes to the share sheet | `ClipExporter`, `ClipViews`, `dingbat_clip_*` |
| Link Cable online: the same code on both sides pairs through the web's signaling server, then a WebRTC data channel carries the web's input-rollback protocol, so an iPhone links with a browser or another iPhone. Cross-game trades send each side's ROM first; pause and 2x drive both sides; Disconnect (two taps, menu or the bar's pill); idle auto-disconnect; the game plays on when the friend leaves. With no server (or by choice) the manual code exchange: Share code / Copy code, the friend's code, Confirm; codes re-minted while unshared, the fallback when the server does not answer | `NetLink`, `RTCPeer` (libdatachannel), `LinkSignaling`, `SDPCodec` (the web's byte format), `LinkCableView`, `dingbat_rollback_*` |
| Save States (9 slots, slot 1 is Quick, thumbnails, each slot's name over its date and time or "empty"; upright on a tall phone the sheet opens at half height with Delete, Load and Save pinned under the slots and pulls up to full; held sideways the slots go five across and the three buttons sit in the title's row), Manage Saves (export / import .sav incl. SharkPort and GameShark SP, reset; export / import .state), the rewind scrubber with its staged commit and Undo, Cheats, Printed Photos, Report a Bug (JSON with a state from any moment) | `SaveStatesView`, `ManageSavesView` + `SaveImport`, `RewindScrubberView`, `CheatsView`, `PrintsView`, `ReportBugView` |
| Settings, native grouped panes over the web's rows, keys and defaults (docs/dev/settings-design.md): Display & Appearance, Controls, Audio, Play, Game Boy, Game Boy Advance, Nintendo DS (once DS beta is on), Google Drive, General; a sidebar and detail from 700 pt wide (iPad); the twelve app themes (Night the default; the rest Supporter) | `SettingsKit` (rows, `PaneList`, `SettingsNav`), `SettingsView`, `Settings`, `Theme` |
| Presenter: colour correction per panel, None / LCD grid / RGB subpixels / hq4x / xBR, Game Boy shade palettes, the Super Game Boy border, integer scaling, LCD response, ambient glow, pinch zoom | `PresentShader` (the web shader in Metal), `GameRenderer`, `GameStage` |
| Speeds and audio: 2x, unbounded fast-forward, slow motion, rewind, run-ahead, pitch-correct fast-forward, enhanced music, audio interpolation, the 12 kHz analog filter, channel mutes, Play in Silent Mode | `GameSession`, `AudioOutput`, `dingbat_ios_audio.c` |
| Controllers (web mapping; RT holds fast-forward, LT rewind, R3 or Select+Start held opens the menu paused; hide touch controls), rumble, tilt carts, the Game Boy Camera, the Game Boy Printer, the save webhook | `Controllers`, `Peripherals`, `GameSession` |
| A controller alone, outside the game: the d-pad and stick move focus spatially over the home screen, the in-game menu and every sheet, A presses, B goes back (a Settings pane to the row that opened it, on iPad the detail to its sidebar row, then the sheet or menu; at home, the top), Y opens a game's options, LB/RB step the system filter, LT/RT the sort, Start resumes the hero's game; buttons held across a switch are not presses on arrival. No bar icon, toasts or readouts, as on the web | `PadNav` (iOS has no controller focus engine outside tvOS), `Controllers` |
| A hardware keyboard: the ten bindings with the Default and Home-row presets (Settings › Controls › Keyboard, shown while one is connected: tap a key, press its replacement), the web's shortcuts (Space, Tab, Shift+Tab, \`, Shift+\`, ., M, I, F5, F8, F9) and Escape for the menu; outside the game the arrows, Return and Escape drive the UI as the pad does | `Keyboard` (GCKeyboard; bindings in the web's SDL keycodes) |

## Native differences

- **Haptics.** A light tick on every touch-control press (Settings ›
  Controls › Haptic feedback, on by default); rumble drives Core Haptics on
  the phone and controller. The same switch covers the UI's: a tick on a
  switch, a thump when a tile's long press takes, success on a state saved
  or loaded, a delete done, a purchase, a link connected, an export or a
  clip, a warning when a two-tap confirm arms or the link drops, an error
  when one fails. The web can only vibrate on Android.
- **A status column at the side** (the iPhone Duo folded: 84 pt on the
  right for the clock, under a camera at its top). Held upright, the touch
  controls centre on the whole width; a GB or GBA picture short of height
  under the bar folds the bar away (a tap on the picture brings it down)
  and takes the room clear of the column, as near the centre as that
  allows. Settings › Display & Appearance › Picture held upright, shown only there: Under
  the camera centres it at full size with the camera over a corner; Full
  width, smaller buttons gives the controls the DS layout's measures (short
  L/R, round Select/Start in the main row) and the picture the screen's
  width under the bar, clear of the camera (`PlayGeometry.foldBesideColumn`,
  `fullWidthPicture`).
- **A foldable's inner screen** (the iPhone Duo unfolded, 669 pt wide
  held upright). The touch controls keep the cover screen's sizes, not the
  width's, in the compact layout (short L/R, round Select/Start), so a GB
  picture takes the full width (669 x 602). Half-folded (UIHinge partly
  open, iOS 27.1; the crease taken as the screen's middle), the picture
  stays above the crease with the bar folded and the controls fill the
  lower half; a DS game is laid out as the console: the top screen above
  the crease, the touch screen between L and R below it, the buttons at
  the bottom (`HingeState`, `PlayGeometry.crease`). Built with Xcode before
  27 (Swift 6.4) the app has no hinge and stays flat.
- **Files.** ROMs, saves and states are plain files in the app's Documents
  folder, visible in the Files app (layout in `RomLibrary.swift`). Exports
  go through the share sheet. There is no storage budget or eviction.
- **Tilt** starts when a tilt cart loads (Core Motion needs no permission);
  the web asks first. A flick rides on top of the tilt as on the web (the
  jolt channel, from Core Motion's user acceleration).
- **A state from a newer dingbat** says to update the app; the web
  downloads its newer build and offers the load again.
- **Pausing.** The game stops whenever the app is not in front: Control
  Center, Notification Center, the app switcher, a call, Siri, an alarm, or
  the background (which also takes the session and flushes the save, as the
  web does on a hidden tab). It plays on when they go, unless the player
  paused in between or iOS ends an audio interruption without "resume";
  over a sheet or the menu opened meanwhile it plays on when that closes,
  and on the home screen at Resume.
  Headphones unplugged or the last controller gone stop the game with the
  menu open, waiting for the player.
- **The play screen** holds back the edge swipes (home, Notification
  Center): a press sliding off the controls only shows the indicator, a
  second swipe goes.
- **The logo behind the cut-out.** While a game is played upright the logo
  and name sit behind the notch or Dynamic Island (`CutoutBrand`, placed by
  `PhoneCutout.rect`): unseen on the phone, there in the system's
  screenshots and recordings, which have no cut-out. iOS reports a
  screenshot only once it is taken, so they are always up. Away while the
  app is not active (the app switcher's card) and for 0.6 s after a turn;
  a swipe home shows them for about a quarter second as the app shrinks,
  since iOS says so only then. Nothing on a model the table doesn't know,
  an iPad, or the iPhone Duo (folded, its camera is a 37 pt circle; open,
  the bar has the logo). The simulator draws its own island over them in
  some screenshots and not in others.
- **System touches.** The theme's accent tints iOS's own parts (alerts,
  menus, the cursor) instead of iOS blue; small buttons take at least
  44 pt to touch without growing; pull down on the home screen syncs with
  Drive while signed in, the bat winding up with the pull and flapping
  while Drive syncs (`PullSync`). VoiceOver reads toasts (an offer stays
  until taken or dismissed), the switches as switches, and the game menu
  as a dialog.
- **Controllers.** Info.plist declares controller play (the App Store's
  badge, iOS Game Mode) and the games category; pads get their player
  lights in connection order.
- **Sign-in** opens Google's consent page in the system browser sheet;
  the web's `oauth-callback.html` hands an app sign-in on to
  `dingbat://oauth`, so that page must be deployed for the app to sign in.
- **Pacing.** Frames follow the display clock at the console's true rate, as
  the web's follow requestAnimationFrame: on a 60 Hz screen a refresh every
  ~3.7 s shows the frame before again. The audio ring holds ~33 ms (~55 ms in
  slow motion), enough to carry that refresh, and its reader corrects only the
  clocks' drift, gently. Before true speed, measured in
  the simulator (`-latency-test 40` on tonc's m7_demo): press to the changed
  frame presented, p50 12.9 / max 15.1 ms; audio ring ~27 ms on top of a
  ~5 ms output buffer. Audio depth does not delay input or video.
  Fast-forward runs the frames that fit before each refresh, at most 40
  (2400 fps at 60 Hz, where a fast phone's GB and GBA games stop). Where two
  don't fit (a heavy DS game) a tick takes two or three refreshes to run
  more frames than refreshes, and it never runs fewer than 1x would. A tick
  that runs several frames (fast-forward, 2x, a missed refresh) presents
  if any of them changed the picture, not only the last: `-present-check`
  counts ticks whose screen is not the game's current picture (LeafGreen's
  intro at fast-forward: 123 of 1260 before, 0 after).
- **A controller in menus** steps a pick-list to its next option with A
  (a native menu cannot be opened from a pad), and skips text fields
  (search, codes); Y on a tile opens the game's menu, which the pad steps
  through as any sheet.
- **"Open in dingbat"** from Files or another app takes ROMs, zips, saves
  (.sav .srm .sps .xps .gsv) and .state files; a save or state goes into
  the running game through Manage Saves (the web's drag and drop).
- **The build** in Settings is the commit a build phase stamps into
  Info.plist (the web reads version.txt).
- **Picture flights** follow the web's (460 ms, the same curve; a picture
  that is not the frame about to show darkens and the screen powers on).
  A game frame flies at its own shape on black, so a Game Boy picture in a
  3:2 tile grows into its 10:9 screen instead of stretching. Reduce Motion
  turns them off.
- **Motion** is the web's scale (`Motion`: press 90 ms, quick 140, base
  220, move 300; what arrives eases out, what leaves eases in and takes
  one step less). A paused or link-held game's picture dims under a veil
  drawn over the picture only (`PictureVeil`; not while frames are stepped
  or a sheet is up), and a screenshot flashes it once: both are views over
  the Metal layer, and every capture reads the core's frame, so neither is
  ever in one. A touch control lights at once and fades on release.
  The game menu's sheet slides up from the bottom edge and the controls
  under it dim.
  Reduce Motion leaves fades and takes the rest (growth, slides, the dim's
  fade, the flash, the rumble's shake, the carousel turning by itself).
  `-motion-slow N` (debug builds) slows the scale for screenshots.
- **The opening.** The launch screen is the logo on the home screen's
  colour; the app's first frame is an exact copy of it, and the bat then
  flies up to its place above the library (into the bar on a phone held
  sideways, where the brand is), flapping one full beat and a
  smaller settling one (the logo-flap strip, 24 fps), as the colour lifts
  and the page rises in under it. The web has no launch screen. Reduce
  Motion skips it; so do scripted launches (`-autoplay`, `-sheet`, ...).
- **Export…** writes the file into the app's Exports folder (Files ›
  dingbat › Exports) where the web downloads it; Share… on the done screen
  sends it on. The rows, files, names, zip and info.json are the web's,
  byte for byte (`node ios/e2e/export-core.mjs` checks the zip writer,
  camera photos, info.json, the progress read back out of an export and
  adding one back as a game against the web's own functions).
- **Restoring an export** (`Restore.swift`) follows home-screen.md's rules,
  from Restore from ZIP… (the empty library, Save Center) or an export
  added or opened like any game. Its files are written beside the game's and
  moved into place once all of them are there. The mark that keeps it from
  another device's saves on Drive is `restored` in `gdrive_sync.json`.
- **Small layout choices.** The game's menu (a tile's ⋯, the hero's) is a
  sheet on iPad too; in a game the toasts sit under the top bar,
  clear of the controls, held sideways between the shoulder columns, and
  the game menu dropped from the bar draws over them. On a phone held
  sideways the home screen has the brand in the bar from the start and
  the library four across, so the first screen is games. A Settings row's
  label keeps its one line; the value beside it shrinks, then truncates.

## Nintendo DS (core and C API)

`libdingbat.a` carries the DS core (`rust/crates/dingbat-core/src/nds/`) behind
the same C API as the GB/GBA cores, mirroring the web's DS front end
(`rust/crates/dingbat-em-nds/src/dingbat_nds_wasm.rs`, index.js "Nintendo DS", docs/nds/web.md).
`ios/include/dingbat.h` is the contract; in short:

| | |
|---|---|
| Loading | `dingbat_load_rom` / `_bytes` take a `.nds` (or any file whose header passes the DS checks) and boot the DS core; a GB/GBA load drops it and the reverse. `dingbat_is_nds`. The battery is `<rom minus extension>.sav`, fitted to the card's chip by the DS rules (docs/nds/saves.md) and written back exact. |
| BIOS, firmware | `dingbat_set_nds_bios(bios9, bios7, firmware)`: dump paths or NULL for the HLE BIOS / synthesized firmware, read at the next DS load (a reset keeps the BIOS the game started with). |
| Firmware flash | `dingbat_set_nds_flash_path`: one file per device, as the web's `bios:ndsflash` record: written on flush when a game wrote the flash, booted only on the firmware it was written on (a dump: whole; built-in: the user area over this build's synthesized image). |
| Picture | One 256x384 BGR555 buffer, top screen over bottom (`dingbat_game_fb`, `fb_width/height` 256x384), no colour correction or LCD response (the DS's panels); `dingbat_nds_top_rgba` for the library picture; the glow samples the composite. |
| HD 3D | `dingbat_nds_set_hd(k)` (1 off, 2..4; kept for every DS boot, applied live), `dingbat_nds_hd_scale`; `dingbat_nds_hd_fb` + `_width/_height`: both HD screens stacked, 256k x 384k, for the presenter only (docs/nds/hd3d.md). A state load, reset, rewind or scrubber commit keeps the scale. |
| 3D on the GPU | `dingbat_nds_set_gpu` / `_skip` / `_handback` (kept for every DS boot); after a frame, the export: `dingbat_nds_gpu_frames`, `_frame_cpu`, `_scene` / `_len`, `_late*`, `_tex`, `_pal`, `_plane(second)`, `_rows(second)`, `_epoch`, `_lines`; `dingbat_nds_gpu_current` (0 after a load / rewind / reset until a frame runs, and for a switched-off DS); `dingbat_nds_put_screens` (the GPU's 1x screens into the core's before a picture or a state). Read by `NdsGpu3d.swift` (docs/nds/gpu3d.md "Metal"). |
| Input | ids 10 X, 11 Y; `dingbat_nds_touch` (bottom-screen pixels), `dingbat_nds_set_lid` (each boot open; a state load keeps the app's lid), `dingbat_nds_push_mic`. |
| Sound | The SPU's stereo into the same ring at 32728 Hz (`dingbat_audio_sample_rate` moves with the core: re-read it after a load). The pacing contract (`dingbat_audio_ahead`) is the GB APU's in frames; a sleeping or switched-off DS queues a frame of silence a frame, so pacing holds. Volume, mute, 2x (decimated or WSOLA), slow motion and fast-forward work; channel mutes do not apply. |
| States | `dingbat_state_size/data`, `dingbat_load_state` in the DS format (thumbnail 128x192, both screens); error kind 8 = incompatible (another DS layout or BIOS). None of a switched-off console. With the GPU drawing, a state carries the GPU's screens (`syncNdsScreens`). |
| Power | `dingbat_nds_powered_off`; `dingbat_reset` reboots in place (same ROM and BIOS, the flash kept) and switches it back on, as the web's Restart. |
| Not on the DS | Clips, run-ahead (a plain frame), cheats, link (refused before anything is touched), SGB, tilt, camera, printer, rumble, MP2K: no-ops, zeros or refusals that never reach the last GB/GBA game. |

Tests: `rust/crates/dingbat-tests/src/bin/ios_api_test.rs` drives all of it on the homebrew DS test
ROMs (`~/.cache/dingbat-nds/roms`, skipped where absent, so not in CI):
both screens, the stylus, X/Y, the lid, the battery coming back, the flash
kept across a reset and a reload and kept apart on another firmware,
power-off, states, HD 3D, the ring's rate and 2x, DS to GBA to DS, the
real BIOS when dumped, and the frame time of SoulSilver when it is at hand.

Performance (this Mac, M-series, -d:release as the iOS build, HLE BIOS,
measured on a busy machine): Pokemon SoulSilver's intro, frames 600-1500,
0.86-0.96 ms a frame (~1100 fps) in the Mac test when it ran unhindered,
2.1-2.4 ms (420-475 fps) when the machine was loaded, and 2.4 ms in the
simulator slice of `libdingbat.a` driven through the C API from a small C
program (`simctl spawn`), which also checked the picture and the ring's
32728 Hz there. No device measurement yet. The DS core adds ~2.8 MB to
each slice (2.07 MB to 4.86 MB).

## Supporter

A one-time, pay-what-you-want unlock (docs/dev/settings-design.md has the
rules): three non-consumable tiers at $2.99 / $4.99 / $9.99, all unlocking
the same extras, Family Sharing on. Everything that plays a game stays
free. The web has no locks.

| What | Where |
|---|---|
| StoreKit 2: products, buy, refresh from `currentEntitlements` (a refund revokes), Restore (`AppStore.sync`); the answer cached in `supporter.unlocked` so the unlock shows at launch | `Supporter` |
| The extras, locked in place and falling back to the free choice (the pick is kept): every theme but Night, the separate light-mode theme, alternate and holiday app icons, the Custom GB palette, hq4x / xBR, Save webhook | `Settings.effectiveTheme` / `effectiveFilter` / `effectivePaletteMode`, `GameSession` (webhook), `AppIconManager.allowed` |
| The sheet: crowned bat, six cards (shorter on a short phone, their art scaled to its room, so the caption and the page dots stay above the price bar), price picker, buy; the thank-you view; opened from the Settings banner and from each locked row on its own card | `SupporterView`, `Supporter.open(_:)` |
| The crown on the link cable's transfer scene: your bat if you support, your friend's if the hello says they do (capabilities bit 1; every client reads only bit 0 for sync checks) | `NetLink.peerCrown`, `LinkCableView`; web `netSetFriendCrown` |
| App icons: 17 alternates (classic + holiday windows, holidays off by default) | `AppIcons.swift`, `tools/logo_flap/alt_icons.py`, `crown.py` |

Tests: `ios/e2e/storekit` (SKTestSession against `Supporter.storekit`;
its project.yml says how to run it). Running from Xcode, the scheme's
StoreKit configuration serves the same local products.

Dev hooks (DEBUG): `-supporter on|off` pretends (no purchase);
`-sheet supporter[:card]`, `-sheet settings[:pane]` (a `SettingsPane`
raw value, e.g. `appIcon`); `-icon-date YYYY-MM-DD` fakes the day for
holiday icons; `-sheet link-transfer[:crown]` shows the transfer scene
(with the friend crowned). The controller through `-debug-events`:
`pad-connect`, then `nav-up|down|left|right|a|b` (DebugEvents.swift).
`-add-files DIR` hands every file in Documents/DIR to Add games as if
picked together; `-read-delay SECONDS` makes each picked file that slow to
read, as one still in iCloud. `-game-action rename:Game.gb:New` or
`delete:Game.gb` does that to a library game at launch.

## Nintendo DS in the app

The Swift side plays DS games as the web app does (docs/nds/web.md is the
reference; this follows it piece by piece). Everything is gated on the
running game being a DS game (`GameSession.isNDS`, the web's
body.nds-mode): Game Boy and GBA games keep every layout, control and
menu exactly as before. DS games load only with Settings › General ›
Advanced › DS beta on (`Settings.dsBeta`, off by default; docs/nds/beta.md),
free to everyone: off, `.nds` is refused, DS games leave
the library and nothing of the DS shows in Settings.

| Web | iOS |
|---|---|
| `.nds` in the file picker, a `.zip`, the library; the header check (`NdsUtil.looksLikeNdsRom`) | `RomLibrary.romExtensions`, the `com.mattrb.dingbat.nds` imported type (project.yml / Info.plist, Open in), `ZipReader`, `NdsUtil.looksLikeNdsRom` (Swift port) |
| System "DS": its chip, filter and sort (after GB), the small grey card with a corner cut, the library and hero picture = the top screen | `RomEntry.system`/`isNDS`, `Palette.badgeDs*`/`cartDs*`, `CartridgeView` / `CartShape(ds:)`, `GameSession.currentImage` (`dingbat_nds_top_rgba`; the state-slot thumbnails too) |
| BIOS / firmware dumps optional (HLE + synthesized firmware), the console's flash one per device | Settings › Nintendo DS (ARM9 BIOS 4 KB, ARM7 BIOS 16 KB, firmware 128/256/512 KB, sizes checked), stored beside the GBA BIOS; `NdsState.prepareLoad` sets them and the flash (`Application Support/dingbat/bios/nds_flash.bin`) before each DS load |
| DS games sync to Drive; their ROMs after everything else, one at a time, not while a DS game runs (docs/nds/web.md "Google Drive") | `DriveSync.isBigRom` in `flushInner`, the same rule |
| The screens: `NdsUtil.layout/compose/views` (Automatic, Stacked, Side by side, Focus, One screen; swap; gap none / hinge 8 / console 90; turn upright / book left / book right), integer scaling, the filters and looks; no colour correction, palette, LCD response or glow | `NdsUtil.swift` (the math line for line), `GameStage.ndsLayout`, `GameRenderer.encodeNds` + `nds_vertex` in `PresentShader` (each screen a quad of the 256x384 texture, turned, its own texels and grid / subpixel pitch, the gaps in the stage's colour) |
| Settings › Nintendo DS › 3D resolution (Native / 2x / 3x / 4x): the 3D scene drawn at k x; the presenter's texture is the HD screens, every filter and look on their pixels | `NdsState.hd` (`nds-display`'s `hd`, reset with the rest), the Nintendo DS pane in `SettingsView`, `GameRenderer.picture` / `encodeNds` (texels k x); DEBUG `-nds-hd K` |
| Settings › Nintendo DS › 3D drawn by (Automatic / Graphics card / Processor; docs/nds/gpu3d.md "Metal"): the 3D drawn by Metal at every scale, with the skip and (at 1x) the handback; the app's pictures and states take the GPU's screens; a line says what draws it; a failure hands it to the core for the run | `NdsState.gpu` (`nds-display`'s `gpu`, reset with the rest) / `coreHd` / `applyCore` / `gpuStatus`, the Nintendo DS pane in `SettingsView`, `NdsGpu3d.swift`, `GameRenderer.encodeNds` / `syncNdsScreens` / `ndsGpuFailure`; DEBUG `-nds-gpu 1\|0\|auto`, `-nds-gpu-noskip`, `-gpu-stats`; `tools/gpu3d/metal` |
| The stylus: a touch that starts on the bottom screen, clamped while it drags, lifted with the finger, one at a time; in Focus / One screen a tap on the top screen (< 500 ms, < 12 px) swaps | `NdsStylus` / `NdsStylusView` over the picture (`NdsUtil.touchPoint`, `screenAt`); touches elsewhere fall through to the stage and the touch controls keep theirs |
| X/Y: the diamond (X top, Y left, A right, B bottom, 0.75 of a button from the centre); controller X/Y by label; keys X = D, Y = C (home row I, U), only while a DS game runs; V / B / O / N / H | `PlayGeometry.placeDiamond`, `Controllers`, `Keyboard` (12 bindings; a saved 10-key profile gains them), Settings › Controls › Keyboard |
| Phone held upright (docs/nds/web.md "Phone held upright"): the bar folded off the top ("Hide the top bar", on), a tap on the picture away from the touch screen brings it down over the top screen; the top screen up to the notch / Dynamic Island (`PhoneCutout`: measured per model, else safe top less 14, or 11 at 54 and over); L/R 120x28 at the strip's corners (hit 6 above and below); Select/Start 28 pt circles labelled underneath, between the d-pad and B (hit 8 past and on the label); the clusters' row the d-pad's height on max(10, safe bottom - 12) plus a 16pt lift on a phone with a home indicator; room left over below the screens | `PlayGeometry.ndsPortrait`, `PlayLayout.barLayer` (the fold), `GameStage.toggleBar` + `NdsState.tapTaken`, `CirclePillKey`, `ShoulderKey(short:)`. The status bar is hidden in play (as for every game), the island / notch keeps the same offset |
| Phone held sideways: Select/Start the same circles under R (18 below it, 22 apart); the screens fit between the d-pad and the face buttons (`ndsAvail`), full height | `PlayGeometry.phoneLandscape` (`ndsMaxWidth`) |
| Tablets: the GBA layout plus X/Y | `PlayGeometry.portrait` / `tabletLandscape` with the diamond |
| The Screens panel (screens button in the bar, beside the swap button): arrangement, gap, turn, Swap, Close the lid, Microphone, Blow (held), Hide the top bar; it does not pause | `NdsBarButtons`, `NdsPanel` (an overlay under the bar, a tap outside closes it), Settings › Nintendo DS for the same choices (UserDefaults `nds-layout`, `nds-display` as the web's records; Reset all settings clears both) |
| The lid: dims the screens, "Lid closed · tap to open", every boot open, a state load keeps the app's lid | `NdsState.setLid`, `NdsStageLayers` |
| Blow: one frame of ~60% white noise at 16 kHz before each frame while held; the microphone: asked for only when turned on, pushed at its own rate, nothing while paused or blowing, never stored | `NdsState.blowFrame`, `NdsMic` (an `AVAudioEngine` input tap; the session is play-and-record while it listens; `NSMicrophoneUsageDescription`) |
| Sound at 32728 Hz; pacing by the display clock as for GB/GBA (the reader's rate control absorbs 59.83 vs 60) | `AudioOutput.syncRate` rebuilds the source node when a load changes `dingbat_audio_sample_rate()`; `GameSession.framesOwed` |
| Save states, slots, sessions / Resume, checkpoints, Quick Save/Load; error kind 8's wording | the same paths (`dingbat_state_*`); `GameSession.rejectCopy` |
| Power-off: "The game turned the DS off" with Restart and Library; the battery stored, the resume snapshot deleted, no picture of the black screens, no state of an off console | `NdsState.syncPower`, `GameSession.ndsPoweredOff` / `ndsRestart`, `NdsStageLayers` |
| Rewind: the button, hold, Rewind to a Moment and Report a Bug's timeline, as for GB/GBA (the DS ring, `nds/rewinding.rs`, 64 MB) | `dingbat-ios/src/api.rs` `new_ring` / `push_rewind` / the `dingbat_rewind_scrub_*` DS branches; `RewindScrubberView` (the upright preview held to 260 pt) |
| Gated off: Clip that! and Record, Link Cable and 2P, Cheats, run-ahead, the batch of library pictures, tilt / camera / printer / rumble / SGB / enhanced-music UI (their calls are 0 for a DS game) | `PlaybackCluster`, `GameMenu`, `ReportBugView`, `LibraryGrid` (2P), `AddPictures`, run-ahead |
| Save import: `.sav` / `.dsv` stored whole (no GBA container sniffing) | `ManageSavesView.importSave`, `.dsv` in the save type and Open in |

Dev hooks (DEBUG, `DingbatApp.autoplay`): `-nds-layout auto|stack|side|focus|single`,
`-nds-swap`, `-nds-gap none|hinge|console`, `-nds-rot 0|1|3`, `-topbar-open`
(the folded bar brought down), `-nds-panel`, `-nds-lid`, and `-nds-touch
X,Y[,seconds]` with `-nds-touch-after S`: the stylus on the bottom
screen's pixel (X, Y), aimed by `NdsUtil.clientPoint` through the current
layout and sent through the same mapping a finger takes (logged to
tmp/ndstouch.txt). `-probe-cutout` writes the model, screen, safe area and
what UIKit says about the cut-out (`_exclusionArea`, `_peripheryInsets`;
asked only in this DEBUG hook) to tmp/cutout.txt: `PhoneCutout`'s island
figures come from it, run on each model's simulator.

Checked on headless simulators (iPhone 17, iPhone 17 Pro Max, iOS 26.2),
muted: SoulSilver from a save state upright (bar folded and brought down),
sideways, in Focus, and on the Pro Max; Golden Sun: Dark Dawn to its title
upright and sideways; the library with a DS tile and a DS card; a homebrew
touch test with the stylus self-test; Kirby (GBA) upright, unchanged from
main. SoulSilver ran at 60 fps paced in the simulator; Golden Sun's 3D
intro ran at 38-46 fps there on a heavily loaded Mac (load average 400-700
from other jobs), then 60 at its title and name entry: judge speed on a
device.

Left off on the DS: the firmware's Console settings editor (name,
birthday, language: the web's Settings rows; the flash a game writes is
kept, only the editor is missing), the input display's X/Y, and Drive sync
of DS saves (as on the web). Not verified on a device: touch routing and
the stylus feel, the microphone's audio session, the folded bar's tap, and
performance.

- **Text size.** Most text is a fixed size. The Settings rows and the
  system's own controls follow the text size up to the largest standard
  one (`typeCap`, on the root and on every sheet, which takes the system's
  size afresh); past it they would outgrow an SE.
- **An iPad window of any size.** Layout goes by the window's size and size
  classes, never the screen's: checked from 373 x 492 pt (the smallest) up
  through the side-rail and sidebar sizes. The in-game bar starts where
  the system says the window's own controls end (`containerCornerOffset`,
  66 pt in the iOS 26.2 and 27.0 simulators). iPadOS 26 only resizes the
  app, and only says where those controls are, with
  `UIRequiresFullScreenIgnoredStartingWithVersion` (honoured from 26.2) and
  all four iPad orientations in the Info.plist; lacking either it draws the
  full-screen app scaled down with the controls over the bar's brand, as
  26.0 and 26.1 still do. Up to iPadOS 18 the app stays full screen.

## Left off, and why

- **The link's same-browser BroadcastChannel path** (two tabs of one
  browser): there is no second tab in an app.
- **Web-only plumbing**: the service worker's update button and Force
  update, Fullscreen, the diagnostic log, drag and drop (Open in stands
  in for it).

## Not verified on a device

Everything above was built for the simulator and the device and checked in
headless simulator screenshots; the C API is covered by
`rust/crates/dingbat-tests/src/bin/ios_api_test.rs`, Drive and the link by the `ios/e2e` tests
against the web build. Taps could not be driven there, so these need a
pass on a real iPhone and iPad: touch routing, every sheet's buttons,
import/export through the share sheet and Files, the rewind scrubber's
commit, controllers, rumble, tilt, the camera, audio (Play in Silent Mode,
interruptions) and performance; real Google sign-in (needs the deployed
callback page); and an online link across two networks (the tests pair on
one machine, so NAT traversal over STUN is unproven from the app).
