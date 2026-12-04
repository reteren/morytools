//! Compress for video and audio (docs/tools/compress.md, "Видео и аудио"):
//! the same container and, where FFmpeg can write it, the same codec; the
//! strength slider maps to CRF / CQ and audio bit rates, or a size limit
//! picks the video bit rate. NVENC first, the CPU encoder when NVENC does not
//! open (old driver, no NVIDIA card). Metadata is dropped like for images,
//! and a result that is not smaller is `NoGain`.

use std::fs;
use std::path::Path;

use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::progress::parse_ffmpeg_progress;
use mory_sidecar::runner::{self, Stream};
use serde::{Deserialize, Serialize};

use super::probe::{probe, AudioStream, MediaInfo};
use crate::compress::{curve, CompressOutcome};

/// Containers Compress keeps (the rest need the Converter).
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "3gp"];
pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "ogg", "opus", "flac", "wav"];

/// Below this the picture falls apart; "fit into N MB" says so instead.
const MIN_VIDEO_KBPS: f64 = 150.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvOptions {
    /// Fit the whole file into this many megabytes (MiB): the video bit rate
    /// follows from the duration instead of the strength.
    #[serde(default)]
    pub target_mb: Option<f64>,
    /// Never use the graphics card.
    #[serde(default)]
    pub cpu_only: bool,
    /// Advanced mode (docs/tools/compress.md, "Продвинутый режим").
    #[serde(default)]
    pub preset: EncoderPreset,
    /// Video bit rate ceiling, kbit/s.
    #[serde(default)]
    pub max_kbps: Option<u32>,
    /// Frame rate limit; a slower source is left alone.
    #[serde(default)]
    pub fps: Option<f64>,
    #[serde(default)]
    pub audio: AudioMode,
    /// Audio bit rate for `AudioMode::Encode`, kbit/s; `None` = by strength.
    #[serde(default)]
    pub audio_kbps: Option<u32>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// 1 = mono, 2 = stereo.
    #[serde(default)]
    pub channels: Option<u8>,
}

/// Encoder speed against size: NVENC p3 / p5 / p7, x264 faster / medium / slow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EncoderPreset {
    Fast,
    #[default]
    Balanced,
    Slow,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioMode {
    /// Bit rate by strength, copied when that would not shrink it.
    #[default]
    Auto,
    Copy,
    /// Always re-encode (at `audio_kbps` when set).
    Encode,
    /// Video only: drop the sound.
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
    Vp8,
}

/// The macOS FFmpeg pack has SVT-AV1 in place of libaom.
const SVT_AV1: bool = cfg!(target_os = "macos");

/// A Mac encodes on VideoToolbox, the others on NVENC.
pub(crate) const VIDEOTOOLBOX: bool = cfg!(target_os = "macos");

impl VideoCodec {
    /// What we write for a source codec in a container. A codec FFmpeg cannot
    /// encode here (MPEG-4 Part 2, ProRes, …) becomes the container's usual
    /// one: the file keeps its format, which is what the user sees (Q1).
    pub(crate) fn pick(source: &str, ext: &str) -> Option<Self> {
        Some(match source {
            "h264" => Self::H264,
            "hevc" => Self::Hevc,
            "av1" => Self::Av1,
            "vp9" => Self::Vp9,
            "vp8" => Self::Vp8,
            _ if ext == "webm" => Self::Vp9,
            _ if ["mp4", "m4v", "mov", "mkv", "avi", "3gp"].contains(&ext) => Self::H264,
            _ => return None,
        })
    }

