## DS HLE BIOS (src/dingbat/nds/hle_bios.nim + hle_bios.s) against the real
## BIOS, SWI by SWI, inside the emulator.
##
## Each case puts a two-instruction program in main RAM (`swi N` then
## `b .`), sets the registers and the memory the SWI reads, runs the machine
## until the CPU reaches the `b .`, and compares registers and the memory
## the SWI writes. With Nintendo's dumps present (--bios DIR,
## $DINGBAT_NDS_BIOS, or the default path below) every case runs on both
## BIOSes and must agree; without them the HLE side is checked against the
## expected results this file computes itself (the compressed streams are
## generated here from known data).
##
##   nim c -r -d:release -d:test_harness --path:src tests/nds_hle_bios_test.nim [--bios DIR] [-v]

import std/[os, strutils, random, sequtils, math]
import dingbat/nds/nds

var failures = 0
var passes = 0
var verbose = false
let trace_name = getEnv("HLE_TRACE")

proc check(cond: bool; msg: string; detail = "") =
  if cond:
    inc passes
    if verbose: echo "  [PASS] ", msg, (if detail.len > 0: "  (" & detail & ")" else: "")
  else:
    echo "  [FAIL] ", msg, (if detail.len > 0: "  (" & detail & ")" else: "")
    failures.inc

iterator vals[T](a: openArray[T]): T =
  ## Loop values by copy, so closures in the loop body can capture them.
  for i in 0 ..< a.len: yield a[i]

proc h(v: uint32): string = "0x" & toHex(v, 8)

# ---------------------------------------------------------------------------
# Machine

const
  CODE9 = 0x02100000'u32     ## the swi + b . for the ARM9
  CODE7 = 0x02180000'u32     ## ... and for the ARM7
  SRC = 0x02200000'u32       ## SWI input data
  DST = 0x02280000'u32       ## SWI output
  INFO = 0x02300000'u32      ## BitUnPack info, callback table, temp buffer
  CB = 0x02310000'u32        ## callback code
  HANDLER = 0x02320000'u32   ## user IRQ handler
  LOG = 0x02330000'u32       ## what the probing IRQ handler saw
  SENTINEL = 0x5E5E5E5E'u32  ## fills the stacks, to show what was written
  DTCM_BASE = 0x00800000'u32 ## where direct boot puts the ARM9 DTCM

