//! The staging folder: where results wait until the user saves them.
//!
//! Every tool writes into `%TEMP%\morytools\session-<pid>\`. Save / Save As /
//! Save all copy from there to the real destination (docs/ARCHITECTURE.md,
//! "Поток данных"). This is what makes the compare slider, Ctrl+C and
//! drag-out work before anything has touched the user's folders.
//!
//! The folder is removed on exit; leftovers from a crash are removed on the
//! next start. "Leftover" means its process is gone: Explorer starts a
//! short-lived `morytools.exe` per selected file, and those must not wipe the
//! running instance's unsaved results.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mory_core::naming::sanitize_file_stem;
use mory_core::MoryResult;

pub struct Staging {
    dir: PathBuf,
    counter: AtomicU64,
}

impl Staging {
    pub fn create() -> MoryResult<Self> {
        let base = std::env::temp_dir().join("morytools");
        let dir = base.join(format!("session-{}", std::process::id()));
        if let Ok(entries) = fs::read_dir(&base) {
            for e in entries.flatten() {
                let p = e.path();
                let pid = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix("session-"))
                    .and_then(|n| n.parse::<u32>().ok());
                let stale = pid.is_some_and(process_is_stale);
                if stale && p != dir {
                    let _ = fs::remove_dir_all(&p);
                }
            }
        }
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, counter: AtomicU64::new(0) })
    }

    /// A fresh path `NNNN-<stem>.<ext>` inside the session folder. Each result
    /// gets its own file, so undo can step back to an earlier one.
    pub fn new_file(&self, stem: &str, ext: &str) -> PathBuf {
        let n = self.counter.fetch_add(1, Ordering::SeqCst);
        let stem = sanitize_file_stem(stem);
        let name = if ext.is_empty() { format!("{n:04}-{stem}") } else { format!("{n:04}-{stem}.{ext}") };
        self.dir.join(name)
    }

    pub fn contains(&self, path: &Path) -> bool {
        path.starts_with(&self.dir)
    }

    /// The name a staged file had before staging: `0003-photo.png` → `photo`.
    pub fn original_stem(path: &Path) -> String {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
        match stem.split_once('-') {
            Some((n, rest)) if n.len() == 4 && n.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
            _ => stem.to_string(),
        }
    }

    pub fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(windows)]
fn process_is_stale(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked, only queried, and closed before return.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return true;
        };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(handle);
        !alive
    }
}

#[cfg(not(windows))]
fn process_is_stale(pid: u32) -> bool {
    // `ps` answers 1 when nothing runs under the number; if it cannot be
    // started, other sessions are left alone.
    std::process::Command::new("ps")
        .args(["-p", &pid.to_string()])
        .output()
        .is_ok_and(|out| out.status.code() == Some(1) && out.stderr.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_live_and_dead_processes() {
        assert!(!process_is_stale(std::process::id()));
        // A number no process gets: `ps` on a Mac refuses anything above 99999.
        let free = if cfg!(target_os = "macos") {
            99_999
        } else if cfg!(windows) {
            u32::MAX - 1
        } else {
            4_194_305
        };
        assert!(process_is_stale(free));
    }

    #[test]
    fn original_stem_strips_counter() {
        assert_eq!(Staging::original_stem(Path::new("/t/0003-photo.png")), "photo");
        assert_eq!(Staging::original_stem(Path::new("/t/my-photo.png")), "my-photo");
        assert_eq!(Staging::original_stem(Path::new("/t/0001-a-b.gif")), "a-b");
    }
}
