## The 3D engine as the rest of the DS sees it: the GXFIFO (0x4000400,
## packed commands) and command ports (0x4000440-0x40005CC), GXSTAT
## 0x4000600 and the FIFO IRQ, RAM_COUNT and the test/matrix result
## registers, DISP3DCNT 0x4000060 and the render registers
## 0x4000320-0x40003BF. geometry.nim runs the commands, render.nim draws.
##
## Output, for engine A's BG0 (and capture): call `render_line(y)` for each
## visible line; it fills `line` with 256 pixels, each
##   bits 0-5 red, 8-13 green, 16-21 blue (6-bit), bits 24-28 alpha (0..31),
## alpha 0 = transparent (`to_bgr555` drops to 15-bit colour).
##
## Render timing (GBATEK "DS 3D Overview" / "RDLINES_COUNT"): rendering
## starts at line 214 into a 48-line cache, 48 lines ahead of the display,
## with the render registers live ("not swapped ... must be kept intact
## during rendering"). So lines 0-47 are drawn at line 214 and line y >= 48
## when the display takes line y - 48 (at its start). `due_lines` says how
## many lines are drawn by a given time; a write that changes a render
## register (DISP3DCNT, 0x4000330-0x40003BF) first finishes the lines due
## with the old value. The rasteriser itself is whole-frame: the lines come
## from a full render (`ren.color`), redone when a register has changed since
## (docs/nds/accuracy.md).
##
## Timing (docs/nds/3d-timing.md): each command takes GBATEK's cycles
## ("DS 3D Geometry Commands", 33.51 MHz units) from the moment it starts,
## which is when the engine is free and all its parameters are in; its
## effect (matrices, polygons, test results, the stack level) is applied
## at that start and GXSTAT shows it busy until the end (bit 0 for the
## tests, bit 14 for MTX_PUSH/POP, bit 27 for anything). The engine runs
## lazily: `catch_up(t)` starts every command whose start time has come,
## called before anything observes the engine. SWAP_BUFFERS holds the
## engine until V-blank (`on_vblank`), then 392 cycles. A write that finds
## PIPE + FIFO full (260 entries) sets `stall_until`, the time the next
## command leaves the FIFO; the bus holds the writer (and the ARM7) until
## then. Without a scheduler (`sched` nil, the unit tests) every command
## takes no time.
##
## For DMA mode 7 (GX FIFO, the system side): start a 112-word burst
## whenever `fifo_wants_dma` (FIFO less than half full) holds; write the
## words to 0x4000400. `wake_at` says when the FIFO next drops below half
## (or empties) so the machine can schedule that.
## For the FIFO IRQ (IF bit 21, level-triggered): `update_irq` re-raises it
## while the GXSTAT 30-31 condition holds; it runs on every FIFO change and
## should also run after an IF acknowledge.
##
## The renderer's per-line budget (RDLINES_COUNT, DISP3DCNT.12) comes from
## render.nim's line costs at each frame's render, latched at V-blank.

import std/[deques, importutils, math]
import ../mem/vram
import ../io/irq
import ../sched
import geometry, render, gpuexport
import ../quirky

export geometry.Vertex, geometry.Polygon, render.Renderer

# No proc here raises on purpose; `quirky` drops the error-flag test
# after every call (docs/nds/perf.md, "Error-flag checks").
{.push quirky: nds_quirky.}

