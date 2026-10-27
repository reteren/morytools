//! 10b, media through the FFmpeg pack: video ↔ video, audio ↔ audio, video
//! → audio, video / GIF → GIF (one shared palette), animated WebP and PNG
//! frames, and GIF / WebP / frames → video.
//!
//! A container that can hold the source streams gets them copied (remux:
//! seconds, no quality loss); otherwise the video is encoded like Compress
//! does (NVENC with a CPU fallback) and the audio with the target's usual
//! codec. Metadata is dropped (Q2).

use std::fs;
use std::path::{Path, PathBuf};

use mory_core::{media, JobContext, MoryError, MoryResult};

use super::{animation, ConvertParams, GifDither, Media};
use crate::av::compress::{encode, ffmpeg_run_with, video_args, AvOptions, VideoCodec};
use crate::av::probe::{probe, MediaInfo, VideoStream};

pub const VIDEO_IN: &[&str] =
    &["mp4", "mkv", "mov", "webm", "avi", "wmv", "flv", "m4v", "mpg", "mpeg", "ts", "3gp"];
pub const AUDIO_IN: &[&str] = &["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma", "aiff", "aif"];
pub const VIDEO_OUT: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "wmv", "flv", "m4v", "mpg", "ts", "3gp"];
pub const AUDIO_OUT: &[&str] = &["mp3", "m4a", "aac", "ogg", "opus", "flac", "wav", "aiff", "wma"];

pub fn is_video(ext: &str) -> bool {
    VIDEO_IN.contains(&ext)
}

pub fn is_audio(ext: &str) -> bool {
    AUDIO_IN.contains(&ext)
}

/// Video codecs a container takes as they are (copy instead of encode).
fn video_fits(target: &str, codec: &str) -> bool {
    match target {
        "mkv" => true,
        "mp4" | "m4v" | "mov" => matches!(codec, "h264" | "hevc" | "av1" | "mpeg4" | "vp9"),
        "webm" => matches!(codec, "vp8" | "vp9" | "av1"),
        "ts" => matches!(codec, "h264" | "hevc" | "mpeg2video"),
        "flv" | "3gp" => codec == "h264",
        _ => false,
    }
}

fn audio_fits(target: &str, codec: &str) -> bool {
    match target {
        "mkv" => true,
        "mp4" | "m4v" | "mov" => matches!(codec, "aac" | "mp3" | "alac" | "ac3" | "opus" | "flac"),
        "webm" => matches!(codec, "opus" | "vorbis"),
        "ts" => matches!(codec, "aac" | "mp3" | "ac3" | "mp2"),
        "flv" => matches!(codec, "aac" | "mp3"),
        "3gp" => codec == "aac",
        // Audio files: their own codec only.
        "mp3" => codec == "mp3",
        "m4a" | "aac" => codec == "aac",
        "ogg" => codec == "vorbis",
        "opus" => codec == "opus",
        "flac" => codec == "flac",
        _ => false,
    }
}

/// The encoder and its arguments for audio in `target`.
fn audio_encoder(target: &str, kbps: u32) -> Vec<String> {
    let k = format!("{}k", kbps.clamp(32, 320));
    let a: Vec<&str> = match target {
        "mp3" | "avi" => vec!["-c:a", "libmp3lame", "-b:a", &k],
        "ogg" => vec!["-c:a", "libvorbis", "-b:a", &k],
        "opus" | "webm" => vec!["-c:a", "libopus", "-b:a", &k],
        "flac" => vec!["-c:a", "flac"],
        "wav" => vec!["-c:a", "pcm_s16le"],
        "aiff" => vec!["-c:a", "pcm_s16be"],
        "wma" | "wmv" => vec!["-c:a", "wmav2", "-b:a", &k],
        "mpg" => vec!["-c:a", "mp2", "-b:a", &k],
        // mp4, m4v, mov, mkv, ts, flv, 3gp, m4a, aac
        _ => vec!["-c:a", "aac", "-b:a", &k],
    };
    a.into_iter().map(str::to_string).collect()
}

