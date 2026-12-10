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

impl GbPrinter {
    pub fn render_buffer_to_strip(&mut self, palette: u8) {
        let bands = self.buffer.len() as isize / (PRN_BAND_TILES * 16);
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
                    let lo = (self.buffer[off as usize] >> bit) & 1;
                    let hi = (self.buffer[(off + 1) as usize] >> bit) & 1;
                    let shade = (hi << 1) | lo;
                    self.strip.push((palette >> (shade * 2)) & 3);
                }
            }
        }
    }

    pub fn emit_strip(&mut self) {
        if self.strip.len() as isize / 160 >= PRN_MIN_PHOTO_ROWS {
            self.outbox.push(self.strip.clone());
        }
        self.strip = Vec::new();
    }
}

// ---- per-frame time -------------------------------------------------------

pub const PRN_TIMEOUT_FRAMES: isize = 6; // 100 ms at 59.7 fps

impl GbPrinter {
    pub fn printing(&self) -> bool {
        self.print_left > 0
    }

    pub fn tick_frame(&mut self) {
        self.idle_frames += 1;
        if self.idle_frames >= PRN_TIMEOUT_FRAMES
            && self.print_left == 0
            && (self.state != psMagic1 || self.buffer.len() > 0 || self.status != 0)
        {
            self.state = psMagic1;
            self.buffer.truncate(0);
            self.status = if PRN_DONE_HOLD { self.status & ST_FULL } else { 0u8 };
        }
        if self.print_left > 0 {
            self.print_left -= 1;
            if self.print_left == 0 {
                if PRN_STATUS_SEQUENCE {
                    self.status = self.status & !ST_PRINTING; // $06 -> $04
                }
                if self.feed_after {
                    self.emit_strip();
                }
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

impl GbPrinter {
    pub fn exec_command(&mut self) {
        match self.cmd & 0x0F {
            0x01 => {
                // INIT: clear the RAM buffer (NOT the strip)
                self.buffer.truncate(0);
                self.status = 0;
                self.print_left = 0;
            }
            0x02 => {
                // PRINT: payload = sheets, margins, palette, exposure
                if self.payload.len() >= 4 {
                    let sheets = self.payload[0];
                    let palette = self.payload[2];
                    let rows_before = self.strip.len() as isize / 160;
                    self.render_buffer_to_strip(palette);
                    let printed_rows = self.strip.len() as isize / 160 - rows_before;
                    self.buffer.truncate(0);
                    self.feed_after = sheets != 0;
                    self.print_left =
                        core::cmp::max(30, printed_rows * PRN_FRAMES_PER_ROW_NUM / PRN_FRAMES_PER_ROW_DEN);
                    if PRN_STATUS_SEQUENCE {
                        // The waiting data becomes the print: $08 -> $06.
                        self.status = (self.status & !ST_DATA) | ST_FULL | ST_PRINTING;
                    }
                }
            }
            0x04 => {
                // DATA: append a band (empty payload = the conventional flush)
                let chunk = if self.compressed { rle_decode(&self.payload) } else { self.payload.clone() };
                if chunk.len() as isize == PRN_BAND_TILES * 16 {
                    if self.buffer.len() as isize + chunk.len() as isize <= PRN_MAX_IMAGE {
                        self.buffer.extend_from_slice(&chunk);
                    }
                }
                if PRN_STATUS_SEQUENCE {
                    if self.payload.len() > 0 {
                        // $04 -> $08, not $0C. A running print keeps its $06.
                        if self.print_left == 0 {
                            self.status = self.status & !ST_FULL;
                        }
                        self.status = self.status | ST_DATA;
                    }
                }
            }
            0x08 => {
                // BREAK: abort
                self.print_left = 0;
                self.buffer.truncate(0);
                self.status = 0;
            }
            0x0F => {
                // STATUS inquiry: nothing to execute
            }
            _ => {
                self.status = self.status | ST_PACKET; // unknown command
            }
        }
    }

    // ---- the byte engine ------------------------------------------------------

    pub fn log_pair(&mut self, rx: u8, tx: u8) {
        if self.log.len() >= 512 {
            self.log.remove(0);
        }
        self.log.push(((rx as u16) << 8) | (tx as u16));
    }

    pub fn feed(&mut self, b: u8) -> u8 {
        let result: u8;
        self.idle_frames = 0; // any traffic re-arms the 100 ms timeout (tick_frame)
        match self.state {
            psMagic1 => {
                result = 0;
                if b == 0x88 {
                    self.state = psMagic2;
                }
            }
            psMagic2 => {
                result = 0;
                if b == 0x33 {
                    self.state = psCmd;
                } else if b != 0x88 {
                    self.state = psMagic1;
                }
            }
            psCmd => {
                result = 0;
                self.cmd = b;
                self.chk = b as u16;
                self.state = psCompress;
            }
            psCompress => {
                result = 0;
                self.compressed = (b & 1) != 0;
                self.chk += b as u16;
                self.state = psLenLo;
            }
            psLenLo => {
                result = 0;
                self.length = b as isize;
                self.chk += b as u16;
                self.state = psLenHi;
            }
            psLenHi => {
                result = 0;
                self.length = self.length | ((b as isize) << 8);
                self.chk += b as u16;
                self.data_left = self.length;
                self.payload.truncate(0);
                self.state = if self.length > 0 { psData } else { psChkLo };
            }
            psData => {
                result = 0;
                if (self.payload.len() as isize) < PRN_MAX_IMAGE {
                    self.payload.push(b);
                }
                self.chk += b as u16;
                self.data_left -= 1;
                if self.data_left <= 0 {
                    self.state = psChkLo;
                }
            }
            psChkLo => {
                result = 0;
                self.chk_recv = b as u16;
                self.state = psChkHi;
            }
            psChkHi => {
                result = 0;
                self.chk_recv = self.chk_recv | ((b as u16) << 8);
                self.state = psAck;
            }
            psAck => {
                result = 0x81; // device id / alive
                // The status reply is taken here; the command executes after it.
                if self.chk_recv != self.chk {
                    self.status = self.status | 0x01;
                } else {
                    self.status = self.status & !0x01u8;
                }
                self.reply = self.status;
                if PRN_INIT_REPLY_CLEAN {
                    // INIT answers with the status it is about to leave.
                    if (self.cmd & 0x0F) == 0x01 && (self.status & 0x01) == 0 {
                        self.reply = 0;
                    }
                }
                self.state = psStatus;
            }
            psStatus => {
                result = self.reply; // latched at psAck, pre-execution
                if (self.status & 0x01) == 0 {
                    self.exec_command();
                }
                self.state = psMagic1;
            }
        }
        self.log_pair(b, result);
        result
    }

    // ---- runahead snapshot ----------------------------------------------------

    /// Field-wise copy for run-ahead snapshots (`log` is not copied, as in Nim).
    pub fn copy_into(&self, dst: &mut GbPrinter) {
        dst.state = self.state;
        dst.cmd = self.cmd;
        dst.compressed = self.compressed;
        dst.length = self.length;
        dst.data_left = self.data_left;
        dst.payload = self.payload.clone();
        dst.chk = self.chk;
        dst.chk_recv = self.chk_recv;
        dst.status = self.status;
        dst.reply = self.reply;
        dst.buffer = self.buffer.clone();
        dst.strip = self.strip.clone();
        dst.print_left = self.print_left;
        dst.feed_after = self.feed_after;
        dst.outbox = self.outbox.clone();
        dst.muted = self.muted;
        dst.idle_frames = self.idle_frames;
    }

    pub fn clone(&self) -> GbPrinter {
        let mut result = new_gb_printer();
        self.copy_into(&mut result);
        result
    }

    // ---- rewind ---------------------------------------------------------------

    pub fn resync(&mut self) {
        self.state = psMagic1;
        self.cmd = 0;
        self.compressed = false;
        self.length = 0;
        self.data_left = 0;
        self.payload = Vec::new();
        self.chk = 0;
        self.chk_recv = 0;
    }
}

// ---- serial drivers -------------------------------------------------------

impl GbPrinterDriver {
    pub fn gb_printer_driver_serial_peer_committed(&self) -> bool {
        // A fed byte cannot be un-fed. See the base method in serial.rs.
        true
    }

    pub fn gb_printer_driver_serial_complete(&mut self, gb: &mut Gb) {
        if self.printer.muted {
            gb.serial.sb = 0x00;
        } else {
            gb.serial.sb = self.printer.feed(gb.serial.out_latch);
        }
        gb.serial_finish_transfer();
    }
}
