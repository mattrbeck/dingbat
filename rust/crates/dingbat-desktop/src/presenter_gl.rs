//! presenter_gl.nim: the OpenGL 3.3 core presenter (Windows and Linux):
//! presenter.rs's backend calls, one GL context on the SDL window. Textures
//! take the core's BGR555 words as they are (GL_UNSIGNED_SHORT_1_5_5_5_REV).
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};

use crate::present_shader::*;
use crate::sys::gl::*;
use crate::sys::imgui::*;
use crate::sys::imgui_sdl3::*;
use crate::sys::sdl::*;


#[derive(Clone, Copy, Default)]
struct Loc {
    sgb_backdrop: GLint,
    dmg_pal: GLint,
    tex_width: GLint,
    tex_height: GLint,
    scan_width: GLint,
    scan_height: GLint,
    color_correct: GLint,
    panel_gbc: GLint,
    lcd_grid: GLint,
    subpixel: GLint,
    sgb_border: GLint,
    filter_mode: GLint,
    dmg_remap: GLint,
    aspect: GLint,
    scale: GLint,
}

thread_local! {
    static ctx: RefCell<Option<GlContext>> = const { RefCell::new(None) };
    static game_prog: Cell<GLuint> = const { Cell::new(0) };
    static logo_prog: Cell<GLuint> = const { Cell::new(0) };
    static game_tex: Cell<GLuint> = const { Cell::new(0) };
    static border_tex: Cell<GLuint> = const { Cell::new(0) };
    static logo_tex: Cell<GLuint> = const { Cell::new(0) };
    static loc: Cell<Loc> = Cell::new(Loc::default());
}

/// Before the window exists: the context it will get.
pub fn gl_window_flags() -> SDL_WindowFlags {
    #[cfg(target_os = "macos")]
    {
        let _ = gl_set_attribute(SDL_GL_CONTEXT_FLAGS, SDL_GL_CONTEXT_FORWARD_COMPATIBLE_FLAG.0);
    }
    let _ = gl_set_attribute(SDL_GL_CONTEXT_PROFILE_MASK, SDL_GL_CONTEXT_PROFILE_CORE.0);
    let _ = gl_set_attribute(SDL_GL_CONTEXT_MAJOR_VERSION, 3);
    let _ = gl_set_attribute(SDL_GL_CONTEXT_MINOR_VERSION, 3);
    let _ = gl_set_attribute(SDL_GL_DOUBLEBUFFER, 1);
    let _ = gl_set_attribute(SDL_GL_DEPTH_SIZE, 24);
    let _ = gl_set_attribute(SDL_GL_STENCIL_SIZE, 8);
    SDL_WINDOW_OPENGL
}

fn compile_shader(src: &str, shader_type: GLenum) -> GLuint {
    let result = glCreateShader(shader_type);
    glShaderSource(result, 1, &[src]);
    glCompileShader(result);
    let mut status: GLint = 0;
    glGetShaderiv(result, GL_COMPILE_STATUS, &mut status);
    if status == 0 {
        let mut log_len: GLint = 0;
        glGetShaderiv(result, GL_INFO_LOG_LENGTH, &mut log_len);
        let mut log_buf = vec![0u8; (log_len + 1) as usize];
        glGetShaderInfoLog(result, log_len, None, &mut log_buf);
        println!("Shader compile error: {}", String::from_utf8_lossy(&log_buf));
        quit();
        std::process::exit(1);
    }
    result
}

fn link_program(vert_src: &str, frag_src: &str) -> GLuint {
    let vert = compile_shader(vert_src, GL_VERTEX_SHADER);
    let frag = compile_shader(frag_src, GL_FRAGMENT_SHADER);
    let result = glCreateProgram();
    glAttachShader(result, vert);
    glAttachShader(result, frag);
    glLinkProgram(result);
    let mut status: GLint = 0;
    glGetProgramiv(result, GL_LINK_STATUS, &mut status);
    if status == 0 {
        let mut log_len: GLint = 0;
        glGetProgramiv(result, GL_INFO_LOG_LENGTH, &mut log_len);
        let mut log_buf = vec![0u8; (log_len + 1) as usize];
        glGetProgramInfoLog(result, log_len, None, &mut log_buf);
        println!("Shader link error: {}", String::from_utf8_lossy(&log_buf));
        quit();
        std::process::exit(1);
    }
    glDeleteShader(vert);
    glDeleteShader(frag);
    result
}

