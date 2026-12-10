//! Settings > BIOS.
//!
//! PORT: `BiosSelection.cfg` and `.fe` aliased the app's Config and
//! FileExplorer: the procs that used them take `fe`, `cfg` (DESKTOP_SPLIT.md
//! rule 4); render/reset/apply_to/apply carry the type as a suffix
//! (PORTING.md, overloads).
#![forbid(unsafe_code)]

use crate::file_explorer::*;
use crate::sys::imgui::*;
use crate::util::*;
use dingbat_core::common::config::*;
use std::ptr::null_mut;

const RED_TEXT_COL: ImVec4 = ImVec4 { x: 1.0f32, y: 0.5f32, z: 0.5f32, w: 1.0f32 };
const BUF_SIZE: usize = 512;

#[derive(Clone, Debug)]
pub struct BiosSelection {
    pub bios_buf: [u8; BUF_SIZE],
    pub buf_valid: bool,
    pub run_bios: bool,
    pub bios_mode: i32, // 0 = HLE, 1 = real BIOS, 2 = real BIOS init + HLE SWIs
    pub visible: bool,
    pub overrides: String, // command-line BIOS options in force this run (describe())
    // The DS's dumps, shown only with DS beta on: ARM9 BIOS, ARM7 BIOS, firmware
    pub show_ds: bool,
    pub ds_bufs: [[u8; BUF_SIZE]; 3],
}

impl Default for BiosSelection {
    fn default() -> Self {
        BiosSelection {
            bios_buf: [0; BUF_SIZE],
            buf_valid: false,
            run_bios: false,
            bios_mode: 0,
            visible: false,
            overrides: String::new(),
            show_ds: false,
            ds_bufs: [[0; BUF_SIZE]; 3],
        }
    }
}

pub fn new_bios_selection(cfg: &mut Config, fe: &mut FileExplorer) -> BiosSelection {
    BiosSelection { buf_valid: true, ..Default::default() }
}

