//! A deliberately conservative hint for choosing Nearest resize filtering.

use std::collections::HashSet;
use std::path::Path;

use image::RgbaImage;

use crate::imageio;

/// At most 256 pixels per side and 32 distinct RGBA colors. Uniform images
/// are excluded because a blank/photo background alone is not pixel art.
pub fn looks_like_pixel_art(image: &RgbaImage) -> bool {
    if image.width() == 0 || image.height() == 0 || image.width() > 256 || image.height() > 256 {
        return false;
    }
    let mut colors = HashSet::new();
    for pixel in image.pixels() {
        colors.insert(pixel.0);
        if colors.len() > 32 {
            return false;
        }
    }
    colors.len() >= 2
}

/// Probing large images returns immediately without decoding their pixels.
pub fn hint_for_file(path: &Path, width: u32, height: u32) -> bool {
    if width == 0 || height == 0 || width > 256 || height > 256 {
        return false;
    }
    imageio::load_oriented(path).is_ok_and(|image| looks_like_pixel_art(&image.to_rgba8()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn detects_small_limited_palette() {
        let image =
            RgbaImage::from_fn(
                16,
                16,
                |x, _| {
                    if x < 8 {
                        Rgba([255, 0, 0, 255])
                    } else {
                        Rgba([0, 0, 0, 0])
                    }
                },
            );
        assert!(looks_like_pixel_art(&image));
    }

    #[test]
    fn rejects_uniform_many_colors_and_large_canvas() {
        assert!(!looks_like_pixel_art(&RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 255]))));
        let gradient = RgbaImage::from_fn(64, 1, |x, _| Rgba([x as u8, 0, 0, 255]));
        assert!(!looks_like_pixel_art(&gradient));
        let large = RgbaImage::from_fn(257, 2, |x, _| Rgba([(x % 2) as u8, 0, 0, 255]));
        assert!(!looks_like_pixel_art(&large));
    }
}