type
  FifoEntry = object
    cmd: uint8
    param: uint32
    at: int64                     ## master cycle it entered the PIPE/FIFO

  Gpu3d* = ref object
    geo*: Geometry
    ren*: Renderer
    vram {.cursor.}: Vram
    irq {.cursor.}: IrqCtl
    sched* {.cursor.}: NdsScheduler   ## the clock; nil = untimed (unit tests)
    disp3dcnt*: uint32
    irq_mode: uint32              ## GXSTAT 30-31
    fifo: Deque[FifoEntry]        ## PIPE (first 4) + FIFO, oldest first
    pk_cmds: uint32               ## packed command bytes still to issue
    pk_cmd: uint8                 ## packed command taking parameters
    pk_left: int                  ## its parameter words still to come
    ex_params: array[32, uint32]
    cur_cmd: uint8                ## the command started last...
    cur_end*: int64               ## ...and when the engine is free again
    stall_until*: int64           ## a full FIFO holds its writer until then
    next_vblank*: int64           ## start of the next line 192 (set by the machine)
    swap_pending*: bool           ## SWAP_BUFFERS waiting for V-blank
    swap_req: uint32              ## its parameter
    geo_param: uint32             ## swap parameter for the buffer being filled
    ren_param: uint32             ## ...and for the buffer being drawn
    polys*: seq[Polygon]          ## the rendering side of Polygon/Vertex RAM
    verts*: seq[Vertex]
    rendered: bool
    reuse_on*: bool               ## reuse an unchanged frame (DINGBAT_NDS_NO_SKIP=1 clears it)
    reuse_ok: bool                ## the last_* fields describe what `ren` holds
    reused*: int                  ## frames reused so far (a statistic)
    last_gen: uint64              ## vram.tex_gen, DISP3DCNT, swap parameter,
    last_disp3dcnt, last_param: uint32  ## render registers and buffers the
    last_regs: array[40, uint32]  ## last real render drew
    last_polys: seq[Polygon]
    last_verts: seq[Vertex]
    last_is_cur: bool             ## polys/verts are the very lists the last render drew
    last_hpos: seq[array[2, int32]]  ## HD: the drawn list's sub-dot positions (as last_verts)
                                  ## (last_polys/verts hold them only from the next swap)
    rdlines: uint32               ## RDLINES_COUNT of the last frame
    underflow_next: bool          ## the frame being shown runs out of lines
    line*: array[256, uint32]     ## 0 alpha = transparent
    render_t0*: int64             ## master cycle of the line 214 this frame's rendering started at
    done_lines*: int              ## lines 0 ..< done_lines of `frame` are drawn
    scratch_ok: bool              ## ren.color is a full render with the current registers + lists
    frame*: array[256 * 192, uint32]  ## the frame as drawn line by line (what BG0 shows)
    # HD rendering (docs/nds/hd3d.md): the same scene drawn again at a
    # multiple of the resolution, for the display only; none of it is
    # machine state, and with hd_scale 1 none of it runs
    hd_scale*: int                ## 1 = off; 2..4: also draw at 256N x 192N
    hpos: seq[array[2, int32]]    ## the drawn list's positions in 1/HD_SUB dots (geometry.hpos)
    hd_verts: seq[Vertex]         ## verts placed at hd_scale
    hd2: RendererOf[2]
    hd3: RendererOf[3]
    hd4: RendererOf[4]
    hd_frame*: seq[uint32]        ## `frame` at hd_scale (256N x 192N), drawn line by line
    # host-GPU rendering (docs/nds/gpu3d.md): the scene each render draws,
    # exported for a renderer outside the core; display only, as HD
    gpu_on*: bool
    gpu_scene*: seq[uint32]       ## gpuexport's scene words: the frame's first render
    gpu_last: seq[uint32]         ## the last render's (any part)
    gpu_gen*: uint32              ## new with every scene exported (`scene_serial`)
    gpu_tex*, gpu_pal*: seq[uint8]  ## texture / palette slot images
    gpu_tex_ver*: uint32          ## new whenever the images are rebuilt (`tex_serial`)
    gpu_tex_gen: uint64           ## vram.tex_gen the images hold
    # a render-register write mid-frame renders again for the lines still
    # to come (draw_lines): those renders, each with the first line it gives
    gpu_late*: seq[seq[uint32]]
    gpu_late_line*: seq[int]
    gpu_late_frame*: int          ## the exported frame they belong to
    gpu_frame*: int               ## frames exported so far (Gpu.gpu_frames)
    # The skip (docs/nds/gpu3d.md): with the host GPU drawing the picture,
    # a frame whose dots nothing on the machine reads (no display capture)
    # is not rasterised; its line costs still are (render_costs), so
    # RDLINES and the underflow flag come out as drawn
    gpu_skip*: bool               ## the setting
    px_need*: bool                ## this frame's dots may be read: set at line 0 (Gpu), true until then
    px_ok: bool                   ## ren.color holds the last real render's dots (not just its costs)
    cost_fits*: int               ## skipped renders whose costs a bound settled (a statistic)
    gpu_idle*: bool               ## the GPU sits this frame out (Gpu.gpu_cpu, the handback): no export
    gpu_owed: bool                ## a render went unexported: the next export is a full one

const
  RENDER_START_LINE = 214   ## GBATEK "RDLINES_COUNT": rendering starts in scanline 214
  CACHE_LINES = 48          ## ... into a 48-line cache; output begins after line 262

proc new_gpu3d*(vram: Vram; irq: IrqCtl): Gpu3d =
  # at power-on (line 0) the first frame counts as started 49 lines ago
  Gpu3d(geo: new_geometry(), ren: new_renderer(), vram: vram, irq: irq,
        fifo: initDeque[FifoEntry](512), rdlines: 46, hd_scale: 1, px_need: true,
        render_t0: -int64(LINES - RENDER_START_LINE) * LINE_CYCLES)

proc to_bgr555*(p: uint32): uint16 {.inline.} =
  ## A 3D pixel's colour as the 2D engines' 15-bit BGR.
  uint16(((p shr 1) and 0x1F) or (((p shr 9) and 0x1F) shl 5) or (((p shr 17) and 0x1F) shl 10))

proc alpha5*(p: uint32): uint32 {.inline.} = (p shr 24) and 31

# ---------------------------------------------------------------------------
# FIFO and command timing

