//! Clipboard image formats. Pixel conversion stays in mory-tools; the app
//! shell only publishes these bytes to the Windows clipboard.

use std::io::Cursor;
use std::path::Path;

use image::ImageFormat;
use mory_core::{MoryError, MoryResult};

use crate::imageio;

/// The PNG registered clipboard format and a 32-bit bottom-up CF_DIBV5.
pub fn formats_from_path(path: &Path) -> MoryResult<(Vec<u8>, Vec<u8>)> {
    let image = imageio::load_oriented(path)?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).map_err(imageio::img_err)?;
    let png = png.into_inner();
    let dib = png_to_dib_v5(&png)?;
    Ok((png, dib))
}

/// Saves RGBA pixels received from the OS clipboard into staging as PNG.
pub fn save_rgba(path: &Path, width: u32, height: u32, bytes: Vec<u8>) -> MoryResult<()> {
    let image = image::RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| MoryError::Image("clipboard image has an unexpected size".into()))?;
    image.save_with_format(path, ImageFormat::Png).map_err(imageio::img_err)
}

/// Saves a GDI screen grab (top-down BGRA, alpha undefined) as an opaque PNG.
pub fn save_bgra_screen(path: &Path, width: u32, height: u32, mut bytes: Vec<u8>) -> MoryResult<()> {
    for px in bytes.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    save_rgba(path, width, height, bytes)
}

/// Converts PNG bytes into BITMAPV5HEADER followed by bottom-up BGRA pixels.
pub fn png_to_dib_v5(png: &[u8]) -> MoryResult<Vec<u8>> {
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
    let mut dib = Vec::with_capacity(124 + pixels);
    dib.extend_from_slice(&124u32.to_le_bytes());
    dib.extend_from_slice(&width.to_le_bytes());
    dib.extend_from_slice(&height.to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
    dib.extend_from_slice(&size_image.to_le_bytes());
    dib.extend_from_slice(&[0; 16]); // resolution and palette fields
    dib.extend_from_slice(&0x00ff_0000u32.to_le_bytes()); // red mask
    dib.extend_from_slice(&0x0000_ff00u32.to_le_bytes()); // green mask
    dib.extend_from_slice(&0x0000_00ffu32.to_le_bytes()); // blue mask
    dib.extend_from_slice(&0xff00_0000u32.to_le_bytes()); // alpha mask
    dib.extend_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB
    dib.extend_from_slice(&[0; 48]); // endpoints and gamma
    dib.extend_from_slice(&4u32.to_le_bytes()); // LCS_GM_IMAGES
    dib.extend_from_slice(&[0; 12]); // profile and reserved
    debug_assert_eq!(dib.len(), 124);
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
    fn dib_v5_header_alpha_mask_and_bottom_up_pixels() {
        let mut image = RgbaImage::new(1, 2);
        image.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        image.put_pixel(0, 1, Rgba([0, 0, 255, 128]));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let dib = png_to_dib_v5(&png.into_inner()).unwrap();
        assert_eq!(dib.len(), 132);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 124);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        assert_eq!(u32::from_le_bytes(dib[16..20].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(dib[20..24].try_into().unwrap()), 8);
        assert_eq!(u32::from_le_bytes(dib[40..44].try_into().unwrap()), 0x00ff_0000);
        assert_eq!(u32::from_le_bytes(dib[44..48].try_into().unwrap()), 0x0000_ff00);
        assert_eq!(u32::from_le_bytes(dib[48..52].try_into().unwrap()), 0x0000_00ff);
        assert_eq!(u32::from_le_bytes(dib[52..56].try_into().unwrap()), 0xff00_0000);
        assert_eq!(u32::from_le_bytes(dib[56..60].try_into().unwrap()), 0x7352_4742);
        assert_eq!(u32::from_le_bytes(dib[108..112].try_into().unwrap()), 4);
        assert_eq!(&dib[124..128], &[255, 0, 0, 128]);
        assert_eq!(&dib[128..132], &[0, 0, 255, 255]);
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
