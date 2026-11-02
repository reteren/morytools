//! Repix (docs/tools/repix.md): any picture into a crisp pixel-art sprite —
//! background cut away, nearest-neighbour shrink into a square canvas, an
//! optional limited palette — then touched up by hand.
//!
//! Ported from the author's own Repix (github.com/reteren/Repix, GPL-3.0).
//! The background is no longer found by Repix's bundled u2netp: the mask comes
//! from Remove background's BiRefNet ([`crate::remove_bg::compute_mask`]), so
//! both tools share one model and one pack. The mask is computed once per
//! picture at full resolution; size, threshold and palette re-render over it
//! without the model.
//!
//! Order matters and is kept from Repix: cut at full resolution (the model
//! sees the real detail, the edge is exact), then shrink (hard pixel edges),
//! then limit colours (the palette is fitted to the final pixels).

pub mod edit;
pub mod quantize;

use std::collections::VecDeque;
use std::path::Path;

use image::{imageops, DynamicImage, GrayImage, Rgba, RgbaImage};
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

pub use edit::Edit;

use crate::imageio;

/// Sprite sizes the UI offers; the CLI may ask for anything in 1..=MAX_SIZE.
pub const MAX_SIZE: u32 = 1024;

/// Max RGB distance for a pixel to count as the backdrop's colour.
const BG_TOLERANCE: f32 = 60.0;
/// Share of the border that must be the backdrop's colour to call it uniform.
const BG_UNIFORMITY: f32 = 0.65;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RepixParams {
    /// Side of the square sprite, px.
    pub size: u32,
    pub remove_bg: bool,
    /// How sure the mask must be (0–1) for a pixel to stay.
    pub threshold: f32,
    /// On a near-uniform backdrop (a product shot on white) the backdrop is
    /// flood-filled from the border, and the mask may only erase pixels of
    /// the backdrop's colour, so it never eats dark parts of the object.
    pub flood: bool,
    pub limit_colors: bool,
    /// 2–256 colours when `limit_colors`.
    pub colors: u32,
    pub dither: bool,
}

impl Default for RepixParams {
    fn default() -> Self {
        Self {
            size: 64,
            remove_bg: true,
            threshold: 0.5,
            flood: true,
            limit_colors: false,
            colors: 16,
            dither: false,
        }
    }
}

