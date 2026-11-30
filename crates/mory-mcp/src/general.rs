//! Every other morytools tool. Each one builds the engine's own `Params`
//! from a few friendly arguments (the same ones the CLI has), lets `params`
//! override anything (the camelCase JSON the app sends), and calls
//! `mory_tools::<tool>::run`.

use std::path::{Path, PathBuf};

use mory_core::{JobContext, MediaKind, MoryError, ToolId};
use mory_sidecar::{install, packs as pk};
use mory_tools::crop_stretch::{self, CropRect, CropStretchParams, OutputSize, ResampleFilter};
use serde_json::{json, Value};

use crate::preview::{self, Backdrop, Options};
use crate::util::{self, bad, file_size, Args, Reply, Scratch, ToolError, ToolResult};

fn is_av(path: &Path) -> bool {
    mory_tools::needs_ffmpeg(&mory_core::media::extension(path))
}

/// The answer of a file-producing tool, with a preview of the result when it
/// is a picture.
pub(crate) fn produced(a: &Args, summary: Value, output: &Path) -> ToolResult {
    let mut r = Reply::json(&summary);
    let picture = MediaKind::from_path(output).is_raster() || mory_core::media::extension(output) == "ico";
    if picture && a.bool("preview").unwrap_or(true) {
        let o = Options { max: a.u32("previewSize")?.unwrap_or(256), ..Options::default() };
        if let Ok(shown) = preview::file(output, o) {
            r.push_png(&shown.png);
        }
    }
    Ok(r)
}

fn filter_arg(a: &Args, default: ResampleFilter) -> Result<ResampleFilter, ToolError> {
    match a.str("filter") {
        None => Ok(default),
        Some(f) => ResampleFilter::parse(f).ok_or_else(|| bad("filter: lanczos|bicubic|bilinear|nearest")),
    }
}

// ---------------------------------------------------------------- status & packs

/// What can run now, in a few words: the tools that need packs, and the
/// packs still missing (`packs` lists them all).
pub fn status(_a: &Args) -> ToolResult {
    let packs = util::packs();
    let missing: Vec<&str> = install::SOURCES
        .iter()
        .filter(|s| install::read_manifest(&packs, s.id).is_none())
        .map(|s| s.id)
        .collect();
    let needs = |ids: &[&str]| ids.iter().all(|id| packs.is_installed(id));
    let s = util::settings();
    Ok(Reply::json(&json!({
        "version": env!("CARGO_PKG_VERSION"),
        "ready": {
            "removeBackground": needs(&[pk::ONNXRUNTIME, pk::BIREFNET]),
            "upscale": needs(&[pk::REALESRGAN]),
            "videoAudio": needs(&[pk::FFMPEG]),
            "download": needs(&[pk::FFMPEG, pk::YTDLP, pk::DENO]),
            "pdf": needs(&[pk::MUPDF]),
        },
        "network": s.privacy.allow_network,
        "missingPacks": missing,
    })))
}

pub fn packs(a: &Args, ctx: &JobContext) -> ToolResult {
    let packs = util::packs();
    match a.str("action").unwrap_or("list") {
        "list" => {
            let mb = |b: u64| (b as f64 / 100_000.0).round() / 10.0;
            let list: Vec<Value> = install::SOURCES
                .iter()
                .map(|s| {
                    let mut v = json!({ "id": s.id, "version": s.version, "downloadMb": mb(s.size) });
                    if let Some(m) = install::read_manifest(&packs, s.id) {
                        v["installed"] = json!(m.version);
                    }
                    v
                })
                .collect();
            Ok(Reply::json(&json!({ "folder": packs.root(), "packs": list })))
        }
        "download" => {
            util::online(&util::settings())?;
            let id = a.req_str("id")?;
            let source = install::source(id).ok_or_else(|| bad(format!("unknown pack {id}")))?;
            std::fs::create_dir_all(packs.root())?;
            let ext = source.url.rsplit('.').next().unwrap_or("zip");
            let zip = packs.root().join(format!(".download-{id}.{ext}"));
            let result = install::download(source, &zip, ctx, 0.8)
                .and_then(|()| install::install_zip(&packs, &zip, ctx, 0.8));
            let _ = std::fs::remove_file(&zip);
            let m = result?;
            Ok(Reply::json(&json!({ "installed": m.id, "version": m.version, "files": m.files.len() })))
        }
        "install" => {
            let file = a.input("file")?;
            let m = install::install_zip(&packs, &file, ctx, 0.0)?;
            Ok(Reply::json(&json!({ "installed": m.id, "version": m.version, "files": m.files.len() })))
        }
        "remove" => {
            let id = a.req_str("id")?;
            install::remove(&packs, id)?;
            Ok(Reply::json(&json!({ "removed": id })))
        }
        other => Err(bad(format!("action {other:?}: list|download|install|remove"))),
    }
}

