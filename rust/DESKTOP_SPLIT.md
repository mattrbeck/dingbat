# Desktop front end (F3): bindings, rules, split

> A record of the port from Nim, kept because code comments cite its rules
> and sections. The Nim source it maps from is in git at c9e2911a. The
> conventions as they stand are in [docs/dev/rust.md](../docs/dev/rust.md).

Row F3 of `PHASE2_SPLIT.md`: `src/dingbat.nim` and `src/dingbat/frontend/*.nim`,
the desktop tests and `web/signaling/server.nim`. Every bucket below follows
`PHASE2_BRIEF.md` and `PORTING.md`; this file adds what is particular to the
desktop. Nothing here may open a window: no agent runs `dingbat`, a
`gui_driver` build, `tests/desktop_gui_test.sh` or `.github/scripts/smoke-desktop.sh`.

## What is there

- `crates/dingbat-desktop`: lib (one module per front-end Nim file,
  `src/<stem>.rs`), bin `dingbat` (`src/main.rs` + `src/app_*.rs` =
  `src/dingbat.nim`), the desktop tests as bins (`src/bin/desktop_*_test.rs`,
  `online_peer.rs`), bin `desktop_smoke`, `build.rs`, and `src/sys/` (the only
  `unsafe`). Every module is a placeholder except `sys/`'s start and
  `desktop_smoke`.
- `crates/dingbat-signaling`: bin `dingbat-signaling` (placeholder).
- `tools/gen-cimgui`: the one-off bindgen run that wrote `sys/cimgui_*.rs`.

Features (Cargo.toml says the same):

| Feature | What | Nim equivalent |
|---|---|---|
| `imgui` | Dear ImGui + cimgui compiled from `rust/vendor/cimgui` (imguin's copy) | `import imguin/cimgui` |
| `sdl` | SDL 3 (sdl3-sys, system library), ImGui's SDL 3 backend, the presenter (Metal on macOS, OpenGL 3 elsewhere) | `import sdl3`, presenter.nim |
| `gui` (default) | both: the app | the app build |
| `opengl` | the OpenGL presenter on macOS too, so `presenter_gl.rs`/`sys/gl.rs` compile here | (the Nim drew with GL on macOS before Metal) |
| `online` | `rtc_shim.c` + `deps/webrtc/lib/libwebrtcdc.a` | rtc.nim (the Nim refuses to build without the library) |
| `gui_driver` | `-d:gui_driver` | same |
| `test_harness` | forwards to dingbat-core | `-d:test_harness` (build-tests.sh builds every desktop test with it) |

Builds that work now (from `rust/`, one at a time, `-j 4`):

```
cargo check -p dingbat-desktop                                    # the app config
cargo check -p dingbat-desktop --no-default-features --features test_harness --bins   # headless tests: no SDL, no ImGui
cargo check -p dingbat-desktop --no-default-features --features imgui,test_harness --bins  # desktop_modal_test's config
cargo check -p dingbat-desktop --features opengl                  # the GL presenter on a Mac
cargo build --profile testrel -p dingbat-desktop --bin desktop_smoke && target/testrel/desktop_smoke
cargo check -p dingbat-signaling
```

`desktop_smoke` links SDL 3 (Homebrew 3.4.20), ImGui, the SDL 3 backend and
the Metal presenter; runs SDL on the dummy video and audio drivers (no
window), draws and closes a modal notice with Escape as
desktop_modal_test does, checks the font, shuts down: 10/10 PASS.

## Binding decisions

- **SDL 3: `sdl3-sys` 0.7.4** (headers of SDL 3.4.22), default features: it
  finds and links the system SDL through pkg-config (Homebrew's 3.4.20 here,
  `-L/opt/homebrew/lib -lSDL3` with an rpath). Never built from source. SDL
  adds API only in minor releases, so 3.4.22 headers against a 3.4.20 library
  are fine. `-d:macdist`'s static link (nim.cfg) is not done yet: a later
  `macdist` feature using sdl3-sys's `link-static` with CI's own libSDL3.a.
- **Dear ImGui: imguin's own sources, vendored and compiled by `build.rs`**
  with the `cc` crate: `cimgui.cpp` and ImGui 1.92.4 (docking branch, as
  imguin ships it), copied from imguin 1.92.4.0 (dinau/imguin 8a528222,
  `imguin/private/cimgui`) into `rust/vendor/cimgui` with their licences:
  only the files the build compiles or includes. imguin's defines (`ImDrawIdx=unsigned int`,
  `IMGUI_IMPL_API=extern "C"`). So the Rust app runs the very ImGui the Nim
  app does, and the vendored Metal backend, written against 1.92.4's texture
  API, fits it. Declarations are pregenerated (bindgen 0.72, libclang from the
  Command Line Tools) into `sys/cimgui_types.rs` (every type, constant and
  layout assertion) and `sys/cimgui_fns.rs` (all ~1,500 functions; private to
  `sys`). Checked in, so no build needs libclang. Regenerate only if imguin
  changes: `rust/tools/gen-cimgui/src/main.rs` has the command.
  Rejected: `dear-imgui-sys` 0.23 (ImGui 1.93.1 WIP: a different ImGui than
  the Nim's, and its own build), `imgui-sys` (1.89, before 1.92's texture
  API), bindgen in `build.rs` (needs libclang on every Linux runner), hand
  declaring `ImGuiIO`/`ImGuiStyle` (100+ fields each).
  What did not work at first: bindgen pulled macOS's `FILE`/`__sFILE` (for
  `ImFileHandle`) and the `va_list` functions into the file; both are now
  blocklisted (`FILE` is opaque, so the file is the same on Linux).
