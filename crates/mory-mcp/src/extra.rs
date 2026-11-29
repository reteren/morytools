//! More of the app over MCP (D-101): Downloader, video stills and loops,
//! PSD/PSB and Editor projects, Font Maker. Same engine calls as the app's
//! commands; answers are as short as the other tools'.
//!
//! Tests are at the bottom.

use std::path::{Path, PathBuf};

use image::{ImageFormat, RgbaImage};
use mory_core::settings::Settings;
use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::ytdlp;
use mory_tools::av;
use mory_tools::downloader::{self, AudioFormat, DownloadParams, Engine, Mode, Stage};
use mory_tools::editor::project::{self, ProjectLayer, ProjectManifest};
use mory_tools::editor::{psd, psd_color};
use mory_tools::font_maker::{self, Format, Glyph, Metrics, Project, Spacing, UNITS_PER_EM};
use serde_json::{json, Map, Value};

use crate::general::produced;
use crate::preview;
use crate::util::{self, bad, Args, Reply, Scratch, ToolError, ToolResult};

fn save_png(img: &RgbaImage, path: &Path) -> Result<(), ToolError> {
    img.save_with_format(path, ImageFormat::Png).map_err(|e| bad(format!("{}: {e}", path.display())))
}

fn ext(path: &Path) -> String {
    mory_core::media::extension(path)
}

// ---------------------------------------------------------------- download

/// How long after a check a failed download may look for a newer yt-dlp
/// (the app's own value).
const CHECK_AFTER_FAILURE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

pub fn download(a: &Args, ctx: &JobContext) -> ToolResult {
    download_with(a, ctx, &util::settings())
}

fn download_with(a: &Args, ctx: &JobContext, settings: &Settings) -> ToolResult {
    util::online(settings)?;
    let s = &settings.downloader;
    let nightly = s.auto_update.then_some(s.nightly);
    match a.str("action").unwrap_or("fetch") {
        "update" => {
            let u = ytdlp::update(&util::packs(), s.nightly, ctx)?;
            Ok(Reply::json(&json!({ "version": u.version, "updated": u.updated })))
        }
        "probe" => {
            let url = downloader::clean_url(a.req_str("url")?)?;
            let engine = engine()?;
            Ok(Reply::json(&fresh(nightly, ctx, || downloader::probe(&engine, &url, ctx))?))
        }
        "fetch" => {
            let url = downloader::clean_url(a.req_str("url")?)?;
            let params = download_params(a, settings)?;
            let engine = engine()?;
            let dest = a
                .opt_path("outputDir")
                .or_else(|| s.folder.clone())
                .or_else(|| settings.output.folder.clone())
                .unwrap_or_else(default_folder);
            let probe = fresh(nightly, ctx, || downloader::probe(&engine, &url, ctx))?;
            let scratch = Scratch::new("download")?;
            let file = fresh(nightly, ctx, || {
                downloader::run(&engine, &url, &scratch.0, &params, ctx, |p| match p.stage {
                    Stage::Download => ctx.progress(p.fraction.unwrap_or(0.0) * 0.95),
                    Stage::Process => ctx.progress(0.95),
                })
            })?;
            std::fs::create_dir_all(&dest)?;
            let output =
                util::unique(dest.join(format!("{}.{}", downloader::file_stem(&probe.title), ext(&file))));
            // The scratch folder may be on another drive than the destination.
            if std::fs::rename(&file, &output).is_err() {
                std::fs::copy(&file, &output)?;
            }
            Ok(Reply::json(
                &json!({ "output": output, "title": probe.title, "bytes": util::file_size(&output) }),
            ))
        }
        other => Err(bad(format!("action {other:?}: fetch, probe or update"))),
    }
}

fn engine() -> MoryResult<Engine> {
    let packs = util::packs();
    let ffmpeg = packs.ffmpeg()?;
    packs.ffprobe()?;
    let dir = ffmpeg.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok(Engine { ytdlp: packs.ytdlp()?, deno: packs.deno()?, ffmpeg_dir: dir })
}

