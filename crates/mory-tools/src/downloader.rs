//! Downloader (docs/tools/downloader.md, D-087, D-089): a YouTube, TikTok,
//! Instagram or Facebook link to a video file of the chosen size, or to its
//! sound, through the yt-dlp pack.
//!
//! This module knows what to ask yt-dlp and how to read its answers. Which
//! program versions run and where the result ends up is the app's business.

use std::path::{Path, PathBuf};

use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::{runner, Stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The programs a download needs (packs yt-dlp, deno, ffmpeg).
#[derive(Debug, Clone)]
pub struct Engine {
    pub ytdlp: PathBuf,
    pub deno: PathBuf,
    pub ffmpeg_dir: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Video,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    Mp3,
    M4a,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadParams {
    pub mode: Mode,
    /// Largest video size, its smaller side in pixels (1080 = 1080p, also for
    /// upright videos). `None` = the best there is.
    pub height: Option<u32>,
    pub audio_format: AudioFormat,
    /// MP3 bit rate, kbps.
    pub bitrate: u32,
    /// Title, artist and cover inside the audio file.
    pub tags: bool,
    /// A picture that is not H.264 (VP9, AV1, H.265) is turned into H.264,
    /// which every player and editor opens.
    #[serde(default)]
    pub h264: bool,
}

/// One size a video comes in.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    /// The smaller side in pixels.
    pub height: u32,
    pub fps: u32,
    /// About how many bytes the file will take, sound included.
    pub bytes: Option<u64>,
    /// The picture comes as H.264, which every player opens.
    pub h264: bool,
}

/// What a link points at.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub url: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_ms: Option<u64>,
    /// Remote address of the cover; the app fetches it.
    #[serde(skip)]
    pub thumbnail: Option<String>,
    /// Best first.
    pub qualities: Vec<Quality>,
    /// Bytes of the sound as the site has it.
    pub audio_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Download,
    /// Joining picture and sound, converting, writing tags.
    Process,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: Stage,
    /// `None` while the size is unknown.
    pub fraction: Option<f32>,
    /// Bytes per second.
    pub speed: Option<f64>,
    /// Seconds left of the part being downloaded.
    pub eta: Option<f64>,
}

const HOSTS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "tiktok.com",
    "instagram.com",
    "facebook.com",
    "fb.watch",
];

/// The link as yt-dlp gets it, or `DownloadLink`: only YouTube, TikTok,
/// Instagram and Facebook, only http(s). The network is open for these sites
/// and nothing else (D-087, D-089).
pub fn clean_url(text: &str) -> MoryResult<String> {
    let bad = || MoryError::DownloadLink(text.chars().take(200).collect());
    let text = text.trim();
    if text.is_empty() || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    let rest = match text.split_once("://") {
        Some((scheme, rest)) if ["http", "https"].contains(&scheme.to_ascii_lowercase().as_str()) => rest,
        Some(_) => return Err(bad()),
        None => text,
    };
    // No user names or ports: the host is the whole authority.
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    let known = HOSTS.iter().any(|h| host == *h || host.strip_suffix(h).is_some_and(|s| s.ends_with('.')));
    if known && !rest.contains('\\') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
    {
        Ok(format!("https://{rest}"))
    } else {
        Err(bad())
    }
}

fn common(engine: &Engine) -> Vec<String> {
    vec![
        "--ignore-config".into(),
        "--no-playlist".into(),
        // An Instagram post with several videos is a list of them even with
        // --no-playlist: only its first video is read and downloaded (D-089).
        "--playlist-items".into(),
        "1".into(),
        "--no-plugin-dirs".into(),
        "--encoding".into(),
        "utf-8".into(),
        "--socket-timeout".into(),
        "20".into(),
        "--js-runtimes".into(),
        format!("deno:{}", engine.deno.display()),
        "--ffmpeg-location".into(),
        engine.ffmpeg_dir.display().to_string(),
    ]
}

/// yt-dlp writes in the Windows code page unless told otherwise.
const ENV: &[(&str, &str)] = &[("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8")];

fn call(
    engine: &Engine,
    args: &[String],
    ctx: &JobContext,
    on_line: impl FnMut(Stream, &str) -> Option<f32>,
) -> MoryResult<()> {
    let env: Vec<(&str, &Path)> = ENV.iter().map(|(k, v)| (*k, Path::new(*v))).collect();
    match runner::run_env(&engine.ytdlp, args, &env, ctx, on_line) {
        Ok(_) => Ok(()),
        Err(MoryError::Sidecar { message, .. }) => Err(classify(&message)),
        Err(e) => Err(e),
    }
}

