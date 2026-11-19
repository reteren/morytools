//! Repix over MCP: any picture into a crisp pixel-art sprite
//! (`mory_tools::repix`, docs/tools/repix.md), then touched up by hand.
//!
//! The app computes the background mask once per picture and re-renders size,
//! threshold and palette over it without the model. The server does the same
//! across calls: masks are cached in `%TEMP%\morytools-mcp\masks`, keyed by
//! the file's path, size and modification time, so trying ten variants costs
//! one BiRefNet run.
//!
//! An agent cannot click pixels, so the touch-up side is textual:
//! `repix_inspect` prints the sprite as a character map with a legend, and
//! `repix_edit` takes the same map back (`paint`), plus fill, replace,
//! outline, lines and rectangles. The app's own edit list (`Pixels` / `Fill`
//! / `Clear`) goes through `mory_tools::repix::edit::apply` untouched.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use image::{Rgba, RgbaImage};
use mory_core::{JobContext, MoryError, ToolId};
use mory_tools::repix::{self as engine, Edit, RepixParams};
use serde_json::{json, Value};

use crate::pitch;
use crate::preview::{self, Backdrop, Options};
use crate::util::{self, bad, hex, parse_hex, Args, Reply, ToolError, ToolResult};

/// Cached masks kept; the oldest go first.
const MASK_CACHE: usize = 64;
/// Characters of the pixel map, most used colour first. `.` is transparency.
const CHARS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789@#$%&*+=?!<>~^";
/// Largest map printed without a `region` (a 128×128 sprite).
const MAP_LIMIT: u32 = 128 * 128;

// ---------------------------------------------------------------- params

fn params(a: &Args) -> Result<RepixParams, ToolError> {
    let mut p = RepixParams::default();
    if !wants_auto(a) {
        if let Some(s) = a.u32("size")? {
            p.size = s;
        }
    }
    if let Some(t) = a.f64("threshold")? {
        p.threshold = t as f32;
    }
    if let Some(b) = a.bool("removeBackground") {
        p.remove_bg = b;
    }
    if let Some(c) = a.u32("colors")? {
        // `colors: 0` means "no limit", anything else turns limiting on.
        p.limit_colors = c > 0;
        if c > 0 {
            p.colors = c;
        }
    }
    if let Some(l) = a.bool("limitColors") {
        p.limit_colors = l;
    }
    if let Some(d) = a.bool("dither") {
        p.dither = d;
    }
    let p = a.with_params(p)?;
    check(&p)?;
    Ok(p)
}

/// `size: "auto"`: one sprite pixel per pseudo-pixel of the picture.
fn wants_auto(a: &Args) -> bool {
    a.str("size").is_some_and(|s| s.eq_ignore_ascii_case("auto"))
}

fn r3(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

fn params_json(p: &RepixParams) -> Value {
    json!({
        "size": p.size,
        "threshold": r3(p.threshold),
        "removeBackground": p.remove_bg,
        "colors": if p.limit_colors { json!(p.colors) } else { json!("no limit") },
        "dither": p.dither,
    })
}

/// The pseudo-pixel grid of `input`, or `None` when none shows.
fn auto_grid(input: &Path) -> Result<Option<(pitch::Grid, Value)>, ToolError> {
    let img = mory_tools::imageio::load_oriented(input)?.to_rgba8();
    Ok(pitch::grid(&img).map(|g| {
        let (x, y, w, h) = g.crop;
        let info = json!({
            "size": g.size,
            "pitch": g.pitch.pitch,
            "confidence": r3(g.pitch.confidence),
            "gridOrigin": [x, y],
            "usedArea": [w, h],
            "note": format!(
                "blocks of {} px found, starting at ({x}, {y}); the picture is read block by block (one sprite pixel each){}",
                g.pitch.pitch,
                if g.pitch.confidence < 0.25 { "; weak grid, compare with repix_variants" } else { "" }
            ),
        });
        (g, info)
    }))
}

/// The picture (and its mask) cut to whole blocks of `g`, so the engine's
/// patches fall exactly on the blocks and each sprite pixel takes a block's
/// centre colour. Unchanged when the grid already starts at 0 and fits.
fn aligned(
    input: &Path,
    mask: Option<&Path>,
    g: &pitch::Grid,
    dir: &Path,
) -> Result<(PathBuf, Option<PathBuf>), ToolError> {
    let src = mory_tools::imageio::load_oriented(input)?;
    let (x, y, w, h) = g.crop;
    if (x, y, w, h) == (0, 0, src.width(), src.height()) {
        return Ok((input.to_path_buf(), mask.map(Path::to_path_buf)));
    }
    let cut = dir.join("aligned.png");
    src.crop_imm(x, y, w, h)
        .save_with_format(&cut, image::ImageFormat::Png)
        .map_err(|e| bad(e.to_string()))?;
    let cut_mask = match mask {
        None => None,
        Some(m) => {
            let gray = image::open(m).map_err(|e| bad(e.to_string()))?.to_luma8();
            let out = dir.join("aligned-mask.png");
            image::imageops::crop_imm(&gray, x, y, w, h)
                .to_image()
                .save_with_format(&out, image::ImageFormat::Png)
                .map_err(|e| bad(e.to_string()))?;
            Some(out)
        }
    };
    Ok((cut, cut_mask))
}

fn check(p: &RepixParams) -> Result<(), ToolError> {
    if p.size == 0 || p.size > engine::MAX_SIZE {
        return Err(bad(format!(
            "size must be 1..={} (the app offers 16, 32, 64, 128, 256)",
            engine::MAX_SIZE
        )));
    }
    if !(0.0..=1.0).contains(&p.threshold) {
        return Err(bad("threshold must be 0..1"));
    }
    if p.limit_colors && !(2..=256).contains(&p.colors) {
        return Err(bad("colors must be 2..256 (or 0 for no limit)"));
    }
    Ok(())
}

// ---------------------------------------------------------------- mask cache

struct Mask {
    path: PathBuf,
    cached: bool,
    provider: Option<Value>,
    millis: Option<u64>,
}

fn mask_key(input: &Path) -> Result<String, ToolError> {
    let meta = std::fs::metadata(input)?;
    let mut h = DefaultHasher::new();
    input.canonicalize()?.to_string_lossy().to_lowercase().hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).hash(&mut h);
    Ok(format!("{:016x}", h.finish()))
}

