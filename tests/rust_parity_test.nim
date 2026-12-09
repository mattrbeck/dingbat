## Holds each Rust-ported module to its Nim original: same inputs, same bytes
## out. Build rust/ first (cargo build --release -p dingbat-ffi).

import std/[monotimes, times, strformat]
import dingbat/common/lz4
import dingbat/rs/ffi

var fails = 0
template check(name: string; cond: bool) =
  if not cond:
    inc fails
    echo "FAIL ", name

var seed = 0x2545F491'u32
proc rnd(): uint32 =
  seed = seed xor (seed shl 13); seed = seed xor (seed shr 17); seed = seed xor (seed shl 5)
  seed

proc sample(n, density: int): string =
  ## A rewind-delta-like buffer: zeros with clustered changed bytes.
  result = newString(n)
  var i = 0
  while i < n:
    if int(rnd() mod 100) < density:
      for _ in 0 ..< int(rnd() mod 24) + 1:
        if i < n: result[i] = char(rnd() and 0xFF); inc i
    else:
      i += int(rnd() mod 300) + 1

block lz4:
  var nimT, rsT: Duration
  for round in 0 ..< 200:
    let s = sample(int(rnd() mod 300_000), int(rnd() mod 60))
    let t0 = getMonoTime()
    let a = lz4CompressNim(s)
    let t1 = getMonoTime()
    let b = rsLz4Compress(s)
    let t2 = getMonoTime()
    nimT += t1 - t0; rsT += t2 - t1
    check "lz4 compress bytes " & $round, a == b
    check "lz4 decompress " & $round, rsLz4Decompress(a, s.len) == s
    check "lz4 decompress nohint " & $round, rsLz4Decompress(a) == lz4DecompressNim(a)
  for bad in ["\x10", "\x00\x01", "\x00\x01\x00"]:
    var nimMsg, rsMsg = ""
    try: discard lz4DecompressNim(bad) except ValueError as e: nimMsg = e.msg
    try: discard rsLz4Decompress(bad) except ValueError as e: rsMsg = e.msg
    check "lz4 error text", nimMsg.len > 0 and nimMsg == rsMsg
  echo &"lz4: compress nim {nimT.inMilliseconds} ms, rust {rsT.inMilliseconds} ms"

if fails == 0: echo "rust parity: all passed"
quit(if fails == 0: 0 else: 1)
