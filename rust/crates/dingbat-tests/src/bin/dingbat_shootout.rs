// The Game Boy emulator shootout's way in (gbdev/GBEmulatorShootout,
// emulators/dingbat.py): run a ROM without a window, faster than real time, and
// write its last screen to stdout as a PPM.
//
//   dingbat_shootout <rom> <DMG|CGB|SGB> <seconds>
//
// The adapter lives in another repository, so these arguments cannot change.
#![forbid(unsafe_code)]

use dingbat_core::gb::{self, GB_HEIGHT, GB_WIDTH, types::GbRevision};
use dingbat_util::image::{bgr555_rgb, ppm};
use std::io::Write;

/// What the shootout gives every emulator past a test's own time: a second to
/// start and five to spare.
const GRACE: f64 = 6.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rom, model, seconds] = args.as_slice() else {
        return Err("usage: dingbat_shootout <rom> <DMG|CGB|SGB> <seconds>".into());
    };
    let cgb = match model.as_str() {
        "CGB" => true,
        "DMG" | "SGB" => false,
        _ => return Err(format!("unknown model: {model}").into()),
    };
    // From bytes: no .sav is read or left beside the ROM.
    let mut emu = gb::gb::new_gb_from_bytes(std::fs::read(rom)?, None, true, false, cgb, !cgb)?;
    emu.sgb_requested = model == "SGB";
    if cgb {
        // The revision the SameSuite references were taken on.
        emu.gb_set_revision(GbRevision::CgbE);
    }
    emu.post_init();
    for _ in 0..((seconds.parse::<f64>()? + GRACE) * 60.0) as u32 {
        emu.step_frame();
    }
    let screen = ppm(GB_WIDTH, GB_HEIGHT, &emu.ppu.framebuffer, bgr555_rgb);
    std::io::stdout().write_all(&screen)?;
    Ok(())
}