fn model(gpu: bool) -> Result<mory_tools::remove_bg::Model, ToolError> {
    let packs = util::packs();
    let id = mory_sidecar::packs::BIREFNET;
    let file = packs.dir(id).join("models").join(format!("{id}.onnx"));
    if !file.is_file() {
        return Err(MoryError::PackMissing(id.into()).into());
    }
    Ok(mory_tools::remove_bg::Model { runtime: packs.onnxruntime()?, file, gpu })
}

/// The BiRefNet mask of `input` at full resolution, from the cache when it
/// was computed before.
fn mask(input: &Path, gpu: bool, ctx: &JobContext) -> Result<Mask, ToolError> {
    let dir = util::work_dir("masks")?;
    let path = dir.join(format!("{}.png", mask_key(input)?));
    if path.is_file() {
        // Touch it, so the cache drops the least recently used.
        let _ = std::fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(now()));
        return Ok(Mask { path, cached: true, provider: None, millis: None });
    }
    let model = model(gpu)?;
    let tmp = dir.join(format!(".{}-{}.png", std::process::id(), mask_key(input)?));
    let out = mory_tools::remove_bg::compute_mask(&model, input, &tmp, ctx);
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
    };
    std::fs::rename(&tmp, &path).or_else(|_| std::fs::copy(&tmp, &path).map(|_| ()))?;
    let _ = std::fs::remove_file(&tmp);
    trim_cache(&dir);
    Ok(Mask {
        path,
        cached: false,
        provider: serde_json::to_value(out.provider).ok(),
        millis: Some(out.millis),
    })
}

fn now() -> std::time::SystemTime {
    std::time::SystemTime::now()
}

fn trim_cache(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= MASK_CACHE {
        return;
    }
    files.sort();
    for (_, p) in &files[..files.len() - MASK_CACHE] {
        let _ = std::fs::remove_file(p);
    }
}

fn mask_json(m: &Option<Mask>) -> Value {
    match m {
        None => json!("off"),
        Some(m) if m.cached => json!({ "cached": true }),
        Some(m) => json!({ "cached": false, "provider": m.provider, "millis": m.millis }),
    }
}

// ---------------------------------------------------------------- render

