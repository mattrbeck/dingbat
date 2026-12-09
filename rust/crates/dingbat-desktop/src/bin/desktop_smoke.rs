//! Headless proof that the desktop's bindings build and link: SDL 3 started
//! with the dummy video and audio drivers (no window is ever created), a
//! Dear ImGui context, a few frames with a modal notice drawn and closed by
//! Escape the way tests/desktop_modal_test.nim does it, the font check that
//! test makes, and shut down. Not a port of a Nim file.
//!
//!   cargo build --profile testrel -p dingbat-desktop --bin desktop_smoke
#![forbid(unsafe_code)]

use dingbat_desktop::sys::imgui::*;
use dingbat_desktop::sys::imgui_sdl3::ImGui_ImplSDL3_NewFrame;
use dingbat_desktop::sys::sdl::{self, SDL_Event, SDL_INIT_EVENTS, SDL_INIT_VIDEO, EventExt};

fn main() {
    let mut fails = 0;
    let mut check = |cond: bool, msg: &str| {
        println!("  [{}] {}", if cond { "PASS" } else { "FAIL" }, msg);
        if !cond {
            fails += 1;
        }
    };

    // SDL: video subsystem on the dummy driver, which has no display to open
    let _ = sdl::set_hint(sdl::HINT_VIDEO_DRIVER, "dummy");
    let _ = sdl::set_hint(sdl::HINT_AUDIO_DRIVER, "dummy");
    let up = sdl::init(SDL_INIT_VIDEO | SDL_INIT_EVENTS);
    check(up, &format!("SDL_Init on the dummy driver ({})", if up { "ok".into() } else { sdl::get_error() }));
    let t0 = sdl::get_ticks();
    let mut ev = SDL_Event::default();
    let mut n = 0;
    while sdl::poll_event(&mut ev) {
        let _ = ev.type_();
        n += 1;
    }
    sdl::delay(1);
    check(sdl::get_ticks() >= t0, &format!("events polled ({n}), ticks move"));

    // The backends are linked (address taken, not called: they need a window)
    let backend: fn() = ImGui_ImplSDL3_NewFrame;
    check(std::hint::black_box(backend as usize) != 0, "ImGui's SDL 3 backend is linked");
    #[cfg(all(target_os = "macos", not(feature = "opengl")))]
    check(dingbat_desktop::sys::metal::dbmtl_available() != 0, "Metal presenter linked; a Metal device is there");

    // ImGui with no renderer, as desktop_modal_test sets it up
    let _ = igCreateContext(None);
    let mut io = igGetIO_Nil();
    io.DisplaySize = ImVec2 { x: 800.0, y: 600.0 };
    io.DeltaTime = 1.0 / 60.0;
    io.BackendFlags |= ImGuiBackendFlags_RendererHasTextures as i32;
    let _ = ImFontAtlas_AddFontDefault(io_fonts(io), None);

    let mut text = String::from("No quick save yet.");
    let mut wants_keyboard = false;
    let frame = |text: &mut String, wants: &mut bool| {
        igNewFrame();
        *wants = igGetIO_Nil().WantCaptureKeyboard;
        if !text.is_empty() {
            if !igIsPopupOpen_Str("State##notice", 0) {
                igOpenPopup_Str("State##notice", 0);
            }
            if let Some(vp) = igGetMainViewport() {
                let center = ImGuiViewport_GetCenter(vp);
                igSetNextWindowPos(center, ImGuiCond_Appearing as i32, ImVec2 { x: 0.5, y: 0.5 });
            }
            let mut stay_open = true;
            if igBeginPopupModal("State##notice", Some(&mut stay_open), ImGuiWindowFlags_AlwaysAutoResize as i32) {
                igTextUnformatted(text);
                igTextDisabled("Slot 0 is empty.");
                let esc = !igIsWindowAppearing() && igIsKeyPressed_Bool(ImGuiKey_Escape, false);
                if igButton("OK", ImVec2 { x: 120.0, y: 0.0 }) || esc {
                    text.clear();
                    igCloseCurrentPopup();
                }
                igEndPopup();
            }
        }
        igRender();
    };
    for _ in 0..3 {
        frame(&mut text, &mut wants_keyboard);
    }
    check(!text.is_empty() && wants_keyboard, "a notice is up and has the keyboard");
    ImGuiIO_AddKeyEvent(io, ImGuiKey_Escape, true);
    frame(&mut text, &mut wants_keyboard);
    ImGuiIO_AddKeyEvent(io, ImGuiKey_Escape, false);
    frame(&mut text, &mut wants_keyboard);
    frame(&mut text, &mut wants_keyboard);
    check(text.is_empty(), "Escape closed it");
    frame(&mut text, &mut wants_keyboard);
    check(!wants_keyboard, "the keyboard is the game's again");
    let dd = igGetDrawData();
    check(dd.is_some_and(|d| d.Valid), "the frame produced draw data");
    let font = igGetFont();
    check(ImFont_IsGlyphInFont(font, 'A' as ImWchar), "the built-in font has 'A'");
    check(!ImFont_IsGlyphInFont(font, 0x2014), "and no em dash (desktop_modal_test's rule)");

    igDestroyContext(None);
    sdl::quit();
    if fails > 0 {
        println!("{fails} failed");
        std::process::exit(1);
    }
    println!("ok");
}