/// yt-dlp's `ERROR:` line as one of our errors.
fn classify(output: &str) -> MoryError {
    let line = output.rsplit("ERROR: ").next().unwrap_or(output).split(" | ").next().unwrap_or(output);
    // "[youtube] dQw4w9WgXcQ: Video unavailable" → "Video unavailable"
    let text = match line.strip_prefix('[').and_then(|l| l.split_once(": ")) {
        Some((_, rest)) => rest,
        None => line,
    };
    let text = text.trim().to_string();
    let low = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if has(&["sign in", "log in", "login", "--cookies", "confirm your age"]) {
        MoryError::DownloadLogin(text)
    } else if has(&["unable to obtain file audio codec"]) {
        // Sound only on a silent video (Instagram and Facebook have them).
        MoryError::DownloadNoSound(text)
    } else if has(&["unsupported url", "is not a valid url", "no video could be found"]) {
        MoryError::DownloadLink(text)
    } else if has(&["requested format"]) {
        MoryError::Download(text)
    } else if has(&[
        "unavailable",
        "private",
        "removed",
        "not available",
        "blocked",
        "terminated",
        "members",
        "premieres in",
        "will begin in",
        "does not exist",
    ]) {
        MoryError::DownloadUnavailable(text)
    } else if has(&["getaddrinfo", "failed to resolve", "timed out", "connection", "network is unreachable"])
    {
        MoryError::DownloadOffline(text)
    } else {
        MoryError::Download(text)
    }
}

// ---- probing ----------------------------------------------------------------

/// Asks the site about a link: title, sizes, length.
pub fn probe(engine: &Engine, url: &str, ctx: &JobContext) -> MoryResult<Probe> {
    let url = clean_url(url)?;
    let mut args = common(engine);
    args.extend(["--flat-playlist", "-J", "--"].map(String::from));
    args.push(url.clone());
    let mut json = String::new();
    call(engine, &args, ctx, |stream, line| {
        if stream == Stream::Stdout && line.starts_with('{') {
            json = line.to_string();
        }
        None
    })?;
    let info: Value =
        serde_json::from_str(&json).map_err(|e| MoryError::Download(format!("yt-dlp answer: {e}")))?;
    read_info(&info, url)
}

fn read_info(post: &Value, url: String) -> MoryResult<Probe> {
    let not_one = || MoryError::DownloadLink("a playlist or a channel, not one video".into());
    // An Instagram post with several pictures and videos lists its own videos,
    // each with its formats; a playlist or a channel lists links to other
    // pages (no formats under --flat-playlist), and those stay refused.
    let info = match post["_type"].as_str() {
        Some("playlist") => match post["entries"].as_array().and_then(|e| e.first()) {
            Some(first) if first["formats"].is_array() => first,
            _ => return Err(not_one()),
        },
        Some(t) if t != "video" => return Err(not_one()),
        _ => post,
    };
    fn of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
        v[key].as_str().filter(|t| !t.trim().is_empty())
    }
    let text = |key: &str| of(info, key).or(of(post, key));
    match info["live_status"].as_str() {
        Some("is_live") => {
            return Err(MoryError::DownloadUnavailable("a live stream that is still running".into()))
        }
        Some("is_upcoming") => return Err(MoryError::DownloadUnavailable("not released yet".into())),
        _ => {}
    }
    let empty = Vec::new();
    let formats = info["formats"].as_array().unwrap_or(&empty);
    let audio = formats.iter().filter(|f| !has_codec(f, "vcodec") && has_codec(f, "acodec"));
    // The sound the video is joined with is stereo AAC, so size it by that.
    let audio_bytes = audio.max_by_key(|f| (f["ext"] == "m4a", rate(f))).and_then(bytes);
    Ok(Probe {
        title: text("title").map_or("video", clean_title).to_string(),
        uploader: text("uploader").or(text("channel")).map(str::to_string),
        duration_ms: info["duration"].as_f64().filter(|d| *d > 0.0).map(|d| (d * 1000.0) as u64),
        thumbnail: text("thumbnail").filter(|u| u.starts_with("https://")).map(str::to_string),
        qualities: qualities(formats, audio_bytes),
        audio_bytes,
        url,
    })
}