const
  PIPE = 4          ## entries held in the PIPE ahead of the FIFO (GBATEK "DS 3D Geometry Commands")
  FIFO_SIZE = 256
  NEVER = high(int64)

  ## Bus cycles (33.51 MHz) per command, GBATEK "DS 3D Geometry Commands".
  ## NORMAL's 9..12 and the mode-2 extra are added in `cmd_cycles`.
  CMD_CYCLES: array[256, int16] = block:
    var c: array[256, int16]
    for (id, n) in [(0x10, 1), (0x11, 17), (0x12, 36), (0x13, 17), (0x14, 36), (0x15, 19),
                    (0x16, 34), (0x17, 30), (0x18, 35), (0x19, 31), (0x1A, 28), (0x1B, 22),
                    (0x1C, 22), (0x20, 1), (0x21, 9), (0x22, 1), (0x23, 9), (0x24, 8),
                    (0x25, 8), (0x26, 8), (0x27, 8), (0x28, 8), (0x29, 1), (0x2A, 1),
                    (0x2B, 1), (0x30, 4), (0x31, 4), (0x32, 6), (0x33, 1), (0x34, 32),
                    (0x40, 1), (0x41, 1), (0x50, 392), (0x60, 1), (0x70, 103), (0x71, 9),
                    (0x72, 5)]:
      c[id] = int16(n)
    c
  SWAP_CYCLES = 392   ## SWAP_BUFFERS after the V-blank it waited for

