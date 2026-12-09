#!/usr/bin/env bash
# Builds the Rust web cores into this directory, laid out as web/ has them:
#   em.js + em.wasm          GB/GBC/GBA (crate dingbat-em)
#   nds/nds.js + nds.wasm    DS, createNdsCore (crate dingbat-em-nds)
# The emcc flags are read from src/dingbat_wasm.nims and
# src/dingbat_nds_wasm.nims, so the link matches the Nim build's.
# Needs emcc on PATH and `rustup target add wasm32-unknown-emscripten`.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
repo=$(dirname "$rust")

# The passL flags of a .nims file, minus its final `-o <file>`.
passl() {
  sed -n 's/.*switch("passL", "\(.*\)")/\1/p' "$1" | sed 's/ -o [^ ]*$//'
}

build() { # crate, lib name, target dir
  (cd "$rust" && cargo build --release --target wasm32-unknown-emscripten -p "$1" --target-dir "target/$3")
  echo "$rust/target/$3/wasm32-unknown-emscripten/release/lib$2.a"
}

lib=$(build dingbat-em dingbat_em em | tail -1)
# shellcheck disable=SC2046
emcc "$lib" -lrt -lm -lm $(passl "$repo/src/dingbat_wasm.nims") -o "$here/em.js" -ldl

lib=$(build dingbat-em-nds dingbat_em_nds em-nds | tail -1)
mkdir -p "$here/nds"
# The one flag the Nim build lacks: Rust builds the DS machine (~50 KB)
# on the stack before boxing it, past emscripten's 64 KB default. 1 MB is
# what dingbat_wasm.nims gives the GB/GBA core.
# shellcheck disable=SC2046
emcc "$lib" -lrt -lm -lm $(passl "$repo/src/dingbat_nds_wasm.nims") -s STACK_SIZE=1048576 \
  -o "$here/nds/nds.js" -ldl

ls -l "$here/em.wasm" "$here/nds/nds.wasm"
