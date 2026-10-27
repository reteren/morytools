//! Compress — smaller files, same format. Spec: docs/tools/compress.md.
//!
//! One "strength" slider (0–100, default 40) drives every format; the
//! advanced mode overrides the per-format options it maps to. Rules that hold
//! for every format:
//! - the format never changes (Q1);
//! - metadata is dropped (Q2): pixels are decoded with EXIF orientation
//!   applied and re-encoded, so EXIF/XMP/text never reach the output. A
//!   non-sRGB ICC profile is kept, because without it colours shift;
//! - a result that is not smaller than the input is an error, `NoGain` (Q3),
//!   and nothing is written.

mod gif;
mod jpeg;
pub(crate) mod other;
mod png;
pub(crate) mod webp;

use std::fs;
use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageDecoder, ImageReader};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

use crate::av::AvOptions;
use crate::imageio;

pub use self::gif::GifOptions;
pub use self::jpeg::{JpegOptions, Subsampling};
pub use self::png::PngOptions;
pub use self::webp::WebpOptions;

pub const DEFAULT_STRENGTH: u8 = 40;

/// Extensions Compress opens in Phase 3.
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "bmp", "ico"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressParams {
    /// 0 = gentle (lossless where the format allows), 100 = smallest.
    pub strength: u8,
    /// Advanced mode: per-format overrides. `None` = derived from strength.
    #[serde(default)]
    pub png: Option<PngOptions>,
    #[serde(default)]
    pub jpeg: Option<JpegOptions>,
    #[serde(default)]
    pub webp: Option<WebpOptions>,
    #[serde(default)]
    pub gif: Option<GifOptions>,
    /// Video and audio (`av::compress`).
    #[serde(default)]
    pub av: AvOptions,
}

impl CompressParams {
    pub fn with_strength(strength: u8) -> Self {
        Self { strength, png: None, jpeg: None, webp: None, gif: None, av: AvOptions::default() }
    }
}

/// What the advanced panel shows for a strength: every format's options.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatDefaults {
    pub png: PngOptions,
    pub jpeg: JpegOptions,
    pub webp: WebpOptions,
    pub gif: GifOptions,
}

