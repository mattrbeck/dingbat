## The DS counterpart of gbtrace.nim: one line per frame that the Rust
## runner's `ndstrace` must print identically. HLE BIOS, direct boot, clock
## pinned to 2004-01-01.
##
##   ndstrace <rom> <frames> [--press=<frame>:<btn>,...] [--touch=<frame>:<x>:<y>,...]
##            [--dump=<frame>:<path>]
##
## Build: nim c -d:test_harness -d:release --path:src -o:ndstrace_nim
##        tools/rsparity/ndstrace.nim

import std/[os, strutils, strformat]
import dingbat/nds/[nds, savestate]
import dingbat/nds/io/[rtc, input, spu]
import dingbat/gba/rtc_calendar
import dingbat/common/serialize

proc hash16(fb: openArray[uint16]): uint32 =
  fnv1a(toOpenArray(cast[ptr UncheckedArray[byte]](unsafeAddr fb[0]), 0, fb.len * 2 - 1))

proc main() =
  var rom = ""
  var frames = 60
  var dump_frame = -1
  var dump_path = ""
  var presses: seq[(int, NdsButton)]
  var touches: seq[(int, int, int)]
  var positional = 0
  for a in commandLineParams():
    if a.startsWith("--dump="):
      let p = a[7 .. ^1].split(':', 1)
      dump_frame = parseInt(p[0]); dump_path = p[1]
    elif a.startsWith("--press="):
      for item in a[8 .. ^1].split(','):
        let p = item.split(':')
        presses.add (parseInt(p[0]), parseEnum[NdsButton]("nb" & p[1]))
    elif a.startsWith("--touch="):
      for item in a[8 .. ^1].split(','):
        let p = item.split(':')
        touches.add (parseInt(p[0]), parseInt(p[1]), parseInt(p[2]))
    else:
      if positional == 0: rom = a else: frames = parseInt(a)
      inc positional
  let data = readFile(rom)
  var bytes = newSeq[uint8](data.len)
  if data.len > 0: copyMem(addr bytes[0], unsafeAddr data[0], data.len)
  let n = new_nds(bytes, @[], @[], @[], force_hle = true)
  n.rtc.set_fixed_clock(n.sched, to_calendar_seconds(2004, 1, 1, 0, 0, 0))
  # TRACE_AUDIO=<path>: the frame's samples (f32 stereo) appended to a file.
  var audio: File = nil
  if getEnv("TRACE_AUDIO").len > 0: audio = open(getEnv("TRACE_AUDIO"), fmWrite)
  for f in 0 ..< frames:
    for (pf, btn) in presses:
      if pf == f: n.set_button(btn, true)
      if pf + 6 == f: n.set_button(btn, false)
    for (tf, x, y) in touches:
      if tf == f: n.set_touch(x, y, true)
      if tf + 6 == f: n.set_touch(x, y, false)
    if f == dump_frame: writeFile(dump_path, n.state_payload())
    n.run_frame()
    if audio != nil:
      let pcm = n.spu.take_samples()
      if pcm.len > 0: discard audio.writeBuffer(unsafeAddr pcm[0], pcm.len * 4)
    # TRACE_LAST=1: only the last frame is hashed and printed (speed runs).
    if getEnv("TRACE_LAST") == "1" and f != frames - 1: continue
    let st = n.state_payload()
    echo &"F {f} top={hash16(n.gpu.top):08X} bot={hash16(n.gpu.bottom):08X} st={fnv1a(st):08X} len={st.len} pc9={n.arm9.r[15]:08X} pc7={n.arm7.r[15]:08X}"

main()
