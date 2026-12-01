@ Old-save-state fixture ROM. MODE 0: a VBlankIntrWait loop. MODE 1: a Halt
@ loop. MODE 2: back-to-back LZ77UnCompWram calls of 64 KB each (about four
@ and a half frames a call). The backdrop colour counts loop passes.
@   arm-none-eabi-as -march=armv4t --defsym MODE=n -o o.o oldstate.s
@   arm-none-eabi-ld -Ttext=0x08000000 -e _start -o o.elf o.o
@   arm-none-eabi-objcopy -O binary o.elf oldstate-n.gba
    .arm
    .text
    .global _start
_start:
    b   main
    .space 0xC0 - 4
main:
    mov r0, #0x04000000
    ldr r1, =irq
    str r1, [r0, #-4]           @ user handler, 0x03007FFC
    mov r1, #8
    strh r1, [r0, #4]           @ DISPSTAT: V-blank interrupt
    add r2, r0, #0x200
    mov r1, #1
    strh r1, [r2]               @ IE: V-blank
    strh r1, [r2, #8]           @ IME
    mov r1, #0
    strh r1, [r0]               @ DISPCNT: backdrop only
    mov r4, #0
loop:
.if MODE == 0
    swi 0x050000
.endif
.if MODE == 1
    swi 0x020000
.endif
.if MODE == 2
    ldr r0, =blob
    mov r1, #0x02000000
    swi 0x110000
.endif
    add r4, r4, #1
    mov r1, #0x05000000
    strh r4, [r1]               @ backdrop colour
    b   loop

irq:
    mov r0, #0x04000000
    add r0, r0, #0x200
    ldrh r1, [r0, #2]           @ IF
    strh r1, [r0, #2]
    ldr r2, =0x03007FF8
    ldrh r3, [r2]
    orr r3, r3, r1
    strh r3, [r2]
    bx  lr
    .pool
.if MODE == 2
    .balign 4
blob:
    .word 0x01000010            @ LZ77, 0x10000 bytes, literals only
    .rept 8192
    .byte 0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88
    .endr
.endif
