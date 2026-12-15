#!/usr/bin/env bash
# Builds the web cores into web/ (or $OUT):
#   em.js + em.wasm          GB/GBC/GBA (crate dingbat-em)
#   nds/nds.js + nds.wasm    DS, createNdsCore (crate dingbat-em-nds)
# Needs emcc on PATH and `rustup target add wasm32-unknown-emscripten`.
# em.exports and nds.exports beside this script list what each core
# exports: every Module._name the page calls (web/tests/wasm-exports.test.mjs).
# $EMFLAGS go on both links after the flags below (a later -s setting wins):
# rust/tools/wasm_bench.sh links Node copies with `-s ENVIRONMENT=web,node`.
# $CARGO_FLAGS replace --offline (the default: no network here); the Pages
# deploy, which has no vendored crates, sets --locked.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
repo=$(dirname "$rust")
out=${OUT:-$repo/web}
# shellcheck disable=SC2206
extra=(${EMFLAGS:-})
# shellcheck disable=SC2206
cargo_flags=(${CARGO_FLAGS---offline})

exports() { paste -sd, "$here/$1"; }

build() { # crate, lib name
  (cd "$rust" && cargo build ${cargo_flags[@]+"${cargo_flags[@]}"} --release -j "${JOBS:-2}" \
    --target wasm32-unknown-emscripten -p "$1")
  echo "$rust/target/wasm32-unknown-emscripten/release/lib$2.a"
}

# Rust's prebuilt std carries wasm exception handling (try/catch_all), which
# Safari before 15.2 cannot compile. With panic=abort nothing ever throws
# through Rust frames, so the instructions go: the module then needs only
# bulk memory, sign-ext and saturating float-to-int.
noeh=(-s BINARYEN_EXTRA_PASSES=--strip-eh)

# STACK_SIZE: emcc's default shadow stack is 64 KB; the Pocket Camera's
# capture keeps ~120 KB of sensor arrays on it, and the DS machine (~50 KB)
# is built on it before it is boxed.
# MODULARIZE (DS): the page calls createNdsCore() and gets its own Module,
# beside em.js's global one.
mkdir -p "$out/nds"
lib=$(build dingbat-em dingbat_em | tail -1)
emcc "$lib" -lrt -lm -lm -s STACK_SIZE=1048576 -s WASM=1 \
  -s EXPORTED_RUNTIME_METHODS=ccall,cwrap,UTF8ToString -s "EXPORTED_FUNCTIONS=$(exports em.exports)" \
  -s EXPORT_ALL=1 -s ALLOW_MEMORY_GROWTH=1 -s ALLOW_TABLE_GROWTH=1 -s ENVIRONMENT=web -s MALLOC=emmalloc -O3 \
  "${noeh[@]}" ${extra[@]+"${extra[@]}"} -o "$out/em.js" -ldl

lib=$(build dingbat-em-nds dingbat_em_nds | tail -1)
emcc "$lib" -lrt -lm -lm -s WASM=1 -s MODULARIZE=1 -s EXPORT_NAME=createNdsCore \
  -s EXPORTED_RUNTIME_METHODS=UTF8ToString,HEAPU8 -s "EXPORTED_FUNCTIONS=$(exports nds.exports)" \
  -s ALLOW_MEMORY_GROWTH=1 -s MAXIMUM_MEMORY=4GB -s ENVIRONMENT=web -s MALLOC=emmalloc -O3 -s STACK_SIZE=1048576 \
  "${noeh[@]}" ${extra[@]+"${extra[@]}"} -o "$out/nds/nds.js" -ldl

ls -l "$out/em.wasm" "$out/nds/nds.wasm"
