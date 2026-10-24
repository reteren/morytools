//! GIF: our own optimiser instead of the gifsicle pack. Each frame is
//! re-quantised with imagequant (better palettes than the decoder's), and for
//! opaque animations only the rectangle that changed since the previous frame
//! is stored, with unchanged pixels transparent — the trick that makes
//! optimised GIFs small. Identical frames are merged into one longer frame.

use std::borrow::Cow;
use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, RgbaImage};
use imagequant::RGBA;
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

use super::{curve, Encoded};
use crate::imageio;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GifOptions {
    /// 2–256 colours per frame.
    pub colors: u32,
    /// 0–1.
    pub dithering: f32,
    /// imagequant target quality 0–100; lower = lossier, smaller.
    pub quality: u8,
}

impl GifOptions {
    pub fn from_strength(s: u8) -> Self {
        Self {
            colors: curve(s, &[(0, 256.0), (70, 256.0), (100, 64.0)]).round() as u32,
            dithering: 1.0,
            quality: curve(s, &[(0, 100.0), (40, 80.0), (100, 40.0)]).round() as u8,
        }
    }
}

struct SourceFrame {
    pixels: RgbaImage,
    delay_ms: u32,
}

struct OutFrame {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    palette: Vec<u8>,
    transparent: Option<u8>,
    indices: Vec<u8>,
    dispose: gif::DisposalMethod,
    delay_ms: u32,
}

fn liq_err(e: imagequant::Error) -> MoryError {
    MoryError::Image(format!("quantize: {e}"))
}

