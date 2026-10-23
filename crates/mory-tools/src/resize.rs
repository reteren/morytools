//! Resize — downscale only. Spec: docs/tools/resize.md.
//!
//! Phase 1 scope implemented here: still images and animated GIF (every frame,
//! delays kept). Video goes through FFmpeg in Phase 8.

use std::path::Path;

use image::imageops::FilterType;
use image::Frame;
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

use crate::imageio;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ResizeFilter {
    /// Sharp, best for photos. Default.
    #[default]
    Lanczos,
    /// Smooth and fast.
    Bilinear,
    /// Between the two.
    Bicubic,
    /// No interpolation. The only right choice for pixel art.
    Nearest,
}

impl ResizeFilter {
    fn to_image(self) -> FilterType {
        match self {
            ResizeFilter::Lanczos => FilterType::Lanczos3,
            ResizeFilter::Bilinear => FilterType::Triangle,
            ResizeFilter::Bicubic => FilterType::CatmullRom,
            ResizeFilter::Nearest => FilterType::Nearest,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizeParams {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub filter: ResizeFilter,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizeOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// The other side when one is typed and "Keep aspect ratio" is on. Mirrors
/// the frontend logic so the CLI and quick actions agree with the UI.
/// Rounds to nearest, never returns 0.
pub fn proportional(orig_w: u32, orig_h: u32, new_w: Option<u32>, new_h: Option<u32>) -> (u32, u32) {
    let (ow, oh) = (orig_w.max(1) as f64, orig_h.max(1) as f64);
    match (new_w, new_h) {
        (Some(w), _) => (w.max(1), ((w as f64) * oh / ow).round().max(1.0) as u32),
        (None, Some(h)) => (((h as f64) * ow / oh).round().max(1.0) as u32, h.max(1)),
        (None, None) => (orig_w, orig_h),
    }
}

/// The 1/2 and 1/4 buttons.
pub fn fraction(orig_w: u32, orig_h: u32, divisor: u32) -> (u32, u32) {
    let d = divisor.max(1);
    ((orig_w / d).max(1), (orig_h / d).max(1))
}

pub fn validate(orig_w: u32, orig_h: u32, p: &ResizeParams) -> MoryResult<()> {
    if p.width == 0 || p.height == 0 {
        return Err(MoryError::InvalidParams("width and height must be at least 1".into()));
    }
    if p.width > orig_w || p.height > orig_h {
        return Err(MoryError::WouldUpscale { orig_w, orig_h });
    }
    Ok(())
}

/// Resizes `input` into `output`. The output format follows `output`'s
/// extension (normally the same as the input's).
pub fn run(input: &Path, output: &Path, p: &ResizeParams, ctx: &JobContext) -> MoryResult<ResizeOutcome> {
    if imageio::is_gif(input) && imageio::is_gif(output) {
        return run_gif(input, output, p, ctx);
    }

    let img = imageio::load_oriented(input)?;
    validate(img.width(), img.height(), p)?;
    ctx.check()?;
    ctx.progress(0.3);

    let resized = img.resize_exact(p.width, p.height, p.filter.to_image());
    ctx.check()?;
    ctx.progress(0.8);

    imageio::save_like(&resized, output)?;
    ctx.progress(1.0);
    Ok(ResizeOutcome { width: p.width, height: p.height, bytes: std::fs::metadata(output)?.len() })
}

fn run_gif(input: &Path, output: &Path, p: &ResizeParams, ctx: &JobContext) -> MoryResult<ResizeOutcome> {
    let frames = imageio::load_gif_frames(input)?;
    let first = frames.first().ok_or_else(|| MoryError::Image("GIF has no frames".into()))?;
    let (ow, oh) = first.buffer().dimensions();
    validate(ow, oh, p)?;

    let total = frames.len() as f32;
    let mut out = Vec::with_capacity(frames.len());
    for (i, frame) in frames.into_iter().enumerate() {
        ctx.check()?;
        let delay = frame.delay();
        let buf = image::imageops::resize(frame.buffer(), p.width, p.height, p.filter.to_image());
        out.push(Frame::from_parts(buf, 0, 0, delay));
        ctx.progress(0.9 * (i as f32 + 1.0) / total);
    }

    imageio::save_gif_frames(out, output)?;
    ctx.progress(1.0);
    Ok(ResizeOutcome { width: p.width, height: p.height, bytes: std::fs::metadata(output)?.len() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn proportional_rounds_and_never_hits_zero() {
        assert_eq!(proportional(1920, 1080, Some(1280), None), (1280, 720));
        assert_eq!(proportional(1920, 1080, None, Some(540)), (960, 540));
        assert_eq!(proportional(1000, 3, Some(10), None), (10, 1));
        assert_eq!(proportional(333, 333, None, None), (333, 333));
    }

    #[test]
    fn fractions() {
        assert_eq!(fraction(1920, 1080, 2), (960, 540));
        assert_eq!(fraction(3, 3, 4), (1, 1));
    }

    #[test]
    fn rejects_upscale_and_zero() {
        let p = ResizeParams { width: 200, height: 100, filter: ResizeFilter::Lanczos };
        assert!(matches!(validate(100, 100, &p), Err(MoryError::WouldUpscale { .. })));
        let p = ResizeParams { width: 0, height: 10, filter: ResizeFilter::Lanczos };
        assert!(matches!(validate(100, 100, &p), Err(MoryError::InvalidParams(_))));
    }

    #[test]
    fn resizes_png_and_jpeg() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("in.png");
        RgbaImage::from_pixel(64, 32, Rgba([200, 10, 10, 128])).save(&src).unwrap();
        let p = ResizeParams { width: 32, height: 16, filter: ResizeFilter::Lanczos };

        let out_png = dir.path().join("out.png");
        let r = run(&src, &out_png, &p, &JobContext::detached()).unwrap();
        assert_eq!((r.width, r.height), (32, 16));
        assert_eq!(imageio::dimensions(&out_png).unwrap(), (32, 16));

        // RGBA → JPEG must not fail: alpha is flattened.
        let out_jpg = dir.path().join("out.jpg");
        run(&src, &out_jpg, &p, &JobContext::detached()).unwrap();
        assert_eq!(imageio::dimensions(&out_jpg).unwrap(), (32, 16));
    }

    #[test]
    fn resizes_every_gif_frame() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("in.gif");
        let frames: Vec<Frame> =
            (0..3u8).map(|i| Frame::new(RgbaImage::from_pixel(40, 20, Rgba([i * 80, 0, 0, 255])))).collect();
        imageio::save_gif_frames(frames, &src).unwrap();

        let out = dir.path().join("out.gif");
        let p = ResizeParams { width: 20, height: 10, filter: ResizeFilter::Nearest };
        run(&src, &out, &p, &JobContext::detached()).unwrap();
        let back = imageio::load_gif_frames(&out).unwrap();
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].buffer().dimensions(), (20, 10));
    }
}
