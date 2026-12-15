# Link cable: how to use it

`multiplayer.md` carries the design notes and wire format; this is the practical guide.

## The model

A link session is lockstep over **emulated** time, not real time:

- Each core runs its own deterministic scheduler; cores free-run only within a bounded
  window of each other (in-process: 512-cycle slices; network: 16384 cycles past the
  peer's newest CLOCK beacon).
- An SIO transfer resolves at one exact emulated cycle on every participant. If a peer
  has not reached that cycle, the initiator stalls its emulated clock. Latency slows
  emulation during link activity and can never desync it.
- Transfer data and roles follow GBATEK ("SIO Multi-Player Mode", "SIO Normal Mode"):
  parent/child SI/SD/ID bits, full-duplex normal-mode exchange.

| Layer | File |
|---|---|
| SIO driver interface (`SioDriver`; null = no cable, loopback = plug wired to itself) | `rust/crates/dingbat-core/src/gba/serial.rs` |
| In-process lockstep, N cores | `rust/crates/dingbat-core/src/gba/link.rs`, `rust/crates/dingbat-core/src/gb/link.rs` |
| Wire protocol (length-prefixed LE frames: HELLO/CLOCK/TRANSFER/REPLY/BYE) | `rust/crates/dingbat-core/src/common/linkproto.rs` |
| Transport-independent protocol core (bounded-lead sync, non-blocking state machine) | `rust/crates/dingbat-core/src/gba/netcore.rs` |
| TCP transport (native only) | `rust/crates/dingbat-core/src/gba/netlink.rs` |
| Browser transport: WebRTC DataChannel + room-code signaling | `web/netplay.js`, `web/signaling/` |

## Web: local 2-player (one machine)

GBA tiles have a **2P** button: two linked cores side by side. Player 1 = keyboard +
touch, Player 2 = gamepad; independent saves (P2 under `save:<rom>-p2`, seeded from P1's);
audio is P1's. Rewind, speed, save states and sav import/export are hidden in link mode;
pause and reset act on both cores.

## Web: online play with a room code

GBA tiles also carry **HOST** and **JOIN**. Host picks the game and gets a short code
(e.g. `KJ4-Q7N`); Join enters it. Each side runs only its own core with its own save. A
**Waiting for your friend…** badge shows while the emulated clock is stalled on the remote side.
Rewind, speed, save states, load-save and reset are hidden; pause is local. If your friend
leaves, your game keeps running and sees a yanked cable. Different ROM checksums (e.g.
Ruby↔Sapphire) are a warn-and-confirm, not a block.

Running it locally:

```
node web/signaling/server.js   # ws://localhost:8790 (or rust/crates/dingbat-signaling)
python3 web/serve.py           # http://localhost:8765
```

Open two tabs, Host in one, Join in the other. `?linkdelay=50` adds 50 ms of send latency
per side; `?signal=ws://host:port` points at another signaling server (on a loopback, LAN or
`.local` page only: the public site ignores it, since the Drive broker shares the signaling
host). Connections are STUN-only: a strict-NAT/CGNAT pair gets a
"Couldn't connect directly to your friend" error.

## Native: online, with the web and iOS

The desktop's Link Cable window opens on **Online**: type a code, Connect, and a friend
who types the same code (on dingbat.gg, the iPhone app or another desktop) is linked, a
Game Boy or a GBA game, as the web does it: the same signaling server, WebRTC data
channel and input rollback, so every pairing of the three works
(`rust/crates/dingbat-desktop/src/online_link.rs`, a port of the iOS app's `NetLink.swift`; the
manual code exchange is iOS and web only). A dropped connection resumes, pause and 2x
are shared, and rewind, fast forward, cheats and state loading are off while linked.
On every platform a link ends only when a player disconnects or quits, or when the
friend is gone for good (redialed for 3 minutes); a quiet cable never ends it, since no
game's cable pattern can be told from outside.
`--online CODE` connects on start; `--signal ws://host:port` points at another server.

It links libdatachannel and mbedTLS statically:
`.github/scripts/build-webrtc.sh deps/webrtc` builds them (cmake, a C++ compiler and
python3), and `--features online` links them. Tests: `rust/crates/dingbat-desktop/src/bin/desktop_online_link_test.rs` (two links in one process),
`tests/desktop_online_e2e.sh` (the app itself) and `web/e2e/link-native.e2e.mjs` (a
browser and a native player, byte-identical states); all need node for the local
signaling server.

## Native: two processes over TCP

The native GUI's Link Cable window also hosts or joins a TCP session (under Advanced).
That link is cycle-level and GBA only, and pairs only with another desktop. The test harness does
the same headlessly:

```
./dingbat_test <rom> --mode=netlink --listen 7788 --timeout 1200           # unit 0
./dingbat_test <rom> --mode=netlink --connect <hostA>:7788 --timeout 1200  # unit 1
```

The harness's HELLO requires both sides to run the same ROM (CRC-32); the GUI's Link
Cable window and `--listen`/`--connect` accept a different one, so cross-version games
(Ruby↔Sapphire) link. `--netlink-delay-ms N` adds artificial per-message latency. Over
the internet the listener's port must be reachable.

**Two windows on one computer** (the Link Cable window auto-pairs them over localhost)
cannot open the same ROM file: the second is refused, since both would write one `.sav`,
each over the other's progress, and share the save-state slots and cheats. Open a
different game in each (Ruby and Sapphire), or a copy of the ROM file under another name,
which gets its own `.sav`. A copy under the same file name in another folder is refused
too (its save states would be shared). The lock is an OS advisory lock in the config
folder (`~/.config/dingbat/locks`; `%APPDATA%\dingbat\locks` on Windows), which the OS
drops when a window closes or crashes.

## Acceptance tests (CI: `.github/workflows/test.yml`)

| ROM (`tests/roms/`) | Covers | Contract |
|---|---|---|
| `linktest.gba` | Multi mode: parent/child roles, SIOMULTI latches, serial IRQs | 16 rounds, parent `0xA000\|r`, child `0xB000\|r` |
| `normlinktest.gba` | Normal 8-bit: internal/external clock, full-duplex swap, IRQs | 16 rounds, master `0xC0\|r`, slave `0xD0\|r` |
| `norm32linktest.gba` | Normal 32-bit: SIODATA32 swap | 16 rounds, master `0xA5A50000\|r`, slave `0x5A5A0000\|r` |
| `attachtest.gba` | Cable plugged in after boot (`netlink_attach`) | in-process only; `--attach-after N` cable-less frames (default 10) |

```
./dingbat_test tests/roms/linktest.gba --mode=linktest --timeout=600   # likewise normlinktest, norm32linktest, attachtest
./dingbat_test tests/roms/norm32linktest.gba --mode=netlink --link-contract=normal32 --listen 7790 --timeout 1200 &
./dingbat_test tests/roms/norm32linktest.gba --mode=netlink --link-contract=normal32 --connect 127.0.0.1:7790 --timeout 1200
```

Each prints `... PASS (16 ... rounds ...)`. The ROMs build from their `.s` sources with
`arm-none-eabi-as -mcpu=arm7tdmi` + `objcopy -O binary`; the committed binaries are what CI runs.

## What to expect during play

Stalls are normal: each transfer round-trip stalls the initiator until the peer catches
up — invisible on localhost, visible on transfer-heavy screens at 50 ms RTT. Pausing one
side stalls the other. A clean shutdown sends BYE; the survivor's game sees a yanked cable.
