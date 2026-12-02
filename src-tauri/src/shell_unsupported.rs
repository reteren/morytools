//! The shell outside Windows. Explorer's menu and OLE have no counterpart here;
//! on a Mac a result is dragged out with an `NSDraggingSession` (`drag` crate).

use std::path::Path;

use mory_core::{MoryError, MoryResult};

/// Drags a staged result out to Finder or another app, with a small picture
/// of it under the pointer (`mory_tools::clipboard_image::drag_preview_png`).
#[cfg(target_os = "macos")]
pub fn begin_drag(app: &tauri::AppHandle, path: &Path) -> MoryResult<()> {
    use tauri::Manager;

    let window = app
        .get_webview_window("main")
        .ok_or_else(|| MoryError::Other("main window is unavailable".into()))?;
    let path = path.to_path_buf();
    let preview = mory_tools::clipboard_image::drag_preview_png(&path);
    // AppKit starts drags on the main thread only.
    app.run_on_main_thread(move || {
        let item = drag::DragItem::Files(vec![path]);
        let started =
            drag::start_drag(&window, item, drag::Image::Raw(preview), |_, _| {}, drag::Options::default());
        if let Err(e) = started {
            tracing::warn!("drag out failed: {e}");
        }
    })
    .map_err(|e| MoryError::Other(format!("could not start drag: {e}")))
}

#[cfg(not(target_os = "macos"))]
pub fn begin_drag(_app: &tauri::AppHandle, _path: &Path) -> MoryResult<()> {
    Err(MoryError::Other("dragging files out is unavailable on this platform".into()))
}
