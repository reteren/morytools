//! Still frames of a video as PNG: the canvas of Crop & Stretch and the
//! thumbnails along its timeline.

use std::path::{Path, PathBuf};

use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::runner;

/// Writes the frame at `at_ms` (rotated as players show it) to `output`
/// (.png), `height` px tall when given.
pub fn frame(
    ffmpeg: &Path,
    input: &Path,
    at_ms: u64,
    height: Option<u32>,
    output: &Path,
    ctx: &JobContext,
) -> MoryResult<()> {
    let scale = height.map(|h| format!("scale=-2:{h}"));
    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-y",
        "-loglevel",
        "error",
        "-ss",
        &format!("{:.3}", at_ms as f64 / 1000.0),
        "-i",
        &input.to_string_lossy(),
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(scale) = scale {
        args.extend(["-vf".to_string(), scale]);
    }
    args.push(output.to_string_lossy().into_owned());
    runner::run(ffmpeg, &args, ctx, |_, _| None)?;
    if !output.is_file() {
        // Seeking past the last frame writes nothing.
        return Err(MoryError::Other(format!("no frame at {at_ms} ms")));
    }
    Ok(())
}

/// Every `every`-th frame of a video as numbered PNGs in `dir` (created),
/// at most `max`, in order. Rotated as players show it.
pub fn frames(
    ffmpeg: &Path,
    input: &Path,
    every: u32,
    max: usize,
    dir: &Path,
    ctx: &JobContext,
) -> MoryResult<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-y",
        "-loglevel",
        "error",
        "-i",
        &input.to_string_lossy(),
        "-map",
        "0:v:0",
        "-vf",
        // `\,` keeps the comma inside the expression, not between filters.
        &format!(r"select=not(mod(n\,{}))", every.max(1)),
        "-fps_mode",
        "vfr",
        "-frames:v",
        &max.to_string(),
        &dir.join("%05d.png").to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    runner::run(ffmpeg, &args, ctx, |_, _| None)?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(MoryError::Other("the video gave no frames".into()));
    }
    Ok(files)
}
