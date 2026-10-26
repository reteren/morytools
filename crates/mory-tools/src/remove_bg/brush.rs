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
fn window(stroke: &Stroke, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    let first = stroke.points.first()?;
    let reach = radius(stroke) * REACH;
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

fn cache_key(input: &Path, stroke: &Stroke) -> u64 {
    let mut h = DefaultHasher::new();
    input.hash(&mut h);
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

/// The zone `stroke` selects in `rgb` (the photo at `input`), from the cache
/// or from the model; `None` when the stroke misses the image.
pub fn zone(model: &Model, input: &Path, rgb: &RgbImage, stroke: &Stroke) -> MoryResult<Option<Arc<Zone>>> {
    let key = cache_key(input, stroke);
    if let Some(z) = cached(key) {
        return Ok(Some(z));
    }
    let _work = WORK.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(z) = cached(key) {
        return Ok(Some(z));
    }
    let Some((x, y, ww, wh)) = window(stroke, rgb.width(), rgb.height()) else { return Ok(None) };
    let crop = image::imageops::crop_imm(rgb, x, y, ww, wh).to_image();
    let small = engine::infer(&model.runtime, &model.file, &engine::MODEL, &crop, model.gpu)?;
    let scale = (WORK_MAX as f32 / ww.max(wh) as f32).min(1.0);
    let (sw, sh) = (((ww as f32 * scale).round() as u32).max(1), ((wh as f32 * scale).round() as u32).max(1));
    let local = refine::resize(&Plane::new(small.width, small.height, small.values), sw, sh);
    let cover = refine::resize(&select(&local, stroke, (x as f32, y as f32), scale), ww, wh);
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
    for (n, stroke) in strokes.iter().enumerate() {
        ctx.check()?;
        let Some(zone) = zone(model, input, rgb, stroke)? else { continue };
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
