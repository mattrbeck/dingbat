# Binary save-state serialization: a little-endian Writer/Reader pair plus the
# .state file header. Every field is written explicitly (not std/marshal: JSON
# + refs, not stable across builds).

import std/[os, strutils]
import zippy
import inflate_bound
import atomicfile

type
  StateError* = object of CatchableError

  StateRejectKind* = enum
    ## Why a state was refused, coarse enough for a frontend to pick a sentence
    ## without parsing the detail string (`last_state_error`).
    srkNone            ## nothing was refused
    srkNotAState       ## no DGBSTATE magic — not one of our files at all
    srkWrongCore       ## a Game Boy state offered to the GBA core, or vice versa
    srkWrongRom        ## a real state, for a different cartridge
    srkTooNew          ## written by a newer dingbat than this one
    srkTruncated       ## the file is short — a partial download or copy
    srkCorrupt         ## hash/marker/range checks failed: the bytes are damaged
    ## APPEND new causes: the ordinals cross into JS (web/index.js's SRK table).
    srkNoFile          ## nothing there to load — an empty slot, a missing path
    srkIncompatible    ## a state this build cannot restore although it is
                       ## for this game: a DS state from a build whose DS
                       ## state layout differs, or made with the other BIOS
                       ## (a dump vs the HLE BIOS; nds/savestate.nim)

  CoreKind* = enum
    ckGBA = 0
    ckGB  = 1
    ckNDS = 2

  Writer* = object
    buf*: string

  Reader* = object
    buf*: string
    pos*: int

  WholeRom* = object
    ## A cart's whole-ROM identity (the STATE_FLAG_WHOLE_ROM trailer).
    ## `known` false: the core writes no trailer and checks none (GB, whose
    ## header already covers the whole file).
    known*: bool
    hash*: uint32   ## fnv1a over every byte of the ROM file
    size*: uint32   ## the file's length

