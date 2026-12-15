# GB/GBC save-state serialization (included by gb.nim).
#
# States are written only at frame boundaries: the start of V-blank, an
# LCD-off frame, or the LCD-on frame (LY 0, early mode 2); step_frame never
# leaves one in mode 3 (gb.nim). Renderer per-line scratch is not serialized:
# the renderer rebuilds it on the mode 2 -> 3 transition. The ROM is not
# stored; the header carries a checksum + size.

const
  GB_SEC_CPU   = 0xB1'u8
  GB_SEC_IRQ   = 0xB2'u8
  GB_SEC_TIMER = 0xB3'u8
  GB_SEC_JOY   = 0xB4'u8
  GB_SEC_MEM   = 0xB5'u8
  GB_SEC_SCHED = 0xB6'u8
  GB_SEC_PPU   = 0xB7'u8
  GB_SEC_APU   = 0xB8'u8
  GB_SEC_MBC   = 0xB9'u8
  GB_SEC_SER   = 0xBA'u8
  GB_SEC_SGB   = 0xBB'u8
  GB_SEC_MACH  = 0xBC'u8   # rev 6: fields of the GB object itself
  GB_SEC_END   = 0xBF'u8

# ---- CPU ----

proc save_cpu_state(cpu: GbCpu; w: var Writer) =
  w.write_tag(GB_SEC_CPU)
  w.write_u16(cpu.af)
  w.write_u16(cpu.bc)
  w.write_u16(cpu.de)
  w.write_u16(cpu.hl)
  w.write_u16(cpu.pc)
  w.write_u16(cpu.sp)
  w.write_bool(cpu.ime)
  w.write_bool(cpu.halted)
  w.write_bool(cpu.halt_bug)
  w.write_bool(cpu.locked)
  # rev 6: STOP mode. `halted` and `locked` above are the raw pair STOP sets
  # with it (before rev 6 both were written `and not stopped`).
  w.write_bool(cpu.stopped)

proc load_cpu_state(cpu: GbCpu; r: var Reader; rev: uint32) =
  r.expect_tag(GB_SEC_CPU)
  cpu.af = r.read_u16()
  cpu.bc = r.read_u16()
  cpu.de = r.read_u16()
  cpu.hl = r.read_u16()
  cpu.pc = r.read_u16()
  cpu.sp = r.read_u16()
  cpu.ime = r.read_bool()
  cpu.halted = r.read_bool()
  cpu.halt_bug = r.read_bool()
  # rev 4 added the undefined-opcode lockup flag; missing means "not locked".
  cpu.locked = if rev >= 4: r.read_bool() else: false
  # rev 6 added STOP mode. Earlier writers stored `halted` and `locked` with
  # `stopped` masked out, so a state taken in STOP loads as the running CPU
  # after the STOP, which is what those builds did.
  cpu.stopped = if rev >= 6: r.read_bool() else: false
  # STOP always sets all three; anything else would run a stopped machine
  # as a halted one (or never wake it).
  if cpu.stopped and not (cpu.halted and cpu.locked):
    raise state_error("save state has the CPU in STOP mode without the halt " &
                      "that goes with it")
  cpu.cached_hl = -1  # per-instruction scratch
  cpu.ime_set_cycle = 0  # ditto; see the field in gb.nim

# ---- Interrupts / Timer / Joypad ----

proc save_irq_state(irq: GbInterrupts; w: var Writer) =
  w.write_tag(GB_SEC_IRQ)
  # The pending flags, not irq_read(0xFF0F): that is the byte latched at the
  # last $FF0F read (IF_READ_SAMPLE_T), which can be stale.
  w.write_u8(irq_packed(irq))
  w.write_u8(irq_read(irq, 0xFFFF))

proc load_irq_state(irq: GbInterrupts; r: var Reader) =
  r.expect_tag(GB_SEC_IRQ)
  irq_write(irq, 0xFF0F, r.read_u8())
  irq_write(irq, 0xFFFF, r.read_u8())
  # Only a $FF0F read's own M-cycle uses the latch (it re-latches first);
  # seed it with the loaded byte so nothing stale shows.
  when IF_READ_SAMPLE_T < 4: irq.if_prev = irq_packed(irq)

proc save_timer_state(t: GbTimer; w: var Writer) =
  w.write_tag(GB_SEC_TIMER)
  w.write_u16(t.tdiv)
  w.write_u8(t.tima)
  w.write_u8(t.tma)
  w.write_bool(t.enabled)
  w.write_u8(t.clock_select)
  w.write_i32(int32(t.bit_for_tima))
  w.write_bool(t.previous_bit)
  w.write_i32(int32(t.countdown))
  # rev 10: the divider's hold after a leaf KEY1 switch (-1: its last M-cycle
  # has run and the PPU resumes on the next; SPEED_SWITCH_LEAF_PPU).
  w.write_i32(int32(t.hold_t))

proc load_timer_state(t: GbTimer; r: var Reader; rev: uint32) =
  r.expect_tag(GB_SEC_TIMER)
  t.tdiv = r.read_u16()
  t.tima = r.read_u8()
  t.tma = r.read_u8()
  t.enabled = r.read_bool()
  t.clock_select = r.read_u8()
  t.bit_for_tima = int(r.read_i32())
  t.previous_bit = r.read_bool()
  t.countdown = int(r.read_i32())
  # Before rev 10 the hold was not carried; none is right for any state not
  # written within 2 M-cycles of a leaf switch.
  t.hold_t = if rev >= 10: int(r.read_i32()) else: 0
  check_range(t.hold_t, -1, 64, "timer.hold_t")

