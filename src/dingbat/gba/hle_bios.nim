# HLE BIOS implementation (included by gba.nim)

proc hle_busy(cpu: CPU; n: int) {.inline.} =
  ## Routine time, as bus accesses (every BIOS instruction fetches). Not
  ## cpu.idle: a DMA burst runs free under internal cycles
  ## (Bus.idle_window) but never under the routine's fetches.
  cpu.gba.bus.add_cycles(n)


proc div_align_shifts(n, d: uint32): int {.inline.} =
  ## A BIOS divide's alignment count for magnitudes n, d: the smallest k
  ## with (d shl k) >= (n shr 1).
  if n shr 1 <= d: return 0
  let s = countLeadingZeroBits(d) - countLeadingZeroBits(n)  # >= 1 here
  if (d shl (s - 1)) >= (n shr 1): s - 1 else: s

proc div_body_cycles(n, d: uint32): int {.inline.} =
  ## The data-dependent part of a BIOS divide's time for magnitudes n, d:
  ## 19 + 13 per alignment step, + 8 when the last alignment compare is an
  ## exact tie. Measured (TM0 around the swi). The sound driver's rate
  ## divisions cost the same (hle_sound.nim).
  if d == 0: return 19
  let t = div_align_shifts(n, d)
  result = 19 + t * 13
  if (d shl t) == (n shr 1): result += 8

# BIOS interrupt flags mirror at 0x03007FF8. User IRQ handlers OR the
# interrupts they service into this halfword; IntrWait consumes it.
proc read_intr_mirror(cpu: CPU): uint16 {.inline.} =
  uint16(cpu.gba.bus.wram_chip[0x7FF8]) or (uint16(cpu.gba.bus.wram_chip[0x7FF9]) shl 8)

proc write_intr_mirror(cpu: CPU; value: uint16) {.inline.} =
  cpu.gba.bus.wram_chip[0x7FF8] = uint8(value)
  cpu.gba.bus.wram_chip[0x7FF9] = uint8(value shr 8)

proc svc_sp(cpu: CPU): uint32 {.inline.} =
  ## The SVC-mode sp (live or banked), where a SWI keeps its saved words.
  if cast[CpuMode](cpu.cpsr.mode) == modeSVC: cpu.r[13]
  else: cpu.reg_banks[mode_bank(modeSVC)][5]

proc sys_sp(cpu: CPU): uint32 {.inline.} =
  ## The System/User-mode sp (live or banked). BIOS routines run in System
  ## mode, so their stack traffic goes here.
  if mode_bank(cast[CpuMode](cpu.cpsr.mode)) == 0: cpu.r[13]
  else: cpu.reg_banks[0][5]

proc sys_lr(cpu: CPU): uint32 {.inline.} =
  if mode_bank(cast[CpuMode](cpu.cpsr.mode)) == 0: cpu.r[14]
  else: cpu.reg_banks[0][6]

proc set_sys_lr(cpu: CPU; v: uint32) {.inline.} =
  if mode_bank(cast[CpuMode](cpu.cpsr.mode)) == 0: cpu.r[14] = v
  else: cpu.reg_banks[0][6] = v

# --- System-stack wait states ---
#
# Routine costs are stated with the System stack in IWRAM (one cycle a
# word). Every stack word pays its region: an EWRAM stack costs 5 more a
# word (Mario Party Advance's timer-seeded random numbers depend on it).

proc sys_stack_waits(cpu: CPU): (int, int) {.inline.} =
  ## What a nonsequential and a sequential System-stack word cost beyond the
  ## one cycle the fitted models already price (0 for IWRAM).
  let bus {.cursor.} = cpu.gba.bus
  let page = int(bits_range(cpu.sys_sp(), 24, 27))
  (max(0, int(bus.wait32_n[page]) - 1), max(0, int(bus.wait32_s[page]) - 1))

proc stack_block(waits: (int, int); words: int): int {.inline.} =
  ## The premium on one block push/pop of `words` words (the first access
  ## nonsequential, the rest sequential).
  if words <= 0: 0 else: waits[0] + (words - 1) * waits[1]