/// Facebook puts the counters before the words: "9.9K views · 339 reactions |
/// When your…". They are not the video's name and would end up in the file's.
fn clean_title(title: &str) -> &str {
    const COUNTED: &[&str] = &[
        "view",
        "views",
        "reaction",
        "reactions",
        "comment",
        "comments",
        "share",
        "shares",
        "play",
        "plays",
    ];
    let counter = |part: &str| {
        let mut words = part.split_whitespace();
        let number = words.next().is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()));
        number && words.next().is_some_and(|w| COUNTED.contains(&w)) && words.next().is_none()
    };
    match title.split_once(" | ") {
        Some((head, rest)) if !rest.trim().is_empty() && head.split(" · ").all(counter) => rest.trim(),
        _ => title,
    }
}

fn has_codec(f: &Value, key: &str) -> bool {
    f[key].as_str().is_some_and(|c| c != "none")
}

fn bytes(f: &Value) -> Option<u64> {
    f["filesize"].as_f64().or_else(|| f["filesize_approx"].as_f64()).filter(|b| *b >= 1.0).map(|b| b as u64)
}

/// The download picks stereo, not surround.
fn rate(f: &Value) -> i64 {
    let stereo = f["audio_channels"].as_u64().is_none_or(|c| c <= 2);
    (f["abr"].as_f64().unwrap_or(0.0) as i64) - if stereo { 0 } else { 10_000 }
}

/// Every size once, best first, weighed as `download_args` sorts them.
fn qualities(formats: &[Value], audio_bytes: Option<u64>) -> Vec<Quality> {
    let mut all: Vec<(Quality, u32)> = Vec::new();
    for f in formats {
        let (Some(w), Some(h)) = (f["width"].as_u64(), f["height"].as_u64()) else { continue };
        if !has_codec(f, "vcodec") || f["format_note"] == "watermarked" {
            continue;
        }
        let codec = f["vcodec"].as_str().unwrap_or_default();
        let wanted = if codec.starts_with("avc1") || codec == "h264" {
            3
        } else if codec.starts_with("vp") {
            2
        } else {
            1
        };
        let sound = if has_codec(f, "acodec") { Some(0) } else { audio_bytes };
        let size = bytes(f).map(|b| b + sound.unwrap_or(0));
        let q = Quality {
            height: w.min(h) as u32,
            fps: f["fps"].as_f64().unwrap_or(0.0).round() as u32,
            bytes: size,
            h264: wanted == 3,
        };
        let rank = wanted * 2 + u32::from(size.is_some());
        match all.iter_mut().find(|(o, _)| o.height == q.height) {
            Some(old) if (q.fps, rank) > (old.0.fps, old.1) => *old = (q, rank),
            Some(_) => {}
            None => all.push((q, rank)),
        }
    }
    all.sort_by_key(|(q, _)| std::cmp::Reverse(q.height));
    all.into_iter().map(|(q, _)| q).collect()
}

// ---- downloading ------------------------------------------------------------

const MARK_DL: &str = "mory-dl|";
const MARK_PP: &str = "mory-pp|";
const MARK_PLAN: &str = "mory-plan|";
const MARK_FILE: &str = "mory-file|";

const DL_TEMPLATE: &str = "download:mory-dl|%(progress.status)s|%(progress.downloaded_bytes)s|\
%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s";

