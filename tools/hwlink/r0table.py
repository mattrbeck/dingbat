"""Record and check payloads that answer in r0, one word per argument.

    python3 r0table.py --record dmaphase     # console -> r0-agb.json (3 runs a cell)
    python3 r0table.py --record eesettle --cart=ASIE   # a cart row, kept per cart
    python3 r0table.py --check [dmaphase]    # the emulators against that file
    python3 r0table.py dmaphase 0x10 0x11    # ad hoc, console and emulators
    python3 r0table.py wakehb --emulators-only   # a row's own arguments
    python3 r0table.py --score [wakehb]      # pre-registered predictions' hit rate
    python3 r0table.py --drift [wakehb]      # the emulators today against theirs

A cell the console answers two ways is recorded with both answers and can
never match one emulator answer; that is the point of keeping it. Where the
spread is a phase the rig does not fix, RACES names a variant payload that
takes the phase as an argument, and `--check` scores the cell by walking the
emulators through every phase (tables.check).
"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import payloadcmp

EMULATORS = tuple(os.environ.get('R0_EMULATORS', 'dingbat,dingbat-bios,mgba').split(','))
TABLE_FILE = os.path.join(HERE, 'r0-agb.json')

# payload -> the arguments worth keeping
TABLE = {
    # controls, then a period and more of each run: multiplies, EWRAM loads,
    # IWRAM loads, NOPs
    'dmaphase': ([0x80, 0x85, 0x90, 0xA0, 0xB0]
                 + list(range(0x00, 0x0A)) + list(range(0x10, 0x1C))
                 + list(range(0x20, 0x26)) + [0x30, 0x31, 0x32]),
    # halted wake with and without IME; then the running-CPU controls:
    # V-count and timer sources, R / interrupted NOP / return into the sled,
    # and a timer stopped as the handler's first act
    'wakeirq': [0x00, 0x10, 0x20, 0x28, 0x60, 0x24, 0x2C, 0x64, 0x22, 0x26],
    'tmrw': [0x00, 0x01, 0x02, 0x10, 0x11, 0x20, 0x21, 0x30],
    # a prescaled timer polled for ~38 frames: reads never jump (prescaler
    # 64, 256, 1024)
    'tmjump': [1, 2, 3],
    'lycwrite': [0],
    # tests/roms/payloads/probe.inc held to the console: dmaphase's controls,
    # a multiply period and three NOP phases, rebuilt from the kit
    'kitdemo': [0x80, 0xB0] + list(range(0x00, 0x07)) + [0x30, 0x31, 0x32],
    # a lone gamepak load from IWRAM two NOPs after one at the halfword
    # before it (ldrh, then ldrb at odd addresses), at k = 0..3 phases,
    # prefetcher off / on, against a load of another address; then (bit 6,
    # slot empty) the halfword read: addr >> 1 for an N access, 0xFFFF for
    # an S one (docs/dev/playtest-bugs.md, "Klonoa 2")
    'romdataseq': ([b | p | c | k for b in (0, 0x80) for p in (0, 0x10) for c in (0, 0x20)
                    for k in range(4)]
                   + [0x40, 0x50, 0x60, 0x70]),
    # alyosha timer_reset's DMA race: k = 0..7 NOPs, DMA1 alone, DMA0 alone
    'tmrdma': list(range(0, 8)) + [0x10, 0x20],
    # the instruction after an immediate DMA's enable, ARM then Thumb
    'dmastart': list(range(0, 10)) + list(range(0x10, 0x1A)),
    # one-unit bursts by n NOPs; not the two cells that read TM1 before the
    # DMA starts it
    'dmadur': [n * 16 + v for n in range(8) for v in range(8)
               if not (n == 0 and v in (1, 2))],
    # a timer interrupt raised k cycles after TM0 starts, across the burst's
    # start one cycle at a time, then across the rest of it
    'dmamulirq': [(v << 16) | (0x10000 - k)
                  for v, ks in ((0, list(range(1, 17)) + list(range(22, 123, 20)) + [106, 110, 114, 118]),
                                (1, list(range(1, 17)) + list(range(22, 123, 20)) + [106, 110, 114, 118]),
                                (2, list(range(2, 123, 20))))
                  for k in ks],
    # a DMA's end-of-transfer interrupt against a running CPU: N = 1..64
    # words, polling from IWRAM / EWRAM, or a NOP sled
    'dmairq': [v << 8 | n for v in (0, 1, 2) for n in (1, 2, 4, 16, 64)],
    # Thumb `cmp pc, r0` at a halfword boundary restoring a T-clear SPSR:
    # the halfword behind it a Thumb `bx`, then a Thumb `movs`
    'thumbpc3c': [0, 1],
    # a DMA's end-of-transfer interrupt when its burst's request lands in an
    # opcode fetch: EWRAM body / IWRAM / no ldrh / ldrh then a nop, N = 1, 4, 16
    'dmairqf': [v << 8 | n for v in (0, 1, 2, 3) for n in (1, 4, 16)],
    # a timer interrupt against a NOP sled: IWRAM (ARM, Thumb) and EWRAM
    # (ARM, Thumb), k = 16..44 cycles to the overflow
    'irqwait': ([k for k in range(16, 25)] + [0x100 | k for k in range(16, 45)] +
                [0x300 | k for k in range(16, 45)] + [0x200 | k for k in range(16, 25)]),
    # Hades-Tests dma-start-delay's two checks as compiled: from IWRAM, then
    # from board WRAM (the request lands in a 6-cycle ARM fetch)
    'hadesdsd': [0, 1, 2, 3],
    # an H-blank DMA landing in a running immediate burst: which gap it takes
    'hpreempt': [0xC0 + k for k in range(8)] + [0x100 + k for k in range(4)],
    # MEMCNT bit 5 clear: board WRAM's region is the chip WRAM (reads, writes,
    # 32K mirror, one-cycle timing); MEMCNT's reset value. The swap (bit 0):
    # what 00-03xxxxxx hold, and whether the BIOS answers a read made by code
    # in the chip WRAM, the board WRAM or VRAM under it, or by code whose
    # newest fetch is the BIOS's
    'memcnt': [13] + list(range(0, 8)) + list(range(8, 13)) + [14, 15, 16, 17],
    # a HALTCNT write from the chip WRAM under the swap: from 01xxxxxx it
    # halts, with r15 at 02000000 (the BIOS) it does not; IWRAM control
    'haltswap': [0, 1, 2, 3],
    # an immediate DMA3 burst, 16 words VRAM -> VRAM, while the mode-3 bitmap
    # is fetched: k = 0..11 cycles after a V-count-9 wake (it pays one more
    # at one phase in four), under forced blank, and as 32 halfwords. About
    # one run in 80 answers 0x1D0 (the forced-blank value: the wake landed
    # off the bitmap) at a random cell -- 0x61, 0x65, 0x67 so far, 8:1 each
    # -- so k = 1 and 5 are left out and the rest were unanimous
    'dmavram': ([0x60, 0x62, 0x63, 0x64] + list(range(0x66, 0x6C)) + [0x160, 0x161]
                + [0x260, 0x261, 0x262, 0x263]),
    # an H-blank DMA whose bursts outlast the line (configuration << 8 | word):
    # bursts, last start and last unit from the first, burst 1's gap; one
    # channel of 0.5 to 3.5 lines, near the V-blank edge, about a line, and
    # with nothing else armed; the V-blank arming's first start; two
    # channels' burst counts; DMA3 behind DMA1 on each H-blank across the
    # drop edge (23-28 and 30, recorded 2026-10-02 once DMA_PENDING_CHAIN
    # started the second channel on the console's cycle). Not 29: the core
    # runs 18 bursts there, the console 20
    # the first sound-FIFO bursts against a TM1 read, k = 20 and 33 cycles to
    # TM0's overflow, n NOPs, and an EWRAM load in flight (variant 1 << 16).
    # Recorded by tests/roms/dbsuite/record.py (sp-agb.json, same code), run
    # in this order: each cell starts TM0 over the count the cell before
    # stopped it at, and the three that follow a cell stopping it at 0xFFFF
    # (k20 n14 and n24, the load at n17) take that enable's own overflow and
    # its refill (timer.nim TIMER_START_OVERFLOW)
    'fifodma': ([20 << 8 | n for n in range(10, 31)]
                + [33 << 8 | n for n in range(20, 44)]
                + [1 << 16 | 20 << 8 | n for n in range(10, 31)]),
    # fifodma's k = 20 staircase after w = 0, 4, 6, 7, 8 words stored to the
    # FIFO: the eighth word leaves it reading empty (payloads/fifomap.s)
    'fifomap': [w << 26 | 20 << 8 | n for w in (0, 4, 6, 7, 8) for n in (17, 40)],
    # a FIFO reset k = 0..8 samples into four words, by SOUNDCNT_H (v = 0)
    # and by the master enable (v = 1): does the word being played survive?
    # (payloads/fiforeset.s; Kingdom Hearts - Chain of Memories)
    'fiforeset': [v << 8 | k for v in (0, 1) for k in range(9)],
    # alyosha fifo_dma/fifo's refills (FIFO A on TM0 at period k, DMA1 from
    # EWRAM, the gamepak slot fixed / incrementing, or IWRAM, n NOPs, a TM1
    # read): the second refill a request after the first burst's last word,
    # lost inside the burst, chained on its hand-back cycle; six FIFO stores
    # with the master off; recorded 2026-10-14 (payloads/fifoslot.s)
    'fifoslot': sorted(set(
        [s << 16 | 32 << 8 | n for s in (0, 1, 2)
         for n in (20, 28, 30, 31, 32, 33, 34, 36, 40, 50,
                   58, 60, 62, 63, 64, 65, 66, 67, 68, 72, 80, 100)]
        + [1 << 18 | 1 << 16 | 32 << 8 | n for n in (20, 31, 32, 40, 50, 64, 80, 100)]
        + [s << 16 | k << 8 | n for s in (0, 1) for k in (26, 28, 29, 30, 31, 33, 34, 35, 36)
           for n in range(k - 2, k + 13)]
        + [s << 16 | k << 8 | n for s, k in ((0, 29), (1, 31)) for n in range(44, 128, 4)]
        + [1 << 19 | k << 8 | n for k in range(8, 15) for n in range(k - 3, k + 31)]
        + [29 << 8 | n for n in range(44, 59)]
        + [1 << 16 | 31 << 8 | n for n in range(48, 61)])),
    'hdmalag': ([c << 8 | w for c in list(range(0, 12)) + [15, 16, 17, 18, 19, 20, 31, 32, 33, 34]
                 for w in (1, 10, 11, 14)]
                + [8 << 8 | 2, 22 << 8 | 1, 22 << 8 | 11]
                + [c << 8 | w for c in (12, 13, 14) for w in (1, 6)]
                + [c << 8 | w for c in (23, 24, 25, 26, 27, 28, 30) for w in (1, 10, 11, 14)]
                + [29 << 8 | w for w in (1, 10, 11, 14)]),
    # renderer contention, one access at k (dot k + 37 of this core's line):
    # (scene, access, first k, count) -- text BGs, 8bpp, fine scroll 7 and
    # 5 at the line's end, mode 2's lock-out, mode 1, the bitmap, palette
    # reads (one a pixel, two under alpha, mode 5's backdrop), the OBJ scan
    # (one sprite, entry 127, affine, OAM after a sprite, the budget's end
    # with and without H-blank free, OAM's last read), forced blank with
    # OBJ on, line 159's tail, a word's halves, a store
    'contmap': [0x800 | a << 16 | (s & 15) << 12 | (s >> 4) << 20 | k
                for s, a, k0, n in ((0x00, 1, 23, 16), (0x07, 1, 21, 11),
                                    (0x16, 1, 957, 7), (0x2C, 1, 965, 7),
                                    (0x01, 1, 963, 9), (0x0D, 1, 23, 12),
                                    (0x05, 1, 0, 8), (0x00, 0, 7, 8),
                                    (0x00, 0, 963, 7), (0x19, 0, 7, 8),
                                    (0x14, 0, 645, 9), (0x1C, 2, 63, 11),
                                    (0x1D, 2, 257, 7), (0x1E, 2, 13, 7),
                                    (0x1C, 3, 65, 9), (0x25, 2, 1229, 11),
                                    (0x26, 2, 957, 9), (0x03, 3, 961, 7),
                                    (0x04, 2, 7, 6), (0x40, 2, 0, 5),
                                    (0x00, 5, 11, 5), (0x00, 6, 13, 6))
                for k in range(k0, k0 + n)],
    # gbaedge CONTEND2's sixteen reads from IWRAM at a ten-cycle period, k
    # cycles into line 40: PRAM / VRAM / OAM, modes 0 and 2, H-blank free,
    # no OBJ layer
    # (Two cells are left out: the console once in nine answered them as if
    # nothing were drawn, the value every row reads with the renderer off.)
    'c2seq': [a << 16 | (s & 15) << 12 | (s >> 4) << 20 | k
              for s, a in ((0, 1), (1, 1), (3, 1), (2, 1), (0, 0), (2, 0), (0, 3))
              for k in range(100, 112)
              if (a << 16 | s << 12 | k) not in (0x10068, 0x12067)],
    # its code-in-VRAM rows: the stub in OBJ VRAM under 128 OBJs, under
    # forced blank with OBJ on, with the OBJ layer off, in BG VRAM under
    # four text BGs; and entered late (8, 0, 1, 2 loads)
    'c2code': ([a << 16 | (s & 15) << 12 | k
                for s, a in ((0, 0), (4, 0), (2, 0), (0, 1)) for k in range(100, 112)]
               + [a << 16 | k for a in (3, 4, 5, 6) for k in (100, 101)]),
    # code fetched from PRAM / VRAM / OAM under forced blank against IWRAM
    # and EWRAM, called from IWRAM and from EWRAM
    'vramexec': ([b | w << 4 for b in (0, 1, 3, 6, 7, 9) for w in (0, 2, 3)]
                 + [0x100 | b | w << 4 for b in (0, 1) for w in (0, 2)]
                 + [0x40, 0x50, 0x41, 0x51]),
    # a timer stopped across its overflow one cycle at a time (reload 0xFFF0),
    # then enabled again by a halfword or a word store, or not at all
    # (alyosha timer/timer_disable test 2, irq/BL_IRQ_2 cases c/d)
    'tmrffff': ([0xF000 | k for k in range(8, 13)] + [0x1F009, 0x1F00A, 0x1F00B]
                + [0x2F009, 0x2F00A]),
    # the interrupt an enable-at-0xFFFF raises, against a sled: when the
    # handler runs (TM1) and what it reads (TM0); 0xFFFE controls
    'tmrffirq': [0x00, 0x01, 0x10, 0x30, 0x31, 0x70],
    # an H-blank DMA from EWRAM into OAM running into the next line: 140 and
    # 64 halfwords with sprites on/off, the row's OAM pattern, into IWRAM,
    # and the no-DMA control (alyosha Interactions/Halt_DMA_IRQ_Read_OAM)
    'hdmaoam': [0x808C, 0x008C, 0x108C, 0x308C, 0x408C, 0x0001, 0x1001, 0x3001,
                0x8001, 0x3040, 0x0040],
    # ch2 counter 1, trigger + length enable 4 cycles after a master-on,
    # against a sled after it and one before it: the extra length clock and
    # Pan Docs' reload order (every cell runs to the 0x20000-poll cap). The
    # counter-2 and no-master-on cells spread with the 512 Hz phase.
    'fsfirst': list(range(16)) + list(range(0x10, 0x100, 0x10)),
    # ch1 at shift 0 and f = 0x400 (0x3FF): which triggers the sweep unit's
    # overflow check kills, and when, over the 16-cycle phase. Not 0x4001:
    # with sound left on from the cell before it answered 1, 3 or 7 over nine
    # runs of a second session (history-dependent), 1 in the first
    's0trig': list(range(16)) + [b | k for b in (0x100, 0x200, 0x400, 0x800, 0x1800,
                                                 0x2000, 0x4000, 0x8000)
                                 for k in range(16) if b | k != 0x4001],
    # s0trig's trigger as the first after a master-on, SPIN[m] x 4 cycles
    # after it: the slow timing is counted from the master-on's 4 MHz edge
    # (the page's step-synced half answers a spread; not a law)
    's0time': [m << 4 | k for m in (0, 2, 4, 6, 8, 10, 12, 13, 14, 15) for k in range(16)],
    # the same trigger 16k..262k cycles after the master-on by a spin, or
    # 12320 cycles after it across a halt (parks on lines 40 and 50): the
    # slow timing holds throughout
    's0long': [b | m << 4 | k for b in (0, 0x100) for m in range(8) for k in range(16)],
    # the same trigger with one sound-control write between the master-on
    # and it (none, SOUNDCNT_X again, SOUNDCNT_H, SOUNDCNT_L), before or
    # after a spin: every cell slow
    's0write': ([w << 8 | k for w in range(4) for k in range(16)]
                + [0x400 | 1 << 4 | w << 8 | k for w in range(4) for k in range(16)]
                + [0x400 | w << 8 | k for w in range(4) for k in range(16)]),
    # two H-blank DMAs on one line, the second reading write-only BG1VOFS:
    # writer first / reader first, the CPU in a NOP sled / halted, lines
    # 40..47 (Phantasy Star Collection). The sled's rows from line 42 race
    # the VCOUNT poll and answer several ways (not in the frozen laws)
    'hdmaobus': [v << 8 | k for v in range(4) for k in range(8)],
    # hdmaobus's halted half taken apart (payloads/hdmaphase.s): the poll
    # loop's phase on line 46 walked by n = 0..6 NOPs after the wake, read on
    # lines 46, 47 and 48, with the writer behind the reader and without;
    # then which lanes an ldrh / ldrb / ldr of VCOUNT leaves for a reader of
    # a word's upper and lower half (line 46); then the reader alone under
    # the halt, keeping its own word
    'hdmaphase': ([w << 8 | n << 4 | k for w in (0, 1) for n in range(7) for k in (6, 7, 8)]
                  + [kind << 12 | src << 9 | n << 4 | 6 for kind in (0, 1, 2)
                     for src in (0, 1) for n in range(7) if kind or src]
                  + [0x101, 0x103, 0x105]),
    # a timer interrupt raised k cycles into a DMA3 burst, an idle sound DMA
    # armed or not, TM0 acknowledged after the burst or not (Boktai 2): the
    # console answers each (not armed, armed) pair alike
    'dmairqarm': [(ack << 17) | (armed << 16) | (0x10000 - k) for ack in (0, 1)
                  for k in (4, 20, 40, 60, 80, 100, 120, 140, 160, 180, 190, 200, 210, 220, 240)
                  for armed in (0, 1)],
    # the cartridge EEPROM's block-programming time (Super Mario Advance 3's
    # first boot, 196 block writes): the block as read, the DMA's length,
    # an unchanged write-back, a changed write. Needs a 64 Kbit EEPROM cart in
    # the slot, the console booted holding SELECT+START (payloads/eesettle.s);
    # without a cart every cell answers DEAD0001. A chip's analog time, not a
    # console law: keep it out of the frozen cyclelaws ROMs.
    'eesettle': [3, 2, 0, 1],
    # the same four cells on a 4 Kbit EEPROM cart (bit 8: 6-bit addresses),
    # e.g. Klonoa - Empire of Dreams, whose 15 block writes on entering
    # Vision 1-1 set the frame the level starts on (payloads/eesettle4k.s).
    # Never with a 64 Kbit cart in the slot.
    'eesettle4k': [0x103, 0x102, 0x100, 0x101],
    # a lone CPU access next to an EEPROM read request: the cart's last two
    # blocks read cleanly, then the second again after a stray strh / strb
    # (immediately, after an idle gap, a ready poll, a ROM read, a read of
    # 0x09FFE000) or between the request and its data (Columns Crown's boot
    # flash probe, docs/dev/playtest-bugs.md §95; payloads/eestray.s). Read
    # only: no cell stores a 0 to the chip. A 64 Kbit cart in the slot,
    # booted holding SELECT+START; without a cart every cell answers DEAD0001
    'eestray': list(range(9)),
    # the same nine cells on a 4 Kbit cart (bit 8: 6-bit addresses), e.g.
    # Columns Crown itself (payloads/eestray4k.s). Never with a 64 Kbit cart
    'eestray4k': [0x100 | n for n in range(9)],
    # the cartridge flash chip's byte-program and sector-erase times (Mario
    # vs. Donkey Kong's level-clear save, Advance Wars' first boot): the ID,
    # the bare poll, a same-value program at SRAM 8 waits / WAITCNT 0 / with
    # the first poll late, then (sector 15 blank only) a real program and an
    # erase of the blank sector. Needs a FLASH cart in the slot, booted
    # holding SELECT+START (payloads/flashprog.s); without a cart every cell
    # answers DEAD0001. A chip's analog time, not a console law: keep it out
    # of the frozen cyclelaws ROMs.
    'flashprog': [0, 4, 1, 0x104, 0x101, 0x201, 0x301, 2, 0x102, 3, 0x103],
    # an S-bit write to r15 in System mode (no SPSR): movs / subs / ldm^,
    # then the same after leaving a Thumb SPSR in IRQ mode
    # (payloads/sysmovs.s; Colin McRae Rally 2.0's ARM library returns)
    'sysmovs': [0, 1, 2, 0x10, 0x11, 0x12],
    # the SRAM region on an EEPROM cart (nothing on /CS2): byte, halfword and
    # word at five addresses, then the word reads after a gamepak load that
    # left 0x5A on A16-A23 (payloads/sramfloat.s; Justice League Chronicles'
    # boot walk). Needs an EEPROM cart in the slot, booted holding
    # SELECT+START; without a cart every cell answers DEAD0001.
    'sramfloat': ([w | a << 4 for a in range(5) for w in range(3)]
                  + [0x100 | 2 | a << 4 for a in range(5)]),
    # the keypad interrupt with nothing held: KEYCNT stores that match
    # (vacuous AND, a rewrite of a matching value, the enable bit), and IF
    # re-read after an acknowledge 0 / 16 / 4096 loop turns later (a level?)
    # (payloads/keyirq.s; Ghost Rider and Catwoman never wake from their
    # second Stop in dingbat). Its Stop cell (arg bit 31) is ad hoc only.
    'keyirq': [0, 16, 4096],
    # keyirq's console row set IF in no immediate sample, only after a delay:
    # the cycles from a KEYCNT store to IF bit 12 (vacuous AND x3, the enable
    # clear, re-set after an acknowledge = a level, OR empty, the byte path),
    # and true pulses of 0..64 delay turns: caught or not (payloads/keyirq2.s)
    'keyirq2': [0, 0x10, 0x20, 1, 2, 3, 4, 5, 0x105, 0x205, 0x405, 0x805, 0x1005, 0x2005, 0x4005],
    # keyirq2's case 0 with the KEYCNT store moved n = 0..15 cycles, against
    # the last KEYCNT write (set A) or with everything (set B, arg | 0x100):
    # a latency that cycles with n is a divided clock (payloads/keyirq3.s)
    'keyirq3': list(range(16)) + [0x100 | n for n in range(16)],
    # a byte stored to SRAM by code running from the gamepak: Hamtaro -
    # Rainbow Rescue's own save loop, n = 1, 2, 16, 64 bytes, prefetcher on
    # (the game's WAITCNT 0x4017) and off, an EWRAM-destination control,
    # then the save read back (payloads/sramloop.s). Needs that cart in the
    # slot, booted holding SELECT+START; without it every cell answers
    # DEAD0001
    'sramloop': [1, 2, 0x10, 0x40, 0x110, 0x140, 0x210, 0x240, 0x310, 0x340, 0x440],

    # The §79 probes (docs/dev/playtest-bugs.md, "The console cells nobody
    # reproduces"), each with its answers predicted before any console run
    # (predicted.py; `--score`). None needs a cartridge.
    #
    # the ÷64 divider's edge on line 103 to the cycle: e = 4..8 cycles before
    # the read (bits 16-23) on line 103 (bits 8-15), then e = 54, 55 on line
    # 100, where dingbat's edge is 16 cycles a line earlier (payloads/timergeo.s)
    'timergeo': [0x46701, 0x56701, 0x66701, 0x76701, 0x86701, 0x366401, 0x376401],
    # a running CPU's H-blank interrupt timed from a controlled cycle: wakeirq's
    # cells with line 100's own H-blank as the source (bit 7), halted / plain /
    # running / running with line 101's H-blank / TM2's stop; then the V-count
    # controls 0x28 and 0x60, wakeirq's cells moved by 4 cycles (payloads/wakehb.s)
    'wakehb': [0x80, 0x90, 0xA0, 0xA8, 0xE0, 0xA2, 0x28, 0x60],
    # an SIO transfer started on the external clock, then SC set with Start
    # still set (Coloris / Dial Hex's link start-up, docs/dev/playtest-bugs.md
    # §101): the internal-clock control, the switch, the switch + the byte
    # store of Start (payloads/sioclk.s; its external-only control, 3, is
    # clocked by the host's next poll and is not recorded)
    'sioclk': [0, 1, 2],
    # what a 16-bit DMA leaves in the two halves of the data bus, one NOP on:
    # the row's offset, IWRAM / EWRAM sources at h2, h1, h3, h2 alone, the
    # destination's lane swapped, DMA0 to the gamepak, and the 32-bit control
    # (+44, DEADBEE3) (payloads/obusdma16.s)
    'obusdma16': list(range(0, 48, 4)),
    # fifoffff's refill stream at timer periods k = 1..4, w = 0 / 3 words
    # stored first, n = 0, 1, 11, 12, 20, 28, 29 NOPs: the ten TM1 samples 3
    # cycles apart (bits 24-27), sample 0 being fifoffff's own read. IWRAM
    # source and k <= 4 only (the payload's SAFETY) (payloads/fifolog.s)
    'fifolog': [i << 24 | k << 16 | w << 8 | n for k in (1, 2, 3, 4) for w in (0, 3)
                for n in (0, 1, 11, 12, 20, 28, 29) for i in range(10)],
    # what ends channel 1's slow shift-0 timing: a 16-phase sled k, spins m =
    # 0, 2, 5, 7 (262144 .. 1572864 cycles from the master-on), with and
    # without ch2's length-16 note (bit 8) and an NR10 = 0 write (bit 9), the
    # §79 suggestion (payloads/s0age.s)
    's0age': [b | m << 4 | k for m in (0, 2, 5, 7) for b in (0, 0x100, 0x200, 0x300)
              for k in range(16)],
    # psgfirst's page entered on a fixed cycle, d = 0..15 NOPs and c = 0, 8,
    # .., 120 steps of 256 cycles across the 512 Hz sequencer: if its console
    # spread is the entry phase, these 256 cells reproduce it (payloads/psgrace.s)
    'psgrace': [c << 8 | d for c in range(0, 128, 8) for d in range(16)],
    # hdmaobus's reader-first sled cells (k = 2..7) woken on a fixed cycle,
    # d = 0..6 NOPs ahead of the arming's poll (bits 12-15): unanimous cells,
    # dingbat's table or its rows rotated (payloads/hdmarace.s; RACES)
    'hdmarace': [d << 12 | 0x100 | k for d in range(7) for k in range(2, 8)],

    # alyosha fifo_dma/fifo_6 on the link rig (2026-11-04): its sequence (DMA1
    # FIFO A from EWRAM, TM0 period P, IRQ at the end, BIOS dispatch, a TM1
    # read as the handler's third instruction) with the CPU in an ARM sled of
    # NV opcodes fetched from the EMPTY slot (payloads/nvcond.s), prefetcher
    # on (bit 14) or off, d IWRAM NOPs before the sled, or an IWRAM sled (bit
    # 28) (payloads/f6slot.s); the same end-of-transfer interrupt for other DMA
    # kinds, FIFO and immediate, from an IWRAM sled (payloads/dmairqv.s); and
    # the interrupt taken from TM3 at Q instead, to split the path: the IRQ
    # entry from the sled alone, and the sled around a burst
    # (payloads/f6q.s). The cells the core reproduces; the rest are the
    # _open rows (OPEN_ROWS). 'nvcond': an ARM NV opcode is a one-cycle no-op.
    'nvcond': [0, 1],
    # dbsuite CONTEND2's row as the multiboot build runs it (from EWRAM: the
    # page's wait_line40, tm_start, sixteen ldrh, tm_stop) under its scene,
    # PRAM / VRAM, parked on line 40 or polled from 38, OBJs on / off, d + 4c
    # phases; recorded 2026-11-04, every single-valued cell dingbat's
    # (payloads/c2ew.s)
    'c2ew': [d | c << 16 | a << 4 | p << 5 | o << 6 for o in (0, 1) for p in (0, 1)
             for a in (0, 1) for c in range(16) for d in range(4)],
    # dbsuite sweeptrig.s's rows behind a V-count park and 1-cycle sleds: the
    # shift-0 f = 0x400 trigger after shift-1 rows (variant 0) dies, reads on
    # a few cycles or lives by the 16-cycle phase of both triggers
    # (ch1_s0_kill_at, after a non-zero shift); variant 1 alone, the slow
    # timing (payloads/stphase.s, stphase4.s: eight 3-cycle reads after the
    # last trigger, j before the 1400 row, i before the last)
    'stphase': [f | d << 8 | k << 24 for f in (0x0C, 0x0D) for d in range(30, 34)
                for k in range(4)],
    'stphase4': [0x0C | 30 << 8 | i << 16 | j << 28 for j in range(16) for i in range(16)],
    # The renderer's return from forced blank: c2ew's row under the same
    # scene with forced blank cleared on line L (k x 256 cycles after its
    # wake), line N read, PRAM / VRAM -- cleared on L, BG and palette
    # contention resume on L+3 (FB_EXIT_HOLD_LINES), across the frame wrap
    # too (payloads/c2fb.s)
    'c2fb': [v << 4 | n << 8 | k << 20 | l << 24
             for l, ns in ((37, (40,)), (38, (40, 41)), (39, (40, 41, 42)),
                           (227, (1, 2)), (1, (3, 4)), (2, (4, 5)))
             for n in ns for k in (0, 3) for v in (0, 1)],
    # dbsuite irqdecomp's anchors from EWRAM -- the H-blank flag's rise, its
    # fall (id_anchor_hb), VCOUNT to 157 then 158 (id_anchor_vb) -- timed from
    # a V-count park, d + 4c phases; recorded 2026-11-04, every cell
    # dingbat's (payloads/anchorpoll.s)
    'anchorpoll': [d | c << 16 | m << 4 for m in (0, 1, 2) for c in range(16) for d in range(4)],
    # dbsuite irqdecomp's poll loop (id_delta) against an H-blank or V-blank
    # interrupt: d + 4c phases, the IRQ stack in IWRAM or EWRAM (bit 5), the
    # page's HALTCNT store (bit 6), the loop in EWRAM or IWRAM (bit 7);
    # recorded 2026-11-04, every cell dingbat's (payloads/irqpoll.s)
    'irqpoll': sorted(
        {d | v << 4 | s << 5 | h << 6 | w << 7 for w in (0, 1) for v in (0, 1)
         for s in (0, 1) for h in (0, 1) for d in range(16)}
        | {d | c << 16 | v << 4 | 0x20 | h << 6 for v in (0, 1) for h in (0, 1)
           for c in range(16) for d in range(4)}),
    # f6q.s at fifo_6's own waits (bit 13: WS0 3/1), which the empty slot does
    # not answer reliably: run from a flash cart whose sled region holds
    # 0xFFFFFFFF, the same NV sled (tests/roms/fifokit.py; recorded as
    # f6q3@KIT3 from three cold boots of kit3, 2026-11-04, every cell one
    # answer; the 4/2 cells read what the empty slot read)
    'f6q3': sorted(
        {w | 39 << 16 | d << 24 for w in (0x6000, 0x2000) for d in range(12)}
        | {w | p << 16 for w in (0x6000, 0x2000) for p in range(34, 48)}
        | {0x20000000 | w | 39 << 16 | d << 24 | q for w in (0x6000, 0x2000)
           for d in range(6) for q in range(66, 96)}
        | {w | q for w in (0x6000, 0x2000) for q in range(60, 72)}
        | {0x4000 | 39 << 16 | d << 24 for d in range(6)}
        | {0x20004000 | 39 << 16 | d << 24 | 80 for d in range(6)}
        | {0x10000000 | 39 << 16}),
    'f6slot': [
        0x220000, 0x230000, 0x234000, 0x240000, 0x244000, 0x250000, 0x254000,
        0x260000, 0x264000, 0x270000, 0x274000, 0x280000, 0x284000, 0x290000,
        0x294000, 0x2a0000, 0x2a4000, 0x2b0000, 0x2b4000, 0x2c0000, 0x2c4000,
        0x2d0000, 0x2d4000, 0x2e0000, 0x2e4000, 0x2f0000, 0x2f4000, 0x1270000,
        0x1274000, 0x2270000, 0x2274000, 0x3270000, 0x3274000, 0x4270000, 0x4274000,
        0x5270000, 0x5274000, 0x6270000, 0x6274000, 0x7270000, 0x7274000, 0x8270000,
        0x8274000, 0x9270000, 0x9274000, 0xa270000, 0xa274000, 0xb270000, 0xb274000,
        0x10270000, 0x11270000, 0x12270000, 0x13270000, 0x14270000, 0x15270000,
        0x16270000, 0x17270000, 0x18270000, 0x19270000, 0x1a270000, 0x1b270000],
    'f6slot_open': [
        0x224000],
    # dmairqv's immediate kinds without the branch after the trigger: k NOPs
    # then the IWRAM sled, the trigger a word store or a CNT_H halfword store;
    # DMA3 EWRAM -> EWRAM (kind 4) and IWRAM -> IWRAM (7) (payloads/dmairqk.s)
    'dmairqk': [kind << 29 | 0x10000000 | k << 24 | h << 16
                for kind in (4, 7) for h in (0, 1) for k in range(12)],
    'dmairqv': [
        0x10270000, 0x11270000, 0x12270000, 0x13270000, 0x14270000, 0x15270000,
        0x30270000, 0x31270000, 0x32270000, 0x33270000, 0x34270000, 0x35270000,
        0x50270000, 0x51270000, 0x52270000, 0x53270000, 0x54270000, 0x55270000,
        0x70270000, 0x71270000, 0x72270000, 0x73270000, 0x74270000, 0x75270000,
        0x90270000, 0x91270000, 0x92270000, 0x93270000, 0x94270000, 0x95270000,
        0xb0270000, 0xb1270000, 0xb2270000, 0xb3270000, 0xb4270000, 0xb5270000,
        0xd0270000, 0xd1270000, 0xd2270000, 0xd3270000, 0xd4270000, 0xd5270000,
        0xf0270000, 0xf1270000, 0xf2270000, 0xf3270000, 0xf4270000, 0xf5270000],
    'f6q': [
        0x3c, 0x3d, 0x3e, 0x3f, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47,
        0x403c, 0x403d, 0x403e, 0x403f, 0x4040, 0x4041, 0x4042, 0x4043, 0x4044,
        0x4045, 0x4046, 0x4047, 0x1000003c, 0x1000003d, 0x1000003e, 0x1000003f,
        0x10000040, 0x10000041, 0x10000042, 0x10000043, 0x10000044, 0x10000045,
        0x10000046, 0x10000047, 0x20270048, 0x20270049, 0x2027004a, 0x2027004b,
        0x2027004c, 0x2027004d, 0x2027004e, 0x2027004f, 0x20270050, 0x20270051,
        0x20270052, 0x20270053, 0x20270054, 0x20270055, 0x20270056, 0x20270057,
        0x20270058, 0x20270059, 0x2027005a, 0x2027005b, 0x2027005c, 0x2027005d,
        0x2027005e, 0x2027005f, 0x20274048, 0x20274049, 0x2027404a, 0x2027404b,
        0x2027404c, 0x2027404d, 0x2027404e, 0x2027404f, 0x20274050, 0x20274051,
        0x20274052, 0x20274053, 0x20274054, 0x20274055, 0x20274056, 0x20274057,
        0x20274058, 0x20274059, 0x2027405a, 0x2027405b, 0x2027405c, 0x2027405d,
        0x2027405e, 0x2027405f, 0x21270048, 0x21270049, 0x2127004a, 0x2127004b,
        0x2127004c, 0x2127004d, 0x2127004e, 0x2127004f, 0x21270050, 0x21270051,
        0x21270052, 0x21270053, 0x21270054, 0x21270055, 0x21270056, 0x21270057,
        0x21270058, 0x21270059, 0x2127005a, 0x2127005b, 0x2127005c, 0x2127005d,
        0x2127005e, 0x2127005f, 0x21274048, 0x21274049, 0x2127404a, 0x2127404b,
        0x2127404c, 0x2127404d, 0x2127404e, 0x2127404f, 0x21274050, 0x21274051,
        0x21274052, 0x21274053, 0x21274054, 0x21274055, 0x21274056, 0x21274057,
        0x21274058, 0x21274059, 0x2127405a, 0x2127405b, 0x2127405c, 0x2127405d,
        0x2127405e, 0x2127405f, 0x22270048, 0x22270049, 0x2227004a, 0x2227004b,
        0x2227004c, 0x2227004d, 0x2227004e, 0x2227004f, 0x22270050, 0x22270053,
        0x22270054, 0x22270055, 0x22270056, 0x22270057, 0x22270058, 0x22270059,
        0x2227005a, 0x2227005b, 0x2227005c, 0x2227005d, 0x2227005e, 0x2227005f,
        0x22274048, 0x22274049, 0x2227404a, 0x2227404b, 0x2227404c, 0x2227404d,
        0x2227404e, 0x2227404f, 0x22274050, 0x22274051, 0x22274052, 0x22274053,
        0x22274054, 0x22274055, 0x22274056, 0x22274057, 0x22274058, 0x22274059,
        0x2227405a, 0x2227405b, 0x2227405c, 0x2227405d, 0x2227405e, 0x2227405f,
        0x23270048, 0x23270049, 0x2327004a, 0x2327004b, 0x2327004c, 0x2327004d,
        0x2327004e, 0x2327004f, 0x23270050, 0x23270051, 0x23270052, 0x23270053,
        0x23270054, 0x23270055, 0x23270056, 0x23270057, 0x23270058, 0x23270059,
        0x2327005a, 0x2327005b, 0x2327005c, 0x2327005d, 0x2327005e, 0x2327005f,
        0x23274048, 0x23274049, 0x2327404a, 0x2327404b, 0x2327404c, 0x2327404d,
        0x2327404e, 0x2327404f, 0x23274050, 0x23274051, 0x23274052, 0x23274053,
        0x23274054, 0x23274055, 0x23274056, 0x23274057, 0x23274058, 0x23274059,
        0x2327405a, 0x2327405b, 0x2327405c, 0x2327405d, 0x2327405e, 0x2327405f,
        0x24270048, 0x24270049, 0x2427004a, 0x2427004b, 0x2427004c, 0x2427004d,
        0x2427004e, 0x2427004f, 0x24270050, 0x24270051, 0x24270052, 0x24270053,
        0x24270054, 0x24270055, 0x24270056, 0x24270057, 0x24270058, 0x24270059,
        0x2427005a, 0x2427005b, 0x2427005c, 0x2427005d, 0x2427005e, 0x2427005f,
        0x24274048, 0x24274049, 0x2427404a, 0x2427404b, 0x2427404c, 0x2427404d,
        0x2427404e, 0x2427404f, 0x24274050, 0x24274051, 0x24274052, 0x24274053,
        0x24274054, 0x24274055, 0x24274056, 0x24274057, 0x24274058, 0x24274059,
        0x2427405a, 0x2427405b, 0x2427405c, 0x2427405d, 0x2427405e, 0x2427405f,
        0x25270048, 0x25270049, 0x2527004a, 0x2527004b, 0x2527004c, 0x2527004d,
        0x2527004e, 0x2527004f, 0x25270050, 0x25270051, 0x25270052, 0x25270053,
        0x25270054, 0x25270055, 0x25270056, 0x25270057, 0x25270058, 0x25270059,
        0x2527005a, 0x2527005b, 0x2527005c, 0x2527005d, 0x2527005e, 0x2527005f,
        0x25274048, 0x25274049, 0x2527404a, 0x2527404b, 0x2527404c, 0x2527404d,
        0x2527404e, 0x2527404f, 0x25274050, 0x25274051, 0x25274052, 0x25274053,
        0x25274054, 0x25274055, 0x25274056, 0x25274057, 0x25274058, 0x25274059,
        0x2527405a, 0x2527405b, 0x2527405c, 0x2527405d, 0x2527405e, 0x2527405f,
        0x3027004c, 0x3027004d, 0x3027004e, 0x3027004f, 0x30270050, 0x30270051,
        0x30270052, 0x30270053, 0x30270054, 0x30270055, 0x30270056, 0x30270057,
        0x30270058, 0x30270059],
    'f6q_open': [
        0x22270051, 0x22270052, 0x30270048, 0x30270049, 0x3027004a, 0x3027004b],
    # a parked interrupt released by a store, read in single cycles: IWRAM
    # ARM behind the IME gate (NOPs; loads, a C wait loop, multiplies,
    # branches and stores at k NOPs), Thumb, the IE and msr gates, then the
    # run from EWRAM (payloads/irqgate.s)
    'irqgate': ([0x00] + [t << 4 | k for t, n in ((1, 6), (2, 4), (3, 7), (4, 4), (5, 4))
                          for k in range(n)]
                + [0x80] + [0x80 | t << 4 | k for t in (1, 2, 4, 5) for k in range(4)]
                + [g | t << 4 | k for g in (0x100, 0x200)
                   for t, n in ((0, 1), (1, 4), (3, 6)) for k in range(n)]
                + [0x400] + [0x400 | t << 4 | k for t in (1, 2, 3) for k in range(4)]
                + [0x480] + [0x480 | 2 << 4 | k for k in range(4)]),
    # HALTCNT written by a DMA inside a BIOS call: CpuSet's own store arming
    # it (the hw-test's shape, 16- and 32-bit loops with 0..2 units left;
    # halted / the burst stamping TM1 instead / no DMA, and the test's cell
    # at two more sled counts), then an H-blank burst walked through a long
    # copy loop one cycle at a time, IWRAM and EWRAM buffers: no DMA, the
    # stamp, the halt (payloads/haltdma.s)
    'haltdma': ([v << 8 | m for v in range(6) for m in ((0, 0x40, 0x80) if v in (0, 3) else (0, 0x40))]
                + [0x001, 0x005]
                + [b | m | k for b in (0x10, 0x30)
                   for m, ks in ((0x80, (0,)), (0x40, range(16)), (0, range(16))) for k in ks]),
}

# rows that touch a cartridge: recorded only when named on the command line
NEEDS_CART = {'f6q3', 'eesettle', 'eesettle4k', 'eestray', 'eestray4k', 'sramfloat', 'flashprog',
              'sramloop'}

# rows the console has answered and no dingbat model matches yet: kept out of
# lawrom.py's frozen gate until one does (docs/dev/playtest-bugs.md §61). The §79
# probes are here from the start: they are recorded to score predictions
# (`--score`), and one joins the gate once its cells are read and a model
# matches them. hdmarace also names the race ROM lawrom.py writes for
# hdmaobus (RACES), so it can never be frozen under its own name (its 42
# console cells, 2026-11-05, are dingbat's to the cell). timergeo and
# obusdma16 were recorded the same day, matched as predicted, and are laws.
OPEN_ROWS = {'keyirq2', 'keyirq3',
             'fifolog', 'psgrace', 'hdmarace',
             'f6slot_open', 'f6q_open', 'f6q3',
             'irqgate', 'haltdma'}

# frames a cell needs in the emulators where the default 8 is too few:
# psgrace's page plays ch2's whole note and the rows after it (~45 frames)
FRAMES_PER_CELL = {'psgrace': 80, 'irqpoll': 2, 'anchorpoll': 2, 'c2ew': 2, 'c2fb': 2, 'stphase': 24, 'stphase4': 24}

# racing cells: payload -> (variant, shift, phases). The variant is the same
# probe with its entry phase fixed and walked by `phase << shift` in the
# argument; a racing cell of the payload matches when every word the console
# answered is one the emulator answers at some phase. hdmaobus's reader-first
# sled cells race the arming's 7-cycle VCOUNT poll (docs/dev/playtest-bugs.md,
# "hdmaobus's racing cells are the poll's phase").
RACES = {'hdmaobus': ('hdmarace', 12, 7)}


def source(name):
    return os.path.join(payloadcmp.ROMS, 'payloads', name + '.s')


def driver(name):
    """The playtest driver behind an emulator name; 'ref2' is the second
    reference (R0_EMULATORS=dingbat,mgba,ref2)."""
    if name != 'ref2':
        return name
    sys.path.insert(0, os.path.join(payloadcmp.REPO, 'tools', 'playtest'))
    import emu
    return emu.REFERENCES[1]


def in_emulators(name, args, names=None):
    names = list(names or EMULATORS)
    rom = payloadcmp.build_wrapper(source(name), args)
    got = payloadcmp.in_emulators(rom, len(args), names=[driver(n) for n in names],
                                  frames=60 + FRAMES_PER_CELL.get(name, 8) * len(args))
    return {n: [f'{w:08X}' for w in got[driver(n)]] for n in names}


def on_console(name, args, runs):
    from monitor import assemble
    import rig
    code = assemble(source(name), out_dir=payloadcmp.SCRATCH)
    return [c.text for c in rig.ask(code, args, runs=runs)]


def main(argv):
    flags = [a for a in argv[1:] if a.startswith('--')]
    words = [a for a in argv[1:] if not a.startswith('--')]
    runs = next((int(f.split('=')[1]) for f in flags if f.startswith('--runs=')), 3)
    table = json.load(open(TABLE_FILE)) if os.path.exists(TABLE_FILE) else {}

    if '--record' in flags:
        cart = next((f.split('=')[1].upper() for f in flags if f.startswith('--cart=')), '')
        todo = words or [n for n in TABLE if n not in NEEDS_CART]
        if any(n in NEEDS_CART for n in todo) and not re.fullmatch(r'[0-9A-Z]{4}', cart):
            print('a cartridge row is kept per cart: name the one in the slot by its '
                  'game code, e.g. --cart=ASIE', file=sys.stderr)
            return 2
        for name in todo:
            args = TABLE[name]
            # one recording per cart, so a second cart does not overwrite the first
            key = f'{name}@{cart}' if name in NEEDS_CART else name
            table[key] = dict(zip((f'{a:#x}' for a in args), on_console(name, args, runs)))
            print(key, table[key], flush=True)
            json.dump(table, open(TABLE_FILE, 'w'), indent=1)
        return 0
    if '--check' in flags:
        import tables
        tables.check(tables.rows(only=words or list(table)))
        return 0

    if '--score' in flags:
        import predicted
        predicted.score(table, only=words)
        return 0
    if '--drift' in flags:
        import predicted
        return predicted.drift(only=words)

    # no arguments: the row's own, or 0 for a payload without one
    name, args = words[0], [int(a, 0) for a in words[1:]] or TABLE.get(words[0], [0])
    got = in_emulators(name, args)
    if '--emulators-only' not in flags:
        got['hardware'] = on_console(name, args, runs)
    names = list(got)
    print(f'{"arg":>6}  ' + ''.join(f'{n:<20}' for n in names))
    for i, a in enumerate(args):
        cells = [got[n][i] for n in names]
        print(f'{a:>#6x}  ' + ''.join(f'{c:<20}' for c in cells) + ('' if len(set(cells)) == 1 else '  <<<'))
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv))
