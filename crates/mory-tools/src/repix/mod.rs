//! Repix (docs/tools/repix.md): any picture into a crisp pixel-art sprite —
//! background cut away, shrink into a square canvas, an optional limited
//! palette — then touched up by hand.
//!
//! Ported from the author's own Repix (github.com/reteren/Repix, GPL-3.0).
//! The background is not found by Repix's bundled u2netp: the mask comes from
//! Remove background's BiRefNet ([`crate::remove_bg::compute_mask`]), so both
//! tools share one model and one pack, and the cut is as clean as Remove
//! background's. The mask is computed once per picture at full resolution;
//! size, threshold and palette re-render over it without the model.
//!
//! Order: cut at full resolution (the model sees the real detail), clean the
//! backdrop's colour out of the edge (as Remove background does), shrink, then
//! limit colours (the palette is fitted to the final pixels).
//!
//! Repix's "uniform backdrop" anchor is gone (D-048): it kept every pixel that
//! was not the backdrop's colour whatever the mask said, so the light fringe
//! around an outline survived as white specks at any threshold.

pub mod edit;
pub mod quantize;

use std::path::Path;

use image::{DynamicImage, Rgba, RgbaImage};
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

pub use edit::Edit;

use crate::imageio;
use crate::remove_bg::refine::{self, Plane};

/// Sprite sizes the UI offers; the CLI may ask for anything in 1..=MAX_SIZE.
pub const MAX_SIZE: u32 = 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RepixParams {
    /// Side of the square sprite, px.
    pub size: u32,
    pub remove_bg: bool,
    /// How much of a sprite pixel's patch of the picture (0–1) must be the
    /// object for the pixel to stay. Higher trims the outline harder.
    pub threshold: f32,
    pub limit_colors: bool,
    /// 2–256 colours when `limit_colors`.
    pub colors: u32,
    pub dither: bool,
}

