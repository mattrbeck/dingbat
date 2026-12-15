# gbppu — measurement kit for the GB mode-3 pipeline

Instruments for the mid-scanline-timing suites, so one family can be scored in seconds
and a pass/fail row becomes a dot count. None is a correctness oracle on its own.

Assumes `./dingbat_test` in the repo root, built by
`rust/tools/variant.sh -o dingbat_test [KNOB=V ...] dingbat_test`, and a populated
`$DINGBAT_ROM_CACHE` (default `/tmp/dingbat-test-roms`). The sweep scripts build their own
knob variants the same way. The core's knobs are in `rust/crates/dingbat-core/src/gb/`
(most in `knobs.rs`).

`DINGBAT_GAM_DUMP=<dir>` (environment, no rebuild) writes every scored gambatte frame as a
PPM in the comparison's colour space.

## Scoring gambatte

    tools/gbppu/gamscore.sh sprites              # one or more subdirectories; rows in /tmp/gamout.txt
    tools/gbppu/gamall.sh /tmp/g_before           # whole suite, sharded, ~6 s
    diff <(cut -f1,2 /tmp/g_before.txt) <(cut -f1,2 /tmp/g_after.txt)

`gamlist.py` builds the `--list=` TSV the batched `--mode=gambatte` harness takes,
mirroring `build_gambatte_rows` in `rust/crates/dingbat-tests/src/bin/dingbat_test_runner/suites.rs`. Neither touches
`tests/results*.md`. Score one family to see whether a change worked; score the whole
suite to see what else it moved.

    python3 tools/gbppu/famflip.py /tmp/g_base.txt 'window/late_disable*'

One line per family per device: the expected sequence over the `_1/_2/_3…` steps, what
this build produced, and where they differ. A step is one CPU M-cycle, so the difference
is the error in M-cycles, DMG and CGB side by side; a family whose devices flip on
different steps has genuinely per-model behaviour.

    tools/gbppu/sssweep.sh <outprefix> "<KNOB=V ...>" [subdir ...] # one build per knob set
    tools/gbppu/cgbsweep.sh scy2 /tmp/g_base.txt CGB_SCY_LATENCY=2
    tools/gbppu/cgbsweep.sh zero <baseline>                        # control: must reproduce the baseline

`sssweep.sh` writes a row file in `gamall.sh`'s shape (~12 s for the four speed-switch
subdirectories, ~25 s for all 5005 rows), keyed off `<outprefix>` so two sessions can
sweep at once. `cgbsweep.sh` forces every `CGB_*_LATENCY` constant (see `CGB_WX_LATENCY`
in `gb/knobs.rs`) to 0 first, so the flags on the line are the whole setting, and prints
only the subdirectories that moved. Score mealybug's CGB rows in the same loop; the two
instruments disagree about SCY and only both say why:

    MBROOT=$DINGBAT_ROM_CACHE/game-boy-test-roms/mealybug-tearoom-tests/ppu \
      python3 tools/gbppu/mbscore.py ./dingbat_test cgb

## Mealybug as a dot ruler

    python3 tools/gbppu/mbscore.py [./dingbat_test] [dmg|cgb]   # per-row %, the runner's comparison
    python3 tools/gbppu/mbshift.py m3_scy_change               # per-line best horizontal shift

A mid-mode-3 write lands at a pixel column, so a wrong penalty is a horizontal shift of
that line. `cgb` runs the DMG carts on CGB hardware against the `_cgb_c` references
(DMG-compatibility mode), which brackets the `CGB_*_LATENCY` constants from a second
direction. BGP/OBP are applied at the shifter and carry their own write-phase residual, so
read the LCDC/SCY rows, not the palette ones, when measuring the fetcher.

