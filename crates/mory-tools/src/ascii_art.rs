//! Text Styler's ASCII tab (docs/tools/text-styler.md): a picture turned into
//! characters, as text (`.txt`), a web page (`.html`) or a picture (`.png`).
//!
//! The picture is cut into cells as large as one character of the chosen
//! font. A cell gets the character whose ink is as dense as the cell is
//! bright (`Brightness`), the one that looks most like the cell (`Shape`), or
//! a Braille pattern of 2 × 4 dots (`Braille`). Densities and shapes are
//! measured on the characters as the font draws them, so any set works in any
//! order.

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::{imageops, ImageEncoder, Rgba, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use rayon::prelude::*;
use resvg::usvg::fontdb;
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};

use crate::{imageio, text_styler};

pub const MIN_COLUMNS: u32 = 8;
pub const MAX_COLUMNS: u32 = 1000;
const MAX_ROWS: u32 = 2000;
/// Different characters in one set.
const MAX_CHARS: usize = 512;
/// The largest picture: side and area, pixels.
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 120_000_000;
/// The source is kept no larger than this: 1000 columns need no more.
const SOURCE_SIDE: u32 = 2400;
/// A cell in the shape match, samples.
const GX: usize = 6;
const GY: usize = 10;
/// Lines drawn along the edges.
const EDGE_CHARS: [char; 4] = ['|', '-', '/', '\\'];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AsciiMatch {
    /// By density alone. The app no longer offers it (D-113): Shape does the
    /// same on flat places and keeps the outlines.
    Brightness,
    #[default]
    Shape,
    Braille,
    /// The characters of `text` one after another wherever the picture has
    /// ink, the rest empty: a picture written in words.
    Text,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AsciiColor {
    /// `color` for every character.
    #[default]
    One,
    /// Every character in the colour of its place in the picture.
    Picture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AsciiParams {
    /// Characters across, 8–1000, when `size` is 0.
    pub columns: u32,
    /// The picture's longer side, pixels: the columns follow from it and the
    /// font size. 0: `columns` as given.
    pub size: u32,
    pub font: String,
    pub bold: bool,
    /// The characters to draw with, in any order.
    pub chars: String,
    /// Leave empty places empty even when `chars` has no space.
    pub spaces: bool,
    #[serde(rename = "match")]
    pub matching: AsciiMatch,
    /// −100–100.
    pub brightness: i32,
    /// −100–100.
    pub contrast: i32,
    pub invert: bool,
    /// Not with `Shape`.
    pub dither: bool,
    /// 0–100: how readily lines are drawn along edges. Not with `Braille`.
    pub edges: u32,
    /// Pixels, 4–96.
    pub font_size: u32,
    /// 1: as the font has it; 0.5–2.
    pub line_height: f32,
    /// Added between characters, in font sizes; −0.3–1.
    pub letter_spacing: f32,
    /// Around the picture, in font sizes; 0–4.
    pub margin: f32,
    pub color_by: AsciiColor,
    pub color: [u8; 3],
    /// None: transparent.
    pub background: Option<[u8; 3]>,
    /// With `Text`: what to write; spaces and line breaks are left out.
    pub text: String,
    /// 0: off; 1–100: how unlike the colour at the edges a place must be to
    /// stay. The picture's own background, from its edges in, becomes empty.
    pub cutout: u32,
}

impl Default for AsciiParams {
    fn default() -> Self {
        Self {
            columns: 120,
            size: 0,
            font: "Consolas".into(),
            bold: false,
            chars: " .:-=+*#%@".into(),
            spaces: true,
            matching: AsciiMatch::Shape,
            brightness: 0,
            contrast: 0,
            invert: false,
            dither: false,
            edges: 0,
            font_size: 12,
            line_height: 1.0,
            letter_spacing: 0.0,
            margin: 0.0,
            color_by: AsciiColor::One,
            color: [255, 255, 255],
            background: None,
            text: String::new(),
            cutout: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsciiArt {
    pub text: String,
    pub columns: u32,
    pub rows: u32,
    /// The PNG's size.
    pub width: u32,
    pub height: u32,
    /// The font size drawn with: smaller than asked when the PNG would pass
    /// `MAX_SIDE` or `MAX_PIXELS` at the size asked.
    pub font_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AsciiFont {
    pub family: String,
    /// Every character as wide as any other: copied text keeps its columns.
    pub mono: bool,
}

/// The installed families, the monospaced ones first.
pub fn fonts() -> Vec<AsciiFont> {
    let db = text_styler::system_fonts();
    let mut families = std::collections::BTreeMap::<String, bool>::new();
    for face in db.faces() {
        if let Some((name, _)) = face.families.first() {
            // Hidden system families (macOS) and vertical ones (Windows).
            if !name.starts_with(['.', '@']) {
                *families.entry(name.clone()).or_default() |= face.monospaced;
            }
        }
    }
    let mut out: Vec<_> = families.into_iter().map(|(family, mono)| AsciiFont { family, mono }).collect();
    out.sort_by_key(|f| (!f.mono, f.family.to_lowercase()));
    out
}

// ---- the source -----------------------------------------------------------------------------

struct Source {
    path: PathBuf,
    stamp: (u64, Option<SystemTime>),
    /// Premultiplied, so transparent pixels do not bleed into averages.
    image: Arc<RgbaImage>,
    /// The picture's own size, before it was made smaller.
    size: (u32, u32),
}

/// The last picture: the settings change far more often than it does.
static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

fn source(path: &Path) -> MoryResult<(Arc<RgbaImage>, (u32, u32))> {
    let meta = fs::metadata(path)?;
    let stamp = (meta.len(), meta.modified().ok());
    if let Some(s) = SOURCE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if s.path == path && s.stamp == stamp {
            return Ok((s.image.clone(), s.size));
        }
    }
    let mut image = imageio::load_oriented(path)?.to_rgba8();
    let size = image.dimensions();
    for px in image.pixels_mut() {
        let a = u16::from(px[3]);
        for c in &mut px.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    let longest = size.0.max(size.1);
    if longest > SOURCE_SIDE {
        let k = f64::from(SOURCE_SIDE) / f64::from(longest);
        let side = |v: u32| ((f64::from(v) * k).round() as u32).max(1);
        image = imageops::thumbnail(&image, side(size.0), side(size.1));
    }
    let image = Arc::new(image);
    *SOURCE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Source { path: path.to_path_buf(), stamp, image: image.clone(), size });
    Ok((image, size))
}

// ---- the characters -------------------------------------------------------------------------

struct Face {
    family: String,
    /// In font sizes; `descent` is positive.
    ascent: f32,
    descent: f32,
    advance: f32,
}

/// The chosen family, or a monospaced one when it is not installed.
fn face(p: &AsciiParams, chars: &[char]) -> MoryResult<Face> {
    let db = text_styler::system_fonts();
    let weight = if p.bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL };
    let find = |family: &str| {
        let families = [fontdb::Family::Name(family)];
        db.query(&fontdb::Query { families: &families, weight, ..Default::default() })
    };
    let id = [p.font.as_str(), "Consolas", "Menlo", "DejaVu Sans Mono", "Courier New"]
        .into_iter()
        .find_map(find)
        .or_else(|| db.faces().find(|f| f.monospaced).map(|f| f.id))
        .ok_or_else(|| MoryError::Image("no font to draw with".into()))?;
    let family = db
        .face(id)
        .and_then(|f| f.families.first())
        .map(|f| f.0.clone())
        .ok_or_else(|| MoryError::Image("the font has no name".into()))?;
    let measured = db.with_face_data(id, |data, index| {
        let font = FontRef::from_index(data, index).ok()?;
        let size = Size::new(1.0);
        let m = font.metrics(size, LocationRef::default());
        let widths = font.glyph_metrics(size, LocationRef::default());
        let map = font.charmap();
        let advance = chars
            .iter()
            .filter(|c| **c != ' ')
            .filter_map(|c| widths.advance_width(map.map(*c)?))
            .fold(0.0f32, f32::max);
        Some((m.ascent, m.descent.abs(), advance))
    });
    let (ascent, descent, advance) =
        measured.flatten().ok_or_else(|| MoryError::Image(format!("the font {family} cannot be read")))?;
    let (ascent, descent) = if ascent + descent > 0.2 { (ascent, descent) } else { (0.9, 0.25) };
    Ok(Face { family, ascent, descent, advance: if advance > 0.05 { advance } else { 0.6 } })
}

/// Characters across and down, the border and the picture's size, pixels.
#[derive(Clone, Copy)]
struct Grid {
    columns: u32,
    rows: u32,
    border: u32,
    width: u32,
    height: u32,
}

/// The cell in pixels.
#[derive(Clone, Copy)]
struct Cell {
    w: u32,
    h: u32,
    /// Around it, for strokes that leave the cell.
    pad: u32,
}

struct Glyph {
    ch: char,
    /// Coverage over the cell and its pad.
    mask: Vec<u8>,
    /// Ink in the cell, 0–1.
    ink: f32,
    grid: [f32; GX * GY],
}

impl Glyph {
    fn new(ch: char, mask: Vec<u8>, cell: Cell) -> Self {
        let stride = (cell.w + 2 * cell.pad) as usize;
        let (w, h, pad) = (cell.w as usize, cell.h as usize, cell.pad as usize);
        let mut sum = 0u64;
        for y in 0..h {
            let row = (y + pad) * stride + pad;
            sum += mask[row..row + w].iter().map(|v| u64::from(*v)).sum::<u64>();
        }
        let mut grid = [0.0; GX * GY];
        for (i, v) in grid.iter_mut().enumerate() {
            let (gx, gy) = (i % GX, i / GX);
            let (x0, y0) = (gx * w / GX, gy * h / GY);
            let (x1, y1) = (((gx + 1) * w / GX).max(x0 + 1), ((gy + 1) * h / GY).max(y0 + 1));
            let mut total = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    total += u32::from(mask[(y + pad) * stride + pad + x]);
                }
            }
            *v = total as f32 / (255 * (x1 - x0) * (y1 - y0)) as f32;
        }
        Self { ch, mask, ink: sum as f32 / (255 * w * h) as f32, grid }
    }
}

/// The set as it is used: once each, only what takes a place of its own.
fn charset(p: &AsciiParams) -> MoryResult<Vec<char>> {
    let mut out: Vec<char> = Vec::new();
    let usable = |c: &char| !c.is_control() && (*c == ' ' || !c.is_whitespace()) && !zero_width(*c);
    for c in p.chars.chars().filter(usable) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    if !out.iter().any(|c| *c != ' ') {
        return Err(MoryError::InvalidParams("there are no characters to draw with".into()));
    }
    if out.len() > MAX_CHARS {
        return Err(MoryError::InvalidParams(format!("at most {MAX_CHARS} different characters")));
    }
    if p.spaces && !out.contains(&' ') {
        out.push(' ');
    }
    Ok(out)
}

/// With `Text` and no dithering: the tone from which a place gets a character.
const TEXT_INK: f32 = 0.25;

/// With `Text`: the characters to write, in order.
fn sequence(p: &AsciiParams) -> MoryResult<Vec<char>> {
    let out: Vec<char> =
        p.text.chars().filter(|c| !c.is_control() && !c.is_whitespace() && !zero_width(*c)).collect();
    if out.is_empty() {
        return Err(MoryError::InvalidParams("there is no text to draw with".into()));
    }
    Ok(out)
}

/// The picture with its background taken out: every place that is joined to
/// the edge through places of about the edge colour becomes transparent.
/// `image` is premultiplied, as `source` keeps it.
fn cut_background(image: &RgbaImage, cutout: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let edge: Vec<&Rgba<u8>> = (0..w)
        .flat_map(|x| [(x, 0), (x, h - 1)])
        .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]))
        .map(|(x, y)| image.get_pixel(x, y))
        .filter(|px| px[3] > 0)
        .collect();
    if edge.is_empty() {
        return image.clone();
    }
    // The edge colour: the middle value of every channel.
    let bg: [u8; 4] = std::array::from_fn(|c| {
        let mut v: Vec<u8> = edge.iter().map(|px| px[c]).collect();
        v.sort_unstable();
        v[v.len() / 2]
    });
    let tolerance = (cutout.min(100) as f32 / 100.0 * 0.5 * 255.0) as i32;
    let near =
        |px: &Rgba<u8>| px.0.iter().zip(bg).all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= tolerance);
    let mut out = image.clone();
    let mut seen = vec![false; (w * h) as usize];
    let mut stack: Vec<(u32, u32)> = Vec::new();
    for x in 0..w {
        stack.extend([(x, 0), (x, h - 1)]);
    }
    for y in 0..h {
        stack.extend([(0, y), (w - 1, y)]);
    }
    while let Some((x, y)) = stack.pop() {
        let i = (y * w + x) as usize;
        if seen[i] {
            continue;
        }
        seen[i] = true;
        let px = image.get_pixel(x, y);
        if px[3] > 0 && !near(px) {
            continue;
        }
        out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
        if x > 0 {
            stack.push((x - 1, y));
        }
        if x + 1 < w {
            stack.push((x + 1, y));
        }
        if y > 0 {
            stack.push((x, y - 1));
        }
        if y + 1 < h {
            stack.push((x, y + 1));
        }
    }
    out
}

