@ payload: a parked interrupt is released by a register write. How many
@ cycles later is it taken, and is that a count of cycles or of instructions?
@
@ gbaedge IRQWIN / IRQWIN2 / IRQWIN3 answered this from the cartridge, where
@ every instruction behind the store costs 6-8 cycles and a wait state can
@ hide the edge. Here the store and what follows it run with no wait states
@ (IWRAM), then with two (EWRAM), so the gate is read in single cycles.
@
@ A TM0 overflow is parked in IF with the gate shut and TM0 stopped; TM1 is
@ started; then a generated run executes: the gate's store, k one-cycle
@ NOPs, and a tail of one instruction repeated. The handler reads TM1 as
@ its first act and keeps the address the interrupt came back to.
@
@   r0 bits 0..3   k NOPs behind the store (0..15)
@      bits 4..6   the tail: 0 NOPs, 1 `ldr` from IWRAM (1 fetch + 2),
@                  2 `ldrb; cmp; beq` back to the ldrb (a C wait loop),
@                  3 `mul` with four internal cycles (ARM only),
@                  4 `b` to the next instruction, 5 `str` to IWRAM
@      bit  7      Thumb
@      bits 8..9   the gate: 0 IME 0->1, 1 IE unmasked with IME set,
@                  2 `msr` clearing CPSR.I (ARM only)
@      bit  10     the run is in EWRAM
@ answer: bits 0..15 TM1 at the handler; bits 16..31 how many instructions
@ behind the store had run (0xFFFF: the interrupt was never taken).
    .include "probe.inc"
    .equ EWRAM_RUN, 0x02020000
    .equ TAIL_REPS, 24
    .arm
    .text
    .global _start
