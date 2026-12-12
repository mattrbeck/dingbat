#!/bin/sh
# Both cores of the dual library in one program, on this Mac: builds the
# library for macOS (ios/build-dual-core.sh mac), links ios/dual/host_check.c
# to it, and runs each ROM on the Nim core and on the Rust core, in turn and
# then crossed (each core continuing from the state the other wrote). Every
# pair of runs must print the same hashes. Exits 1 when one differs.
#
#   ios/dual/check.sh <rom>... [-f frames]      (default 600 frames)
# Env: as build-dual-core.sh (WORK, SKIP_BUILD, NIM_LIB, RUST_LIB).
set -eu
REPO=$(cd "$(dirname "$0")/../.." && pwd)
WORK=${WORK:-${TMPDIR:-/tmp}/dingbat-dual}
export WORK
FRAMES=600
ROMS=""
while [ $# -gt 0 ]; do
  case "$1" in
    -f) FRAMES=$2; shift 2 ;;
    *) ROMS="$ROMS
$1"; shift ;;
  esac
done
[ -n "$ROMS" ] || { echo "usage: $0 <rom>... [-f frames]" >&2; exit 2; }

OUT="$WORK/lib" sh "$REPO/ios/build-dual-core.sh" mac
xcrun clang -O1 -DDINGBAT_DUAL_CORE -DDINGBAT_RUST_CORE -I"$REPO/ios/include" \
  "$REPO/ios/dual/host_check.c" -L"$WORK/lib/macosx" -ldingbat -lcompression -liconv \
  -framework Security -framework CoreFoundation -o "$WORK/host_check"

fail=0
run() { # core, rom copy dir, frames, out file, [state-out] [state-in]
  core=$1; dir=$2; n=$3; out=$4; shift 4
  rm -rf "$dir"; mkdir -p "$dir"; cp "$rom" "$dir/"
  "$WORK/host_check" "$core" "$dir/$(basename "$rom")" "$n" "$@" > "$out"
}
echo "$ROMS" | while IFS= read -r rom; do
  [ -n "$rom" ] || continue
  name=$(basename "$rom")
  half=$((FRAMES / 2))
  run nim "$WORK/run-nim" "$FRAMES" "$WORK/nim.txt"
  run rust "$WORK/run-rust" "$FRAMES" "$WORK/rust.txt"
  # each core's state after half the frames, carried on by the other
  run nim "$WORK/run-nim" "$half" "$WORK/nim-half.txt" "$WORK/nim.state"
  run rust "$WORK/run-rust" "$half" "$WORK/rust-half.txt" "$WORK/rust.state"
  run nim "$WORK/run-nim" "$half" "$WORK/nim-on-rust.txt" "$WORK/unused.state" "$WORK/rust.state"
  run rust "$WORK/run-rust" "$half" "$WORK/rust-on-nim.txt" "$WORK/unused.state" "$WORK/nim.state"
  if cmp -s "$WORK/nim.txt" "$WORK/rust.txt" && cmp -s "$WORK/nim-half.txt" "$WORK/rust-half.txt" \
     && cmp -s "$WORK/nim-on-rust.txt" "$WORK/rust-on-nim.txt"; then
    echo "$name: same on both cores ($(grep screens "$WORK/nim.txt" | tail -1); $(grep '^state' "$WORK/nim.txt"); crossed states: $(grep screens "$WORK/nim-on-rust.txt" | tail -1))"
  else
    echo "$name: DIFFERS"
    diff "$WORK/nim.txt" "$WORK/rust.txt" | head -6 || true
    diff "$WORK/nim-on-rust.txt" "$WORK/rust-on-nim.txt" | head -6 || true
    exit 1
  fi
done || fail=1
exit $fail
