//! Pictures for the agent to look at: a file scaled to a readable size,
//! transparency on a checkerboard, pixel art enlarged with nearest neighbour
//! and an optional pixel grid so coordinates can be counted.

use std::io::Cursor;
use std::path::Path;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

use crate::util::{bad, parse_hex, ToolError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backdrop {
    Checker,
    None,
    Solid([u8; 3]),
}

impl Backdrop {
    pub fn parse(s: Option<&str>) -> Result<Self, ToolError> {
        Ok(match s.map(str::to_ascii_lowercase).as_deref() {
            None | Some("checker") => Backdrop::Checker,
            Some("none") | Some("transparent") => Backdrop::None,
            Some("white") => Backdrop::Solid([255; 3]),
            Some("black") => Backdrop::Solid([0; 3]),
            Some(other) => Backdrop::Solid(parse_hex(other)?),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Longest side of the picture sent back, px.
    pub max: u32,
    pub backdrop: Backdrop,
    /// Lines between source pixels (only when each is drawn ≥ 6 px wide).
    pub grid: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { max: 512, backdrop: Backdrop::Checker, grid: false }
    }
}

pub struct Shown {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Display px per source px (> 1 when enlarged).
    pub scale: f32,
}

pub fn file(path: &Path, o: Options) -> Result<Shown, ToolError> {
    let img = mory_tools::imageio::load_oriented(path)?;
    Ok(image(&img.to_rgba8(), o))
}

pub fn image(src: &RgbaImage, o: Options) -> Shown {
    let max = o.max.clamp(64, 2048);
    let (w, h) = src.dimensions();
    let side = w.max(h).max(1);
    let (img, scale) = if side * 2 <= max {
        // Small (pixel art): whole-number enlargement, crisp.
        let k = (max / side).max(1);
        (image::imageops::resize(src, w * k, h * k, FilterType::Nearest), k as f32)
    } else if side > max {
        let s = max as f32 / side as f32;
        let (nw, nh) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
        (image::imageops::resize(src, nw, nh, FilterType::CatmullRom), s)
    } else {
        (src.clone(), 1.0)
    };
    let mut out = backdrop(&img, o.backdrop);
    if o.grid && scale >= 6.0 {
        draw_grid(&mut out, scale as u32);
    }
    let (width, height) = out.dimensions();
    Shown { png: encode(&out), width, height, scale }
}

fn backdrop(img: &RgbaImage, b: Backdrop) -> RgbaImage {
    let base = |x: u32, y: u32| -> Option<[u8; 3]> {
        match b {
            Backdrop::None => None,
            Backdrop::Solid(c) => Some(c),
            Backdrop::Checker => {
                Some(if ((x / 8) + (y / 8)).is_multiple_of(2) { [204, 204, 204] } else { [255; 3] })
            }
        }
    };
    RgbaImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y);
        match base(x, y) {
            None => *p,
            Some(bg) => {
                let a = u32::from(p[3]);
                let mix = |c: usize| ((u32::from(p[c]) * a + u32::from(bg[c]) * (255 - a)) / 255) as u8;
                Rgba([mix(0), mix(1), mix(2), 255])
            }
        }
    })
}

/// Thin lines between pixels, a darker one every 8 source pixels.
fn draw_grid(img: &mut RgbaImage, k: u32) {
    let (w, h) = img.dimensions();
    let shade = |p: &mut Rgba<u8>, strength: u32| {
        for c in 0..3 {
            p[c] = (u32::from(p[c]) * (255 - strength) / 255) as u8;
        }
    };
    for y in 0..h {
        for x in 0..w {
            let on_x = x.is_multiple_of(k);
            let on_y = y.is_multiple_of(k);
            if !on_x && !on_y {
                continue;
            }
            let major = (on_x && (x / k).is_multiple_of(8)) || (on_y && (y / k).is_multiple_of(8));
            shade(img.get_pixel_mut(x, y), if major { 110 } else { 45 });
        }
    }
}

pub fn encode(img: &RgbaImage) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    let _ = DynamicImage::ImageRgba8(img.clone()).write_to(&mut buf, ImageFormat::Png);
    buf.into_inner()
}

/// Several pictures side by side in one sheet (each fitted into a `cell`²
/// tile, separated by `gap` px of mid grey), for comparing variants.
pub fn sheet(images: &[RgbaImage], cell: u32, columns: u32) -> Result<RgbaImage, ToolError> {
    if images.is_empty() {
        return Err(bad("nothing to show"));
    }
    let gap = 6;
    let cols = columns.clamp(1, images.len() as u32);
    let rows = (images.len() as u32).div_ceil(cols);
    let mut out = RgbaImage::from_pixel(
        cols * cell + (cols + 1) * gap,
        rows * cell + (rows + 1) * gap,
        Rgba([96, 96, 96, 255]),
    );
    for (i, img) in images.iter().enumerate() {
        let shown = image(img, Options { max: cell, backdrop: Backdrop::Checker, grid: false });
        let tile = image::load_from_memory(&shown.png).map_err(|e| bad(e.to_string()))?.to_rgba8();
        let (c, r) = (i as u32 % cols, i as u32 / cols);
        let x = gap + c * (cell + gap) + (cell - tile.width().min(cell)) / 2;
        let y = gap + r * (cell + gap) + (cell - tile.height().min(cell)) / 2;
        image::imageops::overlay(&mut out, &tile, i64::from(x), i64::from(y));
        label(&mut out, gap + c * (cell + gap) + 3, gap + r * (cell + gap) + 3, i + 1);
    }
    Ok(out)
}

/// 3×5 digits, one row per `u8` (bits 2..0 = left..right).
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

/// The tile's number, white on a dark plate, at (x, y).
fn label(img: &mut RgbaImage, x: u32, y: u32, n: usize) {
    const K: u32 = 3;
    let text = n.to_string();
    let (w, h) = (text.len() as u32 * 4 * K + K, 7 * K);
    for py in y..(y + h).min(img.height()) {
        for px in x..(x + w).min(img.width()) {
            img.put_pixel(px, py, Rgba([20, 20, 20, 255]));
        }
    }
    for (i, ch) in text.bytes().enumerate() {
        let glyph = DIGITS[(ch - b'0') as usize];
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if bits & (4 >> col) == 0 {
                    continue;
                }
                let (gx, gy) = (x + K + (i as u32 * 4 + col) * K, y + K + row as u32 * K);
                for dy in 0..K {
                    for dx in 0..K {
                        if gx + dx < img.width() && gy + dy < img.height() {
                            img.put_pixel(gx + dx, gy + dy, Rgba([255, 255, 255, 255]));
                        }
                    }
                }
            }
        }
    }
}