// ---------------------------------------------------------------- look

pub fn image_info(a: &Args, ctx: &JobContext) -> ToolResult {
    let input = a.input("input")?;
    let ext = mory_core::media::extension(&input);
    let kind = MediaKind::from_path(&input);
    let opens: Vec<&str> =
        ToolId::ALL.iter().filter(|t| mory_tools::opens(**t, &ext)).map(|t| t.as_str()).collect();
    let mut info = json!({
        "kind": format!("{kind:?}").to_lowercase(),
        "bytes": file_size(&input),
        "openedBy": opens,
    });
    if is_av(&input) {
        match util::packs().ffprobe() {
            Ok(ffprobe) => {
                info["media"] =
                    serde_json::to_value(mory_tools::av::probe(&ffprobe, &input, ctx)?).unwrap_or_default()
            }
            Err(_) => info["media"] = json!("install the ffmpeg pack to probe video and audio"),
        }
    } else if kind.is_raster() || ext == "ico" {
        if let Ok((w, h)) = mory_tools::imageio::dimensions(&input) {
            info["width"] = json!(w);
            info["height"] = json!(h);
        }
        if let Ok(Some(anim)) = crop_stretch::probe_animation(&input) {
            info["animation"] = json!({ "frames": anim.frame_count, "durationMs": anim.duration_ms });
        }
        if let Ok(img) = mory_tools::imageio::load_oriented(&input) {
            info["hasAlpha"] = json!(img.color().has_alpha());
            let rgba = img.to_rgba8();
            info["pixelArtLikely"] = json!(mory_tools::pixel_art::looks_like_pixel_art(&rgba));
            if let Some(g) = crate::pitch::grid(&rgba) {
                info["pseudoPixelGrid"] = json!({
                    "blockPx": g.pitch.pitch,
                    "confidence": (g.pitch.confidence * 1000.0).round() / 1000.0,
                    "repixAutoSize": g.size,
                });
            }
        }
    }
    Ok(Reply::json(&info))
}

pub fn view_image(a: &Args) -> ToolResult {
    let input = a.input("input")?;
    let o = Options {
        max: a.u32("maxSize")?.unwrap_or(768),
        backdrop: Backdrop::parse(a.str("background"))?,
        grid: a.bool("grid").unwrap_or(false),
    };
    let shown = preview::file(&input, o)?;
    let (w, h) = mory_tools::imageio::dimensions(&input)?;
    let mut r = Reply::text(format!(
        "{w}x{h}, shown at {}x{} ({}x)",
        shown.width,
        shown.height,
        (shown.scale * 100.0).round() / 100.0
    ));
    r.push_png(&shown.png);
    Ok(r)
}

// ---------------------------------------------------------------- crop & stretch

pub fn crop_stretch(a: &Args, ctx: &JobContext) -> ToolResult {
    let input = a.input("input")?;
    let video = is_av(&input);
    let crop = match a.get("crop") {
        None => None,
        Some(c) => Some(
            serde_json::from_value::<CropRect>(c.clone())
                .map_err(|_| bad("crop: {x, y, width, height} in source pixels"))?,
        ),
    };
    let (cw, ch) = match crop {
        Some(r) => (r.width, r.height),
        None if video => {
            let info = mory_tools::av::probe(&util::packs().ffprobe()?, &input, ctx)?;
            info.video.map_or((0, 0), |v| (v.width, v.height))
        }
        None => crop_stretch::probe_animation(&input)?
            .map(|i| (i.width, i.height))
            .map_or_else(|| mory_tools::imageio::dimensions(&input), Ok)?,
    };
    let (w, h, scale) = (a.u32("width")?, a.u32("height")?, a.f64("scale")?);
    let keep = a.bool("keepAspect").unwrap_or(true);
    let output_size = match (w, h, scale) {
        (_, _, Some(s)) if s > 0.0 => {
            let side = |n: u32| ((f64::from(n) * s).round() as u32).max(1);
            Some(OutputSize { width: side(cw), height: side(ch) })
        }
        (Some(w), Some(h), _) => Some(OutputSize { width: w, height: h }),
        (Some(w), None, _) if keep && cw > 0 => Some(OutputSize {
            width: w,
            height: ((f64::from(ch) * f64::from(w) / f64::from(cw)).round() as u32).max(1),
        }),
        (None, Some(h), _) if keep && ch > 0 => Some(OutputSize {
            width: ((f64::from(cw) * f64::from(h) / f64::from(ch)).round() as u32).max(1),
            height: h,
        }),
        (Some(w), None, _) => Some(OutputSize { width: w, height: ch }),
        (None, Some(h), _) => Some(OutputSize { width: cw, height: h }),
        _ => None,
    };
    let params = CropStretchParams {
        crop,
        output: output_size,
        filter: filter_arg(a, ResampleFilter::default())?,
        start_ms: a.u32("startMs")?.map(u64::from),
        end_ms: a.u32("endMs")?.map(u64::from),
        speed: a.f64("speed")?.unwrap_or(1.0),
        tracks: Default::default(),
    };
    let params = a.with_params(params)?;
    let output = util::output_for(a.opt_path("output"), &input, ToolId::CropStretch.file_suffix(), None);
    util::prepare_output(&input, &output)?;
    let out = if video {
        let packs = util::packs();
        mory_tools::av::crop_stretch::run(
            &packs.ffmpeg()?,
            &packs.ffprobe()?,
            &input,
            &output,
            &params,
            a.bool("cpu").unwrap_or(false),
            ctx,
        )?
    } else {
        crop_stretch::run(&input, &output, &params, ctx)?
    };
    produced(a, util::outcome(&output, &out), &output)
}

