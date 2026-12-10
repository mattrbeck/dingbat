//! The desktop front end, one module per src/dingbat/frontend/*.nim file
//! (the app itself, src/dingbat.nim, is src/main.rs). rust/DESKTOP_SPLIT.md
//! has the rules: every `unsafe` is in `sys`; the rest of the crate denies it.
#![deny(unsafe_code)]
// A line-for-line port keeps Nim's names and shapes.
#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case)]
#![allow(clippy::all)]
#![allow(unused_imports, unused_variables, unused_mut, unused_assignments, dead_code, unused_parens)]

#[allow(unsafe_code)]
pub mod sys;

// No SDL, ImGui or GL: what the headless desktop tests import.
pub mod game_load;
pub mod game_lock;
pub mod held_input;
pub mod link_cable;
pub mod nds_game;
pub mod online_link;
pub mod persist;
pub mod png;
pub mod present_shader;
pub mod rtc;
pub mod window_restore;

// Dear ImGui only (desktop_modal_test links these with no SDL).
#[cfg(feature = "imgui")]
pub mod bios_selection;
#[cfg(feature = "imgui")]
pub mod cheats_widget;
#[cfg(feature = "imgui")]
pub mod file_explorer;
#[cfg(feature = "imgui")]
pub mod gba_debug;
#[cfg(feature = "imgui")]
pub mod general_widget;
#[cfg(feature = "imgui")]
pub mod notice;
#[cfg(feature = "imgui")]
pub mod save_states_widget;
#[cfg(feature = "imgui")]
pub mod util;
#[cfg(feature = "imgui")]
pub mod video_widget;

// SDL 3 (and ImGui).
#[cfg(feature = "gui")]
pub mod config_editor;
#[cfg(feature = "gui")]
pub mod controller_widget;
#[cfg(feature = "gui")]
pub mod gb_debug;
#[cfg(feature = "gui_driver")]
pub mod gui_driver;
#[cfg(feature = "gui")]
pub mod keybindings_widget;
#[cfg(feature = "gui")]
pub mod presenter;
#[cfg(all(feature = "gui", any(not(target_os = "macos"), feature = "opengl")))]
pub mod presenter_gl;
