#!/bin/sh
# Builds tools/gpu3d/metal's harness (main.swift): the iOS app's core
# library (rust/crates/dingbat-ios) for macOS, linked with the app's Metal
# renderer (ios/Dingbat/Sources/NdsGpu3d*.swift).
#
#   tools/gpu3d/metal/build.sh        -> $OUT/ndsmetal (default /tmp/ndsmetal)
# Env: OUT=<dir>, JOBS=<n> (cargo -j, default 2)
#
# The library is built as rust/tools/build-ios-core.sh builds the app's
# (release, panic=unwind), into rust/target/ndsmetal.
set -eu
REPO=$(cd "$(dirname "$0")/../../.." && pwd)
OUT=${OUT:-/tmp/ndsmetal}
export DEVELOPER_DIR=${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}
mkdir -p "$OUT"
(cd "$REPO/rust" && CARGO_PROFILE_RELEASE_PANIC=unwind cargo rustc --offline --release -j "${JOBS:-2}" \
  --target-dir target/ndsmetal -p dingbat-ios --lib --crate-type staticlib)
xcrun swiftc -O -import-objc-header "$REPO/ios/include/dingbat.h" \
  "$REPO/tools/gpu3d/metal/main.swift" \
  "$REPO/ios/Dingbat/Sources/NdsGpu3d.swift" "$REPO/ios/Dingbat/Sources/NdsGpu3dShader.swift" \
  -L"$REPO/rust/target/ndsmetal/release" -ldingbat_ios -lcompression -liconv \
  -framework Metal -framework AudioToolbox \
  -o "$OUT/ndsmetal"
echo "$OUT/ndsmetal"