// ---------------------------------------------------------------- compress

pub fn compress(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::compress;
    let input = a.input("input")?;
    let strength = a.u32("strength")?.unwrap_or(u32::from(compress::DEFAULT_STRENGTH)).min(100) as u8;
    let mut params = compress::CompressParams::with_strength(strength);
    if let Some(mb) = a.f64("targetMb")? {
        params.av.target_mb = Some(mb);
    }
    params.av.cpu_only = a.bool("cpu").unwrap_or(false);
    let params = a.with_params(params)?;
    let output = util::output_for(a.opt_path("output"), &input, ToolId::Compress.file_suffix(), None);
    util::prepare_output(&input, &output)?;
    let out = match MediaKind::from_path(&input) {
        MediaKind::Video | MediaKind::Audio => {
            let packs = util::packs();
            mory_tools::av::compress::run(
                &packs.ffmpeg()?,
                &packs.ffprobe()?,
                &input,
                &output,
                params.strength,
                &params.av,
                ctx,
            )?
        }
        _ => compress::run(&input, &output, &params, ctx)?,
    };
    let saved = 100.0 - out.bytes as f64 / out.original_bytes.max(1) as f64 * 100.0;
    let mut v = util::outcome(&output, &out);
    v["savedPercent"] = json!((saved * 10.0).round() / 10.0);
    produced(a, v, &output)
}

// ---------------------------------------------------------------- texture ripper

pub fn texture_rip(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::texture_ripper::{self, Point, Region, RipParams};
    let input = a.input("input")?;
    let quads = a.get("quads").and_then(Value::as_array).ok_or_else(|| {
        bad("`quads`: list of 4 corners each, [[x1,y1],[x2,y2],[x3,y3],[x4,y4]] clockwise from top-left")
    })?;
    let (w, h) = (a.u32("width")?, a.u32("height")?);
    let mut regions = Vec::new();
    for (i, q) in quads.iter().enumerate() {
        let flat: Vec<f64> = match q {
            Value::Array(items) => items
                .iter()
                .flat_map(|p| match p {
                    Value::Array(xy) => xy.iter().filter_map(Value::as_f64).collect::<Vec<_>>(),
                    v => v.as_f64().into_iter().collect(),
                })
                .collect(),
            _ => Vec::new(),
        };
        let [x1, y1, x2, y2, x3, y3, x4, y4] = flat[..] else {
            return Err(bad(format!("quads[{i}]: expected 4 points (8 numbers)")));
        };
        let p = |x, y| Point { x, y };
        regions.push(Region {
            corners: [p(x1, y1), p(x2, y2), p(x3, y3), p(x4, y4)],
            width: w,
            height: h,
            rotate: 0,
            flip: false,
        });
    }
    let params = a.with_params(RipParams { regions })?;
    let output =
        util::output_for(a.opt_path("output"), &input, ToolId::TextureRipper.file_suffix(), Some("png"));
    util::prepare_output(&input, &output)?;
    let out = texture_ripper::run(&input, &output, &params, ctx)?;
    produced(a, util::outcome(&output, &out), &output)
}

// ---------------------------------------------------------------- upscale

