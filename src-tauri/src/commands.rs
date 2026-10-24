//! IPC commands. Mirrored one-to-one by `src/lib/ipc.ts`: same names, same
//! (camelCase) argument names. Change one side, change the other.
//!
//! Rules (docs/ARCHITECTURE.md, "IPC"):
//! * no image bytes over IPC — paths only; the WebView loads previews through
//!   the asset protocol;
//! * anything heavier than a settings read runs on a blocking thread;
//! * errors are `MoryError`, serialised as `{ code, message }`.

use std::fs;
use std::path::{Path, PathBuf};

use mory_core::naming::{self, NameParts, Resolved};
use mory_core::settings::{self, OutputLocation, Settings};
use mory_core::{media, JobContext, LaunchRequest, MediaKind, MoryError, MoryResult, ToolId, ToolInfo};
use mory_tools::compress::{self, CompressParams, FormatDefaults};
use mory_tools::crop_stretch::{self, AnimationInfo, CropStretchParams};
use mory_tools::texture_ripper::{self, RipParams};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::events;
use crate::staging::Staging;
use crate::AppState;

// ---------------------------------------------------------------------------
// tools, settings, launch
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn list_tools() -> Vec<ToolInfo> {
    mory_tools::registry()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

/// Windows UI languages in preference order; WebView2's navigator may differ.
#[tauri::command]
pub fn get_system_languages() -> Vec<String> {
    crate::system_language::system_ui_languages()
}

#[tauri::command]
pub fn set_settings(state: State<'_, AppState>, settings: Settings) -> Result<(), MoryError> {
    settings::save(&state.settings_path, &settings)?;
    let old =
        std::mem::replace(&mut *state.settings.lock().unwrap_or_else(|e| e.into_inner()), settings.clone());
    // The Explorer menu follows the toggle and the tool list right away.
    if old.shell != settings.shell {
        crate::explorer::apply_explorer_menu(&settings.shell)?;
    }
    Ok(())
}

/// Where "Save" writes when no folder is configured: `Pictures\morytools`.
#[tauri::command]
pub fn default_output_folder(app: AppHandle) -> String {
    default_folder(&app).to_string_lossy().into_owned()
}

fn default_folder(app: &AppHandle) -> PathBuf {
    app.path()
        .picture_dir()
        .or_else(|_| app.path().home_dir())
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("morytools")
}

#[tauri::command]
pub fn take_initial_launch(state: State<'_, AppState>) -> Vec<LaunchRequest> {
    state.launches.take_for_frontend()
}

// ---------------------------------------------------------------------------
// files
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub kind: MediaKind,
    pub bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub pixel_art_hint: bool,
}

