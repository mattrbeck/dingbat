//! The DS core's build-time knobs (`{.intdefine.}` / `{.booldefine.}`), in
//! one place; the modules that read them do not redefine them.

// quirky.nim is not ported. `nds_quirky` (the `quirky` pragma: no
// error-flag test after calls) and `nds_render_checks` (index checks in the
// renderer's per-dot path) switch Nim code generation; Rust has no error
// flag and always checks indices.

// texture coordinate generation (gpu3d/geometry.rs): modes 2 and 3 shift
// (N or V, 1.0) * texture matrix right by these. GBATEK's parts table (N 1.9,
// V 4.12, matrix 20.12, S/T 12.4) gives 17 and 20; 3d_texcoord pins 21 and 24
// (docs/dev/oracles.md): the products keep no fraction bits.
knob!(TEXGEN_NORMAL_SHIFT: isize = 21);
knob!(TEXGEN_VERTEX_SHIFT: isize = 24);

// the renderer's per-line cost (gpu3d/render.rs): per polygon crossing a
// line, and span dots per bus cycle. Assumed, GBATEK gives no figures
// (docs/nds/3d-timing.md "Limits").
knob!(RENDER_POLY_CYCLES: isize = 8);
knob!(RENDER_DOTS_PER_CYCLE: isize = 2);
