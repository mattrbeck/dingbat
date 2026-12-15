@ dingbat's GBA stub BIOS, whole: the vectors, the interrupt handler, the
@ SWI dispatcher and the BIOS routines that run as guest code on the
@ emulated CPU, and the traps and tables the Nim side of the HLE keeps in
@ the image. tools/gba_hle_bios.sh assembles this and regenerates
@ hle_bios_image.nim; the emulator only ever sees those embedded bytes,
@ which bus.nim's new_bus lays down before balancing the checksum.
@
@ Each routine gives the results GBATEK lists ("BIOS Functions"), makes its
@ bus accesses in the console's order and takes the console's call time.
@ Because the routines are real code, an interrupt, a DMA or the
@ end of a video frame falls between two instructions as it does on the
@ console, and a save state holds a call in progress in the CPU's registers
@ and stacks alone.
@
@ Time is counted in CPU cycles with every access costing one (code and
@ stacks in IWRAM): 1 for a data-processing instruction, 3 for a taken
@ branch or a load, 2 for a store, n+2 for a block load and n+1 for a block
@ store, 1+m for a multiply (ARM7TDMI data sheet). Where a routine is
@ faster than the console's, `pad` makes up the difference, and comments
@ give the totals the tests pin: mGBA suite "BIOS" timing rows, PeterLemon
@ BIOS ROMs, alyosha irq/halt_pc.

        .syntax unified
        .arm
        .text

        .equ    IO, 0x04000000
        .equ    IME, 0x208
        .equ    HALTCNT, 0x301
        .equ    SOUNDBIAS, 0x88
        .equ    SWI_TABLE, 0x2C00
        .equ    SINE, 0x1E00


@ n cycles of nothing
        .macro  pad n
        .rept   \n
        mov     r0, r0
        .endr
        .endm

@ 4n - 1 cycles of nothing for the long waits; uses r12 and the flags
        .macro  spin n
        mov     r12, #\n
77:     subs    r12, r12, #1
        bne     77b
        .endm

        .global _start
_start:

@ A Thumb `swi 0` the Nim side answers by its address (hle_bios.nim
@ hle_swi 0x00, hle_sound.nim sd_trap)
        .macro  trap_at address
        .org    \address
        .hword  0xDF00
        .endm

@ ---------------------------------------------------------------------------
@ Vectors. Games jump to 0 for a warm re-boot: the `swi 0` there traps
@ into the HLE (pc == 8), which applies the boot's I/O effects and parks
@ execution in the wait loop at 0x200. The undefined-instruction, abort
@ and reserved vectors are one branch each to the routine at 0x1C, so it
@ is 3 cycles nearer when entered there.

        swi     0                       @ 0x00 reset: boot trap
        b       exception               @ 0x04 undefined instruction
        b       swi_entry               @ 0x08
        b       exception               @ 0x0C prefetch abort
        b       exception               @ 0x10 data abort
        b       exception               @ 0x14 reserved
        b       irq_entry               @ 0x18

@ ---------------------------------------------------------------------------
@ The exception routine (GBATEK "GBA Cartridge Header", the debug handler
@ bytes). Of its causes a game can raise only the undefined instruction.
@ In whatever mode it is entered it takes its stack at 0x03007FF0 and
@ stores r12, lr, then SPSR and CPSR there. A cartridge with 0xA5 at
@ 0x0800009C has a debug handler: it is called at 0x09FE2000 (bit 7 of
@ the byte at 0x080000B4 set) or 0x09FFC000, in the same mode, with r12 =
@ 0x08000000, sp = 0x03007FE0, carry set and Z set when bit 7 is clear.
@ Then, or at once with no handler, the four words are loaded back and
@ execution resumes at lr - 4 with the status in SPSR: an undefined ARM
@ instruction runs again, for ever, interrupts still breaking in.
@
@ In cycles from the first instruction, with the header in a cartridge at
@ WAITCNT 0: the stores land on 4-5 and 9-10 and the header read on 13;
@ without a handler the loads are on 27-28 and 32-33 and the resume at
@ 38. With one, the second read is on 22 and the handler starts at 47 or
@ 48; from the start of its `bx lr` the loads are 12-13 and 17-18 cycles
@ on and the resume 23.

