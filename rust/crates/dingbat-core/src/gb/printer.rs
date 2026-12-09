//! Port of `src/dingbat/gb/printer.nim`: the Game Boy Printer, a
//! `GbSerialDriver` (serial.rs). Protocol notes are in the Nim file.

use super::*;

pub const PRN_MAX_IMAGE: isize = 160 * 200 / 4; // 8 KiB printer RAM
pub const PRN_BAND_TILES: isize = 40; // DATA bands are 20x2 tiles
pub const PRN_FRAMES_PER_ROW_NUM: isize = 15;
pub const PRN_FRAMES_PER_ROW_DEN: isize = 2;
pub const PRN_MIN_PHOTO_ROWS: isize = 24;

pub const ST_CHECKSUM: u8 = 0x01u8;
pub const ST_PRINTING: u8 = 0x02u8;
pub const ST_FULL: u8 = 0x04u8;
pub const ST_DATA: u8 = 0x08u8;
pub const ST_PACKET: u8 = 0x10u8;

knob!(PRN_STATUS_SEQUENCE: bool = true);
knob!(PRN_DONE_HOLD: bool = true);
knob!(PRN_INIT_REPLY_CLEAN: bool = true);

nim_enum! {
    pub enum PrnState {
        psMagic1, psMagic2, psCmd, psCompress, psLenLo, psLenHi,
        psData, psChkLo, psChkHi, psAck, psStatus,
    }
}
pub use PrnState::*;

#[derive(Clone, Default)]
pub struct GbPrinter {
    pub state: PrnState,
    pub cmd: u8,
    pub compressed: bool,
    pub length: isize,
    pub data_left: isize,
    pub payload: Vec<u8>,
    pub chk: u16,
    pub chk_recv: u16,
    pub status: u8,
    pub reply: u8,
    pub buffer: Vec<u8>,
    pub strip: Vec<u8>,
    pub print_left: isize,
    pub feed_after: bool,
    pub outbox: Vec<Vec<u8>>,
    pub log: Vec<u16>,
    pub muted: bool,
    pub idle_frames: isize,
}

/// Nim `GbPrinterDriver = ref object of GbSerialDriver` (the base has no
/// fields). PORT: Nim's `printer` is a `ref` the front end also holds; here
/// the driver owns it and a front end reaches it through `gb.serial.driver`
/// (`printer_driver()`).
#[derive(Clone, Default)]
pub struct GbPrinterDriver {
    pub printer: GbPrinter,
}

impl GbSerialDriver {
    #[inline]
    pub fn printer_driver(&mut self) -> &mut GbPrinterDriver {
        match &mut self.kind {
            GbSerialDriverKind::Printer(x) => x,
            _ => panic!("serial driver is not GbPrinterDriver"),
        }
    }
    #[inline]
    pub fn printer_driver_ref(&self) -> &GbPrinterDriver {
        match &self.kind {
            GbSerialDriverKind::Printer(x) => x,
            _ => panic!("serial driver is not GbPrinterDriver"),
        }
    }
}

pub fn new_gb_printer() -> GbPrinter {
    GbPrinter { payload: Vec::new(), buffer: Vec::new(), strip: Vec::new(), outbox: Vec::new(), ..Default::default() }
}

// ---- image assembly -------------------------------------------------------

pub fn render_buffer_to_strip(prn: &mut GbPrinter, palette: u8) {
    let bands = prn.buffer.len() as isize / (PRN_BAND_TILES * 16);
    for band in 0..bands {
        let base = band * PRN_BAND_TILES * 16;
        for y in 0..16isize {
            let tile_row = y >> 3;
            let y7 = y & 7;
            for x in 0..160isize {
                let tile_col = x >> 3;
                let tile_idx = tile_row * 20 + tile_col;
                let off = base + tile_idx * 16 + y7 * 2;
                let bit = 7 - (x & 7);
                let lo = (prn.buffer[off as usize] >> bit) & 1;
                let hi = (prn.buffer[(off + 1) as usize] >> bit) & 1;
                let shade = (hi << 1) | lo;
                prn.strip.push((palette >> (shade * 2)) & 3);
            }
        }
    }
}

pub fn emit_strip(prn: &mut GbPrinter) {
    if prn.strip.len() as isize / 160 >= PRN_MIN_PHOTO_ROWS {
        prn.outbox.push(prn.strip.clone());
    }
    prn.strip = Vec::new();
}

// ---- per-frame time -------------------------------------------------------

