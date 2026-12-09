## The Nim side of the Rust port's lockstep check: runs the GB core headless
## and prints one line per frame that the Rust runner (rust/crates/dingbat-cli,
## `gbtrace`) must print identically. Diff the two outputs; the first differing
## line is the first frame the port diverges on.
##
##   gbtrace <rom> <frames> [--dmg|--cgb] [--press=<frame>:<btn>,...]
##           [--insn=<frame>]          one line per instruction during that frame
##           [--dump=<frame>:<path>]   write the state payload entering that frame
##
## Build: nim c -d:test_harness -d:release -d:gbfuzz_trace --path:src
##        -o:gbtrace_nim tools/rsparity/gbtrace.nim

import std/[os, strutils, strformat, parseutils]
import dingbat/gb/gb
import dingbat/common/[serialize, input]

proc main() =
  var rom = ""
  var frames = 60
  var force_dmg, force_cgb = false
  var insn_frame = -1
  var dump_frame = -1
  var dump_path = ""
  var presses: seq[(int, Input)]
  var positional = 0
  for a in commandLineParams():
    if a == "--dmg": force_dmg = true
    elif a == "--cgb": force_cgb = true
    elif a.startsWith("--insn="): insn_frame = parseInt(a[7 .. ^1])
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
  enable_deterministic_gb_rtc(1_700_000_000)
  let gb = new_gb("", rom, headless = true, run_bios = false,
                  force_cgb = force_cgb, force_dmg = force_dmg)
  gb.post_init()
  gb.cartridge.sav_path = ""
  var tracing = false
  gbfuzz_trace_hook = proc(pc: uint16; opcode: uint8) =
    if tracing:
      echo &"I {pc:04X} {opcode:02X} af={gb.cpu.af:04X} bc={gb.cpu.bc:04X} de={gb.cpu.de:04X} hl={gb.cpu.hl:04X} sp={gb.cpu.sp:04X} cyc={uint64(gb.scheduler.cycles)} ly={gb.ppu.ly}"
  for f in 0 ..< frames:
    for (pf, btn) in presses:
      if pf == f: gb.handle_input(btn, true)
      if pf + 6 == f: gb.handle_input(btn, false)
    if f == dump_frame: writeFile(dump_path, gb.state_payload())
    tracing = f == insn_frame
    gb.step_frame()
    tracing = false
    # TRACE_LAST=1: only the last frame is hashed and printed (speed runs).
    if getEnv("TRACE_LAST") == "1" and f != frames - 1: continue
    let st = gb.state_payload()
    let fb = gb.ppu.framebuffer
    let fbh = fnv1a(toOpenArray(cast[ptr UncheckedArray[byte]](unsafeAddr fb[0]), 0, fb.len * 2 - 1))
    echo &"F {f} fb={fbh:08X} st={fnv1a(st):08X} len={st.len} pc={gb.cpu.pc:04X} cyc={uint64(gb.scheduler.cycles)}"

main()
