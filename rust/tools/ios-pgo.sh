#!/bin/sh
# Records the profile build-ios-core.sh lays the Rust iOS core out by
# (PGO=<file> rust/tools/build-ios-core.sh): crates/dingbat-ios's ios_host,
# the iOS API built for the Mac with the app library's features and
# instrumented, plays each ROM as the app does; the counts are merged by
# Xcode's llvm-profdata. The Mac stands in for the phone (same
# architecture); both builds go through pin-metadata.sh, so the symbol
# names the profile is keyed by are the same on both targets, and both
# unwind on a panic (a profile recorded with the other strategy does
# not fit the code).
#
#   rust/tools/ios-pgo.sh <out.profdata> <rom>... [-f frames]
set -eu
[ $# -ge 2 ] || { sed -n '2,12p' "$0"; exit 2; }
RUST=$(cd "$(dirname "$0")/.." && pwd)
OUTP=$1
shift
case "$OUTP" in /*) ;; *) OUTP=$PWD/$OUTP ;; esac
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
mkdir "$W/raw"
(cd "$RUST" && RUSTC_WRAPPER="$RUST/tools/pin-metadata.sh" RUSTFLAGS="-Cprofile-generate=$W/raw" \
  CARGO_PROFILE_RELEASE_PANIC=unwind cargo build --offline --release -j "${JOBS:-2}" --target aarch64-apple-darwin \
  --target-dir target/pgo-gen-ios -p dingbat-ios --bin ios_host)
# (ios_host plays a copy of each ROM and its save)
"$RUST/target/pgo-gen-ios/aarch64-apple-darwin/release/ios_host" play "$@"
xcrun llvm-profdata merge -o "$OUTP" "$W/raw"
echo "wrote $OUTP"