pub const PRN_TIMEOUT_FRAMES: isize = 6; // 100 ms at 59.7 fps

pub fn printing(prn: &GbPrinter) -> bool {
    prn.print_left > 0
}

pub fn tick_frame(prn: &mut GbPrinter) {
    prn.idle_frames += 1;
    if prn.idle_frames >= PRN_TIMEOUT_FRAMES
        && prn.print_left == 0
        && (prn.state != psMagic1 || prn.buffer.len() > 0 || prn.status != 0)
    {
        prn.state = psMagic1;
        prn.buffer.truncate(0);
        prn.status = if PRN_DONE_HOLD { prn.status & ST_FULL } else { 0u8 };
    }
    if prn.print_left > 0 {
        prn.print_left -= 1;
        if prn.print_left == 0 {
            if PRN_STATUS_SEQUENCE {
                prn.status = prn.status & !ST_PRINTING; // $06 -> $04
            }
            if prn.feed_after {
                emit_strip(prn);
            }
        }
    }
}

// ---- command execution ----------------------------------------------------

pub fn rle_decode(payload: &[u8]) -> Vec<u8> {
    let mut result: Vec<u8> = Vec::new();
    let mut i: isize = 0;
    while i < payload.len() as isize && (result.len() as isize) < PRN_MAX_IMAGE {
        let b = payload[i as usize] as isize;
        i += 1;
        if (b & 0x80) != 0 {
            if i >= payload.len() as isize {
                break;
            }
            let n = (b & 0x7F) + 2;
            for _ in 0..n {
                result.push(payload[i as usize]);
            }
            i += 1;
        } else {
            let n = (b & 0x7F) + 1;
            for j in 0..n {
                if i + j >= payload.len() as isize {
                    break;
                }
                result.push(payload[(i + j) as usize]);
            }
            i += n;
        }
    }
    result
}

pub fn exec_command(prn: &mut GbPrinter) {
    match prn.cmd & 0x0F {
        0x01 => {
            // INIT: clear the RAM buffer (NOT the strip)
            prn.buffer.truncate(0);
            prn.status = 0;
            prn.print_left = 0;
        }
        0x02 => {
            // PRINT: payload = sheets, margins, palette, exposure
            if prn.payload.len() >= 4 {
                let sheets = prn.payload[0];
                let palette = prn.payload[2];
                let rows_before = prn.strip.len() as isize / 160;
                render_buffer_to_strip(prn, palette);
                let printed_rows = prn.strip.len() as isize / 160 - rows_before;
                prn.buffer.truncate(0);
                prn.feed_after = sheets != 0;
                prn.print_left = core::cmp::max(30, printed_rows * PRN_FRAMES_PER_ROW_NUM / PRN_FRAMES_PER_ROW_DEN);
                if PRN_STATUS_SEQUENCE {
                    // The waiting data becomes the print: $08 -> $06.
                    prn.status = (prn.status & !ST_DATA) | ST_FULL | ST_PRINTING;
                }
            }
        }
        0x04 => {
            // DATA: append a band (empty payload = the conventional flush)
            let chunk = if prn.compressed { rle_decode(&prn.payload) } else { prn.payload.clone() };
            if chunk.len() as isize == PRN_BAND_TILES * 16 {
                if prn.buffer.len() as isize + chunk.len() as isize <= PRN_MAX_IMAGE {
                    prn.buffer.extend_from_slice(&chunk);
                }
            }
            if PRN_STATUS_SEQUENCE {
                if prn.payload.len() > 0 {
                    // $04 -> $08, not $0C. A running print keeps its $06.
                    if prn.print_left == 0 {
                        prn.status = prn.status & !ST_FULL;
                    }
                    prn.status = prn.status | ST_DATA;
                }
            }
        }
        0x08 => {
            // BREAK: abort
            prn.print_left = 0;
            prn.buffer.truncate(0);
            prn.status = 0;
        }
        0x0F => {
            // STATUS inquiry: nothing to execute
        }
        _ => {
            prn.status = prn.status | ST_PACKET; // unknown command
        }
    }
}

// ---- the byte engine ------------------------------------------------------

pub fn log_pair(prn: &mut GbPrinter, rx: u8, tx: u8) {
    if prn.log.len() >= 512 {
        prn.log.remove(0);
    }
    prn.log.push(((rx as u16) << 8) | (tx as u16));
}