exception:                              @ 0x1C
        mov     sp, #0x03000000
        add     sp, sp, #0x7F00
        add     sp, sp, #0xF0
        stmfd   sp!, {r12, lr}
        mrs     r12, spsr
        mrs     lr, cpsr
        stmfd   sp!, {r12, lr}
        mov     r12, #0x08000000
        ldrb    lr, [r12, #0x9C]
        cmp     lr, #0xA5               @ equal leaves carry set
        bne     exc_leave
        ldrb    lr, [r12, #0xB4]
        tst     lr, #0x80
        adr     lr, exc_leave
        ldrne   pc, exc_debug_high
        ldr     pc, exc_debug_low
exc_leave:
        pad     3
        ldmfd   sp!, {r12, lr}
        msr     spsr_fsxc, r12
        ldmfd   sp!, {r12, lr}
        subs    pc, lr, #4
exc_debug_high:
        .word   0x09FE2000
exc_debug_low:
        .word   0x09FFC000

@ Where the console has code, a `b .`: a routine handed a source here
@ finds a header of nonzero length, as on the console
        .org    0x100
        .rept   10
        b       .
        .endr

@ ---------------------------------------------------------------------------
@ Interrupt handler, the six instructions GBATEK prints ("BIOS Interrupt
@ handling") at the console's addresses: a game finds the same frame on
@ the interrupt stack, lr = 0x138 in its handler, and the words at 0x13C
@ and 0x144 in BIOS open bus during and after it (GBATEK "Reading from
@ BIOS Memory").

        .org    0x128
irq_entry:
        stmfd   sp!, {r0-r3, r12, lr}
        mov     r0, #IO
        add     lr, pc, #0
        ldr     pc, [r0, #-4]           @ the handler pointer at 0x03FFFFFC
        ldmfd   sp!, {r0-r3, r12, lr}
        subs    pc, lr, #4

@ ---------------------------------------------------------------------------
@ SWI dispatcher (GBATEK "BIOS Functions", "How BIOS Processes SWIs"): the
@ caller's status, r11, r12 and return address go on the Supervisor stack,
@ the routine runs in System mode with the caller's interrupt-disable bit
@ on the caller's stack, and r2 and lr come back from two words pushed
@ there. A game finds the instruction words at 0x144 and 0x190 in BIOS
@ open bus (GBATEK "Reading from BIOS Memory"), and the routine's return
@ address 0x170 and r11's 0x1F below its stack pointer.
@
@ Once the return address is stacked the Supervisor lr is free: it is the
@ table's base, then carries the caller's status to the stack and, on the
@ way out, back from it, so r11 and r12 are only ever reloaded there.
@
@ An IWRAM caller's Supervisor stores land on cycles 7-9 and 19 of the
@ call, the function-number read on 11, the System stores on 24-25; the
@ routine starts on cycle 30 and its return to 0x170 is 18 cycles before
@ the caller resumes. Interrupts open on cycle 23 and close again on the
@ second cycle after the System loads.

        .org    0x140
swi_entry:
        stmfd   sp!, {r11, r12, lr}
        ldrb    r12, [lr, #-2]          @ function number, ARM and Thumb alike
        mov     lr, #SWI_TABLE
        ldr     r12, [lr, r12, lsl #2]
        mrs     lr, spsr
        str     lr, [sp, #-4]!
        orr     r11, lr, #0x1F          @ System mode, ARM, caller's I bit
        and     r11, r11, #0x9F
        msr     cpsr_c, r11
        stmfd   sp!, {r2, lr}
        adr     lr, swi_return
        mov     pc, r12
swi_return:                             @ 0x170
        ldmfd   sp!, {r2, lr}
        pad     1
        msr     cpsr_c, #0xD3           @ Supervisor mode, interrupts off
        ldr     lr, [sp], #4
        msr     spsr_fsxc, lr
        ldmfd   sp!, {r11, r12, lr}
        movs    pc, lr                  @ 0x188: leaves [0x190] in open bus
swi_none:
        bx      lr

        .org    0x190
        .word   0xE3A02004              @ BIOS open bus after a SWI

@ ---------------------------------------------------------------------------
@ Halt (0x02). The HALTCNT store is on the bus on cycle 36 of the call and
@ the caller resumes 23 cycles after the CPU runs again. An interrupt taken
@ as the store lands returns to 0x1B4 (lr 0x1B8); one that ends the sleep
@ is taken after the `bx` and returns to 0x170 (lr 0x174), with r2 = 0 and
@ r12 = 0x04000000 (alyosha irq/halt_pc, Interactions/Halt_IRQ). The CPU
@ sleeps with [0x1BC] as the last word fetched: a DMA granted under the
@ halt reads it from BIOS open bus.

        .org    0x19C
halt:
        mov     r12, #IO
        mov     r2, #0
        pad     3
halt_store:                             @ 0x1B0
        strb    r2, [r12, #HALTCNT]
        bx      lr                      @ 0x1B4
        .word   0x03007F00              @ 0x1B8: default user stack top
        .word   0x03007FA0              @ 0x1BC: default interrupt stack top

@ ---------------------------------------------------------------------------
@ Boot wait loop, entered from the boot trap with r0 = 0x04000000 and r2 =
@ a count of frames: it counts r2 starts of line 160, then runs to line
@ 126, where the console's boot hands control to the cartridge, and traps
@ again (hle_bios.nim hle_swi 0x00). Being guest code, the wait stays
@ inside the frame loop and a save state can hold it.

        .org    0x200
boot_wait:
1:      ldrh    r1, [r0, #6]            @ VCOUNT
        cmp     r1, #160
        bne     1b
2:      ldrh    r1, [r0, #6]
        cmp     r1, #160
        beq     2b
        subs    r2, r2, #1
        bne     1b
3:      ldrh    r1, [r0, #6]
        cmp     r1, #126
        bne     3b
        swi     0                       @ 0x22C: boot finish

@ ---------------------------------------------------------------------------
@ Div (0x06): r0 / r1, signed. DivArm (0x07): r1 / r0. Returns r0 =
@ quotient, r1 = remainder (the numerator's sign), r3 = |quotient|.
@
@ Shift-and-subtract on the magnitudes: the denominator is shifted up
@ until it reaches half the numerator (once more when it equals it), then
@ one quotient bit a pass on the way back down. 70 cycles, + 13 for every
@ alignment shift, + 8 for the extra one. A zero denominator stops the
@ alignment at once for numerators -1, 0, 1 (quotient +-1) and never for
@ any other: the call hangs, serving interrupts, as on the console.
@
@ r12 holds the signs: bit 31 the quotient's, the rest the numerator's.

        .org    0x238
div_arm:
        mov     r3, r0
        mov     r0, r1
        mov     r1, r3
div:
        ands    r12, r1, #0x80000000
        rsbne   r1, r1, #0
        eors    r12, r12, r0, asr #32
        rsbcs   r0, r0, #0
        mov     r2, r1
        mov     r3, #0
1:      cmp     r2, r0, lsr #1
        movls   r2, r2, lsl #1
        bcc     1b
2:      cmp     r0, r2
        subcs   r0, r0, r2
        adc     r3, r3, r3
        cmp     r2, r1
        movne   r2, r2, lsr #1
        bne     2b
        eors    r2, r3, r12, asr #31    @ carry out: the numerator's sign
        rsbcs   r1, r0, #0
        movcc   r1, r0
        sub     r0, r2, r12, asr #31
        bx      lr

@ ---------------------------------------------------------------------------
@ Sqrt (0x08): r0 = floor(sqrt(r0)).
@
@ Newton's iteration from a first estimate e: halve x and double e until
@ they cross (6 cycles a step), then e = (e + x / e) / 2 until it stops
@ falling, each division as Div's (19 cycles a pass, + 13 and + 8 as
@ there). r4 is the only word on the stack. On return r1 = the last
@ estimate tried and r3 = the last quotient.

sqrt:
        stmfd   sp!, {r4}
        mov     r4, r0
        mov     r1, r0
        mov     r0, #1
1:      cmp     r1, r0
        movhi   r1, r1, lsr #1
        movhi   r0, r0, lsl #1
        bhi     1b
2:      mov     r12, r4
        mov     r2, r0
        mov     r3, #0
3:      cmp     r2, r12, lsr #1
        movls   r2, r2, lsl #1
        bcc     3b
4:      cmp     r12, r2
        subcs   r12, r12, r2
        adc     r3, r3, r3
        cmp     r2, r0
        movne   r2, r2, lsr #1
        bne     4b
        add     r1, r0, r3
        mov     r1, r1, lsr #1
        cmp     r1, r0
        movcc   r0, r1
        bcc     2b
        ldmfd   sp!, {r4}
        bx      lr

@ ---------------------------------------------------------------------------
@ IntrWait (0x04): r0 = 1 to discard flags already set, r1 = the flags to
@ wait for. VBlankIntrWait (0x05) is IntrWait(1, 1). GBATEK "IntrWait":
@ the user handler ORs the interrupts it serves into the halfword at
@ 0x03007FF8 (read here through its mirror below 0x04000000); a check, with
@ IME off around it, takes the wanted ones out, and the routine halts
@ between checks until one finds any. IME is 1 on return.
@
@ Discard: one check whose result is ignored, then halt, then check.
@ Otherwise check first: a flag already there returns without a halt.
@
@ A handler that runs while the routine is halted finds r0 = the last
@ check's flags, r1 = the wanted ones, r2 = the mirror as read, r3 = 0,
@ r4 = 1, r12 = 0x04000000, lr = 0x34C and a return address of 0x35C;
@ games read these back from their own nested dispatchers' stacks (Prince
@ of Tennis 2004), so the code keeps the console's addresses.
@
@ Times (mGBA suite Timer count-up rows; AGB SP,
@ tests/roms/payloads/vbwait.s): the first IME store on cycle 45 without
@ discard, 42 with, 44 for VBlankIntrWait; IME off for 8 cycles, 9 when
@ the mirror is written; the halt 5 cycles after the discard check's IME
@ store and 8 after any other; the check 8 cycles after a handler's last
@ stack load; the caller resumes 29 cycles after the last IME store.

        .org    0x304
vblank_intr_wait:
        mov     r0, #1
        mov     r1, #1
intr_wait:
        stmfd   sp!, {r4, lr}
        mov     r12, #IO
        mov     r4, #1
        mov     r3, #0
        cmp     r0, #0
        beq     intr_wait_accept
        adr     lr, intr_wait_ime
        pad     2
        strb    r3, [r12, #IME]
        ldrh    r2, [r12, #-8]
        ands    r0, r1, r2
        eorne   r3, r2, r0
        strhne  r3, [r12, #-8]
intr_wait_ime:                          @ 0x344
        strb    r4, [r12, #IME]
        bl      intr_wait_halt
intr_wait_again:                        @ 0x34C
        pad     1
intr_wait_halt:                         @ 0x350
        strb    r12, [r12, #HALTCNT]    @ low byte 0: halt (r3 may hold flags)
intr_wait_wake:                         @ 0x354: runs before the interrupt,
        ldr     r3, intr_wait_zero      @ 3 cycles (tests/cyclelaws_test.nim)
        pad     2                       @ 0x358: where the handler returns
intr_wait_check:                        @ 0x360
        strb    r3, [r12, #IME]
        ldrh    r2, [r12, #-8]
        ands    r0, r1, r2
        eorne   r3, r2, r0
        strhne  r3, [r12, #-8]
        strb    r4, [r12, #IME]
        movne   r3, #0
        pad     1
        bxeq    lr                      @ none yet: halt again (0x34C)
        ldmfd   sp!, {r4, lr}
        bx      lr
intr_wait_accept:
        adr     lr, intr_wait_again
        b       intr_wait_check
intr_wait_zero:
        .word   0

@ ---------------------------------------------------------------------------
@ ArcTan (0x09): r0 = tan, 1.14 fixed point; returns the angle, 0x4000 for
@ pi/2, as the polynomial x * P(-x^2) evaluated by Horner's rule. On
@ return r1 = -x^2 and r3 = P. The coefficients are part of the function's
@ results on every input (mGBA suite BIOS math rows; PeterLemon
@ BIOSARCTAN). The leading coefficient, 0xA9, is applied as shifts; each
@ later one is built in r2 and takes the product's shift with it. 85
@ cycles + the eight multiplies' internal cycles.

        .macro  atan_step c
        mul     r12, r1, r3
        mov     r2, #(\c & 0xFF00)
        orr     r2, r2, #(\c & 0x00FF)
        add     r3, r2, r12, asr #14
        .endm

arctan:
        mul     r12, r0, r0
        mvn     r1, r12, asr #14
        add     r1, r1, #1              @ -(x^2 >> 14)
        add     r3, r1, r1, lsl #3      @ times 0xA9 = 1 + 8 + 32 + 128
        add     r3, r3, r1, lsl #5
        add     r3, r3, r1, lsl #7
        mov     r2, #0x390
        add     r3, r2, r3, asr #14
        atan_step 0x091C
        atan_step 0x0FB6
        atan_step 0x16AA
        atan_step 0x2081
        atan_step 0x3651
        atan_step 0xA2F9
        mul     r12, r3, r0
        mov     r0, r12, asr #16
        bx      lr

@ ---------------------------------------------------------------------------
@ ArcTan2 (0x0A): r0 = x, r1 = y; returns the angle of (x, y), 0x10000 for
@ a full turn. On an axis the answer is a constant. Otherwise ArcTan of
@ the smaller coordinate over the larger (Div's quotient of it << 14),
@ placed in its octant pair: y / x for |x| >= |y| (|x| > |y| when both are
@ negative), plus 0x8000 for x < 0 or 0x10000 for y < 0 < x; else 0x4000
@ or 0xC000 minus ArcTan(x / y). r3 = 0x170 on return, and r1 is ArcTan's
@ or, on an axis, untouched.
@
@ Cycles: 74 and 77 for y = 0 (x >= 0, x < 0), 79 and 81 for x = 0 (y > 0,
@ y < 0); else Div's shifts and ArcTan's multiplies on top of 168, 171,
@ 171, 173 (y / x; x and y positive, x negative, y negative, both) or 170,
@ 172, 175, 171 (x / y, the same order). mGBA suite BIOS math rows.

arctan2:
        stmfd   sp!, {r4-r7, lr}
        cmp     r1, #0
        beq     at2_y0
        cmp     r0, #0
        beq     at2_x0
        mov     r4, r0
        mov     r5, r1
        rsblt   r0, r0, #0              @ |x|
        cmp     r1, #0
        rsblt   r1, r1, #0              @ |y|
        and     r12, r4, r5             @ negative when both are
        pad     12
        cmp     r0, r1                  @ as signed words: -0x80000000 is its
        cmpeq   r12, #0                 @ own magnitude and below every other;
        blt     at2_steep               @ a tie goes to x / y when both < 0
        mov     r0, r5, lsl #14
        mov     r1, r4
        bl      div
        bl      arctan
        pad     5
        cmp     r4, #0
        blt     at2_west
        cmp     r5, #0
        addlt   r0, r0, #0x10000
        bge     at2_out
        pad     2
        b       at2_out
at2_west:
        add     r0, r0, #0x8000
        cmp     r5, #0
        blt     1f
        b       at2_out
1:      b       at2_out
at2_steep:
        mov     r0, r4, lsl #14
        mov     r1, r5
        bl      div
        bl      arctan
        pad     1
        cmp     r5, #0
        blt     at2_south
        rsb     r0, r0, #0x4000
        cmp     r4, #0
        blt     1f
1:      pad     3
        b       at2_out
at2_south:
        rsb     r0, r0, #0xC000
        cmp     r4, #0
        blt     1f
        pad     6
        b       at2_out
1:      b       at2_out
at2_y0:
        cmp     r0, #0
        movge   r0, #0
        bge     at2_out
        mov     r0, #0x8000
        pad     1
        b       at2_out
at2_x0:
        cmp     r1, #0
        movgt   r0, #0x4000
        bgt     1f
        mov     r0, #0xC000
        pad     3
        b       at2_out
1:      pad     3
at2_out:
        ldmfd   sp!, {r4-r7, lr}
        mov     r3, lr
        bx      lr

@ ---------------------------------------------------------------------------
@ GetBiosChecksum (0x0D): the sum of the BIOS's 4,096 words, 10 cycles a
@ word. The console's image sums to 0xBAAE187F (GBATEK); new_bus sets
@ checksum_fix so this image does too. On return r1 = 1 and r3 = 0x4000.

checksum:
        mov     r0, #0
        mov     r3, #0
1:      ldr     r2, [r3], #4
        add     r0, r0, r2
        mov     r1, #1
        pad     1
        cmp     r3, #0x4000
        bne     1b
        bx      lr

checksum_fix:
        .word   0

@ ---------------------------------------------------------------------------
@ The source check of the copy and decompression calls (GBATEK: they
@ reject a source in the BIOS area). r0 = source, r12 = length in bytes.
@ Returns Z set to reject: the length is 0, or the source or its end has
@ address bits 27-25 all clear. Keeps every register. 7 cycles for a
@ zero length, 9 otherwise.

src_check:
        cmp     r12, #0
        beq     1f
        add     r12, r0, r12
        tst     r12, #0x0E000000
        sub     r12, r12, r0
        tstne   r0, #0x0E000000
1:      bx      lr

@ ---------------------------------------------------------------------------
@ CpuSet (0x0B): r0 = source, r1 = destination, r2 = unit count in bits
@ 0-20, bit 24 fill, bit 26 words (else halfwords). A unit is read, then
@ stored, one at a time. The 16-bit modes leave r0 and r1 alone; the
@ 32-bit modes advance them. Word reads take the aligned word unrotated
@ (a block load), halfword reads rotate as ldrh does. r3 = 0x170 on
@ return. Call times, n units: 97 + 11n (halfword copy), 98 + 8n (halfword
@ fill), 95 + 10n (word copy), 96 + 7n (word fill), 83 for no units, 85
@ for a rejected source (mGBA suite "BIOS" timing, alyosha
@ timing/dma_from_bios).

cpu_set:
        stmfd   sp!, {r4, r5, lr}
        mov     r12, r2, lsl #11
        mov     r12, r12, lsr #9        @ the length counts 4 bytes a unit
        bl      src_check
        beq     cs_reject
        tst     r2, #0x04000000
        bne     cs_words
        mov     r4, r12, lsr #1         @ r5 runs over the byte offsets to r4
        mov     r5, #0
        tst     r2, #0x01000000
        bne     cs_half_fill
        pad     12
1:      ldrh    r3, [r0, r5]
        strh    r3, [r1, r5]
        add     r5, r5, #2
        cmp     r5, r4
        pad     1
        bne     1b
        b       cs_out
cs_half_fill:
        ldrh    r3, [r0]
        pad     8
1:      strh    r3, [r1, r5]
        add     r5, r5, #2
        cmp     r5, r4
        pad     1
        bne     1b
        b       cs_out
cs_words:
        mov     r4, r12, lsr #2
        tst     r2, #0x01000000
        bne     cs_word_fill
        pad     9
1:      ldmia   r0!, {r3}
        stmia   r1!, {r3}
        subs    r4, r4, #1
        pad     1
        bne     1b
        b       cs_out
cs_word_fill:
        ldmia   r0!, {r3}
        pad     8
1:      stmia   r1!, {r3}
        subs    r4, r4, #1
        pad     1
        bne     1b
cs_out:
        pad     2                       @ the last store is 36 cycles before
        ldmfd   sp!, {r4, r5, lr}       @ the caller resumes (alyosha
        mov     r3, lr                  @ timing/dma_from_bios)
        bx      lr
cs_reject:
        pad     2
        b       cs_out

@ ---------------------------------------------------------------------------
@ CpuFastSet (0x0C): r0 = source, r1 = destination, r2 = word count in
@ bits 0-20 (rounded up to 8), bit 24 fill. Eight words are loaded as one
@ block and stored as one block; a fill reads its word once (rotated, as
@ ldr does) and stores blocks of it up to the end address. r3 is left
@ holding the second word of the last block. Call times, b blocks: 94 +
@ 23b (copy), 104 + 13b (fill), 85 for no words, 87 for a rejected source.

cpu_fast_set:
        stmfd   sp!, {r4-r10, lr}
        mov     r12, r2, lsl #11
        mov     r12, r12, lsr #9
        bl      src_check
        beq     cf_out
        add     r12, r12, #28
        mov     r12, r12, lsr #5        @ blocks
        tst     r2, #0x01000000
        bne     cf_fill
        pad     4
1:      ldmia   r0!, {r2-r9}
        stmia   r1!, {r2-r9}
        subs    r12, r12, #1
        bne     1b
        b       cf_out
cf_fill:
        ldr     r10, [r0]
        add     r2, r1, r12, lsl #5     @ where the last block ends
        mov     r9, r10
        mov     r8, r9
        mov     r7, r8
        mov     r6, r7
        mov     r5, r6
        mov     r4, r5
        mov     r3, r4
        pad     4
1:      stmia   r1!, {r3-r10}
        cmp     r1, r2
        bne     1b
cf_out:
        ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ ---------------------------------------------------------------------------
@ BgAffineSet (0x0E): r0 = source entries (cx, cy as words; dx, dy, sx,
@ sy, angle as halfwords), r1 = destination entries (pa, pb, pc, pd as
@ halfwords; x0, y0 as words), r2 = entry count (GBATEK). With s and c
@ the sine and cosine of the angle's high byte at 2.14:
@   pa = sx*c >> 14, pb = -(sx*s >> 14), pc = sy*s >> 14, pd = sy*c >> 14
@   x0 = cx - (pa*dx + pb*dy),  y0 = cy - (pc*dx + pd*dy)
@ with pa..pd as the 16-bit values stored. r3 is left holding the last
@ pa. Call time 74 + 68 an entry + the eight multiplies' operand cycles
@ (sx, sx, sy, sy, -dx, dy, -dx, -dy); PeterLemon BIOS BGAFFINESET, mGBA
@ suite "BIOS math".

bg_affine_set:
        stmfd   sp!, {r4-r11}
        cmp     r2, #0
        beq     ba_out
        mov     r12, #SINE
        pad     3
ba_entry:
        ldrh    r3, [r0, #16]           @ angle
        ldrsh   r4, [r0, #12]           @ sx
        ldrsh   r5, [r0, #14]           @ sy
        mov     r3, r3, lsr #8
        add     r3, r12, r3, lsl #1
        ldrsh   r7, [r3]                @ sine
        ldrsh   r6, [r3, #128]          @ cosine
        mul     r8, r6, r4
        mul     r9, r7, r4
        mul     r10, r7, r5
        mul     r11, r6, r5
        mov     r3, #0
        mov     r8, r8, lsl #2          @ bits 29-14 of each product,
        mov     r8, r8, asr #16         @ sign-extended
        sub     r9, r3, r9, asr #14
        mov     r9, r9, lsl #16
        mov     r9, r9, asr #16
        mov     r10, r10, lsl #2
        mov     r10, r10, asr #16
        mov     r11, r11, lsl #2
        mov     r11, r11, asr #16
        ldmia   r0, {r4, r5, r6}        @ cx, cy, dy:dx
        mov     r3, r6, lsl #16
        mov     r3, r3, asr #16
        rsb     r3, r3, #0              @ -dx
        mov     r6, r6, asr #16         @ dy
        mul     r7, r8, r3
        add     r4, r4, r7
        mul     r7, r9, r6
        sub     r4, r4, r7
        mul     r7, r10, r3
        add     r5, r5, r7
        rsb     r6, r6, #0
        mul     r7, r11, r6
        add     r5, r5, r7
        str     r4, [r1, #8]
        str     r5, [r1, #12]
        strh    r8, [r1]
        strh    r9, [r1, #2]
        strh    r10, [r1, #4]
        strh    r11, [r1, #6]
        add     r0, r0, #20
        add     r1, r1, #16
        mov     r3, r8
        subs    r2, r2, #1
        bne     ba_entry
ba_out:
        ldmfd   sp!, {r4-r11}
        bx      lr

@ ---------------------------------------------------------------------------
@ ObjAffineSet (0x0F): r0 = source entries (sx, sy, angle as halfwords),
@ r1 = destination, r2 = entry count, r3 = byte step between the four
@ results pa, pb, pc, pd (as BgAffineSet's). r3 is kept. An entry is read
@ whole, then each scale's two products are formed and stored as a pair.
@ Call time 66 + 44 an entry + the four multiplies' operand cycles (sx,
@ sx, sy, sy); PeterLemon BIOS OBJAFFINESET.

obj_affine_set:
        stmfd   sp!, {r8-r11}
        cmp     r2, #0
        beq     oa_out
        pad     4
oa_entry:
        ldrh    r12, [r0, #4]           @ angle
        ldrsh   r10, [r0], #2           @ sx
        ldrsh   r11, [r0], #6           @ sy; r0 is at the next entry
        mov     r8, #SINE
        add     r12, r8, r12, lsr #7
        bic     r12, r12, #1            @ the entry for the angle's high byte
        ldrsh   r8, [r12]               @ sine
        ldrsh   r9, [r12, #128]         @ cosine
        mul     r12, r9, r10            @ the two products of sx; the second
        mul     r10, r8, r10            @ takes sx's place
        mov     r12, r12, asr #14
        strh    r12, [r1]               @ pa
        mov     r10, r10, asr #14
        rsb     r10, r10, #0
        strh    r10, [r1, r3]           @ pb
        add     r1, r1, r3, lsl #1
        mul     r12, r8, r11            @ and the two of sy
        mul     r11, r9, r11
        mov     r12, r12, asr #14
        strh    r12, [r1]               @ pc
        mov     r11, r11, asr #14
        strh    r11, [r1, r3]           @ pd
        add     r1, r1, r3, lsl #1
        pad     3
        subs    r2, r2, #1
        bne     oa_entry
oa_out:
        ldmfd   sp!, {r8-r11}
        bx      lr

@ ---------------------------------------------------------------------------
@ SoundBias (0x19): steps the level in SOUNDBIAS bits 0-9 by 2 towards
@ 0x200 (r0 nonzero) or 0 (r0 zero), reading the register before every
@ step and storing it whole, 62 cycles a step rising and 61 falling
@ (GBATEK; games fade the bias around Stop). A rise ends at the first
@ level of 0x200 or more. A fall takes 2 from the whole register and ends
@ only at level 0, so from an odd level it never returns. r1 = the level
@ last read, r3 = the register's address. Call time 71 + 62 a step
@ rising, 73 + 61 falling.

sound_bias:
        mov     r3, #IO
        add     r3, r3, #SOUNDBIAS
        cmp     r0, #0
        beq     sb_fall
        pad     10
sb_rise:
        ldrh    r2, [r3]
        mov     r1, r2, lsl #22
        mov     r1, r1, lsr #22
        cmp     r1, #0x200
        bxhs    lr
        add     r2, r2, #2
        pad     8
        strh    r2, [r3]
        spin    10
        pad     2
        b       sb_rise
sb_fall:
        pad     10
1:      ldrh    r2, [r3]
        mov     r1, r2, lsl #22
        mov     r1, r1, lsr #22
        cmp     r1, #0
        bxeq    lr
        pad     2
        sub     r2, r2, #2              @ from the whole register
        pad     6
        strh    r2, [r3]
        spin    10
        pad     1
        b       1b

@ ---------------------------------------------------------------------------
@ MidiKey2Freq (0x1F): r0 = WaveData (its frequency is the word at +4),
@ r1 = MIDI key, r2 = fine pitch (GBATEK). The pitch factor for key k is
@ midi_top[k mod 12] >> (14 - k div 12), a 32-bit fraction of the
@ frequency; the fine pitch's low byte interpolates to the next key. A key
@ above 178 counts as 178 with fine pitch 255. r0 = frequency * factor >>
@ 32, r1 = the factor, r3 = 0x170. Call time 136 (138 for a key above
@ 178) + the two long multiplies' operand cycles.

midi_key_to_freq:
        stmfd   sp!, {r4-r7, lr}
        and     r2, r2, #0xFF
        cmp     r1, #178
        bls     1f
        mov     r1, #178
        mov     r2, #255
        pad     2
1:      mov     r12, #171
        mul     r4, r1, r12
        mov     r4, r4, lsr #11         @ key div 12 (171/2048, good to 400)
        add     r5, r4, r4, lsl #1
        sub     r5, r1, r5, lsl #2      @ key mod 12
        ldr     r6, =midi_top
        ldr     r7, [r6, r5, lsl #2]
        rsb     r12, r4, #14
        mov     r7, r7, lsr r12         @ this key's factor
        add     r5, r5, #1
        cmp     r5, #12
        moveq   r5, #0
        addeq   r4, r4, #1
        ldr     r3, [r6, r5, lsl #2]
        rsb     r12, r4, #14
        mov     r3, r3, lsr r12         @ the next key's
        sub     r3, r3, r7
        mov     r2, r2, lsl #24
        umull   r12, r5, r3, r2         @ (step * fine pitch) >> 8
        add     r1, r7, r5
        spin    8
        ldr     r3, [r0, #4]
        umull   r12, r0, r3, r1
        ldmfd   sp!, {r4-r7, lr}
        mov     r3, lr
        bx      lr

        .ltorg

@ ===========================================================================
@ The decompression calls (GBATEK "BIOS Decompression Functions"). Each
@ reads its header, checks the source (the header's 24-bit size is the
@ length, the source already stepped past the header), and returns with
@ r0 and r1 just past the bytes it read and wrote. Output goes out a unit
@ at a time as it is produced, so an interrupt or a DMA in the middle
@ sees exactly what has been decoded so far.

@ ---------------------------------------------------------------------------
@ Where builds before these routines kept their own stub code, nothing
@ runs: an undefined instruction to ARM, `b .` to Thumb (savestate.nim
@ refuses a state saved in there). The second such range closes the image.

        .macro  dead from, to
        .org    \from
        .rept   (\to - \from) / 4
        .word   0xE7FEE7FE
        .endr
        .endm

        dead    0x0BC0, 0x1530

@ ---------------------------------------------------------------------------
@ The sound driver's addresses. Its functions are Nim (hle_sound.nim);
@ what a game holds are the 36 entry addresses SoundGetJumpList copies
@ out of sound_jump_list and the words SoundDriverInit leaves in the
@ sound area, so each entry holds a trap that runs the function and
@ returns to lr (sd_jl_trap). 0x1709, Init's default for the area's
@ function slots, returns at once. The driver's own calls into the game
@ carry the console's lr values 0x1DF1, 0x1DF9 (SoundDriverMain's two
@ callbacks) and 0x2413 (the channel-off call of a track stop), which are
@ traps too.

        trap_at 0x1534
        trap_at 0x159C
        .org    0x1708
        .hword  0x4770                  @ Thumb bx lr
        trap_at 0x170A

        .org    0x1710

@ ---------------------------------------------------------------------------
@ Diff8bitUnFilterWram (0x16): each byte is the sum of the source bytes
@ so far. Header read as the aligned word. r3 = 0x170. Call time 81 + 13
@ a byte; 83 for size 0, 85 for a rejected source.

diff8_wram:
        stmfd   sp!, {r4, lr}
        ldmia   r0!, {r12}
        mov     r12, r12, lsr #8
        mov     r4, #0
        pad     6
        bl      src_check
        beq     2f
1:      ldrb    r3, [r0], #1
        add     r4, r4, r3
        strb    r4, [r1], #1
        subs    r12, r12, #1
        pad     3
        bne     1b
2:      ldmfd   sp!, {r4, lr}
        mov     r3, lr
        bx      lr

@ ---------------------------------------------------------------------------
@ Diff16bitUnFilter (0x18): as above in halfwords; an odd size rounds up.
@ r3 = the last difference read (0xBA4 when there is none). Call time
@ 81 + 13 a halfword; 83 for size 0, 85 for a rejected source.

diff16:
        stmfd   sp!, {r4, lr}
        ldmia   r0!, {r12}
        mov     r12, r12, lsr #8
        mov     r3, #0xBA0
        orr     r3, r3, #4
        pad     6
        bl      src_check
        beq     2f
        ldrh    r4, [r0], #2            @ the first halfword as it is
        strh    r4, [r1], #2
        subs    r12, r12, #2
        pad     2
        ble     2f
        pad     4
1:      ldrh    r3, [r0], #2
        add     r4, r4, r3
        strh    r4, [r1], #2
        subs    r12, r12, #2
        pad     3
        bgt     1b
2:      ldmfd   sp!, {r4, lr}
        bx      lr

@ ---------------------------------------------------------------------------
@ Diff8bitUnFilterVram (0x17): the bytes of 0x16, stored in halfwords,
@ low byte first; a last odd byte is not stored. r3 = 0x170. Call time
@ 83 + 17 a byte + 5 a halfword; 90 for size 0, 92 for a rejected source.

diff8_vram:
        stmfd   sp!, {r4-r7, lr}
        ldmia   r0!, {r12}
        mov     r12, r12, lsr #8
        bl      src_check
        beq     reject_r4_r7
        mov     r4, #0                  @ running sum
        mov     r5, #0                  @ halfword being built
        mov     r6, #0                  @ 0 or 8: where its next byte goes
1:      ldrb    r3, [r0], #1
        add     r4, r4, r3
        and     r4, r4, #0xFF
        orr     r5, r5, r4, lsl r6
        eors    r6, r6, #8
        bne     2f
        strh    r5, [r1], #2
        mov     r5, #0
        pad     4
2:      pad     2
        subs    r12, r12, #1
        bne     1b
exit_r4_r7:
        ldmfd   sp!, {r4-r7, lr}
        mov     r3, lr
        bx      lr
reject_r4_r7:
        pad     5
        b       exit_r4_r7

@ ---------------------------------------------------------------------------
@ RLUnCompWram (0x14): blocks of a flag byte f, then either f + 1 literal
@ bytes or (bit 7 set) one byte to store (f & 127) + 3 times. A block is
@ written whole even past the header's size. Header read as the aligned
@ word. r3 = 0x170. Call time 94 + 19 a run + 7 a run byte + 13 a
@ literal block + 11 a literal byte; 90 for size 0, 92 for a rejected
@ source.

rl_wram:
        stmfd   sp!, {r4-r7, lr}
        ldmia   r0!, {r12}
        mov     r12, r12, lsr #8
        bl      src_check
        beq     reject_r4_r7
        pad     11
rw_block:
        ldrb    r3, [r0], #1
        tst     r3, #0x80
        and     r3, r3, #0x7F
        bne     rw_run
        add     r3, r3, #1
        sub     r12, r12, r3
1:      ldrb    r4, [r0], #1
        strb    r4, [r1], #1
        subs    r3, r3, #1
        pad     2
        bne     1b
        pad     3
rw_next:
        cmp     r12, #0
        bgt     rw_block
        b       exit_r4_r7
rw_run:
        add     r3, r3, #3
        sub     r12, r12, r3
        ldrb    r4, [r0], #1
1:      strb    r4, [r1], #1
        subs    r3, r3, #1
        pad     1
        bne     1b
        pad     1
        b       rw_next

@ ---------------------------------------------------------------------------
@ RLUnCompVram (0x15): the bytes of 0x14, stored in halfwords, low byte
@ first, pairing across blocks; a last odd byte is not stored. A block's
@ length and a run's byte are kept on the stack, above sp. r3 = 0x170.
@ Call time 98 + 29 a run + 15 a run byte + 21 a literal block + 16 a
@ literal byte + 2 a halfword; 93 for size 0, 95 for a rejected source.

rl_vram:
        stmfd   sp!, {r4-r7, lr}
        sub     sp, sp, #12
        ldmia   r0!, {r12}
        mov     r12, r12, lsr #8
        bl      src_check
        beq     rv_reject
        mov     r5, #0                  @ halfword being built
        mov     r6, #0                  @ 0 or 8: where its next byte goes
        pad     11
rv_block:
        ldrb    r3, [r0], #1
        tst     r3, #0x80
        and     r3, r3, #0x7F
        bne     rv_run
        add     r3, r3, #1
        str     r3, [sp]
        ldr     r7, [sp]
        add     r7, r0, r7              @ where the literals end
1:      ldrb    r4, [r0], #1
        orr     r5, r5, r4, lsl r6
        eors    r6, r6, #8
        bne     2f
        strh    r5, [r1], #2
        mov     r5, #0
        pad     1
2:      pad     3
        cmp     r0, r7
        bne     1b
        pad     3
rv_next:
        ldr     r3, [sp]
        subs    r12, r12, r3
        bgt     rv_block
rv_out: add     sp, sp, #12
        b       exit_r4_r7
rv_run:
        add     r3, r3, #3
        str     r3, [sp]
        ldrb    r4, [r0], #1
        str     r4, [sp, #4]
        ldr     r3, [sp]
1:      ldr     r4, [sp, #4]
        orr     r5, r5, r4, lsl r6
        eors    r6, r6, #8
        bne     2f
        strh    r5, [r1], #2
        mov     r5, #0
        pad     1
2:      pad     2
        subs    r3, r3, #1
        bne     1b
        pad     2
        b       rv_next
rv_reject:
        pad     3
        b       rv_out

@ ---------------------------------------------------------------------------
@ LZ77UnCompWram (0x11): flag bytes, bit 7 first, each bit a token: 0 a
@ literal byte, 1 two bytes giving a length (high nibble + 3) and a
@ distance (12 bits + 1) to copy from the output, byte by byte. A copy
@ runs whole even past the header's size; the remaining count is tested
@ after every token. Header read as ldr reads it. r3 = 0 once a copy has
@ run. Call time 81 + 10 a flag byte + 18 a literal + 25 a copy + 9 a
@ copied byte; 80 for size 0, 82 for a rejected source.

lz77_wram:
        stmfd   sp!, {r4-r6, lr}
        ldr     r12, [r0], #4
        mov     r12, r12, lsr #8
        mov     r4, #0
        bl      src_check
        beq     lw_out
        pad     3
lw_token:
        movs    r4, r4, lsl #1          @ C = this token's flag; Z = none left
        bne     lw_have
        ldrb    r4, [r0], #1
        mov     r4, r4, lsl #1
        orr     r4, r4, #1              @ a marker bit under the eight flags
        movs    r4, r4, lsl #24
        pad     6
lw_have:
        bcs     lw_copy
        ldrb    r6, [r0], #1
        strb    r6, [r1], #1
        pad     4
        subs    r12, r12, #1
        bgt     lw_token
lw_out: ldmfd   sp!, {r4-r6, lr}
        bx      lr
lw_copy:
        ldrb    r3, [r0]
        ldrb    r6, [r0], #1
        ldrb    r2, [r0], #1
        mov     r3, r3, lsr #4
        add     r3, r3, #3              @ length
        and     r6, r6, #15
        orr     r6, r2, r6, lsl #8      @ distance - 1
        sub     r6, r1, r6
        sub     r6, r6, #1
        sub     r12, r12, r3
1:      ldrb    r2, [r6], #1
        strb    r2, [r1], #1
        subs    r3, r3, #1
        bne     1b
        cmp     r12, #0
        bgt     lw_token
        ldmfd   sp!, {r4-r6, lr}
        bx      lr

@ ---------------------------------------------------------------------------
@ LZ77UnCompVram (0x12): the stream of 0x11, stored in halfwords, low
@ byte first; a last odd byte is not stored and is left in r3. A copied
@ byte comes from a halfword read of memory at an even distance from the
@ halfword being built, so a byte not yet stored reads as the old
@ contents. Call time 91 + 10 a flag byte + 21 a literal + 28 a copy +
@ 22 a copied byte + 1 a halfword; 90 for size 0, 92 for a rejected
@ source.

lz77_vram:
        stmfd   sp!, {r4-r10, lr}
        ldr     r12, [r0], #4
        mov     r12, r12, lsr #8
        mov     r3, #0                  @ halfword being built
        mov     r4, #0
        mov     r7, #0                  @ 0 or 8: where its next byte goes
        bl      src_check
        beq     lv_out
        pad     3
lv_token:
        movs    r4, r4, lsl #1
        bne     lv_have
        ldrb    r4, [r0], #1
        mov     r4, r4, lsl #1
        orr     r4, r4, #1
        movs    r4, r4, lsl #24
        pad     6
lv_have:
        bcs     lv_copy
        ldrb    r6, [r0], #1
        orr     r3, r3, r6, lsl r7
        eors    r7, r7, #8
        strheq  r3, [r1], #2
        moveq   r3, #0
        pad     4
        subs    r12, r12, #1
        bgt     lv_token
lv_out: ldmfd   sp!, {r4-r10, lr}
        bx      lr
lv_copy:
        ldrb    r6, [r0]
        ldrb    r5, [r0], #1
        ldrb    r2, [r0], #1
        mov     r6, r6, lsr #4
        add     r6, r6, #3              @ length
        and     r5, r5, #15
        orr     r5, r2, r5, lsl #8
        add     r9, r5, #1              @ distance
        sub     r12, r12, r6
        pad     4
1:      rsb     r8, r9, r7, lsr #3      @ the byte's place, counted from r1
        bic     r10, r8, #1
        ldrh    r10, [r1, r10]          @ the halfword in memory holding it
        tst     r8, #1
        movne   r10, r10, lsr #8
        and     r10, r10, #0xFF
        orr     r3, r3, r10, lsl r7
        eors    r7, r7, #8
        strheq  r3, [r1], #2
        moveq   r3, #0
        pad     5
        subs    r6, r6, #1
        bne     1b
        cmp     r12, #0
        bgt     lv_token
        ldmfd   sp!, {r4-r10, lr}
        bx      lr

        trap_at 0x1DF0                  @ lr 0x1DF1
        trap_at 0x1DF8                  @ lr 0x1DF9

@ ---------------------------------------------------------------------------
@ Tables. sine_table[i] = sin(i * pi / 128) * 16384, rounded toward zero,
@ for a full turn and a quarter more, so the cosine is 64 entries on.
@ midi_top[i] = 2^31 * 2^(i/12), rounded: one octave of semitone ratios.

        .org    SINE
sine_table:
        .hword  0, 402, 803, 1205, 1605, 2005, 2404, 2801
        .hword  3196, 3589, 3980, 4369, 4756, 5139, 5519, 5896
        .hword  6269, 6639, 7005, 7366, 7723, 8075, 8423, 8765
        .hword  9102, 9434, 9759, 10079, 10393, 10701, 11002, 11297
        .hword  11585, 11866, 12139, 12406, 12665, 12916, 13159, 13395
        .hword  13622, 13842, 14053, 14255, 14449, 14634, 14810, 14978
        .hword  15136, 15286, 15426, 15557, 15678, 15790, 15892, 15985
        .hword  16069, 16142, 16206, 16260, 16305, 16339, 16364, 16379
        .hword  16384, 16379, 16364, 16339, 16305, 16260, 16206, 16142
        .hword  16069, 15985, 15892, 15790, 15678, 15557, 15426, 15286
        .hword  15136, 14978, 14810, 14634, 14449, 14255, 14053, 13842
        .hword  13622, 13395, 13159, 12916, 12665, 12406, 12139, 11866
        .hword  11585, 11297, 11002, 10701, 10393, 10079, 9759, 9434
        .hword  9102, 8765, 8423, 8075, 7723, 7366, 7005, 6639
        .hword  6269, 5896, 5519, 5139, 4756, 4369, 3980, 3589
        .hword  3196, 2801, 2404, 2005, 1605, 1205, 803, 402
        .hword  0, -402, -803, -1205, -1605, -2005, -2404, -2801
        .hword  -3196, -3589, -3980, -4369, -4756, -5139, -5519, -5896
        .hword  -6269, -6639, -7005, -7366, -7723, -8075, -8423, -8765
        .hword  -9102, -9434, -9759, -10079, -10393, -10701, -11002, -11297
        .hword  -11585, -11866, -12139, -12406, -12665, -12916, -13159, -13395
        .hword  -13622, -13842, -14053, -14255, -14449, -14634, -14810, -14978
        .hword  -15136, -15286, -15426, -15557, -15678, -15790, -15892, -15985
        .hword  -16069, -16142, -16206, -16260, -16305, -16339, -16364, -16379
        .hword  -16384, -16379, -16364, -16339, -16305, -16260, -16206, -16142
        .hword  -16069, -15985, -15892, -15790, -15678, -15557, -15426, -15286
        .hword  -15136, -14978, -14810, -14634, -14449, -14255, -14053, -13842
        .hword  -13622, -13395, -13159, -12916, -12665, -12406, -12139, -11866
        .hword  -11585, -11297, -11002, -10701, -10393, -10079, -9759, -9434
        .hword  -9102, -8765, -8423, -8075, -7723, -7366, -7005, -6639
        .hword  -6269, -5896, -5519, -5139, -4756, -4369, -3980, -3589
        .hword  -3196, -2801, -2404, -2005, -1605, -1205, -803, -402
        .hword  0, 402, 803, 1205, 1605, 2005, 2404, 2801
        .hword  3196, 3589, 3980, 4369, 4756, 5139, 5519, 5896
        .hword  6269, 6639, 7005, 7366, 7723, 8075, 8423, 8765
        .hword  9102, 9434, 9759, 10079, 10393, 10701, 11002, 11297
        .hword  11585, 11866, 12139, 12406, 12665, 12916, 13159, 13395
        .hword  13622, 13842, 14053, 14255, 14449, 14634, 14810, 14978
        .hword  15136, 15286, 15426, 15557, 15678, 15790, 15892, 15985
        .hword  16069, 16142, 16206, 16260, 16305, 16339, 16364, 16379
midi_top:
        .word   0x80000000, 0x879C7C97, 0x8FACD61E, 0x9837F052
        .word   0xA14517CC, 0xAADC0848, 0xB504F334, 0xBFC886BB
        .word   0xCB2FF52A, 0xD744FCCB, 0xE411F03A, 0xF1A1BF39

@ More of the sound driver's entries. From 0x2414 to the next of them the
@ image is zero, which a call to 0x2425 (the word Init leaves at +0x38 of
@ the sound area) slides down as Thumb `lsl r0, r0, #0`.
        trap_at 0x23B0
        trap_at 0x23C6
        trap_at 0x23E6
        trap_at 0x2412                  @ lr 0x2413
        .irp    entry, 0x2628, 0x2664, 0x26CE, 0x26EE, 0x2708, 0x271C, 0x274A, 0x2754, 0x2768, 0x277A
        trap_at \entry
        .endr
        .irp    entry, 0x27A8, 0x27BA, 0x27CE, 0x27E2, 0x27F4, 0x2804, 0x280E, 0x281E, 0x2836, 0x284A
        trap_at \entry
        .endr

@ ---------------------------------------------------------------------------
@ Function table, indexed by the comment byte unmasked. The numbers left
@ at swi_none are answered in Nim before the exception is taken
@ (hle_bios.nim hle_takes).

        .org    SWI_TABLE
swi_table:
        .word   swi_none                @ 00 SoftReset
        .word   register_ram_reset      @ 01 RegisterRamReset
        .word   halt                    @ 02 Halt
        .word   swi_none                @ 03 Stop
        .word   intr_wait               @ 04 IntrWait
        .word   vblank_intr_wait        @ 05 VBlankIntrWait
        .word   div                     @ 06 Div
        .word   div_arm                 @ 07 DivArm
        .word   sqrt                    @ 08 Sqrt
        .word   arctan                  @ 09 ArcTan
        .word   arctan2                 @ 0A ArcTan2
        .word   cpu_set                 @ 0B CpuSet
        .word   cpu_fast_set            @ 0C CpuFastSet
        .word   checksum                @ 0D GetBiosChecksum
        .word   bg_affine_set           @ 0E BgAffineSet
        .word   obj_affine_set          @ 0F ObjAffineSet
        .word   bit_unpack              @ 10 BitUnPack
        .word   lz77_wram               @ 11 LZ77UnCompWram
        .word   lz77_vram               @ 12 LZ77UnCompVram
        .word   huff                    @ 13 HuffUnComp
        .word   rl_wram                 @ 14 RLUnCompWram
        .word   rl_vram                 @ 15 RLUnCompVram
        .word   diff8_wram              @ 16 Diff8bitUnFilterWram
        .word   diff8_vram              @ 17 Diff8bitUnFilterVram
        .word   diff16                  @ 18 Diff16bitUnFilter
        .word   sound_bias              @ 19 SoundBias
        .word   swi_none, swi_none, swi_none, swi_none, swi_none  @ 1A-1E sound driver
        .word   midi_key_to_freq        @ 1F MidiKey2Freq
        .rept   256 - (. - swi_table) / 4
        .word   swi_none
        .endr

        .org    0x3000

@ ---------------------------------------------------------------------------
@ BitUnPack (0x10): r2 = info block: source length (halfword), source
@ unit width, destination unit width (bytes), offset word with bit 31
@ "add to zero units too". Units come from each source byte low bits
@ first, get the offset when nonzero (or always, with the flag), and are
@ ORed unmasked into a word that is stored when 32 bits are filled. The
@ offset is kept on the stack, above sp. r3 = the fill of the last word.
@ Call time 115 + 13 a byte + 22 a unit + 2 an offset added + 2 a word;
@ 91 for a rejected source or length 0.

bit_unpack:
        stmfd   sp!, {r4-r11, lr}
        sub     sp, sp, #8
        ldrh    r12, [r2]
        cmp     r12, #0
        addne   r4, r0, r12
        tstne   r4, #0x0E000000
        tstne   r0, #0x0E000000
        pad     7
        beq     bu_out
        ldrb    r4, [r2, #2]            @ source unit width
        ldr     r5, [r2, #4]            @ offset
        ldr     r6, [r2, #4]            @ and its flag
        ldrb    r7, [r2, #3]            @ destination unit width
        bic     r5, r5, #0x80000000
        str     r5, [sp]
        and     r6, r6, #0x80000000
        mov     r8, #1
        mov     r8, r8, lsl r4
        sub     r8, r8, #1              @ unit mask
        mov     r9, #0                  @ output word
        mov     r3, #0                  @ its fill in bits
        pad     6
bu_byte:
        ldrb    r10, [r0], #1
        mov     r11, #0
bu_unit:
        and     r2, r10, r8
        mov     r10, r10, lsr r4
        orrs    lr, r2, r6              @ nonzero unit, or every unit
        ldrne   lr, [sp]
        addne   r2, r2, lr
        orr     r9, r9, r2, lsl r3
        add     r3, r3, r7
        cmp     r3, #32
        blo     1f
        str     r9, [r1], #4
        mov     r9, #0
        mov     r3, #0
1:      pad     4
        add     r11, r11, r4
        cmp     r11, #8
        blo     bu_unit
        pad     7
        subs    r12, r12, #1
        bne     bu_byte
bu_out: add     sp, sp, #8
        ldmfd   sp!, {r4-r11, lr}
        bx      lr

@ ---------------------------------------------------------------------------
@ HuffUnComp (0x13): header bits 0-3 the symbol size, bits 8-31 the
@ output size; then the tree-size byte, the tree (root at +5) and the
@ bitstream in 32-bit words, bit 31 first. A node byte holds an offset to
@ its two children (bits 0-5) and an end flag for each (bit 7 for the 0
@ bit's child, bit 6 for the 1 bit's); a flagged child is a data byte.
@ Symbols enter the output word from the top; it is stored every
@ (size & 7) + 4 symbols, and the count is tested after each store. The
@ root's address is kept on the stack, above sp, where an interrupt
@ handler's pushes leave it alone. r3 = the last word stored. Call time
@ 111 + 10 a bitstream word + 27 a bit + 15 a symbol + 1 a word stored;
@ 114 for size 0, 90 for a rejected source.

huff:
        stmfd   sp!, {r4-r11, lr}
        sub     sp, sp, #8
        tst     r0, #0x0E000000
        beq     hf_reject
        ldrb    r2, [r0]                @ symbol size
        ldr     r12, [r0]               @ header
        ldrb    r3, [r0, #4]            @ tree size
        and     r2, r2, #15
        mov     r12, r12, lsr #8
        add     r7, r0, #5              @ root node
        str     r7, [sp]
        add     r3, r3, #1
        add     r0, r0, r3, lsl #1
        add     r0, r0, #4              @ bitstream
        rsb     r3, r2, #32
        and     r11, r2, #7
        add     r11, r11, #4            @ symbols to a word
        mov     r10, r11
        mov     r9, #0                  @ output word
        pad     11
        cmp     r12, #0
        ble     hf_done
        pad     8
hf_word:
        ldr     r4, [r0], #4
        mov     r5, #32
        pad     5
hf_bit:
        ldrb    r6, [r7]                @ node: offset to its children
        ldrb    r8, [r7]                @ node: their end flags
        and     r6, r6, #0x3F
        bic     r7, r7, #1
        add     r7, r7, r6, lsl #1
        add     r7, r7, #2
        movs    r4, r4, lsl #1
        addcs   r7, r7, #1
        movcs   r8, r8, lsl #1
        tst     r8, #0x80
        beq     1f
        ldrb    r6, [r7]                @ data
        ldr     r7, [sp]                @ back to the root
        mov     r9, r9, lsr r2
        orr     r9, r9, r6, lsl r3
        pad     2
        subs    r10, r10, #1
        streq   r9, [r1], #4
        moveq   r10, r11
        subseq  r12, r12, #4
        ble     hf_done
1:      pad     6
        subs    r5, r5, #1
        bne     hf_bit
        b       hf_word
hf_done:
        mov     r3, r9
hf_out: add     sp, sp, #8
        ldmfd   sp!, {r4-r11, lr}
        bx      lr
hf_reject:
        pad     9
        b       hf_out

@ ---------------------------------------------------------------------------
@ RegisterRamReset as builds of save-state revision 13 first ran it, with
@ a nine-word frame and the zeros in registers. Nothing calls it: only a
@ state saved inside such a call returns here, and finishes it.

@ r1 = address, r2 = blocks of 8 zero words (r3-r10 are zero). 65 + 13 a
@ block with the call.
rr13_zero:
        spin    15
        pad     2
1:      stmia   r1!, {r3-r10}
        subs    r2, r2, #1
        bne     1b
        bx      lr

rr13_reset:
        stmfd   sp!, {r4-r11, lr}
        mov     r11, r0
        mov     r0, #IO
        mov     r3, #0
        mov     r4, #0
        mov     r5, #0
        mov     r6, #0
        mov     r7, #0
        mov     r8, #0
        mov     r9, #0
        mov     r10, #0
        mov     r2, #0x80
        strh    r2, [r0]                @ DISPCNT: forced blank
        tst     r11, #0x80
        beq     rr13_serial
        add     r1, r0, #0x200          @ interrupt control, WAITCNT
        mov     r2, #1
        bl      rr13_zero
        mvn     r2, #0
        add     r1, r0, #0x200
        strh    r2, [r1, #2]            @ IF: acknowledge everything
        add     r1, r0, #0x400
        mov     r2, #0xFF
        strb    r2, [r1, #0x10]
        add     r1, r0, #4              @ DISPSTAT, backgrounds
        mov     r2, #1
        bl      rr13_zero
        add     r1, r0, #0x20           @ affine, windows, blending
        mov     r2, #2
        bl      rr13_zero
        spin    3                       @ the timers stop 241 cycles into
        pad     3                       @ this group (PeterLemon BIOS)
        add     r1, r0, #0xB0           @ DMA, timers
        mov     r2, #3
        bl      rr13_zero
        str     r3, [r0, #0x130]        @ KEYINPUT, KEYCNT
        mov     r2, #0x100              @ affine pa and pd back to 1.0
        strh    r2, [r0, #0x20]
        strh    r2, [r0, #0x30]
        strh    r2, [r0, #0x26]
        strh    r2, [r0, #0x36]
        spin    5
        pad     1
rr13_serial:
        add     r1, r0, #0x110
        tst     r11, #0x20
        movne   r2, #1
        blne    rr13_zero
        mov     r2, #0x8000             @ RCNT: general purpose; without the
        strh    r2, [r1, #4]            @ clear these two land 0x20 lower
        mov     r2, #7
        strb    r2, [r1, #0x10]
        tst     r11, #0x20
        addne   r1, r1, #0x10
        movne   r2, #1
        blne    rr13_zero
        tst     r11, #0x40
        beq     rr13_memory
        strb    r3, [r0, #0x84]         @ SOUNDCNT_X: master off, then on
        mov     r2, #0x80
        strb    r2, [r0, #0x84]
        mov     r2, #0x88000000
        orr     r2, r2, #0x000E0000
        str     r2, [r0, #0x80]         @ SOUNDCNT_L/H
        ldrh    r2, [r0, #SOUNDBIAS]
        mov     r2, r2, lsl #22
        mov     r2, r2, lsr #22
        strh    r2, [r0, #SOUNDBIAS]    @ keep only the bias level
        mov     r2, #0x70
        strb    r2, [r0, #0x70]         @ wave RAM: one bank, then the other
        add     r1, r0, #0x90
        mov     r2, #1
        bl      rr13_zero
        strb    r3, [r0, #0x70]
        add     r1, r0, #0x90
        mov     r2, #1
        bl      rr13_zero
        strb    r3, [r0, #0x84]
        spin    5
        pad     3
rr13_memory:
        mov     r1, #0x02000000
        tst     r11, #0x01
        movne   r2, #0x2000
        blne    rr13_zero
        mov     r1, #0x06000000
        tst     r11, #0x08
        movne   r2, #0xC00
        blne    rr13_zero
        mov     r1, #0x07000000
        tst     r11, #0x10
        movne   r2, #0x20
        blne    rr13_zero
        mov     r1, #0x05000000
        tst     r11, #0x04
        movne   r2, #0x20
        blne    rr13_zero
        mov     r1, #0x03000000
        tst     r11, #0x02
        movne   r2, #0x3F0
        blne    rr13_zero
        spin    14
        pad     3
        ldmfd   sp!, {r4-r11, lr}
        mov     r3, #0x170
        b       swi_return

@ ---------------------------------------------------------------------------
@ RegisterRamReset (0x01): r0 = flags (GBATEK): bit 0 EWRAM, 1 IWRAM but
@ its top 0x200 bytes, 2 palette, 3 VRAM, 4 OAM, 5 serial registers, 6
@ sound registers, 7 the other registers. Below its five-word frame the
@ routine keeps a zero word, and every area is cleared as a CpuFastSet
@ fill from that word: eight registers saved on the stack, the word read,
@ 8-word block stores 13 cycles apart, the registers loaded back. On
@ return r3 = 0x170, r1 = 0x03007E00 after the IWRAM clear and 0x03000000
@ without, and r0 = the zero word's address, or 0x100 after bit 7 alone,
@ or as the caller passed it when bits 0-7 are all clear (the bits above
@ select nothing). Call time 186, + 410 for bit 7, 154 for bit 5, 203 for
@ bit 6, and 64 + 13 a block for each memory area (mGBA suite "Misc",
@ PeterLemon BIOSRegisterRamReset).
@
@ r11 holds the flags, r12 the I/O base and r3 zero. A fill returns
@ through a register copy of its return address, and the routine's own
@ return is the dispatcher's by address: a stack inside the memory
@ cleared comes back as zeros without leading the return astray.

@ as `spin`, counting in \reg
        .macro  spin_in reg, n
        mov     \reg, #\n
78:     subs    \reg, \reg, #1
        bne     78b
        .endm

@ r1 = address, r2 = blocks. 65 + 13 a block with the call. Leaves r0 at
@ the zero word, r1 past the last block and r3 zero; r2 is not kept.
rr_zero:
        add     r0, r1, r2, lsl #5      @ where the area ends
        stmfd   sp!, {r4-r10, lr}
        mov     r2, lr
        spin_in r3, 7
        pad     2
        ldr     r3, [sp, #32]           @ the zero word, above the eight
        mov     r10, r3
        mov     r9, r3
        mov     r8, r3
        mov     r7, r3
        mov     r6, r3
        mov     r5, r3
        mov     r4, r3
1:      stmia   r1!, {r3-r10}
        cmp     r1, r0
        bne     1b
        ldmfd   sp!, {r4-r10, lr}
        mov     r0, sp
        bx      r2

register_ram_reset:
        stmfd   sp!, {r4-r7, lr}
        mov     r11, r0
        mov     r3, #0
        str     r3, [sp, #-4]!          @ the zero word
        mov     r12, #IO
        mov     r2, #0x80
        pad     9
        strh    r2, [r12]               @ DISPCNT: forced blank
        tst     r11, #0x80
        beq     rr_serial
        add     r1, r12, #0x200         @ interrupt control, WAITCNT
        mov     r2, #1
        bl      rr_zero
        mvn     r2, #0
        add     r1, r12, #0x200
        strh    r2, [r1, #2]            @ IF: acknowledge everything
        add     r1, r12, #0x400
        mov     r2, #0xFF
        strb    r2, [r1, #0x10]
        add     r1, r12, #4             @ DISPSTAT, backgrounds
        mov     r2, #1
        bl      rr_zero
        add     r1, r12, #0x20          @ affine, windows, blending
        mov     r2, #2
        bl      rr_zero
        spin_in r2, 6                   @ the timers stop 241 cycles into
        pad     2                       @ this group (PeterLemon BIOS)
        add     r1, r12, #0xB0          @ DMA, timers
        mov     r2, #3
        bl      rr_zero
        str     r3, [r12, #0x130]       @ KEYINPUT, KEYCNT
        mov     r0, #0x100              @ affine pa and pd back to 1.0
        strh    r0, [r12, #0x20]
        strh    r0, [r12, #0x30]
        strh    r0, [r12, #0x26]
        strh    r0, [r12, #0x36]
        pad     9
rr_serial:
        add     r1, r12, #0x110
        tst     r11, #0x20
        movne   r2, #1
        blne    rr_zero
        mov     r2, #0x8000             @ RCNT: general purpose; without the
        strh    r2, [r1, #4]            @ clear these two land 0x20 lower
        mov     r2, #7
        strb    r2, [r1, #0x10]
        tst     r11, #0x20
        addne   r1, r1, #0x10
        movne   r2, #1
        blne    rr_zero
        tst     r11, #0x40
        beq     rr_memory
        strb    r3, [r12, #0x84]        @ SOUNDCNT_X: master off, then on
        mov     r2, #0x80
        strb    r2, [r12, #0x84]
        mov     r2, #0x88000000
        orr     r2, r2, #0x000E0000
        str     r2, [r12, #0x80]        @ SOUNDCNT_L/H
        ldrh    r2, [r12, #SOUNDBIAS]
        mov     r2, r2, lsl #22
        mov     r2, r2, lsr #22
        strh    r2, [r12, #SOUNDBIAS]   @ keep only the bias level
        mov     r2, #0x70
        strb    r2, [r12, #0x70]        @ wave RAM: one bank, then the other
        add     r1, r12, #0x90
        mov     r2, #1
        bl      rr_zero
        strb    r3, [r12, #0x70]
        add     r1, r12, #0x90
        mov     r2, #1
        bl      rr_zero
        strb    r3, [r12, #0x84]
        spin_in r2, 5
        pad     3
rr_memory:
        pad     11
        mov     r1, #0x02000000
        tst     r11, #0x01
        movne   r2, #0x2000
        blne    rr_zero
        mov     r1, #0x06000000
        tst     r11, #0x08
        movne   r2, #0xC00
        blne    rr_zero
        mov     r1, #0x07000000
        tst     r11, #0x10
        movne   r2, #0x20
        blne    rr_zero
        mov     r1, #0x05000000
        tst     r11, #0x04
        movne   r2, #0x20
        blne    rr_zero
        mov     r1, #0x03000000
        tst     r11, #0x02
        movne   r2, #0x3F0
        blne    rr_zero
        spin_in r2, 12
        pad     3
        add     sp, sp, #4
        ldmfd   sp!, {r4-r7, lr}
        mov     r3, #0x170
        b       swi_return

@ ---------------------------------------------------------------------------
@ SoundGetJumpList (0x2A) copies these 36 words to [r0]. A game also
@ holds the table's own address: SoundDriverInit leaves it at +0x34 of
@ the sound area.

        .org    0x3738
sound_jump_list:
        .word   0x2665, 0x26CF, 0x26EF, 0x2709, 0x271D, 0x2665
        .word   0x2665, 0x2665, 0x2665, 0x274B, 0x2755, 0x2769
        .word   0x277B, 0x27A9, 0x27BB, 0x27CF, 0x27E3, 0x27F5
        .word   0x2805, 0x280F, 0x281F, 0x2665, 0x2665, 0x2837
        .word   0x2665, 0x2665, 0x2665, 0x284B, 0x2665, 0x2629
        .word   0x170B, 0x23E7, 0x1535, 0x159D, 0x23C7, 0x23B1

@ ---------------------------------------------------------------------------
@ Where the sound driver's Nim routines wait as guest code (hle_sound.nim
@ sd_delay, sd_poll): a count-down of r8, and a poll of VCOUNT for line
@ 159, each closed by a trap back into the HLE.

        .org    0x3900
sd_delay_loop:
        subs    r8, r8, #1
        bne     sd_delay_loop
        swi     0

        .org    0x3910
sd_poll_loop:
        ldrh    r1, [r0, #6]            @ VCOUNT
        cmp     r1, #159
        beq     2f
1:      ldrh    r1, [r0, #6]
        cmp     r1, #159
        bne     1b
2:      swi     0                       @ 0x3928

        dead    0x3A00, 0x4000