/// Bounding box of pixels that differ between two frames, or `None`.
fn changed_box(prev: &RgbaImage, next: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in next.enumerate_pixels() {
        if prev.get_pixel(x, y) != p {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    (x0 != u32::MAX).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

fn quantize(region: &[RGBA], width: u32, height: u32, opts: &GifOptions) -> MoryResult<(Vec<RGBA>, Vec<u8>)> {
    let mut liq = imagequant::new();
    liq.set_quality(0, opts.quality.min(100)).map_err(liq_err)?;
    liq.set_max_colors(opts.colors.clamp(2, 256)).map_err(liq_err)?;
    liq.set_speed(4).map_err(liq_err)?;
    let mut img = liq.new_image_borrowed(region, width as usize, height as usize, 0.0).map_err(liq_err)?;
    let mut result = liq.quantize(&mut img).map_err(liq_err)?;
    result.set_dithering_level(opts.dithering.clamp(0.0, 1.0)).map_err(liq_err)?;
    result.remapped(&mut img).map_err(liq_err)
}

fn encode_frame(
    frame: &SourceFrame,
    prev: Option<&RgbaImage>,
    diff: bool,
    opts: &GifOptions,
) -> MoryResult<Option<OutFrame>> {
    let (width, height) = frame.pixels.dimensions();
    let area = match (diff, prev) {
        (true, Some(prev)) => match changed_box(prev, &frame.pixels) {
            Some(area) => area,
            None => return Ok(None),
        },
        _ => (0, 0, width, height),
    };
    let (left, top, w, h) = area;
    // Unchanged pixels go in as fully transparent, so imagequant reserves a
    // transparent entry for them instead of spending colours.
    let mut region = Vec::with_capacity((w * h) as usize);
    for y in top..top + h {
        for x in left..left + w {
            let p = frame.pixels.get_pixel(x, y);
            let unchanged = diff && prev.is_some_and(|prev| prev.get_pixel(x, y) == p);
            region.push(if unchanged || p[3] < 128 {
                RGBA::new(0, 0, 0, 0)
            } else {
                RGBA::new(p[0], p[1], p[2], 255)
            });
        }
    }
    let (palette, indices) = quantize(&region, w, h, opts)?;
    let transparent = palette.iter().position(|c| c.a < 128).map(|i| i as u8);
    Ok(Some(OutFrame {
        left,
        top,
        width: w,
        height: h,
        palette: palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect(),
        transparent,
        indices,
        dispose: if diff { gif::DisposalMethod::Keep } else { gif::DisposalMethod::Background },
        delay_ms: frame.delay_ms,
    }))
}

pub(crate) fn compress(data: &[u8], opts: &GifOptions, ctx: &JobContext) -> MoryResult<Encoded> {
    let decoder = GifDecoder::new(Cursor::new(data)).map_err(imageio::img_err)?;
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        ctx.check()?;
        let frame = frame.map_err(imageio::img_err)?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        frames.push(SourceFrame { delay_ms: numerator / denominator.max(1), pixels: frame.into_buffer() });
    }
    let Some(first) = frames.first() else {
        return Err(MoryError::Image("GIF has no frames".into()));
    };
    let (width, height) = first.pixels.dimensions();
    let (w16, h16) = (
        u16::try_from(width).map_err(|_| MoryError::Image("GIF is too wide".into()))?,
        u16::try_from(height).map_err(|_| MoryError::Image("GIF is too tall".into()))?,
    );
    // With transparency, "unchanged = transparent" is ambiguous; such
    // animations keep full frames cleared to the background.
    let diff = !frames.iter().any(|f| f.pixels.pixels().any(|p| p[3] < 255));
    ctx.progress(0.15);

    let mut out: Vec<OutFrame> = Vec::new();
    for (i, frame) in frames.iter().enumerate() {
        ctx.check()?;
        let prev = i.checked_sub(1).map(|j| &frames[j].pixels);
        match encode_frame(frame, prev, diff && i > 0, opts)? {
            Some(encoded) => out.push(encoded),
            // Identical to the previous frame: show that one longer.
            None => out.last_mut().expect("first frame is always encoded").delay_ms += frame.delay_ms,
        }
        ctx.progress(0.15 + 0.75 * (i + 1) as f32 / frames.len() as f32);
    }

    let mut bytes = Vec::new();
    {
        let gif_err = |e: gif::EncodingError| MoryError::Image(format!("GIF: {e}"));
        let mut encoder = gif::Encoder::new(&mut bytes, w16, h16, &[]).map_err(gif_err)?;
        encoder.set_repeat(gif::Repeat::Infinite).map_err(gif_err)?;
        for f in &out {
            ctx.check()?;
            let frame = gif::Frame {
                left: f.left as u16,
                top: f.top as u16,
                width: f.width as u16,
                height: f.height as u16,
                // Centiseconds; browsers stretch anything under 2 to 10.
                delay: ((f.delay_ms + 5) / 10).clamp(2, u32::from(u16::MAX)) as u16,
                dispose: f.dispose,
                transparent: f.transparent,
                palette: Some(f.palette.clone()),
                buffer: Cow::Borrowed(&f.indices),
                ..Default::default()
            };
            encoder.write_frame(&frame).map_err(gif_err)?;
        }
    }
    Ok(Encoded { bytes, width, height })
}

#[cfg(test)]
mod tests {
    use super::super::{run, CompressParams};
    use super::*;
    use image::{Delay, Frame, Rgba};

    fn animation(path: &std::path::Path, frames: usize, transparent: bool) {
        let frames = (0..frames).map(|i| {
            let img = RgbaImage::from_fn(96, 64, |x, y| {
                if transparent && x < 8 {
                    Rgba([0, 0, 0, 0])
                } else if (x as usize).abs_diff(10 + i * 6) < 6 && y > 20 && y < 40 {
                    Rgba([250, 40, 40, 255])
                } else {
                    Rgba([(x * 2) as u8, (y * 3) as u8, 90, 255])
                }
            });
            Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(100, 1))
        });
        imageio::save_gif_frames(frames.collect(), path).unwrap();
    }

    #[test]
    fn opaque_animation_shrinks_and_keeps_timing() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.gif");
        let output = dir.path().join("out.gif");
        animation(&input, 6, false);
        let out = run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert!(out.bytes < out.original_bytes, "{} >= {}", out.bytes, out.original_bytes);
        let info = crate::crop_stretch::probe_animation(&output).unwrap().unwrap();
        assert_eq!((info.width, info.height, info.frame_count, info.duration_ms), (96, 64, 6, 600));
        // The moving square must still be where it was in the last frame.
        let last = imageio::load_gif_frames(&output).unwrap().pop().unwrap().into_buffer();
        let p = last.get_pixel(40, 30);
        assert!(p[0] > 200 && p[1] < 90, "{p:?}");
    }

    #[test]
    fn identical_frames_merge() {
        let still = RgbaImage::from_pixel(8, 8, Rgba([10, 20, 30, 255]));
        let a = SourceFrame { pixels: still.clone(), delay_ms: 100 };
        assert!(encode_frame(&a, Some(&still), true, &GifOptions::from_strength(40)).unwrap().is_none());
    }

    #[test]
    fn transparent_animation_keeps_transparency() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.gif");
        let output = dir.path().join("out.gif");
        animation(&input, 3, true);
        // Fewer colours so the re-encode is reliably smaller than the input.
        let mut p = CompressParams::with_strength(90);
        p.gif = Some(GifOptions { colors: 32, ..GifOptions::from_strength(90) });
        run(&input, &output, &p, &JobContext::detached()).unwrap();
        let frames = imageio::load_gif_frames(&output).unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[2].buffer().get_pixel(2, 2)[3], 0);
    }
}
