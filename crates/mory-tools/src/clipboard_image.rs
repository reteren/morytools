//! Clipboard image formats. Pixel conversion stays in mory-tools; the app
//! shell only publishes these bytes to the Windows clipboard.

use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, RgbaImage};
use mory_core::{MoryError, MoryResult};

use crate::imageio;

/// What a picture is put on the clipboard as: the registered PNG format,
/// CF_DIBV5 (alpha for Photoshop) and a plain CF_DIB for older programs.
pub struct ClipboardImage {
    pub png: Vec<u8>,
    pub dib_v5: Vec<u8>,
    pub dib: Vec<u8>,
}

pub fn formats_from_path(path: &Path) -> MoryResult<ClipboardImage> {
    let image = imageio::load_oriented(path)?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).map_err(imageio::img_err)?;
    let png = png.into_inner();
    let rgba = image.to_rgba8();
    Ok(ClipboardImage { dib_v5: dib_v5(&rgba)?, dib: dib(&rgba)?, png })
}

/// A picture as straight RGBA, for clipboards that take raw pixels (macOS
/// through arboard): width, height and the bytes.
pub fn rgba_from_path(path: &Path) -> MoryResult<(u32, u32, Vec<u8>)> {
    let rgba = imageio::load_oriented(path)?.to_rgba8();
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// The largest side of the picture under the pointer while a result is
/// dragged out, in points.
pub const DRAG_PREVIEW: u32 = 96;

/// PNG shown under the pointer while a file is dragged out (macOS): the
/// picture itself, scaled down to `DRAG_PREVIEW`, or a plain tile for video,
/// audio and anything that does not decode. Never fails.
pub fn drag_preview_png(path: &Path) -> Vec<u8> {
    let image = match imageio::load_oriented(path) {
        Ok(image) if image.width() > 0 && image.height() > 0 => {
            image.thumbnail(DRAG_PREVIEW, DRAG_PREVIEW).to_rgba8()
        }
        _ => RgbaImage::from_pixel(DRAG_PREVIEW / 2, DRAG_PREVIEW / 2, image::Rgba([128, 128, 128, 160])),
    };
    let mut png = Cursor::new(Vec::new());
    // Writing a small RGBA PNG into memory cannot fail.
    let _ = image.write_to(&mut png, ImageFormat::Png);
    png.into_inner()
}

/// Saves RGBA pixels received from the OS clipboard into staging as PNG.
pub fn save_rgba(path: &Path, width: u32, height: u32, bytes: Vec<u8>) -> MoryResult<()> {
    let image = image::RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| MoryError::Image("clipboard image has an unexpected size".into()))?;
    image.save_with_format(path, ImageFormat::Png).map_err(imageio::img_err)
}

/// Saves a GDI screen grab (top-down BGRA, alpha undefined) as an opaque PNG.
pub fn save_bgra_screen(path: &Path, width: u32, height: u32, mut bytes: Vec<u8>) -> MoryResult<()> {
    for px in bytes.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }
    save_rgba(path, width, height, bytes)
}

/// Width, height and pixel byte count of a 32-bit DIB.
fn dib_size(rgba: &RgbaImage) -> MoryResult<(i32, i32, u32)> {
    let too_big = || MoryError::Image("image too large for DIB".into());
    let width = i32::try_from(rgba.width()).map_err(|_| too_big())?;
    let height = i32::try_from(rgba.height()).map_err(|_| too_big())?;
    let bytes = rgba.width().checked_mul(rgba.height()).and_then(|n| n.checked_mul(4)).ok_or_else(too_big)?;
    Ok((width, height, bytes))
}

