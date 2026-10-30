//! The Keep / Remove brush works on what the model sees, not on a disc.
//!
//! For each stroke the model runs again on a crop around it: closer up it
//! finds objects and edges it missed in the whole photo. The crop's mask is
//! split into connected pieces of subject and of background; the stroke
//! takes the pieces it mostly covers, with the model's soft edges, as far as
//! [`REACH`] brush radii from the stroke. So a dab on a missed object brings
//! it back up to its outline, and a stroke along the subject that wipes the
//! wall next to it stops at the subject's edge instead of cutting into it.
//! Where the model sees nothing to tell apart, the brush acts as a plain
//! hard brush.
//!
//! Remove works by colour instead (like a magic wand seeded by the stroke),
//! on what is still the subject: the main colours of the subject under the
//! brush are taken, and the selection grows from the stroke over connected
//! subject pixels of those colours, stopping at sharp edges, at the
//! background (it never runs across it to another object) and at
//! [`REMOVE_REACH`] brush radii. A rough stroke over the wheel
//! of a car so takes the tyre and the rim, and not the body next to them,
//! which the model sees as one object with the wheel.
//!
//! A zone depends only on the photo and the stroke, so it is computed once
//! and kept in a small cache: re-renders (undo, other options) are instant.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex};

use image::RgbImage;
use mory_core::{JobContext, MoryResult};
use serde::{Deserialize, Serialize};

use super::refine::{self, Plane};
use super::{engine, Model};

/// One brush stroke, in source-image pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stroke {
    /// `true` paints the subject back in, `false` erases it.
    pub keep: bool,
    /// Brush diameter in source pixels.
    pub size: f32,
    pub points: Vec<[f32; 2]>,
}

/// How far a zone may spread from the stroke, in brush radii.
pub const REACH: f32 = 4.0;
/// The crop the model sees is at least this many pixels a side: it needs
/// some context to tell an object from its surroundings.
const MIN_CROP: f32 = 320.0;
/// Longest side the zone is worked out at; the model's own output is 1024².
const WORK_MAX: u32 = 1024;
/// A piece is taken when it holds this share of what the brush covered
/// (what is mostly under the brush)…
const STROKE_SHARE: f32 = 0.5;
/// …or the brush covered this share of the piece (small pieces).
const PIECE_SHARE: f32 = 0.3;
/// The outer part of the reach (as a share of it) fades out.
const FEATHER: f32 = 0.15;
/// How far Remove may grow from the stroke, in brush radii (the brush is
/// sized on screen, so this follows the zoom like Keep's reach).
pub const REMOVE_REACH: f32 = 4.0;
/// Half-transparent pixels this close (working pixels) to what Remove
/// takes go with it.
const RIM: f32 = 3.0;
/// Highlights and shading may differ from the stroke's colours in
/// lightness, but their hue stays: OKLab a/b distance at most this.
const SHADE_TOLERANCE: f32 = 0.08;
/// A pixel joins when its OKLab distance to one of the stroke's colours is
/// at most this...
const COLOUR_TOLERANCE: f32 = 0.09;
/// ...and the step to it from a selected neighbour is no sharper than this.
const EDGE_TOLERANCE: f32 = 0.07;
/// Colours under the stroke: at most this many, each at least this share of
/// what the brush covered.
const STROKE_COLOURS: usize = 4;
const STROKE_COLOUR_SHARE: f32 = 0.12;
/// A colour region goes when the brush covered this share of it.
const REMOVE_PIECE_SHARE: f32 = 0.2;
/// Zones kept for re-renders.
const CACHE: usize = 64;

/// How strongly one stroke applies, 0–1, inside the window at `(x, y)`.
#[derive(Debug, Clone)]
pub struct Zone {
    pub x: u32,
    pub y: u32,
    pub cover: Plane,
}

static ZONES: Mutex<Vec<(u64, Arc<Zone>)>> = Mutex::new(Vec::new());
/// One zone is worked out at a time: a render that replaces another waits
/// for the stroke the first one is on and then takes it from the cache.
static WORK: Mutex<()> = Mutex::new(());

fn cached(key: u64) -> Option<Arc<Zone>> {
    ZONES.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(k, _)| *k == key).map(|(_, z)| z.clone())
}

fn radius(stroke: &Stroke) -> f32 {
    (stroke.size / 2.0).max(1.0)
}

