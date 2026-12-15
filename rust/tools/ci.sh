#!/usr/bin/env bash
# The Rust port's CI (.github/workflows/rust.yml): one subcommand per step,
# so a desk runs exactly what the runner runs (rust/PORTING.md, "CI").
#
#   build      every binary the steps below run, plus the two web cores
#              type-checked for wasm32-unknown-emscripten
#   core       dingbat-core's own unit tests (cargo test)
#   ios        dingbat-ios's: a panic faults the core; the save writer and
#              the state seal (built to unwind, as the app's library is)
#   unit       the Rust twins of test.yml's test binaries, in test.yml's order,
#              then the Rust-only ones; --extra adds the twins of the Nim
#              tests test.yml does not run (the DS ones read $DINGBAT_NDS_ROMS)
#   link       test.yml's link acceptance steps on the Rust harness
#   signaling  the signaling server as deployed: its unit tests, the
#              `signaling` profile built static for x86_64 Linux (musl; a
#              non-Linux desk builds for itself), server.test.mjs against
#              that binary, and the binary with its sha256 in
#              $scratch/signaling (DINGBAT_SIGNALING_TARGET overrides)
#   suite      the ROM suites on the Rust runner and harness: every
#              tests/results*.md must come out as committed
#   tracers    the Nim tracers (tools/rsparity) and dingbat-rs
#   parity     rust/tools/parity.py: lockstep against the Nim cores
#   refs       rust/tools/refs.py check|update: dingbat-rs against the
#              committed tests/trace_refs.txt (needs dingbat-rs: tracers)
#   generated  the generated sources are their generators': both HLE BIOS
#              images (by the .s's SHA-1 without arm-none-eabi binutils)
#              and the GBA dispatch tables
#   rom-cache-key   test.yml's ROM cache key, which rust.yml shares
#
# Env: DINGBAT_ROM_CACHE and DINGBAT_SINGLESTEP_CACHE as test.yml (suite,
# parity, refs), DINGBAT_NDS_ROMS (unit --extra, parity, refs).
# DINGBAT_RUST_BUILDS: cargo/nim builds at once (CI: the core count; a desk:
# 1, one after another). Cargo's own CARGO_BUILD_JOBS still caps each build.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
rust="$root/rust"
T="$rust/target"
scratch=${DINGBAT_CI_SCRATCH:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/dingbat-rs-ci}
logs="$scratch/logs"
if [ -n "${CI:-}" ]; then
  max_builds=${DINGBAT_RUST_BUILDS:-$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)}
else
  max_builds=${DINGBAT_RUST_BUILDS:-1}
fi

# Nim binary test.yml runs -> its Rust twin under rust/target, in test.yml's
# order. Every core feature set needs its own core build, so its own
# --target-dir (cmd_build). state_soak/state_hygiene need none: the Nim
# builds them -d:gba_quirky=false, and the Rust core has no such knob.
UNIT_TESTS="
dingbat_ppucomposite_test        suite/ppucomposite_test
dingbat_ppubgunpack_test         suite/ppubgunpack_test
dingbat_ppuobjlist_test          suite/ppuobjlist_test
dingbat_renderskip_test          suite/render_skip_test
dingbat_mp2kpass_test            suite/mp2k_pass_test
dingbat_savestate_compat_test    suite/savestate_compat_test
dingbat_rewind_test              suite/rewind_test
dingbat_gbapurebase_test         suite/gbapu_rebase_test
dingbat_gbtimedinput_test        suite/gb_timed_input_test
dingbat_gbwindowscx_test         suite/gb_window_scx_test
dingbat_gbobjabortlate_test      suite/gb_obj_abort_late_test
dingbat_gblcdonpacing_test       dotcounter/suite/gb_lcd_on_pacing_test
dingbat_psgagb_test              suite/psg_agb_test
dingbat_state_soak_test          suite/state_soak_test
dingbat_silent_audio_test        suite/silent_audio_test
dingbat_state_hygiene_test       suite/state_hygiene_test
dingbat_ios_api_test             suite/ios_api_test
dingbat_lcdresponse_test         suite/lcdresponse_test
dingbat_savefooter_test          suite/savefooter_test
dingbat_mbc3_test                suite/mbc3_test
dingbat_desktop_netlink_test     suite/desktop_netlink_test
dingbat_gb_rollback_keys_test    suite/gb_rollback_keys_test
dingbat_link_hostile_test        suite/link_hostile_test
dingbat_inflate_bound_test       suite/inflate_bound_test
dingbat_desktop_online_link_test suite/desktop_online_link_test
dingbat_gbartc_test              suite/gba_rtc_test
dingbat_desktop_input_test       suite/desktop_input_test
dingbat_desktop_settings_test    suite/desktop_settings_test
dingbat_desktop_persist_test     suite/desktop_persist_test
dingbat_desktop_lifecycle_test   suite/desktop_lifecycle_test
dingbat_desktop_nds_test         suite/desktop_nds_test
dingbat_desktop_modal_test       suite/desktop_modal_test
dingbat_clipreplay_test          suite/clip_replay_test
dingbat_cyclelaws_test           suite/cyclelaws_test
dingbat_swihalt_test             suite/swihalt_test
dingbat_irqburst_test            suite/irqburst_test
"
# Twins whose Nim originals test.yml does not run (nimble tasks): `unit
# --extra`. No ROMs beyond tests/roms; the DS ones skip what is not in
# $DINGBAT_NDS_ROMS.
EXTRA_TESTS="
mbc7_test sgb_test gb_printer_test cheats_test cheats_integration_test timestretch_test
nds_cheats_test nds_cpu_test nds_boot_test nds_hle_bios_test nds_3d_test nds_2d_test
nds_spu_test nds_savestate_test nds_periph_test nds_system_test nds_slot2_test
nds_compat_test nds_testroms_test nds_wifi_test nds_perf_test
"

