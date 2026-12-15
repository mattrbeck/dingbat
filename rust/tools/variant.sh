#!/usr/bin/env bash
# A Rust binary built with core knobs changed (knob! in dingbat-core: the
# environment variable DINGBAT_<KNOB> at build time, Nim's -d:KNOB=V) and/or
# core features (Nim's -d:<flag> where the Rust has a feature of that name).
#
#   rust/tools/variant.sh [-o OUT] [-f FEATURES] [KNOB=VALUE ...] BIN
#
# BIN: any binary of dingbat-tests (dingbat_test, dingbat_test_runner,
# dingbat_bench, ...), dingbat-tools (dingbat_driver, dingbat_shot,
# dingbat_gb_fps, ...) or dingbat-cli (dingbat-rs). Each variant builds into
# rust/target/variant/<knobs+features> (profile testrel: release code, a
# short link), so a base build and its variants sit side by side. Prints the
# binary's path; -o also copies it there. A KNOB that is neither a knob!
# nor a knob_named! is an error, not a silent no-op.
set -euo pipefail
rust=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out="" feats=""
while getopts "o:f:" opt; do
  case $opt in
    o) out=$OPTARG ;;
    f) feats=$OPTARG ;;
    *) sed -n '2,/^set /p' "$0" | sed '$d' >&2; exit 2 ;;
  esac
done
shift $((OPTIND - 1))
[ $# -ge 1 ] || { sed -n '2,/^set /p' "$0" | sed '$d' >&2; exit 2; }
bin=${!#}
envs=() tag=""
for kv in "${@:1:$#-1}"; do
  k=${kv%%=*}
  case $kv in *=*) ;; *) echo "not KNOB=VALUE: $kv" >&2; exit 2 ;; esac
  grep -rqE "knob!\($k:|knob_named!\(.*\"$k\"\)" "$rust/crates/dingbat-core/src" ||
    { echo "no knob $k in dingbat-core" >&2; exit 2; }
  envs+=("DINGBAT_$kv")
  tag="$tag${tag:+_}$k-${kv#*=}"
done
if [ -e "$rust/crates/dingbat-cli/src/main.rs" ] && [ "$bin" = dingbat-rs ]; then
  crate=dingbat-cli
elif [ -e "$rust/crates/dingbat-tools/src/bin/$bin.rs" ]; then
  crate=dingbat-tools
elif [ -e "$rust/crates/dingbat-tests/src/bin/$bin.rs" ] || [ -d "$rust/crates/dingbat-tests/src/bin/$bin" ]; then
  crate=dingbat-tests
else
  echo "no binary $bin in dingbat-cli, dingbat-tools or dingbat-tests" >&2
  exit 2
fi
[ -n "$feats" ] && tag="$tag${tag:+_}f-${feats//,/-}"
target="$rust/target/variant/${tag:-base}"
(cd "$rust" && env "${envs[@]+"${envs[@]}"}" cargo build --locked --profile testrel -p "$crate" --bin "$bin" \
  ${feats:+--features "$feats"} --target-dir "$target" >&2)
exe="$target/testrel/$bin"
if [ -n "$out" ]; then
  cp "$exe" "$out"
  exe=$out
fi
echo "$exe"
