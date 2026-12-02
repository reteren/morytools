use std::path::Path;

use mory_core::{MoryError, MoryResult};

pub fn begin_drag(_app: &tauri::AppHandle, _path: &Path) -> MoryResult<()> {
    Err(MoryError::Other("dragging files out is unavailable on this platform".into()))
}