proc swi_frame(swi_num: uint32): (int, int, int) =
  ## A routine's own System-stack frame below the two words every SWI
  ## leaves there: words pushed, then the pop as one or two blocks. Needed
  ## only for an IntrWait an earlier build left parked (check_intr_wait).
  case swi_num
  of 0x04, 0x05: (2, 2, 0)
  else: (0, 0, 0)

proc swi_stack_entry(cpu: CPU; swi_num: uint32): int =
  ## The stack premium before the routine body.
  let w = cpu.sys_stack_waits()
  if w[0] == 0 and w[1] == 0: return 0
  w.stack_block(2) + w.stack_block(swi_frame(swi_num)[0])

proc swi_stack_exit(cpu: CPU; swi_num: uint32): int =
  ## The stack premium after it.
  let w = cpu.sys_stack_waits()
  if w[0] == 0 and w[1] == 0: return 0
  let f = swi_frame(swi_num)
  w.stack_block(f[1]) + w.stack_block(f[2]) + w.stack_block(2)

proc set_sys_sp(cpu: CPU; v: uint32) {.inline.} =
  if mode_bank(cast[CpuMode](cpu.cpsr.mode)) == 0: cpu.r[13] = v
  else: cpu.reg_banks[0][5] = v

const INTRWAIT_TUNE {.intdefine.} = 44

