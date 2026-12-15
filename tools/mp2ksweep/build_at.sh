#!/usr/bin/env bash
# Build an MP2K harness from any commit, or from the working tree.
#
# Usage: build_at.sh <commit|WORKTREE> <sweep|probe|census|bench> <output binary>
#
#   sweep   mp2k_sweep    -f mp2kwav   (tools/mp2k_sweep.py, capture.sh)
#   probe   mp2k_probe    -f mp2kwav   (tools/mp2kprobe)
#   census  not built: the Rust mp2k_sweep has no -d:mp2kwcensus record
#   bench   dingbat_bench              (bench_ab.sh)
#
# Builds go through rust/tools/variant.sh. A commit is exported with
# `git archive` into a temporary directory, so the checkout is never touched;
# it must carry the Rust port (rust/tools/variant.sh).
set -euo pipefail

rev=${1:?commit or WORKTREE}
target=${2:?sweep, probe, census or bench}
out=$(cd "$(dirname "${3:?output binary}")" && pwd)/$(basename "$3")
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)

case $target in
  sweep)  bin=mp2k_sweep;    feats=(-f mp2kwav) ;;
  probe)  bin=mp2k_probe;    feats=(-f mp2kwav) ;;
  census) echo "census: the Rust mp2k_sweep has no mp2kwcensus record" >&2; exit 2 ;;
  bench)  bin=dingbat_bench; feats=() ;;
  *) echo "unknown target: $target" >&2; exit 2 ;;
esac

if [ "$rev" = WORKTREE ]; then
  tree=$root
else
  tree=$(mktemp -d "${TMPDIR:-/tmp}/mp2k_build_at.XXXXXX")
  trap 'rm -rf "$tree"' EXIT
  git -C "$root" archive "$rev" | tar -x -C "$tree"
fi

rm -f "$out"
"$tree/rust/tools/variant.sh" -o "$out" "${feats[@]+"${feats[@]}"}" "$bin" 2>&1 \
  | grep -E "^error" || true
[ -x "$out" ] && echo "built $out ($target at $rev)"
