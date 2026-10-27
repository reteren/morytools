//! The smaller formats: TIFF (lossless Deflate), BMP (8-bit palette, the
//! only way BMP gets smaller) and ICO (every PNG entry recompressed, sizes
//! and BMP entries kept as they are).

use std::io::Cursor;

use image::codecs::bmp::BmpEncoder;
use image::codecs::tiff::TiffDecoder;
use image::{DynamicImage, ExtendedColorType};
use imagequant::RGBA;
use mory_core::{JobContext, MoryError, MoryResult};
use tiff::encoder::{colortype, Compression, DeflateLevel, TiffEncoder};
use tiff::tags::Predictor;

use super::png::{quantize_png, PngOptions};
use super::{load_source, Encoded};
use crate::imageio;

// ---- TIFF -------------------------------------------------------------------

pub(crate) fn compress_tiff(data: &[u8], ctx: &JobContext) -> MoryResult<Encoded> {
    // Only the first page would survive a re-encode; refuse instead of
    // silently dropping pages.
    let probe =
        tiff::decoder::Decoder::new(Cursor::new(data)).map_err(|e| MoryError::Image(e.to_string()))?;
    if probe.more_images() {
        return Err(MoryError::Unsupported("tiff (multi-page)".into()));
    }
    drop(TiffDecoder::new(Cursor::new(data)).map_err(imageio::img_err)?);
    let source = load_source(data)?;
    let (width, height) = (source.image.width(), source.image.height());
    ctx.progress(0.3);
    ctx.check()?;
    let bytes = encode_tiff(&source.image)?;
    Ok(Encoded { bytes, width, height })
}

/// Deflate + horizontal predictor; 8 or 16 bits, grey, RGB or RGBA as the
/// picture has.
pub(crate) fn encode_tiff(image: &DynamicImage) -> MoryResult<Vec<u8>> {
    let (width, height) = (image.width(), image.height());
    let tiff_err = |e: tiff::TiffError| MoryError::Image(format!("TIFF: {e}"));
    let mut bytes = Vec::new();
    {
        let mut encoder = TiffEncoder::new(Cursor::new(&mut bytes))
            .map_err(tiff_err)?
            .with_compression(Compression::Deflate(DeflateLevel::Best))
            .with_predictor(Predictor::Horizontal);
        let sixteen = matches!(
            image,
            DynamicImage::ImageLuma16(_)
                | DynamicImage::ImageLumaA16(_)
                | DynamicImage::ImageRgb16(_)
                | DynamicImage::ImageRgba16(_)
        );
        match (image.color().has_alpha(), sixteen, image) {
            (false, false, DynamicImage::ImageLuma8(gray)) => {
                encoder.write_image::<colortype::Gray8>(width, height, gray.as_raw())
            }
            (false, false, _) => {
                encoder.write_image::<colortype::RGB8>(width, height, image.to_rgb8().as_raw())
            }
            (true, false, _) => {
                encoder.write_image::<colortype::RGBA8>(width, height, image.to_rgba8().as_raw())
            }
            (false, true, _) => {
                encoder.write_image::<colortype::RGB16>(width, height, image.to_rgb16().as_raw())
            }
            (true, true, _) => {
                encoder.write_image::<colortype::RGBA16>(width, height, image.to_rgba16().as_raw())
            }
        }
        .map_err(tiff_err)?;
    }
    Ok(bytes)
}

// ---- BMP --------------------------------------------------------------------

pub(crate) fn compress_bmp(data: &[u8], opts: &PngOptions, ctx: &JobContext) -> MoryResult<Encoded> {
    let source = load_source(data)?;
    let (width, height) = (source.image.width(), source.image.height());
    let mut bytes = Vec::new();
    // BMP has no useful lossless compression and no palette alpha: an
    // opaque image can drop to 256 colours, anything else is NoGain.
    if !opts.lossless_only && !source.image.color().has_alpha() {
        let rgb = source.image.to_rgb8();
        let pixels: Vec<RGBA> = rgb.pixels().map(|p| RGBA::new(p[0], p[1], p[2], 255)).collect();
        let liq_err = |e: imagequant::Error| MoryError::Image(format!("quantize: {e}"));
        let mut liq = imagequant::new();
        liq.set_max_colors(opts.max_colors.clamp(2, 256)).map_err(liq_err)?;
        liq.set_quality(0, opts.quality_max.min(100)).map_err(liq_err)?;
        let mut img = liq.new_image(pixels, width as usize, height as usize, 0.0).map_err(liq_err)?;
        let mut result = liq.quantize(&mut img).map_err(liq_err)?;
        result.set_dithering_level(opts.dithering.clamp(0.0, 1.0)).map_err(liq_err)?;
        let (palette, indices) = result.remapped(&mut img).map_err(liq_err)?;
        ctx.check()?;
        let palette: Vec<[u8; 3]> = palette.iter().map(|c| [c.r, c.g, c.b]).collect();
        BmpEncoder::new(&mut bytes)
            .encode_with_palette(&indices, width, height, ExtendedColorType::L8, Some(&palette))
            .map_err(imageio::img_err)?;
    } else {
        DynamicImage::ImageRgba8(source.image.to_rgba8())
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Bmp)
            .map_err(imageio::img_err)?;
    }
    Ok(Encoded { bytes, width, height })
}