fn zero_width(c: char) -> bool {
    matches!(c as u32, 0xAD | 0x300..=0x36F | 0x483..=0x489 | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F
        | 0xFE20..=0xFE2F | 0xFEFF | 0xE0000..=0xE0FFF)
}

/// Every character drawn in the middle of its cell. A character the font does
/// not have comes from another font, as in the app's text.
fn glyphs(chars: &[char], face: &Face, p: &AsciiParams, size: f32, cell: Cell) -> MoryResult<Vec<Glyph>> {
    let (tw, th) = (cell.w + 2 * cell.pad, cell.h + 2 * cell.pad);
    let across = (4096 / tw).clamp(1, 32);
    let down = (chars.len() as u32).div_ceil(across);
    let baseline = (cell.h as f32 - (face.ascent + face.descent) * size) / 2.0 + face.ascent * size;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\"><g font-family=\"'{}', {}\" \
         font-size=\"{size}\" font-weight=\"{}\" text-anchor=\"middle\" fill=\"#fff\">",
        across * tw,
        down * th,
        text_styler::xml_escape(&face.family.replace(['"', '\''], "")),
        text_styler::FONTS,
        if p.bold { 700 } else { 400 },
    );
    for (i, c) in chars.iter().enumerate().filter(|(_, c)| **c != ' ') {
        let (x, y) = (i as u32 % across * tw, i as u32 / across * th);
        svg.push_str(&format!(
            "<text x=\"{}\" y=\"{}\">{}</text>",
            x as f32 + tw as f32 / 2.0,
            (y + cell.pad) as f32 + baseline,
            text_styler::xml_escape(&c.to_string()),
        ));
    }
    svg.push_str("</g></svg>");
    let options = usvg::Options { fontdb: text_styler::system_fonts(), ..Default::default() };
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|e| MoryError::Image(format!("text: {e}")))?;
    let mut sheet = tiny_skia::Pixmap::new(across * tw, down * th)
        .ok_or_else(|| MoryError::Image("text: empty picture".into()))?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut sheet.as_mut());
    let (data, stride) = (sheet.data(), (across * tw) as usize);
    Ok(chars
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (x, y) = ((i as u32 % across * tw) as usize, (i as u32 / across * th) as usize);
            let mut mask = Vec::with_capacity((tw * th) as usize);
            for row in y..y + th as usize {
                let at = (row * stride + x) * 4;
                mask.extend(data[at..at + tw as usize * 4].iter().skip(3).step_by(4));
            }
            Glyph::new(*c, mask, cell)
        })
        .collect())
}