/// One sprite (or several, `inputs`).
pub fn render(a: &Args, ctx: &JobContext) -> ToolResult {
    let p = params(a)?;
    let gpu = a.bool("gpu").unwrap_or(true);
    let mut inputs: Vec<PathBuf> = a.str_list("inputs").iter().map(|s| util::to_path(s)).collect();
    if let Some(i) = a.opt_path("input") {
        inputs.insert(0, i);
    }
    if inputs.is_empty() {
        return Err(bad("`input` (or `inputs`) is required"));
    }
    for i in &inputs {
        if !i.is_file() {
            return Err(bad(format!("file not found: {}", i.display())));
        }
        let ext = mory_core::media::extension(i);
        if !mory_tools::opens(ToolId::Repix, &ext) {
            return Err(bad(format!("Repix does not open .{ext} files: {}", i.display())));
        }
    }
    let explicit = a.opt_path("output");
    if explicit.is_some() && inputs.len() > 1 {
        return Err(bad("`output` is for one input; use `outputDir` with `inputs`"));
    }
    let out_dir = a.opt_path("outputDir");
    let show = a.bool("preview").unwrap_or(true);
    let opts = Options {
        max: a.u32("previewSize")?.unwrap_or(512),
        backdrop: Backdrop::parse(a.str("previewBackground"))?,
        grid: a.bool("grid").unwrap_or(false),
    };
    // Not asked for explicitly: without the packs, go on without the cut.
    let auto_bg =
        a.bool("removeBackground").is_none() && a.get("params").and_then(|v| v.get("removeBg")).is_none();
    let auto_wanted = wants_auto(a);
    let mut warnings: Vec<String> = Vec::new();
    let mut reply = Reply::default();
    let mut results = Vec::new();
    let n = inputs.len();
    for (i, input) in inputs.iter().enumerate() {
        ctx.check()?;
        let sub = JobContext::new(ctx.cancel_token().clone(), |_| {});
        let one = if n == 1 { ctx } else { &sub };
        let output = match (&explicit, &out_dir) {
            (Some(o), _) => o.clone(),
            (None, Some(d)) => {
                std::fs::create_dir_all(d)?;
                util::output_for(None, &d.join(input.file_name().unwrap_or_default()), "pixel", Some("png"))
            }
            (None, None) => util::output_for(None, input, ToolId::Repix.file_suffix(), Some("png")),
        };
        util::prepare_output(input, &output)?;
        let mut this = p.clone();
        let mut auto = Value::Null;
        let grid = if auto_wanted {
            match auto_grid(input)? {
                Some((g, info)) => {
                    this.size = g.size;
                    auto = info;
                    Some(g)
                }
                None => {
                    warnings.push(format!(
                        "{}: no pseudo-pixel grid found, size {} used (try repix_variants)",
                        input.display(),
                        p.size
                    ));
                    None
                }
            }
        } else {
            None
        };
        let m = if p.remove_bg {
            match mask(input, gpu, one) {
                Ok(m) => Some(m),
                Err(ToolError::Mory(MoryError::PackMissing(id))) if auto_bg => {
                    warnings.push(format!(
                        "background NOT removed: the '{id}' pack is missing (packs tool, action download, \
                         ids onnxruntime and birefnet); the picture's own transparency was used"
                    ));
                    None
                }
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        this.remove_bg = m.is_some();
        let scratch = match grid {
            Some(_) => Some(util::Scratch::new("align")?),
            None => None,
        };
        let (src, src_mask) = match (&grid, &scratch) {
            (Some(g), Some(dir)) => aligned(input, m.as_ref().map(|m| m.path.as_path()), g, &dir.0)?,
            _ => (input.clone(), m.as_ref().map(|m| m.path.clone())),
        };
        let out = engine::run(&src, src_mask.as_deref(), &output, &this, one)?;
        let img = image::open(&output).map_err(|e| bad(e.to_string()))?.to_rgba8();
        let stats = colour_stats(&img);
        results.push(json!({
            "input": input,
            "output": output,
            "width": out.width,
            "height": out.height,
            "bytes": out.bytes,
            "opaquePixels": stats.opaque,
            "colorsUsed": stats.colours.len(),
            "topColors": stats.colours.iter().take(16).map(|(c, n)| json!({ "hex": hex(*c), "pixels": n })).collect::<Vec<_>>(),
            "palette": out.palette.iter().map(|c| hex(*c)).collect::<Vec<_>>(),
            "mask": mask_json(&m),
            "autoSize": auto,
            "params": params_json(&this),
        }));
        if show {
            if n > 1 {
                reply.push_text(format!("{}:", output.display()));
            }
            reply.push_png(&preview::image(&img, opts).png);
        }
        if n > 1 {
            ctx.progress((i + 1) as f32 / n as f32);
        }
    }
    warnings.dedup();
    let summary = json!({
        "warnings": warnings,
        "results": results,
        "next": "repix_inspect reads a sprite as a character map; repix_edit fixes pixels; repix_variants compares settings.",
    });
    reply.content.insert(
        0,
        json!({ "type": "text", "text": serde_json::to_string_pretty(&summary).unwrap_or_default() }),
    );
    Ok(reply)
}

// ---------------------------------------------------------------- variants

/// Several settings over one picture, side by side.
pub fn variants(a: &Args, ctx: &JobContext) -> ToolResult {
    let input = a.input("input")?;
    let base = params(a)?;
    let gpu = a.bool("gpu").unwrap_or(true);
    let list = |name: &str| a.num_list(name);
    // Sizes may name "auto" (see `repix`); `true` marks the auto one.
    let auto = auto_grid(&input)?;
    let auto_size = auto.as_ref().map(|(g, _)| (g.size, true));
    let mut sizes: Vec<(u32, bool)> = Vec::new();
    let size_items: Vec<Value> = match a.get("sizes") {
        None => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(v) => vec![v.clone()],
    };
    for v in &size_items {
        match (v.as_str(), v.as_f64()) {
            (Some(s), _) if s.eq_ignore_ascii_case("auto") => match auto_size {
                Some(entry) => sizes.push(entry),
                None => {
                    return Err(bad(
                        "sizes: \"auto\" found no pseudo-pixel grid in this picture; give numbers",
                    ))
                }
            },
            (_, Some(n)) => sizes.push((n.round() as u32, false)),
            _ => return Err(bad("sizes: numbers or \"auto\"")),
        }
    }
    // No size asked for: the grid's own, when there is one.
    if sizes.is_empty() && (wants_auto(a) || a.get("size").is_none()) {
        sizes.extend(auto_size);
    }
    let mut thresholds: Vec<f32> = list("thresholds")?.into_iter().map(|v| v as f32).collect();
    // 0 = no colour limit.
    let mut colours: Vec<u32> = list("colorCounts")?.into_iter().map(|v| v.round() as u32).collect();
    if a.get("sizes").is_none() && thresholds.is_empty() && colours.is_empty() {
        let fixed: &[u32] = if auto.is_some() { &[32, 64, 96] } else { &[32, 48, 64, 96] };
        sizes.extend(fixed.iter().map(|&s| (s, false)));
    }
    sizes.dedup();
    if sizes.is_empty() {
        sizes.push((base.size, false));
    }
    if thresholds.is_empty() {
        thresholds.push(base.threshold);
    }
    if colours.is_empty() {
        colours.push(if base.limit_colors { base.colors } else { 0 });
    }
    let mut dithers = vec![base.dither];
    if a.bool("compareDither").unwrap_or(false) {
        dithers = vec![false, true];
    }
    let total = sizes.len() * thresholds.len() * colours.len() * dithers.len();
    if total > 24 {
        return Err(bad(format!("{total} variants; at most 24 per call")));
    }
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("sprite").to_string();
    let dir = match a.opt_path("outputDir") {
        Some(d) => d,
        None => {
            let stamp = now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            util::work_dir("variants")?.join(format!("{stem}-{stamp}"))
        }
    };
    std::fs::create_dir_all(&dir)?;
    let m = if base.remove_bg { Some(mask(&input, gpu, ctx)?) } else { None };
    let scratch = util::Scratch::new("variants")?;
    let snapped = match &auto {
        Some((g, _)) if sizes.iter().any(|s| s.1) => {
            Some(aligned(&input, m.as_ref().map(|m| m.path.as_path()), g, &scratch.0)?)
        }
        _ => None,
    };
    let mut images = Vec::new();
    let mut rows = Vec::new();
    let mut k = 0;
    for &(size, is_auto) in &sizes {
        for &threshold in &thresholds {
            for &c in &colours {
                for &dither in &dithers {
                    ctx.check()?;
                    let p = RepixParams {
                        size,
                        threshold,
                        limit_colors: c > 0,
                        colors: if c > 0 { c } else { base.colors },
                        dither: dither && c > 0,
                        ..base.clone()
                    };
                    check(&p)?;
                    k += 1;
                    let name = format!(
                        "{stem}_{k:02}_s{size}{}_t{:02}{}{}.png",
                        if is_auto { "auto" } else { "" },
                        (threshold * 100.0).round() as u32,
                        if c > 0 { format!("_c{c}") } else { String::new() },
                        if p.dither { "_d" } else { "" }
                    );
                    let out = dir.join(name);
                    let sub = JobContext::new(ctx.cancel_token().clone(), |_| {});
                    match (&snapped, is_auto) {
                        (Some((src, msk)), true) => engine::run(src, msk.as_deref(), &out, &p, &sub)?,
                        _ => engine::run(&input, m.as_ref().map(|m| m.path.as_path()), &out, &p, &sub)?,
                    };
                    let img = image::open(&out).map_err(|e| bad(e.to_string()))?.to_rgba8();
                    let stats = colour_stats(&img);
                    rows.push(json!({
                        "n": k,
                        "size": if is_auto { json!(format!("{size} (auto, grid-aligned)")) } else { json!(size) },
                        "threshold": r3(threshold),
                        "colors": if c > 0 { json!(c) } else { json!("no limit") },
                        "dither": p.dither,
                        "colorsUsed": stats.colours.len(),
                        "opaquePixels": stats.opaque,
                        "path": out,
                    }));
                    images.push(img);
                    ctx.progress(k as f32 / total as f32);
                }
            }
        }
    }
    let columns = a.u32("columns")?.unwrap_or_else(|| (images.len() as u32).min(4)).max(1);
    let cell = a.u32("cellSize")?.unwrap_or(if images.len() <= 4 { 256 } else { 192 }).clamp(64, 512);
    let sheet = preview::sheet(&images, cell, columns)?;
    let mut reply = Reply::json(&json!({
        "input": input,
        "mask": mask_json(&m),
        "autoSize": auto.as_ref().map(|(_, info)| info),
        "layout": format!("{columns} per row, left to right, top to bottom; each tile carries its number (top-left)"),
        "variants": rows,
        "next": "Pick one and call `repix` with its settings (and `output`), or copy its file. The mask stays cached.",
    }));
    reply.push_png(&preview::encode(&sheet));
    Ok(reply)
}

// ---------------------------------------------------------------- inspect

pub struct Stats {
    /// Opaque colours by pixel count, most used first.
    pub colours: Vec<([u8; 3], u32)>,
    pub opaque: u32,
    pub partial: u32,
}

pub fn colour_stats(img: &RgbaImage) -> Stats {
    let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
    let (mut opaque, mut partial) = (0, 0);
    for p in img.pixels() {
        if p[3] == 0 {
            continue;
        }
        if p[3] < 255 {
            partial += 1;
        }
        if p[3] >= 128 {
            opaque += 1;
            *counts.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
    }
    let mut colours: Vec<_> = counts.into_iter().collect();
    colours.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Stats { colours, opaque, partial }
}

/// Character ↔ colour for a sprite: the most used colour gets `A`.
struct Legend {
    by_colour: HashMap<[u8; 3], char>,
    entries: Vec<(char, [u8; 3], u32)>,
    /// More colours than characters: the rest print as their nearest.
    approximate: bool,
}

impl Legend {
    fn of(stats: &Stats) -> Self {
        let chars: Vec<char> = CHARS.chars().collect();
        let mut by_colour = HashMap::new();
        let mut entries = Vec::new();
        for (i, (c, n)) in stats.colours.iter().enumerate() {
            if i < chars.len() {
                by_colour.insert(*c, chars[i]);
                entries.push((chars[i], *c, *n));
            }
        }
        Legend { by_colour, entries, approximate: stats.colours.len() > chars.len() }
    }

    fn char_of(&self, p: &Rgba<u8>) -> char {
        if p[3] < 128 {
            return '.';
        }
        let c = [p[0], p[1], p[2]];
        if let Some(ch) = self.by_colour.get(&c) {
            return *ch;
        }
        self.entries
            .iter()
            .min_by_key(|(_, e, _)| (0..3).map(|i| (i32::from(e[i]) - i32::from(c[i])).pow(2)).sum::<i32>())
            .map_or('?', |(ch, _, _)| *ch)
    }

    fn colour_of(&self, ch: char) -> Option<[u8; 3]> {
        self.entries.iter().find(|(c, _, _)| *c == ch).map(|(_, col, _)| *col)
    }
}

fn region(a: &Args, w: u32, h: u32) -> Result<(u32, u32, u32, u32), ToolError> {
    let Some(r) = a.get("region") else { return Ok((0, 0, w, h)) };
    let n = |k: &str| r.get(k).and_then(Value::as_u64).map(|v| v as u32);
    let (x, y) = (n("x").unwrap_or(0), n("y").unwrap_or(0));
    if x >= w || y >= h {
        return Err(bad(format!("region starts outside the {w}x{h} sprite")));
    }
    let rw = n("width").unwrap_or(w - x).min(w - x);
    let rh = n("height").unwrap_or(h - y).min(h - y);
    Ok((x, y, rw.max(1), rh.max(1)))
}

/// The sprite as text: legend + character map with coordinates.
pub fn inspect(a: &Args) -> ToolResult {
    let input = a.input("input")?;
    let img = mory_tools::imageio::load_oriented(&input)?.to_rgba8();
    let (w, h) = img.dimensions();
    let (x0, y0, rw, rh) = region(a, w, h)?;
    let stats = colour_stats(&img);
    let legend = Legend::of(&stats);
    let want_map = a.bool("map").unwrap_or(true);
    if want_map && a.get("region").is_none() && w * h > MAP_LIMIT {
        return Err(bad(format!(
            "{w}x{h} is too big to print whole; pass `region` {{x, y, width, height}} (up to {MAP_LIMIT} pixels), \
             or `map: false` for the legend only. Not a sprite yet? Run `repix` first."
        )));
    }
    let mut text = String::new();
    text.push_str(&format!(
        "{}: {w}x{h}, {} opaque pixels, {} colours{}{}\n",
        input.display(),
        stats.opaque,
        stats.colours.len(),
        if stats.partial > 0 {
            format!(", {} half-transparent pixels (alpha < 128 printed as '.')", stats.partial)
        } else {
            String::new()
        },
        if legend.approximate {
            format!(
                "; only the {} most used colours have a character, the rest print as their nearest",
                CHARS.len()
            )
        } else {
            String::new()
        }
    ));
    text.push_str("legend ('.' = transparent):\n");
    for (ch, c, n) in &legend.entries {
        text.push_str(&format!("  {ch} {} {n}\n", hex(*c)));
    }
    if want_map {
        text.push_str(&format!(
            "map x {x0}..{} (ruler = x mod 10), y {y0}..{} (left column); rows are exactly {rw} characters:\n",
            x0 + rw - 1,
            y0 + rh - 1
        ));
        let pad = (y0 + rh).to_string().len();
        let ruler: String = (x0..x0 + rw).map(|x| char::from(b'0' + (x % 10) as u8)).collect();
        text.push_str(&format!("{:>pad$} {ruler}\n", ""));
        for y in y0..y0 + rh {
            let row: String = (x0..x0 + rw).map(|x| legend.char_of(img.get_pixel(x, y))).collect();
            text.push_str(&format!("{y:>pad$} {row}\n"));
        }
    }
    let legend_json: serde_json::Map<String, Value> =
        legend.entries.iter().map(|(ch, c, _)| (ch.to_string(), json!(hex(*c)))).collect();
    let mut reply = Reply::text(text);
    reply.push_text(format!(
        "legend for repix_edit `paint` (pass it back as `legend`): {}",
        Value::Object(legend_json)
    ));
    if a.bool("preview").unwrap_or(true) {
        let crop = image::imageops::crop_imm(&img, x0, y0, rw, rh).to_image();
        let o =
            Options { max: a.u32("previewSize")?.unwrap_or(640), backdrop: Backdrop::Checker, grid: true };
        reply.push_png(&preview::image(&crop, o).png);
    }
    Ok(reply)
}

// ---------------------------------------------------------------- edit

fn colour_arg(v: Option<&Value>, what: &str) -> Result<Option<[u8; 3]>, ToolError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s))
            if matches!(s.to_ascii_lowercase().as_str(), "transparent" | "none" | "erase") =>
        {
            Ok(None)
        }
        Some(Value::String(s)) => parse_hex(s).map(Some),
        Some(Value::Array(a)) if a.len() == 3 => {
            let c: Vec<u8> = a.iter().filter_map(|v| v.as_u64()).map(|v| v.min(255) as u8).collect();
            if c.len() == 3 {
                Ok(Some([c[0], c[1], c[2]]))
            } else {
                Err(bad(format!("{what}: colour must be \"#rrggbb\"")))
            }
        }
        Some(_) => Err(bad(format!("{what}: colour must be \"#rrggbb\" or null"))),
    }
}

