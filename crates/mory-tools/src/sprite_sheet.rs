//! Sprite Sheet — cut a sheet into frames, or pack frames into a sheet with
//! a JSON atlas for game engines. Spec: docs/tools/sprite-sheet.md.
//!
//! Slice: a grid (cell size, offset, gap) or automatic islands — connected
//! pixels that differ from the background (transparency, or the corner
//! colour of an opaque sheet). Out as a zip of PNGs or as a GIF / WebP.
//!
//! Pack: pictures, the frames of a GIF / WebP, or every N-th frame of a
//! video, laid out on a grid or packed tightly with MaxRects (best short
//! side fit), with trimming, padding, extrusion and power-of-two sizes.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use image::codecs::webp::WebPDecoder;
use image::{imageops, AnimationDecoder, Delay, Frame, Rgba, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};
use webp_animation::{Encoder, EncoderOptions};

use crate::imageio;

/// Largest sheet side the packer may produce.
pub const MAX_SIDE: u32 = 16_384;
/// Frames taken from one animation or video at most.
pub const MAX_FRAMES: usize = 2_000;
/// Islands with fewer pixels are specks, not sprites.
const MIN_ISLAND: usize = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    fn right(&self) -> u32 {
        self.x + self.w
    }

    fn bottom(&self) -> u32 {
        self.y + self.h
    }

    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    fn contains(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    fn union(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect { x, y, w: self.right().max(o.right()) - x, h: self.bottom().max(o.bottom()) - y }
    }
}

// ---- slicing ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SliceMethod {
    #[default]
    Grid,
    Auto,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SliceOutput {
    /// `name_000.png`… in one zip.
    #[default]
    Frames,
    Gif,
    Webp,
}

impl SliceOutput {
    pub fn extension(self) -> &'static str {
        match self {
            SliceOutput::Frames => "zip",
            SliceOutput::Gif => "gif",
            SliceOutput::Webp => "webp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceParams {
    #[serde(default)]
    pub method: SliceMethod,
    /// Grid: cell size, the offset of the first cell and the gap between cells.
    #[serde(default)]
    pub cell_w: u32,
    #[serde(default)]
    pub cell_h: u32,
    #[serde(default)]
    pub margin_x: u32,
    #[serde(default)]
    pub margin_y: u32,
    #[serde(default)]
    pub spacing_x: u32,
    #[serde(default)]
    pub spacing_y: u32,
    /// Grid: leave out cells with nothing but background.
    #[serde(default)]
    pub skip_empty: bool,
    #[serde(default)]
    pub output: SliceOutput,
    /// Animation speed, frames per second.
    #[serde(default = "default_fps")]
    pub fps: f64,
}

fn default_fps() -> f64 {
    12.0
}

/// What counts as background: transparency, or the corner colour of an
/// opaque sheet.
#[derive(Clone, Copy)]
enum Background {
    Transparent,
    Color([u8; 3]),
}

impl Background {
    fn of(img: &RgbaImage) -> Background {
        let Rgba([r, g, b, a]) = *img.get_pixel(0, 0);
        if a < 128 || img.pixels().any(|p| p[3] < 128) {
            Background::Transparent
        } else {
            Background::Color([r, g, b])
        }
    }

