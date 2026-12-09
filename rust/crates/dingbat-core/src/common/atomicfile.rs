//! Port of `src/dingbat/common/atomicfile.nim`: write to a temp file beside
//! the target, sync, rename over it.

use std::io::Write;

pub fn write_file_atomic(path: &str, data: &[u8], sync: bool) -> std::io::Result<()> {
    let tmp = format!("{path}.tmp{}", std::process::id());
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.flush()?;
        if sync && !cfg!(target_arch = "wasm32") {
            f.sync_all()?;
        }
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}
