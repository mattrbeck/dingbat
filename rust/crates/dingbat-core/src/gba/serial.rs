//! Port of `src/dingbat/gba/serial.nim`. `SioMode`, `SioDriver` and
//! `SioDriverKind` are in types.rs.
//!
//! PORT: the SioDriver methods follow PORT_NOTES: for a method `sio_<name>`,
//! `sio_<name>(gba, ...)` is the dispatcher on `gba.serial.driver`'s kind,
//! `sio_driver_<name>(gba, ...)` the base body (also what `procCall` reaches)
//! and `loopback_sio_driver_<name>(gba, ...)` the LoopbackSioDriver override.
//! NullSioDriver overrides nothing. The `drv` and `serial` parameters are
//! dropped (the driver has no fields).

use super::*;

// PORT: dropped when defined(linkTrace) (the `onSiocntWrite` hook)

pub fn sio_mode(gba: &mut Gba) -> SioMode {
    let serial = &gba.serial;
    if bit(serial.rcnt, 15) {
        if bit(serial.rcnt, 14) {
            smJoyBus
        } else {
            smGeneralPurpose
        }
    } else {
        match (serial.siocnt >> 12) & 3 {
            0 => smNormal8,
            1 => smNormal32,
            2 => smMulti,
            3 => smUart,
            _ => smNormal8,
        }
    }
}

// --- Helpers for drivers ---

/// Cycles from the start write to completion of an internally-clocked
/// normal-mode transfer.
pub fn normal_transfer_cycles(gba: &mut Gba) -> isize {
    let is_32bit = bit(gba.serial.siocnt, 12);
    let fast = bit(gba.serial.siocnt, 1);
    let bits = if is_32bit { 32 } else { 8 };
    let cycles_per_bit = if fast { 8 } else { 64 };
    const SIO_TRANSFER_OVERHEAD: isize = 7 - TIMER_STOP_DELAY;
    bits * cycles_per_bit + SIO_TRANSFER_OVERHEAD
}

/// Duration of a multi-mode round: 16 bits at the SIOCNT baud selection.
pub fn multi_transfer_cycles(gba: &mut Gba) -> isize {
    let cycles_per_bit: isize = match gba.serial.siocnt & 3 {
        0 => 1748, // 16.78 MHz / 9600
        1 => 437,  // / 38400
        2 => 291,  // / 57600
        _ => 146,  // / 115200
    };
    16 * cycles_per_bit
}

/// etSerial `cycles` from now dispatches to the driver's sio_complete.
pub fn schedule_sio_completion(gba: &mut Gba, cycles: isize) {
    gba.scheduler.schedule(cycles, etSerial);
}

/// Clear Start/Busy and raise the serial IRQ if enabled.
pub fn finish_sio_transfer(gba: &mut Gba) {
    gba.serial.siocnt = gba.serial.siocnt & !0x0080u16;
    if bit(gba.serial.siocnt, 14) {
        gba.interrupts.reg_if.set_serial(true);
        schedule_interrupt_check(gba, IRQ_SYNC_DELAY);
    }
}

// --- Method dispatchers ---

/// PORT: no Nim counterpart; the dynamic type of `serial.driver` (Nim's
/// method dispatch on a nil driver would crash: so does this).
#[inline]
pub fn sio_driver_kind(gba: &Gba) -> SioDriverKind {
    gba.serial.driver.as_deref().expect("serial driver is nil").kind
}

pub fn sio_attached(gba: &mut Gba) {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null | SioDriverKind::Loopback => {
            sio_driver_attached(gba)
        }
        SioDriverKind::Lockstep { .. } | SioDriverKind::Remote => sio_driver_attached(gba),
    }
}

pub fn sio_detached(gba: &mut Gba) {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null | SioDriverKind::Loopback => {
            sio_driver_detached(gba)
        }
        SioDriverKind::Lockstep { .. } => sio_driver_detached(gba),
        SioDriverKind::Remote => remote_sio_driver_detached(gba),
    }
}