pub fn defaults(strength: u8) -> FormatDefaults {
    let s = strength.min(100);
    FormatDefaults {
        png: PngOptions::from_strength(s),
        jpeg: JpegOptions::from_strength(s),
        webp: WebpOptions::from_strength(s, false),
        gif: GifOptions::from_strength(s),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub original_bytes: u64,
}

/// A decoded still image plus the colour profile worth keeping.
pub(crate) struct Source {
    pub image: DynamicImage,
    /// Only non-sRGB profiles: sRGB is what a viewer assumes anyway.
    pub icc: Option<Vec<u8>>,
}

pub(crate) fn load_source(data: &[u8]) -> MoryResult<Source> {
    let reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(imageio::img_err)?;
    let icc = decoder.icc_profile().ok().flatten().filter(|icc| !is_srgb(icc));
    let orientation = decoder.orientation().map_err(imageio::img_err)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(imageio::img_err)?;
    image.apply_orientation(orientation);
    Ok(Source { image, icc })
}

/// sRGB profiles name themselves in the description tag, as ASCII (`desc`,
/// ICC v2) or UTF-16BE (`mluc`, ICC v4).
pub(crate) fn is_srgb(icc: &[u8]) -> bool {
    let ascii = icc.windows(4).any(|w| w == b"sRGB");
    let utf16 = icc.windows(8).any(|w| w == b"\0s\0R\0G\0B");
    ascii || utf16
}

/// Linear interpolation over strength breakpoints `(strength, value)`.
pub(crate) fn curve(strength: u8, points: &[(u8, f32)]) -> f32 {
    let s = f32::from(strength.min(100));
    let mut prev = points[0];
    for &point in points {
        if s <= f32::from(point.0) {
            let span = f32::from(point.0) - f32::from(prev.0);
            if span <= 0.0 {
                return point.1;
            }
            let t = (s - f32::from(prev.0)) / span;
            return prev.1 + (point.1 - prev.1) * t;
        }
        prev = point;
    }
    prev.1
}

/// Compresses `input` into `output` (same extension). Fails with `NoGain`
/// when the result would not be smaller.
pub fn run(input: &Path, output: &Path, p: &CompressParams, ctx: &JobContext) -> MoryResult<CompressOutcome> {
    ctx.check()?;
    let ext = media::extension(input);
    if input == output || media::extension(output) != ext {
        return Err(MoryError::InvalidParams(
            "output must be a different path with the same extension".into(),
        ));
    }
    if p.strength > 100 {
        return Err(MoryError::InvalidParams("strength must be between 0 and 100".into()));
    }
    let data = fs::read(input)?;
    ctx.progress(0.05);
    let s = p.strength;
    let encoded = match ext.as_str() {
        "png" => png::compress(&data, &p.png.clone().unwrap_or_else(|| PngOptions::from_strength(s)), ctx)?,
        "jpg" | "jpeg" => {
            jpeg::compress(&data, &p.jpeg.clone().unwrap_or_else(|| JpegOptions::from_strength(s)), ctx)?
        }
        "webp" => {
            // Lossy stays lossy and lossless stays lossless, whatever the
            // advanced panel sent: the kind belongs to the file (Q1).
            let lossless = webp::is_lossless(&data);
            let mut opts = p.webp.clone().unwrap_or_else(|| WebpOptions::from_strength(s, lossless));
            if opts.lossless != lossless {
                opts = WebpOptions { lossless, ..WebpOptions::from_strength(s, lossless) };
            }
            webp::compress(&data, &opts, ctx)?
        }
        "gif" => gif::compress(&data, &p.gif.clone().unwrap_or_else(|| GifOptions::from_strength(s)), ctx)?,
        "tif" | "tiff" => other::compress_tiff(&data, ctx)?,
        "bmp" => {
            other::compress_bmp(&data, &p.png.clone().unwrap_or_else(|| PngOptions::from_strength(s)), ctx)?
        }
        "ico" => {
            other::compress_ico(&data, &p.png.clone().unwrap_or_else(|| PngOptions::from_strength(s)), ctx)?
        }
        _ => return Err(MoryError::Unsupported(ext)),
    };
    ctx.check()?;
    if encoded.bytes.len() >= data.len() {
        return Err(MoryError::NoGain);
    }
    fs::write(output, &encoded.bytes)?;
    ctx.progress(1.0);
    Ok(CompressOutcome {
        width: encoded.width,
        height: encoded.height,
        bytes: encoded.bytes.len() as u64,
        original_bytes: data.len() as u64,
    })
}

/// An encoder's result, still in memory so `run` can compare sizes first.
pub(crate) struct Encoded {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[cfg(test)]
pub(crate) mod test_images {
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    /// A smooth photo-like gradient with some noise: many colours, compressible.
    pub fn photo(width: u32, height: u32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            let n = ((x * 7919 + y * 104_729) % 13) as u8;
            Rgb([
                (x * 255 / width) as u8 ^ n,
                (y * 255 / height) as u8,
                ((x + y) * 127 / (width + height)) as u8 + n,
            ])
        })
    }

    /// Photo-like noise with transparent squares: the case palette
    /// quantisation is for (deflate alone cannot squeeze noise).
    pub fn noisy_rgba(width: u32, height: u32) -> RgbaImage {
        let mut seed = 0x2545_f491_u32;
        RgbaImage::from_fn(width, height, |x, y| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let n = (seed % 24) as u8;
            if (x / 16 + y / 16) % 5 == 0 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([(x * 255 / width) as u8 / 2 + n, (y * 255 / height) as u8 / 2 + n, 100 + n, 255])
            }
        })
    }

    /// Flat shapes with transparency, like a screenshot or sprite.
    pub fn sprite(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            if (x / 8 + y / 8) % 3 == 0 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([(x * 3) as u8, 120, (y * 5) as u8, 255])
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_interpolates_and_clamps() {
        let points = [(0, 90.0), (40, 75.0), (100, 45.0)];
        assert_eq!(curve(0, &points), 90.0);
        assert_eq!(curve(40, &points), 75.0);
        assert_eq!(curve(70, &points), 60.0);
        assert_eq!(curve(100, &points), 45.0);
    }

    #[test]
    fn recognises_srgb_profiles() {
        assert!(is_srgb(b"....desc....sRGB IEC61966-2.1"));
        assert!(is_srgb(b"mluc\0s\0R\0G\0B\0 "));
        assert!(!is_srgb(b"....desc....Display P3"));
    }

    #[test]
    fn rejects_other_extension_and_unknown_formats() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("a.png");
        test_images::sprite(16, 16).save(&input).unwrap();
        let p = CompressParams::with_strength(40);
        let ctx = JobContext::detached();
        assert!(matches!(run(&input, &dir.path().join("a.jpg"), &p, &ctx), Err(MoryError::InvalidParams(_))));
        let txt = dir.path().join("a.txt");
        fs::write(&txt, b"hello").unwrap();
        assert!(matches!(run(&txt, &dir.path().join("b.txt"), &p, &ctx), Err(MoryError::Unsupported(_))));
    }
}