/// The bit of a Braille dot by its column and row.
const BRAILLE: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

/// All 256 patterns, drawn as dots: no font is needed and they always line up.
fn braille_glyphs(cell: Cell) -> Vec<Glyph> {
    let (w, h) = (cell.w as f32, cell.h as f32);
    let radius = (w / 4.0).min(h / 8.0) * 0.8;
    let dot = |dx: usize, dy: usize| -> Vec<f32> {
        let (cx, cy) = ((dx as f32 + 0.5) * w / 2.0, (dy as f32 + 0.5) * h / 4.0);
        let mut out = Vec::with_capacity((cell.w * cell.h) as usize);
        for y in 0..cell.h {
            for x in 0..cell.w {
                let mut hits = 0;
                for s in 0..16 {
                    let sx = x as f32 + ((s % 4) as f32 + 0.5) / 4.0;
                    let sy = y as f32 + ((s / 4) as f32 + 0.5) / 4.0;
                    hits += u32::from((sx - cx).hypot(sy - cy) <= radius);
                }
                out.push(hits as f32 / 16.0);
            }
        }
        out
    };
    let dots: Vec<(u8, Vec<f32>)> = (0..8).map(|i| (BRAILLE[i / 4][i % 4], dot(i / 4, i % 4))).collect();
    (0..=255u8)
        .map(|bits| {
            let mut mask = vec![0.0f32; (cell.w * cell.h) as usize];
            for (_, d) in dots.iter().filter(|(bit, _)| bits & bit != 0) {
                for (m, v) in mask.iter_mut().zip(d) {
                    *m = (*m + v).min(1.0);
                }
            }
            let mask = mask.into_iter().map(|v| (v * 255.0).round() as u8).collect();
            Glyph::new(char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' '), mask, cell)
        })
        .collect()
}

// ---- matching -------------------------------------------------------------------------------

fn luminance(c: [u8; 3]) -> f32 {
    (0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])) / 255.0
}

/// Whether ink is brighter than what it is on: then more ink is a brighter place.
fn bright_ink(p: &AsciiParams) -> bool {
    match (p.color_by, p.background) {
        (AsciiColor::One, Some(bg)) => luminance(p.color) >= luminance(bg),
        (AsciiColor::One, None) => luminance(p.color) >= 0.5,
        (AsciiColor::Picture, Some(bg)) => luminance(bg) < 0.5,
        (AsciiColor::Picture, None) => true,
    }
}

/// How much ink every sample wants, 0–1, for a grid of `w` × `h` samples,
/// and whether the picture is there at all (not transparent).
///
/// Brightness and contrast act on the result as it is seen, after Invert:
/// more brightness is always a brighter result. Applied to the picture before
/// Invert they ran backwards with it on (author, 2026-12-02). Contrast spreads
/// the tones from the picture's own middle: around 0.5 a light picture went
/// blank.
fn wanted(image: &RgbaImage, w: u32, h: u32, p: &AsciiParams) -> (Vec<f32>, Vec<bool>) {
    let small = imageops::resize(image, w, h, imageops::FilterType::Triangle);
    let contrast = p.contrast.clamp(-100, 100) as f32 / 100.0;
    let gain = if contrast >= 0.0 { 1.0 + contrast * 3.0 } else { 1.0 + contrast };
    let lift = p.brightness.clamp(-100, 100) as f32 / 200.0;
    let bright = bright_ink(p);
    // The brightness every sample is seen with, and how opaque it is.
    let seen: Vec<(f32, f32)> = small
        .pixels()
        .map(|px| {
            if px[3] == 0 {
                return (0.0, 0.0);
            }
            let alpha = f32::from(px[3]) / 255.0;
            let tone = (luminance([px[0], px[1], px[2]]) / alpha).min(1.0);
            (if p.invert { 1.0 - tone } else { tone }, alpha)
        })
        .collect();
    let (sum, weight) = seen
        .iter()
        .fold((0.0f64, 0.0f64), |(s, n), (v, a)| (s + f64::from(*v) * f64::from(*a), n + f64::from(*a)));
    let middle = if weight > 0.0 { (sum / weight) as f32 } else { 0.5 };
    let ink = seen
        .iter()
        .map(|&(v, alpha)| {
            if alpha == 0.0 {
                return 0.0;
            }
            let v = ((v - middle) * gain + middle + lift).clamp(0.0, 1.0);
            (if bright { v } else { 1.0 - v }) * alpha
        })
        .collect();
    (ink, seen.iter().map(|(_, a)| *a > 0.0).collect())
}

/// Floyd–Steinberg: `pick` gives the level used for a value. Places that are
/// not `open` (transparent) stay at 0 and take no error, so no ink spills
/// into them.
fn diffuse(values: &mut [f32], open: &[bool], w: usize, mut pick: impl FnMut(usize, f32) -> f32) {
    let h = values.len() / w;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !open[i] {
                pick(i, 0.0);
                continue;
            }
            let error = values[i] - pick(i, values[i]);
            let mut push = |dx: isize, dy: usize, k: f32| {
                let nx = x as isize + dx;
                if nx < 0 || nx as usize >= w || y + dy >= h {
                    return;
                }
                let at = (y + dy) * w + nx as usize;
                if open[at] {
                    values[at] += error * k;
                }
            };
            push(1, 0, 7.0 / 16.0);
            push(-1, 1, 3.0 / 16.0);
            push(0, 1, 5.0 / 16.0);
            push(1, 1, 1.0 / 16.0);
        }
    }
}