pub fn upscale(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::upscale::{self, UpscaleParams};
    let packs = util::packs();
    let exe = packs.realesrgan()?;
    let models = upscale::list_models(&[(packs.dir(pk::REALESRGAN).join("models"), true)]);
    if a.bool("listModels").unwrap_or(false) || a.str("input").is_none() {
        let list: Vec<Value> =
            models.iter().map(|m| json!({ "model": m.name, "scales": m.scales })).collect();
        return Ok(Reply::json(&json!({ "models": list })));
    }
    let input = a.input("input")?;
    let params = UpscaleParams {
        model: a.str("model").unwrap_or("realesrgan-x4plus").to_string(),
        scale: a.f64("scale")?.unwrap_or(4.0),
        tta: a.bool("tta").unwrap_or(false),
    };
    let params = a.with_params(params)?;
    let output = util::output_for(a.opt_path("output"), &input, ToolId::Upscale.file_suffix(), None);
    util::prepare_output(&input, &output)?;
    let scratch = Scratch::new("upscale")?;
    let out = upscale::run(&exe, &models, &input, &output, &scratch.0, &params, ctx)?;
    produced(a, util::outcome(&output, &out), &output)
}

// ---------------------------------------------------------------- remove background

pub fn remove_background(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::remove_bg::{self, RemoveBgParams};
    let input = a.input("input")?;
    let packs = util::packs();
    let id = pk::BIREFNET;
    let file = packs.dir(id).join("models").join(format!("{id}.onnx"));
    if !file.is_file() {
        return Err(MoryError::PackMissing(id.into()).into());
    }
    let model = remove_bg::Model {
        runtime: packs.onnxruntime()?,
        file,
        brush: packs.dir(pk::SAM2).join("models"),
        gpu: a.bool("gpu").unwrap_or(true),
    };
    let params = RemoveBgParams {
        decontaminate: a.bool("cleanEdges").unwrap_or(true),
        hard_edges: a.bool("hardEdges").unwrap_or(false),
        strokes: Vec::new(),
    };
    let params = a.with_params(params)?;
    let output =
        util::output_for(a.opt_path("output"), &input, ToolId::RemoveBackground.file_suffix(), Some("png"));
    util::prepare_output(&input, &output)?;
    let out = remove_bg::run(&model, &input, &output, &params, ctx)?;
    produced(a, util::outcome(&output, &out), &output)
}

// ---------------------------------------------------------------- ico

pub fn ico_generate(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::ico_generator::{self, Hotspot, IcoOutput, IcoParams, IcoStorage, SizeParams};
    let input = a.input("input")?;
    let ext = mory_core::media::extension(&input);
    if matches!(ext.as_str(), "ico" | "cur") && a.str("output").is_none() && a.get("sizes").is_none() {
        let entries: Vec<Value> = ico_generator::entries(&input)?
            .iter()
            .map(|e| {
                let i = &e.info;
                json!({ "width": i.width, "height": i.height, "bitsPerPixel": i.bits_per_pixel, "png": i.png, "hotspot": i.hotspot })
            })
            .collect();
        return Ok(Reply::json(&json!({ "entries": entries })));
    }
    let filter = filter_arg(a, ResampleFilter::Lanczos)?;
    let sizes: Vec<u32> = if a.get("sizes").is_some() {
        a.num_list("sizes")?.into_iter().map(|v| v as u32).collect()
    } else if a.str("preset") == Some("all") {
        ico_generator::SIZES.to_vec()
    } else {
        ico_generator::WINDOWS_SIZES.to_vec()
    };
    let hotspot = match a.get("hotspot") {
        None => None,
        Some(h) => {
            Some(serde_json::from_value::<Hotspot>(h.clone()).map_err(|_| bad("hotspot: {x, y} as 0..1"))?)
        }
    };
    let output_kind = match (a.str("preset"), hotspot) {
        (Some("favicon"), _) => IcoOutput::Favicon,
        (_, Some(_)) => IcoOutput::Cur,
        _ => IcoOutput::Ico,
    };
    let params = IcoParams {
        output: output_kind,
        sizes: sizes.into_iter().map(|size| SizeParams { size, filter, source: None }).collect(),
        storage: if a.bool("png").unwrap_or(false) { IcoStorage::Png } else { IcoStorage::Auto },
        hotspot,
    };
    let params = a.with_params(params)?;
    let output = util::output_for(
        a.opt_path("output"),
        &input,
        ToolId::IcoGenerator.file_suffix(),
        Some(params.output.extension()),
    );
    util::prepare_output(&input, &output)?;
    let out = ico_generator::run(&input, &output, &params, ctx)?;
    produced(a, util::outcome(&output, &out), &output)
}

// ---------------------------------------------------------------- metadata

