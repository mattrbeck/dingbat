//! Settings > Video.
//!
//! PORT: `VideoWidget.cfg` aliased the app's Config: the procs that used it
//! take `cfg` (DESKTOP_SPLIT.md rule 4); render/reset/apply_to/apply carry
//! the type as a suffix (PORTING.md, overloads).
#![forbid(unsafe_code)]

use crate::sys::imgui::*;
use crate::util::*;
use dingbat_core::common::config::*;

#[derive(Clone, Debug, Default)]
pub struct VideoWidget {
    pub filter: i32,    // VideoFilter ordinal (smoothing + screen looks)
    pub lcd_resp: bool, // panel-response model on/off (panel resolved from the machine)
    pub preserve_aspect: bool,
    pub sgb_enable: bool,
    pub sgb_border: bool,
    pub nds_hd: i32, // DS 3D resolution, 1..4 (shown only with DS beta on)
    pub show_ds: bool,
    pub visible: bool,
}

pub fn new_video_widget(cfg: &mut Config) -> VideoWidget {
    VideoWidget::default()
}

pub fn render_video_widget(v: &mut VideoWidget) {
    igText("Filter:");
    igSameLine(0.0, -1.0);
    help_marker(
        &("One look for the picture, GPU-drawn either way. hq4x and xBR ".to_string()
            + "are clean-room implementations of the well-known "
            + "edge-directed smoothers; LCD grid and RGB subpixels draw the "
            + "screen's own structure instead of smoothing (the grid is the "
            + "pixel matrix every Game Boy LCD shows; RGB subpixels imitates "
            + "the GBC/GBA TFT's stripe triads; a DMG panel has none, so there "
            + "it is a stylized look). \"None\" keeps crisp "
            + "nearest-neighbor pixels. Color correction still applies on top."),
    );
    igIndent(ui_px(106.0));
    let _ = igRadioButton_IntPtr("None (crisp)", &mut v.filter, 0);
    let _ = igRadioButton_IntPtr("hq4x", &mut v.filter, 1);
    let _ = igRadioButton_IntPtr("xBR", &mut v.filter, 2);
    let _ = igRadioButton_IntPtr("LCD grid", &mut v.filter, 3);
    let _ = igRadioButton_IntPtr("RGB subpixels", &mut v.filter, 4);
    igUnindent(ui_px(106.0));
    igSeparator();
    let _ = igCheckbox("Preserve aspect ratio", &mut v.preserve_aspect);
    igSameLine(0.0, -1.0);
    help_marker(
        &("Letterbox the picture instead of stretching it to fill the ".to_string()
            + "window. Only visible when the window is not an exact multiple "
            + "of the console's resolution: fullscreen, or after a manual resize."),
    );
    let _ = igCheckbox("LCD response", &mut v.lcd_resp);
    igSameLine(0.0, -1.0);
    help_marker(
        &("Emulate how slowly the real screen's pixels settle: quick to ".to_string()
            + "darken, slow to fade back to light, which is why a moving dark "
            + "object on hardware has a crisp leading edge and a trail behind "
            + "it. Games that flicker a sprite every other frame to fake "
            + "transparency were counting on this. Without it they strobe. "
            + "The response follows whichever console the game runs on, and "
            + "stays out of the way under Super Game Boy, where the picture "
            + "leaves through a television and never meets an LCD."),
    );
    igSeparator();
    igText("Super Game Boy:");
    igSameLine(0.0, -1.0);
    help_marker(
        &("Run monochrome carts whose header unlocks SGB functions on the ".to_string()
            + "Super Game Boy adapter: per-region color palettes and, where "
            + "the cart ships one, a 256x224 border. Carts without the SGB "
            + "header bits are unaffected, and a Game Boy Color cart always "
            + "runs as a Game Boy Color even if it is also SGB-enhanced. "
            + "Off by default: stock Game Boy behavior until you ask for it."),
    );
    igIndent(ui_px(106.0));
    let _ = igCheckbox("Super Game Boy mode", &mut v.sgb_enable);
    // Kept visible: the adapter is chosen at cartridge insertion, so ticking
    // this changes nothing about the running game.
    igTextDisabled("Applies on the next ROM load or reset.");
    igBeginDisabled(!v.sgb_enable);
    let _ = igCheckbox("Show SGB border", &mut v.sgb_border);
    igEndDisabled();
    igSameLine(0.0, -1.0);
    help_marker(
        &("The border makes the picture 256x224 instead of 160x144, so ".to_string()
            + "the window resizes when one appears. This one takes effect "
            + "immediately, since it only hides a layer the core already has."
            + (if !v.sgb_enable { " (Super Game Boy mode is off.)" } else { "" })),
    );
    igUnindent(ui_px(106.0));
    if v.show_ds {
        igSeparator();
        igText("Nintendo DS:");
        igIndent(ui_px(106.0));
        igText("3D resolution:");
        igSameLine(0.0, -1.0);
        help_marker(
            &("Draws the 3D scenes at a higher resolution: sharper edges ".to_string()
                + "and models, the same textures. 2D stays as it is. Each step "
                + "costs a lot more work a frame, so a slower computer may not "
                + "keep full speed."),
        );
        for (label, k) in [("Native", 1i32), ("2x", 2i32), ("3x", 3i32), ("4x", 4i32)] {
            if k > 1 {
                igSameLine(0.0, -1.0);
            }
            let _ = igRadioButton_IntPtr(&(label.to_string() + "##nds_hd"), &mut v.nds_hd, k);
        }
        igUnindent(ui_px(106.0));
    }
}

pub fn reset_video_widget(v: &mut VideoWidget, cfg: &mut Config) {
    v.filter = cfg.video_filter as i32;
    v.lcd_resp = cfg.lcd_response;
    v.preserve_aspect = cfg.preserve_aspect;
    v.sgb_enable = cfg.sgb_enable;
    v.sgb_border = cfg.sgb_border;
    v.nds_hd = cfg.nds_hd as i32;
}

pub fn apply_to_video_widget(v: &mut VideoWidget, cfg: &mut Config) {
    // PORT: Nim's `VideoFilter(v.filter)` raises RangeDefect out of range;
    // this panics.
    cfg.video_filter = VideoFilter::from_ord(v.filter as isize).unwrap();
    cfg.lcd_response = v.lcd_resp;
    cfg.preserve_aspect = v.preserve_aspect;
    cfg.sgb_enable = v.sgb_enable;
    cfg.sgb_border = v.sgb_border;
    cfg.nds_hd = v.nds_hd as isize;
}

pub fn apply_video_widget(v: &mut VideoWidget, cfg: &mut Config) {
    apply_to_video_widget(v, cfg)
}
