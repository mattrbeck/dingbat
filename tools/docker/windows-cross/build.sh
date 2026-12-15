#!/bin/sh
# Cross-compile the desktop app (rust/crates/dingbat-desktop) for Windows
# with mingw-w64, inside the dingbat-win-cross container or on an Ubuntu
# runner set up the same way (build-artifacts.yml's windows job).
# Output: dist/windows/dingbat.exe, self-contained (SDL 3 and the C++
# runtime static; build.rs links the icon and version resource), with
# LICENSE and THIRD_PARTY_NOTICES.md beside it.
#
# Needs: the x86_64-pc-windows-gnu Rust target, mingw-w64, pkg-config
# finding SDL 3's mingw build (PKG_CONFIG_ALLOW_CROSS=1 and
# PKG_CONFIG_LIBDIR or PKG_CONFIG_PATH at its lib/pkgconfig), and
# deps/webrtc built with `.github/scripts/build-webrtc.sh deps/webrtc --mingw`.
set -eu

root=$(cd "$(dirname "$0")/../../.." && pwd)
target=x86_64-pc-windows-gnu
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}"
export PKG_CONFIG_ALLOW_CROSS=1
# Its own target dir: the container's build scripts are Linux binaries, kept
# apart from a host build's in rust/target.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/rust/target/win-cross}"

cd "$root/rust"
cargo build --frozen --target "$target" --profile desktop -p dingbat-desktop \
  --features online,static-sdl --bin dingbat

mkdir -p "$root/dist/windows"
cp "$CARGO_TARGET_DIR/$target/desktop/dingbat.exe" "$root/dist/windows/dingbat.exe"
x86_64-w64-mingw32-strip "$root/dist/windows/dingbat.exe"
cp "$root/LICENSE" "$root/THIRD_PARTY_NOTICES.md" "$root/dist/windows/"

echo "Built:"
ls -l "$root/dist/windows"
