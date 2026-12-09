## Bindings to the Rust port (rust/crates/dingbat-ffi), linked as a static
## library. Importing this module adds the library to the link line.
##
## The library path follows the target: native, emscripten or an iOS slice.
## -d:rustLib=<path> overrides it (ios/build-core.sh passes the slice's).

import std/os

const rustLib {.strdefine.} = ""
const rustRoot = currentSourcePath().parentDir.parentDir.parentDir.parentDir / "rust"
const rustProfile = when defined(rustDebug): "debug" else: "release"

when rustLib.len > 0:
  {.passL: rustLib.}
elif defined(emscripten):
  {.passL: rustRoot / "target/wasm32-unknown-emscripten" / rustProfile / "libdingbat_rs.a".}
else:
  {.passL: rustRoot / "target" / rustProfile / "libdingbat_rs.a".}

type
  DbrBuf = distinct pointer

proc dbr_buf_ptr(b: DbrBuf): ptr UncheckedArray[byte] {.importc, cdecl.}
proc dbr_buf_len(b: DbrBuf): csize_t {.importc, cdecl.}
proc dbr_buf_free(b: DbrBuf) {.importc, cdecl.}

proc take(b: DbrBuf): string =
  ## Copies a Rust-owned buffer into a Nim string and frees it.
  let n = int(dbr_buf_len(b))
  result = newString(n)
  if n > 0: copyMem(addr result[0], dbr_buf_ptr(b), n)
  dbr_buf_free(b)

template bytes(s: string): ptr byte =
  (if s.len > 0: cast[ptr byte](unsafeAddr s[0]) else: nil)

proc dbr_lz4_compress(src: ptr byte; len: csize_t): DbrBuf {.importc, cdecl.}
proc dbr_lz4_decompress(src: ptr byte; len, hint: csize_t; err: ptr int32): DbrBuf {.importc, cdecl.}

proc rsLz4Compress*(src: string): string =
  take(dbr_lz4_compress(bytes(src), csize_t(src.len)))

proc rsLz4Decompress*(src: string; hint = 0): string =
  var err: int32
  let b = dbr_lz4_decompress(bytes(src), csize_t(src.len), csize_t(max(hint, 0)), addr err)
  if pointer(b) == nil:
    const msgs = ["lz4: literal run past end of block",
                  "lz4: truncated match offset",
                  "lz4: match offset outside output"]
    raise newException(ValueError, msgs[err - 1])
  take(b)

# ---- GB core: the whole-core seam ----

type RsGb* = distinct pointer

proc dbr_gb_new(rom: ptr byte; len: csize_t; model: uint32): RsGb {.importc, cdecl.}
proc dbr_gb_free(h: RsGb) {.importc, cdecl.}
proc dbr_gb_step_frame(h: RsGb) {.importc, cdecl.}
proc dbr_gb_input(h: RsGb; input, pressed: uint32) {.importc, cdecl.}
proc dbr_gb_fb(h: RsGb): ptr UncheckedArray[uint16] {.importc, cdecl.}
proc dbr_gb_state_payload(h: RsGb): DbrBuf {.importc, cdecl.}
proc dbr_gb_apply_state_payload(h: RsGb; data: ptr byte; len: csize_t): uint32 {.importc, cdecl.}
proc dbr_gb_freeze_rtc(unix_secs: int64) {.importc, cdecl.}
proc dbr_audio_take_f32(): DbrBuf {.importc, cdecl.}

proc rsGbFreezeRtc*(unix_secs: int64) = dbr_gb_freeze_rtc(unix_secs)

