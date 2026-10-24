//! PNG: palette quantisation (imagequant, the pngquant/TinyPNG principle)
//! with dithering, then lossless recompression (oxipng). When the quantised
//! image cannot reach the minimum quality, only the lossless step runs.

use std::borrow::Cow;

use imagequant::RGBA;
use mory_core::{JobContext, MoryError, MoryResult};
use oxipng::StripChunks;
use serde::{Deserialize, Serialize};

use super::{curve, load_source, Encoded};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PngOptions {
    /// imagequant quality floor: below it the lossy result is rejected.
    pub quality_min: u8,
    pub quality_max: u8,
    /// 2–256.
    pub max_colors: u32,
    /// 0–1, Floyd–Steinberg strength.
    pub dithering: f32,
    /// imagequant speed 1 (slow, best) – 10 (fast).
    pub speed: i32,
    /// Skip quantisation: only recompress losslessly.
    pub lossless_only: bool,
    /// oxipng preset 0–6.
    pub level: u8,
    /// Zopfli deflate: slow, 3–8% smaller.
    pub zopfli: bool,
}

impl PngOptions {
    pub fn from_strength(s: u8) -> Self {
        let quality_max = curve(s, &[(0, 98.0), (40, 80.0), (100, 50.0)]).round() as u8;
        let quality_min = curve(s, &[(0, 90.0), (40, 65.0), (100, 30.0)]).round() as u8;
        let max_colors = curve(s, &[(0, 256.0), (70, 256.0), (100, 64.0)]).round() as u32;
        Self {
            quality_min,
            quality_max,
            max_colors,
            dithering: 1.0,
            speed: 4,
            lossless_only: s == 0,
            level: 2,
            zopfli: false,
        }
    }
}

fn liq_err(e: imagequant::Error) -> MoryError {
    MoryError::Image(format!("quantize: {e}"))
}

fn oxipng_options(opts: &PngOptions) -> oxipng::Options {
    let mut o = oxipng::Options::from_preset(opts.level.min(6));
    // Keeps only chunks that change how the image looks (iCCP, gAMA, …).
    o.strip = StripChunks::Safe;
    if opts.zopfli {
        o.deflater = oxipng::Deflater::Zopfli(Default::default());
    }
    o
}

/// Quantised, then oxipng-recompressed bytes; `None` when imagequant cannot
/// meet `quality_min`.
pub(crate) fn quantize_png(
    rgba: &image::RgbaImage,
    icc: Option<&[u8]>,
    opts: &PngOptions,
    ctx: &JobContext,
) -> MoryResult<Option<Vec<u8>>> {
    let (width, height) = rgba.dimensions();
    let mut liq = imagequant::new();
    liq.set_speed(opts.speed.clamp(1, 10)).map_err(liq_err)?;
    let max = opts.quality_max.min(100);
    liq.set_quality(opts.quality_min.min(max), max).map_err(liq_err)?;
    liq.set_max_colors(opts.max_colors.clamp(2, 256)).map_err(liq_err)?;
    let pixels: Vec<RGBA> = rgba.pixels().map(|p| RGBA::new(p[0], p[1], p[2], p[3])).collect();
    let mut img = liq.new_image(pixels, width as usize, height as usize, 0.0).map_err(liq_err)?;
    ctx.check()?;
    let mut result = match liq.quantize(&mut img) {
        Ok(result) => result,
        Err(imagequant::Error::QualityTooLow) => return Ok(None),
        Err(e) => return Err(liq_err(e)),
    };
    result.set_dithering_level(opts.dithering.clamp(0.0, 1.0)).map_err(liq_err)?;
    let (palette, indices) = result.remapped(&mut img).map_err(liq_err)?;
    ctx.check()?;
    ctx.progress(0.5);

    let rgb: Vec<u8> = palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
    let mut alpha: Vec<u8> = palette.iter().map(|c| c.a).collect();
    while alpha.last() == Some(&255) {
        alpha.pop();
    }
    let mut info = png::Info::with_size(width, height);
    info.color_type = png::ColorType::Indexed;
    info.bit_depth = png::BitDepth::Eight;
    info.palette = Some(Cow::Owned(rgb));
    if !alpha.is_empty() {
        info.trns = Some(Cow::Owned(alpha));
    }
    info.icc_profile = icc.map(|icc| Cow::Owned(icc.to_vec()));
    let mut raw = Vec::new();
    {
        let encoder = png::Encoder::with_info(&mut raw, info).map_err(|e| MoryError::Image(e.to_string()))?;
        let mut writer = encoder.write_header().map_err(|e| MoryError::Image(e.to_string()))?;
        writer.write_image_data(&indices).map_err(|e| MoryError::Image(e.to_string()))?;
    }
    ctx.check()?;
    let optimized = oxipng::optimize_from_memory(&raw, &oxipng_options(opts))
        .map_err(|e| MoryError::Image(e.to_string()))?;
    Ok(Some(optimized))
}

