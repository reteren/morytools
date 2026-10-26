//! What is inside a video or audio file, from `ffprobe -print_format json`.
//! Only what the tools need: duration, container, the first real video
//! stream (cover art in an MP3 is not one) and the first audio stream.

use std::path::Path;

use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::runner::{self, Stream};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    /// ffprobe's `format_name`, e.g. `mov,mp4,m4a,3gp,3g2,mj2`.
    pub container: String,
    pub duration_ms: u64,
    pub bytes: u64,
    /// Overall bit rate, bits per second.
    pub bit_rate: Option<u64>,
    pub video: Option<VideoStream>,
    pub audio: Option<AudioStream>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoStream {
    pub codec: String,
    /// As shown: a phone video stored 1920×1080 with a 90° turn is 1080×1920.
    pub width: u32,
    pub height: u32,
    /// Clockwise turn the player applies, 0 / 90 / 180 / 270.
    pub rotation: u32,
    pub fps: f64,
    pub pix_fmt: String,
    pub bit_rate: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStream {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub bit_rate: Option<u64>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    streams: Vec<RawStream>,
    format: RawFormat,
}

#[derive(Deserialize)]
struct RawFormat {
    format_name: String,
    duration: Option<String>,
    size: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Deserialize)]
struct RawStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    pix_fmt: Option<String>,
    bit_rate: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    side_data_list: Vec<SideData>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Deserialize, Default)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<f64>,
}

#[derive(Deserialize, Default)]
struct Tags {
    /// Older files keep the turn as a tag instead of a display matrix.
    rotate: Option<String>,
}

fn number(s: &Option<String>) -> Option<u64> {
    s.as_deref()?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| v.round() as u64)
}

/// `30000/1001` → 29.97; `0/0` → None.
fn rate(s: &Option<String>) -> Option<f64> {
    let (n, d) = s.as_deref()?.split_once('/')?;
    let (n, d) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
    (d > 0.0 && n > 0.0).then(|| n / d)
}

/// ffprobe reports the display matrix as counter-clockwise degrees
/// (-90 for a phone held upright); the player turns it the other way.
fn rotation(s: &RawStream) -> u32 {
    let degrees = s
        .side_data_list
        .iter()
        .find_map(|d| d.rotation)
        .map(|r| -r)
        .or_else(|| s.tags.rotate.as_deref().and_then(|r| r.parse::<f64>().ok()))
        .unwrap_or(0.0);
    ((degrees / 90.0).round() as i64).rem_euclid(4) as u32 * 90
}

/// Parses ffprobe's JSON (`-show_format -show_streams`).
pub fn parse(json: &str) -> MoryResult<MediaInfo> {
    let raw: Raw =
        serde_json::from_str(json).map_err(|e| MoryError::Other(format!("ffprobe output: {e}")))?;
    let video = raw
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video") && s.disposition.attached_pic == 0)
        .and_then(|s| {
            let (w, h) = (s.width?, s.height?);
            let rotation = rotation(s);
            let (width, height) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
            Some(VideoStream {
                codec: s.codec_name.clone().unwrap_or_default(),
                width,
                height,
                rotation,
                fps: rate(&s.avg_frame_rate).or_else(|| rate(&s.r_frame_rate)).unwrap_or(0.0),
                pix_fmt: s.pix_fmt.clone().unwrap_or_default(),
                bit_rate: number(&s.bit_rate),
            })
        });
    let audio = raw.streams.iter().find(|s| s.codec_type.as_deref() == Some("audio")).map(|s| AudioStream {
        codec: s.codec_name.clone().unwrap_or_default(),
        sample_rate: number(&s.sample_rate).unwrap_or(0) as u32,
        channels: s.channels.unwrap_or(0),
        bit_rate: number(&s.bit_rate),
    });
    let seconds = raw.format.duration.as_deref().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
    Ok(MediaInfo {
        container: raw.format.format_name,
        duration_ms: (seconds.max(0.0) * 1000.0).round() as u64,
        bytes: number(&raw.format.size).unwrap_or(0),
        bit_rate: number(&raw.format.bit_rate),
        video,
        audio,
    })
}

/// Runs `ffprobe` on `input`.
pub fn probe(ffprobe: &Path, input: &Path, ctx: &JobContext) -> MoryResult<MediaInfo> {
    let args = ["-v", "error", "-print_format", "json", "-show_format", "-show_streams"]
        .iter()
        .map(|s| s.to_string())
        .chain([input.to_string_lossy().into_owned()])
        .collect::<Vec<_>>();
    let mut json = String::new();
    runner::run(ffprobe, &args, ctx, |stream, line| {
        if stream == Stream::Stdout {
            json.push_str(line);
            json.push('\n');
        }
        None
    })?;
    let info = parse(&json)?;
    if info.video.is_none() && info.audio.is_none() {
        return Err(MoryError::Unsupported(format!("no video or audio in {}", input.display())));
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_video_turned_upright() {
        let json = r#"{
          "streams": [
            {"codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080,
             "avg_frame_rate": "30000/1001", "r_frame_rate": "30/1", "pix_fmt": "yuv420p",
             "bit_rate": "4805477", "side_data_list": [{"side_data_type": "Display Matrix", "rotation": -90}],
             "disposition": {"default": 1, "attached_pic": 0}},
            {"codec_type": "audio", "codec_name": "aac", "sample_rate": "48000", "channels": 2, "bit_rate": "128000"}
          ],
          "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "12.345678", "size": "7340032", "bit_rate": "4946929"}
        }"#;
        let info = parse(json).unwrap();
        let v = info.video.unwrap();
        assert_eq!((v.width, v.height, v.rotation), (1080, 1920, 90));
        assert!((v.fps - 29.97).abs() < 0.01);
        assert_eq!(v.bit_rate, Some(4_805_477));
        let a = info.audio.unwrap();
        assert_eq!((a.codec.as_str(), a.sample_rate, a.channels), ("aac", 48_000, 2));
        assert_eq!((info.duration_ms, info.bytes), (12_346, 7_340_032));
    }

    #[test]
    fn mp3_cover_art_is_not_video() {
        let json = r#"{
          "streams": [
            {"codec_type": "audio", "codec_name": "mp3", "sample_rate": "44100", "channels": 2},
            {"codec_type": "video", "codec_name": "mjpeg", "width": 500, "height": 500,
             "avg_frame_rate": "0/0", "disposition": {"attached_pic": 1}}
          ],
          "format": {"format_name": "mp3", "duration": "180.0", "size": "4000000"}
        }"#;
        let info = parse(json).unwrap();
        assert!(info.video.is_none());
        assert_eq!(info.audio.unwrap().codec, "mp3");
        assert_eq!(info.duration_ms, 180_000);
    }

    #[test]
    fn old_rotate_tag_and_missing_numbers() {
        let json = r#"{
          "streams": [{"codec_type": "video", "codec_name": "vp9", "width": 640, "height": 480,
                       "r_frame_rate": "25/1", "tags": {"rotate": "180"}}],
          "format": {"format_name": "matroska,webm"}
        }"#;
        let info = parse(json).unwrap();
        let v = info.video.unwrap();
        assert_eq!((v.width, v.height, v.rotation, v.fps), (640, 480, 180, 25.0));
        assert_eq!((info.duration_ms, info.bytes, info.bit_rate), (0, 0, None));
    }
}
