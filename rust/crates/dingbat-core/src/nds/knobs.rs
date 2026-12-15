//! The DS core's build-time knobs (`{.intdefine.}` / `{.booldefine.}`), in
//! one place; the modules that read them do not redefine them.

// quirky.nim is not ported. `nds_quirky` (the `quirky` pragma: no
// error-flag test after calls) and `nds_render_checks` (index checks in the
// renderer's per-dot path) switch Nim code generation; Rust has no error
// flag and always checks indices.

// texture coordinate generation (gpu3d/geometry.rs)
knob!(TEXGEN_NORMAL_SHIFT: isize = 21);
knob!(TEXGEN_VERTEX_SHIFT: isize = 24);

// the renderer's per-line cost (gpu3d/render.rs)
knob!(RENDER_POLY_CYCLES: isize = 8);
knob!(RENDER_DOTS_PER_CYCLE: isize = 2);
