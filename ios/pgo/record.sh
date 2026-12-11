#!/bin/sh
# Records the profile ios/build-core.sh lays the Nim core out by
# (PGO=<file> ios/build-core.sh): src/dingbat_ios.nim built for the Mac with
# clang's instrumentation, the same flags as the iOS slices, played by
# ios/pgo/drive.c through the C API, the counts merged. The Mac stands in
# for the phone (same architecture, same C); a few games per core is
# enough, games outside the set gain about as much.
#
#   ios/pgo/record.sh <out.profdata> <rom>... [-f frames]
# Env: NIMFLAGS  extra nim flags (e.g. --parallelBuild:2)
set -eu
[ $# -ge 2 ] || { sed -n '2,10p' "$0"; exit 2; }
REPO=$(cd "$(dirname "$0")/../.." && pwd)
OUTP=$1
shift
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
echo "== instrumented core for the Mac"
# -d:ios: the app's audio ring, not the desktop's SDL stream.
# shellcheck disable=SC2086
nim c --app:staticlib --noMain --cc:clang -d:ios \
  -d:release -d:noSignalHandler --mm:arc --threads:off ${NIMFLAGS:-} \
  --path:"$REPO/src" --hints:off --nimcache:"$W/cache" \
  --passC:-fprofile-instr-generate \
  -o:"$W/libdingbat.a" "$REPO/src/dingbat_ios.nim"
clang -O2 -I"$REPO/ios/include" "$REPO/ios/pgo/drive.c" "$W/libdingbat.a" \
  -fprofile-instr-generate -lz -lcompression -framework Security -o "$W/drive"
# Copies: the core writes battery files beside the ROM.
mkdir "$W/roms" "$W/prof"
args=""
for a in "$@"; do
  case "$a" in
    -f|[0-9]*) args="$args $a" ;;
    *) cp -L "$a" "$W/roms/"; args="$args $W/roms/$(basename "$a")" ;;
  esac
done
# shellcheck disable=SC2086
LLVM_PROFILE_FILE="$W/prof/%p.profraw" "$W/drive" $args
xcrun llvm-profdata merge -o "$OUTP" "$W"/prof/*.profraw
echo "wrote $OUTP"
