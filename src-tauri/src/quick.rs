//! Quick actions from the Explorer menu (`--quick`): no window. Every file
//! is processed with the default settings, saved per Settings → Output
//! ("ask" becomes "add a number": there is nobody to ask) and the batch ends
//! with one Windows notification, e.g. "Compress: 30 files, −68%".

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use mory_core::naming::{ConflictPolicy, Resolved};
use mory_core::{media, JobContext, LaunchRequest, MoryError, MoryResult, ToolId};
use mory_tools::compress::{self, CompressParams};
use mory_tools::converter::{self, ConvertParams};
use mory_tools::crop_stretch::{self, CropStretchParams};
use mory_tools::ico_generator::{self, IcoParams};
use mory_tools::remove_bg::{self, RemoveBgParams};
use mory_tools::upscale::{self, UpscaleParams};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

use crate::commands::{output_path, OutputTarget};
use crate::AppState;

/// How one file went.
enum Outcome {
    Saved {
        path: PathBuf,
        before: u64,
        after: u64,
    },
    /// Compress could not make it smaller; nothing written.
    NoGain,
    Failed,
}

/// Processes one file into staging; returns its size for naming.
fn process(tool: ToolId, action: Option<&str>, input: &Path, staged: &Path) -> MoryResult<(u32, u32)> {
    let ctx = JobContext::detached();
    match tool {
        ToolId::Compress => {
            let params = CompressParams::with_strength(compress::DEFAULT_STRENGTH);
            let out = crate::commands::compress_file(input, staged, &params, &ctx)?;
            Ok((out.width, out.height))
        }
        ToolId::CropStretch => {
            let divisor = match action {
                Some("half") => 2,
                Some("quarter") => 4,
                _ => return Err(MoryError::InvalidParams(format!("unknown quick action {action:?}"))),
            };
            let (width, height) = if mory_tools::needs_ffmpeg(&mory_core::media::extension(input)) {
                let ffprobe = mory_sidecar::packs::Packs::new(crate::packs_dir()).ffprobe()?;
                let info = mory_tools::av::probe(&ffprobe, input, &ctx)?;
                let v = info.video.ok_or_else(|| MoryError::Unsupported("no video stream".into()))?;
                (v.width, v.height)
            } else {
                match crop_stretch::probe_animation(input)? {
                    Some(info) => (info.width, info.height),
                    None => mory_tools::imageio::dimensions(input)?,
                }
            };
            let params = CropStretchParams {
                crop: None,
                output: Some(crop_stretch::fraction(width, height, divisor)),
                filter: Default::default(),
                start_ms: None,
                end_ms: None,
                speed: 1.0,
                tracks: Default::default(),
            };
            let out = crate::commands::crop_stretch_file(input, staged, &params, &ctx)?;
            Ok((out.width, out.height))
        }
        ToolId::Upscale => {
            let scale = match action {
                Some("x2") => 2.0,
                Some("x4") => 4.0,
                _ => return Err(MoryError::InvalidParams(format!("unknown quick action {action:?}"))),
            };
            let packs = mory_sidecar::packs::Packs::new(crate::packs_dir());
            let exe = packs.realesrgan()?;
            let models =
                upscale::list_models(&[(packs.dir(mory_sidecar::packs::REALESRGAN).join("models"), true)]);
            let params = UpscaleParams { model: "realesrgan-x4plus".into(), scale, tta: false };
            let work = std::env::temp_dir().join("morytools").join("upscale-work");
            let out = upscale::run(&exe, &models, input, staged, &work, &params, &ctx)?;
            Ok((out.width, out.height))
        }
        ToolId::RemoveBackground => {
            let model = crate::commands::remove_bg_model()?;
            let out = remove_bg::run(&model, input, staged, &RemoveBgParams::default(), &ctx)?;
            Ok((out.width, out.height))
        }
        ToolId::Converter => {
            let work = crate::commands::converter_work(&format!("quick-{}", stem_hash(input)));
            let out = converter::run(
                input,
                staged,
                &ConvertParams::default(),
                &crate::commands::converter_tools(),
                &work,
                &ctx,
            )?;
            if out.path != staged {
                // Pages as a zip: the quick action saves what was made.
                std::fs::rename(&out.path, staged)?;
            }
            Ok((out.width, out.height))
        }
        ToolId::Metadata => {
            if action != Some("strip") {
                return Err(MoryError::InvalidParams(format!("unknown quick action {action:?}")));
            }
            let out = crate::commands::metadata_strip_file(input, staged, &Default::default(), &ctx)?;
            Ok((out.width.unwrap_or(0), out.height.unwrap_or(0)))
        }
        ToolId::IcoGenerator => {
            let out = ico_generator::run(input, staged, &IcoParams::windows(), &ctx)?;
            Ok((out.size, out.size))
        }
        other => Err(MoryError::NotImplemented(other)),
    }
}

/// Quick actions run files in parallel: each gets its own scratch folder.
fn stem_hash(input: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    input.hash(&mut h);
    h.finish()
}

