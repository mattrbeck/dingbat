//! Port of `src/dingbat/common/atomicfile.nim`: write to a temp file beside
//! the target, sync, rename over it.

use std::io::Write;

pub fn write_file_atomic(path: &str, data: &[u8], sync: bool) -> std::io::Result<()> {
    let tmp = format!("{path}.tmp{}", std::process::id());
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.flush()?;
        if sync {
            sync_file(&f)?;
        }
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

// PORT: the Nim calls fsync(2) (FlushFileBuffers on Windows) and nothing on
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
