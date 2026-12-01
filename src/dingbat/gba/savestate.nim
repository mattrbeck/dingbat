# GBA save-state serialization (included by gba.nim).
#
# States are written at frame boundaries only, so no mid-instruction CPU
# state exists. Deterministic caches (waitloop sets, the fetch-page fast
# path) are rebuilt, not serialized. The ROM is not stored; the header
# carries its identity.

const
  GBA_SEC_CPU     = 0xC1'u8
  GBA_SEC_BUS     = 0xC2'u8
  GBA_SEC_SCHED   = 0xC3'u8
  GBA_SEC_IRQ     = 0xC4'u8
  GBA_SEC_MMIO    = 0xC5'u8
  GBA_SEC_KEYPAD  = 0xC6'u8
  GBA_SEC_TIMER   = 0xC7'u8
  GBA_SEC_SERIAL  = 0xC8'u8
  GBA_SEC_DMA     = 0xC9'u8
  GBA_SEC_GPIO    = 0xCA'u8
  GBA_SEC_PPU     = 0xCB'u8
  GBA_SEC_APU     = 0xCC'u8
  GBA_SEC_STORAGE = 0xCD'u8
  GBA_SEC_INFLIGHT = 0xCE'u8   # rev 9
  GBA_SEC_PSG     = 0xD0'u8   # rev 10, last before END
  GBA_SEC_END     = 0xCF'u8

# ---- CPU ----

proc save_cpu_state(cpu: CPU; w: var Writer) =
  w.write_tag(GBA_SEC_CPU)
  for i in 0 .. 15: w.write_u32(cpu.r[i])
  w.write_u32(cast[uint32](cpu.cpsr))
  w.write_u32(cast[uint32](cpu.spsr))
  for bank in 0 .. 5:
    for reg in 0 .. 6: w.write_u32(cpu.reg_banks[bank][reg])
  for bank in 0 .. 5: w.write_u32(cpu.spsr_banks[bank])
  w.write_u32(cpu.pipeline.buffer[0])
  w.write_u32(cpu.pipeline.buffer[1])
  w.write_u8(uint8(cpu.pipeline.pos))
  w.write_u8(uint8(cpu.pipeline.size))
  w.write_bool(cpu.halted)
  w.write_bool(cpu.stopped)
  w.write_bool(cpu.intr_wait_active)
  w.write_u16(cpu.intr_wait_mask)
  w.write_u32(cpu.intr_wait_resume_addr)
  w.write_bool(cpu.halt_wake)
  w.write_u32(cast[uint32](cpu.halt_resume_charge))
  w.write_u32(cpu.halt_resume_addr)
  w.write_bool(cpu.halt_resume_pop)  # v5

proc load_cpu_state(cpu: CPU; r: var Reader; rev: uint32) =
  r.expect_tag(GBA_SEC_CPU)
  for i in 0 .. 15: cpu.r[i] = r.read_u32()
  cpu.cpsr = cast[PSR](r.read_u32())
  cpu.spsr = cast[PSR](r.read_u32())
  for bank in 0 .. 5:
    for reg in 0 .. 6: cpu.reg_banks[bank][reg] = r.read_u32()
  for bank in 0 .. 5: cpu.spsr_banks[bank] = r.read_u32()
  cpu.pipeline.buffer[0] = r.read_u32()
  cpu.pipeline.buffer[1] = r.read_u32()
  cpu.pipeline.pos  = int(r.read_u8())
  cpu.pipeline.size = int(r.read_u8())
  # `shift`/`peek` index the two-word buffer with `pos` before masking it
  check_range(cpu.pipeline.pos, 0, 1, "pipeline.pos")
  check_range(cpu.pipeline.size, 0, 2, "pipeline.size")
  cpu.halted  = r.read_bool()
  cpu.stopped = r.read_bool()
  cpu.intr_wait_active      = r.read_bool()
  cpu.intr_wait_mask        = r.read_u16()
  cpu.intr_wait_resume_addr = r.read_u32()
  if rev >= 2:
    cpu.halt_wake          = r.read_bool()
    cpu.halt_resume_charge = cast[int32](r.read_u32())
    cpu.halt_resume_addr   = r.read_u32()
  else:
    # rev 1 charged the post-wake return path up front, so nothing is
    # deferred; halt_wake is a transient consumed at the next instruction.
    cpu.halt_wake = false
    cpu.halt_resume_charge = 0
    cpu.halt_resume_addr = 0
  if rev >= 4:
    cpu.halt_resume_pop = r.read_bool()
  else:
    # rev <= 3 Halt/Stop never lowered the System sp, so there is nothing to
    # pop. IntrWait's resume pops unconditionally; gba_apply_state retrofits
    # its frame (migrate_intr_wait_frame) where that is safe.
    cpu.halt_resume_pop = false
  cpu.entered_waitloop = false
  cpu.wl_bound_addr = 0   # the next iteration measures afresh
  cpu.dyn_key = 0
  cpu.gba.bus.track_changes = false

# ---- Bus ----

proc save_bus_state(bus: Bus; w: var Writer) =
  w.write_tag(GBA_SEC_BUS)
  w.write_i32(int32(bus.cycles))
  w.write_u32(bus.bios_latch)
  w.write_bytes(bus.wram_board)
  w.write_bytes(bus.wram_chip)
  # ROM burst / prefetch trackers persist across frame boundaries; without
  # them the first ROM access is a few cycles off and rollback replay drifts.
  w.write_u32(bus.rom_next_addr)
  w.write_u32(bus.rom_next_addr2)
  w.write_u64(uint64(bus.rom_free_since))
  w.write_bool(bus.rom_hot)
  w.write_bool(bus.dma_active)
  w.write_bool(bus.pf_paused)   # v8
  w.write_bool(bus.pf_running)
  w.write_u8(uint8(bus.pf_count))

proc load_bus_state(bus: Bus; r: var Reader; rev: uint32) =
  r.expect_tag(GBA_SEC_BUS)
  # `bus.now` converts this to unsigned, so a negative value is a defect and
  # a huge one overflows. The web build can serialize mid-instruction, so
  # allow one scanline's worth.
  bus.cycles = int(r.read_i32())
  check_range(bus.cycles, 0, 1_232, "bus.cycles")
  bus.bios_latch = r.read_u32()
  r.read_bytes(bus.wram_board)
  r.read_bytes(bus.wram_chip)
  if rev >= 3:
    bus.rom_next_addr = r.read_u32()
    bus.rom_next_addr2 = r.read_u32()
    bus.rom_free_since = CycleCount(r.read_u64())
    bus.rom_hot = r.read_bool()
    bus.dma_active = r.read_bool()
  else:
    # Start the trackers cold: rom_next_addr = 1 is the "no prior access"
    # sentinel (never matches a halfword-aligned address).
    bus.rom_next_addr = 1
    bus.rom_next_addr2 = 1
    bus.rom_free_since = 0
    bus.rom_hot = false
    bus.dma_active = false
  # PF_WAIT_UNDER_BURST's stamps live within one instruction: not saved
  bus.pf_wait_from = 0
  bus.pf_wait_to = 0
  if rev >= 8:
    bus.pf_paused = r.read_bool()
    bus.pf_running = r.read_bool()
    bus.pf_count = int8(r.read_u8())
    check_range(int(bus.pf_count), 0, 8, "bus.pf_count")
  else:
    # rev <= 7 had no pause state: the credit alone was the buffer, and a
    # prefetcher with credit counts as running (bus.pf_serve)
    bus.pf_paused = false
    bus.pf_running = false
    bus.pf_count = 0
  bus.fetch_page = 0xFFFFFFFF'u32
  bus.fetch_key = 0xFFFFFFFF'u32  # invalidate the fetch fast path
  # A frame boundary is between instructions, where cpu.tick has folded the
  # cycles catch-up handed the scheduler back in
  bus.synced = 0

# ---- Interrupts / MMIO / Keypad ----

proc save_irq_state(intr: Interrupts; w: var Writer) =
  w.write_tag(GBA_SEC_IRQ)
  w.write_u16(cast[uint16](intr.reg_ie))
  w.write_u16(cast[uint16](intr.reg_if))
  w.write_bool(intr.ime)

proc load_irq_state(intr: Interrupts; r: var Reader) =
  r.expect_tag(GBA_SEC_IRQ)
  intr.reg_ie = cast[InterruptReg](r.read_u16())
  intr.reg_if = cast[InterruptReg](r.read_u16())
  intr.ime = r.read_bool()
  # The synchroniser and stall span: rev 9 carries them in the in-flight
  # section (read later); older revisions start them empty.
  intr.pipe_raised = 0
  intr.pipe2_raised = 0
  # IRQ_LAST_WAITS's window from the events the state carries (the
  # scheduler section precedes this one).
  let s = intr.gba.scheduler
  intr.win_open_at = s.pending_at(etIrqWindowOpen)
  intr.win_close_at = s.pending_at(etIrqWindowClose)
  if s.has_event(etInterrupts):
    intr.gba.bus.sync_bits = intr.gba.bus.sync_bits or 8
  else:
    intr.gba.bus.sync_bits = intr.gba.bus.sync_bits and not 8'u8
  intr.gba.bus.fetch_key = 0xFFFFFFFF'u32
  intr.stall_from = 0
  intr.stall_to = 0

proc save_mmio_state(mmio: MMIO; w: var Writer) =
  w.write_tag(GBA_SEC_MMIO)
  w.write_u16(cast[uint16](mmio.waitcnt))

proc load_mmio_state(mmio: MMIO; r: var Reader) =
  r.expect_tag(GBA_SEC_MMIO)
  mmio.waitcnt = cast[WAITCNT](r.read_u16())

proc save_keypad_state(kp: Keypad; w: var Writer) =
  # keyinput stays live: it reflects currently held host keys
  w.write_tag(GBA_SEC_KEYPAD)
  w.write_u16(cast[uint16](kp.keycnt))
  w.write_bool(kp.prev_irq_condition)

proc load_keypad_state(kp: Keypad; r: var Reader) =
  r.expect_tag(GBA_SEC_KEYPAD)
  kp.keycnt = cast[KEYCNT](r.read_u16())
  kp.prev_irq_condition = r.read_bool()

# ---- Timer / Serial / DMA ----

proc save_timer_state(tim: Timer; w: var Writer) =
  w.write_tag(GBA_SEC_TIMER)
  for i in 0 .. 3:
    w.write_u16(cast[uint16](tim.tmcnt[i]))
    w.write_u16(tim.tmd[i])
    w.write_u16(tim.tm[i])
    w.write_u64(uint64(tim.cycle_enabled[i]))

