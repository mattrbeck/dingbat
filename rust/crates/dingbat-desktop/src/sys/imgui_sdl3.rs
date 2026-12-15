//! frontend/imgui_sdl3.nim: Dear ImGui's SDL 3 platform backend
//! (imgui_impl_sdl3.cpp, compiled by build.rs), declared against
//! sdl3-sys's types. Owner: bucket D1.

use super::sdl::{GlContext, SDL_Event, SDL_GLContext, SDL_Window, Window};

mod c {
    use super::*;
    unsafe extern "C" {
        pub fn ImGui_ImplSDL3_InitForOpenGL(window: *mut SDL_Window, sdl_gl_context: SDL_GLContext) -> bool;
        pub fn ImGui_ImplSDL3_InitForMetal(window: *mut SDL_Window) -> bool;
        pub fn ImGui_ImplSDL3_Shutdown();
        pub fn ImGui_ImplSDL3_NewFrame();
        pub fn ImGui_ImplSDL3_ProcessEvent(event: *const SDL_Event) -> bool;
    }
}

pub fn ImGui_ImplSDL3_InitForOpenGL(window: &Window, sdl_gl_context: &GlContext) -> bool {
    // SAFETY: a live window and its GL context.
    unsafe { c::ImGui_ImplSDL3_InitForOpenGL(window.raw(), sdl_gl_context.raw()) }
}

pub fn ImGui_ImplSDL3_InitForMetal(window: &Window) -> bool {
    // SAFETY: a live window, with an ImGui context current.
    unsafe { c::ImGui_ImplSDL3_InitForMetal(window.raw()) }
}

pub fn ImGui_ImplSDL3_Shutdown() {
    // SAFETY: plain call after an Init.
    unsafe { c::ImGui_ImplSDL3_Shutdown() }
}

pub fn ImGui_ImplSDL3_NewFrame() {
    // SAFETY: plain call after an Init.
    unsafe { c::ImGui_ImplSDL3_NewFrame() }
}

pub fn ImGui_ImplSDL3_ProcessEvent(event: &SDL_Event) -> bool {
    // SAFETY: an event poll_event filled, read during the call.
    unsafe { c::ImGui_ImplSDL3_ProcessEvent(event) }
}
