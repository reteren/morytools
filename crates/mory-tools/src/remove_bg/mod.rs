//! Remove background (docs/tools/remove-background.md).
//!
//! The network only ever makes a **mask**: the photo is shrunk to the model's
//! 1024², the model says how much of each pixel is subject, that mask is
//! scaled back up and becomes the alpha of the untouched original. Subject
//! pixels stay byte for byte; only the edges are worked on.
//!
//! Two steps, so the UI can repaint without the model:
//! 1. [`compute_mask`] — model → full-resolution 8-bit mask PNG (staging);
//! 2. [`render`] — mask + brush zones + colour cleaning + hard edges →
//!    a transparent PNG.

pub mod brush;
pub mod engine;
pub mod refine;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::{DynamicImage, GenericImageView, GrayImage, RgbImage, RgbaImage};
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

/// Paths of the model's runtime pieces (BiRefNet, the only model).
#[derive(Debug, Clone)]
pub struct Model {
    /// `onnxruntime.dll` from the pack.
    pub runtime: PathBuf,
    /// The `.onnx` file.
    pub file: PathBuf,
    /// Try DirectML before the CPU.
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

fn to_plane(gray: &GrayImage) -> Plane {
    Plane::new(gray.width(), gray.height(), gray.pixels().map(|p| p[0] as f32 / 255.0).collect())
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
/// The model is only run for brush strokes it has not seen yet.
pub fn render(
    model: &Model,
    input: &Path,
    mask: &Path,
    output: &Path,
    params: &RemoveBgParams,
    ctx: &JobContext,
) -> MoryResult<RenderOutcome> {
    let source = imageio::load_oriented(input)?;
    let gray = image::open(mask).map_err(imageio::img_err)?.to_luma8();
    if gray.dimensions() != source.dimensions() {
        return Err(MoryError::InvalidParams("the mask does not match the image".into()));
    }
    ctx.progress(0.1);
    let img = compose(model, input, &source, to_plane(&gray), params, 0.1, ctx)?;
    write_png(&img, output)?;
    ctx.progress(1.0);
    Ok(RenderOutcome { width: img.width(), height: img.height(), bytes: std::fs::metadata(output)?.len() })
}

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
    let img = compose(model, input, &source, mask, params, 0.8, ctx)?;
    write_png(&img, output)?;
    ctx.progress(1.0);
    Ok(RenderOutcome { width: img.width(), height: img.height(), bytes: std::fs::metadata(output)?.len() })
}

/// Brush zones, colour cleaning and hard edges, in that order; progress runs
/// from `from` towards 1.0. Always RGBA: the background is gone.
fn compose(
    model: &Model,
    input: &Path,
    source: &DynamicImage,
    mut alpha: Plane,
    p: &RemoveBgParams,
    from: f32,
    ctx: &JobContext,
) -> MoryResult<DynamicImage> {
    let progress = |f: f32| ctx.progress(from + (1.0 - from) * f);
    let rgb = source.to_rgb8();
    brush::apply_strokes(&mut alpha, model, input, &rgb, &p.strokes, ctx, from, from + (1.0 - from) * 0.5)?;
    ctx.check()?;
    progress(0.5);
    // A source that already had transparency keeps it.
    if source.color().has_alpha() {
        let own = source.to_rgba8();
        alpha.data.iter_mut().zip(own.pixels()).for_each(|(a, px)| *a *= px[3] as f32 / 255.0);
    }
    // Cleaned against the soft mask: pixels that hard edges make opaque get
    // the subject's colour instead of the background's tint.
    let colour = if p.decontaminate { refine::decontaminate(&rgb, &alpha) } else { rgb };
    if p.hard_edges {
        refine::harden(&mut alpha);
    }
    ctx.check()?;
    progress(0.7);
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
    use super::*;

    /// Without strokes the model is never touched.
    fn no_model() -> Model {
        Model { runtime: PathBuf::new(), file: PathBuf::new(), gpu: false }
    }

    fn disc() -> (DynamicImage, Plane) {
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
        (DynamicImage::ImageRgb8(src), mask)
    }

    #[test]
    fn transparent_keeps_subject_pixels_exactly() {
        let (src, mask) = disc();
        let p = RemoveBgParams { decontaminate: false, ..Default::default() };
        let out = compose(&no_model(), Path::new("x"), &src, mask, &p, 0.0, &JobContext::detached())
            .unwrap()
            .to_rgba8();
        assert_eq!(*out.get_pixel(20, 15), image::Rgba([10, 200, 30, 255]));
        assert_eq!(*out.get_pixel(1, 1), image::Rgba([0, 0, 0, 0]));
        assert!(out.pixels().any(|p| p[3] > 0 && p[3] < 255));
    }

    #[test]
    fn hard_edges_leave_no_half_transparent_pixels() {
        let (src, mask) = disc();
        let p = RemoveBgParams { hard_edges: true, ..Default::default() };
        let out = compose(&no_model(), Path::new("x"), &src, mask, &p, 0.0, &JobContext::detached())
            .unwrap()
            .to_rgba8();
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
        let packs = mory_sidecar::packs::Packs::new(
            PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("morytools").join("packs"),
        );
        let runtime = packs.onnxruntime().expect("onnxruntime pack");
        let input = PathBuf::from(std::env::var("MORY_TEST_IMAGE").expect("MORY_TEST_IMAGE"));
        let out = std::env::temp_dir().join("morytools-nobg-test");
        std::fs::create_dir_all(&out).unwrap();
        let id = engine::MODEL.id;
        let file = packs.dir(id).join("models").join(format!("{id}.onnx"));
        for gpu in [true, false] {
            let model = Model { runtime: runtime.clone(), file: file.clone(), gpu };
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
        }
    }
}
