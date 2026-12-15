//! Port of `src/dingbat/gba/serial.nim`. `SioMode`, `SioDriver` and
//! `SioDriverKind` are in types.rs.
//!
//! The SioDriver methods: for a method `sio_<name>`,
//! `sio_<name>(gba, ...)` is the dispatcher on `gba.serial.driver`'s kind,
//! `sio_driver_<name>(gba, ...)` the base body (also what `procCall` reaches)
//! and `loopback_sio_driver_<name>(gba, ...)` the LoopbackSioDriver override.
//! NullSioDriver overrides nothing. The `drv` and `serial` parameters are
//! dropped (the driver has no fields).
//!
//! A driver models whatever is plugged into the link port, consulted only on
//! SIO register access and transfer completion. `sio_start` (Start's rising
//! edge) schedules completion (schedule_sio_completion -> EventType::Serial ->
//! sio_complete) or, for an out-of-process peer, leaves busy set and calls
//! finish_sio_transfer when it answers; doing nothing is a transfer that never
//! ends. `sio_complete` fills the receive registers, then finish_sio_transfer.
//! `sio_pin_state` gives SC/SD/SI/SO (RCNT bits 0-3), which games probe in
//! general-purpose mode as a "cable present?" check; `sio_siocnt_status` the
//! read-only SIOCNT bits, which read_siocnt masks to the mode. The base methods
//! are the no-cable behaviour (mGBA suite SIO register tests). In-flight state
//! lives in Serial; drivers are never serialized.

use super::*;

impl Gba {
    pub fn sio_mode(&self) -> SioMode {
        let serial = &self.serial;
        if bit(serial.rcnt, 15) {
            if bit(serial.rcnt, 14) { SioMode::JoyBus } else { SioMode::GeneralPurpose }
        } else {
            match (serial.siocnt >> 12) & 3 {
                0 => SioMode::Normal8,
                1 => SioMode::Normal32,
                2 => SioMode::Multi,
                _ => SioMode::Uart,
            }
        }
    }

    // --- Helpers for drivers ---

    /// Cycles from the start write to completion of an internally-clocked
    /// normal-mode transfer.
    pub fn normal_transfer_cycles(&self) -> isize {
        let is_32bit = bit(self.serial.siocnt, 12);
        let fast = bit(self.serial.siocnt, 1);
        let bits = if is_32bit { 32 } else { 8 };
        let cycles_per_bit = if fast { 8 } else { 64 };
        // Start-up before the first shifted bit, pinned by the mGBA suite SIO
        // timing tests (fitted on rows that stop a timer to read it). They end
        // on a Halt wake, so they measure this plus the BIOS's Halt return, and
        // pass under both the HLE and the real BIOS.
        const SIO_TRANSFER_OVERHEAD: isize = 7 - TIMER_STOP_DELAY;
        bits * cycles_per_bit + SIO_TRANSFER_OVERHEAD
    }

    /// Duration of a multi-mode round: 16 bits at the SIOCNT baud selection.
    pub fn multi_transfer_cycles(&self) -> isize {
        let cycles_per_bit: isize = match self.serial.siocnt & 3 {
            0 => 1748, // 16.78 MHz / 9600
            1 => 437,  // / 38400
            2 => 291,  // / 57600
            _ => 146,  // / 115200
        };
        16 * cycles_per_bit
    }

    /// EventType::Serial `cycles` from now dispatches to the driver's sio_complete.
    pub fn schedule_sio_completion(&mut self, cycles: isize) {
        self.scheduler.schedule(cycles, EventType::Serial);
    }

    /// Clear Start/Busy and raise the serial IRQ if enabled.
    pub fn finish_sio_transfer(&mut self) {
        self.serial.siocnt &= !0x0080u16;
        if bit(self.serial.siocnt, 14) {
            self.interrupts.reg_if.set_serial(true);
            self.schedule_interrupt_check(IRQ_SYNC_DELAY);
        }
    }

    // --- Method dispatchers ---