pub fn metadata(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::metadata::{self, StripMode, StripParams};
    let input = a.input("input")?;
    let image = metadata::is_image(&input);
    match a.str("action").unwrap_or("read") {
        "read" => {
            let report = if image {
                metadata::read_image(&input)?
            } else {
                metadata::av::read(&util::packs().ffprobe()?, &input, ctx)?
            };
            Ok(Reply::json(&report))
        }
        "strip" => {
            let mode: StripMode = match a.str("mode") {
                None => StripMode::All,
                Some(m) => serde_json::from_value(json!(m))
                    .map_err(|_| bad("mode: all|gps|camera|keep-copyright"))?,
            };
            let output = util::output_for(a.opt_path("output"), &input, ToolId::Metadata.file_suffix(), None);
            util::prepare_output(&input, &output)?;
            let out = if image {
                metadata::strip_image(&input, &output, &StripParams { mode }, ctx)?
            } else {
                if mode != StripMode::All {
                    return Err(bad("video and audio: only mode \"all\""));
                }
                metadata::av::strip(&util::packs().ffmpeg()?, &input, &output, ctx)?
            };
            Ok(Reply::json(&util::outcome(&output, &out)))
        }
        other => Err(bad(format!("action {other:?}: read|strip"))),
    }
}

// ---------------------------------------------------------------- palette

pub fn palette(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::color_picker::{self, PaletteMethod, PaletteParams};
    let input = a.input("input")?;
    // `"#rrggbb 12.5%"`: a colour and its part, in one short string.
    let shade = |c: &color_picker::PaletteColor| {
        format!(
            "#{} {}%",
            color_picker::hex(c.rgb).trim_start_matches('#'),
            (c.share * 1000.0).round() / 10.0
        )
    };
    if let Some(near) = a.str("similarTo") {
        let rgb = util::parse_hex(near)?;
        let img = mory_tools::imageio::load_oriented(&input)?.to_rgba8();
        let found = color_picker::similar_of(&img, rgb, a.u32("colors")?.unwrap_or(8), None, ctx)?;
        let colors: Vec<String> = found.colors.iter().map(shade).collect();
        let coverage = format!("{}%", (found.coverage * 1000.0).round() / 10.0);
        return Ok(Reply::json(&json!({ "coverage": coverage, "colors": colors })));
    }
    let params = PaletteParams {
        count: a.u32("colors")?.unwrap_or(8),
        method: if a.str("method") == Some("median-cut") {
            PaletteMethod::MedianCut
        } else {
            PaletteMethod::Kmeans
        },
        ignore_extremes: a.bool("ignoreExtremes").unwrap_or(false),
    };
    let params = a.with_params(params)?;
    let colors = color_picker::palette(&input, &params, ctx)?;
    let list: Vec<String> = colors.iter().map(shade).collect();
    let mut summary = json!({ "colors": list });
    if let Some(out) = a.opt_path("export") {
        let name = input.file_stem().and_then(|s| s.to_str()).unwrap_or("palette");
        let bytes = color_picker::export(&colors, name, &out)?;
        summary["exported"] = json!({ "path": out, "bytes": bytes });
    }
    Ok(Reply::json(&summary))
}

// ---------------------------------------------------------------- sprite sheets

pub fn sheet_slice(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::sprite_sheet::{self, SliceMethod, SliceOutput, SliceParams};
    let input = a.input("input")?;
    let pair = |name: &str, d: (u32, u32)| -> Result<(u32, u32), ToolError> {
        let v = a.num_list(name)?;
        Ok(match v[..] {
            [] => d,
            [n] => (n as u32, n as u32),
            [x, y, ..] => (x as u32, y as u32),
        })
    };
    let (cell_w, cell_h) = pair("cell", (32, 32))?;
    let (margin_x, margin_y) = pair("margin", (0, 0))?;
    let (spacing_x, spacing_y) = pair("spacing", (0, 0))?;
    let output_kind = match a.str("as") {
        None | Some("frames") => SliceOutput::Frames,
        Some("gif") => SliceOutput::Gif,
        Some("webp") => SliceOutput::Webp,
        Some(o) => return Err(bad(format!("as {o:?}: frames|gif|webp"))),
    };
    let params = SliceParams {
        method: if a.bool("auto").unwrap_or(false) { SliceMethod::Auto } else { SliceMethod::Grid },
        cell_w,
        cell_h,
        margin_x,
        margin_y,
        spacing_x,
        spacing_y,
        skip_empty: a.bool("skipEmpty").unwrap_or(false),
        output: output_kind,
        fps: a.f64("fps")?.unwrap_or(12.0),
    };
    let params = a.with_params(params)?;
    let output = util::output_for(a.opt_path("output"), &input, "frames", Some(params.output.extension()));
    util::prepare_output(&input, &output)?;
    let out = sprite_sheet::slice(&input, &output, &params, ctx)?;
    Ok(Reply::json(&util::outcome(&output, &out)))
}