_start:
    probe_enter
    probe_set_handler handler
    mov r0, #0
    str r0, [r12, #32]             @ the wait loop's flag
    str r0, [r12, #40]             @ the return address
    mvn r0, #0
    str r0, [r12, #44]             @ the handler's TM1

    @ r6 = where the run goes, r1 = the template table for its instruction set
    ldr r6, =iwram_run
    tst r9, #0x400
    ldrne r6, =EWRAM_RUN
    str r6, [r12, #48]
    ldr r7, =arm_templates
    tst r9, #0x80
    ldrne r7, =thumb_templates
    mov r3, r6                     @ r3 = the write pointer
    and r0, r9, #0x300             @ the gate's store
    mov r0, r0, lsr #8
    bl emit
    and r2, r9, #0x0F              @ k NOPs
1:  subs r2, r2, #1
    movpl r0, #3
    blpl emit
    bpl 1b
    mov r2, #TAIL_REPS             @ the tail
2:  and r0, r9, #0x70
    mov r0, r0, lsr #4
    add r0, r0, #3
    bl emit
    subs r2, r2, #1
    bne 2b
    mov r0, #9                     @ the way out if nothing is taken
    bl emit

    ldr r2, =0x12345678            @ a multiplier of four significant bytes
    add r3, r12, #32               @ the flag, by a register Thumb can use
    adr r7, not_taken
    tst r9, #0x80
    orrne r6, r6, #1
    probe_park 50

    @ the gate is shut: IME for gate 0, IE for gate 1, CPSR.I for gate 2
    mvn r0, #0
    strh r0, [r5, #2]
    and r1, r9, #0x300
    cmp r1, #0x100
    mov r0, #0x08                  @ TM0 in IE, except where IE is the gate
    moveq r0, #0
    strh r0, [r5]
    cmp r1, #0x200
    mrseq r0, cpsr
    orreq r0, r0, #0x80
    msreq cpsr_c, r0
    cmp r1, #0
    movne r0, #1
    strneh r0, [r5, #8]
    ldr r0, =0x00C0FFFF            @ TM0 overflows at once and is parked in IF
    str r0, [r10]
    .rept 16
    mov r0, r0
    .endr
    mov r0, #0
    str r0, [r10]
    cmp r1, #0x100                 @ r0 = what the gate's store writes
    moveq r0, #0x08
    movlo r0, #1
    mrshi r0, cpsr
    bichi r0, r0, #0x80
    mov r1, #0
    str r11, [r10, #4]             @ TM1 runs from here
    bx r6

not_taken:
    mvn r1, #0
    str r1, [r12, #40]
taken:
    mrs r0, cpsr
    bic r0, r0, #0x80
    msr cpsr_c, r0
    ldr r0, [r12, #44]
    mov r0, r0, lsl #16
    mov r0, r0, lsr #16
    ldr r1, [r12, #40]
    cmn r1, #1
    beq 5f
    ldr r2, [r12, #48]             @ instructions behind the store
    sub r1, r1, #4
    sub r1, r1, r2
    tst r9, #0x80
    moveq r1, r1, lsr #2
    movne r1, r1, lsr #1
    sub r1, r1, #1
5:
    orr r0, r0, r1, lsl #16
    probe_leave

@ r0 = a template's number: its halfwords go to [r3]. r1 is scratch.
emit:
    add r0, r7, r0, lsl #3
    ldr r1, [r0, #4]               @ how many halfwords
    ldr r0, [r0]
3:  ldrh r10, [r0], #2
    strh r10, [r3], #2
    subs r1, r1, #1
    bne 3b
    ldr r10, =0x04000100
    bx lr

@ Called by the BIOS's dispatcher, which has pushed r0-r3, r12 and lr.
handler:
    mov r0, #0x04000000
    add r1, r0, #0x100
    ldrh r1, [r1, #4]              @ TM1, first thing
    ldr r2, =probe_vars
    str r1, [r2, #44]
    ldr r1, [sp, #20]
    str r1, [r2, #40]
    mov r1, #1
    str r1, [r2, #32]
    mrs r1, spsr                   @ back to `taken`, in ARM state
    bic r1, r1, #0x20
    msr spsr_c, r1
    adr r1, taken
    add r1, r1, #4
    str r1, [sp, #20]
    add r0, r0, #0x200
    mvn r1, #0
    strh r1, [r0, #2]
    bx lr
    .ltorg

    .macro template from, to
    .word \from, (\to - \from) / 2
    .endm

a_ime:  strh r0, [r5, #8]
a_ie:   strh r0, [r5]
a_msr:  msr cpsr_c, r0
a_nop:  mov r0, r0
a_ldr:  ldr r1, [r3, #4]
a_loop: ldrb r1, [r3]
        cmp r1, #0
        beq a_loop
a_mul:  mul r1, r3, r2
a_b:    b a_str
a_str:  str r1, [r3, #4]
a_out:  bx r7
a_end:
    .thumb
t_ime:  strh r0, [r5, #8]
t_ie:   strh r0, [r5]
t_nop:  mov r8, r8
t_ldr:  ldr r1, [r3, #4]
t_loop: ldrb r1, [r3]
        cmp r1, #0
        beq t_loop
t_b:    b t_str
t_str:  str r1, [r3, #4]
t_out:  bx r7
t_end:
    .arm
    .align 2
arm_templates:
    template a_ime, a_ie
    template a_ie, a_msr
    template a_msr, a_nop
    template a_nop, a_ldr
    template a_ldr, a_loop
    template a_loop, a_mul
    template a_mul, a_b
    template a_b, a_str
    template a_str, a_out
    template a_out, a_end
thumb_templates:
    template t_ime, t_ie
    template t_ie, t_nop
    template t_ie, t_nop           @ no msr in Thumb: the IE gate again
    template t_nop, t_ldr
    template t_ldr, t_loop
    template t_loop, t_b
    template t_nop, t_ldr          @ no fixed-length multiply: NOPs
    template t_b, t_str
    template t_str, t_out
    template t_out, t_end
    .align 2
    probe_data
iwram_run:
    .space 4 * (1 + 15 + 3 * TAIL_REPS + 1)
