## Holds each Rust-ported module to its Nim original: same inputs, same bytes
## out. Build rust/ first (cargo build --release -p dingbat-ffi).

import std/[monotimes, times, strformat, os]
import dingbat/common/[lz4, input]
import dingbat/gb/gb
import dingbat/rs/ffi

var fails = 0
template check(name: string; cond: bool) =
  if not cond:
    inc fails
    echo "FAIL ", name

var seed = 0x2545F491'u32
proc rnd(): uint32 =
  seed = seed xor (seed shl 13); seed = seed xor (seed shr 17); seed = seed xor (seed shl 5)
  seed

proc sample(n, density: int): string =
  ## A rewind-delta-like buffer: zeros with clustered changed bytes.
  result = newString(n)
  var i = 0
  while i < n:
    if int(rnd() mod 100) < density:
      for _ in 0 ..< int(rnd() mod 24) + 1:
        if i < n: result[i] = char(rnd() and 0xFF); inc i
    else:
      i += int(rnd() mod 300) + 1

block lz4:
  var nimT, rsT: Duration
  for round in 0 ..< 200:
    let s = sample(int(rnd() mod 300_000), int(rnd() mod 60))
    let t0 = getMonoTime()
    let a = lz4CompressNim(s)
    let t1 = getMonoTime()
    let b = rsLz4Compress(s)
    let t2 = getMonoTime()
    nimT += t1 - t0; rsT += t2 - t1
    check "lz4 compress bytes " & $round, a == b
    check "lz4 decompress " & $round, rsLz4Decompress(a, s.len) == s
    check "lz4 decompress nohint " & $round, rsLz4Decompress(a) == lz4DecompressNim(a)
  for bad in ["\x10", "\x00\x01", "\x00\x01\x00"]:
    var nimMsg, rsMsg = ""
    try: discard lz4DecompressNim(bad) except ValueError as e: nimMsg = e.msg
    try: discard rsLz4Decompress(bad) except ValueError as e: rsMsg = e.msg
    check "lz4 error text", nimMsg.len > 0 and nimMsg == rsMsg
  echo &"lz4: compress nim {nimT.inMilliseconds} ms, rust {rsT.inMilliseconds} ms"

proc gbLockstep(path: string; frames: int) =
  ## The Nim core and the Rust core, in one process, frame for frame. Midway
  ## each side loads the other's save state and both must carry on identically.
  let rom = readFile(path)
  enable_deterministic_gb_rtc(1_700_000_000)
  rsGbFreezeRtc(1_700_000_000)
  let a = new_gb("", path, headless = true, run_bios = false)
  a.post_init()
  a.cartridge.sav_path = ""
  let b = rsNewGb(rom)
  check "gb boots " & path, not b.isNil
  var nimT, rsT: Duration
  for f in 0 ..< frames:
    if f == 30:
      a.handle_input(Input.START, true); b.handle_input(ord(Input.START), true)
    if f == 36:
      a.handle_input(Input.START, false); b.handle_input(ord(Input.START), false)
    if f == frames div 2:
      let sa = a.state_payload()
      let sb = b.state_payload()
      check "gb cross-load into rust", b.apply_state_payload(sa)
      a.apply_state_payload(sb)
    let t0 = getMonoTime()
    a.step_frame()
    let t1 = getMonoTime()
    b.step_frame()
    let t2 = getMonoTime()
    nimT += t1 - t0; rsT += t2 - t1
    discard rsAudioTake()
    let fa = a.ppu.framebuffer
    if not equalMem(unsafeAddr fa[0], b.framebuffer, fa.len * 2):
      check &"gb framebuffer {path} frame {f}", false
      break
    if a.state_payload() != b.state_payload():
      check &"gb state {path} frame {f}", false
      break
  b.free()
  echo &"gb lockstep {extractFilename(path)}: {frames} frames, nim {nimT.inMilliseconds} ms, rust {rsT.inMilliseconds} ms"

for i in 1 .. paramCount():
  gbLockstep(paramStr(i), 1200)

if fails == 0: echo "rust parity: all passed"
quit(if fails == 0: 0 else: 1)