have_webrtc() { [ -f "$root/deps/webrtc/lib/libwebrtcdc.a" ]; }

# --- background builds (build-tests.sh's pattern; bash 3.2 has no wait -n) --
names=()
pids=()
build_rc=0

start() { # name dir command...
  local name=$1 dir=$2
  shift 2
  while [ "$(jobs -rp | wc -l)" -ge "$max_builds" ]; do sleep 1; done
  echo "== $name: $*"
  (cd "$dir" && "$@") >"$logs/build-$name.log" 2>&1 &
  names+=("$name")
  pids+=($!)
}

await() { # name... (waits for each; a failure prints its log)
  local want i
  for want in "$@"; do
    for i in "${!names[@]}"; do
      [ "${names[$i]}" = "$want" ] && [ -n "${pids[$i]}" ] || continue
      if wait "${pids[$i]}"; then
        echo "built $want ($(tail -1 "$logs/build-$want.log"))"
      else
        echo "::group::BUILD FAILED: $want"
        cat "$logs/build-$want.log"
        echo "::endgroup::"
        build_rc=1
      fi
      pids[$i]=""
    done
  done
}

await_all() { await "${names[@]}"; }

wasm_target_ready() {
  [ -d "$(cd "$rust" && rustc --print sysroot)/lib/rustlib/wasm32-unknown-emscripten" ]
}

cmd_build() {
  mkdir -p "$logs"
  local f=(--frozen --profile suite)
  # suite profile: release code generation, no LTO link per binary. The
  # core builds are single-threaded (codegen-units = 1), so they run side
  # by side; desktop waits for main, whose core it reuses.
  start main "$rust" cargo build "${f[@]}" --workspace --exclude dingbat-cli --exclude dingbat-desktop
  start testbus "$rust" cargo build "${f[@]}" -p dingbat-tests --features cpu_testbus \
    --bin singlestep_test --target-dir target/testbus
  start dotcounter "$rust" cargo build "${f[@]}" -p dingbat-tests --features gb_dot_counter \
    --bin gb_lcd_on_pacing_test --target-dir target/dotcounter
  start coretest "$rust" cargo test --frozen -p dingbat-core --lib --no-run --target-dir target/coretest
  # (a core of its own: cargo test unwinds on a panic, as the iOS library does)
  start iostest "$rust" cargo test --frozen -p dingbat-ios --test panic_fault --test save_writer --no-run --target-dir target/iostest
  # Type-check only: linking needs emcc; deploy-pages.yml builds them.
  if wasm_target_ready; then
    start wasm "$rust" cargo check --frozen --target wasm32-unknown-emscripten \
      -p dingbat-em -p dingbat-em-nds --target-dir target/wasm-check
  elif [ -n "${CI:-}" ]; then
    echo "::error::no wasm32-unknown-emscripten target in this toolchain"
    build_rc=1
  else
    echo "skip wasm check: rustup target add wasm32-unknown-emscripten"
  fi
  await main
  # online links deps/webrtc (.github/scripts/build-webrtc.sh); without it
  # the online test builds against rtc.rs's stub and is not run.
  local feats=test_harness,imgui
  have_webrtc && feats="$feats,online"
  start desktop "$rust" cargo build "${f[@]}" -p dingbat-desktop --no-default-features \
    --features "$feats" --bins
  await_all
  [ "$build_rc" -eq 0 ] && echo "built everything in ${SECONDS}s"
  return "$build_rc"
}

