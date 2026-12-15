#!/bin/sh
# Builds the Rust port of the iOS core (crates/dingbat-ios) as the static
# libraries the app links in place of ios/build-core.sh's Nim ones:
#
#   ios/lib-rust/iphoneos/libdingbat.a          arm64 device
#   ios/lib-rust/iphonesimulator/libdingbat.a   arm64 simulator
#
# The app picks them with DINGBAT_CORE_DIR=lib-rust on the xcodebuild line
# (ios/project.yml); -lwebrtcdc still comes from ios/lib.
#
# Built with panic=unwind, the workspace's release profile otherwise: a
# panic while a game runs faults that game (the exports catch it, see
# crates/dingbat-ios/src/api.rs) instead of aborting the app. Measured on an
# iPhone 18 Pro, 0.1 to 1.1% slower.
#
# Usage: rust/tools/build-ios-core.sh              (both slices)
#        rust/tools/build-ios-core.sh sim|device   (one slice)
# Env:   PGO=<file.profdata>  profile-guided (rust/tools/ios-pgo.sh records one)
#        OUT=<dir>            output root (default ios/lib-rust)
#        JOBS=<n>             cargo -j (default 2)
set -eu

RUST=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$RUST/.." && pwd)
export DEVELOPER_DIR=${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}
OUT=${OUT:-$REPO/ios/lib-rust}
JOBS=${JOBS:-2}
ONLY=${1:-all}
# ios/build-core.sh's MINVER and DEVICE_CPU: iOS 16, whose oldest devices
# have the A11.
export IPHONEOS_DEPLOYMENT_TARGET=16.0
DEVICE_CPU=apple-a11

build_slice() {
  # $1 = rust target, $2 = output subdir, $3 = extra rustflags
  flags="${3:-}"
  if [ -n "${PGO:-}" ]; then
    [ -f "$PGO" ] || { echo "no profile at $PGO" >&2; exit 2; }
    flags="$flags -Cprofile-use=$PGO"
    # the symbol names ios-pgo.sh recorded under (see pin-metadata.sh)
    export RUSTC_WRAPPER="$RUST/tools/pin-metadata.sh"
  fi
  # A profile build in its own target dir, so switching does not rebuild
  # the plain one.
  tdir=$RUST/target
  [ -n "${PGO:-}" ] && tdir=$RUST/target/pgo-use
  log=$(mktemp)
  (cd "$RUST" && RUSTFLAGS="$flags" CARGO_PROFILE_RELEASE_PANIC=unwind cargo rustc --offline --release -j "$JOBS" \
    --target "$1" --target-dir "$tdir" -p dingbat-ios --lib --crate-type staticlib \
    -- --print native-static-libs) >"$log" 2>&1 || { cat "$log"; rm -f "$log"; exit 1; }
  grep -v '^ *Compiling\|^ *Fresh' "$log" || true
  if [ -n "${PGO:-}" ]; then
    # LLVM names each function whose profile no longer fits the code.
    n=$(grep -c 'function control flow change\|hash mismatch\|profile data may be out of date' "$log" || true)
    echo "profile mismatches reported for $1: $n"
  fi
  rm -f "$log"
  mkdir -p "$OUT/$2"
  cp "$tdir/$1/release/libdingbat_ios.a" "$OUT/$2/libdingbat.a"
}

case "$ONLY" in
  device) build_slice aarch64-apple-ios iphoneos "-Ctarget-cpu=$DEVICE_CPU" ;;
  sim)    build_slice aarch64-apple-ios-sim iphonesimulator ;;
  all)
    build_slice aarch64-apple-ios iphoneos "-Ctarget-cpu=$DEVICE_CPU"
    build_slice aarch64-apple-ios-sim iphonesimulator
    ;;
  *) echo "usage: $0 [device|sim]" >&2; exit 2 ;;
esac

echo "--- artifacts ---"
find "$OUT" -name 'libdingbat.a' -exec ls -l {} \;
