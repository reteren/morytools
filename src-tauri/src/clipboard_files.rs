//! Files put on the clipboard: a copy of the staged result in a folder of its
//! own, so pasting still works after the staging folder is cleaned up. Shared
//! by the Windows clipboard (`clipboard.rs`) and the macOS one (`clipboard_mac.rs`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use mory_core::{MoryError, MoryResult};

static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Files placed on the clipboard outlive the current staging session.
pub fn durable_copy(path: &Path) -> MoryResult<PathBuf> {
    copy_to_dir(path, &clipboard_dir())
}

fn copy_to_dir(path: &Path, dir: &Path) -> MoryResult<PathBuf> {
    fs::create_dir_all(dir)?;
    let name =
        path.file_name().ok_or_else(|| MoryError::InvalidParams("clipboard file has no name".into()))?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let counter = COPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dest = dir.join(format!("{}-{stamp}-{counter}-{}", std::process::id(), name.to_string_lossy()));
    fs::copy(path, &dest)?;
    Ok(dest)
}

pub fn clipboard_dir() -> PathBuf {
    std::env::temp_dir().join("morytools").join("clipboard")
}

/// Removes earlier copies except the ones the clipboard still holds. Paths are
/// compared resolved: on a Mac the temp folder `/var/…` comes back from the
/// clipboard as `/private/var/…`.
pub fn cleanup_except(dir: &Path, active: &[PathBuf]) {
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let active: Vec<PathBuf> = active.iter().map(|p| real(p.as_path())).collect();
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && !active.contains(&real(&path)) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_preserves_the_current_clipboard_file() {
        let temp = tempfile::tempdir().unwrap();
        let active = temp.path().join("active.png");
        let stale = temp.path().join("stale.png");
        fs::write(&active, b"active").unwrap();
        fs::write(&stale, b"stale").unwrap();
        cleanup_except(temp.path(), std::slice::from_ref(&active));
        assert!(active.exists());
        assert!(!stale.exists());
    }

    #[test]
    fn clipboard_copy_survives_source_removal() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        fs::write(&source, b"result bytes").unwrap();
        let copied = copy_to_dir(&source, &temp.path().join("clipboard")).unwrap();
        fs::remove_file(source).unwrap();
        assert_eq!(fs::read(copied).unwrap(), b"result bytes");
    }
}