    pub(crate) fn gpu_encoder(self) -> Option<&'static str> {
        match self {
            Self::H264 if VIDEOTOOLBOX => Some("h264_videotoolbox"),
            Self::Hevc if VIDEOTOOLBOX => Some("hevc_videotoolbox"),
            // No Mac encodes AV1 in hardware through FFmpeg.
            Self::Av1 if VIDEOTOOLBOX => None,
            Self::H264 => Some("h264_nvenc"),
            Self::Hevc => Some("hevc_nvenc"),
            Self::Av1 => Some("av1_nvenc"),
            Self::Vp9 | Self::Vp8 => None,
        }
    }

    fn cpu_encoder(self) -> &'static str {
        match self {
            Self::H264 => "libx264",
            Self::Hevc => "libx265",
            Self::Av1 if SVT_AV1 => "libsvtav1",
            Self::Av1 => "libaom-av1",
            Self::Vp9 => "libvpx-vp9",
            Self::Vp8 => "libvpx",
        }
    }

    /// Quality level (CRF / CQ / VideoToolbox `-q:v`) for a strength.
    fn quality(self, strength: u8, gpu: bool) -> u32 {
        let points: &[(u8, f32)] = match (self, gpu) {
            // VideoToolbox counts the other way: 100 is the best. The q:v whose
            // SSIM reaches the CPU's CRF at the same strength, on grainy camera-like
            // video and on a screen recording, whichever needed more (CI 47319504913,
            // tools/mac-videotoolbox-quality.sh, D-121).
            (Self::H264, true) if VIDEOTOOLBOX => &[(0, 90.0), (40, 80.0), (100, 60.0)],
            (Self::Hevc, true) if VIDEOTOOLBOX => &[(0, 85.0), (40, 70.0), (100, 55.0)],
            (Self::H264, false) => &[(0, 18.0), (40, 24.0), (100, 32.0)],
            (Self::H264, true) => &[(0, 19.0), (40, 26.0), (100, 35.0)],
            (Self::Hevc, false) => &[(0, 22.0), (40, 28.0), (100, 36.0)],
            (Self::Hevc, true) => &[(0, 21.0), (40, 28.0), (100, 37.0)],
            (Self::Av1, false) => &[(0, 24.0), (40, 32.0), (100, 45.0)],
            (Self::Av1, true) => &[(0, 24.0), (40, 32.0), (100, 45.0)],
            (Self::Vp9 | Self::Vp8, _) => &[(0, 24.0), (40, 33.0), (100, 45.0)],
        };
        curve(strength, points).round() as u32
    }
}

/// How the audio is rewritten.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum AudioPlan {
    Copy,
    /// Encoder and its arguments.
    Encode(&'static str, Vec<String>),
}

/// Audio for a codec at a strength. `max_bps` (the source's rate) caps the
/// bit rate: re-encoding at a higher rate only adds bytes.
fn audio_plan(codec: &str, strength: u8, max_bps: Option<u64>, in_video: bool) -> AudioPlan {
    let kbps = |points: &[(u8, f32)]| {
        let want = curve(strength, points).round() as u64;
        match max_bps {
            Some(src) if src / 1000 <= want => None,
            _ => Some(want),
        }
    };
    let rate = |encoder: &'static str, k: Option<u64>| match k {
        Some(k) => AudioPlan::Encode(encoder, vec!["-b:a".into(), format!("{k}k")]),
        None => AudioPlan::Copy,
    };
    match codec {
        "aac" => rate("aac", kbps(&[(0, 192.0), (40, 128.0), (100, 64.0)])),
        "mp3" => rate("libmp3lame", kbps(&[(0, 192.0), (40, 128.0), (100, 64.0)])),
        "opus" => rate("libopus", kbps(&[(0, 128.0), (40, 96.0), (100, 40.0)])),
        "vorbis" => {
            let q = curve(strength, &[(0, 6.0), (40, 4.0), (100, 1.0)]).round();
            AudioPlan::Encode("libvorbis", vec!["-q:a".into(), format!("{q}")])
        }
        "flac" => AudioPlan::Encode("flac", vec!["-compression_level".into(), "12".into()]),
        // WAV: only a narrower sample format is possible without a new format.
        c if c.starts_with("pcm_") && !in_video => {
            if c == "pcm_s16le" || c == "pcm_u8" {
                AudioPlan::Copy
            } else {
                AudioPlan::Encode("pcm_s16le", vec![])
            }
        }
        _ => AudioPlan::Copy,
    }
}

