@ payload: a DMA writes HALTCNT while the CPU is inside a BIOS call. Where
@ does the CPU stop, and what does it still owe when the wake comes?
@
@ nba-emu hw-test haltcnt has one such number (CpuSet stores DMA0's control,
@ the burst writes 04000300, a timer wakes the halt: 4154 on a console), and
@ one number cannot say whether the interrupted instruction finishes before
@ the halt, after the wake, or is paid twice. HALTCNT answers only while r15
@ is in the BIOS, so the burst has to land in a BIOS call:
@
@ A (bit 4 clear) the test's own shape: CpuSet's store enables an immediate
@   DMA0, which lands a fixed distance into the copy loop. Bits 8..10 pick
@   the loop and how much of it is left: 16-bit, 2 / 3 / 4 units (0..2; 0 is
@   the test), then 32-bit, 1 / 2 / 3 units (3..5). TM2 wakes it 4096
@   cycles after it starts.
@ B (bit 4 set) an H-blank DMA0 armed before the call lands in a 128-word
@   CpuSet copy (IWRAM to IWRAM; bit 5: EWRAM to EWRAM) on a cycle the sled
@   chooses: k + 1 NOPs before the `swi` walk it through the loop's
@   instructions. TM2 wakes it 2400 cycles after it starts.
@
@   r0 bits 0..3   k
@      bit  6      the burst stops TM1 instead: no halt, and TM1 is when it
@                  wrote
@      bit  7      no DMA at all
@ answer: bits 16..31 TM0 in the first instruction after the call; bits
@ 0..15 TM1 there. With D the burst's write (bit 6) and T0 the return with
@ no halt (bit 6), a halted cell's T - 2400 (4096) + D - T0 is what the wake
@ cost beyond the work the CPU had left at D.
    .include "probe.inc"
    .equ EWRAM_BUF, 0x02020000
    .arm
    .text
    .global _start
_start:
    probe_enter
    mov r0, #0
    str r0, [r12, #32]             @ the burst's source: a zero halfword
    str r0, [r10, #8]
    add r0, r12, #32
    str r0, [r8]
    ldr r0, =0x04000300
    tst r9, #0x40
    ldrne r0, =0x04000106
    str r0, [r8, #4]
    tst r9, #0x10
    bne hblank

    ldr r0, =0x80000001            @ what CpuSet stores: on, 16-bit, one unit
    tst r9, #0x80
    bicne r0, r0, #0x80000000
    str r0, [r12, #36]
    mov r0, #0
    str r0, [r12, #40]
    str r0, [r12, #44]
    and r3, r9, #0x700
    adr r1, counts
    ldr r2, [r1, r3, lsr #6]
    add r7, r12, #36
    add r1, r8, #8
    mov r3, #0
    ldr r6, =0x00C0F000
    b go
counts:
    .word 2, 3, 4, 0x04000001, 0x04000002, 0x04000003, 2, 2

hblank:
    ldr r2, =0x04000080
    ldr r7, =iwram_buf
    tst r9, #0x20
    ldrne r7, =EWRAM_BUF
    add r1, r7, #0x200
    ldr r3, =0xA1400001            @ H-blank, 16-bit, one unit, no repeat
    tst r9, #0x80
    movne r3, #0
    ldr r6, =0x00C0F6A0

go:
    probe_park 50
    probe_timers_start
    mvn r0, #0
    strh r0, [r5, #2]
    mov r0, #0x20
    strh r0, [r5]                  @ only TM2 wakes a halt
    str r6, [r10, #8]
    str r3, [r8, #8]
    probe_spin 100
    probe_sled
    mov r0, r7
    swi 0x0B0000
    ldrh r1, [r10]                 @ T
    ldrh r2, [r10, #4]
    orr r0, r2, r1, lsl #16
    mov r1, #0
    str r1, [r10, #8]
    probe_leave
    probe_data
iwram_buf:
    .space 0x400