/// Bottom-up BGRA rows, straight (not premultiplied) alpha.
fn push_pixels(dib: &mut Vec<u8>, rgba: &RgbaImage) {
    for row in rgba.rows().rev() {
        for px in row {
            dib.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
}

const MASKS: [u32; 4] = [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000];

/// BITMAPV5HEADER (BI_BITFIELDS) and bottom-up BGRA pixels, with the three
/// colour masks repeated after the header as for a BITMAPINFOHEADER.
/// Photoshop 2025 pastes this with its alpha; without the repeated masks,
/// or as BI_RGB, top-down or bottom-up, it pastes black where the picture
/// is transparent (measured, D-042). Other readers take the masks from the
/// header and the pixels after the color table.
pub fn dib_v5(rgba: &RgbaImage) -> MoryResult<Vec<u8>> {
    let (width, height, size_image) = dib_size(rgba)?;
    let mut dib = Vec::with_capacity(136 + size_image as usize);
    dib.extend_from_slice(&124u32.to_le_bytes());
    dib.extend_from_slice(&width.to_le_bytes());
    dib.extend_from_slice(&height.to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
    dib.extend_from_slice(&size_image.to_le_bytes());
    dib.extend_from_slice(&[0; 16]); // resolution and palette fields
    for mask in MASKS {
        dib.extend_from_slice(&mask.to_le_bytes());
    }
    dib.extend_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB
    dib.extend_from_slice(&[0; 48]); // endpoints and gamma
    dib.extend_from_slice(&4u32.to_le_bytes()); // LCS_GM_IMAGES
    dib.extend_from_slice(&[0; 12]); // profile and reserved
    debug_assert_eq!(dib.len(), 124);
    for mask in &MASKS[..3] {
        dib.extend_from_slice(&mask.to_le_bytes());
    }
    push_pixels(&mut dib, rgba);
    Ok(dib)
}

/// A plain CF_DIB (BITMAPINFOHEADER, 32-bit BI_RGB, bottom-up). Given
/// explicitly so Windows does not derive one from the DIBV5 above.
pub fn dib(rgba: &RgbaImage) -> MoryResult<Vec<u8>> {
    let (width, height, size_image) = dib_size(rgba)?;
    let mut dib = Vec::with_capacity(40 + size_image as usize);
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&width.to_le_bytes());
    dib.extend_from_slice(&height.to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&size_image.to_le_bytes());
    dib.extend_from_slice(&[0; 16]); // resolution and palette fields
    push_pixels(&mut dib, rgba);
    Ok(dib)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn sample() -> RgbaImage {
        let mut image = RgbaImage::new(1, 2);
        image.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        image.put_pixel(0, 1, Rgba([0, 0, 255, 128]));
        image
    }

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn dib_v5_masks_twice_and_bottom_up_pixels() {
        let dib = dib_v5(&sample()).unwrap();
        assert_eq!(dib.len(), 124 + 12 + 8);
        assert_eq!(u32_at(&dib, 0), 124);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        assert_eq!(u32_at(&dib, 16), 3);
        assert_eq!(u32_at(&dib, 20), 8);
        assert_eq!([u32_at(&dib, 40), u32_at(&dib, 44), u32_at(&dib, 48), u32_at(&dib, 52)], MASKS);
        assert_eq!(u32_at(&dib, 56), 0x7352_4742);
        assert_eq!(u32_at(&dib, 108), 4);
        // The masks again after the header, then the bottom row first.
        assert_eq!([u32_at(&dib, 124), u32_at(&dib, 128), u32_at(&dib, 132)], [MASKS[0], MASKS[1], MASKS[2]]);
        assert_eq!(&dib[136..140], &[255, 0, 0, 128]);
        assert_eq!(&dib[140..144], &[0, 0, 255, 255]);
    }

    #[test]
    fn plain_dib_for_older_programs() {
        let dib = dib(&sample()).unwrap();
        assert_eq!(dib.len(), 40 + 8);
        assert_eq!(u32_at(&dib, 0), 40);
        assert_eq!(u32_at(&dib, 16), 0);
        assert_eq!(&dib[40..44], &[255, 0, 0, 128]);
    }

    #[test]
    fn saves_clipboard_rgba_as_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pasted.png");
        save_rgba(&path, 1, 1, vec![10, 20, 30, 40]).unwrap();
        assert_eq!(image::open(&path).unwrap().to_rgba8().get_pixel(0, 0), &Rgba([10, 20, 30, 40]));
        assert!(save_rgba(&path, 1, 1, vec![10, 20]).is_err());
    }

    #[test]
    fn drag_preview_is_small_or_a_tile() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.png");
        RgbaImage::new(400, 100).save(&big).unwrap();
        let shown = image::load_from_memory(&drag_preview_png(&big)).unwrap();
        assert_eq!((shown.width(), shown.height()), (DRAG_PREVIEW, DRAG_PREVIEW / 4));
        let video = dir.path().join("clip.mp4");
        std::fs::write(&video, b"not a picture").unwrap();
        let tile = image::load_from_memory(&drag_preview_png(&video)).unwrap();
        assert_eq!(tile.width(), DRAG_PREVIEW / 2);
    }
}