fn point(v: Option<&Value>, what: &str) -> Result<[u32; 2], ToolError> {
    let p: Option<Vec<u32>> =
        v.and_then(Value::as_array).map(|a| a.iter().filter_map(|n| n.as_u64().map(|n| n as u32)).collect());
    match p.as_deref() {
        Some([x, y]) => Ok([*x, *y]),
        _ => Err(bad(format!("{what}: expected [x, y]"))),
    }
}

fn rect(v: Option<&Value>, what: &str) -> Result<[u32; 4], ToolError> {
    let p: Option<Vec<u32>> =
        v.and_then(Value::as_array).map(|a| a.iter().filter_map(|n| n.as_u64().map(|n| n as u32)).collect());
    match p.as_deref() {
        Some([x0, y0, x1, y1]) => Ok([*x0.min(x1), *y0.min(y1), *x0.max(x1), *y0.max(y1)]),
        _ => Err(bad(format!("{what}: expected [x0, y0, x1, y1] (inclusive)"))),
    }
}

fn put(img: &mut RgbaImage, x: i64, y: i64, c: Option<[u8; 3]>) -> bool {
    if x < 0 || y < 0 || x >= i64::from(img.width()) || y >= i64::from(img.height()) {
        return false;
    }
    img.put_pixel(x as u32, y as u32, c.map_or(Rgba([0, 0, 0, 0]), |[r, g, b]| Rgba([r, g, b, 255])));
    true
}

