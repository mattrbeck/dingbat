//! What an app does around a DS that is not the machine: telling a DS game
//! by its header, the firmware flash it keeps per console, and the sound
//! each frame hands the audio queue.

use crate::common::rom_exts::ROM_EXTS;
use crate::common::timestretch::TimeStretch;
use crate::nds::boot;
use crate::nds::types::Nds;
use crate::nds::sched::FRAME_CYCLES;
use crate::nds::spu;

/// GBATEK's header checks, as the web's NdsUtil.looksLikeNdsRom: the logo's
/// CRC CF56h at 15Ch, or the header CRC16 at 15Eh over 000h..15Dh.
pub fn looks_like_nds_rom(head: &[u8]) -> bool {
    if head.len() < 0x200 {
        return false;
    }
    let logo = u16::from_le_bytes([head[0x15C], head[0x15D]]);
    if logo == 0xCF56 {
        return true;
    }
    u16::from_le_bytes([head[0x15E], head[0x15F]]) == boot::crc16(&head[0..=0x15D], 0xFFFF)
}

/// A DS game: `.nds`, or a file of another name (not a GB/GBA one or a
/// zip) whose header passes the DS checks.
pub fn is_nds_file(path: &str) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_default();
    if ext == ".nds" {
        return true;
    }
    if ROM_EXTS.contains(&ext.as_str()) || ext == ".zip" {
        return false;
    }
    let Ok(f) = std::fs::File::open(path) else { return false };
    let mut head = Vec::with_capacity(0x200);
    if std::io::Read::read_to_end(&mut std::io::Read::take(f, 0x200), &mut head).is_err() {
        return false;
    }
    looks_like_nds_rom(&head)
}

// The firmware flash (docs/nds/web.md "Firmware settings"): one per console,
// shared by every DS game, kept with the base it was written on: "built-in"
// or the dump's signature (fnv1a32 ":" length, the web's saveSignature). The
// next boot uses it only on that base. Over a dump: the written image whole.
// On the built-in firmware: only its user area, laid over this build's
// synth_firmware, so later fixes to the built-in header or wifi calibration
// still reach it.

const FW_BUILTIN: &[u8] = b"built-in";
/// The record's trailer: base bytes, base length (u32 LE), this magic.
const FLASH_MAGIC: &[u8] = b"DGBNDSFW";

pub fn fw_base_of(dump: &[u8]) -> Vec<u8> {
    if dump.is_empty() {
        return FW_BUILTIN.to_vec();
    }
    let mut h = 0x811c9dc5u32;
    for &b in dump {
        h = (h ^ b as u32).wrapping_mul(0x01000193);
    }
    format!("{}:{}", h, dump.len()).into_bytes()
}

/// [020h]*8 - 400h to + 200h: the three access points and both user
/// settings copies (3FE00h when the header says nothing usable).
fn fw_user_area(img: &[u8]) -> (usize, usize) {
    let mut u = if img.len() >= 0x22 { u16::from_le_bytes([img[0x20], img[0x21]]) as usize * 8 } else { 0 };
    if u == 0 || u + 0x200 > img.len() {
        u = 0x3FE00;
    }
    (u.saturating_sub(0x400), u + 0x200)
}

/// `base` with `written`'s user area; empty when the two place it apart.
fn fw_overlay_user(base: &[u8], written: &[u8]) -> Vec<u8> {
    let (s, e) = fw_user_area(base);
    if fw_user_area(written) != (s, e) || written.len() < e || base.len() < e {
        return Vec::new();
    }
    let mut result = base.to_vec();
    result[s..e].copy_from_slice(&written[s..e]);
    result
}

/// A flash record's (image, base); both empty when `raw` is not one.
pub fn parse_flash_record(raw: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let m = FLASH_MAGIC.len();
    if raw.len() < m + 4 || &raw[raw.len() - m..] != FLASH_MAGIC {
        return (Vec::new(), Vec::new());
    }
    let lp = raw.len() - m - 4;
    let blen = u32::from_le_bytes([raw[lp], raw[lp + 1], raw[lp + 2], raw[lp + 3]]) as usize;
    if blen > lp {
        return (Vec::new(), Vec::new());
    }
    (raw[..lp - blen].to_vec(), raw[lp - blen..lp].to_vec())
}

