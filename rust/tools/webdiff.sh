#!/usr/bin/env bash
# Nim web cores vs Rust web cores, export by export: rust/tools/webdiff.mjs
# says what it compares. This builds the Node-capable modules and runs it.
#
#   rust/tools/webdiff.sh build [nim|rust|both]
#       Link both languages' web cores for Node into $WEBDIFF_DIR/<lang>/
#       (wasm_bench.sh build: the web build's flags + ENVIRONMENT=web,node).
#   rust/tools/webdiff.sh [webdiff.mjs options]
#       Run every scenario (or --only ...). ROMs: --roms DIR (GB/GBC/GBA,
#       tests/roms homebrew, the DS game) and --nds-roms DIR (DS homebrew).
#
# WEBDIFF_DIR defaults to rust/target/webdiff; HEAVY=<lock script> prefixes
# the builds as in wasm_bench.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
dir=${WEBDIFF_DIR:-$(dirname "$here")/target/webdiff}
if [ "${1:-}" = build ]; then
  shift
  WASM_BENCH_DIR=$dir exec bash "$here/wasm_bench.sh" build "${1:-both}"
fi
exec node --expose-gc --max-old-space-size=8192 "$here/webdiff.mjs" --nim "$dir/nim" --rust "$dir/rust" "$@"
