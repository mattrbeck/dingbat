//! The C, C++ and Objective-C++ the desktop links, compiled as the Nim build
//! compiles them (imguin's cimgui.nim, frontend/imgui_sdl3.nim,
//! frontend/presenter.nim, frontend/rtc.nim):
//!
//! - feature `imgui`: Dear ImGui 1.92.4 and cimgui from imguin's own copy
//!   (`DINGBAT_CIMGUI_DIR`, else ~/.nimble/pkgs2/imguin-1.92.4.0-*), the one
//!   the Nim app is built from, so both draw with the same ImGui.
//! - feature `sdl`: ImGui's SDL 3 backend; on macOS the vendored Metal
//!   backend and presenter_metal.mm, elsewhere (and on macOS with feature
//!   `opengl`) ImGui's OpenGL 3 backend.
//!   SDL itself is linked by sdl3-sys (pkg-config); its headers come from
//!   pkg-config here too.
//! - feature `online`: rtc_shim.c and deps/webrtc/lib/libwebrtcdc.a
//!   (`DINGBAT_WEBRTC_PREFIX` overrides deps/webrtc, as -d:webrtc_prefix).
//!
//! The C sources stay where the Nim build reads them (src/dingbat/frontend).

use std::env;
use std::path::{Path, PathBuf};

fn find_cimgui() -> PathBuf {
    println!("cargo:rerun-if-env-changed=DINGBAT_CIMGUI_DIR");
    if let Some(d) = env::var_os("DINGBAT_CIMGUI_DIR") {
        return PathBuf::from(d);
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).unwrap_or_default();
    let pkgs = Path::new(&home).join(".nimble/pkgs2");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&pkgs)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("imguin-1.92.4.0-"))
                })
                .map(|p| p.join("imguin/private/cimgui"))
                .filter(|p| p.join("imgui/imgui.h").exists())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    match found.pop() {
        Some(d) => d,
        None => panic!(
            "Dear ImGui sources not found: install imguin 1.92.4 (`nimble install imguin@1.92.4`) \
             or set DINGBAT_CIMGUI_DIR to its imguin/private/cimgui"
        ),
    }
}

/// The defines imguin's cimgui.nim passes to every C/C++ file of the build.
fn imgui_defines(b: &mut cc::Build) {
    b.define("ImDrawIdx", "unsigned int");
    b.define("IMGUI_IMPL_API", "extern \"C\"");
}

fn sdl_include_paths() -> Vec<PathBuf> {
    // sdl3-sys links the library; the backend's C++ needs <SDL3/SDL.h>.
    match pkg_config::Config::new().cargo_metadata(false).probe("sdl3") {
        Ok(lib) => lib.include_paths,
        Err(_) => Vec::new(), // /usr/include or /usr/local/include, as nim.cfg says
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest.join("../../..").canonicalize().unwrap();
    let frontend = repo.join("src/dingbat/frontend");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let imgui = env::var_os("CARGO_FEATURE_IMGUI").is_some();
    let sdl = env::var_os("CARGO_FEATURE_SDL").is_some();
    let online = env::var_os("CARGO_FEATURE_ONLINE").is_some();
    let opengl = target_os != "macos" || env::var_os("CARGO_FEATURE_OPENGL").is_some();
    println!("cargo:rerun-if-changed=build.rs");

    let cim = if imgui || sdl { Some(find_cimgui()) } else { None };

    if let Some(cim) = &cim {
        if imgui {
            let mut b = cc::Build::new();
            b.cpp(true).include(cim).include(cim.join("imgui")).warnings(false);
            imgui_defines(&mut b);
            for f in ["cimgui.cpp"] {
                b.file(cim.join(f));
            }
            for f in ["imgui.cpp", "imgui_demo.cpp", "imgui_draw.cpp", "imgui_tables.cpp", "imgui_widgets.cpp"] {
                b.file(cim.join("imgui").join(f));
            }
            b.compile("dingbat_cimgui");
        }
    }

    if sdl {
        let cim = cim.as_ref().unwrap();
        let backends = cim.join("imgui/backends");
        let mut b = cc::Build::new();
        b.cpp(true).include(cim).include(cim.join("imgui")).warnings(false);
        imgui_defines(&mut b);
        for p in sdl_include_paths() {
            b.include(p);
        }
        b.file(backends.join("imgui_impl_sdl3.cpp"));
        if !opengl {
            // presenter.nim: {.compile("...mm", "-fobjc-arc").}
            let mut m = cc::Build::new();
            m.cpp(true).include(cim).include(cim.join("imgui")).include(&frontend).warnings(false);
            imgui_defines(&mut m);
            m.file(frontend.join("vendor/imgui_impl_metal.mm"));
            m.file(frontend.join("presenter_metal.mm"));
            m.flag("-fobjc-arc");
            m.compile("dingbat_metal");
            println!("cargo:rerun-if-changed={}", frontend.join("presenter_metal.mm").display());
            println!("cargo:rerun-if-changed={}", frontend.join("vendor/imgui_impl_metal.mm").display());
            for fw in ["Foundation", "Metal", "QuartzCore"] {
                println!("cargo:rustc-link-lib=framework={fw}");
            }
        } else {
            // imguin/impl_opengl.nim
            b.define("CIMGUI_USE_OPENGL3", None);
            b.file(backends.join("imgui_impl_opengl3.cpp"));
            if target_os == "macos" {
                println!("cargo:rustc-link-lib=framework=OpenGL");
            } else if target_os == "windows" {
                println!("cargo:rustc-link-lib=opengl32");
            } else {
                println!("cargo:rustc-link-lib=GL");
            }
        }
        b.compile("dingbat_imgui_backends");
    }

    if online {
        println!("cargo:rerun-if-env-changed=DINGBAT_WEBRTC_PREFIX");
        let prefix = env::var_os("DINGBAT_WEBRTC_PREFIX")
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.join("deps/webrtc"));
        let lib = prefix.join("lib/libwebrtcdc.a");
        println!("cargo:rerun-if-env-changed=DINGBAT_WEBRTC_CHECK_ONLY");
        if !lib.exists() && env::var_os("DINGBAT_WEBRTC_CHECK_ONLY").is_some() {
            // `cargo check --features online` without the library: the
            // bindings type-check; nothing links.
            println!("cargo:warning=online: no {}, type-check only", lib.display());
            return;
        }
        if !lib.exists() {
            panic!(
                "online link: no {} (build it with .github/scripts/build-webrtc.sh, or set DINGBAT_WEBRTC_PREFIX)",
                lib.display()
            );
        }
        let mut b = cc::Build::new();
        b.include(prefix.join("include")).file(frontend.join("rtc_shim.c")).warnings(false);
        b.compile("dingbat_rtc_shim");
        println!("cargo:rerun-if-changed={}", frontend.join("rtc_shim.c").display());
        println!("cargo:rustc-link-search=native={}", prefix.join("lib").display());
        println!("cargo:rustc-link-lib=static=webrtcdc");
        match target_os.as_str() {
            "macos" => println!("cargo:rustc-link-lib=c++"),
            "windows" => {
                for l in ["ws2_32", "iphlpapi", "bcrypt"] {
                    println!("cargo:rustc-link-lib={l}");
                }
            }
            _ => {
                println!("cargo:rustc-link-lib=stdc++");
                println!("cargo:rustc-link-lib=pthread");
            }
        }
    }
}