pub(crate) fn compress(data: &[u8], opts: &PngOptions, ctx: &JobContext) -> MoryResult<Encoded> {
    let source = load_source(data)?;
    let (width, height) = (source.image.width(), source.image.height());
    ctx.progress(0.15);
    if !opts.lossless_only {
        let rgba = source.image.to_rgba8();
        if let Some(bytes) = quantize_png(&rgba, source.icc.as_deref(), opts, ctx)? {
            return Ok(Encoded { bytes, width, height });
        }
    }
    ctx.check()?;
    let bytes = oxipng::optimize_from_memory(data, &oxipng_options(opts))
        .map_err(|e| MoryError::Image(e.to_string()))?;
    Ok(Encoded { bytes, width, height })
}

#[cfg(test)]
mod tests {
    use super::super::{run, test_images, CompressParams};
    use super::*;
    use mory_core::MoryError;

    #[test]
    fn quantises_truecolor_png_and_keeps_size_and_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let output = dir.path().join("out.png");
        test_images::noisy_rgba(128, 96).save(&input).unwrap();
        let out = run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert!(out.bytes * 2 < out.original_bytes, "{} vs {}", out.bytes, out.original_bytes);
        let decoded = image::open(&output).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (128, 96));
        assert_eq!(decoded.get_pixel(0, 0)[3], 0, "transparency survives");
        assert_eq!(decoded.get_pixel(16, 0)[3], 255);
    }

    #[test]
    fn already_optimal_png_is_no_gain() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let first = dir.path().join("first.png");
        let second = dir.path().join("second.png");
        test_images::noisy_rgba(64, 64).save(&input).unwrap();
        run(&input, &first, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        // Lossless again over our own output cannot win anything.
        let lossless = CompressParams::with_strength(0);
        assert!(matches!(run(&first, &second, &lossless, &JobContext::detached()), Err(MoryError::NoGain)));
        assert!(!second.exists());
    }

    #[test]
    fn keeps_a_non_srgb_icc_profile() {
        let rgba = test_images::sprite(32, 32);
        let icc = b"fake profile: Display P3".to_vec();
        let bytes = quantize_png(&rgba, Some(&icc), &PngOptions::from_strength(40), &JobContext::detached())
            .unwrap()
            .unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().icc_profile.as_deref(), Some(&icc[..]));
    }

    #[test]
    fn strength_zero_is_lossless() {
        assert!(PngOptions::from_strength(0).lossless_only);
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let output = dir.path().join("out.png");
        let photo = test_images::photo(96, 64);
        // A deliberately wasteful encode leaves room for lossless gains.
        image::DynamicImage::ImageRgb8(photo.clone())
            .to_rgba8()
            .save_with_format(&input, image::ImageFormat::Png)
            .unwrap();
        run(&input, &output, &CompressParams::with_strength(0), &JobContext::detached()).unwrap();
        assert_eq!(image::open(&output).unwrap().to_rgb8(), photo);
    }
}
