//! Clipboard image formats. Pixel conversion stays in mory-tools; the app
//! shell only publishes these bytes to the Windows clipboard.

use std::io::Cursor;
use std::path::Path;

use image::ImageFormat;
use mory_core::{MoryError, MoryResult};

use crate::imageio;

/// The PNG registered clipboard format and a 32-bit bottom-up CF_DIB.
pub fn formats_from_path(path: &Path) -> MoryResult<(Vec<u8>, Vec<u8>)> {
    let image = imageio::load_oriented(path)?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).map_err(imageio::img_err)?;
    let png = png.into_inner();
    let dib = png_to_dib(&png)?;
    Ok((png, dib))
}

/// Saves RGBA pixels received from the OS clipboard into staging as PNG.
pub fn save_rgba(path: &Path, width: u32, height: u32, bytes: Vec<u8>) -> MoryResult<()> {
    let image = image::RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| MoryError::Image("clipboard image has an unexpected size".into()))?;
    image.save_with_format(path, ImageFormat::Png).map_err(imageio::img_err)
}

/// Converts PNG bytes into BITMAPINFOHEADER followed by bottom-up BGRA pixels.
pub fn png_to_dib(png: &[u8]) -> MoryResult<Vec<u8>> {
    let rgba =
        image::load_from_memory_with_format(png, ImageFormat::Png).map_err(imageio::img_err)?.to_rgba8();
    let width = i32::try_from(rgba.width()).map_err(|_| MoryError::Image("image too wide for DIB".into()))?;
    let height =
        i32::try_from(rgba.height()).map_err(|_| MoryError::Image("image too tall for DIB".into()))?;
    let pixels = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| MoryError::Image("image too large for DIB".into()))?;
    let size_image = u32::try_from(pixels).map_err(|_| MoryError::Image("image too large for DIB".into()))?;
    let mut dib = Vec::with_capacity(40 + pixels);
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&width.to_le_bytes());
    dib.extend_from_slice(&height.to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&size_image.to_le_bytes());
    dib.extend_from_slice(&[0; 16]); // resolution and palette fields
    for row in rgba.rows().rev() {
        for px in row {
            dib.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    Ok(dib)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn dib_header_and_bottom_up_pixels() {
        let mut image = RgbaImage::new(1, 2);
        image.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        image.put_pixel(0, 1, Rgba([0, 0, 255, 128]));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let dib = png_to_dib(&png.into_inner()).unwrap();
        assert_eq!(dib.len(), 48);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        assert_eq!(&dib[40..44], &[255, 0, 0, 128]);
        assert_eq!(&dib[44..48], &[0, 0, 255, 255]);
    }

    #[test]
    fn saves_clipboard_rgba_as_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pasted.png");
        save_rgba(&path, 1, 1, vec![10, 20, 30, 40]).unwrap();
        assert_eq!(image::open(&path).unwrap().to_rgba8().get_pixel(0, 0), &Rgba([10, 20, 30, 40]));
        assert!(save_rgba(&path, 1, 1, vec![10, 20]).is_err());
    }
}
