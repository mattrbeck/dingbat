//! The C, C++ and Objective-C++ the desktop links:
//!
//! - feature `imgui`: Dear ImGui 1.92.4 (docking) and cimgui, vendored in
//!   rust/vendor/cimgui from imguin 1.92.4.0 (the copy the Nim app builds).
//! - feature `sdl`: ImGui's SDL 3 backend; on macOS the vendored Metal
//!   backend and native/presenter_metal.mm, elsewhere (and on macOS with
//!   feature `opengl`) ImGui's OpenGL 3 backend. SDL itself is linked by
//!   sdl3-sys (pkg-config; `static-sdl` links libSDL3.a); its headers come
//!   from pkg-config here too.
//! - feature `online`: native/rtc_shim.c and deps/webrtc/lib/libwebrtcdc.a
//!   (`DINGBAT_WEBRTC_PREFIX` overrides deps/webrtc).
//! - Windows: the icon and version resource
//!   (tools/docker/windows-cross/dingbat.rc, through windres), and the C++
//!   runtime linked statically.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A C++ build as every one here is made. On Windows the C++ runtime is
/// linked statically once at the end (`static_cxx_runtime`), not by cc.
fn cpp_build(windows: bool) -> cc::Build {
    let mut b = cc::Build::new();
    b.cpp(true).warnings(false);
    if windows {
        b.cpp_link_stdlib(None);
    }
    b
}

/// libstdc++ and winpthread from the mingw toolchain, as archives: the exe
/// then imports only Windows' own DLLs. After every C++ library above.
fn static_cxx_runtime() {
    println!("cargo:rustc-link-lib=static:-bundle=stdc++");
    println!("cargo:rustc-link-lib=static:-bundle=winpthread");
    println!("cargo:rustc-link-arg=-static-libgcc");
}

/// A static SDL 3 on macOS: the frameworks its pkg-config file lists
/// (`-Wl,-framework,X`, which the pkg-config crate drops).
fn sdl_static_frameworks() {
    for fw in [
        "AudioToolbox", "Carbon", "Cocoa", "CoreAudio", "CoreVideo", "ForceFeedback",
        "Foundation", "GameController", "IOKit", "Metal", "OpenGL", "QuartzCore",
    ] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
    // Newer than macOS 11: weak, as SDL links them
    for fw in ["CoreHaptics", "UniformTypeIdentifiers"] {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,{fw}");
    }
}

/// Clang's runtime library: `@available` in the Metal presenter and SDL calls
/// `__isPlatformVersionAtLeast` when the deployment target is older than the
/// version asked about, and rustc links with -nodefaultlibs.
fn clang_runtime() {
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let out = Command::new(&cc)
        .arg("--print-runtime-dir")
        .output()
        .unwrap_or_else(|e| panic!("{cc}: {e}"));
    let dir = String::from_utf8(out.stdout).expect("clang's runtime directory");
    println!("cargo:rustc-link-search=native={}", dir.trim());
    println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
}

