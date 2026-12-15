//! presenter_gl.nim's OpenGL 3.3 calls (the glad functions it uses, loaded
//! through a loader as glad's gladLoadGL does) and ImGui's OpenGL 3 backend
//! (ImGui_ImplOpenGL3_*, imgui_impl_opengl3.cpp compiled by build.rs).
//! Owner: bucket D2. GL names are the C names, as the Nim calls them;
//! pointer arguments are slices checked against what GL reads or writes.

use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

use super::cimgui_types::ImDrawData;
use super::extra_d2::PixelSlice;
use super::sdl::SDL_FunctionPointer;
use super::{CPtr, cstr, from_cstr};

pub type GLenum = u32;
pub type GLuint = u32;
pub type GLint = i32;
pub type GLsizei = i32;
pub type GLfloat = f32;
pub type GLbitfield = u32;
pub type GLboolean = u8;

pub const GL_TRIANGLE_STRIP: GLenum = 0x0005;
pub const GL_SRC_ALPHA: GLenum = 0x0302;
pub const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
pub const GL_BLEND: GLenum = 0x0BE2;
pub const GL_PACK_ALIGNMENT: GLenum = 0x0D05;
pub const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
pub const GL_TEXTURE_2D: GLenum = 0x0DE1;
pub const GL_UNSIGNED_BYTE: GLenum = 0x1401;
pub const GL_RGB: GLenum = 0x1907;
pub const GL_RGBA: GLenum = 0x1908;
pub const GL_VERSION: GLenum = 0x1F02;
pub const GL_NEAREST: GLenum = 0x2600;
pub const GL_LINEAR: GLenum = 0x2601;
pub const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
pub const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
pub const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
pub const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
pub const GL_COLOR_BUFFER_BIT: GLbitfield = 0x4000;
pub const GL_RGB5: GLenum = 0x8050;
pub const GL_RGB5_A1: GLenum = 0x8057;
pub const GL_RGBA8: GLenum = 0x8058;
pub const GL_TEXTURE_BINDING_2D: GLenum = 0x8069;
pub const GL_CLAMP_TO_EDGE: GLenum = 0x812F;
pub const GL_UNSIGNED_SHORT_1_5_5_5_REV: GLenum = 0x8366;
pub const GL_TEXTURE0: GLenum = 0x84C0;
pub const GL_TEXTURE1: GLenum = 0x84C1;
pub const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
pub const GL_VERTEX_SHADER: GLenum = 0x8B31;
pub const GL_COMPILE_STATUS: GLenum = 0x8B81;
pub const GL_LINK_STATUS: GLenum = 0x8B82;
pub const GL_INFO_LOG_LENGTH: GLenum = 0x8B84;
pub const GL_SHADING_LANGUAGE_VERSION: GLenum = 0x8B8C;