const
  STATE_MAGIC*   = "DGBSTATE"  # 8 bytes

  # STATE_VERSION describes the HEADER only. A payload change bumps that core's
  # payload revision (header byte 13) and adds a migration in its savestate.nim;
  # STATE_VERSION moves only if this 32-byte header changes shape, which also
  # stops older builds recognising the file.
  # 8: STATE_FLAG_DEFLATED. A v7 reader would take a deflated body for a
  # short payload and call a good file truncated; failing v8 as "newer"
  # tells its owner to update instead.
  STATE_VERSION* = 8'u32

  # Per-core payload revisions. Bump ONE of these when that core's field
  # sequence changes, and add the matching `if rev >= N` in its loader.
  #
  # GBA: 1 initial · 2 CPU halt-wake/deferred-return · 3 bus ROM burst trackers
  #      + deterministic RTC · 4 CPU halt_resume_pop · 5 DMA latched word count
  #      · 6 PPU line-start latches (BG enable delay, window flags, OAM view)
  #      · 7 RTC status byte + settable clock (bias, bias_set, wday_bias)
  #      · 8 bus prefetch buffer pause/run state (pf_paused, pf_running, pf_count)
  #      · 9 in-flight section (irq line, fetch page, sync bits, DMA stamps,
  #        interrupt synchroniser, timer/DMA latches, memory control)
  #      · 10 the PSG section: the shift-0 check's four fields as real ones
  #        (before: spare bits of channel 1's sweep fields),
  #        apu.power_on_at, and the shared PSG's per-channel latches
  #      · 11 the DMA section's sound-FIFO hand-back word (DMA.fifo_chain)
  #      · 12 the interrupt synchroniser's second raise in flight
  #        (IRQ_PIPE_PER_SOURCE: pipe2_raised, pipe2_new, pipe2_at)
  #      · 13 no layout change: the stub BIOS's routines are hle_bios.s's, and
  #        a call an older build left in progress is moved onto them or
  #        refused (savestate.nim migrate_old_bios_call)
  # GB:  1 initial · 2 serial port section · 3 PPU dots_since_frame
  #      · 4 CPU undefined-opcode lockup flag · 5 Super Game Boy section
  #      · 6 the batched carry (docs/dev/savestate_compat.md): STOP mode, the
  #        machine section (revision, STOP operand latch, parked LYC, APU
  #        power-on stamp), $FEA0-$FEFF / RP / SVBK readback, the APU tick
  #        grids and per-channel latches, the PPU's LCD-on frame flag and
  #        pending STAT drop; mode-2 states load
  #      · 7 the APU's pending KEY1 re-phase (spsw_rephase_pending)
  #      · 8 the APU's deferred double-speed envelope step (env_late_pending);
  #        env_extra_tick's byte becomes a step count
  #      · 9 channel 1's sweep unit: the held operand, the step its
  #        calculation latched, what the pending load is, and whether the
  #        operand is a calculation's result (psg_channels.nim); OPRI's bit
  #      · 10 the square channels' trigger start-up edge (start_at,
  #        sq_starting); the divider's hold after a leaf KEY1 switch
  #        (timer.hold_t) and whether the PPU sits it out
  #      · 11 channel 4's last divisor restart edge (restart_edge,
  #        ch4_restart_edge)
  #      · 12 the tick channel 1's last trigger reached the sweep unit on
  #        (sweep_arrived_at, ch1_sweep_arrive)
  GBA_PAYLOAD_VERSION* = 13'u32
  GB_PAYLOAD_VERSION*  = 12'u32
  # NDS: 1 initial (docs/nds/savestate.md). The payload also carries a hash
  #      of its field layout, checked on load, so a layout change that
  #      forgets this bump is still refused rather than misread.
  NDS_PAYLOAD_VERSION* = 1'u32

  # magic(8) version(4) core(1) payload_version(1) flags(2) rom_checksum(4)
  # rom_size(4) payload_len(4) payload_hash(4). Byte 13 was an always-zero
  # `slot` before v7, so 0 is the "pre-v7, derive it" marker and revisions
  # start at 1.
  STATE_HEADER_SIZE* = 32
  # Optional trailers after the payload, each flagged in `flags` and written
  # in flag-bit order; outside the hash-validated payload, so a reader that
  # does not know a flag ignores its trailer (every v7 reader discards the
  # flags and accepts bytes past the payload). A trailer is found by skipping
  # the ones before it, so one is never removed or reshaped once shipped.
  #
  # Thumbnail: thumb_w(2) thumb_h(2) len(4) BGR555 pixels.
  STATE_FLAG_THUMBNAIL* = 0x0001'u16
  # Whole-ROM identity: len(4) = 8, then fnv1a over the whole ROM file (4)
  # and the file's length in bytes (4); a later build may lengthen it. The
  # header's rom_checksum stays what older readers compare (for GBA a hash
  # of the first 1 MB only, and rom_size a fixed tag), so a hack that
  # differs only past 1 MB is told apart by this trailer alone.
  STATE_FLAG_WHOLE_ROM* = 0x0002'u16
  WHOLE_ROM_TRAILER_LEN* = 8
  # Not a trailer: everything after the header (payload and trailers) is one
  # zlib stream, and payload_len / payload_hash describe the inflated payload.
  # Every state that is stored or sent is deflated (pack_state); the images
  # the cores trade in memory (rollback, run-ahead, tests) are not.
  STATE_FLAG_DEFLATED* = 0x8000'u16
  # Speed over the last few percent: a GBA state deflates ~10x either way,
  # and this runs on the main thread when the game is left.
  STATE_DEFLATE_LEVEL = BestSpeed

var last_state_reject_kind*: StateRejectKind = srkNone
  ## Set beside `last_state_error` by every refusal. Assigned only from procs
  ## the frontends call (see last_state_error on wasm module-scope globals).

proc state_error*(msg: string; kind = srkCorrupt): ref StateError =
  ## Default srkCorrupt: an unqualified refusal from a subsystem reader means
  ## the bytes did not describe a machine.
  last_state_reject_kind = kind
  newException(StateError, msg)

# ==================== Field range guards ====================
#
# A shared state is a stranger's file: every field later used as an index, a
# length, or an operand of unchecked arithmetic gets a range check at load
# time. A wild value would raise a Defect on the next step_frame, which is not
# a CatchableError and escapes the loaders; these raise StateError, which the
# loaders restore from.

proc check_range*(v, lo, hi: int; field: string) =
  ## `field` names the thing for the log; user-facing text comes from the kind.
  if v < lo or v > hi:
    raise state_error("save state field '" & field & "' is out of range (" &
                      $v & " not in " & $lo & ".." & $hi & ")")

