#!/bin/bash
# Build the persistent playtest drivers. MGBA / NBA point at headless source
# builds of the two reference emulators (override via the environment):
#   mGBA 0.10.5: cmake -DBUILD_STATIC=ON -DBUILD_SHARED=OFF -DBUILD_QT=OFF
#                -DBUILD_SDL=OFF -DM_CORE_GB=OFF -DENABLE_SCRIPTING=OFF ...
#                into $MGBA/build-headless (make mgba)
#   second reference: its normal CMake build in $NBA/build
#
#   build.sh [TARGET...]   only these (mgba_driver nba_driver dingbat_driver
#                          dingbat_driver_trace screenread); default all
#   CARGO_TARGET_DIR=DIR   the dingbat drivers' cargo target (default
#                          rust/target; concurrent builds of different trees
#                          each want their own, as train.py gives them)
set -e
cd "$(dirname "$0")/../.."
MGBA=${MGBA:-~/code/mgba-ref-src}
NBA=${NBA:-~/code/NanoBoyAdvance}
OUT=tools/playtest/bin
TARGET=${CARGO_TARGET_DIR:-$PWD/rust/target}
case $TARGET in /*) ;; *) TARGET=$PWD/$TARGET ;; esac
mkdir -p "$OUT"
TARGETS=" ${*:-mgba_driver nba_driver dingbat_driver dingbat_driver_trace screenread} "
want() { [[ "$TARGETS" == *" $1 "* ]]; }

if want mgba_driver; then
echo "== mgba_driver"
cc -O2 -std=gnu11 -pthread \
   -I"$MGBA/include" -I"$MGBA/src" -I"$MGBA/build-headless/include" \
   tools/playtest/drivers/mgba_driver.c \
   "$MGBA/build-headless/libmgba.a" \
   -lz -lpng -lm -framework Foundation -L/opt/homebrew/lib \
   -o "$OUT/mgba_driver"
fi

if want nba_driver; then
echo "== nba_driver"
c++ -O2 -std=c++17 \
   -I"$NBA/src/nba/include" -I"$NBA/src/platform/core/include" \
   -I"$NBA/build/_deps/fmt-src/include" -I"$NBA/build/_deps/toml11-src" \
   tools/playtest/drivers/nba_driver.cpp \
   "$NBA/build/src/platform/core/libplatform-core.a" \
   "$NBA/build/src/nba/libnba.a" \
   "$NBA/build/_deps/fmt-build/libfmt.a" \
   "$NBA/build/_deps/unarr-build/libunarr.a" \
   -lz -o "$OUT/nba_driver"
fi

# Each dingbat driver gets <binary>.srcsum, the sum of the sources it was
# built from (taken before the build): emu.py refuses a driver whose stamp
# is not this checkout's
SRCSUM=$(python3 tools/playtest/emu.py srcsum)

# The Rust port's driver (rust/crates/dingbat-tools/src/bin/dingbat_driver.rs),
# release profile.
cargo_driver() { # target-dir [features]
  (cd rust && cargo build --locked --release -p dingbat-tools --bin dingbat_driver \
     --target-dir "$1" ${2:+--features "$2"})
}

if want dingbat_driver; then
echo "== dingbat_driver"
cargo_driver "$TARGET"
cp "$TARGET/release/dingbat_driver" "$OUT/dingbat_driver"
echo "$SRCSUM" > "$OUT/dingbat_driver.srcsum"
fi

# The same driver with the core's passive I/O write hooks compiled in, for
# `apulog` (select it with PLAYTEST_DINGBAT_DRIVER=.../dingbat_driver_trace)
if want dingbat_driver_trace; then
echo "== dingbat_driver_trace"
cargo_driver "$TARGET/biosdrvtrace" biosdrvtrace
cp "$TARGET/biosdrvtrace/release/dingbat_driver" "$OUT/dingbat_driver_trace"
echo "$SRCSUM" > "$OUT/dingbat_driver_trace.srcsum"
fi

if want screenread; then
echo "== screenread"
swiftc -O tools/playtest/screenread.swift -o "$OUT/screenread"
fi

echo "built:$TARGETS"