/// The encoder that writes `codec` again, and whether it takes a bit rate.
pub(super) fn audio_encoder(codec: &str) -> Option<(&'static str, bool)> {
    Some(match codec {
        "aac" => ("aac", true),
        "mp3" => ("libmp3lame", true),
        "opus" => ("libopus", true),
        "vorbis" => ("libvorbis", true),
        "flac" => ("flac", false),
        c if c.starts_with("pcm_") => ("pcm_s16le", false),
        _ => return None,
    })
}

/// The audio plan after the advanced options; `None` drops the sound.
fn audio_choice(
    a: &AudioStream,
    strength: u8,
    opts: &AvOptions,
    in_video: bool,
) -> MoryResult<Option<AudioPlan>> {
    let reshape = opts.sample_rate.is_some() || opts.channels.is_some();
    let encode = |kbps: Option<u32>| -> MoryResult<AudioPlan> {
        let (encoder, rated) = audio_encoder(&a.codec)
            .ok_or_else(|| MoryError::Unsupported(format!("re-encoding {} audio", a.codec)))?;
        let mut args = Vec::new();
        if rated {
            let k = kbps
                .map(u64::from)
                .unwrap_or_else(|| curve(strength, &[(0, 192.0), (40, 128.0), (100, 64.0)]).round() as u64);
            args.extend(["-b:a".to_string(), format!("{k}k")]);
        }
        Ok(AudioPlan::Encode(encoder, args))
    };
    let mut plan = match opts.audio {
        AudioMode::Remove if in_video => return Ok(None),
        AudioMode::Remove => {
            return Err(MoryError::InvalidParams("an audio file cannot lose its sound".into()))
        }
        AudioMode::Copy => return Ok(Some(AudioPlan::Copy)),
        AudioMode::Encode => encode(opts.audio_kbps)?,
        AudioMode::Auto => match audio_plan(&a.codec, strength, a.bit_rate, in_video) {
            AudioPlan::Copy if reshape => encode(None)?,
            plan => plan,
        },
    };
    if let AudioPlan::Encode(_, args) = &mut plan {
        if let Some(rate) = opts.sample_rate {
            args.extend(["-ar".to_string(), rate.to_string()]);
        }
        if let Some(channels) = opts.channels {
            args.extend(["-ac".to_string(), channels.to_string()]);
        }
    }
    Ok(Some(plan))
}

/// 10-bit sources stay 10-bit where the encoder can; H.264 is 8-bit for players.
fn pix_fmt(codec: VideoCodec, source: &str, gpu: bool) -> &'static str {
    let deep = source.contains("10") || source.contains("12");
    match (codec, deep, gpu) {
        (VideoCodec::Hevc | VideoCodec::Av1, true, true) => "p010le",
        (VideoCodec::Hevc | VideoCodec::Av1 | VideoCodec::Vp9, true, false) => "yuv420p10le",
        _ => "yuv420p",
    }
}

/// Every stream of the source: the first video, all audio and, in MKV,
/// subtitles and attachments.
pub(super) fn source_maps(ext: &str, audio: bool) -> Vec<String> {
    let mut a = vec!["-map".to_string(), "0:v:0".to_string()];
    if audio {
        a.extend(["-map".to_string(), "0:a?".to_string()]);
    }
    if ext == "mkv" {
        a.extend(["-map", "0:s?", "-map", "0:t?", "-c:s", "copy"].iter().map(|s| s.to_string()));
    }
    a
}