fn new_texture(unit: GLenum, filter: GLenum) -> GLuint {
    // Wrap stays at the default REPEAT: the quad's tex_coord.y is in [0, -1],
    // so every fetch is at a negative V. CLAMP_TO_EDGE pins the whole picture
    // to row 0 (vertical stripes).
    let mut result: GLuint = 0;
    glGenTextures(1, std::slice::from_mut(&mut result));
    glActiveTexture(unit);
    glBindTexture(GL_TEXTURE_2D, result);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter as GLint);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter as GLint);
    result
}

fn gl_loader(name: &str) -> SDL_FunctionPointer {
    gl_get_proc_address(name)
}

pub fn gl_init(window: &Window) -> bool {
    let Some(c) = gl_create_context(window) else {
        println!("Failed to create OpenGL context: {}", get_error());
        return false;
    };
    ctx.replace(Some(c));
    let _ = gl_set_swap_interval(0); // disable vsync: main()'s scheduler paces
    if !glad_load_gl(gl_loader) {
        println!("Failed to load OpenGL extensions");
        return false;
    }
    game_tex.set(new_texture(GL_TEXTURE0, GL_NEAREST));
    // RGB5_A1 with 1_5_5_5_REV is the core's border format: BGR555 in bits 0-14,
    // opaque flag in bit 15.
    border_tex.set(new_texture(GL_TEXTURE1, GL_NEAREST));
    glTexImage2D::<[u16]>(
        GL_TEXTURE_2D,
        0,
        GL_RGB5_A1 as GLint,
        256 as GLsizei,
        224 as GLsizei,
        0,
        GL_RGBA,
        GL_UNSIGNED_SHORT_1_5_5_5_REV,
        None,
    );
    glActiveTexture(GL_TEXTURE0);
    let mut vao: GLuint = 0;
    glGenVertexArrays(1, std::slice::from_mut(&mut vao));
    glBindVertexArray(vao);
    game_prog.set(link_program(GAME_VERT_GLSL, GAME_FRAG_GLSL));
    logo_prog.set(link_program(LOGO_VERT_GLSL, LOGO_FRAG_GLSL));
    let at = |p: GLuint, name: &str| -> GLint { glGetUniformLocation(p, name) };
    let (gp, lp) = (game_prog.get(), logo_prog.get());
    loc.set(Loc {
        sgb_backdrop: at(gp, "u.sgb_backdrop"),
        dmg_pal: at(gp, "u.dmg_pal"),
        tex_width: at(gp, "u.tex_width"),
        tex_height: at(gp, "u.tex_height"),
        scan_width: at(gp, "u.scan_width"),
        scan_height: at(gp, "u.scan_height"),
        color_correct: at(gp, "u.color_correct"),
        panel_gbc: at(gp, "u.panel_gbc"),
        lcd_grid: at(gp, "u.lcd_grid"),
        subpixel: at(gp, "u.subpixel"),
        sgb_border: at(gp, "u.sgb_border"),
        filter_mode: at(gp, "u.filter_mode"),
        dmg_remap: at(gp, "u.dmg_remap"),
        aspect: at(lp, "aspect"),
        scale: at(lp, "scale"),
    });
    glUseProgram(gp);
    glUniform1i(at(gp, "input_texture"), 0);
    glUniform1i(at(gp, "border_texture"), 1);
    glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
    true
}

pub fn gl_shutdown() {
    drop(ctx.take());
}