/// Nim `$cast[cstring](addr buf[0])`: the bytes up to the NUL.
fn cbuf_str(buf: &[u8]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

fn bios_buf_str(b: &BiosSelection) -> String {
    cbuf_str(&b.bios_buf)
}

fn set_buf(buf: &mut [u8; BUF_SIZE], s: &str) {
    buf.fill(0);
    let copy_len = s.len().min(BUF_SIZE - 1);
    if copy_len > 0 {
        buf[..copy_len].copy_from_slice(&s.as_bytes()[..copy_len]);
    }
}

fn buf_str(buf: &mut [u8; BUF_SIZE]) -> String {
    cbuf_str(buf)
}

const DS_FILES: [(&str, &str); 3] = [
    (
        "DS ARM9 BIOS:",
        concat!("bios9.bin (4 KB). Optional: without it the DS's ARM9 ", "BIOS calls are answered by HLE."),
    ),
    (
        "DS ARM7 BIOS:",
        concat!("bios7.bin (16 KB). Optional: without it the DS's ARM7 ", "BIOS calls are answered by HLE."),
    ),
    (
        "DS firmware:",
        concat!(
            "firmware.bin (128, 256 or 512 KB). Optional: without it ",
            "a built-in firmware is used. What games write to it (your ",
            "name, birthday, language, Wi-Fi settings) is kept apart, ",
            "never written into this file."
        ),
    ),
];

/// The DS's three dumps; each takes effect on the next DS game loaded.
fn render_ds(b: &mut BiosSelection, fe: &mut FileExplorer, cfg: &mut Config) {
    igSeparator();
    for (i, (label, help)) in DS_FILES.iter().enumerate() {
        igText(label);
        igSameLine(ui_px(110.0), -1.0);
        help_marker(help);
        igSameLine(0.0, -1.0);
        let path = buf_str(&mut b.ds_bufs[i]);
        let valid = path.len() == 0 || file_exists(&path);
        if !valid {
            igPushStyleColor_Vec4(ImGuiCol_Text as i32, RED_TEXT_COL);
        }
        igSetNextItemWidth(ui_px(280.0));
        let _ = igInputTextWithHint(
            &("##nds_file".to_string() + &i.to_string()),
            "optional",
            &mut b.ds_bufs[i],
            0,
            None,
            null_mut(),
        );
        if !valid {
            igPopStyleColor(1);
        }
        igSameLine(0.0, -1.0);
        let browse = igButton(&("Browse##nds_file".to_string() + &i.to_string()), ImVec2 { x: 0.0, y: 0.0 });
        let idx = i;
        render_file_explorer(fe, cfg, &label[0..label.len() - 1], browse, &[], &mut |path: &str| {
            set_buf(&mut b.ds_bufs[idx], path)
        });
    }
    igTextDisabled(
        &("DS games use these from the next DS game loaded. A save ".to_string() + "state made with one BIOS"),
    );
    igTextDisabled("does not load on the other (HLE or a dump).");
}

fn is_buf_valid(b: &BiosSelection) -> bool {
    let s = bios_buf_str(b);
    s.len() == 0 || file_exists(&s)
}

pub fn render_bios_selection(b: &mut BiosSelection, fe: &mut FileExplorer, cfg: &mut Config) {
    igText("GBA BIOS:");
    igSameLine(0.0, -1.0);
    help_marker(
        &("Optional. Without a BIOS file, BIOS calls are answered by HLE ".to_string()
            + "(a built-in reimplementation) and the intro is skipped."),
    );
    igSameLine(0.0, -1.0);
    let valid = b.buf_valid;
    if !valid {
        igPushStyleColor_Vec4(ImGuiCol_Text as i32, RED_TEXT_COL);
    }
    let _ = igInputTextWithHint("##gba_bios", "optional (leave empty for HLE)", &mut b.bios_buf, 0, None, null_mut());
    b.buf_valid = is_buf_valid(b);
    if !valid {
        igPopStyleColor(1);
    }
    igSameLine(0.0, -1.0);
    let browse = igButton("Browse##gba_bios", ImVec2 { x: 0.0, y: 0.0 });

    igIndent(ui_px(106.0));
    // The intro and the real-BIOS modes need an image: without one the core
    // has only a stub that answers interrupts, and load_rom boots HLE instead.
    let have_file = gba_bios_file_ok(&bios_buf_str(b));
    igBeginDisabled(!have_file);
    let _ = igCheckbox("Run BIOS intro", &mut b.run_bios);
    igEndDisabled();

    igText("SWI handling:");
    igSameLine(0.0, -1.0);
    help_marker(
        &("How GBA BIOS calls are serviced. HLE needs no BIOS file; ".to_string()
            + "the mode takes effect on the next ROM load."),
    );
    let _ = igRadioButton_IntPtr("HLE (no BIOS file needed)", &mut b.bios_mode, 0);
    igBeginDisabled(!have_file);
    let _ = igRadioButton_IntPtr("Real BIOS", &mut b.bios_mode, 1);
    let _ = igRadioButton_IntPtr("Real BIOS init, HLE SWI calls", &mut b.bios_mode, 2);
    igEndDisabled();
    if !have_file && (b.bios_mode != 0 || b.run_bios) {
        igTextDisabled("No BIOS file: GBA games use HLE and skip the intro.");
    }
    if b.overrides.len() > 0 {
        igTextDisabled(&format!("This run only, from the command line: {}", b.overrides));
    }
    igUnindent(ui_px(106.0));

    render_file_explorer(fe, cfg, "GBA BIOS", browse, &[], &mut |path: &str| {
        b.bios_buf.fill(0);
        let copy_len = path.len().min(BUF_SIZE - 1);
        b.bios_buf[..copy_len].copy_from_slice(&path.as_bytes()[..copy_len]);
        b.buf_valid = is_buf_valid(b);
    });

    if b.show_ds {
        render_ds(b, fe, cfg);
    }
}

pub fn reset_bios_selection(b: &mut BiosSelection, cfg: &mut Config) {
    b.bios_buf.fill(0);
    let s = &cfg.bios_path;
    if s.len() > 0 {
        let copy_len = s.len().min(BUF_SIZE - 1);
        b.bios_buf[..copy_len].copy_from_slice(&s.as_bytes()[..copy_len]);
    }
    b.buf_valid = is_buf_valid(b);
    b.run_bios = cfg.run_bios;
    b.bios_mode = if cfg.hle_after_bios {
        2i32
    } else if cfg.use_hle {
        0i32
    } else {
        1i32
    };
    set_buf(&mut b.ds_bufs[0], &cfg.nds_bios9_path);
    set_buf(&mut b.ds_bufs[1], &cfg.nds_bios7_path);
    set_buf(&mut b.ds_bufs[2], &cfg.nds_firmware_path);
}

pub fn apply_to_bios_selection(b: &mut BiosSelection, cfg: &mut Config) {
    cfg.bios_path = bios_buf_str(b);
    cfg.run_bios = b.run_bios;
    cfg.use_hle = b.bios_mode == 0;
    cfg.hle_after_bios = b.bios_mode == 2;
    cfg.nds_bios9_path = buf_str(&mut b.ds_bufs[0]);
    cfg.nds_bios7_path = buf_str(&mut b.ds_bufs[1]);
    cfg.nds_firmware_path = buf_str(&mut b.ds_bufs[2]);
}

pub fn apply_bios_selection(b: &mut BiosSelection, cfg: &mut Config) {
    apply_to_bios_selection(b, cfg)
}
