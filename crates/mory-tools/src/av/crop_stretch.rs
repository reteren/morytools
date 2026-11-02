//! Crop & Stretch for video and audio (docs/tools/crop-stretch.md): the
//! picture is cropped and scaled, each track is trimmed and sped up or slowed
//! down on its own, either track can be dropped. A changed track is
//! re-encoded with the source codec at a high quality (NVENC first, the CPU
//! when it does not open); an untouched one is copied. A track may be cut
//! into pieces: each piece has its own speed, may play backwards and (sound)
//! have its own volume; the pieces are joined in order with `concat`.
//!
//! 4:2:0 video needs even sides, so the picture is rounded down to even numbers.

use std::fs;
use std::path::Path;

use mory_core::{media, JobContext, MoryError, MoryResult};

use super::compress::{
    audio_encoder, encode, ffmpeg_run_with, video_args, AvOptions, VideoCodec, AUDIO_EXTENSIONS,
    VIDEO_EXTENSIONS,
};
use super::probe::{probe, MediaInfo};
use crate::crop_stretch::{
    validate_params, validate_rect, CropRect, CropStretchOutcome, CropStretchParams, LengthFit, OutputSize,
    Piece, ResampleFilter, TimeEdit,
};

/// Strength 0 of Compress: CRF 18 / CQ 19, visually the same picture.
const QUALITY_STRENGTH: u8 = 0;

/// Rounds a size down to even sides (at least 2 px): yuv420p wants them.
pub fn even(size: OutputSize) -> OutputSize {
    OutputSize { width: (size.width & !1).max(2), height: (size.height & !1).max(2) }
}

fn scale_flags(filter: ResampleFilter) -> &'static str {
    match filter {
        ResampleFilter::Lanczos => "lanczos",
        ResampleFilter::Bicubic => "bicubic",
        ResampleFilter::Bilinear => "bilinear",
        ResampleFilter::Nearest => "neighbor",
    }
}

/// The crop / scale filters and the result size for a source of `width` ×
/// `height` (as displayed: FFmpeg rotates the frames before the filters).
/// `None` when the picture stays as it is.
fn geometry(p: &CropStretchParams, width: u32, height: u32) -> MoryResult<(Option<String>, OutputSize)> {
    let mut rect = validate_rect(p.crop, width, height)?;
    let size = match p.output {
        Some(size) => even(size),
        None => {
            // No stretch asked: drop the odd column / row instead of resampling.
            let size = even(OutputSize { width: rect.width, height: rect.height });
            if size.width > rect.width || size.height > rect.height {
                return Err(MoryError::CropEmpty);
            }
            rect = CropRect { width: size.width, height: size.height, ..rect };
            size
        }
    };
    let mut chain = Vec::new();
    if rect != (CropRect { x: 0, y: 0, width, height }) {
        chain.push(format!("crop={}:{}:{}:{}", rect.width, rect.height, rect.x, rect.y));
    }
    if size.width != rect.width || size.height != rect.height {
        // setsar=1: a stretch is meant literally, players must not undo it.
        chain.push(format!("scale={}:{}:flags={},setsar=1", size.width, size.height, scale_flags(p.filter)));
    }
    Ok(((!chain.is_empty()).then(|| chain.join(",")), size))
}

/// One piece of a track, in milliseconds of the source.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Clip {
    start: u64,
    end: u64,
    speed: f64,
    reverse: bool,
    volume: f64,
}

impl Clip {
    /// Output length, ms.
    fn length(&self) -> f64 {
        (self.end - self.start) as f64 / self.speed
    }
}

/// A track: its pieces in play order, and the source length.
#[derive(Debug, Clone, PartialEq)]
struct Track {
    clips: Vec<Clip>,
    total: u64,
}

fn check_speed(speed: f64) -> MoryResult<()> {
    if !speed.is_finite() || !(0.25..=4.0).contains(&speed) {
        return Err(MoryError::InvalidParams("speed must be between 0.25 and 4".into()));
    }
    Ok(())
}

