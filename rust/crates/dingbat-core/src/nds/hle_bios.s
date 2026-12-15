@ dingbat's synthesized DS BIOS: the guest-visible half of the HLE BIOS
@ (hle_bios.nim is the other half). Assembled once per CPU:
@
@   ARM9 (--defsym ARM9=1, -march=armv5te): 4 KB image at 0xFFFF0000
@   ARM7 (--defsym ARM9=0, -march=armv4t):  16 KB image at 0x00000000
@
@ tools/nds_hle_bios.sh assembles both and regenerates hle_bios_image.nim;
@ the emulator only ever sees those embedded bytes.
@
@ What lives here is what must run as guest code:
@ the exception vectors, the IRQ dispatcher, and the SWIs that block or
@ call back into the game (IntrWait, VBlankIntrWait, WaitByLoop and the
@ three ReadByCallback decompressors). Every other SWI is answered in Nim by
@ the CPU's swi_hook before the SWI vector is taken.

        .syntax unified
        .arm
        .text

        .if ARM9
        .equ DEBUG_VECTOR, 0x027FFD9C     @ debug handler; its stack below
        .else
        .equ DEBUG_VECTOR, 0x0380FFDC
        .endif

@ ---------------------------------------------------------------------------
@ Exception vectors

        .global _start
_start:
        b       exception           @ 0x00 reset (only by a stray jump)
        b       exception           @ 0x04 undefined instruction
        b       swi_entry           @ 0x08 SWI
        b       exception           @ 0x0C prefetch abort / BKPT
        b       exception           @ 0x10 data abort
        b       exception           @ 0x14 reserved
        b       irq_entry           @ 0x18 IRQ
        b       exception           @ 0x1C FIQ

        .if ARM9
@ 0x20: the cartridge logo. The ARM9 BIOS holds the 156-byte logo here
@ (Pokemon Mystery Dungeon copies FFFF0024h onwards and its picture
@ depends on the bytes; docs/nds/commercial.md); the image leaves room and
@ boot.nim copies the loaded card's header 0C0h-15Bh in, so no logo byte
@ is in the repository.
logo:
        .space  0x9C
        .endif

@ ---------------------------------------------------------------------------
@ IRQ entry (GBATEK "DS Interrupts", and "GBA Interrupt Control" for the
@ shape): r0-r3, r12 and lr go on the IRQ stack and the user handler is
@ called in IRQ mode with every other register and the flags as the
@ interrupted code left them (tests/nds_hle_bios_test.nim, "IRQ entry").
@
@ ARM7: handler pointer at 0x0380FFFC, read through its mirror just below
@ the I/O area (0x03FFFFFC), so r0 = 0x04000000 is all the entry needs.
@ ARM9: handler pointer at DTCM+0x3FFC, wherever CP15 has the DTCM;
@ r0 = DTCM+0x4000. Loading pc interworks on the ARM9 alone, so only
@ there may the pointer name a Thumb handler.

