//! WebP: re-encode with libwebp, keeping the source kind — lossy stays lossy,
//! lossless stays lossless (with near-lossless preprocessing as strength
//! grows). Animated WebP is re-encoded frame by frame.

use std::ffi::c_void;
use std::io::Cursor;
use std::mem::MaybeUninit;

use image::codecs::webp::WebPDecoder;
use image::metadata::LoopCount;
use image::{AnimationDecoder, DynamicImage, ImageDecoder};
use libwebp_sys as webp;
use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};
use webp_animation::{
    AnimParams, Encoder, EncoderOptions, EncodingConfig, EncodingType, LossyEncodingConfig,
};

use super::{curve, load_source, Encoded};
use crate::imageio;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebpOptions {
    /// Lossy: 0–100 quality. Lossless: 0–100 effort.
    pub quality: f32,
    /// 0 (fast) – 6 (smallest).
    pub method: i32,
    pub lossless: bool,
    /// Lossless only: 100 = off, lower = more preprocessing, smaller file.
    pub near_lossless: u8,
    /// Keep RGB under fully transparent pixels.
    pub exact: bool,
}

impl WebpOptions {
    pub fn from_strength(s: u8, lossless_source: bool) -> Self {
        if lossless_source {
            Self {
                quality: 100.0,
                method: 6,
                lossless: true,
                near_lossless: curve(s, &[(0, 100.0), (40, 60.0), (100, 20.0)]).round() as u8,
                exact: false,
            }
        } else {
            Self {
                quality: curve(s, &[(0, 90.0), (40, 75.0), (100, 45.0)]).round(),
                method: 5,
                lossless: false,
                near_lossless: 100,
                exact: false,
            }
        }
    }
}

/// Lossless WebP stores a VP8L bitstream and no lossy VP8 one.
pub(crate) fn is_lossless(data: &[u8]) -> bool {
    let has = |tag: &[u8; 4]| data.windows(4).any(|w| w == tag);
    has(b"VP8L") && !has(b"VP8 ")
}

pub(crate) fn compress(data: &[u8], opts: &WebpOptions, ctx: &JobContext) -> MoryResult<Encoded> {
    let decoder = WebPDecoder::new(Cursor::new(data)).map_err(imageio::img_err)?;
    if decoder.has_animation() {
        return compress_animated(decoder, opts, ctx);
    }
    let source = load_source(data)?;
    let rgba = source.image.to_rgba8();
    let (width, height) = rgba.dimensions();
    ctx.progress(0.3);
    ctx.check()?;
    let bytes = encode_still(&rgba, opts)?;
    Ok(Encoded { bytes, width, height })
}

/// libwebp's memory writer behind the safe fn pointer type the binding wants.
extern "C" fn memory_write(
    data: *const u8,
    size: usize,
    picture: *const webp::WebPPicture,
) -> std::ffi::c_int {
    // SAFETY: only libwebp calls this, during WebPEncode, with its own valid
    // buffer and a picture whose custom_ptr is our live WebPMemoryWriter.
    unsafe { webp::WebPMemoryWrite(data, size, picture) }
}

pub(crate) fn encode_still(rgba: &image::RgbaImage, opts: &WebpOptions) -> MoryResult<Vec<u8>> {
    let (width, height) = rgba.dimensions();
    let fail = |what: &str| MoryError::Image(format!("WebP: {what}"));
    // SAFETY: plain libwebp encode sequence. Every struct is initialised by
    // its *Init function before use, the picture borrows `rgba` only during
    // WebPPictureImportRGBA (which copies), and the writer's buffer is copied
    // out before WebPMemoryWriterClear frees it.
    unsafe {
        let mut config = MaybeUninit::<webp::WebPConfig>::zeroed().assume_init();
        if webp::WebPConfigInit(&mut config) == 0 {
            return Err(fail("config init"));
        }
        config.lossless = i32::from(opts.lossless);
        config.quality = opts.quality.clamp(0.0, 100.0);
        config.method = opts.method.clamp(0, 6);
        config.exact = i32::from(opts.exact);
        if opts.lossless {
            config.near_lossless = i32::from(opts.near_lossless.min(100));
        }
        if webp::WebPValidateConfig(&config) == 0 {
            return Err(fail("invalid config"));
        }
        let mut picture = MaybeUninit::<webp::WebPPicture>::zeroed().assume_init();
        if webp::WebPPictureInit(&mut picture) == 0 {
            return Err(fail("picture init"));
        }
        picture.use_argb = i32::from(opts.lossless);
        picture.width = width as i32;
        picture.height = height as i32;
        if webp::WebPPictureImportRGBA(&mut picture, rgba.as_raw().as_ptr(), (width * 4) as i32) == 0 {
            webp::WebPPictureFree(&mut picture);
            return Err(fail("import"));
        }
        let mut writer = MaybeUninit::<webp::WebPMemoryWriter>::zeroed().assume_init();
        webp::WebPMemoryWriterInit(&mut writer);
        picture.writer = Some(memory_write);
        picture.custom_ptr = (&mut writer as *mut webp::WebPMemoryWriter).cast::<c_void>();
        let ok = webp::WebPEncode(&config, &mut picture);
        webp::WebPPictureFree(&mut picture);
        if ok == 0 {
            webp::WebPMemoryWriterClear(&mut writer);
            return Err(fail("encode"));
        }
        let bytes = std::slice::from_raw_parts(writer.mem, writer.size).to_vec();
        webp::WebPMemoryWriterClear(&mut writer);
        Ok(bytes)
    }
}

