//! Bucket D2's ImGui/SDL wrappers that D1's imgui.rs/sdl.rs do not have yet
//! (rust/DESKTOP_SPLIT.md, "Who writes which sys/ file"). Re-exported from
//! both sys::imgui and sys::sdl. Grep sys/ before adding one; mark SDL ones
//! #[cfg(feature = "sdl")].
#[allow(unused_imports)]
use super::imgui::*;
#[cfg(feature = "sdl")]
#[allow(unused_imports)]
use super::sdl::*;
