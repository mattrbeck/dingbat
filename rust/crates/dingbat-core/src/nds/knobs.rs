//! The DS core's build-time knobs (`{.intdefine.}` / `{.booldefine.}`), in
//! one place; the modules that read them do not redefine them.

use super::*;

// PORT: quirky.nim is not ported. `nds_quirky` (the `quirky` pragma: no
// error-flag test after calls) and `nds_render_checks` (index checks in the
// renderer's per-dot path) switch Nim code generation; Rust has no error
// flag and always checks indices.

// gpu3d/geometry.nim:86-87
knob!(TEXGEN_NORMAL_SHIFT: isize = 21);
knob!(TEXGEN_VERTEX_SHIFT: isize = 24);

// gpu3d/render.nim:53-54
knob!(RENDER_POLY_CYCLES: isize = 8);
knob!(RENDER_DOTS_PER_CYCLE: isize = 2);
