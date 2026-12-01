## Save-state format compatibility guards.
##
## Two silent ways users lose states: a payload-revision bump whose reader
## refuses older files, and a field added (or an EventType inserted rather
## than appended) without a bump, so the reader walks off by a few bytes.
## `tests/states/*.state` are REAL images written by builds checked out at
## the commit that shipped each format (`git archive <commit> | tar -x`,
## compile a small generator against that tree, run it on a committed test
## ROM), so they prove the migration paths against what those builds wrote.
##
## When this fails after an INTENTIONAL format change: bump only the changed
## core's payload revision (GBA_PAYLOAD_VERSION / GB_PAYLOAD_VERSION) and add
## the matching `if rev >= N` to its loader (docs/dev/savestate_compat.md); if a
## field genuinely cannot be reconstructed, refuse THAT case with a message
## naming it. Never delete a corpus entry.
##
## Run with: nimble test_savestate_compat
## Regenerate the current-version corpus: <this binary> --write-corpus
## (older entries can only come from an old checkout). Since container 8 the
## corpus is written packed, as every stored state is. A payload revision
## inside container 7 gets its own entry beside the ones already there:
## `<this binary> --write-corpus gb gbrev6` writes <rom>.v7-gbrev6.state for
## the GB ROMs only.

import std/[os, strutils, algorithm, options, sequtils]
import tables
import dingbat/common/serialize
import dingbat/common/scheduler
import dingbat/common/input
import dingbat/gb/gb
import dingbat/gba/gba

var failures = 0

proc check(cond: bool; name: string; detail = "") =
  if cond:
    echo "  [PASS] ", name
  else:
    echo "  [FAIL] ", name, (if detail.len > 0: "  " & detail else: "")
    inc failures

