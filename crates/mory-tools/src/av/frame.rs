//! Still frames of a video as PNG: the canvas of Crop & Stretch and the
//! thumbnails along its timeline.

use std::path::Path;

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