/// The video encoder arguments for one attempt. `video_kbps` is a target
/// bit rate ("fit into N MB"); without it the quality follows `strength`.
pub(crate) fn video_args(
    info: &MediaInfo,
    codec: VideoCodec,
    gpu: bool,
    strength: u8,
    video_kbps: Option<u64>,
    ext: &str,
    opts: &AvOptions,
) -> Vec<String> {
    let v = info.video.as_ref().expect("video");
    let mut a: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    let encoder = if gpu { codec.gpu_encoder().expect("gpu encoder") } else { codec.cpu_encoder() };
    push(&["-c:v", encoder, "-pix_fmt", pix_fmt(codec, &v.pix_fmt, gpu)]);
    let q = codec.quality(strength, gpu).to_string();
    let ceiling = opts.max_kbps.map(u64::from);
    // A target rate: peaks up to 1.5x, never over the ceiling.
    let rated = |k: u64| {
        let k = ceiling.map_or(k, |c| k.min(c));
        let max = ceiling.map_or(k * 3 / 2, |c| (k * 3 / 2).min(c));
        [format!("{k}k"), format!("{max}k"), format!("{}k", k * 2)]
    };
    let capped = ceiling.map(|c| [format!("{c}k"), format!("{}k", c * 2)]);
    if gpu && VIDEOTOOLBOX {
        // Hardware only: without it the CPU encoders are better than Apple's.
        push(&["-allow_sw", "0"]);
        match video_kbps {
            None => {
                push(&["-q:v", &q]);
                if let Some([max, buf]) = &capped {
                    push(&["-maxrate", max, "-bufsize", buf]);
                }
            }
            Some(k) => {
                let [b, max, buf] = rated(k);
                push(&["-b:v", &b, "-maxrate", &max, "-bufsize", &buf]);
            }
        }
    } else if gpu {
        let preset = match opts.preset {
            EncoderPreset::Fast => "p3",
            EncoderPreset::Balanced => "p5",
            EncoderPreset::Slow => "p7",
        };
        push(&["-preset", preset, "-tune", "hq", "-rc", "vbr"]);
        match video_kbps {
            None => {
                push(&["-cq", &q, "-b:v", "0"]);
                if let Some([max, buf]) = &capped {
                    push(&["-maxrate", max, "-bufsize", buf]);
                }
            }
            Some(k) => {
                let [b, max, buf] = rated(k);
                push(&["-multipass", "fullres", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf]);
            }
        }
    } else {
        let (x26x, aom, vpx) = match opts.preset {
            EncoderPreset::Fast => ("faster", "8", "4"),
            EncoderPreset::Balanced => ("medium", "6", "2"),
            EncoderPreset::Slow => ("slow", "4", "1"),
        };
        match codec {
            VideoCodec::H264 | VideoCodec::Hevc => push(&["-preset", x26x]),
            // SVT's presets 8, 6 and 4 are as far apart as libaom's.
            VideoCodec::Av1 if SVT_AV1 => push(&["-preset", aom]),
            VideoCodec::Av1 => push(&["-cpu-used", aom, "-row-mt", "1"]),
            VideoCodec::Vp9 | VideoCodec::Vp8 => {
                push(&["-deadline", "good", "-cpu-used", vpx, "-row-mt", "1"])
            }
        }
        match video_kbps {
            None => {
                push(&["-crf", &q]);
                match &capped {
                    Some([max, buf]) => push(&["-maxrate", max, "-bufsize", buf]),
                    None if matches!(codec, VideoCodec::Vp9 | VideoCodec::Vp8 | VideoCodec::Av1) => {
                        push(&["-b:v", "0"])
                    }
                    None => {}
                }
            }
            Some(k) => {
                let [b, max, buf] = rated(k);
                push(&["-b:v", &b]);
                // SVT-AV1 takes a ceiling only together with a CRF.
                if !(codec == VideoCodec::Av1 && SVT_AV1) {
                    push(&["-maxrate", &max, "-bufsize", &buf]);
                }
            }
        }
        if codec == VideoCodec::Hevc {
            push(&["-x265-params", "log-level=error"]);
        }
    }
    if codec == VideoCodec::Hevc && ["mp4", "m4v", "mov"].contains(&ext) {
        // Apple players want the hvc1 tag.
        push(&["-tag:v", "hvc1"]);
    }
    a
}

pub(super) fn audio_args(plan: &AudioPlan) -> Vec<String> {
    match plan {
        AudioPlan::Copy => vec!["-c:a".into(), "copy".into()],
        AudioPlan::Encode(encoder, extra) => {
            let mut a = vec!["-c:a".to_string(), encoder.to_string()];
            a.extend(extra.iter().cloned());
            a
        }
    }
}