// ---- ICO --------------------------------------------------------------------

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

struct IconEntry {
    header: [u8; 16],
    data: Vec<u8>,
}

fn u16_at(data: &[u8], at: usize) -> MoryResult<u16> {
    data.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| MoryError::Image("ICO: truncated".into()))
}

fn u32_at(data: &[u8], at: usize) -> MoryResult<u32> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| MoryError::Image("ICO: truncated".into()))
}

fn parse_ico(data: &[u8]) -> MoryResult<(u16, Vec<IconEntry>)> {
    if u16_at(data, 0)? != 0 {
        return Err(MoryError::Image("ICO: bad header".into()));
    }
    let kind = u16_at(data, 2)?;
    let count = u16_at(data, 4)? as usize;
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + i * 16;
        let header: [u8; 16] = data
            .get(at..at + 16)
            .and_then(|h| h.try_into().ok())
            .ok_or_else(|| MoryError::Image("ICO: truncated".into()))?;
        let size = u32_at(data, at + 8)? as usize;
        let offset = u32_at(data, at + 12)? as usize;
        let body = data
            .get(offset..offset.saturating_add(size))
            .ok_or_else(|| MoryError::Image("ICO: entry outside the file".into()))?;
        entries.push(IconEntry { header, data: body.to_vec() });
    }
    Ok((kind, entries))
}

fn write_ico(kind: u16, entries: &[IconEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len();
    for entry in entries {
        let mut header = entry.header;
        header[8..12].copy_from_slice(&(entry.data.len() as u32).to_le_bytes());
        header[12..16].copy_from_slice(&(offset as u32).to_le_bytes());
        out.extend_from_slice(&header);
        offset += entry.data.len();
    }
    for entry in entries {
        out.extend_from_slice(&entry.data);
    }
    out
}

pub(crate) fn compress_ico(data: &[u8], opts: &PngOptions, ctx: &JobContext) -> MoryResult<Encoded> {
    let (kind, mut entries) = parse_ico(data)?;
    let side = |b: u8| if b == 0 { 256 } else { u32::from(b) };
    let (width, height) = entries
        .iter()
        .map(|e| (side(e.header[0]), side(e.header[1])))
        .max()
        .ok_or_else(|| MoryError::Image("ICO has no images".into()))?;
    let count = entries.len();
    for (i, entry) in entries.iter_mut().enumerate() {
        ctx.check()?;
        if !entry.data.starts_with(PNG_SIGNATURE) {
            continue;
        }
        let smaller = if opts.lossless_only {
            oxipng::optimize_from_memory(&entry.data, &oxipng::Options::from_preset(opts.level.min(6))).ok()
        } else {
            let rgba = image::load_from_memory(&entry.data).map_err(imageio::img_err)?.to_rgba8();
            quantize_png(&rgba, None, opts, ctx)?
        };
        if let Some(bytes) = smaller.filter(|b| b.len() < entry.data.len()) {
            entry.data = bytes;
        }
        ctx.progress(0.1 + 0.85 * (i + 1) as f32 / count as f32);
    }
    Ok(Encoded { bytes: write_ico(kind, &entries), width, height })
}

#[cfg(test)]
mod tests {
    use super::super::{run, test_images, CompressParams};
    use super::*;
    use image::codecs::ico::{IcoEncoder, IcoFrame};

    #[test]
    fn tiff_gets_deflate_and_stays_identical() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.tiff");
        let output = dir.path().join("out.tiff");
        let photo = test_images::photo(96, 64);
        photo.save(&input).unwrap();
        run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert_eq!(image::open(&output).unwrap().to_rgb8(), photo);
    }

    #[test]
    fn opaque_bmp_drops_to_a_palette() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.bmp");
        let output = dir.path().join("out.bmp");
        test_images::photo(64, 64).save(&input).unwrap();
        let out = run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert!(out.bytes * 2 < out.original_bytes);
        assert_eq!(image::open(&output).unwrap().width(), 64);
    }

    #[test]
    fn ico_recompresses_png_entries_and_keeps_all_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.ico");
        let output = dir.path().join("out.ico");
        let frames: Vec<IcoFrame> = [16u32, 32, 64]
            .into_iter()
            .map(|s| {
                let img = test_images::sprite(s, s);
                IcoFrame::as_png(img.as_raw(), s, s, ExtendedColorType::Rgba8).unwrap()
            })
            .collect();
        IcoEncoder::new(std::fs::File::create(&input).unwrap()).encode_images(&frames).unwrap();
        let out = run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert!(out.bytes < out.original_bytes);
        assert_eq!((out.width, out.height), (64, 64));
        let (_, entries) = parse_ico(&std::fs::read(&output).unwrap()).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().all(|e| e.data.starts_with(PNG_SIGNATURE)));
    }
}
