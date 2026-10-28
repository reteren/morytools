//! Windows clipboard plumbing for Explorer file lists and image formats.
//! Image decoding and conversion live in mory-tools.

use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mory_core::{MoryError, MoryResult};
use mory_tools::clipboard_image::ClipboardImage;
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
const CF_HDROP: u32 = 15;
static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);

fn clipboard_error(context: &str, error: impl std::fmt::Display) -> MoryError {
    MoryError::Other(format!("clipboard {context}: {error}"))
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open(owner: Option<HWND>) -> MoryResult<Self> {
        for attempt in 0..10 {
            // Windows permits one clipboard owner at a time. A short retry
            // covers transient contention with Explorer and screenshot tools.
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(Self);
            }
            if attempt < 9 {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Err(MoryError::Other("clipboard is busy".into()))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Reads only paths while holding the clipboard lock. File probing happens
/// later through the same intake as drag and drop.
pub fn copied_file_paths() -> MoryResult<Option<Vec<String>>> {
    let _guard = ClipboardGuard::open(None)?;
    if unsafe { IsClipboardFormatAvailable(CF_HDROP) }.is_err() {
        return Ok(None);
    }
    let handle = unsafe { GetClipboardData(CF_HDROP) }.map_err(|e| clipboard_error("read", e))?;
    let hdrop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, index, None) };
        if len == 0 {
            continue;
        }
        let mut wide = vec![0u16; len as usize + 1];
        let copied = unsafe { DragQueryFileW(hdrop, index, Some(&mut wide)) };
        if copied > 0 {
            paths.push(String::from_utf16_lossy(&wide[..copied as usize]));
        }
    }
    Ok(if paths.is_empty() { None } else { Some(paths) })
}

/// DROPFILES header and a double-null-terminated UTF-16 path list.
pub fn build_cf_hdrop(paths: &[PathBuf]) -> MoryResult<Vec<u8>> {
    if paths.is_empty() {
        return Err(MoryError::InvalidParams("no files to copy or drag".into()));
    }
    let mut wide = Vec::new();
    for path in paths {
        wide.extend(path.as_os_str().encode_wide());
        wide.push(0);
    }
    wide.push(0);
    let size = wide
        .len()
        .checked_mul(2)
        .and_then(|n| n.checked_add(20))
        .ok_or_else(|| MoryError::Other("clipboard file list is too large".into()))?;
    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(&20u32.to_le_bytes()); // pFiles
    bytes.extend_from_slice(&[0; 12]); // POINT and fNC
    bytes.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for unit in wide {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(bytes)
}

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

fn clipboard_dir() -> PathBuf {
    std::env::temp_dir().join("morytools").join("clipboard")
}

/// On startup, discard earlier copies unless the clipboard still advertises
/// their paths. A busy clipboard leaves all copies intact until a later start.
pub fn cleanup_old_files() {
    let Ok(active) = copied_file_paths() else { return };
    cleanup_except(
        &clipboard_dir(),
        &active.unwrap_or_default().into_iter().map(PathBuf::from).collect::<Vec<_>>(),
    );
}

fn cleanup_except(dir: &Path, active: &[PathBuf]) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && !active.contains(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Publishes an already staged result as both an image and a file. Explorer
/// reads CF_HDROP; chat apps, Office and GIMP read PNG; Photoshop reads
/// CF_DIBV5; older programs CF_DIB.
pub fn write_image_and_file(owner: usize, path: &Path, image: &ClipboardImage) -> MoryResult<()> {
    let hdrop = build_cf_hdrop(&[path.to_path_buf()])?;
    let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let image_png_format = unsafe { RegisterClipboardFormatW(w!("image/png")) };
    if png_format == 0 || image_png_format == 0 {
        return Err(MoryError::Other("clipboard PNG format registration failed".into()));
    }
    // Tauri's HWND comes from windows 0.62; this crate uses windows 0.61.
    // Pass its raw pointer-sized value across the blocking-thread boundary.
    let _guard = ClipboardGuard::open(Some(HWND(owner as *mut _)))?;
    unsafe { EmptyClipboard() }.map_err(|e| clipboard_error("clear", e))?;
    set_clipboard_raw(png_format, &image.png)?;
    set_clipboard_raw(image_png_format, &image.png)?;
    set_clipboard_raw(CF_DIBV5, &image.dib_v5)?;
    set_clipboard_hdrop(&hdrop)?;
    // Our own CF_DIB: one Windows derived from the DIBV5 would take the
    // repeated masks for pixels.
    set_clipboard_raw(CF_DIB, &image.dib)?;
    Ok(())
}

/// Publishes a staged video or audio result as a file only (Explorer, chat
/// apps and editors paste files).
pub fn write_file(owner: usize, path: &Path) -> MoryResult<()> {
    let hdrop = build_cf_hdrop(&[path.to_path_buf()])?;
    let _guard = ClipboardGuard::open(Some(HWND(owner as *mut _)))?;
    unsafe { EmptyClipboard() }.map_err(|e| clipboard_error("clear", e))?;
    set_clipboard_hdrop(&hdrop)
}

fn set_clipboard_hdrop(bytes: &[u8]) -> MoryResult<()> {
    set_clipboard_raw(CF_HDROP, bytes)
}

fn set_clipboard_raw(format: u32, bytes: &[u8]) -> MoryResult<()> {
    if format == 0 || bytes.is_empty() {
        return Err(MoryError::Other("clipboard format registration or data failed".into()));
    }
    // GMEM_MOVEABLE ownership transfers to Windows only after SetClipboardData
    // succeeds. Every earlier failure frees the allocation here.
    let global =
        unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.map_err(|e| clipboard_error("allocate", e))?;
    let ptr = unsafe { GlobalLock(global) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(global));
        }
        return Err(MoryError::Other("clipboard memory lock failed".into()));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(global);
    }
    if let Err(error) = unsafe { SetClipboardData(format, Some(HANDLE(global.0))) } {
        unsafe {
            let _ = GlobalFree(Some(global));
        }
        return Err(clipboard_error("write", error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[test]
    fn hdrop_round_trips_unicode_paths() {
        let original = [PathBuf::from(r"C:\Фото\снимок.png"), PathBuf::from(r"D:\a b\x.gif")];
        let bytes = build_cf_hdrop(&original).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 1);
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);
        let (pairs, _) = bytes[20..].as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        let decoded: Vec<PathBuf> = units
            .split(|unit| *unit == 0)
            .filter(|path| !path.is_empty())
            .map(|path| PathBuf::from(OsString::from_wide(path)))
            .collect();
        assert_eq!(decoded, original);
    }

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
