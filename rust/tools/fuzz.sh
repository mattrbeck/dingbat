#!/bin/bash
# Build and run a libFuzzer target of the Rust core (crates/dingbat-tests,
# src/bin/fuzz.rs under fuzz_libfuzzer.rs). The Rust twin of tools/fuzz.sh:
#
#   rust/tools/fuzz.sh <target> [seconds] [libFuzzer args...]
#
# Targets: gbstate, gbastate, ndsstate (save states); inflate, zip; gbrom,
# gbarom, ndsrom (ROM files); gbsave, gbasave (battery files); config
# (config.yaml).
#
# ndsstate needs the DS test ROMs (not in the repo; DINGBAT_NDS_ROMS, default
# ~/.cache/dingbat-nds/roms), so it runs on a desk, not in CI.
#
# One mode, the shipped one: the core's own checks. A panic (an index out of
# range, a failed conversion, an unwrap) aborts the run, as it would abort
# the app. There is no AddressSanitizer build: the core has no unsafe code.
#
# Stable Rust, no extra crates: LLVM's coverage pass is asked for by flag and
# libFuzzer's runtime is the archive a clang ships (Apple's ships none:
# Homebrew's llvm, or any Linux clang; FUZZ_CLANG names another). FUZZ_JOBS
# caps cargo's parallel jobs.
#
# The corpus is kept in $FUZZ_DIR/rust-<target>, seeded from the genuine
# states, streams, ROMs and battery files the target writes itself; an input
# that stops a run is left in $FUZZ_DIR as rust-crash-*.
# tests/fuzz/regress/<target>/ is replayed first (the state targets' are
# shared with the Nim fuzzer: same input format).
set -euo pipefail
cd "$(dirname "$0")/../.."

target=${1:?target: gbstate, gbastate, ndsstate, inflate, zip, gbrom, gbarom, ndsrom, gbsave, gbasave or config}
seconds=${2:-60}
shift; shift || true
dir=${FUZZ_DIR:-.fuzz}

clang=${FUZZ_CLANG:-}
if [ -z "$clang" ]; then
  if [ -x /opt/homebrew/opt/llvm/bin/clang ]; then clang=/opt/homebrew/opt/llvm/bin/clang
  else clang=$(command -v clang); fi
fi

host=$(rustc -vV | sed -n 's/^host: //p')

# libFuzzer's runtime, by its archive: rustc links without the default
# libraries, where clang's -fsanitize=fuzzer adds nothing.
runtime=
for n in libclang_rt.fuzzer_osx.a libclang_rt.fuzzer.a "libclang_rt.fuzzer-$(uname -m).a"; do
  f=$("$clang" -print-file-name="$n")
  if [ -f "$f" ]; then runtime=$f; break; fi
done
[ -n "$runtime" ] || { echo "fuzz.sh: $clang ships no libFuzzer runtime (set FUZZ_CLANG)" >&2; exit 2; }
# What the runtime itself needs, after it on the link line.
link="-Clink-arg=$runtime"
case $(uname) in
  Darwin) link="$link -Clink-arg=-lc++" ;;
  *) link="$link -Clink-arg=-lstdc++ -Clink-arg=-lm -Clink-arg=-lpthread" ;;
esac
corpus="$dir/rust-$target"
mkdir -p "$corpus"

# --target keeps these flags off build scripts and proc macros, which would
# not link without the fuzzer's runtime.
cov="-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4"
cov="$cov -Cllvm-args=-sanitizer-coverage-inline-8bit-counters"
cov="$cov -Cllvm-args=-sanitizer-coverage-pc-table"
cov="$cov -Cllvm-args=-sanitizer-coverage-trace-compares"
RUSTFLAGS="$cov -Cdebuginfo=line-tables-only $link" \
CARGO_INCREMENTAL=0 \
  cargo build --manifest-path rust/Cargo.toml --offline --profile testrel \
    ${FUZZ_JOBS:+-j "$FUZZ_JOBS"} --target "$host" --target-dir rust/target/fuzz \
    -p dingbat-tests --features libfuzzer --bin fuzz_libfuzzer
bin="rust/target/fuzz/$host/testrel/fuzz_libfuzzer"

export DINGBAT_FUZZ_TARGET="$target"
export RUST_BACKTRACE=1

DINGBAT_FUZZ_SEEDS="$corpus" "$bin" -runs=0 -artifact_prefix="$dir/rust-seedstep-" 2>/dev/null || true   # it exits from inside the fuzzer, which libFuzzer calls an error

regress="tests/fuzz/regress/$target"
if [ -d "$regress" ] && [ -n "$(ls -A "$regress")" ]; then
  "$bin" -rss_limit_mb=4096 "$regress"/*
fi

# As tools/fuzz.sh: seeds mutated at their own length; a hang is a finding.
exec "$bin" -max_total_time="$seconds" -max_len=1048576 -len_control=0 -timeout=20 \
  -rss_limit_mb=4096 -artifact_prefix="$dir/rust-" -print_final_stats=1 "$@" "$corpus"