proc check_one_of*(v: int; allowed: openArray[int]; field: string) =
  ## Raise unless `v` is one of a small set of legal values (buffer sizes).
  for a in allowed:
    if v == a: return
  raise state_error("save state field '" & field & "' has an impossible value (" &
                    $v & ")")

proc check_no_undefined_bits*(v: uint32; width: int; field: string) =
  ## Raise if any bit at or above `width` is set, for the `cast[set[...]]`
  ## reads where a bit with no enumerator makes iteration yield a value that
  ## does not exist. Not named `check_bits`: Nim identifiers ignore case and
  ## underscores, so that IS the `checkBits` macro lut_macros exports, and the
  ## collision surfaces as "invalid expression" inside every LUT builder.
  if width < 32 and (v shr width) != 0:
    raise state_error("save state field '" & field &
                      "' has undefined bits set (0x" & toHex(v, 8) & ")")

template restore_backup*(apply: untyped) =
  ## Put the pre-load machine back after a refused load. `apply` re-applies a
  ## payload the core serialized moments ago, so it cannot fail -- but the field
  ## guards run on the way back in too, and a raise here would leave the
  ## emulator half restored; contain it and say so.
  try:
    apply
  except CatchableError, Defect:
    echo "Load state failed AND the pre-load state could not be restored — " &
         "that is a dingbat bug, please report it: ",
         getCurrentExceptionMsg()

# ==================== Writer ====================

proc write_u8*(w: var Writer; v: uint8) {.inline.} =
  w.buf.add(char(v))

proc write_bool*(w: var Writer; v: bool) {.inline.} =
  w.write_u8(if v: 1'u8 else: 0'u8)

proc write_u16*(w: var Writer; v: uint16) {.inline.} =
  w.write_u8(uint8(v))
  w.write_u8(uint8(v shr 8))

proc write_u32*(w: var Writer; v: uint32) {.inline.} =
  for i in 0 .. 3: w.write_u8(uint8(v shr (8 * i)))

proc write_u64*(w: var Writer; v: uint64) {.inline.} =
  for i in 0 .. 7: w.write_u8(uint8(v shr (8 * i)))

proc write_i8*(w: var Writer; v: int8) {.inline.} = w.write_u8(cast[uint8](v))
proc write_i16*(w: var Writer; v: int16) {.inline.} = w.write_u16(cast[uint16](v))
proc write_i32*(w: var Writer; v: int32) {.inline.} = w.write_u32(cast[uint32](v))
proc write_int*(w: var Writer; v: int) {.inline.} = w.write_u64(cast[uint64](int64(v)))

proc write_bytes*(w: var Writer; data: openArray[byte]) =
  ## Raw bytes, no length prefix (fixed-size buffers)
  if data.len > 0:
    let start = w.buf.len
    w.buf.setLen(start + data.len)
    copyMem(addr w.buf[start], unsafeAddr data[0], data.len)

proc write_seq_u8*(w: var Writer; data: openArray[byte]) =
  ## Length-prefixed bytes (variable-size buffers)
  w.write_u32(uint32(data.len))
  w.write_bytes(data)

proc write_seq_u16*(w: var Writer; data: openArray[uint16]) =
  ## Length-prefixed little-endian halfwords. One copy on a little-endian
  ## host: per element, the framebuffer alone is 153,600 appends a payload.
  w.write_u32(uint32(data.len))
  when cpuEndian == littleEndian:
    if data.len > 0:
      let start = w.buf.len
      w.buf.setLen(start + 2 * data.len)
      copyMem(addr w.buf[start], unsafeAddr data[0], 2 * data.len)
  else:
    for v in data: w.write_u16(v)

proc write_tag*(w: var Writer; tag: uint8) {.inline.} =
  ## Section marker, validated on read to catch format desyncs early
  w.write_u8(tag)

# ==================== Reader ====================

proc remaining(r: Reader): int {.inline.} =
  r.buf.len - r.pos

proc need(r: Reader; n: int) {.inline.} =
  if r.remaining < n:
    raise state_error("truncated state data", srkTruncated)

proc read_u8*(r: var Reader): uint8 =
  r.need(1)
  result = uint8(r.buf[r.pos])
  inc r.pos

proc read_bool*(r: var Reader): bool =
  r.read_u8() != 0

