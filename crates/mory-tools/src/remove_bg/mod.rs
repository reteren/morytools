//! Remove background (docs/tools/remove-background.md).
//!
//! The network only ever makes a **mask**: the photo is shrunk to the model's
//! 1024², the model says how much of each pixel is subject, that mask is
//! scaled back up and becomes the alpha of the untouched original. Subject
//! pixels stay byte for byte; only the edges are worked on.
//!
//! Two steps, so the UI can repaint without the model:
//! 1. [`compute_mask`] — model → full-resolution 8-bit mask PNG (staging);
//! 2. [`render`] — mask + brush strokes + colour cleaning + hard edges →
//!    a transparent PNG. The brush has a model of its own ([`sam`], D-106).

pub mod brush;
pub mod engine;
pub mod refine;
pub mod sam;
pub mod session;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

pub use brush::Stroke;
pub use engine::Provider;
use refine::Plane;

use crate::imageio;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveBgParams {
    /// Clean the background's colour out of half-transparent edges.
    pub decontaminate: bool,
    /// No half-transparent pixels: each is opaque or gone.
    #[serde(default)]
    pub hard_edges: bool,
    #[serde(default)]
    pub strokes: Vec<Stroke>,
}

impl Default for RemoveBgParams {
    fn default() -> Self {
        Self { decontaminate: true, hard_edges: false, strokes: Vec::new() }
    }
}