fn handle_file(app: &AppHandle, req: &LaunchRequest, tool: ToolId, input: &Path) -> Outcome {
    let state = app.state::<AppState>();
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let ext = match tool {
        ToolId::Upscale => crate::commands::upscale_ext(input),
        // Transparency needs PNG whatever the source was.
        ToolId::RemoveBackground => "png".into(),
        ToolId::IcoGenerator => "ico".into(),
        // "to:png" → png
        ToolId::Converter => {
            req.action.as_deref().and_then(|a| a.strip_prefix("to:")).unwrap_or("png").to_string()
        }
        _ => media::extension(input),
    };
    let staged = state.staging.new_file(stem, &ext);
    let result = process(tool, req.action.as_deref(), input, &staged).and_then(|(width, height)| {
        let settings = state.settings();
        let policy = match settings.output.conflict {
            ConflictPolicy::Ask => ConflictPolicy::AddNumber,
            other => other,
        };
        // Audio has no size; the name template then leaves {w} / {h} out.
        let size = |n: u32| (n > 0).then_some(n);
        let target = OutputTarget { source: Some(input), tool, width: size(width), height: size(height) };
        match output_path(app, &state, &settings, &staged, &target, policy)? {
            Resolved::Write(dest) => {
                std::fs::copy(&staged, &dest)?;
                Ok(dest)
            }
            Resolved::NeedsAnswer(dest) => Err(MoryError::Other(format!("{} exists", dest.display()))),
        }
    });
    let _ = std::fs::remove_file(&staged);
    match result {
        Ok(path) => Outcome::Saved {
            before: std::fs::metadata(input).map(|m| m.len()).unwrap_or(0),
            after: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
            path,
        },
        Err(MoryError::NoGain) => Outcome::NoGain,
        Err(e) => {
            tracing::warn!("quick {tool:?} failed for {}: {e}", input.display());
            Outcome::Failed
        }
    }
}

/// Notification text; English like the rest of Rust-side text (the menu).
fn summary(tool: ToolId, action: Option<&str>, outcomes: &[Outcome]) -> (String, String) {
    let label = mory_shell::tool_label(tool).replace("&&", "&");
    let title = match action {
        Some("half") => format!("{label} 1/2"),
        Some("quarter") => format!("{label} 1/4"),
        Some("x2") => format!("{label} \u{d7}2"),
        Some("x4") => format!("{label} \u{d7}4"),
        Some("strip") => format!("{label}: strip all"),
        Some(a) if a.starts_with("to:") => format!("{label} {}", a[3..].to_uppercase()),
        _ => label,
    };
    let (mut saved, mut before, mut after, mut no_gain, mut failed) = (0, 0u64, 0u64, 0, 0);
    for o in outcomes {
        match o {
            Outcome::Saved { before: b, after: a, .. } => {
                saved += 1;
                before += b;
                after += a;
            }
            Outcome::NoGain => no_gain += 1,
            Outcome::Failed => failed += 1,
        }
    }
    let mut parts = vec![if saved == 1 { "1 file".to_string() } else { format!("{saved} files") }];
    if tool == ToolId::Compress && before > 0 && saved > 0 {
        let pct = (after as f64 / before as f64 - 1.0) * 100.0;
        parts.push(format!("{}{:.0}%", if pct < 0.0 { "\u{2212}" } else { "+" }, pct.abs()));
    }
    if no_gain > 0 {
        parts.push(format!("{no_gain} already optimal"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    (title, parts.join(" · "))
}

pub fn run_batch(app: &AppHandle, req: &LaunchRequest) {
    let Some(tool) = req.tool else { return };
    let files = &req.files;
    if files.is_empty() {
        return;
    }
    tracing::info!("quick {tool:?} {:?} on {} files", req.action, files.len());
    // Files are independent: one worker per core. Remove background shares
    // one model session, so more than two workers would only wait on it
    // while holding full-size images in memory.
    let next = AtomicUsize::new(0);
    let outcomes: Mutex<Vec<Option<Outcome>>> = Mutex::new((0..files.len()).map(|_| None).collect());
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let workers = if tool == ToolId::RemoveBackground { 2 } else { cores }.min(files.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(file) = files.get(i) else { break };
                let outcome = handle_file(app, req, tool, file);
                outcomes.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(outcome);
            });
        }
    });
    let outcomes: Vec<Outcome> =
        outcomes.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().flatten().collect();

    let (title, body) = summary(tool, req.action.as_deref(), &outcomes);
    if let Err(e) = app.notification().builder().title(&title).body(&body).show() {
        tracing::warn!("notification failed: {e}");
    }
    let state = app.state::<AppState>();
    let last_saved = outcomes.iter().rev().find_map(|o| match o {
        Outcome::Saved { path, .. } => Some(path.clone()),
        _ => None,
    });
    if let Some(path) = last_saved {
        if state.settings().output.open_folder_after_save_all {
            let _ = app.opener().reveal_item_in_dir(&path);
        }
    }
}

/// A headless process (started for a quick action) quits once its work is
/// done, unless the user opened the window meanwhile.
pub fn exit_if_headless(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.launches.busy() {
        return;
    }
    let visible = app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false);
    if !visible {
        app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_reads_like_the_roadmap() {
        let saved = |before, after| Outcome::Saved { path: PathBuf::from("x"), before, after };
        let outcomes = vec![saved(100, 30), saved(100, 34), Outcome::NoGain];
        let (title, body) = summary(ToolId::Compress, None, &outcomes);
        assert_eq!(title, "Compress");
        assert_eq!(body, "2 files · \u{2212}68% · 1 already optimal");
        let (title, body) = summary(ToolId::CropStretch, Some("half"), &[saved(10, 5), Outcome::Failed]);
        assert_eq!(title, "Crop & Stretch 1/2");
        assert_eq!(body, "1 file · 1 failed");
    }
}