cmd_core() {
  cd "$rust" && cargo test --frozen -p dingbat-core --lib --target-dir target/coretest
}

cmd_ios() {
  cd "$rust" && cargo test --frozen -p dingbat-ios --test panic_fault --test save_writer --target-dir target/iostest
}

# --- running a list of steps, with a table at the end ------------------------
results=()
fails=0

run_step() { # name command...
  local name=$1 t=$SECONDS rc
  shift
  echo "::group::$name"
  "$@"
  rc=$?
  echo "::endgroup::"
  if [ "$rc" -eq 0 ]; then
    results+=("PASS  $name  $((SECONDS - t))s")
  else
    results+=("FAIL  $name  $((SECONDS - t))s  exit $rc")
    echo "::error::$name failed (exit $rc)"
    fails=$((fails + 1))
  fi
}

report() {
  printf '%s\n' "${results[@]}"
  echo "$(printf '%s\n' "${results[@]}" | grep -c '^PASS') passed, $fails failed," \
    "$(printf '%s\n' "${results[@]}" | grep -c '^skip') skipped"
  [ "$fails" -eq 0 ]
}

# test.yml gains a test step and nobody adds its twin here: say so.
check_twins() {
  local n
  for n in $(grep -o '\./dingbat_[a-z0-9_]*' "$root/.github/workflows/test.yml" | sed 's|^\./||' | sort -u); do
    case $n in dingbat_test | dingbat_test_runner) continue ;; esac
    printf '%s\n' "$UNIT_TESTS" | grep -q "^$n " ||
      echo "::warning::test.yml runs ./$n, which has no Rust twin in rust/tools/ci.sh"
  done
}

cmd_unit() {
  check_twins
  cd "$root" || return 1
  local nim rs
  while read -r nim rs; do
    [ -n "$nim" ] || continue
    if [ "$nim" = dingbat_desktop_online_link_test ] && ! have_webrtc; then
      results+=("skip  $nim  (no deps/webrtc)")
      continue
    fi
    if [ ! -x "$T/$rs" ]; then
      results+=("FAIL  $nim  not built: $T/$rs")
      fails=$((fails + 1))
      continue
    fi
    run_step "$nim -> $rs" "$T/$rs"
  done <<<"$UNIT_TESTS"
  # No Nim twin: the threads the apps use. iOS keeps its rewind ring on a
  # worker, which rewind_test above runs inline.
  run_step "rewind_test, the ring on a worker" env DINGBAT_REWIND_THREAD=1 "$T/suite/rewind_test"
  run_step "thread_move_test" "$T/suite/thread_move_test"
  # Nor these: every range-checked state field refused by name, and the
  # fast paths (idle-loop skipping, the flat ROM map) against the slow ones.
  run_step "state_fields_test" "$T/suite/state_fields_test"
  run_step "fastpath_test" "$T/suite/fastpath_test"
  if [ "${1:-}" = --extra ]; then
    # From a directory of their own: some write pictures to the current one.
    mkdir -p "$scratch/extra"
    ln -sfn "$root/tests" "$scratch/extra/tests"
    cd "$scratch/extra" || return 1
    for nim in $EXTRA_TESTS; do run_step "$nim" "$T/suite/$nim"; done
    # These two take ROMs: copies, so nothing is written beside tests/roms'.
    cp "$root/tests/roms/inputrec.gba" "$root/tests/roms/gblinktest.gb" .
    run_step "rewind_codec_test" "$T/suite/rewind_codec_test" inputrec.gba 120
    run_step "gb_rollback_test" "$T/suite/gb_rollback_test" gblinktest.gb gblinktest.gb 600
  fi
  report
}

