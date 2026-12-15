#!/bin/sh
# The desktop app linking online, end to end: the real app (gui_driver:
# hidden, muted, scratch HOME) started with --online CODE pairs through a
# local signaling server (web/signaling/server.js) with online_peer
# (rust/crates/dingbat-desktop/src/bin/online_peer.rs),
# both play attachtest.gba to frame N, and each logs both cores' checksum
# there: equal, and the ROM's link rounds done, or the link is broken.
# A shot of the window is left at $OUT_SHOT if set.
#
# Needs node, SDL 3 and a display (macOS, or Linux under X). From the repo
# root:  tests/desktop_online_e2e.sh
set -u

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root" || exit 1
work=$(mktemp -d)
srv=""
trap 'kill $srv 2>/dev/null; rm -rf "$work"' EXIT
frames=${FRAMES:-900}
# Without the two variables both are built (needs deps/webrtc:
# .github/scripts/build-webrtc.sh deps/webrtc).
t="$root/rust/target/gui_driver"
bin=${DINGBAT_GUI_BIN:-$t/testrel/dingbat}
peer=${ONLINE_PEER_BIN:-$t/testrel/online_peer}
if [ -z "${DINGBAT_GUI_BIN:-}" ]; then
  (cd rust && cargo build --profile testrel --target-dir "$t" -p dingbat-desktop \
    --features gui_driver,online --bin dingbat) > "$work/build.log" 2>&1 \
    || { tail -20 "$work/build.log"; exit 1; }
fi
if [ -z "${ONLINE_PEER_BIN:-}" ]; then
  (cd rust && cargo build --profile testrel --target-dir "$t" -p dingbat-desktop \
    --no-default-features --features test_harness,online --bin online_peer) \
    > "$work/build.log" 2>&1 || { tail -20 "$work/build.log"; exit 1; }
fi

port=$((20000 + $$ % 20000))
node web/signaling/server.js "$port" > "$work/server.log" 2>&1 &
srv=$!
sleep 1
code="E2E$$"

mkdir -p "$work/home/.config/dingbat" "$work/drive"
printf -- '---\nmute: true\n' > "$work/home/.config/dingbat/dingbat.yml"
shot=${OUT_SHOT:-$work/shot.png}
# The app plays to the stop frame by itself. Once both sides have logged
# their checksum (however slow the runner), the driver shoots and quits it:
# the driver reads commands as they are appended.
: > "$work/drive/cmd"
HOME="$work/home" DINGBAT_DRIVE="$work/drive" DINGBAT_LINK_STOP_AT="$frames" SDL_AUDIO_DRIVER=dummy \
  "$bin" --signal "ws://127.0.0.1:$port" --online "$code" tests/roms/attachtest.gba \
  > "$work/app.log" 2>&1 &
app=$!
"$peer" tests/roms/attachtest.gba "$code" --signal="ws://127.0.0.1:$port" --frames="$frames" \
  --timeout=$((frames / 60 + 150)) --warmup=20 > "$work/peer.log" 2>&1 &
peer_pid=$!
i=0
while [ $i -lt 1500 ]; do  # 150 s
  grep -q '^ONLINE CHECKSUM' "$work/app.log" && grep -q '^ONLINE CHECKSUM' "$work/peer.log" && break
  kill -0 $peer_pid 2>/dev/null || break
  sleep 0.1
  i=$((i + 1))
done
printf '1 shot %s\n2 quit\n' "$shot" >> "$work/drive/cmd"
wait $peer_pid
peer_rc=$?
wait $app
app_rc=$?

fails=0
check() {  # check <what> <got> <want>
  if [ "$2" = "$3" ]; then echo "  ok    $1"
  else echo "  FAIL  $1: got '$2', want '$3'"; fails=$((fails + 1)); fi
}
app_sum=$(grep '^ONLINE CHECKSUM' "$work/app.log" | head -1)
peer_sum=$(grep '^ONLINE CHECKSUM' "$work/peer.log" | head -1)
check "peer finished" "$peer_rc" "0"
check "app quit cleanly" "$app_rc" "0"
check "app reached frame $frames with the friend's inputs" "$(echo "$app_sum" | cut -d' ' -f3)" "$frames"
check "both sides' cores agree" "$app_sum" "$peer_sum"
check "link rounds done on both cores" "$(grep -c 'linktest mark 0xCAFE' "$work/peer.log")" "2"
check "the friend heard the app's goodbye" "$(grep -c 'Your friend disconnected' "$work/peer.log")" "1"
if [ $fails -ne 0 ]; then
  echo "--- app.log"; tail -30 "$work/app.log"
  echo "--- peer.log"; tail -30 "$work/peer.log"
  exit 1
fi
echo "all passed"
