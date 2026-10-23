//! Resize — downscale only. Spec: docs/tools/resize.md.
//!
//! Phase 1 scope: still images, animated GIF and animated WebP. Video goes
//! through FFmpeg in Phase 8.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};
use webp_animation::{AnimParams, Encoder, EncoderOptions};

use crate::imageio;

#[cfg(test)]
use image::metadata::Orientation;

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
    ctx.check()?;
    if imageio::is_gif(input) && imageio::is_gif(output) {
        return run_gif(input, output, p, ctx);
    }
    if media::extension(input) == "webp" && media::extension(output) == "webp" {
        let decoder = WebPDecoder::new(BufReader::new(File::open(input)?)).map_err(imageio::img_err)?;
        if decoder.has_animation() {
            return run_webp(decoder, output, p, ctx);
        }
    }

    let img = imageio::load_oriented(input)?;
    validate(img.width(), img.height(), p)?;
    ctx.check()?;
    ctx.progress(0.3);

    let resized = img.resize_exact(p.width, p.height, p.filter.to_image());
    ctx.check()?;
    ctx.progress(0.8);

    ctx.check()?;
    imageio::save_like(&resized, output)?;
    ctx.progress(1.0);
    Ok(ResizeOutcome { width: p.width, height: p.height, bytes: std::fs::metadata(output)?.len() })
}

