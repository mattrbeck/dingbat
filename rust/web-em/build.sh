#!/usr/bin/env bash
# Builds the Rust web cores into this directory (or $OUT), laid out as web/
# has them:
#   em.js + em.wasm          GB/GBC/GBA (crate dingbat-em)
#   nds/nds.js + nds.wasm    DS, createNdsCore (crate dingbat-em-nds)
# The emcc flags are read from src/dingbat_wasm.nims and
# src/dingbat_nds_wasm.nims, so the link matches the Nim build's.
# Needs emcc on PATH and `rustup target add wasm32-unknown-emscripten`.
# $EMFLAGS go on both links after the .nims flags (a later -s setting wins):
# rust/tools/wasm_bench.sh links Node copies with `-s ENVIRONMENT=web,node`.
# $CARGO_FLAGS replace --offline (the default: no network here); the Pages
# deploy, which has no vendored crates, sets --locked.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
repo=$(dirname "$rust")
out=${OUT:-$here}
# shellcheck disable=SC2206
extra=(${EMFLAGS:-})
# shellcheck disable=SC2206
cargo_flags=(${CARGO_FLAGS---offline})

# The passL flags of a .nims file, minus its final `-o <file>`.
passl() {
  sed -n 's/.*switch("passL", "\(.*\)")/\1/p' "$1" | sed 's/ -o [^ ]*$//'
}

build() { # crate, lib name
  (cd "$rust" && cargo build ${cargo_flags[@]+"${cargo_flags[@]}"} --release -j "${JOBS:-2}" \
    --target wasm32-unknown-emscripten -p "$1")
  echo "$rust/target/wasm32-unknown-emscripten/release/lib$2.a"
}

# Rust's prebuilt std carries wasm exception handling (try/catch_all), which
# Safari before 15.2 cannot compile. With panic=abort nothing ever throws
# through Rust frames, so the instructions go: the module then needs only
# what the Nim build needs (bulk memory, sign-ext, saturating float-to-int).
noeh=(-s BINARYEN_EXTRA_PASSES=--strip-eh)

mkdir -p "$out/nds"
lib=$(build dingbat-em dingbat_em | tail -1)
# shellcheck disable=SC2046
emcc "$lib" -lrt -lm -lm $(passl "$repo/src/dingbat_wasm.nims") "${noeh[@]}" ${extra[@]+"${extra[@]}"} \
  -o "$out/em.js" -ldl

lib=$(build dingbat-em-nds dingbat_em_nds | tail -1)
# The one flag the Nim build lacks: Rust builds the DS machine (~50 KB)
# on the stack before boxing it, past emscripten's 64 KB default. 1 MB is
# what dingbat_wasm.nims gives the GB/GBA core.
# shellcheck disable=SC2046
emcc "$lib" -lrt -lm -lm $(passl "$repo/src/dingbat_nds_wasm.nims") -s STACK_SIZE=1048576 \
  "${noeh[@]}" ${extra[@]+"${extra[@]}"} -o "$out/nds/nds.js" -ldl

ls -l "$out/em.wasm" "$out/nds/nds.wasm"