macro_rules! gl_fns {
    ($($name:ident : fn($($a:ident : $t:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Fns { $($name: unsafe extern "system" fn($($t),*) $(-> $r)?,)* }
        /// glad's gladLoadGL: every function through `loader`; false if one
        /// is missing (a context without GL 3.3).
        pub fn glad_load_gl(loader: fn(&str) -> SDL_FunctionPointer) -> bool {
            if FNS.get().is_some() {
                return true;
            }
            let f = Fns { $($name: {
                let Some(p) = loader(stringify!($name)) else { return false };
                // SAFETY: the driver's entry point for this name, which has
                // the C signature the GL 3.3 core spec gives it.
                unsafe { std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "system" fn($($t),*) $(-> $r)?>(p) }
            },)* };
            let _ = FNS.set(f);
            true
        }
    };
}

gl_fns! {
    glActiveTexture: fn(texture: GLenum);
    glAttachShader: fn(program: GLuint, shader: GLuint);
    glBindTexture: fn(target: GLenum, texture: GLuint);
    glBindVertexArray: fn(array: GLuint);
    glBlendFunc: fn(sfactor: GLenum, dfactor: GLenum);
    glClear: fn(mask: GLbitfield);
    glClearColor: fn(r: GLfloat, g: GLfloat, b: GLfloat, a: GLfloat);
    glCompileShader: fn(shader: GLuint);
    glCreateProgram: fn() -> GLuint;
    glCreateShader: fn(type_: GLenum) -> GLuint;
    glDeleteShader: fn(shader: GLuint);
    glDeleteTextures: fn(n: GLsizei, textures: *const GLuint);
    glDisable: fn(cap: GLenum);
    glDrawArrays: fn(mode: GLenum, first: GLint, count: GLsizei);
    glEnable: fn(cap: GLenum);
    glGenTextures: fn(n: GLsizei, textures: *mut GLuint);
    glGenVertexArrays: fn(n: GLsizei, arrays: *mut GLuint);
    glGetIntegerv: fn(pname: GLenum, data: *mut GLint);
    glGetProgramInfoLog: fn(program: GLuint, buf_size: GLsizei, length: *mut GLsizei, info_log: *mut c_char);
    glGetProgramiv: fn(program: GLuint, pname: GLenum, params: *mut GLint);
    glGetShaderInfoLog: fn(shader: GLuint, buf_size: GLsizei, length: *mut GLsizei, info_log: *mut c_char);
    glGetShaderiv: fn(shader: GLuint, pname: GLenum, params: *mut GLint);
    glGetString: fn(name: GLenum) -> *const u8;
    glGetUniformLocation: fn(program: GLuint, name: *const c_char) -> GLint;
    glLinkProgram: fn(program: GLuint);
    glPixelStorei: fn(pname: GLenum, param: GLint);
    glReadPixels: fn(x: GLint, y: GLint, width: GLsizei, height: GLsizei, format: GLenum, type_: GLenum, pixels: *mut c_void);
    glShaderSource: fn(shader: GLuint, count: GLsizei, string: *const *const c_char, length: *const GLint);
    glTexImage2D: fn(target: GLenum, level: GLint, internalformat: GLint, width: GLsizei, height: GLsizei, border: GLint, format: GLenum, type_: GLenum, pixels: *const c_void);
    glTexParameteri: fn(target: GLenum, pname: GLenum, param: GLint);
    glTexSubImage2D: fn(target: GLenum, level: GLint, xoffset: GLint, yoffset: GLint, width: GLsizei, height: GLsizei, format: GLenum, type_: GLenum, pixels: *const c_void);
    glUniform1f: fn(location: GLint, v0: GLfloat);
    glUniform1i: fn(location: GLint, v0: GLint);
    glUniform3f: fn(location: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat);
    glUniform3fv: fn(location: GLint, count: GLsizei, value: *const GLfloat);
    glUseProgram: fn(program: GLuint);
    glViewport: fn(x: GLint, y: GLint, width: GLsizei, height: GLsizei);
}

static FNS: OnceLock<Fns> = OnceLock::new();

fn f() -> &'static Fns {
    FNS.get().expect("OpenGL used before glad_load_gl")
}

/// Bytes GL reads for a w x h image of `format`/`type_` at an alignment of
/// `align` (the unpack or pack alignment in force: 4 unless set).
fn image_bytes(w: GLsizei, h: GLsizei, format: GLenum, type_: GLenum, align: usize) -> usize {
    if w <= 0 || h <= 0 {
        return 0;
    }
    let bpp = match (format, type_) {
        (GL_RGBA, GL_UNSIGNED_SHORT_1_5_5_5_REV) => 2,
        (GL_RGBA, GL_UNSIGNED_BYTE) => 4,
        (GL_RGB, GL_UNSIGNED_BYTE) => 3,
        _ => panic!("presenter_gl: pixel format not checked"),
    };
    let row = w as usize * bpp;
    let stride = (row + align - 1) / align * align;
    stride * (h as usize - 1) + row
}

pub fn glActiveTexture(texture: GLenum) {
    // SAFETY: loaded GL entry point; plain values.
    unsafe { (f().glActiveTexture)(texture) }
}

pub fn glAttachShader(program: GLuint, shader: GLuint) {
    // SAFETY: as above.
    unsafe { (f().glAttachShader)(program, shader) }
}

pub fn glBindTexture(target: GLenum, texture: GLuint) {
    // SAFETY: as above.
    unsafe { (f().glBindTexture)(target, texture) }
}

pub fn glBindVertexArray(array: GLuint) {
    // SAFETY: as above.
    unsafe { (f().glBindVertexArray)(array) }
}

pub fn glBlendFunc(sfactor: GLenum, dfactor: GLenum) {
    // SAFETY: as above.
    unsafe { (f().glBlendFunc)(sfactor, dfactor) }
}

pub fn glClear(mask: GLbitfield) {
    // SAFETY: as above.
    unsafe { (f().glClear)(mask) }
}

pub fn glClearColor(r: GLfloat, g: GLfloat, b: GLfloat, a: GLfloat) {
    // SAFETY: as above.
    unsafe { (f().glClearColor)(r, g, b, a) }
}

pub fn glCompileShader(shader: GLuint) {
    // SAFETY: as above.
    unsafe { (f().glCompileShader)(shader) }
}

pub fn glCreateProgram() -> GLuint {
    // SAFETY: as above.
    unsafe { (f().glCreateProgram)() }
}

pub fn glCreateShader(type_: GLenum) -> GLuint {
    // SAFETY: as above.
    unsafe { (f().glCreateShader)(type_) }
}

pub fn glDeleteShader(shader: GLuint) {
    // SAFETY: as above.
    unsafe { (f().glDeleteShader)(shader) }
}

pub fn glDisable(cap: GLenum) {
    // SAFETY: as above.
    unsafe { (f().glDisable)(cap) }
}

pub fn glDrawArrays(mode: GLenum, first: GLint, count: GLsizei) {
    // SAFETY: as above; the vertex shader makes its own vertices.
    unsafe { (f().glDrawArrays)(mode, first, count) }
}

pub fn glEnable(cap: GLenum) {
    // SAFETY: as above.
    unsafe { (f().glEnable)(cap) }
}

pub fn glGenTextures(n: GLsizei, textures: &mut [GLuint]) {
    assert!(n >= 0 && textures.len() >= n as usize);
    // SAFETY: room for n names, checked above.
    unsafe { (f().glGenTextures)(n, textures.as_mut_ptr()) }
}

pub fn glDeleteTextures(n: GLsizei, textures: &[GLuint]) {
    assert!(n >= 0 && textures.len() >= n as usize);
    // SAFETY: n names, checked above.
    unsafe { (f().glDeleteTextures)(n, textures.as_ptr()) }
}

pub fn glGenVertexArrays(n: GLsizei, arrays: &mut [GLuint]) {
    assert!(n >= 0 && arrays.len() >= n as usize);
    // SAFETY: room for n names, checked above.
    unsafe { (f().glGenVertexArrays)(n, arrays.as_mut_ptr()) }
}

/// One value (every pname the Nim reads has one).
pub fn glGetIntegerv(pname: GLenum, data: &mut GLint) {
    // SAFETY: a single-valued pname and a local to write.
    unsafe { (f().glGetIntegerv)(pname, data) }
}

pub fn glGetProgramInfoLog(program: GLuint, buf_size: GLsizei, length: Option<&mut GLsizei>, info_log: &mut [u8]) {
    assert!(buf_size >= 0 && info_log.len() >= buf_size as usize);
    let l = length.map_or(std::ptr::null_mut(), |p| p as *mut GLsizei);
    // SAFETY: room for buf_size bytes, checked above; NULL or a local.
    unsafe { (f().glGetProgramInfoLog)(program, buf_size, l, info_log.as_mut_ptr() as *mut c_char) }
}

pub fn glGetProgramiv(program: GLuint, pname: GLenum, params: &mut GLint) {
    // SAFETY: a single-valued pname and a local to write.
    unsafe { (f().glGetProgramiv)(program, pname, params) }
}

pub fn glGetShaderInfoLog(shader: GLuint, buf_size: GLsizei, length: Option<&mut GLsizei>, info_log: &mut [u8]) {
    assert!(buf_size >= 0 && info_log.len() >= buf_size as usize);
    let l = length.map_or(std::ptr::null_mut(), |p| p as *mut GLsizei);
    // SAFETY: room for buf_size bytes, checked above; NULL or a local.
    unsafe { (f().glGetShaderInfoLog)(shader, buf_size, l, info_log.as_mut_ptr() as *mut c_char) }
}

pub fn glGetShaderiv(shader: GLuint, pname: GLenum, params: &mut GLint) {
    // SAFETY: a single-valued pname and a local to write.
    unsafe { (f().glGetShaderiv)(shader, pname, params) }
}

/// Nim `$cast[cstring](glGetString(name))`.
pub fn glGetString(name: GLenum) -> String {
    // SAFETY: a static string the driver owns (or NULL), copied at once.
    unsafe { from_cstr((f().glGetString)(name) as *const c_char) }
}

pub fn glGetUniformLocation(program: GLuint, name: &str) -> GLint {
    let n = cstr(name);
    // SAFETY: a NUL-terminated name read during the call.
    unsafe { (f().glGetUniformLocation)(program, n.as_ptr()) }
}

pub fn glLinkProgram(program: GLuint) {
    // SAFETY: loaded GL entry point; plain values.
    unsafe { (f().glLinkProgram)(program) }
}

pub fn glPixelStorei(pname: GLenum, param: GLint) {
    // SAFETY: as above.
    unsafe { (f().glPixelStorei)(pname, param) }
}

/// The Nim sets GL_PACK_ALIGNMENT to 1 first; the check assumes it.
pub fn glReadPixels(
    x: GLint,
    y: GLint,
    width: GLsizei,
    height: GLsizei,
    format: GLenum,
    type_: GLenum,
    pixels: &mut [u8],
) {
    assert!(pixels.len() >= image_bytes(width, height, format, type_, 1));
    // SAFETY: room for the rectangle at pack alignment 1, checked above.
    unsafe { (f().glReadPixels)(x, y, width, height, format, type_, pixels.as_mut_ptr() as *mut c_void) }
}

/// `length` is NULL in every Nim call: each string is NUL-terminated.
pub fn glShaderSource(shader: GLuint, count: GLsizei, string: &[&str]) {
    assert!(count >= 0 && string.len() >= count as usize);
    let owned: Vec<std::ffi::CString> = string.iter().map(|s| cstr(s)).collect();
    let ptrs: Vec<*const c_char> = owned.iter().map(|s| s.as_ptr()).collect();
    // SAFETY: count NUL-terminated strings, alive for the call (GL copies).
    unsafe { (f().glShaderSource)(shader, count, ptrs.as_ptr(), std::ptr::null()) }
}

/// `pixels` None is the Nim's nil (storage only).
pub fn glTexImage2D<P: PixelSlice + ?Sized>(
    target: GLenum,
    level: GLint,
    internalformat: GLint,
    width: GLsizei,
    height: GLsizei,
    border: GLint,
    format: GLenum,
    type_: GLenum,
    pixels: Option<&P>,
) {
    let p = match pixels {
        Some(px) => {
            assert!(px.byte_len() >= image_bytes(width, height, format, type_, 4));
            px.ptr()
        }
        None => std::ptr::null(),
    };
    // SAFETY: NULL or the whole image at the default unpack alignment,
    // checked above; GL copies it.
    unsafe { (f().glTexImage2D)(target, level, internalformat, width, height, border, format, type_, p) }
}

pub fn glTexParameteri(target: GLenum, pname: GLenum, param: GLint) {
    // SAFETY: loaded GL entry point; plain values.
    unsafe { (f().glTexParameteri)(target, pname, param) }
}

pub fn glTexSubImage2D<P: PixelSlice + ?Sized>(
    target: GLenum,
    level: GLint,
    xoffset: GLint,
    yoffset: GLint,
    width: GLsizei,
    height: GLsizei,
    format: GLenum,
    type_: GLenum,
    pixels: &P,
) {
    assert!(pixels.byte_len() >= image_bytes(width, height, format, type_, 4));
    // SAFETY: the whole rectangle at the default unpack alignment, checked
    // above; GL copies it.
    unsafe { (f().glTexSubImage2D)(target, level, xoffset, yoffset, width, height, format, type_, pixels.ptr()) }
}

pub fn glUniform1f(location: GLint, v0: GLfloat) {
    // SAFETY: loaded GL entry point; plain values.
    unsafe { (f().glUniform1f)(location, v0) }
}

pub fn glUniform1i(location: GLint, v0: GLint) {
    // SAFETY: as above.
    unsafe { (f().glUniform1i)(location, v0) }
}

pub fn glUniform3f(location: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat) {
    // SAFETY: as above.
    unsafe { (f().glUniform3f)(location, v0, v1, v2) }
}

pub fn glUniform3fv(location: GLint, count: GLsizei, value: &[GLfloat]) {
    assert!(count >= 0 && value.len() >= count as usize * 3);
    // SAFETY: count vec3s, checked above.
    unsafe { (f().glUniform3fv)(location, count, value.as_ptr()) }
}

pub fn glUseProgram(program: GLuint) {
    // SAFETY: loaded GL entry point; plain values.
    unsafe { (f().glUseProgram)(program) }
}

pub fn glViewport(x: GLint, y: GLint, width: GLsizei, height: GLsizei) {
    // SAFETY: as above.
    unsafe { (f().glViewport)(x, y, width, height) }
}

// ---- ImGui's OpenGL 3 backend (imguin/impl_opengl) ----

mod c {
    use super::*;
    unsafe extern "C" {
        pub fn ImGui_ImplOpenGL3_Init(glsl_version: *const c_char) -> bool;
        pub fn ImGui_ImplOpenGL3_NewFrame();
        pub fn ImGui_ImplOpenGL3_RenderDrawData(draw_data: *mut ImDrawData);
    }
}

pub fn ImGui_ImplOpenGL3_Init(glsl_version: &str) -> bool {
    let v = cstr(glsl_version);
    // SAFETY: a NUL-terminated version string the backend copies; a GL
    // context and an ImGui context are current.
    unsafe { c::ImGui_ImplOpenGL3_Init(v.as_ptr()) }
}

pub fn ImGui_ImplOpenGL3_NewFrame() {
    // SAFETY: plain call after ImGui_ImplOpenGL3_Init.
    unsafe { c::ImGui_ImplOpenGL3_NewFrame() }
}

pub fn ImGui_ImplOpenGL3_RenderDrawData(draw_data: Option<CPtr<ImDrawData>>) {
    // SAFETY: igGetDrawData's result after igRender (or NULL).
    unsafe { c::ImGui_ImplOpenGL3_RenderDrawData(draw_data.map_or(std::ptr::null_mut(), |d| d.as_ptr())) }
}
