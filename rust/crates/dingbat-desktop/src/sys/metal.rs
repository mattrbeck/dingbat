//! presenter.nim's `dbmtl_*` (presenter_metal.mm, compiled by build.rs) and
//! the SDL_Metal_CreateView/GetLayer/DestroyView wrappers. Owner: bucket D2,
//! which writes the rest; `dbmtl_available` is here for desktop_smoke's
//! link check.

mod c {
    unsafe extern "C" {
        pub fn dbmtl_available() -> std::ffi::c_int;
    }
}

pub fn dbmtl_available() -> i32 {
    // SAFETY: plain call; asks Metal for the default device and lets it go.
    unsafe { c::dbmtl_available() }
}