proc rsNewGb*(rom: string; force_dmg = false; force_cgb = false): RsGb =
  ## nil if the image is too short to be a ROM.
  dbr_gb_new(bytes(rom), csize_t(rom.len), (if force_cgb: 2'u32 elif force_dmg: 1'u32 else: 0'u32))

proc isNil*(h: RsGb): bool {.borrow.}
proc free*(h: RsGb) = dbr_gb_free(h)
proc step_frame*(h: RsGb) = dbr_gb_step_frame(h)
proc handle_input*(h: RsGb; input: int; pressed: bool) = dbr_gb_input(h, uint32(input), uint32(pressed))
proc framebuffer*(h: RsGb): ptr UncheckedArray[uint16] = dbr_gb_fb(h)
proc state_payload*(h: RsGb): string = take(dbr_gb_state_payload(h))
proc apply_state_payload*(h: RsGb; payload: string): bool =
  dbr_gb_apply_state_payload(h, bytes(payload), csize_t(payload.len)) != 0

proc rsAudioTake*(): string =
  ## Interleaved stereo float32 samples queued since the last call.
  take(dbr_audio_take_f32())

# GBA and DS: the same shape as the GB handle.

type
  RsGba* = distinct pointer
  RsNds* = distinct pointer

proc dbr_gba_new(rom: ptr byte; len: csize_t): RsGba {.importc, cdecl.}
proc dbr_gba_free(h: RsGba) {.importc, cdecl.}
proc dbr_gba_step_frame(h: RsGba) {.importc, cdecl.}
proc dbr_gba_input(h: RsGba; input, pressed: uint32) {.importc, cdecl.}
proc dbr_gba_fb(h: RsGba): ptr UncheckedArray[uint16] {.importc, cdecl.}
proc dbr_gba_state_payload(h: RsGba): DbrBuf {.importc, cdecl.}
proc dbr_gba_apply_state_payload(h: RsGba; data: ptr byte; len: csize_t): uint32 {.importc, cdecl.}
proc dbr_gba_freeze_rtc(h: RsGba; unix_secs: int64) {.importc, cdecl.}

proc dbr_gba_set_audio_owner(h: RsGba; on: uint32) {.importc, cdecl.}
proc set_audio_owner*(h: RsGba; on: bool) = dbr_gba_set_audio_owner(h, uint32(on))

proc rsNewGba*(rom: string): RsGba = dbr_gba_new(bytes(rom), csize_t(rom.len))
proc isNil*(h: RsGba): bool {.borrow.}
proc free*(h: RsGba) = dbr_gba_free(h)
proc step_frame*(h: RsGba) = dbr_gba_step_frame(h)
proc handle_input*(h: RsGba; input: int; pressed: bool) = dbr_gba_input(h, uint32(input), uint32(pressed))
proc framebuffer*(h: RsGba): ptr UncheckedArray[uint16] = dbr_gba_fb(h)
proc state_payload*(h: RsGba): string = take(dbr_gba_state_payload(h))
proc apply_state_payload*(h: RsGba; payload: string): bool =
  dbr_gba_apply_state_payload(h, bytes(payload), csize_t(payload.len)) != 0
proc freeze_rtc*(h: RsGba; unix_secs: int64) = dbr_gba_freeze_rtc(h, unix_secs)

proc dbr_nds_new(rom: ptr byte; len: csize_t): RsNds {.importc, cdecl.}
proc dbr_nds_free(h: RsNds) {.importc, cdecl.}
proc dbr_nds_run_frame(h: RsNds) {.importc, cdecl.}
proc dbr_nds_button(h: RsNds; button, pressed: uint32) {.importc, cdecl.}
proc dbr_nds_touch(h: RsNds; x, y: int32; down: uint32) {.importc, cdecl.}
proc dbr_nds_screen(h: RsNds; bottom: uint32): ptr UncheckedArray[uint16] {.importc, cdecl.}
proc dbr_nds_state_payload(h: RsNds): DbrBuf {.importc, cdecl.}
proc dbr_nds_load_state_payload(h: RsNds; data: ptr byte; len: csize_t): uint32 {.importc, cdecl.}
proc dbr_nds_fixed_clock(h: RsNds; calendar_seconds: int64) {.importc, cdecl.}
proc dbr_nds_audio_take(h: RsNds): DbrBuf {.importc, cdecl.}

proc rsNewNds*(rom: string): RsNds = dbr_nds_new(bytes(rom), csize_t(rom.len))
proc isNil*(h: RsNds): bool {.borrow.}
proc free*(h: RsNds) = dbr_nds_free(h)
proc run_frame*(h: RsNds) = dbr_nds_run_frame(h)
proc set_button*(h: RsNds; button: int; pressed: bool) = dbr_nds_button(h, uint32(button), uint32(pressed))
proc set_touch*(h: RsNds; x, y: int; down: bool) = dbr_nds_touch(h, int32(x), int32(y), uint32(down))
proc screen*(h: RsNds; bottom: bool): ptr UncheckedArray[uint16] = dbr_nds_screen(h, uint32(bottom))
proc state_payload*(h: RsNds): string = take(dbr_nds_state_payload(h))
proc load_state_payload*(h: RsNds; payload: string): bool =
  dbr_nds_load_state_payload(h, bytes(payload), csize_t(payload.len)) != 0
proc set_fixed_clock*(h: RsNds; calendar_seconds: int64) = dbr_nds_fixed_clock(h, calendar_seconds)
proc audio_take*(h: RsNds): string = take(dbr_nds_audio_take(h))
