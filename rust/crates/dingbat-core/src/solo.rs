//! The machine a front end runs alone, GB or GBA, behind one borrowed enum:
//! the front ends dispatch through it once per call instead of matching the
//! two cores at every site.

use crate::common::cheats::{self, CheatEngine};
use crate::common::input::Input;
use crate::common::rewind::RewindThumb;
use crate::common::serialize::{StateError, bgr555_bytes};
use crate::gb::{GB_HEIGHT, GB_WIDTH, Gb, GbPrinter, GbSerialDriver, GbSerialDriverKind, MbcKind};
use crate::gba::Gba;

pub const GBA_W: isize = 240;
pub const GBA_H: isize = 160;
pub const GB_W: isize = GB_WIDTH as isize;
pub const GB_H: isize = GB_HEIGHT as isize;

pub enum Solo<'a> {
    Gb(&'a mut Gb),
    Gba(&'a mut Gba),
}

/// `$body` with `$g` bound to whichever core it is, for code the same for both.
macro_rules! both {
    ($s:expr, $g:ident => $body:expr) => {
        match $s {
            Solo::Gb($g) => $body,
            Solo::Gba($g) => $body,
        }
    };
}

/// What a run-ahead look puts back: the frame's state, the sound queue's
/// hold on it, the printer (fed bytes the frame has not sent yet).
pub struct Ahead {
    snap: Vec<u8>,
    owns_audio: bool,
    buffer_pos: usize,
    printer: Option<GbPrinter>,
}

impl GbSerialDriver {
    pub fn printer(&mut self) -> Option<&mut GbPrinter> {
        match &mut self.kind {
            GbSerialDriverKind::Printer(d) => Some(&mut d.printer),
            _ => None,
        }
    }
}

impl Gb {
    /// The printer on the cable, when one is.
    pub fn printer(&mut self) -> Option<&mut GbPrinter> {
        self.serial.driver.as_deref_mut()?.printer()
    }
}

impl Solo<'_> {
    pub fn is_gb(&self) -> bool {
        matches!(self, Solo::Gb(_))
    }

    pub fn step_frame(&mut self) {
        both!(self, g => g.step_frame())
    }

    pub fn handle_input(&mut self, input: Input, down: bool) {
        both!(self, g => g.handle_input(input, down))
    }

    pub fn width(&self) -> isize {
        if self.is_gb() { GB_W } else { GBA_W }
    }

    pub fn height(&self) -> isize {
        if self.is_gb() { GB_H } else { GBA_H }
    }

    pub fn framebuffer(&self) -> &[u16] {
        both!(self, g => &g.ppu.framebuffer)
    }

    pub fn state_payload(&mut self) -> Vec<u8> {
        both!(self, g => g.state_payload())
    }

    pub fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        both!(self, g => g.apply_state_payload(payload))
    }

    pub fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8> {
        both!(self, g => g.state_bytes(thumbnail))
    }

    /// A state file onto the machine: false, the machine untouched, when it
    /// is refused. The printer starts over: its protocol is not in the state.
    /// A GBA state kept in an online session has its clock frozen.
    pub fn load_state(&mut self, data: &[u8]) -> bool {
        let ok = both!(self, g => g.load_state_bytes(data));
        if ok {
            if let Solo::Gba(g) = self {
                g.thaw_rtc();
            }
            self.printer_resync();
        }
        ok
    }

    /// `payload` as the machine's new now (a rewind step, a commit, a clip
    /// anchor): as apply_state_payload, the printer starting over.
    pub fn jump_to(&mut self, payload: &[u8]) -> Result<(), StateError> {
        self.apply_state_payload(payload)?;
        self.printer_resync();
        Ok(())
    }

    fn printer_resync(&mut self) {
        if let Some(p) = self.printer() {
            p.resync();
        }
    }

    pub fn printer(&mut self) -> Option<&mut GbPrinter> {
        match self {
            Solo::Gb(g) => g.printer(),
            Solo::Gba(_) => None,
        }
    }

    /// What reaches the battery file; empty with none (a GB cart without a
    /// battery has nothing to lose).
    pub fn save_chip(&self) -> Vec<u8> {
        match self {
            Solo::Gb(g) if g.cartridge.has_battery => g.cartridge.ram.clone(),
            Solo::Gb(_) => Vec::new(),
            Solo::Gba(g) => g.storage.memory.clone(),
        }
    }

    pub fn write_save(&mut self) {
        match self {
            Solo::Gb(g) => g.cartridge.mbc_save(),
            Solo::Gba(g) => g.write_save(),
        }
    }

    pub fn turbo(&self) -> bool {
        both!(self, g => g.apu.turbo)
    }

    pub fn set_turbo(&mut self, on: bool) {
        both!(self, g => g.apu.turbo = on)
    }

    pub fn set_pitch_correct_ff(&mut self, on: bool) {
        match self {
            Solo::Gb(g) => g.apu.set_pitch_correct_ff(on),
            Solo::Gba(g) => g.set_pitch_correct_ff(on),
        }
    }

    pub fn set_audio_silent(&mut self, on: bool) {
        match self {
            Solo::Gb(g) => g.apu.silent = on,
            Solo::Gba(g) => g.set_audio_silent(on),
        }
    }

    /// Bit i set mutes channel i (GB: four, GBA: six).
    pub fn set_channel_mutes(&mut self, bits: i32) {
        let mask = both!(self, g => &mut g.apu.channel_mask[..]);
        for (i, on) in mask.iter_mut().enumerate() {
            *on = (bits & (1i32 << i)) == 0;
        }
    }

    pub fn cheats(&mut self) -> Option<&mut CheatEngine> {
        both!(self, g => g.cheats.as_deref_mut())
    }

    pub fn refresh_cheat_rom_patches(&mut self) {
        both!(self, g => g.refresh_cheat_rom_patches())
    }

    /// Replaces the cheat list with `.cht` text; the parse errors
    /// (CheatEngine::errors), or None with no cheat engine.
    pub fn load_cheats(&mut self, text: &str) -> Option<String> {
        cheats::deserialize(self.cheats()?, text);
        self.refresh_cheat_rom_patches();
        Some(self.cheats()?.errors())
    }

    pub fn rumble(&self) -> bool {
        match self {
            Solo::Gb(g) => g.cartridge.mbc_rumble(),
            Solo::Gba(g) => g.gpio_rumble(),
        }
    }

    /// 0 none, 1 an accelerometer (MBC7, GBA tilt), 2 a gyro rate sensor.
    pub fn tilt_kind(&self) -> i32 {
        match self {
            Solo::Gb(g) if matches!(g.cartridge.kind, MbcKind::Mbc7(_)) => 1,
            Solo::Gba(g) if g.bus.tilt_present => 1,
            Solo::Gba(g) if g.bus.gpio.gyro_present => 2,
            _ => 0,
        }
    }

    /// -1..1 per axis; a gyro cart takes x as its rotation rate.
    pub fn set_tilt(&mut self, x: f64, y: f64) {
        match self {
            Solo::Gb(g) => g.cartridge.set_accelerometer(x, y),
            Solo::Gba(g) if g.bus.tilt_present => {
                g.bus.tilt_in_x = x;
                g.bus.tilt_in_y = y;
            }
            Solo::Gba(g) if g.bus.gpio.gyro_present => g.bus.gpio.gyro_z = x,
            Solo::Gba(_) => {}
        }
    }

    /// The rewind ring's thumbnail: the frame as BGR555 bytes.
    pub fn rewind_thumb(&self) -> RewindThumb {
        let n = (self.width() * self.height()) as usize;
        RewindThumb { w: self.width(), h: self.height(), pixels: bgr555_bytes(&self.framebuffer()[..n]) }
    }

    /// Run-ahead (docs/run-ahead.md), first half: this frame's state kept and
    /// the sound switched off, for frames that are looked at and undone.
    pub fn ahead_begin(&mut self) -> Ahead {
        let snap = self.state_payload();
        let printer = self.printer().map(|p| p.clone());
        let (owns_audio, buffer_pos) = both!(self, g => {
            let a = (g.apu.owns_audio, g.apu.buffer_pos);
            g.apu.silent = true;
            g.apu.lookahead = true;
            g.apu.owns_audio = false;
            a
        });
        Ahead { snap, owns_audio, buffer_pos, printer }
    }

    /// Second half: the picture the frames ahead left goes to `frame` (the
    /// framebuffer is state, so the restore would take it back) and the
    /// machine returns to the frame `a` kept. The canonical frame's sound
    /// stays queued, its part-filled buffer too.
    pub fn ahead_end(&mut self, a: Ahead, silent: bool, frame: &mut Vec<u16>) {
        both!(self, g => g.apu.silent = silent);
        if let (Some(saved), Some(p)) = (a.printer, self.printer()) {
            saved.copy_into(p);
        }
        let n = (self.width() * self.height()) as usize;
        frame.resize(n, 0);
        frame.copy_from_slice(&self.framebuffer()[..n]);
        // made from this build one call ago: it applies
        let _ = self.apply_state_payload(&a.snap);
        both!(self, g => {
            g.apu.lookahead = false;
            g.apu.owns_audio = a.owns_audio;
            g.apu.buffer_pos = a.buffer_pos;
        });
    }

    /// `n` frames ahead with the held input, their picture into `frame`, the
    /// machine back where it was.
    pub fn run_ahead(&mut self, n: isize, silent: bool, frame: &mut Vec<u16>) {
        let a = self.ahead_begin();
        for _ in 0..n {
            self.step_frame();
        }
        self.ahead_end(a, silent, frame);
    }
}