/// Which character goes into every cell, by its density.
fn by_brightness(
    values: &mut [f32],
    open: &[bool],
    columns: usize,
    set: &[Glyph],
    dither: bool,
) -> Vec<usize> {
    let most = set.iter().map(|g| g.ink).fold(1e-6, f32::max);
    let mut levels: Vec<(f32, usize)> = set.iter().enumerate().map(|(i, g)| (g.ink / most, i)).collect();
    levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    let nearest = |v: f32| {
        let at = levels.partition_point(|l| l.0 < v).min(levels.len() - 1);
        match at.checked_sub(1) {
            Some(below) if v - levels[below].0 <= levels[at].0 - v => levels[below],
            _ => levels[at],
        }
    };
    let mut out = vec![0; values.len()];
    if dither {
        diffuse(values, open, columns, |i, v| {
            let (level, glyph) = nearest(v);
            out[i] = glyph;
            level
        });
    } else {
        for (o, v) in out.iter_mut().zip(values.iter()) {
            *o = nearest(*v).1;
        }
    }
    out
}

/// Which character looks most like every cell; `values` has GX × GY samples a cell.
fn by_shape(values: &[f32], columns: usize, set: &[Glyph], ctx: &JobContext) -> MoryResult<Vec<usize>> {
    let most = set.iter().map(|g| g.ink).fold(1e-6, f32::max);
    const N: f32 = (GX * GY) as f32;
    // Each character's density and its ink around the mean, scaled to length 1.
    let shapes: Vec<(f32, [f32; GX * GY])> = set
        .iter()
        .map(|g| {
            let mean = g.grid.iter().sum::<f32>() / N;
            let length = g.grid.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>().sqrt();
            (g.ink / most, g.grid.map(|v| if length > 1e-4 { (v - mean) / length } else { 0.0 }))
        })
        .collect();
    let empty = emptiest(set);
    let stride = columns * GX;
    let rows = values.len() / (stride * GY);
    let picked: Vec<MoryResult<Vec<usize>>> = (0..rows)
        .into_par_iter()
        .map(|row| {
            ctx.check()?;
            Ok((0..columns)
                .map(|col| {
                    let mut cell = [0.0f32; GX * GY];
                    for (i, v) in cell.iter_mut().enumerate() {
                        *v = values[(row * GY + i / GX) * stride + col * GX + i % GX];
                    }
                    let mean = cell.iter().sum::<f32>() / N;
                    if mean < 0.004 {
                        return empty;
                    }
                    // The likeness counts as far as there is something to see in
                    // the cell; a flat one goes by density.
                    let score = |(ink, shape): &(f32, [f32; GX * GY])| {
                        let alike: f32 = cell.iter().zip(shape).map(|(c, s)| (c - mean) * s).sum();
                        3.0 * (mean - ink) * (mean - ink) - alike / N.sqrt()
                    };
                    let mut best = (f32::MAX, 0);
                    for (i, s) in shapes.iter().enumerate() {
                        let v = score(s);
                        if v < best.0 {
                            best = (v, i);
                        }
                    }
                    best.1
                })
                .collect())
        })
        .collect();
    let mut out = Vec::with_capacity(rows * columns);
    for row in picked {
        out.extend(row?);
    }
    Ok(out)
}

fn emptiest(set: &[Glyph]) -> usize {
    set.iter().enumerate().min_by(|a, b| a.1.ink.total_cmp(&b.1.ink)).map_or(0, |(i, _)| i)
}

/// The line along an edge in every cell that has one (index into `EDGE_CHARS`).
fn edge_lines(values: &[f32], columns: usize, cell: Cell, strength: u32) -> Vec<Option<usize>> {
    let rows = values.len() / columns;
    let at = |x: isize, y: isize| {
        let x = x.clamp(0, columns as isize - 1) as usize;
        let y = y.clamp(0, rows as isize - 1) as usize;
        values[y * columns + x]
    };
    let threshold = 0.04 + 0.9 * (1.0 - strength.min(100) as f32 / 100.0).powf(1.5);
    // Cells are taller than wide: the same step down is a longer way.
    let squash = cell.w as f32 / cell.h as f32;
    (0..values.len())
        .map(|i| {
            let (x, y) = ((i % columns) as isize, (i / columns) as isize);
            let side = |dx: isize| at(x + dx, y - 1) + 2.0 * at(x + dx, y) + at(x + dx, y + 1);
            let line = |dy: isize| at(x - 1, y + dy) + 2.0 * at(x, y + dy) + at(x + 1, y + dy);
            let (gx, gy) = ((side(1) - side(-1)) / 4.0, (line(1) - line(-1)) / 4.0);
            if gx.hypot(gy) < threshold {
                return None;
            }
            // The edge runs across the gradient.
            let angle = (gy * squash).atan2(gx).to_degrees().rem_euclid(180.0);
            Some(match angle {
                a if !(22.5..157.5).contains(&a) => 0,
                a if a < 67.5 => 2,
                a if a < 112.5 => 1,
                _ => 3,
            })
        })
        .collect()
}

// ---- output ---------------------------------------------------------------------------------

fn within(v: f32, min: f32, max: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        default
    }
}

/// The picture at `input` as characters, written to `output` by its extension:
/// `.txt`, `.html` or `.png`.
pub fn run(input: &Path, output: &Path, p: &AsciiParams, ctx: &JobContext) -> MoryResult<AsciiArt> {
    let ext = media::extension(output);
    if !["png", "html", "txt"].contains(&ext.as_str()) {
        return Err(MoryError::Unsupported(ext));
    }
    make(input, Some((output, &ext)), p, ctx)
}

/// The same, without a file.
pub fn convert(input: &Path, p: &AsciiParams, ctx: &JobContext) -> MoryResult<AsciiArt> {
    make(input, None, p, ctx)
}

