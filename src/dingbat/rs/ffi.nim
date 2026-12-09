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