/// The bytes of a flash record for `image` written on `base`.
pub fn flash_record(image: &[u8], base: &[u8]) -> Vec<u8> {
    let mut s = image.to_vec();
    s.extend_from_slice(base);
    s.extend_from_slice(&(base.len() as u32).to_le_bytes());
    s.extend_from_slice(FLASH_MAGIC);
    s
}

/// The firmware the next boot gets, from the record file's bytes `record`:
/// the written image on this base, else the dump, else empty (the core
/// synthesizes one).
pub fn firmware_for(record: &[u8], dump: Vec<u8>, base: &[u8]) -> Vec<u8> {
    let (image, rec_base) = parse_flash_record(record);
    if rec_base != base || image.is_empty() {
        return dump;
    }
    if !dump.is_empty() {
        return image;
    }
    let laid = fw_overlay_user(&boot::synth_firmware(), &image);
    if laid.is_empty() { image } else { laid }
}

// ---- Sound out ---------------------------------------------------------

/// The SPU's rate, rounded: 32728 (32728.498).
pub const AUDIO_RATE: isize = (spu::SAMPLE_RATE + 0.5) as isize;
/// SPU sample frames a video frame: 547.
pub const FRAME_SAMPLES: isize = (FRAME_CYCLES / spu::SPU_TICK_CYCLES) as isize;
/// Synced sound this far ahead of playback holds the next frame.
pub const SYNC_AHEAD_BYTES: u32 = 512 * 8;
/// Past this much queued, a synced frame waits for playback.
pub const SYNC_BACKSTOP_BYTES: u32 = 4096 * 8;

/// A frame's samples on their way to the audio queue: volume, then 2x
/// (pitch-corrected or every other frame).
#[derive(Clone, Default)]
pub struct SoundOut {
    out: Vec<f32>,
    stretch: Option<TimeStretch>,
    stretch_on: bool,
    stretch_in: isize,
    stretch_out: isize,
    turbo_parity: bool,
}

impl SoundOut {
    /// A new game's sound: the 2x starts afresh.
    pub fn restart(&mut self) {
        self.stretch_on = false;
    }

    /// This frame's interleaved stereo for the queue, the SPU's buffer
    /// emptied. Asleep or switched off the SPU stands still, but time does
    /// not: a frame's worth of silence keeps the queue's clock pacing the
    /// frames at real speed. `volume` is 0..100.
    pub fn frame(&mut self, nds: &mut Nds, volume: isize, mute: bool, turbo: bool, pitch_correct: bool) -> &[f32] {
        let made = nds.spu.sample_count() as isize;
        let n = if nds.asleep() { made.max(FRAME_SAMPLES) } else { made };
        if n == 0 {
            return &[];
        }
        let silent = mute || volume <= 0;
        let vf = volume.clamp(0, 100) as f32 / 100f32;
        let out = &mut self.out;
        out.resize((2 * n) as usize, 0.0);
        for i in 0..(2 * n) as usize {
            out[i] = if silent || i as isize >= 2 * made {
                0f32
            } else if vf != 1f32 {
                nds.spu.samples[i] * vf
            } else {
                nds.spu.samples[i]
            };
        }
        nds.spu.clear_samples();
        let mut frames = n;
        if turbo {
            if pitch_correct && !silent {
                // WSOLA: every frame in, exactly half as many out over time.
                if !self.stretch_on {
                    match &mut self.stretch {
                        None => self.stretch = Some(TimeStretch::new()),
                        Some(s) => s.reset(),
                    }
                    self.stretch_on = true;
                    self.stretch_in = 0;
                    self.stretch_out = 0;
                }
                let ts = self.stretch.as_mut().unwrap();
                for i in 0..n as usize {
                    ts.push(out[2 * i], out[2 * i + 1]);
                }
                self.stretch_in += n;
                frames = self.stretch_in / 2 - self.stretch_out;
                for o in 0..frames as usize {
                    let (l, r) = ts.pull();
                    out[2 * o] = l;
                    out[2 * o + 1] = r;
                }
                self.stretch_out += frames;
            } else {
                // Every other frame: the octave-up 2x.
                self.stretch_on = false;
                frames = 0;
                for i in 0..n as usize {
                    self.turbo_parity = !self.turbo_parity;
                    if self.turbo_parity {
                        out[2 * frames as usize] = out[2 * i];
                        out[2 * frames as usize + 1] = out[2 * i + 1];
                        frames += 1;
                    }
                }
            }
        } else {
            self.stretch_on = false;
        }
        &out[..(2 * frames) as usize]
    }
}