pub fn gl_logo_upload(px: &[u8], w: isize, h: isize) {
    logo_tex.set(new_texture(GL_TEXTURE0, GL_NEAREST));
    glTexImage2D(
        GL_TEXTURE_2D,
        0,
        GL_RGBA as GLint,
        w as GLsizei,
        h as GLsizei,
        0,
        GL_RGBA,
        GL_UNSIGNED_BYTE,
        Some(px),
    );
}

/// Storage once per size; per-frame uploads use glTexSubImage2D
/// (glTexImage2D each frame costs ~0.4 ms on macOS's GL-on-Metal).
pub fn gl_game_alloc(w: isize, h: isize) {
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, game_tex.get());
    glTexImage2D::<[u16]>(
        GL_TEXTURE_2D,
        0,
        GL_RGB5 as GLint,
        w as GLsizei,
        h as GLsizei,
        0,
        GL_RGBA,
        GL_UNSIGNED_SHORT_1_5_5_5_REV,
        None,
    );
}

pub fn gl_game_upload(y0: isize, w: isize, h: isize, px: &[u16]) {
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, game_tex.get());
    glTexSubImage2D(
        GL_TEXTURE_2D,
        0,
        0,
        y0 as GLint,
        w as GLsizei,
        h as GLsizei,
        GL_RGBA,
        GL_UNSIGNED_SHORT_1_5_5_5_REV,
        px,
    );
}

pub fn gl_border_upload(px: &[u16]) {
    glActiveTexture(GL_TEXTURE1);
    glBindTexture(GL_TEXTURE_2D, border_tex.get());
    glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, 256 as GLsizei, 224 as GLsizei, GL_RGBA, GL_UNSIGNED_SHORT_1_5_5_5_REV, px);
    glActiveTexture(GL_TEXTURE0);
}

pub fn gl_begin(pw: isize, ph: isize, r: f32, g: f32, b: f32) {
    glViewport(0, 0, pw as GLsizei, ph as GLsizei);
    glClearColor(r, g, b, 1.0f32);
    glClear(GL_COLOR_BUFFER_BIT);
}

/// Into (x, y, w, h), back-buffer pixels from the bottom left; the viewport
/// goes back to the whole pw x ph window after.
pub fn gl_draw_game(x: isize, y: isize, w: isize, h: isize, pw: isize, ph: isize, look: &Look) {
    let loc_ = loc.get();
    glDisable(GL_BLEND);
    glUseProgram(game_prog.get());
    glActiveTexture(GL_TEXTURE1);
    glBindTexture(GL_TEXTURE_2D, border_tex.get());
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, game_tex.get());
    glUniform3f(loc_.sgb_backdrop, look.sgb_backdrop[0], look.sgb_backdrop[1], look.sgb_backdrop[2]);
    let pal = look.dmg_pal;
    glUniform3fv(loc_.dmg_pal, 4, &pal);
    glUniform1f(loc_.tex_width, look.tex_width);
    glUniform1f(loc_.tex_height, look.tex_height);
    glUniform1f(loc_.scan_width, look.scan_width);
    glUniform1f(loc_.scan_height, look.scan_height);
    glUniform1i(loc_.color_correct, look.color_correct as GLint);
    glUniform1i(loc_.panel_gbc, look.panel_gbc as GLint);
    glUniform1i(loc_.lcd_grid, look.lcd_grid as GLint);
    glUniform1i(loc_.subpixel, look.subpixel as GLint);
    glUniform1i(loc_.sgb_border, look.sgb_border as GLint);
    glUniform1i(loc_.filter_mode, look.filter_mode as GLint);
    glUniform1i(loc_.dmg_remap, look.dmg_remap as GLint);
    glViewport(x as GLint, y as GLint, w as GLsizei, h as GLsizei);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
    glViewport(0, 0, pw as GLsizei, ph as GLsizei);
}

pub fn gl_draw_logo(aspect: f32, scale: f32) {
    let loc_ = loc.get();
    glEnable(GL_BLEND);
    glUseProgram(logo_prog.get());
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, logo_tex.get());
    glUniform1f(loc_.aspect, aspect);
    glUniform1f(loc_.scale, scale);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
}

