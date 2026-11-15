//! Font Maker IPC (docs/tools/font-maker.md). The project travels as data
//! (strokes and cells, no pixels); fonts are built into staging and leave it
//! only through Save / Save as or "Install in Windows".

use std::fs;
use std::path::PathBuf;

use mory_core::MoryError;
use mory_tools::font_maker::{
    self, install,
    render::{self, TextPng},
    Format, Project,
};
use tauri::{AppHandle, State};

use crate::{commands::StagedResult, config_dir, AppState};

fn blocking_err(e: impl std::fmt::Display) -> MoryError {
    MoryError::Other(e.to_string())
}

/// Where the open project is kept between runs. A build with another
/// identifier (the test copy) keeps its own, so testing never overwrites the
/// drawing of the installed app.
fn autosave_path(app: &AppHandle) -> PathBuf {
    let id = &app.config().identifier;
    let name = if id == "com.reteren.morytools" {
        "autosave.moryfont".to_string()
    } else {
        format!("autosave-{id}.moryfont")
    };
    config_dir().join("font-maker").join(name)
}

/// Builds the font into staging. Used for the live preview line and for Save.
#[tauri::command]
pub async fn font_build(
    state: State<'_, AppState>,
    project: Project,
    format: Format,
) -> Result<StagedResult, MoryError> {
    let stem = font_maker::postscript_name(&project);
    let output = state.staging.new_file(&stem, format.extension());
    tauri::async_runtime::spawn_blocking(move || {
        font_maker::build(&project, format, &output)?;
        let bytes = fs::metadata(&output)?.len();
        Ok(StagedResult { path: output.to_string_lossy().into_owned(), bytes, width: None, height: None })
    })
    .await
    .map_err(blocking_err)?
}

/// Installs the font for the current user; returns its family name.
#[tauri::command]
pub async fn font_install(project: Project) -> Result<String, MoryError> {
    tauri::async_runtime::spawn_blocking(move || install::install(&project)).await.map_err(blocking_err)?
}

/// Saves the project: to `path`, or to the autosave file when None.
#[tauri::command]
pub async fn font_project_save(
    app: AppHandle,
    path: Option<String>,
    project: Project,
) -> Result<(), MoryError> {
    let path = path.map(PathBuf::from).unwrap_or_else(|| autosave_path(&app));
    tauri::async_runtime::spawn_blocking(move || font_maker::save_project(&path, &project))
        .await
        .map_err(blocking_err)?
}

/// Opens a project: `path`, or the autosave (None when there is none yet).
#[tauri::command]
pub async fn font_project_load(app: AppHandle, path: Option<String>) -> Result<Option<Project>, MoryError> {
    let explicit = path.is_some();
    let path = path.map(PathBuf::from).unwrap_or_else(|| autosave_path(&app));
    tauri::async_runtime::spawn_blocking(move || {
        if !explicit && !path.exists() {
            return Ok(None);
        }
        font_maker::load_project(&path).map(Some)
    })
    .await
    .map_err(blocking_err)?
}

/// A TTF / OTF / WOFF file as a new project: the glyphs of `chars` it has.
#[tauri::command]
pub async fn font_import(path: String, chars: Vec<String>) -> Result<Project, MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        font_maker::import::import_font(&PathBuf::from(path), &chars)
    })
    .await
    .map_err(blocking_err)?
}

/// The live line drawn with the project's glyphs into a staged PNG.
#[tauri::command]
pub async fn font_render_png(
    state: State<'_, AppState>,
    project: Project,
    text: String,
    params: TextPng,
) -> Result<StagedResult, MoryError> {
    let output = state.staging.new_file(&font_maker::postscript_name(&project), "png");
    tauri::async_runtime::spawn_blocking(move || {
        let (w, h) = render::render_text(&project, &text, &params, &output)?;
        let bytes = fs::metadata(&output)?.len();
        Ok(StagedResult {
            path: output.to_string_lossy().into_owned(),
            bytes,
            width: Some(w),
            height: Some(h),
        })
    })
    .await
    .map_err(blocking_err)?
}
