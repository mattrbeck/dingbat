#!/usr/bin/env bash
# Nim web cores vs Rust web cores, in Node (V8, Chrome's wasm engine), from
# one source revision. rust/tools/wasm_bench.mjs does the running and says
# what it prints; this builds the modules and runs it.
#
#   rust/tools/wasm_bench.sh build [nim|rust|both]
#       Link both languages' web cores for Node into $WASM_BENCH_DIR/<lang>/
#       (em.js/em.wasm, nds/nds.js/nds.wasm). The flags are the web build's
#       (src/dingbat_wasm.nims, src/dingbat_nds_wasm.nims) plus
#       `-s ENVIRONMENT=web,node`, which changes only the JS loader: the
#       .wasm is byte-identical to the shipped one. Prints .wasm sizes.
#   rust/tools/wasm_bench.sh <nim|rust> <rom> [harness options]
#       One run of wasm_bench.mjs on that build.
#   rust/tools/wasm_bench.sh compare <rom...> [-- harness options]
#       Each ROM on both builds (Nim first, then Rust), then a table:
#       ms/frame each, Rust/Nim, and whether pixels, audio and state match.
#
# Defaults: WASM_BENCH_DIR=rust/target/wasm-bench; emcc from PATH, else
# $EMSDK (default ~/code/emsdk); Nim 2.4.2 from choosenim when present.
# HEAVY=<lock script> prefixes every build and run (a machine-wide lock).
# For numbers to compare: a quiet machine, the same Node, and both orders
# (`compare` runs Nim first; swap by running the two builds by hand).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
repo=$(dirname "$rust")
dir=${WASM_BENCH_DIR:-$rust/target/wasm-bench}
heavy=${HEAVY:-}

if ! command -v emcc >/dev/null; then
  emsdk=${EMSDK:-$HOME/code/emsdk}
  export PATH="$emsdk/upstream/emscripten:$PATH"
  [ -f "$emsdk/.emscripten" ] && export EM_CONFIG=${EM_CONFIG:-$emsdk/.emscripten}
fi
nimbin=$HOME/.choosenim/toolchains/nim-2.4.2/bin
[ -d "$nimbin" ] && export PATH="$nimbin:$PATH"
envflag="-s ENVIRONMENT=web,node"

sizes() {
  for f in "$1/em.wasm" "$1/nds/nds.wasm"; do
    printf '%-60s %9d bytes  %9d gzip -9\n' "$f" "$(wc -c < "$f")" "$(gzip -9c "$f" | wc -c)"
  done
}

build_nim() {
  mkdir -p "$dir/nim/nds"
  (cd "$repo" &&
    $heavy nim c -d:emscripten --parallelBuild:2 --hints:off --warnings:off \
      --nimcache:"$dir/nimcache_em" --passL:"$envflag -o $dir/nim/em.js" \
      -o:"$dir/nimcache_em/stub" src/dingbat_wasm.nim &&
    $heavy nim c -d:emscripten --parallelBuild:2 --hints:off --warnings:off \
      --nimcache:"$dir/nimcache_nds" --passL:"$envflag -o $dir/nim/nds/nds.js" \
      -o:"$dir/nimcache_nds/stub" src/dingbat_nds_wasm.nim)
  sizes "$dir/nim"
}

build_rust() {
  OUT="$dir/rust" EMFLAGS="$envflag" $heavy bash "$rust/web-em/build.sh"
  sizes "$dir/rust"
}

case "${1:-}" in
  build)
    case "${2:-both}" in
      nim) build_nim ;;
      rust) build_rust ;;
      both) build_nim; build_rust ;;
      *) echo "build: nim, rust or both" >&2; exit 2 ;;
    esac ;;
  nim|rust)
    lang=$1; shift
    exec $heavy node "$here/wasm_bench.mjs" "$dir/$lang" "$@" ;;
  compare)
    shift
    roms=()
    while [ $# -gt 0 ] && [ "$1" != "--" ]; do roms+=("$1"); shift; done
    [ "${1:-}" = "--" ] && shift
    log=$(mktemp -t wasm_bench)
    for rom in "${roms[@]}"; do
      for lang in nim rust; do
        echo "== $lang $(basename "$rom")" >&2
        $heavy node "$here/wasm_bench.mjs" "$dir/$lang" "$rom" "$@" | tee /dev/stderr |
          sed -n "s/^RESULT /$lang /p" >> "$log"
      done
    done
    node - "$log" <<'EOF'
const lines = require("fs").readFileSync(process.argv[2], "utf8").trim().split("\n");
const by = new Map();
for (const l of lines) {
  const sp = l.indexOf(" ");
  const r = JSON.parse(l.slice(sp + 1));
  if (!by.has(r.rom)) by.set(r.rom, {});
  by.get(r.rom)[l.slice(0, sp)] = r;
}
const keys = ["frameDigest", "audioDigest", "statePlain", "stateReplayDigest"];
console.log("rom".padEnd(46) + "frames  nim ms  rust ms  rust/nim  boot ms nim/rust  output");
for (const [rom, { nim, rust }] of by) {
  if (!nim || !rust) continue;
  const same = keys.every((k) => nim[k] === rust[k]);
  const ms = (r) => (r.msPerFrame ?? NaN).toFixed(3).padStart(7);
  const ratio = (rust.msPerFrame / nim.msPerFrame).toFixed(3).padStart(8);
  const boot = ((nim.bootMs ?? NaN).toFixed(1) + "/" + (rust.bootMs ?? NaN).toFixed(1)).padStart(16);
  const rt = [nim, rust].map((r) => r.stateRoundTrip).filter(Boolean);
  console.log(rom.padEnd(46) + String(nim.frames).padStart(6) + " " + ms(nim) + "  " + ms(rust) +
    "  " + ratio + "  " + boot + "  " +
    (same ? "identical" : "DIFFER: " + keys.filter((k) => nim[k] !== rust[k]).join(",")) +
    (rt.length ? "  state " + rt.join("/") : ""));
}
EOF
    rm -f "$log" ;;
  *)
    sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'
    exit 2 ;;
esac
