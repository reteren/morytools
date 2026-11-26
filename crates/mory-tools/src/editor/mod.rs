//! Raster editor operations. The webview owns the live canvas; Rust owns file IO and filters.

mod descriptor;
pub mod filters;
pub mod fonts;
pub mod grd;
pub mod project;
pub mod psd;
pub mod psd_color;
mod psd_fx;
pub mod style;

use std::io::{BufReader, Cursor};
use std::path::Path;

use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use mory_core::{MoryError, MoryResult};

use crate::imageio::img_err;

pub(crate) const MAX_PIXELS: u64 = 100_000_000;
pub(crate) const MAX_PNG_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) fn invalid(message: impl Into<String>) -> MoryError {
    MoryError::InvalidParams(message.into())
}

fn decode_png<R: std::io::BufRead + std::io::Seek>(reader: R) -> MoryResult<RgbaImage> {
    let mut reader = ImageReader::with_format(reader, ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(img_err)?;
    use image::ImageDecoder;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(invalid("editor image exceeds the 100 megapixel limit"));
    }
    Ok(DynamicImage::from_decoder(decoder).map_err(img_err)?.to_rgba8())
}

pub(crate) fn load_png(path: &Path) -> MoryResult<RgbaImage> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > MAX_PNG_BYTES {
        return Err(invalid("editor PNG exceeds 256 MiB"));
    }
    decode_png(BufReader::new(file))
}

/// Validate the explicit canvas-to-backend byte boundary before staging it.
pub fn put_png(bytes: &[u8], output: &Path) -> MoryResult<()> {
    if bytes.len() as u64 > MAX_PNG_BYTES || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid("expected a PNG no larger than 256 MiB"));
    }
    decode_png(Cursor::new(bytes))?;
    std::fs::write(output, bytes)?;
    Ok(())
}

