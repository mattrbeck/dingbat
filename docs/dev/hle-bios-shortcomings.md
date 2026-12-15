# HLE BIOS: known gaps

The built-in GBA BIOS is three files in `rust/crates/dingbat-core/src/gba/`:
`hle_bios.s`, the stub image's code, which the emulated CPU runs,
`hle_bios.rs`, the SWIs answered by the host, and `hle_sound.rs`, the sound
driver. The HLE BIOS
passes the same mGBA suite rows as the official BIOS except where noted in
`tests/results_mgba_suite.md`. What it does not model:

* **The routines in `hle_bios.s`**: the SWI dispatcher, the interrupt and
  exception entries, RegisterRamReset, Halt, IntrWait, VBlankIntrWait, Div,
  DivArm, Sqrt, ArcTan, ArcTan2, CpuSet, CpuFastSet, GetBiosChecksum,
  BgAffineSet, ObjAffineSet, BitUnPack, LZ77UnCompWram/Vram, HuffUnComp,
  RLUnCompWram/Vram, the Diff filters, SoundBias and MidiKey2Freq. Each
  gives the results GBATEK lists, makes its bus accesses in the console's
  order and takes the console's call time. Being code, a call is
  interrupted, yields to DMA, stops at a frame's end and is held by a save
  state like any other. Not modelled:
  - the cycle each access falls on inside a call. The call's total and the
    order are the console's; the cycles in between are this code's, except
    those the comments in `hle_bios.s` give (the dispatcher, Halt, IntrWait).
    A timer read, a DMA or an interrupt that races the middle of a call can
    land an access early or late. `tools/playtest/hlecmp.py` (every frame
    hash of every playtest script, HLE against the official BIOS): 201 of
    234 games identical on 2026-12-02;
  - the registers an interrupt handler finds mid-call, other than in
    IntrWait, VBlankIntrWait and Halt, whose values and return addresses
    the comments list. Elsewhere r0-r12 and the interrupted address are
    this code's. The values a call returns are the console's where the
    comments name them;
  - BIOS open bus: a read of BIOS memory from outside it returns the last
    word the BIOS fetched, and those words are the stub's own except at the
    points the comments name. GetBiosChecksum returns the console's sum, but a handler that
    interrupts it finds a partial sum of the stub;
  - a MidiKey2Freq key negative as a signed word counts as a key above
    178; the console returns something else;
  - the routines' addresses are part of the save-state format: a state
    holds the program counter and return addresses inside the image, so a
    routine that moves needs a migration (`docs/dev/savestate_compat.md`,
    "Stub-BIOS calls in progress"). A state of revision 12 or older saved
    inside a stub call is refused, except in IntrWait and Halt.
* **With Nintendo's BIOS mapped** (`--hle-after-bios`, or the HLE with a
  BIOS file given) the image runs every routine above and the sound driver
  itself. SoftReset, Stop, MultiBoot and SoundGetJumpList stay the HLE's.
* **SoftReset** is host code (`hle_bios.rs`): its effects happen at once and its time is charged
  in one piece, so no interrupt or DMA falls inside it.
* **Stop** is host code: it parks on the caller's own instruction and runs no
  BIOS code. Sound, video and timers keep running under it; the console
  stops them. Its time after the wake is assumed to be Halt's.
* **MultiBoot (0x25)** returns failure. **HardReset (0x26)**, CustomHalt (0x27)
  and numbers above 0x2A are not implemented: logged, and the call returns.
* **The reset vector (a jump to 0) re-runs an HLE boot** that waits out the
  real duration (270 vblanks plus the tail to scanline 126, measured against
  real-BIOS execution) with the display force-blanked and hands over the
  measured post-boot state — but VRAM/palette keep the pre-jump contents
  (no logo) and the jingle is silent. A jump landing exactly on a vblank
  start counts that vblank.
* **The BIOS-resident MP2K sound driver** (`hle_sound.rs`) is modelled
  from the real BIOS's observed behaviour (probe ROMs and harness in
  `tools/biosdrv`, `rust/crates/dingbat-tests/src/bin/biosdrv_probe.rs`): SoundDriverInit, Mode, VSync,
  VSyncOff, VSyncOn, ChannelClear, SoundDriverMain's PCM mixer and every
  SoundGetJumpList function (the score commands, TrackStop with
  its CgbOscOff calls, FadeOutBody, TrkVolPitSet, SampleFreqSet,
  RealClearChain). Results, register and SoundArea stores are exact in the
  probes; the setup routines, SampleFreqSet and the jump-list functions are
  cycle-exact in them too (the jump list for structures and scores in
  IWRAM, EWRAM and the cartridge), each sound/timer/DMA register write
  lands on the real routine's cycle from every caller region, and what the
  routines leave on the stack below sp matches. A sound DMA that drains the
  slot SoundDriverMain is mixing (the first passes after a start) reads the
  bytes the real routine had written by then. On the real-game set (1800 frames each, HLE vs the real BIOS
  image) the FIFO A/B byte streams are identical for Namco Museum 50th
  (U, E), Lizzie McGuire On The Go and (E), Mail de Cute, Pocket Professor,
  Rampage Puzzle Attack, X-Men Reign of Apocalypse, Phantasy Star Collection
  (U, E), Cyberdrive Zoids, Saibara Rieko no Dendou Mahjong and Atari
  Anniversary Advance. Not modelled:
  - the mixer's time is charged by a per-path model, within 1-3 cycles of
    the real routine on most passes (a pass that starts many resampled
    channels at once was 12 short, a one-shot ending in the pass that
    started it in an EWRAM SoundArea 3 long); its CGB side is the game's
    +0x28 callback, as on the real BIOS;
  - SoundDriverMain's mixing locals below sp-48, and the three words under
    Init's and VSyncOff's real pushes (sp-36..-44 keep the HLE frame);
    other registers than the ones the probes pin (r1 after the mix is 0);
  - the timing of each mixing write is the cost model's (within ~20 cycles
    of the real stores), so a DMA read racing the pass can differ at the
    byte the model misplaces;
  - Init's first two writes (the DMA stops) land up to ~20 cycles late when
    the caller's region makes the HLE's return refill longer than the real
    dispatch's lead;
  - the MusicPlayer SWIs 0x20-0x24 and the BIOS's own sequencer entry
    (SoundInfo +0x38, 0x2425) are stubs: no title in the library census
    calls them;
  - an ARM callback at exactly 0x03000000 is entered 10 cycles later than
    by the real call; Cyberdrive Zoids' voice command with its tone table
    in the cartridge returns a cycle early.
  Left in that set: 15 of Cyberdrive Zoids' frames from 968 (it reads stale
  stack words; what still differs there is SoundDriverMain's mixing
  locals), Gameboy Player
  Controller's stream from byte 11282 (its multiboot LZ77UnCompWram, EWRAM
  to EWRAM, ran ~243k cycles short of the real one before the routine ran
  as stub-BIOS code, which moved the sound start; not re-measured since), the FFCC loader's frame 3 and last silent FIFO burst (its first
  SoundDriverMain pass, on a SoundArea it set up itself, runs ~20 cycles
  long; not pinned down), Phantasy Star Collection's one lag frame, Lizzie
  McGuire (E)'s frames from 372 and X-Men's from 1680 (streams identical).
  These figures predate `hle_bios.s` and have not been measured again.