pub fn sio_mode_changed(gba: &mut Gba, old_mode: SioMode, new_mode: SioMode) {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null | SioDriverKind::Loopback => {
            sio_driver_mode_changed(gba, old_mode, new_mode)
        }
        SioDriverKind::Lockstep { .. } => sio_driver_mode_changed(gba, old_mode, new_mode),
        SioDriverKind::Remote => remote_sio_driver_mode_changed(gba, old_mode, new_mode),
    }
}

pub fn sio_pin_state(gba: &mut Gba, mode: SioMode) -> u16 {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null => sio_driver_pin_state(gba, mode),
        SioDriverKind::Loopback => loopback_sio_driver_pin_state(gba, mode),
        SioDriverKind::Lockstep { .. } | SioDriverKind::Remote => sio_driver_pin_state(gba, mode),
    }
}

pub fn sio_siocnt_status(gba: &mut Gba, mode: SioMode) -> u16 {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null => sio_driver_siocnt_status(gba, mode),
        SioDriverKind::Loopback => loopback_sio_driver_siocnt_status(gba, mode),
        SioDriverKind::Lockstep { .. } => lockstep_sio_driver_siocnt_status(gba, mode),
        SioDriverKind::Remote => remote_sio_driver_siocnt_status(gba, mode),
    }
}

pub fn sio_start(gba: &mut Gba, mode: SioMode) {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null => sio_driver_start(gba, mode),
        SioDriverKind::Loopback => loopback_sio_driver_start(gba, mode),
        SioDriverKind::Lockstep { .. } => lockstep_sio_driver_start(gba, mode),
        SioDriverKind::Remote => remote_sio_driver_start(gba, mode),
    }
}

pub fn sio_complete(gba: &mut Gba, mode: SioMode) {
    match sio_driver_kind(gba) {
        SioDriverKind::Base | SioDriverKind::Null => sio_driver_complete(gba, mode),
        SioDriverKind::Loopback => loopback_sio_driver_complete(gba, mode),
        SioDriverKind::Lockstep { .. } => lockstep_sio_driver_complete(gba, mode),
        SioDriverKind::Remote => remote_sio_driver_complete(gba, mode),
    }
}

// --- Base methods: exact no-cable behavior ---

pub fn sio_driver_attached(gba: &mut Gba) {
    let _ = gba;
}

pub fn sio_driver_detached(gba: &mut Gba) {
    let _ = gba;
}

pub fn sio_driver_mode_changed(gba: &mut Gba, old_mode: SioMode, new_mode: SioMode) {
    let _ = (gba, old_mode, new_mode);
}

/// SC/SD/SI/SO pin levels (RCNT bits 0-3) with no cable connected.
pub fn sio_driver_pin_state(gba: &mut Gba, mode: SioMode) -> u16 {
    let serial = &gba.serial;
    match mode {
        smNormal8 | smNormal32 => {
            let so = if bit(serial.siocnt, 3) { 1u16 } else { 0u16 };
            0x05u16 | (so << 3) // SC=1, SD=0, SI=1 (pull-up), SO=SIOCNT.3
        }
        smMulti | smUart => 0x0Fu16, // All high during idle
        smGeneralPurpose => {
            // Input pins read high (pull-up); output pins reflect their data bits.
            let dir = (serial.rcnt >> 4) & 0x0Fu16;
            let data = serial.rcnt & 0x0Fu16;
            (!dir & 0x0Fu16) | (dir & data)
        }
        smJoyBus => 0x0Cu16, // SC=0, SD=0, SI=1, SO=1
    }
}