/// `-ss` / `-t` for the chosen range, and how long the result will be.
fn range(p: &ConvertParams, duration_ms: u64) -> (Vec<String>, Vec<String>, u64) {
    let start = p.start_ms.unwrap_or(0).min(duration_ms);
    let end = p.end_ms.unwrap_or(duration_ms).clamp(start, duration_ms.max(start));
    let mut before = Vec::new();
    let mut after = Vec::new();
    if start > 0 {
        before.extend(["-ss".to_string(), format!("{:.3}", start as f64 / 1000.0)]);
    }
    if end < duration_ms {
        after.extend(["-t".to_string(), format!("{:.3}", (end - start) as f64 / 1000.0)]);
    }
    (before, after, (end - start).max(1))
}

fn strength(p: &ConvertParams) -> u8 {
    100 - p.video_quality.min(100)
}

/// Sides rounded down to even numbers: 4:2:0 video needs them.
const EVEN: &str = "scale=trunc(iw/2)*2:trunc(ih/2)*2";

/// Video in `target` from an FFmpeg-readable `input` (video, GIF, or a
/// concat list of frames when `concat`).
fn to_video(
    m: &Media,
    input: &Path,
    output: &Path,
    info: &MediaInfo,
    concat: bool,
    p: &ConvertParams,
    ctx: &JobContext,
) -> MoryResult<()> {
    let target = media::extension(output);
    let v = info.video.as_ref().ok_or_else(|| MoryError::Unsupported("no video stream".into()))?;
    let (mut before, after, duration) = range(p, info.duration_ms);
    if concat {
        before.extend(["-f", "concat", "-safe", "0"].iter().map(|s| s.to_string()));
    }
    let trimmed = !after.is_empty() || p.start_ms.unwrap_or(0) > 0;
    let copy_video = p.remux && !trimmed && !concat && video_fits(&target, &v.codec);
    let audio = info.audio.as_ref();
    let copy_audio = p.remux && !trimmed && audio.is_some_and(|a| audio_fits(&target, &a.codec));
    let mut maps = vec!["-map".to_string(), "0:v:0".to_string()];
    if audio.is_some() {
        maps.extend(["-map".to_string(), "0:a?".to_string()]);
    }
    let audio_args = match audio {
        None => vec!["-an".to_string()],
        Some(_) if copy_audio => vec!["-c:a".to_string(), "copy".to_string()],
        Some(_) => audio_encoder(&target, p.audio_kbps),
    };
    let mut base = maps;
    base.extend(after.iter().cloned());
    if concat {
        base.extend(["-fps_mode".to_string(), "vfr".to_string()]);
    }
    if copy_video {
        let mut args = base;
        args.extend(["-c:v".to_string(), "copy".to_string()]);
        args.extend(audio_args);
        return ffmpeg_run_with(&m.ffmpeg, &before, input, output, &args, duration, ctx);
    }
    // Formats with their own old codecs.
    let legacy: Option<Vec<&str>> = match target.as_str() {
        "wmv" => Some(vec!["-c:v", "wmv2", "-q:v", "3"]),
        "mpg" => Some(vec!["-c:v", "mpeg2video", "-q:v", "3"]),
        _ => None,
    };
    if let Some(legacy) = legacy {
        let mut args = base;
        args.extend(["-vf".to_string(), EVEN.to_string()]);
        args.extend(legacy.into_iter().map(str::to_string));
        args.extend(audio_args);
        return ffmpeg_run_with(&m.ffmpeg, &before, input, output, &args, duration, ctx);
    }
    let codec = if target == "webm" { VideoCodec::Vp9 } else { VideoCodec::H264 };
    let opts = AvOptions { cpu_only: p.cpu_only, ..Default::default() };
    encode(codec, p.cpu_only, ctx, |gpu| {
        let mut args = base.clone();
        args.extend(video_args(info, codec, gpu, strength(p), None, &target, &opts));
        args.extend(["-vf".to_string(), EVEN.to_string()]);
        args.extend(audio_args.iter().cloned());
        ffmpeg_run_with(&m.ffmpeg, &before, input, output, &args, duration, ctx)
    })?;
    Ok(())
}