proc check_intr_wait*(cpu: CPU) =
  ## An IntrWait an earlier build left parked (intr_wait_active, from an old
  ## save state): execution reached the instruction after the SWI (the user
  ## IRQ handler returned). Re-halt unless a requested flag is in the mirror.
  let hit = cpu.read_intr_mirror() and cpu.intr_wait_mask
  # IME is set again on every pass
  cpu.gba.interrupts.ime = true
  if hit != 0:
    cpu.write_intr_mirror(cpu.read_intr_mirror() and not hit)
    cpu.intr_wait_active = false
    # Return protocol: r0 = matched bits, r3 = 0, the saved registers from
    # their stack slots. Read memory rather than shadow copies: a handler
    # that scribbled on the slots is observed.
    cpu.r[0] = uint32(hit)
    cpu.r[3] = 0
    cpu.r[12] = cpu.gba.bus.read_word_internal(cpu.svc_sp() - 8)
    block:
      let usp = cpu.sys_sp() + 16  # the routine's two words and the SWI's two
      cpu.r[4] = cpu.gba.bus.read_word_internal(usp - 16)
      cpu.r[2] = cpu.gba.bus.read_word_internal(usp - 8)
      cpu.set_sys_lr(cpu.gba.bus.read_word_internal(usp - 4))
      cpu.set_sys_sp(usp)
    cpu.gba.bus.bios_latch = 0xE3A02004'u32
    # Wake-path cost. Pinned by mGBA suite Timer count-up tests and, on an
    # AGB SP, tests/roms/payloads/vbwait.s. The frame pops pay the System
    # stack's region (4 words: EWRAM 20 cycles later).
    cpu.gba.bus.add_cycles(INTRWAIT_TUNE + cpu.swi_stack_exit(0x04) -
                           (when HALT_WAKE_RUNS_ONE: HALT_WAKE_INSTR_COST else: 0))
  else:
    # Re-halt with the registers a handler finds during the wait
    cpu.r[0] = 0
    cpu.r[12] = 0x04000000'u32
    cpu.r[2] = uint32(cpu.read_intr_mirror())
    cpu.r[4] = 1
    cpu.set_sys_lr(0x34C'u32)
    if cpu.cpsr.irq_disable:
      # IRQs masked in CPSR: the wait never ends. Charge its time, else the
      # re-halt wakes on the same cycle and the frame never ends.
      cpu.gba.bus.add_cycles(INTRWAIT_TUNE)
    cpu.halted = true
    cpu.gba.interrupts.schedule_interrupt_check()

# SWI entry/dispatch/return cost, excluding the caller-side pipeline refill
# charged per region in hle_swi. mGBA suite BIOS timing tests (IWRAM column).
const SWI_HLE_BASE = 48
# SoftReset's time over the base: swi 0 to the end of the ROM's first
# instruction takes 895 under the official BIOS in this core and 85 under
# the HLE without it (Super Mario Advance 3's swi 0)
const SOFTRESET_BODY {.intdefine.} = 810

# The part of a Stop SWI's time that follows the wake, charged after it.
# Measured on Halt (vbwait.s; mGBA suite SIO timing tests); Stop is assumed
# to match.
const HALT_RETURN_COST {.intdefine.} = 21

# --- Routine-body cost models ---
#
# A routine tops up what its own bus accesses charged to its measured cost.

proc hle_body_start(cpu: CPU): int64 {.inline.} =
  int64(cpu.gba.scheduler.cycles) + int64(cpu.gba.bus.cycles)

proc hle_body_now(cpu: CPU): int64 {.inline.} =
  ## The routine-body clock: hle_body_start net of DMA stall time. Every
  ## access of the real routine needs the bus, so a DMA burst delays it by
  ## its full length rather than eating into it.
  cpu.hle_body_start() - cpu.gba.bus.dma_stall_total

proc hle_charge_body(cpu: CPU; t0: int64; model: int) {.inline.} =
  ## Top up what the body charged since `t0` (an hle_body_now) to `model`.
  let charged = int(cpu.hle_body_now() - t0)
  if model > charged:
    cpu.hle_busy(model - charged)


proc hle_irq_now(cpu: CPU): bool {.inline.} =
  ## The CPU would take an interrupt at its next instruction boundary (what
  ## cpu.tick tests): IF raised, through the synchroniser, unmasked.
  cpu.irq_line and not cpu.cpsr.irq_disable

proc hle_step(cpu: CPU; remain: int): int =
  ## How much of `remain` cycles of routine time to charge before the next
  ## scheduler event (at least 1), with the scheduler caught up.
  let bus {.cursor.} = cpu.gba.bus
  bus.catch_up()
  let now = int64(bus.sched.cycles) + int64(bus.cycles)
  let ev = min(uint64(bus.sched.next_event), 1'u64 shl 60).int64
  int(clamp(ev - now, 1'i64, int64(remain)))

proc hle_frame_ended(cpu: CPU): bool {.inline.} =
  ## The video frame ended inside the routine: the frontend's frame loop
  ## (gba.step_frame) would have stopped the real BIOS at its next
  ## instruction there.
  cpu.gba.ppu.frame != 0

proc hle_charge_units_interruptible(cpu: CPU; n: int): int =
  ## Charge `n` cycles of routine time up to each scheduler event in turn
  ## (only an event can raise the interrupt line), stopping on the cycle the
  ## line rises or the video frame ends; returns the uncharged remainder
  ## then, else 0. At least one cycle per call, so a parked remainder always
  ## progresses. Only for remainders an earlier build parked (cpu.tick).
  var remain = n
  var first = true
  while remain > 0:
    let step = if first and cpu.hle_irq_now(): 1 else: cpu.hle_step(remain)
    first = false
    cpu.hle_busy(step)
    remain -= step
    if remain > 0:
      cpu.gba.bus.catch_up()
      if cpu.hle_irq_now() or cpu.hle_frame_ended():
        return remain
  0

proc hle_handler_refill_extra*(cpu: CPU; cur: uint32): int =
  ## A routine remainder an earlier build parked at `cur` resumes after the
  ## handler returns there, refilling in the caller's region where the real
  ## handler returns into BIOS code (two 1-cycle fetches): the resume takes
  ## the difference out of the remainder (cpu.tick).
  let bus = cpu.gba.bus
  let page = int(bits_range(cur, 24, 27))
  let refill = if cpu.cpsr.thumb: int(bus.wait16_n[page]) + int(bus.wait16_s[page])
               else: int(bus.wait32_n[page]) + int(bus.wait32_s[page])
  max(0, refill - (int(bus.wait32_n[0]) + int(bus.wait32_s[0])))

proc hle_park_frame_extra*(cpu: CPU; cur: uint32): int {.inline.} =
  ## What a remainder parked at a frame's end (no interrupt) carries on
  ## top, so the resume's deduction nets out.
  if cpu.hle_irq_now(): 0 else: cpu.hle_handler_refill_extra(cur)

include hle_sound

when defined(biosdrvtrace):
  # tests/biosdrv_probe.nim: every SWI the CPU executes (HLE or real BIOS)
  var bdSwiHook*: proc(swi_num: uint32) {.closure.}
  # ... and the address of every instruction about to execute
  var bdPcHook*: proc(pc: uint32) {.closure.}

when defined(switrace):
  # -d:switrace: each SWI's entry and return cycle, to SWTRACE (a file)
  var swtStack: seq[(uint32, uint32, int64, uint32, uint32, uint32)]
  var swtFile: File
  var swtFrame* = 0
  var swtBase* = 0'i64
  proc swt_now(cpu: CPU): int64 =
    swtBase + int64(cpu.gba.scheduler.cycles) + int64(cpu.gba.bus.cycles)
  proc swt_swi*(cpu: CPU; num: uint32) =
    let ret = cpu.r[15] - (if cpu.cpsr.thumb: 2'u32 else: 4'u32)
    if ret < 0x4000'u32: return  # the stub BIOS's own traps
    if swtStack.len > 0 and swtStack[^1][0] == ret: return  # a continuation
    swtStack.add (ret, num, cpu.swt_now(), cpu.r[0], cpu.r[1], cpu.r[2])
  proc swt_pc*(cpu: CPU; pc: uint32) =
    if swtStack.len == 0 or pc != swtStack[^1][0]: return
    if cpu.halt_resume_charge != 0: return
    let e = swtStack.pop()
    if swtFile == nil:
      discard swtFile.open(getEnv("SWTRACE", "/tmp/swtrace.txt"), fmWrite)
    swtFile.writeLine("f" & $swtFrame & " swi " & toHex(e[1], 2) & " t0=" & $e[2] &
      " dur=" & $(cpu.swt_now() - e[2]) & " r0=" & toHex(e[3], 8) & " r1=" &
      toHex(e[4], 8) & " r2=" & toHex(e[5], 8) & " ret=" & toHex(e[0], 8))
    swtFile.flushFile()

proc hle_guest_code(swi_num: uint32): bool {.inline.} =
  ## The SWIs the BIOS image runs as guest code, the stub's (hle_bios.s) and
  ## Nintendo's alike: RegisterRamReset, Halt, 0x04-0x19 (IntrWait,
  ## VBlankIntrWait, the maths routines, the copies, GetBiosChecksum, the
  ## affine sets, the decompression and unpack family, SoundBias) and
  ## MidiKey2Freq.
  case swi_num
  of 0x01, 0x02, 0x04 .. 0x19, 0x1F: true
  else: false

proc hle_takes*(cpu: CPU; swi_num: uint32): bool {.inline.} =
  ## Whether hle_swi answers the SWI, with no exception taken. The rest go
  ## through the SWI vector into the image. With Nintendo's image mapped
  ## (hle_after_bios, or a BIOS file given) it runs the sound-driver SWIs
  ## too. Stop keeps its model: it parks on the caller's own instruction, in
  ## no BIOS code.
  if hle_guest_code(swi_num): return false
  if cpu.gba.bus.stub_bios: return true
  case swi_num
  of 0x1A'u32..0x1E'u32, 0x20'u32..0x24'u32, 0x28'u32, 0x29'u32: false
  else: true


proc hle_swi*(cpu: CPU; swi_num: uint32) =
  ## HLE BIOS SWI dispatch, for the SWIs hle_takes claims.
  let t_entry = cpu.hle_body_start()
  sd_swi_t0 = t_entry   # the sound driver places its register writes from here
  let rfs_entry = cpu.gba.bus.rom_free_since
  # Unused continuation field, kept in save states: always cleared
  cpu.copy_cont_pc = 0
  # Init, Mode, VSync and VSyncOff write registers sooner into the SWI than
  # the whole dispatch charge: they pay it themselves (hle_sound.nim sd_owed)
  if swi_num in [0x1A'u32, 0x1B, 0x1D, 0x28] and cpu.gba.bus.stub_bios:
    sd_owed = SWI_HLE_BASE
  else: cpu.hle_busy(SWI_HLE_BASE)
  # BIOS open-bus latch: the last opcode the BIOS fetches before returning
  # (GBATEK "Reading from BIOS memory"; mGBA suite checks it after VBlankIntrWait)
  cpu.gba.bus.bios_latch = 0xE3A02004'u32
  # The return refills the caller's pipeline: N + S fetch in its region,
  # plus one more sequential halfword slot (S16 - 1, the residual every
  # non-IWRAM mGBA suite column shows)
  block:
    let bus {.cursor.} = cpu.gba.bus
    let page = int(bits_range(cpu.r[15], 24, 27))
    if cpu.cpsr.thumb:
      bus.add_cycles(int(bus.wait16_n[page]) + int(bus.wait16_s[page]))
    else:
      bus.add_cycles(int(bus.wait32_n[page]) + int(bus.wait32_s[page]))
    bus.add_cycles(int(bus.wait16_s[page]) - 1)
    # The swi flushed the ROM fetch stream; forget burst/prefetch state
    bus.rom_hot = false
    bus.rom_next_addr = 1  # never matches (halfword-aligned addresses)
    bus.rom_free_since = bus.gba.scheduler.cycles + CycleCount(bus.cycles)
  # The return path is charged up front for the routines left here.
  # System-stack waits: only Stop's here; the sound-driver routines' frames
  # are not modeled.
  let stk_on = swi_num == 0x03
  let stk_exit = if stk_on: cpu.swi_stack_exit(swi_num) else: 0
  if stk_on:
    cpu.hle_busy(cpu.swi_stack_entry(swi_num))
  # Anchor for the routine-body cost models
  let body_t0 = cpu.hle_body_now()
  # Every SWI switches to System mode and pushes {r2, lr} on the System
  # stack before its routine; the words stay in memory below sp as residue
  # games read (Prince of Tennis 2004).
  if swi_num != 0x00:  # SoftReset wipes this RAM anyway
    let usp = cpu.sys_sp()
    cpu.gba.bus.write_word_internal(usp - 4, cpu.sys_lr())
    cpu.gba.bus.write_word_internal(usp - 8, cpu.r[2])
  case swi_num
  of 0x00:  # SoftReset, or the stub BIOS's boot traps
    # The SWI handler steps the PC by the caller's ISA after we return:
    # set_reg(15, target - step) lands on `target`. Capture before any CPSR change.
    let isa_step = if cpu.cpsr.thumb: 2'u32 else: 4'u32
    if cpu.gba.bus.stub_bios and cpu.sd_trap():
      discard  # a sound-driver routine's stub continuation (hle_sound.nim)
    elif cpu.r[15] == 8'u32:
      # Boot trap #1: the game jumped to the reset vector, and the BIOS
      # re-runs its boot (~271-frame logo, ROM re-entry at scanline 126).
      # I/O deltas diffed from the real BIOS (Earthworm Jim 2 relies on
      # this reboot). Not modeled: the logo in VRAM and the jingle.
      let bus {.cursor.} = cpu.gba.bus
      bus.write_half(0x04000000'u32, 0x0080'u16)  # DISPCNT: forced blank
      bus.write_half(0x04000004'u32, 0x0000'u16)  # DISPSTAT
      for a in countup(0x04000008'u32, 0x0400001E'u32, 2):  # BGxCNT, scrolls
        bus.write_half(a, 0)
      # BG2/BG3 affine left at the identity transform (like RegisterRamReset)
      for base in [0x04000020'u32, 0x04000030'u32]:
        bus.write_half(base, 0x0100'u16)          # PA
        bus.write_half(base + 2, 0)               # PB
        bus.write_half(base + 4, 0)               # PC
        bus.write_half(base + 6, 0x0100'u16)      # PD
        bus.write_word(base + 8, 0)               # X
        bus.write_word(base + 12, 0)              # Y
      for a in countup(0x04000040'u32, 0x04000054'u32, 2):  # WIN/MOSAIC/BLD
        bus.write_half(a, 0)
      # Sound: channel registers cleared while the master enable is on (they
      # are write-protected when it is off), FIFOs reset, master off
      bus.write_half(0x04000084'u32, 0x0080'u16)
      for a in countup(0x04000060'u32, 0x04000080'u32, 2):
        bus.write_half(a, 0)
      bus.write_half(0x04000082'u32, 0x880E'u16)
      bus.write_half(0x04000084'u32, 0x0000'u16)
      bus.write_half(0x04000088'u32, 0x0200'u16)  # SOUNDBIAS
      # DMA + timers off (counters stay frozen)
      for a in [0x040000BA'u32, 0x040000C6'u32, 0x040000D2'u32, 0x040000DE'u32,
                0x04000102'u32, 0x04000106'u32, 0x0400010A'u32, 0x0400010E'u32]:
        bus.write_half(a, 0)
      bus.write_half(0x04000132'u32, 0x0000'u16)  # KEYCNT
      bus.write_half(0x04000134'u32, 0x800F'u16)  # RCNT (boot's multiboot probe)
      bus.write_half(0x04000200'u32, 0x0000'u16)  # IE
      bus.write_half(0x04000202'u32, 0xFFFF'u16)  # IF: acknowledge everything
      bus.write_half(0x04000204'u32, 0x0000'u16)  # WAITCNT
      bus.write_half(0x04000208'u32, 0x0000'u16)  # IME
      for i in 0x7E00 ..< 0x8000:                 # BIOS work RAM
        bus.wram_chip[i] = 0
      cpu.intr_wait_active = false
      # Park in the stub's wait loop (r0/r2 are its inputs); the
      # continuation is architectural
      cpu.r[0] = 0x04000000'u32
      cpu.r[2] = 270  # vblank starts between vector entry and ROM re-entry
      discard cpu.set_reg(15, 0x200'u32 - isa_step)
    elif cpu.r[15] == 0x234'u32:
      # Boot trap #2: the wait loop finished; hand the ROM the post-boot
      # register file
      cpu.switch_mode(modeSYS)
      cpu.cpsr = cast[PSR](uint32(modeSYS))
      for i in 0 .. 12:
        cpu.r[i] = 0
      cpu.r[13] = 0x03007F00'u32
      cpu.r[14] = 0x08000000'u32
      cpu.reg_banks[mode_bank(modeUSR)][5] = 0x03007F00'u32
      cpu.reg_banks[mode_bank(modeIRQ)][5] = 0x03007FA0'u32
      cpu.reg_banks[mode_bank(modeIRQ)][6] = 0
      cpu.reg_banks[mode_bank(modeSVC)][5] = 0x03007FE0'u32
      cpu.reg_banks[mode_bank(modeSVC)][6] = 0
      cpu.gba.bus.bios_latch = 0xE129F000'u32  # GBATEK, Reading from BIOS Memory
      discard cpu.set_reg(15, 0x08000000'u32 - isa_step)
    else:
      let return_flag = cpu.gba.bus.wram_chip[0x7FFA]
      for i in 0x7E00 ..< 0x8000:
        cpu.gba.bus.wram_chip[i] = 0
      cpu.hle_busy(SOFTRESET_BODY)
      # switch_mode so the live r13/r14 rebank (a direct CPSR write would not)
      cpu.switch_mode(modeSYS)
      cpu.cpsr = cast[PSR](uint32(modeSYS))
      for i in 0 .. 12:
        cpu.r[i] = 0
      cpu.r[13] = 0x03007F00'u32
      cpu.r[14] = 0
      cpu.reg_banks[mode_bank(modeUSR)][5] = 0x03007F00'u32
      cpu.reg_banks[mode_bank(modeIRQ)][5] = 0x03007FA0'u32
      cpu.reg_banks[mode_bank(modeIRQ)][6] = 0
      cpu.reg_banks[mode_bank(modeSVC)][5] = 0x03007FE0'u32
      cpu.reg_banks[mode_bank(modeSVC)][6] = 0
      cpu.intr_wait_active = false
      let reset_addr = if return_flag == 0: 0x08000000'u32 else: 0x02000000'u32
      discard cpu.set_reg(15, reset_addr - isa_step)  # see isa_step
  of 0x03:  # Stop
    # Peripherals keep running (hardware stops sound/video/timers); the wake
    # sources are only keypad/cartridge/SIO as on hardware
    cpu.gba.bus.add_cycles(-HALT_RETURN_COST)
    cpu.halt_resume_charge = HALT_RETURN_COST + int32(stk_exit)
    cpu.halt_resume_addr = if cpu.cpsr.thumb: cpu.r[15] - 2 else: cpu.r[15] - 4
    # As Halt; r2 holds the 0x80 it wrote to HALTCNT
    cpu.gba.bus.write_word_internal(cpu.svc_sp() - 8, cpu.r[12])
    cpu.r[12] = 0x04000000'u32
    cpu.r[2] = 0x80
    cpu.set_sys_lr(0x170'u32)
    cpu.set_sys_sp(cpu.sys_sp() - 8)  # dispatcher {r2, lr} frame stays live
    cpu.halt_resume_pop = true        # ...and the resume pops it back
    cpu.halted = true
    cpu.stopped = true
    cpu.gba.ppu.render_dirty = true  # Stop blanks the LCD with no memory write
    cpu.gba.interrupts.schedule_interrupt_check()
  of 0x1A: cpu.sd_init()
  of 0x1B: cpu.sd_mode()
  of 0x1D: cpu.sd_vsync()
  of 0x1E: cpu.sd_channel_clear()
  of 0x28: cpu.sd_vsync_off()
  of 0x29: cpu.sd_vsync_on()
  of 0x20, 0x21, 0x22, 0x23, 0x24:
    discard  # MusicPlayer stubs (not timed: their cost follows the player)
  of 0x1C: cpu.sd_main()  # SoundDriverMain: hle_sound.nim
  of 0x2A:  # SoundGetJumpList
    # Copy the 36 sound-driver pointers from the BIOS table (0x3738) to
    # [r0]; the stub BIOS backs them with code (hle_bios.s). On return: r0 past
    # the destination, r1 = 0, r2 past the table, r3 = the last entry.
    block:
      var dst = cpu.r[0]
      var last = 0'u32
      for i in 0 ..< 36:
        # Direct read: the BIOS-protection latch does not apply to BIOS code
        let o = 0x3738 + i * 4
        last = uint32(cpu.gba.bus.bios[o]) or
               (uint32(cpu.gba.bus.bios[o + 1]) shl 8) or
               (uint32(cpu.gba.bus.bios[o + 2]) shl 16) or
               (uint32(cpu.gba.bus.bios[o + 3]) shl 24)
        cpu.gba.bus.write_word(dst, last)
        dst += 4
      cpu.r[0] = dst
      cpu.r[1] = 0
      cpu.r[2] = 0x37C8'u32
      cpu.r[3] = last
      # Official BIOS, TM0 around the swi, destination in IWRAM/EWRAM/VRAM:
      # 1257/1437/1293 cycles, dispatch included (PeterLemon
      # BIOSSoundGetJumpList). The fixed/per-word split is unobservable;
      # 3 / 32 fits.
      let dst_page = int(bits_range(cpu.r[0], 24, 27))
      cpu.hle_charge_body(body_t0, 3 + 36 * (32 + int(cpu.gba.bus.wait32_n[dst_page])))
  of 0x25:  # MultiBoot
    cpu.r[0] = 1'u32  # failure: multiboot is not emulated
  else:
    echo "unimplemented SWI: 0x", toHex(swi_num, 2)