irq_entry:
        stmfd   sp!, {r0-r3, r12, lr}
        .if ARM9
        mrc     p15, 0, r0, c9, c1, 0   @ DTCM base | size
        mov     r0, r0, lsr #12
        mov     r0, r0, lsl #12
        add     r0, r0, #0x4000
        .else
        mov     r0, #0x04000000
        .endif
        adr     lr, irq_return
        ldr     pc, [r0, #-4]
irq_return:
        ldmfd   sp!, {r0-r3, r12, lr}
        subs    pc, lr, #4

@ ---------------------------------------------------------------------------
@ Undefined instruction, aborts, FIQ, reset: GBATEK's debug handler
@ contract. The vector word doubles as the top of a debug stack; the
@ handler finds spsr, r12 and lr (the faulting return address) below it.
@ With no handler installed the CPU parks here.

exception:
        .if ARM9
        mrc     p15, 0, sp, c1, c0, 0   @ protection unit off, so the debug
        bic     sp, sp, #1              @ stack is reachable whatever the
        mcr     p15, 0, sp, c1, c0, 0   @ game's regions say
        .endif
        ldr     sp, =DEBUG_VECTOR
        stmfd   sp!, {r12, lr}
        mrs     r12, spsr
        stmfd   sp!, {r12}
        ldr     r12, =DEBUG_VECTOR
        ldr     r12, [r12]
        cmp     r12, #0
        movne   lr, pc
        bxne    r12
park:
        b       park

@ ---------------------------------------------------------------------------
@ SWI dispatcher, reached only for the SWIs the Nim hook routes here
@ (GBATEK "BIOS Functions"). The routine runs in System mode on the
@ caller's stack, with the caller's IRQ disable bit and FIQs enabled
@ whatever the caller had, and may use r0-r3, r12 and lr; r0, r1 and r3 are
@ its results.
@
@ Left on the stacks (tests/nds_hle_bios_test.nim, "SWI frame"):
@   SVC stack:      spsr, r11, r12, return address   (sp_svc - 16 .. - 4)
@   caller's stack: r2, lr                           (sp - 8, sp - 4)
@ An IRQ handler entered meanwhile finds sp_svc 16 down and lr_svc still
@ the return address.
@
@ The number is one byte at lr - 2 whatever the caller's state: bits 16-23
@ of an ARM swi, bits 0-7 of a Thumb one. swi_table is indexed by its low
@ five bits.

swi_entry:
        sub     sp, sp, #16             @ the SVC frame, filled word by word
        str     lr, [sp, #12]
        str     r12, [sp, #8]
        str     r11, [sp, #4]
        mrs     r11, spsr
        str     r11, [sp]
        mov     r12, lr                 @ lr_svc is out of reach in System mode
        tst     r11, #0x80              @ the caller's I
        msreq   cpsr_c, #0x1F           @ System mode, IRQs on, FIQs on
        msrne   cpsr_c, #0x9F           @ System mode, IRQs off, FIQs on
        str     lr, [sp, #-4]
        str     r2, [sp, #-8]!
        ldrb    r12, [r12, #-2]         @ the number
        adr     r11, swi_table
        and     r12, r12, #0x1F
        adr     lr, swi_leave
        ldr     pc, [r11, r12, lsl #2]  @ the routines are ARM code
swi_leave:
        ldr     r2, [sp], #4
        ldr     lr, [sp], #4
        msr     cpsr_c, #0x93           @ Supervisor, IRQs off: spsr is live now
        ldr     r12, [sp], #4
        msr     spsr_cxsf, r12
        ldmfd   sp!, {r11, r12, pc}^    @ and the caller's status with the pc

swi_table:
        .word   swi_none                @ 00 SoftReset (Nim)
        .word   swi_none                @ 01
        .word   swi_none                @ 02
        .word   wait_by_loop            @ 03 WaitByLoop
        .word   intr_wait               @ 04 IntrWait
        .word   vblank_intr_wait        @ 05 VBlankIntrWait
        .word   swi_none, swi_none      @ 06-07
        .word   swi_none, swi_none      @ 08-09
        .word   swi_none, swi_none      @ 0A-0B
        .word   swi_none, swi_none      @ 0C-0D
        .word   swi_none, swi_none      @ 0E-0F
        .word   swi_none, swi_none      @ 10-11
        .word   lz77_callback           @ 12 LZ77UnCompReadByCallbackWrite16bit
        .word   huff_callback           @ 13 HuffUnCompReadByCallback
        .word   swi_none                @ 14
        .word   rl_callback             @ 15 RLUnCompReadByCallbackWrite16bit
        .word   swi_none, swi_none      @ 16-17
        .word   swi_none, swi_none      @ 18-19
        .word   swi_none, swi_none      @ 1A-1B
        .word   swi_none, swi_none      @ 1C-1D
        .word   swi_none, swi_none      @ 1E-1F

swi_none:
        bx      lr

@ ---------------------------------------------------------------------------
@ WaitByLoop(r0): GBATEK's "SUB R0,1 / BGT" loop, run from the BIOS.

wait_by_loop:
        subs    r0, r0, #1
        bgt     wait_by_loop
        bx      lr

@ ---------------------------------------------------------------------------
@ IntrWait(r0 = discard old flags, r1 = flags to wait for), forcing IME=1
@ (GBATEK "BIOS Halt Functions"). The user IRQ handler ORs the IRQs it
@ served into the check word; a check takes the wanted bits out of it (IME
@ off around the read-modify-write) and the wait ends once a check found
@ any. Between checks the CPU halts and the IRQ is taken. Returns r0 = 1
@ with r1 still the flags.
@
@ ARM7: discard (r0 != 0) clears the wanted bits, then check, halt, check,
@ ... so with r0 = 0 a flag already set returns at once.
@ ARM9 (GBATEK: "No Discard (r0=0) doesn't work"): discard if r0 != 0, then
@ halt, check, halt, check... so it always waits for at least one IRQ. IME
@ is forced to 1 only by the checks: with r0 = 0 the first halt runs with
@ the caller's IME, and as the CP15 halt only ends on the IRQ line it never
@ ends if that is 0 (GBATEK "Halt": the opcode hangs if IME=0).
@
@ What a handler can see of the wait (tests/nds_hle_bios_test.nim,
@ "IntrWait frame"): wherever an IRQ can be taken r0 = 1, r2 = 0 and
@ r12 = 0x04000000, but for the ARM9's first halt with r0 = 0, which runs
@ on the caller's registers. The ARM7 keeps the caller's r3 and pushes lr
@ alone; the ARM9 pushes r4 and lr and holds DTCM+0x4000 in r3, which it
@ returns.

vblank_intr_wait:
        mov     r0, #1
        mov     r1, #1
intr_wait:
        .if ARM9
        stmfd   sp!, {r4, lr}
        cmp     r0, #0
        mcreq   p15, 0, r0, c7, c0, 4   @ r0 = 0: wait for interrupt first
        mrc     p15, 0, r3, c9, c1, 0   @ DTCM base | size
        mov     r3, r3, lsr #12
        mov     r3, r3, lsl #12
        add     r3, r3, #0x4000         @ check word at DTCM+0x3FF8
        mov     r12, #0x04000000
        mov     r2, #0
        mov     r0, #1
        beq     intr_wait_check         @ (the cmp's flags)
        bl      intr_check              @ discard the old flags, IME = 1
intr_wait_halt:
        mcr     p15, 0, r2, c7, c0, 4   @ wait for interrupt
intr_wait_check:
        bl      intr_check
        beq     intr_wait_halt
        ldmfd   sp!, {r4, lr}
        bx      lr

@ Take the wanted flags (r1) out of the check word; Z set when it held
@ none. IME = 0 around it, 1 after. Uses r4.
intr_check:
        str     r2, [r12, #0x208]       @ IME = 0
        ldr     r4, [r3, #-8]
        tst     r4, r1
        bicne   r4, r4, r1
        strne   r4, [r3, #-8]
        str     r0, [r12, #0x208]       @ IME = 1
        bx      lr
        .else
@ The check word, 0x0380FFF8, is reached through its mirror below the I/O
@ area, at r12 - 8. lr is the one scratch register.
        stmfd   sp!, {lr}
        mov     r12, #0x04000000
        cmp     r0, #0
        mov     r0, #1
        mov     r2, #0
        str     r0, [r12, #0x208]       @ IME = 1
        beq     intr_wait_check         @ (the cmp's flags)
        str     r2, [r12, #0x208]       @ IME = 0
        ldr     lr, [r12, #-8]
        bic     lr, lr, r1              @ discard the old flags
        str     lr, [r12, #-8]
        str     r0, [r12, #0x208]       @ IME = 1
intr_wait_check:
        str     r2, [r12, #0x208]       @ IME = 0
        ldr     lr, [r12, #-8]
        tst     lr, r1
        bicne   lr, lr, r1
        strne   lr, [r12, #-8]
        str     r0, [r12, #0x208]       @ IME = 1
        bne     intr_wait_done
        mov     lr, #0x80
        strb    lr, [r12, #0x301]       @ HALTCNT: halt
        b       intr_wait_check
intr_wait_done:
        ldmfd   sp!, {lr}
        bx      lr
        .endif

@ ---------------------------------------------------------------------------
@ ReadByCallback decompressors (GBATEK "NDS/DSi Decompression Callbacks").
@ r0 = source, r1 = destination, r2 = parameter for open (Huffman: a 0x200-
@ byte temp buffer), r3 = {open, close, get8, get16, get32}. The callbacks
@ may be ARM or Thumb. Returns the decompressed length, or the negative
@ code from open/close.
@
@ Shared register use: r4 source, r5 destination, r6 bytes still to
@ produce, r7 callback table, r9 output halfword being built; [sp] holds
@ the header word.

        .macro  callback offset
        ldr     r12, [r7, #\offset]
        mov     lr, pc
        bx      r12
        .endm

@ Open the stream: header in r0 and [sp], r6 = length. Called with the
@ routine's frame pushed; returns to the caller's caller on an error.
cb_open:
        mov     r4, r0
        mov     r5, r1
        mov     r7, r3
        mov     r8, lr
        callback 0
        mov     lr, r8
        cmp     r0, #0
        ldrlt   r1, [r7, #4]
        blt     cb_out                  @ rejected: return the code
        add     r4, r4, #4
        str     r0, [sp, #-8]!
        mov     r6, r0, lsr #8
        mov     r9, #0
        bx      lr

@ r0 = next source byte through get8
cb_get8:
        stmfd   sp!, {r1, lr}
        mov     r0, r4
        callback 8
        add     r4, r4, #1
        and     r0, r0, #0xFF
        ldmfd   sp!, {r1, lr}
        bx      lr

@ Output byte r0 through 16-bit writes: even bytes wait in r9, odd ones
@ complete the halfword. Uses r12 only.
cb_put8:
        tst     r5, #1
        moveq   r9, r0
        orrne   r9, r9, r0, lsl #8
        bicne   r12, r5, #1
        strhne  r9, [r12]
        add     r5, r5, #1
        sub     r6, r6, #1
        bx      lr

@ Done: close (if any), return the length or close's error. Like the
@ console's, r1 comes back holding the close pointer.
cb_finish:
        ldr     r1, [r7, #4]
        cmp     r1, #0
        beq     1f
        mov     r0, r4
        mov     lr, pc
        bx      r1
        ldr     r1, [r7, #4]
        cmp     r0, #0
        blt     2f
1:
        ldr     r0, [sp]
        mov     r0, r0, lsr #8
2:
        add     sp, sp, #8
cb_out:
        ldmfd   sp!, {r3-r11, lr}
        bx      lr

@ As in the ReadNormal forms, a token is always finished: the length is
@ only checked between tokens, so a back-reference or run may overrun it.

@ LZ77UnCompReadByCallbackWrite16bit. r8 = flag bits (current in bit 31),
@ r10 = blocks left under this flag byte, r11 = token byte 1.
lz77_callback:
        stmfd   sp!, {r3-r11, lr}
        bl      cb_open
lz77_flags:
        cmp     r6, #0
        ble     cb_finish
        bl      cb_get8
        mov     r8, r0, lsl #24
        mov     r10, #8
lz77_block:
        movs    r8, r8, lsl #1
        bcs     lz77_ref
        bl      cb_get8                 @ literal
        bl      cb_put8
        b       lz77_next
lz77_ref:
        bl      cb_get8
        mov     r11, r0
        bl      cb_get8
        orr     r2, r0, r11, lsl #8
        mov     r2, r2, lsl #20
        mov     r2, r2, lsr #20
        add     r2, r2, #1              @ distance back
        mov     r3, r11, lsr #4
        add     r3, r3, #3              @ length
lz77_copy:
        sub     r0, r5, r2              @ earlier output byte, read back
        bic     r1, r0, #1              @ as a halfword (VRAM-safe)
        ldrh    r1, [r1]
        tst     r0, #1
        movne   r1, r1, lsr #8
        and     r0, r1, #0xFF
        bl      cb_put8
        subs    r3, r3, #1
        bgt     lz77_copy
lz77_next:
        cmp     r6, #0
        ble     cb_finish
        subs    r10, r10, #1
        bgt     lz77_block
        b       lz77_flags

@ RLUnCompReadByCallbackWrite16bit. r8 = bytes left in this run,
@ r10 = the repeated byte.
rl_callback:
        stmfd   sp!, {r3-r11, lr}
        bl      cb_open
rl_flag:
        cmp     r6, #0
        ble     cb_finish
        bl      cb_get8
        and     r8, r0, #0x7F
        tst     r0, #0x80
        bne     rl_run
        add     r8, r8, #1              @ literal bytes
rl_literal:
        bl      cb_get8
        bl      cb_put8
        subs    r8, r8, #1
        bgt     rl_literal
        b       rl_flag
rl_run:
        add     r8, r8, #3              @ repeated bytes
        bl      cb_get8
        mov     r10, r0
rl_repeat:
        mov     r0, r10
        bl      cb_put8
        subs    r8, r8, #1
        bgt     rl_repeat
        b       rl_flag

@ HuffUnCompReadByCallback. The tree (size byte + table) is copied to the
@ temp buffer so it can be walked; the bitstream comes in words through
@ get32, bit 31 first. r8 = current node, r9 = output word being built,
@ r10 = bits in it, r11 = temp buffer, r2 = bits left in r3's word.
huff_callback:
        stmfd   sp!, {r3-r11, lr}
        mov     r11, r2
        bl      cb_open
        bl      cb_get8                 @ tree size / 2 - 1
        strb    r0, [r11]
        add     r8, r0, #1
        mov     r8, r8, lsl #1
        sub     r8, r8, #1              @ table bytes after the size byte
        add     r10, r11, #1
huff_tree:
        bl      cb_get8
        strb    r0, [r10], #1
        subs    r8, r8, #1
        bgt     huff_tree
        add     r8, r11, #1             @ root node
        mov     r10, #0
huff_word:
        cmp     r6, #0
        ble     cb_finish
        mov     r0, r4
        callback 16
        add     r4, r4, #4
        mov     r3, r0
        mov     r2, #32
huff_bit:
        ldrb    r0, [r8]
        and     r1, r0, #0x3F
        bic     r12, r8, #1
        add     r12, r12, r1, lsl #1
        add     r12, r12, #2            @ node 0; node 1 follows it
        movs    r3, r3, lsl #1
        addcs   r12, r12, #1
        movcc   r1, #0x80               @ node 0 end flag
        movcs   r1, #0x40               @ node 1 end flag
        tst     r0, r1
        moveq   r8, r12
        beq     huff_next
        ldrb    r0, [r12]               @ data node
        ldr     r1, [sp]
        and     r1, r1, #0xF            @ data size in bits
        orr     r9, r9, r0, lsl r10
        add     r10, r10, r1
        add     r8, r11, #1
        cmp     r10, #32
        blo     huff_next
        str     r9, [r5], #4
        mov     r9, #0
        mov     r10, #0
        subs    r6, r6, #4
        ble     cb_finish
huff_next:
        subs    r2, r2, #1
        bgt     huff_bit
        b       huff_word

        .ltorg