/// Mode-dependent read-only SIOCNT bits, in position.
pub fn sio_driver_siocnt_status(gba: &mut Gba, mode: SioMode) -> u16 {
    match mode {
        smNormal8 | smNormal32 => {
            if bit(sio_pin_state(gba, mode), 2) {
                0x0004u16
            } else {
                0u16
            } // SI
        }
        // No connection: SI=1 (child), SD=1 (pulled high), ID=0, Error=0
        smMulti => 0x000Cu16,
        smUart => 0u16, // send-full/receive-empty/error flags read 0 when idle
        smGeneralPurpose | smJoyBus => 0x0004u16, // SI high
    }
}

pub fn sio_driver_start(gba: &mut Gba, mode: SioMode) {
    match mode {
        smNormal8 | smNormal32 => {
            let internal_clock = bit(gba.serial.siocnt, 0);
            if internal_clock {
                let c = normal_transfer_cycles(gba);
                schedule_sio_completion(gba, c);
            }
            // External clock: nothing drives it, the transfer never starts
        }
        smMulti => {} // no other unit: stays busy forever
        _ => {}
    }
}

pub fn sio_driver_complete(gba: &mut Gba, mode: SioMode) {
    // SI floats high with no cable, so every received bit is 1
    match mode {
        smNormal8 => {
            gba.serial.siodata8 = (gba.serial.siodata8 & 0xFF00u16) | 0x00FFu16;
        }
        smNormal32 => {
            gba.serial.siodata32 = 0xFFFFFFFFu32;
        }
        _ => {}
    }
    finish_sio_transfer(gba);
}

// --- Loopback driver: SO wired back to SI ---

pub fn loopback_sio_driver_pin_state(gba: &mut Gba, mode: SioMode) -> u16 {
    match mode {
        smNormal8 | smNormal32 => {
            let so = if bit(gba.serial.siocnt, 3) { 1u16 } else { 0u16 };
            0x01u16 | (so << 2) | (so << 3) // SC=1, SD=0, SI=SO, SO
        }
        smGeneralPurpose => {
            let dir = (gba.serial.rcnt >> 4) & 0x0Fu16;
            let data = gba.serial.rcnt & 0x0Fu16;
            let mut pins = (!dir & 0x0Fu16) | (dir & data);
            if bit(dir, 3) && !bit(dir, 2) {
                // SO driven, SI is an input
                pins = (pins & !0x4u16) | ((pins >> 1) & 0x4u16); // SI = SO
            }
            pins
        }
        _ => sio_driver_pin_state(gba, mode),
    }
}

pub fn loopback_sio_driver_siocnt_status(gba: &mut Gba, mode: SioMode) -> u16 {
    match mode {
        smMulti => 0x0008u16, // SD=1 (1-unit bus all ready), SI=0 (parent), ID=0, Error=0
        _ => sio_driver_siocnt_status(gba, mode),
    }
}

pub fn loopback_sio_driver_start(gba: &mut Gba, mode: SioMode) {
    match mode {
        smNormal8 | smNormal32 => {
            let internal_clock = bit(gba.serial.siocnt, 0);
            if internal_clock {
                let c = normal_transfer_cycles(gba);
                schedule_sio_completion(gba, c);
            }
        }
        smMulti => {
            let c = multi_transfer_cycles(gba);
            schedule_sio_completion(gba, c); // we are parent
        }
        _ => {}
    }
}

pub fn loopback_sio_driver_complete(gba: &mut Gba, mode: SioMode) {
    match mode {
        smNormal8 | smNormal32 => {} // own bits clocked back in: data registers unchanged
        smMulti => {
            gba.serial.multi_recv[0] = gba.serial.siodata8;
            gba.serial.multi_recv[1] = 0xFFFFu16;
            gba.serial.multi_recv[2] = 0xFFFFu16;
            gba.serial.multi_recv[3] = 0xFFFFu16;
        }
        _ => {}
    }
    finish_sio_transfer(gba);
}

// ==================== Serial implementation ====================

pub fn new_serial(gba: &mut Gba) -> Serial {
    let _ = gba;
    Serial {
        driver: Some(Box::new(SioDriver { kind: SioDriverKind::Null })),
        ..Default::default()
    }
}