fn compress_animated(
    mut decoder: WebPDecoder<Cursor<&[u8]>>,
    opts: &WebpOptions,
    ctx: &JobContext,
) -> MoryResult<Encoded> {
    let orientation = decoder.orientation().map_err(imageio::img_err)?;
    let (width, height) = imageio::oriented_size(decoder.dimensions(), orientation);
    let loop_count = match decoder.loop_count() {
        LoopCount::Infinite => 0,
        LoopCount::Finite(count) => {
            i32::try_from(count.get()).map_err(|_| MoryError::Image("WebP loop count is too large".into()))?
        }
    };
    let encoding_type = if opts.lossless {
        EncodingType::Lossless
    } else {
        EncodingType::Lossy(LossyEncodingConfig::default())
    };
    let config = EncodingConfig {
        encoding_type,
        quality: opts.quality.clamp(0.0, 100.0),
        method: opts.method.clamp(0, 6) as usize,
    };
    let options = EncoderOptions {
        anim_params: AnimParams { loop_count },
        encoding_config: Some(config),
        ..Default::default()
    };
    let mut encoder = Encoder::new_with_options((width, height), options)
        .map_err(|e| MoryError::Image(format!("WebP encoder: {e}")))?;
    let mut timestamp = 0i32;
    let mut count = 0i32;
    for frame in decoder.into_frames() {
        ctx.check()?;
        let frame = frame.map_err(imageio::img_err)?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let mut image = DynamicImage::ImageRgba8(frame.into_buffer());
        image.apply_orientation(orientation);
        encoder
            .add_frame(image.to_rgba8().as_raw(), timestamp)
            .map_err(|e| MoryError::Image(format!("WebP frame: {e}")))?;
        let duration = i32::try_from((numerator / denominator).max(1))
            .map_err(|_| MoryError::Image("WebP duration is too long".into()))?;
        timestamp = timestamp
            .checked_add(duration)
            .ok_or_else(|| MoryError::Image("WebP duration is too long".into()))?;
        count += 1;
        ctx.progress(0.1 + 0.8 * (1.0 - 0.5f32.powi(count)));
    }
    ctx.check()?;
    let data = encoder.finalize(timestamp).map_err(|e| MoryError::Image(format!("WebP finalize: {e}")))?;
    Ok(Encoded { bytes: data.to_vec(), width, height })
}

#[cfg(test)]
mod tests {
    use super::super::{run, test_images, CompressParams};
    use super::*;

    #[test]
    fn lossy_webp_gets_smaller_and_stays_lossy() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.webp");
        let output = dir.path().join("out.webp");
        let rgba = DynamicImage::ImageRgb8(test_images::photo(128, 96)).to_rgba8();
        let mut high = WebpOptions::from_strength(0, false);
        high.quality = 100.0;
        std::fs::write(&input, encode_still(&rgba, &high).unwrap()).unwrap();
        assert!(!is_lossless(&std::fs::read(&input).unwrap()));
        let out = run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert!(out.bytes < out.original_bytes);
        let bytes = std::fs::read(&output).unwrap();
        assert!(!is_lossless(&bytes));
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 128);
    }

    #[test]
    fn lossless_source_stays_lossless() {
        let rgba = test_images::sprite(64, 64);
        // exact: keep RGB under transparent pixels so the round trip is exact.
        let opts = WebpOptions { exact: true, ..WebpOptions::from_strength(0, true) };
        let bytes = encode_still(&rgba, &opts).unwrap();
        assert!(is_lossless(&bytes));
        assert_eq!(image::load_from_memory(&bytes).unwrap().to_rgba8(), rgba);
    }

    #[test]
    fn animated_webp_keeps_frames() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.webp");
        let output = dir.path().join("out.webp");
        let mut encoder = Encoder::new((64, 48)).unwrap();
        for (index, timestamp) in [0, 100, 200].into_iter().enumerate() {
            let mut frame = DynamicImage::ImageRgb8(test_images::photo(64, 48)).to_rgba8();
            frame.put_pixel(index as u32, 0, image::Rgba([255, 0, 0, 255]));
            encoder.add_frame(frame.as_raw(), timestamp).unwrap();
        }
        std::fs::write(&input, &*encoder.finalize(300).unwrap()).unwrap();
        let out = run(&input, &output, &CompressParams::with_strength(60), &JobContext::detached()).unwrap();
        assert!(out.bytes < out.original_bytes);
        let info = crate::crop_stretch::probe_animation(&output).unwrap().unwrap();
        assert_eq!((info.frame_count, info.duration_ms), (3, 300));
    }
}
