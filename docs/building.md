# Building

Most people should use [dingbat.gg](https://dingbat.gg). The desktop app is built from
source, as below, and has no published binaries. These instructions are for working on
dingbat.

## Web / WebAssembly

```sh
nimble wasm          # the Nim core -> web/em.js + web/em.wasm
OUT=web/rust rust/web-em/build.sh  # the Rust core -> web/rust/
python3 web/serve.py # serves web/ on http://localhost:8765
```

The site runs the Rust core, and the Nim one when Settings > General > Advanced > Rust
core is off or `web/rust/` is missing. Both need Emscripten on PATH. The Rust build also
needs [rustup](https://rustup.rs), `rustup target add wasm32-unknown-emscripten`, and
`cargo fetch --locked` in `rust/` once (it builds offline).

`serve.py` sends `Cross-Origin-Opener-Policy: same-origin-allow-popups` (required for
the Google Drive sign-in popup) and `Cache-Control: no-store`. The service worker caches
aggressively and stamps a `CACHE_VERSION`; if a change does not appear, hard-reload or
unregister the worker before assuming the build failed.

Online play needs a signaling server for room codes: Node and zero-dependency Nim
implementations live in `web/signaling/`, a Rust one in `rust/crates/dingbat-signaling`.

## iOS

The app runs the Rust core alone: [dev/ios-app.md](dev/ios-app.md).

## Native

The desktop app runs the Nim core. Requires [SDL 3](https://www.libsdl.org/) (through the official
[nim-lang/sdl3](https://github.com/nim-lang/sdl3) binding) and
[Dear ImGui](https://github.com/ocornut/imgui) via [imguin](https://github.com/dinau/imguin).

```sh
nimble build -d:release   # -> ./dingbat
```

macOS: `brew install sdl3`. Linux: `libsdl3-dev libgl1-mesa-dev` (Ubuntu 25.04+, Debian
13+), `SDL3-devel mesa-libGL-devel` (Fedora 42+), `sdl3` (Arch); older distros build it
with `.github/scripts/build-sdl3.sh /usr/local` (as root). SDL 3 is linked at build time
everywhere: dynamically for a dev build, statically for the release builds (`-d:macdist`
on macOS; CI's Linux and Windows builds have only `libSDL3.a` to link).

`nimble install --depsOnly` fails inside the checkout on nimble 0.22 ("Couldnt find a
solution for the packages"); install from another directory instead, as CI does:
`cd /tmp && nimble install -y "https://github.com/nim-lang/sdl3@#bb137829ff619b0a27a473628cb28fc1c86f3fe5" imguin yaml stb_image zippy`
(the registry's `sdl3` is an older, unofficial binding, so the official one is named by URL).
The Nim web build needs only Emscripten and `zippy`: no SDL (JS presents the picture, plays the
sound and reads the keys).

## Windows (cross-compiled)

```sh
docker build --platform linux/amd64 -t dingbat-win-cross \
  -f tools/docker/windows-cross/Dockerfile .github/scripts
docker run --rm --platform linux/amd64 \
  -v "$PWD":/src -v dingbat-nimble:/root/.nimble -w /src \
  dingbat-win-cross ./tools/docker/windows-cross/build.sh
```

Produces a self-contained `dist/windows/dingbat.exe` (SDL 3 and the mingw C++ runtime
linked statically). A different SDL 3 build can be substituted at runtime with
`SDL_DYNAMIC_API=C:\path\to\SDL3.dll`.

## CI

`.github/workflows/`: `test.yml` (all test suites on the Nim core, see `tests/README.md`;
its browser jobs run the Rust web core, built and stamped into `index.html` as the deploy
does, and `web/e2e/nim-core.e2e.mjs` the Nim fallback),
`rust.yml` (the same suites on the Rust core, fuzzing, and the two cores compared:
`rust/PORTING.md`, "CI"),
`deploy-pages.yml` (wasm build to GitHub Pages on push to main; the version, and so
the web app's Update offer, moves only when a hash of what the app runs does),
`build-artifacts.yml` (the three desktop builds, `workflow_call` only), `build.yml`
(calls it on every push and PR, to check they build; nothing is published). Linux builds on
`ubuntu-22.04` for the glibc 2.34 floor. All three jobs build a static SDL 3 from source
(`.github/scripts/build-sdl3.sh`, cached): Homebrew's `sdl3` and SDL's mingw devel package
ship no `libSDL3.a`, and Ubuntu 22.04 has no SDL 3 package.