/// Facts about dropped/pasted/opened files. Folders and unreadable paths are
/// skipped rather than failing the whole drop.
#[tauri::command]
pub async fn probe_files(paths: Vec<String>) -> Vec<FileInfo> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .into_iter()
            .filter_map(|p| {
                let path = PathBuf::from(&p);
                let meta = fs::metadata(&path).ok().filter(|m| m.is_file())?;
                let ext = media::extension(&path);
                let kind = MediaKind::from_extension(&ext);
                let (width, height) = if kind.is_raster() {
                    mory_tools::imageio::dimensions(&path)
                        .map(|(w, h)| (Some(w), Some(h)))
                        .unwrap_or((None, None))
                } else {
                    (None, None)
                };
                let pixel_art_hint = match (width, height) {
                    (Some(w), Some(h)) => mory_tools::pixel_art::hint_for_file(&path, w, h),
                    _ => false,
                };
                Some(FileInfo {
                    name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    path: p,
                    ext,
                    kind,
                    bytes: meta.len(),
                    width,
                    height,
                    pixel_art_hint,
                })
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// jobs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobProgress {
    job_id: String,
    fraction: f32,
}

/// A result waiting in the staging folder.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedResult {
    pub path: String,
    pub bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Runs `work` on a blocking thread with a cancellable, progress-reporting
/// context. Every tool command goes through here.
async fn run_job<T: Send + 'static>(
    app: &AppHandle,
    state: &AppState,
    job_id: &str,
    work: impl FnOnce(&JobContext) -> MoryResult<T> + Send + 'static,
) -> MoryResult<T> {
    let token = state.start_job(job_id);
    let emitter = app.clone();
    let id = job_id.to_string();
    let joined = tauri::async_runtime::spawn_blocking(move || {
        let ctx = JobContext::new(token, move |fraction| {
            let _ = emitter.emit(events::JOB_PROGRESS, JobProgress { job_id: id.clone(), fraction });
        });
        work(&ctx)
    })
    .await;
    state.finish_job(job_id);
    joined.map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub fn cancel_job(state: State<'_, AppState>, job_id: String) {
    state.cancel_job(&job_id);
}

fn stem_of(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("output").to_string()
}

// ---------------------------------------------------------------------------
// saving
// ---------------------------------------------------------------------------

/// Crop & Stretch: crop and stretch (resample to any size) for images, plus
/// time trim and speed for GIF / animated WebP. The output keeps the input format.
#[tauri::command]
pub async fn crop_stretch(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: CropStretchParams,
) -> Result<StagedResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), &media::extension(&input));
    let out = output.clone();
    let outcome =
        run_job(&app, &state, &job_id, move |ctx| crop_stretch::run(&input, &out, &params, ctx)).await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: Some(outcome.width),
        height: Some(outcome.height),
    })
}

/// Compress: smaller file, same format. `noGain` when it would not shrink.
#[tauri::command]
pub async fn compress_image(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: CompressParams,
) -> Result<StagedResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), &media::extension(&input));
    let out = output.clone();
    let outcome =
        run_job(&app, &state, &job_id, move |ctx| compress::run(&input, &out, &params, ctx)).await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: Some(outcome.width),
        height: Some(outcome.height),
    })
}

/// Texture Ripper: flattened regions as one PNG (packed when several).
#[tauri::command]
pub async fn texture_rip(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: RipParams,
) -> Result<StagedResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), "png");
    let out = output.clone();
    let outcome =
        run_job(&app, &state, &job_id, move |ctx| texture_ripper::run(&input, &out, &params, ctx)).await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: Some(outcome.width),
        height: Some(outcome.height),
    })
}

/// Per-format options a strength maps to, for the advanced panel.
#[tauri::command]
pub fn compress_defaults(strength: u8) -> FormatDefaults {
    compress::defaults(strength)
}