proc save_serial_state(s: GbSerial; w: var Writer) =
  # The driver (link cable binding) is not serialized; see set_serial_driver
  w.write_tag(GB_SEC_SER)
  w.write_u8(s.sb)
  w.write_u8(s.sc)
  w.write_u8(s.out_latch)
  w.write_u8(uint8(s.bits_remaining))
  # Bit 0 is the tap level; bit 1 the half-rate master clock, packed here so
  # the section keeps its width. Both are 0 in any state not mid-transfer.
  w.write_u8((s.clock_history and 1'u8) or
             (if s.master_clock: 2'u8 else: 0'u8))
  w.write_bool(s.shifting)

proc load_serial_state(s: GbSerial; r: var Reader; rev: uint32) =
  if rev < 2:
    # rev 1 has no serial section: the port was a stub, so idle is the only
    # state it could have been in.
    s.sb = 0
    s.sc = 0
    s.out_latch = 0
    s.bits_remaining = 0
    s.clock_history = 0
    s.master_clock = false
    s.shifting = false
    return
  r.expect_tag(GB_SEC_SER)
  s.sb = r.read_u8()
  s.sc = r.read_u8()
  s.out_latch = r.read_u8()
  s.bits_remaining = int(r.read_u8())
  # Early rev 2 wrote a bool `previous_bit` in this byte; same width, and 0
  # means "clock low" under both readings.
  let clk = r.read_u8()
  s.clock_history = clk and 1'u8
  s.master_clock = (clk and 2'u8) != 0
  s.shifting = r.read_bool()

proc save_joypad_state(j: GbJoypad; w: var Writer) =
  # Only the select lines; pressed keys are live host input.
  w.write_tag(GB_SEC_JOY)
  w.write_bool(j.button_keys)
  w.write_bool(j.direction_keys)

proc load_joypad_state(j: GbJoypad; r: var Reader) =
  r.expect_tag(GB_SEC_JOY)
  j.button_keys = r.read_bool()
  j.direction_keys = r.read_bool()
  # Re-seed the joypad-interrupt edge detector from what is held now, or a
  # phantom press interrupt can fire.
  joypad_sync(j)

# ---- The machine object (rev 6) ----
#
# Fields that live on GB itself rather than on a component. The rest of GB's
# scratch (the comparator leads, the CGB write-in-flight slots) is live only
# inside an M-cycle or a halt, never at the frame boundary a state is written
# on. Rev 6 also carried slots whose rules were removed 2026-11-13; they stay
# in the format so older and newer states still load: the first now carries
# a taken HBlank request (HDMA_HALT_REQ), the rest are reserved zeroes.

proc save_machine_state(gb: GB; w: var Writer) =
  w.write_tag(GB_SEC_MACH)
  # The silicon revision the quirks were resolved from (gb_set_revision).
  w.write_u8(uint8(ord(gb.revision)))
  # An HBlank request a HALT took and has yet to pay (HDMA_HALT_REQ, gb.nim):
  # the latched byte + 1, 0 = none. A reserved slot of rev 6, so the format is
  # unchanged.
  w.write_i16(if gb.hdma_halt_taken: int16(gb.hdma_latch) + 1 else: 0'i16)
  # The HBlank DMA edge detector's registered mode + 1 (HDMA_HALT_M0_BLIND:
  # frozen while the CPU is halted, so not derivable from the payload) and,
  # in the i32, the dot of the HALT that froze it. Reserved slots of rev 6
  # (0 and -1 there: not carried).
  w.write_i16(int16(gb.ppu.hdma_seen_mode) + 1)
  w.write_u64(0)
  w.write_i32(gb.ppu.hdma_halt_dot)

proc load_machine_state(gb: GB; r: var Reader; rev: uint32) =
  if rev < 6:
    # Before rev 6 none of these was carried and a load kept the running
    # machine's revision.
    return
  r.expect_tag(GB_SEC_MACH)
  let revb = int(r.read_u8())
  check_range(revb, 0, ord(high(GbRevision)), "gb.revision")
  let loaded = GbRevision(revb)
  if loaded != gb.revision: gb.gb_set_revision(loaded)
  # Honoured only where it can be live, a halted CPU under an armed transfer
  # (checked once the PPU section is in, gb_apply_state).
  let req = r.read_i16()
  gb.hdma_halt_taken = req >= 1 and req <= 0x100
  gb.hdma_latch    = if gb.hdma_halt_taken: uint8(req - 1) else: 0'u8
  # The edge detector's registered mode and HALT dot; a state written before
  # they were carried has 0 / -1 there and takes the mode the PPU loads with
  # (gb_apply_state) and dot 0, a new core's.
  let seen = r.read_i16()
  discard r.read_u64()
  let halt_dot = r.read_i32()
  gb.ppu.hdma_seen_mode = if seen >= 1 and seen <= 4: uint8(seen - 1) else: 0xFF'u8
  gb.ppu.hdma_halt_dot = if halt_dot >= 0 and halt_dot < 1024: halt_dot else: 0'i32

# ---- Memory ----

proc save_mem_state(mem: GbMemory; w: var Writer) =
  w.write_tag(GB_SEC_MEM)
  for i in 0 ..< 8: w.write_bytes(mem.wram[i])
  w.write_u8(mem.wram_bank)
  w.write_bytes(mem.hram)
  w.write_seq_u8(mem.bootrom)
  w.write_u8(mem.ff72)
  w.write_u8(mem.ff73)
  w.write_u8(mem.ff74)
  w.write_u8(mem.ff75)
  w.write_u8(mem.dma)
  w.write_u16(mem.current_dma_source)
  w.write_i32(int32(mem.internal_dma_timer))
  w.write_i32(int32(mem.dma_position))
  w.write_bool(mem.requested_oam_dma)
  w.write_u8(mem.next_dma_counter)
  w.write_bool(mem.requested_speed_switch)
  w.write_u8(mem.current_speed)
  # rev 6: $FEA0-$FEFF (real RAM on CGB 0-D, GbQuirks.unusable_region), RP,
  # and SVBK's readback ($F8 | the stored bits; the mapped bank is above).
  w.write_bytes(mem.unusable)
  w.write_u8(mem.rp)
  w.write_u8(0xF8'u8 or mem.svbk)
  # rev 9: OPRI's bit.
  w.write_u8(mem.opri)
  # rev 10: whether the PPU is sitting out a leaf switch's restart.
  w.write_bool(mem.ppu_mdot_shift == PPU_SIT_OUT)

proc load_mem_state(mem: GbMemory; r: var Reader; rev: uint32) =
  r.expect_tag(GB_SEC_MEM)
  for i in 0 ..< 8: r.read_bytes(mem.wram[i])
  # Indexes `wram` (array[8, ...]). Mask as the SVBK write path does rather
  # than reject: a real machine could not have produced anything else.
  mem.wram_bank = r.read_u8() and 0x7'u8
  if mem.wram_bank == 0: mem.wram_bank = 1
  # Until the readback byte below says otherwise (and for a state older than
  # rev 6): the register holds the bank it maps.
  mem.svbk = mem.wram_bank
  r.read_bytes(mem.hram)
  mem.bootrom = r.read_seq_u8()
  mem.ff72 = r.read_u8()
  mem.ff73 = r.read_u8()
  mem.ff74 = r.read_u8()
  mem.ff75 = r.read_u8()
  mem.dma = r.read_u8()
  mem.current_dma_source = r.read_u16()
  mem.internal_dma_timer = int(r.read_i32())
  mem.dma_position = int(r.read_i32())
  # An OAM index while the unit runs (0..0xA0), 0xA1 at rest; anything at or
  # below 0xA0 counts as running, a negative one included.
  check_range(mem.dma_position, 0, 0xA1, "mem.dma_position")
  mem.requested_oam_dma = r.read_bool()
  mem.next_dma_counter = r.read_u8()
  mem.requested_speed_switch = r.read_bool()
  # A shift amount (`cycles shr mem.current_speed`): a large value makes
  # every cycle worth zero PPU dots and the frame never ends. 0 or 1 only.
  mem.current_speed = r.read_u8()
  check_range(int(mem.current_speed), 0, 1, "mem.current_speed")
  if rev >= 6:
    r.read_bytes(mem.unusable)
    mem.rp = r.read_u8() and 0xC1'u8
    # SVBK's readback. Only its low three bits are taken, and only where
    # they agree with the mapped bank: the one thing the byte can add is
    # that bank 1 is mapped by a stored 0. (A state written between
    # 2026-11-13 and the readback rule carries the mapped bank here, which
    # loads as that bank's own number.)
    let stored = r.read_u8() and 0x7'u8
    if stored == 0 and mem.wram_bank == 1: mem.svbk = 0
  # Before rev 6 neither was carried and a load kept the running machine's
  # $FEA0-$FEFF and RP.
  # OPRI from rev 9; an older state gets the hand-off's 0 (a CGB-mode cart
  # boots with it clear; in compatibility mode the register reads $FF and
  # the bit is never seen).
  mem.opri = if rev >= 9: r.read_u8() and 0x01'u8 else: 0'u8
  let sits_out = rev >= 10 and r.read_bool()
  mem.ppu_mdot_shift = if sits_out: PPU_SIT_OUT else: int(mem.current_speed)
  mem.cycle_tick_count = 0  # per-instruction scratch, zero between frames
  # Derived. dma_bus / dma_drive / dma_latch are re-derived in gb_apply_state
  # once the cartridge and PPU sections have landed.
  mem.dma_busy = mem.dma_position > 0 and mem.dma_position <= 0xA0

# ---- PPU (renderer-agnostic base state only, see file comment) ----

proc save_ppu_state(ppu: GbPpu; w: var Writer) =
  w.write_tag(GB_SEC_PPU)
  w.write_u8(ppu.lcd_control)
  w.write_u8(ppu.lcd_status)
  w.write_u8(ppu.scy)
  w.write_u8(ppu.scx)
  w.write_u8(ppu.ly)
  w.write_u8(ppu.lyc)
  w.write_bytes(ppu.bgp)
  w.write_bytes(ppu.obp0)
  w.write_bytes(ppu.obp1)
  w.write_u8(ppu.wy)
  w.write_u8(ppu.wx)
  w.write_u8(ppu.vram_bank)
  w.write_bytes(ppu.pram)
  w.write_u8(ppu.palette_index)
  w.write_bool(ppu.auto_increment)
  w.write_bytes(ppu.obj_pram)
  w.write_u8(ppu.obj_palette_index)
  w.write_bool(ppu.obj_auto_increment)
  w.write_bytes(ppu.vram[0])
  w.write_bytes(ppu.vram[1])
  w.write_bytes(ppu.sprite_table)
  # HDMA1-4 in the section's original byte order: the source/destination
  # counters ARE those registers (see GbPpu), so they are taken apart here to
  # keep the field sequence and payload revision unchanged.
  w.write_u8(uint8(ppu.hdma_src shr 8))
  w.write_u8(uint8(ppu.hdma_src and 0xF0))
  w.write_u8(uint8(ppu.hdma_dst shr 8))
  w.write_u8(uint8(ppu.hdma_dst and 0xF0))
  w.write_u8(ppu.hdma5)
  w.write_u16(ppu.hdma_src)
  w.write_u16(ppu.hdma_dst)
  w.write_u16(0)   # was hdma_pos: the block index the counters now carry
  w.write_bool(ppu.hdma_active)
  w.write_i32(ppu.dots_since_frame)
  w.write_bool(ppu.window_trigger)
  w.write_i32(int32(ppu.current_window_line))
  w.write_bool(ppu.old_stat_flag)
  w.write_bool(ppu.first_line)
  w.write_i32(ppu.cycle_counter)
  w.write_bool(ppu.ran_bios)
  w.write_seq_u16(ppu.framebuffer)
  # rev 6. The frame drawn after an LCD-on is not shown; a state written on
  # the LCD-on frame (LY 0, mode 2) is inside it.
  w.write_bool(ppu.lcd_on_first_frame)
  # A STAT/LYC write's pending line drop (stat_drop_arm): the dot is in the
  # line's own counter, like cycle_counter.
  w.write_bool(ppu.stat_drop_pending)
  w.write_bool(ppu.stat_drop_level)
  w.write_i32(ppu.stat_drop_dot)
  # The DMG window start owed to the next line (DMG_WIN_LAST_PX_CARRY).
  let fp = GbFifoPpu(ppu)
  w.write_bool(fp.win_carry)
  w.write_bool(fp.win_carry_gap)
  # The mode-2 comparator's Y/X input latches: the last entry a scan read.
  w.write_u8(fp.scan_y_latch)
  w.write_u8(fp.scan_x_latch)
  # CGB_TDSEL_GLITCH's address latch: the last $8000-region tile-data read,
  # a bus register that keeps it through H-Blank and V-blank alike.
  w.write_i32(fp.tdsel_addr)

proc load_ppu_state(ppu: GbPpu; gb: GB; r: var Reader; rev: uint32) =
  r.expect_tag(GB_SEC_PPU)
  ppu.lcd_control = r.read_u8()
  ppu.lcd_status = r.read_u8()
  ppu.scy = r.read_u8()
  ppu.scx = r.read_u8()
  ppu.ly = r.read_u8()
  # The renderers write `framebuffer[ly * 160 + x]`; 154+ indexes past it.
  check_range(int(ppu.ly), 0, 153, "ppu.ly")
  # States are written at frame boundaries (see the file comment): an LCD-on
  # write pushes the frame from inside the instruction, so that state is a
  # few dots into mode 2. Mode 3 cannot appear (its length depends on the
  # unserialized renderer scratch); mode 2 can, because the OAM scan runs as
  # one burst at its end, and is checked against its stop dot below.
  let ppu_mode = int(ppu.lcd_status) and 3
  if ppu_mode == 3:
    raise state_error("save state has PPU mode 3 on line " & $int(ppu.ly) &
                      ": no state is written mid-scanline")
  # A vblank line must be in vblank mode: mode 0 at LY 144 walks LY to 145,
  # the `== GB_HEIGHT` vblank entry never fires again, and the PPU renders
  # past the framebuffer.
  if int(ppu.ly) >= GB_HEIGHT and ppu_mode != 1:
    raise state_error("save state has PPU mode " & $ppu_mode & " on line " &
                      $int(ppu.ly) & ", which is a vblank line: only mode 1 " &
                      "exists there")
  ppu.lyc = r.read_u8()
  # Derived: the comparator's copy differs from the register for at most
  # five dots after a CGB write (CGB_LYC_CMP_LATCH).
  when CGB_LYC_CMP_LATCH:
    gb.lyc_sampled = ppu.lyc
    gb.lyc_land_left = -1
    gb.lyc_bridge = false
    if gb.lyc_stop_lent:
      # The window check's slot back (LYC_STOP_FOLDED); the deferred-span
      # one goes with the renderer scratch below.
      gb.lyc_stop_lent = false
      ppu.win_check_dot = gb.lyc_stop_saved
  r.read_bytes(ppu.bgp)
  r.read_bytes(ppu.obp0)
  r.read_bytes(ppu.obp1)
  # Shades index palette RAM and the SGB palettes (fifo_ppu's mixers).
  for i in 0 .. 3:
    check_range(int(ppu.bgp[i]), 0, 3, "ppu.bgp")
    check_range(int(ppu.obp0[i]), 0, 3, "ppu.obp0")
    check_range(int(ppu.obp1[i]), 0, 3, "ppu.obp1")
  ppu.wy = r.read_u8()
  # The comparator's copy and queued samples (WIN_CHECK_DEFER) never cross
  # a frame boundary.
  win_check_clear(ppu)
  ppu.wx = r.read_u8()
  ppu.vram_bank = r.read_u8()
  # Indexes `ppu.vram` (array[2, ...]); VBK is one bit.
  check_range(int(ppu.vram_bank), 0, 1, "ppu.vram_bank")
  r.read_bytes(ppu.pram)
  ppu.palette_index = r.read_u8()
  ppu.auto_increment = r.read_bool()
  r.read_bytes(ppu.obj_pram)
  ppu.obj_palette_index = r.read_u8()
  ppu.obj_auto_increment = r.read_bool()
  r.read_bytes(ppu.vram[0])
  r.read_bytes(ppu.vram[1])
  r.read_bytes(ppu.sprite_table)
  let hdma1 = r.read_u8()
  let hdma2 = r.read_u8()
  let hdma3 = r.read_u8()
  let hdma4 = r.read_u8()
  ppu.hdma5 = r.read_u8()
  ppu.hdma_src = r.read_u16()
  ppu.hdma_dst = r.read_u16()
  let hdma_pos = r.read_u16()
  ppu.hdma_active = r.read_bool()
  # Rebuild the address counters. An older state holds the transfer's start
  # address plus a block index, and the four register bytes last written. For
  # this build's states the block index is 0 and the bytes are the counters:
  # a no-op.
  if ppu.hdma_active:
    ppu.hdma_src = ppu.hdma_src + hdma_pos * 0x10
    ppu.hdma_dst = ppu.hdma_dst + hdma_pos * 0x10
  else:
    ppu.hdma_src = (uint16(hdma1) shl 8) or uint16(hdma2 and 0xF0)
    ppu.hdma_dst = (uint16(hdma3) shl 8) or uint16(hdma4 and 0xF0)
  if rev >= 3:
    ppu.dots_since_frame = r.read_i32()
    # Reset at every frame push: one frame of dots is its whole range.
    check_range(int(ppu.dots_since_frame), 0, 70224, "ppu.dots_since_frame")
  else:
    # Reset at every frame push and states are written at frame boundaries,
    # so 0 is right to within the instruction that tripped the boundary.
    ppu.dots_since_frame = 0
  ppu.window_trigger = r.read_bool()
  ppu.current_window_line = int(r.read_i32())
  ppu.old_stat_flag = r.read_bool()
  ppu.first_line = r.read_bool()
  ppu.cycle_counter = r.read_i32()
  # Dots within the LINE, not the frame: past 456 no line stop is ever
  # reached and the counter climbs until int32 overflow.
  check_range(int(ppu.cycle_counter), 0, 456, "ppu.cycle_counter")
  # Every mode leaves on an EXACT dot (fifo_ppu: mode 2 at m3_start_dot,
  # modes 0/1 at the line end), so a mode-2 counter past that stop would
  # climb the same way; no per-field bound catches the pair.
  if ppu_mode == 2 and ppu.cycle_counter > m3_start_dot(gb):
    raise state_error("save state has PPU mode 2 at dot " &
                      $ppu.cycle_counter & " of line " & $int(ppu.ly) &
                      ", past the end of mode 2")
  ppu.ran_bios = r.read_bool()
  r.read_seq_u16_into(ppu.framebuffer)
  ppu.frame = false
  var carry, carry_gap = false
  var scan_y, scan_x: uint8
  var tdsel = TDSEL_ADDR_OFF
  if rev >= 6:
    ppu.lcd_on_first_frame = r.read_bool()
    ppu.stat_drop_pending = r.read_bool()
    ppu.stat_drop_level = r.read_bool()
    ppu.stat_drop_dot = r.read_i32()
    # Within a line of the counter (the settle compares the two).
    check_range(int(ppu.stat_drop_dot), -1024, 1024, "ppu.stat_drop_dot")
    carry = r.read_bool()
    carry_gap = r.read_bool()
    scan_y = r.read_u8()
    scan_x = r.read_u8()
    tdsel = r.read_i32()
    # TDSEL_ADDR_OFF, or a VRAM offset with the bank at bit 13 and a dot from
    # bit 14 up (TDSEL_IDX_SHIFT).
    check_range(int(tdsel), int(TDSEL_ADDR_OFF), 1 shl 26, "ppu.tdsel_addr")
  else:
    # Not carried before rev 6. The LCD-on frame flag is clear at the V-blank
    # every older state was written on; a pending drop from the machine the
    # state replaces must not land on the loaded one.
    ppu.lcd_on_first_frame = false
    ppu.stat_drop_pending = false
  # Presentation only (GbPpu.panel_blank): a loaded picture counts as drawn.
  ppu.panel_blank = false
  # Derived: the interrupt line's copy of mode/LY leads the readable one by
  # under an M-cycle, so re-deriving at a frame boundary is exact.
  when STAT_IRQ_SPLIT:
    ppu.irq_mode = ppu.lcd_status and 3'u8
    ppu.irq_ly = ppu.ly
    ppu.irq_chg_dot = int16(ppu.cycle_counter)
  ppu.stat_chg_dot = STAT_NO_HOLD
  # Renderer scratch isn't serialized; clear it so a load onto a running
  # core (rollback) can't inherit stale per-line fetch state.
  let fp = GbFifoPpu(ppu)
  fp.reset_render_scratch()
  # ...except what outlives a line, which is (rev 6): the window start owed to
  # the next line, the OAM comparator's latches and the tile-data address
  # latch. Before rev 6 the OAM latches take what an undisturbed scan of the
  # loaded OAM ends holding, and the address latch is empty, as it was.
  if rev < 6:
    scan_y = ppu.sprite_table[0x9C]
    scan_x = ppu.sprite_table[0x9D]
  fp.win_carry = carry
  fp.win_carry_gap = carry_gap
  fp.scan_y_latch = scan_y
  fp.scan_x_latch = scan_x
  fp.tdsel_addr = tdsel

# ---- APU ----

proc save_channel_base(ch: GbSoundChannel; w: var Writer) =
  w.write_bool(ch.enabled)
  w.write_bool(ch.dac_enabled)
  w.write_i32(int32(ch.length_counter))
  w.write_bool(ch.length_enable)

proc load_channel_base(ch: GbSoundChannel; r: var Reader) =
  ch.enabled = r.read_bool()
  ch.dac_enabled = r.read_bool()
  ch.length_counter = int(r.read_i32())
  ch.length_enable = r.read_bool()

proc save_channel_env(ch: GbVolumeEnvChannel; w: var Writer) =
  save_channel_base(ch, w)
  w.write_u8(ch.starting_volume)
  w.write_bool(ch.envelope_add_mode)
  w.write_u8(ch.period)
  w.write_u8(ch.volume_envelope_timer)
  w.write_u8(ch.current_volume)
  w.write_bool(ch.vol_env_is_updating)

proc load_channel_env(ch: GbVolumeEnvChannel; r: var Reader) =
  load_channel_base(ch, r)
  ch.starting_volume = r.read_u8()
  ch.envelope_add_mode = r.read_bool()
  ch.period = r.read_u8()
  ch.volume_envelope_timer = r.read_u8()
  ch.current_volume = r.read_u8()
  ch.vol_env_is_updating = r.read_bool()

proc write_deadline(w: var Writer; at, now: CycleCount) =
  ## An absolute scheduler deadline, as its distance from the payload's own
  ## `scheduler.cycles` (the two platforms' CycleCount differ in width);
  ## GB_NO_STEP as a flag.
  w.write_bool(at != GB_NO_STEP)
  w.write_i32(if at == GB_NO_STEP: 0'i32 else: int32(int64(at) - int64(now)))

proc read_deadline(r: var Reader; now: CycleCount; field: string): CycleCount =
  let pending = r.read_bool()
  let d = int(r.read_i32())
  if not pending: return GB_NO_STEP
  # Every deadline carried is within a frame of the payload's clock;
  # anything further is damage.
  check_range(d, -(1 shl 20), 1 shl 20, field)
  if int64(now) + int64(d) < 0:
    raise state_error("save state field '" & field & "' is before the clock's start")
  CycleCount(int64(now) + int64(d))

proc save_apu_state(apu: GbApu; gb: GB; w: var Writer) =
  w.write_tag(GB_SEC_APU)
  w.write_bool(apu.sound_enabled)
  w.write_u8(uint8(apu.frame_sequencer_stage))
  w.write_bool(apu.first_half_of_length_period)
  w.write_bool(apu.left_enable)
  w.write_u8(apu.left_volume)
  w.write_bool(apu.right_enable)
  w.write_u8(apu.right_volume)
  w.write_u8(apu.nr51)
  block:
    let ch = apu.channel1
    save_channel_env(ch, w)
    w.write_i32(int32(ch.wave_duty_position))
    w.write_u8(ch.sweep_period)
    w.write_bool(ch.negate)
    w.write_u8(ch.shift)
    w.write_u8(ch.sweep_timer)
    w.write_u16(ch.frequency_shadow)
    w.write_bool(ch.sweep_enabled)
    w.write_bool(ch.negate_used)
    w.write_u8(ch.duty)
    w.write_u8(ch.length_load)
    w.write_u16(ch.frequency)
  block:
    let ch = apu.channel2
    save_channel_env(ch, w)
    w.write_i32(int32(ch.wave_duty_position))
    w.write_u8(ch.duty)
    w.write_u8(ch.length_load)
    w.write_u16(ch.frequency)
  block:
    let ch = apu.channel3
    save_channel_base(ch, w)
    w.write_bytes(ch.wave_ram.toOpenArray(0, PSG_WAVE_BANK - 1))
    w.write_u8(ch.wave_ram_position)
    w.write_u8(ch.wave_ram_sample_buffer)
    w.write_u8(ch.length_load)
    w.write_u8(ch.volume_code)
    w.write_u8(ch.volume_code_shift)
    w.write_u16(ch.frequency)
  block:
    let ch = apu.channel4
    save_channel_env(ch, w)
    w.write_u16(ch.lfsr)
    w.write_u8(ch.length_load)
    w.write_u8(ch.clock_shift)
    w.write_u8(ch.width_mode)
    w.write_u8(ch.divisor_code)
  # rev 6: the 1 MHz and 512 kHz grids' phases, the power-on DIV skip, the
  # KEY1 tap lag, and the per-channel latches the waveform catch-up keeps.
  let now = gb.scheduler.cycles
  w.write_u8(uint8(apu.tick_phase))
  w.write_u8(uint8(apu.noise_phase))
  w.write_bool(apu.div_skip)
  w.write_bool(apu.spsw_fs_lag)
  block:
    let ch = apu.channel1
    w.write_u8(ch.sample_bit)
    w.write_u8(ch.env_extra_tick)
    w.write_deadline(ch.sweep_check_at, now)
    w.write_deadline(ch.sweep_stop_at, now)
    w.write_deadline(ch.sweep_load_at, now)
    w.write_u16(ch.sweep_load_value)
  w.write_u8(apu.channel2.sample_bit)
  w.write_u8(apu.channel2.env_extra_tick)
  w.write_bool(apu.channel3.wave_fetched)
  w.write_u8(apu.channel4.env_extra_tick)
  # Channel 4's divisor stage: a free-running counter NR43's clock shift
  # picks a bit of, so the LFSR deadline alone cannot rebuild it.
  w.write_u16(apu.channel4.div_counter)
  w.write_deadline(apu.channel4.div_next, now)
  # rev 7: the first KEY1 switch after a power-on re-phases the APU clock
  # (APU_SPSW_REPHASE_*); pending from the power-on until that switch.
  w.write_bool(apu.spsw_rephase_pending)
  # rev 8: a double-speed step 7 whose envelope work is still to come
  # (GbQuirks.env_clock_ds_late); its time is the divider's last tap edge.
  w.write_bool(apu.env_late_pending)
  # rev 9: channel 1's sweep unit between calculations (psg_channels.nim):
  # the operand its adder holds, the step the calculation in flight
  # latched, what sweep_load_at is, and whether the operand is a result.
  block:
    let ch = apu.channel1
    w.write_u16(ch.sweep_operand)
    w.write_u8(ch.sweep_calc_n)
    w.write_u8(ch.sweep_load_kind)
    w.write_bool(ch.sweep_operand_valid)
    w.write_u8(ch.sweep_frozen)
    w.write_bool(ch.sweep_arrival_after)
  # rev 10: the edge each square's last trigger loads its timer on, while a
  # trigger there could still see it (sq_starting); a past one is none.
  for ch in [PsgSquare(apu.channel1), apu.channel2]:
    w.write_deadline(if ch.start_at != GB_NO_STEP and ch.start_at >= now:
                       ch.start_at else: GB_NO_STEP, now)
  # rev 11: channel 4's last divisor restart edge, while a retrigger could
  # still read it (ch4_restart_edge: two ticks; ch4_held_start_pulse: four);
  # an older one is none.
  let edge = apu.channel4.restart_edge
  w.write_deadline(if edge != GB_NO_STEP and edge + 4 * gb_apu_tick(gb) >= now:
                     edge else: GB_NO_STEP, now)
  # rev 12: the tick channel 1's last trigger reached the sweep unit on, while
  # a trigger's arrival could still read it (ch1_sweep_arrive: two ticks).
  let arrived = apu.channel1.sweep_arrived_at
  w.write_deadline(if arrived != GB_NO_STEP and arrived + 2 * gb_apu_tick(gb) >= now:
                     arrived else: GB_NO_STEP, now)

proc ch1_sweep_from_rev8(ch: GbChannel1) =
  ## A rev <= 8 state's sweep unit: those builds computed each clock's value
  ## on the spot (Pan Docs), so the operand the next clock adds is the shadow
  ## shifted by NR10's step, a result. Their deadlines meant other things;
  ## anything in flight lasts a few M-cycles past the frame boundary a state
  ## is written on, and is dropped.
  ch.sweep_check_at = GB_NO_STEP
  ch.sweep_stop_at  = GB_NO_STEP
  ch.sweep_load_at  = GB_NO_STEP
  ch.sweep_load_kind = 0
  ch.sweep_load_value = ch.frequency_shadow
  ch.sweep_calc_n = ch.shift
  ch.sweep_operand = ch.frequency_shadow shr ch.shift
  ch.sweep_operand_valid = true
  ch.sweep_frozen = 0
  ch.sweep_arrival_after = false

proc load_apu_state(apu: GbApu; gb: GB; r: var Reader; rev: uint32) =
  r.expect_tag(GB_SEC_APU)
  apu.sound_enabled = r.read_bool()
  apu.frame_sequencer_stage = int(r.read_u8())
  apu.first_half_of_length_period = r.read_bool()
  apu.left_enable = r.read_bool()
  # Masked to 3 bits: they index GB_MASTER_VOLUME.
  apu.left_volume = r.read_u8() and 0x07
  apu.right_enable = r.read_bool()
  apu.right_volume = r.read_u8() and 0x07
  apu.nr51 = r.read_u8()
  block:
    let ch = apu.channel1
    load_channel_env(ch, r)
    ch.wave_duty_position = int(r.read_i32()) and 7
    ch.sweep_period = r.read_u8()
    ch.negate = r.read_bool()
    ch.shift = r.read_u8()
    ch.sweep_timer = r.read_u8()
    ch.frequency_shadow = r.read_u16()
    ch.sweep_enabled = r.read_bool()
    ch.negate_used = r.read_bool()
    ch.duty = r.read_u8() and 3
    ch.length_load = r.read_u8()
    ch.frequency = r.read_u16()
    # last_step_at is not in the payload: the frame rebase clears it. The
    # sweep deadlines are read at the end of the section (rev 6).
    ch.last_step_at   = GB_NO_STEP
  block:
    let ch = apu.channel2
    load_channel_env(ch, r)
    ch.wave_duty_position = int(r.read_i32()) and 7
    ch.duty = r.read_u8() and 3
    ch.length_load = r.read_u8()
    ch.frequency = r.read_u16()
    ch.last_step_at = GB_NO_STEP   # see channel1 above
  block:
    let ch = apu.channel3
    load_channel_base(ch, r)
    r.read_bytes(ch.wave_ram.toOpenArray(0, PSG_WAVE_BANK - 1))
    # 5-bit nibble counter: indexes `wave_ram[wave_ram_position div 2]`.
    ch.wave_ram_position = r.read_u8() and 31
    ch.wave_ram_sample_buffer = r.read_u8()
    ch.length_load = r.read_u8()
    ch.volume_code = r.read_u8() and 3
    # A shift amount (`nibble shr volume_code_shift`), 4/0/1/2 by volume_code.
    ch.volume_code_shift = r.read_u8() and 7
    ch.frequency = r.read_u16()
  block:
    let ch = apu.channel4
    load_channel_env(ch, r)
    ch.lfsr = r.read_u16()
    ch.length_load = r.read_u8()
    # NR43 clock_shift is a shift amount, four bits wide in the register.
    ch.clock_shift = r.read_u8() and 0x0F
    ch.width_mode = r.read_u8() and 1
    ch.divisor_code = r.read_u8() and 7
  if rev >= 6:
    # Phases of grids (4 shl speed) and (8 shl speed) cycles wide.
    let tick = int(gb_apu_tick(gb))
    apu.tick_phase = CycleCount(r.read_u8())
    check_range(int(apu.tick_phase), 0, tick - 1, "apu.tick_phase")
    apu.noise_phase = CycleCount(r.read_u8())
    check_range(int(apu.noise_phase), 0, 2 * tick - 1, "apu.noise_phase")
    apu.div_skip = r.read_bool()
    apu.spsw_fs_lag = r.read_bool()
    let now = gb.scheduler.cycles
    block:
      let ch = apu.channel1
      ch.sample_bit = r.read_u8() and 1
      ch.env_extra_tick = min(r.read_u8(), 2'u8)
      ch.sweep_check_at = r.read_deadline(now, "ch1.sweep_check_at")
      ch.sweep_stop_at  = r.read_deadline(now, "ch1.sweep_stop_at")
      ch.sweep_load_at  = r.read_deadline(now, "ch1.sweep_load_at")
      ch.sweep_load_value = r.read_u16()
    apu.channel2.sample_bit = r.read_u8() and 1
    apu.channel2.env_extra_tick = min(r.read_u8(), 2'u8)
    apu.channel3.wave_fetched = r.read_bool()
    apu.channel4.env_extra_tick = min(r.read_u8(), 2'u8)
    apu.channel4.div_counter = r.read_u16()
    apu.channel4.div_next = r.read_deadline(now, "ch4.div_next")
    # Before rev 7 nothing re-phased at a switch; such a state resumes with
    # none pending, whatever the running machine held.
    apu.spsw_rephase_pending = if rev >= 7: r.read_bool() else: false
    apu.env_late_pending = if rev >= 8: r.read_bool() else: false
    if rev < 8:
      # Rev 6/7 wrote the envelope-enable glitch as a bool meaning "at the
      # next odd stage"; rev 8 counts steps (psg_write_nrx2). The same step:
      # the next one if the stage it will run is odd, else the one after.
      let odd_next = (apu.frame_sequencer_stage and 1) == 1
      for ch in [GbVolumeEnvChannel(apu.channel1), apu.channel2, apu.channel4]:
        if ch.env_extra_tick != 0:
          ch.env_extra_tick = (if odd_next: 1'u8 else: 2'u8)
    let ch1 = apu.channel1
    if rev >= 9:
      ch1.sweep_operand = r.read_u16() and 0x7FF
      ch1.sweep_calc_n = r.read_u8() and 7
      ch1.sweep_load_kind = r.read_u8()
      check_range(int(ch1.sweep_load_kind), 0, 5, "ch1.sweep_load_kind")
      ch1.sweep_operand_valid = r.read_bool()
      ch1.sweep_frozen = min(r.read_u8(), 8'u8)
      ch1.sweep_arrival_after = r.read_bool()
    else:
      ch1_sweep_from_rev8(ch1)
    # Before rev 10 no trigger's start-up edge was kept: none ahead, which a
    # trigger within two APU ticks of the frame boundary would have seen.
    for ch in [PsgSquare(apu.channel1), apu.channel2]:
      ch.start_at = if rev >= 10: r.read_deadline(now, "start_at") else: GB_NO_STEP
    # Before rev 11 the restart edge was not kept: none, which only a
    # retrigger within two ticks of the frame boundary would have seen.
    apu.channel4.restart_edge =
      if rev >= 11: r.read_deadline(now, "ch4.restart_edge") else: GB_NO_STEP
    # Before rev 12 the sweep unit's last arrival was not kept: none, which
    # only a trigger within two ticks of the frame boundary would have seen.
    apu.channel1.sweep_arrived_at =
      if rev >= 12: r.read_deadline(now, "ch1.sweep_arrived_at") else: GB_NO_STEP
  else:
    # Before rev 6: the grids' phases and the KEY1 lag stay as the running
    # machine had them, as those builds did; the rest is live for a few
    # M-cycles at most and loads idle.
    apu.div_skip = false
    for ch in [GbVolumeEnvChannel(apu.channel1), apu.channel2, apu.channel4]:
      ch.env_extra_tick = 0
    ch1_sweep_from_rev8(apu.channel1)
    apu.spsw_rephase_pending = false
    apu.env_late_pending = false
    apu.channel1.start_at = GB_NO_STEP
    apu.channel2.start_at = GB_NO_STEP
    apu.channel4.restart_edge = GB_NO_STEP
    apu.channel1.sweep_arrived_at = GB_NO_STEP
  # Restart audio pacing cleanly (see GBA load_apu_state)
  apu.buffer_pos = 0
  when not defined(test_harness) and not defined(emscripten):
    if apu.owns_audio:
      audio_clear()

# ---- Cartridge / MBC ----

proc mbc_kind_tag(cart: Mbc): uint8 =
  if cart of Mbc1: 1'u8
  elif cart of Mbc2: 2'u8
  elif cart of Mbc3: 3'u8
  elif cart of Mbc5: 5'u8
  elif cart of Mbc6: 6'u8
  elif cart of Mbc7: 7'u8
  # Mappers with no MBC number use their cartridge-type bytes
  elif cart of Mmm01: 0x0B'u8
  elif cart of PocketCamera: 0xFC'u8
  elif cart of Tama5: 0xFD'u8
  elif cart of Huc1: 0xFF'u8
  elif cart of Huc3: 0xFE'u8
  else: 0'u8

proc save_mbc_state(cart: Mbc; w: var Writer) =
  w.write_tag(GB_SEC_MBC)
  w.write_u8(mbc_kind_tag(cart))
  w.write_seq_u8(cart.ram)
  if cart of Mbc1:
    let c = Mbc1(cart)
    w.write_bool(c.ram_enabled)
    w.write_u8(c.mode)
    w.write_u8(c.reg1)
    w.write_u8(c.reg2)
  elif cart of Mbc2:
    let c = Mbc2(cart)
    w.write_bool(c.ram_enabled)
    w.write_u8(c.rom_bank)
  elif cart of Mbc3:
    let c = Mbc3(cart)
    w.write_bool(c.ram_enabled)
    w.write_u8(c.rom_bank_num)
    w.write_u8(c.ram_bank_num)
    for i in 0 .. 4: w.write_u8(c.rtc_live[i])
    for i in 0 .. 4: w.write_u8(c.rtc_latched[i])
    w.write_u8(c.rtc_latch_prev)
    w.write_int(c.rtc_halt_remaining)
  elif cart of Mbc5:
    let c = Mbc5(cart)
    w.write_bool(c.ram_enabled)
    w.write_u16(c.rom_bank_num)
    w.write_u8(c.ram_bank_num)
  elif cart of Mbc7:
    let c = Mbc7(cart)
    w.write_bool(c.ram_enabled)
    w.write_bool(c.ram_enable2)
    w.write_u8(c.rom_bank_num)
    w.write_u16(c.x_sample)
    w.write_u16(c.y_sample)
    w.write_bool(c.latch_armed)
    # The EEPROM port too, or a state taken mid-command resumes half-shifted.
    # accel_x/accel_y are live input and are left out.
    w.write_bool(c.pin_do)
    w.write_bool(c.pin_di)
    w.write_bool(c.pin_clk)
    w.write_bool(c.pin_cs)
    w.write_u16(c.instr_shift)
    w.write_u16(c.data_reg)
    w.write_u8(uint8(c.bits_to_shift))
    w.write_bool(c.write_enabled)
  elif cart of Mmm01:
    let c = Mmm01(cart)
    # rom_rotate is derived from the ROM file and rebuilt at load.
    w.write_bool(c.ram_enabled)
    w.write_bool(c.mapped)
    w.write_u8(c.rom_bank_low)
    w.write_u8(c.rom_bank_mid)
    w.write_u8(c.rom_bank_high)
    w.write_u8(c.ram_bank_low)
    w.write_u8(c.ram_bank_high)
    w.write_u8(c.rom_bank_mask)
    w.write_u8(c.ram_bank_mask)
    w.write_bool(c.mbc1_mode)
    w.write_bool(c.mode_locked)
    w.write_bool(c.multiplex)
  elif cart of Mbc6:
    let c = Mbc6(cart)
    w.write_bool(c.ram_enabled)
    w.write_u8(c.ram_bank_a)
    w.write_u8(c.ram_bank_b)
    w.write_u8(c.rom_bank_a)
    w.write_u8(c.rom_bank_b)
    w.write_bool(c.flash_select_a)
    w.write_bool(c.flash_select_b)
    w.write_bool(c.flash_enabled)
    w.write_bool(c.flash_write_enabled)
    # The flash array is battery-backed content and the command state goes
    # with it, or a state taken mid-unlock resumes mid-sequence.
    w.write_seq_u8(c.flash)
    w.write_seq_u8(c.flash_hidden)
    w.write_bool(c.flash_sector0_protected)
    w.write_u8(c.flash_read_mode)
    w.write_u8(c.flash_status)
    w.write_int(c.flash_cmd_step)
    w.write_u8(c.flash_setup)
    w.write_int(c.flash_program_addr)
    w.write_bool(c.flash_program_hidden)
  elif cart of PocketCamera:
    let c = PocketCamera(cart)
    w.write_bool(c.ram_enabled)
    w.write_u8(c.rom_bank_num)
    w.write_u8(c.ram_bank_num)
    w.write_bool(c.regs_mapped)
    # All 54 registers. capture_cycles_left carries a paused capture; a
    # running one is in the scheduler's state. `sensor` is live input.
    for v in c.regs: w.write_u8(v)
    w.write_int(c.capture_cycles_left)
  elif cart of Tama5:
    let c = Tama5(cart)
    # The whole nibble register file: a command is several writes long.
    w.write_u8(c.reg_index)
    for v in c.regs: w.write_u8(v)
    for p in 0 .. 3:
      for i in 0 .. 12: w.write_u8(c.rtc_pages[p][i])
    w.write_u8(c.page_reg)
    w.write_u64(uint64(c.last_second))
  elif cart of Huc1:
    let c = Huc1(cart)
    w.write_u8(c.bank_low)
    w.write_u8(c.bank_high)
    w.write_bool(c.ir_mode)
  elif cart of Huc3:
    let c = Huc3(cart)
    w.write_u8(c.rom_bank_num)
    w.write_u8(c.ram_bank_num)
    w.write_u8(c.mode)
    # The MCU register window carries the clock, and the mailbox a command
    # that takes several writes to build. cart_ir is live output.
    for v in c.regs: w.write_u8(v)
    w.write_u8(c.access_addr)
    w.write_u8(c.mailbox)
    w.write_u8(c.response)
    w.write_u64(uint64(c.last_second))

proc load_mbc_state(cart: Mbc; r: var Reader) =
  r.expect_tag(GB_SEC_MBC)
  if r.read_u8() != mbc_kind_tag(cart):
    raise newException(StateError, "save state MBC type mismatch")
  # Into the live buffer (a failed load rolls back from its backup), and
  # noted only if it changes: run-ahead restores every frame.
  let n = r.read_seq_u8_len()
  if n != cart.ram.len:
    raise newException(StateError, "save state cart RAM size mismatch")
  let ram_changed = n > 0 and
    not equalMem(addr cart.ram[0], unsafeAddr r.buf[r.pos], n)
  r.read_bytes(cart.ram)
  if cart of Mbc1:
    let c = Mbc1(cart)
    c.ram_enabled = r.read_bool()
    c.mode = r.read_u8()
    c.reg1 = r.read_u8()
    c.reg2 = r.read_u8()
  elif cart of Mbc2:
    let c = Mbc2(cart)
    c.ram_enabled = r.read_bool()
    c.rom_bank = r.read_u8()
  elif cart of Mbc3:
    let c = Mbc3(cart)
    c.ram_enabled = r.read_bool()
    c.rom_bank_num = r.read_u8()
    c.ram_bank_num = r.read_u8()
    for i in 0 .. 4: c.rtc_live[i] = r.read_u8()
    for i in 0 .. 4: c.rtc_latched[i] = r.read_u8()
    c.rtc_latch_prev = r.read_u8()
    c.rtc_halt_remaining = r.read_int()
    # Handed straight to scheduler.schedule() (unsigned conversion); one RTC
    # tick is the most that can be outstanding.
    check_range(c.rtc_halt_remaining, 0, RTC_SECOND_CYCLES, "mbc3.rtc_halt_remaining")
  elif cart of Mbc5:
    let c = Mbc5(cart)
    c.ram_enabled = r.read_bool()
    c.rom_bank_num = r.read_u16()
    c.ram_bank_num = r.read_u8()
  elif cart of Mbc7:
    let c = Mbc7(cart)
    c.ram_enabled = r.read_bool()
    c.ram_enable2 = r.read_bool()
    c.rom_bank_num = r.read_u8()
    c.x_sample = r.read_u16()
    c.y_sample = r.read_u16()
    c.latch_armed = r.read_bool()
    c.pin_do = r.read_bool()
    c.pin_di = r.read_bool()
    c.pin_clk = r.read_bool()
    c.pin_cs = r.read_bool()
    c.instr_shift = r.read_u16()
    c.data_reg = r.read_u16()
    c.bits_to_shift = int(r.read_u8())
    c.write_enabled = r.read_bool()
  elif cart of Mmm01:
    let c = Mmm01(cart)
    c.ram_enabled   = r.read_bool()
    c.mapped        = r.read_bool()
    c.rom_bank_low  = r.read_u8()
    c.rom_bank_mid  = r.read_u8()
    c.rom_bank_high = r.read_u8()
    c.ram_bank_low  = r.read_u8()
    c.ram_bank_high = r.read_u8()
    c.rom_bank_mask = r.read_u8()
    c.ram_bank_mask = r.read_u8()
    c.mbc1_mode     = r.read_bool()
    c.mode_locked   = r.read_bool()
    c.multiplex     = r.read_bool()
  elif cart of Mbc6:
    let c = Mbc6(cart)
    c.ram_enabled = r.read_bool()
    c.ram_bank_a  = r.read_u8()
    c.ram_bank_b  = r.read_u8()
    # Index the 32 KiB RAM as bank * 4 KiB, unreduced: eight banks.
    check_range(int(c.ram_bank_a), 0, 7, "mbc6.ram_bank_a")
    check_range(int(c.ram_bank_b), 0, 7, "mbc6.ram_bank_b")
    c.rom_bank_a  = r.read_u8()
    c.rom_bank_b  = r.read_u8()
    c.flash_select_a = r.read_bool()
    c.flash_select_b = r.read_bool()
    c.flash_enabled  = r.read_bool()
    c.flash_write_enabled = r.read_bool()
    let fl = r.read_seq_u8()
    if fl.len != c.flash.len:
      raise newException(StateError, "save state MBC6 flash size mismatch")
    c.flash = fl
    let hid = r.read_seq_u8()
    if hid.len != c.flash_hidden.len:
      raise newException(StateError, "save state MBC6 hidden region size mismatch")
    c.flash_hidden = hid
    c.flash_sector0_protected = r.read_bool()
    c.flash_read_mode      = r.read_u8()
    c.flash_status         = r.read_u8()
    c.flash_cmd_step       = r.read_int()
    # Position in the JEDEC unlock sequence, a 0..5 state machine.
    check_range(c.flash_cmd_step, 0, 5, "mbc6.flash_cmd_step")
    c.flash_setup          = r.read_u8()
    c.flash_program_addr   = r.read_int()
    # -1 is the 'no address latched' sentinel; else any of the 1 MiB flash.
    check_range(c.flash_program_addr, -1, MBC6_FLASH_LEN - 1, "mbc6.flash_program_addr")
    c.flash_program_hidden = r.read_bool()
  elif cart of PocketCamera:
    let c = PocketCamera(cart)
    c.ram_enabled  = r.read_bool()
    c.rom_bank_num = r.read_u8()
    c.ram_bank_num = r.read_u8()
    c.regs_mapped  = r.read_bool()
    for i in 0 ..< c.regs.len: c.regs[i] = r.read_u8()
    c.capture_cycles_left = r.read_int()
    # Scheduled as etCameraDone; the longest exposure is well under 1<<24.
    check_range(c.capture_cycles_left, 0, 1 shl 24, "camera.capture_cycles_left")
  elif cart of Tama5:
    let c = Tama5(cart)
    c.reg_index = r.read_u8()
    # Indexes the 16-entry register file.
    check_range(int(c.reg_index), 0, 15, "tama5.reg_index")
    for i in 0 ..< c.regs.len: c.regs[i] = r.read_u8()
    for p in 0 .. 3:
      for i in 0 .. 12: c.rtc_pages[p][i] = r.read_u8()
    c.page_reg    = r.read_u8()
    c.last_second = int64(r.read_u64())
  elif cart of Huc1:
    let c = Huc1(cart)
    c.bank_low = r.read_u8()
    c.bank_high = r.read_u8()
    c.ir_mode = r.read_bool()
  elif cart of Huc3:
    let c = Huc3(cart)
    c.rom_bank_num = r.read_u8()
    c.ram_bank_num = r.read_u8()
    c.mode = r.read_u8()
    for i in 0 ..< c.regs.len: c.regs[i] = r.read_u8()
    c.access_addr = r.read_u8()
    c.mailbox = r.read_u8()
    c.response = r.read_u8()
    c.last_second = int64(r.read_u64())
  # The banking registers were written directly, not through mbc_write, so
  # the flat-ROM cache is stale until now.
  mbc_sync_rom_map(cart)
  # Persist restored cart RAM on the next flush only if it changed: marking it
  # every time rewrites the save every run-ahead frame.
  if cart.has_battery and ram_changed:
    cart.ram_dirty = true

# ---- APU waveform deadlines <-> scheduler events ----
#
# The channels' next_step deadlines replaced the etAPUChannel<N> scheduler
# events (gb/apu.nim). They round-trip through those events so the payload
# stays byte-identical to the older format.

proc check_sched_state(s: Scheduler) =
  ## A state is written at a frame boundary, where the clock has just been
  ## rebased and nothing is left due. An event behind the clock is one no
  ## step reaches, and a channel deadline taken from it is never caught up:
  ## its distance does not fit an int when the state is next written.
  if s.cycles > MAX_EVENT_HORIZON:
    raise state_error("save state field 'scheduler.cycles' is out of range")
  for ev in s.events:
    if ev.cycles - s.cycles > MAX_EVENT_HORIZON:
      raise state_error("save state scheduler event " & $ev.kind &
                        " is behind the clock")

proc apu_arm_state_events(gb: GB) =
  # The catch-up guarantees each deadline is in the future.
  gb.apu.apu_catchup_all(gb)
  template arm(ch: untyped; et: EventType) =
    if ch.next_step != GB_NO_STEP:
      gb.scheduler.schedule(int(ch.next_step - gb.scheduler.cycles), et)
  arm(gb.apu.channel1, etAPUChannel1)
  arm(gb.apu.channel2, etAPUChannel2)
  arm(gb.apu.channel3, etAPUChannel3)
  arm(gb.apu.channel4, etAPUChannel4)

proc apu_disarm_state_events(gb: GB) =
  gb.scheduler.clear(etAPUChannel1)
  gb.scheduler.clear(etAPUChannel2)
  gb.scheduler.clear(etAPUChannel3)
  gb.scheduler.clear(etAPUChannel4)

proc apu_extract_state_events(gb: GB) =
  # `et` rather than `kind`: a template parameter named `kind` would be
  # substituted into `ev.kind` too and turn it into a bogus field access.
  template take(ch: untyped; et: EventType) =
    ch.next_step = GB_NO_STEP
    for ev in gb.scheduler.events:
      if ev.kind == et: ch.next_step = ev.cycles
    gb.scheduler.clear(et)
  take(gb.apu.channel1, etAPUChannel1)
  take(gb.apu.channel2, etAPUChannel2)
  take(gb.apu.channel3, etAPUChannel3)
  take(gb.apu.channel4, etAPUChannel4)

# ---- Super Game Boy ----
# Payload revision 5, present exactly when the writing machine had an SGB
# adapter (`gb.sgb != nil`). A rev < 5 state leaves a fresh SgbState, which
# an SGB game re-establishes within a few frames. Derived and not serialized:
# `border`, `border_valid`/`border_dirty`, and the GbPpu hook pointers.

proc save_sgb_state(s: SgbState; w: var Writer) =
  w.write_tag(GB_SEC_SGB)
  w.write_u8(s.prev_lines)
  w.write_bool(s.receiving)
  w.write_u16(uint16(s.bit_count))
  w.write_bytes(s.packet)
  w.write_bytes(s.group)
  w.write_u8(uint8(s.pkt_index))
  w.write_u8(uint8(s.pkt_total))
  for v in s.pal: w.write_u16(v)
  w.write_bytes(s.attr)
  for v in s.syspal: w.write_u16(v)
  w.write_bytes(s.atf)
  w.write_bytes(s.chr)
  for v in s.map: w.write_u16(v)
  for v in s.border_pal: w.write_u16(v)
  w.write_u8(s.mask)
  w.write_seq_u16(s.frozen)
  w.write_u8(s.players)
  w.write_u8(s.cur_player)

proc load_sgb_state(s: SgbState; r: var Reader) =
  r.expect_tag(GB_SEC_SGB)
  s.prev_lines = r.read_u8()
  s.receiving  = r.read_bool()
  # `pending` is derived, keeping the rev 5 layout: exactly one select line
  # low means a pulse is in flight.
  s.pending = s.prev_lines == 1 or s.prev_lines == 2
  s.bit_count  = int(r.read_u16())
  r.read_bytes(s.packet)
  r.read_bytes(s.group)
  s.pkt_index  = int(r.read_u8())
  s.pkt_total  = int(r.read_u8())
  for i in 0 ..< s.pal.len: s.pal[i] = r.read_u16()
  r.read_bytes(s.attr)
  # A cell's palette number indexes `pal` unchecked (ppu.sgb_pal).
  for a in s.attr: check_range(int(a), 0, 3, "sgb.attr")
  for i in 0 ..< s.syspal.len: s.syspal[i] = r.read_u16()
  r.read_bytes(s.atf)
  r.read_bytes(s.chr)
  for i in 0 ..< s.map.len: s.map[i] = r.read_u16()
  for i in 0 ..< s.border_pal.len: s.border_pal[i] = r.read_u16()
  s.mask = r.read_u8()
  r.read_seq_u16_into(s.frozen)
  # `players - 1` is a mask, so a 0 would widen it to 0xFF; clamp to the
  # values MLT_REQ can produce.
  s.players = clamp(r.read_u8(), 1'u8, 4'u8)
  s.cur_player = r.read_u8() and (s.players - 1)
  # Re-render now: a deferred render leaves border_valid false for one frame
  # and the frontends size the window from it, so a load would blink.
  s.border_dirty = false
  s.sgb_render_border()

# ---- The in-process / file boundary -----------------------------------------
#
# `in_process` = true pads the scheduler section to a fixed length (see
# PAD_RATIONALE in common/scheduler.nim) so the rewind ring's XOR delta
# aligns. It must be true for payloads that stay in this process (rewind
# ring, rollback snapshots) and false for anything that can reach a file:
# padded bytes are not the .state format. The public state_payload /
# apply_state_payload family is in-process; state_bytes / save_state /
# load_state_bytes / state_image are unpadded (the default). A mismatch trips
# expect_tag on the next section (tests/savestate_compat_test.nim).

proc gb_state_payload(gb: GB; in_process = false): string =
  # A deferred mode 3 is run first: the line's pixels and tdsel_addr are in
  # the state (fifo_lazy_sync).
  fifo_sync(gb)
  var w = Writer()
  save_cpu_state(gb.cpu, w)
  save_irq_state(gb.interrupts, w)
  save_timer_state(gb.timer, w)
  save_serial_state(gb.serial, w)
  save_joypad_state(gb.joypad, w)
  save_mem_state(gb.memory, w)
  w.write_bool(gb.cgb_enabled)
  save_machine_state(gb, w)
  w.write_tag(GB_SEC_SCHED)
  gb.apu_arm_state_events()
  gb.scheduler.save_to(w, pad = in_process)
  gb.apu_disarm_state_events()
  save_ppu_state(gb.ppu, w)
  save_apu_state(gb.apu, gb, w)
  save_mbc_state(gb.cartridge, w)
  if gb.sgb != nil: save_sgb_state(gb.sgb, w)
  w.write_tag(GB_SEC_END)
  w.buf

proc regrey_dmg_shades(gb: GB) =
  ## A state from before the greys carries the old four in palette RAM (a
  ## black-and-white machine never writes it, so they are only ever the
  ## code), in an SGB palette no game has replaced yet, and on screen.
  ## Swapped for the greys; for this build's states, a no-op.
  if gb.cgb_enabled: return
  proc regrey(v: var uint16) =
    for i, o in OLD_DMG_COLORS:
      if v == o:
        v = DMG_COLORS[i]
        return
  for bank in [addr gb.ppu.pram, addr gb.ppu.obj_pram]:
    let words = cast[ptr UncheckedArray[uint16]](addr bank[][0])
    for i in 0 ..< bank[].len div 2: regrey(words[i])
  # Under an SGB the picture is in its palettes: the old four only while
  # every one is still the power-on ramp (no PAL packet yet), and then the
  # screen and the MASK_EN freeze are in them too.
  var untouched = true
  if gb.sgb != nil:
    for p in 0 ..< 4:
      for c in 0 ..< 4:
        if gb.sgb.pal[p * 4 + c] == OLD_DMG_COLORS[c]: gb.sgb.pal[p * 4 + c] = DMG_COLORS[c]
        elif gb.sgb.pal[p * 4 + c] != DMG_COLORS[c]: untouched = false
    if untouched:
      for v in gb.sgb.frozen.mitems: regrey(v)
  if untouched:
    for v in gb.ppu.framebuffer.mitems: regrey(v)

proc gb_apply_state(gb: GB; payload: string; rev: uint32;
                          in_process = false) =
  var r = Reader(buf: payload)
  load_cpu_state(gb.cpu, r, rev)
  load_irq_state(gb.interrupts, r)
  load_timer_state(gb.timer, r, rev)
  load_serial_state(gb.serial, r, rev)
  load_joypad_state(gb.joypad, r)
  load_mem_state(gb.memory, r, rev)
  gb.cgb_enabled = r.read_bool()
  load_machine_state(gb, r, rev)
  # Derived: a function of the console, the cart header and whether the boot
  # ROM is still mapped, which load_mem_state has just restored.
  gb_sync_cgb_native(gb)
  # Derived: `halt_ppu_debt` (CGB_HALT_PPU_LEAD) is constant for the whole
  # of a halt.
  when CGB_HALT_PPU_LEAD_ANY:
    gb.cpu.halt_ppu_debt =
      if gb.cpu.halted and not gb.cpu.locked and gb.cgb_enabled:
        int32(CGB_HALT_PPU_LEAD_DOTS shr gb.memory.current_speed)
      else: 0'i32
  r.expect_tag(GB_SEC_SCHED)
  gb.scheduler.load_from(r, pad = in_process)
  check_sched_state(gb.scheduler)
  load_ppu_state(gb.ppu, gb, r, rev)
  # A taken HBlank request is live only across a HALT under an armed
  # transfer; none of the rest of that scratch crosses a frame boundary.
  if not (gb.cpu.halted and not gb.cpu.locked and gb.ppu.hdma_active):
    gb.hdma_halt_taken = false
  gb.hdma_halt_open = false
  gb.hdma_latch_run = false
  gb.hdma_absorb    = false
  gb.hdma_switch_stall   = false
  gb.gdma_req       = false
  gb.hdma_start_req = false
  if gb.ppu.hdma_seen_mode == 0xFF'u8:
    gb.ppu.hdma_seen_mode = gb.ppu.lcd_status and 3'u8
  # A CGB dispatch's hold on its timer or serial line never spans a frame
  # boundary (step_frame), nor does a serial tap edge's M-cycle; the idle-loop
  # skip's snapshot starts over (none taken: wl_head -1, as a new core).
  gb.interrupts.clear_line = 0
  gb.interrupts.clear_until = 0
  when SERIAL_CPU_SAMPLE_T < 4: gb.serial.edge_cycle = high(CycleCount)
  # Per-line window records, reset at every mode-3 entry (fifo_ppu.nim)
  gb.we_off_dot = int32.low
  gb.fifo_ppu.win_idx_residue = -1
  gb.wd_ds_push = false
  gb.cpu.wl_head = -1
  gb.cpu.wl_edge = false
  # A DMG HALT's minimum window (DMG_HALT_MIN_MCYCLES) never spans a frame
  # boundary (step_frame), so a halted CPU here is already past it.
  when DMG_HALT_MIN_MCYCLES > 1:
    gb.halt_start = gb.scheduler.cycles - CycleCount(4 * DMG_HALT_MIN_MCYCLES)
  load_apu_state(gb.apu, gb, r, rev)
  gb.apu_extract_state_events()
  # Channel 4's divisor stage is in the payload from rev 6; before that it is
  # re-derived from the LFSR deadline the events above just restored (exact
  # until an NR43 write moves the clock shift; see ch4_resync_divisor).
  if rev < 6: ch4_resync_divisor(gb.apu.channel4)
  load_mbc_state(gb.cartridge, r)
  # The SGB section is present when the WRITING machine had an adapter (a
  # frontend setting): decide from the payload, not `gb.sgb != nil`, or the
  # reader desynchronises. Without an adapter it is read and dropped.
  if rev >= 5 and r.peek_tag() == GB_SEC_SGB:
    load_sgb_state(if gb.sgb != nil: gb.sgb else: new_sgb_state(), r)
  r.expect_tag(GB_SEC_END)
  # Rewind and rollback payloads are this build's own: nothing to swap.
  if not in_process: regrey_dmg_shades(gb)
  # Derived OAM-DMA bus state, a function of current_dma_source, dma_position
  # and the source memory. Must run after the MBC/PPU sections, or the latch
  # is read out of a half-restored cartridge.
  let mem = gb.memory
  if mem.dma_busy:
    var src = int(mem.current_dma_source)
    if src >= 0xE000: src = src and not 0x2000
    if int(mem.current_dma_source) >= 0xE000 and console_is_cgb(gb):
      mem.dma_bus = uint8(dbExternal)
      mem.dma_drive = DriveTristate
      mem.dma_openbus = true
      mem.dma_latch = 0xFF'u8
    else:
      mem.dma_bus = dma_bus_of(gb, src)
      mem.dma_drive = dma_drive_of(gb, src)
      mem.dma_openbus = false
      var latch_src = int(mem.current_dma_source) + mem.dma_position - 1
      if latch_src >= 0xE000: latch_src = latch_src and not 0x2000
      mem.dma_latch = read_byte(mem, gb, latch_src)
  else:
    mem.dma_bus = uint8(dbNone)
    mem.dma_drive = DriveTristate
    mem.dma_openbus = false
    mem.dma_latch = 0

proc gb_rom_checksum(gb: GB): uint32 =
  ## The whole ROM file, from the cache taken at load (Mbc.rom_identity), not
  ## the live buffer, which cheats patch in place. load_cartridge hashes the
  ## file's own bytes, not its padding, so unlike gba_rom_checksum there are
  ## no legacy variants.
  gb.cartridge.rom_identity

proc gb_rom_size(gb: GB): uint32 =
  ## The ROM file's length, as state headers have always carried it: `rom`
  ## is padded past a short or odd-sized file.
  uint32(gb.cartridge.rom_file_size)

proc state_payload*(gb: GB): string =
  ## Raw serialized state, no header/validation. For trusted in-process uses
  ## (the rewind ring buffer). Frame boundaries only.
  ##
  ## in_process = true: this payload never reaches a file, so it is padded to
  ## a fixed length. See the boundary note above.
  gb.gb_state_payload(in_process = true)

proc apply_state_payload*(gb: GB; payload: string) =
  ## Apply a raw payload produced by state_payload. Raises StateError on
  ## corrupt input; no rollback — trusted callers only. Always this build's
  ## revision: the rewind ring and rollback snapshots never outlive the process.
  gb.gb_apply_state(payload, GB_PAYLOAD_VERSION, in_process = true)

proc apply_state_payload*(gb: GB; payload: string; rev: uint32) =
  ## As above, for a payload known to be in an OLDER revision. Exists so the
  ## format tests can exercise a migration without a whole state image; normal
  ## load paths get their revision from the header. In-process like the other
  ## overload: its callers hand it payloads produced by state_payload.
  gb.gb_apply_state(payload, rev, in_process = true)

const GB_THUMB_W = 120
const GB_THUMB_H = GB_THUMB_W * 144 div 160   # preserve 10:9 → 120x108

proc gb_thumbnail(gb: GB): seq[byte] =
  downscale_bgr555(gb.ppu.framebuffer, 160, 144, GB_THUMB_W, GB_THUMB_H)

proc state_bytes*(gb: GB; thumbnail = false): string =
  ## Full validated state image (header + payload) for in-memory transports
  ## (web IndexedDB / downloads). Same format as .state files. With thumbnail,
  ## a downscaled BGR555 screenshot trailer is appended (ignored by old readers).
  let payload = gb.gb_state_payload()
  if thumbnail:
    make_state_bytes(ckGB, gb.gb_rom_checksum(), gb.gb_rom_size(),
                     payload, gb.gb_thumbnail(), uint16(GB_THUMB_W), uint16(GB_THUMB_H))
  else:
    make_state_bytes(ckGB, gb.gb_rom_checksum(),
                     gb.gb_rom_size(), payload)

proc gb_apply_checked(gb: GB; payload: string; rev: uint32): bool =
  ## Apply a validated payload, restoring the live machine if it fails midway.
  ## Both load paths go through here. The GBA proc of the same name explains
  ## the Defect arm and why continuing after one is safe here.
  let backup = gb.gb_state_payload()
  try:
    gb.gb_apply_state(payload, rev)
    last_state_reject_kind = srkNone
    return true
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()
    echo "Load state failed: ", last_state_error
  except Defect as d:
    last_state_error = "this save state is damaged"
    last_state_reject_kind = srkCorrupt
    echo "Load state failed: an unbounded field reached a ", d.name,
         " — that is a dingbat bug, please report it: ", d.msg
  restore_backup(gb.gb_apply_state(backup, GB_PAYLOAD_VERSION))
  false

proc parse_state_image*(gb: GB; data: string; origin = "state data"):
                       tuple[payload: string; rev: uint32] =
  ## Header validation for a full state image against THIS cart; mirrors the
  ## GBA proc so the format test can ask both cores the same question.
  parse_state_payload(data, ckGB, gb.gb_rom_checksum(),
                      gb.gb_rom_size(), origin)

proc state_rom_identity*(gb: GB): uint32 =
  ## The ROM identity a state header carries (the whole file, with its real
  ## length beside it, so GB needs no whole-ROM trailer); the desktop names
  ## slot files by it.
  gb.gb_rom_checksum()

proc state_prior_rom_identity*(gb: GB): uint32 =
  ## The GBA core's slot names moved to a whole-ROM identity; GB's always
  ## were one, so its older names are its current ones.
  gb.gb_rom_checksum()

proc state_is_for*(gb: GB; data: string): bool =
  ## Whether a state image's header names this cart.
  state_names_rom(data, ckGB, gb.gb_rom_checksum(), gb.gb_rom_size())

proc load_state_bytes*(gb: GB; data: string): bool =
  ## Validate and apply a full state image. Mirrors load_state's rollback.
  ## The reject kind is cleared first: not every failure classifies itself.
  last_state_reject_kind = srkNone
  var image: tuple[payload: string; rev: uint32]
  try:
    image = gb.parse_state_image(data)
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()
    echo "Load state failed: ", last_state_error
    return false
  gb.gb_apply_checked(image.payload, image.rev)

proc save_state*(gb: GB; path: string; thumbnail = false): bool =
  ## Serialize the full emulator state to path. Must only be called at a
  ## frame boundary (right after step_frame returns). Returns false and
  ## echoes a message on failure.
  try:
    if thumbnail:
      write_state_file(path, ckGB, gb.gb_rom_checksum(), gb.gb_rom_size(),
                       gb.gb_state_payload(), gb.gb_thumbnail(),
                       uint16(GB_THUMB_W), uint16(GB_THUMB_H))
    else:
      write_state_file(path, ckGB, gb.gb_rom_checksum(),
                       gb.gb_rom_size(), gb.gb_state_payload())
    true
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()   # the frontend's hint
    echo "Save state failed: ", last_state_error
    false

proc load_state*(gb: GB; path: string): bool =
  ## Restore emulator state from path. Must only be called at a frame
  ## boundary. On any validation error the emulator is left untouched; if
  ## applying fails midway the pre-load state is restored.
  last_state_reject_kind = srkNone   # see load_state_bytes
  var image: tuple[payload: string; rev: uint32]
  try:
    image = read_state_payload(path, ckGB, gb.gb_rom_checksum(),
                               gb.gb_rom_size())
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()
    echo "Load state failed: ", last_state_error
    return false
  gb.gb_apply_checked(image.payload, image.rev)