pub fn sheet_pack(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::sprite_sheet::{self, JsonFormat, PackLayout, PackParams};
    let inputs: Vec<PathBuf> = a.str_list("inputs").iter().map(|s| util::to_path(s)).collect();
    let first =
        inputs.first().ok_or_else(|| bad("`inputs` (pictures, an animation or a video) is required"))?;
    for i in &inputs {
        if !i.exists() {
            return Err(bad(format!("file not found: {}", i.display())));
        }
    }
    let params = PackParams {
        layout: if a.bool("grid").unwrap_or(false) { PackLayout::Grid } else { PackLayout::Maxrects },
        columns: a.u32("columns")?,
        trim: a.bool("trim").unwrap_or(false),
        padding: a.u32("padding")?.unwrap_or(2),
        extrude: a.u32("extrude")?.unwrap_or(0),
        power_of_two: a.bool("powerOfTwo").unwrap_or(false),
        max_size: a.u32("maxSize")?.unwrap_or(4096),
        every_nth: a.u32("everyNth")?.unwrap_or(1),
    };
    let params = a.with_params(params)?;
    let output = a.opt_path("output").unwrap_or_else(|| {
        let stem = first.file_stem().and_then(|s| s.to_str()).unwrap_or("sheet");
        util::unique(first.with_file_name(format!("{stem}_sheet.png")))
    });
    if let Some(d) = output.parent() {
        std::fs::create_dir_all(d)?;
    }
    let video = inputs.iter().any(|p| is_av(p));
    let ffmpeg = if video { Some(util::packs().ffmpeg()?) } else { None };
    let scratch = Scratch::new("sheet")?;
    let atlas = sprite_sheet::pack(&inputs, &output, &params, ffmpeg.as_deref(), &scratch.0, ctx)?;
    let format = if a.str("json") == Some("simple") { JsonFormat::Simple } else { JsonFormat::TexturePacker };
    let json_path = sprite_sheet::write_atlas(&output, &atlas, format)?;
    produced(
        a,
        json!({ "output": output, "atlas": json_path, "frames": atlas.frames.len(), "width": atlas.width, "height": atlas.height }),
        &output,
    )
}

// ---------------------------------------------------------------- convert

pub fn convert(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::converter::{self, ConvertParams};
    let input = a.input("input")?;
    let ext = mory_core::media::extension(&input);
    let packs = util::packs();
    let Some(format) = a.str("format").map(str::to_ascii_lowercase) else {
        let targets: Vec<Value> = converter::targets(&ext)
            .iter()
            .map(|t| {
                let missing: Vec<&str> = t.packs.iter().copied().filter(|p| !packs.is_installed(p)).collect();
                json!({ "format": t.format, "needsPacks": t.packs, "missingPacks": missing })
            })
            .collect();
        return Ok(Reply::json(&json!({ "targets": targets })));
    };
    let mut p = ConvertParams::default();
    if let Some(q) = a.u32("quality")? {
        let q = q.min(100) as u8;
        (p.jpeg_quality, p.webp_quality, p.avif_quality) = (q, q, q);
    }
    if let Some(l) = a.bool("lossless") {
        p.webp_lossless = l;
    }
    if a.bool("trace").unwrap_or(false) {
        p.svg_mode = converter::SvgMode::Trace;
    }
    let p = a.with_params(p)?;
    let tools = converter::Tools {
        media: packs
            .ffmpeg()
            .ok()
            .zip(packs.ffprobe().ok())
            .map(|(ffmpeg, ffprobe)| converter::Media { ffmpeg, ffprobe }),
        soffice: packs.soffice().ok(),
        mutool: packs.mutool().ok(),
        ebook_convert: packs.ebook_convert().ok(),
        inkscape: packs.inkscape().ok(),
        ghostscript: packs.ghostscript().ok(),
        uniconvertor: packs.uniconvertor().ok(),
        pandoc: packs.pandoc().ok(),
    };
    let output =
        util::output_for(a.opt_path("output"), &input, ToolId::Converter.file_suffix(), Some(&format));
    util::prepare_output(&input, &output)?;
    let scratch = Scratch::new("convert")?;
    let out = converter::run(&input, &output, &p, &tools, &scratch.0, ctx)?;
    let path = out.path.clone();
    produced(a, util::outcome(&path, &out), &path)
}

// ---------------------------------------------------------------- text styler