/// Bits per second the audio will take, for the size budget.
fn audio_bps(plan: &AudioPlan, info: &MediaInfo) -> u64 {
    let source = info.audio.as_ref().and_then(|a| a.bit_rate).unwrap_or(128_000);
    match plan {
        AudioPlan::Copy => source,
        AudioPlan::Encode(_, extra) => extra
            .iter()
            .position(|s| s == "-b:a")
            .and_then(|i| extra.get(i + 1))
            .and_then(|k| k.trim_end_matches('k').parse::<u64>().ok())
            .map(|k| k * 1000)
            .unwrap_or(source),
    }
}

/// Video kbit/s that fits `target_mb` (with 5 % for the container and the encoder overshooting).
fn budget_kbps(target_mb: f64, duration_ms: u64, audio_bps: u64) -> MoryResult<u64> {
    if !(target_mb.is_finite() && target_mb > 0.0) || duration_ms == 0 {
        return Err(MoryError::InvalidParams("size limit needs a positive size and a known duration".into()));
    }
    let seconds = duration_ms as f64 / 1000.0;
    let total_bps = target_mb * 1024.0 * 1024.0 * 8.0 * 0.95 / seconds;
    let video_kbps = (total_bps - audio_bps as f64) / 1000.0;
    if video_kbps < MIN_VIDEO_KBPS {
        return Err(MoryError::InvalidParams(format!(
            "{target_mb} MB is too small for {seconds:.0} s of video"
        )));
    }
    Ok(video_kbps.floor() as u64)
}

pub(super) fn ffmpeg_run(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    args: &[String],
    info: &MediaInfo,
    ctx: &JobContext,
) -> MoryResult<()> {
    ffmpeg_run_with(ffmpeg, &[], input, output, args, info.duration_ms, ctx)
}