/// `work`, once more after a yt-dlp update when it failed the way an outdated
/// yt-dlp does (as the app's Downloader). `nightly` is `None` when updates on
/// their own are off.
fn fresh<T>(
    nightly: Option<bool>,
    ctx: &JobContext,
    mut work: impl FnMut() -> MoryResult<T>,
) -> MoryResult<T> {
    let error = match work() {
        Err(e @ (MoryError::Download(_) | MoryError::DownloadLogin(_))) => e,
        other => return other,
    };
    let packs = util::packs();
    if let Some(nightly) = nightly.filter(|_| ytdlp::due(&packs, CHECK_AFTER_FAILURE)) {
        match ytdlp::update(&packs, nightly, ctx) {
            Ok(u) if u.updated => return work(),
            Err(MoryError::Cancelled) => return Err(MoryError::Cancelled),
            _ => {}
        }
    }
    Err(error)
}

/// The Downloader's last choices, overridden by the arguments.
fn download_params(a: &Args, settings: &Settings) -> Result<DownloadParams, ToolError> {
    let s = &settings.downloader;
    let mode = match a.str("mode").unwrap_or(&s.mode) {
        "audio" => Mode::Audio,
        "video" => Mode::Video,
        other => return Err(bad(format!("mode {other:?}: video or audio"))),
    };
    let audio_format = match a.str("audioFormat").unwrap_or(&s.audio_format) {
        "m4a" => AudioFormat::M4a,
        "mp3" => AudioFormat::Mp3,
        other => return Err(bad(format!("audioFormat {other:?}: mp3 or m4a"))),
    };
    let height = match a.u32("height")? {
        Some(0) => None,
        Some(h) => Some(h),
        None => s.height,
    };
    Ok(DownloadParams {
        mode,
        height,
        audio_format,
        bitrate: a.u32("bitrate")?.unwrap_or(s.bitrate),
        tags: a.bool("tags").unwrap_or(s.tags),
        h264: a.bool("h264").unwrap_or(s.h264),
    })
}

/// `Pictures\morytools`, where the app saves when no folder is set.
fn default_folder() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Pictures").join("morytools")
}

// ---------------------------------------------------------------- video

const MAX_FRAMES: u32 = 48;

pub fn video(a: &Args, ctx: &JobContext) -> ToolResult {
    let input = a.input("input")?;
    let packs = util::packs();
    let ffmpeg = packs.ffmpeg()?;
    match a.str("action").unwrap_or("frame") {
        "frame" => {
            let output = util::output_for(a.opt_path("output"), &input, "frame", Some("png"));
            util::prepare_output(&input, &output)?;
            let at = a.u32("atMs")?.unwrap_or(0);
            av::frame(&ffmpeg, &input, u64::from(at), a.u32("height")?, &output, ctx)?;
            let (w, h) = image::image_dimensions(&output).map_err(|e| bad(e.to_string()))?;
            produced(a, json!({ "output": output, "width": w, "height": h }), &output)
        }
        "frames" => {
            let info = av::probe(&packs.ffprobe()?, &input, ctx)?;
            let count = a.u32("count")?.unwrap_or(12).clamp(1, MAX_FRAMES);
            let keep = a.opt_path("outputDir");
            let scratch = Scratch::new("frames")?;
            let dir = keep.clone().unwrap_or_else(|| scratch.0.clone());
            std::fs::create_dir_all(&dir)?;
            // Kept frames at full size unless asked; the sheet needs little.
            let height = a.u32("height")?.or(if keep.is_some() { None } else { Some(270) });
            let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let (mut times, mut images, mut files) = (Vec::new(), Vec::new(), Vec::new());
            for k in 0..u64::from(count) {
                ctx.check()?;
                // The middle of each of `count` equal parts: never past the end.
                let at = info.duration_ms * (2 * k + 1) / (2 * u64::from(count));
                let path = util::unique(dir.join(format!("{stem}_{:02}.png", k + 1)));
                av::frame(&ffmpeg, &input, at, height, &path, ctx)?;
                if a.bool("preview").unwrap_or(true) {
                    images.push(image::open(&path).map_err(|e| bad(e.to_string()))?.to_rgba8());
                }
                times.push(at);
                files.push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                ctx.progress((k + 1) as f32 / count as f32);
            }
            let mut v = json!({ "atMs": times });
            if keep.is_some() {
                v["outputDir"] = json!(dir);
                v["files"] = json!(files);
            }
            let mut r = Reply::json(&v);
            if !images.is_empty() {
                let (cell, columns) = if count <= 12 { (192, count.min(4)) } else { (128, 6) };
                r.push_png(&preview::encode(&preview::sheet(&images, cell, columns)?));
            }
            Ok(r)
        }
        "loops" => {
            let scratch = Scratch::new("loops")?;
            let found =
                av::loops::find(&ffmpeg, &packs.ffprobe()?, &input, &scratch.0.join("loop-scan.gray"), ctx)?;
            Ok(Reply::json(&json!({ "loops": found })))
        }
        other => Err(bad(format!("action {other:?}: frame, frames or loops"))),
    }
}