proc mini_rom(): seq[uint8] =
  ## A header plus `b .` for each CPU: ARM9 at 0x02000000, ARM7 at
  ## 0x02380000. The cases take a CPU over from there.
  result = newSeq[uint8](0x1000)
  proc w32(r: var seq[uint8]; o: int; v: uint32) =
    for i in 0..3: r[o + i] = uint8((v shr (8 * i)) and 0xFF)
  for i, c in "HLEBIOSTEST": result[i] = uint8(c)
  result.w32(0x20, 0x200); result.w32(0x24, 0x02000000); result.w32(0x28, 0x02000000)
  result.w32(0x2C, 4)
  result.w32(0x30, 0x204); result.w32(0x34, 0x02380000); result.w32(0x38, 0x02380000)
  result.w32(0x3C, 4)
  result.w32(0x200, 0xEAFFFFFE'u32)
  result.w32(0x204, 0xEAFFFFFE'u32)

var bios9, bios7: seq[uint8]
let rom = mini_rom()

proc machine(hle: bool): NDS =
  new_nds(rom, bios9, bios7, @[], force_hle = hle)

proc w8(n: NDS; a: uint32; v: uint8) = write8(Arm9Bus(nds: n), a, v)
proc w16(n: NDS; a: uint32; v: uint16) = write16(Arm9Bus(nds: n), a, v)
proc w32(n: NDS; a: uint32; v: uint32) = write32(Arm9Bus(nds: n), a, v)
proc r8(n: NDS; a: uint32): uint8 = uint8(read8(Arm9Bus(nds: n), a))
proc r32(n: NDS; a: uint32): uint32 = read32(Arm9Bus(nds: n), a)
proc w32_7(n: NDS; a: uint32; v: uint32) = write32(Arm7Bus(nds: n), a, v)
proc r32_7(n: NDS; a: uint32): uint32 = read32(Arm7Bus(nds: n), a)

proc put(n: NDS; a: uint32; data: openArray[uint8]) =
  for i, b in data: n.w8(a + uint32(i), b)

proc get(n: NDS; a: uint32; len: int): seq[uint8] =
  for i in 0 ..< len: result.add n.r8(a + uint32(i))

# ---------------------------------------------------------------------------
# Running one SWI

type
  Outcome = object
    returned: bool
    r: array[16, uint32]
    cpsr: uint32
    mem: seq[seq[uint8]]
    words: seq[uint32]       ## extra words a case reads back (flags, logs)

  Watch = object
    name: string
    a: uint32
    expect: uint32
    mask: uint32             ## the bits that count

  Case = object
    name: string
    arm9: bool
    num: uint32
    thumb: bool
    regs: array[13, uint32]
    irqs_on: bool            ## CPSR I clear while the SWI runs
    flags: uint32            ## the caller's N/Z/C/V
    limit: int64             ## master cycles before giving up
    setup: proc (n: NDS)
    windows: seq[(uint32, int)]
    readback: proc (n: NDS): seq[uint32]
    ignore: set[0..16]       ## registers (16 = cpsr) not compared with the real BIOS
    expect_mem: seq[seq[uint8]]       ## HLE-only check, per window (empty = skip)
    expect_regs: seq[(int, uint32)]   ## HLE-only check (16 = cpsr)
    watch: seq[Watch]        ## memory words read back after the run, and
                             ## what the HLE must leave in them
    expect_return: bool

proc default_regs(): array[13, uint32] =
  for i in 0..12: result[i] = 0xA0A0A000'u32 + uint32(i)

proc run_cpu[B](n: NDS; cpu: ArmCpu[B]; c: Case; code: uint32): Outcome =
  let done = if c.thumb: code + 2 else: code + 4
  if c.thumb:
    n.w16(code, uint16(0xDF00'u32 or c.num))
    n.w16(code + 2, 0xE7FE'u16)
  else:
    n.w32(code, 0xEF000000'u32 or (c.num shl 16))
    n.w32(code + 4, 0xEAFFFFFE'u32)
  if c.arm9:
    cpu.set_mode_sp(mSVC, DTCM_BASE + 0x3F00)
    cpu.set_mode_sp(mIRQ, DTCM_BASE + 0x3E00)
    cpu.set_mode_sp(mSYS, DTCM_BASE + 0x3D00)
  else:
    cpu.set_mode_sp(mSVC, 0x0380FF00'u32)
    cpu.set_mode_sp(mIRQ, 0x0380FE00'u32)
    cpu.set_mode_sp(mSYS, 0x0380F000'u32)
  cpu.set_cpsr(uint32(mSYS) or (if c.irqs_on: 0'u32 else: FLAG_I) or FLAG_F or c.flags)
  if c.thumb: cpu.cpsr = cpu.cpsr or FLAG_T
  for i in 0..12: cpu.r[i] = c.regs[i]
  cpu.r[14] = 0x0E0E0E0E'u32
  cpu.next_pc = code
  cpu.halted = false
  let limit = n.sched.now + (if c.limit > 0: c.limit else: 4_000_000'i64)
  if trace_name.len > 0 and c.name.startsWith(trace_name):
    # HLE_TRACE=<case name prefix>: single-step the CPU under test, print
    for _ in 0 ..< 400:
      echo "  ", h(cpu.next_pc), "  ", cpu.reg_dump()
      if cpu.next_pc == done: break
      cpu.step()
  while n.sched.now < limit:
    n.run_until(n.sched.now + 64)
    if cpu.next_pc == done and not cpu.halted:
      result.returned = true
      break
  for i in 0..14: result.r[i] = cpu.r[i]
  result.r[15] = cpu.next_pc
  result.cpsr = cpu.cpsr

proc run_case(c: Case; hle: bool): Outcome =
  let n = machine(hle)
  if c.setup != nil: c.setup(n)
  result = if c.arm9: run_cpu(n, n.arm9, c, CODE9) else: run_cpu(n, n.arm7, c, CODE7)
  for (a, len) in c.windows: result.mem.add n.get(a, len)
  if c.readback != nil: result.words = c.readback(n)
  for w in c.watch:
    # the ARM7's own RAM (its stacks) is only on its bus
    result.words.add((if (w.a shr 24) == 3: n.r32_7(w.a) else: n.r32(w.a)) and w.mask)

proc hexdiff(a, b: seq[uint8]): string =
  for i in 0 ..< min(a.len, b.len):
    if a[i] != b[i]:
      return "first difference at +0x" & toHex(i, 4) & ": " & toHex(a[i], 2) &
             " vs " & toHex(b[i], 2)
  "lengths " & $a.len & " vs " & $b.len

var have_real = false

proc run(c: Case) =
  let tag = (if c.arm9: "ARM9 " else: "ARM7 ") & c.name
  let hle = run_case(c, true)
  check(hle.returned == c.expect_return, tag & ": HLE " &
        (if c.expect_return: "returns" else: "keeps waiting"),
        "pc=" & h(hle.r[15]))
  for wi, exp in c.expect_mem:
    if exp.len > 0:
      check(hle.mem[wi] == exp, tag & ": HLE output window " & $wi & " as expected",
            hexdiff(hle.mem[wi], exp))
  for (ri, v) in c.expect_regs:
    let got = if ri == 16: hle.cpsr else: hle.r[ri]
    check(got == v, tag & ": HLE " & (if ri == 16: "cpsr" else: "r" & $ri) & " = " & h(v),
          "got " & h(got))
  let watched = hle.words.len - c.watch.len
  for i, w in c.watch:
    check(hle.words[watched + i] == w.expect, tag & ": HLE " & w.name & " = " & h(w.expect),
          "got " & h(hle.words[watched + i]))
  if not have_real: return
  let real = run_case(c, false)
  check(real.returned == hle.returned, tag & ": returns like the real BIOS",
        "real " & $real.returned & " hle " & $hle.returned)
  if not real.returned:
    return
  for i in 0..15:
    if i notin c.ignore:
      check(real.r[i] == hle.r[i], tag & ": r" & $i & " matches the real BIOS",
            "real " & h(real.r[i]) & " hle " & h(hle.r[i]))
  if 16 notin c.ignore:
    check(real.cpsr == hle.cpsr, tag & ": cpsr matches the real BIOS",
          "real " & h(real.cpsr) & " hle " & h(hle.cpsr))
  for wi in 0 ..< real.mem.len:
    check(real.mem[wi] == hle.mem[wi], tag & ": memory window " & $wi &
          " matches the real BIOS", hexdiff(real.mem[wi], hle.mem[wi]))
  for wi in 0 ..< real.words.len:
    let what = if wi < watched: "readback word " & $wi else: c.watch[wi - watched].name
    check(real.words[wi] == hle.words[wi], tag & ": " & what &
          " matches the real BIOS", "real " & h(real.words[wi]) & " hle " & h(hle.words[wi]))

proc base_case(name: string; arm9: bool; num: uint32): Case =
  Case(name: name, arm9: arm9, num: num, regs: default_regs(), expect_return: true)

# ---------------------------------------------------------------------------
# Stream generators (the expected output is known by construction)

var rng = initRand(0x5EED)

proc random_bytes(n: int; alphabet = 256): seq[uint8] =
  for _ in 0 ..< n: result.add uint8(rng.rand(alphabet - 1))

proc header(kind, size: int): seq[uint8] =
  let v = uint32(kind) or (uint32(size) shl 8)
  @[uint8(v and 0xFF), uint8((v shr 8) and 0xFF), uint8((v shr 16) and 0xFF),
    uint8(v shr 24)]

proc window(d: seq[uint8]; len: int): seq[uint8] =
  ## The first `len` bytes of the expected output, zero-padded.
  result = d[0 ..< min(len, d.len)]
  while result.len < len: result.add 0

proc even(d: seq[uint8]): seq[uint8] =
  ## What a 16-bit-write decompressor leaves: an odd last byte stays in its
  ## half-built halfword and is never stored.
  d[0 ..< (d.len and not 1)]

proc pad4(s: var seq[uint8]) =
  while (s.len and 3) != 0: s.add 0

proc lz77_stream(size: int; min_disp = 1): (seq[uint8], seq[uint8]) =
  ## A random valid LZ77 stream: literals and back-references
  ## (distance >= min_disp) over what has been produced so far. The
  ## expected output runs to the end of the last token, past `size`, as
  ## the console's decompressors write it.
  var data: seq[uint8]
  var s = header(0x10, size)
  while data.len < size:
    let flag_at = s.len
    s.add 0
    var flags = 0'u8
    for blk in 0 ..< 8:
      if data.len >= size: break
      let disp = if data.len > 0: 1 + rng.rand(min(data.len, 4096) - 1) else: 0
      if disp >= min_disp and rng.rand(1) == 1:
        let length = 3 + rng.rand(15)
        flags = flags or (0x80'u8 shr blk)
        s.add uint8(((length - 3) shl 4) or ((disp - 1) shr 8))
        s.add uint8((disp - 1) and 0xFF)
        for _ in 0 ..< length:
          data.add data[data.len - disp]
      else:
        let b = uint8(rng.rand(255))
        s.add b
        data.add b
    s[flag_at] = flags
  s.pad4()
  (s, data)

proc rl_stream(size: int): (seq[uint8], seq[uint8]) =
  var data: seq[uint8]
  var s = header(0x30, size)
  while data.len < size:
    if rng.rand(1) == 1:
      let n = 3 + rng.rand(127)
      let b = uint8(rng.rand(255))
      s.add uint8(0x80 or (n - 3))
      s.add b
      for _ in 0 ..< n: data.add b
    else:
      let n = 1 + rng.rand(127)
      s.add uint8(n - 1)
      for _ in 0 ..< n:
        let b = uint8(rng.rand(255))
        s.add b
        data.add b
  s.pad4()
  (s, data)

proc huff_stream(size: int; bits: int): (seq[uint8], seq[uint8]) =
  ## A complete binary tree in BFS order (node i at table offset i, the
  ## size byte being "node 0"), depth 4 for 4-bit data (16 leaves, one per
  ## nibble) or depth 5 for 8-bit (32 random symbols), then a random
  ## bitstream decoded here for the expected output.
  let depth = if bits == 4: 4 else: 5
  let leaves = 1 shl depth
  var syms: seq[uint8]
  if bits == 4:
    syms = toSeq(0'u8 .. 15'u8)
    rng.shuffle(syms)
  else:
    syms = random_bytes(leaves)
  var s = header(0x20 or bits, size)
  var table = newSeq[uint8](2 * leaves)
  table[0] = uint8(leaves - 1)               # (2 * leaves) / 2 - 1
  for i in 1 ..< leaves:
    var node = uint8(i - (i and not 1) div 2 - 1)
    if i >= leaves div 2: node = node or 0xC0  # both children are data
    table[i] = node
  for k in 0 ..< leaves: table[leaves + k] = syms[k]
  s.add table
  var data: seq[uint8]
  var outw = 0'u32
  var outbits = 0
  var produced = 0
  var bitstream: seq[uint32]
  var cur = 0'u32
  var nb = 0
  while produced < size:
    let leaf = rng.rand(leaves - 1)
    for d in countdown(depth - 1, 0):
      cur = (cur shl 1) or uint32((leaf shr d) and 1)
      inc nb
      if nb == 32:
        bitstream.add cur
        cur = 0
        nb = 0
    outw = outw or (uint32(syms[leaf]) shl outbits)
    outbits += bits
    if outbits == 32:
      for i in 0..3: data.add uint8((outw shr (8 * i)) and 0xFF)
      produced += 4
      outw = 0
      outbits = 0
  if nb > 0: bitstream.add cur shl (32 - nb)
  for w in bitstream:
    for i in 0..3: s.add uint8((w shr (8 * i)) and 0xFF)
  (s, data)

# ---------------------------------------------------------------------------
# Guest code the cases install

proc install_callbacks(n: NDS) =
  ## CB+0 open, +8 close (logs its r0 at +20, returns 0), +24 get8,
  ## +32 get16, +40 get32, +48 Thumb get8, +52 open failing with -1,
  ## +60 close failing with -1, +0x80 open storing its mode, state, I and F
  ## bits at +0x94. Tables at INFO+0x100 (ARM), +0x120 (Thumb get8, and an
  ## always-null close) and +0x180 (the open at +0x80).
  let code = [0xE5900000'u32, 0xE12FFF1E'u32,                    # open: ldr r0,[r0]
              0xE58F0004'u32, 0xE3A00000'u32, 0xE12FFF1E'u32, 0, # close
              0xE5D00000'u32, 0xE12FFF1E'u32,                    # get8
              0xE1D000B0'u32, 0xE12FFF1E'u32,                    # get16
              0xE5900000'u32, 0xE12FFF1E'u32,                    # get32
              0x47707800'u32,                                    # thumb get8
              0xE3E00000'u32, 0xE12FFF1E'u32,                    # open -> -1
              0xE3E00000'u32, 0xE12FFF1E'u32]                    # close -> -1
  for i, w in code: n.w32(CB + uint32(i * 4), w)
  n.w32(CB + 20, 0xDEADBEEF'u32)
  for i, w in [CB, CB + 8, CB + 24, CB + 32, CB + 40]:
    n.w32(INFO + 0x100 + uint32(i * 4), w)
  for i, w in [CB, 0'u32, CB + 49, CB + 32, CB + 40]:
    n.w32(INFO + 0x120 + uint32(i * 4), w)
  for i, w in [CB + 52, CB + 8, CB + 24, CB + 32, CB + 40]:
    n.w32(INFO + 0x140 + uint32(i * 4), w)
  for i, w in [CB, CB + 60, CB + 24, CB + 32, CB + 40]:
    n.w32(INFO + 0x160 + uint32(i * 4), w)
  for i, w in [0xE10FC000'u32,      # mrs r12, cpsr
               0xE20CC0FF'u32,      # and r12, r12, #0xFF
               0xE58FC004'u32,      # str r12, [pc, #4]
               0xE5900000'u32,      # ldr r0, [r0]
               0xE12FFF1E'u32,      # bx lr
               0xFFFFFFFF'u32]:
    n.w32(CB + 0x80 + uint32(i * 4), w)
  for i, w in [CB + 0x80, CB + 8, CB + 24, CB + 32, CB + 40]:
    n.w32(INFO + 0x180 + uint32(i * 4), w)

proc flags_addr(arm9: bool): uint32 =
  if arm9: DTCM_BASE + 0x3FF8 else: 0x0380FFF8'u32

proc install_irq_handler(n: NDS; arm9: bool) =
  ## Acknowledge IE & IF, OR them into the BIOS check word, count the call
  ## in the word below it.
  let code = [0xE3A0C301'u32, 0xE59C1210'u32, 0xE59C2214'u32, 0xE0011002'u32,
              0xE58C1214'u32, 0xE59F0018'u32, 0xE5902000'u32, 0xE1822001'u32,
              0xE5802000'u32, 0xE5102004'u32, 0xE2822001'u32, 0xE5002004'u32,
              0xE12FFF1E'u32, flags_addr(arm9)]
  let base = HANDLER + (if arm9: 0'u32 else: 0x100'u32)
  for i, w in code: n.w32(base + uint32(i * 4), w)
  if arm9:
    n.w32(DTCM_BASE + 0x3FFC, base)
    n.w32(DTCM_BASE + 0x3FF8, 0)
    n.w32(DTCM_BASE + 0x3FF4, 0)
  else:
    n.w32_7(0x0380FFFC'u32, base)
    n.w32_7(0x0380FFF8'u32, 0)
    n.w32_7(0x0380FFF4'u32, 0)

proc start_timer0(n: NDS; arm9: bool) =
  ## Timer 0 with its IRQ enabled, overflowing every 16 x 1024 system
  ## cycles: rarely enough that no second IRQ lands between the SWI's
  ## return and the end of the run, whichever BIOS ran it.
  if arm9:
    n.w32(0x04000210'u32, 1'u32 shl 3)
    n.w32(0x04000100'u32, 0x00C3FFF0'u32)
  else:
    n.w32_7(0x04000210'u32, 1'u32 shl 3)
    n.w32_7(0x04000100'u32, 0x00C3FFF0'u32)

proc set_ime(n: NDS; arm9: bool; v: uint32) =
  if arm9: n.w32(0x04000208'u32, v) else: n.w32_7(0x04000208'u32, v)

proc irq_words(arm9: bool): proc (n: NDS): seq[uint32] =
  ## Check word, handler call count, IME, IF.
  result = proc (n: NDS): seq[uint32] =
    let f = flags_addr(arm9)
    if arm9: @[n.r32(f), n.r32(f - 4), n.r32(0x04000208'u32)]
    else: @[n.r32_7(f), n.r32_7(f - 4), n.r32_7(0x04000208'u32)]

# The probing IRQ handler: on its first call it logs what a handler can see,
# then it does install_irq_handler's work. Log words (at `log`):
#   0       calls so far
#   1-13    r0-r12 as the handler was entered
#   14, 15  its cpsr and spsr
#   16      sp_irq as the handler was entered
#   17-22   the six words the BIOS stored there (r0-r3, r12, lr)
#   23, 24  the Supervisor sp and lr
#   25      the System sp
const
  LOG_COUNT = 0'u32
  LOG_R0 = 1'u32
  LOG_CPSR = 14'u32
  LOG_SPSR = 15'u32
  LOG_SP_IRQ = 16'u32
  LOG_SAVED = 17'u32
  LOG_SP_SVC = 23'u32
  LOG_LR_SVC = 24'u32
  LOG_SP_SYS = 25'u32
  LOG_WORDS = 26

proc log_addr(arm9: bool): uint32 = LOG + (if arm9: 0'u32 else: 0x100'u32)

proc install_probe_handler(n: NDS; arm9: bool; check_word: uint32) =
  ## `check_word`: the BIOS check word; the handler pointer is the word
  ## above it and the call count irq_words reads the word below.
  let code = [
    0xE92D5FFF'u32,  # stmfd sp!, {r0-r12, lr}
    0xE10F8000'u32,  # mrs   r8, cpsr
    0xE14F9000'u32,  # mrs   r9, spsr
    0xE59F40B4'u32,  # ldr   r4, log
    0xE5945000'u32,  # ldr   r5, [r4]
    0xE2856001'u32,  # add   r6, r5, #1
    0xE5846000'u32,  # str   r6, [r4]           ; calls
    0xE3550000'u32,  # cmp   r5, #0
    0x1A00001A'u32,  # bne   ack                ; only the first call logs
    0xE5848038'u32,  # str   r8, [r4, #56]      ; cpsr
    0xE584903C'u32,  # str   r9, [r4, #60]      ; spsr
    0xE28DA038'u32,  # add   r10, sp, #56
    0xE584A040'u32,  # str   r10, [r4, #64]     ; sp_irq at entry
    0xE3A05000'u32,  # mov   r5, #0
    0xE79D6105'u32,  # 1: ldr r6, [sp, r5, lsl #2]
    0xE0847105'u32,  # add   r7, r4, r5, lsl #2
    0xE5876004'u32,  # str   r6, [r7, #4]       ; r0-r12
    0xE2855001'u32,  # add   r5, r5, #1
    0xE355000D'u32,  # cmp   r5, #13
    0xBAFFFFF9'u32,  # blt   1b
    0xE3A05000'u32,  # mov   r5, #0
    0xE79A6105'u32,  # 2: ldr r6, [r10, r5, lsl #2]
    0xE0847105'u32,  # add   r7, r4, r5, lsl #2
    0xE5876044'u32,  # str   r6, [r7, #68]      ; the BIOS's six words
    0xE2855001'u32,  # add   r5, r5, #1
    0xE3550006'u32,  # cmp   r5, #6
    0xBAFFFFF9'u32,  # blt   2b
    0xE3C8601F'u32,  # bic   r6, r8, #0x1F
    0xE3866013'u32,  # orr   r6, r6, #0x13
    0xE121F006'u32,  # msr   cpsr_c, r6         ; Supervisor
    0xE584D05C'u32,  # str   sp, [r4, #92]
    0xE584E060'u32,  # str   lr, [r4, #96]
    0xE386601F'u32,  # orr   r6, r6, #0x1F
    0xE121F006'u32,  # msr   cpsr_c, r6         ; System
    0xE584D064'u32,  # str   sp, [r4, #100]
    0xE121F008'u32,  # msr   cpsr_c, r8         ; back to IRQ
    0xE3A0C301'u32,  # ack: mov r12, #0x04000000
    0xE59C1210'u32,  # ldr   r1, [r12, #0x210]
    0xE59C2214'u32,  # ldr   r2, [r12, #0x214]
    0xE0011002'u32,  # and   r1, r1, r2
    0xE58C1214'u32,  # str   r1, [r12, #0x214]  ; acknowledge IE & IF
    0xE59F0020'u32,  # ldr   r0, check
    0xE5902000'u32,  # ldr   r2, [r0]
    0xE1822001'u32,  # orr   r2, r2, r1
    0xE5802000'u32,  # str   r2, [r0]           ; into the check word
    0xE5102004'u32,  # ldr   r2, [r0, #-4]
    0xE2822001'u32,  # add   r2, r2, #1
    0xE5002004'u32,  # str   r2, [r0, #-4]      ; irq_words' call count
    0xE8BD5FFF'u32,  # ldmfd sp!, {r0-r12, lr}
    0xE12FFF1E'u32,  # bx    lr
    log_addr(arm9),  # log:
    check_word]      # check:
  let base = HANDLER + (if arm9: 0x400'u32 else: 0x600'u32)
  for i, w in code: n.w32(base + uint32(i * 4), w)
  for i in 0 ..< LOG_WORDS: n.w32(log_addr(arm9) + uint32(i * 4), 0)
  for (a, v) in [(check_word + 4, base), (check_word, 0'u32), (check_word - 4, 0'u32)]:
    if arm9: n.w32(a, v) else: n.w32_7(a, v)

proc stack_tops(arm9: bool): tuple[svc, irq, sys: uint32] =
  ## The stacks run_cpu gives a case.
  if arm9: (DTCM_BASE + 0x3F00, DTCM_BASE + 0x3E00, DTCM_BASE + 0x3D00)
  else: (0x0380FF00'u32, 0x0380FE00'u32, 0x0380F000'u32)

proc fill_stack(n: NDS; arm9: bool; top: uint32) =
  for k in 1'u32 .. 16:
    if arm9: n.w32(top - 4 * k, SENTINEL) else: n.w32_7(top - 4 * k, SENTINEL)

proc watch(c: var Case; name: string; a, expect: uint32; mask = 0xFFFFFFFF'u32) =
  c.watch.add Watch(name: name, a: a, expect: expect, mask: mask)

proc caller_cpsr(c: Case): uint32 =
  uint32(mSYS) or (if c.irqs_on: 0'u32 else: FLAG_I) or FLAG_F or
    (if c.thumb: FLAG_T else: 0'u32) or c.flags

proc expect_swi_frame(c: var Case) =
  ## What the SWI dispatcher leaves for a SWI that runs as guest code: four
  ## words on the Supervisor stack, two on the caller's, and the caller's
  ## r2, r11, r12, sp, lr and status on return. Call once the case's
  ## registers, state and setup are final.
  let t = stack_tops(c.arm9)
  let code = if c.arm9: CODE9 else: CODE7
  let arm9 = c.arm9
  let prev = c.setup
  c.setup = proc (n: NDS) =
    for top in [t.svc, t.irq, t.sys]: fill_stack(n, arm9, top)
    if prev != nil: prev(n)
  c.watch("SVC stack: return address", t.svc - 4, code + (if c.thumb: 2'u32 else: 4'u32))
  c.watch("SVC stack: caller's r12", t.svc - 8, c.regs[12])
  c.watch("SVC stack: caller's r11", t.svc - 12, c.regs[11])
  c.watch("SVC stack: caller's status", t.svc - 16, caller_cpsr(c))
  c.watch("SVC stack: a fifth word (none)", t.svc - 20, SENTINEL)
  c.watch("caller's stack: lr", t.sys - 4, 0x0E0E0E0E'u32)
  c.watch("caller's stack: r2", t.sys - 8, c.regs[2])
  c.expect_regs.add [(2, c.regs[2]), (11, c.regs[11]), (12, c.regs[12]), (13, t.sys),
                     (14, 0x0E0E0E0E'u32), (16, caller_cpsr(c))]

proc expect_intr_wait_regs(c: var Case; mask: uint32) =
  ## IntrWait's registers after the return: r0 = 1, r1 the flags waited
  ## for, r3 the caller's (ARM7) or the end of the DTCM (ARM9).
  if c.expect_return:
    c.expect_regs.add [(0, 1'u32), (1, mask),
                       (3, if c.arm9: DTCM_BASE + 0x4000 else: c.regs[3])]

# ---------------------------------------------------------------------------
# Cases

proc div_cases() =
  let pairs = [(1234'i32, 10'i32), (-1234'i32, 10'i32), (1234'i32, -10'i32),
               (-1234'i32, -10'i32), (0'i32, 7'i32), (7'i32, 7'i32), (1'i32, 3'i32),
               (low(int32), -1'i32), (low(int32), 1'i32), (high(int32), 2'i32),
               (100000'i32, 3'i32), (-5'i32, 2'i32), (0x12345678'i32, 0x1234'i32)]
  for arm9 in vals([true, false]):
    for (a, b) in pairs:
      var c = base_case("Div(" & $a & ", " & $b & ")", arm9, 0x09)
      c.regs[0] = cast[uint32](a)
      c.regs[1] = cast[uint32](b)
      let q = int64(a) div int64(b)
      c.expect_regs = @[(0, uint32(q and 0xFFFFFFFF)),
                        (1, uint32((int64(a) mod int64(b)) and 0xFFFFFFFF)),
                        (3, uint32(abs(q) and 0xFFFFFFFF))]
      run(c)

proc div_random_cases() =
  var r = initRand(0xD1D)
  for arm9 in vals([true, false]):
    for _ in 0 ..< 40:
      let a = cast[int32](uint32(r.next() and 0xFFFFFFFF'u64)) shr r.rand(31)
      var b = cast[int32](uint32(r.next() and 0xFFFFFFFF'u64)) shr r.rand(31)
      if b == 0: b = 3
      var c = base_case("Div(" & $a & ", " & $b & ")", arm9, 0x09)
      c.regs[0] = cast[uint32](a)
      c.regs[1] = cast[uint32](b)
      run(c)
      let x = uint32(r.next() and 0xFFFFFFFF'u64) shr r.rand(31)
      var d = base_case("Sqrt(" & h(x) & ")", arm9, 0x0D)
      d.regs[0] = x
      d.expect_regs = @[(0, uint32(floor(sqrt(float(x)))))]
      d.ignore = {1, 3}     # scratch registers
      run(d)
    # A zero denominator: the console only comes back for |numerator| <= 1
    for a in vals([0'i32, 1, -1]):
      var c = base_case("Div(" & $a & ", 0)", arm9, 0x09)
      c.regs[0] = cast[uint32](a)
      c.regs[1] = 0
      c.limit = 200_000
      run(c)

proc sqrt_cases() =
  for arm9 in vals([true, false]):
    for x in vals([0'u32, 1, 2, 3, 4, 15, 16, 17, 0xFF, 0xFFFF, 0x10000, 0x12345678,
              0x40000000, 0x7FFFFFFF, 0xFFFFFFFF'u32, 0xFFFE0001'u32]):
      var c = base_case("Sqrt(" & h(x) & ")", arm9, 0x0D)
      c.regs[0] = x
      c.expect_regs = @[(0, uint32(floor(sqrt(float(x)))))]
      c.ignore = {1, 3}     # scratch registers
      run(c)

proc copy_cases() =
  let data = random_bytes(0x400)
  for arm9 in vals([true, false]):
    for (name, ctrl, fast) in vals([("CpuSet copy32 x37", 37'u32 or (1'u32 shl 26), false),
                               ("CpuSet fill32 x21", 21'u32 or (5'u32 shl 24), false),
                               ("CpuSet copy16 x41", 41'u32, false),
                               ("CpuSet fill16 x13", 13'u32 or (1'u32 shl 24), false),
                               ("CpuSet count 0", 1'u32 shl 26, false),
                               ("CpuFastSet copy x45", 45'u32, true),
                               ("CpuFastSet fill x19", 19'u32 or (1'u32 shl 24), true),
                               ("CpuFastSet copy x8", 8'u32, true)]):
      var c = base_case(name, arm9, if fast: 0x0C else: 0x0B)
      if not fast: c.ignore = {3}   # CpuSet: r3 = a BIOS-internal address
      c.regs[0] = SRC
      c.regs[1] = DST
      c.regs[2] = ctrl
      c.setup = proc (n: NDS) = n.put(SRC, data)
      c.windows = @[(DST, 0x140)]
      var exp = newSeq[uint8](0x140)
      let count = int(ctrl and 0x1FFFFF)
      let unit = if fast or (ctrl and (1'u32 shl 26)) != 0: 4 else: 2
      let fill = (ctrl and (1'u32 shl 24)) != 0
      for i in 0 ..< count * unit:
        exp[i] = if fill: data[i mod unit] else: data[i]
      c.expect_mem = @[exp]
      run(c)
  # The ARM7 refuses sources in the BIOS; the ARM9 has nothing to refuse.
  var c = base_case("CpuSet from the BIOS area", false, 0x0B)
  c.ignore = {3}
  c.regs[0] = 0x1000
  c.regs[1] = DST
  c.regs[2] = 16'u32 or (1'u32 shl 26)
  c.windows = @[(DST, 0x40)]
  c.expect_mem = @[newSeq[uint8](0x40)]
  run(c)

proc crc_cases() =
  let data = random_bytes(0x100)
  for arm9 in vals([true, false]):
    for (init, len) in vals([(0xFFFF'u32, 0x100'u32), (0'u32, 2'u32), (0x1234'u32, 0x3E'u32),
                        (0xFFFF'u32, 0'u32)]):
      var c = base_case("GetCRC16(" & h(init) & ", len " & $len & ")", arm9, 0x0E)
      c.regs[0] = init
      c.regs[1] = SRC
      c.regs[2] = len
      c.setup = proc (n: NDS) = n.put(SRC, data)
      var crc = init
      for i in 0 ..< int(len):
        crc = crc xor data[i]
        for _ in 0..7: crc = if (crc and 1) != 0: (crc shr 1) xor 0xA001'u32 else: crc shr 1
      c.expect_regs = @[(0, crc)]
      run(c)

proc bitunpack_cases() =
  let data = random_bytes(16)
  for arm9 in vals([true, false]):
    for (sw, dw, offset) in vals([(1, 4, 0'u32), (1, 8, 0x80000001'u32), (2, 8, 3'u32),
                             (4, 8, 0x10'u32), (4, 16, 0x80000000'u32),
                             (8, 32, 0x12345'u32), (2, 4, 1'u32), (8, 8, 0'u32)]):
      var c = base_case("BitUnPack " & $sw & "->" & $dw & " " & h(offset), arm9, 0x10)
      c.regs[0] = SRC
      c.regs[1] = DST
      c.regs[2] = INFO
      let src_len = 8
      c.setup = proc (n: NDS) =
        n.put(SRC, data)
        n.w16(INFO, uint16(src_len))
        n.w8(INFO + 2, uint8(sw))
        n.w8(INFO + 3, uint8(dw))
        n.w32(INFO + 4, offset)
      c.windows = @[(DST, 0x100)]
      var exp = newSeq[uint8](0x100)
      var o = 0
      var acc = 0'u64
      var nbits = 0
      for i in 0 ..< src_len:
        var b = 0
        while b < 8:
          let v = (uint32(data[i]) shr b) and ((1'u32 shl sw) - 1)
          let e = if v != 0 or (offset and 0x80000000'u32) != 0: v + (offset and 0x7FFFFFFF) else: 0
          let m = if dw == 32: 0xFFFFFFFF'u32 else: (1'u32 shl dw) - 1
          acc = acc or (uint64(e and m) shl nbits)
          nbits += dw
          if nbits >= 32:
            for k in 0..3: exp[o + k] = uint8((acc shr (8 * k)) and 0xFF)
            o += 4
            acc = 0
            nbits = 0
          b += sw
      c.expect_mem = @[exp]
      run(c)

proc decompress_cases() =
  for arm9 in vals([true, false]):
    for size in vals([1, 37, 0x200, 0x1000]):
      block:
        let (s, d) = lz77_stream(size)
        var c = base_case("LZ77UnCompReadNormalWrite8bit " & $size, arm9, 0x11)
        c.ignore = {3}
        c.regs[0] = SRC
        c.regs[1] = DST
        c.setup = proc (n: NDS) = n.put(SRC, s)
        c.windows = @[(DST, size + 0x90)]
        c.expect_mem = @[window(d, size + 0x90)]
        run(c)
      block:
        let (s, d) = rl_stream(size)
        var c = base_case("RLUnCompReadNormalWrite8bit " & $size, arm9, 0x14)
        # BIOS-internal values: r3 (ARM9), r0 and r3 (ARM7)
        c.ignore = if arm9: {3} else: {0, 3}
        c.regs[0] = SRC
        c.regs[1] = DST
        c.setup = proc (n: NDS) = n.put(SRC, s)
        c.windows = @[(DST, size + 0x90)]
        c.expect_mem = @[window(d, size + 0x90)]
        run(c)
    if arm9:
      for size in vals([1, 2, 37, 0x100]):
        let d = random_bytes(size)
        var s8 = header(0x81, size)
        var prev = 0'u8
        for i, b in d:
          s8.add(if i == 0: b else: b - prev)
          prev = b
        s8.pad4()
        var c = base_case("Diff8bitUnFilterWrite8bit " & $size, arm9, 0x16)
        c.ignore = {3}
        c.regs[0] = SRC
        c.regs[1] = DST
        c.setup = proc (n: NDS) = n.put(SRC, s8)
        c.windows = @[(DST, size + 0x90)]
        c.expect_mem = @[window(d, size + 0x90)]
        run(c)
      for size in vals([2, 4, 38, 0x100]):
        let d = random_bytes(size)
        var s16 = header(0x82, size)
        var prev = 0'u16
        for i in countup(0, size - 2, 2):
          let v = uint16(d[i]) or (uint16(d[i + 1]) shl 8)
          let e = if i == 0: v else: v - prev
          s16.add uint8(e and 0xFF)
          s16.add uint8(e shr 8)
          prev = v
        s16.pad4()
        var c = base_case("Diff16bitUnFilter " & $size, arm9, 0x18)
        c.ignore = {3}
        c.regs[0] = SRC
        c.regs[1] = DST
        c.setup = proc (n: NDS) = n.put(SRC, s16)
        c.windows = @[(DST, size + 0x90)]
        c.expect_mem = @[window(d, size + 0x90)]
        run(c)

proc callback_cases() =
  for arm9 in vals([true, false]):
    for thumb_cb in vals([false, true]):
      let table = INFO + (if thumb_cb: 0x120'u32 else: 0x100'u32)
      let suffix = if thumb_cb: " (Thumb get8, no close)" else: ""
      for size in vals([2, 38, 0x200, 0x800]):
        block:
          let (s, d) = lz77_stream(size, min_disp = 2)
          var c = base_case("LZ77UnCompReadByCallbackWrite16bit " & $size & suffix, arm9, 0x12)
          c.regs[0] = SRC
          c.regs[1] = DST
          c.regs[2] = 0x12345678
          c.regs[3] = table
          c.setup = proc (n: NDS) =
            n.put(SRC, s)
            install_callbacks(n)
          c.windows = @[(DST, size + 0x90)]
          c.readback = proc (n: NDS): seq[uint32] = @[n.r32(CB + 20)]
          c.expect_mem = @[window(even(d), size + 0x90)]
          c.ignore = {3}
          c.expect_regs = @[(0, uint32(size))]
          run(c)
        block:
          let (s, d) = rl_stream(size)
          var c = base_case("RLUnCompReadByCallbackWrite16bit " & $size & suffix, arm9, 0x15)
          c.regs[0] = SRC
          c.regs[1] = DST
          c.regs[2] = 0
          c.regs[3] = table
          c.setup = proc (n: NDS) =
            n.put(SRC, s)
            install_callbacks(n)
          c.windows = @[(DST, size + 0x90)]
          c.readback = proc (n: NDS): seq[uint32] = @[n.r32(CB + 20)]
          c.expect_mem = @[window(even(d), size + 0x90)]
          c.ignore = {3}
          c.expect_regs = @[(0, uint32(size))]
          run(c)
      for (size, bits) in vals([(4, 8), (0x40, 4), (0x200, 8), (0x400, 4)]):
        let (s, d) = huff_stream(size, bits)
        var c = base_case("HuffUnCompReadByCallback " & $bits & "-bit " & $size & suffix,
                          arm9, 0x13)
        c.regs[0] = SRC
        c.regs[1] = DST
        c.regs[2] = INFO + 0x400
        c.regs[3] = table
        c.setup = proc (n: NDS) =
          n.put(SRC, s)
          install_callbacks(n)
        c.windows = @[(DST, size + 8), (INFO + 0x400, 0x40)]
        c.readback = proc (n: NDS): seq[uint32] = @[n.r32(CB + 20)]
        c.expect_mem = @[d & newSeq[uint8](8), @[]]
        c.ignore = {3}
        c.expect_regs = @[(0, uint32(size))]
        run(c)
    # open / close reporting errors
    for (name, table, num) in vals([("LZ77 callback, open fails", INFO + 0x140, 0x12'u32),
                               ("LZ77 callback, close fails", INFO + 0x160, 0x12'u32),
                               ("RL callback, open fails", INFO + 0x140, 0x15'u32),
                               ("Huffman callback, close fails", INFO + 0x160, 0x13'u32)]):
      let (s, _) = if num == 0x13: huff_stream(8, 8)
                   elif num == 0x12: lz77_stream(16, 2) else: rl_stream(16)
      var c = base_case(name, arm9, num)
      c.regs[0] = SRC
      c.regs[1] = DST
      c.regs[2] = INFO + 0x400
      c.regs[3] = table
      c.setup = proc (n: NDS) =
        n.put(SRC, s)
        install_callbacks(n)
      c.windows = @[(DST, 24)]
      c.expect_regs = @[(0, 0xFFFFFFFF'u32)]
      c.ignore = {3}
      run(c)

proc table_cases() =
  ## ARM7 GetSineTable / GetPitchTable / GetVolumeTable: every index.
  for (name, num, count) in vals([("GetSineTable", 0x1A'u32, 64), ("GetPitchTable", 0x1B'u32, 768),
                             ("GetVolumeTable", 0x1C'u32, 724)]):
    var hle_vals, real_vals: seq[uint32]
    let n_h = machine(true)
    let n_r = if have_real: machine(false) else: nil
    for i in 0 ..< count:
      var c = base_case(name, false, num)
      c.regs[0] = uint32(i)
      hle_vals.add run_cpu(n_h, n_h.arm7, c, CODE7).r[0]
      if have_real: real_vals.add run_cpu(n_r, n_r.arm7, c, CODE7).r[0]
    if have_real:
      var bad = 0
      var first = ""
      for i in 0 ..< count:
        if hle_vals[i] != real_vals[i]:
          if bad == 0: first = "index " & $i & ": real " & h(real_vals[i]) & " hle " & h(hle_vals[i])
          inc bad
      check(bad == 0, "ARM7 " & name & ": all " & $count & " entries match the real BIOS",
            $bad & " differ, " & first)
    else:
      check(hle_vals[^1] != 0, "ARM7 " & name & ": table populated")

proc misc_cases() =
  for arm9 in vals([true, false]):
    block:
      var c = base_case("IsDebugger", arm9, 0x0F)
      c.ignore = {3}
      let scratch = if arm9: 0x027FFFF8'u32 else: 0x027FFFFA'u32
      c.setup = proc (n: NDS) = n.w16(scratch, 0x5A5A)
      c.windows = @[(scratch, 2)]
      c.expect_regs = @[(0, 0'u32)]
      run(c)
    if arm9:
      # with the data cache over the probe the BIOS reports 8 MB (GBATEK
      # "IsDebugger": "Fails on ARM9 when cache is enabled")
      var c = base_case("IsDebugger, data cache on", arm9, 0x0F)
      c.ignore = {1, 3}     # scratch registers: the BIOS leaves r1 = 3 on this path
      c.setup = proc (n: NDS) =
        let b = Arm9Bus(nds: n)
        b.cp15_write(0, 6, 0, 0, 0x0400_0033'u32)   # I/O
        b.cp15_write(0, 6, 1, 0, 0x0200_002F'u32)   # main RAM and mirrors, 16 MB
        b.cp15_write(0, 6, 2, 0, 0xFFFF_001D'u32)   # BIOS
        for r in 3'u32 .. 7: b.cp15_write(0, 6, r, 0, 0)   # the firmware's others off
        b.cp15_write(0, 2, 0, 0, 0x02)              # D-cachable: main RAM
        b.cp15_write(0, 3, 0, 0, 0x02)              # write-back
        b.cp15_write(0, 5, 0, 2, 0x333)
        b.cp15_write(0, 5, 0, 3, 0x333)
        b.cp15_write(0, 1, 0, 0, n.cp15.control or 1 or 4)
      c.expect_regs = @[(0, 1'u32)]
      run(c)
      # only the mirror below cached (BlocksDS's regions: 4 MB cached at
      # 0x02000000, the 16 MB around it not)
      var c2 = c
      c2.name = "IsDebugger, data cache on the mirror only"
      c2.setup = proc (n: NDS) =
        c.setup(n)
        let b = Arm9Bus(nds: n)
        b.cp15_write(0, 6, 3, 0, 0x0200_002B'u32)   # region 3: 4 MB at 0x02000000
        b.cp15_write(0, 2, 0, 0, 0x08)              # cached; region 1 (16 MB) not
        b.cp15_write(0, 3, 0, 0, 0x08)
        b.cp15_write(0, 5, 0, 2, 0x3333)
        b.cp15_write(0, 5, 0, 3, 0x3333)
      run(c2)
    for count in vals([1'u32, 100, 0x1000]):
      var c = base_case("WaitByLoop(" & $count & ")", arm9, 0x03)
      c.regs[0] = count
      c.expect_regs = @[(0, 0'u32)]
      run(c)
    block:  # Thumb caller: the comment byte comes from the halfword
      var c = base_case("Div from Thumb", arm9, 0x09)
      c.thumb = true
      c.regs[0] = 1000
      c.regs[1] = 7
      c.expect_regs = @[(0, 142'u32), (1, 6'u32), (3, 142'u32)]
      run(c)
    block:
      var c = base_case("LZ77 callback from Thumb", arm9, 0x12)
      c.thumb = true
      let (s, d) = lz77_stream(40, 2)
      c.regs[0] = SRC
      c.regs[1] = DST
      c.regs[3] = INFO + 0x100
      c.setup = proc (n: NDS) =
        n.put(SRC, s)
        install_callbacks(n)
      c.windows = @[(DST, 0x40)]
      c.expect_mem = @[window(even(d), 0x40)]
      c.ignore = {3}
      run(c)
  for r0 in vals([0'u32, 1]):
    var c = base_case("SoundBias(" & $r0 & ")", false, 0x08)
    c.regs[0] = r0
    c.regs[1] = 1
    c.setup = proc (n: NDS) = write16(Arm7Bus(nds: n), 0x04000504'u32, 0x100)
    c.readback = proc (n: NDS): seq[uint32] = @[read16(Arm7Bus(nds: n), 0x04000504'u32)]
    c.limit = 2_000_000
    run(c)
  block:
    var c = base_case("CustomPost(1)", true, 0x1F)
    c.regs[0] = 1
    c.readback = proc (n: NDS): seq[uint32] = @[n.r32(0x04000300'u32) and 0xFF]
    run(c)

proc irq_cases() =
  # IntrWait runs with IME=1 unless a case says otherwise, as a game's IRQ
  # setup leaves it. The BIOS only forces IME=1 in its flag checks, and the
  # ARM9 with r0 = 0 halts before the first one: with IME=0 that CP15 halt
  # never ends (GBATEK "Halt": the opcode hangs if IME=0).
  for arm9 in vals([true, false]):
    let f = flags_addr(arm9)
    block:
      var c = base_case("IntrWait(1, timer 0)", arm9, 0x04)
      c.regs[0] = 1
      c.regs[1] = 1'u32 shl 3
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        set_ime(n, arm9, 1)
        start_timer0(n, arm9)
      c.irqs_on = true
      c.readback = irq_words(arm9)
      c.expect_intr_wait_regs(1'u32 shl 3)
      run(c)
    block:
      # A wanted flag already in the check word: the ARM7 returns at once,
      # the ARM9 (GBATEK: bugged) still waits for an IRQ; with none coming
      # it never returns.
      var c = base_case("IntrWait(0, flag already set, no IRQ source)", arm9, 0x04)
      c.regs[0] = 0
      c.regs[1] = 1'u32 shl 3
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        set_ime(n, arm9, 1)
        if arm9: n.w32(f, 1'u32 shl 3) else: n.w32_7(f, 1'u32 shl 3)
      c.irqs_on = true
      c.limit = 400_000
      c.readback = irq_words(arm9)
      c.expect_return = not arm9
      c.expect_intr_wait_regs(1'u32 shl 3)
      run(c)
    block:
      var c = base_case("IntrWait(0, flag already set, timer running)", arm9, 0x04)
      c.regs[0] = 0
      c.regs[1] = 1'u32 shl 3
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        set_ime(n, arm9, 1)
        if arm9: n.w32(f, 1'u32 shl 3) else: n.w32_7(f, 1'u32 shl 3)
        start_timer0(n, arm9)
      c.irqs_on = true
      c.readback = irq_words(arm9)
      c.expect_intr_wait_regs(1'u32 shl 3)
      run(c)
    block:
      var c = base_case("IntrWait(1, flag already set, timer running)", arm9, 0x04)
      c.regs[0] = 1
      c.regs[1] = 1'u32 shl 3
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        set_ime(n, arm9, 1)
        if arm9: n.w32(f, 1'u32 shl 3) else: n.w32_7(f, 1'u32 shl 3)
        start_timer0(n, arm9)
      c.irqs_on = true
      c.readback = irq_words(arm9)
      c.expect_intr_wait_regs(1'u32 shl 3)
      run(c)
    block:
      var c = base_case("IntrWait(0, other flag set, timer running)", arm9, 0x04)
      c.regs[0] = 0
      c.regs[1] = 1'u32 shl 3
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        set_ime(n, arm9, 1)
        if arm9: n.w32(f, 1'u32 shl 4) else: n.w32_7(f, 1'u32 shl 4)
        start_timer0(n, arm9)
      c.irqs_on = true
      c.readback = irq_words(arm9)
      c.expect_intr_wait_regs(1'u32 shl 3)
      run(c)
    # The check word's starting state against r0 and IME: which flags count,
    # (ARM9, r0 = 0) GBATEK's "doesn't work" path, and (ARM9, r0 = 0,
    # IME=0) the halt that never ends.
    for ime in vals([1'u32, 0]):
      for pre in vals([0'u32, 0x10, 0x18, 0x08, 0x80000008'u32]):
        for r0 in vals([0'u32, 1]):
          var c = base_case("IntrWait(" & $r0 & ", timer 0), IME=" & $ime &
                            ", check word " & h(pre), arm9, 0x04)
          c.regs[0] = r0
          c.regs[1] = 1'u32 shl 3
          c.setup = proc (n: NDS) =
            install_irq_handler(n, arm9)
            set_ime(n, arm9, ime)
            if arm9: n.w32(f, pre) else: n.w32_7(f, pre)
            start_timer0(n, arm9)
          c.irqs_on = true
          c.readback = irq_words(arm9)
          c.expect_return = not (arm9 and r0 == 0 and ime == 0)
          if not c.expect_return: c.limit = 400_000
          c.expect_intr_wait_regs(1'u32 shl 3)
          run(c)
    block:
      var c = base_case("VBlankIntrWait", arm9, 0x05)
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        if arm9:
          n.w32(0x04000210'u32, 1)
          n.w16(0x04000004'u32, 1'u16 shl 3)
        else:
          n.w32_7(0x04000210'u32, 1)
          write16(Arm7Bus(nds: n), 0x04000004'u32, 1'u16 shl 3)
      c.irqs_on = true
      c.limit = 3_000_000
      c.readback = irq_words(arm9)
      c.expect_intr_wait_regs(1)
      run(c)
    block:
      var c = base_case("Halt, woken by timer 0", arm9, 0x06)
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        start_timer0(n, arm9)
        if arm9: n.w32(0x04000208'u32, 1) else: n.w32_7(0x04000208'u32, 1)
      c.irqs_on = true
      c.readback = irq_words(arm9)
      run(c)
    block:
      var c = base_case("Halt with IRQs masked in CPSR", arm9, 0x06)
      c.setup = proc (n: NDS) =
        install_irq_handler(n, arm9)
        start_timer0(n, arm9)
        if arm9: n.w32(0x04000208'u32, 1) else: n.w32_7(0x04000208'u32, 1)
      c.readback = proc (n: NDS): seq[uint32] =
        let f = flags_addr(arm9)
        if arm9: @[n.r32(f - 4)] else: @[n.r32_7(f - 4)]
      run(c)

proc softreset_cases() =
  for arm9 in vals([true, false]):
    var c = base_case("SoftReset", arm9, 0x00)
    let ret = 0x02120000'u32 + (if arm9: 0'u32 else: 0x100'u32)
    c.setup = proc (n: NDS) =
      n.w32(if arm9: 0x027FFE24'u32 else: 0x027FFE34'u32, ret)
      n.w32(ret, 0xEAFFFFFE'u32)
      if arm9: n.w32(DTCM_BASE + 0x3FF0, 0x11111111'u32)
      else: n.w32_7(0x0380FFF0'u32, 0x11111111'u32)
    c.readback = proc (n: NDS): seq[uint32] =
      if arm9: @[n.r32(DTCM_BASE + 0x3FF0), n.cp15.control]
      else: @[n.r32_7(0x0380FFF0'u32)]
    c.expect_return = false   # it never comes back to the caller
    c.limit = 20_000
    let n_h = machine(true)
    if c.setup != nil: c.setup(n_h)
    let hle = if arm9: run_cpu(n_h, n_h.arm9, c, CODE9) else: run_cpu(n_h, n_h.arm7, c, CODE7)
    let tag = (if arm9: "ARM9 " else: "ARM7 ") & "SoftReset"
    check(hle.r[15] == ret, tag & ": HLE jumps to the return address", h(hle.r[15]))
    if have_real:
      let n_r = machine(false)
      c.setup(n_r)
      let real = if arm9: run_cpu(n_r, n_r.arm9, c, CODE9) else: run_cpu(n_r, n_r.arm7, c, CODE7)
      for i in 0..15:
        check(real.r[i] == hle.r[i], tag & ": r" & $i & " matches the real BIOS",
              "real " & h(real.r[i]) & " hle " & h(hle.r[i]))
      check((real.cpsr and 0xFF) == (hle.cpsr and 0xFF),
            tag & ": cpsr mode/T/I/F match the real BIOS",
            "real " & h(real.cpsr) & " hle " & h(hle.cpsr))
      let rw = c.readback(n_r)
      let hw = c.readback(n_h)
      check(rw == hw, tag & ": cleared RAM / CP15 match the real BIOS", $rw & " vs " & $hw)
      # Banked registers
      template banked(cpu: untyped): seq[uint32] =
        var s: seq[uint32]
        let saved = cpu.cpsr
        for m in vals([mSVC, mIRQ]):
          cpu.set_cpsr(uint32(m) or FLAG_I or FLAG_F)
          s.add cpu.r[13]; s.add cpu.r[14]; s.add cpu.spsr
        cpu.set_cpsr(saved)
        s
      let rb = if arm9: banked(n_r.arm9) else: banked(n_r.arm7)
      let hb = if arm9: banked(n_h.arm9) else: banked(n_h.arm7)
      check(rb == hb, tag & ": SVC/IRQ sp, lr, spsr match the real BIOS", $rb & " vs " & $hb)

proc irq_vector_cases() =
  ## The BIOS IRQ dispatcher on its own: a timer IRQ taken from a busy loop
  ## reaches the handler (ARM9: also a Thumb handler) and returns.
  for arm9 in vals([true, false]):
    for thumb_handler in vals(if arm9: @[false, true] else: @[false]):
      let tag = (if arm9: "ARM9 " else: "ARM7 ") & "IRQ dispatch" &
                (if thumb_handler: " (Thumb handler)" else: "")
      proc go(hle: bool): (uint32, uint32, uint32, uint32) =
        let n = machine(hle)
        install_irq_handler(n, arm9)
        if thumb_handler:
          # The BIOS calls a Thumb stub that tail-calls the ARM handler
          let stub = HANDLER + 0x200
          n.w16(stub, 0x4B00'u16)        # ldr r3, [pc, #0]
          n.w16(stub + 2, 0x4718'u16)    # bx r3
          n.w32(stub + 4, HANDLER)
          n.w32(DTCM_BASE + 0x3FFC, stub or 1)
        start_timer0(n, arm9)
        if arm9: n.w32(0x04000208'u32, 1) else: n.w32_7(0x04000208'u32, 1)
        var c = base_case("", arm9, 0)
        c.irqs_on = true
        let code = if arm9: CODE9 else: CODE7
        if arm9:
          n.w32(code, 0xEAFFFFFE'u32)
          n.arm9.set_cpsr(uint32(mSYS))
          n.arm9.set_mode_sp(mIRQ, DTCM_BASE + 0x3E00)
          n.arm9.r[5] = 0x55555555'u32
          n.arm9.next_pc = code
        else:
          n.w32(code, 0xEAFFFFFE'u32)
          n.arm7.set_cpsr(uint32(mSYS))
          n.arm7.r[5] = 0x55555555'u32
          n.arm7.next_pc = code
        n.run_until(n.sched.now + 40_000)
        let f = flags_addr(arm9)
        if arm9: (n.r32(f - 4), n.arm9.next_pc, n.arm9.r[5], n.arm9.cpsr)
        else: (n.r32_7(f - 4), n.arm7.next_pc, n.arm7.r[5], n.arm7.cpsr)
      let hle = go(true)
      check(hle[0] == 1, tag & ": HLE handler runs", $hle[0])
      check(hle[1] == (if arm9: CODE9 else: CODE7) and hle[2] == 0x55555555'u32,
            tag & ": HLE returns to the interrupted loop", h(hle[1]))
      if have_real:
        let real = go(false)
        check(real == hle, tag & ": same as the real BIOS", $real & " vs " & $hle)

proc swi_frame_cases() =
  ## The dispatcher's frame and the caller's registers, for the SWIs that
  ## run as guest code (IntrWait: intr_wait_frame_cases).
  for arm9 in vals([true, false]):
    for thumb in vals([false, true]):
      var c = base_case("SWI frame: WaitByLoop" & (if thumb: " from Thumb" else: ""), arm9, 0x03)
      c.thumb = thumb
      c.regs[0] = 5
      c.flags = 0x90000000'u32          # N, V: the loop leaves others
      c.expect_regs = @[(0, 0'u32)]
      c.expect_swi_frame()
      run(c)
    # The decompressors' callbacks run in System mode with the caller's IRQ
    # disable bit and, though the caller has FIQs disabled, FIQs enabled
    # (the open callback at CB+0x80 stores its status).
    for irqs_on in vals([false, true]):
      for (name, num) in vals([("LZ77", 0x12'u32), ("Huffman", 0x13'u32), ("RL", 0x15'u32)]):
        let (s, _) = if num == 0x13: huff_stream(0x40, 4)
                     elif num == 0x12: lz77_stream(38, 2) else: rl_stream(38)
        var c = base_case("SWI frame: " & name & " callback, caller's IRQs " &
                          (if irqs_on: "on" else: "off"), arm9, num)
        c.regs[0] = SRC
        c.regs[1] = DST
        c.regs[2] = INFO + 0x400
        c.regs[3] = INFO + 0x180
        c.irqs_on = irqs_on
        c.flags = 0x30000000'u32
        c.ignore = {3}
        c.setup = proc (n: NDS) =
          n.put(SRC, s)
          install_callbacks(n)
        c.expect_swi_frame()
        c.watch("open callback's mode, state, I and F", CB + 0x94,
                uint32(mSYS) or (if irqs_on: 0'u32 else: FLAG_I))
        run(c)

proc intr_wait_frame_cases() =
  ## IntrWait as a handler and the caller see it: the registers after the
  ## return, the caller's stack, the System and Supervisor sp during the
  ## wait, and the registers the IRQ entry saved from the waiting routine.
  ## (r0, flags, check word before); timer 0 is the interrupt.
  for arm9 in vals([true, false]):
    let f = flags_addr(arm9)
    let t = stack_tops(arm9)
    let log = log_addr(arm9)
    let code = if arm9: CODE9 else: CODE7
    proc frame(c: var Case; r0, mask: uint32; served: bool) =
      c.irqs_on = true
      c.flags = 0x60000000'u32
      c.readback = irq_words(arm9)
      c.expect_swi_frame()
      c.expect_intr_wait_regs(mask)
      c.expect_regs.add (4, c.regs[4])
      # below the dispatcher's two words: the routine's lr, and on the ARM9 r4
      if arm9: c.watch("caller's stack: r4", t.sys - 16, c.regs[4])
      else: c.watch("caller's stack: sp - 16 (not written)", t.sys - 16, SENTINEL)
      c.watch("handler calls", log + 4 * LOG_COUNT, if served: 1 else: 0)
      if not served: return
      # the ARM9 with r0 = 0 halts first, on the caller's registers
      let first = arm9 and r0 == 0
      c.watch("r0 saved by the IRQ entry", log + 4 * LOG_SAVED, if first: 0 else: 1)
      c.watch("r1 saved by the IRQ entry", log + 4 * (LOG_SAVED + 1), mask)
      c.watch("r2 saved by the IRQ entry", log + 4 * (LOG_SAVED + 2),
              if first: c.regs[2] else: 0)
      c.watch("r3 saved by the IRQ entry", log + 4 * (LOG_SAVED + 3),
              if arm9 and not first: DTCM_BASE + 0x4000 else: c.regs[3])
      if not first:
        c.watch("r12 saved by the IRQ entry", log + 4 * (LOG_SAVED + 4), 0x04000000'u32)
      c.watch("System sp at the handler", log + 4 * LOG_SP_SYS,
              t.sys - (if arm9: 16'u32 else: 12'u32))
      c.watch("Supervisor sp at the handler", log + 4 * LOG_SP_SVC, t.svc - 16)
      c.watch("Supervisor lr at the handler", log + 4 * LOG_LR_SVC, code + 4)
      # the routine runs with FIQs enabled though the caller (run_cpu) has
      # them disabled: System mode, I and F clear, in the status the IRQ
      # entry saved, so IRQ mode, I set, F clear at the handler
      c.watch("mode, state, I and F saved by the IRQ entry", log + 4 * LOG_SPSR,
              uint32(mSYS), 0xFF)
      c.watch("handler's mode, state, I and F", log + 4 * LOG_CPSR,
              uint32(mIRQ) or FLAG_I, 0xFF)
    for (r0, mask, pre) in vals([(1'u32, 8'u32, 0'u32), (0'u32, 8'u32, 0'u32),
                                 (0'u32, 8'u32, 8'u32), (1'u32, 8'u32, 8'u32),
                                 (1'u32, 9'u32, 0'u32), (0'u32, 9'u32, 1'u32),
                                 (1'u32, 0x28'u32, 0'u32)]):
      var c = base_case("IntrWait frame (" & $r0 & ", " & h(mask) & "), check word " &
                        h(pre), arm9, 0x04)
      c.regs[0] = r0
      c.regs[1] = mask
      c.setup = proc (n: NDS) =
        install_probe_handler(n, arm9, f)
        set_ime(n, arm9, 1)
        if arm9: n.w32(f, pre) else: n.w32_7(f, pre)
        start_timer0(n, arm9)
      # the ARM7 with r0 = 0 and a wanted flag there returns with no IRQ served
      c.frame(r0, mask, arm9 or r0 != 0 or (pre and mask) == 0)
      run(c)
    block:
      var c = base_case("VBlankIntrWait frame", arm9, 0x05)
      c.setup = proc (n: NDS) =
        install_probe_handler(n, arm9, f)
        if arm9:
          n.w32(0x04000210'u32, 1)
          n.w16(0x04000004'u32, 1'u16 shl 3)
        else:
          n.w32_7(0x04000210'u32, 1)
          write16(Arm7Bus(nds: n), 0x04000004'u32, 1'u16 shl 3)
      c.limit = 3_000_000
      c.frame(1, 1, true)
      run(c)

proc irq_entry_cases() =
  ## The BIOS IRQ entry as the handler sees it: a timer IRQ taken from a busy
  ## loop with known registers and flags. The ARM9's handler pointer and r0
  ## follow the DTCM, so once more with the DTCM moved.
  const
    names = ["handler calls", "r0 at the handler", "r1", "r2", "r3", "r4", "r5", "r6",
             "r7", "r8", "r9", "r10", "r11", "r12", "cpsr at the handler (but F)",
             "spsr at the handler", "sp_irq at the handler", "stored r0", "stored r1",
             "stored r2", "stored r3", "stored r12", "stored lr", "pc after", "r0 after",
             "r1 after", "r2 after", "r3 after", "r4 after", "r5 after", "r6 after",
             "r7 after", "r8 after", "r9 after", "r10 after", "r11 after", "r12 after",
             "cpsr after", "sp_irq after"]
    status = uint32(mSYS) or 0xA0000000'u32      # N, C; IRQs on
  for (arm9, dtcm) in vals([(true, DTCM_BASE), (true, 0x00A00000'u32), (false, 0'u32)]):
    let tag = (if arm9: "ARM9 " else: "ARM7 ") & "IRQ entry" &
              (if arm9 and dtcm != DTCM_BASE: ", DTCM at " & h(dtcm) else: "")
    let code = if arm9: CODE9 else: CODE7
    let f = if arm9: dtcm + 0x3FF8 else: 0x0380FFF8'u32
    let irq_top = if arm9: dtcm + 0x3E00 else: 0x0380FE00'u32
    proc go(hle: bool): seq[uint32] =
      let n = machine(hle)
      if arm9 and dtcm != DTCM_BASE:
        Arm9Bus(nds: n).cp15_write(0, 9, 1, 0, dtcm or 0x0A)   # 16 KB at dtcm
      fill_stack(n, arm9, irq_top)
      install_probe_handler(n, arm9, f)
      start_timer0(n, arm9)
      set_ime(n, arm9, 1)
      n.w32(code, 0xEAFFFFFE'u32)
      template prepare(cpu: untyped) =
        cpu.set_mode_sp(mIRQ, irq_top)
        cpu.set_cpsr(status)
        for i in 0..12: cpu.r[i] = 0xB0B0B000'u32 + uint32(i)
        cpu.next_pc = code
        cpu.halted = false
      template collect(cpu: untyped) =
        result.add cpu.next_pc
        for i in 0..12: result.add cpu.r[i]
        result.add cpu.cpsr
        cpu.set_cpsr(uint32(mIRQ) or FLAG_I or FLAG_F)
        result.add cpu.r[13]
      if arm9: prepare(n.arm9) else: prepare(n.arm7)
      n.run_until(n.sched.now + 40_000)
      for i in 0'u32 .. LOG_SAVED + 5:
        var w = n.r32(log_addr(arm9) + 4 * i)
        if i == LOG_CPSR: w = w and not FLAG_F
        result.add w
      if arm9: collect(n.arm9) else: collect(n.arm7)
    var expect = @[1'u32, if arm9: dtcm + 0x4000 else: 0x04000000'u32]
    for i in 1'u32 .. 12: expect.add 0xB0B0B000'u32 + i
    # IRQ mode, ARM state, IRQs off, the interrupted code's flags
    expect.add [0xA0000000'u32 or uint32(mIRQ) or FLAG_I, status, irq_top - 24]
    for i in [0'u32, 1, 2, 3, 12]: expect.add 0xB0B0B000'u32 + i
    expect.add code + 4
    expect.add code
    for i in 0'u32 .. 12: expect.add 0xB0B0B000'u32 + i
    expect.add [status, irq_top]
    let hle = go(true)
    for i, name in names:
      check(hle[i] == expect[i], tag & ": HLE " & name & " = " & h(expect[i]),
            "got " & h(hle[i]))
    if have_real:
      let real = go(false)
      for i, name in names:
        check(real[i] == hle[i], tag & ": " & name & " matches the real BIOS",
              "real " & h(real[i]) & " hle " & h(hle[i]))

# ---------------------------------------------------------------------------

when isMainModule:
  var bios_dir = getEnv("DINGBAT_NDS_BIOS")
  if bios_dir.len == 0: bios_dir = getHomeDir() / "Documents/emu/nds/NDS Bios & Firmware"
  let args = commandLineParams()
  var i = 0
  while i < args.len:
    case args[i]
    of "--bios": bios_dir = args[i + 1]; inc i
    of "-v": verbose = true
    else: discard
    inc i
  if fileExists(bios_dir / "bios9.bin") and fileExists(bios_dir / "bios7.bin"):
    bios9 = cast[seq[uint8]](readFile(bios_dir / "bios9.bin"))
    bios7 = cast[seq[uint8]](readFile(bios_dir / "bios7.bin"))
    have_real = true
    echo "comparing against the real BIOS in ", bios_dir
  else:
    echo "no BIOS dumps: HLE against computed expectations only"
  div_cases()
  div_random_cases()
  sqrt_cases()
  copy_cases()
  crc_cases()
  bitunpack_cases()
  decompress_cases()
  callback_cases()
  table_cases()
  misc_cases()
  irq_cases()
  irq_vector_cases()
  irq_entry_cases()
  swi_frame_cases()
  intr_wait_frame_cases()
  softreset_cases()
  echo passes, " passed, ", failures, " failed"
  if failures > 0: quit(1)