# Multi-byte fields: one bounds check and one load on a little-endian host.
# A restore runs every frame under run-ahead; byte-at-a-time reads were most
# of its cost.
template read_le(r: var Reader; T: typedesc): untyped =
  r.need(sizeof(T))
  var v: T
  when cpuEndian == littleEndian:
    copyMem(addr v, unsafeAddr r.buf[r.pos], sizeof(T))
  else:
    for i in 0 ..< sizeof(T):
      v = v or (T(uint8(r.buf[r.pos + i])) shl (8 * i))
  r.pos += sizeof(T)
  v

proc read_u16*(r: var Reader): uint16 = r.read_le(uint16)

proc read_u32*(r: var Reader): uint32 = r.read_le(uint32)

proc read_u64*(r: var Reader): uint64 = r.read_le(uint64)

proc read_i8*(r: var Reader): int8 = cast[int8](r.read_u8())
proc read_i16*(r: var Reader): int16 = cast[int16](r.read_u16())
proc read_i32*(r: var Reader): int32 = cast[int32](r.read_u32())
proc read_int*(r: var Reader): int = int(cast[int64](r.read_u64()))

proc read_bytes*(r: var Reader; dest: var openArray[byte]) =
  ## Fills dest exactly (fixed-size buffers)
  if dest.len > 0:
    r.need(dest.len)
    copyMem(addr dest[0], unsafeAddr r.buf[r.pos], dest.len)
    r.pos += dest.len

proc read_seq_u8*(r: var Reader): seq[byte] =
  let n = int(r.read_u32())
  r.need(n)
  result = newSeq[byte](n)
  r.read_bytes(result)

proc read_seq_u8_len*(r: var Reader): int =
  ## The length of a write_seq_u8, its bytes known to follow: for a caller
  ## that checks it and then read_bytes into a buffer it already owns,
  ## rather than taking a fresh seq per restore.
  result = int(r.read_u32())
  r.need(result)

proc read_seq_u16_into*(r: var Reader; dest: var openArray[uint16]) =
  ## write_seq_u16's mirror: one copy on a little-endian host.
  let n = int(r.read_u32())
  if n != dest.len:
    raise state_error("state buffer size mismatch")
  when cpuEndian == littleEndian:
    if n > 0:
      r.need(2 * n)
      copyMem(addr dest[0], unsafeAddr r.buf[r.pos], 2 * n)
      r.pos += 2 * n
  else:
    for i in 0 ..< n: dest[i] = r.read_u16()

proc peek_tag*(r: Reader): uint8 =
  ## Next section marker without consuming it, 0 at end of payload: lets a
  ## reader skip a conditionally present section (written only when the machine
  ## has that hardware).
  if r.remaining < 1: 0'u8 else: uint8(r.buf[r.pos])

proc expect_tag*(r: var Reader; tag: uint8) =
  let got = r.read_u8()
  if got != tag:
    raise state_error("state section marker mismatch (corrupt or incompatible state)")

# ==================== Hashing ====================

var last_state_error*: string = ""
  ## Why the most recent state load was refused, in parse_state_payload's
  ## words; every caller of load_state_bytes collapses the result to a bool.
  ## Assigned only from procs the frontends call: heap globals initialised at
  ## module scope dangle in the wasm build once main() has returned.

proc fnv1a*(data: openArray[byte]): uint32 =
  result = 0x811C9DC5'u32
  for b in data:
    result = (result xor uint32(b)) * 0x01000193'u32

proc fnv1a*(data: string): uint32 =
  fnv1a(toOpenArrayByte(data, 0, data.high))

proc fnv1a_more*(h: uint32; data: openArray[byte]): uint32 =
  ## Continue a hash: fnv1a_more(fnv1a(a), b) == fnv1a(a & b), so a prefix's
  ## identity and the whole file's come out of one pass.
  result = h
  for b in data:
    result = (result xor uint32(b)) * 0x01000193'u32

# ==================== State file header ====================

proc current_payload_version*(core: CoreKind): uint32 =
  ## The revision this build writes for `core`.
  case core
  of ckGBA: GBA_PAYLOAD_VERSION
  of ckGB:  GB_PAYLOAD_VERSION
  of ckNDS: NDS_PAYLOAD_VERSION