/// Which way the background went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Background {
    /// Kept (removal off).
    None,
    /// The model's mask alone (a busy backdrop).
    Neural,
    /// The mask anchored to a uniform backdrop.
    Hybrid,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepixOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub background: Background,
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
    let source = imageio::load_oriented(input)?.to_rgba8();
    ctx.progress(0.2);
    ctx.check()?;
    let mask = match (params.remove_bg, mask) {
        (false, _) => None,
        (true, None) => return Err(MoryError::InvalidParams("background removal needs a mask".into())),
        (true, Some(path)) => {
            let gray = image::open(path).map_err(imageio::img_err)?.to_luma8();
            if gray.dimensions() != source.dimensions() {
                return Err(MoryError::InvalidParams("the mask does not match the image".into()));
            }
            Some(gray)
        }
    };
    ctx.progress(0.4);
    ctx.check()?;
    let (img, background, palette) = compose(source, mask.as_ref(), params, ctx)?;
    write_png(&img, output)?;
    ctx.progress(1.0);
    Ok(RepixOutcome {
        width: img.width(),
        height: img.height(),
        bytes: std::fs::metadata(output)?.len(),
        background,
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

fn compose(
    mut cut: RgbaImage,
    mask: Option<&GrayImage>,
    params: &RepixParams,
    ctx: &JobContext,
) -> MoryResult<(RgbaImage, Background, Vec<[u8; 3]>)> {
    let mut background = Background::None;
    if let Some(mask) = mask {
        let flood = if params.flood { uniform_backdrop(&cut) } else { None };
        background = if flood.is_some() { Background::Hybrid } else { Background::Neural };
        ctx.check()?;
        let threshold = (params.threshold.clamp(0.0, 1.0) * 255.0).round() as u8;
        let w = cut.width() as usize;
        for (x, y, px) in cut.enumerate_pixels_mut() {
            let model_bg = mask.get_pixel(x, y)[0] < threshold;
            let remove = match &flood {
                Some(f) => {
                    f.map[y as usize * w + x as usize] || (model_bg && distance(px, &f.color) <= BG_TOLERANCE)
                }
                None => model_bg,
            };
            if remove {
                px[3] = 0;
            }
        }
    }
    ctx.progress(0.7);
    ctx.check()?;

    let (w, h) = cut.dimensions();
    let target = params.size;
    let scale = (target as f32 / w as f32).min(target as f32 / h as f32);
    let nw = ((w as f32 * scale).round() as u32).clamp(1, target);
    let nh = ((h as f32 * scale).round() as u32).clamp(1, target);
    let small = imageops::resize(&cut, nw, nh, imageops::FilterType::Nearest);
    let mut canvas = RgbaImage::new(target, target);
    let (ox, oy) = ((target - nw) / 2, (target - nh) / 2);
    for (x, y, px) in small.enumerate_pixels() {
        // Hard edges: each pixel is fully there or fully gone.
        let p = if px[3] >= 128 { Rgba([px[0], px[1], px[2], 255]) } else { Rgba([0, 0, 0, 0]) };
        canvas.put_pixel(ox + x, oy + y, p);
    }
    let palette = if params.limit_colors {
        quantize::limit_colors(&mut canvas, params.colors.clamp(2, 256), params.dither)
    } else {
        Vec::new()
    };
    Ok((canvas, background, palette))
}

fn distance(px: &Rgba<u8>, c: &[f32; 3]) -> f32 {
    (0..3).map(|i| (px[i] as f32 - c[i]).powi(2)).sum::<f32>().sqrt()
}

/// A near-uniform backdrop: its colour and every pixel reachable from the
/// border through that colour. `None` when the border is too varied.
struct Backdrop {
    map: Vec<bool>,
    color: [f32; 3],
}

fn uniform_backdrop(img: &RgbaImage) -> Option<Backdrop> {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 {
        return None;
    }
    let mut border = Vec::with_capacity(2 * (w + h) as usize);
    for x in 0..w {
        border.push((x, 0));
        border.push((x, h - 1));
    }
    for y in 1..h - 1 {
        border.push((0, y));
        border.push((w - 1, y));
    }
    let n = border.len() as f32;
    let mut color = [0f32; 3];
    for &(x, y) in &border {
        let p = img.get_pixel(x, y);
        for c in 0..3 {
            color[c] += p[c] as f32 / n;
        }
    }
    let matching =
        border.iter().filter(|&&(x, y)| distance(img.get_pixel(x, y), &color) <= BG_TOLERANCE).count();
    if (matching as f32) / n < BG_UNIFORMITY {
        return None;
    }

    let wi = w as usize;
    let mut map = vec![false; wi * h as usize];
    let mut queue = VecDeque::new();
    let push = |x: u32, y: u32, map: &mut Vec<bool>, queue: &mut VecDeque<(u32, u32)>| {
        let i = y as usize * wi + x as usize;
        if !map[i] && distance(img.get_pixel(x, y), &color) <= BG_TOLERANCE {
            map[i] = true;
            queue.push_back((x, y));
        }
    };
    for &(x, y) in &border {
        push(x, y, &mut map, &mut queue);
    }
    while let Some((x, y)) = queue.pop_front() {
        if x > 0 {
            push(x - 1, y, &mut map, &mut queue);
        }
        if x + 1 < w {
            push(x + 1, y, &mut map, &mut queue);
        }
        if y > 0 {
            push(x, y - 1, &mut map, &mut queue);
        }
        if y + 1 < h {
            push(x, y + 1, &mut map, &mut queue);
        }
    }
    Some(Backdrop { map, color })
}

fn write_png(img: &RgbaImage, path: &Path) -> MoryResult<()> {
    DynamicImage::ImageRgba8(img.clone())
        .save_with_format(path, image::ImageFormat::Png)
        .map_err(imageio::img_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 40×20 white sheet with a dark-red 10×10 square in the middle, and a
    /// mask that is sure about the square only.
    fn scene(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let img = RgbaImage::from_fn(40, 20, |x, y| {
            if (15..25).contains(&x) && (5..15).contains(&y) {
                Rgba([120, 10, 10, 255])
            } else {
                Rgba([250, 250, 250, 255])
            }
        });
        let mask = GrayImage::from_fn(40, 20, |x, y| {
            image::Luma([if (15..25).contains(&x) && (5..15).contains(&y) { 230 } else { 10 }])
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
        assert_eq!(outcome.background, Background::Hybrid);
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
        assert_eq!(outcome.background, Background::None);
        assert_eq!(image::open(&out).unwrap().to_rgba8().get_pixel(0, 4).0, [250, 250, 250, 255]);
        let cut = RepixParams { size: 8, ..Default::default() };
        assert!(run(&src, None, &out, &cut, &JobContext::detached()).is_err());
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