pub fn text_style(a: &Args) -> ToolResult {
    use mory_tools::text_styler::{self, MixMode, TextImageParams, TextParams};
    let styles = a.str_list("style");
    let style = styles.first().cloned().unwrap_or_else(|| "list".into());
    if style == "list" {
        let mut groups = serde_json::Map::new();
        for p in text_styler::PRESETS {
            if let Value::Array(ids) = groups.entry(p.group).or_insert_with(|| json!([])) {
                ids.push(json!(p.id));
            }
        }
        return Ok(Reply::json(&json!({ "stylesByGroup": groups })));
    }
    let text = a.req_str("text")?.to_string();
    let mut p = TextParams::default();
    if let Some(k) = a.u32("intensity")? {
        p.intensity = k.min(100) as u8;
    }
    if let Some(s) = a.u32("seed")? {
        p.seed = s;
    }
    let p = a.with_params(p)?;
    if style == "all" {
        let all: Vec<Value> = text_styler::style_all(&text, &p)?
            .into_iter()
            .map(|s| json!({ "id": s.id, "text": s.text }))
            .collect();
        return Ok(Reply::json(&json!({ "styled": all })));
    }
    let styled = if styles.len() > 1 {
        let mode: MixMode = match a.str("mix") {
            None => MixMode::default(),
            Some(m) => serde_json::from_value(json!(m)).map_err(|_| bad("mix: blend|words|layers"))?,
        };
        text_styler::mix(&text, &styles, mode, &p)?
    } else {
        text_styler::style(&style, &text, &p)?
    };
    let Some(png) = a.opt_path("png") else { return Ok(Reply::text(styled)) };
    let mut image = TextImageParams::default();
    if let Some(c) = a.str("color") {
        image.color = util::parse_hex(c)?;
    }
    if let Some(bg) = a.str("background") {
        image.background = Some(util::parse_hex(bg)?);
    }
    if let Some(s) = a.u32("fontSize")? {
        image.font_size = s;
    }
    image.width = a.u32("width")?;
    image.height = a.u32("height")?;
    if let Some(d) = png.parent() {
        std::fs::create_dir_all(d)?;
    }
    let (w, h) = text_styler::render(&styled, &image, &png)?;
    produced(a, json!({ "text": styled, "png": png, "width": w, "height": h }), &png)
}

// ---------------------------------------------------------------- pdf

fn pdf_tools() -> mory_tools::pdf_editor::PdfTools {
    let packs = util::packs();
    mory_tools::pdf_editor::PdfTools {
        mutool: packs.mutool().ok(),
        ghostscript: packs.ghostscript().ok(),
        languages: packs.ocr_languages(),
    }
}

pub fn pdf_info(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::pdf_editor as pdf;
    let input = a.input("input")?;
    let tools = pdf_tools();
    let mutool = tools.mutool.clone().ok_or_else(|| MoryError::PackMissing(pk::MUPDF.into()))?;
    let scratch = Scratch::new("pdf")?;
    if let Some(other) = a.opt_path("compareWith") {
        let c = pdf::compare(&mutool, &input, &other, &scratch.0, ctx)?;
        return Ok(Reply::json(&c));
    }
    let info = pdf::info(&mutool, &input, a.str("password"), &scratch.0)?;
    let mut v = json!({ "pages": info.pages.len(), "sizes": page_runs(&info.pages) });
    // Flags only when set: each one suggests an operation.
    if let Value::Object(fields) = serde_json::to_value(&info).unwrap_or_default() {
        for (k, f) in fields {
            if k != "pages"
                && !matches!(f, Value::Bool(false) | Value::Null)
                && f != json!([])
                && f != json!("")
            {
                v[k] = f;
            }
        }
    }
    Ok(Reply::json(&v))
}

/// Pages as runs of one size: `"1-3: 595x842pt"`, `" r90"` when turned.
fn page_runs(pages: &[mory_tools::pdf_editor::PageInfo]) -> Vec<String> {
    let key =
        |p: &mory_tools::pdf_editor::PageInfo| (p.width.round() as i64, p.height.round() as i64, p.rotation);
    let mut runs: Vec<(usize, usize, (i64, i64, u32))> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        match runs.last_mut() {
            Some(r) if r.2 == key(p) => r.1 = i + 1,
            _ => runs.push((i + 1, i + 1, key(p))),
        }
    }
    runs.iter()
        .map(|&(from, to, (w, h, rot))| {
            let span = if from == to { from.to_string() } else { format!("{from}-{to}") };
            let turned = if rot == 0 { String::new() } else { format!(" r{rot}") };
            format!("{span}: {w}x{h}pt{turned}")
        })
        .collect()
}

