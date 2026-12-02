//! The clipboard outside Windows, through arboard (NSPasteboard on a Mac).
//!
//! arboard clears the clipboard on every write, so a result goes as one kind:
//! a picture as pixels (Preview, Photoshop, chat apps paste it), anything else
//! as a file (Finder pastes it). Windows puts both at once (`clipboard.rs`).

use std::path::{Path, PathBuf};

use mory_core::{MoryError, MoryResult};

use crate::clipboard_files::{cleanup_except, clipboard_dir};

fn open() -> MoryResult<arboard::Clipboard> {
    arboard::Clipboard::new().map_err(|e| MoryError::Other(format!("clipboard: {e}")))
}

/// Straight RGBA pixels, as `mory_tools::clipboard_image::rgba_from_path` gives them.
pub fn write_image(width: u32, height: u32, rgba: Vec<u8>) -> MoryResult<()> {
    let image = arboard::ImageData { width: width as usize, height: height as usize, bytes: rgba.into() };
    open()?.set_image(image).map_err(|e| MoryError::Other(format!("clipboard image: {e}")))
}

/// A file Finder can paste: give it a `durable_copy`, not a staged path.
pub fn write_file(path: &Path) -> MoryResult<()> {
    open()?.set().file_list(&[path]).map_err(|e| MoryError::Other(format!("clipboard file: {e}")))
}

/// Files copied in Finder, or `None` when the clipboard holds none.
pub fn copied_file_paths() -> MoryResult<Option<Vec<String>>> {
    match open()?.get().file_list() {
        Ok(paths) => Ok(Some(paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(MoryError::Other(format!("clipboard files: {e}"))),
    }
}

/// On startup, discard earlier copies unless the clipboard still holds them.
pub fn cleanup_old_files() {
    let Ok(active) = copied_file_paths() else { return };
    let active: Vec<PathBuf> = active.unwrap_or_default().into_iter().map(PathBuf::from).collect();
    cleanup_except(&clipboard_dir(), &active);
}