impl Default for RepixParams {
    fn default() -> Self {
        Self { size: 64, remove_bg: true, threshold: 0.5, limit_colors: false, colors: 16, dither: false }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepixOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// The palette applied by colour limiting (empty when off).
    pub palette: Vec<[u8; 3]>,
}

/// Renders the sprite of `input` into `output` (PNG). `mask` is the 8-bit
/// mask from [`crate::remove_bg::compute_mask`]; it is required when
/// `params.remove_bg`.
pub fn run(
    input: &Path,
    mask: Option<&Path>,
    output: &Path,
    params: &RepixParams,
    ctx: &JobContext,
) -> MoryResult<RepixOutcome> {
    if params.size == 0 || params.size > MAX_SIZE {
        return Err(MoryError::InvalidParams(format!("size must be 1..={MAX_SIZE}")));
    }
    let source = imageio::load_oriented(input)?;
    let (w, h) = (source.width(), source.height());
    ctx.progress(0.15);
    ctx.check()?;
    // The picture's own transparency counts, with or without the model.
    let mut alpha = if source.color().has_alpha() {
        Plane::new(w, h, source.to_rgba8().pixels().map(|p| p[3] as f32 / 255.0).collect())
    } else {
        Plane::new(w, h, vec![1.0; (w * h) as usize])
    };
    let rgb = source.to_rgb8();
    drop(source);
    let colour = match (params.remove_bg, mask) {
        (false, _) => rgb,
        (true, None) => return Err(MoryError::InvalidParams("background removal needs a mask".into())),
        (true, Some(path)) => {
            let gray = image::open(path).map_err(imageio::img_err)?.to_luma8();
            if gray.dimensions() != (w, h) {
                return Err(MoryError::InvalidParams("the mask does not match the image".into()));
            }
            for (a, m) in alpha.data.iter_mut().zip(gray.pixels()) {
                *a *= m[0] as f32 / 255.0;
            }
            ctx.progress(0.3);
            ctx.check()?;
            refine::decontaminate(&rgb, &alpha)
        }
    };
    ctx.progress(0.6);
    ctx.check()?;
    let mut img = shrink(&colour, &alpha, params.size, params.threshold);
    ctx.progress(0.8);
    let palette = if params.limit_colors {
        quantize::limit_colors(&mut img, params.colors.clamp(2, 256), params.dither)
    } else {
        Vec::new()
    };
    write_png(&img, output)?;
    ctx.progress(1.0);
    Ok(RepixOutcome {
        width: img.width(),
        height: img.height(),
        bytes: std::fs::metadata(output)?.len(),
        palette,
    })
}

/// A sprite from [`run`] with the hand edits applied, into `output`.
pub fn apply_edits(base: &Path, edits: &[Edit], output: &Path) -> MoryResult<(u32, u32, u64)> {
    let mut img = image::open(base).map_err(imageio::img_err)?.to_rgba8();
    edit::apply(&mut img, edits);
    write_png(&img, output)?;
    Ok((img.width(), img.height(), std::fs::metadata(output)?.len()))
}

/// Fits the picture into a `target`² canvas with transparent margins. Each
/// sprite pixel covers a patch of the picture: it stays (fully opaque) when
/// the mean alpha of the patch reaches `threshold`, and takes the colour of
/// the patch's centre — or, when the centre is background, of its most solid
/// pixel — so pixel art keeps its hard colours instead of a blur.
fn shrink(colour: &image::RgbImage, alpha: &Plane, target: u32, threshold: f32) -> RgbaImage {
    let (w, h) = colour.dimensions();
    let scale = (target as f32 / w as f32).min(target as f32 / h as f32);
    let nw = ((w as f32 * scale).round() as u32).clamp(1, target);
    let nh = ((h as f32 * scale).round() as u32).clamp(1, target);
    let (ox, oy) = ((target - nw) / 2, (target - nh) / 2);
    // Never 0, so a tiny sliver of object at threshold 0 still needs some cover.
    let threshold = threshold.clamp(0.0, 1.0).max(1e-3);
    let span = |i: u32, n: u32, len: u32| {
        let a = (i as u64 * len as u64 / n as u64) as u32;
        let b = (((i + 1) as u64 * len as u64 / n as u64) as u32).max(a + 1).min(len);
        (a.min(len - 1), b)
    };
    let at = |x: u32, y: u32| alpha.data[(y * w + x) as usize];
    let mut canvas = RgbaImage::new(target, target);
    for ty in 0..nh {
        let (y0, y1) = span(ty, nh, h);
        for tx in 0..nw {
            let (x0, x1) = span(tx, nw, w);
            let mut sum = 0.0;
            let mut best = (x0, y0, -1.0f32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let a = at(x, y);
                    sum += a;
                    if a > best.2 {
                        best = (x, y, a);
                    }
                }
            }
            let cover = sum / ((x1 - x0) * (y1 - y0)) as f32;
            if cover < threshold {
                continue;
            }
            let (cx, cy) = ((x0 + x1 - 1) / 2, (y0 + y1 - 1) / 2);
            let (sx, sy) = if at(cx, cy) >= 0.5 { (cx, cy) } else { (best.0, best.1) };
            let c = colour.get_pixel(sx, sy);
            canvas.put_pixel(ox + tx, oy + ty, Rgba([c[0], c[1], c[2], 255]));
        }
    }
    canvas
}

