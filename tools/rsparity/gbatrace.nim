## The GBA counterpart of gbtrace.nim: one line per frame that the Rust
## runner's `gbatrace` must print identically.
##
##   gbatrace <rom> <frames> [--press=<frame>:<btn>,...] [--dump=<frame>:<path>]
##            [--insn=<frame>]   one line per instruction during that frame
##
## Build: nim c -d:test_harness -d:release -d:gbatrace --path:src -o:gbatrace_nim
##        tools/rsparity/gbatrace.nim

import std/[os, strutils, strformat]
import dingbat/gba/gba
import dingbat/common/[serialize, input]

proc main() =
  var rom = ""
  var frames = 60
  var insn_frame = -1
  var dump_frame = -1
  var dump_path = ""
  var presses: seq[(int, Input)]
  var positional = 0
  for a in commandLineParams():
    if a.startsWith("--insn="): insn_frame = parseInt(a[7 .. ^1])
    elif a.startsWith("--dump="):
      let p = a[7 .. ^1].split(':', 1)
      dump_frame = parseInt(p[0]); dump_path = p[1]
    elif a.startsWith("--press="):
      for item in a[8 .. ^1].split(','):
        let p = item.split(':')
        presses.add (parseInt(p[0]), parseEnum[Input](p[1].toUpperAscii))
    else:
      if positional == 0: rom = a else: frames = parseInt(a)
      inc positional
  let gba = new_gba("", rom, run_bios = false, use_hle = true)
  gba.post_init()
  gba.enable_deterministic_rtc(1_700_000_000)
  # A fresh chip and nothing written back, whatever sits beside the ROM.
  for i in 0 ..< gba.storage.memory.len: gba.storage.memory[i] = 0xFF
  gba.storage.save_path = ""
  var tracing = false
  when defined(gbatrace):
    gbatrace_hook = proc() =
      if tracing:
        var line = "I"
        for i in 0 .. 15: line.add " " & toHex(gba.cpu.r[i], 8)
        line.add " cpsr=" & toHex(uint32(gba.cpu.cpsr), 8)
        line.add " t=" & $(int64(gba.scheduler.cycles) + int64(gba.bus.cycles))
        echo line
  for f in 0 ..< frames:
    for (pf, btn) in presses:
      if pf == f: gba.handle_input(btn, true)
      if pf + 6 == f: gba.handle_input(btn, false)
    if f == dump_frame: writeFile(dump_path, gba.state_payload())
    tracing = f == insn_frame
    gba.step_frame()
    tracing = false
    # TRACE_LAST=1: only the last frame is hashed and printed (speed runs).
    if getEnv("TRACE_LAST") == "1" and f != frames - 1: continue
    let st = gba.state_payload()
    let fb = gba.ppu.framebuffer
    let fbh = fnv1a(toOpenArray(cast[ptr UncheckedArray[byte]](unsafeAddr fb[0]), 0, fb.len * 2 - 1))
    echo &"F {f} fb={fbh:08X} st={fnv1a(st):08X} len={st.len} pc={gba.cpu.r[15]:08X}"

main()