proc legacy_payload_version*(core: CoreKind; container: uint32): uint32 =
  ## Which payload revision a pre-v7 file holds, derived from the old global
  ## counter (one layout per core per container version):
  ##
  ##   container | GBA | GB | what moved
  ##      1      |  1  | 1  | format introduced
  ##      2      |  2  | 1  | GBA CPU halt-wake fields
  ##      3      |  3  | 1  | GBA bus ROM trackers + RTC epoch
  ##      4      |  3  | 2  | GB serial section
  ##      5      |  4  | 2  | GBA CPU halt_resume_pop
  ##      6      |  4  | 3  | GB PPU dots_since_frame
  ##
  ## Inside container 4 the GB serial section's 5th byte changed meaning at
  ## the same width (previous_bit -> clock_history); it is 0 in any state not
  ## taken mid-transfer and both readings of 0 agree.
  case core
  of ckGBA:
    if container <= 1: 1'u32
    elif container == 2: 2'u32
    elif container <= 4: 3'u32
    else: 4'u32
  of ckGB:
    if container <= 3: 1'u32
    elif container <= 5: 2'u32
    else: 3'u32
  of ckNDS: 1'u32   # no DS state predates container 8

proc write_state_header(w: var Writer; core: CoreKind;
                        rom_checksum, rom_size: uint32;
                        payload: string; flags: uint16) =
  w.buf.add(STATE_MAGIC)
  w.write_u32(STATE_VERSION)
  w.write_u8(uint8(core))
  w.write_u8(uint8(current_payload_version(core)))
  w.write_u16(flags)
  w.write_u32(rom_checksum)
  w.write_u32(rom_size)
  w.write_u32(uint32(payload.len))
  w.write_u32(fnv1a(payload))
  w.buf.add(payload)

proc make_state_bytes*(core: CoreKind; rom_checksum, rom_size: uint32;
                       payload: string; thumbnail: openArray[byte];
                       thumb_w, thumb_h: uint16;
                       whole_rom = WholeRom()): string =
  ## Full state-file image: header, payload, then the trailers: a thumbnail
  ## (BGR555, thumb_w*thumb_h; left out if empty or degenerate) and, when
  ## the core knows it, the whole-ROM identity.
  let has_thumb = thumbnail.len == int(thumb_w) * int(thumb_h) * 2 and
                  thumb_w > 0'u16 and thumb_h > 0'u16
  var flags = if has_thumb: STATE_FLAG_THUMBNAIL else: 0'u16
  if whole_rom.known: flags = flags or STATE_FLAG_WHOLE_ROM
  var w = Writer()
  write_state_header(w, core, rom_checksum, rom_size, payload, flags)
  if has_thumb:
    w.write_u16(thumb_w)
    w.write_u16(thumb_h)
    w.write_seq_u8(thumbnail)   # u32 length prefix + raw BGR555 bytes
  if whole_rom.known:
    w.write_u32(uint32(WHOLE_ROM_TRAILER_LEN))
    w.write_u32(whole_rom.hash)
    w.write_u32(whole_rom.size)
  w.buf

proc make_state_bytes*(core: CoreKind; rom_checksum, rom_size: uint32;
                       payload: string; whole_rom = WholeRom()): string =
  ## As above, without a thumbnail.
  make_state_bytes(core, rom_checksum, rom_size, payload, [], 0'u16, 0'u16,
                   whole_rom)

proc pack_state*(image: string): string

proc write_state_file*(path: string; core: CoreKind;
                       rom_checksum, rom_size: uint32; payload: string;
                       whole_rom = WholeRom()) =
  let parent = path.parentDir
  if parent.len > 0:
    createDir(parent)
  write_file_atomic(path, pack_state(make_state_bytes(core, rom_checksum, rom_size,
                                                      payload, whole_rom)))

proc write_state_file*(path: string; core: CoreKind;
                       rom_checksum, rom_size: uint32; payload: string;
                       thumbnail: openArray[byte]; thumb_w, thumb_h: uint16;
                       whole_rom = WholeRom()) =
  let parent = path.parentDir
  if parent.len > 0:
    createDir(parent)
  write_file_atomic(path, pack_state(make_state_bytes(core, rom_checksum, rom_size,
                                                      payload, thumbnail, thumb_w,
                                                      thumb_h, whole_rom)))