/// Bind a link-cable driver. Drivers are not serialized.
pub fn set_sio_driver(gba: &mut Gba, drv: SioDriver) {
    if gba.serial.driver.is_some() {
        sio_detached(gba);
    }
    gba.serial.driver = Some(Box::new(drv));
    sio_attached(gba);
}

// --- SIOCNT read masking: per-mode read-only bits come from the driver ---

pub fn read_siocnt(gba: &mut Gba) -> u16 {
    let mode = sio_mode(gba);
    let status = sio_siocnt_status(gba, mode);
    let mut v = gba.serial.siocnt;
    match mode {
        smNormal8 | smNormal32 => {
            v = (v & 0x7F8Bu16) | (status & 0x0004u16); // bit 2 SI; 4-6, 15 zero
        }
        smMulti => {
            v = (v & 0x7F83u16) | (status & 0x007Cu16); // bits 2-6 SI/SD/ID/err
        }
        smUart => {
            v = (v & 0x7FAFu16) | (status & 0x0050u16); // bits 4, 6 flags
        }
        smGeneralPurpose | smJoyBus => {
            // uses normal-mode masking.
            v = (v & 0x7F8Bu16) | (status & 0x0004u16);
        }
    }
    v
}

// --- RCNT read masking ---

pub fn read_rcnt(gba: &mut Gba) -> u16 {
    let mut v = gba.serial.rcnt;
    v = v & !0x3E00u16; // bits 9-13 always 0
    let mode = sio_mode(gba);
    let pins = sio_pin_state(gba, mode);
    match mode {
        smNormal8 | smNormal32 | smMulti | smUart => {
            v = v & 0x41F0u16; // keep bits 14, 8-4; bits 0-3 are the pins
            v = v | pins;
        }
        smGeneralPurpose => {
            v = (v & !0x000Fu16) | pins;
        }
        smJoyBus => {
            v = (v & !0x000Fu16) | pins;
        }
    }
    v
}

// --- Transfer logic ---

pub fn serial_transfer_complete(gba: &mut Gba) {
    let mode = sio_mode(gba);
    sio_complete(gba, mode);
}

pub fn write_siocnt(gba: &mut Gba, old_val: u16) {
    let mode = sio_mode(gba);

    let start_rising = !bit(old_val, 7) && bit(gba.serial.siocnt, 7);
    // A normal-mode transfer started on the external clock begins when SC is
    // switched to internal with Start still set.
    let clock_to_internal = (mode == smNormal8 || mode == smNormal32)
        && bit(old_val, 7)
        && bit(gba.serial.siocnt, 7)
        && !bit(old_val, 0)
        && bit(gba.serial.siocnt, 0);
    if start_rising || clock_to_internal {
        sio_start(gba, mode);
    }
}

pub fn notify_mode_change(gba: &mut Gba, old_mode: SioMode) {
    let new_mode = sio_mode(gba);
    if new_mode != old_mode {
        sio_mode_changed(gba, old_mode, new_mode);
    }
}

// --- JOYCNT: bits 0-2 write-1-to-acknowledge, bit 6 IRQ enable, rest 0 ---

pub fn write_joycnt(gba: &mut Gba, value: u8, byte_num: u32) {
    if byte_num == 0 {
        let ack_bits = value & 0x07u8;
        gba.serial.joycnt = gba.serial.joycnt & !(ack_bits as u16);
        gba.serial.joycnt = (gba.serial.joycnt & !0x0040u16) | ((value as u16) & 0x0040u16);
    }
}

