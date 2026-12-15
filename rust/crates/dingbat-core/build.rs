//! Nim's compile-time `staticExec` git reads for common/linksync.rs (CORE_ID,
//! BUILD_TIME): the raw command output goes to OUT_DIR and linksync.rs does
//! the rest at compile time, as the Nim const blocks do.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// `staticExec`: the command's stdout and stderr, empty if it cannot run.
fn static_exec(root: &Path, args: &[&str]) -> String {
    match Command::new("git").arg("-C").arg(root).args(args).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            s
        }
        Err(_) => String::new(),
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    // rust/crates/dingbat-core -> the repository root (linksync.nim's root).
    let root = manifest.join("../../..");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let trees = static_exec(
        &root,
        &[
            "rev-parse",
            "HEAD:rust/crates/dingbat-core/src/gba",
            "HEAD:rust/crates/dingbat-core/src/gb",
            "HEAD:rust/crates/dingbat-core/src/common",
        ],
    );
    std::fs::write(out.join("core_trees.txt"), trees).unwrap();
    let t = static_exec(&root, &["show", "-s", "--format=%ct", "HEAD"]);
    std::fs::write(out.join("build_time.txt"), t).unwrap();

    // Rerun when HEAD moves (a commit, a checkout), not on every source edit.
    println!("cargo:rerun-if-changed=build.rs");
    let mut watch = Vec::new();
    watch.push(static_exec(&root, &["rev-parse", "--git-path", "HEAD"]));
    let head_ref = static_exec(&root, &["symbolic-ref", "-q", "HEAD"]);
    if head_ref.trim().starts_with("refs/") {
        watch.push(static_exec(&root, &["rev-parse", "--git-path", head_ref.trim()]));
    }
    watch.push(static_exec(&root, &["rev-parse", "--git-path", "packed-refs"]));
    for w in watch {
        let w = w.trim();
        if w.is_empty() || w.contains('\n') {
            continue;
        }
        let p = if Path::new(w).is_absolute() { PathBuf::from(w) } else { root.join(w) };
        if p.is_file() {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    }
}
