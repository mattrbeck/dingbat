//! The Game Boy Printer, a `GbSerialDriver` (serial.rs). Pan Docs, "Gameboy
//! Printer".
//!
//! Every solo GB session keeps one plugged in: the opening INIT completes in
//! ~8 ms, before any prompt could ask (Game Boy Camera Gold errors out
//! otherwise). Packet (GB -> printer), replies in parentheses:
//! 0x88 0x33 (0,0) | cmd (0) | compression (0) | len lo,hi (0,0) |
//! payload xN (0 xN) | checksum lo,hi (0,0) | dummy (0x81) | dummy (STATUS).
//! Checksum = 16-bit sum of cmd..payload. The reply for slot k goes out while
//! byte k is received, so `feed` replies from the state before consuming the
//! byte. A non-0x88 byte outside a packet keeps the parser in Magic1, so
//! aborts and state loads self-heal. The status byte sequence and the games
//! that pin it: docs/dev/gb-derivations.md, "Game Boy Printer status".

use super::*;

pub const PRN_MAX_IMAGE: usize = 160 * 200 / 4; // 8 KiB printer RAM
pub const PRN_BAND_TILES: usize = 40; // DATA bands are 20x2 tiles
// Print time, ~7.5 frames per pixel row (160x144 photo ~18 s). Assumed.
pub const PRN_FRAMES_PER_ROW_NUM: isize = 15;
pub const PRN_FRAMES_PER_ROW_DEN: isize = 2;
pub const PRN_MIN_PHOTO_ROWS: usize = 24;

pub const ST_CHECKSUM: u8 = 0x01u8;
pub const ST_PRINTING: u8 = 0x02u8;
pub const ST_FULL: u8 = 0x04u8;
pub const ST_DATA: u8 = 0x08u8;
pub const ST_PACKET: u8 = 0x10u8;

knob!(PRN_STATUS_SEQUENCE: bool = true);
knob!(PRN_DONE_HOLD: bool = true);
knob!(PRN_INIT_REPLY_CLEAN: bool = true);

ord_enum! {
    pub enum PrnState {
        Magic1, Magic2, Cmd, Compress, LenLo, LenHi,
        Data, ChkLo, ChkHi, Ack, Status,
    }
}

#[derive(Clone, Default)]
pub struct GbPrinter {
    pub state: PrnState,
    pub cmd: u8,
    pub compressed: bool,
    pub length: usize,
    pub data_left: usize,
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

/// The driver owns its printer; a front end reaches it through
/// `gb.serial.driver` (`printer_driver()`).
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
}

// ---- image assembly -------------------------------------------------------

impl GbPrinter {
    pub fn render_buffer_to_strip(&mut self, palette: u8) {
        let bands = self.buffer.len() / (PRN_BAND_TILES * 16);
        for band in 0..bands {
            let base = band * PRN_BAND_TILES * 16;
            for y in 0..16usize {
                let tile_row = y >> 3;
                let y7 = y & 7;
                for x in 0..160usize {
                    let tile_col = x >> 3;
                    let tile_idx = tile_row * 20 + tile_col;
                    let off = base + tile_idx * 16 + y7 * 2;
                    let bit = 7 - (x & 7);
                    let lo = (self.buffer[off] >> bit) & 1;
                    let hi = (self.buffer[off + 1] >> bit) & 1;
                    let shade = (hi << 1) | lo;
                    self.strip.push((palette >> (shade * 2)) & 3);
                }
            }
        }
    }

    pub fn emit_strip(&mut self) {
        if self.strip.len() / 160 >= PRN_MIN_PHOTO_ROWS {
            self.outbox.push(self.strip.clone());
        }
        self.strip = Vec::new();
    }

    /// The oldest finished print into `out` as greyscale, 160 wide, 255 =
    /// white; its height, 0 when none is waiting.
    pub fn take_print(&mut self, out: &mut Vec<u8>) -> usize {
        if self.outbox.is_empty() {
            return 0;
        }
        let shades = self.outbox.remove(0);
        const GRAY: [u8; 4] = [255, 170, 85, 0];
        out.clear();
        out.extend(shades.iter().map(|&s| GRAY[(s & 3) as usize]));
        shades.len() / 160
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
            && (self.state != PrnState::Magic1 || !self.buffer.is_empty() || self.status != 0)
        {
            self.state = PrnState::Magic1;
            self.buffer.clear();
            self.status = if PRN_DONE_HOLD { self.status & ST_FULL } else { 0u8 };
        }
        if self.print_left > 0 {
            self.print_left -= 1;
            if self.print_left == 0 {
                if PRN_STATUS_SEQUENCE {
                    self.status &= !ST_PRINTING; // $06 -> $04
                }
                if self.feed_after {
                    self.emit_strip();
                }
            }
        }
    }
}

