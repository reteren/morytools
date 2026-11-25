//! Downloader commands (docs/tools/downloader.md, D-087): what is behind a
//! link, fetching it into the staging folder, and keeping yt-dlp up to date.
//! Everything here goes online, so everything checks Allow network first.

use std::fs;
use std::time::Duration;

use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::ytdlp;
use mory_tools::downloader::{self, DownloadParams, Engine, Probe, Progress};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::commands::{packs, run_job, StagedResult};
use crate::{events, AppState};

/// How often yt-dlp is checked on its own when the tool opens…
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// …and at least how long after a check a failed download may ask again.
const CHECK_AFTER_FAILURE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    /// `None` while the pack is not installed.
    pub version: Option<String>,
    /// Seconds since 1970.
    pub last_check: Option<u64>,
    /// This call replaced yt-dlp by a newer one.
    pub updated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkInfo {
    #[serde(flatten)]
    pub probe: Probe,
    /// The cover as a file, when the site gave one.
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    job_id: String,
    #[serde(flatten)]
    progress: Progress,
}

fn online(state: &AppState) -> MoryResult<()> {
    if state.settings().privacy.allow_network {
        Ok(())
    } else {
        Err(MoryError::NetworkOff)
    }
}

fn engine() -> MoryResult<Engine> {
    let packs = packs();
    let ffmpeg = packs.ffmpeg()?;
    packs.ffprobe()?;
    let dir = ffmpeg.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    Ok(Engine { ytdlp: packs.ytdlp()?, deno: packs.deno()?, ffmpeg_dir: dir })
}

fn status(updated: bool) -> EngineStatus {
    let packs = packs();
    EngineStatus { version: ytdlp::version(&packs), last_check: ytdlp::last_check(&packs), updated }
}

/// Runs `work`; when it fails the way an outdated yt-dlp does, looks for a
/// newer one and tries once more with it. `nightly` is `None` when updates
/// on their own are off.
fn with_fresh_engine<T>(
    nightly: Option<bool>,
    ctx: &JobContext,
    mut work: impl FnMut() -> MoryResult<T>,
) -> MoryResult<T> {
    let error = match work() {
        Err(e @ (MoryError::Download(_) | MoryError::DownloadLogin(_))) => e,
        other => return other,
    };
    let packs = packs();
    if let Some(nightly) = nightly.filter(|_| ytdlp::due(&packs, CHECK_AFTER_FAILURE)) {
        match ytdlp::update(&packs, nightly, ctx) {
            Ok(u) if u.updated => return work(),
            Ok(_) => {}
            Err(MoryError::Cancelled) => return Err(MoryError::Cancelled),
            Err(e) => tracing::warn!("yt-dlp update after a failure: {e}"),
        }
    }
    Err(error)
}

fn auto_update(state: &AppState) -> Option<bool> {
    let s = state.settings().downloader;
    s.auto_update.then_some(s.nightly)
}

#[tauri::command]
pub fn downloader_status() -> EngineStatus {
    status(false)
}

/// Updates yt-dlp: on its own (`force` false) only when that is switched on
/// and the last check is old enough.
#[tauri::command]
pub async fn downloader_update(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    force: bool,
) -> Result<EngineStatus, MoryError> {
    let settings = state.settings().downloader;
    if !force && !(settings.auto_update && ytdlp::due(&packs(), CHECK_EVERY)) {
        return Ok(status(false));
    }
    online(&state)?;
    let update =
        run_job(&app, &state, &job_id, move |ctx| ytdlp::update(&packs(), settings.nightly, ctx)).await?;
    Ok(status(update.updated))
}

#[tauri::command]
pub async fn downloader_probe(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    url: String,
) -> Result<LinkInfo, MoryError> {
    online(&state)?;
    downloader::clean_url(&url)?;
    let engine = engine()?;
    let nightly = auto_update(&state);
    let cover = state.staging.new_file("cover", "");
    run_job(&app, &state, &job_id, move |ctx| {
        let probe = with_fresh_engine(nightly, ctx, || downloader::probe(&engine, &url, ctx))?;
        ctx.check()?;
        // A missing cover is no reason to refuse the link.
        let cover = probe.thumbnail.as_deref().and_then(|url| ytdlp::cover(url, &cover).ok());
        Ok(LinkInfo { probe, cover: cover.map(|c| c.to_string_lossy().into_owned()) })
    })
    .await
}

#[tauri::command]
pub async fn downloader_fetch(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    url: String,
    title: String,
    params: DownloadParams,
) -> Result<StagedResult, MoryError> {
    online(&state)?;
    let engine = engine()?;
    let nightly = auto_update(&state);
    let dir = state.staging.new_file("download", "");
    let work = dir.clone();
    let emitter = app.clone();
    let id = job_id.clone();
    let result = run_job(&app, &state, &job_id, move |ctx| {
        with_fresh_engine(nightly, ctx, || {
            downloader::run(&engine, &url, &work, &params, ctx, |progress| {
                let _ = emitter
                    .emit(events::DOWNLOAD_PROGRESS, DownloadProgress { job_id: id.clone(), progress });
            })
        })
    })
    .await
    .and_then(|file| {
        let ext = mory_core::media::extension(&file);
        let output = state.staging.new_file(&downloader::file_stem(&title), &ext);
        fs::rename(&file, &output)?;
        let bytes = fs::metadata(&output)?.len();
        Ok(StagedResult { path: output.to_string_lossy().into_owned(), bytes, width: None, height: None })
    });
    let _ = fs::remove_dir_all(&dir);
    result
}