cmd_link() {
  cd "$root" || return 1
  local H="$T/suite/dingbat_test" w="$scratch/link"
  mkdir -p "$w"
  # test.yml's "GB HBlank-DMA re-entrancy": pass = the process survives.
  run_step "gbhdmatest" "$H" tests/roms/gbhdmatest.gbc --mode=screenshot --timeout=120 --screenshot="$w/hdmatest.ppm"
  # "Link acceptance (in-process lockstep)"
  run_step "linktest" "$H" tests/roms/linktest.gba --mode=linktest --timeout=600
  run_step "linkskew" "$H" tests/roms/linkskew.gba --mode=linktest --timeout=600
  run_step "normlinktest" "$H" tests/roms/normlinktest.gba --mode=normlinktest --timeout=600
  run_step "norm32linktest" "$H" tests/roms/norm32linktest.gba --mode=norm32linktest --timeout=600
  run_step "attachtest" "$H" tests/roms/attachtest.gba --mode=attachtest --timeout=1200
  run_step "rollback" "$H" tests/roms/inputrec.gba --mode=rollback
  run_step "rollbacknet" "$H" tests/roms/inputrec.gba --mode=rollbacknet
  run_step "rollbacksync" "$H" tests/roms/inputrec.gba --mode=rollbacksync
  # "Speculative rollback acceptance"
  run_step "speclink multi" "$H" tests/roms/linktest.gba --mode=speclink \
    --link-contract=multi --netlink-delay-ms 30 --timeout=800
  run_step "speclink normal" "$H" tests/roms/normlinktest.gba --mode=speclink \
    --link-contract=normal --netlink-delay-ms 30 --timeout=800
  run_step "speclink normal32" "$H" tests/roms/norm32linktest.gba --mode=speclink \
    --link-contract=normal32 --netlink-delay-ms 30 --timeout=800
  run_step "speclinkbench" "$H" tests/roms/speclinkbench.gba --mode=speclinkbench \
    --netlink-delay-ms 50 --timeout=20000
  # "Link acceptance (networked, localhost)"
  run_net() {
    local rom=$1 contract=$2 port=$3 pid crc lrc
    "$H" "$rom" --mode=netlink --link-contract="$contract" \
      --listen "$port" --timeout 1200 >"$w/listener-$contract.log" 2>&1 &
    pid=$!
    sleep 1
    "$H" "$rom" --mode=netlink --link-contract="$contract" \
      --connect 127.0.0.1:"$port" --timeout 1200
    crc=$?
    wait "$pid"
    lrc=$?
    cat "$w/listener-$contract.log"
    [ "$crc" -eq 0 ] && [ "$lrc" -eq 0 ] && grep -q "NETLINK LINKTEST: PASS" "$w/listener-$contract.log"
  }
  run_step "netlink multi" run_net tests/roms/linktest.gba multi 7788
  run_step "netlink normal" run_net tests/roms/normlinktest.gba normal 7789
  run_step "netlink normal32" run_net tests/roms/norm32linktest.gba normal32 7790
  report
}

cmd_signaling() {
  local target bin out="$scratch/signaling" sum
  if [ "$(uname -s)" = Linux ]; then
    target=${DINGBAT_SIGNALING_TARGET:-x86_64-unknown-linux-musl}
  else
    target=${DINGBAT_SIGNALING_TARGET:-$(cd "$rust" && rustc -vV | sed -n 's/^host: //p')}
  fi
  bin="$T/$target/signaling/dingbat-signaling"
  (cd "$rust" && cargo test --frozen -p dingbat-signaling) || return 1
  (cd "$rust" && cargo build --frozen --profile signaling --target "$target" -p dingbat-signaling) || return 1
  case $target in
    *-linux-musl*)
      # Static: it runs on any x86_64 Linux, whatever its libc.
      file "$bin" | grep -Eq 'static(ally|-pie) linked' || { file "$bin"; echo "not static" >&2; return 1; } ;;
  esac
  # SIGNAL_CMD is split on spaces: the path must have none.
  (cd "$root" && SIGNAL_CMD="$bin" node web/signaling/server.test.mjs) || return 1
  rm -rf "$out"
  mkdir -p "$out"
  cp "$bin" "$out/dingbat-signaling"
  if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi
  (cd "$out" && $sum dingbat-signaling > dingbat-signaling.sha256 && cat dingbat-signaling.sha256)
  echo "$target" > "$out/TARGET"
}

