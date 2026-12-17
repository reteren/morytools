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
use mory_sidecar::install::{self, Manifest};
use mory_sidecar::packs::{Packs, BIREFNET, REALESRGAN, SAM2};
use mory_tools::ascii_art;
use mory_tools::av::{self, MediaInfo};
use mory_tools::color_picker::{self, PaletteColor, PaletteParams};
use mory_tools::compress::{self, CompressParams, FormatDefaults};
use mory_tools::converter::{self, ConvertParams, Target};
use mory_tools::crop_stretch::{self, AnimationInfo, CropStretchParams};
use mory_tools::ico_generator::{self, EntryInfo, IcoParams};
use mory_tools::metadata::{self, MetadataReport, StripParams};
use mory_tools::pdf_editor::{self, Comparison, PageInfo, PdfInfo, PdfOp, PdfTools};
use mory_tools::remove_bg::{self, MaskOutcome, RemoveBgParams};
use mory_tools::repix::{self, Edit, RepixOutcome, RepixParams};
use mory_tools::sprite_sheet::{self, Atlas, JsonFormat, PackParams, Rect, SliceParams};
use mory_tools::text_styler::{self, MixMode, Preset, Styled, TextImageParams, TextParams};
use mory_tools::texture_ripper::{self, RipParams};
use mory_tools::upscale::{self, UpscaleModel, UpscaleParams};
use serde::{Deserialize, Serialize};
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
pub fn set_settings(app: AppHandle, state: State<'_, AppState>, settings: Settings) -> Result<(), MoryError> {
    settings::save(&state.settings_path, &settings)?;
    let new_scale = settings.appearance.ui_scale;
    let old_scale = state.settings.lock().unwrap_or_else(|e| e.into_inner()).appearance.ui_scale;
    #[cfg(windows)]
    {
        let old = std::mem::replace(
            &mut *state.settings.lock().unwrap_or_else(|e| e.into_inner()),
            settings.clone(),
        );
        // The Explorer menu follows the toggle, the tool list and the language right away.
        if old.shell != settings.shell || old.general.language != settings.general.language {
            crate::explorer::apply_explorer_menu(&settings.shell, &settings.general.language)?;
        }
    }
    #[cfg(not(windows))]
    {
        *state.settings.lock().unwrap_or_else(|e| e.into_inner()) = settings;
    }
    // Settings → Interface size (D-125) applies right away.
    if new_scale != old_scale {
        if let Some(w) = app.get_webview_window("main") {
            crate::ui_scale::refit(&w);
        }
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
pub(crate) struct JobProgress {
    pub job_id: String,
    pub fraction: f32,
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
pub(crate) async fn run_job<T: Send + 'static>(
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

/// The Windows 11 short-menu package (Phase 12, stage B).
#[tauri::command]
pub async fn win11_menu_status() -> crate::win11_menu::Win11MenuStatus {
    tauri::async_runtime::spawn_blocking(crate::win11_menu::status).await.unwrap_or(
        crate::win11_menu::Win11MenuStatus { supported: false, available: false, installed: false },
    )
}

/// Registers or removes it: starts `morytools.exe --register-win11-menu`
/// (or `--unregister-…`), which asks for administrator rights, and waits.
#[cfg(windows)]
#[tauri::command]
pub async fn set_win11_menu(
    state: State<'_, AppState>,
    on: bool,
) -> Result<crate::win11_menu::Win11MenuStatus, MoryError> {
    let exe = std::env::current_exe()?;
    let flag = if on { "--register-win11-menu" } else { "--unregister-win11-menu" };
    let code = tauri::async_runtime::spawn_blocking(move || {
        std::process::Command::new(exe).arg(flag).status().map(|s| s.code().unwrap_or(1))
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))??;
    match code {
        0 => {
            // The classic entry hides while the package shows it (and comes
            // back without it), so "Show more options" lists morytools once.
            let settings = state.settings();
            tauri::async_runtime::spawn_blocking(move || {
                crate::explorer::apply_explorer_menu(&settings.shell, &settings.general.language)
            })
            .await
            .map_err(|e| MoryError::Other(e.to_string()))??;
            Ok(tauri::async_runtime::spawn_blocking(crate::win11_menu::status)
                .await
                .map_err(|e| MoryError::Other(e.to_string()))?)
        }
        1223 => Err(MoryError::Cancelled),
        code => Err(MoryError::Other(format!("Windows 11 menu: exit code {code}"))),
    }
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn set_win11_menu(
    state: State<'_, AppState>,
    on: bool,
) -> Result<crate::win11_menu::Win11MenuStatus, MoryError> {
    let _ = (state, on);
    Err(MoryError::Other("the Windows 11 Explorer menu is unavailable on this platform".into()))
}

/// A file of a batch, for `batch_plan`: the Converter also names its target.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFile {
    pub path: String,
    pub target: Option<String>,
}

/// How the window's batch queue runs (Phase 12): each file's lane and how
/// many files every lane runs at a time on this machine.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchPlan {
    pub lanes: Vec<mory_core::batch::Lane>,
    pub capacity: std::collections::BTreeMap<mory_core::batch::Lane, usize>,
}

#[tauri::command]
pub fn batch_plan(tool: ToolId, files: Vec<BatchFile>) -> BatchPlan {
    let lanes = files
        .iter()
        .map(|f| mory_tools::batch::lane(tool, Path::new(&f.path), f.target.as_deref()))
        .collect();
    BatchPlan { lanes, capacity: mory_core::batch::capacities() }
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
/// time trim and speed for GIF / animated WebP, crop and stretch for video.
/// The output keeps the input format.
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
        run_job(&app, &state, &job_id, move |ctx| crop_stretch_file(&input, &out, &params, ctx)).await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: Some(outcome.width),
        height: Some(outcome.height),
    })
}

/// Crop & Stretch: the stretches of a video that can repeat without a jump.
#[tauri::command]
pub async fn find_video_loops(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
) -> Result<Vec<av::loops::LoopCandidate>, MoryError> {
    let input = PathBuf::from(input);
    let scratch = state.staging.new_file("loop-scan", "gray");
    run_job(&app, &state, &job_id, move |ctx| {
        let packs = packs();
        let (ffmpeg, ffprobe) = (packs.ffmpeg()?, packs.ffprobe()?);
        av::loops::find(&ffmpeg, &ffprobe, &input, &scratch, ctx)
    })
    .await
}