fn download_args(engine: &Engine, url: &str, dir: &Path, p: &DownloadParams) -> Vec<String> {
    let mut args = common(engine);
    let mut add = |list: &[&str]| args.extend(list.iter().map(|s| s.to_string()));
    add(&["--newline", "--progress", "--no-quiet", "--no-simulate", "--no-mtime"]);
    add(&["--progress-template", DL_TEMPLATE]);
    add(&["--progress-template", "postprocess:mory-pp|%(progress.status)s"]);
    add(&["--print", "before_dl:mory-plan|%(requested_formats.:.{filesize,filesize_approx})j"]);
    add(&["--print", "after_move:mory-file|%(filepath)s"]);
    add(&["-P", &dir.display().to_string(), "-o", "%(id)s.%(ext)s"]);
    match p.mode {
        Mode::Video => {
            // H.264 + AAC play everywhere, so they win inside the chosen size
            // and frame rate; above 1080p YouTube has only VP9 and AV1.
            let size = p.height.map_or("res".to_string(), |h| format!("res:{h}"));
            let sort = format!("lang,{size},fps,hdr:SDR,vcodec:h264,channels:2,acodec:aac");
            add(&["-f", "bv*+ba/b", "-S", &sort, "--merge-output-format", "mp4", "--remux-video", "mp4"]);
        }
        Mode::Audio => {
            // TikTok lists the whole song of a video as format "audio" (a minute
            // for a 16 s clip): the sound of the video itself is what is meant.
            add(&["-f", "ba[format_id!=audio]/b", "-x"]);
            match p.audio_format {
                AudioFormat::Mp3 => {
                    let rate = format!("{}K", p.bitrate);
                    add(&["-S", "lang,channels:2", "--audio-format", "mp3", "--audio-quality", &rate]);
                }
                // Already AAC at the source: copied, not encoded again.
                AudioFormat::M4a => add(&["-S", "lang,channels:2,acodec:aac", "--audio-format", "m4a"]),
            }
            if p.tags {
                add(&["--embed-metadata", "--embed-thumbnail", "--convert-thumbnails", "jpg"]);
            }
        }
    }
    add(&["--", url]);
    args
}

/// Sizes of the parts still to come and what is done, for one fraction.
#[derive(Default)]
struct Meter {
    plan: Vec<u64>,
    finished: u64,
}

impl Meter {
    fn line(&mut self, line: &str) -> Option<Progress> {
        if let Some(json) = line.strip_prefix(MARK_PLAN) {
            let parts: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
            let sizes: Vec<u64> = parts.iter().filter_map(bytes).collect();
            // One unknown size and the sum would lie.
            self.plan = if sizes.len() == parts.len() { sizes } else { Vec::new() };
            self.finished = 0;
            return None;
        }
        if line.starts_with(MARK_PP) {
            return Some(Progress { stage: Stage::Process, fraction: None, speed: None, eta: None });
        }
        let mut fields = line.strip_prefix(MARK_DL)?.split('|');
        let status = fields.next()?;
        let mut number = || fields.next().and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
        let (done, total, estimate, speed, eta) = (number(), number(), number(), number(), number());
        let planned: u64 = self.plan.iter().sum();
        let fraction = if planned > 0 {
            Some((self.finished as f64 + done.unwrap_or(0.0)) / planned as f64)
        } else {
            match (done, total.or(estimate)) {
                (Some(d), Some(t)) if t > 0.0 => Some(d / t),
                _ => None,
            }
        };
        if status == "finished" {
            self.finished += done.or(total).unwrap_or(0.0) as u64;
        }
        Some(Progress {
            stage: Stage::Download,
            fraction: fraction.map(|f| f.clamp(0.0, 1.0) as f32),
            speed,
            eta,
        })
    }
}

/// Downloads into `dir` (created, its own for every call) and returns the file.
pub fn run(
    engine: &Engine,
    url: &str,
    dir: &Path,
    params: &DownloadParams,
    ctx: &JobContext,
    mut on_progress: impl FnMut(Progress),
) -> MoryResult<PathBuf> {
    let url = clean_url(url)?;
    if params.mode == Mode::Audio && !(32..=320).contains(&params.bitrate) {
        return Err(MoryError::InvalidParams(format!("bitrate {}", params.bitrate)));
    }
    std::fs::create_dir_all(dir)?;
    let mut meter = Meter::default();
    let mut file = None;
    call(engine, &download_args(engine, &url, dir, params), ctx, |stream, line| {
        if stream != Stream::Stdout {
            return None;
        }
        if let Some(path) = line.strip_prefix(MARK_FILE) {
            file = Some(PathBuf::from(path.trim()));
            return None;
        }
        let progress = meter.line(line)?;
        on_progress(progress);
        progress.fraction
    })?;
    // Only what it wrote into our own folder counts as the result.
    let file = file
        .filter(|f| f.starts_with(dir) && f.is_file())
        .ok_or_else(|| MoryError::Download("yt-dlp finished without a file".into()))?;
    if params.mode == Mode::Video && params.h264 {
        return to_h264(engine, &file, ctx, &mut on_progress);
    }
    Ok(file)
}

fn tool_exe(dir: &Path, name: &str) -> PathBuf {
    dir.join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() })
}