proc load_timer_state(tim: Timer; r: var Reader) =
  r.expect_tag(GBA_SEC_TIMER)
  for i in 0 .. 3:
    tim.tmcnt[i] = cast[TMCNT](r.read_u16())
    tim.tmd[i] = r.read_u16()
    tim.tm[i] = r.read_u16()
    tim.tm_pre[i] = tim.tm[i]
    tim.cycle_enabled[i] = CycleCount(r.read_u64())

proc save_serial_state(serial: Serial; w: var Writer) =
  w.write_tag(GBA_SEC_SERIAL)
  w.write_u16(serial.siocnt)
  w.write_u16(serial.rcnt)
  w.write_u16(serial.siodata8)
  w.write_u32(serial.siodata32)
  w.write_u16(serial.siomulti2)
  w.write_u16(serial.siomulti3)
  w.write_u16(serial.joycnt)
  w.write_u32(serial.joy_recv)
  w.write_u32(serial.joy_trans)
  w.write_u16(serial.joystat)

proc load_serial_state(serial: Serial; r: var Reader) =
  r.expect_tag(GBA_SEC_SERIAL)
  serial.siocnt    = r.read_u16()
  serial.rcnt      = r.read_u16()
  serial.siodata8  = r.read_u16()
  serial.siodata32 = r.read_u32()
  serial.siomulti2 = r.read_u16()
  serial.siomulti3 = r.read_u16()
  serial.joycnt    = r.read_u16()
  serial.joy_recv  = r.read_u32()
  serial.joy_trans = r.read_u32()
  serial.joystat   = r.read_u16()

proc save_dma_state(dma: DMA; w: var Writer) =
  w.write_tag(GBA_SEC_DMA)
  for i in 0 .. 3:
    w.write_u32(dma.dmasad[i])
    w.write_u32(dma.dmadad[i])
    w.write_u32(dma.src[i])
    w.write_u32(dma.dst[i])
    w.write_u16(dma.dmacnt_l[i])
    w.write_u16(cast[uint16](dma.dmacnt_h[i]))
    w.write_u32(dma.latch[i])
    w.write_u16(dma.count[i])  # v5
  # rev 11: FIFO_HANDBACK_CHAIN, a word read in a burst's hand-back cycle and
  # held for the FIFO's next refill (0 or 2 between instructions). The first
  # byte's spare high nibble (fifo_chain is 0..3) carries IMM_NEEDS_EDGE's
  # DMA.imm_blocked, one bit per channel; rev-11 builds without it wrote 0.
  w.write_u8(dma.fifo_chain[0] or (dma.imm_blocked shl 4))
  # The second byte's spare high nibble: bit 4 Bus.dma_bus_left (the last
  # top-level burst ran under a HALT, so the next one before the wake keeps
  # its bus value), bit 5 Bus.dma_first_rom. Older builds wrote 0 (both clear).
  let bus = dma.gba.bus
  w.write_u8(dma.fifo_chain[1] or (if bus.dma_bus_left: 0x10'u8 else: 0'u8) or
             (if bus.dma_first_rom: 0x20'u8 else: 0'u8))

