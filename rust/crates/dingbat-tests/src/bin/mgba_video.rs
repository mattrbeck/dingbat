//! mGBA suite "Video tests": each test draws an "actual" screen through the
//! hardware behaviour under test and an "expected" screen built from plain
//! tiles. The suite only shows them side by side (no automated verdict), so
//! this harness drives the interactive ROM's menus and diffs the two frames.
//!
//!   mgba_video <interactive suite.gba> [out dir for PPMs]
//!
//! The ROM must be upstream's interactive build (a menu, no "ALL DONE"); the
//! auto-run fork the CI uses skips the Video suite. Exit 1 if any test
//! differs.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::Input::*;
use dingbat_core::gba::*;
use std::path::Path;

const Tests: [&str; 7] = [
    "Basic Mode 3",
    "Basic Mode 4",
    "Degenerate OBJ transforms",
    "Layer toggle",
    "Layer toggle 2",
    "OAM Update Delay",
    "Window offscreen reset",
];
const VideoSuiteIndex: isize = 13; // last entry of the suite menu: UP from the top

fn tap(emu: &mut Gba, key: Input) {
    emu.handle_input(key, true);
    for _ in 0..3 {
        emu.step_frame();
    }
    emu.handle_input(key, false);
    for _ in 0..3 {
        emu.step_frame();
    }
}

fn settle(emu: &mut Gba) {
    for _ in 0..12 {
        emu.step_frame();
    }
}

fn write_ppm(path: &Path, fb: &[u16]) {
    let mut s: Vec<u8> = b"P6\n240 160\n255\n".to_vec();
    for &c in fb {
        for sh in [0, 5, 10] {
            let v = ((c >> sh) & 0x1F) as isize;
            s.push(((v << 3) | (v >> 2)) as u8);
        }
    }
    std::fs::write(path, s).expect("write ppm");
}

fn ranges(xs: &[isize]) -> String {
    let mut result = String::new();
    let mut i = 0usize;
    while i < xs.len() {
        let mut j = i;
        while j + 1 < xs.len() && xs[j + 1] == xs[j] + 1 {
            j += 1;
        }
        if result.len() > 0 {
            result.push(',');
        }
        result.push_str(&if i == j { format!("{}", xs[i]) } else { format!("{}-{}", xs[i], xs[j]) });
        i = j + 1;
    }
    result
}

fn main_() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    if args.len() - 1 < 1 {
        println!("usage: mgba_video <interactive suite.gba> [out dir]");
        return 2;
    }
    let mut result = 0;
    let src = &args[1];
    let out_dir = if args.len() - 1 >= 2 { args[2].clone() } else { String::new() };
    // A private copy, so the ROM's SRAM log never lands beside the original
    let work = std::env::temp_dir().join(format!("mgba_video_{}", std::process::id()));
    std::fs::create_dir_all(&work).expect("create work dir");
    let rom = work.join("suite.gba");
    std::fs::copy(src, &rom).expect("copy rom");
    let rom = rom.to_string_lossy().into_owned();
    if out_dir.len() > 0 {
        std::fs::create_dir_all(&out_dir).expect("create out dir");
    }
    for (t, name) in Tests.iter().enumerate() {
        let mut emu = new_gba("", &rom, false, true, false).expect("new_gba");
        emu.test_output = Some(Box::new(TestOutput::default()));
        emu.post_init().expect("post_init");
        if std::env::var("DINGBAT_NO_WAITLOOP").unwrap_or_default() == "1" {
            emu.cpu.attempt_waitloop_detection = false;
        }
        for _ in 0..30 {
            emu.step_frame();
        }
        for _ in 0..(14 - VideoSuiteIndex) {
            tap(&mut emu, UP); // wrap to the Video suite
        }
        tap(&mut emu, A);
        for _ in 0..t {
            tap(&mut emu, DOWN);
        }
        tap(&mut emu, A); // show "actual"
        tap(&mut emu, START); // hide the Actual/Expected label sprite
        settle(&mut emu);
        let actual = emu.ppu.framebuffer.clone();
        tap(&mut emu, RIGHT); // show "expected"
        settle(&mut emu);
        let expected = emu.ppu.framebuffer.clone();
        let mut rows: Vec<isize> = Vec::new();
        let mut n = 0;
        for y in 0..160usize {
            let mut row_diff = false;
            for x in 0..240usize {
                // 15-bit colour: a mode 3 pixel can carry the unused bit 15
                if ((actual[y * 240 + x] ^ expected[y * 240 + x]) & 0x7FFF) != 0 {
                    n += 1;
                    row_diff = true;
                }
            }
            if row_diff {
                rows.push(y as isize);
            }
        }
        let slug = name.to_ascii_lowercase().replace(" ", "_").replace(".", "");
        if out_dir.len() > 0 {
            write_ppm(&Path::new(&out_dir).join(slug.clone() + ".actual.ppm"), &actual);
            write_ppm(&Path::new(&out_dir).join(slug.clone() + ".expected.ppm"), &expected);
        }
        if n == 0 {
            println!("PASS  {}", name);
        } else {
            result = 1;
            println!("FAIL  {}: {} pixels on lines {}", name, n, ranges(&rows));
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn main() {
    std::process::exit(main_());
}