- **Renderers.** macOS: `build.rs` compiles `native/presenter_metal.mm` and
  `native/vendor/imgui_impl_metal.mm` (`-fobjc-arc`); the Nim app compiles
  the same files from there.
  Linux/Windows (and `opengl`): ImGui's `imgui_impl_opengl3.cpp`; the GL 3.3
  functions presenter_gl.nim calls are loaded in `sys/gl.rs` through
  `gl_get_proc_address` (SDL_GL_GetProcAddress), as glad does.
- **stb_image** (the logo PNG in, screenshots and `--capture` out): `png.rs`,
  pure Rust on `miniz_oxide` (8-bit RGBA/RGB decode, 8-bit RGB encode). Files
  differ byte-wise from stb_image_write's (another deflate); everything that
  reads them decodes pixels (smoke-desktop.sh, desktop_gui_test.sh's shot.py).
- **Zip.** The app needs none: game_load.nim reads zips itself over
  `inflate_bound` (already in the core). Only two tests write zips (zippy):
  D3 writes `src/bin/support/zip_writer.rs` on `miniz_oxide`, laid out as
  zippy's writer lays them out (deflated entries, zip64 sizes), so the
  reader's zip64 path stays covered. H2's runner had not chosen yet.
- **WebRTC.** Feature `online`: `rtc_shim.c` compiled, `libwebrtcdc.a` linked
  (`DINGBAT_WEBRTC_PREFIX` = `-d:webrtc_prefix`); the build fails without the
  library, as rtc.nim's `{.error.}` does. Without the feature `sys/rtc.rs` is
  a set of safe stubs with the same signatures that fail like an unreachable
  network (create/open -1, no events, not open, send -1, close a no-op), so
  `rtc.rs` and `online_link.rs` are one code path: the Link Cable window's
  Online tab then shows the existing "can't reach the linking server" path.
  The Nim has no "unavailable" text to copy. The two online test bins build
  either way (type-checkable here) and pass only with the feature.
- **Sockets.** L2's `NetLink` takes a `std::net::TcpStream`. link_cable uses
  `socket2` (SO_REUSEADDR / SO_EXCLUSIVEADDRUSE before bind, the non-blocking
  connect) and hands over `TcpStream::from(socket)`. `selectRead`/`selectWrite`
  with a 0 timeout and `SO_ERROR`: `sys/net.rs` (`poll` via `libc`).
- **File locks** (game_lock.nim): std's `File::try_lock` is flock
  `LOCK_EX|LOCK_NB` on Unix and `LockFileEx` on Windows, and std opens with
  `O_CLOEXEC`: no `unsafe` needed.
- **CoreFoundation** (window_restore.nim): `sys/cf.rs`, extern declarations
  and a framework link.
- **JSON** (online_link's std/json): `serde_json::Value`. **std/sysrand**:
  `getrandom`. **std/random**: nothing depends on its exact sequence; use a
  small xorshift where the Nim calls `rand`.
- **Signaling server**: `tokio` (current-thread runtime + `LocalSet`, which is
  asyncdispatch's single-threaded interleaving: `asyncCheck` ->
  `spawn_local`, `sleepAsync` -> `sleep`, the module tables -> `thread_local!`),
  `sha1_smol` (the WebSocket accept key), `serde_json`, a hand-written base64,
  curl through `std::process::Command` (osproc, as the Nim). D5 adds these to
  `dingbat-signaling/Cargo.toml`.

Dependencies already in `dingbat-desktop/Cargo.toml` (nobody else edits it;
ask in your report if you need another): sdl3-sys, serde_json, getrandom,
socket2, libc (unix); build: cc, pkg-config.

## The binding layer (`src/sys/`)

`lib.rs` has `#![deny(unsafe_code)]` with `#[allow(unsafe_code)] pub mod sys;`;
every bin has `#![forbid(unsafe_code)]`. So front-end code cannot call a raw C
function: the compile error is the cue to add a wrapper. Each `unsafe` block
in `sys/` has a `// SAFETY:` line.

**Names.**
- ImGui: the **C name**, as the Nim calls it: `igBegin`, `igMenuItem_BoolPtr`,
  `ImGuiIO_AddKeyEvent`. imguin's aliases become the C name they import
  (`ImGui_Impl_opengl3_Init` -> `ImGui_ImplOpenGL3_Init`). Constants and types
  are C names from `cimgui_types.rs`: imguin's `ImGui_Key_Escape` ->
  `ImGuiKey_Escape`, `ImGui_WindowFlags_AlwaysAutoResize` ->
  `ImGuiWindowFlags_AlwaysAutoResize`, `ImGui_Col_ButtonHovered` ->
  `ImGuiCol_ButtonHovered` (drop the `_` after `ImGui`). Flag constants are
  `c_uint`, parameters `c_int`: where the Nim writes `cint(X)`, write `X as i32`.
- SDL: the **Nim sdl3 package's name in snake case** (PORTING's camelCase
  rule): `createWindow` -> `create_window`, `getWindowSizeInPixels` ->
  `get_window_size_in_pixels`, `metal_CreateView` -> `metal_create_view`,
  `glSetAttribute` -> `gl_set_attribute`. Types and constants are sdl3-sys's C
  names: `Event` -> `SDL_Event`, `EVENT_QUIT` -> `SDL_EVENT_QUIT`,
  `WINDOW_RESIZABLE` -> `SDL_WINDOW_RESIZABLE`, `KMOD_GUI` -> `SDL_KMOD_GUI`.
  The Nim's `HINT_*` strings are `&str` consts of the same name in `sys/sdl.rs`.
  Union members: `event.key.key` -> `event.key().key` (`EventExt`, one method
  per member, added as needed; each checks the event's type and panics on
  another kind). A text event is pushed with `push_text_input`; `push_event`
  refuses any other event that carries a pointer.
- Own C code (`dbmtl_*`, `dbn_*`, `rtc*`, CF, objc): the C name.

**Arguments** stay in C order; every argument the C function has is passed
(PORTING rule 5), except where this table says:

| C parameter | Wrapper parameter |
|---|---|
| `const char*` | `&str` (`cstr()` stops at a NUL, as C reads `cstring(s)`) |
| `const char*` the Nim passes `nil` to sometimes | `Option<&str>` |
| printf `fmt, ...` | the finished text: `igText(&format!("FPS: {:.1}", fps))`; the wrapper passes it as `"%s"`. Match C's formatting exactly; a Nim literal's `%%` is `%` |
| `text_end` (an end pointer into the same text) | dropped (every Nim call passes nil) |
| `bool*` | `&mut bool`, or `Option<&mut bool>` where the Nim passes nil |
| `char* buf, size_t size` | `&mut [u8]` (NUL-terminated contents) |
| `ImVec2* pOut` | returned (`igGetWindowSize() -> ImVec2`): take the "returns ImVec2" branch of the Nim's `when compiles(...)` |
| `var cint` / `int*` out | `&mut i32` |
| a pointer C returns and keeps owning (`ImGuiIO*`, `ImGuiStyle*`, `ImFont*`, `ImGuiViewport*`, `ImDrawList*`) | `CPtr<T>` (Copy; derefs to `T`), `Option<CPtr<T>>` where it can be NULL |
| something the app creates and must destroy (`SDL_Window*`, `SDL_GLContext`, `SDL_MetalView`, `SDL_Gamepad*`, `SDL_Joystick*`, an audio stream, an ImGui image's texture) | an owning type that destroys it when dropped (`Window`, `GlContext`, `MetalView`, `Gamepad`, `Joystick`, `pr::UiTexture`), passed by `&` |
| callback + user data the Nim passes as nil | dropped: the wrapper passes NULL. A callback the app does use has a typed wrapper (`attach_virtual_gamepad`, `ImDrawList_AddResetRenderState`) |
| any other raw pointer | stays in `sys/`; a function that needs one is `unsafe fn` |
| a returned `const char*` | `String` (Nim `$p`) |

`CPtr<T>`: `let mut io = igGetIO_Nil(); io.DisplaySize = ...` reads and writes
through the pointer each time. Never keep a `&`/`&mut` taken from one across a
call into C.

**Who writes which `sys/` file.**

| File | Owner | What |
|---|---|---|
| `mod.rs`, `cimgui_types.rs`, `cimgui_fns.rs` | (architect; frozen) | `CPtr`, `cstr`, `from_cstr`; generated declarations |
| `imgui.rs`, `sdl.rs`, `imgui_sdl3.rs` | D1 | every ImGui and SDL wrapper the Nim calls (lists below) |
| `extra_d2.rs` ... `extra_d6.rs` | that bucket | a wrapper D1 has not written yet when you need it (grep `sys/` first; if two buckets race to the same one, the later deletes its copy) |
| `metal.rs`, `gl.rs`, `objc.rs`, `cf.rs` | D2 | presenter_metal.mm, GL loader + ImGui GL backend, gui_driver's objc, window_restore's CF |
| `audio.rs` | D3 | the SDL audio stream fed from the core's queue |
| `net.rs` | D4 | poll/select and the socket options std lacks |
| `rtc.rs` | D5 | libdatachannel + rtc_shim.c, and the stubs |

`extra_dN.rs` are re-exported from both `sys::imgui` and `sys::sdl`, so
front-end code always imports just `use crate::sys::imgui::*;` /
`use crate::sys::sdl::*;`. D1's first job is the complete lists:
ImGui (~125): `grep -ohE "\b(ig[A-Z][A-Za-z_0-9]*|Im[A-Z][A-Za-z]*_[A-Za-z_0-9]+|ImGui_Impl[A-Za-z0-9_]+)\(" src/dingbat.nim src/dingbat/frontend/*.nim tests/desktop_modal_test.nim | sort -u`;
SDL (~60): the names those files call that `~/.nimble/pkgs2/sdl3-1.1-*/sdl3.nim`
defines, plus common/audio_out.nim's (D3 wraps those in `audio.rs`).

## State and ownership rules

1. **The app is one struct.** `pub struct App` in `main.rs`: AppState's fields
   in order, then every module-level `var` of dingbat.nim (capture_after,
   capture_path, present_count, emu_fps, lcd_resp, rumble_on/flip/last_pulse,
   gbx_frame_ticks, nds_frame_ticks, frame_ticks, ui_base_style, input_log
   (an `Option<File>`), input_log_open/frame/mask, gba_changed_unuploaded,
   imgui_skipped, controllers, held, no_ds_keys, fps_frames/us/last_time/second,
   pending_title, and under `gui_driver` link_stop_at/said). `main()` builds it
   (`var app: AppState` -> a local) and passes `app: &mut App` as the first
   parameter of every dingbat.nim proc. Nim `app.x` stays `app.x`; a bare
   global (`held`) becomes `app.held`. D6 writes `App` and the macros of rule 3
   FIRST and lands them before anything else in main.rs; D2 and D4 write their
   app_*.rs against it.
2. **Front-end module globals** (util's `ui_scale`, presenter's
   `frame_pw/frame_ph/metal_view`, presenter_gl's GL objects, rtc's
   `net_ready`, online_link's `peers_pc/peers_dc/sigs`, gui_driver's) are
   process-wide: `thread_local!` with `Cell`/`RefCell` in that module, read
   and written through small `fn`s (`ui_scale()`, `set_ui_scale(v)`).
   gui_driver's rumble counter is written from an SDL callback: thread_local
   for that reason too.
3. **Machines have one owner.** The core link sessions own their machines
   (L1/L2, written at the top of `gb/link.rs` and `gba/link.rs`:
   `Link.cores: Vec<Box<Gba>>`, `NetCore.gba: Box<Gba>`, a rollback session
   owns its `Link`). So where the Nim hands the app's core to a link and keeps
   its own ref (link_cable's `begin_handshake`, `linked_now`, the online
   session's `started`), the Rust moves it out of `app.gba_emu`
   (`Option<Box<Gba>>`) into the link, and where the Nim drops the link moves
   it back. Every read of "the app's core" goes through two macros in
   main.rs, `gba_emu!(app)` / `gb_emu!(app)` -> `Option<&mut Gba>` /
   `Option<&mut Gb>`, which look in `app.gba_emu`, then the pending handshake,
   `app.netlink`, and the online session's local core. Nim `app.gba_emu != nil`
   -> `gba_emu!(app).is_some()`; `app.gba_emu.apu.turbo` ->
   `gba_emu!(app).unwrap().apu.turbo`. Being macros, they borrow only those
   fields, so other `app.` fields stay usable in the same statement.
   `app.nds` (an `NdsGame`) is never shared: a plain `Option<NdsGame>`.
4. **A Nim ref held in two places loses the second.** Fields that alias
   something the app owns do not exist in Rust; the procs that used them take
   it as a parameter right after the object (PORTING rule 3):
   - `Config` (app.cfg; also fe.cfg, ce.cfg, bios.cfg, controller.cfg,
     keybindings.cfg, ...): `cfg: &mut Config`.
   - `FileExplorer` (app.fe; also ce.fe, bios.fe): `fe: &mut FileExplorer`.
   - `GbaDebug.gba`, `GbDebug.gb`: `gba: &mut Gba` / `gb: &mut Gb`.
   - `CheatsWidget.engine` (the core's `cheats`): `engine: Option<&mut CheatEngine>`.
   - `LinkCable.pending_gba`: gone; procs that begin or drop a handshake take
     the app's slot `gba: &mut Option<Box<Gba>>` and move the core in or out.
     `gba != lc.pending_gba` ("another game under the handshake") becomes "the
     slot holds a core again" (a game was loaded meanwhile).
   - online_link's `Peer`/`Sig` (in the module tables and in the link):
     `Rc<RefCell<Peer>>`, `Rc<RefCell<Sig>>`.
5. **Closures that reach back into their owner become a host trait.**
   OnlineLink's `hooks`, SaveStatesWidget's `on_open/on_save/on_load/on_delete`,
   CheatsWidget's `on_change`, ConfigEditor's `live_sync`. The module that
   defines the object defines `trait <Type>Host` with one accessor and one
   method per hook; the procs that call a hook (and the module's procs that
   lead to them) take `h: &mut dyn <Type>Host` in place of the object:
   - `OnlineHost`: `fn ol(&mut self) -> &mut OnlineLink`; `ol.status` ->
     `h.ol().status`; `ol.hooks.capture()` -> `h.capture()`.
   - `SaveStatesHost::w()`, `CheatsHost::w()` (+ `engine()`),
     `ConfigEditorHost::parts() -> (&mut ConfigEditor, &mut Config, &mut FileExplorer)`.
   - A hook the Nim tests for nil (`if ol.hooks.log != nil`) gets
     `fn has_log(&self) -> bool` (default false): `if h.has_log()`.
   - Re-take the accessor after each hook call (the hook may change it).
   The app implements all four (D6, in main.rs / app_online.rs); the online
   test's per-side struct and online_peer implement `OnlineHost` (D5).
6. **Exceptions** the front end catches (`except CatchableError`, `OSError`,
   `NetLinkError`, `StateError`) are `Result`s; the core's error types are the
   core's.
7. **Strings**: text is `String`; ROM, state and save bytes are `Vec<u8>`.
8. **Platform branches**: `when defined(macosx)` -> `#[cfg(target_os = "macos")]`,
   `windows` -> `#[cfg(windows)]`; translate the Windows branches too (they
   are not built here). `when defined(gputime)` and other probes: drop with
   `// PORT: dropped`.
9. **Audio.** The Rust core's `common/audio_out.rs` is a queue, not a device:
   the GB/GBA APUs and nds_game read `audio_queued()` for pacing and spin in
   `while audio_queued() > BACKSTOP: audio_wait(1)`, which only ends if
   something drains it. D3 adds to `audio_out.rs` (additive, reported):
   `audio_format()`, an open counter (so the desktop sees a core reopen the
   queue), and `audio_take_f32_upto(n)` / `audio_take_s16_upto(n)` (which
   notify `DRAINED`). `sys/audio.rs` opens the SDL device stream at the
   core's format and rate (and `HINT_AUDIO_DEVICE_SAMPLE_FRAMES` = "128", as
   the Nim) with a get-callback that takes exactly what the device asks for.
   The queue's depth is then what SDL's stream depth was in Nim.
10. **desktop_modal_test's font check** scanned the Nim UI sources at compile
    time; the Rust test scans the Rust ones (dingbat-desktop's `src/` and the
    core files whose messages reach the UI) at run time from
    `env!("CARGO_MANIFEST_DIR")`, skipping `println!`/`eprintln!` arguments
    and raw strings (shaders). `// PORT:` it.

## Tests

- Bins in `dingbat-desktop/src/bin/` (stem of the Nim file), `#![forbid(unsafe_code)]`,
  output byte-identical to the Nim's. Shared helpers: `src/bin/support/<name>.rs`
  pulled in with `#[path]`.
- The Nim binaries are already built in the worktree root
  (`./dingbat_desktop_{input,lifecycle,modal,nds,netlink,persist,settings}_test`):
  compare against those. The online test is not built here (no deps/webrtc).
- Build: `cargo build --profile testrel -p dingbat-desktop --no-default-features
  --features test_harness --bin <name>`; the modal test with
  `--features imgui,test_harness`.
- External needs: netlink test: `tests/roms/linktest.gba`, loopback ports
  47930+; nds test: `~/.cache/dingbat-nds/roms` (read-only; skipped without);
  online test: node (`web/signaling/server.js`) and `--features online`.

## Buckets

Nim line counts; the rows are within ~20% of each other. "Owns" = the only
bucket that writes the file.

| Id | Nim | Rust (owns) | Lines | Needs first | Notes |
|---|---|---|---|---|---|
| D1 | `util`, `notice`, `held_input`, `general_widget`, `video_widget`, `file_explorer`, `bios_selection`, `cheats_widget`, `save_states_widget`, `keybindings_widget`, `controller_widget`, `config_editor`; tests `desktop_modal_test`, `desktop_input_test` | those `src/<stem>.rs`; `sys/imgui.rs`, `sys/sdl.rs`, `sys/imgui_sdl3.rs`; the two bins | 1574 + 470, plus ~190 wrappers | C1 (`config.rs`) for the widgets | LAND FIRST: the wrappers, then `held_input`, `util`, `notice`. Defines `SaveStatesHost`, `CheatsHost`, `ConfigEditorHost`. |
| D2 | `present_shader`, `presenter`, `presenter_gl`, `gb_debug`, `gba_debug`, `gui_driver`, `window_restore`; dingbat.nim 930-1193 (Screenshots, render_game ...); test `desktop_settings_test` | those `src/<stem>.rs`, `src/png.rs`, `src/app_render.rs`; `sys/metal.rs`, `sys/gl.rs`, `sys/objc.rs`, `sys/cf.rs`, `sys/extra_d2.rs`; the bin | 1758 + 264 + 407 | D1 wrappers; D6 `App` for app_render.rs; C1 for the test | Check GL with `--features opengl`. gui_driver can be compiled, never run. |
| D3 | `game_load`, `nds_game`, `persist`, `game_lock`; tests `desktop_lifecycle_test`, `desktop_persist_test`, `desktop_nds_test` | those `src/<stem>.rs`, `sys/audio.rs`, `sys/extra_d3.rs`, `src/bin/support/zip_writer.rs`; the three bins; the additive `audio_out.rs` functions in dingbat-core | 985 + 1066 | C2 (`rewind.rs`, `nds/rewinding.rs`) for the nds test | Can start at once (no SDL/ImGui). `desktop_persist_test` re-runs itself as a child (`--hold-lock`). |
| D4 | `link_cable`; dingbat.nim 1194-1595 (notices, render_imgui) and 1926-2125 (Network link); test `desktop_netlink_test`; `web/signaling/server.nim` | `src/link_cable.rs`, `src/app_ui.rs`, `src/app_netlink.rs`, `sys/net.rs`, `sys/extra_d4.rs`; the bin; `dingbat-signaling` (adds its deps) | 398 + 602 + 567 + 837 | L2 (`gba/netlink.rs`, `netcore.rs`); D6 `App` + D1 wrappers for the app_*.rs | link_cable and its test can start at once. |
| D5 | `online_link`, `rtc`; tests `desktop_online_link_test`, `online_peer` | `src/online_link.rs`, `src/rtc.rs`, `sys/rtc.rs`, `sys/extra_d5.rs`; the two bins | 1905 + 203 + 434 | L1 (`linkproto`, `linksync`, `gb/link`, `gb/rollback`), L2 (`gba/link`, `gba/rollback`) | Defines `OnlineHost`. Check the `ReplayMute` cursors against what L1/L2's sessions offer for muting replays (`replaying`); a missing core hook is a core gap to report. Only the stub path is verifiable here. |
| D6 | dingbat.nim 1-245, 246-929, 1596-1925, 2126-2360, 2361-2980 | `src/main.rs`, `src/app_load.rs`, `src/app_input.rs`, `src/app_online.rs`, `sys/extra_d6.rs` | 2114 | everything above to finish; `App` first | LAND `App` + `gba_emu!`/`gb_emu!` FIRST (rule 1, 3). Implements every host trait. Never run the app. |

Order: D1's wrappers and D6's `App` first (a day's head start is enough);
D3, D4's link_cable and D5's online_link need no GUI and start at once; the
`app_*.rs` sections and `main()` compile last. All of it also waits on the
core buckets named in "Needs first" (C1's `config.rs` is still a placeholder;
L1/L2 and C2 are being written).

## Risks

- `cimgui_types.rs` was generated on LP64 macOS; Linux x86_64/arm64 has the
  same layouts (its compile-time layout asserts would catch a difference).
  Windows (LLP64, different enum signedness) is unverified and unbuilt.
- Linux cannot be built here (no Linux std target, no libGL); `opengl` only
  proves the GL code compiles. The OpenGL backend's link on Linux, and SDL
  from `/usr/local` without a `.pc` file, are untested.
- The online link's real FFI (`sys/rtc.rs` against `rtc_shim.c`) cannot be
  compiled or run here until `deps/webrtc` is built
  (`.github/scripts/build-webrtc.sh`: cmake and a download).
- Audio needs the additive core API above; without it the APUs' backstop
  loops never end on the desktop.
- Rules 3-5 (moved machines, dropped alias fields, host traits) are the
  largest departures from line-for-line in the phase; each site gets a
  `// PORT:`. A mistake there is a borrow error or a panic, not a silent
  difference.
- No agent can run the app or a window: beyond compile, `desktop_smoke` and
  the headless tests, the GUI (desktop_gui_test.sh, smoke-desktop.sh) needs
  Matt or a CI runner with a display.
- A workspace-wide `cargo build`/`check` now builds the desktop app (needs
  SDL 3 and a C++ compiler), and feature unification would give it
  dingbat-tests' `test_harness` core. Build the app with `-p dingbat-desktop`
  alone.