proc downscale_bgr555*(src: openArray[uint16]; src_w, src_h, dst_w, dst_h: int): seq[byte] =
  ## Nearest-neighbour downscale of a BGR555 framebuffer to little-endian
  ## BGR555 bytes, the thumbnail trailer's format.
  result = newSeq[byte](dst_w * dst_h * 2)
  if src_w <= 0 or src_h <= 0 or dst_w <= 0 or dst_h <= 0: return
  for y in 0 ..< dst_h:
    let sy = y * src_h div dst_h
    for x in 0 ..< dst_w:
      let sx = x * src_w div dst_w
      let px = src[sy * src_w + sx]
      let o = (y * dst_w + x) * 2
      result[o]     = byte(px and 0xFF)
      result[o + 1] = byte((px shr 8) and 0xFF)

proc bgr555_bytes*(src: openArray[uint16]): seq[byte] =
  ## A BGR555 framebuffer whole, as little-endian bytes (the scrubber strips'
  ## pictures: a downscale drops pixels a preview then shows enlarged).
  result = newSeq[byte](src.len * 2)
  for i, px in src:
    result[i * 2]     = byte(px and 0xFF)
    result[i * 2 + 1] = byte(px shr 8)

proc state_flags(data: string): uint16 =
  uint16(byte(data[14])) or (uint16(byte(data[15])) shl 8)

proc is_packed_state*(data: string): bool =
  data.len >= STATE_HEADER_SIZE and data[0 ..< STATE_MAGIC.len] == STATE_MAGIC and
    (state_flags(data) and STATE_FLAG_DEFLATED) != 0

proc pack_state*(image: string): string =
  ## A state image as it is kept and sent (.state files, the web's
  ## IndexedDB and Drive, exports): the header, flagged, then the rest of the
  ## image deflated. Not an image (or already packed): returned as it is.
  if image.len <= STATE_HEADER_SIZE or image[0 ..< STATE_MAGIC.len] != STATE_MAGIC or
     is_packed_state(image):
    return image
  result = image[0 ..< STATE_HEADER_SIZE]
  for i in 0 .. 3: result[8 + i] = char((STATE_VERSION shr (8 * i)) and 0xFF)
  let flags = state_flags(image) or STATE_FLAG_DEFLATED
  result[14] = char(flags and 0xFF)
  result[15] = char(flags shr 8)
  result.add(compress(unsafeAddr image[STATE_HEADER_SIZE],
                      image.len - STATE_HEADER_SIZE, STATE_DEFLATE_LEVEL, dfZlib))

const STATE_PLAIN_MAX* = 128 * 1024 * 1024
  ## The most a packed state may inflate to: several times a DS image with
  ## an Expansion Pak, the largest there is. A link peer or an imported file
  ## chooses the bytes.

proc unpack_state*(data: string): string =
  ## The plain image of a packed state; anything else as it is. Raises a
  ## StateError (srkCorrupt) when the deflated body does not inflate.
  if not is_packed_state(data): return data
  if data.len == STATE_HEADER_SIZE:
    raise state_error("save state is truncated (nothing after its header)", srkTruncated)
  # The header's payload_len is the inflated payload's; a thumbnail and the
  # whole-ROM trailer follow it.
  var payload_len = 0
  for i in 0 .. 3: payload_len = payload_len or (int(uint8(data[24 + i])) shl (8 * i))
  var body: string
  try:
    body = zlib_inflate_capped(unsafeAddr data[STATE_HEADER_SIZE],
                               data.len - STATE_HEADER_SIZE, STATE_PLAIN_MAX,
                               hint = (payload_len and 0x7FFFFFFF) + 64 * 1024)
  except InflateError as e:
    if e.too_big:
      raise state_error("save state is corrupt (its compressed body unpacks " &
                        "to more than a state can hold)")
    raise state_error("save state is truncated or corrupt (its compressed " &
                      "body does not unpack)")
  result = newStringOfCap(STATE_HEADER_SIZE + body.len)
  result.add(data[0 ..< STATE_HEADER_SIZE])
  let flags = state_flags(data) and not STATE_FLAG_DEFLATED
  result[14] = char(flags and 0xFF)
  result[15] = char(flags shr 8)
  result.add(body)