    fn is_sprite(self, p: &Rgba<u8>) -> bool {
        match self {
            Background::Transparent => p[3] >= 16,
            Background::Color(c) => (0..3).any(|i| p[i].abs_diff(c[i]) > 24),
        }
    }
}

fn grid_rects(img: &RgbaImage, p: &SliceParams) -> MoryResult<Vec<Rect>> {
    if p.cell_w == 0 || p.cell_h == 0 {
        return Err(MoryError::InvalidParams("cell size must be at least 1 × 1".into()));
    }
    let (w, h) = img.dimensions();
    let bg = Background::of(img);
    let mut out = Vec::new();
    let mut y = p.margin_y;
    while y + p.cell_h <= h {
        let mut x = p.margin_x;
        while x + p.cell_w <= w {
            let r = Rect { x, y, w: p.cell_w, h: p.cell_h };
            let empty = p.skip_empty
                && !(r.y..r.bottom())
                    .any(|yy| (r.x..r.right()).any(|xx| bg.is_sprite(img.get_pixel(xx, yy))));
            if !empty {
                out.push(r);
            }
            x += p.cell_w + p.spacing_x;
        }
        y += p.cell_h + p.spacing_y;
    }
    Ok(out)
}

/// Bounding boxes of connected sprite pixels (8-neighbourhood); boxes that
/// overlap are merged (a sword apart from its hand is one sprite). In
/// reading order: rows top to bottom, left to right within a row.
fn auto_rects(img: &RgbaImage, ctx: &JobContext) -> MoryResult<Vec<Rect>> {
    let (w, h) = img.dimensions();
    let bg = Background::of(img);
    let mut seen = vec![false; w as usize * h as usize];
    let mut boxes: Vec<Rect> = Vec::new();
    let mut stack = Vec::new();
    for start_y in 0..h {
        if start_y % 256 == 0 {
            ctx.check()?;
        }
        for start_x in 0..w {
            let i = (start_y * w + start_x) as usize;
            if seen[i] || !bg.is_sprite(img.get_pixel(start_x, start_y)) {
                continue;
            }
            seen[i] = true;
            stack.push((start_x, start_y));
            let (mut x0, mut y0, mut x1, mut y1, mut count) = (start_x, start_y, start_x, start_y, 0usize);
            while let Some((x, y)) = stack.pop() {
                count += 1;
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                for dy in -1i64..=1 {
                    for dx in -1i64..=1 {
                        let (nx, ny) = (i64::from(x) + dx, i64::from(y) + dy);
                        if nx < 0 || ny < 0 || nx >= i64::from(w) || ny >= i64::from(h) {
                            continue;
                        }
                        let (nx, ny) = (nx as u32, ny as u32);
                        let j = (ny * w + nx) as usize;
                        if !seen[j] && bg.is_sprite(img.get_pixel(nx, ny)) {
                            seen[j] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            if count >= MIN_ISLAND {
                boxes.push(Rect { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 });
            }
        }
    }
    // Merge overlapping boxes until none overlap.
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                if boxes[i].overlaps(&boxes[j]) {
                    boxes[i] = boxes[i].union(&boxes[j]);
                    boxes.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
    // Reading order: a box joins the current row while its top is above the
    // row's lowest middle line.
    boxes.sort_by_key(|b| (b.y, b.x));
    let mut rows: Vec<Vec<Rect>> = Vec::new();
    for b in boxes {
        match rows.last_mut() {
            Some(row) if row.iter().any(|r| b.y < r.y + r.h / 2 + 1) => row.push(b),
            _ => rows.push(vec![b]),
        }
    }
    Ok(rows
        .into_iter()
        .flat_map(|mut row| {
            row.sort_by_key(|r| r.x);
            row
        })
        .collect())
}

/// The frames a slice would cut, for the overlay in the window.
pub fn slice_rects_of(img: &RgbaImage, p: &SliceParams, ctx: &JobContext) -> MoryResult<Vec<Rect>> {
    match p.method {
        SliceMethod::Grid => grid_rects(img, p),
        SliceMethod::Auto => auto_rects(img, ctx),
    }
}

pub fn slice_rects(input: &Path, p: &SliceParams, ctx: &JobContext) -> MoryResult<Vec<Rect>> {
    slice_rects_of(&imageio::load_oriented(input)?.to_rgba8(), p, ctx)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceOutcome {
    pub frames: usize,
    pub bytes: u64,
    /// Frame size of an animation (the largest frame).
    pub width: u32,
    pub height: u32,
}

fn zip_err(e: zip::result::ZipError) -> MoryError {
    MoryError::Other(format!("zip: {e}"))
}

fn png_bytes(img: &RgbaImage) -> MoryResult<Vec<u8>> {
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).map_err(imageio::img_err)?;
    Ok(bytes)
}

/// Frames of different sizes on one canvas: centred, standing on the bottom
/// edge, as characters in an animation stand on the ground.
fn on_canvas(frames: &[RgbaImage]) -> (u32, u32, Vec<RgbaImage>) {
    let w = frames.iter().map(RgbaImage::width).max().unwrap_or(1);
    let h = frames.iter().map(RgbaImage::height).max().unwrap_or(1);
    let placed = frames
        .iter()
        .map(|f| {
            let mut canvas = RgbaImage::new(w, h);
            imageops::replace(&mut canvas, f, i64::from((w - f.width()) / 2), i64::from(h - f.height()));
            canvas
        })
        .collect();
    (w, h, placed)
}

/// Cuts `input` into frames and writes them as `p.output` says.
pub fn slice(input: &Path, output: &Path, p: &SliceParams, ctx: &JobContext) -> MoryResult<SliceOutcome> {
    if !(0.5..=120.0).contains(&p.fps) {
        return Err(MoryError::InvalidParams("fps must be 0.5–120".into()));
    }
    let img = imageio::load_oriented(input)?.to_rgba8();
    let rects = slice_rects_of(&img, p, ctx)?;
    if rects.is_empty() {
        return Err(MoryError::InvalidParams("no frames to cut".into()));
    }
    let frames: Vec<RgbaImage> =
        rects.iter().map(|r| imageops::crop_imm(&img, r.x, r.y, r.w, r.h).to_image()).collect();
    ctx.progress(0.3);
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("frame");
    let (mut width, mut height) = (frames[0].width(), frames[0].height());
    let result = (|| -> MoryResult<()> {
        match p.output {
            SliceOutput::Frames => {
                let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(output)?));
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                for (i, f) in frames.iter().enumerate() {
                    ctx.check()?;
                    zip.start_file(format!("{stem}_{i:03}.png"), options).map_err(zip_err)?;
                    zip.write_all(&png_bytes(f)?)?;
                    ctx.progress(0.3 + 0.7 * (i + 1) as f32 / frames.len() as f32);
                }
                zip.finish().map_err(zip_err)?.flush()?;
            }
            SliceOutput::Gif => {
                let (w, h, placed) = on_canvas(&frames);
                (width, height) = (w, h);
                let delay = Delay::from_numer_denom_ms(1000, p.fps.round().max(1.0) as u32);
                let gif: Vec<Frame> = placed.into_iter().map(|f| Frame::from_parts(f, 0, 0, delay)).collect();
                ctx.check()?;
                imageio::save_gif_frames(gif, output)?;
            }
            SliceOutput::Webp => {
                let (w, h, placed) = on_canvas(&frames);
                (width, height) = (w, h);
                let webp_err = |e: webp_animation::Error| MoryError::Image(format!("WebP: {e}"));
                let mut encoder =
                    Encoder::new_with_options((w, h), EncoderOptions::default()).map_err(webp_err)?;
                let step = 1000.0 / p.fps;
                for (i, f) in placed.iter().enumerate() {
                    ctx.check()?;
                    encoder.add_frame(f.as_raw(), (i as f64 * step).round() as i32).map_err(webp_err)?;
                }
                let encoded =
                    encoder.finalize((placed.len() as f64 * step).round() as i32).map_err(webp_err)?;
                fs::write(output, &*encoded)?;
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result?;
    ctx.progress(1.0);
    Ok(SliceOutcome { frames: frames.len(), bytes: fs::metadata(output)?.len(), width, height })
}

// ---- packing ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackLayout {
    Grid,
    #[default]
    Maxrects,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackParams {
    #[serde(default)]
    pub layout: PackLayout,
    /// Grid: columns; `None` makes it roughly square.
    #[serde(default)]
    pub columns: Option<u32>,
    /// Cut transparent edges off each frame (the offset goes into the JSON).
    #[serde(default)]
    pub trim: bool,
    /// Empty pixels between frames.
    #[serde(default)]
    pub padding: u32,
    /// Edge pixels repeated around each frame, 0–4.
    #[serde(default)]
    pub extrude: u32,
    #[serde(default)]
    pub power_of_two: bool,
    /// Largest side of the sheet.
    pub max_size: u32,
    /// Animations and videos: take every N-th frame.
    #[serde(default = "one")]
    pub every_nth: u32,
}

fn one() -> u32 {
    1
}

/// One frame to pack, with its name in the atlas.
pub struct Sprite {
    pub name: String,
    pub image: RgbaImage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasFrame {
    pub name: String,
    /// Where the (trimmed) frame sits on the sheet.
    pub frame: Rect,
    pub trimmed: bool,
    /// The trimmed part's place inside the original frame.
    pub sprite_source: Rect,
    pub source_w: u32,
    pub source_h: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<AtlasFrame>,
}

/// Bounding box of non-transparent pixels; `None` for a fully clear frame.
fn opaque_box(img: &RgbaImage) -> Option<Rect> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 0 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    (x0 != u32::MAX).then(|| Rect { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 })
}

/// MaxRects, best short side fit, no rotation. Positions in input order, or
/// `None` when something does not fit into `bin_w` × `bin_h`.
fn maxrects(sizes: &[(u32, u32)], bin_w: u32, bin_h: u32) -> Option<Vec<(u32, u32)>> {
    let mut free = vec![Rect { x: 0, y: 0, w: bin_w, h: bin_h }];
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((sizes[i].0.max(sizes[i].1), sizes[i].0 * sizes[i].1)));
    let mut placed = vec![(0, 0); sizes.len()];
    for i in order {
        let (w, h) = sizes[i];
        let best = free
            .iter()
            .filter(|f| f.w >= w && f.h >= h)
            .min_by_key(|f| {
                let (dw, dh) = (f.w - w, f.h - h);
                (dw.min(dh), dw.max(dh), f.y, f.x)
            })
            .copied()?;
        let used = Rect { x: best.x, y: best.y, w, h };
        placed[i] = (used.x, used.y);
        let mut next = Vec::with_capacity(free.len() + 4);
        for f in free {
            if !f.overlaps(&used) {
                next.push(f);
                continue;
            }
            if used.x > f.x {
                next.push(Rect { x: f.x, y: f.y, w: used.x - f.x, h: f.h });
            }
            if used.right() < f.right() {
                next.push(Rect { x: used.right(), y: f.y, w: f.right() - used.right(), h: f.h });
            }
            if used.y > f.y {
                next.push(Rect { x: f.x, y: f.y, w: f.w, h: used.y - f.y });
            }
            if used.bottom() < f.bottom() {
                next.push(Rect { x: f.x, y: used.bottom(), w: f.w, h: f.bottom() - used.bottom() });
            }
        }
        // Drop free rectangles inside other free rectangles.
        let mut pruned: Vec<Rect> = Vec::with_capacity(next.len());
        for (a, ra) in next.iter().enumerate() {
            let inside =
                next.iter().enumerate().any(|(b, rb)| a != b && rb.contains(ra) && (rb != ra || b < a));
            if !inside {
                pruned.push(*ra);
            }
        }
        free = pruned;
    }
    Some(placed)
}

fn pow2(n: u32) -> u32 {
    n.max(1).next_power_of_two()
}

/// Where each slot goes and the sheet size they need.
struct Layout {
    positions: Vec<(u32, u32)>,
    width: u32,
    height: u32,
}

fn layout(sizes: &[(u32, u32)], p: &PackParams) -> MoryResult<Layout> {
    let too_big = || MoryError::InvalidParams(format!("the frames do not fit into {0} × {0}", p.max_size));
    let fit = |w: u32, h: u32| if p.power_of_two { (pow2(w), pow2(h)) } else { (w, h) };
    match p.layout {
        PackLayout::Grid => {
            let (cw, ch) =
                (sizes.iter().map(|s| s.0).max().unwrap_or(1), sizes.iter().map(|s| s.1).max().unwrap_or(1));
            let n = sizes.len() as u32;
            let cols =
                p.columns.unwrap_or_else(|| (f64::from(n).sqrt().ceil() as u32).max(1)).clamp(1, n.max(1));
            let rows = n.div_ceil(cols);
            let positions = (0..n).map(|i| ((i % cols) * cw, (i / cols) * ch)).collect();
            let (w, h) = fit(cols * cw - p.padding, rows * ch - p.padding);
            if w > p.max_size || h > p.max_size {
                return Err(too_big());
            }
            Ok(Layout { positions, width: w, height: h })
        }
        PackLayout::Maxrects => {
            let widest = sizes.iter().map(|s| s.0).max().unwrap_or(1);
            if widest > p.max_size + p.padding {
                return Err(too_big());
            }
            let area: f64 = sizes.iter().map(|s| f64::from(s.0) * f64::from(s.1)).sum();
            let side = area.sqrt();
            let mut best: Option<(u64, Layout)> = None;
            for step in 0..=16 {
                let target = (side * (0.7 + 0.1 * f64::from(step))).ceil() as u32;
                let bin_w = target.max(widest).min(p.max_size + p.padding);
                let Some(positions) = maxrects(sizes, bin_w, p.max_size + p.padding) else { continue };
                let used_w = positions.iter().zip(sizes).map(|(pos, s)| pos.0 + s.0).max().unwrap_or(1);
                let used_h = positions.iter().zip(sizes).map(|(pos, s)| pos.1 + s.1).max().unwrap_or(1);
                let (w, h) =
                    fit(used_w.saturating_sub(p.padding).max(1), used_h.saturating_sub(p.padding).max(1));
                if w > p.max_size || h > p.max_size {
                    continue;
                }
                let score = u64::from(w) * u64::from(h);
                if best.as_ref().is_none_or(|b| score < b.0) {
                    best = Some((score, Layout { positions, width: w, height: h }));
                }
            }
            best.map(|(_, layout)| layout).ok_or_else(too_big)
        }
    }
}

/// Repeats the outermost pixels of `r` on `sheet` by `n` pixels outwards.
fn extrude(sheet: &mut RgbaImage, r: Rect, n: u32) {
    if n == 0 {
        return;
    }
    let (sw, sh) = sheet.dimensions();
    for y in r.y.saturating_sub(n)..(r.bottom() + n).min(sh) {
        for x in r.x.saturating_sub(n)..(r.right() + n).min(sw) {
            if x >= r.x && x < r.right() && y >= r.y && y < r.bottom() {
                continue;
            }
            let sx = x.clamp(r.x, r.right() - 1);
            let sy = y.clamp(r.y, r.bottom() - 1);
            let p = *sheet.get_pixel(sx, sy);
            sheet.put_pixel(x, y, p);
        }
    }
}

/// Lays `sprites` out on one sheet.
pub fn pack_sprites(
    sprites: Vec<Sprite>,
    p: &PackParams,
    ctx: &JobContext,
) -> MoryResult<(RgbaImage, Atlas)> {
    if sprites.is_empty() {
        return Err(MoryError::InvalidParams("nothing to pack".into()));
    }
    if p.extrude > 4 || !(16..=MAX_SIDE).contains(&p.max_size) {
        return Err(MoryError::InvalidParams(format!("extrude 0–4, max size 16–{MAX_SIDE}")));
    }
    // Each frame after trimming, and where that part was in the original.
    let parts: Vec<(Sprite, Rect, bool)> = sprites
        .into_iter()
        .map(|s| {
            let full = Rect { x: 0, y: 0, w: s.image.width(), h: s.image.height() };
            if !p.trim {
                return (s, full, false);
            }
            let inner = opaque_box(&s.image).unwrap_or(Rect { x: 0, y: 0, w: 1, h: 1 });
            let trimmed = inner != full;
            (s, inner, trimmed)
        })
        .collect();
    let slot = |r: &Rect| (r.w + 2 * p.extrude + p.padding, r.h + 2 * p.extrude + p.padding);
    let sizes: Vec<(u32, u32)> = parts.iter().map(|(_, r, _)| slot(r)).collect();
    let Layout { positions, width, height } = layout(&sizes, p)?;
    ctx.progress(0.6);
    let mut sheet = RgbaImage::new(width, height);
    let mut frames = Vec::with_capacity(parts.len());
    for ((sprite, src, trimmed), (x, y)) in parts.into_iter().zip(positions) {
        ctx.check()?;
        let at = Rect { x: x + p.extrude, y: y + p.extrude, w: src.w, h: src.h };
        let piece = imageops::crop_imm(&sprite.image, src.x, src.y, src.w, src.h).to_image();
        imageops::replace(&mut sheet, &piece, i64::from(at.x), i64::from(at.y));
        extrude(&mut sheet, at, p.extrude);
        frames.push(AtlasFrame {
            name: sprite.name,
            frame: at,
            trimmed,
            sprite_source: src,
            source_w: sprite.image.width(),
            source_h: sprite.image.height(),
        });
    }
    ctx.progress(0.9);
    Ok((sheet, Atlas { width, height, frames }))
}

/// Frames of a GIF or animated WebP; `None` for a still picture.
fn animation_frames(path: &Path, every: usize) -> MoryResult<Option<Vec<RgbaImage>>> {
    let take = |frames: Vec<Frame>| -> Vec<RgbaImage> {
        frames.into_iter().step_by(every).take(MAX_FRAMES).map(Frame::into_buffer).collect()
    };
    if imageio::is_gif(path) {
        return Ok(Some(take(imageio::load_gif_frames(path)?)));
    }
    if media::extension(path) == "webp" {
        let decoder = WebPDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
        if decoder.has_animation() {
            let frames = decoder.into_frames().collect_frames().map_err(imageio::img_err)?;
            return Ok(Some(take(frames)));
        }
    }
    Ok(None)
}

fn stem(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("frame").to_string()
}

/// Every frame `inputs` give: pictures as they are, animations and videos
/// (`ffmpeg` and a scratch folder needed for those) frame by frame.
pub fn load_sprites(
    inputs: &[PathBuf],
    every_nth: u32,
    ffmpeg: Option<&Path>,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<Vec<Sprite>> {
    let every = every_nth.max(1) as usize;
    let mut sprites = Vec::new();
    for (n, input) in inputs.iter().enumerate() {
        ctx.check()?;
        let name = stem(input);
        let numbered = |frames: Vec<RgbaImage>| {
            frames.into_iter().enumerate().map(|(i, image)| Sprite { name: format!("{name}_{i:03}"), image })
        };
        if crate::needs_ffmpeg(&media::extension(input)) {
            let ffmpeg = ffmpeg.ok_or_else(|| MoryError::PackMissing("ffmpeg".into()))?;
            let dir = work.join(format!("frames-{n}"));
            let files = crate::av::frame::frames(ffmpeg, input, every_nth.max(1), MAX_FRAMES, &dir, ctx)?;
            let images = files
                .iter()
                .map(|f| Ok(imageio::load_oriented(f)?.to_rgba8()))
                .collect::<MoryResult<Vec<_>>>();
            let _ = fs::remove_dir_all(&dir);
            sprites.extend(numbered(images?));
        } else if let Some(frames) = animation_frames(input, every)? {
            sprites.extend(numbered(frames));
        } else {
            sprites.push(Sprite { name, image: imageio::load_oriented(input)?.to_rgba8() });
        }
        ctx.progress(0.4 * (n + 1) as f32 / inputs.len() as f32);
    }
    // Two files called the same way must stay apart in the atlas.
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for s in &mut sprites {
        let count = seen.entry(s.name.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            s.name = format!("{}_{}", s.name, count);
        }
    }
    Ok(sprites)
}

/// Packs `inputs` into the PNG `output`; returns the atlas.
pub fn pack(
    inputs: &[PathBuf],
    output: &Path,
    p: &PackParams,
    ffmpeg: Option<&Path>,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<Atlas> {
    let sprites = load_sprites(inputs, p.every_nth, ffmpeg, work, ctx)?;
    let (sheet, atlas) = pack_sprites(sprites, p, ctx)?;
    ctx.check()?;
    sheet.save(output).map_err(imageio::img_err)?;
    ctx.progress(1.0);
    Ok(atlas)
}

// ---- atlas JSON ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JsonFormat {
    /// TexturePacker "JSON (Hash)": Phaser, PixiJS, many engine importers.
    #[default]
    TexturePacker,
    /// A plain list of frames.
    Simple,
}

fn rect_json(r: &Rect) -> serde_json::Value {
    serde_json::json!({ "x": r.x, "y": r.y, "w": r.w, "h": r.h })
}

/// The atlas for a sheet saved as `image` (the PNG's file name).
pub fn atlas_json(atlas: &Atlas, image: &str, format: JsonFormat) -> String {
    let value = match format {
        JsonFormat::TexturePacker => {
            let frames: serde_json::Map<String, serde_json::Value> = atlas
                .frames
                .iter()
                .map(|f| {
                    (
                        format!("{}.png", f.name),
                        serde_json::json!({
                            "frame": rect_json(&f.frame),
                            "rotated": false,
                            "trimmed": f.trimmed,
                            "spriteSourceSize": rect_json(&f.sprite_source),
                            "sourceSize": { "w": f.source_w, "h": f.source_h },
                        }),
                    )
                })
                .collect();
            serde_json::json!({
                "frames": frames,
                "meta": {
                    "app": "morytools",
                    "version": "1.0",
                    "image": image,
                    "format": "RGBA8888",
                    "size": { "w": atlas.width, "h": atlas.height },
                    "scale": "1",
                },
            })
        }
        JsonFormat::Simple => serde_json::json!({
            "image": image,
            "width": atlas.width,
            "height": atlas.height,
            "frames": atlas.frames.iter().map(|f| serde_json::json!({
                "name": f.name,
                "x": f.frame.x, "y": f.frame.y, "w": f.frame.w, "h": f.frame.h,
                "offsetX": f.sprite_source.x, "offsetY": f.sprite_source.y,
                "sourceW": f.source_w, "sourceH": f.source_h,
            })).collect::<Vec<_>>(),
        }),
    };
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Writes the atlas next to a saved sheet: `sheet.png` → `sheet.json`.
pub fn write_atlas(png: &Path, atlas: &Atlas, format: JsonFormat) -> MoryResult<PathBuf> {
    let name = png.file_name().and_then(|n| n.to_str()).unwrap_or("sheet.png");
    let json = png.with_extension("json");
    fs::write(&json, atlas_json(atlas, name, format))?;
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4 × 2 sheet of 16 px cells; cell i has a 6 × 4 block of colour i at (2, 3).
    fn sheet(transparent: bool) -> RgbaImage {
        let bg = if transparent { Rgba([0, 0, 0, 0]) } else { Rgba([255, 0, 255, 255]) };
        let mut img = RgbaImage::from_pixel(64, 32, bg);
        for i in 0..8u32 {
            if i == 6 {
                continue; // an empty cell
            }
            let (cx, cy) = ((i % 4) * 16, (i / 4) * 16);
            for y in 0..4 {
                for x in 0..6 {
                    img.put_pixel(cx + 2 + x, cy + 3 + y, Rgba([i as u8 * 30, 100, 50, 255]));
                }
            }
        }
        img
    }

    fn grid(skip_empty: bool) -> SliceParams {
        SliceParams {
            method: SliceMethod::Grid,
            cell_w: 16,
            cell_h: 16,
            margin_x: 0,
            margin_y: 0,
            spacing_x: 0,
            spacing_y: 0,
            skip_empty,
            output: SliceOutput::Frames,
            fps: 12.0,
        }
    }

    #[test]
    fn grid_cuts_cells_and_skips_empty_ones() {
        let ctx = JobContext::detached();
        assert_eq!(slice_rects_of(&sheet(true), &grid(false), &ctx).unwrap().len(), 8);
        let rects = slice_rects_of(&sheet(true), &grid(true), &ctx).unwrap();
        assert_eq!(rects.len(), 7);
        assert!(!rects.contains(&Rect { x: 32, y: 16, w: 16, h: 16 }));
        // An opaque sheet: the corner colour is the background.
        assert_eq!(slice_rects_of(&sheet(false), &grid(true), &ctx).unwrap().len(), 7);
        // Offset and gap: only whole cells.
        let p = SliceParams { margin_x: 4, spacing_x: 4, ..grid(false) };
        assert_eq!(slice_rects_of(&sheet(true), &p, &ctx).unwrap().len(), 6);
    }

    #[test]
    fn auto_finds_islands_in_reading_order() {
        let ctx = JobContext::detached();
        for transparent in [true, false] {
            let p = SliceParams { method: SliceMethod::Auto, ..grid(false) };
            let rects = slice_rects_of(&sheet(transparent), &p, &ctx).unwrap();
            assert_eq!(rects.len(), 7, "transparent {transparent}");
            assert_eq!(rects[0], Rect { x: 2, y: 3, w: 6, h: 4 });
            assert_eq!(rects[4], Rect { x: 2, y: 19, w: 6, h: 4 });
        }
    }

    #[test]
    fn slice_writes_zip_gif_and_webp() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("run.png");
        sheet(true).save(&input).unwrap();
        let ctx = JobContext::detached();
        let out = slice(&input, &dir.path().join("f.zip"), &grid(true), &ctx).unwrap();
        assert_eq!(out.frames, 7);
        let zip = zip::ZipArchive::new(File::open(dir.path().join("f.zip")).unwrap()).unwrap();
        assert!(zip.file_names().any(|n| n.is_ok_and(|n| n == "run_000.png")));
        for (output, ext) in [(SliceOutput::Gif, "gif"), (SliceOutput::Webp, "webp")] {
            let path = dir.path().join(format!("a.{ext}"));
            let out = slice(&input, &path, &SliceParams { output, ..grid(true) }, &ctx).unwrap();
            assert_eq!((out.width, out.height), (16, 16));
            assert!(crate::crop_stretch::probe_animation(&path).unwrap().unwrap().frame_count == 7, "{ext}");
        }
    }

    fn sprites() -> Vec<Sprite> {
        (0..5)
            .map(|i| {
                let mut image = RgbaImage::new(20 + i * 4, 10 + i * 3);
                // Opaque core with a transparent 2 px border.
                for y in 2..image.height() - 2 {
                    for x in 2..image.width() - 2 {
                        image.put_pixel(x, y, Rgba([200, i as u8 * 40, 0, 255]));
                    }
                }
                Sprite { name: format!("s{i}"), image }
            })
            .collect()
    }

    fn params(layout: PackLayout) -> PackParams {
        PackParams {
            layout,
            columns: None,
            trim: false,
            padding: 2,
            extrude: 1,
            power_of_two: false,
            max_size: 1024,
            every_nth: 1,
        }
    }

    /// Every frame on the sheet, and any two at least `gap` px apart.
    fn no_overlap(atlas: &Atlas, gap: u32) {
        for (i, a) in atlas.frames.iter().enumerate() {
            assert!(a.frame.right() <= atlas.width && a.frame.bottom() <= atlas.height, "{} inside", a.name);
            for b in &atlas.frames[i + 1..] {
                let (a, b) = (&a.frame, &b.frame);
                let close = a.x < b.right() + gap
                    && b.x < a.right() + gap
                    && a.y < b.bottom() + gap
                    && b.y < a.bottom() + gap;
                assert!(!close, "{a:?} and {b:?} closer than {gap}");
            }
        }
    }

    #[test]
    fn maxrects_and_grid_place_every_frame_apart() {
        let ctx = JobContext::detached();
        for layout in [PackLayout::Maxrects, PackLayout::Grid] {
            let (sheet, atlas) = pack_sprites(sprites(), &params(layout), &ctx).unwrap();
            assert_eq!(atlas.frames.len(), 5);
            assert_eq!(sheet.dimensions(), (atlas.width, atlas.height));
            // extrude 1 + padding 2: frames at least 4 px apart.
            no_overlap(&atlas, 4);
            let f = &atlas.frames[2];
            assert_eq!(sheet.get_pixel(f.frame.x + 3, f.frame.y + 3)[0], 200);
        }
        let (_, tight) = pack_sprites(sprites(), &params(PackLayout::Maxrects), &ctx).unwrap();
        let (_, grid) = pack_sprites(sprites(), &params(PackLayout::Grid), &ctx).unwrap();
        assert!(tight.width * tight.height <= grid.width * grid.height);
    }

    #[test]
    fn trim_power_of_two_and_limits() {
        let ctx = JobContext::detached();
        let p = PackParams { trim: true, power_of_two: true, extrude: 0, ..params(PackLayout::Maxrects) };
        let (_, atlas) = pack_sprites(sprites(), &p, &ctx).unwrap();
        assert!(atlas.width.is_power_of_two() && atlas.height.is_power_of_two());
        let f = &atlas.frames[0];
        assert!(f.trimmed);
        assert_eq!((f.sprite_source.x, f.sprite_source.y, f.sprite_source.w), (2, 2, 16));
        assert_eq!((f.source_w, f.source_h), (20, 10));
        let small = PackParams { max_size: 16, ..params(PackLayout::Maxrects) };
        assert!(matches!(pack_sprites(sprites(), &small, &ctx), Err(MoryError::InvalidParams(_))));
        let mut many: Vec<Sprite> =
            (0..200).map(|i| Sprite { name: i.to_string(), image: RgbaImage::new(7, 5) }).collect();
        many.push(Sprite { name: "big".into(), image: RgbaImage::new(40, 30) });
        let (_, atlas) = pack_sprites(many, &params(PackLayout::Maxrects), &ctx).unwrap();
        no_overlap(&atlas, 4);
    }

    #[test]
    fn extrude_repeats_the_edge() {
        let ctx = JobContext::detached();
        let image = RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 255]));
        let p = PackParams { extrude: 2, padding: 0, ..params(PackLayout::Grid) };
        let (sheet, atlas) = pack_sprites(vec![Sprite { name: "a".into(), image }], &p, &ctx).unwrap();
        assert_eq!(sheet.dimensions(), (8, 8));
        assert_eq!(atlas.frames[0].frame, Rect { x: 2, y: 2, w: 4, h: 4 });
        assert_eq!(sheet.get_pixel(0, 0).0, [10, 20, 30, 255]);
    }

    #[test]
    fn json_formats_name_the_image_and_frames() {
        let atlas = Atlas {
            width: 32,
            height: 16,
            frames: vec![AtlasFrame {
                name: "run_000".into(),
                frame: Rect { x: 1, y: 1, w: 8, h: 8 },
                trimmed: true,
                sprite_source: Rect { x: 2, y: 3, w: 8, h: 8 },
                source_w: 16,
                source_h: 16,
            }],
        };
        let tp: serde_json::Value =
            serde_json::from_str(&atlas_json(&atlas, "run.png", JsonFormat::TexturePacker)).unwrap();
        assert_eq!(tp["meta"]["image"], "run.png");
        assert_eq!(tp["frames"]["run_000.png"]["spriteSourceSize"]["y"], 3);
        assert_eq!(tp["frames"]["run_000.png"]["sourceSize"]["w"], 16);
        let simple: serde_json::Value =
            serde_json::from_str(&atlas_json(&atlas, "run.png", JsonFormat::Simple)).unwrap();
        assert_eq!(simple["frames"][0]["offsetX"], 2);
    }

    #[test]
    fn gif_frames_become_sprites() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("run.png");
        sheet(true).save(&input).unwrap();
        let gif = dir.path().join("run.gif");
        slice(&input, &gif, &SliceParams { output: SliceOutput::Gif, ..grid(true) }, &JobContext::detached())
            .unwrap();
        let sprites =
            load_sprites(&[gif.clone(), input.clone()], 2, None, dir.path(), &JobContext::detached())
                .unwrap();
        // 7 frames, every 2nd → 4, plus the still picture.
        assert_eq!(sprites.len(), 5);
        assert_eq!(sprites[0].name, "run_000");
        assert_eq!(sprites[4].name, "run");
    }
}
