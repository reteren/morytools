//! Spatial crop, stretch (resample to any output size) and temporal
//! trim/speed for raster images and animations.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::metadata::{LoopCount, Orientation};
use image::{AnimationDecoder, Delay, DynamicImage, Frame, ImageDecoder, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};
use webp_animation::{AnimParams, Encoder, EncoderOptions};

use crate::imageio;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Final size of the cropped area. Any size: stretch may enlarge, shrink and
/// change the proportion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputSize {
    pub width: u32,
    pub height: u32,
}

/// Largest output side; keeps a stray scale from allocating gigabytes.
pub const MAX_OUTPUT_SIDE: u32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ResampleFilter {
    /// Sharp, best for photos. Default.
    #[default]
    Lanczos,
    /// Between Lanczos and bilinear.
    Bicubic,
    /// Smooth and fast.
    Bilinear,
    /// No interpolation. The only right choice for pixel art.
    Nearest,
}

impl ResampleFilter {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "lanczos" => Some(Self::Lanczos),
            "bicubic" => Some(Self::Bicubic),
            "bilinear" => Some(Self::Bilinear),
            "nearest" => Some(Self::Nearest),
            _ => None,
        }
    }

    fn to_image(self) -> FilterType {
        match self {
            ResampleFilter::Lanczos => FilterType::Lanczos3,
            ResampleFilter::Bicubic => FilterType::CatmullRom,
            ResampleFilter::Bilinear => FilterType::Triangle,
            ResampleFilter::Nearest => FilterType::Nearest,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CropStretchParams {
    pub crop: Option<CropRect>,
    /// `None` keeps the crop size.
    #[serde(default)]
    pub output: Option<OutputSize>,
    #[serde(default)]
    pub filter: ResampleFilter,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub speed: f64,
}

/// 1/2 and 1/4: `divisor` times smaller, at least 1 px per side.
pub fn fraction(width: u32, height: u32, divisor: u32) -> OutputSize {
    let d = divisor.max(1);
    OutputSize { width: (width / d).max(1), height: (height / d).max(1) }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CropStretchOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimationInfo {
    pub frame_count: usize,
    pub duration_ms: u64,
    pub delays_ms: Vec<u32>,
    pub width: u32,
    pub height: u32,
}

fn validate_params(p: &CropStretchParams) -> MoryResult<()> {
    if !p.speed.is_finite() || !(0.25..=4.0).contains(&p.speed) {
        return Err(MoryError::InvalidParams("speed must be between 0.25 and 4".into()));
    }
    if p.end_ms.is_some_and(|end| end <= p.start_ms.unwrap_or(0)) {
        return Err(MoryError::InvalidParams("endMs must be greater than startMs".into()));
    }
    if let Some(size) = p.output {
        if size.width == 0 || size.height == 0 {
            return Err(MoryError::InvalidParams("output size must be at least 1x1".into()));
        }
        if size.width > MAX_OUTPUT_SIDE || size.height > MAX_OUTPUT_SIDE {
            return Err(MoryError::InvalidParams(format!(
                "output size must be at most {MAX_OUTPUT_SIDE} px per side"
            )));
        }
    }
    Ok(())
}

/// What happens to every frame: crop to `rect`, then resample to `size`.
#[derive(Clone, Copy)]
struct Geometry {
    rect: CropRect,
    size: OutputSize,
    filter: FilterType,
}

impl Geometry {
    fn new(p: &CropStretchParams, width: u32, height: u32) -> MoryResult<Self> {
        let rect = validate_rect(p.crop, width, height)?;
        let size = p.output.unwrap_or(OutputSize { width: rect.width, height: rect.height });
        Ok(Self { rect, size, filter: p.filter.to_image() })
    }

    fn stretches(&self) -> bool {
        self.size.width != self.rect.width || self.size.height != self.rect.height
    }

    fn apply(&self, image: &DynamicImage) -> DynamicImage {
        let cropped = image.crop_imm(self.rect.x, self.rect.y, self.rect.width, self.rect.height);
        if self.stretches() {
            cropped.resize_exact(self.size.width, self.size.height, self.filter)
        } else {
            cropped
        }
    }
}

fn validate_rect(crop: Option<CropRect>, width: u32, height: u32) -> MoryResult<CropRect> {
    let rect = crop.unwrap_or(CropRect { x: 0, y: 0, width, height });
    if rect.width == 0 || rect.height == 0 {
        return Err(MoryError::CropEmpty);
    }
    if rect.x.checked_add(rect.width).is_none_or(|right| right > width)
        || rect.y.checked_add(rect.height).is_none_or(|bottom| bottom > height)
    {
        return Err(MoryError::CropOutOfBounds);
    }
    Ok(rect)
}

fn delay_ms(delay: Delay) -> u32 {
    let (numerator, denominator) = delay.numer_denom_ms();
    // A zero WebP duration is legal, but each output frame must occupy at
    // least one millisecond on the encoder's strictly increasing timeline.
    (numerator / denominator).max(1)
}

fn oriented(pixels: RgbaImage, orientation: Option<Orientation>) -> DynamicImage {
    let mut image = DynamicImage::ImageRgba8(pixels);
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    image
}

struct TimedFrame {
    pixels: RgbaImage,
    duration_ms: u64,
}

fn process_frames<I>(
    frames: I,
    geometry: Geometry,
    orientation: Option<Orientation>,
    p: &CropStretchParams,
    ctx: &JobContext,
) -> MoryResult<Vec<TimedFrame>>
where
    I: IntoIterator<Item = image::ImageResult<Frame>>,
{
    let mut result = Vec::new();
    let mut source_clock = 0u64;
    let mut retained_clock = 0u64;
    let mut scaled_clock = 0u64;
    let start = p.start_ms.unwrap_or(0);
    let end = p.end_ms.unwrap_or(u64::MAX);
    for decoded in frames {
        ctx.check()?;
        let frame = decoded.map_err(imageio::img_err)?;
        let next_clock = source_clock
            .checked_add(u64::from(delay_ms(frame.delay())))
            .ok_or_else(|| MoryError::Image("animation duration is too long".into()))?;
        let overlap_start = source_clock.max(start);
        let overlap_end = next_clock.min(end);
        if overlap_start < overlap_end {
            let overlap = overlap_end - overlap_start;
            retained_clock = retained_clock
                .checked_add(overlap)
                .ok_or_else(|| MoryError::Image("animation duration is too long".into()))?;
            // Round cumulative time, rather than each frame, to avoid drift.
            let next_scaled = (retained_clock as f64 / p.speed).round() as u64;
            let pixels = geometry.apply(&oriented(frame.into_buffer(), orientation)).into_rgba8();
            result.push(TimedFrame { pixels, duration_ms: next_scaled - scaled_clock });
            scaled_clock = next_scaled;
        }
        source_clock = next_clock;
        ctx.progress(0.05 + 0.45 * (1.0 - 0.5f32.powi(result.len() as i32)));
        ctx.check()?;
        if source_clock >= end {
            break;
        }
    }
    if result.is_empty() {
        return Err(MoryError::InvalidParams("time range contains no frames".into()));
    }
    Ok(result)
}

/// Crops and/or stretches an image or animation, keeping its input format.
pub fn run(
    input: &Path,
    output: &Path,
    p: &CropStretchParams,
    ctx: &JobContext,
) -> MoryResult<CropStretchOutcome> {
    ctx.check()?;
    validate_params(p)?;
    if input == output || media::extension(input) != media::extension(output) {
        return Err(MoryError::InvalidParams(
            "output must be a different path with the same extension".into(),
        ));
    }
    let result = if imageio::is_gif(input) {
        run_gif(input, output, p, ctx)
    } else if media::extension(input) == "webp" {
        let decoder = WebPDecoder::new(BufReader::new(File::open(input)?)).map_err(imageio::img_err)?;
        if decoder.has_animation() {
            run_webp(decoder, output, p, ctx)
        } else {
            run_still(input, output, p, ctx)
        }
    } else {
        run_still(input, output, p, ctx)
    };
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

fn run_still(
    input: &Path,
    output: &Path,
    p: &CropStretchParams,
    ctx: &JobContext,
) -> MoryResult<CropStretchOutcome> {
    if p.start_ms.is_some() || p.end_ms.is_some() || p.speed != 1.0 {
        return Err(MoryError::InvalidParams("time and speed require an animation".into()));
    }
    let image = imageio::load_oriented(input)?;
    let geometry = Geometry::new(p, image.width(), image.height())?;
    ctx.progress(0.35);
    ctx.check()?;
    let result = geometry.apply(&image);
    ctx.progress(0.7);
    ctx.check()?;
    imageio::save_like(&result, output)?;
    ctx.check()?;
    ctx.progress(1.0);
    outcome(geometry, output)
}

fn outcome(geometry: Geometry, output: &Path) -> MoryResult<CropStretchOutcome> {
    Ok(CropStretchOutcome {
        width: geometry.size.width,
        height: geometry.size.height,
        bytes: fs::metadata(output)?.len(),
    })
}

fn compact_gif_frames(frames: Vec<TimedFrame>) -> Vec<TimedFrame> {
    let mut result: Vec<TimedFrame> = Vec::new();
    let mut pending: Option<TimedFrame> = None;
    for frame in frames {
        if let Some(current) = pending.as_mut() {
            current.duration_ms += frame.duration_ms;
            if current.duration_ms >= 20 {
                result.push(pending.take().expect("pending frame"));
            }
        } else if frame.duration_ms >= 20 {
            result.push(frame);
        } else {
            pending = Some(frame);
        }
    }
    if let Some(mut tail) = pending {
        if let Some(last) = result.last_mut() {
            last.duration_ms += tail.duration_ms;
        } else {
            // One GIF frame shorter than 20 ms cannot preserve its duration
            // in browsers, which clamp it to 100 ms; use the shortest safe delay.
            tail.duration_ms = 20;
            result.push(tail);
        }
    }
    result
}

fn run_gif(
    input: &Path,
    output: &Path,
    p: &CropStretchParams,
    ctx: &JobContext,
) -> MoryResult<CropStretchOutcome> {
    let decoder = GifDecoder::new(BufReader::new(File::open(input)?)).map_err(imageio::img_err)?;
    let (width, height) = decoder.dimensions();
    let geometry = Geometry::new(p, width, height)?;
    let frames = process_frames(decoder.into_frames(), geometry, None, p, ctx)?;
    let frames = compact_gif_frames(frames);
    ctx.check()?;
    let mut encoder = GifEncoder::new(File::create(output)?);
    encoder.set_repeat(Repeat::Infinite).map_err(imageio::img_err)?;
    let count = frames.len();
    for (index, frame) in frames.into_iter().enumerate() {
        ctx.check()?;
        let duration = u32::try_from(frame.duration_ms)
            .map_err(|_| MoryError::Image("GIF frame duration is too long".into()))?;
        encoder
            .encode_frame(Frame::from_parts(frame.pixels, 0, 0, Delay::from_numer_denom_ms(duration, 1)))
            .map_err(imageio::img_err)?;
        ctx.progress(0.5 + 0.45 * (index + 1) as f32 / count as f32);
    }
    drop(encoder);
    ctx.check()?;
    ctx.progress(1.0);
    outcome(geometry, output)
}

fn run_webp(
    mut decoder: WebPDecoder<BufReader<File>>,
    output: &Path,
    p: &CropStretchParams,
    ctx: &JobContext,
) -> MoryResult<CropStretchOutcome> {
    let orientation = decoder.orientation().map_err(imageio::img_err)?;
    let (width, height) = imageio::oriented_size(decoder.dimensions(), orientation);
    let geometry = Geometry::new(p, width, height)?;
    let loop_count = match decoder.loop_count() {
        LoopCount::Infinite => 0,
        LoopCount::Finite(count) => {
            i32::try_from(count.get()).map_err(|_| MoryError::Image("WebP loop count is too large".into()))?
        }
    };
    let frames = process_frames(decoder.into_frames(), geometry, Some(orientation), p, ctx)?;
    let options = EncoderOptions { anim_params: AnimParams { loop_count }, ..Default::default() };
    let mut encoder = Encoder::new_with_options((geometry.size.width, geometry.size.height), options)
        .map_err(|e| MoryError::Image(format!("WebP encoder: {e}")))?;
    let mut timestamp = 0i32;
    let count = frames.len();
    for (index, frame) in frames.into_iter().enumerate() {
        ctx.check()?;
        encoder
            .add_frame(frame.pixels.as_raw(), timestamp)
            .map_err(|e| MoryError::Image(format!("WebP frame: {e}")))?;
        let duration = i32::try_from(frame.duration_ms.max(1))
            .map_err(|_| MoryError::Image("WebP duration is too long".into()))?;
        timestamp = timestamp
            .checked_add(duration)
            .ok_or_else(|| MoryError::Image("WebP duration is too long".into()))?;
        ctx.progress(0.5 + 0.4 * (index + 1) as f32 / count as f32);
    }
    ctx.check()?;
    let encoded = encoder.finalize(timestamp).map_err(|e| MoryError::Image(format!("WebP finalize: {e}")))?;
    ctx.progress(0.95);
    ctx.check()?;
    fs::write(output, &*encoded)?;
    ctx.check()?;
    ctx.progress(1.0);
    outcome(geometry, output)
}

fn animation_info<I>(frames: I, width: u32, height: u32) -> MoryResult<AnimationInfo>
where
    I: IntoIterator<Item = image::ImageResult<Frame>>,
{
    let mut info = AnimationInfo { frame_count: 0, duration_ms: 0, delays_ms: Vec::new(), width, height };
    for decoded in frames {
        let frame = decoded.map_err(imageio::img_err)?;
        let duration = delay_ms(frame.delay());
        info.frame_count += 1;
        info.duration_ms = info.duration_ms.saturating_add(u64::from(duration));
        info.delays_ms.push(duration);
    }
    Ok(info)
}

/// Returns animation timing; still images return `None`.
pub fn probe_animation(path: &Path) -> MoryResult<Option<AnimationInfo>> {
    if imageio::is_gif(path) {
        let decoder = GifDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
        let (width, height) = decoder.dimensions();
        return animation_info(decoder.into_frames(), width, height).map(Some);
    }
    if media::extension(path) == "webp" {
        let mut decoder = WebPDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
        if decoder.has_animation() {
            let orientation = decoder.orientation().map_err(imageio::img_err)?;
            let (width, height) = imageio::oriented_size(decoder.dimensions(), orientation);
            return animation_info(decoder.into_frames(), width, height).map(Some);
        }
    }
    Ok(None)
}

struct AlphaBounds {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    saw_transparency: bool,
    saw_content: bool,
}

impl AlphaBounds {
    fn new() -> Self {
        Self {
            left: u32::MAX,
            top: u32::MAX,
            right: 0,
            bottom: 0,
            saw_transparency: false,
            saw_content: false,
        }
    }

    fn add(&mut self, image: &RgbaImage) {
        for (x, y, pixel) in image.enumerate_pixels() {
            if pixel[3] < 255 {
                self.saw_transparency = true;
            }
            if pixel[3] > 0 {
                self.saw_content = true;
                self.left = self.left.min(x);
                self.top = self.top.min(y);
                self.right = self.right.max(x);
                self.bottom = self.bottom.max(y);
            }
        }
    }

    fn rect(self) -> Option<CropRect> {
        (self.saw_transparency && self.saw_content).then(|| CropRect {
            x: self.left,
            y: self.top,
            width: self.right - self.left + 1,
            height: self.bottom - self.top + 1,
        })
    }
}

/// Union of nontransparent pixels across every frame. Returns `None` for a
/// fully transparent image or one without transparency.
pub fn trim_transparent_bounds(path: &Path) -> MoryResult<Option<CropRect>> {
    let mut bounds = AlphaBounds::new();
    if imageio::is_gif(path) {
        let decoder = GifDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
        for frame in decoder.into_frames() {
            bounds.add(frame.map_err(imageio::img_err)?.buffer());
        }
    } else if media::extension(path) == "webp" {
        let mut decoder = WebPDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
        if decoder.has_animation() {
            let orientation = decoder.orientation().map_err(imageio::img_err)?;
            for frame in decoder.into_frames() {
                let image = frame.map_err(imageio::img_err)?;
                bounds.add(&oriented(image.into_buffer(), Some(orientation)).into_rgba8());
            }
        } else {
            bounds.add(&imageio::load_oriented(path)?.to_rgba8());
        }
    } else {
        bounds.add(&imageio::load_oriented(path)?.to_rgba8());
    }
    Ok(bounds.rect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use mory_core::CancelToken;

    fn params(crop: Option<CropRect>) -> CropStretchParams {
        CropStretchParams {
            crop,
            output: None,
            filter: ResampleFilter::default(),
            start_ms: None,
            end_ms: None,
            speed: 1.0,
        }
    }

    fn rect() -> CropRect {
        CropRect { x: 1, y: 1, width: 2, height: 2 }
    }

    fn gif_frames(path: &Path, delays: &[u32]) {
        let frames = delays.iter().enumerate().map(|(index, delay)| {
            Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba([index as u8 * 20, 20, 30, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(*delay, 1),
            )
        });
        imageio::save_gif_frames(frames.collect(), path).unwrap();
    }

    #[test]
    fn crops_alpha_png_and_rejects_invalid_rectangles() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let output = dir.path().join("out.png");
        let mut image = RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 0]));
        image.put_pixel(1, 1, Rgba([255, 0, 0, 128]));
        image.save(&input).unwrap();
        let result = run(&input, &output, &params(Some(rect())), &JobContext::detached()).unwrap();
        assert_eq!((result.width, result.height), (2, 2));
        assert_eq!(image::open(&output).unwrap().to_rgba8().get_pixel(0, 0), &Rgba([255, 0, 0, 128]));
        assert!(matches!(
            run(
                &input,
                &output,
                &params(Some(CropRect { x: 3, y: 3, width: 2, height: 2 })),
                &JobContext::detached()
            ),
            Err(MoryError::CropOutOfBounds)
        ));
        assert!(matches!(
            run(
                &input,
                &output,
                &params(Some(CropRect { x: 0, y: 0, width: 0, height: 2 })),
                &JobContext::detached()
            ),
            Err(MoryError::CropEmpty)
        ));
    }

    #[test]
    fn trims_transparent_border_and_unions_animation_frames() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("sprite.png");
        let mut image = RgbaImage::from_pixel(5, 5, Rgba([0, 0, 0, 0]));
        image.put_pixel(1, 2, Rgba([255, 0, 0, 255]));
        image.put_pixel(3, 3, Rgba([0, 255, 0, 255]));
        image.save(&input).unwrap();
        assert_eq!(
            trim_transparent_bounds(&input).unwrap(),
            Some(CropRect { x: 1, y: 2, width: 3, height: 2 })
        );
        let empty = dir.path().join("empty.png");
        RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 0])).save(&empty).unwrap();
        assert_eq!(trim_transparent_bounds(&empty).unwrap(), None);
        let opaque = dir.path().join("opaque.png");
        RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255])).save(&opaque).unwrap();
        assert_eq!(trim_transparent_bounds(&opaque).unwrap(), None);

        let gif = dir.path().join("sprite.gif");
        let mut first = RgbaImage::from_pixel(5, 5, Rgba([0, 0, 0, 0]));
        first.put_pixel(1, 1, Rgba([255, 0, 0, 255]));
        let mut second = RgbaImage::from_pixel(5, 5, Rgba([0, 0, 0, 0]));
        second.put_pixel(3, 3, Rgba([0, 255, 0, 255]));
        imageio::save_gif_frames(vec![Frame::new(first), Frame::new(second)], &gif).unwrap();
        assert_eq!(
            trim_transparent_bounds(&gif).unwrap(),
            Some(CropRect { x: 1, y: 1, width: 3, height: 3 })
        );
    }

    #[test]
    fn crops_all_gif_frames_and_trims_time() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.gif");
        let output = dir.path().join("out.gif");
        gif_frames(&input, &[100, 100, 100]);
        let mut p = params(Some(rect()));
        p.start_ms = Some(50);
        p.end_ms = Some(250);
        run(&input, &output, &p, &JobContext::detached()).unwrap();
        let info = probe_animation(&output).unwrap().unwrap();
        assert_eq!((info.width, info.height, info.frame_count), (2, 2, 3));
        assert_eq!(info.delays_ms, vec![50, 100, 50]);
        assert_eq!(info.duration_ms, 200);
    }

    #[test]
    fn gif_speed_halves_delays_and_coalesces_tiny_frames() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.gif");
        let output = dir.path().join("out.gif");
        gif_frames(&input, &[100, 100, 100]);
        let mut p = params(None);
        p.speed = 2.0;
        run(&input, &output, &p, &JobContext::detached()).unwrap();
        assert_eq!(probe_animation(&output).unwrap().unwrap().delays_ms, vec![50, 50, 50]);

        let quick = dir.path().join("quick.gif");
        gif_frames(&quick, &[30; 8]);
        p.speed = 4.0;
        run(&quick, &output, &p, &JobContext::detached()).unwrap();
        let info = probe_animation(&output).unwrap().unwrap();
        assert!(info.frame_count < 8);
        assert!(info.delays_ms.iter().all(|delay| *delay >= 20));
        assert!(info.duration_ms.abs_diff(60) <= 10, "{}", info.duration_ms);
    }

    #[test]
    fn crops_animated_webp_with_timing() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.webp");
        let output = dir.path().join("out.webp");
        let mut encoder = Encoder::new((4, 4)).unwrap();
        for (index, timestamp) in [0, 100, 200].into_iter().enumerate() {
            let image = RgbaImage::from_pixel(4, 4, Rgba([index as u8 * 60, 20, 30, 255]));
            encoder.add_frame(image.as_raw(), timestamp).unwrap();
        }
        fs::write(&input, &*encoder.finalize(300).unwrap()).unwrap();
        let mut p = params(Some(rect()));
        p.speed = 2.0;
        run(&input, &output, &p, &JobContext::detached()).unwrap();
        let info = probe_animation(&output).unwrap().unwrap();
        assert_eq!((info.width, info.height, info.frame_count), (2, 2, 3));
        assert_eq!(info.delays_ms, vec![50, 50, 50]);
    }

    #[test]
    fn stretches_png_after_crop_and_rejects_huge_output() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let output = dir.path().join("out.png");
        let mut image = RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 255]));
        image.put_pixel(1, 1, Rgba([255, 0, 0, 255]));
        image.save(&input).unwrap();
        let mut p = params(Some(rect()));
        p.output = Some(OutputSize { width: 6, height: 2 });
        p.filter = ResampleFilter::Nearest;
        let result = run(&input, &output, &p, &JobContext::detached()).unwrap();
        assert_eq!((result.width, result.height), (6, 2));
        let out = image::open(&output).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), (6, 2));
        assert_eq!(out.get_pixel(0, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(out.get_pixel(5, 1), &Rgba([0, 0, 0, 255]));

        p.output = Some(OutputSize { width: MAX_OUTPUT_SIDE + 1, height: 2 });
        assert!(matches!(
            run(&input, &output, &p, &JobContext::detached()),
            Err(MoryError::InvalidParams(_))
        ));
        assert_eq!(fraction(5, 3, 2), OutputSize { width: 2, height: 1 });
        assert_eq!(fraction(3, 1, 4), OutputSize { width: 1, height: 1 });
    }

    #[test]
    fn stretches_every_gif_frame() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.gif");
        let output = dir.path().join("out.gif");
        gif_frames(&input, &[100, 100]);
        let mut p = params(None);
        p.output = Some(OutputSize { width: 8, height: 2 });
        run(&input, &output, &p, &JobContext::detached()).unwrap();
        let info = probe_animation(&output).unwrap().unwrap();
        assert_eq!((info.width, info.height, info.frame_count), (8, 2, 2));
    }

    #[test]
    fn cancellation_removes_partial_gif() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.gif");
        let output = dir.path().join("out.gif");
        gif_frames(&input, &[100, 100, 100]);
        let token = CancelToken::new();
        let cancel = token.clone();
        let ctx = JobContext::new(token, move |progress| {
            if progress > 0.5 {
                cancel.cancel();
            }
        });
        assert!(matches!(run(&input, &output, &params(None), &ctx), Err(MoryError::Cancelled)));
        assert!(!output.exists());
    }
}