/// Paths of the models' pieces: BiRefNet for the cut-out, SAM 2 for the brush.
#[derive(Debug, Clone)]
pub struct Model {
    /// `onnxruntime.dll` from the pack.
    pub runtime: PathBuf,
    /// The `.onnx` file.
    pub file: PathBuf,
    /// The brush's models (the `sam2` pack's `models` folder); strokes fail
    /// with `PackMissing` when it is not there, everything else works.
    pub brush: PathBuf,
    /// Try the graphics card (DirectML, CoreML) before the CPU.
    pub gpu: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskOutcome {
    pub width: u32,
    pub height: u32,
    pub provider: Provider,
    /// Model load + inference, for the UI's "1.2 s on DirectML".
    pub millis: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

fn to_gray(plane: &Plane) -> GrayImage {
    let data = plane.data.iter().map(|v| (v * 255.0).round() as u8).collect();
    GrayImage::from_raw(plane.width, plane.height, data).expect("plane size")
}

/// The model's mask for `rgb`, scaled to its size.
fn model_mask(model: &Model, rgb: &RgbImage, ctx: &JobContext) -> MoryResult<(Plane, Provider)> {
    if !model.file.is_file() {
        return Err(MoryError::PackMissing(engine::MODEL.id.into()));
    }
    ctx.check()?;
    let small = engine::infer(&model.runtime, &model.file, &engine::MODEL, rgb, model.gpu)?;
    ctx.check()?;
    ctx.progress(0.8);
    let plane = Plane::new(small.width, small.height, small.values);
    Ok((refine::resize(&plane, rgb.width(), rgb.height()), small.provider))
}

/// Step 1: runs the model and writes the full-resolution mask to `mask_out`
/// (8-bit grey PNG).
pub fn compute_mask(
    model: &Model,
    input: &Path,
    mask_out: &Path,
    ctx: &JobContext,
) -> MoryResult<MaskOutcome> {
    let started = Instant::now();
    let rgb = imageio::load_oriented(input)?.to_rgb8();
    ctx.progress(0.05);
    let (mask, provider) = model_mask(model, &rgb, ctx)?;
    write_png(&DynamicImage::ImageLuma8(to_gray(&mask)), mask_out)?;
    ctx.progress(1.0);
    Ok(MaskOutcome {
        width: rgb.width(),
        height: rgb.height(),
        provider,
        millis: started.elapsed().as_millis() as u64,
    })
}

/// Step 2: the result from the source and a mask written by [`compute_mask`].
/// The source, the mask and the strokes painted so far stay in memory
/// ([`session`]), so only new strokes cost anything.
pub fn render(
    model: &Model,
    input: &Path,
    mask: &Path,
    output: &Path,
    params: &RemoveBgParams,
    ctx: &JobContext,
) -> MoryResult<RenderOutcome> {
    let open = session::open(input, mask)?;
    ctx.progress(0.1);
    let (rgb, alpha) = {
        let mut s = session::lock(&open);
        s.sync(model, &params.strokes, ctx)?;
        (s.rgb.clone(), s.visible())
    };
    ctx.progress(0.5);
    let img = compose(&rgb, refine::from_gray(&alpha), params, 0.5, ctx)?;
    finish(&img, output, ctx)
}

/// The picture as `params` make it, at most [`session::PREVIEW`] a side:
/// shown right after a stroke, until [`render`] has the whole thing.
pub fn preview(
    model: &Model,
    input: &Path,
    mask: &Path,
    output: &Path,
    params: &RemoveBgParams,
    ctx: &JobContext,
) -> MoryResult<RenderOutcome> {
    let open = session::open(input, mask)?;
    let (rgb, alpha) = {
        let mut s = session::lock(&open);
        s.sync(model, &params.strokes, ctx)?;
        let rgb = s.small();
        let alpha = session::shrink(&s.visible(), rgb.width(), rgb.height());
        (rgb, alpha)
    };
    let img = compose(&rgb, alpha, params, 0.5, ctx)?;
    finish(&img, output, ctx)
}

/// What `stroke` would change if it ended now, as a transparent picture
/// tinted `colour`; `false` when it changes nothing.
#[allow(clippy::too_many_arguments)]
pub fn stroke_zone(
    model: &Model,
    input: &Path,
    mask: &Path,
    output: &Path,
    strokes: &[Stroke],
    stroke: &Stroke,
    colour: [u8; 3],
    ctx: &JobContext,
) -> MoryResult<bool> {
    let open = session::open(input, mask)?;
    let mut s = session::lock(&open);
    s.sync(model, strokes, ctx)?;
    let Some(change) = s.change(model, stroke, ZONE_MAX)? else { return Ok(false) };
    drop(s);
    let [r, g, b] = colour;
    let data = change.data.iter().flat_map(|v| [r, g, b, (v * 255.0).round() as u8]).collect();
    let img = RgbaImage::from_raw(change.width, change.height, data).expect("zone size");
    write_png(&DynamicImage::ImageRgba8(img), output)?;
    Ok(true)
}

/// Opens the picture for brushing and loads the brush's model.
pub fn prepare(model: &Model, input: &Path, mask: &Path) -> MoryResult<()> {
    let open = session::open(input, mask)?;
    let mut s = session::lock(&open);
    s.prepare(model)
}

/// Longest side of the zone shown while a stroke is drawn.
const ZONE_MAX: u32 = 1024;

/// Both steps without the intermediate file: the quick action and the CLI.
pub fn run(
    model: &Model,
    input: &Path,
    output: &Path,
    params: &RemoveBgParams,
    ctx: &JobContext,
) -> MoryResult<RenderOutcome> {
    let source = imageio::load_oriented(input)?;
    let (mask, _) = model_mask(model, &source.to_rgb8(), ctx)?;
    let mut s = session::Session::new(&source, to_gray(&mask))?;
    s.sync(model, &params.strokes, ctx)?;
    let img = compose(&s.rgb, refine::from_gray(&s.visible()), params, 0.8, ctx)?;
    finish(&img, output, ctx)
}

fn finish(img: &DynamicImage, output: &Path, ctx: &JobContext) -> MoryResult<RenderOutcome> {
    write_png(img, output)?;
    ctx.progress(1.0);
    Ok(RenderOutcome { width: img.width(), height: img.height(), bytes: std::fs::metadata(output)?.len() })
}

/// Colour cleaning and hard edges, in that order; progress runs from `from`
/// towards 1.0. Always RGBA: the background is gone.
fn compose(
    rgb: &RgbImage,
    mut alpha: Plane,
    p: &RemoveBgParams,
    from: f32,
    ctx: &JobContext,
) -> MoryResult<DynamicImage> {
    ctx.check()?;
    // Cleaned against the soft mask: pixels that hard edges make opaque get
    // the subject's colour instead of the background's tint.
    let cleaned = p.decontaminate.then(|| refine::decontaminate(rgb, &alpha));
    let colour = cleaned.as_ref().unwrap_or(rgb);
    if p.hard_edges {
        refine::harden(&mut alpha);
    }
    ctx.check()?;
    ctx.progress(from + (1.0 - from) * 0.6);
    let mut out = RgbaImage::new(colour.width(), colour.height());
    for ((o, c), a) in out.pixels_mut().zip(colour.pixels()).zip(&alpha.data) {
        let a8 = (a * 255.0).round() as u8;
        // Fully transparent pixels carry no colour: smaller PNGs.
        *o = if a8 == 0 { image::Rgba([0, 0, 0, 0]) } else { image::Rgba([c[0], c[1], c[2], a8]) };
    }
    Ok(DynamicImage::ImageRgba8(out))
}

/// PNG with fast deflate: results are big (photos with alpha) and staged,
/// so seconds of compression would only delay the preview.
fn write_png(img: &DynamicImage, path: &Path) -> MoryResult<()> {
    let out = BufWriter::new(File::create(path)?);
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        out,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    img.write_with_encoder(encoder).map_err(imageio::img_err)
}

#[cfg(test)]
mod tests {
    use image::GenericImageView;

    use super::*;

    fn disc() -> (RgbImage, Plane) {
        let inside = |x: u32, y: u32| (x as i32 - 20).pow(2) + (y as i32 - 15).pow(2) < 64;
        let src = RgbImage::from_fn(40, 30, |x, y| {
            if inside(x, y) {
                image::Rgb([10, 200, 30])
            } else {
                image::Rgb([240, 240, 240])
            }
        });
        // A soft model edge: half transparent on the circle's rim.
        let mask = refine::plane(40, 30, |x, y| {
            let d = ((x as f32 - 20.0).powi(2) + (y as f32 - 15.0).powi(2)).sqrt();
            (8.5 - d).clamp(0.0, 1.0)
        });
        (src, mask)
    }

    #[test]
    fn transparent_keeps_subject_pixels_exactly() {
        let (src, mask) = disc();
        let p = RemoveBgParams { decontaminate: false, ..Default::default() };
        let out = compose(&src, mask, &p, 0.0, &JobContext::detached()).unwrap().to_rgba8();
        assert_eq!(*out.get_pixel(20, 15), image::Rgba([10, 200, 30, 255]));
        assert_eq!(*out.get_pixel(1, 1), image::Rgba([0, 0, 0, 0]));
        assert!(out.pixels().any(|p| p[3] > 0 && p[3] < 255));
    }

    #[test]
    fn hard_edges_leave_no_half_transparent_pixels() {
        let (src, mask) = disc();
        let p = RemoveBgParams { hard_edges: true, ..Default::default() };
        let out = compose(&src, mask, &p, 0.0, &JobContext::detached()).unwrap().to_rgba8();
        assert!(out.pixels().all(|p| p[3] == 0 || p[3] == 255));
        assert_eq!(out.get_pixel(20, 15)[3], 255);
    }

    #[test]
    fn params_serde_matches_the_frontend() {
        let json = r#"{"decontaminate":true,"hardEdges":true,"strokes":[{"keep":false,"size":12,"points":[[1,2],[3,4]]}]}"#;
        let p: RemoveBgParams = serde_json::from_str(json).unwrap();
        assert!(p.hard_edges);
        assert_eq!(p.strokes[0].points[1], [3.0, 4.0]);
    }

    /// Runs the real model when the packs are installed:
    /// `cargo test -p mory-tools real_model -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_model() {
        let packs = mory_sidecar::packs::Packs::new(mory_core::paths::packs_dir());
        let runtime = packs.onnxruntime().expect("onnxruntime pack");
        let input = PathBuf::from(std::env::var("MORY_TEST_IMAGE").expect("MORY_TEST_IMAGE"));
        let out = std::env::temp_dir().join("morytools-nobg-test");
        std::fs::create_dir_all(&out).unwrap();
        let id = engine::MODEL.id;
        let file = packs.dir(id).join("models").join(format!("{id}.onnx"));
        let mut masks = Vec::new();
        for gpu in [true, false] {
            let model = Model { runtime: runtime.clone(), file: file.clone(), brush: PathBuf::new(), gpu };
            let mask = out.join(format!("{id}-{gpu}-mask.png"));
            let m = compute_mask(&model, &input, &mask, &JobContext::detached()).unwrap();
            let again = compute_mask(&model, &input, &mask, &JobContext::detached()).unwrap();
            let result = out.join(format!("{id}-{gpu}.png"));
            let started = Instant::now();
            render(&model, &input, &mask, &result, &RemoveBgParams::default(), &JobContext::detached())
                .unwrap();
            println!(
                "{id} gpu={gpu}: {:?} first {} ms, cached {} ms, render {:?}",
                m.provider,
                m.millis,
                again.millis,
                started.elapsed()
            );
            masks.push(image::open(&mask).unwrap().to_luma8());
        }
        // The graphics card must find the same subject as the CPU.
        let diff: Vec<u8> = masks[0].iter().zip(masks[1].iter()).map(|(a, b)| a.abs_diff(*b)).collect();
        let mean = diff.iter().map(|d| *d as f64).sum::<f64>() / diff.len() as f64;
        let far = diff.iter().filter(|d| **d > 16).count() as f64 * 100.0 / diff.len() as f64;
        println!("gpu against cpu: mean {mean:.3}, {far:.3}% of pixels off by more than 16");
        assert!(mean < 1.0 && far < 1.0, "the masks differ");
    }

    /// The brush on a real photo: `MORY_TEST_IMAGE`, `MORY_TEST_SAM` (folder
    /// with encoder.onnx and decoder.onnx), `MORY_TEST_STROKES` (JSON) and
    /// `MORY_TEST_OUT`. `MORY_TEST_FULL=1` starts from a full mask.
    #[test]
    #[ignore]
    fn real_brush() {
        let var = |n: &str| std::env::var(n).unwrap_or_default();
        let packs = mory_sidecar::packs::Packs::new(mory_core::paths::packs_dir());
        let model = Model {
            runtime: packs.onnxruntime().expect("onnxruntime pack"),
            file: packs.dir("birefnet").join("models").join("birefnet.onnx"),
            brush: PathBuf::from(var("MORY_TEST_SAM")),
            gpu: var("MORY_TEST_CPU").is_empty(),
        };
        let (input, out) = (PathBuf::from(var("MORY_TEST_IMAGE")), PathBuf::from(var("MORY_TEST_OUT")));
        std::fs::create_dir_all(&out).unwrap();
        let strokes: Vec<Stroke> = serde_json::from_str(&var("MORY_TEST_STROKES")).unwrap();
        let ctx = JobContext::detached();
        let mask = out.join("mask.png");
        let (w, h) = imageio::load_oriented(&input).unwrap().dimensions();
        match var("MORY_TEST_FULL").as_str() {
            "" => drop(compute_mask(&model, &input, &mask, &ctx).unwrap()),
            v => GrayImage::from_pixel(w, h, image::Luma([if v == "1" { 255 } else { 0 }]))
                .save(&mask)
                .unwrap(),
        }
        let t = Instant::now();
        prepare(&model, &input, &mask).unwrap();
        println!("{w}x{h} prepare {:?}", t.elapsed());
        render(&model, &input, &mask, &out.join("0.png"), &RemoveBgParams::default(), &ctx).unwrap();
        for n in 1..=strokes.len() {
            let t = Instant::now();
            stroke_zone(
                &model,
                &input,
                &mask,
                &out.join(format!("{n}z.png")),
                &strokes[..n - 1],
                &strokes[n - 1],
                [0, 255, 0],
                &ctx,
            )
            .unwrap();
            let zone = t.elapsed();
            let p = RemoveBgParams { strokes: strokes[..n].to_vec(), ..Default::default() };
            let t = Instant::now();
            preview(&model, &input, &mask, &out.join(format!("{n}p.png")), &p, &ctx).unwrap();
            let seen = t.elapsed();
            let t = Instant::now();
            render(&model, &input, &mask, &out.join(format!("{n}.png")), &p, &ctx).unwrap();
            let full = t.elapsed();
            let t = Instant::now();
            let p = RemoveBgParams { strokes: strokes[..n - 1].to_vec(), ..Default::default() };
            preview(&model, &input, &mask, &out.join("undo.png"), &p, &ctx).unwrap();
            println!(
                "stroke {n}: live zone {zone:?}, preview {seen:?}, full {full:?}, undo {:?}",
                t.elapsed()
            );
        }
    }
}