fn make(
    input: &Path,
    output: Option<(&Path, &str)>,
    p: &AsciiParams,
    ctx: &JobContext,
) -> MoryResult<AsciiArt> {
    let asked = p.font_size.clamp(4, 96);
    let line_height = within(p.line_height, 0.5, 2.0, 1.0);
    let spacing = within(p.letter_spacing, -0.3, 1.0, 0.0);
    let margin = within(p.margin, 0.0, 4.0, 0.0);
    let braille = p.matching == AsciiMatch::Braille;
    let pixels = |v: f32| (v.round() as u32).max(1);

    let (image, (iw, ih)) = source(input)?;
    let image = if p.cutout > 0 { Arc::new(cut_background(&image, p.cutout)) } else { image };
    ctx.check()?;

    let written = if p.matching == AsciiMatch::Text { Some(sequence(p)?) } else { None };
    let mut chars = match &written {
        _ if braille => Vec::new(),
        Some(seq) => {
            let mut out = vec![' '];
            for c in seq {
                if !out.contains(c) {
                    out.push(*c);
                }
            }
            if out.len() > MAX_CHARS {
                return Err(MoryError::InvalidParams(format!("at most {MAX_CHARS} different characters")));
            }
            out
        }
        None => charset(p)?,
    };
    let in_set = chars.len();
    if !braille && written.is_none() && p.edges > 0 {
        chars.extend(EDGE_CHARS);
    }
    let face = if braille { None } else { Some(face(p, &chars)?) };
    // Cells at a font size, and the columns, rows and picture they make.
    let layout = |font_size: u32| -> MoryResult<(Cell, Vec<Glyph>, Grid)> {
        let size = font_size as f32;
        let (cell, set) = match &face {
            None => {
                let cell = Cell {
                    w: pixels((0.5 + spacing) * size).max(2),
                    h: pixels(size * line_height).max(4),
                    pad: 0,
                };
                (cell, braille_glyphs(cell))
            }
            Some(face) => {
                let cell = Cell {
                    w: pixels((face.advance + spacing) * size),
                    h: pixels((face.ascent + face.descent) * line_height * size),
                    pad: pixels(size * 0.3),
                };
                (cell, glyphs(&chars, face, p, size, cell)?)
            }
        };
        let border = (margin * size).round() as u32;
        // With a picture size, as many characters as fit across its width:
        // the font size alone says how fine the result is (author, 2026-12-02).
        let columns = if p.size > 0 {
            let side = f64::from(p.size.clamp(64, MAX_SIDE).saturating_sub(2 * border));
            let across = side * (f64::from(iw) / f64::from(ih)).min(1.0);
            ((across / f64::from(cell.w)).floor() as u32).clamp(MIN_COLUMNS, MAX_COLUMNS)
        } else {
            p.columns.clamp(MIN_COLUMNS, MAX_COLUMNS)
        };
        let rows = f64::from(columns) * f64::from(ih) / f64::from(iw) * f64::from(cell.w) / f64::from(cell.h);
        let rows = (rows.round().max(1.0) as u32).min(MAX_ROWS);
        let (width, height) = (columns * cell.w + 2 * border, rows * cell.h + 2 * border);
        Ok((cell, set, Grid { columns, rows, border, width, height }))
    };
    let fits = |w: u32, h: u32| w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_PIXELS;

    let mut font_size = asked;
    let (mut cell, mut set, mut grid) = layout(font_size)?;
    // A picture too large to make is drawn with a smaller font: the columns,
    // and so the text, stay as asked (author, 2026-12-01: an error on every
    // change, with no hint which setting was too much).
    while matches!(output, Some((_, "png"))) && !fits(grid.width, grid.height) && font_size > 4 {
        let (w, h) = (f64::from(grid.width), f64::from(grid.height));
        let side = f64::from(MAX_SIDE);
        let scale = (side / w).min(side / h).min((MAX_PIXELS as f64 / (w * h)).sqrt());
        font_size = ((f64::from(font_size) * scale).floor() as u32).clamp(4, font_size - 1);
        (cell, set, grid) = layout(font_size)?;
        ctx.check()?;
    }
    let Grid { columns, rows, border, width, height } = grid;
    if matches!(output, Some((_, "png"))) && !fits(width, height) {
        return Err(MoryError::InvalidParams(format!(
            "the picture would be {width} × {height} px; make it smaller"
        )));
    }
    if !braille && set[..in_set].iter().all(|g| g.ink <= 0.0) {
        return Err(MoryError::Image("the characters draw nothing with the installed fonts".into()));
    }
    ctx.check()?;

    let cols = columns as usize;
    let mut picked = match p.matching {
        AsciiMatch::Brightness => {
            let (mut values, open) = wanted(&image, columns, rows, p);
            by_brightness(&mut values, &open, cols, &set[..in_set], p.dither)
        }
        AsciiMatch::Shape => {
            let (values, _) = wanted(&image, columns * GX as u32, rows * GY as u32, p);
            by_shape(&values, cols, &set[..in_set], ctx)?
        }
        AsciiMatch::Braille => {
            let (mut dots, open) = wanted(&image, columns * 2, rows * 4, p);
            let mut bits = vec![0usize; cols * rows as usize];
            let mut put = |i: usize, v: f32| {
                let on = v >= 0.5;
                if on {
                    let (x, y) = (i % (cols * 2), i / (cols * 2));
                    bits[y / 4 * cols + x / 2] |= usize::from(BRAILLE[x % 2][y % 4]);
                }
                f32::from(u8::from(on))
            };
            if p.dither {
                diffuse(&mut dots, &open, cols * 2, put);
            } else {
                for (i, v) in dots.iter().enumerate() {
                    put(i, *v);
                }
            }
            bits
        }
        AsciiMatch::Text => {
            let seq = written.as_deref().unwrap_or_default();
            let at: Vec<usize> = seq.iter().map(|c| chars.iter().position(|x| x == c).unwrap_or(0)).collect();
            let (mut values, open) = wanted(&image, columns, rows, p);
            let mut ink = vec![false; values.len()];
            if p.dither {
                diffuse(&mut values, &open, cols, |i, v| {
                    ink[i] = v >= 0.5;
                    f32::from(u8::from(ink[i]))
                });
            } else {
                // Only the dark places stay empty: at half tone a dim picture
                // came out blank (checked 2026-12-01 on a red disc, luma 0.39).
                for (o, v) in ink.iter_mut().zip(&values) {
                    *o = *v >= TEXT_INK;
                }
            }
            let mut next = 0;
            ink.iter()
                .map(|on| {
                    if !on {
                        return 0;
                    }
                    next += 1;
                    at[(next - 1) % at.len()]
                })
                .collect()
        }
    };
    if !braille && set.len() > in_set {
        let (values, _) = wanted(&image, columns, rows, p);
        for (place, line) in picked.iter_mut().zip(edge_lines(&values, cols, cell, p.edges)) {
            if let Some(line) = line {
                *place = in_set + line;
            }
        }
    }
    ctx.check()?;

    let colors: Option<Vec<[u8; 3]>> = (p.color_by == AsciiColor::Picture).then(|| {
        imageops::resize(image.as_ref(), columns, rows, imageops::FilterType::Triangle)
            .pixels()
            .map(|px| {
                let a = u32::from(px[3]).max(1);
                [px[0], px[1], px[2]].map(|c| (u32::from(c) * 255 / a).min(255) as u8)
            })
            .collect()
    });
    let art = Art { picked: &picked, set: &set, columns: cols, colors: colors.as_deref(), params: p };
    let text = art.text();
    match output {
        Some((output, "png")) => {
            let picture = art.draw(cell, (width, height), border, ctx)?;
            let file = BufWriter::new(fs::File::create(output)?);
            PngEncoder::new_with_quality(file, CompressionType::Fast, PngFilter::Sub)
                .write_image(&picture, width, height, image::ExtendedColorType::Rgba8)
                .map_err(imageio::img_err)?;
        }
        Some((output, "html")) => fs::write(output, art.html(line_height, spacing))?,
        Some((output, _)) => fs::write(output, &text)?,
        None => {}
    }
    Ok(AsciiArt { text, columns, rows, width, height, font_size })
}

/// The finished cells, ready to be written out.
struct Art<'a> {
    picked: &'a [usize],
    set: &'a [Glyph],
    columns: usize,
    colors: Option<&'a [[u8; 3]]>,
    params: &'a AsciiParams,
}

