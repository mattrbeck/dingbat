# Security: what dingbat takes from outside, and what guards it

What an attacker can hand dingbat, where it lands, what stops it doing harm, and what is
still open. Written 2026-11-20 after a review of online link play, ROM and file handling;
keep it current when one of these paths changes.

## The bytes that come from outside

| From | What | Lands in |
|---|---|---|
| The player | a ROM, a zip, a save, a save state, a cheat | every core; the web library (IndexedDB), iOS's Documents, the desktop's files |
| Google Drive | the same, plus the library file (names, recents, renames) and a save-webhook address | the same, on every device signed in |
| A link friend (online) | HELLO, inputs, presses, sync and re-sync messages, a save state, a whole ROM | the rollback session (`web/netplay.js`, `ios/.../NetLink.swift`, `rust/crates/dingbat-desktop/src/online_link.rs`) and both cores |
| The signaling server | pairing messages, SDP | the same sessions, before WebRTC is up |

A link friend is the one that matters most: anyone who types the same room code is one,
and nothing they send waits for the player to choose a file.

## Where a bug would hurt

- **Web**: the Rust core in wasm, where an out-of-bounds access is a panic that stops
  the game, and whatever goes wrong stays inside wasm's linear memory: it can corrupt the
  emulator, not escape the tab. What reaches the page's JavaScript (names, pictures, text) is the real
  risk there.
- **iOS**: native, the Rust core (`dingbat-core` is `#![forbid(unsafe_code)]`). A bad
  index is a panic, caught at the C API and shown as a fault; `unsafe` is only in the C API
  crate and the compression one. A Swift read past a `Data`'s end ends the app.
- **Desktop**: native, the Rust core; a panic closes the game with a notice (profile
  `desktop` unwinds). `unsafe` is only in the app's `src/sys/` (SDL, ImGui, the GPU, the
  online link's C library).

No route from a ROM alone to code execution on the host was found (by reading the GB/GBC
and GBA cores, 2026-11-19; then every core, the C and wasm exports, the DS 3D renderers
and the link transfer, 2026-12-16; not by fuzzing ROMs).

## Defences

### Save states (a file, Drive, or a link friend)

- **Decompression is capped.** States are deflated; `serialize.rs` inflates through
  miniz_oxide into at most
  `STATE_PLAIN_MAX` (128 MiB; 16 MiB for a state whose header names the GB or GBA
  core), so a small stream cannot ask for gigabytes, and the buffer never grows past
  the limit (`common/inflate_bound.rs`).
- **Fields are range-checked on load**, not trusted: bank numbers, register indices, PPU
  position (`gb/savestate.rs` and the GBA/DS loaders), and every scheduler deadline must
  sit within `MAX_EVENT_HORIZON` of the clock (`common/scheduler.rs`). A refused state
  leaves the running machine as it was: the Rust core puts back a copy of the machine
  taken before the load, not the machine's own state, which those checks could refuse.