/// Export a flattened composite, with an explicit matte for opaque formats.
pub fn export(
    input: &Path,
    output: &Path,
    format: &str,
    quality: Option<u8>,
    background: Option<&str>,
) -> MoryResult<(u32, u32)> {
    if quality.is_some_and(|q| q > 100) {
        return Err(invalid("quality must be between 0 and 100"));
    }
    let mut rgba = load_png(input)?;
    let size = rgba.dimensions();
    if matches!(format, "jpg" | "bmp") {
        let hex = background.unwrap_or("#ffffff");
        if hex.len() != 7 || !hex.starts_with('#') || !hex[1..].bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("background must be #rrggbb"));
        }
        let color = u32::from_str_radix(&hex[1..], 16).map_err(|_| invalid("invalid background"))?;
        let bg = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
        for pixel in rgba.pixels_mut() {
            let a = u32::from(pixel[3]);
            for c in 0..3 {
                pixel[c] = ((u32::from(pixel[c]) * a + u32::from(bg[c]) * (255 - a) + 127) / 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    match format {
        "jpg" => {
            let file = std::fs::File::create(output)?;
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(file, quality.unwrap_or(90));
            encoder.encode_image(&DynamicImage::ImageRgba8(rgba).to_rgb8()).map_err(img_err)?;
        }
        "webp" => {
            let opts = crate::compress::WebpOptions {
                quality: f32::from(quality.unwrap_or(90)),
                lossless: quality.is_none(),
                method: 4,
                near_lossless: 100,
                exact: true,
            };
            std::fs::write(output, crate::compress::webp::encode_still(&rgba, &opts)?)?;
        }
        "png" | "bmp" | "tiff" => {
            let format = match format {
                "png" => ImageFormat::Png,
                "bmp" => ImageFormat::Bmp,
                _ => ImageFormat::Tiff,
            };
            rgba.save_with_format(output, format).map_err(img_err)?;
        }
        _ => return Err(MoryError::Unsupported(format.into())),
    }
    Ok(size)
}

/// Read all raster formats supported by Converter, upright and first frame only.
pub fn decode(input: &Path, output: &Path) -> MoryResult<(u32, u32)> {
    let decoded = crate::converter::decode(input, &crate::converter::ConvertParams::default())?;
    let (width, height) = (decoded.image.width(), decoded.image.height());
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(invalid("editor image exceeds the 100 megapixel limit"));
    }
    decoded.image.to_rgba8().save_with_format(output, ImageFormat::Png).map_err(img_err)?;
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_all_formats_with_alpha_or_matte() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.png");
        let src = RgbaImage::from_pixel(8, 6, image::Rgba([255, 0, 0, 128]));
        src.save(&input).unwrap();
        for format in ["png", "jpg", "webp", "bmp", "tiff"] {
            let output = dir.path().join(format!("out.{format}"));
            assert_eq!(export(&input, &output, format, None, Some("#0000ff")).unwrap(), (8, 6));
            let decoded = image::open(&output).unwrap().to_rgba8();
            let p = decoded.get_pixel(0, 0);
            if matches!(format, "jpg" | "bmp") {
                assert_eq!(p[3], 255);
                assert!((i32::from(p[0]) - 128).abs() <= 2);
                assert!((i32::from(p[2]) - 127).abs() <= 2);
            } else {
                assert_eq!(decoded, src);
            }
        }
        let out = dir.path().join("lossy.webp");
        export(&input, &out, "webp", Some(50), None).unwrap();
        assert_eq!(image::open(out).unwrap().width(), 8);
    }

    #[test]
    fn upload_validation_and_tiff_decode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upload.png");
        assert!(put_png(b"not a PNG", &path).is_err());
        assert!(put_png(b"\x89PNG\r\n\x1a\n", &path).is_err());
        assert!(!path.exists());
        let tiff = dir.path().join("source.tiff");
        let source = RgbaImage::from_pixel(4, 3, image::Rgba([15, 20, 30, 40]));
        source.save(&tiff).unwrap();
        assert_eq!(decode(&tiff, &path).unwrap(), (4, 3));
        assert_eq!(load_png(&path).unwrap(), source);
        let uploaded = dir.path().join("valid.png");
        put_png(&std::fs::read(path).unwrap(), &uploaded).unwrap();
        assert_eq!(load_png(&uploaded).unwrap(), source);
    }

    #[test]
    fn staged_editor_layers_round_trip_through_project_and_psd() {
        use project::ProjectManifest;

        let dir = tempfile::tempdir().unwrap();
        let staged = [dir.path().join("0001-layer.png"), dir.path().join("0002-layer.png")];
        let bottom = RgbaImage::from_fn(6, 5, |x, y| image::Rgba([(x * 31) as u8, (y * 41) as u8, 70, 255]));
        let top = RgbaImage::from_pixel(2, 2, image::Rgba([230, 10, 50, 128]));
        bottom.save(&staged[0]).unwrap();
        top.save(&staged[1]).unwrap();
        let json = serde_json::json!({
            "version": 1, "width": 4, "height": 3,
            "layers": [
                { "name": "Background", "visible": true, "opacity": 1.0, "blend": "normal", "x": -1, "y": -1, "locked": false, "file": "" },
                { "name": "Top", "visible": false, "opacity": 0.5, "blend": "screen", "x": 3, "y": 2, "locked": true, "file": "" }
            ]
        });
        let manifest: ProjectManifest = serde_json::from_value(json).unwrap();
        let project_path = dir.path().join("editor.mtproj");
        project::save(&project_path, &manifest, &staged).unwrap();
        let (opened, paths) = project::open(&project_path, &dir.path().join("project-out")).unwrap();
        assert_eq!((opened.width, opened.height), (4, 3));
        assert_eq!((opened.layers[0].x, opened.layers[0].y), (-1, -1));
        assert_eq!((opened.layers[1].x, opened.layers[1].y), (3, 2));
        assert_eq!(opened.layers[1].blend, "screen");
        assert!(opened.layers[1].locked);
        assert_eq!(load_png(&paths[0]).unwrap(), bottom);
        assert_eq!(load_png(&paths[1]).unwrap(), top);

        let psd_path = dir.path().join("editor.psd");
        psd::save_psd(&psd_path, &manifest, &staged, &mory_core::JobContext::detached()).unwrap();
        let (psd_manifest, psd_paths, notes) =
            psd::open_psd(&psd_path, &dir.path().join("psd-out"), &mory_core::JobContext::detached())
                .unwrap();
        assert_eq!((psd_manifest.width, psd_manifest.height), (4, 3));
        assert_eq!(psd_manifest.layers.len(), 2);
        assert_eq!(notes.skipped, 0);
        assert_eq!((psd_manifest.layers[0].x, psd_manifest.layers[0].y), (-1, -1));
        assert_eq!((psd_manifest.layers[1].x, psd_manifest.layers[1].y), (3, 2));
        assert_eq!(psd_manifest.layers[1].blend, "screen");
        assert_eq!(load_png(&psd_paths[0]).unwrap(), bottom);
        assert_eq!(load_png(&psd_paths[1]).unwrap(), top);
    }
}