fn to_audio(
    m: &Media,
    input: &Path,
    output: &Path,
    info: &MediaInfo,
    p: &ConvertParams,
    ctx: &JobContext,
) -> MoryResult<()> {
    let target = media::extension(output);
    let a = info.audio.as_ref().ok_or_else(|| MoryError::Unsupported("no sound in this file".into()))?;
    let (before, after, duration) = range(p, info.duration_ms);
    let mut args = vec!["-map".to_string(), "0:a:0".to_string(), "-vn".to_string()];
    args.extend(after.iter().cloned());
    if p.remux && after.is_empty() && before.is_empty() && audio_fits(&target, &a.codec) {
        args.extend(["-c:a".to_string(), "copy".to_string()]);
    } else {
        args.extend(audio_encoder(&target, p.audio_kbps));
    }
    ffmpeg_run_with(&m.ffmpeg, &before, input, output, &args, duration, ctx)
}

/// `scale=W:-2` when a width is asked for and smaller than the source.
fn scale(p: &ConvertParams, source_w: u32) -> String {
    match p.anim_width {
        w if w > 0 && w < source_w => format!("scale={w}:-2:flags=lanczos"),
        _ => "scale=iw:ih".into(),
    }
}

/// GIF with one palette for the whole clip (`palettegen` + `paletteuse`).
fn to_gif(
    m: &Media,
    input: &Path,
    output: &Path,
    info: &MediaInfo,
    p: &ConvertParams,
    ctx: &JobContext,
) -> MoryResult<()> {
    let v = info.video.as_ref().ok_or_else(|| MoryError::Unsupported("no video stream".into()))?;
    let (before, after, duration) = range(p, info.duration_ms);
    let dither = match p.gif_dither {
        GifDither::Sierra => "sierra2_4a",
        GifDither::Bayer => "bayer:bayer_scale=3",
        GifDither::FloydSteinberg => "floyd_steinberg",
        GifDither::None => "none",
    };
    let graph = format!(
        "fps={fps},{scale},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither={dither}:diff_mode=rectangle",
        fps = p.anim_fps.clamp(1.0, 50.0),
        scale = scale(p, v.width),
    );
    let mut args = vec!["-map".to_string(), "0:v:0".to_string()];
    args.extend(after);
    args.extend([
        "-vf".to_string(),
        graph,
        "-loop".to_string(),
        if p.loop_forever { "0" } else { "-1" }.to_string(),
    ]);
    ffmpeg_run_with(&m.ffmpeg, &before, input, output, &args, duration, ctx)
}

/// PNG frames of a video in `dir` (sorted), with a filter after the range.
fn extract(
    m: &Media,
    input: &Path,
    dir: &Path,
    filter: &str,
    info: &MediaInfo,
    p: &ConvertParams,
    ctx: &JobContext,
) -> MoryResult<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let (before, after, duration) = range(p, info.duration_ms);
    let mut args = vec!["-map".to_string(), "0:v:0".to_string()];
    args.extend(after);
    args.extend(["-vf".to_string(), filter.to_string(), "-fps_mode".to_string(), "vfr".to_string()]);
    args.extend(["-frames:v".to_string(), animation::MAX_FRAMES.to_string()]);
    ffmpeg_run_with(&m.ffmpeg, &before, input, &dir.join("%05d.png"), &args, duration, ctx)?;
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|f| f.extension().is_some_and(|e| e == "png"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(MoryError::InvalidParams("no frames in that range".into()));
    }
    Ok(files)
}

fn timed(files: &[PathBuf], delay_ms: u32) -> MoryResult<Vec<animation::Timed>> {
    files
        .iter()
        .map(|f| Ok(animation::Timed { image: crate::imageio::load_oriented(f)?.to_rgba8(), delay_ms }))
        .collect()
}

