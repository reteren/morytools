//! Crop & Stretch › Find loop: the stretches of a video that can repeat
//! without a visible jump. FFmpeg decodes tiny grey frames, every pair of
//! frames is compared, and a pair counts when the picture and its motion at
//! the end match the start while something happens in between.

use std::path::Path;

use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::runner::{self, Stream};
use serde::Serialize;

use super::probe::probe;

const WIDTH: usize = 48;
const HEIGHT: usize = 27;
/// The coarse signature used to compare all pairs: one cell per 4×4 pixels.
const CELL: usize = 4;
const MAX_FRAMES: f64 = 2400.0;
const MAX_FPS: f64 = 30.0;
const MIN_LOOP_S: f64 = 0.5;
const MAX_LOOP_S: f64 = 20.0;
/// Below this mean difference (0..255) the middle of a loop is the same picture.
const MIN_SPREAD: f32 = 2.0;
/// A step this small is compression noise; it must not make a seam look large.
const MIN_STEP: f32 = 1.0;
const MIN_QUALITY: u8 = 40;
const MAX_RESULTS: usize = 5;
/// Two results closer than this in length are the same loop.
const SAME_LOOP_S: f64 = 0.4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopCandidate {
    pub start_ms: u64,
    pub end_ms: u64,
    /// 100: the seam is at most half an ordinary step between frames. A motion
    /// that meets itself going the other way scores too low to be offered.
    pub quality: u8,
}

/// The best loops of `input`, best first; empty when none is clean enough.
/// `scratch` holds the decoded frames for the duration of the call.
pub fn find(
    ffmpeg: &Path,
    ffprobe: &Path,
    input: &Path,
    scratch: &Path,
    ctx: &JobContext,
) -> MoryResult<Vec<LoopCandidate>> {
    let info = probe(ffprobe, input, ctx)?;
    let video = info.video.ok_or_else(|| MoryError::Other("the file has no video".into()))?;
    let duration_s = info.duration_ms as f64 / 1000.0;
    if duration_s < MIN_LOOP_S {
        return Ok(Vec::new());
    }
    let native = if video.fps > 0.0 { video.fps } else { MAX_FPS };
    let fps = native.min(MAX_FPS).min(MAX_FRAMES / duration_s);
    let result = decode(ffmpeg, input, scratch, fps, duration_s, ctx).and_then(|frames| {
        ctx.progress(0.7);
        best_loops(&frames, fps, ctx)
    });
    let _ = std::fs::remove_file(scratch);
    result
}

fn decode(
    ffmpeg: &Path,
    input: &Path,
    scratch: &Path,
    fps: f64,
    duration_s: f64,
    ctx: &JobContext,
) -> MoryResult<Vec<u8>> {
    let args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-y",
        "-loglevel",
        "error",
        "-progress",
        "pipe:1",
        "-i",
        &input.to_string_lossy(),
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        &format!("fps={fps:.4},scale={WIDTH}:{HEIGHT}:flags=area,format=gray"),
        "-f",
        "rawvideo",
        &scratch.to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    runner::run(ffmpeg, &args, ctx, |stream, line| {
        if stream != Stream::Stdout {
            return None;
        }
        let us: f64 = line.strip_prefix("out_time_us=")?.trim().parse().ok()?;
        Some((us / 1e6 / duration_s * 0.7).clamp(0.0, 0.7) as f32)
    })?;
    Ok(std::fs::read(scratch)?)
}

fn mean_diff(a: &[u8], b: &[u8]) -> f32 {
    let sum: u32 = a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(*y))).sum();
    sum as f32 / a.len().max(1) as f32
}

fn signature(frame: &[u8]) -> Vec<u8> {
    let (cols, rows) = (WIDTH / CELL, HEIGHT / CELL);
    let mut out = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for col in 0..cols {
            let mut sum = 0u32;
            for y in row * CELL..(row + 1) * CELL {
                for x in col * CELL..(col + 1) * CELL {
                    sum += u32::from(frame[y * WIDTH + x]);
                }
            }
            out.push((sum / (CELL * CELL) as u32) as u8);
        }
    }
    out
}