proc load_dma_state(dma: DMA; r: var Reader; rev: uint32) =
  r.expect_tag(GBA_SEC_DMA)
  for i in 0 .. 3:
    dma.dmasad[i] = r.read_u32()
    dma.dmadad[i] = r.read_u32()
    dma.src[i] = r.read_u32()
    dma.dst[i] = r.read_u32()
    dma.dmacnt_l[i] = r.read_u16()
    dma.dmacnt_h[i] = cast[DMACNT](r.read_u16())
    dma.latch[i] = r.read_u32()
    # Pre-v5 states have no latched count; the user register is what those
    # builds ran on.
    dma.count[i] = if rev >= 5: r.read_u16() else: dma.dmacnt_l[i]
  # Rev <= 10 builds took no read in a hand-back cycle: nothing held
  for f in 0 .. 1: dma.fifo_chain[f] = if rev >= 11: r.read_u8() else: 0'u8
  # IMM_NEEDS_EDGE: the channels switched to immediate without an enable
  # edge, in the spare high nibble (none before it was kept there)
  dma.imm_blocked = dma.fifo_chain[0] shr 4
  dma.fifo_chain[0] = dma.fifo_chain[0] and 0x0F'u8
  dma.gba.bus.dma_bus_left = (dma.fifo_chain[1] and 0x10'u8) != 0
  dma.gba.bus.dma_first_rom = (dma.fifo_chain[1] and 0x20'u8) != 0
  dma.fifo_chain[1] = dma.fifo_chain[1] and 0x0F'u8
  # Arbitration state is idle at frame boundaries; not serialized
  dma.pending = 0
  dma.current_priority = 4
  # Every burst has let go of the bus by an instruction boundary
  for i in 0 .. 3: dma.busy_until[i] = 0
  for f in 0 .. 1:
    for i in 0 .. 3: dma.fifo_word_at[f][i] = 0

# ---- GPIO + RTC ----

proc save_gpio_state(gpio: GPIO; w: var Writer) =
  w.write_tag(GBA_SEC_GPIO)
  w.write_u8(gpio.data)
  w.write_u8(gpio.direction)
  w.write_bool(gpio.allow_reads)
  let rtc = gpio.rtc
  w.write_bool(rtc.sck)
  w.write_bool(rtc.sio)
  w.write_bool(rtc.cs)
  w.write_u8(uint8(ord(rtc.state)))
  w.write_i32(int32(rtc.reg))
  w.write_i32(int32(rtc.buffer.size))
  w.write_u64(rtc.buffer.value)
  w.write_u8(rtc.status)
  w.write_bool(rtc.deterministic)
  w.write_u64(cast[uint64](rtc.epoch))
  w.write_u64(cast[uint64](rtc.bias))  # negative when a game sets an earlier clock
  w.write_bool(rtc.bias_set)
  w.write_u8(uint8(rtc.wday_bias))
  w.write_bool(rtc.bias_host)

const RTC_MAX_SECONDS = 1'i64 shl 40
  ## A bound for the RTC's epoch and bias (seconds, ~35,000 years), far from
  ## where their sum overflows

proc load_gpio_state(gpio: GPIO; r: var Reader; rev: uint32) =
  r.expect_tag(GBA_SEC_GPIO)
  gpio.data = r.read_u8()
  gpio.direction = r.read_u8()
  gpio.allow_reads = r.read_bool()
  let rtc = gpio.rtc
  rtc.sck = r.read_bool()
  rtc.sio = r.read_bool()
  rtc.cs  = r.read_bool()
  let st = r.read_u8()
  if int(st) > int(high(RtcState)):
    raise newException(StateError, "invalid RTC state in save state")
  rtc.state = RtcState(st)
  rtc.reg = int(r.read_i32())
  rtc.buffer.size = int(r.read_i32())
  rtc.buffer.value = r.read_u64()
  # The bit count is a shift amount (rtc_rising, rtc_falling): legal only
  # inside the transfer the state is in
  let bits = rtc.buffer.size
  check_range(bits, 0, 64, "rtc.buffer.size")
  case rtc.state
  of rtcCommand: check_range(bits, 0, 7, "rtc.buffer.size")
  of rtcReading: check_range(bits, 1, 64, "rtc.buffer.size")
  of rtcWriting:
    if rtc.reg == 1: check_range(bits, 0, 16, "rtc.buffer.size")
    elif rtc_register_bytes(rtc.reg) > 0:
      check_range(bits, 0, rtc_register_bytes(rtc.reg) * 8 - 1, "rtc.buffer.size")
  else: discard
  if rev >= 7:
    rtc.status = r.read_u8() and S3511_STATUS_RW_BITS
  else:
    # rev <= 6 kept two flags and reported bit 1 set on every read
    let irq = r.read_bool()
    let m24 = r.read_bool()
    rtc.status = 0x02'u8 or (if irq: 0x08'u8 else: 0'u8) or
                 (if m24: S3511_STATUS_24H else: 0'u8)
  rtc.irq = (rtc.status and 0x08'u8) != 0
  if rev >= 3:
    rtc.deterministic = r.read_bool()
    rtc.epoch = cast[int64](r.read_u64())
    if rtc.epoch < -RTC_MAX_SECONDS or rtc.epoch > RTC_MAX_SECONDS:
      raise state_error("save state field 'rtc.epoch' is out of range")
  else:
    # rev <= 2 had no deterministic RTC mode; epoch is ignored while off.
    rtc.deterministic = false
    rtc.epoch = 0
  if rev >= 7:
    rtc.bias = cast[int64](r.read_u64())
    rtc.bias_set = r.read_bool()
    let wd = r.read_u8()
    check_range(int(wd), 0, 6, "rtc.wday_bias")
    rtc.wday_bias = int(wd)
    rtc.bias_host = r.read_bool()
    # Seconds; added to the source clock and handed to std/times
    if rtc.bias < -RTC_MAX_SECONDS or rtc.bias > RTC_MAX_SECONDS:
      raise state_error("save state field 'rtc.bias' is out of range")
  else:
    # rev <= 6 ignored clock writes and read no battery trailer: the clock
    # was always the source clock in the host zone (UTC when deterministic)
    rtc.bias = 0
    rtc.bias_set = false
    rtc.wday_bias = 0
    rtc.bias_host = false

# ---- PPU ----

proc save_ppu_state(ppu: PPU; w: var Writer) =
  w.write_tag(GBA_SEC_PPU)
  w.write_u16(cast[uint16](ppu.dispcnt))
  w.write_u16(cast[uint16](ppu.dispstat))
  w.write_u16(ppu.vcount)
  for i in 0 .. 3:
    w.write_u16(cast[uint16](ppu.bgcnt[i]))
    w.write_u16(cast[uint16](ppu.bghofs[i]))
    w.write_u16(cast[uint16](ppu.bgvofs[i]))
  for bg in 0 .. 1:
    for i in 0 .. 3: w.write_u16(cast[uint16](ppu.bgaff[bg][i]))
    for i in 0 .. 1:
      w.write_u32(cast[uint32](ppu.bgref[bg][i]))
      w.write_i32(ppu.bgref_int[bg][i])
      w.write_i32(ppu.mosaic_bgref_int[bg][i])
  w.write_u16(cast[uint16](ppu.win0h))
  w.write_u16(cast[uint16](ppu.win1h))
  w.write_u16(cast[uint16](ppu.win0v))
  w.write_u16(cast[uint16](ppu.win1v))
  w.write_u16(cast[uint16](ppu.winin))
  w.write_u16(cast[uint16](ppu.winout))
  w.write_u16(cast[uint16](ppu.mosaic))
  w.write_u16(cast[uint16](ppu.bldcnt))
  w.write_u16(cast[uint16](ppu.bldalpha))
  w.write_u16(cast[uint16](ppu.bldy))
  w.write_bytes(ppu.pram)
  w.write_bytes(ppu.vram)
  w.write_bytes(ppu.oam)
  w.write_seq_u16(ppu.framebuffer)
  w.write_u16(ppu.bg_enable_hist or (uint16(ppu.fb_hold) shl 12))
  w.write_bool(ppu.win0_inside)
  w.write_bool(ppu.win1_inside)
  w.write_bytes(ppu.oam_view)
  w.write_bool(ppu.oam_view_stale)

proc load_ppu_state(ppu: PPU; r: var Reader; rev: uint32) =
  r.expect_tag(GBA_SEC_PPU)
  ppu.dispcnt  = cast[DISPCNT](r.read_u16())
  ppu.dispstat = cast[DISPSTAT](r.read_u16())
  ppu.vcount   = r.read_u16()
  for i in 0 .. 3:
    ppu.bgcnt[i]  = cast[BGCNT](r.read_u16())
    ppu.bghofs[i] = cast[BGOFS](r.read_u16())
    ppu.bgvofs[i] = cast[BGOFS](r.read_u16())
  for bg in 0 .. 1:
    for i in 0 .. 3: ppu.bgaff[bg][i] = cast[BGAFF](r.read_u16())
    for i in 0 .. 1:
      ppu.bgref[bg][i] = cast[BGREF](r.read_u32())
      ppu.bgref_int[bg][i] = r.read_i32()
      ppu.mosaic_bgref_int[bg][i] = r.read_i32()
      # A 28-bit reference point plus at most 160 lines of a 16-bit step;
      # wilder, the per-line add overflows an int32
      check_range(int(ppu.bgref_int[bg][i]), -(1 shl 28), 1 shl 28, "ppu.bgref_int")
      check_range(int(ppu.mosaic_bgref_int[bg][i]), -(1 shl 28), 1 shl 28,
                  "ppu.mosaic_bgref_int")
  ppu.win0h  = cast[WINH](r.read_u16())
  ppu.win1h  = cast[WINH](r.read_u16())
  ppu.win0v  = cast[WINV](r.read_u16())
  ppu.win1v  = cast[WINV](r.read_u16())
  ppu.winin  = cast[WININ](r.read_u16())
  ppu.winout = cast[WINOUT](r.read_u16())
  ppu.mosaic = cast[MOSAIC](r.read_u16())
  ppu.bldcnt = cast[BLDCNT](r.read_u16())
  ppu.bldalpha = cast[BLDALPHA](r.read_u16())
  ppu.bldy   = cast[BLDY](r.read_u16())
  r.read_bytes(ppu.pram)
  r.read_bytes(ppu.vram)
  r.read_bytes(ppu.oam)
  r.read_seq_u16_into(ppu.framebuffer)
  if rev >= 6:
    let hist = r.read_u16()
    ppu.bg_enable_hist = hist and 0xFFF
    ppu.fb_hold = uint8((hist shr 12) and 3)
    ppu.win0_inside = r.read_bool()
    ppu.win1_inside = r.read_bool()
    r.read_bytes(ppu.oam_view)
    ppu.oam_view_stale = r.read_bool()
  else:
    # rev <= 5 had no line-start latches: every enabled BG as settled, the
    # windows as the comparators they were, OAM as current
    let bits = (uint16(ppu.dispcnt) shr 8) and 0xF
    ppu.bg_enable_hist = bits or (bits shl 4) or (bits shl 8)
    ppu.fb_hold = 0
    let vc = ppu.vcount
    proc inside(y1, y2: uint16): bool =
      if y1 <= y2: vc >= y1 and vc < y2 else: vc >= y1 or vc < y2
    ppu.win0_inside = inside(uint16(ppu.win0v.y1), uint16(ppu.win0v.y2))
    ppu.win1_inside = inside(uint16(ppu.win1v.y1), uint16(ppu.win1v.y2))
    copyMem(addr ppu.oam_view[0], addr ppu.oam[0], 0x400)
    ppu.oam_view_stale = false
  ppu.frame_start_latches = 0xFFFFFFFF'u32  # never a real value: re-render
  ppu.line_start_bg_bits = (uint16(ppu.dispcnt) shr 8) and 0xF
  ppu.bg_enable_cycle = [-1'i32, -1, -1, -1]
  # The line's start cycle is not in the payload: the pending line event
  # (the scheduler section is already loaded) dates it
  ppu.line_start_cycle = low(int32)
  for ev in ppu.gba.scheduler.events:
    case ev.kind
    of etPPUStartLine:   ppu.line_start_cycle = int64(ev.cycles)
    of etPPUStartHBlank: ppu.line_start_cycle = int64(ev.cycles) - 960
    of etPPUEndHBlank:   ppu.line_start_cycle = int64(ev.cycles) - 1232
    else: discard
  # Force a full re-render so render-skip cannot show stale pre-load pixels
  ppu.frame = 0
  ppu.render_dirty = true
  ppu.skip_render = false
  ppu.frame_static = false
  # The per-line OBJ candidate list is derived scratch, not in the payload
  ppu.obj_list_dirty = true
  # So are the renderer contention maps and the pages they route
  ppu.cont_bg_key = 0xFFFFFFFF'u32
  ppu.cont_pram_key = 0xFFFFFFFF'u32
  ppu.cont_obj_key = -1
  ppu.cont_regs_stale = true
  ppu.contend_mask_update()
  ppu.obj_list_rebuilds = 0

# ---- APU ----

proc save_channel_base(ch: SoundChannel; w: var Writer) =
  w.write_bool(ch.enabled)
  w.write_bool(ch.dac_enabled)
  w.write_i32(int32(ch.length_counter))
  w.write_bool(ch.length_enable)

proc load_channel_base(ch: SoundChannel; r: var Reader) =
  ch.enabled = r.read_bool()
  ch.dac_enabled = r.read_bool()
  ch.length_counter = int(r.read_i32())
  ch.length_enable = r.read_bool()

proc save_channel_env(ch: VolumeEnvelopeChannel; w: var Writer) =
  save_channel_base(ch, w)
  w.write_u8(ch.starting_volume)
  w.write_bool(ch.envelope_add_mode)
  w.write_u8(ch.period)
  w.write_u8(ch.volume_envelope_timer)
  w.write_u8(ch.current_volume)
  w.write_bool(ch.vol_env_is_updating)

proc load_channel_env(ch: VolumeEnvelopeChannel; r: var Reader) =
  load_channel_base(ch, r)
  ch.starting_volume = r.read_u8()
  ch.envelope_add_mode = r.read_bool()
  ch.period = r.read_u8()
  ch.volume_envelope_timer = r.read_u8()
  ch.current_volume = r.read_u8()
  ch.vol_env_is_updating = r.read_bool()

proc save_apu_state(apu: APU; w: var Writer) =
  w.write_tag(GBA_SEC_APU)
  w.write_u16(cast[uint16](apu.soundcnt_l))
  w.write_u16(cast[uint16](apu.soundcnt_h))
  w.write_bool(apu.sound_enabled)
  w.write_u16(cast[uint16](apu.soundbias))
  w.write_u8(uint8(apu.frame_sequencer_stage))
  w.write_bool(apu.first_half_of_length_period)
  block:
    let ch = apu.channel1
    save_channel_env(ch, w)
    w.write_i32(int32(ch.wave_duty_position))
    # Revs 9 and earlier carried the shift-0 check (s0_slow, s0_anchor, the
    # arming, a pending stop) in spare bits of these three fields; rev 10
    # writes them clear and carries the check in the PSG section. A stop
    # already due is applied first: every reader would.
    ch1_settle(ch, apu.gba)
    w.write_u8(ch.sweep_period)
    w.write_bool(ch.negate)
    w.write_u8(ch.shift)
    w.write_u8(ch.sweep_timer and 0x0F)
    w.write_u16(ch.frequency_shadow and 0x7FF'u16)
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
    w.write_bytes(ch.wave_ram.toOpenArray(PSG_WAVE_BANK, 2 * PSG_WAVE_BANK - 1))
    w.write_u8(ch.wave_ram_position)
    w.write_u8(ch.wave_ram_sample_buffer)
    w.write_bool(ch.wave_ram_dimension)
    w.write_u8(ch.wave_ram_bank)
    w.write_u8(ch.length_load)
    w.write_u8(ch.volume_code)
    w.write_bool(ch.volume_force)
    w.write_u16(ch.frequency)
  block:
    let ch = apu.channel4
    save_channel_env(ch, w)
    w.write_u16(ch.lfsr)
    w.write_u8(ch.length_load)
    w.write_u8(ch.clock_shift)
    w.write_u8(ch.width_mode)
    w.write_u8(ch.divisor_code)
  block:
    let dc = apu.dma_channels
    for f in 0 .. 1:
      for i in 0 .. 31: w.write_i8(dc.fifos[f][i])
      w.write_i32(int32(dc.positions[f]))
      w.write_i32(int32(dc.sizes[f]))
      w.write_i16(dc.latches[f])

proc load_apu_state(apu: APU; r: var Reader) =
  r.expect_tag(GBA_SEC_APU)
  apu.soundcnt_l = cast[SOUNDCNT_L](r.read_u16())
  apu.soundcnt_h = cast[SOUNDCNT_H](r.read_u16())
  apu.sound_enabled = r.read_bool()
  apu.soundbias = cast[SOUNDBIAS](r.read_u16())
  apu.frame_sequencer_stage = int(r.read_u8())
  apu.first_half_of_length_period = r.read_bool()
  block:
    let ch = apu.channel1
    load_channel_env(ch, r)
    ch.wave_duty_position = int(r.read_i32())
    # Rev <= 9: spare bits carry the shift-0 check (see save_apu_state);
    # rev 10 writes them clear and load_psg_state sets the real fields.
    let period = r.read_u8()
    ch.sweep_period = period and 0x7F
    ch.s0_slow = (period and 0x80) != 0
    ch.negate = r.read_bool()
    ch.shift = r.read_u8()
    let timer = r.read_u8()
    ch.sweep_timer = timer and 0x0F
    ch.s0_anchor = timer shr 4
    ch.s0_after_shift = 0
    let shadow = r.read_u16()
    ch.frequency_shadow = shadow and 0x7FF'u16
    let kill_in = (shadow shr 11) and 0xF'u16
    ch.kill_at = if kill_in == 0: GBA_NO_STEP
                 else: apu.gba.scheduler.cycles + CycleCount(kill_in)
    ch.sweep_armed = (shadow and 0x8000'u16) != 0
    ch.sweep_enabled = r.read_bool()
    ch.negate_used = r.read_bool()
    ch.duty = r.read_u8()
    ch.length_load = r.read_u8()
    ch.frequency = r.read_u16()
    # A shift amount (ch1_sweep_calc), PSG_DUTY's index, and the period
    # (0x800 - f), which a 0x800 makes 0: a divisor in psg_steps_due
    check_range(int(ch.shift), 0, 7, "channel1.shift")
    check_range(int(ch.duty), 0, 3, "channel1.duty")
    check_range(int(ch.frequency), 0, 0x7FF, "channel1.frequency")
  block:
    let ch = apu.channel2
    load_channel_env(ch, r)
    ch.wave_duty_position = int(r.read_i32())
    ch.duty = r.read_u8()
    ch.length_load = r.read_u8()
    ch.frequency = r.read_u16()
    check_range(int(ch.duty), 0, 3, "channel2.duty")
    check_range(int(ch.frequency), 0, 0x7FF, "channel2.frequency")
  block:
    let ch = apu.channel3
    load_channel_base(ch, r)
    r.read_bytes(ch.wave_ram.toOpenArray(0, PSG_WAVE_BANK - 1))
    r.read_bytes(ch.wave_ram.toOpenArray(PSG_WAVE_BANK, 2 * PSG_WAVE_BANK - 1))
    ch.wave_ram_position = r.read_u8()
    ch.wave_ram_sample_buffer = r.read_u8()
    ch.wave_ram_dimension = r.read_bool()
    ch.wave_ram_bank = r.read_u8()
    ch.length_load = r.read_u8()
    ch.volume_code = r.read_u8()
    ch.volume_force = r.read_bool()
    ch.frequency = r.read_u16()
    # The bank picks a half of wave_ram (the guest's 0x90-0x9F accesses)
    check_range(int(ch.wave_ram_bank), 0, 1, "channel3.wave_ram_bank")
    check_range(int(ch.frequency), 0, 0x7FF, "channel3.frequency")
  block:
    let ch = apu.channel4
    load_channel_env(ch, r)
    ch.lfsr = r.read_u16()
    ch.length_load = r.read_u8()
    ch.clock_shift = r.read_u8()
    ch.width_mode = r.read_u8()
    ch.divisor_code = r.read_u8()
    # A shift amount into the period (ch4_timer, which the load itself calls)
    check_range(int(ch.clock_shift), 0, 15, "channel4.clock_shift")
  block:
    let dc = apu.dma_channels
    for f in 0 .. 1:
      for i in 0 .. 31: dc.fifos[f][i] = r.read_i8()
      dc.positions[f] = int(r.read_i32())
      dc.sizes[f] = int(r.read_i32())
      # Both index `fifos` (dma_channels.nim) unmasked
      check_range(dc.positions[f], 0, 31, "fifo.position")
      check_range(dc.sizes[f], 0, 32, "fifo.size")
      dc.latches[f] = r.read_i16()
  # Drop the half-filled sample buffer and the pre-load audio queue backlog
  apu.buffer_pos = 0
  when not defined(test_harness) and not defined(emscripten):
    if apu.owns_audio:
      audio_clear()

# ---- Backup storage ----

proc storage_kind_tag(st: Storage): uint8 =
  if st of EEPROM: 2'u8
  elif st of Flash: 1'u8
  elif st of NoBackup: 3'u8
  elif st of PendingStorage: 4'u8   # chip not chosen yet (storage/pending.nim)
  else: 0'u8

proc save_storage_state(st: Storage; w: var Writer) =
  w.write_tag(GBA_SEC_STORAGE)
  w.write_u8(storage_kind_tag(st))
  w.write_seq_u8(st.memory)
  if st of Flash:
    let fl = Flash(st)
    w.write_u8(uint8(ord(fl.flash_type)))
    w.write_u8(cast[uint8](fl.state))
    w.write_u8(fl.bank)
  elif st of EEPROM:
    let ep = EEPROM(st)
    w.write_u8(if ep.eeprom_size.isNone: 0'u8
               elif ep.eeprom_size.get == eeprom4k: 1'u8
               else: 2'u8)
    w.write_u16(cast[uint16](ep.state))
    w.write_i32(int32(ep.buffer.size))
    w.write_u64(ep.buffer.value)
    w.write_u32(ep.address)
    w.write_i32(int32(ep.ignored_reads))
    w.write_i32(int32(ep.read_bits))
    w.write_i32(int32(ep.wrote_bits))
  elif st of PendingStorage:
    w.write_i32(int32(PendingStorage(st).sram_reads))

proc load_storage_state(gba: GBA; r: var Reader) =
  r.expect_tag(GBA_SEC_STORAGE)
  let kind = r.read_u8()
  if kind != storage_kind_tag(gba.storage):
    # A cart whose chip its first save access chooses (storage/pending.nim):
    # the state may come from before that access and this session from
    # after, or the other way round. Any of the cart's candidates, or the
    # undecided chip, is the same cart.
    let c = gba.storage.candidates
    let t = case kind
      of 4'u8: stNone
      of 2'u8: stEEPROM
      of 1'u8: flash_candidate(c)
      of 0'u8: stSRAM
      else: stEEPROM   # refused below: c holds no such chip
    let fits = c.card > 1 and (kind == 4'u8 or (kind <= 2'u8 and t in c))
    if not fits:
      raise newException(StateError, "save state backup type mismatch")
    discard gba.settle_storage(t)
  let st = gba.storage
  # Into the live buffer (a failed load rolls back from its backup), not a
  # fresh seq: a restore runs every frame under run-ahead.
  let n = r.read_seq_u8_len()
  if st of EEPROM:
    # EEPROM buffers are sized lazily, so the file chooses the length. The
    # write path indexes an UncheckedArray over `memory`, so an undersized
    # buffer is a heap write primitive: only the two legal sizes pass.
    check_one_of(n, [0x200, 0x2000], "eeprom.memory.len")
  elif n != st.memory.len:
    raise state_error("save state backup size mismatch")
  # Mark the .sav dirty only if the RAM differs: run-ahead restores every
  # frame, and each dirty flush rewrites (and natively fsyncs) the file.
  let changed = n != st.memory.len or
    (n > 0 and not equalMem(addr st.memory[0], unsafeAddr r.buf[r.pos], n))
  st.memory.setLen(n)
  r.read_bytes(st.memory)
  if st of Flash:
    let fl = Flash(st)
    let ft = r.read_u8()
    if int(ft) > ord(stFLASH1M):
      raise state_error("invalid flash type in save state")
    # The type decides whether SET_BANK works, so it has to describe the
    # part whose memory length was checked above
    if storage_bytes(StorageType(ft)) != n:
      raise state_error("save state flash type does not fit its memory")
    fl.flash_type = StorageType(ft)
    let fst = r.read_u8()
    check_no_undefined_bits(uint32(fst), FlashStateFlag.high.int + 1, "flash.state")
    fl.state = cast[set[FlashStateFlag]](fst)
    fl.bank = r.read_u8()
    # memory[0x10000 * bank + a], unmasked
    check_range(int(fl.bank), 0, n div 0x10000 - 1, "flash.bank")
    if fsSetBank in fl.state and fl.flash_type != stFLASH1M:
      raise state_error("save state sets a bank on a one-bank flash")
  elif st of EEPROM:
    let ep = EEPROM(st)
    let sz = r.read_u8()
    # The size decides the address width, so it has to fit the buffer: a
    # 64 Kbit address over a 512-byte buffer writes past it. Undetected, the
    # buffer is still the largest one (new_eeprom).
    check_range(int(sz), 0, 2, "eeprom.size")
    check_one_of(n, [(if sz == 1'u8: 0x200 else: 0x2000)], "eeprom.memory.len")
    ep.eeprom_size = case sz
      of 0'u8: none(EepromSize)
      of 1'u8: some(eeprom4k)
      else:    some(eeprom64k)
    let est = r.read_u16()
    check_no_undefined_bits(uint32(est), EepromStateFlag.high.int + 1, "eeprom.state")
    ep.state = cast[set[EepromStateFlag]](est)
    ep.buffer.size = int(r.read_i32())
    check_range(ep.buffer.size, 0, 64, "eeprom.buffer.size")  # bits into a u64
    ep.buffer.value = r.read_u64()
    ep.address = r.read_u32()
    # The address reaches the UncheckedArray write before the next 10-bit mask
    check_range(int(ep.address), 0, 0x3FF, "eeprom.address")
    ep.ignored_reads = int(r.read_i32())
    ep.read_bits = int(r.read_i32())
    ep.wrote_bits = int(r.read_i32())
    # address * 8 + wrote_bits div 8 indexes `memory` directly, and the
    # counters stop only by reaching exactly 64 (which resets them), so 64
    # itself would run on past the block
    check_range(ep.ignored_reads, 0, 4, "eeprom.ignored_reads")
    check_range(ep.read_bits, 0, 63, "eeprom.read_bits")
    check_range(ep.wrote_bits, 0, 63, "eeprom.wrote_bits")
    # A 10-bit address can exceed a 4 Kbit part
    if int(ep.address) * 8 + 8 > ep.memory.len:
      raise state_error("eeprom address " & $ep.address & " is past the end of a " &
                        $ep.memory.len & "-byte EEPROM")
    # busy_until is not in the format: treat in-flight programming as settled
    ep.busy_until = 0
  elif st of PendingStorage:
    let p = PendingStorage(st)
    p.sram_reads = int(r.read_i32())
    check_range(p.sram_reads, -1, SRAM_LOAD_READS, "pending.sram_reads")
  if changed: st.dirty = true  # persist to the .sav on the next flush

# ---- In-flight machine state (rev 9) ----
#
# What a frame boundary can leave in motion and revs <= 8 did not carry (a
# load dropped it or kept the pre-load machine's value; tests/state_soak_test
# pins each):
#   - CPU: the interrupt line as the last check left it and when it rose
#     (IRQ_LAST_WAITS), the refill flag, an HLE CpuSet's preempted state;
#   - bus: the page the CPU fetches from (the prefetch logic reads it, not
#     just the fetch cache) and that page's cached costs, the sync bits (an
#     immediate DMA armed, a PPU-timed DMA's window open, an interrupt's
#     window open), the DMA stamps the access window, open bus and the
#     prefetch hand-off read, and IRQ_LAST_WAITS' record of the last access;
#   - the interrupt synchroniser (a timer raise in flight, the span the last
#     burst stalled it, the IRQ_GATE_DELAY gate);
#   - timers: the count a cold enable found, the reload a write replaced;
#   - DMA: the video-capture frame latch, the immediate channels' request
#     cycles;
#   - MMIO: the internal memory control register (EWRAM wait states) and
#     POSTFLG, both registers a game writes;
#   - APU: the delay each PSG channel's pending step was armed with;
#   - PPU: frames finished that step_frame has not returned yet (a DMA
#     backlog can run one CPU step through several; step_frame then returns
#     at once until they are spent).
# One section at the end keeps every older section's layout as it was.

proc write_stamp(w: var Writer; c: CycleCount) {.inline.} = w.write_u64(uint64(c))

proc read_stamp(r: var Reader; now: CycleCount; field: string): CycleCount =
  ## A cycle stamp, at most MAX_EVENT_HORIZON past the scheduler's clock (the
  ## same bound its events get): every one is compared with, or subtracted
  ## from, the clock.
  let v = r.read_u64()
  if v > uint64(now) + uint64(MAX_EVENT_HORIZON) or v > uint64(high(CycleCount)):
    raise state_error("save state field '" & field & "' is an implausible cycle")
  CycleCount(v)

proc save_inflight_state(gba: GBA; w: var Writer) =
  w.write_tag(GBA_SEC_INFLIGHT)
  let cpu = gba.cpu
  w.write_bool(cpu.irq_line)
  w.write_stamp(cpu.irq_line_at)
  w.write_bool(cpu.refill_pending)
  w.write_u32(cpu.copy_cont_pc)
  for i in 0 .. 2: w.write_u32(cpu.copy_cont_regs[i])
  let bus = gba.bus
  w.write_u32(bus.fetch_page)
  w.write_bool(bus.fetch_key == bus.fetch_page)
  w.write_u8(uint8(bus.fetch_c16))
  w.write_u8(uint8(bus.fetch_c32))
  # SB_SWAP is derived from memory control (update_waitcnt, after the load)
  w.write_u8(bus.sync_bits and not SB_SWAP)
  w.write_bool(bus.window_closing)
  w.write_stamp(bus.dma_end_at)
  w.write_i32(int32(bus.dma_held))
  w.write_stamp(bus.dma_request_at)
  w.write_bool(bus.dma_has_run)
  w.write_u32(bus.dma_open_bus)
  w.write_u32(bus.iwram_latch)
  w.write_bool(bus.dma_deferred)
  w.write_stamp(bus.dma_deferred_from)
  w.write_stamp(bus.access_end)
  w.write_stamp(bus.access_start)
  w.write_bool(bus.access_rom)
  w.write_bool(bus.access_write)
  w.write_stamp(bus.idle_until)
  w.write_stamp(bus.imm_at)
  w.write_bool(bus.imm_pre)
  w.write_bool(bus.imm_post)
  w.write_stamp(bus.lw_end)
  w.write_i32(int32(bus.lw_waits))
  let intr = gba.interrupts
  w.write_stamp(intr.gate_open_at)
  w.write_u16(intr.pipe_raised)
  w.write_u16(intr.pipe_new)
  w.write_u16(intr.pipe_bits)
  w.write_bool(intr.pipe_sampled)
  w.write_stamp(intr.pipe_at)
  w.write_stamp(intr.pipe_due)
  w.write_stamp(intr.stall_from)
  w.write_stamp(intr.stall_to)
  w.write_bool(intr.stall_pushed)
  let tim = gba.timer
  for i in 0 .. 3:
    w.write_u16(tim.tm_pre[i])
    w.write_u16(tim.tmd_prev[i])
    w.write_stamp(tim.tmd_write_cycle[i])
  w.write_bool(gba.dma.video_active)
  for i in 0 .. 3: w.write_stamp(gba.dma.imm_due[i])
  w.write_u32(gba.mmio.memctrl)
  w.write_u8(gba.mmio.postflg)
  w.write_u32(gba.apu.channel1.arm_delay)
  w.write_u32(gba.apu.channel2.arm_delay)
  w.write_u32(gba.apu.channel3.arm_delay)
  w.write_u32(gba.apu.channel4.arm_delay)
  w.write_u32(uint32(gba.ppu.frame))
  # rev 12, last: the synchroniser's second raise in flight
  w.write_u16(intr.pipe2_raised)
  w.write_u16(intr.pipe2_new)
  w.write_stamp(intr.pipe2_at)

proc load_inflight_state(gba: GBA; r: var Reader; rev: uint32) =
  ## Rev >= 9. Read after every other section (the scheduler's clock bounds
  ## the stamps); gba_apply_state finishes the fetch page once the wait tables
  ## are rebuilt.
  r.expect_tag(GBA_SEC_INFLIGHT)
  let now = gba.scheduler.cycles
  let cpu = gba.cpu
  cpu.irq_line = r.read_bool()
  cpu.irq_line_at = r.read_stamp(now, "cpu.irq_line_at")
  cpu.refill_pending = r.read_bool()
  cpu.copy_cont_pc = r.read_u32()
  for i in 0 .. 2: cpu.copy_cont_regs[i] = r.read_u32()
  let bus = gba.bus
  let page = r.read_u32()
  # Only install_fetch_cache sets it, and only to a cacheable page
  if page != 0xFFFFFFFF'u32 and page notin [2'u32, 3, 8, 9, 0xA, 0xB, 0xC]:
    raise state_error("save state field 'bus.fetch_page' has an impossible value (" &
                      $page & ")")
  bus.fetch_page = page
  # The fast path is keyed on the page unless a window sent fetches to the
  # miss path (and a key that was dropped reinstalls, recosting the page)
  bus.fetch_key = if r.read_bool(): page else: 0xFFFFFFFF'u32
  bus.fetch_c16 = int(r.read_u8())
  bus.fetch_c32 = int(r.read_u8())
  let sb = r.read_u8()
  check_no_undefined_bits(uint32(sb), 6, "bus.sync_bits")
  bus.sync_bits = sb
  bus.window_closing = r.read_bool()
  bus.dma_end_at = r.read_stamp(now, "bus.dma_end_at")
  bus.dma_held = int(r.read_i32())
  check_range(bus.dma_held, 0, 1 shl 26, "bus.dma_held")
  bus.dma_request_at = r.read_stamp(now, "bus.dma_request_at")
  bus.dma_has_run = r.read_bool()
  bus.dma_open_bus = r.read_u32()
  bus.iwram_latch = r.read_u32()
  bus.dma_deferred = r.read_bool()
  bus.dma_deferred_from = r.read_stamp(now, "bus.dma_deferred_from")
  bus.access_end = r.read_stamp(now, "bus.access_end")
  bus.access_start = r.read_stamp(now, "bus.access_start")
  bus.access_rom = r.read_bool()
  bus.access_write = r.read_bool()
  bus.idle_until = r.read_stamp(now, "bus.idle_until")
  bus.imm_at = r.read_stamp(now, "bus.imm_at")
  bus.imm_pre = r.read_bool()
  bus.imm_post = r.read_bool()
  bus.lw_end = r.read_stamp(now, "bus.lw_end")
  bus.lw_waits = int(r.read_i32())
  check_range(bus.lw_waits, 0, 1023, "bus.lw_waits")
  let intr = gba.interrupts
  intr.gate_open_at = r.read_stamp(now, "intr.gate_open_at")
  intr.pipe_raised = r.read_u16()
  intr.pipe_new = r.read_u16()
  intr.pipe_bits = r.read_u16()
  for (v, name) in [(intr.pipe_raised, "intr.pipe_raised"),
                    (intr.pipe_new, "intr.pipe_new"),
                    (intr.pipe_bits, "intr.pipe_bits")]:
    check_no_undefined_bits(uint32(v), 14, name)
  intr.pipe_sampled = r.read_bool()
  intr.pipe_at = r.read_stamp(now, "intr.pipe_at")
  intr.pipe_due = r.read_stamp(now, "intr.pipe_due")
  intr.stall_from = r.read_stamp(now, "intr.stall_from")
  intr.stall_to = r.read_stamp(now, "intr.stall_to")
  intr.stall_pushed = r.read_bool()
  let tim = gba.timer
  for i in 0 .. 3:
    tim.tm_pre[i] = r.read_u16()
    tim.tmd_prev[i] = r.read_u16()
    tim.tmd_write_cycle[i] = r.read_stamp(now, "timer.tmd_write_cycle")
  gba.dma.video_active = r.read_bool()
  for i in 0 .. 3: gba.dma.imm_due[i] = r.read_stamp(now, "dma.imm_due")
  gba.mmio.memctrl = r.read_u32()
  let pf = r.read_u8()
  check_range(int(pf), 0, 1, "mmio.postflg")
  gba.mmio.postflg = pf
  gba.apu.channel1.arm_delay = r.read_u32()
  gba.apu.channel2.arm_delay = r.read_u32()
  gba.apu.channel3.arm_delay = r.read_u32()
  gba.apu.channel4.arm_delay = r.read_u32()
  let owed = int(r.read_u32())
  check_range(owed, 0, 1 shl 20, "ppu.frame")
  gba.ppu.frame = owed
  if rev >= 12:
    intr.pipe2_raised = r.read_u16()
    intr.pipe2_new = r.read_u16()
    check_no_undefined_bits(uint32(intr.pipe2_raised), 14, "intr.pipe2_raised")
    check_no_undefined_bits(uint32(intr.pipe2_new), 14, "intr.pipe2_new")
    intr.pipe2_at = r.read_stamp(now, "intr.pipe2_at")
    intr.pipe2_due = intr.pipe2_at + CycleCount(IRQ_SYNC_DELAY)
  else:
    intr.pipe2_raised = 0
    intr.pipe2_new = 0

proc default_inflight_state(gba: GBA) =
  ## Rev <= 8: what that build dropped at load stays dropped; what it kept
  ## from the pre-load machine starts as on a fresh boot, so a load does not
  ## depend on what ran before -- except memory control and POSTFLG, which
  ## keep the running game's value (as that build did; a game writes them at
  ## boot). irq_line and the fetch page are settled in gba_apply_state.
  let cpu = gba.cpu
  cpu.irq_line_at = 0
  cpu.refill_pending = false
  cpu.copy_cont_pc = 0
  cpu.copy_cont_regs = [0'u32, 0, 0]
  let bus = gba.bus
  bus.sync_bits = bus.sync_bits and 8'u8   # load_irq_state derived bit 3
  bus.window_closing = false
  bus.dma_end_at = 0
  bus.dma_held = 0
  bus.dma_request_at = 0
  bus.dma_has_run = false
  bus.dma_open_bus = 0
  bus.iwram_latch = 0
  bus.dma_deferred = false
  bus.dma_deferred_from = 0
  bus.access_end = 0
  bus.access_start = 0
  bus.access_rom = false
  bus.access_write = false
  bus.idle_until = 0
  bus.imm_at = 0
  bus.imm_pre = false
  bus.imm_post = false
  bus.lw_end = 0
  bus.lw_waits = 0
  let intr = gba.interrupts
  intr.gate_open_at = 0
  intr.pipe_raised = 0
  intr.pipe2_raised = 0
  intr.pipe2_new = 0
  intr.pipe_new = 0
  intr.pipe_bits = 0
  intr.pipe_sampled = false
  intr.pipe_at = 0
  intr.pipe_due = 0
  intr.stall_from = 0
  intr.stall_to = 0
  intr.stall_pushed = false
  for i in 0 .. 3:
    gba.timer.tmd_prev[i] = 0
    gba.timer.tmd_write_cycle[i] = 0   # tm_pre: load_timer_state set it to tm
  gba.dma.video_active = false
  for i in 0 .. 3: gba.dma.imm_due[i] = 0
  # arm_delay: apu_extract_state_events set the current period;
  # ppu.frame: load_ppu_state cleared it

# ---- The PSG's in-flight state (rev 10) ----
#
# What the shared PSG (common/psg*.nim) keeps that the older sections have
# no field for: the shift-0 check (revs <= 9: spare bits of channel 1's
# sweep fields), the master-on stamp PSG_POWER_ON_WINDOW reads (not carried
# before), the latched duty outputs, pending envelope ticks, the noise
# divisor stage and the wave bank playing.

proc write_deadline(w: var Writer; at, now: CycleCount) =
  ## An absolute deadline as its distance from the payload's clock, which may
  ## be negative for a stamp in the past; GBA_NO_STEP as a flag.
  w.write_bool(at != GBA_NO_STEP)
  w.write_i32(if at == GBA_NO_STEP: 0'i32 else: int32(int64(at) - int64(now)))

proc read_deadline(r: var Reader; now: CycleCount; field: string): CycleCount =
  let pending = r.read_bool()
  let d = int64(r.read_i32())
  if not pending: return GBA_NO_STEP
  # Every one carried is settled at the frame rebase (a stamp older than the
  # frame is dropped there), so it is within a frame of the clock.
  check_range(int(d), -(1 shl 20), 1 shl 20, field)
  if int64(now) + d < 0: return GBA_NO_STEP
  CycleCount(int64(now) + d)

proc save_psg_state(gba: GBA; w: var Writer) =
  w.write_tag(GBA_SEC_PSG)
  let apu = gba.apu
  let now = gba.scheduler.cycles
  let ch1 = apu.channel1
  w.write_bool(ch1.s0_slow)
  w.write_u8(ch1.s0_anchor or (ch1.s0_after_shift shl 5))
  w.write_bool(ch1.sweep_armed)
  w.write_deadline(ch1.kill_at, now)
  w.write_deadline(apu.power_on_at, now)
  w.write_u8(ch1.sample_bit)
  w.write_u8(apu.channel2.sample_bit)
  w.write_bool(ch1.env_extra_tick != 0)
  w.write_bool(apu.channel2.env_extra_tick != 0)
  w.write_bool(apu.channel4.env_extra_tick != 0)
  w.write_u16(apu.channel4.div_counter)
  w.write_deadline(apu.channel4.div_next, now)
  w.write_u8(apu.channel3.wave_play_bank)

proc load_psg_state(gba: GBA; r: var Reader) =
  ## Rev >= 10.
  r.expect_tag(GBA_SEC_PSG)
  let apu = gba.apu
  let now = gba.scheduler.cycles
  let ch1 = apu.channel1
  ch1.s0_slow = r.read_bool()
  let anchor = r.read_u8()
  ch1.s0_anchor = anchor and 31
  ch1.s0_after_shift = (anchor shr 5) and 3
  ch1.sweep_armed = r.read_bool()
  ch1.kill_at = r.read_deadline(now, "ch1.kill_at")
  apu.power_on_at = r.read_deadline(now, "apu.power_on_at")
  ch1.sample_bit = r.read_u8() and 1
  apu.channel2.sample_bit = r.read_u8() and 1
  ch1.env_extra_tick = uint8(r.read_bool())
  apu.channel2.env_extra_tick = uint8(r.read_bool())
  apu.channel4.env_extra_tick = uint8(r.read_bool())
  apu.channel4.div_counter = r.read_u16()
  apu.channel4.div_next = r.read_deadline(now, "ch4.div_next")
  apu.channel3.wave_play_bank = r.read_u8() and 1
  # Not in the payload: the frame rebase clears it, so it is GBA_NO_STEP at
  # every boundary a state is written on.
  ch1.last_step_at = GBA_NO_STEP
  apu.channel2.last_step_at = GBA_NO_STEP

proc default_psg_state(gba: GBA) =
  ## Rev <= 9: the shift-0 check came from the spare bits (load_apu_state);
  ## no master-on window, and each square's latched output is the one its
  ## position selects.
  let apu = gba.apu
  apu.power_on_at = GBA_NO_STEP
  for ch in [PsgSquare(apu.channel1), apu.channel2]:
    ch.sample_bit = PSG_DUTY[ch.duty and 3][ch.wave_duty_position and 7]
    ch.last_step_at = GBA_NO_STEP
  for ch in [PsgEnvChannel(apu.channel1), apu.channel2, apu.channel4]:
    ch.env_extra_tick = 0
  ch4_resync_divisor(apu.channel4)
  # The wave channel held the fetched nibble; it holds the byte now. The
  # byte under the pointer is the one it fetched (wave RAM only changes
  # under a catch-up).
  let ch3 = apu.channel3
  # Revs <= 9 flipped the register's bank bit itself at each wrap.
  ch3.wave_play_bank = ch3.wave_ram_bank and 1
  ch3.wave_ram_sample_buffer =
    ch3.wave_ram[int(ch3.wave_ram_bank and 1) * PSG_WAVE_BANK +
                 int((ch3.wave_ram_position and 31) div 2)]

# ---- PSG waveform deadlines <-> scheduler events ----
#
# The channels' next_step deadlines round-trip through one etAPUChannel<N>
# event per armed channel, the older format's encoding, so the payload stays
# byte-identical to it in both directions.

proc apu_arm_state_events(gba: GBA) =
  # The catch-up guarantees each deadline is in the future (positive delay)
  gba.apu.apu_catchup_all()
  template arm(ch: untyped; et: EventType) =
    if ch.next_step != GBA_NO_STEP:
      gba.scheduler.schedule(int(ch.next_step - gba.scheduler.cycles), et)
  arm(gba.apu.channel1, etAPUChannel1)
  arm(gba.apu.channel2, etAPUChannel2)
  arm(gba.apu.channel3, etAPUChannel3)
  arm(gba.apu.channel4, etAPUChannel4)

proc apu_disarm_state_events(gba: GBA) =
  gba.scheduler.clear(etAPUChannel1)
  gba.scheduler.clear(etAPUChannel2)
  gba.scheduler.clear(etAPUChannel3)
  gba.scheduler.clear(etAPUChannel4)

proc apu_extract_state_events(gba: GBA) =
  # `et` rather than `kind`: a template parameter named `kind` would be
  # substituted into `ev.kind` too.
  template take(ch: untyped; et: EventType; arm: uint32) =
    ch.next_step = GBA_NO_STEP
    for ev in gba.scheduler.events:
      if ev.kind == et: ch.next_step = ev.cycles
    gba.scheduler.clear(et)
    # arm_delay is not recoverable from an event's target; the current
    # period is right except across an unstepped frequency write (one sample
    # off, once). Rev 9 carries it (the in-flight section, read after this).
    ch.arm_delay = arm
  take(gba.apu.channel1, etAPUChannel1, uint32(sq_period(gba.apu.channel1, gba)))
  take(gba.apu.channel2, etAPUChannel2, uint32(sq_period(gba.apu.channel2, gba)))
  take(gba.apu.channel3, etAPUChannel3, uint32(psg_period(ch3_timer(gba.apu.channel3), gba)))
  take(gba.apu.channel4, etAPUChannel4, uint32(psg_period(ch4_timer(gba.apu.channel4), gba)))

when defined(deltachar):
  # -d:deltachar: byte offset of each payload section for delta histograms
  var payloadSections*: seq[(string, int)] = @[]

# ---- The in-process / file boundary ----
#
# `in_process` = true pads the scheduler section to a fixed length (see
# PAD_RATIONALE in common/scheduler.nim) so the rewind ring's XOR delta
# aligns. It must be true for payloads that stay in this process (rewind
# ring, rollback snapshots) and false for anything that can reach a file:
# padded bytes are not the .state format. The public state_payload /
# apply_state_payload family is in-process; state_bytes / save_state /
# load_state_bytes / state_image are unpadded. A mismatch trips expect_tag
# on the next section (tests/savestate_compat_test.nim covers it).

proc gba_state_payload(gba: GBA; in_process = false): string =
  var w = Writer(buf: newStringOfCap(gba.payload_len_hint))
  when defined(deltachar):
    payloadSections.setLen(0)
    template mark(name: string) = payloadSections.add((name, w.buf.len))
  else:
    template mark(name: string) = discard
  # Settle an LDM^ glitch (its instruction has not run yet) rather than
  # serialize it: no state carries it, or its event.
  if gba.cpu.ldm_glitch != 0: gba.cpu.ldm_glitch_restore(ran = false)
  mark("cpu")
  save_cpu_state(gba.cpu, w)
  mark("bus(+ewram+iwram)")
  save_bus_state(gba.bus, w)
  mark("sched")
  w.write_tag(GBA_SEC_SCHED)
  gba.apu_arm_state_events()
  gba.scheduler.save_to(w, pad = in_process)
  gba.apu_disarm_state_events()
  mark("irq")
  save_irq_state(gba.interrupts, w)
  mark("mmio")
  save_mmio_state(gba.mmio, w)
  mark("keypad")
  save_keypad_state(gba.keypad, w)
  mark("timer")
  save_timer_state(gba.timer, w)
  mark("serial")
  save_serial_state(gba.serial, w)
  mark("dma")
  save_dma_state(gba.dma, w)
  mark("gpio")
  save_gpio_state(gba.bus.gpio, w)
  mark("ppu(vram+pram+oam+fb)")
  save_ppu_state(gba.ppu, w)
  mark("apu")
  save_apu_state(gba.apu, w)
  mark("storage(sram)")
  save_storage_state(gba.storage, w)
  mark("inflight")
  save_inflight_state(gba, w)
  mark("psg")
  save_psg_state(gba, w)
  mark("end")
  w.write_tag(GBA_SEC_END)
  gba.payload_len_hint = w.buf.len
  w.buf

proc restore_fetch_page(bus: Bus) =
  ## Rev >= 9: point the fetch cache at the carried page again (its buffer
  ## pointer is this process's), keeping the carried key and costs: a key
  ## the window dropped stays dropped, and costs cached before a memory
  ## control write stay what the running machine had.
  let page = bus.fetch_page
  if page == 0xFFFFFFFF'u32: return
  let key = bus.fetch_key
  let c16 = bus.fetch_c16
  let c32 = bus.fetch_c32
  let sb = bus.sync_bits
  bus.sync_bits = 0      # the windows veto the install; this is not a fetch
  discard bus.install_fetch_cache(page)
  bus.sync_bits = sb
  bus.fetch_key = key
  bus.fetch_c16 = c16
  bus.fetch_c32 = c32

# ---- rev <= 3 -> 4: retrofit the HLE IntrWait System-stack frames ----
#
# The HLE IntrWait pushes {r2, lr} (dispatcher) + {r4, lr} (routine) onto
# the System stack and pops all four on resume. A rev <= 3 state parked in
# IntrWait has no frame and an unshifted sp, but its registers still hold
# the caller's r2/r4/lr_sys, so writing them where the pop expects them
# gives the old caller-visible outcome exactly. Safe only while halted in
# the wait loop: with the user IRQ handler mid-flight on the same stack,
# lowering sp would move the base its pushes used, so gba_apply_state
# refuses those states.
proc migrate_intr_wait_frame(gba: GBA) =
  let cpu = gba.cpu
  let usp = cpu.sys_sp()
  # Layout check_intr_wait pops: [usp-16] r4, [usp-12] 0x170, [usp-8] r2,
  # [usp-4] lr.
  gba.bus.write_word_internal(usp - 4,  cpu.sys_lr())
  gba.bus.write_word_internal(usp - 8,  cpu.r[2])
  gba.bus.write_word_internal(usp - 12, 0x170'u32)
  gba.bus.write_word_internal(usp - 16, cpu.r[4])
  cpu.set_sys_sp(usp - 16)
  # The halt loop's register convention (r4 = 1, r2 = the mirror, lr_sys =
  # 0x34C, as check_intr_wait re-halts with)
  cpu.r[4] = 1
  cpu.r[2] = uint32(cpu.read_intr_mirror())
  cpu.set_sys_lr(0x34C'u32)

# ---- rev <= 12 -> 13: a stub-BIOS call an older build left in progress ----
#
# Up to rev 12 the stub BIOS kept IntrWait's wait at 0x1000 and its other
# routines' code in 0xBC0-0x152F and 0x3A00-0x3FFF, and Halt's dispatch
# pushed three words on the Supervisor stack (status, r12, return address)
# where every call now pushes four (status, r11, r12, return address;
# hle_bios.s). Such a state is known by where it runs next: the next
# instruction, and the return address of an interrupt taken over the call
# (r14_irq before the BIOS handler's push, the sixth word of its frame
# after it; only the first frame on the default interrupt stack is read).
#
#   IntrWait asleep or its handler running: moved to the same point of
#     today's routine (the registers and both stacks already agree)
#   Halt asleep or its handler running: the frame grows to four words
#     (r11 is still the caller's); the addresses are unchanged
#   anything else in the old code, and a copy parked mid-way (rev >= 4:
#     halt_resume_charge without halt_resume_pop): refused, there is no
#     routine to resume into
const
  OLD_INTRWAIT_WAKE   = 0x1004'u32  # the instruction after IntrWait's halt
  OLD_INTRWAIT_IRQ_LR = 0x1018'u32  # what a handler over the wait returned to
  HALT_WAKE           = 0x01B4'u32  # hle_bios.s, the same before and after
  HALT_IRQ_LRS        = [0x0174'u32, 0x01B8'u32]
  IRQ_STACK_TOP       = 0x03007FA0'u32
  SVC_STACK_TOP       = 0x03007FE0'u32

proc old_stub_code(a: uint32): bool =
  (a >= 0x0BC0'u32 and a < 0x1530'u32) or (a >= 0x3A00'u32 and a < 0x4000'u32)

proc migrate_old_bios_call(gba: GBA; rev: uint32) =
  let cpu = gba.cpu
  let bus = gba.bus
  proc refuse() =
    raise state_error("this save state was saved inside a BIOS call by an " &
      "older build of dingbat, which this build cannot resume", srkIncompatible)
  if rev >= 4 and cpu.halt_resume_charge != 0 and not cpu.halt_resume_pop:
    refuse()
  let next = cpu.r[15] - (if cpu.cpsr.thumb: 4'u32 else: 8'u32)
  let in_irq = cast[CpuMode](cpu.cpsr.mode) == modeIRQ
  let irq_sp = if in_irq: cpu.r[13] else: cpu.reg_banks[mode_bank(modeIRQ)][5]
  # The return addresses of interrupts in flight: 0 = none
  let lr_reg = if in_irq and next in [0x18'u32, 0x128'u32]: cpu.r[14] else: 0'u32
  let framed = irq_sp >= 0x03007F00'u32 and irq_sp <= IRQ_STACK_TOP - 24
  let lr_frame = if framed: bus.read_word_internal(IRQ_STACK_TOP - 4) else: 0'u32
  var halt = next == HALT_WAKE
  for lr in [lr_reg, lr_frame]:
    if lr == 0 or lr == OLD_INTRWAIT_IRQ_LR: discard
    elif lr in HALT_IRQ_LRS: halt = true
    elif old_stub_code(lr - 4): refuse()
  if next != OLD_INTRWAIT_WAKE and old_stub_code(next): refuse()
  let ssp = cpu.svc_sp()
  let depth = SVC_STACK_TOP - ssp
  if halt:
    # Two old Halt frames (one called from a handler over the other): the
    # lower cannot grow
    if depth >= 24 and depth mod 12 == 0: refuse()
    # A call that already pushed four words returns through 0x170 too
    if next != HALT_WAKE and depth == 16: halt = false
  if halt:
    bus.write_word_internal(ssp - 4, bus.read_word_internal(ssp))
    bus.write_word_internal(ssp, cpu.r[11])
    if cast[CpuMode](cpu.cpsr.mode) == modeSVC: cpu.r[13] = ssp - 4
    else: cpu.reg_banks[mode_bank(modeSVC)][5] = ssp - 4
  if next == OLD_INTRWAIT_WAKE:
    cpu.r[15] = HLE_BIOS_INTRWAIT_WAKE + 8
    cpu.pipeline.clear()
    # The old wait raised lr to its re-halt address after the wake; today's
    # holds it from before the halt
    cpu.set_sys_lr(0x34C'u32)
  if lr_reg == OLD_INTRWAIT_IRQ_LR: cpu.r[14] = HLE_BIOS_INTRWAIT_WAKE + 8
  if lr_frame == OLD_INTRWAIT_IRQ_LR:
    bus.write_word_internal(IRQ_STACK_TOP - 4, HLE_BIOS_INTRWAIT_WAKE + 8)

proc gba_apply_state(gba: GBA; payload: string; rev: uint32;
                          in_process = false) =
  var r = Reader(buf: payload)
  load_cpu_state(gba.cpu, r, rev)
  # No payload carries an LDM^ glitch (gba_state_payload settles it); one
  # pending in this machine would restore its own registers over the
  # loaded ones
  gba.cpu.ldm_glitch = 0
  if rev < 4 and gba.cpu.intr_wait_active and not gba.cpu.halted:
    raise newException(StateError,
      "this save state was taken inside a BIOS IntrWait with the interrupt " &
      "handler still running, under an older HLE stack model that cannot be " &
      "reconstructed (it would resume with a corrupted stack pointer)")
  load_bus_state(gba.bus, r, rev)
  gba.bus.sd_tw_active = false   # an HLE sound pass's timing is not stored
  # The tilt sensor's latch is not stored: a loaded core reads what a new one
  # does until the game latches again (it latches before each read)
  gba.bus.tilt_armed = false
  gba.bus.tilt_x = 0
  gba.bus.tilt_y = 0
  gba.rebased = 0                # the debug clock restarts with the state
  gba.wl_unsafe = true           # the waitloop detector starts over
  # Derived, not stored: at a frame boundary it is the executing mode's lead,
  # or 0 while the CPU runs off the gamepak (PF_RUNS_OFF_ROM, cpu.nim)
  let pc_page = int(bits_range(gba.cpu.r[15], 24, 27))
  gba.bus.rom_ahead =
    if PF_RUNS_OFF_ROM and (pc_page < 0x8 or pc_page > 0xD): 0'i8
    elif gba.cpu.cpsr.thumb: 4'i8
    else: 8'i8
  r.expect_tag(GBA_SEC_SCHED)
  gba.scheduler.load_from(r, pad = in_process)
  # Only the PPU event chain increments ppu.frame, and a running machine
  # carries exactly one link of it. None (a corrupt event kind is still a
  # legal enum) hangs step_frame forever; two double every line until the
  # event buffer fills. The H-blank flag event is not a link (it schedules
  # nothing). load_ppu_state dates the line's start from the link.
  block:
    var counts: array[4, int]
    for ev in gba.scheduler.events:
      case ev.kind
      of etPPUStartLine:     inc counts[0]
      of etPPUStartHBlank:   inc counts[1]
      of etPPUEndHBlank:     inc counts[2]
      of etPPUSetHBlankFlag: inc counts[3]
      else: discard
    let links = counts[0] + counts[1] + counts[2]
    if links == 0:
      raise state_error("save state has no pending PPU event, so its display " &
                        "could never advance")
    if links > 1 or counts[3] > counts[2]:
      raise state_error("save state's PPU events are not one chain")
  # The prefetch stamp, now that there is a clock to check it against: no
  # further ahead than an event may be, and anything further behind than an
  # event may be overdue reads the same (an idle ROM bus) without the
  # distance overflowing an int on the 32-bit web build
  block:
    let now = gba.scheduler.cycles
    let rfs = gba.bus.rom_free_since
    if rfs >= now:
      if rfs - now > MAX_EVENT_HORIZON:
        raise state_error("save state field 'bus.rom_free_since' is an implausible cycle")
    elif now - rfs > MAX_EVENT_OVERDUE:
      gba.bus.rom_free_since = now - MAX_EVENT_OVERDUE
  load_irq_state(gba.interrupts, r)
  load_mmio_state(gba.mmio, r)
  load_keypad_state(gba.keypad, r)
  load_timer_state(gba.timer, r)
  load_serial_state(gba.serial, r)
  load_dma_state(gba.dma, r, rev)
  load_gpio_state(gba.bus.gpio, r, rev)
  load_ppu_state(gba.ppu, r, rev)
  load_apu_state(gba.apu, r)
  gba.apu_extract_state_events()
  load_storage_state(gba, r)
  if rev >= 9: gba.load_inflight_state(r, rev)
  else: gba.default_inflight_state()
  if rev >= 10: gba.load_psg_state(r)
  else: gba.default_psg_state()
  r.expect_tag(GBA_SEC_END)
  # After the payload, so the stack it writes into is the restored WRAM
  if rev < 4 and gba.cpu.intr_wait_active:
    gba.migrate_intr_wait_frame()
  if rev < 13 and gba.bus.stub_bios:
    gba.migrate_old_bios_call(rev)
  if rev < 9:
    # Rev <= 8 did not carry irq_line: recompute it, but keep
    # halted/halt_wake/stopped. A frame-boundary state nearly always carries
    # a pending etInterrupts (written the instant vblank raises IF); waking
    # here would fire it IRQ_SYNC_DELAY cycles early, so the event owns the
    # wake. With a check pending, irq_line is taken as low (the old build's
    # choice, wrong when the line was already up; rev 9 carries it). With
    # none pending the recompute is exact: IF only gains bits between checks.
    let checkPending = gba.scheduler.has_event(etInterrupts)
    let halted  = gba.cpu.halted
    let wake    = gba.cpu.halt_wake
    let stopped = gba.cpu.stopped
    gba.interrupts.check_interrupts()
    gba.cpu.halted    = halted
    gba.cpu.halt_wake = wake
    gba.cpu.stopped   = stopped
    if checkPending: gba.cpu.irq_line = false
  # The WAITCNT timing tables are derived (memory control is loaded by now)
  gba.bus.update_waitcnt(gba.mmio.waitcnt)
  if rev >= 9: gba.bus.restore_fetch_page()
  # The audio HLE shadow mixers are not serialized (state files are
  # byte-identical with the HLE on or off); they re-latch from restored RAM.
  if gba.mp2k != nil:
    gba.mp2k.mp2k_state_loaded()
  if gba.gs_bon != nil:
    gba.gs_bon.gs_state_loaded()

# Header "ROM size" slot: a validation tag only, kept at the historical
# 32 MB constant across buffer-sizing changes. ROM identity is gba_rom_checksum.
const GBA_STATE_ROM_TAG = 0x02000000'u32

proc gba_rom_checksum(gba: GBA): uint32 =
  ## ROM identity: hash of the first 1 MB of the ROM file, cached at load
  ## (Cartridge.rom_identity). The file, not the padded buffer, so the
  ## allocation rule cannot change it; the cache, so cheat patches cannot.
  ## Not on any wire: netplay's `LinkHello.rom_crc` is separate.
  gba.cartridge.rom_identity

proc gba_whole_rom(gba: GBA): WholeRom =
  ## Whole-ROM identity, written in a trailer and matched when a state has
  ## one: the header's 1 MB hash cannot tell apart a hack that differs only
  ## past 1 MB. Cached at load like rom_identity.
  WholeRom(known: true, hash: gba.cartridge.rom_identity_whole,
           size: uint32(max(gba.cartridge.rom_size, 0)))

proc gba_legacy_rom_checksums(gba: GBA): seq[uint32] =
  ## Identities older builds computed for this cart, accepted on read only.
  ## Both variants hashed the 1 MB window of the padded buffer, so they
  ## differ from the current value only for carts under 1 MB.
  let sz = gba.cartridge.rom_size
  if sz <= 0 or sz >= 0x100000: return @[]
  let current = gba.gba_rom_checksum()

  proc add_legacy(s: var seq[uint32]; v: uint32) =
    if v != current and v notin s: s.add(v)

  # (a) next_pow2 buffer with a 32 KB floor, zero-filled past the file.
  #     Reconstructed from that rule, not from cartridge.rom.len: the live
  #     floor has since changed, and using it would orphan the states those
  #     builds wrote (tests/savestate_compat).
  block:
    var pad = 0x8000
    while pad < sz: pad = pad shl 1
    let n = min(pad, 0x100000)
    var h = 0x811C9DC5'u32
    for a in 0 ..< n:
      let b = if a < sz: gba.cartridge.rom[a] else: 0'u8
      h = (h xor uint32(b)) * 0x01000193'u32
    result.add_legacy(h)

  # (b) a flat 32 MB buffer pre-filled with the open-bus pattern, the file at
  #     the front, [sz, next_pow2) zeroed (empty when sz is a power of two).
  var pow2 = 1
  while pow2 < sz: pow2 = pow2 shl 1
  var h = 0x811C9DC5'u32
  for a in 0 ..< 0x100000:
    let b = if a < sz: gba.cartridge.rom[a]
            elif a < pow2: 0'u8
            else: rom_open_bus(uint32(a))
    h = (h xor uint32(b)) * 0x01000193'u32
  result.add_legacy(h)

proc state_payload*(gba: GBA): string =
  ## Raw in-process payload (padded, no header); frame boundaries only.
  gba.gba_state_payload(in_process = true)

proc apply_state_payload*(gba: GBA; payload: string) =
  ## Apply a state_payload. Raises StateError on corrupt input, no rollback.
  gba.gba_apply_state(payload, GBA_PAYLOAD_VERSION, in_process = true)

proc apply_state_payload*(gba: GBA; payload: string; rev: uint32) =
  ## As above for an older revision (format tests exercise migrations).
  gba.gba_apply_state(payload, rev, in_process = true)

const GBA_THUMB_W = 120
const GBA_THUMB_H = GBA_THUMB_W * 160 div 240   # preserve 3:2 → 120x80

proc gba_thumbnail(gba: GBA): seq[byte] =
  downscale_bgr555(gba.ppu.framebuffer, 240, 160, GBA_THUMB_W, GBA_THUMB_H)

proc state_bytes*(gba: GBA; thumbnail = false): string =
  ## Full state image (header + payload + the whole-ROM trailer), the .state
  ## file format. With thumbnail, a BGR555 screenshot trailer goes before the
  ## whole-ROM one. Older readers ignore both.
  let payload = gba.gba_state_payload()
  if thumbnail:
    make_state_bytes(ckGBA, gba.gba_rom_checksum(), GBA_STATE_ROM_TAG, payload,
                     gba.gba_thumbnail(), uint16(GBA_THUMB_W), uint16(GBA_THUMB_H),
                     gba.gba_whole_rom())
  else:
    make_state_bytes(ckGBA, gba.gba_rom_checksum(), GBA_STATE_ROM_TAG, payload,
                     gba.gba_whole_rom())

proc gba_apply_checked(gba: GBA; payload: string; rev: uint32): bool =
  ## Apply a validated payload, restoring the live machine if it fails midway.
  let backup = gba.gba_state_payload()
  try:
    gba.gba_apply_state(payload, rev)
    last_state_reject_kind = srkNone
    return true
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()
    echo "Load state failed: ", last_state_error
  except Defect as d:
    # Backstop for a field no reader bounds yet (fix with a range guard in
    # the reader; tools/statefuzz.nim finds them). Safe only because the next
    # line restores a payload this build just serialized; an uncaught Defect
    # would abort the wasm module over a stranger's file.
    last_state_error = "this save state is damaged"
    last_state_reject_kind = srkCorrupt
    echo "Load state failed: an unbounded field reached a ", d.name,
         " — that is a dingbat bug, please report it: ", d.msg
  restore_backup(gba.gba_apply_state(backup, GBA_PAYLOAD_VERSION))
  false

proc parse_state_image*(gba: GBA; data: string; origin = "state data"):
                       tuple[payload: string; rev: uint32] =
  ## Header validation against this cart, including legacy ROM identities.
  ## load_state passes the same values to read_state_payload instead (it
  ## needs the file-not-found path).
  parse_state_payload(data, ckGBA, gba.gba_rom_checksum(), GBA_STATE_ROM_TAG,
                      origin, gba.gba_legacy_rom_checksums(), gba.gba_whole_rom())

proc state_rom_identity*(gba: GBA): uint32 =
  ## The whole-ROM identity; the desktop names slot files by it.
  gba.cartridge.rom_identity_whole

proc state_prior_rom_identity*(gba: GBA): uint32 =
  ## What builds before the whole-ROM identity named slot files by: the
  ## header's 1 MB hash (the same value for a cart of 1 MB or less).
  gba.gba_rom_checksum()

proc state_is_for*(gba: GBA; data: string): bool =
  ## Whether a state image names this cart: its header (legacy identities
  ## too) and its whole-ROM trailer when it has one.
  state_names_rom(data, ckGBA, gba.gba_rom_checksum(), GBA_STATE_ROM_TAG,
                  gba.gba_legacy_rom_checksums(), gba.gba_whole_rom())

proc load_state_bytes*(gba: GBA; data: string): bool =
  ## Validate and apply a full state image. Mirrors load_state's rollback.
  last_state_reject_kind = srkNone
  var image: tuple[payload: string; rev: uint32]
  try:
    image = gba.parse_state_image(data)
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()
    echo "Load state failed: ", last_state_error
    return false
  gba.gba_apply_checked(image.payload, image.rev)

proc save_state*(gba: GBA; path: string; thumbnail = false): bool =
  ## Write the full state to path; frame boundary only. False on failure.
  try:
    if thumbnail:
      write_state_file(path, ckGBA, gba.gba_rom_checksum(), GBA_STATE_ROM_TAG,
                       gba.gba_state_payload(), gba.gba_thumbnail(),
                       uint16(GBA_THUMB_W), uint16(GBA_THUMB_H),
                       gba.gba_whole_rom())
    else:
      write_state_file(path, ckGBA, gba.gba_rom_checksum(),
                       GBA_STATE_ROM_TAG, gba.gba_state_payload(),
                       gba.gba_whole_rom())
    true
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()   # the frontend's hint
    echo "Save state failed: ", last_state_error
    false

proc load_state*(gba: GBA; path: string): bool =
  ## Restore state from path; frame boundary only. On a validation error the
  ## emulator is untouched; if applying fails midway the prior state is restored.
  last_state_reject_kind = srkNone
  var image: tuple[payload: string; rev: uint32]
  try:
    image = read_state_payload(path, ckGBA, gba.gba_rom_checksum(),
                               GBA_STATE_ROM_TAG,
                               gba.gba_legacy_rom_checksums(),
                               gba.gba_whole_rom())
  except CatchableError:
    last_state_error = getCurrentExceptionMsg()
    echo "Load state failed: ", last_state_error
    return false
  gba.gba_apply_checked(image.payload, image.rev)