pub fn pdf(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::pdf_editor::{self as pdf, PdfOp};
    let op_json = a.get("operation").ok_or_else(|| bad("`operation` is required, e.g. {\"op\":\"compress\",\"input\":\"C:/a.pdf\",\"level\":\"recommended\"}"))?;
    let op: PdfOp = serde_json::from_value(op_json.clone()).map_err(|e| bad(format!("operation: {e}")))?;
    let first = op_json
        .get("input")
        .and_then(Value::as_str)
        .map(util::to_path)
        .or_else(|| {
            op_json
                .get("pages")
                .and_then(Value::as_array)
                .and_then(|p| p.first())
                .and_then(|p| p.get("path"))
                .and_then(Value::as_str)
                .map(util::to_path)
        })
        .unwrap_or_else(|| PathBuf::from("document.pdf"));
    let output = util::output_for(
        a.opt_path("output"),
        &first,
        ToolId::PdfEditor.file_suffix(),
        Some(op.output_extension()),
    );
    util::prepare_output(&first, &output)?;
    let scratch = Scratch::new("pdf")?;
    let out = pdf::run(&op, &output, &pdf_tools(), &scratch.0, ctx)?;
    let mut v = json!({ "output": out.path, "bytes": out.bytes });
    if out.pages.is_empty() {
        v["parts"] = json!(out.parts);
    } else {
        v["pages"] = json!(out.pages.len());
        v["sizes"] = json!(page_runs(&out.pages));
    }
    Ok(Reply::json(&v))
}

// ---------------------------------------------------------------- editor filters

pub fn editor_filter(a: &Args, ctx: &JobContext) -> ToolResult {
    use mory_tools::editor::filters::{self, Filter};
    let input = a.input("input")?;
    let filter: Filter = serde_json::from_value(
        a.get("filter")
            .cloned()
            .ok_or_else(|| bad("`filter` is required, e.g. {\"kind\":\"gaussianBlur\",\"radius\":4}"))?,
    )
    .map_err(|e| bad(format!("filter: {e}")))?;
    let output = util::output_for(a.opt_path("output"), &input, "filter", Some("png"));
    util::prepare_output(&input, &output)?;
    // The engine reads PNG layers; anything else is decoded first.
    let scratch = Scratch::new("filter")?;
    let png = if mory_core::media::extension(&input) == "png" {
        input.clone()
    } else {
        let p = scratch.0.join("in.png");
        mory_tools::imageio::load_oriented(&input)?.to_rgba8().save(&p).map_err(|e| bad(e.to_string()))?;
        p
    };
    let selection = a.opt_path("selection");
    filters::apply(&png, selection.as_deref(), &output, &filter, ctx)?;
    produced(a, json!({ "output": output }), &output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn first_json(r: &Reply) -> Value {
        serde_json::from_str(r.content[0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn a_crop_answers_with_the_file_not_the_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.png");
        RgbaImage::from_pixel(8, 6, Rgba([10, 20, 30, 255])).save(&src).unwrap();
        let args = json!({ "input": src, "width": 4, "preview": false });
        let r = crop_stretch(&Args(&args), &JobContext::detached()).unwrap();
        assert_eq!(r.content.len(), 1);
        let v = first_json(&r);
        assert!(v["output"].is_string(), "{v}");
        assert_eq!(v["width"], 4, "{v}");
        for gone in ["params", "ms", "result"] {
            assert!(v.get(gone).is_none(), "{gone} in {v}");
        }
    }

    #[test]
    fn palette_finds_the_shades_near_a_colour() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.png");
        let img = RgbaImage::from_fn(4, 2, |x, y| match (x < 2, y) {
            (true, 0) => Rgba([200, 10, 10, 255]),
            (true, _) => Rgba([150, 5, 5, 255]),
            _ => Rgba([10, 10, 200, 255]),
        });
        img.save(&src).unwrap();
        let args = json!({ "input": src, "similarTo": "#c00000", "colors": 4 });
        let v = first_json(&palette(&Args(&args), &JobContext::detached()).unwrap());
        assert_eq!(v["coverage"], "50%", "{v}");
        let colors = v["colors"].as_array().unwrap();
        assert!(!colors.is_empty() && colors.iter().all(|c| c.as_str().unwrap().starts_with('#')), "{v}");
        assert!(v.get("input").is_none(), "{v}");
    }

    #[test]
    fn status_is_short() {
        let r = status(&Args(&json!({}))).unwrap();
        let text = r.content[0]["text"].as_str().unwrap();
        assert!(text.len() < 600, "{} bytes: {text}", text.len());
        assert!(first_json(&r)["version"].is_string(), "{text}");
    }
}