impl Track {
    fn new(edit: &TimeEdit, total: u64) -> MoryResult<Self> {
        if edit.pieces.is_empty() {
            check_speed(edit.speed)?;
            let start = edit.start_ms.unwrap_or(0);
            let end = edit.end_ms.map_or(total, |e| e.min(total));
            if end <= start {
                return Err(MoryError::InvalidParams("the end must be after the start".into()));
            }
            let clip = Clip { start, end, speed: edit.speed, reverse: false, volume: 1.0 };
            return Ok(Self { clips: vec![clip], total });
        }
        let clips = edit
            .pieces
            .iter()
            .map(|p: &Piece| {
                check_speed(p.speed)?;
                if !p.volume.is_finite() || !(0.0..=2.0).contains(&p.volume) {
                    return Err(MoryError::InvalidParams("volume must be between 0 and 2".into()));
                }
                let end = p.end_ms.min(total);
                if end <= p.start_ms {
                    return Err(MoryError::InvalidParams("a piece must end after it starts".into()));
                }
                Ok(Clip { start: p.start_ms, end, speed: p.speed, reverse: p.reverse, volume: p.volume })
            })
            .collect::<MoryResult<Vec<_>>>()?;
        Ok(Self { clips, total })
    }

    fn single(&self) -> Option<&Clip> {
        match self.clips.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    /// One piece that does not cover the whole source.
    fn trimmed(&self) -> bool {
        self.single().is_some_and(|c| c.start > 0 || c.end < self.total)
    }

    /// Anything other than the source as it is.
    fn changed(&self) -> bool {
        match self.single() {
            Some(c) => self.trimmed() || c.speed != 1.0 || c.reverse || c.volume != 1.0,
            None => true,
        }
    }

    /// Output length, ms.
    fn length(&self) -> f64 {
        self.clips.iter().map(Clip::length).sum()
    }
}

fn seconds(ms: f64) -> String {
    format!("{:.3}", ms / 1000.0)
}

/// `atempo` takes 0.5–2 per instance (more is lossy), so larger changes chain.
fn atempo(mut factor: f64) -> Vec<String> {
    let mut chain = Vec::new();
    while factor > 2.0 {
        chain.push("atempo=2".to_string());
        factor /= 2.0;
    }
    while factor < 0.5 {
        chain.push("atempo=0.5".to_string());
        factor /= 0.5;
    }
    if (factor - 1.0).abs() > 1e-6 {
        let factor = format!("{factor:.6}");
        chain.push(format!("atempo={}", factor.trim_end_matches('0').trim_end_matches('.')));
    }
    chain
}

/// What the filters do to each track; built once, used per attempt.
#[derive(Debug, Default, PartialEq)]
struct Graph {
    /// `-filter_complex` chains, labelled `[v]` and `[a]`.
    video: Option<String>,
    audio: Option<String>,
    /// Output length, ms.
    length: f64,
    /// `-t`: cut the output (shortest track wins).
    limit: Option<f64>,
}

/// One piece of the picture: cut, maybe reversed, retimed.
fn video_clip(c: &Clip, total: u64, fps: f64, alone: bool) -> Vec<String> {
    let mut chain = Vec::new();
    if !alone || c.start > 0 || c.end < total {
        chain.push(format!("trim=start={}:end={}", seconds(c.start as f64), seconds(c.end as f64)));
    }
    if c.reverse {
        chain.push("reverse".to_string());
    }
    if !alone || !chain.is_empty() || c.speed != 1.0 {
        chain.push(format!("setpts=(PTS-STARTPTS)/{}", c.speed));
        if c.speed != 1.0 && fps > 0.0 {
            // A new speed would scale the frame rate too; keep the source's.
            chain.push(format!("fps={fps}"));
        }
    }
    chain
}

/// One piece of the sound: cut, maybe reversed, retimed (`factor` on top of
/// its speed, for "stretch the audio to the video"), at its volume.
fn audio_clip(c: &Clip, total: u64, factor: f64, record: bool, sample_rate: u32, alone: bool) -> Vec<String> {
    let mut chain = Vec::new();
    if !alone || c.start > 0 || c.end < total {
        chain.push(format!("atrim=start={}:end={}", seconds(c.start as f64), seconds(c.end as f64)));
        chain.push("asetpts=PTS-STARTPTS".to_string());
    }
    if c.reverse {
        chain.push("areverse".to_string());
    }
    let speed = c.speed * factor;
    if (speed - 1.0).abs() > 1e-6 {
        if record {
            let rate = (sample_rate as f64 * speed).round() as u64;
            chain.push(format!("asetrate={rate},aresample={sample_rate}"));
        } else {
            chain.extend(atempo(speed));
        }
    }
    if (c.volume - 1.0).abs() > 1e-6 {
        chain.push(format!("volume={:.3}", c.volume));
    }
    chain
}

/// `[0:<input>]` through `clip` per piece, joined, then `tail`, as `[<out>]`.
fn track_chain(
    input: &str,
    out: &str,
    chains: Vec<Vec<String>>,
    tail: Vec<String>,
    audio: bool,
) -> Option<String> {
    if let [one] = chains.as_slice() {
        let all: Vec<&String> = one.iter().chain(&tail).collect();
        if all.is_empty() {
            return None;
        }
        let joined: Vec<&str> = all.iter().map(|s| s.as_str()).collect();
        return Some(format!("[{input}]{}[{out}]", joined.join(",")));
    }
    let n = chains.len();
    let tag = if audio { "a" } else { "v" };
    let split = if audio { "asplit" } else { "split" };
    let mut parts =
        vec![format!("[{input}]{split}={n}{}", (0..n).map(|i| format!("[{tag}s{i}]")).collect::<String>())];
    for (i, chain) in chains.iter().enumerate() {
        parts.push(format!("[{tag}s{i}]{}[{tag}c{i}]", chain.join(",")));
    }
    let concat = format!("concat=n={n}:v={}:a={}", u8::from(!audio), u8::from(audio));
    let mut joined = vec![concat];
    joined.extend(tail);
    parts.push(format!(
        "{}{}[{out}]",
        (0..n).map(|i| format!("[{tag}c{i}]")).collect::<String>(),
        joined.join(",")
    ));
    Some(parts.join(";"))
}

#[allow(clippy::too_many_arguments)]
fn graph(
    picture: Option<&str>,
    fps: f64,
    sample_rate: u32,
    video: Option<&Track>,
    audio: Option<&Track>,
    record: bool,
    fit: LengthFit,
) -> Graph {
    let mut g = Graph::default();
    let mut v_tail: Vec<String> = Vec::new();
    let mut a_tail: Vec<String> = Vec::new();
    let v_len = video.map(Track::length);
    let mut a_factor = 1.0;
    let mut a_len = audio.map(Track::length);

    if let (Some(vl), Some(al)) = (v_len, a_len) {
        if (vl - al).abs() > 1.0 {
            match fit {
                LengthFit::Stretch => {
                    a_factor = al / vl;
                    a_len = Some(vl);
                }
                LengthFit::Shortest => g.limit = Some(vl.min(al)),
                LengthFit::Pad if al < vl => a_tail.push(format!("apad=whole_dur={}", seconds(vl))),
                LengthFit::Pad => {
                    v_tail.push(format!("tpad=stop_mode=clone:stop_duration={}", seconds(al - vl)))
                }
            }
        }
    }

    if let Some(track) = video {
        let alone = track.clips.len() == 1;
        let chains = track.clips.iter().map(|c| video_clip(c, track.total, fps, alone)).collect();
        let mut tail: Vec<String> = picture.map(str::to_string).into_iter().collect();
        tail.append(&mut v_tail);
        g.video = track_chain("0:v:0", "v", chains, tail, false);
    }

    if let Some(track) = audio {
        let alone = track.clips.len() == 1;
        let chains = track
            .clips
            .iter()
            .map(|c| audio_clip(c, track.total, a_factor, record, sample_rate, alone))
            .collect();
        g.audio = track_chain("0:a:0", "a", chains, a_tail, true);
    }

    g.length = [v_len, a_len].into_iter().flatten().fold(0.0, f64::max);
    if let Some(limit) = g.limit {
        g.length = limit;
    }
    g
}

/// A high-quality encode of the source's audio codec, or the container's usual one.
fn audio_hq(info: &MediaInfo, ext: &str) -> Vec<String> {
    let a = info.audio.as_ref().expect("audio");
    let (encoder, rated) = audio_encoder(&a.codec).unwrap_or(match ext {
        "webm" | "opus" => ("libopus", true),
        "ogg" => ("libvorbis", true),
        "avi" | "mp3" => ("libmp3lame", true),
        "wav" => ("pcm_s16le", false),
        "flac" => ("flac", false),
        _ => ("aac", true),
    });
    let mut args = vec!["-c:a".to_string(), encoder.to_string()];
    if rated {
        let kbps = a.bit_rate.map_or(192, |b| (b / 1000).clamp(96, 320));
        args.extend(["-b:a".to_string(), format!("{kbps}k")]);
    }
    if encoder == "pcm_s16le" && a.codec.starts_with("pcm_") {
        // WAV keeps its sample format.
        args[1] = a.codec.clone();
    }
    args
}

/// Crops, stretches, trims and speeds up a video or audio file into `output` (same extension).
pub fn run(
    ffmpeg: &Path,
    ffprobe: &Path,
    input: &Path,
    output: &Path,
    p: &CropStretchParams,
    cpu_only: bool,
    ctx: &JobContext,
) -> MoryResult<CropStretchOutcome> {
    ctx.check()?;
    validate_params(p)?;
    let ext = media::extension(input);
    if input == output || media::extension(output) != ext {
        return Err(MoryError::InvalidParams(
            "output must be a different path with the same extension".into(),
        ));
    }
    let is_video = VIDEO_EXTENSIONS.contains(&ext.as_str());
    if !is_video && !AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(MoryError::Unsupported(ext));
    }
    let info = probe(ffprobe, input, ctx)?;
    let t = &p.tracks;
    let video_on = is_video && info.video.is_some() && !t.drop_video;
    let audio_on = info.audio.is_some() && !t.drop_audio;
    if !video_on && !audio_on {
        return Err(MoryError::InvalidParams("nothing left to save: both tracks are off".into()));
    }
    if !is_video && (p.crop.is_some() || p.output.is_some()) {
        return Err(MoryError::InvalidParams("audio has no picture to crop".into()));
    }
    let main_edit =
        TimeEdit { start_ms: p.start_ms, end_ms: p.end_ms, speed: p.speed, pieces: t.pieces.clone() };
    let main = Track::new(&main_edit, info.duration_ms)?;
    let audio_track = match (&t.audio, is_video) {
        (Some(edit), true) => Track::new(edit, info.duration_ms)?,
        _ => main.clone(),
    };
    let (picture, size) = match (&info.video, video_on) {
        (Some(v), true) => geometry(p, v.width, v.height)?,
        _ => (None, OutputSize { width: 0, height: 0 }),
    };
    ctx.progress(0.02);

