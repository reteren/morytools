//! Editor IPC. Raw PNG upload is the explicit exception for the webview-owned canvas.

use std::path::{Path, PathBuf};

use mory_core::MoryError;
use mory_tools::editor::{
    self,
    filters::Filter,
    project::{self, ProjectManifest},
};
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::{
    commands::{run_job, StagedResult},
    staging::Staging,
    AppState,
};

#[tauri::command]
pub async fn editor_fonts() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(editor::fonts::installed_families).await.unwrap_or_default()
}

#[tauri::command]
pub async fn editor_put_png(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<String, MoryError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(MoryError::InvalidParams("expected raw PNG bytes".into()));
    };
    let stem = request.headers().get("x-name").and_then(|v| v.to_str().ok()).unwrap_or("layer");
    let output = state.staging.new_file(stem, "png");
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || {
        editor::put_png(&bytes, &output)?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_filter(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    selection: Option<String>,
    filter: Filter,
) -> Result<String, MoryError> {
    let output = state.staging.new_file(&Staging::original_stem(Path::new(&input)), "png");
    run_job(&app, &state, &job_id, move |ctx| {
        editor::filters::apply(
            Path::new(&input),
            selection.as_deref().map(Path::new),
            &output,
            &filter,
            ctx,
        )?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
}

#[tauri::command]
pub async fn editor_save_project(
    path: String,
    manifest: ProjectManifest,
    layers: Vec<String>,
    masks: Option<Vec<Option<String>>>,
) -> Result<(), MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        let layer_paths = layers.into_iter().map(PathBuf::from).collect::<Vec<_>>();
        let mask_paths =
            masks.unwrap_or_default().into_iter().map(|p| p.map(PathBuf::from)).collect::<Vec<_>>();
        project::save_with_masks(Path::new(&path), &manifest, &layer_paths, &mask_paths)
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedProject {
    manifest: ProjectManifest,
    layers: Vec<String>,
}

#[tauri::command]
pub async fn editor_open_project(
    state: State<'_, AppState>,
    path: String,
) -> Result<OpenedProject, MoryError> {
    let output = state.staging.new_file("editor-project", "");
    tauri::async_runtime::spawn_blocking(move || {
        let (manifest, layers) = project::open(Path::new(&path), &output)?;
        Ok(OpenedProject {
            manifest,
            layers: layers.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_export(
    state: State<'_, AppState>,
    input: String,
    format: String,
    quality: Option<u8>,
    background: Option<String>,
) -> Result<StagedResult, MoryError> {
    if !matches!(format.as_str(), "png" | "jpg" | "webp" | "bmp" | "tiff") {
        return Err(MoryError::Unsupported(format));
    }
    let output = state.staging.new_file(&Staging::original_stem(Path::new(&input)), &format);
    tauri::async_runtime::spawn_blocking(move || {
        let (width, height) =
            editor::export(Path::new(&input), &output, &format, quality, background.as_deref())?;
        Ok(StagedResult {
            bytes: std::fs::metadata(&output)?.len(),
            path: output.to_string_lossy().into_owned(),
            width: Some(width),
            height: Some(height),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_decode(state: State<'_, AppState>, path: String) -> Result<StagedResult, MoryError> {
    let output = state.staging.new_file(&Staging::original_stem(Path::new(&path)), "png");
    tauri::async_runtime::spawn_blocking(move || {
        let (width, height) = editor::decode(Path::new(&path), &output)?;
        Ok(StagedResult {
            bytes: std::fs::metadata(&output)?.len(),
            path: output.to_string_lossy().into_owned(),
            width: Some(width),
            height: Some(height),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedPsd {
    manifest: ProjectManifest,
    layers: Vec<String>,
    notes: editor::psd::PsdNotes,
}

/// A PSD as editor layers (PNG per layer in a staging folder), bottom first.
#[tauri::command]
pub async fn editor_open_psd(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
) -> Result<OpenedPsd, MoryError> {
    let output = state.staging.new_file("editor-psd", "");
    run_job(&app, &state, &job_id, move |ctx| {
        let (manifest, layers, notes) = editor::psd::open_psd(Path::new(&path), &output, ctx)?;
        Ok(OpenedPsd {
            manifest,
            layers: layers.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            notes,
        })
    })
    .await
}

/// Writes the document as a layered PSD (plus the merged image Photoshop shows in previews).
#[tauri::command]
pub async fn editor_save_psd(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
    manifest: ProjectManifest,
    layers: Vec<String>,
    merged: Option<String>,
) -> Result<(), MoryError> {
    let layers: Vec<PathBuf> = layers.into_iter().map(PathBuf::from).collect();
    let merged = merged.map(PathBuf::from);
    run_job(&app, &state, &job_id, move |ctx| {
        editor::psd::save_psd_with_merged(Path::new(&path), &manifest, &layers, merged.as_deref(), ctx)
    })
    .await
}