An `m3_*` ROM's OAM table is `Y = 16 + 8k, X = k`: each 8-line band carries one object
whose X advances down the screen, and the object is the ruler (`m3_scy_change2.asm`:
"Sprites are positioned to cause the write to occur on different T-cycles of the
background tile fetch"). A whole-frame percentage averages eighteen measurements; score
per band, and read the bands whose object has no OBJ wait term first. To make a band
quantitative with no oracle but the ROM: NOP out the mid-mode-3 writes and screenshot
(the tile map at the register's power-on value, a glyph table indexed by tile and row);
predict the frame from the dot each write lands on and the dots of the fetcher's three
VRAM reads, shift the read dots by delta, score against the reference. Resolution is 2
dots (the spacing of the fetcher's reads).

## The OBJ penalty

`objsweep.sh` sweeps the two OBJ-penalty terms against a gambatte subdirectory.
`STAT_READ_LAG` is a strict local maximum at its shipping value for `sprites` (both
neighbours lose rows; `vram_m3` and `oam_access` do not move at any value). What remains in
those families is a sub-M-cycle error in the mode 3 → 0 edge as the CPU reads it
(`docs/dev/gb-failure-triage.md`).

## Halt wake and the mode-0 edge

    python3 tools/gbppu/hbprobe.py <hblank_ly_scx_timing-C.gb> <scx> <N> out.gb

`hblank_ly_scx_timing-{C,GS}` halt with only the mode-0 STAT source armed, wake, burn a
sled and read LY — 32 yes/no questions. `hbprobe.py` keeps the ROM's sync/halt path and
replaces the body with one cell (one SCX, one sled length `N`, always dump), so sweeping
`N` reads the LY-increment boundary directly on both devices. Every arm is
`k = K - floor((SCX + r) / 4)`, so the only free parameter is where in the M-cycle the
wake lands (`M0_HALT_BLIND_DOTS` / `CGB_M0_HALT_BLIND_DOTS` in `gb/ppu.rs`).

`CGB_HALT_PPU_LEAD` (`gb/knobs.rs`) and `SPEED_SWITCH_STALL_CPU` (`gb/memory.rs`) are
the knobs behind the halt and speed-switch phases.

    tools/gbppu/daidswitch.sh [<dingbat_test>]

daid's `speed_switch_timing_{div,ly,stat}` and both `strikethrough` frames as wrong-pixel
counts, ~20 s — the pixel witnesses for any speed-switch or halt-phase change. Uses
`pngdiff.py` (reference PNG vs `--screenshot` PPM, masked to 0xF8 per channel), useful on
its own for any one-row comparison.

## Windows

    tools/gbppu/mtscore.sh win                                    # GBMicrotest win0_a/_b .. win15_b
    tools/gbppu/reactsweep.sh                                      # WIN_REACT_PHASE 0..7

The `win*_a/_b` pairs bracket the end of mode 3 per WX (the mode-3-length half of a
window change; gambatte's families are the register-sampling half). A gambatte window
family is one write moved one M-cycle at a time, so the dot it lands on turns the family
into an equation for the sampling dot (`late_wy_*` solves to `83 + WX + (SCX and 7)`,
`docs/dev/gb-derivations.md` §2). `reactsweep.sh` re-pins`reactsweep.sh` re-pins
`WIN_REACT_PHASE` against the mealybug rows that see the window's re-trigger edge; re-run
it whenever the shifter's window rules or the fetcher's phase move, because the fetcher
parks on `fsPushPixel` and a phase is not portable between two points in the dot.

## AGE as a table of measurements

    ./dingbat_test <rom> --mode=screenshot --timeout=600 --nosave [--dmg|--cgb] [--model=<tok>] --screenshot=/tmp/f.ppm
    python3 tools/gbppu/agetable.py /tmp/f.ppm    # which cells disagree
    python3 tools/gbppu/agecells.py /tmp/f.ppm    # + the values
    python3 tools/gbppu/agediff.py <rom> /tmp/f.ppm  # + what hardware wanted

The mooneye protocol collapses each AGE ROM to one bit, but every AGE ROM draws its
result: a table of bytes with disagreeing cells inverted. A cell is the index of the first
mismatching byte in a run (`compact_results` in `src/_include/utilities.inc`; `$FF` if all
matched), the run being the ROM's `BYTES_PER_LINE` named samples from its `EXPECTED_*`
table, so a failing cell names which timed sample went wrong and its neighbours bracket it
to the M-cycle. `agediff.py` recovers the expected array from the ROM itself. Render with
`--mode=screenshot`, not `--bb-breakpoint` (which stops the ROM before it draws). Sources:
`github.com/c-sp/age-test-roms`.

Overwriting a ROM's expected array with candidate bytes makes it a 1-of-N readout of what
the emulator measured; fix the header checksum at `$014D` and nothing else.

## GBMicrotest questions through a gambatte ROM body

    export SAMEBOY_GAMBATTE=~/code/dingbat/tools/gbfuzz/sameboy_gambatte
    export SAMEBOY_BOOT=<dir with dmg_boot.bin / cgb_boot.bin>
    python3 tools/gbppu/gam_dispatch.py 0 dmg      # INC A until the mode-0 STAT IRQ dispatches, per SCX, N lines after LCD-on
    python3 tools/gbppu/gam_haltwake.py 0 dmg      # the same wake taken halted vs running
    python3 tools/gbppu/gam_sled.py 42 52 0,1,2,3,4,5,6,7 cgb stat,vram   # one register read at an exact M-cycle

gambatte ROMs are NOP padding with a `wait for LY == B` helper at `$7400` and the printer
at `$7000`, so any one is a blank program with a known output path; `gam_patchrun.py`
overwrites the body, re-checksums, and runs it through dingbat and
`tools/gbfuzz/sameboy_gambatte`. That lets a second emulator answer any GBMicrotest
question (which otherwise reports only in `$FF80`). The harnesses reproduce GBMicrotest's
own hardware staircases (`int_hblank_nops_scx0..7`, `hblank_int_scx0..7`). The steady-state
and LCD-on-line measurements both re-anchor on the ROM's own `LDH ($40),A`, so the
second emulator's boot-ROM phase offset cancels. What they currently say about the
mode-0 edge is recorded in `docs/dev/gb-failure-triage.md` (A5).

## wilbertpol `acceptance/gpu` ROMs as measurements

    python3 tools/gbppu/wilbergpu.py <rom> [--patch out.gb]
    python3 tools/gbppu/statwif.py <rom> [--patch out.gb]
    python3 tools/gbppu/lycwsled.py <rom> [sled delta out.gb] [--probe $FFxx]

`wilbergpu.py` decodes the `ly_lyc*` shape (samples spilled to `$C000..$C007` as
F A C B E D L H, expected bytes at `$C009..$C010`) and `--patch` replaces the tail with a
serial dump of the raw measurements for `--mode serial`. `statwif.py` decodes
`stat_write_if`'s 85/105-entry table and `--patch` makes every subtest report `.`/`X`
instead of stopping at the first failure. `lycwsled.py` slides the `ly_lyc*_write` store
through its NOP field so the answer reads as a staircase; `--probe` swaps the store for a
bare register read to locate the edge rather than race it. `tools/gbfuzz/sameboy_wram`
dumps the same WRAM range from a second emulator for any model (`dmg mgb sgb sgb2 cgb0
cgba cgbb cgbc cgbd cgbe agb`); sweep the oracle over revisions, since sweeping dingbat's
can only find a mismatch it already models.

## Other

    python3 tools/gbppu/sm83dis.py <rom> [start_hex] [len_hex]   # enough SM83 to read a test ROM's body
    tools/gbppu/counters.sh /tmp/gb_ab <rom.gb>                   # retired instructions over a tools/gbgate pair
    tools/gbppu/blargg_canary.sh [<dingbat_test>] [<sameboy_runner>] [<bootdir>]

`sm83dis.py` disassembles enough of a test ROM's body to read its preamble (`lcd_offset`'s
`offsetN`: `offset1` = 2 speed switches, `offset2` = 4, `offset3` = 2 plus a NOP).
`counters.sh` wraps `DINGBAT_BENCH_COUNTERS=1`
around both slots of a `tools/gbgate` build; `docs/dev/gb_oam_dma_cost.md` is the authority
(fps cannot resolve this path; `cycles=` must match between arms; check the build's exit
code, since a failed build leaves the previous binary in place). One extra branch in
`tick_shifter` is +1.7%. `blargg_canary.sh` compares all eleven `blargg/cpu_instrs` frames
at frame 1200 against `tools/gbfuzz/sameboy_runner`, real CGB boot ROM both sides — the
gate after a GB timing change (`tests/README.md`).
