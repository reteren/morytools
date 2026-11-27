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

/// The file of an installed font family, or None; the Editor loads it as a
/// FontFace when the WebView does not know the family (installed after start).
#[tauri::command]
pub async fn editor_font_file(family: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || editor::fonts::font_file(&family))
        .await
        .ok()
        .flatten()
        .map(|p| p.to_string_lossy().into_owned())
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

/// Live effect layers: raw RGBA in (headers carry the size, the filter and a
/// job id the webview can cancel), raw RGBA out. No PNG, no staging file (D-062).
#[tauri::command]
pub async fn editor_filter_raw(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, MoryError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(MoryError::InvalidParams("expected raw RGBA bytes".into()));
    };
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let width: u32 = header("x-width").parse().map_err(|_| MoryError::InvalidParams("x-width".into()))?;
    let height: u32 = header("x-height").parse().map_err(|_| MoryError::InvalidParams("x-height".into()))?;
    let filter: Filter =
        serde_json::from_str(header("x-filter")).map_err(|e| MoryError::InvalidParams(e.to_string()))?;
    let job_id = header("x-job").to_string();
    let pixels = bytes.clone();
    let token = state.start_job(&job_id);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let ctx = mory_core::JobContext::new(token, |_| {});
        editor::filters::apply_rgba(width, height, pixels, &filter, &ctx)
    })
    .await;
    state.finish_job(&job_id);
    Ok(tauri::ipc::Response::new(result.map_err(|e| MoryError::Other(e.to_string()))??))
}

/// A layer style (D-093): the body is the style's JSON (after its length, u32 LE), then raw
/// RGBA of the backdrop and of the layer's pixels over one region (headers carry its size,
/// origin, the layer's frame and a job id); raw RGBA of the region with the styled layer
/// composited out.
#[tauri::command]
pub async fn editor_style_raw(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, MoryError> {
    use mory_tools::editor::style;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(MoryError::InvalidParams("expected raw RGBA bytes".into()));
    };
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let number = |name: &str| header(name).parse::<i64>().map_err(|_| MoryError::InvalidParams(name.into()));
    let width = u32::try_from(number("x-width")?).map_err(|_| MoryError::InvalidParams("x-width".into()))?;
    let height =
        u32::try_from(number("x-height")?).map_err(|_| MoryError::InvalidParams("x-height".into()))?;
    let origin = (number("x-x")? as i32, number("x-y")? as i32);
    let bounds: Vec<i32> = header("x-bounds").split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let [bx0, by0, bx1, by1] = bounds[..] else {
        return Err(MoryError::InvalidParams("x-bounds".into()));
    };
    let bad = || MoryError::InvalidParams("style region does not match its pixels".into());
    let len =
        bytes.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(bad)?;
    let json = bytes.get(4..4 + len).ok_or_else(bad)?;
    let spec: style::StyleSpec =
        serde_json::from_slice(json).map_err(|e| MoryError::InvalidParams(e.to_string()))?;
    let n = width as usize * height as usize * 4;
    if n == 0 || u64::from(width) * u64::from(height) > 100_000_000 || bytes.len() != 4 + len + n * 2 {
        return Err(bad());
    }
    let job_id = header("x-job").to_string();
    let pixels = bytes[4 + len..].to_vec();
    let _token = state.start_job(&job_id);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let patterns = style::presets::for_style(&spec.pattern_ids());
        style::render(&style::RenderInput {
            origin,
            width,
            height,
            backdrop: &pixels[..n],
            layer: &pixels[n..],
            bounds: (bx0, by0, bx1, by1),
            style: &spec,
            patterns: &patterns,
        })
    })
    .await;
    state.finish_job(&job_id);
    Ok(tauri::ipc::Response::new(result.map_err(|e| MoryError::Other(e.to_string()))?))
}

#[derive(Serialize)]
pub struct PatternEntry {
    id: &'static str,
    name: &'static str,
}

/// The built-in patterns of the Layer Style dialog.
#[tauri::command]
pub fn editor_patterns() -> Vec<PatternEntry> {
    mory_tools::editor::style::presets::BUILTIN.iter().map(|(id, name)| PatternEntry { id, name }).collect()
}

/// A pattern's pixels for its swatch: width, height (u32 LE) and RGBA bytes.
#[tauri::command]
pub async fn editor_pattern_raw(id: String) -> Result<tauri::ipc::Response, MoryError> {
    let bytes = tauri::async_runtime::spawn_blocking(move || mory_tools::editor::style::presets::raw(&id))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
        .ok_or_else(|| MoryError::InvalidParams("unknown pattern".into()))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The `.grd` preset folder: the one in settings, else Documents\morytools\Gradients.
fn gradient_folder(app: &AppHandle, state: &AppState, folder: Option<String>) -> Result<PathBuf, MoryError> {
    use tauri::Manager;
    if let Some(f) = folder.filter(|f| !f.trim().is_empty()) {
        return Ok(PathBuf::from(f));
    }
    if let Some(f) = state.settings().editor.gradient_folder {
        return Ok(f);
    }
    let docs = app.path().document_dir().map_err(|e| MoryError::Other(e.to_string()))?;
    Ok(docs.join("morytools").join("Gradients"))
}

/// Every gradient of every `.grd` in the preset folder (created if missing).
#[tauri::command]
pub async fn editor_gradient_presets(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
) -> Result<editor::grd::PresetFolder, MoryError> {
    let dir = gradient_folder(&app, &state, folder)?;
    tauri::async_runtime::spawn_blocking(move || editor::grd::list_folder(&dir))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_save_gradient(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
    name: String,
    gradient: editor::grd::Gradient,
) -> Result<String, MoryError> {
    let dir = gradient_folder(&app, &state, folder)?;
    tauri::async_runtime::spawn_blocking(move || {
        editor::grd::save_preset(&dir, &name, &gradient).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_import_gradients(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
    files: Vec<String>,
) -> Result<usize, MoryError> {
    let dir = gradient_folder(&app, &state, folder)?;
    tauri::async_runtime::spawn_blocking(move || {
        editor::grd::import(&dir, &files.into_iter().map(PathBuf::from).collect::<Vec<_>>())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_delete_gradient(file: String, index: usize) -> Result<(), MoryError> {
    tauri::async_runtime::spawn_blocking(move || editor::grd::delete_preset(Path::new(&file), index))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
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
    let untagged = editor::psd_color::Untagged::parse(&state.settings().editor.psd_untagged);
    run_job(&app, &state, &job_id, move |ctx| {
        let (manifest, layers, notes) = editor::psd::open_psd_in(Path::new(&path), &output, untagged, ctx)?;
        Ok(OpenedPsd {
            manifest,
            layers: layers.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            notes,
        })
    })
    .await
}

/// Writes the document as a layered PSD, or PSB by the file's extension (plus
/// the merged image Photoshop shows in previews). `masks` follow the layers
/// (the same tree order), None for a layer without one.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn editor_save_psd(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
    manifest: ProjectManifest,
    layers: Vec<String>,
    masks: Vec<Option<String>>,
    merged: Option<String>,
) -> Result<editor::psd::PsdSaved, MoryError> {
    let layers: Vec<PathBuf> = layers.into_iter().map(PathBuf::from).collect();
    let masks: Vec<Option<PathBuf>> = masks.into_iter().map(|m| m.map(PathBuf::from)).collect();
    let merged = merged.map(PathBuf::from);
    run_job(&app, &state, &job_id, move |ctx| {
        editor::psd::save_psd_with_merged(
            Path::new(&path),
            &manifest,
            &layers,
            &masks,
            merged.as_deref(),
            ctx,
        )
    })
    .await
}