/// Nim `[]` on Serial.
pub fn serial_read(gba: &mut Gba, io_addr: u32) -> u8 {
    match io_addr {
        0x120..=0x123 => {
            // SIODATA32 in normal 32-bit mode, SIOMULTI0-1 receive latches in multi
            let mode = sio_mode(gba);
            if mode == smNormal32 {
                let shift = 8 * (io_addr - 0x120);
                (gba.serial.siodata32 >> shift) as u8
            } else if mode == smMulti {
                read(gba.serial.multi_recv[((io_addr - 0x120) / 2) as usize], (io_addr & 1) as isize)
            } else {
                0u8
            }
        }
        0x124..=0x125 => {
            if sio_mode(gba) == smMulti {
                read(gba.serial.multi_recv[2], (io_addr & 1) as isize)
            } else {
                0u8
            }
        }
        0x126..=0x127 => {
            if sio_mode(gba) == smMulti {
                read(gba.serial.multi_recv[3], (io_addr & 1) as isize)
            } else {
                0u8
            }
        }
        0x128..=0x129 => {
            let v = read_siocnt(gba);
            read(v, (io_addr & 1) as isize)
        }
        0x12A..=0x12B => {
            // SIODATA8 / SIOMLT_SEND: not readable in UART mode
            let mode = sio_mode(gba);
            if mode == smUart {
                0u8
            } else {
                read(gba.serial.siodata8, (io_addr & 1) as isize)
            }
        }
        0x134..=0x135 => {
            let v = read_rcnt(gba);
            read(v, (io_addr & 1) as isize)
        }
        0x136..=0x139 => 0u8,
        0x140..=0x141 => read(gba.serial.joycnt, (io_addr & 1) as isize),
        0x142..=0x14F => 0u8,
        0x150..=0x153 => 0u8, // JOY_RECV: not CPU-readable
        0x154..=0x157 => 0u8, // JOY_TRANS: write-only from the CPU side
        0x158..=0x159 => read(gba.serial.joystat, (io_addr & 1) as isize),
        0x15A..=0x15B => 0u8,
        _ => 0u8,
    }
}

/// Nim `[]=` on Serial.
pub fn serial_write(gba: &mut Gba, io_addr: u32, value: u8) {
    match io_addr {
        0x120..=0x123 => {
            // SIODATA32 / SIOMULTI0-1: stored regardless of mode
            let shift = 8 * (io_addr - 0x120);
            let mask = !(0xFFu32 << shift);
            gba.serial.siodata32 = (gba.serial.siodata32 & mask) | ((value as u32) << shift);
        }
        0x124..=0x125 => write(&mut gba.serial.siomulti2, value, (io_addr & 1) as isize),
        0x126..=0x127 => write(&mut gba.serial.siomulti3, value, (io_addr & 1) as isize),
        0x128..=0x129 => {
            let old_val = gba.serial.siocnt;
            let old_mode = sio_mode(gba);
            write(&mut gba.serial.siocnt, value, (io_addr & 1) as isize);
            notify_mode_change(gba, old_mode);
            write_siocnt(gba, old_val);
            // PORT: dropped when defined(linkTrace)
        }
        0x12A..=0x12B => {
            write(&mut gba.serial.siodata8, value, (io_addr & 1) as isize);
        }
        0x134..=0x135 => {
            let old_mode = sio_mode(gba);
            write(&mut gba.serial.rcnt, value, (io_addr & 1) as isize);
            notify_mode_change(gba, old_mode);
        }
        0x136..=0x139 => {}
        0x140..=0x141 => write_joycnt(gba, value, io_addr & 1),
        0x142..=0x14F => {}
        0x150..=0x153 => {} // JOY_RECV: not CPU-writable
        0x154..=0x157 => {
            let shift = 8 * (io_addr - 0x154);
            let mask = !(0xFFu32 << shift);
            gba.serial.joy_trans = (gba.serial.joy_trans & mask) | ((value as u32) << shift);
        }
        0x158..=0x159 => {
            // JOYSTAT: only bits 4-5 (general purpose) are CPU-writable
            if (io_addr & 1) == 0 {
                gba.serial.joystat =
                    (gba.serial.joystat & !0x0030u16) | ((value as u16) & 0x0030u16);
            }
        }
        0x15A..=0x15B => {}
        _ => {}
    }
}
