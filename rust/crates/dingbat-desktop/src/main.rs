//! Placeholder: being translated from src/dingbat.nim (rust/DESKTOP_SPLIT.md).
//! dingbat.nim is one Nim module; here it is this file plus the app_*.rs
//! files below, one namespace (each starts `use super::*;`, and this file
//! re-exports them all), split by the Nim's section headers:
//!   main.rs        lines 1-245 (Helpers, App State) and 2361-2980 (Main)  D6
//!   app_load.rs    246-929   ROM Loading, Input log, Save States, Cheats  D6
//!   app_render.rs  930-1193  Screenshots, Rendering up to show_menu_bar   D2
//!   app_ui.rs      1194-1595 notices, render_imgui                        D4
//!   app_input.rs   1596-1925 Controllers, Input, FPS Title                D6
//!   app_netlink.rs 1926-2125 Network link                                 D4
//!   app_online.rs  2126-2360 Online link                                  D6
#![forbid(unsafe_code)]
#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case)]
#![allow(unused_imports, unused_variables, unused_mut, unused_assignments, dead_code, unused_parens)]

mod app_input;
mod app_load;
mod app_netlink;
mod app_online;
mod app_render;
mod app_ui;

pub use app_input::*;
pub use app_load::*;
pub use app_netlink::*;
pub use app_online::*;
pub use app_render::*;
pub use app_ui::*;

fn main() {}