// ---------------------------------------------------------------- psd

pub fn psd(a: &Args, ctx: &JobContext) -> ToolResult {
    match a.req_str("action")? {
        "info" => psd_info(a, ctx),
        "layers" => psd_layers(a, ctx),
        "merged" => {
            let input = a.input("input")?;
            if is_project(&input) {
                return Err(bad("merged: PSD/PSB only"));
            }
            let img = psd::merged_image(&input, ctx)?;
            let output = util::output_for(a.opt_path("output"), &input, "merged", Some("png"));
            util::prepare_output(&input, &output)?;
            save_png(&img, &output)?;
            produced(a, json!({ "output": output, "width": img.width(), "height": img.height() }), &output)
        }
        "build" => psd_build(a, ctx),
        other => Err(bad(format!("action {other:?}: info, layers, merged or build"))),
    }
}

fn is_project(path: &Path) -> bool {
    ext(path) == "mtproj"
}

/// A document opened into `scratch`: its tree and, in depth-first order,
/// the picture of each layer (groups of a PSD have none).
struct Opened {
    manifest: ProjectManifest,
    files: Vec<Option<PathBuf>>,
    notes: Option<psd::PsdNotes>,
}

fn open(input: &Path, scratch: &Path, ctx: &JobContext) -> Result<Opened, ToolError> {
    fn walk(layers: &[ProjectLayer], out: &mut Vec<String>) {
        for l in layers {
            out.push(l.file.clone());
            walk(&l.children, out);
        }
    }
    let (manifest, notes) = if is_project(input) {
        (project::open(input, scratch)?.0, None)
    } else {
        let untagged = psd_color::Untagged::parse(&util::settings().editor.psd_untagged);
        let (manifest, _, notes) = psd::open_psd_in(input, scratch, untagged, ctx)?;
        (manifest, Some(notes))
    };
    let mut names = Vec::new();
    walk(&manifest.layers, &mut names);
    let files = names
        .iter()
        .enumerate()
        .map(|(i, file)| {
            // A project's layers are written as `<i>.png`; a PSD's as its own `layers/<n>.png`.
            let name =
                if notes.is_none() { format!("{i}.png") } else { file.strip_prefix("layers/")?.to_string() };
            Some(scratch.join(name)).filter(|p| p.is_file())
        })
        .collect();
    Ok(Opened { manifest, files, notes })
}