- **A loaded state cannot hang a frame.** `step_frame` gives up after
  `FRAME_STEP_LIMIT` steps (16 frames' worth) on GB and GBA, alone and linked; the DS
  frame has its own time limit. A machine a state left halted with its clock stopped
  plays very slowly instead of freezing the app.
- **Fuzzed**: `rust/tools/fuzz.sh gbstate|gbastate|ndsstate` (libFuzzer, every byte but
  the length and hash the fuzzer's; a state that loads is run two frames). A panic is the
  finding, since a panic stops the game. CI (rust.yml) runs GB and GBA for a minute each;
  `ndsstate` runs on a desk only (the DS ROMs are not in the repo). Kept crash inputs,
  replayed first: `tests/fuzz/regress/`.

### ROMs and config

- **ROM sizes are capped** before anything is allocated for them: 8 MiB for GB/GBC
  (MBC5's reach), 32 MiB for GBA (the cartridge bus). A DS direct boot copies the
  header's ARM9/ARM7 binaries only where GBATEK allows them (main RAM, or ARM7 WRAM
  for the ARM7); any other header boots nothing (`nds/boot.rs`).
- **The DS's 3D on the graphics card reads only what it was given.** Texture, palette,
  toon, fog, edge and capture lookups in the shaders are masked or clamped to their
  buffers; a polygon whose vertices would run past the list is skipped (iOS
  `NdsGpu3d.swift` `setScene`, web `nds/gpu3d.js`). A game rewriting the render
  registers on every line exports at most `GPU_LATE_MAX` (8) extra parts a frame
  (`nds/gpu3d/gpu3d.rs`), and iOS holds at most 256 MiB of scene buffers
  (`maxSceneBytes`): past that, or when a buffer cannot be had, the app draws the 3D
  on the CPU instead.
- **The desktop's settings file** (`dingbat.json`, `dingbat-desktop/src/config.rs`) is
  read by serde_json, which refuses nesting past 128.

### A link friend

- **Nothing of a different game crosses or boots until both players agree.** A friend
  whose ROM differs is asked about first ("Your friend is playing “TITLE”, a different
  game than you…"); until both say yes no ROM is sent or started on either side. The
  title is the cartridge header's, cleaned to printable ASCII, at most 16 characters.
  Web, iOS and desktop all ask.
- **A player's own state goes only to a friend on the same game, or after the yes.**
  The HELLO goes alone; the state (their save's names and progress) follows the
  friend's HELLO when it names this game, or the player's yes when it does not. A
  stranger on the code who is declined, or never answered, gets none of it. Proved
  under any messages the friend sends, in any order, in
  `tools/formal/WebState/LinkConsent.lean`; older builds, which send theirs with the
  HELLO, still link (`web/e2e/link-native.e2e.mjs` both ways).
- **A friend's game that came over is held for two hours after the last link that
  used it**, and only once this player has said yes to it (one that arrives first
  waits in memory), so linking again soon answers "have it" instead of taking it again (web
  `rbHoldRom` / `expireHeldRoms`, IndexedDB `linkrom:<id>`; iOS `LinkHeldRoms`,
  `Caches/link-held`). It is asked for by the identity the friend's hello names
  (length, CRC-32, FNV-1a) and its bytes are measured again before use; the question
  above is still asked every time. It is never a library game, cannot be opened or
  exported, and does not go to Drive. Expiry runs at launch and at each link; on the
  web it is also the first thing to go when storage runs out.
- **Sizes are capped before anything is allocated**: a ROM at `RB_ROM_MAX` (48 MiB), a
  state or re-sync state at `RB_STATE_MAX` (8 MiB), the same on iOS (`romMax`,
  `stateMax`). Chunks past an announced size are dropped. A session takes one HELLO
  and at most one ROM, and that only when the games differ and before the session
  starts, so a friend cannot pile up held ROMs or memory.
- **Messages too short for their kind are dropped whole** (`RB_MIN_LEN` on the web; iOS
  guards each read). Input frames far ahead of the session are ignored
  (`FEED_AHEAD_SLACK` in the rollback cores), so a friend cannot make one allocate.
- **Tested hostile**: `web/tests/link-fuzz.test.mjs` (80,000 seeded messages before and
  during a link), `rust/crates/dingbat-tests/src/bin/link_hostile_test.rs` (input frames, state fields, state size).
  The desktop's parser (`online_link.rs`) is fuzzed: `rust/tools/fuzz.sh link`
  plays the friend, sending anything in any order with the player's answers and the
  clock between, from seeds of two desktop links talking (same GBA game, same GB
  game, two games swapping ROMs). 444,273 inputs in ten minutes found nothing.
- **The signaling server cannot be swapped by a link.** `?signal=` is honoured only
  when the page itself runs on a local address (`NET_LOCAL_HOST`). The server limits
  rendezvous rate, sockets and rooms per address, an IPv6 /64 counting as one address
  in the Rust server (`web/signaling/`, `rust/crates/dingbat-signaling`). A client
  that stops reading is disconnected once 64 KiB wait for it.
- **One person cannot fill the server.** Beside the /64, the Rust server counts an
  IPv6 /48 (what a free tunnel broker hands out): 64 sockets, 32 open codes and 40
  goodbye notes a minute. A paired room lasts `PAIRED_TTL` (2 minutes; clients leave
  once WebRTC is up), so pairs with themselves cannot hold the room cap. It listens on
  127.0.0.1 unless `SIGNAL_BIND` says otherwise, and a peer other than the proxy is
  held to 8 sockets from its first byte. With the token broker on it will not start
  without `SIGNAL_ALLOWED_ORIGINS`, and its curl reads no `~/.curlrc`, speaks https
  only and gets none of the server's environment.

### Files and Drive

- **Zips**: an entry over `ZIP_ENTRY_MAX` (512 MiB) is refused before decompression,
  and decompression stops at the size the zip declares (web, desktop with its CRC
  checked; iOS decodes into a fixed buffer). The file a dingbat `info.json` calls the
  ROM must still be a game the app takes (`.nds` only with DS beta on), on web and iOS.
- **Names from Drive are not paths.** iOS refuses a game name that is empty, `.`, `..`,
  over 255 bytes, or holds a slash or a control character (`RomLibrary.validName`). On
  the web names are IndexedDB keys.
- **What reaches the page is built as text.** Save-state labels and pictures from Drive
  go through `cleanStateMeta` (a picture must match `STATE_THUMB_URL`, a base64
  `data:image/` URL); announcements are
  set with `textContent`; no `innerHTML` takes outside data.
- **A different game under a name already in the library** is asked about (Replace or
  Keep both), or numbered when a sync finds it, so it never runs against another
  game's save.
- **Drive tokens on iOS** are in the Keychain (`TokenVault`, this device only), not in
  the app's files.
- **iOS reads no opened file over 528 MiB** (the largest DS ROM and a zip's box art;
  `SheetFiles.maxBytes`), checked by size before the bytes are read.
- **A `.state` opened from outside the iOS app** (Files, AirDrop, share sheet) asks
  before it replaces the running game.
- **The save webhook takes `http:` only for a LAN host** (loopback, `.local`, RFC 1918,
  IPv6 unique- and link-local; web `isLanHost`, iOS `SaveWebhook.allowed`), typed or
  synced from Drive; anything else must be https.
- **Links in `status.json`** (announcements and the required update) are followed on
  iOS only when https.

### The web page

- **Content-Security-Policy** in a `<meta>` on `index.html`, `embed.html` and
  `oauth-callback.html`, written and checked by `tools/csp.mjs`: scripts only from the
  site, the inline ones by hash, and Google's sign-in library; no inline handlers; no
  other origin's images or frames. Checked by a unit test, by the deploy after its last
  rewrite of the page, and by every browser suite (a refusal is a page error).
- `'unsafe-eval'` sits beside `'wasm-unsafe-eval'` because iOS 15's Safari knows only
  the former and refuses to compile the core without it. Injected scripts and handlers
  are still refused; the app itself uses no `eval`.
- **Framed by another site, the app does not start** (`framedByOtherSite`, top of
  `index.js`): the page shows only an "Open dingbat" link, since Pages cannot send
  `frame-ancestors`. Its own origin may frame it; `embed.html` is meant to be framed.
- **Only the app is deployed.** The Pages deploy deletes the test, bench and dev pages
  (`bench/`, `lattest.html`, `signaling/`, the tests) before uploading: on the site's
  origin they would share the players' storage and service worker, with no CSP.

### Builds

- **What players are offered is built from scratch.** The Pages deploy restores no
  cache (any job on main can write one, and test.yml's run third-party code): it
  installs Emscripten and fetches the crates (checked against `Cargo.lock`) each time.
  The signaling server's binary, which goes on the host holding the Google client
  secret, is built without a cache too.
- **What is fetched is checked against a pin**, so a moved tag or a swapped
  download fails the build:
  - every action (`actions/*` and `rust-cache`) by commit, its tag in a comment
    (the Pages upload's two steps are written out, as `upload-pages-artifact`
    names `upload-artifact` by tag inside itself);
  - the Lean toolchain by sha256 (lean.yml, no elan; a `lean-toolchain` bump
    fails until the pin follows);
  - emsdk by commit (`install-emsdk.sh`, on a cache hit too);
  - libdatachannel and mbedTLS by commit (both `build-webrtc.sh`); their trees pin
    the submodules;
  - the SDL tarball (`build-sdl3.sh`) and the Windows smoke test's Mesa by sha256;
  - the Windows cross-build's `rust` image by digest.
- **The locked crates are audited**: rust.yml's `audit` job runs a fixed
  `cargo-audit` over `rust/Cargo.lock` against RustSec's advisories.
- **Signing keys stay out of git**: `.gitignore` covers `*.p12`, `*.p8`,
  `*.mobileprovision`, `AuthKey_*` and `.env`.

## Open

- **Room codes are typed by the players** (at least three letters or digits), so a
  stranger can sit on a likely one. The different-game question covers a squatter with
  another game, not one with the same game. Random codes plus a short confirmation phrase
  both screens show would close it.
- **`connect-src` allows any `https:` address**, because the save webhook posts to any
  address the player (or Drive) sets. Removing the webhook lets that shrink to Google's
  hosts and the signaling server.
- **The desktop's online link** does not bind to loopback only. Desktop builds are not
  published now.
- **ROMs and battery saves are fuzzed on the Rust core only**
  (`rust/tools/fuzz.sh gbrom|gbarom|ndsrom|gbsave|gbasave`: each ROM or save
  booted and run a few frames, a panic the finding). `ndsrom`
  starts from a made-up header (no DS ROMs in the repo) and runs one frame.
- **A first-visit Update in Chrome may stall for about 30 s**: the Updating card's
  picture request can restart the old service worker mid-swap. Seen only under
  Playwright's DevTools (`web/e2e/sw-updates.e2e.mjs` stops the worker there); not
  checked in a plain Chrome.
- **Linux WebKitGTK** sends a service worker's `only-if-cached` requests to the network,
  so it would download every asset on install. No browser the app targets uses it.