    let g = graph(
        picture.as_deref(),
        info.video.as_ref().map_or(0.0, |v| v.fps),
        info.audio.as_ref().map_or(48_000, |a| a.sample_rate),
        video_on.then_some(&main),
        audio_on.then_some(&audio_track),
        t.record,
        t.fit,
    );
    // Subtitles would no longer match a retimed picture.
    let retimed = (video_on && main.changed()) || (audio_on && audio_track.changed());
    let result =
        encode_tracks(ffmpeg, input, output, &info, &ext, &g, video_on, audio_on, retimed, cpu_only, ctx);
    if let Err(e) = result {
        let _ = fs::remove_file(output);
        return Err(e);
    }
    ctx.progress(1.0);
    Ok(CropStretchOutcome { width: size.width, height: size.height, bytes: fs::metadata(output)?.len() })
}

#[allow(clippy::too_many_arguments)]
fn encode_tracks(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    info: &MediaInfo,
    ext: &str,
    g: &Graph,
    video_on: bool,
    audio_on: bool,
    retimed: bool,
    cpu_only: bool,
    ctx: &JobContext,
) -> MoryResult<()> {
    let is_video = VIDEO_EXTENSIONS.contains(&ext);
    let codec = match (&info.video, video_on && g.video.is_some()) {
        (Some(v), true) => Some(
            VideoCodec::pick(&v.codec, ext)
                .ok_or_else(|| MoryError::Unsupported(format!("{} video", v.codec)))?,
        ),
        _ => None,
    };
    let attempt = |gpu: bool| {
        let mut args: Vec<String> = Vec::new();
        let complex: Vec<&str> = [g.video.as_deref(), g.audio.as_deref()].into_iter().flatten().collect();
        if !complex.is_empty() {
            args.extend(["-filter_complex".to_string(), complex.join(";")]);
        }
        if video_on {
            args.extend(["-map".to_string(), if g.video.is_some() { "[v]" } else { "0:v:0" }.to_string()]);
            match codec {
                Some(codec) => args.extend(video_args(
                    info,
                    codec,
                    gpu,
                    QUALITY_STRENGTH,
                    None,
                    ext,
                    &AvOptions::default(),
                )),
                None => args.extend(["-c:v".to_string(), "copy".to_string()]),
            }
        }
        if audio_on {
            if g.audio.is_some() {
                args.extend(["-map".to_string(), "[a]".to_string()]);
                args.extend(audio_hq(info, ext));
            } else {
                args.extend(["-map".to_string(), "0:a?".to_string(), "-c:a".to_string(), "copy".to_string()]);
            }
        }
        if !is_video {
            // Cover art rides along.
            args.extend(["-map", "0:v?", "-c:v", "copy"].iter().map(|s| s.to_string()));
        } else if ext == "mkv" && video_on && !retimed {
            args.extend(["-map", "0:s?", "-map", "0:t?", "-c:s", "copy"].iter().map(|s| s.to_string()));
        }
        if let Some(limit) = g.limit {
            args.extend(["-t".to_string(), seconds(limit)]);
        }
        ffmpeg_run_with(ffmpeg, &[], input, output, &args, g.length.round() as u64, ctx)
    };
    match codec {
        Some(codec) => encode(codec, cpu_only, ctx, attempt).map(|_| ()),
        None => attempt(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crop_stretch::TrackParams;

    fn params(crop: Option<CropRect>, output: Option<OutputSize>) -> CropStretchParams {
        CropStretchParams {
            crop,
            output,
            filter: ResampleFilter::Lanczos,
            start_ms: None,
            end_ms: None,
            speed: 1.0,
            tracks: TrackParams::default(),
        }
    }

    fn span(start: u64, end: u64, speed: f64) -> Track {
        Track::new(&TimeEdit { start_ms: Some(start), end_ms: Some(end), speed, pieces: Vec::new() }, 10_000)
            .unwrap()
    }

    fn piece(start: u64, end: u64, speed: f64, reverse: bool, volume: f64) -> Piece {
        Piece { start_ms: start, end_ms: end, speed, reverse, volume }
    }

    fn pieces(list: Vec<Piece>) -> Track {
        Track::new(&TimeEdit { start_ms: None, end_ms: None, speed: 1.0, pieces: list }, 10_000).unwrap()
    }

    #[test]
    fn sides_round_down_to_even() {
        assert_eq!(even(OutputSize { width: 641, height: 1 }), OutputSize { width: 640, height: 2 });
    }

    #[test]
    fn untouched_video_has_no_filters() {
        let (chain, size) = geometry(&params(None, None), 1920, 1080).unwrap();
        assert_eq!(chain, None);
        assert_eq!(size, OutputSize { width: 1920, height: 1080 });
        let whole = span(0, 10_000, 1.0);
        assert_eq!(graph(None, 30.0, 48_000, Some(&whole), Some(&whole), false, LengthFit::Pad).video, None);
    }

    #[test]
    fn odd_crop_loses_a_column_instead_of_resampling() {
        let rect = CropRect { x: 10, y: 20, width: 301, height: 201 };
        let (chain, size) = geometry(&params(Some(rect), None), 1920, 1080).unwrap();
        assert_eq!(chain.as_deref(), Some("crop=300:200:10:20"));
        assert_eq!(size, OutputSize { width: 300, height: 200 });
    }

    #[test]
    fn stretch_scales_to_an_even_size() {
        let p = CropStretchParams {
            filter: ResampleFilter::Nearest,
            ..params(None, Some(OutputSize { width: 961, height: 1081 }))
        };
        let (chain, size) = geometry(&p, 1920, 1080).unwrap();
        assert_eq!(chain.as_deref(), Some("scale=960:1080:flags=neighbor,setsar=1"));
        assert_eq!(size, OutputSize { width: 960, height: 1080 });
    }

    #[test]
    fn crop_outside_the_frame_fails() {
        let rect = CropRect { x: 1900, y: 0, width: 100, height: 100 };
        assert!(matches!(geometry(&params(Some(rect), None), 1920, 1080), Err(MoryError::CropOutOfBounds)));
    }

    #[test]
    fn tempo_chains_outside_half_to_double() {
        assert_eq!(atempo(4.0), ["atempo=2", "atempo=2"]);
        assert_eq!(atempo(0.25), ["atempo=0.5", "atempo=0.5"]);
        assert_eq!(atempo(1.5), ["atempo=1.5"]);
        assert!(atempo(1.0).is_empty());
    }

    #[test]
    fn both_tracks_trimmed_and_sped_up() {
        let s = span(1000, 5000, 2.0);
        let g = graph(Some("crop=2:2:0:0"), 30.0, 48_000, Some(&s), Some(&s), false, LengthFit::Pad);
        assert_eq!(
            g.video.as_deref(),
            Some("[0:v:0]trim=start=1.000:end=5.000,setpts=(PTS-STARTPTS)/2,fps=30,crop=2:2:0:0[v]")
        );
        assert_eq!(
            g.audio.as_deref(),
            Some("[0:a:0]atrim=start=1.000:end=5.000,asetpts=PTS-STARTPTS,atempo=2[a]")
        );
        assert_eq!(g.length, 2000.0);
    }

    #[test]
    fn different_lengths() {
        let v = span(0, 4000, 1.0);
        let a = span(0, 2000, 1.0);
        let pad = graph(None, 30.0, 48_000, Some(&v), Some(&a), false, LengthFit::Pad);
        assert!(pad.audio.unwrap().ends_with("apad=whole_dur=4.000[a]"));
        let held = graph(None, 30.0, 48_000, Some(&a), Some(&v), false, LengthFit::Pad);
        assert!(held.video.unwrap().ends_with("tpad=stop_mode=clone:stop_duration=2.000[v]"));
        let short = graph(None, 30.0, 48_000, Some(&v), Some(&a), false, LengthFit::Shortest);
        assert_eq!(short.limit, Some(2000.0));
        // 2 s of audio under 4 s of video: half speed.
        let stretch = graph(None, 30.0, 48_000, Some(&v), Some(&a), false, LengthFit::Stretch);
        assert!(stretch.audio.unwrap().contains("atempo=0.5["));
        assert_eq!(stretch.length, 4000.0);
    }

    #[test]
    fn record_mode_changes_the_sample_rate() {
        let s = span(0, 10_000, 2.0);
        let g = graph(None, 0.0, 44_100, None, Some(&s), true, LengthFit::Pad);
        assert_eq!(g.audio.as_deref(), Some("[0:a:0]asetrate=88200,aresample=44100[a]"));
    }

    #[test]
    fn pieces_join_in_order_with_their_own_speed_direction_and_volume() {
        let t = pieces(vec![piece(0, 2000, 1.0, false, 1.0), piece(5000, 6000, 2.0, true, 0.5)]);
        assert!(t.changed());
        assert_eq!(t.length(), 2500.0);
        let g = graph(Some("crop=2:2:0:0"), 30.0, 48_000, Some(&t), Some(&t), false, LengthFit::Pad);
        assert_eq!(
            g.video.as_deref(),
            Some(
                "[0:v:0]split=2[vs0][vs1];\
                 [vs0]trim=start=0.000:end=2.000,setpts=(PTS-STARTPTS)/1[vc0];\
                 [vs1]trim=start=5.000:end=6.000,reverse,setpts=(PTS-STARTPTS)/2,fps=30[vc1];\
                 [vc0][vc1]concat=n=2:v=1:a=0,crop=2:2:0:0[v]"
            )
        );
        assert_eq!(
            g.audio.as_deref(),
            Some(
                "[0:a:0]asplit=2[as0][as1];\
                 [as0]atrim=start=0.000:end=2.000,asetpts=PTS-STARTPTS[ac0];\
                 [as1]atrim=start=5.000:end=6.000,asetpts=PTS-STARTPTS,areverse,atempo=2,volume=0.500[ac1];\
                 [ac0][ac1]concat=n=2:v=0:a=1[a]"
            )
        );
        assert_eq!(g.length, 2500.0);
    }

    #[test]
    fn one_whole_piece_reversed_or_quieter() {
        let t = pieces(vec![piece(0, 10_000, 1.0, true, 0.25)]);
        let g = graph(None, 30.0, 48_000, Some(&t), Some(&t), false, LengthFit::Pad);
        assert_eq!(g.video.as_deref(), Some("[0:v:0]reverse,setpts=(PTS-STARTPTS)/1[v]"));
        assert_eq!(g.audio.as_deref(), Some("[0:a:0]areverse,volume=0.250[a]"));
    }

    #[test]
    fn bad_pieces_are_refused() {
        let new = |p: Piece| {
            Track::new(&TimeEdit { start_ms: None, end_ms: None, speed: 1.0, pieces: vec![p] }, 1000)
        };
        assert!(new(piece(500, 400, 1.0, false, 1.0)).is_err());
        assert!(new(piece(0, 400, 9.0, false, 1.0)).is_err());
        assert!(new(piece(0, 400, 1.0, false, -1.0)).is_err());
    }

    #[test]
    fn spans_are_checked() {
        let bad = |start, end, speed| {
            Track::new(&TimeEdit { start_ms: start, end_ms: end, speed, pieces: Vec::new() }, 1000).is_err()
        };
        assert!(bad(Some(500), Some(400), 1.0));
        assert!(bad(None, None, 5.0));
        assert!(!bad(None, Some(5000), 1.0), "an end past the source is clamped");
    }
}
