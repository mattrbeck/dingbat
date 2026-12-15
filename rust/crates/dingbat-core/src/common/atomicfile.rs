//! Port of `src/dingbat/common/atomicfile.nim`: write to a temp file beside
//! the target, sync, rename over it.
//!
//! PORT: battery saves go through `write_save_file`, which a host may hand to
//! a writer of its own (`set_save_writer`: the iOS library's writer thread,
//! dingbat-ios `writer.rs`). The Nim's hook replaced every write; here only
//! the battery saves, the writes made from inside a frame.

use std::io::Write;
use std::sync::OnceLock;

/// Does what `write_file_atomic` does, perhaps later and on another thread.
/// Ok means the write is taken; Err that the last one to this path failed.
pub type SaveWriter = fn(path: &str, data: &[u8], sync: bool) -> std::io::Result<()>;

static SAVE_WRITER: OnceLock<SaveWriter> = OnceLock::new();

/// Once per process; a second call changes nothing.
pub fn set_save_writer(w: SaveWriter) {
    let _ = SAVE_WRITER.set(w);
}

/// A battery save: `write_file_atomic`, or the host's writer when it set one.
pub fn write_save_file(path: &str, data: &[u8], sync: bool) -> std::io::Result<()> {
    match SAVE_WRITER.get() {
        Some(w) => w(path, data, sync),
        None => write_file_atomic(path, data, sync),
    }
}

pub fn write_file_atomic(path: &str, data: &[u8], sync: bool) -> std::io::Result<()> {
    write_file_atomic_staged(path, data, sync, || Ok(()))
}

/// `write_file_atomic` with `before_rename` run once the temp file is
/// complete: an Err there leaves the target as it was.
pub fn write_file_atomic_staged(
    path: &str,
    data: &[u8],
    sync: bool,
    before_rename: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let tmp = format!("{path}.tmp{}", std::process::id());
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.flush()?;
        if sync {
            sync_file(&f)?;
        }
        drop(f);
        before_rename()?;
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

// The Nim calls fsync(2) (FlushFileBuffers on Windows) and nothing on
// emscripten. std's sync_all is F_FULLFSYNC on Apple platforms.
#[cfg(all(unix, not(target_os = "emscripten")))]
fn sync_file(f: &std::fs::File) -> std::io::Result<()> {
    rustix::fs::fsync(f).map_err(std::io::Error::from)
}

#[cfg(windows)]
fn sync_file(f: &std::fs::File) -> std::io::Result<()> {
    f.sync_all()
}

#[cfg(not(any(windows, all(unix, not(target_os = "emscripten")))))]
fn sync_file(_f: &std::fs::File) -> std::io::Result<()> {
    Ok(())
}