pub fn feed(prn: &mut GbPrinter, b: u8) -> u8 {
    let result: u8;
    prn.idle_frames = 0; // any traffic re-arms the 100 ms timeout (tick_frame)
    match prn.state {
        psMagic1 => {
            result = 0;
            if b == 0x88 {
                prn.state = psMagic2;
            }
        }
        psMagic2 => {
            result = 0;
            if b == 0x33 {
                prn.state = psCmd;
            } else if b != 0x88 {
                prn.state = psMagic1;
            }
        }
        psCmd => {
            result = 0;
            prn.cmd = b;
            prn.chk = b as u16;
            prn.state = psCompress;
        }
        psCompress => {
            result = 0;
            prn.compressed = (b & 1) != 0;
            prn.chk += b as u16;
            prn.state = psLenLo;
        }
        psLenLo => {
            result = 0;
            prn.length = b as isize;
            prn.chk += b as u16;
            prn.state = psLenHi;
        }
        psLenHi => {
            result = 0;
            prn.length = prn.length | ((b as isize) << 8);
            prn.chk += b as u16;
            prn.data_left = prn.length;
            prn.payload.truncate(0);
            prn.state = if prn.length > 0 { psData } else { psChkLo };
        }
        psData => {
            result = 0;
            if (prn.payload.len() as isize) < PRN_MAX_IMAGE {
                prn.payload.push(b);
            }
            prn.chk += b as u16;
            prn.data_left -= 1;
            if prn.data_left <= 0 {
                prn.state = psChkLo;
            }
        }
        psChkLo => {
            result = 0;
            prn.chk_recv = b as u16;
            prn.state = psChkHi;
        }
        psChkHi => {
            result = 0;
            prn.chk_recv = prn.chk_recv | ((b as u16) << 8);
            prn.state = psAck;
        }
        psAck => {
            result = 0x81; // device id / alive
            // The status reply is taken here; the command executes after it.
            if prn.chk_recv != prn.chk {
                prn.status = prn.status | 0x01;
            } else {
                prn.status = prn.status & !0x01u8;
            }
            prn.reply = prn.status;
            if PRN_INIT_REPLY_CLEAN {
                // INIT answers with the status it is about to leave.
                if (prn.cmd & 0x0F) == 0x01 && (prn.status & 0x01) == 0 {
                    prn.reply = 0;
                }
            }
            prn.state = psStatus;
        }
        psStatus => {
            result = prn.reply; // latched at psAck, pre-execution
            if (prn.status & 0x01) == 0 {
                exec_command(prn);
            }
            prn.state = psMagic1;
        }
    }
    log_pair(prn, b, result);
    result
}

// ---- runahead snapshot ----------------------------------------------------

/// Field-wise copy for run-ahead snapshots (`log` is not copied, as in Nim).
pub fn copy_into(src: &GbPrinter, dst: &mut GbPrinter) {
    dst.state = src.state;
    dst.cmd = src.cmd;
    dst.compressed = src.compressed;
    dst.length = src.length;
    dst.data_left = src.data_left;
    dst.payload = src.payload.clone();
    dst.chk = src.chk;
    dst.chk_recv = src.chk_recv;
    dst.status = src.status;
    dst.reply = src.reply;
    dst.buffer = src.buffer.clone();
    dst.strip = src.strip.clone();
    dst.print_left = src.print_left;
    dst.feed_after = src.feed_after;
    dst.outbox = src.outbox.clone();
    dst.muted = src.muted;
    dst.idle_frames = src.idle_frames;
}

pub fn clone(prn: &GbPrinter) -> GbPrinter {
    let mut result = new_gb_printer();
    copy_into(prn, &mut result);
    result
}

// ---- rewind ---------------------------------------------------------------

pub fn resync(prn: &mut GbPrinter) {
    prn.state = psMagic1;
    prn.cmd = 0;
    prn.compressed = false;
    prn.length = 0;
    prn.data_left = 0;
    prn.payload = Vec::new();
    prn.chk = 0;
    prn.chk_recv = 0;
}

// ---- serial drivers -------------------------------------------------------

pub fn gb_printer_driver_serial_peer_committed(_drv: &GbPrinterDriver) -> bool {
    // A fed byte cannot be un-fed. See the base method in serial.rs.
    true
}

pub fn gb_printer_driver_serial_complete(drv: &mut GbPrinterDriver, gb: &mut Gb) {
    if drv.printer.muted {
        gb.serial.sb = 0x00;
    } else {
        gb.serial.sb = feed(&mut drv.printer, gb.serial.out_latch);
    }
    serial_finish_transfer(gb);
}