impl Art<'_> {
    fn text(&self) -> String {
        self.picked
            .chunks(self.columns)
            .map(|row| {
                let line: String = row.iter().map(|g| self.set[*g].ch).collect();
                line.trim_end_matches([' ', '\u{2800}']).to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn draw(
        &self,
        cell: Cell,
        (width, height): (u32, u32),
        border: u32,
        ctx: &JobContext,
    ) -> MoryResult<RgbaImage> {
        let background = self.params.background;
        let fill = background.map_or(Rgba([0; 4]), |c| Rgba([c[0], c[1], c[2], 255]));
        let mut out = RgbaImage::from_pixel(width, height, fill);
        let (tw, th) = (i64::from(cell.w + 2 * cell.pad), i64::from(cell.h + 2 * cell.pad));
        let origin = i64::from(border) - i64::from(cell.pad);
        for (i, g) in self.picked.iter().enumerate() {
            let (col, row) = (i % self.columns, i / self.columns);
            if col == 0 {
                ctx.check()?;
            }
            let glyph = &self.set[*g];
            let color = self.colors.map_or(self.params.color, |c| c[i]);
            let x0 = origin + col as i64 * i64::from(cell.w);
            let y0 = origin + row as i64 * i64::from(cell.h);
            for (k, a) in glyph.mask.iter().enumerate().filter(|(_, a)| **a > 0) {
                let (x, y) = (x0 + k as i64 % tw, y0 + k as i64 / tw);
                if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
                    continue;
                }
                let px = &mut out.get_pixel_mut(x as u32, y as u32).0;
                if background.is_none() {
                    // Neighbours may overlap: the stronger stroke wins.
                    if *a > px[3] {
                        *px = [color[0], color[1], color[2], *a];
                    }
                } else {
                    let a = u32::from(*a);
                    for (v, c) in px[..3].iter_mut().zip(color) {
                        *v = ((u32::from(*v) * (255 - a) + u32::from(c) * a + 127) / 255) as u8;
                    }
                }
            }
            debug_assert_eq!(glyph.mask.len() as i64, tw * th);
        }
        Ok(out)
    }

    fn html(&self, line_height: f32, spacing: f32) -> String {
        let p = self.params;
        let family: String = p.font.chars().filter(|c| !"\"'<>;&\\".contains(*c)).collect();
        let hex = text_styler::hex;
        let mut out = format!(
            "<!doctype html>\n<meta charset=\"utf-8\">\n<title>ASCII</title>\n<body style=\"background:{bg}\">\n\
             <pre style=\"font-family:'{family}',monospace;font-size:{size}px;font-weight:{weight};\
             line-height:{line:.3};letter-spacing:{spacing}em;color:{color}\">\n",
            bg = p.background.map_or("transparent".into(), hex),
            size = p.font_size.clamp(4, 96),
            weight = if p.bold { 700 } else { 400 },
            line = line_height * 1.17,
            color = hex(p.color),
        );
        for (y, row) in self.picked.chunks(self.columns).enumerate() {
            let mut open: Option<[u8; 3]> = None;
            for (x, g) in row.iter().enumerate() {
                let ch = self.set[*g].ch;
                if let Some(color) = self.colors.map(|c| c[y * self.columns + x]) {
                    if open != Some(color) && ch != ' ' {
                        if open.is_some() {
                            out.push_str("</span>");
                        }
                        out.push_str(&format!("<span style=\"color:{}\">", hex(color)));
                        open = Some(color);
                    }
                }
                out.push_str(&text_styler::xml_escape(&ch.to_string()));
            }
            if open.is_some() {
                out.push_str("</span>");
            }
            out.push('\n');
        }
        out.push_str("</pre>\n</body>\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(dir: &Path, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let path = dir.join(format!("in{}.png", COUNT.fetch_add(1, Ordering::SeqCst)));
        RgbaImage::from_fn(w, h, |x, y| Rgba(f(x, y))).save(&path).unwrap();
        path
    }

    fn art(input: &Path, p: &AsciiParams) -> AsciiArt {
        let out = input.with_file_name("out.txt");
        let art = run(input, &out, p, &JobContext::detached()).unwrap();
        assert_eq!(fs::read_to_string(out).unwrap(), art.text);
        art
    }

    const WHITE: [u8; 4] = [255; 4];
    const BLACK: [u8; 4] = [0, 0, 0, 255];

    #[test]
    fn bright_places_get_dense_characters_in_any_order() {
        let dir = tempfile::tempdir().unwrap();
        let input = picture(dir.path(), 80, 80, |x, _| if x < 40 { WHITE } else { BLACK });
        let p = AsciiParams { columns: 20, chars: "@. #".into(), ..Default::default() };
        for line in art(&input, &p).text.lines() {
            assert!(line.starts_with('@') || line.starts_with('#'), "{line}");
            assert!(line.chars().count() <= 11, "{line}");
        }
        // Dark ink, or Invert, turns it round.
        for p in [
            AsciiParams { color: [0; 3], ..p.clone() },
            AsciiParams { invert: true, ..p.clone() },
            AsciiParams { color: [90; 3], background: Some([255; 3]), ..p.clone() },
        ] {
            let a = art(&input, &p);
            assert!(
                a.text.lines().all(|l| l.starts_with("        ") && l.chars().count() == 20),
                "{}",
                a.text
            );
        }
    }

    #[test]
    fn transparent_places_stay_empty() {
        let dir = tempfile::tempdir().unwrap();
        let input =
            picture(
                dir.path(),
                60,
                60,
                |x, _| if x < 30 { [255, 255, 255, 0] } else { [128, 128, 128, 255] },
            );
        for invert in [false, true] {
            for matching in [AsciiMatch::Brightness, AsciiMatch::Shape] {
                let p =
                    AsciiParams { columns: 20, chars: "#@".into(), invert, matching, ..Default::default() };
                let a = art(&input, &p);
                assert!(a.text.contains(['#', '@']));
                assert!(a.text.lines().all(|l| l.is_empty() || l.starts_with("         ")), "{}", a.text);
            }
        }
    }

    #[test]
    fn rows_keep_the_proportions_of_the_picture() {
        let dir = tempfile::tempdir().unwrap();
        let input = picture(dir.path(), 200, 100, |_, _| WHITE);
        for p in [
            AsciiParams { font_size: 24, ..Default::default() },
            AsciiParams { font_size: 24, line_height: 0.6, letter_spacing: 0.4, ..Default::default() },
            AsciiParams { font_size: 24, matching: AsciiMatch::Braille, ..Default::default() },
        ] {
            let a = art(&input, &p);
            let ratio = a.width as f32 / a.height as f32;
            assert!((ratio - 2.0).abs() < 0.08, "{ratio} {a:?}");
        }
    }

    #[test]
    fn braille_dots() {
        let dir = tempfile::tempdir().unwrap();
        // A cell is 2 × 4 dots, one pixel each; the left column of each is lit.
        let input = picture(dir.path(), 16, 32, |x, _| if x % 2 == 0 { WHITE } else { BLACK });
        let p =
            AsciiParams { columns: 8, matching: AsciiMatch::Braille, font_size: 16, ..Default::default() };
        let a = art(&input, &p);
        assert_eq!((a.columns, a.rows), (8, 8));
        assert!(a.text.chars().all(|c| c == '\u{2847}' || c == '\n'), "{}", a.text);
        assert_eq!(braille_glyphs(Cell { w: 8, h: 16, pad: 0 })[0].ink, 0.0);
    }

    #[test]
    fn the_closest_shape_wins() {
        let cell = Cell { w: 12, h: 20, pad: 0 };
        let drawn = |ch, lit: fn(u32, u32) -> bool| {
            let mask = (0..cell.w * cell.h).map(|i| if lit(i % cell.w, i / cell.w) { 255 } else { 0 });
            Glyph::new(ch, mask.collect(), cell)
        };
        let set = [drawn('|', |x, _| (4..8).contains(&x)), drawn('-', |_, y| (7..13).contains(&y))];
        let ctx = JobContext::detached();
        for (want, glyph) in set.iter().enumerate() {
            assert_eq!(by_shape(&glyph.grid, 1, &set, &ctx).unwrap(), [want], "{}", glyph.ch);
        }
    }

    // Which character wins depends on the font, and Consolas is a Windows one.
    #[cfg(windows)]
    #[test]
    fn shapes_follow_the_picture() {
        let dir = tempfile::tempdir().unwrap();
        let p = AsciiParams {
            columns: 8,
            chars: "|-@ ".into(),
            matching: AsciiMatch::Shape,
            font_size: 20,
            ..Default::default()
        };
        // Eight cells across: a thin bar in the middle of each.
        let bars = picture(dir.path(), 96, 96, |x, _| if (5..7).contains(&(x % 12)) { WHITE } else { BLACK });
        let a = art(&bars, &p);
        assert!(a.text.chars().all(|c| c == '|' || c == '\n'), "{}", a.text);
    }

    #[test]
    fn edges_are_drawn_along() {
        let dir = tempfile::tempdir().unwrap();
        let p = AsciiParams { columns: 20, edges: 80, ..Default::default() };
        type Lit = fn(u32, u32) -> bool;
        let cases: [(char, Lit); 4] =
            [('|', |x, _| x < 50), ('-', |_, y| y < 50), ('/', |x, y| x + y < 100), ('\\', |x, y| x > y)];
        for (line, lit) in cases {
            let input = picture(dir.path(), 100, 100, |x, y| if lit(x, y) { WHITE } else { BLACK });
            let a = art(&input, &p);
            let count = |c: char| a.text.chars().filter(|x| *x == c).count();
            let others: usize = EDGE_CHARS.iter().filter(|c| **c != line).map(|c| count(*c)).sum();
            assert!(count(line) >= 6 && count(line) > others, "{line}\n{}", a.text);
        }
    }

    /// How bright the result is seen, 0–1: ink where ink is bright, the
    /// backdrop where it is dark.
    fn seen_brightness(p: &AsciiParams, image: &RgbaImage) -> f32 {
        let (ink, _) = wanted(image, 16, 16, p);
        let mean = ink.iter().sum::<f32>() / ink.len() as f32;
        let backdrop = p.background.map_or(0.5, luminance);
        if luminance(p.color) >= backdrop {
            mean
        } else {
            1.0 - mean
        }
    }

    #[test]
    fn more_brightness_is_a_brighter_result_with_and_without_invert() {
        // A grey with some texture, as a picture has.
        let image = RgbaImage::from_fn(16, 16, |x, y| {
            let v = 90 + ((x + y) % 4) as u8 * 20;
            Rgba([v, v, v, 255])
        });
        for invert in [false, true] {
            for (color, background) in [([255, 255, 255], None), ([0, 0, 0], Some([255, 255, 255]))] {
                let at = |brightness| {
                    let p = AsciiParams { brightness, invert, color, background, ..Default::default() };
                    seen_brightness(&p, &image)
                };
                let (dark, plain, light) = (at(-60), at(0), at(60));
                assert!(
                    dark < plain && plain < light,
                    "invert {invert}, ink {color:?}: {dark} {plain} {light}"
                );
            }
        }
    }

    #[test]
    fn contrast_keeps_a_light_inverted_picture_visible() {
        // Two light tones, inverted: around 0.5 more contrast made both empty.
        let image = RgbaImage::from_fn(16, 16, |x, _| {
            let v = if x < 8 { 200 } else { 235 };
            Rgba([v, v, v, 255])
        });
        let p = AsciiParams { contrast: 80, invert: true, ..Default::default() };
        let (ink, _) = wanted(&image, 16, 16, &p);
        let (left, right) = (ink[0], ink[15]);
        assert!(left > 0.3 && right < left, "{left} {right}");
        let plain = wanted(&image, 16, 16, &AsciiParams { invert: true, ..Default::default() }).0;
        assert!(left - right > plain[0] - plain[15], "contrast spreads the tones");
    }

    #[test]
    fn dithering_puts_no_ink_on_transparent_places() {
        let dir = tempfile::tempdir().unwrap();
        let input = picture(dir.path(), 64, 64, |x, _| if x < 32 { [0, 0, 0, 0] } else { [90, 90, 90, 255] });
        for matching in [AsciiMatch::Braille, AsciiMatch::Brightness] {
            let p = AsciiParams {
                columns: 32,
                dither: true,
                matching,
                chars: " .#".into(),
                ..Default::default()
            };
            let a = art(&input, &p);
            let blank = |c: char| c == ' ' || c == '\u{2800}';
            assert!(a.text.lines().all(|l| l.chars().take(15).all(blank)), "{matching:?}\n{}", a.text);
            assert!(a.text.chars().any(|c| !blank(c) && c != '\n'));
        }
    }

    #[test]
    fn picture_size_sets_the_columns() {
        let dir = tempfile::tempdir().unwrap();
        let wide = picture(dir.path(), 200, 100, |_, _| WHITE);
        let small = art(&wide, &AsciiParams { size: 1024, font_size: 16, ..Default::default() });
        let fine = art(&wide, &AsciiParams { size: 1024, font_size: 8, ..Default::default() });
        assert!(small.width <= 1024 && small.width > 1024 - 16, "{}", small.width);
        assert!(fine.width <= 1024 && fine.width > 1024 - 8, "{}", fine.width);
        assert!(fine.columns > small.columns * 3 / 2, "{} {}", fine.columns, small.columns);
        assert_eq!(small.font_size, 16);
        // A tall picture: the size is its height.
        let tall = picture(dir.path(), 100, 200, |_, _| WHITE);
        let a = art(&tall, &AsciiParams { size: 1024, font_size: 16, ..Default::default() });
        assert!(a.height <= 1100 && a.height > 900 && a.width < a.height, "{} × {}", a.width, a.height);
        // 0: the columns as given.
        let given = art(&wide, &AsciiParams { columns: 40, ..Default::default() });
        assert_eq!(given.columns, 40);
    }

    #[test]
    fn dithering_keeps_the_mean() {
        let mut values = vec![0.3; 64 * 64];
        let mut lit = 0;
        diffuse(&mut values, &[true; 64 * 64], 64, |_, v| {
            let on = v >= 0.5;
            lit += usize::from(on);
            f32::from(u8::from(on))
        });
        assert!((lit as f32 / 4096.0 - 0.3).abs() < 0.02, "{lit}");
    }

    #[test]
    fn pictures_and_pages() {
        let dir = tempfile::tempdir().unwrap();
        let input = picture(dir.path(), 64, 64, |_, _| [200, 40, 10, 255]);
        let mut p = AsciiParams {
            columns: 16,
            chars: "<&".into(),
            color_by: AsciiColor::Picture,
            margin: 1.0,
            ..Default::default()
        };
        let png = dir.path().join("out.png");
        let a = run(&input, &png, &p, &JobContext::detached()).unwrap();
        let drawn = image::open(&png).unwrap().to_rgba8();
        assert_eq!(drawn.dimensions(), (a.width, a.height));
        assert_eq!(drawn.get_pixel(0, 0)[3], 0);
        let inked: Vec<_> = drawn.pixels().filter(|px| px[3] > 0).collect();
        assert!(!inked.is_empty() && inked.iter().all(|px| px[0] > 190 && px[1] < 50));

        p.background = Some([0, 0, 0]);
        run(&input, &png, &p, &JobContext::detached()).unwrap();
        assert!(image::open(&png).unwrap().to_rgba8().pixels().all(|px| px[3] == 255));

        let page = dir.path().join("out.html");
        p.spaces = false;
        run(&input, &page, &p, &JobContext::detached()).unwrap();
        let page = fs::read_to_string(page).unwrap();
        assert!(page.contains("color:#c8280a"), "{page}");
        assert!(page.contains("&lt;") || page.contains("&amp;"), "{page}");
    }

    #[test]
    fn odd_settings() {
        let dir = tempfile::tempdir().unwrap();
        let input = picture(dir.path(), 4000, 2, |_, _| WHITE);
        // A font that is not there, characters no font lines up, one row.
        let p = AsciiParams {
            font: "No Such Font \"<&".into(),
            chars: "\u{301}ア漢😀\t\n█".into(),
            bold: true,
            ..Default::default()
        };
        assert_eq!(art(&input, &p).rows, 1);
        let refuse = |p: AsciiParams, name: &str| {
            run(&input, &dir.path().join(name), &p, &JobContext::detached()).unwrap_err()
        };
        let none = AsciiParams { chars: " \n\u{301}".into(), ..p.clone() };
        assert_eq!(refuse(none, "a.txt").code(), "invalidParams");
        assert_eq!(refuse(p, "a.doc").code(), "unsupported");
    }

    #[test]
    fn text_fills_the_picture_in_order() {
        let dir = tempfile::tempdir().unwrap();
        // Bright on the right half, transparent on the left.
        let input = picture(dir.path(), 80, 40, |x, _| if x < 40 { [0, 0, 0, 0] } else { WHITE });
        let p = AsciiParams {
            columns: 20,
            matching: AsciiMatch::Text,
            text: "Hi there\n𝔉ox".into(),
            ..Default::default()
        };
        let a = art(&input, &p);
        let ink: String = a.text.chars().filter(|c| !c.is_whitespace()).collect();
        let order = "Hithere𝔉ox".repeat(40);
        assert!(!ink.is_empty() && order.starts_with(&ink), "{}", a.text);
        assert!(a.text.lines().all(|l| l.starts_with("          ")), "{}", a.text);
        let none = AsciiParams { text: " \n\t".into(), ..p.clone() };
        let err = run(&input, &dir.path().join("t.png"), &none, &JobContext::detached()).unwrap_err();
        assert_eq!(err.code(), "invalidParams");
        // A dim picture is written too, not left blank.
        let dim = picture(dir.path(), 80, 40, |_, _| [200, 60, 40, 255]);
        let a = art(&dim, &p);
        assert!(a.text.lines().all(|l| l.chars().count() == 20 && !l.contains(' ')), "{}", a.text);
    }

    #[test]
    fn the_background_of_the_picture_can_be_cut_out() {
        let dir = tempfile::tempdir().unwrap();
        // A white square on grey, and a grey dot inside the square that is not background.
        let input = picture(dir.path(), 60, 60, |x, y| {
            let inside = (15..45).contains(&x) && (15..45).contains(&y);
            let dot = (27..33).contains(&x) && (27..33).contains(&y);
            if inside && !dot {
                WHITE
            } else {
                [128, 128, 128, 255]
            }
        });
        let p = AsciiParams { columns: 20, chars: " .:#@".into(), ..Default::default() };
        let kept = art(&input, &p);
        assert!(!kept.text.lines().next().unwrap().trim().is_empty(), "{}", kept.text);
        let cut = AsciiParams { cutout: 30, ..p };
        let a = art(&input, &cut);
        let lines: Vec<&str> = a.text.lines().collect();
        assert!(lines[0].trim().is_empty() && lines[lines.len() - 1].trim().is_empty(), "{}", a.text);
        let middle = lines[lines.len() / 2];
        assert!(middle.contains('@'), "{}", a.text);
        // The dot inside does not touch the edge: it stays.
        let centre: String = middle.chars().skip(9).take(2).collect();
        assert!(!centre.trim().is_empty(), "{}", a.text);
        let out = dir.path().join("cut.png");
        run(&input, &out, &AsciiParams { background: None, ..cut }, &JobContext::detached()).unwrap();
        assert_eq!(image::open(&out).unwrap().to_rgba8().get_pixel(1, 1)[3], 0);
    }

    #[test]
    fn a_picture_too_large_gets_a_smaller_font() {
        let dir = tempfile::tempdir().unwrap();
        let input = picture(dir.path(), 600, 400, |x, _| if x % 7 < 3 { WHITE } else { [0, 0, 0, 255] });
        for p in [
            AsciiParams { columns: 500, font_size: 96, ..Default::default() },
            AsciiParams {
                columns: 313,
                font_size: 78,
                letter_spacing: 0.5,
                line_height: 1.55,
                margin: 1.0,
                ..Default::default()
            },
            AsciiParams { columns: 500, font_size: 96, matching: AsciiMatch::Braille, ..Default::default() },
        ] {
            let out = dir.path().join("big.png");
            let made = run(&input, &out, &p, &JobContext::detached()).unwrap();
            assert!(made.font_size < p.font_size, "{made:?}");
            assert!(made.width <= MAX_SIDE && made.height <= MAX_SIDE, "{made:?}");
            assert!(u64::from(made.width) * u64::from(made.height) <= MAX_PIXELS, "{made:?}");
            assert_eq!(image::image_dimensions(&out).unwrap(), (made.width, made.height));
            assert_eq!(made.columns, 500.min(p.columns));
        }
        let small = AsciiParams { columns: 40, font_size: 12, ..Default::default() };
        assert_eq!(
            run(&input, &dir.path().join("s.png"), &small, &JobContext::detached()).unwrap().font_size,
            12
        );
    }

    #[test]
    fn monospaced_fonts_come_first() {
        let list = fonts();
        assert!(list.first().is_some_and(|f| f.mono));
        assert!(list.windows(2).all(|w| w[0].mono >= w[1].mono));
    }
}
