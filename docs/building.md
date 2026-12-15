# Building

Most people should use [dingbat.gg](https://dingbat.gg). The desktop app is built from
source, as below, and has no published binaries. These instructions are for working on
dingbat.

## Web / WebAssembly

```sh
rust/web-em/build.sh # the Rust core -> web/em.{js,wasm}, web/nds/nds.{js,wasm}
python3 web/serve.py # serves web/ on http://localhost:8765
```

The site runs the Rust core alone. The build needs Emscripten on PATH,
[rustup](https://rustup.rs), `rustup target add wasm32-unknown-emscripten`, and
`cargo fetch --locked` in `rust/` once (it builds offline).

`serve.py` sends `Cross-Origin-Opener-Policy: same-origin-allow-popups` (required for
the Google Drive sign-in popup) and `Cache-Control: no-store`. The service worker caches
aggressively and stamps a `CACHE_VERSION`; if a change does not appear, hard-reload or
unregister the worker before assuming the build failed.

Online play needs a signaling server for room codes. `node web/signaling/server.js` needs
nothing built and is what local development and the end-to-end tests use; the one to
deploy is `rust/crates/dingbat-signaling` ([dev/signaling-deploy.md](dev/signaling-deploy.md)).
`web/signaling/server.nim` is a third build of the same protocol, run by CI's
signaling test.

## iOS

The app runs the Rust core alone: [dev/ios-app.md](dev/ios-app.md).

## Native

The desktop app is Rust (`rust/crates/dingbat-desktop`), on the Rust core. It needs
[rustup](https://rustup.rs), [SDL 3](https://www.libsdl.org/) found by `pkg-config`, and a
C++ compiler (Dear ImGui is vendored in `rust/vendor/cimgui` and built by `build.rs`).

```sh
cd rust && cargo fetch --locked   # once; builds run offline
cargo build --profile desktop -p dingbat-desktop --bin dingbat   # -> rust/target/desktop/dingbat
```

macOS: `brew install sdl3 pkgconf`. Linux: `libsdl3-dev libgl1-mesa-dev` (Ubuntu 25.04+,
Debian 13+), `SDL3-devel mesa-libGL-devel` (Fedora 42+), `sdl3` (Arch); older distros build
it with `.github/scripts/build-sdl3.sh /usr/local` (as root). A dev build links SDL 3
dynamically; `--features static-sdl` links `libSDL3.a` (the packaged builds, whose SDL
comes from `build-sdl3.sh`). `--features online` adds the online link
(`.github/scripts/build-webrtc.sh deps/webrtc` first). The `desktop` profile is release with
`panic = "unwind"`: a core that panics closes its game, not the app.

## Windows (cross-compiled)

```sh
docker build --platform linux/amd64 -t dingbat-win-cross \
  -f tools/docker/windows-cross/Dockerfile .github/scripts
(cd rust && cargo fetch --locked)
docker run --rm --platform linux/amd64 \
  -v "$PWD":/src -v "$HOME/.cargo/registry":/usr/local/cargo/registry -w /src \
  dingbat-win-cross sh -c \
  '.github/scripts/build-webrtc.sh deps/webrtc --mingw && tools/docker/windows-cross/build.sh'
```

Produces a self-contained `dist/windows/dingbat.exe` (SDL 3 and the mingw C++ runtime
linked statically, the icon from `tools/docker/windows-cross/dingbat.rc`). A different
SDL 3 build can be substituted at runtime with `SDL_DYNAMIC_API=C:\path\to\SDL3.dll`.

## CI

`.github/workflows/`: `rust.yml` (the core's tests and ROM suites on Linux, macOS and
Windows, fuzzing, the signaling server, the reference traces: [dev/rust.md](dev/rust.md),
"CI"; the suites: `tests/README.md`), `test.yml` (the web app's unit tests, type check
and browser tests on the web core built as the deploy builds it, the DS test ROMs, and
the desktop app driven under Xvfb),
`deploy-pages.yml` (wasm build to GitHub Pages on push to main; the version, and so
the web app's Update offer, moves only when a hash of what the app runs does),
`build-artifacts.yml` (the desktop builds, `workflow_call` only), `build.yml`
(calls it on every push and PR, to check they build; nothing is published). The macOS and
Linux builds run on every push; the Windows build and its smoke run only when Build is
started by hand (`gh workflow run Build`). Linux builds on `ubuntu-22.04` for its glibc
floor. All three build a static SDL 3 from source (`.github/scripts/build-sdl3.sh`,
cached): Homebrew's `sdl3` and SDL's mingw devel package ship no `libSDL3.a`, and Ubuntu
22.04 has no SDL 3 package.