fn psd_info(a: &Args, ctx: &JobContext) -> ToolResult {
    let input = a.input("input")?;
    let scratch = Scratch::new("psd")?;
    let doc = open(&input, &scratch.0, ctx)?;
    fn node(l: &ProjectLayer, files: &[Option<PathBuf>], next: &mut usize) -> Value {
        let mut m = Map::new();
        let file = files.get(*next).cloned().flatten();
        *next += 1;
        m.insert("name".into(), json!(l.name));
        if !(l.kind.is_empty() || l.kind == "raster") {
            m.insert("kind".into(), json!(l.kind));
        }
        if (l.x, l.y) != (0, 0) {
            m.insert("at".into(), json!([l.x, l.y]));
        }
        if let Some((w, h)) = file.filter(|_| l.kind != "group").and_then(|f| image::image_dimensions(f).ok())
        {
            m.insert("size".into(), json!([w, h]));
        }
        if l.opacity < 1.0 {
            m.insert("opacity".into(), json!((f64::from(l.opacity) * 100.0).round() / 100.0));
        }
        if l.blend != "normal" {
            m.insert("blend".into(), json!(l.blend));
        }
        if !l.visible {
            m.insert("hidden".into(), json!(true));
        }
        if l.locked {
            m.insert("locked".into(), json!(true));
        }
        if l.mask.is_some() {
            m.insert("mask".into(), json!(true));
        }
        if !l.children.is_empty() {
            let children: Vec<Value> = l.children.iter().map(|c| node(c, files, next)).collect();
            m.insert("children".into(), json!(children));
        }
        Value::Object(m)
    }
    let mut next = 0;
    let layers: Vec<Value> = doc.manifest.layers.iter().map(|l| node(l, &doc.files, &mut next)).collect();
    let mut v = json!({ "size": [doc.manifest.width, doc.manifest.height], "layers": layers });
    if let Some(notes) = doc.notes {
        let notes = util::outcome(Path::new(""), &notes);
        let kept: Map<String, Value> = notes
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| {
                *k != "output" && !matches!(v, Value::Bool(false)) && *v != &json!(0) && *v != &json!([])
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !kept.is_empty() {
            v["notes"] = Value::Object(kept);
        }
    }
    Ok(Reply::json(&v))
}

fn psd_layers(a: &Args, ctx: &JobContext) -> ToolResult {
    let input = a.input("input")?;
    let scratch = Scratch::new("psd")?;
    let doc = open(&input, &scratch.0, ctx)?;
    let dir = match a.opt_path("outputDir") {
        Some(d) => d,
        None => {
            let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            util::unique(input.with_file_name(format!("{stem}_layers")))
        }
    };
    std::fs::create_dir_all(&dir)?;
    fn walk(layers: &[ProjectLayer], out: &mut Vec<(String, bool)>) {
        for l in layers {
            out.push((l.name.clone(), l.kind == "group"));
            walk(&l.children, out);
        }
    }
    let mut flat = Vec::new();
    walk(&doc.manifest.layers, &mut flat);
    let mut written = Vec::new();
    for ((name, group), file) in flat.iter().zip(&doc.files) {
        let Some(file) = file.as_ref().filter(|_| !group) else { continue };
        let stem = mory_core::naming::sanitize_file_stem(name);
        let dest = util::unique(dir.join(format!("{:02}_{stem}.png", written.len() + 1)));
        std::fs::copy(file, &dest)?;
        written.push(dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    }
    Ok(Reply::json(&json!({ "outputDir": dir, "files": written })))
}

fn psd_build(a: &Args, ctx: &JobContext) -> ToolResult {
    let output =
        a.opt_path("output").ok_or_else(|| bad("build: `output` (.psd, .psb or .mtproj) is required"))?;
    if !matches!(ext(&output).as_str(), "psd" | "psb" | "mtproj") {
        return Err(bad("build: `output` must end in .psd, .psb or .mtproj"));
    }
    let specs = match a.get("layers") {
        Some(Value::Array(v)) if !v.is_empty() => v,
        _ => return Err(bad("build: `layers` [{file, ...}] is required, bottom first")),
    };
    if specs.len() > 256 {
        return Err(bad("build: at most 256 layers"));
    }
    let scratch = Scratch::new("psd-build")?;
    let (mut layers, mut pngs) = (Vec::new(), Vec::new());
    let (mut right, mut bottom) = (1i64, 1i64);
    for (i, spec) in specs.iter().enumerate() {
        let l = Args(spec);
        let file = l.input("file")?;
        let img = mory_tools::imageio::load_oriented(&file)?.to_rgba8();
        let png = scratch.0.join(format!("{i}.png"));
        save_png(&img, &png)?;
        let int = |k: &str| -> Result<i32, ToolError> {
            let v = l.f64(k)?.unwrap_or(0.0);
            Ok(v.round().clamp(-1e6, 1e6) as i32)
        };
        let (x, y) = (int("x")?, int("y")?);
        right = right.max(i64::from(x) + i64::from(img.width()));
        bottom = bottom.max(i64::from(y) + i64::from(img.height()));
        let opacity = match l.f64("opacity")?.unwrap_or(1.0) {
            o if o > 1.0 => o / 100.0,
            o => o,
        };
        let blend = l.str("blend").unwrap_or("normal").to_string();
        if !psd::BLENDS.iter().any(|(_, n)| *n == blend) {
            let names: Vec<&str> = psd::BLENDS.iter().map(|(_, n)| *n).collect();
            return Err(bad(format!("blend {blend:?}: {}", names.join(", "))));
        }
        let name = l.str("name").map(str::to_string).unwrap_or_else(|| {
            file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        });
        layers.push(ProjectLayer {
            name,
            visible: l.bool("visible").unwrap_or(true),
            opacity: opacity.clamp(0.0, 1.0) as f32,
            blend,
            x,
            y,
            locked: false,
            file: String::new(),
            kind: String::new(),
            params: Value::Null,
            children: vec![],
            mask: None,
        });
        pngs.push(png);
    }
    let clamp = |n: i64| n.clamp(1, 300_000) as u32;
    let manifest = ProjectManifest {
        version: 2,
        width: a.u32("width")?.unwrap_or(clamp(right)),
        height: a.u32("height")?.unwrap_or(clamp(bottom)),
        layers,
        color: None,
        light: None,
    };
    if let Some(dir) = output.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    if is_project(&output) {
        project::save(&output, &manifest, &pngs)?;
    } else {
        psd::save_psd(&output, &manifest, &pngs, ctx)?;
    }
    Ok(Reply::json(&json!({
        "output": output,
        "size": [manifest.width, manifest.height],
        "layers": manifest.layers.len(),
        "bytes": util::file_size(&output),
    })))
}

// ---------------------------------------------------------------- font

pub fn font(a: &Args, _ctx: &JobContext) -> ToolResult {
    match a.str("action").unwrap_or("build") {
        "build" => {
            let p = font_project(a)?;
            let output = match (a.opt_path("output"), a.opt_path("input")) {
                (Some(o), _) => o,
                (None, Some(i)) if ext(&i) == "moryfont" => util::unique(i.with_extension("ttf")),
                _ => return Err(bad("build: `output` (.ttf) is required")),
            };
            if let Some(dir) = output.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            font_maker::build(&p, Format::Ttf, &output)?;
            let mut v = json!({ "output": output, "glyphs": p.glyphs.len(), "grid": p.grid });
            if let Some(save) = a.opt_path("save") {
                font_maker::save_project(&save, &p)?;
                v["save"] = json!(save);
            }
            let mut r = Reply::json(&v);
            if a.bool("preview").unwrap_or(true) {
                // Every glyph once, so the model sees what it made.
                let sample: String = p.glyphs.keys().take(64).map(String::as_str).collect();
                let scratch = Scratch::new("font")?;
                let png = scratch.0.join("sample.png");
                let size = (p.grid * 3).clamp(24, 96);
                let style = font_maker::render::TextPng { size, ..Default::default() };
                if font_maker::render::render_text(&p, &sample, &style, &png).is_ok() {
                    if let Ok(shown) =
                        preview::file(&png, preview::Options { max: 384, ..Default::default() })
                    {
                        r.push_png(&shown.png);
                    }
                }
            }
            Ok(r)
        }
        "render" => {
            let p = font_project(a)?;
            let text = a.req_str("text")?;
            let output = match (a.opt_path("output"), a.opt_path("input")) {
                (Some(o), _) => o,
                (None, Some(i)) => util::output_for(None, &i, "text", Some("png")),
                _ => return Err(bad("render: `output` (.png) is required")),
            };
            if let Some(dir) = output.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            let style = font_maker::render::TextPng {
                size: a.u32("size")?.unwrap_or((p.grid * 4).clamp(16, 512)),
                color: a.str("color").map(util::parse_hex).transpose()?.unwrap_or([0, 0, 0]),
                background: a.str("background").map(util::parse_hex).transpose()?,
                padding: 0.25,
            };
            let (w, h) = font_maker::render::render_text(&p, text, &style, &output)?;
            produced(a, json!({ "output": output, "width": w, "height": h }), &output)
        }
        "import" => {
            let input = a.input("input")?;
            let output =
                a.opt_path("output").unwrap_or_else(|| util::unique(input.with_extension("moryfont")));
            let p = font_maker::import::import_font(&input, &charset())?;
            font_maker::save_project(&output, &p)?;
            Ok(Reply::json(&json!({ "output": output, "glyphs": p.glyphs.len() })))
        }
        "install" => {
            let family = font_maker::install::install(&font_project(a)?)?;
            Ok(Reply::json(&json!({ "installed": family })))
        }
        other => Err(bad(format!("action {other:?}: build, render, import or install"))),
    }
}

/// Font Maker's characters (src/tools/font-maker/core/charset.ts), for import.
fn charset() -> Vec<String> {
    let range = |a: char, b: char| (a as u32..=b as u32).filter_map(char::from_u32).collect::<Vec<char>>();
    let mut chars: Vec<char> = Vec::new();
    for (a, b) in [('A', 'Z'), ('a', 'z'), ('А', 'Я'), ('а', 'я'), ('0', '9')] {
        chars.extend(range(a, b));
    }
    chars.extend("Ёё.,:;!?'\"-()[]{}/@#$%&*+=<>^_`|~".chars());
    chars.extend("ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖØÙÚÛÜÝÞŸŒŠŽŁŚĆŹŻĄĘŃČŘĞİŞ".chars());
    chars.extend("àáâãäåæçèéêëìíîïðñòóôõöøùúûüýþÿßœšžłśćźżąęńčřğış".chars());
    chars.extend("ҐґЄєІіЇїЎў«»„“”‘’–—…•·№§©®™°±×÷€₽£¥¢¿¡←↑→↓".chars());
    chars.into_iter().map(String::from).collect()
}

/// Rows of a glyph, top first, to the cells Font Maker stores: `[column,
/// row]` with row 0 on the baseline. `baseline` rows hang below it.
fn cells(rows: &[String], baseline: i32) -> Vec<[i32; 2]> {
    let h = rows.len() as i32;
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            if c != '.' && c != ' ' {
                out.push([x as i32, (h - 1 - i as i32) - baseline]);
            }
        }
    }
    out
}