proc cmd_cycles(g: Gpu3d; cmd: uint8; mode: int; attr: uint32): int64 =
  ## Master cycles (2 per bus cycle) `cmd` keeps the engine busy, given the
  ## matrix mode and the polygon attributes latched by BEGIN_VTXS.
  if g.sched == nil: return 0
  var n = int64(CMD_CYCLES[cmd])
  case cmd
  of 0x18, 0x19, 0x1A, 0x1C:
    # "In MTX_MODE=2 (Simultaneous Set), MTX_MULT/TRANS take additional 30
    # cycles" (GBATEK; MTX_SCALE has no asterisk and pays none:
    # 3d_timing_cmds SCAL on the reference runs, docs/dev/oracles.md)
    if mode == 2: n += 30
  of 0x21:
    # NORMAL: 9..12 for 0..4 lights per GBATEK, which leaves open which
    # counts share a value: 9, 9, 10, 11, 12 (3d_timing_cmds NRM on the
    # reference runs, docs/dev/oracles.md)
    var lights = 0
    for i in 0..3:
      if (attr and (1'u32 shl i)) != 0: inc lights
    n += max(0, lights - 1)
  else: discard
  2 * n

proc now(g: Gpu3d): int64 {.inline.} =
  if g.sched == nil: 0'i64 else: g.sched.now

proc write_time(g: Gpu3d): int64 {.inline.} =
  ## When a write lands: now, or later while a burst of writes (a DMA block)
  ## is held by a full FIFO.
  max(g.now(), g.stall_until)

# std/deques' `len` is not inline and its `[]` checks the index against it,
# a call per look: the queue walks below read the ring directly
privateAccess(Deque)

template qlen(g: Gpu3d): int = int(g.fifo.tail - g.fifo.head)

template qat(g: Gpu3d; i: int): FifoEntry =
  g.fifo.data[int((g.fifo.head + uint(i)) and uint(g.fifo.data.len - 1))]

proc fifo_level(g: Gpu3d): int {.inline.} =
  ## FIFO entries as GXSTAT counts them: the first PIPE entries queued
  ## behind a stalled command sit in the PIPE, not the FIFO (3d_status on the
  ## reference runs, docs/dev/oracles.md: 40 queued behind SWAP_BUFFERS read
  ## as 36)
  min(FIFO_SIZE, max(0, g.qlen - PIPE))

proc fifo_wants_dma*(g: Gpu3d): bool {.inline.} = g.fifo_level < 128

proc fifo_irq_mode*(g: Gpu3d): uint32 {.inline.} = g.irq_mode   ## GXSTAT 30-31

proc run_command(g: Gpu3d; cmd: uint8; start: int64) =
  let geo {.cursor.} = g.geo
  g.cur_cmd = cmd
  g.cur_end = start + g.cmd_cycles(cmd, geo.mode, geo.attr)
  if cmd == 0x50:
    # SWAP_BUFFERS: the engine halts until V-blank (its cycles count from there)
    g.swap_pending = true
    g.swap_req = g.ex_params[0] and 3
    g.cur_end = start
  else:
    geo.execute(cmd, g.ex_params.toOpenArray(0, max(0, int(CMD_PARAMS[cmd]) - 1)))

proc catch_up*(g: Gpu3d; t: int64) =
  ## Start every command whose start time is at or before `t`: the engine
  ## is free and its last parameter has arrived.
  while not g.swap_pending and g.qlen > 0:
    let cmd = g.qat(0).cmd
    let n = max(1, int(CMD_PARAMS[cmd]))
    if g.qlen < n: return
    let start = max(g.cur_end, g.qat(n - 1).at)
    if start > t: return
    for i in 0 ..< n: g.ex_params[i] = g.fifo.popFirst().param
    g.run_command(cmd, start)

proc wake_at*(g: Gpu3d; below: int): int64 =
  ## When the FIFO count next drops below `below`, assuming no more writes
  ## (NEVER if it is below already, or waits on a swap or an incomplete
  ## command first). Commands leave the FIFO as they start, so this walks
  ## the queue's start times.
  if g.fifo_level < below: return NEVER
  if g.swap_pending: return NEVER
  var t = g.cur_end
  var i = 0
  var left = g.qlen
  while i < g.qlen:
    let cmd = g.qat(i).cmd
    let n = max(1, int(CMD_PARAMS[cmd]))
    if i + n > g.qlen: return NEVER
    let start = max(t, g.qat(i + n - 1).at)
    left -= n
    if min(FIFO_SIZE, max(0, left - PIPE)) < below: return start
    if cmd == 0x50: return NEVER
    t = start + g.cmd_cycles(cmd, g.geo.mode, g.geo.attr)
    i += n
  NEVER

proc raise_level_irq(g: Gpu3d) {.inline.} =
  ## IF.21 if the selected condition holds now (the engine caught up).
  if g.irq == nil: return
  case g.irq_mode
  of 1: (if g.fifo_level < 128: g.irq.raise_irq(irqGxFifo))
  of 2: (if g.fifo_level == 0: g.irq.raise_irq(irqGxFifo))
  else: discard

proc update_irq*(g: Gpu3d) =
  ## IF.21 is set as long as the selected condition holds.
  if g.irq == nil or g.irq_mode == 0: return
  g.catch_up(g.now())
  g.raise_level_irq()

proc push(g: Gpu3d; cmd: uint8; param: uint32) =
  var t = g.write_time()
  g.catch_up(t)
  if g.sched != nil and g.qlen >= FIFO_SIZE + PIPE:
    # FIFO full: "the STR opcode gets freezed" until the next command
    # leaves the FIFO (GBATEK "Sending Commands by Ports"); behind a pending
    # swap that is V-blank + the swap's 392 cycles
    t = if g.swap_pending: max(t, g.next_vblank + 2 * SWAP_CYCLES)
        else: max(t, g.cur_end)
    g.stall_until = t
    g.catch_up(t)
  g.fifo.addLast(FifoEntry(cmd: cmd, param: param, at: t))
  g.catch_up(t)
  # update_irq, whose catch_up to now (<= t) would find nothing to start
  g.raise_level_irq()

proc next_packed(g: Gpu3d) =
  ## Issue the packed word's parameterless commands up to the next one that
  ## takes parameters (NOPs and invalid IDs take none and are dropped).
  while g.pk_cmds != 0:
    let c = uint8(g.pk_cmds and 0xFF)
    g.pk_cmds = g.pk_cmds shr 8
    let n = CMD_PARAMS[c]
    if c == 0 or n < 0: continue
    if n == 0:
      g.push(c, 0)
      continue
    g.pk_cmd = c
    g.pk_left = int(n)
    return

proc write_gxfifo(g: Gpu3d; v: uint32) =
  if g.pk_left > 0:
    g.push(g.pk_cmd, v)
    dec g.pk_left
    if g.pk_left == 0: g.next_packed()
  else:
    g.pk_cmds = v
    g.next_packed()

# ---------------------------------------------------------------------------
# Registers (offset = address - 0x4000000, aligned words with a byte mask)

proc gxstat(g: Gpu3d): uint32 =
  let geo {.cursor.} = g.geo
  let t = g.now()
  g.catch_up(t)
  let running = t < g.cur_end
  let busy = running or g.qlen > 0 or g.swap_pending or g.pk_left > 0
  # bit 0 while a test runs or waits in the queue (Golden Sun: Dark Dawn
  # polls it right after writing BOX_TEST behind a matrix load; 3d_timing_cmds
  # QUE, docs/dev/oracles.md), bit 14 while a push/pop runs (GBATEK);
  # MTX_STORE/RESTORE are not stack-busy (3d_timing_cmds MID on the
  # reference runs, docs/dev/oracles.md)
  var testing = running and g.cur_cmd in 0x70'u8..0x72'u8
  if not testing:
    var i = 0
    while i < g.qlen:
      let cmd = g.qat(i).cmd
      if cmd in 0x70'u8..0x72'u8: (testing = true; break)
      i += max(1, int(CMD_PARAMS[cmd]))
  let stacking = running and g.cur_cmd in 0x11'u8..0x12'u8
  result = (if testing: 1'u32 else: 0) or (if geo.box_result: 2'u32 else: 0) or
           (uint32(geo.pos_sp and 31) shl 8) or (uint32(geo.proj_sp and 1) shl 13) or
           (if stacking: 0x4000'u32 else: 0) or
           (if geo.stack_error: 0x8000'u32 else: 0) or
           (uint32(g.fifo_level()) shl 16) or
           (if g.fifo_level < 128: 1'u32 shl 25 else: 0) or
           (if g.fifo_level == 0: 1'u32 shl 26 else: 0) or
           (if busy: 1'u32 shl 27 else: 0) or (g.irq_mode shl 30)

proc read_reg*(g: Gpu3d; offset: uint32): uint32 =
  let geo {.cursor.} = g.geo
  if offset >= 0x600: g.catch_up(g.now())
  case offset
  of 0x060:
    g.catch_up(g.now())
    g.disp3dcnt or (if geo.overflow: 0x2000'u32 else: 0)
  of 0x320: g.rdlines
  of 0x600: g.gxstat()
  of 0x604: uint32(geo.polys.len) or (uint32(geo.vram_count) shl 16)
  of 0x620 .. 0x62C: cast[uint32](geo.pos_result[(offset - 0x620) shr 2])
  of 0x630:
    uint32(cast[uint16](geo.vec_result[0])) or (uint32(cast[uint16](geo.vec_result[1])) shl 16)
  of 0x634: uint32(cast[uint16](geo.vec_result[2]))
  of 0x640 .. 0x67C: cast[uint32](geo.clip[(offset - 0x640) shr 2])
  of 0x680 .. 0x6A0:
    let k = int((offset - 0x680) shr 2)
    cast[uint32](geo.vec[(k div 3) * 4 + k mod 3])
  else: 0

proc render_frame*(g: Gpu3d)

proc due_lines(g: Gpu3d; t: int64): int =
  ## How many lines of the frame being rendered are drawn by master cycle
  ## `t`: none before line 214, the cache's 48 from then on (Assumed: the
  ## renderer fills it at once), then line y when the display takes line
  ## y - 48. Untimed (no scheduler): all of them.
  if g.sched == nil: return 192
  if t < g.render_t0: return 0
  let first_take = g.render_t0 + int64(LINES - RENDER_START_LINE) * LINE_CYCLES
  if t < first_take: return CACHE_LINES
  min(192, CACHE_LINES + 1 + int((t - first_take) div LINE_CYCLES))

proc drawing_dots(g: Gpu3d): bool =
  ## A render now draws its dots: unless the skip is on (host GPU, no HD
  ## here) and line 0 found nothing on the machine reading them.
  not (g.gpu_on and g.gpu_skip and g.hd_scale <= 1 and not g.px_need)

template hd_color(g: Gpu3d): ptr UncheckedArray[uint32] =
  case g.hd_scale
  of 2: cast[ptr UncheckedArray[uint32]](addr g.hd2.color[0])
  of 3: cast[ptr UncheckedArray[uint32]](addr g.hd3.color[0])
  else: cast[ptr UncheckedArray[uint32]](addr g.hd4.color[0])

proc draw_lines(g: Gpu3d; n: int) =
  ## Lines done_lines ..< n get their pixels, from a full render with the
  ## registers as they are now (re-rendered when something changed since).
  if n <= g.done_lines: return
  if not g.scratch_ok:
    g.render_frame()
    g.scratch_ok = true
  if g.px_ok:
    copyMem(addr g.frame[g.done_lines * 256], addr g.ren.color[g.done_lines * 256],
            (n - g.done_lines) * 256 * sizeof(uint32))
  if g.hd_scale > 1:
    let k = g.hd_scale
    let row = 256 * k * k     # one 1x line's worth of HD rows
    copyMem(addr g.hd_frame[g.done_lines * row], addr g.hd_color()[g.done_lines * row],
            (n - g.done_lines) * row * sizeof(uint32))
  g.done_lines = n

proc render_reg_changing(g: Gpu3d) =
  ## A render register is about to change: the lines already due keep the
  ## old value; the rest render with the new one.
  g.draw_lines(g.due_lines(g.now()))
  g.scratch_ok = false

proc write_reg*(g: Gpu3d; offset: uint32; v, mask: uint32) =
  case offset
  of 0x060:
    # bits 12/13 are acknowledged by writing 1
    g.catch_up(g.now())
    let w = v and mask
    let nv = (g.disp3dcnt and not (mask and 0x4FFF'u32)) or (w and 0x4FFF'u32)
    if ((nv xor g.disp3dcnt) and 0x4FFF'u32) != 0: g.render_reg_changing()
    g.disp3dcnt = nv
    if (w and 0x1000) != 0: g.disp3dcnt = g.disp3dcnt and not 0x1000'u32
    if (w and 0x2000) != 0: g.geo.overflow = false
  of 0x320 .. 0x3BC:
    let i = int((offset - 0x320) shr 2)
    let nv = (g.ren.regs[i] and not mask) or (v and mask)
    if nv != g.ren.regs[i]: g.render_reg_changing()
    g.ren.regs[i] = nv
  of 0x400 .. 0x43C: g.write_gxfifo(v)
  of 0x440 .. 0x5FC:
    let cmd = uint8((offset - 0x400) shr 2)
    if CMD_PARAMS[cmd] >= 0: g.push(cmd, v)
  of 0x600:
    g.catch_up(g.now())
    let m = mask and 0xC000_0000'u32
    g.irq_mode = ((g.irq_mode shl 30) and not m or (v and m)) shr 30
    if (v and mask and 0x8000) != 0: g.geo.ack_stack_error()
    g.update_irq()
  of 0x610:
    # not through the FIFO: applies to every polygon not yet assembled,
    # queued ones included (GBATEK DISP_1DOT_DEPTH)
    g.catch_up(g.now())
    if (mask and 0xFFFF) != 0: g.geo.one_dot_depth = v and 0x7FFF
  else: discard

# ---------------------------------------------------------------------------
# Frame hooks

proc on_vblank*(g: Gpu3d) =
  ## Line 192: a pending SWAP_BUFFERS hands the geometry buffer to the
  ## renderer and the geometry engine resumes 392 cycles later on what
  ## queued behind it; the next frame renders afresh (the same buffer again
  ## if nothing swapped). The frame just shown latches its RDLINES_COUNT
  ## and underflow flag.
  let t = g.now()
  g.catch_up(t)
  if g.swap_pending:
    if g.last_is_cur:
      # the lists the last render drew become last_polys/verts (by moving
      # buffers, not copying), and their old buffers go to the geometry side
      swap(g.last_polys, g.polys)
      swap(g.last_verts, g.verts)
      swap(g.last_hpos, g.hpos)
      g.last_is_cur = false
    swap(g.polys, g.geo.polys)
    swap(g.verts, g.geo.verts)
    swap(g.hpos, g.geo.hpos)
    g.geo.reset_ram()
    # SWAP_BUFFERS' bits apply to the commands after it
    g.ren_param = g.geo_param
    g.geo_param = g.swap_req
    g.swap_pending = false
    g.cur_end = t + (if g.sched == nil: 0'i64 else: 2 * SWAP_CYCLES)
    g.catch_up(t)
    g.update_irq()
  if g.rendered:
    g.rdlines = g.ren.rdlines
    if g.ren.underflow: g.disp3dcnt = g.disp3dcnt or 0x1000
  g.rendered = false
  # the next frame renders from line 214 on, from the lists just swapped in
  g.render_t0 = t + int64(RENDER_START_LINE - 192) * LINE_CYCLES
  g.done_lines = 0
  g.scratch_ok = false
  # whether display capture reads the next frame is known at its line 0:
  # a render before then (a render-register write in V-blank) draws, and
  # is exported
  g.px_need = true
  g.gpu_idle = false

proc render_hd(g: Gpu3d) =
  ## The swapped lists again at hd_scale: each vertex placed by its
  ## sub-dot position (geometry.hd_screen), polygons in the hardware's
  ## order (the Y-sort keys are the 1x ones the lists carry).
  let k = g.hd_scale
  let exact = g.hpos.len == g.verts.len
  g.hd_verts.setLen(g.verts.len)
  for i in 0 ..< g.verts.len:
    var v = g.verts[i]
    if exact:
      v.sx = int32(floorDiv(int64(g.hpos[i][0]) * k, HD_SUB))
      v.sy = int32(floorDiv(int64(g.hpos[i][1]) * k, HD_SUB))
    else:
      # lists drawn before HD was turned on (or a state just loaded): the
      # middle of each vertex's dot
      v.sx = v.sx * int32(k) + int32(k div 2)
      v.sy = v.sy * int32(k) + int32(k div 2)
    g.hd_verts[i] = v
  # the render registers (rear plane, toon, edge, fog) are the hardware renderer's
  case k
  of 2: g.hd2.regs = g.ren.regs
  of 3: g.hd3.regs = g.ren.regs
  else: g.hd4.regs = g.ren.regs
  case k
  of 2: g.hd2.render_frame(g.vram, g.polys, g.hd_verts, g.disp3dcnt, g.ren_param)
  of 3: g.hd3.render_frame(g.vram, g.polys, g.hd_verts, g.disp3dcnt, g.ren_param)
  else: g.hd4.render_frame(g.vram, g.polys, g.hd_verts, g.disp3dcnt, g.ren_param)

var scene_serial: uint32
  ## Scenes exported by any core in this process (never reset): a scene's
  ## gen, so that a renderer seeing the gen it last drew skips the drawing,
  ## whichever core it came from.
var tex_serial: uint32
  ## Texture images built by any core in this process (never reset): their
  ## version, so that a renderer holding the images of a version it saw
  ## skips the upload, whichever core they came from (a per-core count
  ## restarts at a new game, and a renderer kept the last game's images).

proc export_gpu(g: Gpu3d; reused: bool) =
  ## The scene the lines from done_lines on come from, for a host-GPU
  ## renderer (gpuexport.nim): the one just rendered, or with frame reuse
  ## the last one rendered (`gpu_last`), which may have been a late part
  ## of an earlier frame. The frame's first one is `gpu_scene`; a later
  ## one (a render-register write mid-frame) is a late part, tagged with
  ## the frame it is for.
  if g.gpu_idle:
    g.gpu_owed = true
    return
  if not reused or g.gpu_owed:
    g.gpu_owed = false
    if g.gpu_tex_gen != g.vram.tex_gen or g.gpu_tex.len == 0:
      slot_images(g.vram, g.gpu_tex, g.gpu_pal)
      g.gpu_tex_gen = g.vram.tex_gen
      inc tex_serial
      g.gpu_tex_ver = tex_serial
    inc scene_serial
    g.gpu_gen = scene_serial
    export_scene(g.gpu_last, g.polys, g.verts, g.hpos, g.disp3dcnt, g.ren_param, g.ren.regs,
                 g.gpu_gen, g.gpu_tex_ver)
  if g.gpu_last.len == 0: return
  if g.done_lines == 0:
    # (unchanged since the last frame: no copy)
    if g.gpu_scene.len < GPU_HEADER or g.gpu_scene[6] != g.gpu_last[6]: g.gpu_scene = g.gpu_last
    g.gpu_late.setLen(0)
    g.gpu_late_line.setLen(0)
  else:
    let frame = g.gpu_frame + 1
    if g.gpu_late_frame != frame:
      g.gpu_late.setLen(0)
      g.gpu_late_line.setLen(0)
      g.gpu_late_frame = frame
    g.gpu_late.add g.gpu_last
    g.gpu_late_line.add g.done_lines

proc set_gpu*(g: Gpu3d; on: bool) =
  ## Export each rendered scene for a host-GPU renderer (gpu_scene,
  ## gpu_tex, gpu_pal), with the vertices' sub-dot positions.
  if on == g.gpu_on: return
  g.gpu_on = on
  g.geo.hd_on = on or g.hd_scale > 1
  if not g.geo.hd_on:
    g.geo.hpos.setLen(0)
    g.hpos.setLen(0)
  g.reuse_ok = false
  g.scratch_ok = false

proc set_hd*(g: Gpu3d; scale: int) =
  ## Draw the 3D scene at `scale` times the resolution as well (1 = off,
  ## 2..4), into hd_frame. The 1x frame, and everything the machine sees,
  ## is unchanged; this frame's lines already drawn are scaled up.
  let k = clamp(scale, 1, 4)
  if k == g.hd_scale: return
  g.hd_scale = k
  g.geo.hd_on = k > 1 or g.gpu_on
  g.geo.hpos.setLen(0)
  g.hpos.setLen(0)
  g.hd2 = nil; g.hd3 = nil; g.hd4 = nil
  case k
  of 2: g.hd2 = new_renderer_hd[2]()
  of 3: g.hd3 = new_renderer_hd[3]()
  of 4: g.hd4 = new_renderer_hd[4]()
  else: discard
  if k == 1:
    g.hd_frame = @[]
    return
  g.hd_frame = newSeq[uint32](256 * k * 192 * k)
  for y in 0 ..< 192 * k:
    for x in 0 ..< 256 * k:
      g.hd_frame[y * 256 * k + x] = g.frame[(y div k) * 256 + x div k]
  # the next lines come from a render that includes the HD one
  g.reuse_ok = false
  g.scratch_ok = false

proc hd_restart*(g: Gpu3d) =
  ## A state applied over the running machine (a load, a rewind): HD starts
  ## over from it as set_hd does, so what follows is what turning HD on at
  ## that moment draws. Its vertex positions were the old timeline's.
  if g.hd_scale <= 1: return
  let k = g.hd_scale
  g.geo.hpos.setLen(0)
  g.hpos.setLen(0)
  for y in 0 ..< 192 * k:
    for x in 0 ..< 256 * k:
      g.hd_frame[y * 256 * k + x] = g.frame[(y div k) * 256 + x div k]
  g.reuse_ok = false
  # A render the rest of this frame's lines come from (scratch_ok, saved
  # with the 1x colour buffer): drawn again at HD from the loaded lists.
  if g.scratch_ok: g.render_hd()

type Hd3dSide* = object
  ## What HD carries from frame to frame besides the machine (run-ahead
  ## keeps it across its look ahead: Gpu.hd_side): the vertex positions,
  ## the frame so far and the render its next lines come from.
  geo_hpos, hpos: seq[array[2, int32]]
  frame, color: seq[uint32]

proc hd_side*(g: Gpu3d): Hd3dSide =
  result = Hd3dSide(geo_hpos: g.geo.hpos, hpos: g.hpos, frame: g.hd_frame)
  if g.hd_scale > 1:
    result.color = newSeqUninit[uint32](g.hd_frame.len)
    copyMem(addr result.color[0], g.hd_color(), g.hd_frame.len * sizeof(uint32))

proc set_hd_side*(g: Gpu3d; s: sink Hd3dSide) =
  g.geo.hpos = s.geo_hpos
  g.hpos = s.hpos
  g.hd_frame = s.frame
  if g.hd_scale > 1 and s.color.len == g.hd_frame.len:
    copyMem(g.hd_color(), addr s.color[0], s.color.len * sizeof(uint32))

proc render_frame*(g: Gpu3d) =
  ## The renderer reads nothing but the swapped Polygon/Vertex buffers,
  ## DISP3DCNT, the swap parameter, the render registers and the texture
  ## and palette slots, and writes its colour buffer, line costs, RDLINES
  ## and underflow flag from them alone (render.nim; its other buffers are
  ## scratch, rewritten before they are read). A frame whose inputs all
  ## equal the last rendered frame's would come out the same, so it is
  ## not drawn again: a game standing still re-submits the same scene every
  ## frame (docs/nds/perf.md). Texture contents are covered by vram.tex_gen.
  if g.reuse_ok and g.reuse_on and g.last_gen == g.vram.tex_gen and
     g.last_disp3dcnt == g.disp3dcnt and g.last_param == g.ren_param and
     g.last_regs == g.ren.regs and
     (g.last_is_cur or g.last_polys == g.polys and g.last_verts == g.verts and
      # at HD a vertex can move within its dot: the 1x lists match, the
      # HD frame would not
      (g.hd_scale <= 1 and not g.gpu_on or g.last_hpos == g.hpos)) and
     (g.px_ok or not g.drawing_dots()):
    g.rendered = true
    inc g.reused
    if g.gpu_on: g.export_gpu(reused = true)
    return
  # -d:nds_noraster leaves the 1x frame undrawn: what the rasteriser costs
  # (a measurement only, docs/nds/gpu3d.md; the picture is wrong)
  when not defined(nds_noraster):
    if g.drawing_dots():
      g.ren.render_frame(g.vram, g.polys, g.verts, g.disp3dcnt, g.ren_param)
      g.px_ok = true
    else:
      # most frames' costs fit on a bound found from the vertices alone;
      # the others walk their spans
      if g.ren.costs_fit(g.polys, g.verts): inc g.cost_fits
      else: g.ren.render_costs(g.vram, g.polys, g.verts, g.disp3dcnt, g.ren_param)
      when defined(nds_cost_check):
        let (rd, uf, lc) = (g.ren.rdlines, g.ren.underflow, g.ren.line_cost)
        g.ren.render_costs(g.vram, g.polys, g.verts, g.disp3dcnt, g.ren_param)
        doAssert g.ren.rdlines == rd and g.ren.underflow == uf
        for y in 0 ..< 192: doAssert g.ren.line_cost[y] <= lc[y]
      g.px_ok = false
  g.rendered = true
  if g.hd_scale > 1: g.render_hd()
  if g.gpu_on: g.export_gpu(reused = false)
  if g.reuse_on:
    g.reuse_ok = true
    g.last_gen = g.vram.tex_gen
    g.last_disp3dcnt = g.disp3dcnt
    g.last_param = g.ren_param
    g.last_regs = g.ren.regs
    # the lists drawn stay in polys/verts until the next swap moves them
    # to last_polys/verts (on_vblank): no copy
    g.last_is_cur = true

proc render_line*(g: Gpu3d; y: int) =
  ## Display line y (or capture) takes its 3D line: everything due by now
  ## is drawn, line y at the latest.
  g.draw_lines(max(y + 1, g.due_lines(g.now())))
  copyMem(addr g.line[0], addr g.frame[y * 256], 256 * sizeof(uint32))

proc touch_line*(g: Gpu3d; y: int) =
  ## Display line y shows the 3D layer, drawn by the host GPU (px_need
  ## false): the renders due by now happen as render_line has them (their
  ## costs, the export), without the dots.
  g.draw_lines(max(y + 1, g.due_lines(g.now())))

proc settle_dots*(g: Gpu3d) =
  ## A state taken mid-frame (not at a frame boundary, where the frame is
  ## dead): a skipped render gets its dots, for the lines still to come.
  if g.scratch_ok and not g.px_ok:
    g.ren.render_frame(g.vram, g.polys, g.verts, g.disp3dcnt, g.ren_param)
    g.px_ok = true
    copyMem(addr g.frame[0], addr g.ren.color[0], g.done_lines * 256 * sizeof(uint32))

proc set_gpu_skip*(g: Gpu3d; on: bool) =
  ## The skip on or off. Off mid-frame: a skipped render is drawn again
  ## with its dots for the lines to come.
  g.gpu_skip = on
  if not g.px_ok:
    g.scratch_ok = false
    g.reuse_ok = false

{.pop.}
