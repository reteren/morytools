//! Remove background (docs/tools/remove-background.md).
//!
//! The network only ever makes a **mask**: the photo is shrunk to the model's
//! 1024², the model says how much of each pixel is subject, that mask is
//! scaled back up and becomes the alpha of the untouched original. Subject
//! pixels stay byte for byte; only the edges are worked on.
//!
//! Two steps, so the UI can repaint without the model:
//! 1. [`compute_mask`] — model → full-resolution 8-bit mask PNG (staging);
//! 2. [`render`] — mask + edge refinement + brush strokes + colour cleaning
//!    + background → the result PNG.

pub mod engine;
pub mod refine;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, GrayImage, RgbImage, RgbaImage};
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

pub use engine::{Provider, MODELS};
use refine::{Plane, Stroke};

use crate::imageio;

/// Model used when nothing else is chosen (the Explorer quick action).
pub const DEFAULT_MODEL: &str = "birefnet";
/// Default of the edge-refinement slider: off. BiRefNet's own edges measured
/// cleaner than any guided-filter pass over them; the slider is for softer
/// models (IS-Net) and frizzy hair.
pub const DEFAULT_EDGE: u8 = 0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Background {
    Transparent,
    Color {
        color: [u8; 3],
    },
    /// Another picture behind the subject, scaled to cover.
    Image {
        path: PathBuf,
    },
    /// The mask itself, white subject on black.
    Mask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveBgParams {
    /// Edge refinement 0–100.
    pub edge: u8,
    /// Clean the background's colour out of half-transparent edges.
    pub decontaminate: bool,
    #[serde(default)]
    pub strokes: Vec<Stroke>,
    pub background: Background,
    /// Crop the result to the subject.
    #[serde(default)]
    pub trim: bool,
}

impl Default for RemoveBgParams {
    fn default() -> Self {
        Self {
            edge: DEFAULT_EDGE,
            decontaminate: true,
            strokes: Vec::new(),
            background: Background::Transparent,
            trim: false,
        }
    }
}

/// Paths of one model's runtime pieces.
#[derive(Debug, Clone)]
pub struct Model {
    pub id: String,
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
    /// Where the result sits in the source (non-zero after trimming).
    pub x: u32,
    pub y: u32,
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
    let spec = engine::spec(&model.id)?;
    if !model.file.is_file() {
        return Err(MoryError::PackMissing(model.id.clone()));
    }
    ctx.check()?;
    let small = engine::infer(&model.runtime, &model.file, spec, rgb, model.gpu)?;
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
pub fn render(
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
    let (img, (x, y)) = compose(&source, to_plane(&gray), params, 0.1, ctx)?;
    write_png(&img, output)?;
    ctx.progress(1.0);
    Ok(RenderOutcome {
        width: img.width(),
        height: img.height(),
        bytes: std::fs::metadata(output)?.len(),
        x,
        y,
    })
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
    let (img, (x, y)) = compose(&source, mask, params, 0.8, ctx)?;
    write_png(&img, output)?;
    ctx.progress(1.0);
    Ok(RenderOutcome {
        width: img.width(),
        height: img.height(),
        bytes: std::fs::metadata(output)?.len(),
        x,
        y,
    })
}

/// Refinement, strokes, colour cleaning and the background, in that order.
/// Progress runs from `from` towards 1.0. Returns the image and its origin
/// in the source (moved by trimming).
fn compose(
    source: &DynamicImage,
    mask: Plane,
    p: &RemoveBgParams,
    from: f32,
    ctx: &JobContext,
) -> MoryResult<(DynamicImage, (u32, u32))> {
    let progress = |f: f32| ctx.progress(from + (1.0 - from) * f);
    let rgb = source.to_rgb8();
    let mut alpha = refine::refine_edges(&rgb, &mask, p.edge.min(100));
    ctx.check()?;
    progress(0.3);
    refine::apply_strokes(&mut alpha, &p.strokes);
    // A source that already had transparency keeps it.
    if source.color().has_alpha() {
        let own = source.to_rgba8();
        alpha.data.iter_mut().zip(own.pixels()).for_each(|(a, px)| *a *= px[3] as f32 / 255.0);
    }
    let colour = if p.decontaminate && !matches!(p.background, Background::Mask) {
        refine::decontaminate(&rgb, &alpha)
    } else {
        rgb
    };
    ctx.check()?;
    progress(0.7);
    let (w, h) = colour.dimensions();
    let mut img = match &p.background {
        Background::Transparent => {
            let mut out = RgbaImage::new(w, h);
            for ((o, c), a) in out.pixels_mut().zip(colour.pixels()).zip(&alpha.data) {
                let a8 = (a * 255.0).round() as u8;
                // Fully transparent pixels carry no colour: smaller PNGs.
                *o = if a8 == 0 { image::Rgba([0, 0, 0, 0]) } else { image::Rgba([c[0], c[1], c[2], a8]) };
            }
            DynamicImage::ImageRgba8(out)
        }
        Background::Color { color } => {
            let mut out = colour;
            for (px, a) in out.pixels_mut().zip(&alpha.data) {
                for c in 0..3 {
                    px[c] = (px[c] as f32 * a + color[c] as f32 * (1.0 - a)).round() as u8;
                }
            }
            DynamicImage::ImageRgb8(out)
        }
        Background::Image { path } => {
            let bg = cover(&imageio::load_oriented(path)?.to_rgb8(), w, h);
            let mut out = colour;
            for ((px, b), a) in out.pixels_mut().zip(bg.pixels()).zip(&alpha.data) {
                for c in 0..3 {
                    px[c] = (px[c] as f32 * a + b[c] as f32 * (1.0 - a)).round() as u8;
                }
            }
            DynamicImage::ImageRgb8(out)
        }
        Background::Mask => DynamicImage::ImageLuma8(to_gray(&alpha)),
    };
    let mut origin = (0, 0);
    if p.trim {
        let (x, y, tw, th) = refine::bounds(&alpha).ok_or(MoryError::CropEmpty)?;
        img = img.crop_imm(x, y, tw, th);
        origin = (x, y);
    }
    Ok((img, origin))
}

/// `bg` scaled to cover `w`×`h` and centred, like CSS `object-fit: cover`.
fn cover(bg: &RgbImage, w: u32, h: u32) -> RgbImage {
    let scale = (w as f32 / bg.width() as f32).max(h as f32 / bg.height() as f32);
    let sw = ((bg.width() as f32 * scale).ceil() as u32).max(w);
    let sh = ((bg.height() as f32 * scale).ceil() as u32).max(h);
    let scaled = image::imageops::resize(bg, sw, sh, FilterType::Lanczos3);
    image::imageops::crop_imm(&scaled, (sw - w) / 2, (sh - h) / 2, w, h).to_image()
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

    fn params(background: Background) -> RemoveBgParams {
        RemoveBgParams { edge: 0, decontaminate: false, strokes: vec![], background, trim: false }
    }

    fn disc() -> (DynamicImage, Plane) {
        let src = RgbImage::from_fn(40, 30, |x, y| {
            if (x as i32 - 20).pow(2) + (y as i32 - 15).pow(2) < 64 {
                image::Rgb([10, 200, 30])
            } else {
                image::Rgb([240, 240, 240])
            }
        });
        let mask = refine::plane(40, 30, |x, y| {
            if (x as i32 - 20).pow(2) + (y as i32 - 15).pow(2) < 64 {
                1.0
            } else {
                0.0
            }
        });
        (DynamicImage::ImageRgb8(src), mask)
    }

    #[test]
    fn transparent_keeps_subject_pixels_exactly() {
        let (src, mask) = disc();
        let out = compose(&src, mask, &params(Background::Transparent), 0.0, &JobContext::detached())
            .unwrap()
            .0
            .to_rgba8();
        assert_eq!(*out.get_pixel(20, 15), image::Rgba([10, 200, 30, 255]));
        assert_eq!(*out.get_pixel(1, 1), image::Rgba([0, 0, 0, 0]));
    }

    #[test]
    fn colour_mask_and_trim() {
        let (src, mask) = disc();
        let ctx = JobContext::detached();
        let red = compose(&src, mask.clone(), &params(Background::Color { color: [255, 0, 0] }), 0.0, &ctx)
            .unwrap()
            .0;
        assert_eq!(red.to_rgb8().get_pixel(1, 1).0, [255, 0, 0]);
        assert_eq!(red.to_rgb8().get_pixel(20, 15).0, [10, 200, 30]);
        let m = compose(&src, mask.clone(), &params(Background::Mask), 0.0, &ctx).unwrap().0.to_luma8();
        assert_eq!((m.get_pixel(20, 15)[0], m.get_pixel(0, 0)[0]), (255, 0));
        let trimmed =
            compose(&src, mask, &RemoveBgParams { trim: true, ..params(Background::Transparent) }, 0.0, &ctx)
                .unwrap();
        assert_eq!((trimmed.0.width(), trimmed.0.height(), trimmed.1), (15, 15, (13, 8)));
    }

    #[test]
    fn params_serde_matches_the_frontend() {
        let json = r#"{"edge":30,"decontaminate":true,"strokes":[{"keep":false,"size":12,"hardness":0.5,"points":[[1,2],[3,4]]}],"background":{"kind":"color","color":[1,2,3]},"trim":true}"#;
        let p: RemoveBgParams = serde_json::from_str(json).unwrap();
        assert_eq!(p.background, Background::Color { color: [1, 2, 3] });
        assert_eq!(p.strokes[0].points[1], [3.0, 4.0]);
    }

    /// Runs the real models when the packs are installed:
    /// `cargo test -p mory-tools real_models -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_models() {
        let packs = mory_sidecar::packs::Packs::new(
            PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("morytools").join("packs"),
        );
        let runtime = packs.onnxruntime().expect("onnxruntime pack");
        let input = PathBuf::from(std::env::var("MORY_TEST_IMAGE").expect("MORY_TEST_IMAGE"));
        let out = std::env::temp_dir().join("morytools-nobg-test");
        std::fs::create_dir_all(&out).unwrap();
        for spec in MODELS {
            for gpu in [true, false] {
                let file = packs.dir(spec.id).join("models").join(format!("{}.onnx", spec.id));
                if !file.is_file() {
                    continue;
                }
                let model = Model { id: spec.id.into(), runtime: runtime.clone(), file, gpu };
                let mask = out.join(format!("{}-{gpu}-mask.png", spec.id));
                let m = compute_mask(&model, &input, &mask, &JobContext::detached()).unwrap();
                let again = compute_mask(&model, &input, &mask, &JobContext::detached()).unwrap();
                let result = out.join(format!("{}-{gpu}.png", spec.id));
                let started = Instant::now();
                render(&input, &mask, &result, &RemoveBgParams::default(), &JobContext::detached()).unwrap();
                println!(
                    "{} gpu={gpu}: {:?} first {} ms, cached {} ms, render {:?}",
                    spec.id,
                    m.provider,
                    m.millis,
                    again.millis,
                    started.elapsed()
                );
            }
        }
    }
}