/// The window around a stroke: its bounding box grown by the reach, at
/// least [`MIN_CROP`] a side, inside the image.
fn window(stroke: &Stroke, reach: f32, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    let first = stroke.points.first()?;
    let reach = radius(stroke) * reach;
    let (mut x0, mut y0, mut x1, mut y1) = (first[0], first[1], first[0], first[1]);
    for p in &stroke.points {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let span = |lo: f32, hi: f32, limit: u32| {
        let grow = (reach + 2.0).max((MIN_CROP - (hi - lo)) / 2.0);
        let a = (lo - grow).floor().clamp(0.0, limit as f32) as u32;
        let b = (hi + grow).ceil().clamp(0.0, limit as f32) as u32;
        (b > a).then_some((a, b - a))
    };
    let (x, w) = span(x0, x1, width)?;
    let (y, h) = span(y0, y1, height)?;
    Some((x, y, w, h))
}

/// Distance (pixels, 3-4 chamfer) from every pixel to the nearest seed.
fn distance(width: usize, height: usize, seeds: impl Fn(usize) -> bool) -> Vec<f32> {
    const FAR: f32 = f32::MAX / 4.0;
    const DIAGONAL: f32 = 4.0 / 3.0;
    let mut d: Vec<f32> = (0..width * height).map(|i| if seeds(i) { 0.0 } else { FAR }).collect();
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + 1.0);
            }
            if y > 0 {
                v = v.min(d[i - width] + 1.0);
                if x > 0 {
                    v = v.min(d[i - width - 1] + DIAGONAL);
                }
                if x + 1 < width {
                    v = v.min(d[i - width + 1] + DIAGONAL);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..height).rev() {
        for x in (0..width).rev() {
            let i = y * width + x;
            let mut v = d[i];
            if x + 1 < width {
                v = v.min(d[i + 1] + 1.0);
            }
            if y + 1 < height {
                v = v.min(d[i + width] + 1.0);
                if x + 1 < width {
                    v = v.min(d[i + width + 1] + DIAGONAL);
                }
                if x > 0 {
                    v = v.min(d[i + width - 1] + DIAGONAL);
                }
            }
            d[i] = v;
        }
    }
    d
}

/// Distance from every pixel of a `width`×`height` grid to the stroke's
/// centre line; the grid starts at `origin` (source pixels) and is `scale`
/// times their size.
fn stroke_distance(stroke: &Stroke, origin: (f32, f32), scale: f32, width: usize, height: usize) -> Vec<f32> {
    let mut seeds = vec![false; width * height];
    let mut mark = |x: f32, y: f32| {
        let (px, py) = (((x - origin.0) * scale).floor(), ((y - origin.1) * scale).floor());
        if px >= 0.0 && py >= 0.0 && (px as usize) < width && (py as usize) < height {
            seeds[py as usize * width + px as usize] = true;
        }
    };
    let first = stroke.points[0];
    mark(first[0], first[1]);
    for pair in stroke.points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) * scale * 2.0).ceil().max(1.0) as usize;
        for k in 1..=n {
            let t = k as f32 / n as f32;
            mark(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
        }
    }
    distance(width, height, |i| seeds[i])
}

