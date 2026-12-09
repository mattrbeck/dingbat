## Holds each Rust-ported module to its Nim original: same inputs, same bytes
## out. Build rust/ first (cargo build --release -p dingbat-ffi).

import std/[monotimes, times, strformat, os]
import dingbat/common/lz4
import dingbat/common/input as cinput
import dingbat/gb/gb
import dingbat/gba/gba
import dingbat/gba/rtc_calendar
import dingbat/nds/[nds, savestate]
import dingbat/nds/io/[rtc, input]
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
      a.handle_input(cinput.Input.START, true); b.handle_input(ord(cinput.Input.START), true)
    if f == 36:
      a.handle_input(cinput.Input.START, false); b.handle_input(ord(cinput.Input.START), false)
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

proc gbaLockstep(path: string; frames: int) =
  let rom = readFile(path)
  let a = new_gba("", path, run_bios = false, use_hle = true)
  a.post_init()
  a.enable_deterministic_rtc(1_700_000_000)
  for i in 0 ..< a.storage.memory.len: a.storage.memory[i] = 0xFF
  a.storage.save_path = ""
  let b = rsNewGba(rom)
  check "gba boots " & path, not b.isNil
  b.freeze_rtc(1_700_000_000)
  b.set_audio_owner(false)   # no audio thread here to drain the queue
  var nimT, rsT: Duration
  for f in 0 ..< frames:
    if f mod 120 == 60:
      a.handle_input(cinput.Input.A, true); b.handle_input(ord(cinput.Input.A), true)
    if f mod 120 == 66:
      a.handle_input(cinput.Input.A, false); b.handle_input(ord(cinput.Input.A), false)
    if f == frames div 2:
      let sa = gba.state_payload(a)
      let sb = b.state_payload()
      check "gba cross-load into rust", b.apply_state_payload(sa)
      gba.apply_state_payload(a, sb)
    let t0 = getMonoTime()
    gba.step_frame(a)
    let t1 = getMonoTime()
    b.step_frame()
    let t2 = getMonoTime()
    nimT += t1 - t0; rsT += t2 - t1
    discard rsAudioTake()
    if not equalMem(addr a.ppu.framebuffer[0], b.framebuffer, a.ppu.framebuffer.len * 2):
      check &"gba framebuffer {path} frame {f}", false
      break
    if gba.state_payload(a) != b.state_payload():
      check &"gba state {path} frame {f}", false
      break
  b.free()
  echo &"gba lockstep {extractFilename(path)}: {frames} frames, nim {nimT.inMilliseconds} ms, rust {rsT.inMilliseconds} ms"

proc ndsLockstep(path: string; frames: int) =
  let rom = readFile(path)
  var bytes = newSeq[uint8](rom.len)
  copyMem(addr bytes[0], unsafeAddr rom[0], rom.len)
  let a = new_nds(bytes, @[], @[], @[], force_hle = true)
  let clock = to_calendar_seconds(2004, 1, 1, 0, 0, 0)
  a.rtc.set_fixed_clock(a.sched, clock)
  let b = rsNewNds(rom)
  check "nds boots " & path, not b.isNil
  b.set_fixed_clock(clock)
  var nimT, rsT: Duration
  for f in 0 ..< frames:
    if f mod 120 == 60:
      a.set_button(nbA, true); b.set_button(ord(nbA), true)
    if f mod 120 == 66:
      a.set_button(nbA, false); b.set_button(ord(nbA), false)
    if f == frames div 2:
      let sa = savestate.state_payload(a)
      let sb = b.state_payload()
      check "nds cross-load into rust", b.load_state_payload(sa)
      check "nds cross-load into nim", a.load_state_payload(sb)
    let t0 = getMonoTime()
    a.run_frame()
    let t1 = getMonoTime()
    b.run_frame()
    let t2 = getMonoTime()
    nimT += t1 - t0; rsT += t2 - t1
    if not equalMem(addr a.gpu.top[0], b.screen(false), 256 * 192 * 2) or
       not equalMem(addr a.gpu.bottom[0], b.screen(true), 256 * 192 * 2):
      check &"nds screens {path} frame {f}", false
      break
    if f mod 10 == 0 and savestate.state_payload(a) != b.state_payload():
      check &"nds state {path} frame {f}", false
      break
  b.free()
  echo &"nds lockstep {extractFilename(path)}: {frames} frames, nim {nimT.inMilliseconds} ms, rust {rsT.inMilliseconds} ms"

for i in 1 .. paramCount():
  let p = paramStr(i)
  case splitFile(p).ext
  of ".gba": gbaLockstep(p, 1200)
  of ".nds": ndsLockstep(p, 600)
  else: gbLockstep(p, 1200)

if fails == 0: echo "rust parity: all passed"
quit(if fails == 0: 0 else: 1)