fn run_gif(input: &Path, output: &Path, p: &ResizeParams, ctx: &JobContext) -> MoryResult<ResizeOutcome> {
    ctx.check()?;
    let mut output_created = false;
    let result = (|| {
        let decoder = GifDecoder::new(BufReader::new(File::open(input)?)).map_err(imageio::img_err)?;
        let (ow, oh) = decoder.dimensions();
        validate(ow, oh, p)?;
        let mut encoder = GifEncoder::new(File::create(output)?);
        output_created = true;
        encoder.set_repeat(Repeat::Infinite).map_err(imageio::img_err)?;
        let mut count = 0i32;
        for result in decoder.into_frames() {
            ctx.check()?;
            let frame = result.map_err(imageio::img_err)?;
            ctx.check()?;
            let delay = frame.delay();
            let buf = image::imageops::resize(frame.buffer(), p.width, p.height, p.filter.to_image());
            ctx.check()?;
            encoder.encode_frame(Frame::from_parts(buf, 0, 0, delay)).map_err(imageio::img_err)?;
            count += 1;
            ctx.progress(0.1 + 0.8 * (1.0 - 0.5f32.powi(count)));
            ctx.check()?;
        }
        if count == 0 {
            return Err(MoryError::Image("GIF has no frames".into()));
        }
        drop(encoder);
        ctx.check()?;
        ctx.progress(1.0);
        Ok(ResizeOutcome { width: p.width, height: p.height, bytes: fs::metadata(output)?.len() })
    })();
    if output_created && result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

fn run_webp(
    mut decoder: WebPDecoder<BufReader<File>>,
    output: &Path,
    p: &ResizeParams,
    ctx: &JobContext,
) -> MoryResult<ResizeOutcome> {
    let orientation = decoder.orientation().map_err(imageio::img_err)?;
    let (ow, oh) = imageio::oriented_size(decoder.dimensions(), orientation);
    validate(ow, oh, p)?;
    let loop_count = match decoder.loop_count() {
        image::metadata::LoopCount::Infinite => 0,
        image::metadata::LoopCount::Finite(count) => {
            i32::try_from(count.get()).map_err(|_| MoryError::Image("WebP loop count is too large".into()))?
        }
    };
    let options = EncoderOptions { anim_params: AnimParams { loop_count }, ..Default::default() };
    let mut encoder = Encoder::new_with_options((p.width, p.height), options)
        .map_err(|e| MoryError::Image(format!("WebP encoder: {e}")))?;
    let mut timestamp = 0i32;
    let mut count = 0usize;
    ctx.progress(0.1);
    for result in decoder.into_frames() {
        ctx.check()?;
        let frame = result.map_err(imageio::img_err)?;
        let delay = frame.delay();
        let mut oriented = DynamicImage::ImageRgba8(frame.into_buffer());
        oriented.apply_orientation(orientation);
        let resized = image::imageops::resize(&oriented.into_rgba8(), p.width, p.height, p.filter.to_image());
        ctx.check()?;
        encoder
            .add_frame(resized.as_raw(), timestamp)
            .map_err(|e| MoryError::Image(format!("WebP frame: {e}")))?;
        let (numerator, denominator) = delay.numer_denom_ms();
        // libwebp requires increasing timestamps; preserve sub-millisecond and
        // zero-delay frames as the shortest representable interval, 1 ms.
        let duration = (numerator / denominator).max(1);
        timestamp = timestamp
            .checked_add(
                i32::try_from(duration).map_err(|_| MoryError::Image("WebP duration is too long".into()))?,
            )
            .ok_or_else(|| MoryError::Image("WebP duration is too long".into()))?;
        count += 1;
        ctx.progress(0.1 + 0.8 * (1.0 - 0.5f32.powi(count as i32)));
    }
    if count == 0 {
        return Err(MoryError::Image("WebP has no frames".into()));
    }
    ctx.check()?;
    let encoded = encoder.finalize(timestamp).map_err(|e| MoryError::Image(format!("WebP finalize: {e}")))?;
    ctx.progress(0.95);
    ctx.check()?;
    std::fs::write(output, &*encoded)?;
    ctx.progress(1.0);
    Ok(ResizeOutcome { width: p.width, height: p.height, bytes: std::fs::metadata(output)?.len() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use mory_core::CancelToken;

    fn first_anmf_offset(bytes: &[u8]) -> usize {
        let mut offset = 12;
        while offset + 8 <= bytes.len() {
            let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
            if &bytes[offset..offset + 4] == b"ANMF" {
                return offset;
            }
            offset += 8 + size + (size & 1);
        }
        panic!("animated WebP has no ANMF chunk");
    }

    fn add_webp_orientation(bytes: &mut Vec<u8>, orientation: u8) {
        assert_eq!(&bytes[12..16], b"VP8X");
        bytes[20] |= 0x08; // EXIF flag in VP8X
        let mut exif = vec![b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0];
        exif.extend_from_slice(&0x0112u16.to_le_bytes());
        exif.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        exif.extend_from_slice(&1u32.to_le_bytes());
        exif.extend_from_slice(&(orientation as u16).to_le_bytes());
        exif.extend_from_slice(&0u16.to_le_bytes());
        exif.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(b"EXIF");
        bytes.extend_from_slice(&(exif.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&exif);
        if exif.len() % 2 != 0 {
            bytes.push(0);
        }
        let riff_size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    }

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

    #[test]
    fn resizes_animated_webp_with_frame_delays() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("in.webp");
        let mut encoder = Encoder::new_with_options(
            (40, 20),
            EncoderOptions { anim_params: AnimParams { loop_count: 2 }, ..Default::default() },
        )
        .unwrap();
        for (i, timestamp) in [0, 120, 310].into_iter().enumerate() {
            let pixels = RgbaImage::from_pixel(40, 20, Rgba([i as u8 * 100, 30, 60, 255]));
            encoder.add_frame(pixels.as_raw(), timestamp).unwrap();
        }
        let source = encoder.finalize(500).unwrap();
        std::fs::write(&src, &*source).unwrap();

        let out = dir.path().join("out.webp");
        let p = ResizeParams { width: 20, height: 10, filter: ResizeFilter::Nearest };
        run(&src, &out, &p, &JobContext::detached()).unwrap();
        let decoder = WebPDecoder::new(BufReader::new(File::open(&out).unwrap())).unwrap();
        assert!(decoder.has_animation());
        assert!(matches!(decoder.loop_count(), image::metadata::LoopCount::Finite(n) if n.get() == 2));
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 3);
        assert!(frames.iter().all(|frame| frame.buffer().dimensions() == (20, 10)));
        let delays: Vec<_> = frames.iter().map(|frame| frame.delay().numer_denom_ms()).collect();
        assert_eq!(delays, vec![(120, 1), (190, 1), (190, 1)]);
    }

    #[test]
    fn zero_duration_webp_frame_gets_one_millisecond() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("zero.webp");
        let mut encoder = Encoder::new((8, 4)).unwrap();
        for (i, timestamp) in [0, 100].into_iter().enumerate() {
            let pixels = RgbaImage::from_pixel(8, 4, Rgba([i as u8 * 100, 20, 40, 255]));
            encoder.add_frame(pixels.as_raw(), timestamp).unwrap();
        }
        let mut bytes = encoder.finalize(200).unwrap().to_vec();
        let offset = first_anmf_offset(&bytes);
        bytes[offset + 20..offset + 23].fill(0);
        fs::write(&src, bytes).unwrap();
        let source_decoder = WebPDecoder::new(BufReader::new(File::open(&src).unwrap())).unwrap();
        let source_frames = source_decoder.into_frames().collect_frames().unwrap();
        assert_eq!(source_frames[0].delay().numer_denom_ms(), (0, 1));

        let out = dir.path().join("resized.webp");
        let p = ResizeParams { width: 4, height: 2, filter: ResizeFilter::Nearest };
        run(&src, &out, &p, &JobContext::detached()).unwrap();
        let decoder = WebPDecoder::new(BufReader::new(File::open(&out).unwrap())).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].delay().numer_denom_ms(), (1, 1));
    }

    #[test]
    fn animated_webp_applies_exif_orientation_to_each_frame() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("rotated.webp");
        let mut encoder = Encoder::new((4, 2)).unwrap();
        for (i, timestamp) in [0, 100].into_iter().enumerate() {
            let mut pixels = RgbaImage::from_pixel(4, 2, Rgba([i as u8 * 50, 0, 0, 255]));
            pixels.put_pixel(0, 1, Rgba([0, 255, 0, 255]));
            pixels.put_pixel(3, 0, Rgba([0, 0, 255, 255]));
            encoder.add_frame(pixels.as_raw(), timestamp).unwrap();
        }
        let mut bytes = encoder.finalize(200).unwrap().to_vec();
        add_webp_orientation(&mut bytes, 6);
        fs::write(&src, bytes).unwrap();
        let mut source_decoder = WebPDecoder::new(BufReader::new(File::open(&src).unwrap())).unwrap();
        assert_eq!(source_decoder.orientation().unwrap(), Orientation::Rotate90);
        assert_eq!(imageio::dimensions(&src).unwrap(), (2, 4));

        let out = dir.path().join("upright.webp");
        let p = ResizeParams { width: 2, height: 4, filter: ResizeFilter::Nearest };
        run(&src, &out, &p, &JobContext::detached()).unwrap();
        let decoder = WebPDecoder::new(BufReader::new(File::open(&out).unwrap())).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        assert!(frames.iter().all(|frame| frame.buffer().dimensions() == (2, 4)));
        assert_eq!(frames[0].buffer().get_pixel(0, 0), &Rgba([0, 255, 0, 255]));
        assert_eq!(frames[0].buffer().get_pixel(1, 3), &Rgba([0, 0, 255, 255]));
    }

    #[test]
    fn gif_cancel_during_stream_removes_partial_output() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("in.gif");
        let frames: Vec<Frame> =
            (0..3).map(|i| Frame::new(RgbaImage::from_pixel(40, 20, Rgba([i * 80, 0, 0, 255])))).collect();
        imageio::save_gif_frames(frames, &src).unwrap();
        let token = CancelToken::new();
        let cancel_on_progress = token.clone();
        let ctx = JobContext::new(token, move |_| cancel_on_progress.cancel());
        let out = dir.path().join("out.gif");
        let p = ResizeParams { width: 20, height: 10, filter: ResizeFilter::Nearest };
        assert!(matches!(run(&src, &out, &p, &ctx), Err(MoryError::Cancelled)));
        assert!(!out.exists());
    }

    #[test]
    fn gif_cancel_after_last_frame_removes_partial_output() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("single.gif");
        imageio::save_gif_frames(
            vec![Frame::new(RgbaImage::from_pixel(40, 20, Rgba([10, 20, 30, 255])))],
            &src,
        )
        .unwrap();
        let token = CancelToken::new();
        let cancel_on_progress = token.clone();
        let ctx = JobContext::new(token, move |_| cancel_on_progress.cancel());
        let out = dir.path().join("partial.gif");
        let p = ResizeParams { width: 20, height: 10, filter: ResizeFilter::Nearest };
        assert!(matches!(run(&src, &out, &p, &ctx), Err(MoryError::Cancelled)));
        assert!(!out.exists());
    }
}
