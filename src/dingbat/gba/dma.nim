# DMA implementation (included by gba.nim)

const DMA_PREEMPT_AFTER_READ {.booldefine.} = false
  ## True: a higher-priority request preempts a burst only between a
  ## transfer's read and its write. False: only between two transfers.
  ## With IMM_FETCH_WAIT, alyosha DMA_pause_timing_mid_1/_mid_2 pass
  ## between transfers and fail after the read.
const DMA_STALL_FROM_CPU_STOP {.booldefine.} = true
const DMA_IRQ_FROM_BUS_END {.booldefine.} = true
  ## A burst's end-of-transfer interrupt is recognised IRQ_SYNC_DELAY cycles
  ## after the burst lets go of the bus, even when the CPU ran internal
  ## cycles under it. AGB SP, payloads/dmairq.s (DMA3, 1-64 words): a CPU
  ## polling with a load takes it one cycle and one instruction later than
  ## the CPU's clock gives; with NOPs the two agree.
const FIFO_IRQ_CREDIT {.intdefine.} = 1
  ## Cycles sooner a sound-FIFO burst's completion interrupt is recognised
  ## after the CPU gets the bus back, than an immediate burst's
  ## (DMA_IRQ_FROM_BUS_END). AGB SP, payloads/dmairqv.s (IWRAM NOP sled,
  ## DMA1/2, EWRAM or IWRAM source, every phase): one sooner; immediate
  ## DMA0/1/3 match the immediate rule. docs/dev/hwprobe-questions.md.
const DMA_ROM_BOUNDARY {.booldefine.} = true
  ## The read after one of the last unit of a 128 KiB gamepak block is N.
  ## What counts is the burst's own source address, moving as its control
  ## bits say: an incrementing source pays at each block start (GBATEK,
  ## WAITCNT notes), a fixed one sitting on the last unit pays on every
  ## transfer, a decrementing one once, after it passes that unit (alyosha
  ## DMA/readme.txt: "the NEXT access will use non-sequential timing, even
  ## if in decrement or fixed mode"). Pinned by alyosha DMA_ROM_Fixed and
  ## nba-emu hw-test bus/128kb-boundary.
const DMA_START_DELAY {.intdefine.} = (if IMM_IDLE_GRANT: 2 else: 3)
const IMM_NEEDS_EDGE {.booldefine.} = true
  ## An immediate transfer starts only on the enable bit's 0 -> 1 edge
  ## (GBATEK, "DMA Transfers": "the transfer starts ... after changing the
  ## Enable bit from 0 to 1"). A CNT_H store that switches a channel already
  ## running in another timing to immediate, enable kept set, arms nothing.
  ## Famicom Mini Xevious restarts its sound DMA with DMA1CNT = 0x84400004,
  ## then CNT_H 0x0400 and 0xB200; without this, a burst ending between the
  ## first two stores ran DMA1 past its buffer: clicks (docs/dev/playtest-bugs.md
  ## §97, §99).
const HDMA_DROP_BUSY {.booldefine.} = true
  ## An H-blank request that arrives while the same channel's burst still
  ## holds the bus is dropped, not latched (trigger_hdma). False latches it:
  ## with bursts longer than a line the CPU then never runs again (state
  ## soak seed 0xA903).
const
  DMA_SRC_MASK = [0x07FFFFFF'u32, 0x0FFFFFFF'u32, 0x0FFFFFFF'u32, 0x0FFFFFFF'u32]
  # DAD keeps 28 bits on every channel; channels 0-2 DROP gamepak-bus
  # destinations at transfer time (run_channel) rather than masking them to
  # 27 bits, which would land them in VRAM (mGBA suite Memory/DMA ±SRAM rows).
  DMA_DST_MASK = [0x0FFFFFFF'u32, 0x0FFFFFFF'u32, 0x0FFFFFFF'u32, 0x0FFFFFFF'u32]
  DMA_LEN_MASK = [0x3FFF'u16,     0x3FFF'u16,     0x3FFF'u16,     0xFFFF'u16    ]

proc dma_addr_delta(ctrl: int; word_size: int): int =
  # ctrl: 0=Increment, 1=Decrement, 2=Fixed, 3=IncrementReload
  case ctrl
  of 0, 3: word_size    # Increment / IncrementReload
  of 1:   -word_size    # Decrement
  else:    0            # Fixed

proc new_dma*(gba: GBA): DMA =
  result = DMA(gba: gba, current_priority: 4)
  for i in 0..3:
    result.dmasad[i]  = 0
    result.dmadad[i]  = 0
    result.dmacnt_l[i] = 0
    result.count[i]    = 0
    result.dmacnt_h[i] = DMACNT()
    result.src[i]     = 0
    result.dst[i]     = 0

proc request(dma: DMA; channel: int) {.inline.} =
  ## Latch a request; run_pending grants it in priority order.
  dma.pending = dma.pending or uint8(1 shl channel)
  dma.gba.scheduler.pump_requested = true