// ---- command execution ----------------------------------------------------

/// Pan Docs RLE: control bit 7 set = (len&0x7F)+2 copies of the next byte,
/// clear = (len&0x7F)+1 literal bytes.
pub fn rle_decode(payload: &[u8]) -> Vec<u8> {
    let mut result: Vec<u8> = Vec::new();
    let mut i: usize = 0;
    while i < payload.len() && result.len() < PRN_MAX_IMAGE {
        let b = payload[i] as usize;
        i += 1;
        if (b & 0x80) != 0 {
            if i >= payload.len() {
                break;
            }
            let n = (b & 0x7F) + 2;
            for _ in 0..n {
                result.push(payload[i]);
            }
            i += 1;
        } else {
            let n = (b & 0x7F) + 1;
            for j in 0..n {
                if i + j >= payload.len() {
                    break;
                }
                result.push(payload[i + j]);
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
                self.buffer.clear();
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
                    self.buffer.clear();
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
                // Only a full band is stored (assumed); overflow drops it.
                if chunk.len() == PRN_BAND_TILES * 16 && self.buffer.len() + chunk.len() <= PRN_MAX_IMAGE {
                    self.buffer.extend_from_slice(&chunk);
                }
                if PRN_STATUS_SEQUENCE && !self.payload.is_empty() {
                    // $04 -> $08, not $0C. A running print keeps its $06.
                    if self.print_left == 0 {
                        self.status &= !ST_FULL;
                    }
                    self.status |= ST_DATA;
                }
            }
            0x08 => {
                // BREAK: abort
                self.print_left = 0;
                self.buffer.clear();
                self.status = 0;
            }
            0x0F => {
                // STATUS inquiry: nothing to execute
            }
            _ => {
                self.status |= ST_PACKET; // unknown command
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
            PrnState::Magic1 => {
                result = 0;
                if b == 0x88 {
                    self.state = PrnState::Magic2;
                }
            }
            PrnState::Magic2 => {
                result = 0;
                if b == 0x33 {
                    self.state = PrnState::Cmd;
                } else if b != 0x88 {
                    self.state = PrnState::Magic1;
                }
            }
            PrnState::Cmd => {
                result = 0;
                self.cmd = b;
                self.chk = b as u16;
                self.state = PrnState::Compress;
            }
            PrnState::Compress => {
                result = 0;
                self.compressed = (b & 1) != 0;
                self.chk += b as u16;
                self.state = PrnState::LenLo;
            }
            PrnState::LenLo => {
                result = 0;
                self.length = b as usize;
                self.chk += b as u16;
                self.state = PrnState::LenHi;
            }
            PrnState::LenHi => {
                result = 0;
                self.length |= (b as usize) << 8;
                self.chk += b as u16;
                self.data_left = self.length;
                self.payload.clear();
                self.state = if self.length > 0 { PrnState::Data } else { PrnState::ChkLo };
            }
            PrnState::Data => {
                result = 0;
                if self.payload.len() < PRN_MAX_IMAGE {
                    self.payload.push(b);
                }
                self.chk += b as u16;
                self.data_left -= 1;
                if self.data_left == 0 {
                    self.state = PrnState::ChkLo;
                }
            }
            PrnState::ChkLo => {
                result = 0;
                self.chk_recv = b as u16;
                self.state = PrnState::ChkHi;
            }
            PrnState::ChkHi => {
                result = 0;
                self.chk_recv |= (b as u16) << 8;
                self.state = PrnState::Ack;
            }
            PrnState::Ack => {
                result = 0x81; // device id / alive
                // The status reply is taken here; the command executes after it.
                if self.chk_recv != self.chk {
                    self.status |= 0x01;
                } else {
                    self.status &= !0x01u8;
                }
                self.reply = self.status;
                if PRN_INIT_REPLY_CLEAN {
                    // INIT answers with the status it is about to leave.
                    if (self.cmd & 0x0F) == 0x01 && (self.status & 0x01) == 0 {
                        self.reply = 0;
                    }
                }
                self.state = PrnState::Status;
            }
            PrnState::Status => {
                result = self.reply; // latched at PrnState::Ack, pre-execution
                if (self.status & 0x01) == 0 {
                    self.exec_command();
                }
                self.state = PrnState::Magic1;
            }
        }
        self.log_pair(b, result);
        result
    }

    // ---- runahead snapshot ----------------------------------------------------

    /// Field-wise copy for run-ahead snapshots (`log` is not copied).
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

    #[allow(clippy::should_implement_trait)] // unlike the derived Clone, leaves the log behind
    pub fn clone(&self) -> GbPrinter {
        let mut result = GbPrinter::default();
        self.copy_into(&mut result);
        result
    }

    // ---- rewind ---------------------------------------------------------------

    pub fn resync(&mut self) {
        self.state = PrnState::Magic1;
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