proc unpack_quietly(data: string): string =
  ## unpack_state for the readers that never raise and leave
  ## last_state_reject_kind alone: an unreadable body reads as no image.
  if not is_packed_state(data): return data
  let kind = last_state_reject_kind
  try: result = unpack_state(data)
  except StateError: result = ""
  last_state_reject_kind = kind

type
  WholeRomTrailer* = enum
    wrAbsent      ## not flagged: an older build's state, or a GB one
    wrPresent     ## flagged and read
    wrUnreadable  ## flagged, but the bytes are not there: the file is short

proc le32(data: string; pos: int): uint32 =
  for i in 0 .. 3: result = result or (uint32(byte(data[pos + i])) shl (8 * i))

proc parse_state_whole_rom*(raw: string): tuple[kind: WholeRomTrailer;
                                                rom: WholeRom] =
  ## The whole-ROM identity trailer of a state image. Never raises and
  ## leaves last_state_reject_kind alone (state_names_rom's contract).
  let data = unpack_quietly(raw)
  result.kind = wrAbsent
  if data.len < STATE_HEADER_SIZE: return
  let flags = state_flags(data)
  if (flags and STATE_FLAG_WHOLE_ROM) == 0: return
  result.kind = wrUnreadable
  # int64: every length here is a stranger's u32, and int is 32 bits on wasm
  let size = int64(data.len)
  var pos = int64(STATE_HEADER_SIZE) + int64(le32(data, 24))   # payload_len
  if (flags and STATE_FLAG_THUMBNAIL) != 0:
    if pos + 8 > size: return
    pos += 8 + int64(le32(data, int(pos) + 4))                   # w, h, len
  if pos + 4 > size: return
  let n = int64(le32(data, int(pos)))
  if n < WHOLE_ROM_TRAILER_LEN or pos + 4 + n > size: return
  result.rom = WholeRom(known: true, hash: le32(data, int(pos) + 4),
                        size: le32(data, int(pos) + 8))
  result.kind = wrPresent

proc names_whole_rom(data: string; whole_rom: WholeRom): bool =
  ## False only when this state carries a whole-ROM identity and it is not
  ## this cart's. Nothing to compare with (an older build's state, a core
  ## that keeps none) passes: the header identity decides alone.
  if not whole_rom.known: return true
  let t = parse_state_whole_rom(data)
  t.kind != wrPresent or
    (t.rom.hash == whole_rom.hash and t.rom.size == whole_rom.size)

proc parse_state_payload*(raw: string; core: CoreKind;
                          rom_checksum, rom_size: uint32;
                          origin = "state data";
                          legacy_checksums: seq[uint32] = @[];
                          whole_rom = WholeRom()):
                         tuple[payload: string; rev: uint32] =
  ## Validates the header of a full state image and returns the payload and
  ## its payload revision (the caller's per-subsystem loaders migrate older
  ## layouts); raises StateError on any mismatch. `legacy_checksums` are ROM
  ## identities older builds wrote for this same cart, accepted on read and
  ## never written (the caller derives them from the loaded ROM, see
  ## gba_legacy_rom_checksums); a state from a different ROM is still refused.
  ## `whole_rom`, when known, must match the state's whole-ROM trailer if it
  ## has one; one without (an older build's) is judged by the header alone.
  ## A packed state (pack_state) is unpacked first.
  let data = unpack_state(raw)
  if data.len < STATE_HEADER_SIZE or data[0 ..< STATE_MAGIC.len] != STATE_MAGIC:
    raise state_error("not a dingbat save state: " & origin, srkNotAState)
  var r = Reader(buf: data, pos: STATE_MAGIC.len)
  let version = r.read_u32()
  if version > STATE_VERSION:
    # Only refuse the future: a newer build may have reshaped the header.
    raise state_error("save state was written by a newer version of dingbat " &
                      "(container " & $version & ", this build reads up to " &
                      $STATE_VERSION & ")", srkTooNew)
  let file_core = r.read_u8()
  let file_rev = r.read_u8()
  discard r.read_u16()  # flags (read by parse_state_thumbnail)
  if file_core != uint8(core):
    raise state_error("save state was created by a different core (GBA/GB/DS mismatch)",
                      srkWrongCore)
  # Byte 13 was the always-zero `slot` field before v7; 0 means "derive".
  let rev = if file_rev == 0: legacy_payload_version(core, version)
            else: uint32(file_rev)
  if rev > current_payload_version(core):
    raise state_error("save state payload revision " & $rev &
                      " is newer than this build reads (" &
                      $current_payload_version(core) & ")", srkTooNew)
  let file_checksum = r.read_u32()
  let file_rom_size = r.read_u32()
  if file_rom_size != rom_size or
     (file_checksum != rom_checksum and file_checksum notin legacy_checksums):
    raise state_error("save state belongs to a different ROM", srkWrongRom)
  let payload_len = int(r.read_u32())
  let payload_hash = r.read_u32()
  # `<`, not `!=`: an optional trailer (e.g. thumbnail) may follow the payload.
  if data.len - STATE_HEADER_SIZE < payload_len:
    raise state_error("save state is truncated or corrupt", srkTruncated)
  if whole_rom.known:
    let t = parse_state_whole_rom(data)
    case t.kind
    of wrAbsent: discard
    of wrUnreadable:
      raise state_error("save state is truncated (its ROM identity is cut off)",
                        srkTruncated)
    of wrPresent:
      if t.rom.hash != whole_rom.hash or t.rom.size != whole_rom.size:
        raise state_error("save state belongs to a different ROM (its " &
                          "whole-ROM identity differs)", srkWrongRom)
  result.payload = data[STATE_HEADER_SIZE ..< STATE_HEADER_SIZE + payload_len]
  result.rev = rev
  if fnv1a(result.payload) != payload_hash:
    raise state_error("save state payload hash mismatch (corrupt file)")