/// Connected pieces (4-neighbours) of subject (`local ≥ 0.5`) and of
/// background; returns each pixel's piece id.
fn pieces(local: &Plane) -> Vec<u32> {
    let (w, h) = (local.width as usize, local.height as usize);
    let fg: Vec<bool> = local.data.iter().map(|v| *v >= 0.5).collect();
    let mut id = vec![u32::MAX; w * h];
    let mut next = 0;
    let mut stack = Vec::new();
    for start in 0..w * h {
        if id[start] != u32::MAX {
            continue;
        }
        id[start] = next;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let mut visit = |j: usize| {
                if id[j] == u32::MAX && fg[j] == fg[i] {
                    id[j] = next;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        next += 1;
    }
    id
}

/// How strongly the stroke applies at each pixel of `local`, the model's
/// mask of the window (`origin` and `scale` place it in the source).
pub(crate) fn select(local: &Plane, stroke: &Stroke, origin: (f32, f32), scale: f32) -> Plane {
    let (w, h) = (local.width as usize, local.height as usize);
    let dist = stroke_distance(stroke, origin, scale, w, h);
    let r = radius(stroke) * scale;
    let reach = r * REACH;
    let id = pieces(local);
    // Brush coverage of each piece, counting only what lies within reach.
    let count = id.iter().max().map_or(0, |m| *m as usize + 1);
    let (mut covered, mut size) = (vec![0u32; count], vec![0u32; count]);
    for (p, d) in id.iter().zip(&dist) {
        if *d <= reach {
            size[*p as usize] += 1;
            if *d <= r {
                covered[*p as usize] += 1;
            }
        }
    }
    let total = covered.iter().sum::<u32>().max(1) as f32;
    let mut taken: Vec<bool> = covered
        .iter()
        .zip(&size)
        .map(|(c, n)| *c > 0 && (*c as f32 >= STROKE_SHARE * total || *c as f32 >= PIECE_SHARE * *n as f32))
        .collect();
    // Split evenly between several pieces: the one the brush covered most.
    if !taken.contains(&true) {
        if let Some((most, _)) = covered.iter().enumerate().max_by_key(|(_, c)| **c) {
            taken[most] = true;
        }
    }
    // Each taken side carries its edge a few pixels over the 0.5 line, so
    // the result does not step where the pieces meet. Erasing an object or
    // restoring background takes the whole soft rim (no faint outline left
    // behind); restoring an object or erasing the background next to one
    // keeps the model's soft edge, so what stays is not cut into.
    let fg = |i: usize| local.data[i] >= 0.5;
    let near_fg = distance(w, h, |i| fg(i) && taken[id[i] as usize]);
    let near_bg = distance(w, h, |i| !fg(i) && taken[id[i] as usize]);
    let edge = 3.0;
    let data = (0..w * h)
        .map(|i| {
            let fade = ((reach - dist[i]) / (FEATHER * reach)).clamp(0.0, 1.0);
            if fade == 0.0 {
                return 0.0;
            }
            let m = local.data[i];
            let soft_fg = if stroke.keep { m } else { 1.0 };
            let soft_bg = if stroke.keep { 1.0 } else { 1.0 - m };
            let from_fg = if near_fg[i] <= edge { soft_fg } else { 0.0 };
            let from_bg = if near_bg[i] <= edge { soft_bg } else { 0.0 };
            from_fg.max(from_bg) * fade
        })
        .collect();
    Plane::new(local.width, local.height, data)
}

fn lab(p: &image::Rgb<u8>) -> [f32; 3] {
    let [l, a, b] = crate::color_picker::oklab(p.0);
    [l as f32, a as f32, b as f32]
}

fn lab_dist(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The main colours of `points` (k-means, k up to [`STROKE_COLOURS`]),
/// leaving out the ones that hold less than [`STROKE_COLOUR_SHARE`] of them.
fn stroke_colours(points: &[[f32; 3]]) -> Vec<[f32; 3]> {
    if points.is_empty() {
        return Vec::new();
    }
    // Seeds spread over the points by lightness, then a few rounds.
    let mut sorted: Vec<usize> = (0..points.len()).collect();
    sorted.sort_by(|a, b| points[*a][0].total_cmp(&points[*b][0]));
    let k = STROKE_COLOURS.min(points.len());
    let mut centres: Vec<[f32; 3]> =
        (0..k).map(|i| points[sorted[(2 * i + 1) * points.len() / (2 * k)]]).collect();
    let mut assign = vec![0usize; points.len()];
    for _ in 0..12 {
        for (a, p) in assign.iter_mut().zip(points) {
            *a = (0..centres.len())
                .min_by(|x, y| lab_dist(p, &centres[*x]).total_cmp(&lab_dist(p, &centres[*y])))
                .unwrap_or(0);
        }
        let mut sums = vec![([0.0f32; 3], 0usize); centres.len()];
        for (p, &c) in points.iter().zip(&assign) {
            for (s, v) in sums[c].0.iter_mut().zip(p) {
                *s += v;
            }
            sums[c].1 += 1;
        }
        for (c, (s, n)) in centres.iter_mut().zip(&sums) {
            if *n > 0 {
                *c = [s[0] / *n as f32, s[1] / *n as f32, s[2] / *n as f32];
            }
        }
    }
    let mut counts = vec![0usize; centres.len()];
    for &a in &assign {
        counts[a] += 1;
    }
    let total = points.len() as f32;
    centres
        .into_iter()
        .zip(counts)
        .filter(|(_, n)| *n as f32 >= STROKE_COLOUR_SHARE * total)
        .map(|(c, _)| c)
        .collect()
}

/// The zone of a Remove stroke on `lab` (the colours of the window,
/// `width` x `height`, placed in the source by `origin` and `scale`;
/// `subject` is the mask there): connected subject pixels of the colours
/// of the subject under the brush, grown from the stroke.
pub(crate) fn select_by_colour(
    lab: &[[f32; 3]],
    subject: &[f32],
    width: usize,
    height: usize,
    stroke: &Stroke,
    origin: (f32, f32),
    scale: f32,
) -> Plane {
    let dist = stroke_distance(stroke, origin, scale, width, height);
    let r = radius(stroke) * scale;
    let reach = r * REMOVE_REACH;
    // Already removed pixels neither give colours nor carry the selection.
    let open = |i: usize| subject[i] >= 0.25;
    let under: Vec<usize> = (0..width * height).filter(|&i| dist[i] <= r && subject[i] >= 0.5).collect();
    let candidates = stroke_colours(&under.iter().map(|&i| lab[i]).collect::<Vec<_>>());
    let flood = |seeds: Vec<usize>, joins: &dyn Fn(usize, usize) -> bool| {
        let mut region = vec![false; width * height];
        for &i in &seeds {
            region[i] = true;
        }
        let mut stack = seeds;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % width, i / width);
            let mut visit = |j: usize| {
                if !region[j] && open(j) && dist[j] <= reach && joins(i, j) {
                    region[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < width {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - width);
            }
            if y + 1 < height {
                visit(i + width);
            }
        }
        region
    };
    let smooth = |i: usize, j: usize| lab_dist(&lab[i], &lab[j]) <= EDGE_TOLERANCE;
    let part = |region: &[bool]| {
        let size = region.iter().filter(|t| **t).count().max(1);
        under.iter().filter(|&&i| region[i]).count() as f32 / size as f32
    };
    // Each colour under the brush stands for the thing it is on: what joins
    // it without a sharp edge (shading and highlights included). The thing
    // goes when the brush covered a good part of it: the wheel under a rough
    // stroke goes, the big body (or tube) the brush spilled onto does not,
    // even when the brush lies mostly on it.
    let mut taken = vec![false; width * height];
    let mut colours = Vec::new();
    let mut best: Option<(f32, [f32; 3])> = None;
    for c in &candidates {
        let seeds: Vec<usize> =
            under.iter().copied().filter(|&i| lab_dist(&lab[i], c) <= COLOUR_TOLERANCE).collect();
        let thing = flood(seeds, &smooth);
        let covered = part(&thing);
        if covered >= REMOVE_PIECE_SHARE {
            colours.push(*c);
            for (t, r) in taken.iter_mut().zip(&thing) {
                *t |= *r;
            }
        } else if best.is_none_or(|(p, _)| covered > p) {
            best = Some((covered, *c));
        }
    }
    // Nothing stands out: the pixels of the best covered colour, as far as
    // that colour goes.
    if colours.is_empty() {
        if let Some((_, c)) = best {
            let near = |i: usize| lab_dist(&lab[i], &c) <= COLOUR_TOLERANCE;
            let seeds: Vec<usize> = under.iter().copied().filter(|&i| near(i)).collect();
            let region = flood(seeds, &|i, j| smooth(i, j) && near(j));
            colours.push(c);
            taken = region;
        }
    }
    // Highlights and shading on the edge of what was taken (the light rim of
    // a glossy object) are not among the stroke's colours but run on from
    // it smoothly in the same hue: follow those, up to a brush radius further.
    let shade = |j: usize| {
        colours
            .iter()
            .any(|c| ((lab[j][1] - c[1]).powi(2) + (lab[j][2] - c[2]).powi(2)).sqrt() <= SHADE_TOLERANCE)
    };
    let extra = r.max(4.0) as u32;
    let mut depth: Vec<u32> = taken.iter().map(|t| if *t { 0 } else { u32::MAX }).collect();
    let mut queue: std::collections::VecDeque<usize> = (0..width * height).filter(|&i| taken[i]).collect();
    while let Some(i) = queue.pop_front() {
        let next = depth[i] + 1;
        if next > extra {
            continue;
        }
        let (x, y) = (i % width, i / width);
        let mut visit = |j: usize| {
            if depth[j] == u32::MAX
                && open(j)
                && dist[j] <= reach
                && lab_dist(&lab[i], &lab[j]) <= EDGE_TOLERANCE
                && shade(j)
            {
                depth[j] = next;
                taken[j] = true;
                queue.push_back(j);
            }
        };
        if x > 0 {
            visit(i - 1);
        }
        if x + 1 < width {
            visit(i + 1);
        }
        if y > 0 {
            visit(i - width);
        }
        if y + 1 < height {
            visit(i + width);
        }
    }
    // Close specks and seams (a highlight on a rim, the line between two
    // colours): grow by two pixels, then shrink back.
    let grown = distance(width, height, |i| taken[i]);
    let closed: Vec<bool> = grown.iter().map(|d| *d <= 2.0).collect();
    let outside = distance(width, height, |i| !closed[i]);
    let data = (0..width * height)
        .map(|i| {
            let fade = ((reach - dist[i]) / (FEATHER * reach)).clamp(0.0, 1.0);
            // The half-transparent rim of what goes, whatever its colour,
            // goes with it: no faint outline is left behind.
            if grown[i] <= RIM && subject[i] < 0.95 {
                return fade;
            }
            // About a pixel of soft edge on each side of the outline.
            let inside = outside[i] - 2.0;
            ((inside + 1.0) / 2.0).clamp(0.0, 1.0) * fade
        })
        .collect();
    Plane::new(width as u32, height as u32, data)
}

/// `prior` stands for the mask the stroke works on (Remove depends on it).
fn cache_key(input: &Path, stroke: &Stroke, prior: u64) -> u64 {
    let mut h = DefaultHasher::new();
    input.hash(&mut h);
    prior.hash(&mut h);
    stroke.keep.hash(&mut h);
    if let Ok(modified) = std::fs::metadata(input).and_then(|m| m.modified()) {
        modified.hash(&mut h);
    }
    stroke.size.to_bits().hash(&mut h);
    for p in &stroke.points {
        p[0].to_bits().hash(&mut h);
        p[1].to_bits().hash(&mut h);
    }
    h.finish()
}

/// The zone `stroke` selects in `rgb` (the photo at `input`) over `mask`
/// (the alpha so far, which `prior` identifies), from the cache or worked
/// out; `None` when the stroke misses the image.
pub fn zone(
    model: &Model,
    input: &Path,
    rgb: &RgbImage,
    stroke: &Stroke,
    mask: &Plane,
    prior: u64,
) -> MoryResult<Option<Arc<Zone>>> {
    let key = cache_key(input, stroke, prior);
    if let Some(z) = cached(key) {
        return Ok(Some(z));
    }
    let _work = WORK.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(z) = cached(key) {
        return Ok(Some(z));
    }
    let reach = if stroke.keep { REACH } else { REMOVE_REACH };
    let Some((x, y, ww, wh)) = window(stroke, reach, rgb.width(), rgb.height()) else { return Ok(None) };
    let crop = image::imageops::crop_imm(rgb, x, y, ww, wh).to_image();
    let scale = (WORK_MAX as f32 / ww.max(wh) as f32).min(1.0);
    let (sw, sh) = (((ww as f32 * scale).round() as u32).max(1), ((wh as f32 * scale).round() as u32).max(1));
    let selected = if stroke.keep {
        let small = engine::infer(&model.runtime, &model.file, &engine::MODEL, &crop, model.gpu)?;
        let local = refine::resize(&Plane::new(small.width, small.height, small.values), sw, sh);
        select(&local, stroke, (x as f32, y as f32), scale)
    } else {
        let small = if (sw, sh) == (ww, wh) {
            crop
        } else {
            image::imageops::resize(&crop, sw, sh, image::imageops::FilterType::Triangle)
        };
        let lab: Vec<[f32; 3]> = small.pixels().map(lab).collect();
        let window_mask = Plane::new(
            ww,
            wh,
            (y..y + wh)
                .flat_map(|row| {
                    let start = (row * mask.width + x) as usize;
                    mask.data[start..start + ww as usize].iter().copied()
                })
                .collect(),
        );
        let subject = refine::resize(&window_mask, sw, sh);
        select_by_colour(&lab, &subject.data, sw as usize, sh as usize, stroke, (x as f32, y as f32), scale)
    };
    let cover = refine::resize(&selected, ww, wh);
    let zone = Arc::new(Zone { x, y, cover });
    let mut cache = ZONES.lock().unwrap_or_else(|p| p.into_inner());
    if cache.len() >= CACHE {
        cache.remove(0);
    }
    cache.push((key, zone.clone()));
    Ok(Some(zone))
}

/// Paints `strokes` over `mask` in order. Progress runs from `from` to `to`
/// as zones are found (a new stroke costs one model run).
#[allow(clippy::too_many_arguments)]
pub fn apply_strokes(
    mask: &mut Plane,
    model: &Model,
    input: &Path,
    rgb: &RgbImage,
    strokes: &[Stroke],
    ctx: &JobContext,
    from: f32,
    to: f32,
) -> MoryResult<()> {
    let w = mask.width as usize;
    // Strokes so far, for Remove's cache key: they made the mask it sees.
    let mut prior = 0u64;
    for (n, stroke) in strokes.iter().enumerate() {
        ctx.check()?;
        let key_prior = if stroke.keep { 0 } else { prior };
        let found = zone(model, input, rgb, stroke, mask, key_prior)?;
        prior = cache_key(input, stroke, prior);
        let Some(zone) = found else { continue };
        paint(mask, w, &zone, stroke.keep);
        ctx.progress(from + (to - from) * (n + 1) as f32 / strokes.len() as f32);
    }
    Ok(())
}

fn paint(mask: &mut Plane, w: usize, zone: &Zone, keep: bool) {
    let zw = zone.cover.width as usize;
    for (k, a) in zone.cover.data.iter().enumerate() {
        if *a <= 0.0 {
            continue;
        }
        let m = &mut mask.data[(zone.y as usize + k / zw) * w + zone.x as usize + k % zw];
        *m = if keep { a + *m * (1.0 - a) } else { *m * (1.0 - a) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the model saw in a 160×120 crop: a subject square from (40, 40) to (80, 80).
    fn square() -> Plane {
        let data = (0..160 * 120)
            .map(|i| if (40..80).contains(&(i % 160)) && (40..80).contains(&(i / 160)) { 1.0 } else { 0.0 })
            .collect();
        Plane::new(160, 120, data)
    }

    fn at(m: &Plane, x: u32, y: u32) -> f32 {
        m.data[(y * m.width + x) as usize]
    }

    #[test]
    fn a_dab_inside_takes_the_object() {
        let z = select(
            &square(),
            &Stroke { keep: true, size: 20.0, points: vec![[60.0, 60.0]] },
            (0.0, 0.0),
            1.0,
        );
        // Corner to corner, though the brush only touched the middle.
        assert!(at(&z, 41, 41) > 0.99 && at(&z, 78, 78) > 0.99);
        // The background around it stays out.
        assert!(at(&z, 36, 60) < 0.01 && at(&z, 84, 60) < 0.01);
    }

    #[test]
    fn a_stroke_that_grazes_the_subject_does_not_cut_it() {
        // Erasing the wall along the square's left side, overlapping it by 3 px.
        let stroke = Stroke { keep: false, size: 16.0, points: vec![[35.0, 45.0], [35.0, 75.0]] };
        let z = select(&square(), &stroke, (0.0, 0.0), 1.0);
        assert!(at(&z, 30, 60) > 0.99 && at(&z, 39, 60) > 0.99, "wall: {}", at(&z, 39, 60));
        assert!(at(&z, 41, 60) < 0.01, "subject edge cut: {}", at(&z, 41, 60));
    }

    #[test]
    fn erasing_an_object_takes_its_soft_rim() {
        // The square with a one-pixel half-transparent rim around it.
        let mut soft = square();
        for y in 39..81 {
            for x in 39..81 {
                if !(40..80).contains(&x) || !(40..80).contains(&y) {
                    soft.data[y * 160 + x] = 0.3;
                }
            }
        }
        let erase =
            select(&soft, &Stroke { keep: false, size: 20.0, points: vec![[60.0, 60.0]] }, (0.0, 0.0), 1.0);
        assert!(at(&erase, 39, 60) > 0.99, "rim left: {}", at(&erase, 39, 60));
        let keep =
            select(&soft, &Stroke { keep: true, size: 20.0, points: vec![[60.0, 60.0]] }, (0.0, 0.0), 1.0);
        assert!((at(&keep, 39, 60) - 0.3).abs() < 0.01, "rim restored as {}", at(&keep, 39, 60));
    }

    #[test]
    fn the_brush_takes_what_is_mostly_under_it() {
        // 40 % of the dab on the subject: only the wall is erased.
        let z = select(
            &square(),
            &Stroke { keep: false, size: 20.0, points: vec![[38.0, 60.0]] },
            (0.0, 0.0),
            1.0,
        );
        assert!(at(&z, 32, 60) > 0.99 && at(&z, 42, 60) < 0.01, "{} {}", at(&z, 32, 60), at(&z, 42, 60));
        // 60 % on it: the subject is.
        let z = select(
            &square(),
            &Stroke { keep: false, size: 20.0, points: vec![[42.0, 60.0]] },
            (0.0, 0.0),
            1.0,
        );
        assert!(at(&z, 50, 60) > 0.99 && at(&z, 30, 60) < 0.01, "{} {}", at(&z, 50, 60), at(&z, 30, 60));
    }

    #[test]
    fn the_zone_stops_at_its_reach() {
        // Nothing to tell apart: the brush spreads over the background as far as REACH.
        let flat = Plane::new(300, 100, vec![0.0; 300 * 100]);
        let z =
            select(&flat, &Stroke { keep: false, size: 10.0, points: vec![[150.0, 50.0]] }, (0.0, 0.0), 1.0);
        assert!(at(&z, 150, 50) > 0.99);
        assert!(at(&z, 165, 50) > 0.99, "inside the reach: {}", at(&z, 165, 50));
        assert!(at(&z, 171, 50) < 0.01, "past the reach: {}", at(&z, 171, 50));
    }

    #[test]
    fn the_zone_follows_the_scale_of_the_working_grid() {
        // The same square at half size, the window starting at (20, 20) in the source.
        let half = refine::resize(&square(), 80, 60);
        let stroke = Stroke { keep: true, size: 20.0, points: vec![[80.0, 80.0]] };
        let z = select(&half, &stroke, (20.0, 20.0), 0.5);
        assert!(at(&z, 30, 30) > 0.99, "{}", at(&z, 30, 30));
        assert!(at(&z, 15, 30) < 0.01);
    }

    /// A red body with a wheel on it: a dark tyre ring round a grey rim.
    fn car() -> (Vec<[f32; 3]>, usize, usize) {
        let (w, h) = (200usize, 120usize);
        let red = lab(&image::Rgb([200, 30, 30]));
        let (tyre, rim) = (lab(&image::Rgb([25, 25, 28])), lab(&image::Rgb([170, 170, 175])));
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 - 100.0, (i / w) as f32 - 60.0);
                match x.hypot(y) {
                    d if d <= 15.0 => rim,
                    d if d <= 30.0 => tyre,
                    _ => red,
                }
            })
            .collect();
        (px, w, h)
    }

    #[test]
    fn remove_takes_the_wheel_by_its_colours_and_not_the_body() {
        let (lab, w, h) = car();
        // A rough stroke across the wheel that spills onto the body.
        let stroke = Stroke { keep: false, size: 24.0, points: vec![[84.0, 60.0], [116.0, 60.0]] };
        let z = select_by_colour(&lab, &vec![1.0; w * h], w, h, &stroke, (0.0, 0.0), 1.0);
        let at = |x: usize, y: usize| z.data[y * w + x];
        // Tyre and rim, also where the brush never went.
        assert!(at(100, 35) > 0.99 && at(100, 85) > 0.99, "tyre {} {}", at(100, 35), at(100, 85));
        assert!(at(100, 50) > 0.99, "rim {}", at(100, 50));
        // The body stays, right next to the wheel and where the stroke spilled over.
        assert!(at(100, 27) < 0.01, "body above {}", at(100, 27));
        assert!(at(60, 60) < 0.01 && at(140, 60) < 0.01, "{} {}", at(60, 60), at(140, 60));
    }

    #[test]
    fn remove_takes_a_smooth_highlight_on_the_rim() {
        // An orange disc whose rim brightens smoothly to a pale highlight,
        // on a dark background.
        let (w, h) = (160usize, 160usize);
        let px: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let d = ((i % w) as f32 - 80.0).hypot((i / w) as f32 - 80.0);
                if d > 50.0 {
                    lab(&image::Rgb([20, 22, 28]))
                } else {
                    let t = ((d - 30.0) / 20.0).clamp(0.0, 1.0);
                    let mix = |a: f32, b: f32| (a + (b - a) * t).round() as u8;
                    lab(&image::Rgb([mix(200.0, 255.0), mix(90.0, 200.0), mix(30.0, 150.0)]))
                }
            })
            .collect();
        let stroke = Stroke { keep: false, size: 30.0, points: vec![[75.0, 80.0], [85.0, 80.0]] };
        let z = select_by_colour(&px, &vec![1.0; w * h], w, h, &stroke, (0.0, 0.0), 1.0);
        assert!(z.data[80 * w + 128] > 0.99, "rim highlight left: {}", z.data[80 * w + 128]);
    }

    #[test]
    fn remove_does_not_run_through_a_smooth_background_into_other_objects() {
        // Two orange discs on a dark background with soft (blurred) edges.
        let (w, h) = (300usize, 120usize);
        let px: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let d = (x - 60.0).hypot(y - 60.0).min((x - 240.0).hypot(y - 60.0));
                let t = ((d - 30.0) / 12.0).clamp(0.0, 1.0);
                let mix = |a: f32, b: f32| (a + (b - a) * t).round() as u8;
                lab(&image::Rgb([mix(210.0, 20.0), mix(100.0, 22.0), mix(30.0, 28.0)]))
            })
            .collect();
        let stroke = Stroke { keep: false, size: 40.0, points: vec![[60.0, 60.0]] };
        let z = select_by_colour(&px, &vec![1.0; w * h], w, h, &stroke, (0.0, 0.0), 1.0);
        assert!(z.data[60 * w + 60] > 0.99);
        assert!(z.data[60 * w + 240] < 0.01, "the other disc: {}", z.data[60 * w + 240]);
    }

    #[test]
    fn remove_never_crosses_the_removed_background() {
        // Two orange squares; the gap between them is dark and already
        // removed. A brush wider than the left square covers some of it.
        let (w, h) = (200usize, 80usize);
        let inside =
            |x: usize, y: usize| (20..50).contains(&y) && ((20..60).contains(&x) || (100..140).contains(&x));
        let orange = lab(&image::Rgb([210, 100, 30]));
        let dark = lab(&image::Rgb([20, 22, 28]));
        let px: Vec<[f32; 3]> =
            (0..w * h).map(|i| if inside(i % w, i / w) { orange } else { dark }).collect();
        let subject: Vec<f32> = (0..w * h).map(|i| if inside(i % w, i / w) { 1.0 } else { 0.0 }).collect();
        let stroke = Stroke { keep: false, size: 60.0, points: vec![[40.0, 35.0]] };
        let z = select_by_colour(&px, &subject, w, h, &stroke, (0.0, 0.0), 1.0);
        assert!(z.data[35 * w + 40] > 0.99);
        assert!(z.data[35 * w + 120] < 0.01, "the other square: {}", z.data[35 * w + 120]);
    }

    #[test]
    fn remove_takes_the_soft_rim_of_what_goes() {
        // An orange square with a two-pixel half-transparent dark rim.
        let (w, h) = (80usize, 80usize);
        let core = |x: usize, y: usize| (20..60).contains(&x) && (20..60).contains(&y);
        let rim = |x: usize, y: usize| (18..62).contains(&x) && (18..62).contains(&y) && !core(x, y);
        let px: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                lab(&if core(i % w, i / w) { image::Rgb([210, 100, 30]) } else { image::Rgb([40, 30, 30]) })
            })
            .collect();
        let subject: Vec<f32> = (0..w * h)
            .map(|i| match (core(i % w, i / w), rim(i % w, i / w)) {
                (true, _) => 1.0,
                (_, true) => 0.4,
                _ => 0.0,
            })
            .collect();
        let stroke = Stroke { keep: false, size: 30.0, points: vec![[40.0, 40.0]] };
        let z = select_by_colour(&px, &subject, w, h, &stroke, (0.0, 0.0), 1.0);
        assert!(
            z.data[40 * w + 18] > 0.99 && z.data[40 * w + 61] > 0.99,
            "{} {}",
            z.data[40 * w + 18],
            z.data[40 * w + 61]
        );
    }

    #[test]
    fn a_brush_wider_than_the_object_takes_only_the_object() {
        // An orange drop on a magenta tube; the brush is twice the drop.
        let (w, h) = (200usize, 120usize);
        let magenta = lab(&image::Rgb([150, 20, 120]));
        let orange = lab(&image::Rgb([220, 120, 30]));
        let px: Vec<[f32; 3]> =
            (0..w * h)
                .map(|i| {
                    if ((i % w) as f32 - 100.0).hypot((i / w) as f32 - 60.0) <= 15.0 {
                        orange
                    } else {
                        magenta
                    }
                })
                .collect();
        let stroke = Stroke { keep: false, size: 60.0, points: vec![[96.0, 56.0], [104.0, 64.0]] };
        let z = select_by_colour(&px, &vec![1.0; w * h], w, h, &stroke, (0.0, 0.0), 1.0);
        assert!(z.data[60 * w + 100] > 0.99 && z.data[60 * w + 113] > 0.99);
        assert!(z.data[60 * w + 125] < 0.01, "the tube: {}", z.data[60 * w + 125]);
    }

    #[test]
    fn a_drop_on_a_shaded_tube_goes_and_the_tube_stays() {
        // The tube is shaded top to bottom; the drop on it is a flat orange.
        let (w, h) = (240usize, 120usize);
        let px: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                if (x - 120.0).hypot(y - 60.0) <= 15.0 {
                    lab(&image::Rgb([220, 120, 30]))
                } else {
                    let t = y / h as f32;
                    lab(&image::Rgb([(90.0 + 120.0 * t) as u8, 10, (70.0 + 100.0 * t) as u8]))
                }
            })
            .collect();
        let stroke = Stroke { keep: false, size: 50.0, points: vec![[116.0, 56.0], [124.0, 64.0]] };
        let z = select_by_colour(&px, &vec![1.0; w * h], w, h, &stroke, (0.0, 0.0), 1.0);
        assert!(z.data[60 * w + 120] > 0.99 && z.data[60 * w + 133] > 0.99, "drop");
        assert!(z.data[60 * w + 140] < 0.01, "the tube: {}", z.data[60 * w + 140]);
        assert!(z.data[30 * w + 120] < 0.01, "the tube above: {}", z.data[30 * w + 120]);
    }

    #[test]
    fn remove_stops_at_its_reach_on_a_flat_colour() {
        let flat = vec![lab(&image::Rgb([90, 140, 200])); 400 * 100];
        let stroke = Stroke { keep: false, size: 10.0, points: vec![[200.0, 50.0]] };
        let z = select_by_colour(&flat, &vec![1.0; 400 * 100], 400, 100, &stroke, (0.0, 0.0), 1.0);
        assert!(z.data[50 * 400 + 215] > 0.99, "{}", z.data[50 * 400 + 215]);
        assert!(z.data[50 * 400 + 225] < 0.01, "{}", z.data[50 * 400 + 225]);
    }

    #[test]
    fn painting_keeps_and_erases() {
        let mut mask = Plane::new(4, 1, vec![0.0, 0.5, 1.0, 1.0]);
        let zone = Zone { x: 1, y: 0, cover: Plane::new(2, 1, vec![1.0, 0.5]) };
        paint(&mut mask, 4, &zone, false);
        assert_eq!(mask.data, vec![0.0, 0.0, 0.5, 1.0]);
        paint(&mut mask, 4, &zone, true);
        assert_eq!(mask.data, vec![0.0, 1.0, 0.75, 1.0]);
    }

    #[test]
    fn stroke_json_matches_the_frontend() {
        let s: Stroke = serde_json::from_str(r#"{"keep":false,"size":12,"points":[[1,2],[3,4]]}"#).unwrap();
        assert_eq!((s.keep, s.size, s.points[1]), (false, 12.0, [3.0, 4.0]));
    }
}