/// FFmpeg's arguments for the picture as H.264, the sound copied.
fn h264_args(input: &Path, output: &Path, gpu: bool, cap_kbps: u64) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-y", "-i"].map(String::from).to_vec();
    args.push(input.display().to_string());
    args.extend(["-map", "0:v:0", "-map", "0:a?"].map(String::from));
    let codec: &[&str] = if gpu && crate::av::compress::VIDEOTOOLBOX {
        &["-c:v", "h264_videotoolbox", "-allow_sw", "0", "-q:v", "75"]
    } else if gpu {
        &["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "19", "-b:v", "0"]
    } else {
        &["-c:v", "libx264", "-preset", "medium", "-crf", "18"]
    };
    args.extend(codec.iter().map(|s| s.to_string()));
    // Quality first, but never far above the source: more bits than that only
    // make the file bigger (a TikTok came out 10× its size without this).
    args.extend(["-maxrate".into(), format!("{cap_kbps}k"), "-bufsize".into(), format!("{}k", cap_kbps * 2)]);
    let rest =
        ["-pix_fmt", "yuv420p", "-c:a", "copy", "-movflags", "+faststart", "-progress", "pipe:1", "-nostats"];
    args.extend(rest.map(String::from));
    args.push(output.display().to_string());
    args
}

/// The bit rate H.264 may reach: 2.5× the source's picture (H.264 needs about
/// twice H.265, VP9 or AV1 for the same look), within sane limits.
fn h264_cap(info: &crate::av::probe::MediaInfo) -> u64 {
    let seconds = info.duration_ms.max(1) as f64 / 1000.0;
    let source = info
        .video
        .as_ref()
        .and_then(|v| v.bit_rate)
        .or(info.bit_rate)
        .unwrap_or((info.bytes as f64 * 8.0 / seconds) as u64);
    ((source as f64 * 2.5 / 1000.0) as u64).clamp(1_500, 80_000)
}

/// The download as H.264 when its picture is something else (D-087): the
/// same frames at a quality close to the source, NVENC first, the CPU when
/// NVENC does not open. Frames are not invented and the sound is not touched.
fn to_h264(
    engine: &Engine,
    file: &Path,
    ctx: &JobContext,
    on_progress: &mut impl FnMut(Progress),
) -> MoryResult<PathBuf> {
    let info = crate::av::probe::probe(&tool_exe(&engine.ffmpeg_dir, "ffprobe"), file, ctx)?;
    if info.video.as_ref().is_none_or(|v| v.codec == "h264") {
        return Ok(file.to_path_buf());
    }
    let ffmpeg = tool_exe(&engine.ffmpeg_dir, "ffmpeg");
    let output = file.with_extension("h264.mp4");
    let duration_us = info.duration_ms * 1000;
    let cap_kbps = h264_cap(&info);
    let report = std::cell::RefCell::new(on_progress);
    crate::av::compress::encode(crate::av::compress::VideoCodec::H264, false, ctx, |gpu| {
        runner::run(&ffmpeg, &h264_args(file, &output, gpu, cap_kbps), ctx, |_, line| {
            let fraction = mory_sidecar::progress::parse_ffmpeg_progress(line, duration_us)?;
            (report.borrow_mut())(Progress {
                stage: Stage::Process,
                fraction: Some(fraction),
                speed: None,
                eta: None,
            });
            None
        })
        .map(|_| ())
    })?;
    std::fs::remove_file(file)?;
    Ok(output)
}

