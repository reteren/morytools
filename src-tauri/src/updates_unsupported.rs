use mory_core::MoryError;
use tauri::{AppHandle, State};

use crate::{AppState, UpdateInfo};

#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<UpdateInfo>, MoryError> {
    let _ = (app, state);
    Err(MoryError::UpdateNotInstalled)
}

#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), MoryError> {
    let _ = (app, state, job_id);
    Err(MoryError::UpdateNotInstalled)
}

#[tauri::command]
pub fn update_apply(app: AppHandle, state: State<'_, AppState>) -> Result<(), MoryError> {
    let _ = (app, state);
    Err(MoryError::UpdateNotInstalled)
}