proc `[]`*(dma: DMA; io_addr: uint32): uint8 =
  let channel = int((io_addr - 0xB0'u32) div 12)
  let reg     = int((io_addr - 0xB0'u32) mod 12)
  case reg
  of 8, 9: 0'u8  # dmacnt_l is write-only
  of 10: read(dma.dmacnt_h[channel], 0) and 0xE0'u8  # bits 0-4 not readable
  of 11:  # game_pak (bit 11) not readable for DMA0-2
    let mask = if channel < 3: 0xF7'u8 else: 0xFF'u8
    read(dma.dmacnt_h[channel], 1) and mask
  else: dma.gba.bus.read_open_bus_value(io_addr)

proc write_reg_byte(reg: var uint32; byte_idx: int; value: uint8; mask: uint32) {.inline.} =
  let shift = 8 * byte_idx
  let m = 0xFF'u32 shl shift
  reg = ((reg and not m) or (uint32(value) shl shift)) and mask

proc write_reg_byte16(reg: var uint16; byte_idx: int; value: uint8; mask: uint16) {.inline.} =
  let shift = 8 * byte_idx
  let m = 0xFF'u16 shl shift
  reg = ((reg and not m) or (uint16(value) shl shift)) and mask

proc `[]=`*(dma: DMA; io_addr: uint32; value: uint8) =
  let channel = int((io_addr - 0xB0'u32) div 12)
  let reg     = int((io_addr - 0xB0'u32) mod 12)
  case reg
  of 0, 1, 2, 3:  # dmasad
    write_reg_byte(dma.dmasad[channel], reg, value, DMA_SRC_MASK[channel])
  of 4, 5, 6, 7:  # dmadad
    write_reg_byte(dma.dmadad[channel], reg - 4, value, DMA_DST_MASK[channel])
  of 8, 9:  # dmacnt_l
    write_reg_byte16(dma.dmacnt_l[channel], reg - 8, value, DMA_LEN_MASK[channel])
  of 10, 11:  # dmacnt_h
    let enabled = dma.dmacnt_h[channel].enable
    # Byte stores to CNT_H: an upper-byte store also copies its bit 7 into
    # the low byte's bit 7; a low-byte store drops bit 7. AGB SP, gbaedge
    # DMAEDGE/IOBYTE, measured on DMA3 (docs/dev/hwprobe-results-agb.md).
    if dma.gba.bus.byte_io_write:
      if (io_addr and 1) == 1:
        let lo = read(dma.dmacnt_h[channel], 0)
        write(dma.dmacnt_h[channel], (lo and 0x7F'u8) or (value and 0x80'u8), 0)
      else:
        write(dma.dmacnt_h[channel], value and 0x7F'u8, 0)
        return
    let timing_before = dma.dmacnt_h[channel].start_timing
    write(dma.dmacnt_h[channel], value, io_addr and 1)
    if channel == 1 or channel == 2: dma.fifo_chain[channel - 1] = 0
    when IMM_NEEDS_EDGE:
      let bit = uint8(1 shl channel)
      if not dma.dmacnt_h[channel].enable or not enabled:
        dma.imm_blocked = dma.imm_blocked and not bit
      elif dma.dmacnt_h[channel].start_timing == 0 and timing_before != 0:
        dma.imm_blocked = dma.imm_blocked or bit
    if dma.dmacnt_h[channel].enable and not enabled:
      # Addresses are force-aligned to the transfer size (GBATEK, "DMA Transfers").
      let align = if dma.dmacnt_h[channel].xfer_type != 0: not 3'u32 else: not 1'u32
      dma.src[channel] = dma.dmasad[channel] and align
      dma.dst[channel] = dma.dmadad[channel] and align
      dma.count[channel] = dma.dmacnt_l[channel]
      if dma.dmacnt_h[channel].start_timing == 0:  # Immediate
        # Requests the bus DMA_START_DELAY cycles after the enable write; the
        # CPU runs to the third cycle unless idle (IMM_IDLE_GRANT; mGBA suite
        # "Trivial DMA"), or longer while a CPU access it lands in finishes
        # (IMM_ACCESS_WAIT). Each channel requests at its own imm_due.
        let due = dma.gba.scheduler.cycles + CycleCount(dma.gba.bus.cycles) +
                  CycleCount(DMA_START_DELAY)
        dma.imm_due[channel] = due
        when IMM_IDLE_GRANT:
          # Another channel armed a moment earlier keeps its own request.
          if (dma.gba.bus.sync_bits and 1) == 0 or dma.gba.bus.imm_at < due - CycleCount(DMA_START_DELAY):
            dma.gba.bus.imm_at = due
        dma.gba.bus.sync_bits = dma.gba.bus.sync_bits or 1
        when IMM_FETCH_WAIT:
          # fetches leave the fast path while the request is pending
          dma.gba.bus.fetch_key = 0xFFFFFFFF'u32
        dma.gba.scheduler.schedule(DMA_START_DELAY, etDMA)
  else:
    echo "Unmapped DMA write addr: ", hex_str(uint8(io_addr)), " val: ", value

proc request_immediate*(dma: DMA; reschedule = false) =
  ## Requests the armed immediate channels whose DMA_START_DELAY is up; one
  ## armed later waits for its own (AGB SP, payloads/tmrdma.s: DMA1 armed,
  ## DMA0 by the next store, DMA1 runs first). `reschedule`: the caller
  ## cleared the pending etDMA events.
  let now = dma.gba.scheduler.cycles + CycleCount(dma.gba.bus.cycles)
  var later = CycleCount(0)
  var waiting = false
  for channel in 0..3:
    if dma.dmacnt_h[channel].enable and dma.dmacnt_h[channel].start_timing == 0 and
       (dma.imm_blocked and uint8(1 shl channel)) == 0:
      if dma.imm_due[channel] <= now:
        dma.request(channel)
      elif not waiting or dma.imm_due[channel] < later:
        later = dma.imm_due[channel]
        waiting = true
  if waiting:
    when IMM_IDLE_GRANT: dma.gba.bus.imm_at = later
    if reschedule:
      dma.gba.scheduler.schedule(int(later - dma.gba.scheduler.cycles), etDMA)
  else:
    dma.gba.bus.sync_bits = dma.gba.bus.sync_bits and not 1'u8

proc chain_next(dma: DMA; channel: int): bool =
  ## DMA_CHAIN: at the end of `channel`'s burst, request every armed
  ## immediate channel whose request has come due under it.
  let bus {.cursor.} = dma.gba.bus
  let now = bus.sched.cycles + CycleCount(bus.cycles)
  var waiting = false
  var later = CycleCount(0)
  for ch in 0..3:
    if ch != channel and dma.dmacnt_h[ch].enable and dma.dmacnt_h[ch].start_timing == 0 and
       (dma.imm_blocked and uint8(1 shl ch)) == 0:
      if dma.imm_due[ch] <= now:
        dma.request(ch)
        result = true
      elif not waiting or dma.imm_due[ch] < later:
        waiting = true
        later = dma.imm_due[ch]
  if result:
    dma.chained = true
    # Their etDMA events are spent; keep one for a channel still to come.
    bus.sched.clear(etDMA)
    bus.sync_bits = bus.sync_bits and not 4'u8
    bus.imm_post = false
    if waiting:
      when IMM_IDLE_GRANT: bus.imm_at = later
      bus.sched.schedule(int(later - bus.sched.cycles), etDMA)
    else:
      bus.sync_bits = bus.sync_bits and not 1'u8

proc grant_follows(dma: DMA; channel: int): bool =
  ## DMA_PENDING_CHAIN: at the end of `channel`'s burst, whether run_pending
  ## grants next another request that was already latched when this burst
  ## was granted (its own tests, in its order). One that arrived during the
  ## burst is not chained: unmeasured, and chaining it moved Pokemon Mystery
  ## Dungeon's quiz (official BIOS).
  var p = dma.pending and dma.pending_at_grant and not uint8(1 shl channel)
  while p != 0:
    let ch = countTrailingZeroBits(p)
    p = p and not uint8(1 shl ch)
    if not dma.dmacnt_h[ch].enable: continue
    if (ch == 1 or ch == 2) and dma.dmacnt_h[ch].start_timing == 3 and
       dma.gba.apu.dma_channels.sizes[ch - 1] >= 16: continue
    return true

proc armed*(dma: DMA; timing: int): bool =
  for channel in 0..3:
    if dma.dmacnt_h[channel].enable and int(dma.dmacnt_h[channel].start_timing) == timing:
      return true

proc close_access_window(dma: DMA) {.inline.} =
  # Not yet: the burst this request starts, and the internal cycles that may
  # run under it, still need the window. The next opcode fetch closes it.
  if (dma.gba.bus.sync_bits and 2) != 0: dma.gba.bus.window_closing = true

proc trigger_hdma*(dma: DMA) =
  # Line 159's window stays open for the V-blank DMA behind it.
  if not (dma.gba.ppu.vcount == 159 and dma.armed(1)): dma.close_access_window()
  for channel in 0..3:
    if dma.dmacnt_h[channel].enable and dma.dmacnt_h[channel].start_timing == 2:  # HBlank
      # HDMA_DROP_BUSY: a request that finds the channel's own burst still
      # running is lost (AGB SP, payloads/hdmalag.s: bursts of 1.1-3.5 lines
      # start only on H-blanks). One that finds another channel's burst
      # stays latched. This event runs at the request's cycle, behind the
      # bus while a burst granted in this catch-up is unticked; busy_until
      # covers that too.
      if HDMA_DROP_BUSY and dma.gba.scheduler.cycles < dma.busy_until[channel]:
        continue
      dma.request(channel)

proc trigger_vdma*(dma: DMA) =
  dma.close_access_window()
  for channel in 0..3:
    if dma.dmacnt_h[channel].enable and dma.dmacnt_h[channel].start_timing == 1:  # VBlank
      dma.request(channel)

proc trigger_video_capture*(dma: DMA; vcount: uint16) =
  ## DMA3 special timing = video capture: one transfer per line for VCOUNT
  ## 2..161 of the frame in which line 2 found the channel armed; the enable
  ## bit self-clears at line 162. Armed mid-frame, it waits for the next
  ## frame's line 2 (AGB SP, gbaedge CAPDMA, docs/dev/hwprobe-results-agb.md;
  ## the AGS aging cartridge pins the per-line cadence).
  if dma.dmacnt_h[3].enable and dma.dmacnt_h[3].start_timing == 3:
    if vcount == 2:
      dma.video_active = true
    if dma.video_active:
      if vcount >= 2 and vcount < 162:
        # Each line reloads src from SAD; the gamepak always-increment rule
        # applies within a line's burst (CAPDMA: a fixed ROM source gives
        # 160 lines of nonzero words).
        let align = if dma.dmacnt_h[3].xfer_type != 0: not 3'u32 else: not 1'u32
        dma.src[3] = dma.dmasad[3] and align
        dma.request(3)
      elif vcount == 162:
        dma.video_active = false
        dma.dmacnt_h[3].enable = false
  else:
    dma.video_active = false

proc trigger_fifo*(dma: DMA; fifo_channel: int) =
  let ch = fifo_channel + 1
  if dma.dmacnt_h[ch].enable and dma.dmacnt_h[ch].start_timing == 3:  # Special
    # FIFO_DROP_BUSY (apu/dma_channels.nim): a refill request that finds the
    # channel's own burst still holding the bus is lost. busy_until as in
    # trigger_hdma.
    when FIFO_DROP_BUSY:
      let now = dma.gba.scheduler.cycles
      when FIFO_CART_CHAIN_LATE:
        if now == dma.busy_until[ch] and dma.fifo_chain[fifo_channel] == 0 and
           dma.gba.bus.fetch_page - 0x8 <= 5 and not dma.gba.bus.prefetch_on and
           not dma.gba.cpu.halted:
          dma.fifo_chain[fifo_channel] = 3
          dma.request(ch)
          return
      if now < dma.busy_until[ch]:
        # FIFO_HANDBACK_CHAIN: one landing in the burst's last cycle, the
        # hand-back, takes the next burst's first read there
        when FIFO_HANDBACK_CHAIN:
          if now + 1 == dma.busy_until[ch] and dma.fifo_chain[fifo_channel] == 0:
            dma.fifo_chain[fifo_channel] = 1
            dma.request(ch)
        return
      # FIFO_CHAIN_GOES_ON: one landing as that hand-back read ends keeps the
      # bus for the rest of its burst
      when FIFO_CHAIN_GOES_ON:
        if now == dma.busy_until[ch] and dma.fifo_chain[fifo_channel] == 2:
          dma.fifo_chain[fifo_channel] = 4
    dma.request(ch)

proc fifo_request_due(dma: DMA; f: int; at: CycleCount): bool =
  ## Whether sound FIFO f's refill request can land on cycle `at`: one is
  ## booked there, or its timer overflows FIFO_DMA_REQUEST_DELAY before.
  let s {.cursor.} = dma.gba.scheduler
  let kind = if f == 0: etFifoARequest else: etFifoBRequest
  for ev in s.pending:
    if ev.kind == kind and ev.cycles == at: return true
  let cnt = dma.gba.apu.soundcnt_h
  let tn = int(if f == 0: cnt.dma_sound_a_timer else: cnt.dma_sound_b_timer)
  let tim {.cursor.} = dma.gba.timer
  if not tim.tmcnt[tn].enable or tim.tmcnt[tn].cascade: return false
  let ovf = at - CycleCount(FIFO_DMA_REQUEST_DELAY)
  let next = s.pending_at(TIMER_EVENT_TYPES[tn])
  if next == high(CycleCount) or ovf < next: return false
  let period = TIMER_PERIODS[tim.tmcnt[tn].frequency] * (0x10000 - int(tim.tmd[tn]))
  (ovf - next) mod CycleCount(period) == 0

proc fifo_drain(dma: DMA) =
  ## Dispatch the events due by the burst's cycle, as preempt_point does
  let bus {.cursor.} = dma.gba.bus
  dma.gba.apu.apu_catchup_all()
  if bus.sched.cycles + CycleCount(bus.cycles) >=
     min(bus.sched.next_event, dma.gba.apu.apu_next_step()):
    let inside = bus.in_catch_up
    bus.catch_up()
    bus.in_catch_up = inside

proc fifo_handback_read(dma: DMA; channel: int; delta_source: int): bool =
  ## FIFO_CHAIN_GOES_ON, at a sound-FIFO burst's hand-back cycle: a request
  ## landing there takes the next burst's first read (FIFO_HANDBACK_CHAIN);
  ## true when the next lands as that read ends, and the burst goes on.
  let f = channel - 1
  let bus {.cursor.} = dma.gba.bus
  let bit = uint8(1 shl channel)
  let h = bus.sched.cycles + CycleCount(bus.cycles)
  if dma.fifo_chain[f] != 0 or not dma.fifo_request_due(f, h): return false
  dma.busy_until[channel] = h + 1
  dma.fifo_drain()
  if (dma.pending and bit) == 0 or dma.fifo_chain[f] != 1: return false
  dma.pending = dma.pending and not bit
  dma.latch[channel] = bus.read_word(dma.src[channel])
  if bus.sd_tw_active:
    dma.latch[channel] = bus.sd_tw_word(dma.src[channel], dma.latch[channel])
  bus.dma_open_bus = dma.latch[channel]
  dma.src[channel] = uint32(int(dma.src[channel]) + delta_source)
  dma.fifo_chain[f] = 2
  let e = bus.sched.cycles + CycleCount(bus.cycles)
  dma.busy_until[channel] = e
  if not dma.fifo_request_due(f, e): return false
  dma.fifo_drain()
  if (dma.pending and bit) == 0 or dma.fifo_chain[f] != 4: return false
  dma.pending = dma.pending and not bit
  dma.fifo_chain[f] = 0
  dma.busy_until[channel] = high(CycleCount)
  true

proc run_channel(dma: DMA; channel: int; nested: bool) =
  let start_timing   = int(dma.dmacnt_h[channel].start_timing)
  let source_control = int(dma.dmacnt_h[channel].source_control)
  let dest_control   = int(dma.dmacnt_h[channel].dest_control)
  var word_size      = 2 shl int(dma.dmacnt_h[channel].xfer_type)  # 2 or 4
  var len            = int(dma.count[channel])
  if len == 0:
    len = int(DMA_LEN_MASK[channel]) + 1
  var dest_ctrl      = dest_control

  if source_control == 3:  # IncrementReload - prohibited
    echo "Prohibited source address control"

  if start_timing == 3:  # Special
    if channel == 1 or channel == 2:  # FIFO
      len = 4
      word_size = 4
      dest_ctrl = 2  # Fixed
    elif channel == 3:
      discard  # video capture: programmed length/size, one burst per line
    else:
      echo "Prohibited special dma"

  # A gamepak ROM source gives successive data whatever the source control
  # bits say: after a burst's first read its accesses are sequential, and
  # on those the cartridge counts up from the address it latched (GBATEK,
  # "GBA Cartridge ROM"). SRAM is not affected. The burst's own address
  # (`ctl_src` below) still moves as programmed, and picks the memory and
  # the timing of each read.
  let src_page = bits_range(dma.src[channel], 24, 27)
  let src_in_rom = src_page >= 0x8 and src_page <= 0xD
  let delta_source = if src_in_rom: word_size
                     else: dma_addr_delta(source_control, word_size)
  let delta_ctl = dma_addr_delta(source_control, word_size)
  let delta_dest   = dma_addr_delta(dest_ctrl,  word_size)

  when defined(itrace):
    block:
      let now = int64(dma.gba.scheduler.cycles) + int64(dma.gba.bus.cycles)
      itl("DMA" & $channel & " GRANT t=" & $now & " dot=" & $(now - dma.gba.ppu.line_start_cycle) &
          " src=" & toHex(dma.src[channel], 8) & " dst=" & toHex(dma.dst[channel], 8) &
          " len=" & $len & " ws=" & $word_size)
  when defined(pftrace):
    pft_dma = pft_dma or pft_on
    pft("DMA" & $channel & " GRANT sched=" & $dma.gba.scheduler.cycles &
        " busc=" & $dma.gba.bus.cycles & " rfs=" & $dma.gba.bus.rom_free_since &
        " hot=" & $dma.gba.bus.rom_hot & " src=" & toHex(dma.src[channel], 8) &
        " dst=" & toHex(dma.dst[channel], 8) & " len=" & $len & " ws=" & $word_size)

  when defined(dmacount):
    if start_timing == 2: hdma_grants[channel] += 1
  when defined(hdmalog):
    if start_timing == 2:
      stderr.writeLine("HDMA ch" & $channel & " vcount=" & $dma.gba.ppu.vcount &
        " cyc=" & $dma.gba.bus.sched.cycles & " pc=" & toHex(dma.gba.cpu.r[15], 8))
  # Handlers and catch-up run an event at its own cycle, so this is the
  # cycle the burst was requested at (read_open_bus_value).
  dma.gba.bus.dma_request_at =
    if dma.gba.bus.dma_deferred: dma.gba.bus.dma_deferred_from
    else: dma.gba.bus.sched.cycles
  # FIFO_OBUS_TAKEOVER: a sound-FIFO request takes the bus a cycle before its
  # event (defer_fifo_request)
  when FIFO_OBUS_TAKEOVER:
    if start_timing == 3 and (channel == 1 or channel == 2):
      dma.gba.bus.dma_request_at -= 1
  dma.gba.bus.dma_deferred = false
  dma.gba.bus.dma_has_run = true
  inc dma.gba.dma_bursts
  when WL_QUIET_EVENTS: dma.gba.wl_unsafe = true
  when DMA_READS_CPU_BUS:
    # A load that began after the request came second: the burst went first
    dma.gba.bus.dma_bus_req =
      if start_timing == 0 and IMM_IDLE_GRANT: min(dma.gba.bus.dma_request_at, dma.gba.bus.imm_at)
      else: dma.gba.bus.dma_request_at
    when DMA_SEES_REFILL_FETCH:
      dma.gba.bus.dma_bus_tail =
        if nested or dma.gba.bus.in_catch_up: 0 else: int(dma.gba.scheduler.tick_left)
    # and one the CPU has moved on from (its internal cycle is the most a
    # load leaves between its data and the next fetch) is not on the bus
    if not nested and dma.gba.bus.load_size != 0 and
       dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles) > dma.gba.bus.load_end + 1:
      dma.gba.bus.load_size = 0
  # The cycle the ROM bus changes hands, before burst cycles are charged;
  # the prefetch hand-off (bus.rom_access_cycles) counts from here. Its
  # phase was pinned with two lead cycles; keep that origin.
  dma.gba.bus.dma_grant_now =
    dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles) - CycleCount(2 - DMA_LEAD_CYCLES)
  dma.gba.bus.dma_first_rom = true

  # CPU->DMA bus hand-off cost (mGBA suite DMA timing tests). A channel that
  # preempts another mid-burst pays nothing: the bus never returns to the
  # CPU (AGS aging cartridge DMA priority test). FIFO_HANDBACK_CHAIN's read
  # and the rest of its burst start with the bus already the DMA's.
  let fifo_burst = start_timing == 3 and (channel == 1 or channel == 2)
  let chain_read = FIFO_HANDBACK_CHAIN and fifo_burst and
                   dma.fifo_chain[channel - 1] in {1'u8, 3'u8}
  let resumed = FIFO_HANDBACK_CHAIN and fifo_burst and dma.fifo_chain[channel - 1] in {2'u8, 4'u8}
  if not nested:
    if dma.chained: dma.chained = false
    elif not (chain_read or resumed): dma.gba.bus.add_cycles(DMA_LEAD_CYCLES)

  dma.gba.bus.dma_active = true
  dma.busy_until[channel] = high(CycleCount)
  when DMA_READS_CPU_BUS:
    # A nested burst finds the outer one's word on the bus, and so does one
    # that follows another with the CPU kept off the bus between them
    # (DMA_BUS_BACK_TO_BACK) or halted since (DMA_BUS_WHILE_HALTED)
    if not nested:
      dma.gba.bus.dma_bus_fresh =
        not ((DMA_BUS_BACK_TO_BACK or DMA_BUS_WHILE_HALTED) and dma.gba.bus.dma_bus_kept)
  # start both burst trackers cold, but for a read chained onto the burst
  # before, which never let go of the bus (FIFO_HANDBACK_CHAIN)
  if chain_read:
    dma.gba.bus.rom_next_addr = dma.fifo_rom_next[channel - 1]
    dma.gba.bus.rom_next_addr2 = 1
  else:
    dma.gba.bus.rom_next_addr = 1
    dma.gba.bus.rom_next_addr2 = 1
  dma.gba.bus.rom_skew = 0
  dma.gba.bus.rom_skew2 = 0

  # Drain events mid-burst only when a higher-priority channel is armed on
  # a hardware trigger; otherwise they dispatch after the burst (mGBA suite
  # timing depends on it).
  var preemptible = false
  for ch2 in 0 ..< channel:
    if dma.dmacnt_h[ch2].enable and dma.dmacnt_h[ch2].start_timing != 0:
      preemptible = true
      break

  template preempt_point() =
    # Handlers only latch requests, so a higher-priority channel is granted
    # here and runs nested via run_pending while this loop's locals hold our
    # progress.
    if preemptible:
      let bus {.cursor.} = dma.gba.bus
      # The PSG waveform deadlines are not in evbuf (gba/apu.nim) but must
      # gate the drain, or scheduler.cycles lags and schedule() anchors early.
      dma.gba.apu.apu_catchup_all()
      if bus.sched.cycles + CycleCount(bus.cycles) >=
         min(bus.sched.next_event, dma.gba.apu.apu_next_step()):
        bus.catch_up()
      if dma.pending != 0:
        dma.run_pending()

  when DMA_READS_CPU_BUS:
    let touches_iwram = bits_range(dma.src[channel], 24, 27) == 3 or
                        bits_range(dma.dst[channel], 24, 27) == 3
  var ctl_src = dma.src[channel]
  var src_break = false   # the read before was of a block's last unit
  var first_xfer = 0
  when FIFO_HANDBACK_CHAIN:
    if chain_read:
      # The next burst's first read, on the bus the last one kept; its write
      # waits for the FIFO's next request (the hand-back after it was charged
      # with the burst before)
      dma.latch[channel] = dma.gba.bus.read_word(dma.src[channel])
      if dma.gba.bus.sd_tw_active:
        dma.latch[channel] = dma.gba.bus.sd_tw_word(dma.src[channel], dma.latch[channel])
      dma.gba.bus.dma_open_bus = dma.latch[channel]
      dma.src[channel] = uint32(int(dma.src[channel]) + delta_source)
      dma.fifo_chain[channel - 1] = 2
      dma.busy_until[channel] = dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles)
      return
    if resumed:
      # The word read in that hand-back goes first: its write alone
      when FIFO_HELD_WORD_LOST:
        let kept = dma.gba.apu.dma_channels.sizes[channel - 1]
      dma.gba.bus.write_word(dma.dst[channel], dma.latch[channel])
      when FIFO_HELD_WORD_LOST:
        dma.gba.apu.dma_channels.sizes[channel - 1] = kept
      when FIFO_LEVEL_AT_OVERFLOW:
        dma.fifo_word_at[channel - 1][0] =
          dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles)
      dma.dst[channel] = uint32(int(dma.dst[channel]) + delta_dest)
      dma.fifo_chain[channel - 1] = 0
      first_xfer = 1
  # FIFO_LEVEL_AT_OVERFLOW stamps each word a sound-FIFO burst writes; the
  # loop is instantiated twice so no other burst pays for the test
  template transfers(stamp: static bool) =
    for xfer in first_xfer ..< len:
      when not DMA_PREEMPT_AFTER_READ: preempt_point()
      # A source that started in the gamepak and has moved out of it reads
      # the memory its own address names
      let ctl_region = bits_range(ctl_src, 24, 27)
      let ctl_in_rom = ctl_region >= 0x8 and ctl_region <= 0xD and ctl_src < 0x10000000'u32
      let src_addr = if src_in_rom and not ctl_in_rom: ctl_src else: dma.src[channel]
      if src_break:
        let bus {.cursor.} = dma.gba.bus
        if bus.rom_next_addr == src_addr: bus.rom_next_addr = 1
        elif bus.rom_next_addr2 == src_addr: bus.rom_next_addr2 = 1
      src_break = DMA_ROM_BOUNDARY and ctl_in_rom and
                  (ctl_src and 0x1FFFF'u32) >= uint32(0x20000 - word_size)
      ctl_src = uint32(int(ctl_src) + delta_ctl)
      # TODO: deny-list; misses unmapped gaps such as 0x00004000-0x01FFFFFF.
      let src_region = bits_range(src_addr, 24, 27)
      let src_accessible = src_region != 0x0 and src_region != 0x1 and src_addr < 0x10000000'u32
      # Only DMA3 can write the gamepak bus; channels 0-2 drop such writes
      # (no bus access, no redirect). See DMA_DST_MASK.
      let dst_writable = channel == 3 or dma.dst[channel] < 0x08000000'u32
      # A source the DMA cannot read (BIOS, unmapped) still costs its read
      # cycle; the latch keeps its value. 0 or 2 cycles fail alyosha
      # Interactions (Internal_Cycle_DMA_Mul).
      if not src_accessible: dma.gba.bus.add_cycles(1)
      if word_size == 4:
        if src_accessible:
          dma.latch[channel] = dma.gba.bus.read_word(src_addr)
          if src_region >= 0x8 and src_region <= 0xD and dma.gba.bus.rom_skew != 0:
            # the cartridge's count is not at this address (rom_access_cycles)
            dma.latch[channel] = dma.gba.bus.read_word_internal(src_addr + dma.gba.bus.rom_skew)
          if dma.gba.bus.sd_tw_active and start_timing == 3:
            # a sound FIFO DMA during an HLE SoundDriverMain pass (bus.nim)
            dma.latch[channel] = dma.gba.bus.sd_tw_word(src_addr, dma.latch[channel])
        when DMA_PREEMPT_AFTER_READ: preempt_point()
        # a burst gone on writes on the FIFO's level of its cycle
        when stamp and FIFO_CHAIN_GOES_ON:
          if went_on: dma.fifo_drain()
        if dst_writable:
          dma.gba.bus.write_word(dma.dst[channel], dma.latch[channel])
        when stamp:
          dma.fifo_word_at[channel - 1][xfer] =
            dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles)
      else:
        if src_accessible:
          var half = uint32(dma.gba.bus.read_half(src_addr))
          if src_region >= 0x8 and src_region <= 0xD and dma.gba.bus.rom_skew != 0:
            half = uint32(dma.gba.bus.read_half_internal(src_addr + dma.gba.bus.rom_skew))
          dma.latch[channel] = half or (half shl 16)
        when DMA_PREEMPT_AFTER_READ: preempt_point()
        if dst_writable:
          # The whole latch is driven; the store takes the half the
          # destination's address bit 1 names. They differ only when a
          # 32-bit transfer filled the latch and this read could not
          # (nba-emu hw-test dma/latch).
          dma.gba.bus.write_half(dma.dst[channel],
            uint16(dma.latch[channel] shr ((dma.dst[channel] and 2) * 8)))
      # The moved word stays on the data bus for open-bus reads (Bus.dma_open_bus).
      dma.gba.bus.dma_open_bus = dma.latch[channel]
      when DMA_READS_CPU_BUS:
        dma.gba.bus.dma_bus_fresh = false
        if touches_iwram: dma.gba.bus.iwram_latch = dma.latch[channel]
      dma.src[channel] = uint32(int(dma.src[channel]) + delta_source)
      dma.dst[channel] = uint32(int(dma.dst[channel]) + delta_dest)
  var goes_on = true
  var went_on = false
  while goes_on:
    goes_on = false
    when FIFO_LEVEL_AT_OVERFLOW:
      if fifo_burst: transfers(true)
      else: transfers(false)
    else:
      transfers(false)
    when FIFO_CHAIN_GOES_ON:
      if fifo_burst and not nested and dma.fifo_handback_read(channel, delta_source):
        # the read's write, then the other three, with no hand-back between
        dma.gba.bus.write_word(dma.dst[channel], dma.latch[channel])
        when FIFO_LEVEL_AT_OVERFLOW:
          dma.fifo_word_at[channel - 1][0] =
            dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles)
        dma.dst[channel] = uint32(int(dma.dst[channel]) + delta_dest)
        first_xfer = 1
        goes_on = true
        went_on = true

  when FIFO_HANDBACK_CHAIN:
    if fifo_burst: dma.fifo_rom_next[channel - 1] = dma.gba.bus.rom_next_addr

  if not nested and DMA_LEAD_CYCLES < 2:
    if not (DMA_CHAIN and dma.chain_next(channel)):
      if DMA_PENDING_CHAIN and dma.grant_follows(channel):
        dma.chained = true
      else:
        dma.gba.bus.add_cycles(2 - DMA_LEAD_CYCLES)   # the hand-back
  dma.busy_until[channel] = dma.gba.bus.sched.cycles + CycleCount(dma.gba.bus.cycles)

  if start_timing == 3 and (channel == 1 or channel == 2):
    dma.fifo_xfer_cycle[channel] = int64(dma.gba.scheduler.cycles)

  if dest_ctrl == 3:  # IncrementReload
    dma.dst[channel] = dma.dmadad[channel]

  if not dma.dmacnt_h[channel].repeat or start_timing == 0:  # not (repeat && not Immediate)
    dma.dmacnt_h[channel].enable = false
  else:
    # Repeat reloads the count from DMACNT_L.
    dma.count[channel] = dma.dmacnt_l[channel]

  if dma.dmacnt_h[channel].irq_enable:
    let bit = IRQ_DMA_BIT_BASE + channel
    let was_set = (uint16(dma.gba.interrupts.reg_if) and (1'u16 shl bit)) != 0
    dma.gba.interrupts.set_interrupt_flag(bit)
    when DMA_IRQ_FROM_BUS_END:
      # run_pending books the check from where the burst let go of the bus
      # when the CPU was running under it; anything else books it here.
      if nested or dma.gba.cpu.halted:
        dma.gba.interrupts.schedule_raise_check(was_set, IRQ_SYNC_DELAY)
      else:
        dma.irq_after_burst = true
        dma.irq_was_set = was_set
    else:
      dma.gba.interrupts.schedule_raise_check(was_set, IRQ_SYNC_DELAY)

proc run_pending*(dma: DMA) =
  ## Arbitration pump: grants latched requests in priority order (channel 0
  ## highest). Called with `dispatching` false, from the scheduler after an
  ## event dispatch (no burst running) or from a burst's transfer loop after
  ## its drain (nested preemption). A request for a channel >= the burst in
  ## progress waits for the level that granted that burst.
  # DMA_BUS_BACK_TO_BACK: a burst this loop ran kept the CPU off the bus
  # until the next grant here
  var bus_driven = false
  while dma.pending != 0:
    let ch = countTrailingZeroBits(dma.pending)
    if ch >= dma.current_priority:
      break  # waits for the equal/higher-priority burst in progress
    dma.pending = dma.pending and not uint8(1 shl ch)
    # FIFO_DMA_WINDOW: a sound FIFO's grant closes the window its request
    # was made in at the CPU's next internal cycles, which may run under
    # the burst (dma_channels.fifo_window_ahead)
    let fifo_window = (dma.gba.bus.sync_bits and 16) != 0 and (ch == 1 or ch == 2) and
                      dma.dmacnt_h[ch].start_timing == 3
    if fifo_window: dma.gba.bus.sync_bits = dma.gba.bus.sync_bits or 32
    # A burst between request and grant may have rewritten this channel's CNT_H.
    if not dma.dmacnt_h[ch].enable: continue
    # FIFO_GRANT_RECHECK (refuted, off): a request is granted as made. One
    # inside the channel's own burst is dropped at the request instead
    # (FIFO_DROP_BUSY; Densetsu no Sutafi 3 lost ~4% of its stream when such
    # requests were latched).
    if FIFO_GRANT_RECHECK and (ch == 1 or ch == 2) and dma.dmacnt_h[ch].start_timing == 3:
      if dma.gba.apu.dma_channels.sizes[ch - 1] >= 16:
        # a hand-back read not granted at once is not taken later
        if dma.fifo_chain[ch - 1] in {1'u8, 3'u8}: dma.fifo_chain[ch - 1] = 0
        continue
    let saved = dma.current_priority
    dma.current_priority = ch
    let bus {.cursor.} = dma.gba.bus
    var granted_at = bus.sched.cycles + CycleCount(bus.cycles)
    # FIFO_IRQ_CREDIT: a sound-FIFO burst's completion interrupt
    let fifo_irq_credit_kind = (ch == 1 or ch == 2) and dma.dmacnt_h[ch].start_timing == 3
    let fifo_irq_credit = if fifo_irq_credit_kind: FIFO_IRQ_CREDIT else: 0
    # FIFO_CART_CHAIN_LATE: a hand-back read granted after the CPU's gamepak
    # fetch on its cycle was charged came before that fetch on the bus
    let late_chain = FIFO_CART_CHAIN_LATE and (ch == 1 or ch == 2) and
                     dma.fifo_chain[ch - 1] == 3
    let late_next = bus.rom_next_addr
    let late_free = bus.rom_free_since
    when DMA_KEEPS_PREFETCH:
      if saved == 4: bus.rom_cool()
      let cpu_stream = bus.rom_next_addr
      let cpu_free = bus.rom_free_since
    when DMA_BUS_BACK_TO_BACK or DMA_BUS_WHILE_HALTED:
      # ... or nothing has used the bus since the last burst, the CPU
      # having stayed halted (DMA_BUS_WHILE_HALTED)
      bus.dma_bus_kept = (DMA_BUS_BACK_TO_BACK and bus_driven) or
                         (DMA_BUS_WHILE_HALTED and saved == 4 and bus.dma_bus_left and
                          dma.gba.cpu.halted)
      bus_driven = true
    when DMA_PENDING_CHAIN:
      if saved == 4: dma.pending_at_grant = dma.pending
    # FIFO_IRQ_PF_EXTRA: a FIFO burst's end interrupt with the CPU fetching
    # from the gamepak through the prefetcher
    var pf_extra = if fifo_irq_credit_kind and saved == 4 and bus.prefetch_on and
                      bus.fetch_page - 0x8 <= 5 and not dma.gba.cpu.halted:
                     FIFO_IRQ_PF_EXTRA else: 0
    let own_end = dma.busy_until[ch]   # this channel's burst before
    dma.run_channel(ch, nested = saved < 4)
    when DMA_BUS_WHILE_HALTED:
      if saved == 4: bus.dma_bus_left = dma.gba.cpu.halted
    dma.current_priority = saved
    # PF_WAIT_UNDER_BURST: the CPU was waiting on the prefetcher for an
    # opcode when the burst took the bus. A wait begun the cycle before the
    # grant or later ran under the burst (pf_left gives the rest back); one
    # begun that cycle before also gives the cycle back. One begun earlier
    # was FIFO_FETCH_WINDOW's: the grant waited for it.
    var pf_left = 0
    var pf_early = 0      # the stopped cycle the CPU has back
    when PF_WAIT_UNDER_BURST:
      # Measured for a sound-FIFO burst that never touches the gamepak
      # (DMA_KEEPS_PREFETCH); an immediate burst from the CPU's own store is
      # IMM_FETCH_WAIT's.
      if saved == 4 and not dma.gba.cpu.halted and bus.prefetch_on and
         fifo_irq_credit_kind and bus.dma_first_rom and
         bus.pf_wait_from <= granted_at and bus.pf_wait_to >= granted_at and
         # granted in internal cycles, the CPU waits on no opcode (they run
         # under the burst: the FIFO window's idle hand-back)
         bus.idle_until <= granted_at:
        let rest = int(bus.pf_wait_to - granted_at)
        # The wait runs under the burst only as far as the burst lasts (a
        # longer one goes on after it), and only cycles still on the CPU's
        # clock can be given back.
        let held = int(bus.sched.cycles + CycleCount(bus.cycles) - granted_at)
        if bus.pf_wait_from + 1 >= granted_at:
          var back = min(rest, held)
          if bus.pf_wait_from + 1 == granted_at and rest < held:
            # stopped there: the cycle back, and FIFO_IRQ_PF_EXTRA's
            # exception (its request-cycle phase)
            back += 1
            pf_extra = 0
            pf_early = 1
          back = min(back, max(bus.cycles, 0))
          pf_left = -back
        when defined(itrace):
          itl("PFWAIT from=" & $bus.pf_wait_from & " to=" & $bus.pf_wait_to &
              " granted=" & $granted_at & " rest=" & $rest & " adjust=" & $pf_left)
    when DMA_STALLS_IRQ_SYNC:
      # The CPU's interrupt synchroniser runs on the CPU's clock, which
      # stops while a DMA has the bus: an interrupt raised but not yet
      # recognised when the burst began is recognised that much later.
      # AGB SP, payloads/breakram.s: a one-word H-blank DMA (requested 2
      # cycles after the flag) delays a running CPU's H-blank IRQ by 4
      # cycles; a wall-clock delay gives 1. A halted CPU's wake is cpu.nim's.
      if saved == 4 and not dma.gba.cpu.halted:
        # where the burst let go of the bus, before cycles the CPU ran under
        # it are taken back out below
        let burst_end = bus.sched.cycles + CycleCount(bus.cycles)
        var held = burst_end - granted_at
        # When the CPU stopped and started again, if not as the burst did
        var cpu_back = CycleCount(0)
        var cpu_ran = false
        when DMA_ACCESS_WINDOW:
          if (bus.sync_bits and 2) != 0 or fifo_window:
            if bus.idle_until > granted_at or
               (bus.dma_idle_edge and bus.idle_until == granted_at):
              # Granted inside a run of internal cycles: the rest of them ran
              # under the burst (bus.idle_window). A FIFO request that comes
              # due as they end took the bus on the last (defer_fifo_request).
              let free = min(held, max(bus.idle_until - granted_at, CycleCount(1)))
              bus.cycles -= int(free)
              held -= free
              bus.dma_held = 0
            elif FIFO_BACK_TO_BACK_HELD and fifo_irq_credit_kind and granted_at <= bus.dma_end_at + 1 and
                 own_end == bus.dma_end_at:
              # FIFO_BACK_TO_BACK_HELD: taking the bus (a cycle before its
              # event) as the burst before let go, the CPU has finished no
              # access between: what it waits on is unchanged
              if bus.dma_held > 0: bus.dma_held += int(held)
            else:
              bus.dma_held = if bus.dma_before_access: 0 else: int(held)
            bus.dma_end_at = bus.sched.cycles + CycleCount(bus.cycles)
          elif IMM_IDLE_GRANT and dma.dmacnt_h[ch].start_timing == 0 and
               bus.imm_idle_from <= granted_at and granted_at < bus.imm_idle_until:
            # An immediate burst granted inside internal cycles: they ran
            # under it, and the CPU was stopped only from their end.
            let free = min(held, bus.imm_idle_until - granted_at)
            cpu_back = bus.sched.cycles + CycleCount(bus.cycles)
            cpu_ran = true
            bus.cycles -= int(free)
            held -= free
        let intr {.cursor.} = dma.gba.interrupts
        # One raised under the burst counts from its end (raise_synced): the
        # synchroniser starts again with the CPU.
        intr.stall_to = if cpu_ran: cpu_back
                        else: bus.sched.cycles + CycleCount(bus.cycles) - CycleCount(pf_early)
        intr.stall_from = intr.stall_to - held
        # A recognition due before the CPU stopped (inside internal cycles it
        # ran under the burst) is not held back (AGB SP, payloads/dmamulirq.s:
        # a timer IRQ due inside the multiply the burst was granted in is
        # taken after that multiply).
        let stall_start = if DMA_STALL_FROM_CPU_STOP: intr.stall_from else: granted_at
        intr.stall_pushed = bus.sched.delay_pending(etInterrupts, stall_start, held)
        if intr.pipe_raised != 0 and intr.pipe_at >= stall_start:
          # Raised under this burst and drained at a transfer boundary before
          # this span was known, so raise_synced booked a plain
          # IRQ_SYNC_DELAY; count it from the burst's end instead. Pushing it
          # back by the whole burst holds a stale IE & IF sample: if another
          # interrupt acknowledged the bits meanwhile, an IRQ arrives with
          # IE & IF zero (Boktai 2: solar-sensor timer overflow inside a DMA3
          # copy, then an H-blank IRQ; the handler called a null vector).
          let due = max(intr.pipe_at + CycleCount(IRQ_SYNC_DELAY),
                        intr.stall_to + CycleCount(IRQ_SYNC_DELAY - UNDER_BURST_CREDIT))
          intr.pipe_due = due
          intr.schedule_interrupt_check(
            if due > bus.sched.cycles: int(due - bus.sched.cycles) else: 0)
        elif intr.pipe_raised != 0 and intr.pipe_due > stall_start:
          intr.pipe_due += held
        if intr.pipe_raised != 0 and bus.sched.pending_at(etInterrupts) > intr.pipe_due:
          # The raise's own check was drained inside the burst
          # (preempt_point), leaving delay_pending nothing to move. Without a
          # check at pipe_due nothing recognises it until another source books
          # one (Famicom Mini Nazo no Murasamejou: a timer 1 IRQ waited 39,272
          # cycles with IME, CPSR.I and IE open; docs/dev/playtest-bugs.md §100).
          # Due before the CPU stopped, it is taken at the first boundary
          # after the burst.
          intr.schedule_interrupt_check(
            if intr.pipe_due > bus.sched.cycles: int(intr.pipe_due - bus.sched.cycles) else: 0)
        when DMA_IRQ_FROM_BUS_END:
          if dma.irq_after_burst:
            dma.irq_after_burst = false
            let ahead = if burst_end > bus.sched.cycles: int(burst_end - bus.sched.cycles) else: 0
            intr.schedule_raise_check(dma.irq_was_set,
                                      ahead + pf_extra + IRQ_SYNC_DELAY - fifo_irq_credit)
    when DMA_IRQ_FROM_BUS_END:
      if dma.irq_after_burst:
        dma.irq_after_burst = false
        dma.gba.interrupts.schedule_raise_check(dma.irq_was_set, IRQ_SYNC_DELAY - fifo_irq_credit)
    when PF_WAIT_UNDER_BURST:
      if pf_left != 0: bus.cycles += pf_left
      bus.pf_wait_to = 0
    if saved == 4:
      bus.dma_stall_total += int64(bus.sched.cycles + CycleCount(bus.cycles) - granted_at)
    # The CPU (or a paused outer burst) resumes with a nonsequential access.
    bus.dma_active = saved < 4
    when defined(itrace):
      block:
        let now = int64(bus.sched.cycles) + int64(bus.cycles)
        itl("DMA" & $ch & " END t=" & $now & " dot=" & $(now - dma.gba.ppu.line_start_cycle))
    when defined(pftrace):
      pft("DMA" & $ch & " END sched=" & $bus.sched.cycles & " busc=" & $bus.cycles &
          " rfs=" & $bus.rom_free_since & " hot=" & $bus.rom_hot)
    bus.rom_next_addr = 1
    bus.rom_next_addr2 = 1
    if late_chain:
      # ... so the CPU's stream goes on behind it
      bus.rom_next_addr = late_next
      bus.rom_free_since = late_free + (bus.sched.cycles + CycleCount(bus.cycles) - granted_at)
    when DMA_KEEPS_PREFETCH:
      if saved == 4 and bus.prefetch_on and bus.dma_first_rom and cpu_stream != 1:
        bus.rom_next_addr = cpu_stream
        bus.rom_free_since = cpu_free
  dma.gba.bus.dma_before_access = false
  dma.gba.bus.dma_idle_edge = false