fn best_loops(frames: &[u8], fps: f64, ctx: &JobContext) -> MoryResult<Vec<LoopCandidate>> {
    let size = WIDTH * HEIGHT;
    let n = frames.len() / size;
    let min_gap = ((MIN_LOOP_S * fps).ceil() as usize).max(2);
    let max_gap = (MAX_LOOP_S * fps).floor() as usize;
    if n < min_gap + 2 {
        return Ok(Vec::new());
    }
    let at = |i: usize| &frames[i * size..(i + 1) * size];
    let signatures: Vec<Vec<u8>> = (0..n).map(|i| signature(at(i))).collect();
    // Mean step between neighbours up to each frame, to average over a stretch.
    let mut steps = vec![0f64; n];
    for i in 1..n {
        steps[i] = steps[i - 1] + f64::from(mean_diff(at(i - 1), at(i)));
    }

    struct Found {
        i: usize,
        j: usize,
        cost: f32,
    }
    let mut found = Vec::new();
    for i in 0..n - min_gap - 1 {
        if i % 16 == 0 {
            ctx.check()?;
            ctx.progress(0.7 + 0.3 * i as f32 / n as f32);
        }
        // Every return to frame i (a dip in the difference) with something
        // happening before it: a repeating motion returns once per period.
        let last = (i + max_gap).min(n - 2);
        let seams: Vec<f32> =
            (i + min_gap..=last).map(|j| mean_diff(&signatures[i], &signatures[j])).collect();
        let mut returns: Vec<(usize, f32)> = Vec::new();
        for (k, &seam) in seams.iter().enumerate() {
            let dip = (k == 0 || seam <= seams[k - 1]) && (k + 1 == seams.len() || seam < seams[k + 1]);
            if !dip {
                continue;
            }
            let j = i + min_gap + k;
            let spread = mean_diff(&signatures[i], &signatures[(i + j) / 2]);
            if spread >= MIN_SPREAD && spread > seam * 1.5 {
                returns.push((j, seam));
            }
        }
        returns.sort_by(|a, b| a.1.total_cmp(&b.1));
        returns.truncate(MAX_RESULTS);
        for (j, _) in returns {
            let seam = mean_diff(at(i), at(j));
            let spread = mean_diff(at(i), at((i + j) / 2));
            if spread < MIN_SPREAD || spread <= seam * 1.5 {
                continue;
            }
            let (a0, a1, b0, b1) = (at(i), at(i + 1), at(j), at(j + 1));
            let moved: u32 = (0..size)
                .map(|k| {
                    let da = i16::from(a1[k]) - i16::from(a0[k]);
                    let db = i16::from(b1[k]) - i16::from(b0[k]);
                    u32::from(da.abs_diff(db))
                })
                .sum();
            let motion = moved as f32 / size as f32;
            let step = ((steps[j] - steps[i]) / (j - i) as f64) as f32;
            found.push(Found { i, j, cost: (seam + motion) / step.max(MIN_STEP) });
        }
    }
    found.sort_by(|a, b| a.cost.total_cmp(&b.cost));

    // One result per length: the same loop from another start is no new choice.
    let mut kept: Vec<(usize, usize, f32)> = Vec::new();
    let near = (SAME_LOOP_S * fps) as usize;
    for f in found {
        if kept.len() == MAX_RESULTS {
            break;
        }
        if !kept.iter().any(|&(i, j, _)| (j - i).abs_diff(f.j - f.i) <= near) {
            kept.push((f.i, f.j, f.cost));
        }
    }
    let ms = |frame: usize| (frame as f64 * 1000.0 / fps).round() as u64;
    let mut loops: Vec<LoopCandidate> = kept
        .into_iter()
        .filter_map(|(i, j, cost)| {
            let quality = (100.0 - (cost - 0.5).max(0.0) * 50.0).clamp(0.0, 100.0).round() as u8;
            (quality >= MIN_QUALITY).then(|| LoopCandidate { start_ms: ms(i), end_ms: ms(j), quality })
        })
        .collect();
    loops.sort_by_key(|l| (std::cmp::Reverse(l.quality), l.end_ms - l.start_ms));
    Ok(loops)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bright square at `x` on a dark frame.
    fn push(frames: &mut Vec<u8>, x: usize) {
        for row in 0..HEIGHT {
            for col in 0..WIDTH {
                frames.push(if (10..18).contains(&row) && (x..x + 8).contains(&col) { 220 } else { 20 });
            }
        }
    }

    fn run(frames: &[u8]) -> Vec<LoopCandidate> {
        best_loops(frames, 30.0, &JobContext::detached()).unwrap()
    }

    #[test]
    fn a_repeating_motion_is_found_at_its_period() {
        let mut frames = Vec::new();
        for f in 0..180usize {
            // There and back over 40 frames.
            let t = f % 40;
            push(&mut frames, if t < 20 { t } else { 40 - t });
        }
        let loops = run(&frames);
        assert!(!loops.is_empty());
        assert_eq!(loops[0].quality, 100);
        let frames_long = (loops[0].end_ms - loops[0].start_ms) as f64 * 30.0 / 1000.0;
        assert!((frames_long / 40.0 - (frames_long / 40.0).round()).abs() < 0.05, "{frames_long}");
        // Whole periods of different lengths, not one loop from five starts.
        assert!(loops.len() >= 2);
        let mut lengths: Vec<u64> = loops.iter().map(|l| l.end_ms - l.start_ms).collect();
        lengths.sort_unstable();
        assert!(lengths.windows(2).all(|w| w[1] - w[0] > 400), "{lengths:?}");
    }

    #[test]
    fn a_still_video_has_no_loop() {
        let mut frames = Vec::new();
        for _ in 0..120 {
            push(&mut frames, 12);
        }
        assert!(run(&frames).is_empty());
    }

    #[test]
    fn a_motion_that_never_returns_has_no_loop() {
        let mut frames = Vec::new();
        for f in 0..40usize {
            push(&mut frames, f);
        }
        assert!(run(&frames).is_empty());
    }

    #[test]
    fn a_short_clip_is_not_an_error() {
        let mut frames = Vec::new();
        push(&mut frames, 3);
        assert!(run(&frames).is_empty());
    }
}