/// What the media engine does for `input` → `output`; the size of the
/// result for the name template.
pub fn convert(
    m: &Media,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<(u32, u32)> {
    let source = media::extension(input);
    let target = media::extension(output);
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("frame").to_string();
    let _ = fs::remove_dir_all(work);
    let result = (|| -> MoryResult<(u32, u32)> {
        // Animated WebP and zips of frames: FFmpeg reads them through a frame list.
        if (source == "webp" || source == "zip") && VIDEO_OUT.contains(&target.as_str()) {
            let frames = animation::load(input, p)?;
            let (w, h) = (frames[0].image.width(), frames[0].image.height());
            let list = animation::write_concat(&frames, &work.join("concat"), ctx)?;
            let total: u64 = frames.iter().map(|f| u64::from(f.delay_ms)).sum();
            let info = MediaInfo {
                container: "concat".into(),
                duration_ms: total,
                bytes: 0,
                bit_rate: None,
                video: Some(VideoStream {
                    codec: "png".into(),
                    width: w,
                    height: h,
                    rotation: 0,
                    fps: 1000.0 / f64::from(frames[0].delay_ms.max(1)),
                    pix_fmt: "rgba".into(),
                    bit_rate: None,
                }),
                audio: None,
            };
            let plain = ConvertParams { start_ms: None, end_ms: None, ..p.clone() };
            to_video(m, &list, output, &info, true, &plain, ctx)?;
            return Ok((w - w % 2, h - h % 2));
        }
        let info = probe(&m.ffprobe, input, ctx)?;
        let size = info.video.as_ref().map_or((0, 0), |v| (v.width, v.height));
        match target.as_str() {
            t if AUDIO_OUT.contains(&t) => to_audio(m, input, output, &info, p, ctx).map(|()| (0, 0)),
            t if VIDEO_OUT.contains(&t) => to_video(m, input, output, &info, false, p, ctx).map(|()| size),
            "gif" => {
                to_gif(m, input, output, &info, p, ctx)?;
                // Scaled by the filter: the file knows its size.
                let made = probe(&m.ffprobe, output, ctx)?;
                Ok(made.video.map_or((0, 0), |v| (v.width, v.height)))
            }
            "webp" => {
                let v =
                    info.video.as_ref().ok_or_else(|| MoryError::Unsupported("no video stream".into()))?;
                let fps = p.anim_fps.clamp(1.0, 50.0);
                let filter = format!("fps={fps},{}", scale(p, v.width));
                let files = extract(m, input, &work.join("frames"), &filter, &info, p, ctx)?;
                let frames = timed(&files, (1000.0 / fps).round() as u32)?;
                let dims = frames[0].image.dimensions();
                animation::write_webp(&frames, output, p, ctx)?;
                Ok(dims)
            }
            "zip" => {
                let filter = format!(r"select=not(mod(n\,{}))", p.every_nth.max(1));
                let files = extract(m, input, &work.join("frames"), &filter, &info, p, ctx)?;
                let frames = timed(&files, 100)?;
                let dims = frames[0].image.dimensions();
                animation::write_zip(&frames, &stem, output, ctx)?;
                Ok(dims)
            }
            other => Err(MoryError::Unsupported(other.to_string())),
        }
    })();
    let _ = fs::remove_dir_all(work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remux_only_where_the_container_takes_the_codec() {
        assert!(video_fits("mkv", "prores") && video_fits("mp4", "hevc") && video_fits("webm", "vp9"));
        assert!(!video_fits("webm", "h264") && !video_fits("avi", "h264") && !video_fits("wmv", "wmv2"));
        assert!(audio_fits("m4a", "aac") && audio_fits("ogg", "vorbis") && !audio_fits("mp3", "aac"));
    }

    #[test]
    fn range_seeks_before_the_input_and_cuts_after() {
        let p = ConvertParams { start_ms: Some(1500), end_ms: Some(4000), ..Default::default() };
        let (before, after, d) = range(&p, 10_000);
        assert_eq!(before, ["-ss", "1.500"]);
        assert_eq!(after, ["-t", "2.500"]);
        assert_eq!(d, 2500);
        let (before, after, d) = range(&ConvertParams::default(), 10_000);
        assert!(before.is_empty() && after.is_empty() && d == 10_000);
    }

    #[test]
    fn audio_codecs_per_target() {
        assert_eq!(audio_encoder("mp3", 192)[1], "libmp3lame");
        assert_eq!(audio_encoder("webm", 128)[1], "libopus");
        assert_eq!(audio_encoder("wav", 0), ["-c:a", "pcm_s16le"]);
        assert_eq!(audio_encoder("m4a", 999)[3], "320k");
    }
}