/// The back buffer's (x, y, w, h) (from the bottom left) as RGB rows, top
/// row first.
pub fn gl_read(x: isize, y: isize, w: isize, h: isize) -> Vec<u8> {
    let mut pix = vec![0u8; (w * h * 3) as usize];
    glPixelStorei(GL_PACK_ALIGNMENT, 1);
    glReadPixels(x as GLint, y as GLint, w as GLsizei, h as GLsizei, GL_RGB, GL_UNSIGNED_BYTE, &mut pix);
    let mut result = vec![0u8; pix.len()];
    let stride = (w * 3) as usize;
    for row in 0..h as usize {
        result[row * stride..row * stride + stride]
            .copy_from_slice(&pix[(h as usize - 1 - row) * stride..(h as usize - 1 - row) * stride + stride]);
    }
    result
}

pub fn gl_present(window: &Window) {
    let _ = gl_swap_window(window);
}

pub fn gl_imgui_init(window: &Window) {
    ctx.with_borrow(|c| {
        if let Some(c) = c {
            let _ = ImGui_ImplSDL3_InitForOpenGL(window, c);
        }
    });
    let _ = ImGui_ImplOpenGL3_Init("#version 330");
}

pub fn gl_imgui_new_frame() {
    ImGui_ImplOpenGL3_NewFrame();
}

pub fn gl_imgui_render(dd: Option<CPtr<ImDrawData>>) {
    ImGui_ImplOpenGL3_RenderDrawData(dd);
}

/// An ImGui image's texture (its ImTextureID), deleted when dropped while
/// the context lives (its end deletes the rest). 0: none yet.
#[derive(Default)]
pub struct GlUiTexture(GLuint);

impl GlUiTexture {
    pub fn id(&self) -> u64 {
        self.0 as u64
    }
}

impl Drop for GlUiTexture {
    fn drop(&mut self) {
        if self.0 != 0 && ctx.with_borrow(|c| c.is_some()) {
            glDeleteTextures(1, &[self.0]);
        }
    }
}

/// Create or refill an ImGui image. The binding on unit 0 is kept: the
/// draws bind their own, but ImGui's backend restores what it found.
pub fn gl_ui_texture<P: PixelSlice + ?Sized>(tex: &mut GlUiTexture, px: &P, w: isize, h: isize, bgr555: bool, linear: bool) {
    let mut prev: GLint = 0;
    glActiveTexture(GL_TEXTURE0);
    glGetIntegerv(GL_TEXTURE_BINDING_2D, &mut prev);
    if tex.0 == 0 {
        glGenTextures(1, std::slice::from_mut(&mut tex.0));
    }
    let t = tex.0;
    glBindTexture(GL_TEXTURE_2D, t);
    let f = (if linear { GL_LINEAR } else { GL_NEAREST }) as GLint;
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, f);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, f);
    // Linear filtering at an image's edge would blend in the opposite edge's
    // texels under the default REPEAT (a thumbnail's bottom row on its top)
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as GLint);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as GLint);
    if bgr555 {
        glTexImage2D(
            GL_TEXTURE_2D,
            0,
            GL_RGB5 as GLint,
            w as GLsizei,
            h as GLsizei,
            0,
            GL_RGBA,
            GL_UNSIGNED_SHORT_1_5_5_5_REV,
            Some(px),
        );
    } else {
        glTexImage2D(
            GL_TEXTURE_2D,
            0,
            GL_RGBA8 as GLint,
            w as GLsizei,
            h as GLsizei,
            0,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            Some(px),
        );
    }
    glBindTexture(GL_TEXTURE_2D, prev as GLuint);
}

pub fn gl_info() -> Vec<String> {
    vec![
        "OpenGL".to_string(),
        format!("  Version: {}", glGetString(GL_VERSION)),
        format!("  Shading: {}", glGetString(GL_SHADING_LANGUAGE_VERSION)),
    ]
}