/// `before_input` goes in front of `-i` (input seeking); `duration_ms` is
/// the length of the result, for the progress bar.
pub(crate) fn ffmpeg_run_with(
    ffmpeg: &Path,
    before_input: &[String],
    input: &Path,
    output: &Path,
    args: &[String],
    duration_ms: u64,
    ctx: &JobContext,
) -> MoryResult<()> {
    let mut all: Vec<String> =
        ["-hide_banner", "-nostdin", "-y", "-progress", "pipe:1", "-nostats", "-loglevel", "error"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    all.extend(before_input.iter().cloned());
    all.push("-i".into());
    all.push(input.to_string_lossy().into_owned());
    all.extend(args.iter().cloned());
    all.extend(["-map_metadata".into(), "-1".into()]);
    if ["mp4", "m4v", "mov", "m4a", "3gp"].contains(&media::extension(output).as_str()) {
        all.extend(["-movflags".into(), "+faststart".into()]);
    }
    all.push(output.to_string_lossy().into_owned());
    let duration_us = duration_ms * 1000;
    runner::run(ffmpeg, &all, ctx, |stream, line| {
        if stream == Stream::Stdout {
            parse_ffmpeg_progress(line, duration_us).map(|f| 0.02 + 0.95 * f)
        } else {
            None
        }
    })?;
    Ok(())
}

/// Compresses a video or audio file into `output` (same extension).
pub fn run(
    ffmpeg: &Path,
    ffprobe: &Path,
    input: &Path,
    output: &Path,
    strength: u8,
    opts: &AvOptions,
    ctx: &JobContext,
) -> MoryResult<CompressOutcome> {
    ctx.check()?;
    let ext = media::extension(input);
    if input == output || media::extension(output) != ext {
        return Err(MoryError::InvalidParams(
            "output must be a different path with the same extension".into(),
        ));
    }
    if strength > 100 {
        return Err(MoryError::InvalidParams("strength must be between 0 and 100".into()));
    }
    let info = probe(ffprobe, input, ctx)?;
    let original_bytes = fs::metadata(input)?.len();
    ctx.progress(0.02);

    let result = if VIDEO_EXTENSIONS.contains(&ext.as_str()) && info.video.is_some() {
        compress_video(ffmpeg, input, output, &info, &ext, strength, opts, ctx)
    } else if AUDIO_EXTENSIONS.contains(&ext.as_str()) && info.audio.is_some() {
        compress_audio(ffmpeg, input, output, &info, strength, opts, ctx)
    } else {
        Err(MoryError::Unsupported(ext.clone()))
    };
    if let Err(e) = result {
        let _ = fs::remove_file(output);
        return Err(e);
    }
    let bytes = fs::metadata(output)?.len();
    if bytes >= original_bytes {
        let _ = fs::remove_file(output);
        return Err(MoryError::NoGain);
    }
    ctx.progress(1.0);
    let (width, height) = info.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    Ok(CompressOutcome { width, height, bytes, original_bytes })
}

#[allow(clippy::too_many_arguments)]
fn compress_video(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    info: &MediaInfo,
    ext: &str,
    strength: u8,
    opts: &AvOptions,
    ctx: &JobContext,
) -> MoryResult<()> {
    let v = info.video.as_ref().expect("video");
    let codec = VideoCodec::pick(&v.codec, ext)
        .ok_or_else(|| MoryError::Unsupported(format!("{} video", v.codec)))?;
    let audio = match &info.audio {
        Some(a) => audio_choice(a, strength, opts, true)?,
        None => None,
    };
    let kbps = match opts.target_mb {
        Some(mb) => {
            Some(budget_kbps(mb, info.duration_ms, audio.as_ref().map_or(0, |p| audio_bps(p, info)))?)
        }
        None => None,
    };
    let fps = opts.fps.filter(|f| f.is_finite() && *f > 0.0 && *f < v.fps - 0.01);
    let attempt = |gpu: bool, kbps: Option<u64>| {
        let mut args = source_maps(ext, audio.is_some());
        args.extend(video_args(info, codec, gpu, strength, kbps, ext, opts));
        if let Some(f) = fps {
            args.extend(["-vf".into(), format!("fps={f}")]);
        }
        if let Some(plan) = &audio {
            args.extend(audio_args(plan));
        }
        ffmpeg_run(ffmpeg, input, output, &args, info, ctx)
    };
    // Compress is about the size: at the CPU's quality VideoToolbox writes files
    // 1.5 to 13 times bigger (D-121), so on a Mac Compress always uses the CPU.
    let gpu = encode(codec, opts.cpu_only || VIDEOTOOLBOX, ctx, |gpu| attempt(gpu, kbps))?;
    // A size limit is a promise: encoders overshoot a little, more on short
    // clips, so a file that did not fit is encoded again with less.
    if let (Some(mb), Some(mut k)) = (opts.target_mb, kbps) {
        let limit = (mb * 1024.0 * 1024.0) as u64;
        for _ in 0..FIT_RETRIES {
            let size = fs::metadata(output)?.len();
            if size <= limit {
                return Ok(());
            }
            k = shrink_kbps(k, size, limit)?;
            ctx.progress(0.02);
            attempt(gpu, Some(k))?;
        }
        if fs::metadata(output)?.len() > limit {
            return Err(MoryError::InvalidParams(format!("could not fit the video into {mb} MB")));
        }
    }
    Ok(())
}

/// Runs `attempt` on the hardware encoder when the codec has one, and again
/// on the CPU when it does not open. Returns whether the GPU did the work.
pub(crate) fn encode(
    codec: VideoCodec,
    cpu_only: bool,
    ctx: &JobContext,
    attempt: impl Fn(bool) -> MoryResult<()>,
) -> MoryResult<bool> {
    if cpu_only || codec.gpu_encoder().is_none() {
        attempt(false)?;
        return Ok(false);
    }
    match attempt(true) {
        Ok(()) => Ok(true),
        Err(MoryError::Cancelled) => Err(MoryError::Cancelled),
        Err(e) => {
            tracing::warn!("the hardware encoder failed, falling back to the CPU: {e}");
            ctx.progress(0.02);
            attempt(false)?;
            Ok(false)
        }
    }
}

/// Re-encodes allowed after the first try when the file is over the limit.
const FIT_RETRIES: usize = 3;

/// The next video bit rate when the last one gave `size` bytes over `limit`:
/// scaled by the overshoot and 5 % lower again.
fn shrink_kbps(kbps: u64, size: u64, limit: u64) -> MoryResult<u64> {
    let next = (kbps as f64 * limit as f64 / size as f64 * 0.95).floor() as u64;
    if (next as f64) < MIN_VIDEO_KBPS {
        return Err(MoryError::InvalidParams("the size limit is too small for this video".into()));
    }
    Ok(next)
}

fn compress_audio(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    info: &MediaInfo,
    strength: u8,
    opts: &AvOptions,
    ctx: &JobContext,
) -> MoryResult<()> {
    let a = info.audio.as_ref().expect("audio");
    let mut plan = audio_choice(a, strength, opts, false)?.expect("audio files keep their sound");
    if let (Some(mb), AudioPlan::Encode(encoder, extra)) = (opts.target_mb, &plan) {
        // A size limit on audio: the bit rate that fits, never above the plan's.
        if info.duration_ms == 0 {
            return Err(MoryError::InvalidParams("size limit needs a known duration".into()));
        }
        let fit =
            (mb * 1024.0 * 1024.0 * 8.0 * 0.95 / (info.duration_ms as f64 / 1000.0) / 1000.0).floor() as u64;
        let planned = audio_bps(&plan, info) / 1000;
        if ["aac", "libmp3lame", "libopus"].contains(encoder) && fit < planned {
            if fit < 24 {
                return Err(MoryError::InvalidParams(format!("{mb} MB is too small for this audio")));
            }
            // Keep -ar / -ac, replace the rate.
            let mut args: Vec<String> = vec!["-b:a".into(), format!("{fit}k")];
            for pair in extra.chunks(2) {
                if pair[0] != "-b:a" {
                    args.extend(pair.iter().cloned());
                }
            }
            plan = AudioPlan::Encode(encoder, args);
        }
    }
    if plan == AudioPlan::Copy {
        return Err(MoryError::NoGain);
    }
    // Cover art and other streams ride along untouched.
    let mut args: Vec<String> =
        ["-map", "0:a:0", "-map", "0:v?", "-c:v", "copy"].iter().map(|s| s.to_string()).collect();
    args.extend(audio_args(&plan));
    ffmpeg_run(ffmpeg, input, output, &args, info, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::av::probe::VideoStream;

    fn info(codec: &str, pix: &str, audio: Option<(&str, u64)>) -> MediaInfo {
        MediaInfo {
            container: "mov,mp4".into(),
            duration_ms: 60_000,
            bytes: 50_000_000,
            bit_rate: Some(6_000_000),
            video: Some(VideoStream {
                codec: codec.into(),
                width: 1920,
                height: 1080,
                rotation: 0,
                fps: 30.0,
                pix_fmt: pix.into(),
                bit_rate: Some(5_800_000),
            }),
            audio: audio.map(|(c, b)| AudioStream {
                codec: c.into(),
                sample_rate: 48_000,
                channels: 2,
                bit_rate: Some(b),
            }),
        }
    }

    fn has(args: &[String], pair: [&str; 2]) -> bool {
        args.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1])
    }

    #[test]
    fn codec_stays_or_falls_back_to_the_containers_own() {
        assert_eq!(VideoCodec::pick("hevc", "mp4"), Some(VideoCodec::Hevc));
        assert_eq!(VideoCodec::pick("mpeg4", "avi"), Some(VideoCodec::H264));
        assert_eq!(VideoCodec::pick("vp8", "webm"), Some(VideoCodec::Vp8));
        assert_eq!(VideoCodec::pick("theora", "webm"), Some(VideoCodec::Vp9));
        assert_eq!(VideoCodec::pick("wmv2", "wmv"), None);
    }

    #[test]
    fn quality_mode_uses_cq_on_gpu_and_crf_on_cpu() {
        let i = info("h264", "yuv420p", Some(("aac", 192_000)));
        let o = AvOptions::default();
        let gpu = video_args(&i, VideoCodec::H264, true, 40, None, "mp4", &o);
        if VIDEOTOOLBOX {
            assert!(has(&gpu, ["-c:v", "h264_videotoolbox"]) && has(&gpu, ["-q:v", "80"]));
            assert!(VideoCodec::Av1.gpu_encoder().is_none());
        } else {
            assert!(has(&gpu, ["-c:v", "h264_nvenc"]) && has(&gpu, ["-cq", "26"]));
        }
        let cpu = video_args(&i, VideoCodec::H264, false, 40, None, "mp4", &o);
        assert!(has(&cpu, ["-c:v", "libx264"]) && has(&cpu, ["-crf", "24"]));
        let hevc = video_args(&info("hevc", "yuv420p10le", None), VideoCodec::Hevc, true, 0, None, "mov", &o);
        assert!(has(&hevc, ["-pix_fmt", "p010le"]) && has(&hevc, ["-tag:v", "hvc1"]));
    }

    #[test]
    fn advanced_preset_and_ceiling() {
        let i = info("h264", "yuv420p", None);
        let o = AvOptions { preset: EncoderPreset::Slow, max_kbps: Some(2000), ..Default::default() };
        let gpu = video_args(&i, VideoCodec::H264, true, 40, None, "mp4", &o);
        assert!((VIDEOTOOLBOX || has(&gpu, ["-preset", "p7"])) && has(&gpu, ["-maxrate", "2000k"]));
        let cpu = video_args(&i, VideoCodec::H264, false, 40, Some(3000), "mp4", &o);
        assert!(
            has(&cpu, ["-preset", "slow"])
                && has(&cpu, ["-b:v", "2000k"])
                && has(&cpu, ["-maxrate", "2000k"])
        );
    }

    #[test]
    fn audio_modes() {
        let a = AudioStream { codec: "aac".into(), sample_rate: 48_000, channels: 2, bit_rate: Some(96_000) };
        let o = |audio, rate, ch| AvOptions { audio, sample_rate: rate, channels: ch, ..Default::default() };
        assert_eq!(audio_choice(&a, 40, &o(AudioMode::Remove, None, None), true).unwrap(), None);
        assert!(audio_choice(&a, 40, &o(AudioMode::Remove, None, None), false).is_err());
        // Auto would copy 96k, but mono needs a new encode.
        let plan = audio_choice(&a, 40, &o(AudioMode::Auto, Some(44_100), Some(1)), true).unwrap().unwrap();
        let AudioPlan::Encode("aac", args) = plan else { panic!("{plan:?}") };
        assert!(has(&args, ["-ar", "44100"]) && has(&args, ["-ac", "1"]) && has(&args, ["-b:a", "128k"]));
        let flac = AudioStream { codec: "flac".into(), ..a };
        let plan = audio_choice(&flac, 40, &o(AudioMode::Encode, None, None), false).unwrap().unwrap();
        assert_eq!(plan, AudioPlan::Encode("flac", vec![]));
    }

    #[test]
    fn audio_never_goes_above_the_source_rate() {
        assert_eq!(audio_plan("aac", 40, Some(96_000), true), AudioPlan::Copy);
        assert_eq!(
            audio_plan("aac", 40, Some(256_000), true),
            AudioPlan::Encode("aac", vec!["-b:a".into(), "128k".into()])
        );
        assert_eq!(audio_plan("pcm_s24le", 40, None, false), AudioPlan::Encode("pcm_s16le", vec![]));
        assert_eq!(audio_plan("pcm_s16le", 40, None, false), AudioPlan::Copy);
        assert_eq!(audio_plan("pcm_s16le", 40, None, true), AudioPlan::Copy);
    }

    #[test]
    fn overshoot_shrinks_the_rate() {
        // 10 % over: next rate ≈ 1000 / 1.1 × 0.95.
        assert_eq!(shrink_kbps(1000, 1_100_000, 1_000_000).unwrap(), 863);
        assert!(shrink_kbps(160, 2_000_000, 1_000_000).is_err());
    }

    #[test]
    fn size_limit_budget() {
        // 10 MiB in 60 s, 5 % spare, 128 kbit/s audio: ≈ 1.2 Mbit/s of video.
        let k = budget_kbps(10.0, 60_000, 128_000).unwrap();
        assert!((1190..1210).contains(&k), "{k}");
        assert!(budget_kbps(1.0, 600_000, 128_000).is_err());
        assert!(budget_kbps(10.0, 0, 0).is_err());
    }
}