/// Frame timing for the timeline. `None` for still images.
#[tauri::command]
pub async fn probe_animation(path: String) -> Result<Option<AnimationInfo>, MoryError> {
    tauri::async_runtime::spawn_blocking(move || crop_stretch::probe_animation(Path::new(&path)))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SaveOutcome {
    Saved {
        path: String,
    },
    /// Conflict policy is "ask" and the name is taken; the UI asks and calls
    /// again with `overwrite: true` or uses Save As.
    Exists {
        path: String,
    },
}

/// Save (Ctrl+S): staged result → output location, named by the template.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn save_result(
    app: AppHandle,
    state: State<'_, AppState>,
    staged: String,
    source: Option<String>,
    tool: ToolId,
    width: Option<u32>,
    height: Option<u32>,
    overwrite: bool,
) -> Result<SaveOutcome, MoryError> {
    let staged = PathBuf::from(staged);
    if !state.staging.contains(&staged) {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    let settings = state.settings();
    let source = source.map(PathBuf::from);
    let policy = if overwrite { naming::ConflictPolicy::Overwrite } else { settings.output.conflict };
    let target = OutputTarget { source: source.as_deref(), tool, width, height };
    match output_path(&app, &state, &settings, &staged, &target, policy)? {
        Resolved::Write(dest) => {
            fs::copy(&staged, &dest)?;
            Ok(SaveOutcome::Saved { path: dest.to_string_lossy().into_owned() })
        }
        Resolved::NeedsAnswer(dest) => Ok(SaveOutcome::Exists { path: dest.to_string_lossy().into_owned() }),
    }
}

/// What a saved file is named after.
pub(crate) struct OutputTarget<'a> {
    pub source: Option<&'a Path>,
    pub tool: ToolId,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Where Save writes a staged result: Settings → Output folder or next to
/// the original, named by the template, with the conflict policy applied.
/// Shared by Save and the headless quick actions.
pub(crate) fn output_path(
    app: &AppHandle,
    state: &AppState,
    settings: &Settings,
    staged: &Path,
    target: &OutputTarget<'_>,
    policy: naming::ConflictPolicy,
) -> MoryResult<Resolved> {
    let dir = match (settings.output.location, target.source) {
        (OutputLocation::NextToOriginal, Some(src)) if !state.staging.contains(src) => {
            src.parent().map(Path::to_path_buf).unwrap_or_else(|| default_folder(app))
        }
        _ => settings.output.folder.clone().unwrap_or_else(|| default_folder(app)),
    };
    fs::create_dir_all(&dir)?;
    let stem = target.source.map(stem_of).unwrap_or_else(|| Staging::original_stem(staged));
    let today = naming::today();
    let name = naming::render_template(
        &settings.output.name_template,
        &NameParts {
            stem: &stem,
            tool_suffix: target.tool.file_suffix(),
            width: target.width,
            height: target.height,
            date: Some(&today),
        },
    );
    let ext = media::extension(staged);
    Ok(naming::resolve_conflict(&dir, &name, &ext, policy, |p| p.exists()))
}

/// Save As (Ctrl+Shift+S): the frontend already asked for the path.
#[tauri::command]
pub fn save_result_to(state: State<'_, AppState>, staged: String, dest: String) -> Result<String, MoryError> {
    let staged = PathBuf::from(staged);
    if !state.staging.contains(&staged) {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    let dest = PathBuf::from(dest);
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::copy(&staged, &dest)?;
    Ok(dest.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// clipboard
// ---------------------------------------------------------------------------

/// Ctrl+C publishes a staged result as a durable file plus PNG and DIBV5.
#[tauri::command]
pub async fn copy_image_to_clipboard(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), MoryError> {
    let path = PathBuf::from(path);
    if !state.staging.contains(&path) || !path.is_file() {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    let owner = app
        .get_webview_window("main")
        .ok_or_else(|| MoryError::Other("main window is unavailable".into()))?
        .hwnd()
        .map_err(|e| MoryError::Other(format!("main window handle: {e}")))?
        .0 as usize;
    tauri::async_runtime::spawn_blocking(move || {
        let (png, dib_v5) = mory_tools::clipboard_image::formats_from_path(&path)?;
        let durable = crate::clipboard::durable_copy(&path)?;
        let result = crate::clipboard::write_image_and_file(owner, &durable, &png, &dib_v5);
        if result.is_err() {
            let _ = fs::remove_file(&durable);
        }
        result
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Ctrl+V prefers Explorer's CF_HDROP paths. Otherwise an image on the
/// clipboard is saved as PNG in staging. Both return paths for the same intake.
#[tauri::command]
pub async fn paste_from_clipboard(state: State<'_, AppState>) -> Result<Vec<String>, MoryError> {
    let target = state.staging.new_file("pasted", "png");
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(paths) = crate::clipboard::copied_file_paths()? {
            return Ok(paths);
        }
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| MoryError::Other(format!("clipboard: {e}")))?;
        let Ok(img) = clipboard.get_image() else {
            return Ok(Vec::new());
        };
        mory_tools::clipboard_image::save_rgba(
            &target,
            img.width as u32,
            img.height as u32,
            img.bytes.into_owned(),
        )?;
        Ok(vec![target.to_string_lossy().into_owned()])
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Begins an OLE file drag while the pointer is held on a staged result.
#[tauri::command]
pub fn begin_drag(state: State<'_, AppState>, path: String) -> Result<(), MoryError> {
    let path = PathBuf::from(path);
    if !state.staging.contains(&path) || !path.is_file() {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    crate::shell::begin_drag(&path)
}
