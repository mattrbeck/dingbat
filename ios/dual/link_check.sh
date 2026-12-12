#!/bin/sh
# One online link session with each phone on a different core
# (ios/dual/link_check.c): for each pair of games and each latency, phone A
# (host) on Nim and phone B (guest) on Rust, then the other way round; the
# trace of each role must be the same whichever core played it. Then the
# same-core controls: each recorded role replayed alone on the core the
# other phone ran (A on Nim fed by a Nim B, ...), which must write the
# recorded trace again. Last, local 2P on each core. Exits 1 when anything
# differs.
#
#   ios/dual/link_check.sh [-f frames] [-l "0 2 5 jitter"] [-j jobs] <rom0>[,<rom1>][@N]...
#
# A pair is the host's game, the guest's (one ROM: both play it); a suffix
# @N sets LINK_SOLO_FRAMES for it (link test ROMs: @0). A ROM's
# .sav beside it goes with the phone that owns that game (copied; the
# originals are only read). Env: WORK (scratch), DUAL_LIB (a built dual
# libdingbat.a directory to link instead of building, e.g.
# $WORK/lib/macosx), otherwise as build-dual-core.sh (SKIP_BUILD, NIM_LIB,
# RUST_LIB); LINK_SOLO_FRAMES as link_check.c (0 for link test ROMs).
set -eu
REPO=$(cd "$(dirname "$0")/../.." && pwd)
WORK=${WORK:-${TMPDIR:-/tmp}/dingbat-dual}
export WORK
FRAMES=3000
LATS="0 2 5 jitter"
JOBS=2
PAIRS=""
while [ $# -gt 0 ]; do
  case "$1" in
    -f) FRAMES=$2; shift 2 ;;
    -l) LATS=$2; shift 2 ;;
    -j) JOBS=$2; shift 2 ;;
    *) PAIRS="$PAIRS $1"; shift ;;
  esac
done
[ -n "$PAIRS" ] || { echo "usage: $0 [-f frames] [-l latencies] [-j jobs] <rom0>[,<rom1>]..." >&2; exit 2; }

if [ -z "${DUAL_LIB:-}" ]; then
  OUT="$WORK/lib" sh "$REPO/ios/build-dual-core.sh" mac
  DUAL_LIB=$WORK/lib/macosx
fi
BIN=$WORK/link_check
xcrun clang -O2 -DDINGBAT_DUAL_CORE -DDINGBAT_RUST_CORE -I"$REPO/ios/include" \
  "$REPO/ios/dual/link_check.c" -L"$DUAL_LIB" -ldingbat -lcompression -liconv \
  -framework Security -framework CoreFoundation -o "$BIN"

phone() { # dir, own rom, friend's rom
  rm -rf "$1"; mkdir -p "$1"
  cp -c "$2" "$1/game.${2##*.}" 2>/dev/null || cp "$2" "$1/game.${2##*.}"
  [ -f "${2%.*}.sav" ] && cp "${2%.*}.sav" "$1/game.sav"
  cp -c "$3" "$1/remote.${3##*.}" 2>/dev/null || cp "$3" "$1/remote.${3##*.}"
  return 0
}

one() { # pair, latency -> $WORK/link/<name>/<lat>/result.txt; 0 = pass
  pair=$1; lat=$2
  case "$pair" in *@*) LINK_SOLO_FRAMES=${pair##*@}; export LINK_SOLO_FRAMES; pair=${pair%@*} ;; esac
  rom0=${pair%%,*}; rom1=${pair#*,}
  name=$(basename "${rom0%.*}")_$(basename "${rom1%.*}")
  d=$WORK/link/$name/$lat
  rm -rf "$d"; mkdir -p "$d"
  out=$d/result.txt
  ok=0
  {
    echo "== $name, latency $lat, $FRAMES frames, solo run ${LINK_SOLO_FRAMES:-300}"
    for cfg in nim-rust rust-nim; do
      a=${cfg%-*}; b=${cfg#*-}
      phone "$d/$cfg/A" "$rom0" "$rom1"
      phone "$d/$cfg/B" "$rom1" "$rom0"
      echo " A=$a B=$b:"
      "$BIN" live "$a" "$b" "$d/$cfg/A" "$d/$cfg/B" "$FRAMES" "$lat" || ok=1
    done
    for r in A B; do
      if cmp -s "$d/nim-rust/$r/trace.txt" "$d/rust-nim/$r/trace.txt"; then
        echo " role $r: the same trace on Nim and on Rust ($(wc -l < "$d/nim-rust/$r/trace.txt" | tr -d ' ') lines)"
      else
        echo " role $r: TRACES DIFFER (Nim's, Rust's):"
        diff "$d/nim-rust/$r/trace.txt" "$d/rust-nim/$r/trace.txt" | head -6
        ok=1
      fi
    done
    # same-core controls: a role fed by what the same core sent in the other role
    #   Nim/Nim: B from nim-rust (fed by a Nim A) and A from rust-nim (fed by a Nim B), on Nim
    #   Rust/Rust: A from nim-rust (fed by a Rust B) and B from rust-nim (fed by a Rust A), on Rust
    for c in "nim nim-rust B 1" "nim rust-nim A 0" "rust nim-rust A 0" "rust rust-nim B 1"; do
      read -r core run role player <<EOF2
$c
EOF2
      other=A; [ "$role" = A ] && other=B
      rd=$d/replay-$core-$run-$role
      if [ "$role" = A ]; then phone "$rd" "$rom0" "$rom1"; else phone "$rd" "$rom1" "$rom0"; fi
      echo " control: role $role of $run on $core alone, fed by the recorded $other:"
      "$BIN" replay "$core" "$player" "$rd" "$d/$run/$other" "$d/$run/$role/trace.txt" || ok=1
    done
    [ $ok = 0 ] && echo " PASS" || echo " FAIL"
  } > "$out" 2>&1
  cat "$out"
  return $ok
}

fail=0
STATUS=$WORK/link/status
mkdir -p "$WORK/link"; : > "$STATUS"
running=0
for pair in $PAIRS; do
  for lat in $LATS; do
    ( one "$pair" "$lat" || echo "FAIL $pair $lat" >> "$STATUS" ) &
    running=$((running + 1))
    if [ $running -ge "$JOBS" ]; then wait; running=0; fi
  done
done
wait
[ -s "$STATUS" ] && { cat "$STATUS"; fail=1; }

# local 2P: one core runs both players; the pictures on Nim and Rust
for pair in $PAIRS; do
  pair=${pair%@*}
  rom0=${pair%%,*}
  name=$(basename "${rom0%.*}")
  d=$WORK/link/2p-$name
  for c in nim rust; do
    rm -rf "$d/$c"; mkdir -p "$d/$c"
    cp "$rom0" "$d/$c/p1.${rom0##*.}"; cp "$rom0" "$d/$c/p2.${rom0##*.}"
    "$BIN" link2p "$c" "$d/$c/p1.${rom0##*.}" "$d/$c/p2.${rom0##*.}" "$FRAMES" > "$d/$c.txt" || fail=1
  done
  if cmp -s "$d/nim.txt" "$d/rust.txt"; then
    echo "2P $name: the same on both cores ($(tail -1 "$d/nim.txt"))"
  else
    echo "2P $name: DIFFERS"; diff "$d/nim.txt" "$d/rust.txt" | head -4; fail=1
  fi
done
exit $fail