cmd_suite() {
  local work="$scratch/suite" out rc bad=0 f b
  out="$work/results"
  rm -rf "$work"
  mkdir -p "$out"
  # The runner reads these two as the previous run (regressions); it writes
  # all six. The rest are not copied, so one it fails to write is missing.
  cp "$root/tests/results.md" "$root/tests/results_singlestep.md" "$out/"
  # Its own directory: the runner runs ./singlestep_test from the current
  # directory and reads tests/roms relative to it; this leaves the
  # checkout's ./singlestep_test (the Nim one, on a desk) alone.
  ln -s "$root/tests" "$work/tests"
  ln -s "$T/testbus/suite/singlestep_test" "$work/singlestep_test"
  export DINGBAT_TEST_HARNESS="$T/suite/dingbat_test"
  export DINGBAT_RESULTS_DIR="$out"
  # As test.yml: DocBoy framebuffer rows stop at 10M ticks.
  export DINGBAT_DOCBOY_FB_MAX_TICKS=${DINGBAT_DOCBOY_FB_MAX_TICKS:-10000000}
  (cd "$work" && "$T/suite/dingbat_test_runner")
  rc=$?
  echo "runner exit $rc in ${SECONDS}s"
  for f in "$root"/tests/results*.md; do
    b=$(basename "$f")
    if [ ! -f "$out/$b" ]; then
      echo "::error file=tests/$b::the Rust runner did not write $b"
      bad=1
    elif diff <(grep -v '^\*Generated:' "$f") <(grep -v '^\*Generated:' "$out/$b") >"$out/$b.diff"; then
      echo "$b: as committed"
    else
      echo "::error file=tests/$b::the Rust runner's $b differs from the committed one (< committed, > Rust)"
      head -60 "$out/$b.diff"
      bad=1
    fi
  done
  for f in "$out"/results*.md; do
    b=$(basename "$f")
    [ -f "$root/tests/$b" ] || { echo "::error::the Rust runner wrote $b, which is not committed"; bad=1; }
  done
  [ "$rc" -eq 0 ] && [ "$bad" -eq 0 ]
}

cmd_tracers() {
  mkdir -p "$logs"
  local c flags
  # Each tracer's build line is in its header; the nimcaches sit under
  # rust/target (gitignored).
  for c in gb gba nds; do
    flags=(-d:test_harness -d:release --hints:off --path:src --nimcache:"$T/nimcache-rsparity/$c")
    case $c in
      gb) flags+=(-d:gbfuzz_trace) ;;
      gba) flags+=(-d:gbatrace) ;;
    esac
    start "${c}trace_nim" "$root" nim c "${flags[@]}" -o:"$root/${c}trace_nim" "tools/rsparity/${c}trace.nim"
  done
  # lockstep.py runs rust/target/release/dingbat-rs. rust.yml turns the
  # release profile's fat LTO off for it (CARGO_PROFILE_RELEASE_LTO);
  # the hashes are the same, the build minutes shorter.
  start dingbat-rs "$rust" cargo build --frozen --release -p dingbat-cli
  await_all
  return "$build_rc"
}

cmd_parity() {
  python3 "$rust/tools/parity.py" "$@"
}

cmd_refs() {
  python3 "$rust/tools/refs.py" "$@"
}

cmd_generated() {
  cd "$root" || return 1
  run_step "GBA HLE BIOS image" sh tools/gba_hle_bios.sh --check
  run_step "DS HLE BIOS image" sh tools/nds_hle_bios.sh --check
  run_step "GBA dispatch tables" python3 rust/tools/gen_gba_luts.py --check
  report
}

cmd_rom_cache_key() {
  # test.yml's `key: test-roms-${{ runner.os }}-...`, with the OS filled in.
  local key
  key=$(sed -n 's/^[[:space:]]*key: \(test-roms-\)\${{ runner\.os }}\(-.*\)$/\1'"${RUNNER_OS:-Linux}"'\2/p' \
    "$root/.github/workflows/test.yml" | head -1)
  case $key in
    "" | *'${{'*) echo "no plain test-roms key in test.yml (rust/tools/ci.sh reads it)" >&2; return 1 ;;
  esac
  echo "$key"
}

case ${1:-} in
  build) cmd_build ;;
  core) cmd_core ;;
  ios) cmd_ios ;;
  unit) shift; cmd_unit "$@" ;;
  link) cmd_link ;;
  signaling) cmd_signaling ;;
  suite) cmd_suite ;;
  tracers) cmd_tracers ;;
  parity) shift; cmd_parity "$@" ;;
  refs) shift; cmd_refs "$@" ;;
  generated) cmd_generated ;;
  rom-cache-key) cmd_rom_cache_key ;;
  *)
    sed -n '2,/^set /p' "$0" | sed '$d'
    exit 2
    ;;
esac