/// The app's icon and version resource, linked into dingbat.exe.
fn windows_resource(dir: &Path) {
    let rc = dir.join("dingbat.rc");
    println!("cargo:rerun-if-changed={}", rc.display());
    println!("cargo:rerun-if-changed={}", dir.join("dingbat.ico").display());
    println!("cargo:rerun-if-env-changed=WINDRES");
    let windres = env::var("WINDRES").unwrap_or_else(|_| {
        if cfg!(windows) { "windres".to_string() } else { "x86_64-w64-mingw32-windres".to_string() }
    });
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("dingbat_res.o");
    let status = Command::new(&windres)
        .arg("--include-dir")
        .arg(dir)
        .arg(&rc)
        .args(["-O", "coff", "-o"])
        .arg(&out)
        .status()
        .unwrap_or_else(|e| panic!("{windres}: {e} (set WINDRES to the mingw resource compiler)"));
    assert!(status.success(), "{windres} failed on {}", rc.display());
    println!("cargo:rustc-link-arg-bin=dingbat={}", out.display());
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest.join("../../..");
    let native = manifest.join("native");
    let cim = manifest.join("../../vendor/cimgui");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let windows = target_os == "windows";
    let imgui = env::var_os("CARGO_FEATURE_IMGUI").is_some();
    let sdl = env::var_os("CARGO_FEATURE_SDL").is_some();
    let online = env::var_os("CARGO_FEATURE_ONLINE").is_some();
    let opengl = target_os != "macos" || env::var_os("CARGO_FEATURE_OPENGL").is_some();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", cim.display());
    let mut cxx = false;

    if imgui {
        let mut b = cpp_build(windows);
        b.include(&cim).include(cim.join("imgui"));
        imgui_defines(&mut b);
        b.file(cim.join("cimgui.cpp"));
        for f in ["imgui.cpp", "imgui_demo.cpp", "imgui_draw.cpp", "imgui_tables.cpp", "imgui_widgets.cpp"] {
            b.file(cim.join("imgui").join(f));
        }
        b.compile("dingbat_cimgui");
        cxx = true;
    }

    if sdl {
        let backends = cim.join("imgui/backends");
        let mut b = cpp_build(windows);
        b.include(&cim).include(cim.join("imgui"));
        imgui_defines(&mut b);
        for p in sdl_include_paths() {
            b.include(p);
        }
        b.file(backends.join("imgui_impl_sdl3.cpp"));
        if !opengl {
            let mut m = cpp_build(windows);
            m.include(&cim).include(cim.join("imgui")).include(&native);
            imgui_defines(&mut m);
            m.file(native.join("vendor/imgui_impl_metal.mm"));
            m.file(native.join("presenter_metal.mm"));
            m.flag("-fobjc-arc");
            m.compile("dingbat_metal");
            println!("cargo:rerun-if-changed={}", native.join("presenter_metal.mm").display());
            println!("cargo:rerun-if-changed={}", native.join("vendor/imgui_impl_metal.mm").display());
            for fw in ["Foundation", "Metal", "QuartzCore"] {
                println!("cargo:rustc-link-lib=framework={fw}");
            }
        } else {
            b.define("CIMGUI_USE_OPENGL3", None);
            b.file(backends.join("imgui_impl_opengl3.cpp"));
            if target_os == "macos" {
                println!("cargo:rustc-link-lib=framework=OpenGL");
            } else if windows {
                println!("cargo:rustc-link-lib=opengl32");
            } else {
                println!("cargo:rustc-link-lib=GL");
            }
        }
        b.compile("dingbat_imgui_backends");
        if target_os == "macos" {
            clang_runtime();
        }
        if target_os == "macos" && env::var_os("CARGO_FEATURE_STATIC_SDL").is_some() {
            sdl_static_frameworks();
        }
        if windows {
            windows_resource(&repo.join("tools/docker/windows-cross"));
        }
    }

    if online {
        println!("cargo:rerun-if-env-changed=DINGBAT_WEBRTC_PREFIX");
        let prefix =
            env::var_os("DINGBAT_WEBRTC_PREFIX").map(PathBuf::from).unwrap_or_else(|| repo.join("deps/webrtc"));
        let lib = prefix.join("lib/libwebrtcdc.a");
        println!("cargo:rerun-if-env-changed=DINGBAT_WEBRTC_CHECK_ONLY");
        if !lib.exists() && env::var_os("DINGBAT_WEBRTC_CHECK_ONLY").is_some() {
            // `cargo check --features online` without the library: the
            // bindings type-check; nothing links.
            println!("cargo:warning=online: no {}, type-check only", lib.display());
        } else {
            if !lib.exists() {
                panic!(
                    "online link: no {} (build it with .github/scripts/build-webrtc.sh, or set DINGBAT_WEBRTC_PREFIX)",
                    lib.display()
                );
            }
            let mut b = cc::Build::new();
            b.include(prefix.join("include")).file(native.join("rtc_shim.c")).warnings(false);
            b.compile("dingbat_rtc_shim");
            println!("cargo:rerun-if-changed={}", native.join("rtc_shim.c").display());
            println!("cargo:rustc-link-search=native={}", prefix.join("lib").display());
            println!("cargo:rustc-link-lib=static=webrtcdc");
            match target_os.as_str() {
                "macos" => println!("cargo:rustc-link-lib=c++"),
                "windows" => {
                    for l in ["ws2_32", "iphlpapi", "bcrypt"] {
                        println!("cargo:rustc-link-lib={l}");
                    }
                    cxx = true;
                }
                _ => {
                    println!("cargo:rustc-link-lib=stdc++");
                    println!("cargo:rustc-link-lib=pthread");
                }
            }
        }
    }

    if windows && cxx {
        static_cxx_runtime();
    }
}
