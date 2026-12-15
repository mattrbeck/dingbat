#!/usr/bin/env bash
# The web cores in Node (V8, Chrome's wasm engine). rust/tools/wasm_bench.mjs
# does the running and says what it prints; this builds the modules and
# runs it.
#
#   rust/tools/wasm_bench.sh build
#       Link the web cores for Node into $WASM_BENCH_DIR (em.js/em.wasm,
#       nds/nds.js/nds.wasm): the web build's flags (rust/web-em/build.sh)
#       plus `-s ENVIRONMENT=web,node`, which changes only the JS loader:
#       the .wasm is byte-identical to the shipped one. Prints .wasm sizes.
#   rust/tools/wasm_bench.sh run <rom> [harness options]
#       One run of wasm_bench.mjs on that build.
#
# Defaults: WASM_BENCH_DIR=rust/target/wasm-bench; emcc from PATH, else
# $EMSDK (default ~/code/emsdk). HEAVY=<lock script> prefixes the build and
# every run (a machine-wide lock). For numbers to compare: a quiet machine,
# the same Node, and both orders.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
dir=${WASM_BENCH_DIR:-$rust/target/wasm-bench}
heavy=${HEAVY:-}

if ! command -v emcc >/dev/null; then
  emsdk=${EMSDK:-$HOME/code/emsdk}
  export PATH="$emsdk/upstream/emscripten:$PATH"
  [ -f "$emsdk/.emscripten" ] && export EM_CONFIG=${EM_CONFIG:-$emsdk/.emscripten}
fi

case "${1:-}" in
  build)
    OUT="$dir" EMFLAGS="-s ENVIRONMENT=web,node" $heavy bash "$rust/web-em/build.sh"
    for f in "$dir/em.wasm" "$dir/nds/nds.wasm"; do
      printf '%-60s %9d bytes  %9d gzip -9\n' "$f" "$(wc -c < "$f")" "$(gzip -9c "$f" | wc -c)"
    done ;;
  run)
    shift
    exec $heavy node "$here/wasm_bench.mjs" "$dir" "$@" ;;
  *)
    sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'
    exit 2 ;;
esac
