//! Video and audio metadata through the FFmpeg pack: tags from `ffprobe`,
//! stripped with a stream copy (`-map_metadata -1 -c copy`), so nothing is
//! re-encoded.

use std::path::Path;

use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::runner::{self, Stream};
use serde_json::Value;

use super::{
    field, format_bytes, push_group, GeoPoint, MetaField, MetaGroup, MetadataReport, StripMode, StripOutcome,
};

/// Tags that say where a video was shot.
fn is_location(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("location") || k.contains("gps") || k.contains("iso6709")
}

/// `+55.7558+037.6173+150.000/` (ISO 6709, how phones store the place).
pub fn parse_iso6709(s: &str) -> Option<GeoPoint> {
    let s = s.trim().trim_end_matches('/');
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, c) in s.char_indices().skip(1) {
        if c == '+' || c == '-' {
            parts.push(&s[start..i]);
            start = i;
        }
    }
    parts.push(&s[start..]);
    let lat = parts.first()?.parse::<f64>().ok()?;
    let lon = parts.get(1)?.parse::<f64>().ok()?;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some(GeoPoint { lat, lon })
}

fn tags(value: &Value, prefix: &str, out: &mut Vec<MetaField>, position: &mut Option<GeoPoint>) {
    let Some(map) = value.get("tags").and_then(Value::as_object) else { return };
    for (key, v) in map {
        let text = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
        if is_location(key) {
            *position = position.or_else(|| parse_iso6709(&text));
        }
        out.push(field(format!("{prefix}{key}"), text, is_location(key)));
    }
}

/// Builds the report from `ffprobe -show_format -show_streams` JSON.
pub fn parse(json: &str) -> MoryResult<MetadataReport> {
    let raw: Value =
        serde_json::from_str(json).map_err(|e| MoryError::Other(format!("ffprobe output: {e}")))?;
    let format = raw.get("format").cloned().unwrap_or(Value::Null);
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    let mut file = Vec::new();
    if let Some(name) = text(&format, "format_long_name").or_else(|| text(&format, "format_name")) {
        file.push(field("Format", name, false));
    }
    if let Some(size) = text(&format, "size").and_then(|s| s.parse::<u64>().ok()) {
        file.push(field("Size", format_bytes(size), false));
    }
    if let Some(d) = text(&format, "duration").and_then(|s| s.parse::<f64>().ok()) {
        file.push(field("Duration", format!("{d:.2} s"), false));
    }
    let mut found = Vec::new();
    let mut position = None;
    tags(&format, "", &mut found, &mut position);
    let (mut width, mut height) = (None, None);
    for s in raw.get("streams").and_then(Value::as_array).into_iter().flatten() {
        let kind = text(s, "codec_type").unwrap_or_default();
        let codec = text(s, "codec_name").unwrap_or_default();
        let index = s.get("index").and_then(Value::as_u64).unwrap_or(0);
        let cover = s.pointer("/disposition/attached_pic").and_then(Value::as_u64) == Some(1);
        let label = if cover { "cover".to_string() } else { kind.clone() };
        let mut desc = codec;
        if let (Some(w), Some(h)) =
            (s.get("width").and_then(Value::as_u64), s.get("height").and_then(Value::as_u64))
        {
            desc.push_str(&format!(", {w} × {h}"));
            if kind == "video" && !cover && width.is_none() {
                (width, height) = (Some(w as u32), Some(h as u32));
            }
        }
        file.push(field(format!("Stream {index} ({label})"), desc, false));
        tags(s, &format!("stream {index}: "), &mut found, &mut position);
    }
    let mut groups = vec![MetaGroup { id: "file".into(), fields: file }];
    push_group(&mut groups, "tags", found);
    Ok(MetadataReport { groups, position, modes: vec![StripMode::All], width, height })
}

pub fn read(ffprobe: &Path, input: &Path, ctx: &JobContext) -> MoryResult<MetadataReport> {
    let args: Vec<String> = ["-v", "error", "-print_format", "json", "-show_format", "-show_streams"]
        .iter()
        .map(|s| s.to_string())
        .chain([input.to_string_lossy().into_owned()])
        .collect();
    let mut json = String::new();
    runner::run(ffprobe, &args, ctx, |stream, line| {
        if stream == Stream::Stdout {
            json.push_str(line);
            json.push('\n');
        }
        None
    })?;
    parse(&json)
}

/// Every stream copied as is, without global, stream and chapter metadata
/// and without data streams (a phone's timed location track is one).
/// `bitexact` keeps FFmpeg from writing its own "encoder" tag.
pub fn strip(ffmpeg: &Path, input: &Path, output: &Path, ctx: &JobContext) -> MoryResult<StripOutcome> {
    let args: Vec<String> = [
        "-hide_banner",
        "-v",
        "error",
        "-y",
        "-i",
        &input.to_string_lossy(),
        "-map",
        "0",
        "-dn",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-c",
        "copy",
        "-fflags",
        "+bitexact",
        "-flags:v",
        "+bitexact",
        "-flags:a",
        "+bitexact",
        &output.to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let result = runner::run(ffmpeg, &args, ctx, |_, _| None);
    if result.is_err() {
        let _ = std::fs::remove_file(output);
    }
    result?;
    ctx.progress(1.0);
    Ok(StripOutcome { bytes: std::fs::metadata(output)?.len(), width: None, height: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_location_is_private_and_on_the_map() {
        let json = r#"{
          "streams": [
            {"index": 0, "codec_type": "video", "codec_name": "hevc", "width": 1920, "height": 1080,
             "tags": {"creation_time": "2026-05-01T10:00:00Z", "handler_name": "Core Media Video"}},
            {"index": 1, "codec_type": "audio", "codec_name": "aac", "tags": {"language": "und"}}
          ],
          "format": {"format_name": "mov,mp4", "format_long_name": "QuickTime / MOV", "duration": "3.5", "size": "2048",
             "tags": {"com.apple.quicktime.location.ISO6709": "+55.7558+037.6173+150.000/",
                      "com.apple.quicktime.make": "Apple"}}
        }"#;
        let r = parse(json).unwrap();
        let tags = &r.groups.iter().find(|g| g.id == "tags").unwrap().fields;
        assert!(tags.iter().any(|f| f.name.ends_with("ISO6709") && f.private));
        assert!(tags.iter().any(|f| f.name == "stream 0: creation_time" && !f.private));
        let p = r.position.unwrap();
        assert!((p.lat - 55.7558).abs() < 1e-9 && (p.lon - 37.6173).abs() < 1e-9);
        assert_eq!((r.width, r.height), (Some(1920), Some(1080)));
        assert_eq!(r.modes, vec![StripMode::All]);
    }

    #[test]
    fn iso6709_variants() {
        assert_eq!(parse_iso6709("-33.8688+151.2093/"), Some(GeoPoint { lat: -33.8688, lon: 151.2093 }));
        assert_eq!(parse_iso6709("garbage"), None);
    }
}