    /// The dynamic type of `serial.driver` (Nim's
    /// method dispatch on a nil driver would crash: so does this).
    #[inline]
    pub fn sio_driver_kind(&self) -> SioDriverKind {
        self.serial.driver.as_deref().expect("serial driver is nil").kind
    }

    pub fn sio_attached(&self) {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null | SioDriverKind::Loopback => self.sio_driver_attached(),
            SioDriverKind::Lockstep { .. } | SioDriverKind::Remote => self.sio_driver_attached(),
        }
    }

    pub fn sio_detached(&mut self) {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null | SioDriverKind::Loopback => self.sio_driver_detached(),
            SioDriverKind::Lockstep { .. } => self.sio_driver_detached(),
            SioDriverKind::Remote => self.remote_sio_driver_detached(),
        }
    }

    pub fn sio_mode_changed(&mut self, old_mode: SioMode, new_mode: SioMode) {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null | SioDriverKind::Loopback => {
                self.sio_driver_mode_changed(old_mode, new_mode)
            }
            SioDriverKind::Lockstep { .. } => self.sio_driver_mode_changed(old_mode, new_mode),
            SioDriverKind::Remote => self.remote_sio_driver_mode_changed(old_mode, new_mode),
        }
    }

    pub fn sio_pin_state(&self, mode: SioMode) -> u16 {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null => self.sio_driver_pin_state(mode),
            SioDriverKind::Loopback => self.loopback_sio_driver_pin_state(mode),
            SioDriverKind::Lockstep { .. } | SioDriverKind::Remote => self.sio_driver_pin_state(mode),
        }
    }

    pub fn sio_siocnt_status(&mut self, mode: SioMode) -> u16 {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null => self.sio_driver_siocnt_status(mode),
            SioDriverKind::Loopback => self.loopback_sio_driver_siocnt_status(mode),
            SioDriverKind::Lockstep { .. } => self.lockstep_sio_driver_siocnt_status(mode),
            SioDriverKind::Remote => self.remote_sio_driver_siocnt_status(mode),
        }
    }

    pub fn sio_start(&mut self, mode: SioMode) {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null => self.sio_driver_start(mode),
            SioDriverKind::Loopback => self.loopback_sio_driver_start(mode),
            SioDriverKind::Lockstep { .. } => self.lockstep_sio_driver_start(mode),
            SioDriverKind::Remote => self.remote_sio_driver_start(mode),
        }
    }

    pub fn sio_complete(&mut self, mode: SioMode) {
        match self.sio_driver_kind() {
            SioDriverKind::Base | SioDriverKind::Null => self.sio_driver_complete(mode),
            SioDriverKind::Loopback => self.loopback_sio_driver_complete(mode),
            SioDriverKind::Lockstep { .. } => self.lockstep_sio_driver_complete(mode),
            SioDriverKind::Remote => self.remote_sio_driver_complete(mode),
        }
    }

    // --- Base methods: exact no-cable behavior ---

    pub fn sio_driver_attached(&self) {
        let _ = self;
    }

    pub fn sio_driver_detached(&self) {
        let _ = self;
    }

    pub fn sio_driver_mode_changed(&self, old_mode: SioMode, new_mode: SioMode) {
        let _ = (self, old_mode, new_mode);
    }

    /// SC/SD/SI/SO pin levels (RCNT bits 0-3) with no cable connected.
    pub fn sio_driver_pin_state(&self, mode: SioMode) -> u16 {
        let serial = &self.serial;
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                let so = if bit(serial.siocnt, 3) { 1u16 } else { 0u16 };
                0x05u16 | (so << 3) // SC=1, SD=0, SI=1 (pull-up), SO=SIOCNT.3
            }
            SioMode::Multi | SioMode::Uart => 0x0Fu16, // All high during idle
            SioMode::GeneralPurpose => {
                // Input pins read high (pull-up); output pins reflect their data bits.
                let dir = (serial.rcnt >> 4) & 0x0Fu16;
                let data = serial.rcnt & 0x0Fu16;
                (!dir & 0x0Fu16) | (dir & data)
            }
            SioMode::JoyBus => 0x0Cu16, // SC=0, SD=0, SI=1, SO=1
        }
    }

    /// Mode-dependent read-only SIOCNT bits, in position.
    pub fn sio_driver_siocnt_status(&self, mode: SioMode) -> u16 {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                if bit(self.sio_pin_state(mode), 2) { 0x0004u16 } else { 0u16 } // SI
            }
            // No connection: SI=1 (child), SD=1 (pulled high), ID=0, Error=0
            SioMode::Multi => 0x000Cu16,
            SioMode::Uart => 0u16, // send-full/receive-empty/error flags read 0 when idle
            SioMode::GeneralPurpose | SioMode::JoyBus => 0x0004u16, // SI high
        }
    }

    pub fn sio_driver_start(&mut self, mode: SioMode) {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                let internal_clock = bit(self.serial.siocnt, 0);
                if internal_clock {
                    let c = self.normal_transfer_cycles();
                    self.schedule_sio_completion(c);
                }
                // External clock: nothing drives it, the transfer never starts
            }
            // no other unit: stays busy forever (games time out via a timer)
            SioMode::Multi => {}
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {}
        }
    }

    pub fn sio_driver_complete(&mut self, mode: SioMode) {
        // SI floats high with no cable, so every received bit is 1
        match mode {
            SioMode::Normal8 => {
                self.serial.siodata8 = (self.serial.siodata8 & 0xFF00u16) | 0x00FFu16;
            }
            SioMode::Normal32 => {
                self.serial.siodata32 = 0xFFFFFFFFu32;
            }
            SioMode::Multi | SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {}
        }
        self.finish_sio_transfer();
    }

    // --- Loopback driver: SO wired back to SI ---

    pub fn loopback_sio_driver_pin_state(&self, mode: SioMode) -> u16 {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                let so = if bit(self.serial.siocnt, 3) { 1u16 } else { 0u16 };
                0x01u16 | (so << 2) | (so << 3) // SC=1, SD=0, SI=SO, SO
            }
            SioMode::GeneralPurpose => {
                let dir = (self.serial.rcnt >> 4) & 0x0Fu16;
                let data = self.serial.rcnt & 0x0Fu16;
                let mut pins = (!dir & 0x0Fu16) | (dir & data);
                if bit(dir, 3) && !bit(dir, 2) {
                    // SO driven, SI is an input
                    pins = (pins & !0x4u16) | ((pins >> 1) & 0x4u16); // SI = SO
                }
                pins
            }
            SioMode::Multi | SioMode::Uart | SioMode::JoyBus => self.sio_driver_pin_state(mode),
        }
    }

    pub fn loopback_sio_driver_siocnt_status(&self, mode: SioMode) -> u16 {
        match mode {
            SioMode::Multi => 0x0008u16, // SD=1 (1-unit bus all ready), SI=0 (parent), ID=0, Error=0
            SioMode::Normal8 | SioMode::Normal32 | SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {
                self.sio_driver_siocnt_status(mode)
            }
        }
    }

    pub fn loopback_sio_driver_start(&mut self, mode: SioMode) {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                let internal_clock = bit(self.serial.siocnt, 0);
                if internal_clock {
                    let c = self.normal_transfer_cycles();
                    self.schedule_sio_completion(c);
                }
            }
            SioMode::Multi => {
                let c = self.multi_transfer_cycles();
                self.schedule_sio_completion(c); // we are parent
            }
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {}
        }
    }

    pub fn loopback_sio_driver_complete(&mut self, mode: SioMode) {
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {} // own bits clocked back in: data registers unchanged
            SioMode::Multi => {
                self.serial.multi_recv[0] = self.serial.siodata8;
                self.serial.multi_recv[1] = 0xFFFFu16;
                self.serial.multi_recv[2] = 0xFFFFu16;
                self.serial.multi_recv[3] = 0xFFFFu16;
            }
            SioMode::Uart | SioMode::GeneralPurpose | SioMode::JoyBus => {}
        }
        self.finish_sio_transfer();
    }

    // ==================== Serial implementation ====================

    pub fn new_serial(&self) -> Serial {
        let _ = self;
        Serial { driver: Some(Box::new(SioDriver { kind: SioDriverKind::Null })), ..Default::default() }
    }

    /// Bind a link-cable driver. Drivers are not serialized.
    pub fn set_sio_driver(&mut self, drv: SioDriver) {
        if self.serial.driver.is_some() {
            self.sio_detached();
        }
        self.serial.driver = Some(Box::new(drv));
        self.sio_attached();
    }

    // --- SIOCNT read masking: per-mode read-only bits come from the driver ---

    pub fn read_siocnt(&mut self) -> u16 {
        let mode = self.sio_mode();
        let status = self.sio_siocnt_status(mode);
        let mut v = self.serial.siocnt;
        match mode {
            SioMode::Normal8 | SioMode::Normal32 => {
                v = (v & 0x7F8Bu16) | (status & 0x0004u16); // bit 2 SI; 4-6, 15 zero
            }
            SioMode::Multi => {
                v = (v & 0x7F83u16) | (status & 0x007Cu16); // bits 2-6 SI/SD/ID/err
            }
            SioMode::Uart => {
                v = (v & 0x7FAFu16) | (status & 0x0050u16); // bits 4, 6 flags
            }
            SioMode::GeneralPurpose | SioMode::JoyBus => {
                // GBATEK: "same manner as for Normal, Multiplay, or UART mode";
                // uses normal-mode masking.
                v = (v & 0x7F8Bu16) | (status & 0x0004u16);
            }
        }
        v
    }

    // --- RCNT read masking ---

    pub fn read_rcnt(&self) -> u16 {
        let mut v = self.serial.rcnt;
        v &= !0x3E00u16; // bits 9-13 always 0
        let mode = self.sio_mode();
        let pins = self.sio_pin_state(mode);
        match mode {
            SioMode::Normal8 | SioMode::Normal32 | SioMode::Multi | SioMode::Uart => {
                v &= 0x41F0u16; // keep bits 14, 8-4; bits 0-3 are the pins
                v |= pins;
            }
            SioMode::GeneralPurpose => {
                v = (v & !0x000Fu16) | pins;
            }
            SioMode::JoyBus => {
                v = (v & !0x000Fu16) | pins;
            }
        }
        v
    }

    // --- Transfer logic ---

    pub fn serial_transfer_complete(&mut self) {
        let mode = self.sio_mode();
        self.sio_complete(mode);
    }

    pub fn write_siocnt(&mut self, old_val: u16) {
        let mode = self.sio_mode();

        let start_rising = !bit(old_val, 7) && bit(self.serial.siocnt, 7);
        // A normal-mode transfer started on the external clock begins when SC is
        // switched to internal with Start still set: the AGB SP completes it one
        // transfer after the switching write (payloads/sioclk.s). Coloris and Dial
        // Hex link start-up do this (docs/dev/playtest-bugs.md §101).
        let clock_to_internal = (mode == SioMode::Normal8 || mode == SioMode::Normal32)
            && bit(old_val, 7)
            && bit(self.serial.siocnt, 7)
            && !bit(old_val, 0)
            && bit(self.serial.siocnt, 0);
        if start_rising || clock_to_internal {
            self.sio_start(mode);
        }
    }

    pub fn notify_mode_change(&mut self, old_mode: SioMode) {
        let new_mode = self.sio_mode();
        if new_mode != old_mode {
            self.sio_mode_changed(old_mode, new_mode);
        }
    }

    // --- JOYCNT: bits 0-2 write-1-to-acknowledge, bit 6 IRQ enable, rest 0 ---

    pub fn write_joycnt(&mut self, value: u8, byte_num: u32) {
        if byte_num == 0 {
            let ack_bits = value & 0x07u8;
            self.serial.joycnt &= !(ack_bits as u16);
            self.serial.joycnt = (self.serial.joycnt & !0x0040u16) | ((value as u16) & 0x0040u16);
        }
    }

    /// Nim `[]` on Serial.
    pub fn serial_read(&mut self, io_addr: u32) -> u8 {
        match io_addr {
            0x120..=0x123 => {
                // SIODATA32 in normal 32-bit mode, SIOMULTI0-1 receive latches in multi
                let mode = self.sio_mode();
                if mode == SioMode::Normal32 {
                    let shift = 8 * (io_addr - 0x120);
                    (self.serial.siodata32 >> shift) as u8
                } else if mode == SioMode::Multi {
                    read(self.serial.multi_recv[((io_addr - 0x120) / 2) as usize], (io_addr & 1) as usize)
                } else {
                    0u8
                }
            }
            0x124..=0x125 => {
                if self.sio_mode() == SioMode::Multi {
                    read(self.serial.multi_recv[2], (io_addr & 1) as usize)
                } else {
                    0u8
                }
            }
            0x126..=0x127 => {
                if self.sio_mode() == SioMode::Multi {
                    read(self.serial.multi_recv[3], (io_addr & 1) as usize)
                } else {
                    0u8
                }
            }
            0x128..=0x129 => {
                let v = self.read_siocnt();
                read(v, (io_addr & 1) as usize)
            }
            0x12A..=0x12B => {
                // SIODATA8 / SIOMLT_SEND: not readable in UART mode
                let mode = self.sio_mode();
                if mode == SioMode::Uart { 0u8 } else { read(self.serial.siodata8, (io_addr & 1) as usize) }
            }
            0x134..=0x135 => {
                let v = self.read_rcnt();
                read(v, (io_addr & 1) as usize)
            }
            0x136..=0x139 => 0u8,
            0x140..=0x141 => read(self.serial.joycnt, (io_addr & 1) as usize),
            0x142..=0x14F => 0u8,
            0x150..=0x153 => 0u8, // JOY_RECV: not CPU-readable
            0x154..=0x157 => 0u8, // JOY_TRANS: write-only from the CPU side
            0x158..=0x159 => read(self.serial.joystat, (io_addr & 1) as usize),
            0x15A..=0x15B => 0u8,
            _ => 0u8,
        }
    }

    /// Nim `[]=` on Serial.
    pub fn serial_write(&mut self, io_addr: u32, value: u8) {
        match io_addr {
            0x120..=0x123 => {
                // SIODATA32 / SIOMULTI0-1: stored regardless of mode
                let shift = 8 * (io_addr - 0x120);
                let mask = !(0xFFu32 << shift);
                self.serial.siodata32 = (self.serial.siodata32 & mask) | ((value as u32) << shift);
            }
            0x124..=0x125 => write(&mut self.serial.siomulti2, value, (io_addr & 1) as usize),
            0x126..=0x127 => write(&mut self.serial.siomulti3, value, (io_addr & 1) as usize),
            0x128..=0x129 => {
                let old_val = self.serial.siocnt;
                let old_mode = self.sio_mode();
                write(&mut self.serial.siocnt, value, (io_addr & 1) as usize);
                self.notify_mode_change(old_mode);
                self.write_siocnt(old_val);
            }
            0x12A..=0x12B => {
                write(&mut self.serial.siodata8, value, (io_addr & 1) as usize);
            }
            0x134..=0x135 => {
                let old_mode = self.sio_mode();
                write(&mut self.serial.rcnt, value, (io_addr & 1) as usize);
                self.notify_mode_change(old_mode);
            }
            0x136..=0x139 => {}
            0x140..=0x141 => self.write_joycnt(value, io_addr & 1),
            0x142..=0x14F => {}
            0x150..=0x153 => {} // JOY_RECV: not CPU-writable
            0x154..=0x157 => {
                let shift = 8 * (io_addr - 0x154);
                let mask = !(0xFFu32 << shift);
                self.serial.joy_trans = (self.serial.joy_trans & mask) | ((value as u32) << shift);
            }
            0x158..=0x159 => {
                // JOYSTAT: only bits 4-5 (general purpose) are CPU-writable
                if (io_addr & 1) == 0 {
                    self.serial.joystat = (self.serial.joystat & !0x0030u16) | ((value as u16) & 0x0030u16);
                }
            }
            0x15A..=0x15B => {}
            _ => {}
        }
    }
}
