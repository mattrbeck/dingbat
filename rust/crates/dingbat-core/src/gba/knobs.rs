//! gba.nim's compile-time constants: its head (up to the includes) and the
//! two knobs among its glue procs (SKIP_BIOS_PRESCALER_PHASE,
//! FRAME_STEP_LIMIT). Knobs defined in other files stay with those files.

// Renderer contention maps: 32-bit words covering a line's 1232 dots and the
// first 48 of the next.
pub const CONT_WORDS: usize = 40;
knob!(CONTENTION: bool = true);

pub const WL_VERDICT_SLOTS: usize = 256;
pub const DYN_REST_SLOTS: usize = 256;

knob!(ROM_REFILL_ORDERED: bool = true);
// A branch out of a gamepak stream waits out a prefetch halfword in its final
// cycle (cpu clear_pipeline). Off: Final Fight One lands 9.7k cycles sooner,
// still a frame behind the reference runs (docs/dev/playtest-bugs.md §29).
knob!(BRANCH_COMMIT_WAIT: bool = true);
knob!(ROM_REFILL_ORDERED_PF: bool = true);
// A DMA that never touches the gamepak leaves the prefetcher running: the
// burst's cycles are prefetch time (payloads/slotdma.s at WAITCNT 0x4000).
knob!(DMA_KEEPS_PREFETCH: bool = true);
// WAITCNT switching the prefetcher off keeps the buffer until the CPU drains
// it; switching it on after idle cycles breaks the burst (write_waitcnt). AGBEEG
// aging cartridge (toggle_prefetcher); pinned by alyosha timing/prefetch_enable.
knob!(PREFETCH_TOGGLE_LAW: bool = true);
// An interrupt that wakes a halted CPU is taken one instruction after the
// wake, not at it (payloads/wakeirq.s).
knob!(HALT_WAKE_RUNS_ONE: bool = true);
knob!(IRQ_FETCH_VIA_PREFETCH: bool = true);
// FIFO_DMA_WINDOW's rule applied to opcode fetches from board WRAM and the
// gamepak too: the grant waits for any access in flight (payloads/slotdma.s).
// While a FIFO window is open those fetches leave the fetch cache and sync to
// their end, as IMM_FETCH_WAIT's do. AGB SP, kit3 (flash cart, 3/1) and the
// empty-slot 4/2 sled: with the prefetcher off the interrupt lands on the
// sled's 4-cycle grid after the burst, which a mid-fetch grant cannot give
// (docs/dev/hwprobe-questions.md, fifo_6). Pinned by alyosha fifo_dma/*.
knob!(FIFO_FETCH_WINDOW: bool = true);
// With FIFO_FETCH_WINDOW, a FIFO burst's end interrupt comes a cycle later when
// the CPU runs from the gamepak through the prefetcher (AGB SP, kit3 3/1 and
// empty-slot 4/2 DMA-end cells: every phase but the request-cycle one reads a
// cycle short without it). That phase is PF_WAIT_UNDER_BURST's: no extra.
knob!(FIFO_IRQ_PF_EXTRA: isize = 1);
// A sound-FIFO burst off the gamepak granted while the CPU waits on the
// prefetcher for an opcode, the wait begun the cycle before the grant or later:
// the wait runs under the burst (the prefetcher fills). Begun that cycle
// before, it also gives the CPU the cycle back, and its interrupt synchroniser
// (an IRQ raised under the burst is recognised a cycle sooner); begun earlier,
// it is FIFO_FETCH_WINDOW's. AGB SP, payloads/f6q.s and f6slot.s (empty-slot NV
// sled 4/2; kit3 cart sled 3/1): the phase whose fetch begins a cycle before
// the grant (d = 2, 6, 10) reads the handler 5 cycles sooner than a wait frozen
// at the grant. Refuted: resuming a wait begun before the stop after the burst
// (354 cells lost).
knob!(PF_WAIT_UNDER_BURST: bool = true);
// A full, stopped prefetch buffer still holding the in-flight opcode serves
// the IRQ entry's fetch, as a running one does (IRQ_FETCH_VIA_PREFETCH). AGB
// SP, payloads/f6q.s: TM3's IRQ just after a 30-cycle FIFO burst (which filled
// the buffer) enters 7 cycles sooner than an N fetch gives.
knob!(IRQ_FETCH_STOPPED_BUFFER: bool = true);
knob!(IRQ_INFLIGHT_SEQ: bool = true);
knob!(PF_RUNS_OFF_ROM: bool = true);
knob!(THUMB_RESTORE_RUNS_NEXT: bool = true);
knob!(S_BIT_IRQ_LATE: bool = true);
knob!(HALT_ENTRY_STALL: isize = 2);
pub const HALT_WAKE_INSTR_COST: isize = 3;
knob!(IRQ_ENTRY_EXTRA: isize = 1);
knob!(DMA_ACCESS_WINDOW: bool = true);
// With the access window open, a pipeline refill outside the gamepak is two
// fetches a PPU-timed DMA can be granted between (cpu window_refill), not one
// block. AGB SP, payloads/hdmalag.s configuration 29: DMA1 (3 words) and DMA3
// (302 halfwords) every H-blank leave an IWRAM `blo` loop 3 cycles a line, and
// every burst starts on its H-blank's cycle, 20 lines running
// (docs/dev/playtest-bugs.md §42).
knob!(REFILL_WINDOW_SPLIT: bool = true);
pub const SB_SWAP: u8 = 64u8;
// Of a burst's two hand-off cycles, how many come before its first transfer;
// the rest follow its last. Both in front lands the DMA's writes a cycle late
// (payloads/tmrw.s timer-stop stamps). DMA_ACCESS_WINDOW: a PPU-timed DMA is
// granted at the end of the bus access in flight, not at its request
// (payloads/dmaphase.s, hdmastamp.s).
knob!(DMA_LEAD_CYCLES: isize = 1);
// The stall gives back internal cycles the CPU ran under the burst (unstall);
// pinned by alyosha Interactions Internal_Cycle_DMA_IRQ_*.
knob!(DMA_STALLS_IRQ_SYNC: bool = true);
pub const APU_SAMPLE_RATE: isize = 32768;
pub const CPU_CLOCK_SPEED: isize = 1 << 24;
pub const APU_SAMPLE_PERIOD: isize = CPU_CLOCK_SPEED / APU_SAMPLE_RATE;
pub const WL_VOLATILE_REST: isize = 32;
pub const WL_BODY_MAX: isize = 30;
pub const DYN_BODY_MAX: isize = 512;
pub const DYN_FIRST: isize = 1024;
pub const DYN_REST: isize = 64;
pub const WL_ARM_BODY_MAX: isize = 32;
pub const WL_CROSS_PERIOD_MAX: isize = 46;
pub const IO_PPU_STATUS: u8 = 1u8;
pub const IO_KEYPAD: u8 = 2u8;
pub const IO_OTHER: u8 = 128u8;
knob!(WL_QUIET_EVENTS: bool = true);
// An interrupt is taken after an instruction only if recognised before the
// wait states of its last bus access; one recognised during them waits an
// instruction (a wait-stated access is one stretched cycle, sampled as it
// begins). AGB SP, payloads/irqwait.s: a TM0 IRQ breaks into a NOP sled one NOP
// later from EWRAM (ARM 5 waits per fetch, Thumb 2) than cycles alone say, at
// every phase; from IWRAM (no waits), not. Pinned by alyosha
// ppu/start_up_vbl_irq and Interactions Internal_Cycle_DMA_IRQ*. Paid only
// while an IRQ is on its way (the window, bus.sync_bits bit 3): FireRed +0.06%
// retired instructions.
knob!(IRQ_LAST_WAITS: bool = true);
knob!(DMA_READS_CPU_BUS: bool = true);
// Bursts granted back to back with no CPU access between: the later burst's
// first unmapped read gets the earlier one's last word, not the CPU's last
// transaction. AGB SP, payloads/hdmalag.s and hdmaobus.s (the second channel
// reads the first's word every line, CPU in a NOP sled or halted). Phantasy
// Star Collection's Master System player needs it: DMA2 copies write-only
// BG1VOFS to BG0VOFS right after DMA1 writes it (docs/dev/playtest-bugs.md §28).
knob!(DMA_BUS_BACK_TO_BACK: bool = true);
// A halted CPU drives nothing, so the bus keeps the last DMA word until the CPU
// runs: a burst granted while the CPU stayed halted since the previous one
// reads that word first, not the opcode fetched before the halt. AGB SP,
// payloads/hdmaobus.s: an H-blank DMA reading write-only BG1VOFS ahead of the
// channel writing X_k there reads X_(k-1) under a halt (cells 0x301-0x305); the
// BIOS's fetched literal (0x0300) only on the first line (0x300).
knob!(DMA_BUS_WHILE_HALTED: bool = true);
// DMA_READS_CPU_BUS's data load includes an I/O register's. AGB SP,
// payloads/hdmaobus.s: an H-blank DMA reading write-only BG1VOFS while the CPU
// polls VCOUNT with `ldrh` reads the line number (cell 0x306, line 46: 002E),
// not the `bne` opcode (1AFF). The I/O bus is 32 bits: payloads/hdmaphase.s, an
// `ldrh`/`ldrb` of VCOUNT leaves DISPSTAT on the other half too.
knob!(DMA_READS_IO_LOAD: bool = true);
// A refill is two fetches; a burst requested between them finds the first on
// the bus. The core charges the refill as one block with r15 past both, so a
// burst granted by a branch's closing tick with a refill fetch still to start
// reads one fetch further back. AGB SP, payloads/hdmaphase.s (H-blank DMA
// reading write-only I/O against an IWRAM `bne` loop): a request one cycle
// before the loop's end reads the branch target, not the second opcode (n = 1
// cases, every load width, either half).
knob!(DMA_SEES_REFILL_FETCH: bool = true);
// An immediate DMA whose request falls exactly between instructions is granted
// there, ahead of the next fetch, not a cycle later as for an access in
// flight. AGB SP, dbsuite dmaobus2 (enable store, then one-cycle IWRAM
// instructions): the burst's word is the opcodes fetched before the third
// instruction (Thumb 31033104, ARM E2811004), not one fetch later (31053104,
// E2811005). Pinned by alyosha prefetcher/prefetcher_dma and AGBEEG
// cpu_runs_idles_during_dma.
knob!(IMM_BOUNDARY_GRANT: bool = true);
// An immediate DMA whose request comes due inside an IWRAM or BIOS
// instruction, in no synced access (a branch's refill), is granted on that
// cycle (IMM_ACCESS_WAIT's rule). AGB SP, payloads/dmairqk.s (DMA3 armed by a
// word or CNT_H store, k NOPs, branch into an IWRAM sled): with k = 0, 1 the
// end interrupt lands on the same cycle as with k >= 2; dmairqv.s's d >= 2
// cells agree. Off: 28 cells read one to three cycles late.
knob!(IMM_FAST_FETCH_GRANT: bool = true);
// An immediate DMA due while another burst holds the bus follows it directly:
// the pair pays one lead and one hand-back. AGB SP, payloads/tmrdma.s (DMA0
// armed during DMA1's burst): DMA0 reads the timer DMA1 enabled on the next
// cycle (old count, new control), and the CPU is back two cycles sooner than
// for separate bursts.
knob!(DMA_CHAIN: bool = true);
// DMA_CHAIN for a request already latched at a burst's grant. AGB SP, two
// channels on one H-blank: payloads/hdmalag.s, the second's first read is the
// cycle after the first's last write; hdmaphase.s, a one-halfword reader and
// writer hold the CPU 10 cycles (reader alone 6), not 12. A request arriving
// during the burst is in dma.rs grant_follows.
knob!(DMA_PENDING_CHAIN: bool = true);
// An immediate DMA whose request lands inside a CPU data access begun before it
// waits for the access to end, which sees pre-burst memory; an access
// beginning on the request cycle loses the bus. AGB SP, payloads/dmastart.s: an
// EWRAM ldr/ldrh/str right after the enable store delays the burst by its
// length less one and reads the old word; a nop before the ldr, or an ldm's
// second access, lets the burst in first.
knob!(IMM_ACCESS_WAIT: bool = true);
// An immediate DMA whose request lands inside an instruction fetch waits for
// the whole fetch and takes the bus as it ends. AGB SP: payloads/hadesdsd.s
// (Hades-Tests dma-start-delay from board WRAM) reads TM0 after the whole
// 6-cycle ARM fetch, CPU back on the same cycle; payloads/slotimm.s (Thumb
// store from the empty slot) has the request in a 5-cycle gamepak fetch and
// the DMA at its end (prefetcher on: 2-cycle fetch, burst at its end). Pinned
// by Hades dma-start-delay's ROM cases.
knob!(IMM_FETCH_WAIT: bool = true);
// If the CPU is in internal cycles when an immediate DMA requests the bus, the
// burst starts there and they run under it; with a gamepak access in flight it
// starts on the third cycle (mGBA suite Trivial DMA). AGB SP,
// payloads/irqstorm.s (enable, then an IWRAM `ldr` whose internal cycle is the
// third): the CPU leaves every burst (1 to 4096 words) a cycle sooner than a
// third-cycle start gives. Pinned by Hades dma-start-delay's IWRAM cases.
knob!(IMM_IDLE_GRANT: bool = true);
// A PPU-timed request landing within this many cycles of the last burst's end
// is granted at once, not deferred to the end of the CPU access in flight. 0 is
// pinned by alyosha DMA_pause_timing_end_3/_4.
knob!(DMA_REGRAB: isize = 0);
// The bank an undefined CPSR mode pattern selects: r13 and r14 read 0 and the
// mode field holds the pattern (AGB SP, gbaedge UNDMODE, patterns 15/1A/1E,
// docs/dev/hwprobe-results-agb.md). Zeroed on entry, so nothing written
// survives; r8-r12 and SPSR are unprobed and follow the user bank.
pub const UNDEF_BANK: usize = 6;

// gba.nim, among the glue procs
// Timer prescaler phase at ROM entry when the BIOS boot is skipped: the
// prescaler runs free from power-on and is counted from scheduler cycle 0.
// Pinned mod 64 by alyosha timer/timer (passes only at 8 mod 64). Bits above
// 64 are unpinned; 776 is nearest the LLE boot's entry (795 mod 1024:
// 75,997,979 cycles to the first ROM fetch).
knob!(SKIP_BIOS_PRESCALER_PHASE: isize = 776);
pub const FRAME_STEP_LIMIT: isize = 16 * 280896;