fn write_png(img: &RgbaImage, path: &Path) -> MoryResult<()> {
    DynamicImage::ImageRgba8(img.clone())
        .save_with_format(path, image::ImageFormat::Png)
        .map_err(imageio::img_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GrayImage;

    /// 40×20 white sheet with a dark-red 10×10 square in the middle, and a
    /// mask that is sure about the square only (BiRefNet gives 255 inside).
    fn scene(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let img = RgbaImage::from_fn(40, 20, |x, y| {
            if (15..25).contains(&x) && (5..15).contains(&y) {
                Rgba([120, 10, 10, 255])
            } else {
                Rgba([250, 250, 250, 255])
            }
        });
        let mask = GrayImage::from_fn(40, 20, |x, y| {
            image::Luma([if (15..25).contains(&x) && (5..15).contains(&y) { 255 } else { 10 }])
        });
        let (src, m) = (dir.join("in.png"), dir.join("mask.png"));
        img.save(&src).unwrap();
        mask.save(&m).unwrap();
        (src, m)
    }

    #[test]
    fn cuts_shrinks_into_a_square_and_pads() {
        let dir = tempfile::tempdir().unwrap();
        let (src, mask) = scene(dir.path());
        let out = dir.path().join("out.png");
        let params = RepixParams { size: 8, ..Default::default() };
        let outcome = run(&src, Some(&mask), &out, &params, &JobContext::detached()).unwrap();
        assert_eq!((outcome.width, outcome.height), (8, 8));
        let img = image::open(&out).unwrap().to_rgba8();
        // 40×20 → 8×4, centred: rows 0–1 and 6–7 are padding.
        assert_eq!(img.get_pixel(4, 0)[3], 0);
        assert_eq!(img.get_pixel(4, 4).0, [120, 10, 10, 255]);
        assert_eq!(img.get_pixel(0, 4)[3], 0, "white backdrop is cut");
        assert!(img.pixels().all(|p| p[3] == 0 || p[3] == 255));
    }

    #[test]
    fn keeps_the_background_without_removal_and_needs_a_mask_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let (src, _) = scene(dir.path());
        let out = dir.path().join("out.png");
        let keep = RepixParams { size: 8, remove_bg: false, ..Default::default() };
        let outcome = run(&src, None, &out, &keep, &JobContext::detached()).unwrap();
        assert!(outcome.palette.is_empty());
        assert_eq!(image::open(&out).unwrap().to_rgba8().get_pixel(0, 4).0, [250, 250, 250, 255]);
        let cut = RepixParams { size: 8, ..Default::default() };
        assert!(run(&src, None, &out, &cut, &JobContext::detached()).is_err());
    }

    /// The bug D-048 fixed: a light-grey fringe around a dark outline on a
    /// white sheet is not the sheet's colour, but the mask says background,
    /// so it must go.
    #[test]
    fn a_fringe_the_mask_rejects_is_cut() {
        let dir = tempfile::tempdir().unwrap();
        let img = RgbaImage::from_fn(40, 40, |x, y| match (x, y) {
            (10..30, 10..30) => Rgba([30, 20, 20, 255]),
            (8..32, 8..32) => Rgba([180, 175, 170, 255]),
            _ => Rgba([255, 255, 255, 255]),
        });
        let mask = GrayImage::from_fn(40, 40, |x, y| {
            image::Luma([if (10..30).contains(&x) && (10..30).contains(&y) { 255 } else { 0 }])
        });
        let (src, m, out) = (dir.path().join("in.png"), dir.path().join("m.png"), dir.path().join("o.png"));
        img.save(&src).unwrap();
        mask.save(&m).unwrap();
        run(&src, Some(&m), &out, &RepixParams { size: 20, ..Default::default() }, &JobContext::detached())
            .unwrap();
        let sprite = image::open(&out).unwrap().to_rgba8();
        // Fringe at 8..10 → sprite pixel 4; object from sprite pixel 5.
        assert_eq!(sprite.get_pixel(4, 10)[3], 0, "fringe kept");
        assert_eq!(sprite.get_pixel(5, 10).0, [30, 20, 20, 255]);
    }

    #[test]
    fn threshold_is_the_share_of_the_patch() {
        // One sprite pixel over a 4×4 patch, a quarter of it object.
        let colour = image::RgbImage::from_pixel(4, 4, image::Rgb([9, 9, 9]));
        let mut a = vec![0.0; 16];
        for i in [0, 1, 4, 5] {
            a[i] = 1.0;
        }
        let alpha = Plane::new(4, 4, a);
        assert_eq!(shrink(&colour, &alpha, 1, 0.2).get_pixel(0, 0)[3], 255);
        assert_eq!(shrink(&colour, &alpha, 1, 0.5).get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn edits_go_on_top_of_the_sprite() {
        let dir = tempfile::tempdir().unwrap();
        let (src, mask) = scene(dir.path());
        let (base, out) = (dir.path().join("base.png"), dir.path().join("edited.png"));
        run(
            &src,
            Some(&mask),
            &base,
            &RepixParams { size: 8, ..Default::default() },
            &JobContext::detached(),
        )
        .unwrap();
        let edits = [Edit::Pixels { color: Some([0, 255, 0]), pixels: vec![[0, 0]] }];
        assert_eq!(apply_edits(&base, &edits, &out).unwrap().0, 8);
        assert_eq!(image::open(&out).unwrap().to_rgba8().get_pixel(0, 0).0, [0, 255, 0, 255]);
    }
}