/// One glyph argument: rows, or {rows, baseline, left, right}.
struct DrawnGlyph {
    rows: Vec<String>,
    baseline: i32,
    left: Option<i32>,
    right: Option<i32>,
}

fn drawn(ch: &str, v: &Value, baseline: i32) -> Result<DrawnGlyph, ToolError> {
    let rows_of = |v: &Value| -> Option<Vec<String>> {
        v.as_array()?.iter().map(|r| r.as_str().map(str::to_string)).collect()
    };
    let int = |k: &str| v.get(k).and_then(Value::as_i64).map(|n| n.clamp(-256, 256) as i32);
    let rows = rows_of(v).or_else(|| v.get("rows").and_then(rows_of));
    let rows = rows.filter(|r| !r.is_empty()).ok_or_else(|| bad(format!("glyph {ch:?}: rows of text")))?;
    Ok(DrawnGlyph {
        rows,
        baseline: int("baseline").unwrap_or(baseline),
        left: int("left"),
        right: int("right"),
    })
}

/// The project to build from: `input` (.moryfont) and/or `glyphs`.
fn font_project(a: &Args) -> Result<Project, ToolError> {
    let base = match a.opt_path("input") {
        Some(p) if ext(&p) == "moryfont" => Some(font_maker::load_project(&a.input("input")?)?),
        _ => None,
    };
    let glyphs = match a.get("glyphs") {
        Some(Value::Object(m)) if !m.is_empty() => m,
        Some(_) => return Err(bad("`glyphs` must be {\"A\": [rows], …}")),
        None => return base.ok_or_else(|| bad("`glyphs` or `input` (.moryfont) is required")),
    };
    if base.as_ref().is_some_and(|p| p.mode != font_maker::Mode::Pixel) {
        return Err(bad("`glyphs` add pixel glyphs; this project is drawn with the brush"));
    }
    let baseline = a.f64("baseline")?.unwrap_or(0.0).round().clamp(0.0, 255.0) as i32;
    let mut list = Vec::new();
    for (ch, v) in glyphs {
        if ch.chars().count() != 1 {
            return Err(bad(format!("glyph {ch:?}: one character per key")));
        }
        list.push((ch.clone(), drawn(ch, v, baseline)?));
    }
    let above = list.iter().map(|(_, g)| g.rows.len() as i32 - g.baseline).max().unwrap_or(1).max(1);
    let below = list.iter().map(|(_, g)| g.baseline).max().unwrap_or(0).max(0);
    let mut p = base.unwrap_or_else(|| {
        let grid = a.u32("grid").ok().flatten().unwrap_or((above + below) as u32).clamp(4, 256);
        let cell = UNITS_PER_EM as f32 / grid as f32;
        let gap = a.u32("spacing").ok().flatten().unwrap_or(1) as f32;
        let descender = -(below as f32 * cell).round() as i32;
        Project {
            name: a.str("name").unwrap_or("Pixel Font").to_string(),
            mode: font_maker::Mode::Pixel,
            grid,
            metrics: Metrics { ascender: UNITS_PER_EM + descender, descender, ..Metrics::default() },
            spacing: Spacing {
                left: 0,
                right: (gap * cell).round() as i32,
                space: ((0.3 * grid as f32).round().max(2.0) * cell).round() as i32,
            },
            ..Project::default()
        }
    });
    let cell = UNITS_PER_EM as f32 / p.grid.clamp(4, 256) as f32;
    let units = |n: i32| (n as f32 * cell).round() as i32;
    for (ch, g) in list {
        let glyph = Glyph {
            cells: cells(&g.rows, g.baseline),
            left: g.left.map(units),
            right: g.right.map(units),
            ..Glyph::default()
        };
        p.glyphs.insert(ch, glyph);
    }
    // Heights from what is drawn: the tallest capital, and the x.
    let top = |g: &Glyph| g.cells.iter().map(|c| c[1] + 1).max().unwrap_or(0);
    let cap = p
        .glyphs
        .iter()
        .filter(|(k, _)| k.chars().next().is_some_and(char::is_uppercase))
        .map(|(_, g)| top(g))
        .max()
        .map(units)
        .unwrap_or(p.metrics.ascender);
    p.metrics.cap_height = cap;
    p.metrics.x_height = p.glyphs.get("x").map(|g| units(top(g))).unwrap_or(cap * 5 / 7);
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn first_json(r: &Reply) -> Value {
        serde_json::from_str(r.content[0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn rows_become_cells_above_the_baseline() {
        let rows = vec!["#.".to_string(), "##".to_string()];
        assert_eq!(cells(&rows, 0), vec![[0, 1], [0, 0], [1, 0]]);
        assert_eq!(cells(&rows, 1), vec![[0, 0], [0, -1], [1, -1]]);
    }

    #[test]
    fn a_pixel_font_is_built_from_rows() {
        let dir = tempfile::tempdir().unwrap();
        let (ttf, saved) = (dir.path().join("f.ttf"), dir.path().join("f.moryfont"));
        let args = json!({
            "glyphs": {
                "A": [".#.", "#.#", "###", "#.#"],
                "p": { "rows": ["##.", "#.#", "##.", "#.."], "baseline": 1 },
            },
            "output": ttf, "save": saved, "preview": false,
        });
        let r = font(&Args(&args), &JobContext::detached()).unwrap();
        assert_eq!(first_json(&r)["glyphs"], 2);
        assert_eq!(std::fs::read(&ttf).unwrap()[..4], [0, 1, 0, 0]);
        let p = font_maker::load_project(&saved).unwrap();
        assert_eq!(p.grid, 5, "4 rows above the baseline, 1 below");
        assert_eq!(p.metrics.ascender - p.metrics.descender, UNITS_PER_EM);
        assert!(p.glyphs["p"].cells.iter().any(|c| c[1] < 0), "p hangs below the baseline");
        assert_eq!(p.metrics.cap_height, 800, "A is 4 of 5 cells tall");
    }

    #[test]
    fn layers_go_into_a_psd_and_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.png"), dir.path().join("b.png"));
        RgbaImage::from_pixel(4, 3, Rgba([200, 0, 0, 255])).save(&a).unwrap();
        RgbaImage::from_pixel(2, 2, Rgba([0, 0, 200, 255])).save(&b).unwrap();
        let ctx = JobContext::detached();
        for doc in ["doc.psd", "doc.mtproj"] {
            let doc = dir.path().join(doc);
            let build = json!({ "action": "build", "output": doc, "layers": [
                { "file": a },
                { "file": b, "name": "Top", "x": 1, "y": 1, "opacity": 0.5, "blend": "multiply" },
            ] });
            psd(&Args(&build), &ctx).unwrap();
            let info = first_json(&psd(&Args(&json!({ "action": "info", "input": doc })), &ctx).unwrap());
            assert_eq!(info["size"], json!([4, 3]), "{info}");
            assert_eq!(info["layers"][1]["name"], "Top", "{info}");
            assert_eq!(info["layers"][1]["blend"], "multiply", "{info}");
            assert_eq!(info["layers"][1]["opacity"], 0.5, "{info}");
            let out = dir.path().join(format!("{}_out", ext(&doc)));
            let layers = json!({ "action": "layers", "input": doc, "outputDir": out });
            let v = first_json(&psd(&Args(&layers), &ctx).unwrap());
            assert_eq!(v["files"].as_array().unwrap().len(), 2, "{v}");
            assert!(out.join("02_Top.png").is_file(), "{v}");
        }
    }

    #[test]
    fn downloads_wait_for_the_network_setting() {
        let mut settings = Settings::default();
        settings.privacy.allow_network = false;
        let args = json!({ "url": "https://youtu.be/aqz-KE-bpKQ" });
        let e = download_with(&Args(&args), &JobContext::detached(), &settings).err().unwrap();
        assert!(matches!(e, ToolError::Mory(MoryError::NetworkOff)), "{e}");
    }

    #[test]
    fn the_import_set_is_font_makers() {
        let set = charset();
        // Latin, Cyrillic with Ё, digits, punctuation, accents, more Cyrillic, symbols.
        assert_eq!(set.len(), 26 * 2 + 33 * 2 + 10 + 31 + 47 + 48 + 10 + 32);
        assert!(set.iter().any(|c| c == "Ё") && set.iter().any(|c| c == "₽"));
    }
}