fn line(img: &mut RgbaImage, [x0, y0]: [u32; 2], [x1, y1]: [u32; 2], c: Option<[u8; 3]>) -> u32 {
    let (mut x, mut y) = (i64::from(x0), i64::from(y0));
    let (x1, y1) = (i64::from(x1), i64::from(y1));
    let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
    let (sx, sy) = (if x < x1 { 1 } else { -1 }, if y < y1 { 1 } else { -1 });
    let mut err = dx + dy;
    let mut n = 0;
    loop {
        n += u32::from(put(img, x, y, c));
        if x == x1 && y == y1 {
            return n;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    (0..3).map(|i| (f32::from(a[i]) - f32::from(b[i])).powi(2)).sum::<f32>().sqrt()
}

/// Applies one operation; returns how many pixels it touched (an estimate
/// for the app-style edits).
fn apply_op(img: &mut RgbaImage, op: &Value, i: usize) -> Result<u64, ToolError> {
    let what = format!("ops[{i}]");
    let name = op.get("op").and_then(Value::as_str).unwrap_or("");
    let color = || colour_arg(op.get("color"), &what);
    let u = |k: &str| op.get(k).and_then(Value::as_u64).map(|v| v as u32);
    match name {
        "pixels" | "draw" | "erase" => {
            let c = if name == "erase" { None } else { color()? };
            let pts = op
                .get("pixels")
                .and_then(Value::as_array)
                .ok_or_else(|| bad(format!("{what}: `pixels` [[x,y],…] is required")))?;
            let mut pixels = Vec::with_capacity(pts.len());
            for p in pts {
                pixels.push(point(Some(p), &what)?);
            }
            let n = pixels.len() as u64;
            engine::edit::apply(img, &[Edit::Pixels { color: c, pixels }]);
            Ok(n)
        }
        "paint" => {
            let (x0, y0) = (u("x").unwrap_or(0), u("y").unwrap_or(0));
            let rows = op
                .get("rows")
                .and_then(Value::as_array)
                .ok_or_else(|| bad(format!("{what}: `rows` [\"..AB\", …] is required")))?;
            // Legend: given, or the current sprite's own (as repix_inspect prints it).
            let own = Legend::of(&colour_stats(img));
            let given = op.get("legend").and_then(Value::as_object);
            let mut n = 0;
            for (dy, row) in rows.iter().enumerate() {
                let row = row.as_str().ok_or_else(|| bad(format!("{what}: rows must be strings")))?;
                for (dx, ch) in row.chars().enumerate() {
                    let target = match given.and_then(|g| g.get(&ch.to_string())) {
                        Some(v) => Some(colour_arg(Some(v), &what)?),
                        None if ch == '.' => Some(None),
                        None if ch == ' ' || ch == '_' => None,
                        None => match own.colour_of(ch) {
                            Some(c) if given.is_none() => Some(Some(c)),
                            _ => {
                                return Err(bad(format!(
                                    "{what}: character {ch:?} is not in the legend (use ' ' or '_' to leave a pixel as it is)"
                                )))
                            }
                        },
                    };
                    if let Some(c) = target {
                        n += u64::from(put(img, i64::from(x0) + dx as i64, i64::from(y0) + dy as i64, c));
                    }
                }
            }
            Ok(n)
        }
        "fill" => {
            let c = color()?.ok_or_else(|| bad(format!("{what}: fill needs a colour (use `replace` to erase)")))?;
            let selection = op.get("selection").map(|s| rect(Some(s), &what)).transpose()?;
            let at = point(op.get("at"), &what).or_else(|_| match (u("x"), u("y")) {
                (Some(x), Some(y)) => Ok([x, y]),
                _ => Err(bad(format!("{what}: fill needs `at` [x, y]"))),
            })?;
            engine::edit::apply(
                img,
                &[Edit::Fill {
                    x: at[0],
                    y: at[1],
                    color: c,
                    tolerance: u("tolerance").unwrap_or(0).min(100),
                    global: op.get("global").and_then(Value::as_bool).unwrap_or(false),
                    selection,
                }],
            );
            Ok(0)
        }
        "clear" => {
            let r = rect(op.get("rect"), &what)?;
            engine::edit::apply(img, &[Edit::Clear { rect: r }]);
            Ok(u64::from((r[2] - r[0] + 1) * (r[3] - r[1] + 1)))
        }
        "rect" => {
            let c = color()?;
            let [x0, y0, x1, y1] = rect(op.get("rect"), &what)?;
            let filled = op.get("filled").and_then(Value::as_bool).unwrap_or(true);
            let mut n = 0;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if filled || x == x0 || x == x1 || y == y0 || y == y1 {
                        n += u64::from(put(img, i64::from(x), i64::from(y), c));
                    }
                }
            }
            Ok(n)
        }
        "line" => {
            let c = color()?;
            Ok(u64::from(line(img, point(op.get("from"), &what)?, point(op.get("to"), &what)?, c)))
        }
        "replace" => {
            let from = match op.get("from") {
                Some(Value::String(s)) if s.eq_ignore_ascii_case("transparent") => None,
                v => Some(
                    colour_arg(v, &what)?.ok_or_else(|| bad(format!("{what}: `from` colour is required")))?,
                ),
            };
            let to = colour_arg(op.get("to"), &what)?;
            let tol = op.get("tolerance").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 100.0) as f32
                / 100.0
                * 441.673;
            let mut n = 0;
            for p in img.pixels_mut() {
                let hit = match from {
                    None => p[3] < 128,
                    Some(f) => p[3] >= 128 && distance([p[0], p[1], p[2]], f) <= tol,
                };
                if hit {
                    *p = to.map_or(Rgba([0, 0, 0, 0]), |[r, g, b]| Rgba([r, g, b, 255]));
                    n += 1;
                }
            }
            Ok(n)
        }
        "outline" => {
            let c = color()?.ok_or_else(|| bad(format!("{what}: outline needs a colour")))?;
            let diagonal = op.get("diagonal").and_then(Value::as_bool).unwrap_or(false);
            let (w, h) = img.dimensions();
            let src = img.clone();
            let solid = |x: i64, y: i64| {
                x >= 0 && y >= 0 && x < i64::from(w) && y < i64::from(h) && src.get_pixel(x as u32, y as u32)[3] >= 128
            };
            let mut n = 0;
            for y in 0..i64::from(h) {
                for x in 0..i64::from(w) {
                    if solid(x, y) {
                        continue;
                    }
                    let near = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dy)| solid(x + dx, y + dy))
                        || (diagonal
                            && [(-1, -1), (1, -1), (-1, 1), (1, 1)].iter().any(|(dx, dy)| solid(x + dx, y + dy)));
                    if near {
                        n += u64::from(put(img, x, y, Some(c)));
                    }
                }
            }
            Ok(n)
        }
        "flip" => {
            match op.get("axis").and_then(Value::as_str).unwrap_or("horizontal") {
                "horizontal" | "x" => image::imageops::flip_horizontal_in_place(img),
                "vertical" | "y" => image::imageops::flip_vertical_in_place(img),
                other => return Err(bad(format!("{what}: axis {other:?}: horizontal|vertical"))),
            }
            Ok(u64::from(img.width() * img.height()))
        }
        "shift" => {
            let (dx, dy) = (
                op.get("dx").and_then(Value::as_i64).unwrap_or(0),
                op.get("dy").and_then(Value::as_i64).unwrap_or(0),
            );
            let src = img.clone();
            let (w, h) = (i64::from(img.width()), i64::from(img.height()));
            for y in 0..h {
                for x in 0..w {
                    let (sx, sy) = (x - dx, y - dy);
                    let p = if sx >= 0 && sy >= 0 && sx < w && sy < h {
                        *src.get_pixel(sx as u32, sy as u32)
                    } else {
                        Rgba([0, 0, 0, 0])
                    };
                    img.put_pixel(x as u32, y as u32, p);
                }
            }
            Ok(u64::from(img.width() * img.height()))
        }
        "" => Err(bad(format!("{what}: `op` is required"))),
        other => Err(bad(format!(
            "{what}: unknown op {other:?} (pixels, erase, paint, fill, clear, rect, line, replace, outline, flip, shift)"
        ))),
    }
}

