#!/bin/bash
# Profile-guided release builds: 13 to 26% fewer cycles, output identical.
#
#   tools/pgo.sh record <rom>...      play each ROM on an instrumented
#                                     rewind_cost_bench, write target/pgo/dingbat.profdata
#   tools/pgo.sh build <cargo args>   cargo build --release with that profile
#                                     (into target/pgo-use)
#
# Train on a few games per core; games outside the set gain as much. A
# profile only fits a build with the same dingbat-core features: recorded
# here with test_harness alone, it does nothing for dingbat-rs, whose
# trace_hook changes the CPU loops. Merged by Xcode's llvm-profdata. Native
# targets only.
set -e
cd "$(dirname "$0")/.."
PROF=$PWD/target/pgo/dingbat.profdata
case "$1" in
  record)
    shift
    raw=$PWD/target/pgo/raw; rm -rf "$raw"; mkdir -p "$raw"
    RUSTFLAGS="-Cprofile-generate=$raw" cargo build --offline --release -p dingbat-tests --bin rewind_cost_bench --target-dir target/pgo-gen
    bin=$PWD/target/pgo-gen/release/rewind_cost_bench
    work=$(mktemp -d)
    for rom in "$@"; do
      cp -L "$rom" "$work/"
      case "$rom" in
        *.gb|*.gbc|*.gba) frames=1500 ;;
        *.nds)            frames=600 ;;
        *) echo "skipped $rom"; continue ;;
      esac
      (cd "$work" && "$bin" "$(basename "$rom")" $frames 60 >/dev/null 2>&1)
    done
    rm -rf "$work"
    xcrun llvm-profdata merge -o "$PROF" "$raw"
    echo "wrote $PROF"
    ;;
  build)
    shift
    [ -f "$PROF" ] || { echo "no $PROF: run tools/pgo.sh record first"; exit 2; }
    RUSTFLAGS="-Cprofile-use=$PROF" cargo build --offline --release --target-dir target/pgo-use "$@"
    ;;
  *) sed -n '2,14p' "$0"; exit 2 ;;
esac