# 1. EventType ordinals are the save-state format: scheduler.save_to writes
# `ord(kind)` and load_from reads it back, so inserting a kind mid-enum
# silently reinterprets every pending event in every existing state. This
# block is compile-time, so a reorder fails the BUILD; appending a kind only
# needs a new line here.
static:
  const pinned: array[19, (EventType, int)] = [
    (etAPUFrameSeq,      0),
    (etAPUSample,        1),
    (etAPUChannel1,      2),
    (etAPUChannel2,      3),
    (etAPUChannel3,      4),
    (etAPUChannel4,      5),
    (etHandleInput,      6),
    (etIME,              7),
    (etRtcSecond,        8),
    (etSaves,            9),
    (etInterrupts,      10),
    (etPPUStartLine,    11),
    (etPPUStartHBlank,  12),
    (etPPUSetHBlankFlag,13),
    (etPPUEndHBlank,    14),
    (etTimer0,          15),
    (etTimer1,          16),
    (etTimer2,          17),
    (etTimer3,          18),
  ]
  for (kind, want) in pinned:
    doAssert ord(kind) == want,
      "EventType ordinals are save-state format: " & $kind & " moved from " &
      $want & " to " & $ord(kind) & ".  Append new kinds at the END of the enum."
  # Kinds appended after the block above. Appending is safe for OLD states;
  # a NEW state carrying a kind an OLD build rejects is a downgrade, out of
  # scope.
  doAssert ord(etSerial) == 19
  doAssert ord(etDMA) == 20
  doAssert ord(etCameraDone) == 21
  doAssert ord(etGbLycEdge) == 22
  doAssert ord(etHDMARequest) == 23
  doAssert ord(etVDMARequest) == 24
  doAssert ord(etLdmGlitch) == 25
  doAssert ord(etFifoARequest) == 26
  doAssert ord(etFifoBRequest) == 27
  doAssert ord(etUndefMode) == 28
  doAssert ord(etIrqWindowOpen) == 29
  doAssert ord(etIrqWindowClose) == 30
  doAssert ord(etFifoWindow) == 31
  doAssert ord(etKeypadIrq) == 32
  doAssert ord(high(EventType)) == 32,
    "an EventType was appended without pinning its ordinal here"

  # Every other enum whose ordinal (or `set` bit position) reaches a state
  # file. Append only.
  doAssert (ord(stEEPROM), ord(stSRAM), ord(stFLASH),
            ord(stFLASH512), ord(stFLASH1M)) == (0, 1, 2, 3, 4),
    "StorageType ordinals are save-state format (flash_type, storage tags)"
  # stNone (chipless cart) is never a flash_type; its storage tag is 3
  doAssert ord(stNone) == 5
  doAssert ord(high(StorageType)) == 5,
    "a StorageType was appended without pinning it here"

  doAssert (ord(fsReady), ord(fsCmd1), ord(fsCmd2), ord(fsIdentification),
            ord(fsPrepareWrite), ord(fsPrepareErase), ord(fsSetBank)) ==
           (0, 1, 2, 3, 4, 5, 6),
    "FlashStateFlag bit positions are save-state format (set[FlashStateFlag] " &
    "is cast to a u8)"
  doAssert ord(high(FlashStateFlag)) == 6,
    "a FlashStateFlag was appended without pinning it here"

  doAssert (ord(esReady), ord(esRead), ord(esReadIgnore), ord(esWrite),
            ord(esAddress), ord(esWriteFinalBit), ord(esLockAddress)) ==
           (0, 1, 2, 3, 4, 5, 6),
    "EepromStateFlag bit positions are save-state format (set[...] cast to u16)"
  doAssert ord(high(EepromStateFlag)) == 12,
    "an EepromStateFlag was appended without pinning it here"

  doAssert (ord(eeprom4k), ord(eeprom64k)) == (0, 1),
    "EepromSize ordinals are save-state format"

  doAssert (ord(rtcWaiting), ord(rtcCommand), ord(rtcReading), ord(rtcWriting),
            ord(rtcDone)) == (0, 1, 2, 3, 4),
    "RtcState ordinals are save-state format"
  doAssert ord(high(RtcState)) == 4,
    "an RtcState was appended without pinning it here"

  # The scheduler refuses a state carrying more pending events than it can
  # hold, so this constant is a compatibility floor and not just a capacity.
  doAssert MAX_EVENTS >= 64,
    "MAX_EVENTS is a save-state floor: lowering it refuses existing states"

  # The event-deadline guard (scheduler.load_from) is the same kind of floor:
  # lowering either constant refuses states that already exist.
  doAssert MAX_EVENT_HORIZON >= CycleCount(1'u32 shl 27),
    "MAX_EVENT_HORIZON is a save-state floor: the longest thing this emulator " &
    "books is a GBA timer at prescaler 1024 over a full 16-bit period, 67.1M " &
    "cycles, and the guard must stay above it"
  doAssert MAX_EVENT_OVERDUE >= CycleCount(1'u32 shl 20),
    "MAX_EVENT_OVERDUE is a save-state floor: call_current drains due events " &
    "lazily, so a state may carry one slightly in the past"

# 2. Header layout constants. Changing one breaks the DETECTION of old
# states: parse_state_payload would report "not a dingbat save state".
static:
  doAssert STATE_MAGIC == "DGBSTATE"
  doAssert STATE_HEADER_SIZE == 32
  doAssert STATE_FLAG_THUMBNAIL == 0x0001'u16
  # The whole-ROM trailer: bit and length are what every build since reads.
  doAssert STATE_FLAG_WHOLE_ROM == 0x0002'u16
  doAssert WHOLE_ROM_TRAILER_LEN == 8
  doAssert ord(ckGBA) == 0 and ord(ckGB) == 1
  # The legacy container -> payload revision table is derived from history and
  # can never change; pinning it makes an edit to legacy_payload_version fail
  # the build.
  const legacy: array[6, (uint32, uint32, uint32)] = [
    #  container, GBA rev, GB rev
    (1'u32, 1'u32, 1'u32),
    (2'u32, 2'u32, 1'u32),
    (3'u32, 3'u32, 1'u32),
    (4'u32, 3'u32, 2'u32),
    (5'u32, 4'u32, 2'u32),
    (6'u32, 4'u32, 3'u32),
  ]
  for (container, gba_rev, gb_rev) in legacy:
    doAssert legacy_payload_version(ckGBA, container) == gba_rev
    doAssert legacy_payload_version(ckGB, container) == gb_rev

# ---------------------------------------------------------------------------
# 3. The corpus.
# ---------------------------------------------------------------------------

const
  ROM_DIR = "tests/roms"
  CORPUS_DIR = "tests/states"
  # Corpus ROMs and the frames to run first (far enough in that the
  # subsystems have state worth serializing).
  GBA_ROMS = [("inputrec.gba", 30), ("linktest.gba", 30)]
  GB_ROMS  = [("gbhdmatest.gbc", 30), ("gblinktest.gb", 30)]

proc corpus_name(rom: string; version: uint32): string =
  rom & ".v" & $version & ".state"

proc new_gba_for(rom: string): GBA =
  result = new_gba("", ROM_DIR / rom, run_bios = false, use_hle = true)
  result.post_init()

proc new_gb_for(rom: string): GB =
  result = new_gb("", ROM_DIR / rom, headless = true,
                  run_bios = false)
  result.post_init()

proc write_corpus(only = ""; suffix = "") =
  ## Regenerate the reference states at the CURRENT format version. Only ever
  ## run deliberately, and never as a way to make a red test go green — read
  ## the header of this file first. `only` = "gba" / "gb" limits it to one
  ## core; `suffix` names a later shape within the container (`-<suffix>`),
  ## so existing entries are never overwritten.
  createDir(CORPUS_DIR)
  proc name_of(rom: string): string =
    if suffix.len == 0: corpus_name(rom, STATE_VERSION)
    else: rom & ".v" & $STATE_VERSION & "-" & suffix & ".state"
  if only in ["", "gba"]:
    for (rom, frames) in GBA_ROMS:
      let emu = new_gba_for(rom)
      for _ in 0 ..< frames: emu.step_frame()
      let path = CORPUS_DIR / name_of(rom)
      writeFile(path, pack_state(emu.state_bytes(thumbnail = true)))
      echo "wrote ", path
  if only in ["", "gb"]:
    for (rom, frames) in GB_ROMS:
      let emu = new_gb_for(rom)
      for _ in 0 ..< frames: emu.step_frame()
      let path = CORPUS_DIR / name_of(rom)
      writeFile(path, pack_state(emu.state_bytes(thumbnail = true)))
      echo "wrote ", path

proc file_version(data: string): uint32 =
  var r = Reader(buf: data, pos: STATE_MAGIC.len)
  r.read_u32()

proc file_core(data: string): uint8 =
  uint8(data[12])

proc rom_identity(data: string): tuple[checksum, size: uint32] =
  ## The rom_checksum / rom_size pair a state image carries (header offsets
  ## 16 and 20).
  var r = Reader(buf: data, pos: 16)
  result.checksum = r.read_u32()
  result.size = r.read_u32()

proc run_corpus() =
  echo "corpus: reference states from older builds still load"
  if not dirExists(CORPUS_DIR):
    check(false, "corpus directory exists", CORPUS_DIR & " is missing")
    return
  var entries: seq[string] = @[]
  for kind, path in walkDir(CORPUS_DIR):
    if kind == pcFile and path.endsWith(".state"): entries.add(path)
  sort(entries)
  if entries.len == 0:
    check(false, "corpus is non-empty",
          "no .state files in " & CORPUS_DIR & " — regenerate with --write-corpus")
    return
  var revs_seen: array[CoreKind, set[uint8]]
  var whole_rom_seen = 0
  var regreyed = 0
  for path in entries:
    # <rom-with-extension>.v<N>[-<what>].state, N = the CONTAINER version in
    # the header; `-<what>` names a later shape within one container
    # (`-wholerom`: the whole-ROM trailer)
    let base = path.extractFilename
    let parts = base.split('.')
    if parts.len < 3:
      check(false, "corpus filename is <rom>.v<N>.state", base)
      continue
    let rom = parts[0 .. ^3].join(".")
    let data = readFile(path)
    let ver = file_version(data)
    let core = if file_core(data) == uint8(ckGBA): ckGBA else: ckGB
    let want_rev = if ver >= 7: uint32(data[13]) else: legacy_payload_version(core, ver)
    let label = base & " (container v" & $ver & ", " &
                (if core == ckGBA: "GBA" else: "GB") & " rev " & $want_rev & ")"
    if not fileExists(ROM_DIR / rom):
      check(false, label, "ROM " & rom & " is missing from " & ROM_DIR)
      continue
    revs_seen[core].incl(uint8(want_rev))
    if parse_state_whole_rom(data).kind == wrPresent: inc whole_rom_seen
    # The revision the reader derives is the whole basis for the migration it
    # then applies, so assert it rather than only that the load worked.
    var got_rev = 0'u32
    var ok = false
    if core == ckGBA:
      let emu = new_gba_for(rom)
      # parse_state_image is the door load_state_bytes goes through, so the
      # test sees the same legacy identities a real load accepts (deriving the
      # identity from a state THIS build writes would fail against a corpus
      # entry carrying a superseded checksum and skip the assertion below).
      try:
        got_rev = emu.parse_state_image(data, base).rev
      except CatchableError: discard   # reported by the load below
      ok = emu.load_state_bytes(data)
      # Loading is not enough: a migration that leaves the machine wedged still
      # "loads". Run real frames through the restored state.
      if ok:
        try:
          for _ in 0 ..< 60: emu.step_frame()
        except CatchableError:
          ok = false
    else:
      let emu = new_gb_for(rom)
      try:
        got_rev = emu.parse_state_image(data, base).rev
      except CatchableError: discard
      ok = emu.load_state_bytes(data)
      # The DMG shades were amber before they were greys (gb.nim DMG_COLORS):
      # an old black-and-white state comes back in the greys, palette RAM and
      # the picture it was taken on alike.
      if ok and not emu.cgb_enabled:
        var words: seq[uint16] = @[]
        for bank in [emu.ppu.pram, emu.ppu.obj_pram]:
          for i in 0 ..< bank.len div 2:
            words.add(uint16(bank[2 * i]) or (uint16(bank[2 * i + 1]) shl 8))
        check(words.allIt(dmg_shade(it) >= 0) and emu.ppu.framebuffer.allIt(dmg_shade(it) >= 0),
              label & " in the grey DMG shades",
              "palette RAM or the picture still holds a colour outside DMG_COLORS")
        inc regreyed
      if ok:
        try:
          for _ in 0 ..< 60: emu.step_frame()
        except CatchableError:
          ok = false
    check(ok, label,
          (if ok: "" else:
             "this state no longer loads (or wedges after loading). If the " &
             "format change was deliberate, see the header of " &
             "tests/savestate_compat_test.nim before touching this file."))
    if got_rev != 0:
      check(got_rev == want_rev, label & " revision derivation",
            "reader said rev " & $got_rev & ", history says " & $want_rev)
  # A corpus that has quietly lost its old entries passes vacuously, so state
  # the coverage the migrations are supposed to have.
  check(revs_seen[ckGBA] >= {3'u8, 4'u8},
        "corpus covers GBA payload revisions 3 and 4",
        "GBA revisions present: " & $revs_seen[ckGBA])
  check(revs_seen[ckGBA] >= {8'u8, 9'u8},
        "corpus covers GBA payload revisions 8 and 9 (the in-flight section)",
        "GBA revisions present: " & $revs_seen[ckGBA])
  check(revs_seen[ckGB] >= {1'u8, 2'u8, 3'u8, 5'u8, 6'u8},
        "corpus covers GB payload revisions 1, 2, 3, 5 and 6",
        "GB revisions present: " & $revs_seen[ckGB])
  check(whole_rom_seen > 0, "corpus has a state with the whole-ROM trailer")
  check(regreyed > 0, "corpus has a black-and-white GB state for the grey shades")

proc run_roundtrip() =
  ## A state taken by THIS build must load in THIS build; separates "the
  ## format moved" from "the serializer is broken".
  echo "round-trip: this build reads its own states"
  for (rom, frames) in GBA_ROMS:
    let emu = new_gba_for(rom)
    for _ in 0 ..< frames: emu.step_frame()
    let bytes = emu.state_bytes(thumbnail = true)
    check(emu.load_state_bytes(bytes), "GBA " & rom)
    let (tw, th, px) = parse_state_thumbnail(bytes)
    check(tw > 0 and th > 0 and px.len == tw * th * 2,
          "GBA " & rom & " thumbnail trailer")
    # The loader refuses a GBA state with no pending PPU event (step_frame's
    # `while ppu.frame == 0` would never end), and one with two links of the
    # chain or an H-blank flag without its end of H-blank; assert every
    # writer makes exactly one chain.
    var links, flags, ends = 0
    for ev in emu.scheduler.events:
      case ev.kind
      of etPPUStartLine, etPPUStartHBlank: inc links
      of etPPUEndHBlank: inc links; inc ends
      of etPPUSetHBlankFlag: inc flags
      else: discard
    check(links == 1 and flags <= ends,
          "GBA " & rom & " carries one PPU event chain at a frame boundary",
          "got " & $links & " links, " & $flags & " flag events")
  for (rom, frames) in GB_ROMS:
    let emu = new_gb_for(rom)
    for _ in 0 ..< frames: emu.step_frame()
    let bytes = emu.state_bytes(thumbnail = true)
    check(emu.load_state_bytes(bytes), "GB " & rom)
    let (tw, th, px) = parse_state_thumbnail(bytes)
    check(tw > 0 and th > 0 and px.len == tw * th * 2,
          "GB " & rom & " thumbnail trailer")
    # The GB rev 2 -> 3 migration defaults dots_since_frame to 0, legitimate
    # only because the counter resets at every frame push and states are
    # written at frame boundaries. Assert the premise.
    check(emu.ppu.dots_since_frame >= 0 and emu.ppu.dots_since_frame < 456,
          "GB " & rom & " dots_since_frame is ~0 at a frame boundary",
          "got " & $emu.ppu.dots_since_frame)
    # The loader REFUSES a state whose PPU is in mode 2 or 3 (the per-line
    # render scratch is not in the format; see load_ppu_state). Legitimate
    # only while no writer produces one, so assert the premise.
    check((emu.ppu.lcd_status and 3) < 2,
          "GB " & rom & " is in mode 0/1 at a frame boundary (the loader " &
          "refuses 2 and 3)",
          "got mode " & $(emu.ppu.lcd_status and 3) & " at ly " & $emu.ppu.ly)
    # The other pair the loader refuses: a vblank LINE in a non-vblank MODE.
    # With the LCD on a boundary is LY 144 mode 1; with it off, LY 0 mode 0.
    check(int(emu.ppu.ly) < 144 or (emu.ppu.lcd_status and 3) == 1,
          "GB " & rom & " is in mode 1 on a vblank line at a frame boundary",
          "got mode " & $(emu.ppu.lcd_status and 3) & " at ly " & $emu.ppu.ly)

# 3b. ROM identity is a property of the ROM FILE, not of the buffer. The
# header's rom_checksum used to be fnv1a over the first 1 MB of the
# ALLOCATED buffer, which is padded to the next power of two, so a change to
# the allocation rule (2dfd27e) silently re-identified every cart under
# 1 MB. `a`/`b` pin the identity to the file; `c` proves a state written
# with either old identity still loads (gba_legacy_rom_checksums) while a
# foreign checksum is refused; `d` proves carts >= 1 MB never moved. If the
# allocation rule changes again, `c` goes red on purpose.

proc with_checksum(img: string; v: uint32): string =
  ## A copy of a state image with the header's rom_checksum (offset 16)
  ## replaced. Nothing else in the header covers it — payload_hash is over the
  ## payload — so this is exactly the image an older build would have written.
  result = img
  for i in 0 .. 3: result[16 + i] = char(uint8(v shr (8 * i)))

proc run_rom_identity() =
  echo "ROM identity: the ROM file, not the buffer we allocate for it"
  const rom = GBA_ROMS[0][0]        # inputrec.gba, 56 bytes
  let file = readFile(ROM_DIR / rom)
  let n = file.len
  check(n > 0 and (n and (n - 1)) != 0,
        "fixture " & rom & " has a non-power-of-two length",
        "got " & $n & " bytes — pick a ROM that is padded when it is loaded")

  let emu = new_gba_for(rom)
  for _ in 0 ..< 30: emu.step_frame()
  check(emu.cartridge.rom.len > n and emu.cartridge.rom_size == n,
        "fixture is loaded into a padded buffer",
        "buffer " & $emu.cartridge.rom.len & ", file " & $n)

  # (a) the identity is the hash of the file's own bytes, capped at 1 MB.
  let (sum, size) = rom_identity(emu.state_bytes())
  check(sum == fnv1a(toOpenArrayByte(file, 0, min(n, 0x100000) - 1)),
        "identity is fnv1a over the ROM file (first 1 MB)")
  check(size == 0x02000000'u32, "rom_size field is still the fixed tag")

  # (b) no byte of the padding may reach the identity: scribbling on the pad
  # stands in for the next change to how the buffer is sized or filled.
  let taken_before = emu.state_bytes()
  for i in n ..< emu.cartridge.rom.len: emu.cartridge.rom[i] = 0xA5'u8
  check(rom_identity(emu.state_bytes()).checksum == sum,
        "buffer padding is not part of the identity")
  check(emu.load_state_bytes(taken_before),
        "a state survives a change to the buffer's size/padding")

  # (c) the two identities older builds computed for this cart, written as
  # the historical expressions rather than fetched from the code under test.
  let fresh = new_gba_for(rom)
  for _ in 0 ..< 30: fresh.step_frame()
  let img = fresh.state_bytes()
  # 2dfd27e .. today: the whole next_pow2 buffer, zero past the file, 32 KB
  # floor. Spelled out rather than read off cartridge.rom.len, because the
  # allocation rule is what may move underneath this test.
  var legacy_pad = 0x8000
  while legacy_pad < n: legacy_pad = legacy_pad shl 1
  var legacy_buf = newSeq[byte](min(legacy_pad, 0x100000))
  for i in 0 ..< min(n, legacy_buf.len): legacy_buf[i] = uint8(file[i])
  let legacy_pow2 = fnv1a(legacy_buf)
  # Pinned literals: the reconstruction above and the code under test could
  # still be "corrected" together in one edit; a hand-computed constant
  # cannot move with them (historical rule: 0x8000 floor, zero-filled).
  const pinned = {
    "inputrec.gba":       0x0E29A8EB'u32,
    "rumbletest.gba":     0xA80EEEA7'u32,
    "attachtest.gba":     0x1F8CDD74'u32,
    "linktest.gba":       0x1F7AB09F'u32,
    "linkskew.gba":       0xCE5B56E1'u32,
    "normlinktest.gba":   0xDA35CE65'u32,
    "norm32linktest.gba": 0xC7241AF7'u32,
    "speclinkbench.gba":  0xC2EC95B1'u32,
    "speclinkdep.gba":    0xC0DB6CBD'u32,
  }.toTable
  let base = rom.extractFilename
  if base in pinned:
    check(legacy_pow2 == pinned[base],
          "legacy identity for " & base & " matches its pinned value",
          "got 0x" & toHex(legacy_pow2, 8) & ", pinned 0x" & toHex(pinned[base], 8))
  # before 2dfd27e: 32 MB pre-filled with the open-bus address pattern, the
  # file over the front, [file, next_pow2) re-zeroed (only when the file was
  # not already a power of two).
  var old_buf = newSeq[byte](0x100000)
  for a in 0 ..< old_buf.len:
    let oob = 0xFFFF'u32 and (uint32(a) shr 1)
    old_buf[a] = uint8(oob shr (8 * (a and 1)))
  for i in 0 ..< n: old_buf[i] = uint8(file[i])
  var pw = 1
  while pw < n: pw = pw shl 1
  if pw != n:
    for i in n ..< pw: old_buf[i] = 0'u8
  let legacy_openbus = fnv1a(old_buf)

  check(legacy_pow2 != sum and legacy_openbus != sum and
        legacy_pow2 != legacy_openbus,
        "the three identities really are three different values",
        "current " & $sum & ", pow2 " & $legacy_pow2 &
        ", open-bus " & $legacy_openbus)
  check(fresh.load_state_bytes(img.with_checksum(legacy_pow2)),
        "a state written between 2dfd27e and this fix still loads")
  check(fresh.load_state_bytes(img.with_checksum(legacy_openbus)),
        "a state written before 2dfd27e still loads")
  check(not fresh.load_state_bytes(img.with_checksum(legacy_pow2 xor 0x5A5A5A5A'u32)),
        "an identity belonging to no revision of this cart is still refused")

  # (d) >= 1 MB: the cap means the hashed window is all file either way, so
  # these carts never moved. 1 MB exactly is the interesting one — it is the
  # Classic NES size, where the buffer is four mirrored copies.
  let big_path = getTempDir() / "dingbat_identity_1mb.gba"
  var big = newString(0x100000)
  for i in 0 ..< big.len:
    big[i] = char(uint8((i * 31 + (i shr 7) * 17 + 3) and 0xFF))
  for i in 0 ..< n: big[i] = file[i]      # keep a plausible cart header
  writeFile(big_path, big)
  defer: removeFile(big_path)
  let bigemu = new_gba("", big_path, run_bios = false, use_hle = true)
  bigemu.post_init()
  check(bigemu.cartridge.rom.len == 0x400000 and
        bigemu.cartridge.rom_size == 0x100000,
        "1 MB cart is loaded 4x mirrored into a 4 MB buffer",
        "buffer " & $bigemu.cartridge.rom.len)
  let big_sum = rom_identity(bigemu.state_bytes()).checksum
  check(big_sum == fnv1a(toOpenArray(bigemu.cartridge.rom, 0, 0x100000 - 1)),
        "1 MB cart's identity is unchanged by this fix (old expression agrees)")
  check(big_sum == fnv1a(toOpenArrayByte(big, 0, 0x100000 - 1)),
        "1 MB cart's identity is the file")

# 3c. A cart is its WHOLE file. The header's identity hashes only the first
# 1 MB (and its rom_size is a fixed tag), so a hack that differs only past
# 1 MB took the original's states. Every GBA state this build writes also
# carries a whole-ROM trailer (STATE_FLAG_WHOLE_ROM), enforced when present;
# the header stays what older readers compare, so they still load the file,
# and a state without the trailer (an older build's) is judged by the header
# alone, as before.

proc whole_rom_less(img: string): string =
  ## The image as a build before the trailer wrote it: the trailer (always
  ## last) gone and its flag clear.
  let t = parse_state_whole_rom(img)
  doAssert t.kind == wrPresent
  result = img[0 ..< img.len - 4 - WHOLE_ROM_TRAILER_LEN]
  result[14] = char(uint8(result[14]) and not uint8(STATE_FLAG_WHOLE_ROM))

proc big_gba_rom(name: string; size: int; poke = -1): string =
  ## A `size`-byte cart: inputrec.gba's code at the front, a fixed pattern
  ## after it, and byte `poke` (if any) flipped.
  let code = readFile(ROM_DIR / GBA_ROMS[0][0])
  var rom = newString(size)
  for i in 0 ..< size:
    rom[i] = char(uint8((i * 31 + (i shr 7) * 17 + 3) and 0xFF))
  for i in 0 ..< code.len: rom[i] = code[i]
  if poke >= 0: rom[poke] = char(uint8(rom[poke]) xor 0x5A'u8)
  result = getTempDir() / ("dingbat_wholerom_" & name & ".gba")
  writeFile(result, rom)

proc run_whole_rom() =
  echo "whole-ROM identity: a cart that differs only past 1 MB is another cart"
  const MB = 0x100000
  let path_a  = big_gba_rom("a", 2 * MB)
  let path_a2 = big_gba_rom("a2", 2 * MB, poke = MB + 0x1234)   # a hack
  let path_a3 = big_gba_rom("a3", MB + MB div 2)                # a's prefix
  defer:
    for p in [path_a, path_a2, path_a3]: removeFile(p)
  proc boot(p: string): GBA =
    result = new_gba("", p, run_bios = false, use_hle = true)
    result.post_init()
    for _ in 0 ..< 30: result.step_frame()
  let a = boot(path_a)
  let a2 = boot(path_a2)
  let a3 = boot(path_a3)

  # The identities, cached at load, are the file's bytes.
  let file_a = readFile(path_a)
  check(a.cartridge.rom_identity == fnv1a(toOpenArrayByte(file_a, 0, MB - 1)) and
        a.cartridge.rom_identity_whole == fnv1a(file_a),
        "the 1 MB and whole-file identities are hashes of the file")
  check(a.cartridge.rom_identity_whole != a2.cartridge.rom_identity_whole and
        a.cartridge.rom_identity == a2.cartridge.rom_identity,
        "the hack has its own whole-ROM identity and the same 1 MB one")

  let plain = a.state_bytes()
  let thumbed = a.state_bytes(thumbnail = true)
  # The premise: the header cannot tell the two carts apart.
  check(rom_identity(plain) == rom_identity(a2.state_bytes()),
        "the header's ROM identity is the same for both carts")
  check(parse_state_whole_rom(plain).kind == wrPresent and
        parse_state_whole_rom(thumbed).kind == wrPresent,
        "every GBA state carries the whole-ROM trailer")
  let (tw, th, px) = parse_state_thumbnail(thumbed)
  check(tw > 0 and th > 0 and px.len == tw * th * 2,
        "the thumbnail trailer still comes first, where older readers look")

  check(a.load_state_bytes(plain) and a.load_state_bytes(thumbed),
        "the cart loads its own states")
  check(a.state_is_for(plain), "and claims them")
  for (img, what) in [(plain, "state"), (thumbed, "thumbnail state")]:
    for (emu, who) in [(a2, "the hack"), (a3, "a cart with a's first 1 MB, shorter")]:
      let before = emu.state_payload()
      let ok = emu.load_state_bytes(img)
      check(not ok and last_state_reject_kind == srkWrongRom,
            who & " refuses a's " & what & " as another game's",
            "loaded " & $ok & ", kind " & $last_state_reject_kind)
      check(emu.state_payload() == before, who & " is untouched")
      check(not emu.state_is_for(img), who & " does not claim a's " & what)

  # A state from before the trailer: the header decides, as it always did.
  let old_plain = whole_rom_less(plain)
  let old_thumbed = whole_rom_less(thumbed)
  check(a.load_state_bytes(old_plain) and a.load_state_bytes(old_thumbed),
        "an older build's state (no trailer) loads")
  check(a2.load_state_bytes(old_plain),
        "and, having only the 1 MB identity, loads in the hack too (as before)")
  check(parse_state_thumbnail(old_thumbed).pixels == px,
        "the thumbnail reads the same without the whole-ROM trailer")

  # What a reader that knows no whole-ROM trailer (every build before this
  # one) does with the new image: the same header checks, the flags ignored,
  # bytes past the payload ignored. It gets the same payload out.
  for img in [plain, thumbed]:
    var got = ""
    try:
      got = parse_state_payload(img, ckGBA, a.cartridge.rom_identity,
                                0x02000000'u32).payload
    except CatchableError: discard
    check(got.len > 0 and
          got == parse_state_payload(whole_rom_less(img), ckGBA,
                                     a.cartridge.rom_identity,
                                     0x02000000'u32).payload,
          "a reader without the trailer takes the new image's payload")

  # A flagged trailer that is cut off is a short file, not an anonymous state.
  check(not a.load_state_bytes(plain[0 ..< plain.len - 4]) and
        last_state_reject_kind == srkTruncated,
        "a state whose whole-ROM trailer is cut off is refused as truncated")
  # Wild lengths (a stranger's file) are a short file too, never a crash.
  var wild = plain
  for i in 0 .. 3: wild[plain.len - 12 + i] = '\xFF'
  var wild_thumb = thumbed
  let thumb_len_at = STATE_HEADER_SIZE + (block:
    var r = Reader(buf: thumbed, pos: 24)
    int(r.read_u32())) + 4
  for i in 0 .. 3: wild_thumb[thumb_len_at + i] = '\xF0'
  for (img, what) in [(wild, "whole-ROM"), (wild_thumb, "thumbnail")]:
    check(not a.load_state_bytes(img) and last_state_reject_kind == srkTruncated,
          "a " & what & " trailer length past the end is refused as truncated")
    check(a.state_is_for(img), "and the header still names the cart")
  # A later build may lengthen the trailer: the first 8 bytes still decide.
  var longer = plain[0 ..< plain.len - 12]
  var w = Writer()
  w.write_u32(12)
  w.write_u32(a.cartridge.rom_identity_whole)
  w.write_u32(uint32(a.cartridge.rom_size))
  w.write_u32(0xDEADBEEF'u32)
  longer.add w.buf
  check(a.load_state_bytes(longer) and not a2.load_state_bytes(longer),
        "a longer trailer from a later build is read by its first 8 bytes")

  # A cheat patches the ROM buffer; the identities were taken at load.
  a.cartridge.rom[MB + 0x1234] = a.cartridge.rom[MB + 0x1234] xor 0xFF'u8
  check(a.state_bytes().parse_state_whole_rom().rom.hash ==
          a.cartridge.rom_identity_whole and a.load_state_bytes(plain),
        "a patched ROM buffer does not re-identify the cart")

  # A cart of 1 MB or less: both identities are the same hash.
  let small = new_gba_for(GBA_ROMS[0][0])
  check(small.cartridge.rom_identity_whole == small.cartridge.rom_identity,
        "under 1 MB the whole-ROM identity is the header's")

  # GB never had the limit: its header hashes the whole file and carries
  # its real length, so it writes no trailer.
  var gb_rom = newString(2 * MB)
  for i in 0 ..< gb_rom.len: gb_rom[i] = char(uint8((i * 37 + 11) and 0xFF))
  gb_rom[0x0147] = char(0x19)   # MBC5
  gb_rom[0x0148] = char(0x06)   # 2 MB
  gb_rom[0x0149] = '\0'
  let gb_a = getTempDir() / "dingbat_wholerom_a.gb"
  let gb_a2 = getTempDir() / "dingbat_wholerom_a2.gb"
  writeFile(gb_a, gb_rom)
  gb_rom[MB + 0x1234] = char(uint8(gb_rom[MB + 0x1234]) xor 0x5A'u8)
  writeFile(gb_a2, gb_rom)
  defer:
    removeFile(gb_a)
    removeFile(gb_a2)
  let g = new_gb("", gb_a, headless = true, run_bios = false)
  g.post_init()
  for _ in 0 ..< 30: g.step_frame()
  let g2 = new_gb("", gb_a2, headless = true, run_bios = false)
  g2.post_init()
  let gimg = g.state_bytes(thumbnail = true)
  check(parse_state_whole_rom(gimg).kind == wrAbsent, "a GB state has no trailer")
  check(g.load_state_bytes(gimg) and not g2.load_state_bytes(gimg) and
        last_state_reject_kind == srkWrongRom,
        "a GB cart differing past 1 MB already refuses by the header")

proc storage_shape(emu: GBA): string =
  ## storage_kind_tag is private, so the tests read the object's shape.
  if emu.storage of EEPROM: "eeprom"
  elif emu.storage of Flash: "flash"
  elif emu.storage of PendingStorage: "pending"
  elif emu.storage of NoBackup: "none"
  else: "sram"

proc run_cart_shapes() =
  ## Every corpus state comes from a cart with no backup chip and, on the GB
  ## side, a plain 32 KB ROM with no mapper, so the Flash/EEPROM and mapper
  ## save/load branches would otherwise never run in CI. Committing a state
  ## per shape would prove nothing about migrations (all this build's
  ## revision), so instead synthesise each shape, take a state, put it back.
  echo "cart shapes: every storage kind and mapper round-trips a state"
  let tmp = getTempDir()

  # --- GBA: one ROM per backup type -----------------------------------------
  # find_storage_type scans the file for a marker string, so appending exactly
  # one marker selects the chip. Markers are checked in StorageType order, so
  # each ROM carries only its own.
  let base = readFile(ROM_DIR / GBA_ROMS[0][0])
  for (marker, want) in [("SRAM_V", stSRAM), ("EEPROM_V", stEEPROM),
                         ("FLASH_V", stFLASH), ("FLASH512_V", stFLASH512),
                         ("FLASH1M_V", stFLASH1M),
                         # SRAM + one flash library: the game wants flash
                         ("SRAM_V\0FLASH512_V", stFLASH512),
                         ("SRAM_V\0FLASH_V", stFLASH),
                         # EEPROM beside another library: the game's accesses
                         # choose (storage/pending.nim); nothing here touches
                         # save memory, so it stays undecided
                         ("EEPROM_V\0SRAM_V", stNone)]:
    let path = tmp / ("dingbat_shape_" & marker.replace("\0", "_") & ".gba")
    writeFile(path, base & marker & "\0")
    defer: removeFile(path)
    let emu = new_gba("", path, run_bios = false, use_hle = true)
    emu.post_init()
    # storage_kind_tag is private, so assert on the object shape it encodes:
    # EEPROM and Flash are distinct ref types, SRAM is the plain base.
    let shape = storage_shape(emu)
    let want_shape =
      case want
      of stEEPROM: "eeprom"
      of stFLASH, stFLASH512, stFLASH1M: "flash"
      of stNone: "pending"
      else: "sram"
    check(shape == want_shape,
          "GBA " & marker & " is detected as " & want_shape,
          "got " & shape)
    for _ in 0 ..< 30: emu.step_frame()
    let img = emu.state_bytes()
    check(emu.load_state_bytes(img),
          "GBA " & $want & " state round-trips")

  # --- GBA: the chip an undecided cart settles on, and states across that --
  # (storage/pending.nim). Each access goes through the storage object, as
  # the bus would send it.
  for (marker, act, want_shape) in [
      ("EEPROM_V\0SRAM_V", "eeprom-window", "eeprom"),
      ("EEPROM_V\0SRAM_V", "probe-write", "pending"),
      ("EEPROM_V\0SRAM_V", "load-then-write", "sram"),
      ("", "eeprom-window", "eeprom"),
      ("", "sram-read", "sram"),
      ("", "flash-command", "flash")]:
    let tag = if marker.len == 0: "none" else: marker.replace("\0", "_")
    let path = tmp / ("dingbat_pending_" & tag & "_" & act & ".gba")
    writeFile(path, base & marker & "\0")
    defer:
      removeFile(path)
      removeFile(path[0 ..< path.rfind('.')] & ".sav")
    let emu = new_gba("", path, run_bios = false, use_hle = true)
    emu.post_init()
    if not (emu.storage of PendingStorage):
      check(false, "GBA " & tag & " starts undecided", "got " & storage_shape(emu))
      continue
    for _ in 0 ..< 5: emu.step_frame()
    let before = emu.state_bytes()
    case act
    of "eeprom-window": discard emu.storage[0x0D000000'u32]
    of "probe-write": emu.storage[0x0E000000'u32] = 0x5A'u8
    of "load-then-write":
      for i in 0 ..< 300: discard emu.storage[0x0E000000'u32 + uint32(i)]
      emu.storage[0x0E000010'u32] = 0x5A'u8
    of "sram-read": discard emu.storage[0x0E000000'u32]
    of "flash-command": emu.storage[0x0E005555'u32] = 0xAA'u8
    check(storage_shape(emu) == want_shape,
          "GBA " & tag & ": " & act & " settles " & want_shape,
          "got " & storage_shape(emu))
    if act == "load-then-write":
      check(emu.storage[0x0E000010'u32] == 0x5A'u8,
            "GBA " & tag & ": the write that settles SRAM lands")
    # a state from before the choice puts the cart back undecided, and one
    # from after it settles the chip again
    let after = emu.state_bytes()
    check(emu.load_state_bytes(before) and storage_shape(emu) == "pending",
          "GBA " & tag & ": " & act & ": an undecided state loads after the choice",
          "got " & storage_shape(emu))
    check(emu.load_state_bytes(after) and storage_shape(emu) == want_shape,
          "GBA " & tag & ": " & act & ": the settled state loads into an undecided cart",
          "got " & storage_shape(emu))

  # GB: one minimal 32 KB image per mapper; the header's cart type picks the
  # mapper and the RAM size byte gives it cart RAM to serialize. Nothing
  # executes.
  for (ctype, ramsz, name) in [(0x03'u8, 0x02'u8, "MBC1+RAM+BAT"),
                               (0x06'u8, 0x00'u8, "MBC2+BAT"),
                               (0x10'u8, 0x02'u8, "MBC3+TIMER+RAM+BAT"),
                               (0x1B'u8, 0x03'u8, "MBC5+RAM+BAT"),
                               (0x22'u8, 0x02'u8, "MBC7"),
                               (0xFE'u8, 0x02'u8, "HuC3")]:
    let path = tmp / ("dingbat_shape_gb_" & name & ".gb")
    var rom = newString(0x8000)
    for i in 0 ..< rom.len: rom[i] = char(uint8((i * 37 + 11) and 0xFF))
    rom[0x0147] = char(ctype)
    rom[0x0148] = '\0'          # 32 KB
    rom[0x0149] = char(ramsz)
    writeFile(path, rom)
    defer:
      removeFile(path)
      removeFile(path[0 ..< path.rfind('.')] & ".sav")
    let emu = new_gb("", path, headless = true, run_bios = false)
    emu.post_init()
    for _ in 0 ..< 30: emu.step_frame()
    let img = emu.state_bytes()
    check(emu.load_state_bytes(img), "GB " & name & " state round-trips")

proc run_rejections() =
  ## The rejection path must stay a clean refusal, never a partial apply: a
  ## user who loads a state from the wrong ROM keeps playing, they do not get
  ## a half-restored machine.
  echo "rejection: bad images are refused without disturbing the emulator"
  let emu = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: emu.step_frame()
  let good = emu.state_bytes()
  let before = emu.state_payload()

  var wrong_version = good
  wrong_version[8] = char(uint8(STATE_VERSION) + 1)
  check(not emu.load_state_bytes(wrong_version), "future version refused")
  check(emu.state_payload() == before, "emulator untouched after version refusal")

  var wrong_rom = good
  wrong_rom[16] = char(uint8(good[16]) xor 0xFF'u8)   # rom_checksum byte 0
  check(not emu.load_state_bytes(wrong_rom), "other ROM refused")
  check(emu.state_payload() == before, "emulator untouched after ROM refusal")

  var wrong_core = good
  wrong_core[12] = char(uint8(ckGB))
  check(not emu.load_state_bytes(wrong_core), "other core refused")

  check(not emu.load_state_bytes(good[0 ..< good.len div 2]), "truncated refused")
  check(not emu.load_state_bytes("not a state at all"), "garbage refused")
  check(emu.state_payload() == before, "emulator untouched after every refusal")

proc run_hostile_fields() =
  ## A file is outside input: the payload hash is an integrity check, so a
  ## state can say anything. Every field the core later uses as an index, a
  ## shift or a divisor is refused at load, never handed on, because the
  ## optimised core is quirky (gba.nim): past a failed check it goes on, and
  ## a wild index is a SIGSEGV, not an IndexDefect. Each value is written by
  ## the real saver from a machine holding it, then offered to another one,
  ## which has to refuse it and stay as it was. tools/statefuzz.nim finds
  ## these; each is one it found, or the audit that followed.
  echo "hostile fields: a state's indexes, shifts and divisors are range-checked"
  let tmp = getTempDir()
  let base_rom = readFile(ROM_DIR / GBA_ROMS[0][0])
  proc cart(marker: string): string =
    if marker.len == 0: return ROM_DIR / GBA_ROMS[0][0]
    result = tmp / ("dingbat_hostile_" & marker & ".gba")
    writeFile(result, base_rom & marker & "\0")
  proc offer(marker, what: string; poke: proc (e: GBA)) =
    let path = cart(marker)
    let src = new_gba("", path, run_bios = false, use_hle = true)
    src.post_init()
    for _ in 0 ..< 30: src.step_frame()
    poke(src)
    let img = src.state_bytes()
    let dst = new_gba("", path, run_bios = false, use_hle = true)
    dst.post_init()
    for _ in 0 ..< 30: dst.step_frame()
    let before = dst.state_payload()
    check(not dst.load_state_bytes(img) and dst.state_payload() == before,
          what & " is refused, emulator untouched")
  offer("", "a FIFO read position past the FIFO",
        proc (e: GBA) = e.apu.dma_channels.positions[0] = 0x10000006)
  offer("", "a negative FIFO fill",
        proc (e: GBA) = e.apu.dma_channels.sizes[1] = -5)
  offer("", "a pipeline position past its two words",
        proc (e: GBA) = e.cpu.pipeline.pos = 5)
  offer("", "a square duty past PSG_DUTY",
        proc (e: GBA) = e.apu.channel2.duty = 9)
  offer("", "a sweep shift of 40",
        proc (e: GBA) = e.apu.channel1.shift = 40)
  offer("", "a frequency of 0x800 (a zero period)",
        proc (e: GBA) = e.apu.channel3.frequency = 0x800)
  offer("", "a wave bank past the wave RAM",
        proc (e: GBA) = e.apu.channel3.wave_ram_bank = 2)
  offer("", "a noise clock shift of 30",
        proc (e: GBA) = e.apu.channel4.clock_shift = 30)
  offer("", "an RTC read with no bits",
        proc (e: GBA) =
          e.bus.gpio.rtc.state = rtcReading
          e.bus.gpio.rtc.buffer.size = 0)
  offer("", "an RTC bias of 2^62 seconds",
        proc (e: GBA) = e.bus.gpio.rtc.bias = 1'i64 shl 62)
  offer("", "an affine reference point that overflows",
        proc (e: GBA) = e.ppu.bgref_int[0][1] = high(int32))
  offer("", "a second PPU event chain",
        proc (e: GBA) = e.scheduler.schedule(100, etPPUStartLine))
  offer("FLASH_V", "a second bank on a one-bank flash",
        proc (e: GBA) = Flash(e.storage).bank = 1)
  offer("FLASH_V", "a bank-set pending on a one-bank flash",
        proc (e: GBA) = Flash(e.storage).state.incl(fsSetBank))
  offer("FLASH_V", "a 1 Mbit flash type over 64 KB",
        proc (e: GBA) = Flash(e.storage).flash_type = stFLASH1M)
  offer("EEPROM_V", "a 64 Kbit EEPROM over a 512-byte buffer",
        proc (e: GBA) =
          let ep = EEPROM(e.storage)
          ep.eeprom_size = some(eeprom64k)
          ep.memory.setLen(0x200))
  offer("EEPROM_V", "an EEPROM read at bit 64",
        proc (e: GBA) = EEPROM(e.storage).read_bits = 64)
  for m in ["FLASH_V", "EEPROM_V"]:
    removeFile(tmp / ("dingbat_hostile_" & m & ".gba"))
    removeFile(tmp / ("dingbat_hostile_" & m & ".sav"))

  # The scheduler drops an event rather than write past its buffer (only a
  # corrupt state could fill it)
  let s = new_scheduler()
  for i in 0 ..< MAX_EVENTS + 8: s.schedule(1000 + i, etPPUStartLine)
  check(toSeq(s.events).len == MAX_EVENTS,
        "a full scheduler drops an event instead of overrunning its buffer")

proc run_packed() =
  ## pack_state is how every stored state is written (.state files, the
  ## web's IndexedDB and Drive, iOS): header readable as is, body deflated.
  echo "packed: stored states are deflated, and read back the same"
  let emu = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: emu.step_frame()
  let plain = emu.state_bytes(thumbnail = true)
  let packed = pack_state(plain)
  check(is_packed_state(packed) and not is_packed_state(plain), "flag marks the packed image")
  check(packed.len * 4 < plain.len,
        "a GBA state packs to under a quarter", $plain.len & " -> " & $packed.len)
  check(packed[0 ..< 14] == plain[0 ..< 14] and packed[16 ..< 32] == plain[16 ..< 32],
        "magic, version, core, revision, ROM identity and payload length stay " &
        "readable in the header")
  check(unpack_state(packed) == plain, "unpack gives the plain image back")
  check(pack_state(packed) == packed, "packing twice is packing once")
  check(unpack_state(plain) == plain, "an older, plain state passes through")
  let before = emu.state_payload()
  check(emu.load_state_bytes(packed) and emu.state_payload() == before,
        "a packed state loads")
  check(emu.state_is_for(packed), "a packed state names its cart (whole-ROM trailer inside)")
  check(parse_state_thumbnail(packed) == parse_state_thumbnail(plain) and
        parse_state_thumbnail(packed).w > 0, "its thumbnail reads")
  check(parse_state_whole_rom(packed) == parse_state_whole_rom(plain),
        "its whole-ROM trailer reads")
  var damaged = packed
  damaged[STATE_HEADER_SIZE + 40] = char(uint8(damaged[STATE_HEADER_SIZE + 40]) xor 0x55'u8)
  check(not emu.load_state_bytes(damaged) and last_state_reject_kind == srkCorrupt and
        emu.state_payload() == before, "a damaged body is refused, emulator untouched")
  check(not emu.load_state_bytes(packed[0 ..< packed.len div 2]) and
        emu.state_payload() == before, "a cut-off packed state is refused")
  var newer = packed
  newer[8] = char(uint8(STATE_VERSION) + 1)
  check(not emu.load_state_bytes(newer) and last_state_reject_kind == srkTooNew,
        "a newer container is still refused as newer")
  let g = new_gb_for(GB_ROMS[0][0])
  for _ in 0 ..< 30: g.step_frame()
  let gplain = g.state_bytes(thumbnail = true)
  let gpacked = pack_state(gplain)
  check(gpacked.len < gplain.len and g.load_state_bytes(gpacked) and
        g.state_is_for(gpacked), "a GB state packs and loads",
        $gplain.len & " -> " & $gpacked.len)
  let dir = getTempDir() / "dingbat_packed_test"
  createDir(dir)
  let path = dir / "slot.state"
  check(emu.save_state(path, thumbnail = true) and is_packed_state(readFile(path)) and
        emu.load_state(path), "save_state writes a packed file, load_state reads it")
  removeDir(dir)

# 4. The GBA rev 3 -> 4 IntrWait migration, the only one that rewrites guest
# memory. Shapes:
#   rev 4 (parked in IntrWait): System sp lowered 16, the four frame words
#     in memory, r4 = 1, r2 = mirror, lr_sys = 0x34C
#   rev 3: sp unshifted, no frame in memory, r4/r2/lr_sys still the CALLER's
# migrate_intr_wait_frame maps the second onto the first, so converting a
# rev-4 shape DOWN to rev 3 and migrating back must reproduce the rev-4
# payload byte for byte, with no reference to the migration's own code. No
# committed test ROM calls IntrWait, so the shape is built by hand,
# mirroring hle_intr_wait (gba/hle_bios.nim).

# Offset of halt_resume_pop, the last byte of the CPU section — the one byte
# that separates a rev-4 payload from a rev-3 one.
const CPU_SEC_LEN =
  1 +           # section tag
  16 * 4 +      # r0..r15
  4 + 4 +       # cpsr, spsr
  6 * 7 * 4 +   # reg_banks
  6 * 4 +       # spsr_banks
  4 + 4 +       # pipeline buffer
  1 + 1 +       # pipeline pos, size
  1 + 1 +       # halted, stopped
  1 + 2 + 4 +   # intr_wait active/mask/resume_addr
  1 + 4 + 4 +   # halt_wake, halt_resume_charge, halt_resume_addr
  1             # halt_resume_pop
const HALT_RESUME_POP_OFFSET = CPU_SEC_LEN - 1

# The DMA section (tag GBA_SEC_DMA, four channels) gained a u16 `count` per
# channel at rev 5. Its offset is not constant (the bus and scheduler
# sections ahead of it are variable-length), so it is located by its tag and
# confirmed by GBA_SEC_GPIO landing one section-length later.
const
  DMA_TAG      = 0xC9'u8
  GPIO_TAG     = 0xCA'u8
  DMA_CH_LEN   = 4 + 4 + 4 + 4 + 2 + 2 + 4 + 2  # sad dad src dst cnt_l cnt_h latch count
  DMA_SEC_LEN  = 1 + 4 * DMA_CH_LEN             # up to rev 10
  DMA_COUNT_AT = DMA_CH_LEN - 2                 # `count` is last in a channel
  # Rev 11 ends the section with the two sound channels' FIFO hand-back
  # bytes (DMA.fifo_chain)
  DMA_FIFO_LEN = 2

# The PPU section (tag GBA_SEC_PPU) gained its line-start latches at rev 6:
# bg_enable_hist u16, win0/win1 inside, the 0x400-byte OAM view and its
# stale flag, after the framebuffer and just ahead of GBA_SEC_APU.
const
  PPU_TAG        = 0xCB'u8
  APU_TAG        = 0xCC'u8
  PPU_PRE_LEN    = 1 + 6 + 4 * 6 + 2 * (4 * 2 + 2 * 12) + 10 * 2 +
                   0x400 + 0x18000 + 0x400 + 4 + 0x9600 * 2
  PPU_LATCH_LEN  = 2 + 1 + 1 + 0x400 + 1

# The GPIO section (tag GBA_SEC_GPIO) at rev 7: the RTC's irq + m24 bools
# became one status byte, and bias (u64), bias_set, wday_bias (u8), bias_host
# follow the epoch. Located by its tag and confirmed by GBA_SEC_PPU one section later.
const
  GPIO_SEC_LEN_V7  = 1 + 3 + 3 + 1 + 4 + 4 + 8 + 1 + 1 + 8 + 8 + 1 + 1 + 1
  GPIO_STATUS_AT   = 1 + 3 + 3 + 1 + 4 + 4 + 8
  GPIO_CLOCK_AT_V6 = GPIO_STATUS_AT + 2 + 1 + 8  # after irq, m24, det, epoch

# The bus section (tag GBA_SEC_BUS) gained the prefetch pause/run state at
# rev 8: pf_paused, pf_running (bools) and pf_count (u8), last before
# GBA_SEC_SCHED. Fixed length: cycles, bios latch, both work RAMs, the two
# burst trackers, rom_free_since, rom_hot, dma_active.
const
  BUS_TAG         = 0xC2'u8
  SCHED_TAG       = 0xC3'u8
  BUS_PRE_LEN     = 1 + 4 + 4 + 0x40000 + 0x8000 + 4 + 4 + 8 + 1 + 1
  BUS_PF_LEN      = 1 + 1 + 1

# Rev 9 added one section, the machine state a frame boundary can leave in
# flight (GBA_SEC_INFLIGHT, gba/savestate.nim save_inflight_state), last
# before the END tag. Fixed length, pinned here: a field added to it without
# a revision bump changes the length and fails the strip below.
const
  PIPE2_LEN        = 2 + 2 + 8            # pipe2_raised, pipe2_new, pipe2_at
  INFLIGHT_TAG     = 0xCE'u8
  END_TAG          = 0xCF'u8
  INFLIGHT_SEC_LEN =
    1 +                                   # tag
    1 + 8 + 1 + 4 + 3 * 4 +               # cpu: irq_line(+at), refill, CpuSet cont
    4 + 1 + 1 + 1 + 1 + 1 +               # bus: fetch page/key/costs, sync bits, closing
    8 + 4 + 8 + 1 + 4 + 4 +               #   DMA end/held/request/has_run, open bus, IWRAM
    1 + 8 + 8 + 8 + 1 + 1 + 8 +           #   deferral, access window, idle_until
    8 + 1 + 1 + 8 + 4 +                   #   immediate DMA, IRQ_LAST_WAITS record
    8 + 2 + 2 + 2 + 1 + 8 + 8 + 8 + 8 + 1 + # interrupts: gate, pipe, stall
    4 * (2 + 2 + 8) +                     # timers: tm_pre, tmd_prev, write cycle
    1 + 4 * 8 +                           # DMA: video latch, immediate due
    4 + 1 +                               # MMIO: memory control, POSTFLG
    4 * 4 +                               # APU: PSG arm delays
    4 +                                   # PPU: frames owed to step_frame
    PIPE2_LEN                             # rev 12: the synchroniser's second raise

# Rev 10 added the PSG section (GBA_SEC_PSG, gba/savestate.nim
# save_psg_state) after it, last before END; fixed length, pinned the same
# way.
const
  PSG_TAG     = 0xD0'u8
  PSG_SEC_LEN =
    1 +                                   # tag
    1 + 1 + 1 + (1 + 4) +                 # ch1 shift-0 check: slow, anchor, armed, stop
    (1 + 4) +                             # master-on stamp
    1 + 1 +                               # ch1 / ch2 latched duty output
    3 +                                   # ch1 / ch2 / ch4 envelope extra tick
    2 + (1 + 4) +                         # ch4 divisor stage: counter, next increment
    1                                     # ch3 bank playing

proc strip_psg(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-10 layout. The
  ## shift-0 check's spare bits in the APU section are left clear, which a
  ## rev-9 reader takes as a disarmed check.
  let at = payload.len - 1 - PSG_SEC_LEN
  if at < 0 or payload[at] != char(PSG_TAG) or payload[^1] != char(END_TAG):
    return false
  payload.delete(at ..< payload.len - 1)
  true

proc strip_inflight(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-9 layout.
  if not strip_psg(payload): return false
  let at = payload.len - 1 - INFLIGHT_SEC_LEN
  if at < 0 or payload[at] != char(INFLIGHT_TAG) or payload[^1] != char(END_TAG):
    return false
  payload.delete(at ..< payload.len - 1)
  true

proc strip_bus_prefetch(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-8 bus layout.
  var found = -1
  for i in 0 .. payload.len - BUS_PRE_LEN - BUS_PF_LEN - 1:
    if payload[i] == char(BUS_TAG) and
       payload[i + BUS_PRE_LEN + BUS_PF_LEN] == char(SCHED_TAG):
      if found >= 0: return false  # ambiguous
      found = i
  if found < 0: return false
  let at = found + BUS_PRE_LEN
  payload.delete(at ..< at + BUS_PF_LEN)
  true

proc strip_rtc_clock(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-7 GPIO layout.
  var found = -1
  for i in 0 .. payload.len - GPIO_SEC_LEN_V7 - 1:
    if payload[i] == char(GPIO_TAG) and payload[i + GPIO_SEC_LEN_V7] == char(PPU_TAG):
      if found >= 0: return false  # ambiguous
      found = i
  if found < 0: return false
  let status = uint8(payload[found + GPIO_STATUS_AT])
  let irq = if (status and 0x08) != 0: '\x01' else: '\x00'
  let m24 = if (status and 0x40) != 0: '\x01' else: '\x00'
  payload[found + GPIO_STATUS_AT] = irq
  payload.insert($m24, found + GPIO_STATUS_AT + 1)
  let at = found + GPIO_CLOCK_AT_V6
  payload.delete(at ..< at + 8 + 1 + 1 + 1)
  true

proc strip_ppu_latches(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-6 PPU layout.
  var found = -1
  for i in 0 .. payload.len - PPU_PRE_LEN - PPU_LATCH_LEN - 1:
    if payload[i] == char(PPU_TAG) and
       payload[i + PPU_PRE_LEN + PPU_LATCH_LEN] == char(APU_TAG):
      if found >= 0: return false  # ambiguous
      found = i
  if found < 0: return false
  let at = found + PPU_PRE_LEN
  payload.delete(at ..< at + PPU_LATCH_LEN)
  true

proc strip_pipe2(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-12 in-flight layout
  ## by dropping the synchroniser's second raise at the section's end (with
  ## the PSG section after it, or already stripped).
  for tail in [PSG_SEC_LEN, 0]:
    let at = payload.len - 1 - tail - INFLIGHT_SEC_LEN
    if at >= 0 and payload[at] == char(INFLIGHT_TAG) and payload[^1] == char(END_TAG):
      let stop = at + INFLIGHT_SEC_LEN
      payload.delete(stop - PIPE2_LEN ..< stop)
      return true
  false

proc strip_dma_fifo(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-11 DMA layout by
  ## dropping the FIFO hand-back bytes at the end of the section.
  var found = -1
  for i in 0 .. payload.len - DMA_SEC_LEN - DMA_FIFO_LEN - 1:
    if payload[i] == char(DMA_TAG) and
       payload[i + DMA_SEC_LEN + DMA_FIFO_LEN] == char(GPIO_TAG):
      if found >= 0: return false  # ambiguous
      found = i
  if found < 0: return false
  payload.delete(found + DMA_SEC_LEN ..< found + DMA_SEC_LEN + DMA_FIFO_LEN)
  true

proc strip_dma_count(payload: var string): bool =
  ## Rewrite a payload this build wrote into the pre-rev-5 DMA layout by
  ## dropping each channel's `count`. Returns false if the section could not
  ## be located unambiguously.
  var found = -1
  for i in 0 .. payload.len - DMA_SEC_LEN - 1:
    if payload[i] == char(DMA_TAG) and payload[i + DMA_SEC_LEN] == char(GPIO_TAG):
      if found >= 0: return false  # ambiguous
      found = i
  if found < 0: return false
  # Delete from the last channel backwards so earlier offsets stay valid.
  for ch in countdown(3, 0):
    let at = found + 1 + ch * DMA_CH_LEN + DMA_COUNT_AT
    payload.delete(at .. at + 1)
  true

proc park_in_intr_wait(emu: GBA; shifted: bool) =
  ## The shape an HLE IntrWait leaves the machine in, current (`shifted`) or
  ## pre-32dd8bb; copied from hle_intr_wait, not from the migration.
  let cpu = emu.cpu
  cpu.cpsr.mode = 0x1F        # System: sys_sp is plain r13
  cpu.r[13] = 0x03007F00'u32  # somewhere sane in IWRAM
  cpu.r[2]  = 0xCAFEBABE'u32  # the caller's r2 ...
  cpu.r[4]  = 0x12345678'u32  # ... r4 ...
  cpu.r[14] = 0x08001234'u32  # ... and lr
  cpu.intr_wait_active = true
  cpu.intr_wait_mask = 1
  cpu.intr_wait_resume_addr = 0x08000100'u32
  cpu.halted = true
  if shifted:
    let usp = cpu.r[13]
    emu.bus.write_word_internal(usp - 4,  cpu.r[14])
    emu.bus.write_word_internal(usp - 8,  cpu.r[2])
    emu.bus.write_word_internal(usp - 12, 0x170'u32)
    emu.bus.write_word_internal(usp - 16, cpu.r[4])
    cpu.r[13] = usp - 16
    cpu.r[4] = 1
    cpu.r[2] = uint32(emu.bus.wram_chip[0x7FF8]) or
               (uint32(emu.bus.wram_chip[0x7FF9]) shl 8)
    cpu.r[14] = 0x34C'u32

proc run_intr_wait_migration() =
  echo "GBA rev 3 -> 4: the IntrWait frame retrofit is the exact inverse"
  # (a) the shape this build produces
  let a = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: a.step_frame()
  a.park_in_intr_wait(shifted = true)
  # Pre-rev-7 builds read RTC status as 42h (bit 1 forced); a fresh cart now
  # reads 40h. Start from 42h so the migrated status is exactly this one.
  a.bus.gpio.rtc.status = 0x42
  let rev4 = a.state_payload()

  # (b) the shape the old build produced for the same wait
  let b = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: b.step_frame()
  b.park_in_intr_wait(shifted = false)
  b.bus.gpio.rtc.status = 0x42
  var rev3 = b.state_payload()
  # A rev-3 payload has no halt_resume_pop byte (rev 4) and no per-channel
  # DMA `count` (rev 5), PPU line-start latches (rev 6), RTC clock (rev 7),
  # bus prefetch state (rev 8) nor in-flight section (rev 9); every later
  # field addition belongs here too.
  check(rev3.len == rev4.len, "the two parked payloads differ only by the flag")
  rev3.delete(HALT_RESUME_POP_OFFSET .. HALT_RESUME_POP_OFFSET)
  check(strip_inflight(rev3), "rev-9 in-flight section located and removed")
  check(strip_dma_fifo(rev3), "rev-11 DMA FIFO hand-back bytes located and removed")
  check(strip_dma_count(rev3), "rev-5 DMA count fields located and removed")
  check(strip_ppu_latches(rev3), "rev-6 PPU latch fields located and removed")
  check(strip_rtc_clock(rev3), "rev-7 RTC status/clock fields located and removed")
  check(strip_bus_prefetch(rev3), "rev-8 bus prefetch fields located and removed")

  # (c) read the rev-3 payload as rev 3 and compare against (a)
  let c = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: c.step_frame()
  var migrated = false
  try:
    c.apply_state_payload(rev3, 3)
    migrated = true
  except CatchableError:
    check(false, "rev-3 IntrWait state applies", getCurrentExceptionMsg())
  if migrated:
    # Up to the rev-9 and rev-10 sections, which a rev-3 state never had: its
    # load gives them a fresh machine's values, where (a) has its own run's.
    let keep = rev4.len - 1 - PSG_SEC_LEN - INFLIGHT_SEC_LEN
    check(c.state_payload()[0 ..< keep] == rev4[0 ..< keep],
          "migrated rev-3 payload is byte-identical to the rev-4 one")
    check(c.cpu.r[13] == 0x03007F00'u32 - 16, "System sp lowered by the frame")
    check(c.bus.read_word_internal(0x03007F00'u32 - 8) == 0xCAFEBABE'u32,
          "caller's r2 is where the resume pops it from")
    check(c.bus.read_word_internal(0x03007F00'u32 - 16) == 0x12345678'u32,
          "caller's r4 is where the resume pops it from")
    check(c.bus.read_word_internal(0x03007F00'u32 - 4) == 0x08001234'u32,
          "caller's lr is where the resume pops it from")

  # (d) not reconstructible, so must be refused: intr_wait_active with the
  # CPU running means the user IRQ handler owns the System stack.
  let d = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: d.step_frame()
  d.park_in_intr_wait(shifted = false)
  d.cpu.halted = false
  var rev3_running = d.state_payload()
  rev3_running.delete(HALT_RESUME_POP_OFFSET .. HALT_RESUME_POP_OFFSET)
  check(strip_inflight(rev3_running), "rev-9 in-flight section located and removed (running)")
  check(strip_dma_fifo(rev3_running), "rev-11 DMA FIFO hand-back bytes located and removed (running)")
  check(strip_dma_count(rev3_running), "rev-5 DMA count fields located and removed (running)")
  check(strip_ppu_latches(rev3_running), "rev-6 PPU latch fields located and removed (running)")
  check(strip_rtc_clock(rev3_running), "rev-7 RTC status/clock fields located and removed (running)")
  let e = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: e.step_frame()
  let untouched = e.state_payload()
  var refused = false
  try:
    e.apply_state_payload(rev3_running, 3)
  except StateError:
    refused = true
  check(refused, "rev-3 IntrWait state with the handler running is refused")

  # Refusing must leave the caller able to recover (load_state_bytes's
  # backup/restore).
  e.apply_state_payload(untouched)
  check(e.state_payload() == untouched, "the pre-load state restores cleanly")


proc run_gba_inflight() =
  ## Rev 9's section: what a frame boundary can leave in flight is carried,
  ## a rev-8 state still loads with the old build's handling of it, and the
  ## section's fields are bounded like every other field of a stranger's file.
  echo "GBA rev 9: the in-flight section"
  let a = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: a.step_frame()
  let now = a.scheduler.cycles
  # The soak's case: an interrupt line already up with another check still in
  # flight, which rev 8 loaded as low.
  a.interrupts.reg_ie = cast[InterruptReg](1'u16)
  a.interrupts.reg_if = cast[InterruptReg](1'u16)
  a.interrupts.ime = true
  a.cpu.irq_line = true
  a.cpu.irq_line_at = now - 2
  a.scheduler.schedule(3, etInterrupts)
  # A timer raise in the synchroniser, the span a burst stalled it, the gate
  a.interrupts.pipe_raised = 0x08
  a.interrupts.pipe_new = 0x08
  a.interrupts.pipe_at = now - 1
  a.interrupts.pipe_due = now + 2
  a.interrupts.stall_from = now - 40
  a.interrupts.stall_to = now + 5
  a.interrupts.stall_pushed = true
  a.interrupts.gate_open_at = now + 7
  # A PPU-timed DMA's window open, the capture latch, memory control
  a.bus.sync_bits = a.bus.sync_bits or 2
  a.bus.window_closing = true
  a.bus.dma_request_at = now - 9
  a.bus.dma_has_run = true
  a.bus.dma_open_bus = 0xDEADBEEF'u32
  a.bus.iwram_latch = 0x12345678'u32
  a.dma.video_active = true
  a.mmio.memctrl = 0x0E000020'u32
  a.bus.update_waitcnt(a.mmio.waitcnt)
  a.timer.tmd_prev[1] = 0x1234
  a.timer.tmd_write_cycle[1] = now
  # A sound-FIFO word read in a hand-back cycle, held for DMA1's next refill
  a.dma.fifo_chain[0] = 2
  let p = a.state_payload()

  let b = new_gba_for(GBA_ROMS[0][0])
  b.apply_state_payload(p)
  check(b.state_payload() == p, "a rev-9 payload loads into a new core and re-serializes identically")
  check(b.cpu.irq_line and b.cpu.irq_line_at == now - 2,
        "the interrupt line stays up with a check in flight")
  check(b.interrupts.pipe_raised == 0x08 and b.interrupts.pipe_due == now + 2 and
        b.interrupts.stall_to == now + 5 and b.interrupts.gate_open_at == now + 7,
        "the synchroniser, the stall span and the gate are carried")
  check((b.bus.sync_bits and 2) != 0 and b.bus.window_closing and
        b.bus.dma_open_bus == 0xDEADBEEF'u32 and b.dma.video_active,
        "the DMA window, open-bus word and capture latch are carried")
  check(b.mmio.memctrl == 0x0E000020'u32 and b.bus.wait16_n[2] == 2,
        "memory control is carried and sets the EWRAM waits")
  check(b.bus.fetch_page == a.bus.fetch_page and b.bus.fetch_page != 0xFFFFFFFF'u32,
        "the page the CPU fetches from is carried",
        "a " & $a.bus.fetch_page & ", b " & $b.bus.fetch_page)
  check(b.dma.fifo_chain[0] == 2 and b.dma.fifo_chain[1] == 0,
        "the sound FIFO's held hand-back word is carried (rev 11)")
  var ran = true
  try:
    for _ in 0 ..< 30: b.step_frame()
  except CatchableError, Defect:
    ran = false
  check(ran, "and the loaded core runs")

  # Rev 10: the same payload without the FIFO bytes loads with nothing held.
  var p10 = p
  check(strip_pipe2(p10), "rev-12 synchroniser bytes located and removed")
  check(strip_dma_fifo(p10), "rev-11 DMA FIFO hand-back bytes located and removed")
  let g = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: g.step_frame()
  var loaded10 = true
  try: g.apply_state_payload(p10, 10)
  except CatchableError: loaded10 = false
  check(loaded10, "a rev-10 payload still loads")
  if loaded10:
    check(g.dma.fifo_chain[0] == 0 and g.dma.fifo_chain[1] == 0,
          "rev 10: no sound-FIFO word is held")

  # Rev 8: the same payload without the section loads as that build did.
  var p8 = p
  check(strip_inflight(p8), "rev-9 in-flight section located and removed")
  check(strip_dma_fifo(p8), "rev-11 DMA FIFO hand-back bytes located and removed")
  let c = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: c.step_frame()
  let c_memctrl = c.mmio.memctrl
  var loaded = true
  try: c.apply_state_payload(p8, 8)
  except CatchableError: loaded = false
  check(loaded, "a rev-8 payload still loads")
  if loaded:
    check(not c.cpu.irq_line, "rev 8: the line is taken as low with a check pending, as before")
    check(c.interrupts.pipe_raised == 0 and c.interrupts.stall_to == 0 and
          c.interrupts.gate_open_at == 0 and (c.bus.sync_bits and 7) == 0 and
          not c.dma.video_active and c.bus.fetch_page == 0xFFFFFFFF'u32,
          "rev 8: the rest starts as a new machine has it")
    check(c.mmio.memctrl == c_memctrl,
          "rev 8: memory control keeps the running game's value, as before")

  # Rev 9: the same payload without the PSG section loads as that build did.
  var p9 = p
  check(strip_pipe2(p9), "rev-12 synchroniser bytes located and removed")
  check(strip_psg(p9), "rev-10 PSG section located and removed")
  check(strip_dma_fifo(p9), "rev-11 DMA FIFO hand-back bytes located and removed")
  let e = new_gba_for(GBA_ROMS[0][0])
  for _ in 0 ..< 30: e.step_frame()
  var loaded9 = true
  try: e.apply_state_payload(p9, 9)
  except CatchableError: loaded9 = false
  check(loaded9, "a rev-9 payload still loads")
  if loaded9:
    check(e.apu.power_on_at == GBA_NO_STEP,
          "rev 9: no master-on window (the stamp was never carried)")
    check(e.apu.channel1.kill_at == GBA_NO_STEP and not e.apu.channel1.sweep_armed,
          "rev 9: clear spare bits read as a disarmed shift-0 check")

  # Every field of the section is bounded.
  let at = p.len - 1 - PSG_SEC_LEN - INFLIGHT_SEC_LEN
  proc refuses(q: string): bool =
    let d = new_gba_for(GBA_ROMS[0][0])
    try: d.apply_state_payload(q)
    except StateError: return true
    false
  var wild_page = p
  wild_page[at + 1 + 26] = '\x05'          # fetch_page = 5 (MMIO: never cached)
  for i in 1 .. 3: wild_page[at + 1 + 26 + i] = '\0'
  check(refuses(wild_page), "a fetch page the cache never holds is refused")
  var wild_bits = p
  wild_bits[at + 1 + 26 + 7] = '\x40'      # sync_bits bit 6 (bits 4, 5: FIFO_DMA_WINDOW)
  check(refuses(wild_bits), "an undefined sync bit is refused")
  var wild_stamp = p
  for i in 0 .. 7: wild_stamp[at + 1 + 1 + i] = '\xFF'   # irq_line_at
  check(refuses(wild_stamp), "a cycle stamp far past the clock is refused")

  # The next revision is refused as a newer build's, not as another game's.
  var future = a.state_bytes()
  future[13] = char(uint8(GBA_PAYLOAD_VERSION) + 1)
  check(not a.load_state_bytes(future) and last_state_reject_kind == srkTooNew,
        "a state from the next GBA revision is refused as made by a newer dingbat",
        "kind " & $last_state_reject_kind)

proc run_in_process_boundary() =
  ## The rewind ring, rollback snapshots and clip history are padded to a
  ## fixed length (PAD_RATIONALE in common/scheduler.nim); anything that can
  ## reach a FILE is not. Getting the boundary wrong writes bytes no other
  ## build can read.
  echo ""
  echo "--- in-process vs file payload boundary ---"

  for (romName, isGba) in [(GBA_ROMS[0][0], true), (GB_ROMS[0][0], false)]:
    let tag = (if isGba: "GBA" else: "GB") & ": "
    var inproc, fileImg, reInproc: string
    if isGba:
      let e = new_gba_for(romName)
      for _ in 0 ..< 40: e.step_frame()
      inproc = e.state_payload()
      fileImg = e.state_bytes()
      # in-process round trip
      for _ in 0 ..< 5: e.step_frame()
      e.apply_state_payload(inproc)
      reInproc = e.state_payload()
      # file round trip, through the real file reader
      check(e.load_state_bytes(fileImg), tag & "file image loads")
      check(e.state_bytes() == fileImg, tag & "file image re-serializes identically")
    else:
      let g = new_gb_for(romName)
      for _ in 0 ..< 40: g.step_frame()
      inproc = g.state_payload()
      fileImg = g.state_bytes()
      for _ in 0 ..< 5: g.step_frame()
      g.apply_state_payload(inproc)
      reInproc = g.state_payload()
      check(g.load_state_bytes(fileImg), tag & "file image loads")
      check(g.state_bytes() == fileImg, tag & "file image re-serializes identically")

    check(reInproc == inproc, tag & "in-process payload round-trips byte-exactly")
    # The file image carries a header and is still smaller than the bare
    # in-process payload: that is the padding.
    check(fileImg.len < inproc.len,
          tag & "file image is smaller than the padded in-process payload",
          "file " & $fileImg.len & " vs in-process " & $inproc.len)

  # Padding sits immediately before a section tag, so a writer/reader that
  # disagree about it cannot pass silently.
  block:
    let s0 = new_scheduler()
    var w = Writer()
    s0.save_to(w, pad = true)
    w.write_tag(0x5A'u8)
    var r = Reader(buf: w.buf)
    let s1 = new_scheduler()
    var caught = false
    try:
      s1.load_from(r, pad = false)     # deliberately mismatched
      r.expect_tag(0x5A'u8)
    except CatchableError:
      caught = true
    check(caught, "a pad-flag mismatch is caught at the next section tag")


# 5. GB payload revision 6: the states a frame boundary can be taken in
# besides V-blank, and the machine state that outlives one.
#   - the LCD-on frame: the LCDC write pushes the frame from inside the
#     instruction and restarts the PPU at LY 0 in mode 2 (refused before);
#   - a speed switch whose ~2^17-cycle stall spans a V-blank: step_frame runs
#     on to the end of mode 3, so no boundary is left in it;
#   - STOP mode, carried rather than loaded as a running CPU.
# Each state must load into a NEW core (a slot loaded after a restart) and
# run on bit for bit with the machine that wrote it.

proc gb_test_rom(name: string; cgb: bool; code: openArray[int]): string =
  ## A 32 KB ROM-only cart: RETI at the vectors, `code` at $0150.
  var rom = newString(0x8000)
  for v in [0x40, 0x48, 0x50, 0x58, 0x60]: rom[v] = char(0xD9)
  for i, b in [0x00, 0xC3, 0x50, 0x01]: rom[0x100 + i] = char(b)
  rom[0x143] = char(if cgb: 0x80 else: 0x00)
  for i, b in code: rom[0x150 + i] = char(b and 0xFF)
  var sum = 0
  for a in 0x134 .. 0x14C: sum = sum - int(uint8(rom[a])) - 1
  rom[0x14D] = char(sum and 0xFF)
  result = getTempDir() / ("dingbat_gbrev6_" & name & ".gb")
  writeFile(result, rom)

proc new_gb_at(path: string): GB =
  result = new_gb("", path, headless = true, run_bios = false)
  result.post_init()

proc replays_in_new_core(emu: GB; path: string; frames: int): bool =
  ## Load `emu`'s state image into a new core and run both `frames` frames;
  ## true when every payload agrees. Advances `emu`.
  let twin = new_gb_at(path)
  if not twin.load_state_bytes(emu.state_bytes()): return false
  for _ in 0 ..< frames:
    emu.step_frame()
    twin.step_frame()
    if twin.state_payload() != emu.state_payload(): return false
  true

proc run_gb_rev6() =
  echo "GB rev 6: LCD-on frame, speed-switch stall, STOP mode, revision"
  # LCD off, ~1.6 frames of delay loop, LCD on, ~2.4 frames, repeat.
  let lcdon = gb_test_rom("lcdon", cgb = false, [
    0xF3,                                    # di
    0x3E, 0x00, 0xE0, 0x40,                  # LCDC = $00
    0x01, 0x00, 0x10,                        # ld bc,$1000
    0x0B, 0x78, 0xB1, 0x20, 0xFB,            # dec bc; ld a,b; or c; jr nz
    0x3E, 0x91, 0xE0, 0x40,                  # LCDC = $91
    0x01, 0x00, 0x18,                        # ld bc,$1800
    0x0B, 0x78, 0xB1, 0x20, 0xFB,
    0xC3, 0x51, 0x01])                       # jp $0151
  # KEY1 = 1; STOP, forever: every stall spans most of a frame.
  let spsw = gb_test_rom("spsw", cgb = true, [
    0xF3, 0x3E, 0x01, 0xE0, 0x4D, 0x10, 0x00, 0xC3, 0x51, 0x01])
  # LCD off, both P1 groups selected, STOP (no button held: STOP mode).
  let stop = gb_test_rom("stop", cgb = false, [
    0xF3, 0x3E, 0x00, 0xE0, 0x40, 0xE0, 0x00, 0x10, 0x00, 0x18, 0xFE])
  defer:
    for p in [lcdon, spsw, stop]:
      removeFile(p)
      removeFile(p[0 ..< p.rfind('.')] & ".sav")

  block:
    let emu = new_gb_at(lcdon)
    var seen = 0
    for f in 0 ..< 40:
      emu.step_frame()
      if emu.ppu.lcd_enabled and emu.ppu.ly == 0 and
         (emu.ppu.lcd_status and 3) == 2:
        inc seen
        if seen <= 3:
          check(replays_in_new_core(emu, lcdon, 12),
                "GB LCD-on frame state (LY 0, mode 2) loads and replays",
                "frame " & $f)
    # A build with LCD_ON_FRAME_DOTS = 0 pushes no frame at the LCD-on
    # write, so the LCD-on frame state is only reachable with it set.
    when LCD_ON_FRAME_DOTS != 0:
      check(seen > 0, "the LCD-on test ROM ends frames on the LCD-on write")

  block:
    let emu = new_gb_at(spsw)
    var mode3, mid = 0
    var replay_ok = true
    for f in 0 ..< 40:
      emu.step_frame()
      if emu.ppu.lcd_enabled and (emu.ppu.lcd_status and 3) == 3: inc mode3
      if int(emu.ppu.ly) < 144: inc mid
      if f < 20 and not replays_in_new_core(emu, spsw, 2): replay_ok = false
    check(mid > 0, "speed switches end frames mid-screen (the test reaches the case)")
    check(mode3 == 0, "no frame boundary is left in mode 3",
          $mode3 & " of 40 were")
    check(replay_ok, "every state across speed-switch stalls loads and replays")

  block:
    let emu = new_gb_at(stop)
    for _ in 0 ..< 3: emu.step_frame()
    check(emu.cpu.stopped, "the STOP test ROM is in STOP mode")
    let twin = new_gb_at(stop)
    check(twin.load_state_bytes(emu.state_bytes()) and twin.cpu.stopped,
          "a state taken in STOP mode loads in STOP mode")
    var same = true
    for i in 0 ..< 6:
      if i == 2:
        emu.handle_input(A, true)
        twin.handle_input(A, true)
      emu.step_frame()
      twin.step_frame()
      if twin.state_payload() != emu.state_payload(): same = false
    check(same and not twin.cpu.stopped,
          "the loaded STOP wakes on a button, in step with the original")

  block:
    let emu = new_gb_for(GB_ROMS[1][0])
    emu.gb_set_revision(grDmg0)
    for _ in 0 ..< 5: emu.step_frame()
    let twin = new_gb_for(GB_ROMS[1][0])
    check(twin.load_state_bytes(emu.state_bytes()) and twin.revision == grDmg0 and
          twin.quirks == emu.quirks,
          "the silicon revision (and its quirks) travel with the state")

  # SVBK reads back the stored bits (SVBK_READS_WRITTEN): $F8 at hand-off and
  # after a stored 0, both with bank 1 mapped; the stored 0 travels with the
  # state.
  block:
    for (val, want) in [(-1, 0xF8), (0, 0xF8), (1, 0xF9), (3, 0xFB), (0xFF, 0xFF)]:
      let code = if val < 0: @[0x18, 0xFE]                       # jr -2
                 else: @[0x3E, val, 0xE0, 0x70, 0x18, 0xFE]      # SVBK = val
      let path = gb_test_rom("svbk", cgb = true, code)
      let emu = new_gb_at(path)
      for _ in 0 ..< 2: emu.step_frame()
      let twin = new_gb_at(path)
      let loaded = twin.load_state_bytes(emu.state_bytes())
      let bank = if val <= 0: 1 else: val and 7
      check(int(emu.memory.read_byte(emu, 0xFF70)) == want and
            int(emu.memory.wram_bank) == bank,
            "GB SVBK reads back what was stored", "stored " & $val)
      check(loaded and int(twin.memory.read_byte(twin, 0xFF70)) == want and
            twin.memory.wram_bank == emu.memory.wram_bank,
            "GB SVBK readback travels with the state", "stored " & $val)
      removeFile(path)
      removeFile(path[0 ..< path.rfind('.')] & ".sav")

  # Line-relative state must not outlive its line. Both were found live at
  # frame boundaries by the state soak, long past the line that set them.
  let idle = gb_test_rom("idle", cgb = true, [0x18, 0xFE])        # jr -2
  # Copy an OAM-DMA routine to HRAM, then run it every frame as LY hits 50
  # (early in that line's mode 2).
  var dmacode = @[0xF3]
  for i, b in [0xE0, 0x46, 0x3E, 0x28, 0x3D, 0x20, 0xFD, 0xC9]:
    dmacode.add([0x3E, b, 0xE0, 0x80 + i])
  let loop_at = 0x150 + dmacode.len
  dmacode.add([0xF0, 0x44, 0xFE, 50, 0x20, 0xFA,     # wait LY == 50
               0x3E, 0xC0, 0xCD, 0x80, 0xFF,         # OAM DMA from $C000
               0xF0, 0x44, 0xFE, 50, 0x28, 0xFA,     # wait LY != 50
               0xC3, loop_at and 0xFF, loop_at shr 8])
  let oamdma = gb_test_rom("oamdma", cgb = false, dmacode)
  defer:
    for p in [idle, oamdma]:
      removeFile(p)
      removeFile(p[0 ..< p.rfind('.')] & ".sav")
  block:
    let emu = new_gb_at(idle)
    for _ in 0 ..< 3: emu.step_frame()
    template tick_until(cond: untyped) =
      var guard = 0
      while not (cond) and guard < 200_000:
        emu.cpu.tick(emu)
        inc guard
    # A STAT write on a CGB arms a drop CGB_STAT_ENABLE_LATENCY dots out, to
    # land at the next source change past that dot.
    tick_until(emu.ppu.ly == 9 and (emu.ppu.lcd_status and 3) == 2 and
               emu.ppu.cycle_counter >= 60)
    write_byte(emu.memory, emu, 0xFF41, 0x00)
    mem_flush_deferred(emu.memory, emu)
    let armed = emu.ppu.stat_drop_pending
    tick_until(emu.ppu.ly == 11)
    check(armed and not emu.ppu.stat_drop_pending,
          "a STAT write's pending line drop is settled within its line",
          "armed " & $armed & ", still pending at LY 11 dot " &
          $emu.ppu.cycle_counter & " (drop dot " & $emu.ppu.stat_drop_dot & ")")
  block:
    let emu = new_gb_at(oamdma)
    var stale = 0
    for _ in 0 ..< 20:
      emu.step_frame()
      if emu.fifo_ppu.scan_line != -1: inc stale
    check(stale == 0,
          "an OAM scan an OAM DMA interrupted does not claim the same LY a " &
          "frame later", $stale & " of 20 boundaries still held its line")

  # Channel 4's last restart edge (rev 11) travels while a retrigger can
  # still read it.
  block:
    let emu = new_gb_for(GB_ROMS[0][0])
    for _ in 0 ..< 5: emu.step_frame()
    let edge = emu.scheduler.cycles + gb_apu_tick(emu)
    emu.apu.channel4.restart_edge = edge
    let twin = new_gb_for(GB_ROMS[0][0])
    check(twin.load_state_bytes(emu.state_bytes()) and
          twin.apu.channel4.restart_edge == edge,
          "GB channel 4's restart edge travels with the state")

  # Channel 1's last sweep arrival (rev 12) travels the same way.
  block:
    let emu = new_gb_for(GB_ROMS[0][0])
    for _ in 0 ..< 5: emu.step_frame()
    let at = emu.scheduler.cycles
    emu.apu.channel1.sweep_arrived_at = at
    let twin = new_gb_for(GB_ROMS[0][0])
    check(twin.load_state_bytes(emu.state_bytes()) and
          twin.apu.channel1.sweep_arrived_at == at,
          "GB channel 1's last sweep arrival travels with the state")

  # Refusals: what stays impossible, and a newer payload revision.
  block:
    let emu = new_gb_for(GB_ROMS[1][0])
    for _ in 0 ..< 30: emu.step_frame()
    let before = emu.state_payload()
    let good = emu.state_bytes()
    proc shaped(mode: uint8; cc: int32): string =
      let e = new_gb_for(GB_ROMS[1][0])
      discard e.load_state_bytes(good)
      e.ppu.lcd_status = (e.ppu.lcd_status and not 3'u8) or mode
      e.ppu.ly = 10
      e.ppu.cycle_counter = cc
      e.state_bytes()
    check(not emu.load_state_bytes(shaped(3, 100)) and
          last_state_reject_kind == srkCorrupt and
          "mode 3" in last_state_error,
          "a mode-3 state is refused (its renderer scratch is not in the format)")
    check(not emu.load_state_bytes(shaped(2, 81)) and
          "past the end of mode 2" in last_state_error,
          "a mode-2 state past mode 2's stop dot is refused")
    check(emu.load_state_bytes(shaped(2, 40)),
          "a mode-2 state before its stop dot loads")
    discard emu.load_state_bytes(good)
    var newer = good
    newer[13] = char(uint8(GB_PAYLOAD_VERSION) + 1)
    check(not emu.load_state_bytes(newer) and last_state_reject_kind == srkTooNew,
          "a GB state from a newer payload revision is refused as too new " &
          "(the frontends say to update), not as another game's")
    check(emu.state_payload() == before, "emulator untouched after those refusals")

# 6. The GBA rev 12 -> 13 migration: a state an older build saved with a
# stub-BIOS call in progress (savestate.nim migrate_old_bios_call). The
# states are that build's own, of tests/roms/oldstate.s: asleep in
# VBlankIntrWait and in Halt, three instructions into the interrupt entry
# that woke each, and part-way through an LZ77UnCompWram. The first four
# must run on exactly as the build that wrote them did: each .frames file is
# its 600 frames after the load, one line a frame (index, pixel 0 - the
# backdrop, which counts the ROM's loop passes - and an FNV-1a 64 of the
# frame buffer, low byte of each pixel first). The last is refused by name.
const OLD_BIOS_CALLS = [
  ("intrwait-asleep",  "oldstate-0.gba", true),
  ("intrwait-handler", "oldstate-0.gba", true),
  ("halt-asleep",      "oldstate-1.gba", true),
  ("halt-handler",     "oldstate-1.gba", true),
  ("lz77-mid",         "oldstate-2.gba", false)]

proc frame_line(emu: GBA; index: int): string =
  var h = 0xCBF29CE484222325'u64
  for px in emu.ppu.framebuffer:
    h = (h xor uint64(px and 0xFF)) * 0x100000001B3'u64
    h = (h xor uint64(px shr 8)) * 0x100000001B3'u64
  $index & " " & toHex(emu.ppu.framebuffer[0], 4) & " " & toHex(h, 16)

proc run_old_bios_calls() =
  echo "old stub BIOS: a call an older build left in progress"
  for (name, rom, resumes) in OLD_BIOS_CALLS:
    let base = ROM_DIR / "oldstate-" & name
    let emu = new_gba_for(rom)
    let before = emu.state_payload()
    let ok = emu.load_state_bytes(readFile(base & ".state"))
    if not resumes:
      check(not ok and last_state_reject_kind == srkIncompatible and
            "saved inside a BIOS call by an older build" in last_state_error,
            name & " is refused by name", last_state_error)
      check(emu.state_payload() == before, name & ": emulator untouched")
      continue
    check(ok, name & " loads", last_state_error)
    if not ok: continue
    let want = readFile(base & ".frames").splitLines()
    var first_bad = ""
    for i in 0 ..< 600:
      emu.step_frame()
      let got = emu.frame_line(i)
      if got != want[i]:
        first_bad = "frame " & $i & ": " & got & ", the old build " & want[i]
        break
    check(first_bad.len == 0, name & " runs on as the old build did (600 frames)",
          first_bad)

when isMainModule:
  # Run from the repo root: the ROM and corpus paths are relative to it.
  if paramCount() >= 1 and paramStr(1) == "--write-corpus":
    write_corpus(if paramCount() >= 2: paramStr(2) else: "",
                 if paramCount() >= 3: paramStr(3) else: "")
    quit(0)
  run_roundtrip()
  run_rom_identity()
  run_whole_rom()
  run_cart_shapes()
  run_rejections()
  run_hostile_fields()
  run_packed()
  run_intr_wait_migration()
  run_gba_inflight()
  run_corpus()
  run_in_process_boundary()
  run_gb_rev6()
  run_old_bios_calls()
  echo ""
  if failures > 0:
    echo failures, " save-state compatibility check(s) FAILED"
    quit(1)
  echo "all save-state compatibility checks passed"