/// Hand edits on a sprite. In place by default, with a backup.
pub fn edit(a: &Args) -> ToolResult {
    let input = a.input("input")?;
    let mut img = mory_tools::imageio::load_oriented(&input)?.to_rgba8();
    let before = img.clone();
    let mut touched = Vec::new();
    if let Some(raw) = a.get("edits") {
        // The app's own list (kind: pixels / fill / clear).
        let edits: Vec<Edit> =
            serde_json::from_value(raw.clone()).map_err(|e| bad(format!("`edits` (app format): {e}")))?;
        engine::edit::apply(&mut img, &edits);
    }
    let ops = match a.get("ops") {
        None => Vec::new(),
        Some(Value::Array(ops)) => ops.clone(),
        Some(op @ Value::Object(_)) => vec![op.clone()],
        Some(_) => return Err(bad("`ops` must be a list of operations")),
    };
    if ops.is_empty() && a.get("edits").is_none() {
        return Err(bad("nothing to do: give `ops` (or the app's `edits`)"));
    }
    for (i, op) in ops.iter().enumerate() {
        let was = img.clone();
        apply_op(&mut img, op, i)?;
        let n = img.pixels().zip(was.pixels()).filter(|(x, y)| x != y).count();
        touched.push(json!({ "op": op.get("op"), "changedPixels": n }));
    }
    let output = a.opt_path("output").unwrap_or_else(|| input.clone());
    let in_place = util::same_file(&input, &output) || output == input;
    let backup = if in_place {
        let dir = util::work_dir("backups")?;
        let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("sprite");
        let stamp = now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let b = dir.join(format!("{stem}-{stamp}.png"));
        std::fs::copy(&input, &b)?;
        Some(b)
    } else {
        if let Some(d) = output.parent() {
            std::fs::create_dir_all(d)?;
        }
        None
    };
    image::DynamicImage::ImageRgba8(img.clone())
        .save_with_format(&output, image::ImageFormat::Png)
        .map_err(|e| bad(format!("writing {}: {e}", output.display())))?;
    let changed = img.pixels().zip(before.pixels()).filter(|(a, b)| a != b).count();
    let stats = colour_stats(&img);
    let mut reply = Reply::json(&json!({
        "output": output,
        "backup": backup,
        "changedPixels": changed,
        "ops": touched,
        "colorsUsed": stats.colours.len(),
        "opaquePixels": stats.opaque,
        "undo": backup.as_ref().map(|_| "copy `backup` over `output` to undo"),
    }));
    if a.bool("preview").unwrap_or(true) {
        let o = Options {
            max: a.u32("previewSize")?.unwrap_or(512),
            backdrop: Backdrop::Checker,
            grid: a.bool("grid").unwrap_or(true),
        };
        reply.push_png(&preview::image(&img, o).png);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite() -> RgbaImage {
        RgbaImage::from_fn(4, 3, |x, y| match (x, y) {
            (1..=2, 1) => Rgba([255, 0, 0, 255]),
            (0, 0) => Rgba([0, 0, 255, 255]),
            _ => Rgba([0, 0, 0, 0]),
        })
    }

    #[test]
    fn legend_puts_the_most_used_colour_first() {
        let l = Legend::of(&colour_stats(&sprite()));
        assert_eq!(l.entries[0].1, [255, 0, 0]);
        assert_eq!(l.entries[0].0, 'A');
        assert_eq!(l.char_of(&Rgba([0, 0, 0, 0])), '.');
        assert_eq!(l.char_of(&Rgba([0, 0, 255, 255])), 'B');
    }

    #[test]
    fn paint_uses_the_sprites_own_legend_and_skips_spaces() {
        let mut img = sprite();
        // Row 0: x0 keeps blue (space), x1 becomes red (A), x2 transparent.
        apply_op(&mut img, &json!({ "op": "paint", "x": 0, "y": 0, "rows": [" A."] }), 0).unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(img.get_pixel(1, 0).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(2, 0)[3], 0);
        assert!(apply_op(&mut img, &json!({ "op": "paint", "rows": ["Z"] }), 0).is_err());
    }

    #[test]
    fn outline_rings_the_opaque_pixels() {
        let mut img = RgbaImage::from_pixel(3, 3, Rgba([0, 0, 0, 0]));
        img.put_pixel(1, 1, Rgba([9, 9, 9, 255]));
        let n = apply_op(&mut img, &json!({ "op": "outline", "color": "#ffffff" }), 0).unwrap();
        assert_eq!(n, 4);
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert_eq!(img.get_pixel(1, 0).0, [255, 255, 255, 255]);
    }

    #[test]
    fn replace_and_line() {
        let mut img = sprite();
        apply_op(&mut img, &json!({ "op": "replace", "from": "#ff0000", "to": "#00ff00" }), 0).unwrap();
        assert_eq!(img.get_pixel(1, 1).0, [0, 255, 0, 255]);
        let n =
            apply_op(&mut img, &json!({ "op": "line", "from": [0, 2], "to": [3, 2], "color": "#000" }), 0)
                .unwrap();
        assert_eq!(n, 4);
    }
}