/// Crop & Stretch one file: images in process, video through the FFmpeg pack.
pub(crate) fn crop_stretch_file(
    input: &Path,
    output: &Path,
    params: &CropStretchParams,
    ctx: &JobContext,
) -> MoryResult<crop_stretch::CropStretchOutcome> {
    if mory_tools::needs_ffmpeg(&media::extension(input)) {
        let packs = packs();
        let (ffmpeg, ffprobe) = (packs.ffmpeg()?, packs.ffprobe()?);
        av::crop_stretch::run(&ffmpeg, &ffprobe, input, output, params, false, ctx)
    } else {
        crop_stretch::run(input, output, params, ctx)
    }
}

/// Compress one file: images in process, video and audio through the
/// FFmpeg pack. `noGain` when it would not shrink.
pub(crate) fn compress_file(
    input: &Path,
    output: &Path,
    params: &CompressParams,
    ctx: &JobContext,
) -> MoryResult<compress::CompressOutcome> {
    match MediaKind::from_extension(&media::extension(input)) {
        MediaKind::Video | MediaKind::Audio => {
            let packs = packs();
            let (ffmpeg, ffprobe) = (packs.ffmpeg()?, packs.ffprobe()?);
            av::compress::run(&ffmpeg, &ffprobe, input, output, params.strength, &params.av, ctx)
        }
        _ => compress::run(input, output, params, ctx),
    }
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
        run_job(&app, &state, &job_id, move |ctx| compress_file(&input, &out, &params, ctx)).await?;
    let size = |n: u32| (n > 0).then_some(n);
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: size(outcome.width),
        height: size(outcome.height),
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

// ---------------------------------------------------------------------------
// ICO generator
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IcoPreview {
    pub size: u32,
    /// The drawn size as a staged PNG, shown at its real size.
    pub path: String,
}

/// Save the generated icon and every size preview beside it. All destinations
/// are resolved before copying so an "ask" conflict cannot leave half a set.
#[tauri::command]
pub fn save_ico_bundle(
    app: AppHandle,
    state: State<'_, AppState>,
    staged: String,
    source: String,
    previews: Vec<IcoPreview>,
    dest: Option<String>,
    overwrite: bool,
) -> Result<SaveOutcome, MoryError> {
    let staged = PathBuf::from(staged);
    if !state.staging.contains(&staged) || !staged.is_file() || previews.is_empty() {
        return Err(MoryError::InvalidParams("not a generated icon".into()));
    }
    let mut sizes = std::collections::HashSet::new();
    let mut images = Vec::with_capacity(previews.len());
    for preview in previews {
        let path = PathBuf::from(preview.path);
        if !state.staging.contains(&path)
            || !path.is_file()
            || media::extension(&path) != "png"
            || !sizes.insert(preview.size)
        {
            return Err(MoryError::InvalidParams("invalid icon size preview".into()));
        }
        images.push((preview.size, path));
    }

    let settings = state.settings();
    let policy = if overwrite { naming::ConflictPolicy::Overwrite } else { settings.output.conflict };
    let primary = if let Some(dest) = dest {
        PathBuf::from(dest)
    } else {
        let source = PathBuf::from(source);
        let side = images.iter().map(|(size, _)| *size).max();
        let target =
            OutputTarget { source: Some(&source), tool: ToolId::IcoGenerator, width: side, height: side };
        match output_path(&app, &state, &settings, &staged, &target, policy)? {
            Resolved::Write(path) => path,
            Resolved::NeedsAnswer(path) => {
                return Ok(SaveOutcome::Exists { path: path.to_string_lossy().into_owned() });
            }
        }
    };
    let dir = primary.parent().ok_or_else(|| MoryError::InvalidParams("icon has no output folder".into()))?;
    let stem = primary
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| MoryError::InvalidParams("icon has no file name".into()))?;
    let mut copies = Vec::with_capacity(images.len() + 1);
    copies.push((staged, primary.clone()));
    for (size, path) in images {
        let name = format!("{stem}_{size}x{size}");
        match naming::resolve_conflict(dir, &name, "png", policy, |candidate| candidate.exists()) {
            Resolved::Write(dest) => copies.push((path, dest)),
            Resolved::NeedsAnswer(path) => {
                return Ok(SaveOutcome::Exists { path: path.to_string_lossy().into_owned() });
            }
        }
    }
    fs::create_dir_all(dir)?;
    for (source, dest) in copies {
        fs::copy(source, dest)?;
    }
    Ok(SaveOutcome::Saved { path: primary.to_string_lossy().into_owned() })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IcoResult {
    #[serde(flatten)]
    pub staged: StagedResult,
    pub previews: Vec<IcoPreview>,
}

/// ICO Generator: an ICO, a CUR or the favicon set (zip), plus every size
/// as a PNG for the preview.
#[tauri::command]
pub async fn ico_generate(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: IcoParams,
) -> Result<IcoResult, MoryError> {
    let input = PathBuf::from(input);
    let stem = stem_of(&input);
    let output = state.staging.new_file(&stem, params.output.extension());
    let out = output.clone();
    let rendered = run_job(&app, &state, &job_id, move |ctx| {
        let rendered = ico_generator::render(&input, &params, ctx)?;
        ctx.check()?;
        let outcome = ico_generator::write(&rendered, &out, &params)?;
        Ok((rendered, outcome))
    })
    .await;
    let (rendered, outcome) = rendered?;
    let previews = rendered
        .iter()
        .map(|r| {
            let path = state.staging.new_file(&format!("{stem}_{}", r.size), "png");
            r.image.save(&path).map_err(mory_tools::imageio::img_err)?;
            Ok(IcoPreview { size: r.size, path: path.to_string_lossy().into_owned() })
        })
        .collect::<MoryResult<Vec<_>>>()?;
    let side = Some(outcome.size);
    Ok(IcoResult {
        staged: StagedResult {
            path: output.to_string_lossy().into_owned(),
            bytes: outcome.bytes,
            width: side,
            height: side,
        },
        previews,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IcoEntryResult {
    #[serde(flatten)]
    pub info: EntryInfo,
    /// The entry as a staged PNG: shown, saved and copied like any result.
    pub path: String,
    pub bytes: u64,
}

/// The other way round: every image inside an `.ico` / `.cur` as a PNG.
#[tauri::command]
pub async fn ico_entries(state: State<'_, AppState>, path: String) -> Result<Vec<IcoEntryResult>, MoryError> {
    let input = PathBuf::from(path);
    let stem = stem_of(&input);
    let entries = tauri::async_runtime::spawn_blocking(move || ico_generator::entries(&input))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))??;
    entries
        .into_iter()
        .map(|e| {
            let out = state.staging.new_file(&format!("{stem}_{}", e.info.width), "png");
            e.image.save(&out).map_err(mory_tools::imageio::img_err)?;
            Ok(IcoEntryResult {
                info: e.info,
                bytes: fs::metadata(&out)?.len(),
                path: out.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// converter
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct FormatGroup {
    pub format: &'static str,
    /// `image`, `video`, `audio` or `frames`.
    pub group: &'static str,
}

/// Every text style, in display order.
#[tauri::command]
pub fn text_styles() -> Vec<Preset> {
    text_styler::PRESETS.to_vec()
}

/// `text` in every style at once: the tool shows them all live.
#[tauri::command]
pub fn style_text(text: String, params: TextParams) -> Result<Vec<Styled>, MoryError> {
    text_styler::style_all(&text, &params)
}

/// `text` with several styles mixed (by words, letters or one over another).
#[tauri::command]
pub fn style_mix(
    text: String,
    styles: Vec<String>,
    mode: MixMode,
    params: TextParams,
) -> Result<String, MoryError> {
    text_styler::mix(&text, &styles, mode, &params)
}

/// Styled text drawn into a staged PNG (transparent or on a colour).
#[tauri::command]
pub async fn text_render(
    state: State<'_, AppState>,
    text: String,
    params: TextImageParams,
) -> Result<StagedResult, MoryError> {
    let output = state.staging.new_file("styled-text", "png");
    tauri::async_runtime::spawn_blocking(move || {
        let (w, h) = text_styler::render(&text, &params, &output)?;
        let bytes = fs::metadata(&output)?.len();
        Ok(StagedResult {
            path: output.to_string_lossy().into_owned(),
            bytes,
            width: Some(w),
            height: Some(h),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Installed font families for the ASCII tab, the monospaced ones first.
#[tauri::command]
pub async fn ascii_fonts() -> Result<Vec<ascii_art::AsciiFont>, MoryError> {
    tauri::async_runtime::spawn_blocking(ascii_art::fonts).await.map_err(|e| MoryError::Other(e.to_string()))
}

/// A picture as characters: a staged `png`, `txt` or `html`, and the text.
#[tauri::command]
pub async fn ascii_make(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: ascii_art::AsciiParams,
    ext: String,
) -> Result<AsciiResult, MoryError> {
    if !["png", "txt", "html"].contains(&ext.as_str()) {
        return Err(MoryError::Unsupported(ext));
    }
    let output = state.staging.new_file("ascii", &ext);
    run_job(&app, &state, &job_id, move |ctx| {
        let art = ascii_art::run(Path::new(&input), &output, &params, ctx)?;
        Ok(AsciiResult { art, path: output.to_string_lossy().into_owned() })
    })
    .await
}

#[derive(Debug, Serialize)]
pub struct AsciiResult {
    #[serde(flatten)]
    pub art: ascii_art::AsciiArt,
    pub path: String,
}

/// Every format the converter writes, in the order the UI offers them.
#[tauri::command]
pub fn convert_formats() -> Vec<FormatGroup> {
    converter::formats().into_iter().map(|(format, group)| FormatGroup { format, group }).collect()
}

/// Formats a file with this extension converts into, each with the pack it
/// needs (empty: not supported yet).
#[tauri::command]
pub fn convert_targets(ext: String) -> Vec<Target> {
    converter::targets(&ext)
}

/// The programs of the installed packs the converter can use.
pub(crate) fn converter_tools() -> converter::Tools {
    let packs = packs();
    converter::Tools {
        media: packs
            .ffmpeg()
            .ok()
            .zip(packs.ffprobe().ok())
            .map(|(ffmpeg, ffprobe)| converter::Media { ffmpeg, ffprobe }),
        soffice: packs.soffice().ok(),
        mutool: packs.mutool().ok(),
        ebook_convert: packs.ebook_convert().ok(),
        inkscape: packs.inkscape().ok(),
        ghostscript: packs.ghostscript().ok(),
        uniconvertor: packs.uniconvertor().ok(),
        pandoc: packs.pandoc().ok(),
    }
}

/// Scratch folder for frames, one per job.
pub(crate) fn converter_work(job: &str) -> PathBuf {
    std::env::temp_dir().join("morytools").join(format!("convert-{}-{job}", std::process::id()))
}

/// Converter: `input` as `target` (an extension from `convert_targets`).
#[tauri::command]
pub async fn convert_file(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    target: String,
    params: ConvertParams,
) -> Result<StagedResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), &target);
    let out = output.clone();
    let work = converter_work(&job_id);
    let outcome = run_job(&app, &state, &job_id, move |ctx| {
        converter::run(&input, &out, &params, &converter_tools(), &work, ctx)
    })
    .await?;
    let size = |n: u32| (n > 0).then_some(n);
    // Many pages as pictures come back as a zip next to `output`.
    Ok(StagedResult {
        path: outcome.path.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: size(outcome.width),
        height: size(outcome.height),
    })
}

// ---------------------------------------------------------------------------
// PDF Editor
// ---------------------------------------------------------------------------

/// The programs and OCR languages of the installed packs.
fn pdf_tools() -> PdfTools {
    let packs = packs();
    PdfTools {
        mutool: packs.mutool().ok(),
        ghostscript: packs.ghostscript().ok(),
        languages: packs.ocr_languages(),
    }
}

fn pdf_work(job: &str) -> PathBuf {
    std::env::temp_dir().join("morytools").join(format!("pdf-{}-{job}", std::process::id()))
}

/// Page sizes of a PDF, or `needsPassword` when it is locked.
#[tauri::command]
pub async fn pdf_info(path: String, password: Option<String>) -> Result<PdfInfo, MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        let mutool =
            pdf_tools().mutool.ok_or_else(|| MoryError::PackMissing(mory_sidecar::packs::MUPDF.into()))?;
        static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let work = pdf_work(&format!("info-{}", CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let info = pdf_editor::info(&mutool, Path::new(&path), password.as_deref(), &work);
        let _ = fs::remove_dir_all(&work);
        info
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Pages as pictures for the thumbnails (all of them) or the page view
/// (`page`, 0-based). Cached per file, size, change time and dpi: the
/// editor's versions never change once written.
#[tauri::command]
pub async fn pdf_render(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
    dpi: u32,
    page: Option<u32>,
) -> Result<Vec<String>, MoryError> {
    run_job(&app, &state, &job_id, move |ctx| {
        use std::hash::{Hash, Hasher};
        let mutool =
            pdf_tools().mutool.ok_or_else(|| MoryError::PackMissing(mory_sidecar::packs::MUPDF.into()))?;
        let meta = fs::metadata(&path)?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&path, meta.len(), meta.modified().ok(), dpi, page).hash(&mut h);
        let dir = std::env::temp_dir()
            .join("morytools")
            .join(format!("pdf-render-{}", std::process::id()))
            .join(format!("{:016x}", h.finish()));
        let done = dir.join("done");
        if !done.is_file() {
            let _ = fs::remove_dir_all(&dir);
            pdf_editor::render(&mutool, Path::new(&path), &dir, dpi, page, ctx)?;
            fs::write(&done, b"")?;
        }
        let mut files: Vec<(u32, PathBuf)> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter_map(|p| Some((p.file_stem()?.to_str()?.strip_prefix("p-")?.parse().ok()?, p)))
            .collect();
        files.sort_by_key(|(n, _)| *n);
        Ok(files.into_iter().map(|(_, p)| p.to_string_lossy().into_owned()).collect())
    })
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfStaged {
    pub path: String,
    pub bytes: u64,
    pub pages: Vec<PageInfo>,
    pub parts: u32,
}

/// Every PDF Editor action: a new staged file (a PDF, or Split's zip).
#[tauri::command]
pub async fn pdf_edit(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    op: PdfOp,
) -> Result<PdfStaged, MoryError> {
    let stem = op.input().map(|p| Staging::original_stem(Path::new(p))).unwrap_or_else(|| "document".into());
    let output = state.staging.new_file(&stem, op.output_extension());
    let work = pdf_work(&job_id);
    let w = work.clone();
    let result =
        run_job(&app, &state, &job_id, move |ctx| pdf_editor::run(&op, &output, &pdf_tools(), &w, ctx)).await;
    let _ = fs::remove_dir_all(&work);
    let outcome = result?;
    Ok(PdfStaged {
        path: outcome.path.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        pages: outcome.pages,
        parts: outcome.parts,
    })
}

/// Compare PDF: lines only in `a` (removed) and only in `b` (added).
#[tauri::command]
pub async fn pdf_compare(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    a: String,
    b: String,
) -> Result<Comparison, MoryError> {
    let work = pdf_work(&job_id);
    let w = work.clone();
    let result = run_job(&app, &state, &job_id, move |ctx| {
        let mutool =
            pdf_tools().mutool.ok_or_else(|| MoryError::PackMissing(mory_sidecar::packs::MUPDF.into()))?;
        pdf_editor::compare(&mutool, Path::new(&a), Path::new(&b), &w, ctx)
    })
    .await;
    let _ = fs::remove_dir_all(&work);
    result
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLanguage {
    pub code: &'static str,
    pub installed: bool,
}

/// Every OCR language morytools offers, in display order.
#[tauri::command]
pub fn pdf_languages() -> Vec<OcrLanguage> {
    let installed = packs().ocr_languages();
    mory_sidecar::packs::OCR_LANGUAGES
        .iter()
        .map(|code| OcrLanguage { code, installed: installed.iter().any(|(c, _)| c == code) })
        .collect()
}

// ---------------------------------------------------------------------------
// sprite sheet
// ---------------------------------------------------------------------------

/// The frames a slice would cut, for the overlay.
#[tauri::command]
pub async fn sprite_slice_rects(path: String, params: SliceParams) -> Result<Vec<Rect>, MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        sprite_sheet::slice_rects(Path::new(&path), &params, &JobContext::detached())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceResult {
    #[serde(flatten)]
    pub staged: StagedResult,
    pub frames: usize,
}

/// Slice: frames as a zip, or a GIF / WebP animation.
#[tauri::command]
pub async fn sprite_slice(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: SliceParams,
) -> Result<SliceResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), params.output.extension());
    let out = output.clone();
    let outcome =
        run_job(&app, &state, &job_id, move |ctx| sprite_sheet::slice(&input, &out, &params, ctx)).await?;
    Ok(SliceResult {
        staged: StagedResult {
            path: output.to_string_lossy().into_owned(),
            bytes: outcome.bytes,
            width: Some(outcome.width),
            height: Some(outcome.height),
        },
        frames: outcome.frames,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackResult {
    #[serde(flatten)]
    pub staged: StagedResult,
    pub atlas: Atlas,
}

/// Pack: pictures, animation frames and video frames into one PNG sheet.
#[tauri::command]
pub async fn sprite_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    inputs: Vec<String>,
    params: PackParams,
) -> Result<PackResult, MoryError> {
    let inputs: Vec<PathBuf> = inputs.into_iter().map(PathBuf::from).collect();
    let stem = inputs.first().map(|p| stem_of(p)).unwrap_or_else(|| "sheet".into());
    let output = state.staging.new_file(&format!("{stem}_sheet"), "png");
    let out = output.clone();
    let work = std::env::temp_dir().join("morytools").join(format!("sprite-work-{}", std::process::id()));
    let atlas = run_job(&app, &state, &job_id, move |ctx| {
        let video = inputs.iter().any(|p| mory_tools::needs_ffmpeg(&media::extension(p)));
        let ffmpeg = if video { Some(packs().ffmpeg()?) } else { None };
        sprite_sheet::pack(&inputs, &out, &params, ffmpeg.as_deref(), &work, ctx)
    })
    .await?;
    Ok(PackResult {
        staged: StagedResult {
            path: output.to_string_lossy().into_owned(),
            bytes: fs::metadata(&output)?.len(),
            width: Some(atlas.width),
            height: Some(atlas.height),
        },
        atlas,
    })
}

/// After a sheet is saved: its atlas next to it (`sheet.png` -> `sheet.json`).
#[tauri::command]
pub fn sprite_write_json(png: String, atlas: Atlas, format: JsonFormat) -> Result<String, MoryError> {
    let json = sprite_sheet::write_atlas(Path::new(&png), &atlas, format)?;
    Ok(json.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// color picker
// ---------------------------------------------------------------------------

/// The main colours of a picture, biggest share first.
#[tauri::command]
pub async fn color_palette(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: PaletteParams,
) -> Result<Vec<PaletteColor>, MoryError> {
    run_job(&app, &state, &job_id, move |ctx| color_picker::palette(Path::new(&input), &params, ctx)).await
}

/// Shades of the picture close to `rgb`, and a staged mask of where they are.
#[tauri::command]
pub async fn color_similar(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    rgb: [u8; 3],
    count: u32,
) -> Result<SimilarColors, MoryError> {
    let mask = state.staging.new_file("similar", "png");
    run_job(&app, &state, &job_id, move |ctx| {
        let similar = color_picker::similar(Path::new(&input), rgb, count, &mask, ctx)?;
        Ok(SimilarColors { similar, mask: mask.to_string_lossy().into_owned() })
    })
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimilarColors {
    #[serde(flatten)]
    pub similar: color_picker::Similar,
    pub mask: String,
}

/// A palette as a staged file: `format` is one of `color_picker::EXPORT_FORMATS`.
#[tauri::command]
pub fn palette_export(
    state: State<'_, AppState>,
    colors: Vec<PaletteColor>,
    name: String,
    format: String,
) -> Result<StagedResult, MoryError> {
    if !color_picker::EXPORT_FORMATS.contains(&format.as_str()) {
        return Err(MoryError::Unsupported(format));
    }
    let output = state.staging.new_file(&name, &format);
    let bytes = color_picker::export(&colors, &name, &output)?;
    Ok(StagedResult { path: output.to_string_lossy().into_owned(), bytes, width: None, height: None })
}

/// "Pick from screen": hides the window, snapshots every monitor into a
/// staged PNG and brings the window back.
#[cfg(windows)]
#[tauri::command]
pub async fn capture_screen(app: AppHandle, state: State<'_, AppState>) -> Result<String, MoryError> {
    let output = state.staging.new_file("screen", "png");
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| MoryError::Other("main window is unavailable".into()))?;
    tauri::async_runtime::spawn_blocking(move || {
        // The window stays on screen: excluded from capture
        // (WDA_EXCLUDEFROMCAPTURE), it is left out of the shot instead of
        // being hidden and shown again.
        let _ = window.set_content_protected(true);
        // DWM applies the exclusion on its next composed frames.
        std::thread::sleep(std::time::Duration::from_millis(100));
        let shot = crate::screen::capture();
        let _ = window.set_content_protected(false);
        let (width, height, bgra) = shot?;
        mory_tools::clipboard_image::save_bgra_screen(&output, width, height, bgra)?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// macOS: the system's `screencapture` takes the main display. The first time
/// macOS asks for Screen Recording; without it the shot holds the desktop only.
/// The window is left out the same way as on Windows (`NSWindowSharingNone`).
#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn capture_screen(app: AppHandle, state: State<'_, AppState>) -> Result<String, MoryError> {
    let output = state.staging.new_file("screen", "png");
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| MoryError::Other("main window is unavailable".into()))?;
    tauri::async_runtime::spawn_blocking(move || {
        let _ = window.set_content_protected(true);
        std::thread::sleep(std::time::Duration::from_millis(100));
        let status = std::process::Command::new("/usr/sbin/screencapture")
            .args(["-x", "-t", "png"])
            .arg(&output)
            .status();
        let _ = window.set_content_protected(false);
        match status {
            Ok(s) if s.success() && output.is_file() => Ok(output.to_string_lossy().into_owned()),
            Ok(s) => Err(MoryError::Other(format!("screencapture failed ({s})"))),
            Err(e) => Err(MoryError::Other(format!("screencapture: {e}"))),
        }
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[cfg(not(any(windows, target_os = "macos")))]
#[tauri::command]
pub async fn capture_screen(app: AppHandle, state: State<'_, AppState>) -> Result<String, MoryError> {
    let _ = (app, state);
    Err(MoryError::Other("screen capture is unavailable on this platform".into()))
}

// ---------------------------------------------------------------------------
// metadata
// ---------------------------------------------------------------------------

/// Everything a file says about itself: images here, video and audio
/// through ffprobe (needs the FFmpeg pack).
pub(crate) fn metadata_report(path: &Path) -> MoryResult<MetadataReport> {
    if metadata::is_image(path) {
        metadata::read_image(path)
    } else if mory_tools::needs_ffmpeg(&media::extension(path)) {
        metadata::av::read(&packs().ffprobe()?, path, &JobContext::detached())
    } else {
        Err(MoryError::Unsupported(media::extension(path)))
    }
}

#[tauri::command]
pub async fn metadata_read(path: String) -> Result<MetadataReport, MoryError> {
    tauri::async_runtime::spawn_blocking(move || metadata_report(Path::new(&path)))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Strip one file into `output`, same format, nothing re-encoded.
pub(crate) fn metadata_strip_file(
    input: &Path,
    output: &Path,
    params: &StripParams,
    ctx: &JobContext,
) -> MoryResult<metadata::StripOutcome> {
    if metadata::is_image(input) {
        metadata::strip_image(input, output, params, ctx)
    } else {
        metadata::av::strip(&packs().ffmpeg()?, input, output, ctx)
    }
}

#[tauri::command]
pub async fn metadata_strip(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: StripParams,
) -> Result<StagedResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), &media::extension(&input));
    let out = output.clone();
    let outcome =
        run_job(&app, &state, &job_id, move |ctx| metadata_strip_file(&input, &out, &params, ctx)).await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: outcome.width,
        height: outcome.height,
    })
}

/// "Export JSON": the report of `path` written to `dest` (picked in Save As).
#[tauri::command]
pub async fn metadata_export(path: String, dest: String) -> Result<(), MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        let report = metadata_report(Path::new(&path))?;
        let json = serde_json::to_string_pretty(&serde_json::json!({ "file": path, "metadata": report }))
            .map_err(|e| MoryError::Other(e.to_string()))?;
        fs::write(&dest, json)?;
        Ok(())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

// ---------------------------------------------------------------------------
// packs
// ---------------------------------------------------------------------------

pub(crate) fn packs() -> Packs {
    Packs::new(crate::packs_dir())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackInfo {
    pub id: String,
    pub installed: Option<Manifest>,
    /// Bytes to download, when a download source is known.
    pub download_size: Option<u64>,
    pub version: Option<String>,
}

/// Every pack morytools knows, installed or not.
#[tauri::command]
pub fn list_packs() -> Vec<PackInfo> {
    let packs = packs();
    install::sources()
        .map(|s| PackInfo {
            id: s.id.to_string(),
            installed: install::read_manifest(&packs, s.id),
            download_size: Some(s.size),
            version: Some(s.version.to_string()),
        })
        .collect()
}

#[cfg(windows)]
fn after_pack_change(state: &AppState) {
    // Tools that need a pack appear in (or leave) the Explorer menu.
    let settings = state.settings();
    if let Err(e) = crate::explorer::apply_explorer_menu(&settings.shell, &settings.general.language) {
        tracing::warn!("explorer menu refresh failed: {e}");
    }
}

/// Download + verify + install. Needs Settings → Privacy → Allow network.
#[tauri::command]
pub async fn install_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    id: String,
) -> Result<Manifest, MoryError> {
    if !state.settings().privacy.allow_network {
        return Err(MoryError::NetworkOff);
    }
    let source =
        install::source(&id).ok_or_else(|| MoryError::InvalidParams(format!("unknown pack {id}")))?;
    let manifest = run_job(&app, &state, &job_id, move |ctx| {
        let packs = packs();
        std::fs::create_dir_all(packs.root())?;
        // Keep the upstream extension: msiexec wants an .msi.
        let ext = source.file_ext();
        let zip = packs.root().join(format!(".download-{}-{}.{ext}", source.id, std::process::id()));
        let result = install::download(source, &zip, ctx, 0.8)
            .and_then(|()| install::install_zip(&packs, &zip, ctx, 0.8));
        let _ = std::fs::remove_file(&zip);
        result
    })
    .await?;
    #[cfg(windows)]
    after_pack_change(&state);
    Ok(manifest)
}

/// "Install from file…": a pack zip or a known upstream release.
#[tauri::command]
pub async fn install_pack_file(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
) -> Result<Manifest, MoryError> {
    let manifest =
        run_job(&app, &state, &job_id, move |ctx| install::install_zip(&packs(), Path::new(&path), ctx, 0.0))
            .await?;
    #[cfg(windows)]
    after_pack_change(&state);
    Ok(manifest)
}

#[tauri::command]
pub fn remove_pack(state: State<'_, AppState>, id: String) -> Result<(), MoryError> {
    #[cfg(not(windows))]
    let _ = state;
    install::remove(&packs(), &id)?;
    #[cfg(windows)]
    after_pack_change(&state);
    Ok(())
}

// ---------------------------------------------------------------------------
// upscale
// ---------------------------------------------------------------------------

fn model_dirs(state: &AppState) -> Vec<(PathBuf, bool)> {
    let mut dirs = vec![(packs().dir(REALESRGAN).join("models"), true)];
    if let Some(custom) = state.settings().performance.upscale_models {
        dirs.push((custom, false));
    }
    dirs
}

/// Models from the pack plus the user's own folder.
#[tauri::command]
pub fn upscale_models(state: State<'_, AppState>) -> Vec<UpscaleModel> {
    upscale::list_models(&model_dirs(&state))
}

/// Formats the upscaler writes back as-is; anything else (ICO, TGA, …) becomes PNG.
pub(crate) fn upscale_ext(input: &Path) -> String {
    let ext = media::extension(input);
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" => ext,
        _ => "png".into(),
    }
}

#[tauri::command]
pub async fn upscale_image(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    params: UpscaleParams,
) -> Result<StagedResult, MoryError> {
    let exe = packs().realesrgan()?;
    let models = upscale::list_models(&model_dirs(&state));
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), &upscale_ext(&input));
    let work = std::env::temp_dir().join("morytools").join("upscale-work");
    let out = output.clone();
    let outcome = run_job(&app, &state, &job_id, move |ctx| {
        upscale::run(&exe, &models, &input, &out, &work, &params, ctx)
    })
    .await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: Some(outcome.width),
        height: Some(outcome.height),
    })
}

// ---------------------------------------------------------------------------
// remove background
// ---------------------------------------------------------------------------

/// The runtime and BiRefNet from the packs, or `PackMissing`.
pub(crate) fn remove_bg_model() -> Result<remove_bg::Model, MoryError> {
    let packs = packs();
    let file = packs.dir(BIREFNET).join("models").join(format!("{BIREFNET}.onnx"));
    if !file.is_file() {
        return Err(MoryError::PackMissing(BIREFNET.to_string()));
    }
    Ok(remove_bg::Model {
        runtime: packs.onnxruntime()?,
        file,
        brush: packs.dir(SAM2).join("models"),
        gpu: true,
    })
}

/// Both packs Remove background needs are installed.
#[cfg(windows)]
pub(crate) fn remove_bg_ready() -> bool {
    let packs = packs();
    packs.is_installed(mory_sidecar::packs::ONNXRUNTIME) && packs.is_installed(BIREFNET)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskResult {
    /// Full-resolution 8-bit mask in staging.
    pub path: String,
    #[serde(flatten)]
    pub outcome: MaskOutcome,
}

/// Step 1: the model's mask (seconds on the first call while the model loads).
#[tauri::command]
pub async fn remove_bg_mask(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
) -> Result<MaskResult, MoryError> {
    let model = remove_bg_model()?;
    let input = PathBuf::from(input);
    let mask = state.staging.new_file(&format!("{}_mask", stem_of(&input)), "png");
    let out = mask.clone();
    let outcome =
        run_job(&app, &state, &job_id, move |ctx| remove_bg::compute_mask(&model, &input, &out, ctx)).await?;
    Ok(MaskResult { path: mask.to_string_lossy().into_owned(), outcome })
}

/// Step 2: brush strokes, colour cleaning and hard edges over a mask from step 1.
#[tauri::command]
pub async fn remove_bg_render(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    mask: String,
    params: RemoveBgParams,
) -> Result<StagedResult, MoryError> {
    let model = remove_bg_model()?;
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&stem_of(&input), "png");
    let out = output.clone();
    let outcome = run_job(&app, &state, &job_id, move |ctx| {
        remove_bg::render(&model, &input, Path::new(&mask), &out, &params, ctx)
    })
    .await?;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes: outcome.bytes,
        width: Some(outcome.width),
        height: Some(outcome.height),
    })
}

/// The quick preview right after a stroke (D-106), in staging.
#[tauri::command]
pub async fn remove_bg_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    mask: String,
    params: RemoveBgParams,
) -> Result<String, MoryError> {
    let model = remove_bg_model()?;
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&format!("{}_preview", stem_of(&input)), "png");
    let out = output.clone();
    run_job(&app, &state, &job_id, move |ctx| {
        remove_bg::preview(&model, &input, Path::new(&mask), &out, &params, ctx)
    })
    .await?;
    Ok(output.to_string_lossy().into_owned())
}

/// What a stroke that is still being drawn would change: a tinted picture in
/// staging, `None` when nothing.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn remove_bg_zone(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    mask: String,
    strokes: Vec<remove_bg::Stroke>,
    stroke: remove_bg::Stroke,
    colour: [u8; 3],
) -> Result<Option<String>, MoryError> {
    let model = remove_bg_model()?;
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&format!("{}_zone", stem_of(&input)), "png");
    let out = output.clone();
    let found = run_job(&app, &state, &job_id, move |ctx| {
        remove_bg::stroke_zone(&model, &input, Path::new(&mask), &out, &strokes, &stroke, colour, ctx)
    })
    .await?;
    Ok(found.then(|| output.to_string_lossy().into_owned()))
}

/// Opens the picture for brushing: the first stroke then starts at once.
#[tauri::command]
pub async fn remove_bg_prepare(input: String, mask: String) -> Result<(), MoryError> {
    let model = remove_bg_model()?;
    tauri::async_runtime::spawn_blocking(move || {
        remove_bg::prepare(&model, Path::new(&input), Path::new(&mask))
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

// ---------------------------------------------------------------------------
// repix
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepixResult {
    /// The sprite in staging, before hand edits.
    pub path: String,
    #[serde(flatten)]
    pub outcome: RepixOutcome,
}

/// The sprite of `input`. `mask` comes from `remove_bg_mask` (the same model
/// and packs as Remove background) and is needed when `params.removeBg`.
#[tauri::command]
pub async fn repix_render(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    mask: Option<String>,
    params: RepixParams,
) -> Result<RepixResult, MoryError> {
    let input = PathBuf::from(input);
    let output = state.staging.new_file(&format!("{}_{}px", stem_of(&input), params.size), "png");
    let out = output.clone();
    let outcome = run_job(&app, &state, &job_id, move |ctx| {
        repix::run(&input, mask.as_deref().map(Path::new), &out, &params, ctx)
    })
    .await?;
    Ok(RepixResult { path: output.to_string_lossy().into_owned(), outcome })
}

/// The sprite from `repix_render` with the hand edits on top: what Save and
/// Copy take. Small pictures, so no job and no progress.
#[tauri::command]
pub async fn repix_edit(
    state: State<'_, AppState>,
    base: String,
    edits: Vec<Edit>,
) -> Result<StagedResult, MoryError> {
    let base = PathBuf::from(base);
    let output = state.staging.new_file(&format!("{}_edited", stem_of(&base)), "png");
    let out = output.clone();
    let (width, height, bytes) =
        tauri::async_runtime::spawn_blocking(move || repix::apply_edits(&base, &edits, &out))
            .await
            .map_err(|e| MoryError::Other(e.to_string()))??;
    Ok(StagedResult {
        path: output.to_string_lossy().into_owned(),
        bytes,
        width: Some(width),
        height: Some(height),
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

/// Duration, container and streams of a video or audio file (needs the FFmpeg pack).
#[tauri::command]
pub async fn probe_media(path: String) -> Result<MediaInfo, MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        let ffprobe = packs().ffprobe()?;
        av::probe(&ffprobe, Path::new(&path), &JobContext::detached())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// A still of a video at `at_ms` as a staged PNG, for the canvas.
#[tauri::command]
pub async fn video_frame(state: State<'_, AppState>, path: String, at_ms: u64) -> Result<String, MoryError> {
    let input = PathBuf::from(path);
    let output = state.staging.new_file(&format!("{}_frame", stem_of(&input)), "png");
    tauri::async_runtime::spawn_blocking(move || {
        av::frame(&packs().ffmpeg()?, &input, at_ms, None, &output, &JobContext::detached())?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// `count` small stills spread over the video, for the timeline. A frame
/// that cannot be read (past the end) is an empty string.
#[tauri::command]
pub async fn video_strip(
    state: State<'_, AppState>,
    path: String,
    duration_ms: u64,
    count: u32,
) -> Result<Vec<String>, MoryError> {
    let input = PathBuf::from(path);
    let count = count.clamp(1, 40);
    let outputs: Vec<PathBuf> =
        (0..count).map(|i| state.staging.new_file(&format!("{}_strip{i}", stem_of(&input)), "png")).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let ffmpeg = packs().ffmpeg()?;
        let ctx = JobContext::detached();
        Ok(outputs
            .iter()
            .enumerate()
            .map(|(i, out)| {
                let at = (duration_ms as f64 * (i as f64 + 0.5) / count as f64) as u64;
                match av::frame(&ffmpeg, &input, at, Some(STRIP_HEIGHT), out, &ctx) {
                    Ok(()) => out.to_string_lossy().into_owned(),
                    Err(_) => String::new(),
                }
            })
            .collect())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Timeline thumbnail height, px (twice the track for sharp HiDPI).
const STRIP_HEIGHT: u32 = 72;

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
    unattended: Option<bool>,
) -> Result<SaveOutcome, MoryError> {
    let staged = PathBuf::from(staged);
    if !state.staging.contains(&staged) {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    let settings = state.settings();
    let source = source.map(PathBuf::from);
    // A batch saving as it goes has nobody to ask, like a quick action:
    // "ask" adds a number instead.
    let policy = match (overwrite, settings.output.conflict) {
        (true, _) => naming::ConflictPolicy::Overwrite,
        (false, naming::ConflictPolicy::Ask) if unattended == Some(true) => naming::ConflictPolicy::AddNumber,
        (false, policy) => policy,
    };
    let target = OutputTarget { source: source.as_deref(), tool, width, height };
    match output_path(&app, &state, &settings, &staged, &target, policy)? {
        Resolved::Write(dest) => {
            // A download can be gigabytes: on the same disk a second name for
            // the file is instant and takes no space (D-087).
            let linked =
                tool == ToolId::Downloader && !dest.exists() && fs::hard_link(&staged, &dest).is_ok();
            if !linked {
                fs::copy(&staged, &dest)?;
            }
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
    // Downloads have their own folder, and keep their title as the name.
    let downloaded = target.tool == ToolId::Downloader;
    let dir = settings.downloader.folder.clone().filter(|_| downloaded).unwrap_or(dir);
    fs::create_dir_all(&dir)?;
    let stem = target.source.map(stem_of).unwrap_or_else(|| Staging::original_stem(staged));
    let today = naming::today();
    let name = naming::render_template(
        if downloaded { "{name}" } else { &settings.output.name_template },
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
#[cfg(windows)]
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
        // Video and audio go as a file only; images also as pixels, unless
        // they cannot be decoded here (a cursor, say), then as a file too.
        let pixels = MediaKind::from_extension(&media::extension(&path))
            .is_raster()
            .then(|| mory_tools::clipboard_image::formats_from_path(&path).ok())
            .flatten();
        let durable = crate::clipboard_files::durable_copy(&path)?;
        let result = match &pixels {
            Some(image) => crate::clipboard::write_image_and_file(owner, &durable, image),
            None => crate::clipboard::write_file(owner, &durable),
        };
        if result.is_err() {
            let _ = fs::remove_file(&durable);
        }
        result
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Cmd+C on a Mac: a picture as pixels, video and audio (or a picture that
/// cannot be decoded here) as a file (`clipboard_mac.rs`).
#[cfg(not(windows))]
#[tauri::command]
pub async fn copy_image_to_clipboard(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), MoryError> {
    let _ = app;
    let path = PathBuf::from(path);
    if !state.staging.contains(&path) || !path.is_file() {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let pixels = MediaKind::from_extension(&media::extension(&path))
            .is_raster()
            .then(|| mory_tools::clipboard_image::rgba_from_path(&path).ok())
            .flatten();
        if let Some((width, height, rgba)) = pixels {
            return crate::clipboard_mac::write_image(width, height, rgba);
        }
        let durable = crate::clipboard_files::durable_copy(&path)?;
        let result = crate::clipboard_mac::write_file(&durable);
        if result.is_err() {
            let _ = fs::remove_file(&durable);
        }
        result
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Plain text onto the clipboard from Rust: the web clipboard API refuses
/// when the window is not focused.
#[tauri::command]
pub async fn copy_text_to_clipboard(text: String) -> Result<(), MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| MoryError::Other(format!("clipboard: {e}")))?;
        clipboard.set_text(text).map_err(|e| MoryError::Other(format!("clipboard: {e}")))
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// Ctrl+V prefers Explorer's CF_HDROP paths. Otherwise an image on the
/// clipboard is saved as PNG in staging. Both return paths for the same intake.
#[cfg(windows)]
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

/// Cmd+V on a Mac: files copied in Finder first, else a picture saved as PNG
/// in staging, the same intake as on Windows.
#[cfg(not(windows))]
#[tauri::command]
pub async fn paste_from_clipboard(state: State<'_, AppState>) -> Result<Vec<String>, MoryError> {
    let target = state.staging.new_file("pasted", "png");
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(paths) = crate::clipboard_mac::copied_file_paths()? {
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
pub fn begin_drag(app: AppHandle, state: State<'_, AppState>, path: String) -> Result<(), MoryError> {
    let path = PathBuf::from(path);
    if !state.staging.contains(&path) || !path.is_file() {
        return Err(MoryError::InvalidParams("not a staged result".into()));
    }
    crate::shell::begin_drag(&app, &path)
}

// ---- MCP: the built-in server and the agents that start it (D-074) -------

/// `morytools.exe mcp`, what an agent starts; the path is this very exe.
fn mcp_exe() -> Result<std::path::PathBuf, MoryError> {
    std::env::current_exe().map_err(MoryError::from)
}

fn mcp_env() -> Result<mory_mcp::clients::Env, MoryError> {
    mory_mcp::clients::Env::from_system().ok_or_else(|| MoryError::Other("the home folder is not set".into()))
}

fn mcp_client(id: &str) -> Result<&'static mory_mcp::clients::Client, MoryError> {
    mory_mcp::clients::Client::by_id(id)
        .ok_or_else(|| MoryError::InvalidParams(format!("unknown agent: {id}")))
}

/// The command line an agent runs, for "copy" and for clients not listed.
#[tauri::command]
pub fn mcp_command() -> Result<String, MoryError> {
    Ok(format!("\"{}\" {}", mcp_exe()?.display(), mory_mcp::MCP_ARG))
}

#[tauri::command]
pub fn mcp_clients() -> Result<Vec<mory_mcp::clients::ClientStatus>, MoryError> {
    Ok(mory_mcp::clients::statuses(&mcp_env()?, &mcp_exe()?))
}

/// Writes the server into one agent's config (`on`) or takes it out.
#[tauri::command]
pub fn mcp_configure(id: String, on: bool) -> Result<Vec<mory_mcp::clients::ClientStatus>, MoryError> {
    let (env, exe, client) = (mcp_env()?, mcp_exe()?, mcp_client(&id)?);
    let done = if on {
        mory_mcp::clients::configure(client, &env, &exe).map(|_| ())
    } else {
        mory_mcp::clients::remove(client, &env)
    };
    done.map_err(|e| MoryError::Other(e.to_string()))?;
    Ok(mory_mcp::clients::statuses(&env, &exe))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfTestResult {
    pub path: PathBuf,
    pub passed: bool,
}

/// Whether the app was started with `--self-test-window`.
#[tauri::command]
pub fn self_test_window() -> bool {
    std::env::args().nth(1).as_deref() == Some(crate::SELF_TEST_WINDOW_ARG)
}

/// Settings → About → Run self-test: the checks, the WebView's own answers
/// (`frontend`) and the log in one zip in Downloads (`selftest.rs`).
#[tauri::command]
pub async fn run_self_test(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    frontend: serde_json::Value,
) -> Result<SelfTestResult, MoryError> {
    let result = run_job(&app, &state, &job_id, move |ctx| {
        crate::selftest::build(Some(frontend), ctx).map(|(path, passed)| SelfTestResult { path, passed })
    })
    .await;
    if self_test_window() {
        match &result {
            Ok(r) => println!("{} {}", if r.passed { "passed" } else { "FAILED" }, r.path.display()),
            Err(e) => println!("FAILED {e}"),
        }
        app.exit(i32::from(!matches!(&result, Ok(r) if r.passed)));
    }
    result
}