/// A name for the result: the title without what breaks file names, and not
/// longer than Windows paths allow (TikTok titles are whole descriptions).
pub fn file_stem(title: &str) -> String {
    let short: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    mory_core::naming::sanitize_file_stem(short.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn takes_the_four_sites_only() {
        for (given, want) in [
            ("https://www.youtube.com/watch?v=aqz-KE-bpKQ", "https://www.youtube.com/watch?v=aqz-KE-bpKQ"),
            (" youtu.be/aqz-KE-bpKQ ", "https://youtu.be/aqz-KE-bpKQ"),
            ("http://m.youtube.com/shorts/x", "https://m.youtube.com/shorts/x"),
            ("https://vm.tiktok.com/ZM/", "https://vm.tiktok.com/ZM/"),
            ("HTTPS://WWW.TikTok.com/@a/video/1", "https://WWW.TikTok.com/@a/video/1"),
            ("https://www.instagram.com/reel/Chunk8-jurw/", "https://www.instagram.com/reel/Chunk8-jurw/"),
            ("instagram.com/p/BQ0eAlwhDrw/?igsh=x", "https://instagram.com/p/BQ0eAlwhDrw/?igsh=x"),
            ("https://m.facebook.com/watch/?v=6475", "https://m.facebook.com/watch/?v=6475"),
            ("https://www.facebook.com/reel/1195", "https://www.facebook.com/reel/1195"),
            ("https://fb.watch/5bUVv4z0Vo/", "https://fb.watch/5bUVv4z0Vo/"),
        ] {
            assert_eq!(clean_url(given).unwrap(), want);
        }
        for bad in [
            "",
            "hello",
            "--exec=calc",
            "file:///c:/windows/win.ini",
            "https://example.com/watch?v=youtube.com",
            "https://notyoutube.com/",
            "https://youtube.com.evil.com/",
            "https://youtube.com@evil.com/",
            "https://evil.com\\.youtube.com/",
            "https://youtube.com:8080/",
            "https://youtube.com/ a",
            "https://instagram.com.evil.com/p/x",
            "https://notfacebook.com/watch/?v=1",
            "https://facebook.com@evil.com/",
        ] {
            assert!(matches!(clean_url(bad), Err(MoryError::DownloadLink(_))), "{bad}");
        }
    }

    #[test]
    fn reads_sizes_once_each_best_first() {
        let sound = |ext: &str, abr: f64, channels: u32, size: u32| json!({"ext": ext, "vcodec": "none", "acodec": "x", "abr": abr, "audio_channels": channels, "filesize": size});
        let video = |w: u32, h: u32, fps: f64, codec: &str, sound: &str, size: u32| json!({"ext": "mp4", "width": w, "height": h, "fps": fps, "vcodec": codec, "acodec": sound, "filesize": size});
        let info = json!({
            "_type": "video", "title": "T", "uploader": "U", "duration": 2.5, "live_status": "not_live",
            "thumbnail": "https://i.ytimg.com/x.webp",
            "formats": [
                {"ext": "mhtml", "width": 48, "height": 27, "vcodec": "none", "acodec": "none"},
                sound("m4a", 129.0, 2, 10),
                sound("m4a", 380.0, 6, 30),
                sound("webm", 140.0, 2, 12),
                video(1920, 1080, 30.0, "avc1.64", "none", 900),
                video(1920, 1080, 59.94, "av01.0", "none", 700),
                video(1920, 1080, 60.0, "avc1.64", "none", 1500),
                video(640, 360, 30.0, "avc1.42", "mp4a", 100),
            ]
        });
        let p = read_info(&info, "u".into()).unwrap();
        assert_eq!(p.audio_bytes, Some(10));
        assert_eq!(
            p.qualities,
            vec![
                Quality { height: 1080, fps: 60, bytes: Some(1510), h264: true },
                Quality { height: 360, fps: 30, bytes: Some(100), h264: true },
            ]
        );
        assert_eq!((p.title.as_str(), p.duration_ms), ("T", Some(2500)));
    }

    #[test]
    fn upright_video_counts_its_width() {
        let f = [
            json!({"width": 1080, "height": 1920, "vcodec": "h265", "acodec": "aac", "filesize": 5}),
            json!({"width": 576, "height": 1024, "vcodec": "h264", "acodec": "aac", "format_note": "watermarked"}),
        ];
        assert_eq!(qualities(&f, None), vec![Quality { height: 1080, fps: 0, bytes: Some(5), h264: false }]);
    }

    #[test]
    fn a_post_with_several_videos_gives_its_first() {
        let post = json!({
            "_type": "playlist", "title": "Post by instagram", "uploader": "Instagram",
            "entries": [{"title": "", "duration": 4.0, "thumbnail": "https://x/1.jpg",
                "formats": [{"width": 720, "height": 1280, "vcodec": "avc1.64", "acodec": "none", "filesize": 9}]}]
        });
        let p = read_info(&post, "u".into()).unwrap();
        assert_eq!((p.title.as_str(), p.uploader.as_deref()), ("Post by instagram", Some("Instagram")));
        assert_eq!((p.duration_ms, p.qualities.len()), (Some(4000), 1));
        assert_eq!(p.thumbnail.as_deref(), Some("https://x/1.jpg"));
        let channel =
            json!({"_type": "playlist", "entries": [{"_type": "url", "url": "https://youtu.be/x"}]});
        assert!(matches!(read_info(&channel, "u".into()), Err(MoryError::DownloadLink(_))));
    }

    #[test]
    fn facebook_counters_leave_the_title() {
        assert_eq!(clean_title("9.9K views · 339 reactions | When your trying"), "When your trying");
        assert_eq!(clean_title("12 comments | Hi"), "Hi");
        for kept in ["2 Fast | 2 Furious", "AC | DC", "views | x", "9.9K views · 339 reactions | "] {
            assert_eq!(clean_title(kept), kept);
        }
    }

    #[test]
    fn lists_and_live_streams_are_refused() {
        let list = json!({"_type": "playlist"});
        assert!(matches!(read_info(&list, "u".into()), Err(MoryError::DownloadLink(_))));
        let live = json!({"_type": "video", "live_status": "is_live"});
        assert!(matches!(read_info(&live, "u".into()), Err(MoryError::DownloadUnavailable(_))));
    }

    fn engine() -> Engine {
        Engine { ytdlp: "y.exe".into(), deno: "d.exe".into(), ffmpeg_dir: "f".into() }
    }

    fn params(mode: Mode) -> DownloadParams {
        DownloadParams {
            mode,
            height: Some(720),
            audio_format: AudioFormat::Mp3,
            bitrate: 320,
            tags: true,
            h264: true,
        }
    }

    #[test]
    fn the_link_is_last_and_never_an_option() {
        let args = download_args(&engine(), "https://youtu.be/x", Path::new("d"), &params(Mode::Video));
        assert_eq!(args[args.len() - 2..], ["--".to_string(), "https://youtu.be/x".into()]);
        assert!(args.iter().any(|a| a.contains("res:720,")));
        assert!(!args.iter().any(|a| a == "-x"));
    }

    #[test]
    fn audio_asks_for_the_bit_rate_and_tags() {
        let args = download_args(&engine(), "u", Path::new("d"), &params(Mode::Audio));
        let after = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
        assert_eq!(after("--audio-quality").as_deref(), Some("320K"));
        assert_eq!(after("--audio-format").as_deref(), Some("mp3"));
        assert!(args.iter().any(|a| a == "--embed-thumbnail"));
        let plain = DownloadParams { tags: false, audio_format: AudioFormat::M4a, ..params(Mode::Audio) };
        let args = download_args(&engine(), "u", Path::new("d"), &plain);
        assert!(!args.iter().any(|a| a.starts_with("--embed") || a == "--audio-quality"));
    }

    #[test]
    fn h264_keeps_the_sound_and_falls_back_to_the_cpu() {
        let gpu = h264_args(Path::new("in.mp4"), Path::new("out.mp4"), true, 3600);
        let cpu = h264_args(Path::new("in.mp4"), Path::new("out.mp4"), false, 3600);
        let has =
            |args: &[String], pair: [&str; 2]| args.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1]);
        let hardware = if cfg!(target_os = "macos") { "h264_videotoolbox" } else { "h264_nvenc" };
        assert!(has(&gpu, ["-c:v", hardware]) && has(&cpu, ["-c:v", "libx264"]));
        assert!(has(&cpu, ["-c:a", "copy"]) && has(&cpu, ["-pix_fmt", "yuv420p"]));
        assert!(has(&gpu, ["-maxrate", "3600k"]) && has(&cpu, ["-bufsize", "7200k"]));
        assert_eq!(cpu.last().map(String::as_str), Some("out.mp4"));
    }

    #[test]
    fn tiktok_sound_is_the_video_sound() {
        let args = download_args(&engine(), "u", Path::new("d"), &params(Mode::Audio));
        assert!(args.iter().any(|a| a == "ba[format_id!=audio]/b"));
    }

    #[test]
    fn progress_runs_over_both_parts() {
        let mut m = Meter::default();
        assert!(m.line(r#"mory-plan|[{"filesize": 300}, {"filesize_approx": 100}]"#).is_none());
        let half = m.line("mory-dl|downloading|150|300|NA|1000.5|3").unwrap();
        assert_eq!((half.fraction, half.speed, half.eta), (Some(0.375), Some(1000.5), Some(3.0)));
        m.line("mory-dl|finished|300|300|NA|1|NA");
        assert_eq!(m.line("mory-dl|downloading|50|100|NA|1|NA").unwrap().fraction, Some(0.875));
        assert_eq!(m.line("mory-pp|started").unwrap().stage, Stage::Process);
        assert!(m.line("[youtube] x: Downloading webpage").is_none());
    }

    #[test]
    fn progress_without_a_plan_uses_the_part() {
        let mut m = Meter::default();
        m.line("mory-plan|[]");
        assert_eq!(m.line("mory-dl|downloading|50|NA|200|NA|NA").unwrap().fraction, Some(0.25));
        assert_eq!(m.line("mory-dl|downloading|50|NA|NA|NA|NA").unwrap().fraction, None);
        m.line("mory-plan|[{\"filesize\": 300}, {\"filesize\": null}]");
        assert_eq!(m.line("mory-dl|downloading|50|100|NA|NA|NA").unwrap().fraction, Some(0.5));
    }

    #[test]
    fn errors_say_what_happened() {
        let of = |s: &str| classify(&format!("exit code: 1: WARNING: x | ERROR: {s}")).code();
        assert_eq!(of("[youtube] aaa: This video is unavailable"), "downloadUnavailable");
        assert_eq!(of("[youtube] a: Private video. Sign in if you've been granted access"), "downloadLogin");
        assert_eq!(
            of("[TikTok] 67: Your IP address is blocked from accessing this post"),
            "downloadUnavailable"
        );
        assert_eq!(of("[youtube] a: Sign in to confirm you're not a bot. Use --cookies"), "downloadLogin");
        assert_eq!(of("[youtube] a: Requested format is not available"), "download");
        assert_eq!(
            of("[youtube] a: Unable to download API page: [Errno 11001] getaddrinfo failed"),
            "downloadOffline"
        );
        assert_eq!(of("unable to download video data: HTTP Error 403: Forbidden"), "download");
        let instagram = "[Instagram] Bk: Instagram sent an empty media response. Check if this post is \
            accessible in your browser without being logged-in. If it is not, then use --cookies-from-browser";
        assert_eq!(of(instagram), "downloadLogin");
        let silent = "Postprocessing: WARNING: unable to obtain file audio codec with ffprobe";
        assert_eq!(classify(&format!("exit code: 1: {silent}")).code(), "downloadNoSound");
        match classify("exit code: 1: ERROR: [youtube] aaa: Video gone | trailing") {
            MoryError::Download(t) => assert_eq!(t, "Video gone"),
            e => panic!("{e:?}"),
        }
    }

    /// Reads and downloads real links with the installed packs:
    /// `MORY_TEST_URLS="<link> <link>" cargo test -p mory-tools real_links -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_links() {
        let packs = mory_sidecar::packs::Packs::new(mory_core::paths::packs_dir());
        let ffmpeg = packs.ffmpeg().expect("ffmpeg pack");
        let engine = Engine {
            ytdlp: packs.ytdlp().expect("yt-dlp pack"),
            deno: packs.deno().expect("deno pack"),
            ffmpeg_dir: ffmpeg.parent().unwrap().to_path_buf(),
        };
        let ctx = JobContext::detached();
        let urls = std::env::var("MORY_TEST_URLS").expect("MORY_TEST_URLS");
        for (n, url) in urls.split_whitespace().enumerate() {
            let p = probe(&engine, url, &ctx).unwrap_or_else(|e| panic!("{url}: {e}"));
            println!("{url}\n  {:?} by {:?}, {:?} ms, {:?}", p.title, p.uploader, p.duration_ms, p.qualities);
            for mode in [Mode::Video, Mode::Audio] {
                let dir = std::env::temp_dir().join(format!("morytools-dl-test-{n}-{mode:?}"));
                let _ = std::fs::remove_dir_all(&dir);
                let params = DownloadParams { height: None, ..params(mode) };
                match run(&engine, url, &dir, &params, &ctx, |_| {}) {
                    Ok(file) => {
                        println!("  {mode:?}: {} ({} bytes)", file.display(), file.metadata().unwrap().len())
                    }
                    Err(e) => println!("  {mode:?}: {} {e}", e.code()),
                }
            }
        }
    }

    #[test]
    fn long_titles_become_short_names() {
        assert!(file_stem(&"слово ".repeat(100)).chars().count() <= 120);
        assert_eq!(file_stem("a  b\n c"), "a b c");
        assert!(!file_stem("AC/DC: live?").contains(['/', ':', '?']));
    }
}