proc state_names_rom*(raw: string; core: CoreKind; rom_checksum, rom_size: uint32;
                      legacy_checksums: seq[uint32] = @[];
                      whole_rom = WholeRom()): bool =
  ## Whether a state image's header says it was made in this core for this
  ## cart, the identity test parse_state_payload applies, and nothing else:
  ## a damaged or too-new state for this cart still counts. Never raises and
  ## leaves last_state_reject_kind alone.
  if raw.len < STATE_HEADER_SIZE or raw[0 ..< STATE_MAGIC.len] != STATE_MAGIC:
    return false
  # The header decides alone when a packed body does not unpack.
  let data = if is_packed_state(raw) and whole_rom.known: unpack_quietly(raw) else: raw
  var r = Reader(buf: data, pos: 12)   # core byte
  if r.read_u8() != uint8(core): return false
  r.pos = 16                           # rom_checksum, rom_size
  let file_checksum = r.read_u32()
  let file_rom_size = r.read_u32()
  file_rom_size == rom_size and
    (file_checksum == rom_checksum or file_checksum in legacy_checksums) and
    names_whole_rom(data, whole_rom)

proc parse_state_thumbnail*(raw: string): tuple[w, h: int; pixels: seq[byte]] =
  ## The optional thumbnail trailer (BGR555), (0,0,@[]) if absent. Never
  ## raises, so a malformed trailer cannot break state loading.
  result = (0, 0, @[])
  let data = unpack_quietly(raw)
  if data.len < STATE_HEADER_SIZE or data[0 ..< STATE_MAGIC.len] != STATE_MAGIC:
    return
  if (state_flags(data) and STATE_FLAG_THUMBNAIL) == 0:
    return
  try:
    var hr = Reader(buf: data, pos: 24)   # payload_len field
    let payload_len = int(hr.read_u32())
    var r = Reader(buf: data, pos: STATE_HEADER_SIZE + payload_len)
    let tw = int(r.read_u16())
    let th = int(r.read_u16())
    let pixels = r.read_seq_u8()
    if tw > 0 and th > 0 and pixels.len == tw * th * 2:
      result = (tw, th, pixels)
  except CatchableError:
    result = (0, 0, @[])

proc read_state_payload*(path: string; core: CoreKind;
                         rom_checksum, rom_size: uint32;
                         legacy_checksums: seq[uint32] = @[];
                         whole_rom = WholeRom()):
                        tuple[payload: string; rev: uint32] =
  if not fileExists(path):
    # Its own kind, not srkCorrupt: "nothing saved here" and "damaged" are
    # opposite things to tell someone.
    raise state_error("no save state found at " & path, srkNoFile)
  parse_state_payload(readFile(path), core, rom_checksum, rom_size, path,
                      legacy_checksums, whole_rom)
