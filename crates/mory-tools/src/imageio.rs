//! Loading and saving raster images the same way in every tool.
//!
//! Two rules live here so no tool can forget them:
//! 1. EXIF orientation is applied on load. A phone photo stored sideways with
//!    an "rotate 90°" tag must come out upright, because the output carries no
//!    EXIF (we strip it) and would otherwise appear rotated.
//! 2. Saving goes through `save_like`, which picks the encoder from the output
//!    extension and converts pixel formats the encoder cannot take (JPEG has no
//!    alpha, so RGBA is flattened to RGB).

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::metadata::Orientation;
use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader};
use mory_core::{media, MoryError, MoryResult};

pub fn img_err(e: image::ImageError) -> MoryError {
    MoryError::Image(e.to_string())
}

/// Decodes a still image (the first frame of an animation) with EXIF
/// orientation applied.
pub fn load_oriented(path: &Path) -> MoryResult<DynamicImage> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(img_err)?;
    let orientation = decoder.orientation().map_err(img_err)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(img_err)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Display dimensions after EXIF orientation, without decoding pixels.
pub fn dimensions(path: &Path) -> MoryResult<(u32, u32)> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(img_err)?;
    let orientation = decoder.orientation().map_err(img_err)?;
    Ok(oriented_size(decoder.dimensions(), orientation))
}

pub(crate) fn oriented_size((width, height): (u32, u32), orientation: Orientation) -> (u32, u32) {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (height, width),
        _ => (width, height),
    }
}

/// Encoder chosen from the output extension.
pub fn format_for(path: &Path) -> MoryResult<ImageFormat> {
    let ext = media::extension(path);
    ImageFormat::from_extension(&ext).ok_or(MoryError::Unsupported(ext))
}

/// Saves `img` in the format implied by `path`'s extension.
pub fn save_like(img: &DynamicImage, path: &Path) -> MoryResult<()> {
    let format = format_for(path)?;
    let converted;
    let to_write = match format {
        // No alpha, no 16-bit: flatten to 8-bit RGB.
        ImageFormat::Jpeg => {
            converted = DynamicImage::ImageRgb8(img.to_rgb8());
            &converted
        }
        _ => img,
    };
    to_write.save_with_format(path, format).map_err(img_err)
}

pub fn is_gif(path: &Path) -> bool {
    media::extension(path) == "gif"
}

/// All frames of a GIF, each already composited to the full canvas.
pub fn load_gif_frames(path: &Path) -> MoryResult<Vec<Frame>> {
    let decoder = GifDecoder::new(BufReader::new(File::open(path)?)).map_err(img_err)?;
    decoder.into_frames().collect_frames().map_err(img_err)
}

/// Writes frames as a looping GIF. The `image` encoder quantises each frame
/// on its own (NeuQuant); good enough for Phase 1, replaced by a better
/// palette in Phase 3 (docs/tools/compress.md, GIF).
pub fn save_gif_frames(frames: Vec<Frame>, path: &Path) -> MoryResult<()> {
    let mut encoder = GifEncoder::new(BufWriter::new(File::create(path)?));
    encoder.set_repeat(Repeat::Infinite).map_err(img_err)?;
    encoder.encode_frames(frames).map_err(img_err)
}
