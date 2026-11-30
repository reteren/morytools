//! The Keep / Remove brush takes the *thing* under the stroke (D-106).
//!
//! A stroke is a set of points on something. SAM 2 is asked what is there and
//! offers up to three things (a part, a bigger part, the whole); the one the
//! stroke fits best is taken with its whole outline, however far it goes.
//! The brush size says how close to look: the model sees about what is on
//! screen around the brush, so a small brush zoomed in picks small things.
//!
//! Only what the stroke can change counts. Remove points at what is still
//! the subject, Keep at what is gone, so spilling over the edge does no harm.
//!
//! The thing is then looked at again in a crop of its own, its edge follows
//! the photo (guided filter), and the thin slivers between it and what was
//! there before go with it.

use image::{GrayImage, RgbImage};
use mory_core::MoryResult;
use serde::{Deserialize, Serialize};

use super::refine::{self, Plane};
use super::sam::{Candidate, CELLS, POINTS};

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

/// The model sees this many brush diameters around the stroke.
const VIEW: f32 = 32.0;
/// …but at least this many pixels.
const MIN_VIEW: f32 = 256.0;
/// Views larger than this share of the picture are the whole picture. A slow
/// encoder (CPU) looks closer only when the thing would be tiny otherwise.
const WHOLE: f32 = 0.7;
const WHOLE_SLOW: f32 = 0.25;
/// Longest side of the grid a thing is picked on.
const GRID: u32 = 512;
/// Longest side its edge is worked out on.
const EDGE: u32 = 1536;
/// Less sure than this, the zone stays within [`UNSURE_REACH`] brush radii.
const UNSURE: f32 = 0.35;
const UNSURE_REACH: f32 = 3.0;
/// A thing that is this share of all there is to change is passed over for a
/// smaller one, unless the smaller ones are much worse.
const SWALLOWS: f32 = 0.9;
const SWALLOWS_WORSE: f32 = 0.45;
/// This much of the brush's radius says what the stroke is on.
const CORE: f32 = 0.4;
/// Where on the brush's radius its breadth is asked about.
const BREADTH: f32 = 0.6;
/// A second look must agree with the first this well (IoU).
const AGREES: f32 = 0.8;

/// A window of the picture, in source pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn whole(width: u32, height: u32) -> Self {
        Self { x: 0, y: 0, w: width, h: height }
    }
}

/// The model, looking at windows of one picture.
pub trait Eyes {
    /// What is at `points` (source pixels) in `view`.
    fn ask(&mut self, view: Rect, points: &[[f32; 2]], prior: Option<&Plane>) -> MoryResult<Vec<Candidate>>;
    /// Looking at a new window is cheap (the encoder is on the graphics card).
    fn fast(&self) -> bool;
}

/// How strongly one stroke applies, 0–1, inside the window at `(x, y)`.
#[derive(Debug, Clone)]
pub struct Zone {
    pub x: u32,
    pub y: u32,
    pub cover: Plane,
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

/// Connected pieces (4-neighbours) of `on`: each pixel's piece (`u32::MAX`
/// off it) and the pieces' sizes.
fn pieces(on: &[bool], w: usize) -> (Vec<u32>, Vec<usize>) {
    let mut id = vec![u32::MAX; on.len()];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..on.len() {
        if !on[start] || id[start] != u32::MAX {
            continue;
        }
        let piece = sizes.len() as u32;
        let mut size = 0;
        id[start] = piece;
        stack.push(start);
        while let Some(i) = stack.pop() {
            size += 1;
            let x = i % w;
            let mut visit = |j: usize| {
                if on[j] && id[j] == u32::MAX {
                    id[j] = piece;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if i >= w {
                visit(i - w);
            }
            if i + w < on.len() {
                visit(i + w);
            }
        }
        sizes.push(size);
    }
    (id, sizes)
}

/// Drops the pieces of `on` the stroke does not touch (small ones: a thing
/// split by what stands in front of it stays whole) and fills small holes.
fn tidy(on: &mut [bool], w: usize, touched: &[bool]) {
    let (id, sizes) = pieces(on, w);
    let mut hit = vec![false; sizes.len()];
    for (i, p) in id.iter().enumerate() {
        if *p != u32::MAX && touched[i] {
            hit[*p as usize] = true;
        }
    }
    let main = sizes.iter().zip(&hit).filter(|(_, h)| **h).map(|(s, _)| *s).max();
    // The stroke missed all of it: the biggest piece stands for the thing.
    let main = main.or_else(|| sizes.iter().copied().max()).unwrap_or(0);
    for (i, p) in id.iter().enumerate() {
        if *p != u32::MAX && !hit[*p as usize] && (sizes[*p as usize] as f32) < 0.15 * main as f32 {
            on[i] = false;
        }
    }
    let total = on.iter().filter(|v| **v).count();
    let off: Vec<bool> = on.iter().map(|v| !v).collect();
    let (id, sizes) = pieces(&off, w);
    for (i, p) in id.iter().enumerate() {
        if *p != u32::MAX && (sizes[*p as usize] as f32) < 0.004 * total as f32 {
            on[i] = true;
        }
    }
}

/// `plane` (values over `from`) sampled over `to`, `w`×`h`.
fn resample(plane: &Plane, from: Rect, to: Rect, w: u32, h: u32) -> Plane {
    let (pw, ph) = (plane.width as f32, plane.height as f32);
    let axis = |n: u32, t0: u32, tn: u32, f0: u32, fn_: u32, cells: f32| -> Vec<(usize, usize, f32)> {
        (0..n)
            .map(|k| {
                let at = t0 as f32 + (k as f32 + 0.5) * tn as f32 / n as f32 - f0 as f32;
                let s = (at * cells / fn_ as f32 - 0.5).clamp(0.0, cells - 1.0);
                (s as usize, (s as usize + 1).min(cells as usize - 1), s.fract())
            })
            .collect()
    };
    let xs = axis(w, to.x, to.w, from.x, from.w, pw);
    let ys = axis(h, to.y, to.h, from.y, from.h, ph);
    let pw = plane.width as usize;
    let mut data = Vec::with_capacity(w as usize * h as usize);
    for &(y0, y1, ty) in &ys {
        let (r0, r1) = (&plane.data[y0 * pw..(y0 + 1) * pw], &plane.data[y1 * pw..(y1 + 1) * pw]);
        for &(x0, x1, tx) in &xs {
            let top = r0[x0] + (r0[x1] - r0[x0]) * tx;
            let bottom = r1[x0] + (r1[x1] - r1[x0]) * tx;
            data.push(top + (bottom - top) * ty);
        }
    }
    Plane::new(w, h, data)
}

/// `rect` of the mask, scaled down to `w`×`h` (nearest).
fn mask_at(alpha: &GrayImage, rect: Rect, w: u32, h: u32) -> Vec<u8> {
    let raw = alpha.as_raw();
    let aw = alpha.width() as usize;
    let xs: Vec<usize> = (0..w).map(|x| (rect.x + (2 * x + 1) * rect.w / (2 * w)) as usize).collect();
    let mut out = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        let row = (rect.y + (2 * y + 1) * rect.h / (2 * h)) as usize * aw;
        out.extend(xs.iter().map(|x| raw[row + x]));
    }
    out
}

/// `rect` fitted into `longest`: width, height and scale.
fn fit(rect: Rect, longest: u32) -> (u32, u32, f32) {
    let scale = (longest as f32 / rect.w.max(rect.h) as f32).min(1.0);
    let side = |n: u32| ((n as f32 * scale).round() as u32).max(1);
    (side(rect.w), side(rect.h), scale)
}

/// Up to [`POINTS`] points spread evenly along the stroke, those `wanted`
/// when there are any.
fn samples(stroke: &Stroke, wanted: impl Fn([f32; 2]) -> bool) -> Vec<[f32; 2]> {
    let step = (stroke.size / 8.0).max(1.0);
    let mut line = vec![stroke.points[0]];
    for pair in stroke.points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) / step).ceil().clamp(1.0, 512.0) as usize;
        line.extend((1..=n).map(|k| {
            let t = k as f32 / n as f32;
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        }));
    }
    let good: Vec<[f32; 2]> = line.iter().copied().filter(|p| wanted(*p)).collect();
    let line = if good.is_empty() { line } else { good };
    // A dab or a short stroke needs no crowd of points on one spot.
    let first = line[0];
    let spread = line.iter().map(|p| (p[0] - first[0]).hypot(p[1] - first[1])).fold(0.0, f32::max);
    let count = ((spread / stroke.size.max(1.0) * 2.0) as usize + 1).clamp(1, POINTS).min(line.len());
    (0..count).map(|k| line[(2 * k + 1) * line.len() / (2 * count)]).collect()
}

/// The window the model looks at first: about what the brush's user sees.
/// Sizes and places are snapped, so neighbouring strokes share one look.
fn first_view(stroke: &Stroke, width: u32, height: u32, fast: bool) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &stroke.points {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let span = (x1 - x0).max(y1 - y0);
    let wanted = (stroke.size * VIEW).max(span * 2.0).max(MIN_VIEW);
    view_around([(x0 + x1) / 2.0, (y0 + y1) / 2.0], wanted, width, height, fast)
}

fn view_around(centre: [f32; 2], wanted: f32, width: u32, height: u32, fast: bool) -> Rect {
    let side = 2f32.powf((wanted.log2() * 2.0).ceil() / 2.0);
    let whole = if fast { WHOLE } else { WHOLE_SLOW };
    if side >= whole * width.max(height) as f32 {
        return Rect::whole(width, height);
    }
    let place = |c: f32, limit: u32| {
        let len = (side as u32).min(limit);
        let grid = side / 4.0;
        let at = ((c - len as f32 / 2.0) / grid).round() * grid;
        (at.clamp(0.0, (limit - len) as f32) as u32, len)
    };
    let (x, w) = place(centre[0], width);
    let (y, h) = place(centre[1], height);
    Rect { x, y, w, h }
}

/// The thing a stroke is on, as the model drew it over `view`.
struct Thing {
    view: Rect,
    logits: Plane,
    quality: f32,
}

/// Where the thing is on the `w`×`h` grid over `view`.
fn region(logits: &Plane, w: u32, h: u32, foot: &[bool]) -> Vec<bool> {
    let mut on: Vec<bool> = refine::resize(logits, w, h).data.iter().map(|v| *v > 0.0).collect();
    tidy(&mut on, w as usize, foot);
    on
}

/// Asks for the thing under `stroke`, growing the view while it is cut off.
fn find(eyes: &mut dyn Eyes, alpha: &GrayImage, stroke: &Stroke) -> MoryResult<Option<Thing>> {
    let (width, height) = alpha.dimensions();
    let changes = |a: u8| if stroke.keep { a < 128 } else { a >= 128 };
    let inside = |p: [f32; 2]| p[0] >= 0.0 && p[1] >= 0.0 && p[0] < width as f32 && p[1] < height as f32;
    let points = samples(stroke, |p| inside(p) && changes(alpha.get_pixel(p[0] as u32, p[1] as u32)[0]));
    let mut points: Vec<[f32; 2]> = points.into_iter().filter(|p| inside(*p)).collect();
    if points.is_empty() {
        return Ok(None);
    }
    let mut spread = false;
    let mut view = first_view(stroke, width, height, eyes.fast());
    for attempt in 0.. {
        let (w, h, scale) = fit(view, GRID);
        let dist = stroke_distance(stroke, (view.x as f32, view.y as f32), scale, w as usize, h as usize);
        let open: Vec<bool> = mask_at(alpha, view, w, h).into_iter().map(changes).collect();
        let r = (stroke.size / 2.0 * scale).max(0.7);
        let brushed: Vec<bool> = dist.iter().map(|d| *d <= r).collect();
        let mut foot: Vec<bool> = brushed.iter().zip(&open).map(|(b, o)| *b && *o).collect();
        if !foot.contains(&true) {
            foot = brushed;
        }
        // Only the middle of the brush votes: its rim spills over edges.
        let core: Vec<bool> = foot.iter().zip(&dist).map(|(f, d)| *f && *d <= (r * CORE).max(0.7)).collect();
        let core = if core.contains(&true) { core } else { foot.clone() };
        let footprint = core.iter().filter(|v| **v).count().max(1) as f32;
        let all = open.iter().filter(|v| **v).count().max(1) as f32;

        let rated: Vec<(f32, bool, f32, Vec<bool>, Candidate)> = eyes
            .ask(view, &points, None)?
            .into_iter()
            .map(|c| {
                let on = region(&c.logits, w, h, &foot);
                let at = |p: &[f32; 2]| {
                    let gx = (((p[0] - view.x as f32) * scale) as usize).min(w as usize - 1);
                    let gy = (((p[1] - view.y as f32) * scale) as usize).min(h as usize - 1);
                    on[gy * w as usize + gx]
                };
                let hits = points.iter().filter(|p| at(p)).count() as f32 / points.len() as f32;
                let covered = on.iter().zip(&core).filter(|(o, f)| **o && **f).count() as f32 / footprint;
                let taken = on.iter().zip(&open).filter(|(o, f)| **o && **f).count() as f32 / all;
                let score = c.quality.max(0.01) * (0.2 + 0.8 * hits) * (0.5 + 0.5 * covered);
                (score, taken > SWALLOWS, covered, on, c)
            })
            .filter(|r| r.3.contains(&true))
            .collect();
        let Some(top) = rated.iter().map(|r| r.0).reduce(f32::max) else { return Ok(None) };
        let smaller =
            rated.iter().filter(|r| !r.1 && r.0 >= top * SWALLOWS_WORSE).map(|r| r.0).reduce(f32::max);
        let want = smaller.unwrap_or(top);
        let (_, _, covered, on, best) = rated.into_iter().find(|r| r.0 == want).expect("rated");

        // A speck in the middle of a big brush: ask with the brush's breadth.
        if covered < 0.5 && !spread && points.len() <= POINTS - 4 {
            spread = true;
            let reach = stroke.size / 2.0 * BREADTH;
            let middle = points[points.len() / 2];
            let ring = [(reach, 0.0), (-reach, 0.0), (0.0, reach), (0.0, -reach)];
            points.extend(
                ring.iter()
                    .map(|o| [middle[0] + o.0, middle[1] + o.1])
                    .filter(|p| inside(*p) && changes(alpha.get_pixel(p[0] as u32, p[1] as u32)[0])),
            );
            continue;
        }

        // Cut off by the view's own border: look at more of the picture.
        let (w, h) = (w as usize, h as usize);
        let cut = (0..h)
            .filter(|y| (view.x > 0 && on[y * w]) || (view.x + view.w < width && on[y * w + w - 1]))
            .count()
            + (0..w)
                .filter(|x| (view.y > 0 && on[*x]) || (view.y + view.h < height && on[(h - 1) * w + x]))
                .count();
        if cut > (w + h) / 50 && attempt < 3 && view != Rect::whole(width, height) {
            let centre = [view.x as f32 + view.w as f32 / 2.0, view.y as f32 + view.h as f32 / 2.0];
            let wanted = if attempt == 2 { f32::MAX / 4.0 } else { view.w.max(view.h) as f32 * 2.0 };
            view = view_around(centre, wanted, width, height, eyes.fast());
            continue;
        }
        return Ok(Some(Thing { view, logits: best.logits, quality: best.quality }));
    }
    Ok(None)
}

/// The window around a thing, with a margin for its edge.
fn bounds(thing: &Thing, stroke: &Stroke, margin: f32, width: u32, height: u32) -> Option<Rect> {
    let (w, h, scale) = fit(thing.view, GRID);
    let origin = (thing.view.x as f32, thing.view.y as f32);
    let r = (stroke.size / 2.0 * scale).max(0.7);
    let foot: Vec<bool> =
        stroke_distance(stroke, origin, scale, w as usize, h as usize).iter().map(|d| *d <= r).collect();
    let on = region(&thing.logits, w, h, &foot);
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (i, _) in on.iter().enumerate().filter(|(_, o)| **o) {
        let (x, y) = (i as u32 % w, i as u32 / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
    }
    if x0 == u32::MAX {
        return None;
    }
    let grow = (x1 - x0).max(y1 - y0) as f32 * margin + 6.0;
    let lo = |v: u32, o: f32| (o + (v as f32 - grow) / scale).max(0.0) as u32;
    let hi = |v: u32, o: f32, limit: u32| ((o + (v as f32 + grow) / scale).ceil() as u32).min(limit);
    let (x, y) = (lo(x0, origin.0), lo(y0, origin.1));
    Some(Rect { x, y, w: hi(x1, origin.0, width).max(x + 1) - x, h: hi(y1, origin.1, height).max(y + 1) - y })
}

/// `rect` grown to a coarse grid, so a stroke that goes on over the same
/// thing is answered from the same look.
fn snapped(rect: Rect, width: u32, height: u32) -> Rect {
    let grid = (rect.w.max(rect.h).next_power_of_two() / 16).max(8);
    let (x, y) = (rect.x / grid * grid, rect.y / grid * grid);
    let end = |v: u32, limit: u32| (v.div_ceil(grid) * grid).min(limit);
    Rect { x, y, w: end(rect.x + rect.w, width) - x, h: end(rect.y + rect.h, height) - y }
}

/// Looks at the thing again in a crop of its own: the mask has four times
/// the detail, or ten, when the thing is small in the first view.
fn look_closer(
    eyes: &mut dyn Eyes,
    thing: Thing,
    stroke: &Stroke,
    width: u32,
    height: u32,
) -> MoryResult<Thing> {
    let Some(crop) = bounds(&thing, stroke, 0.15, width, height) else { return Ok(thing) };
    let crop = snapped(crop, width, height);
    if crop.w.max(crop.h) as f32 > 0.75 * thing.view.w.max(thing.view.h) as f32 {
        return Ok(thing);
    }
    let cells = CELLS as u32;
    let prior = resample(&thing.logits, thing.view, crop, cells, cells);
    let within = |p: [f32; 2]| {
        let (x, y) = (p[0] - crop.x as f32, p[1] - crop.y as f32);
        x >= 0.0 && y >= 0.0 && x < crop.w as f32 && y < crop.h as f32 && {
            let cx = (x * CELLS as f32 / crop.w as f32) as usize;
            let cy = (y * CELLS as f32 / crop.h as f32) as usize;
            prior.data[cy.min(CELLS - 1) * CELLS + cx.min(CELLS - 1)] > 0.0
        }
    };
    let points: Vec<[f32; 2]> = samples(stroke, within).into_iter().filter(|p| within(*p)).collect();
    if points.is_empty() {
        return Ok(thing);
    }
    let agreement = |c: &Candidate| {
        let (mut both, mut any) = (0u32, 0u32);
        for (a, b) in c.logits.data.iter().zip(&prior.data) {
            both += (*a > 0.0 && *b > 0.0) as u32;
            any += (*a > 0.0 || *b > 0.0) as u32;
        }
        both as f32 / any.max(1) as f32
    };
    let best = eyes
        .ask(crop, &points, Some(&prior))?
        .into_iter()
        .map(|c| (agreement(&c), c))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    Ok(match best {
        Some((agrees, c)) if agrees >= AGREES => {
            Thing { view: crop, logits: c.logits, quality: thing.quality }
        }
        _ => thing,
    })
}

/// The part of `on` no wider than `2 * r` that lies within `near` of the
/// zone: what an edge a pixel or two off leaves behind.
fn slivers(on: &[bool], zone: &[f32], w: usize, h: usize, r: f32, near: f32) -> Vec<bool> {
    let depth = distance(w, h, |i| !on[i]);
    let core = distance(w, h, |i| depth[i] > r);
    let from_zone = distance(w, h, |i| zone[i] >= 0.5);
    (0..w * h).map(|i| on[i] && core[i] > r + 1.0 && from_zone[i] <= near).collect()
}

/// The zone's soft edge at (up to) full detail.
fn finish(thing: &Thing, rgb: &RgbImage, alpha: &GrayImage, stroke: &Stroke) -> Option<Zone> {
    let (width, height) = alpha.dimensions();
    let rect = bounds(thing, stroke, 0.04, width, height)?;
    let (w, h, scale) = fit(rect, EDGE);
    let (gw, gh) = (w as usize, h as usize);
    let dist = stroke_distance(stroke, (rect.x as f32, rect.y as f32), scale, gw, gh);
    let r = (stroke.size / 2.0 * scale).max(0.7);
    let touched: Vec<bool> = dist.iter().map(|d| *d <= r).collect();
    let mut on: Vec<bool> =
        resample(&thing.logits, thing.view, rect, w, h).data.iter().map(|v| *v > 0.0).collect();
    tidy(&mut on, gw, &touched);

    // One cell of the model's mask, in working pixels: how far off it may be.
    let cell = (thing.view.w.max(thing.view.h) as f32 / CELLS as f32 * scale).max(1.0);
    let crop = image::imageops::crop_imm(rgb, rect.x, rect.y, rect.w, rect.h).to_image();
    let crop = if (w, h) == (rect.w, rect.h) {
        crop
    } else {
        image::imageops::resize(&crop, w, h, image::imageops::FilterType::Triangle)
    };
    let hard = Plane::new(w, h, on.iter().map(|v| *v as u8 as f32).collect());
    let radius = (cell * 1.5).round().clamp(2.0, 16.0) as u32;
    let guided = refine::guided_filter(&refine::luma(&crop), &hard, radius, 5e-4);
    let inner = distance(gw, gh, |i| !on[i]);
    let outer = distance(gw, gh, |i| on[i]);
    // Remove leans outwards and Keep stays even: no faint rim is left behind.
    let (lo, hi) = if stroke.keep { (0.2, 0.8) } else { (0.1, 0.6) };
    let band = cell * 1.5 + 1.0;
    let mut zone: Vec<f32> = (0..gw * gh)
        .map(|i| {
            if inner[i] > band {
                return 1.0;
            }
            if outer[i] > band {
                return 0.0;
            }
            ((guided.data[i] - lo) / (hi - lo)).clamp(0.0, 1.0)
        })
        .collect();
    if thing.quality < UNSURE {
        let reach = r * UNSURE_REACH;
        for (z, d) in zone.iter_mut().zip(&dist) {
            *z *= ((reach - d) / (0.15 * reach).max(1.0)).clamp(0.0, 1.0);
        }
    }
    let before = mask_at(alpha, rect, w, h);
    let left: Vec<bool> = zone
        .iter()
        .zip(&before)
        .map(|(z, a)| {
            let a = *a as f32 / 255.0;
            if stroke.keep {
                (1.0 - a) * (1.0 - z) > 0.1
            } else {
                a * (1.0 - z) > 0.1
            }
        })
        .collect();
    // Keep may bridge more: between two kept things there is rarely a real gap.
    let thin = if stroke.keep { (cell * 1.5).clamp(2.0, 6.0) } else { cell.clamp(1.5, 4.0) };
    let rim = slivers(&left, &zone, gw, gh, thin, thin * 3.0 + 1.0);
    for (z, s) in zone.iter_mut().zip(rim) {
        if s {
            *z = 1.0;
        }
    }
    let cover = refine::resize(&Plane::new(w, h, zone), rect.w, rect.h);
    Some(Zone { x: rect.x, y: rect.y, cover })
}

/// What `stroke` takes from the picture `rgb` with the mask `alpha`; `None`
/// when it misses. The same answer while the stroke is drawn and when it is
/// done: what is shown is what is taken.
pub fn zone(
    eyes: &mut dyn Eyes,
    rgb: &RgbImage,
    alpha: &GrayImage,
    stroke: &Stroke,
) -> MoryResult<Option<Zone>> {
    if stroke.points.is_empty() {
        return Ok(None);
    }
    let Some(mut thing) = find(eyes, alpha, stroke)? else { return Ok(None) };
    if eyes.fast() {
        thing = look_closer(eyes, thing, stroke, alpha.width(), alpha.height())?;
    }
    Ok(finish(&thing, rgb, alpha, stroke))
}

/// Paints `zone` into `mask`.
pub fn paint(mask: &mut GrayImage, zone: &Zone, keep: bool) {
    let w = mask.width() as usize;
    let zw = zone.cover.width as usize;
    let raw: &mut [u8] = mask;
    for (row, line) in zone.cover.data.chunks_exact(zw).enumerate() {
        let start = (zone.y as usize + row) * w + zone.x as usize;
        for (m, z) in raw[start..start + zw].iter_mut().zip(line) {
            if *z > 0.0 {
                let a = *m as f32;
                *m = if keep { a.max(z * 255.0) } else { a * (1.0 - z) }.round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of rectangles: each ask answers with the ones under the
    /// first point, smallest first, as the model does.
    struct Fake {
        size: (u32, u32),
        things: Vec<(Rect, f32)>,
        views: Vec<Rect>,
        fast: bool,
    }

    impl Fake {
        fn new(things: &[(u32, u32, u32, u32, f32)]) -> Self {
            let things = things.iter().map(|&(x, y, w, h, q)| (Rect { x, y, w, h }, q)).collect();
            Self { size: (400, 300), things, views: Vec::new(), fast: true }
        }

        fn rgb(&self) -> RgbImage {
            RgbImage::from_fn(self.size.0, self.size.1, |x, y| {
                let n =
                    self.things.iter().rposition(|(r, _)| has(r, x as f32, y as f32)).map_or(0, |n| n + 1);
                image::Rgb([(n * 60) as u8, 255 - (n * 70) as u8, 90])
            })
        }
    }

    fn has(r: &Rect, x: f32, y: f32) -> bool {
        x >= r.x as f32 && y >= r.y as f32 && x < (r.x + r.w) as f32 && y < (r.y + r.h) as f32
    }

    impl Eyes for Fake {
        fn ask(&mut self, view: Rect, points: &[[f32; 2]], _: Option<&Plane>) -> MoryResult<Vec<Candidate>> {
            self.views.push(view);
            let p = points[0];
            Ok(self
                .things
                .iter()
                .filter(|(r, _)| has(r, p[0], p[1]))
                .map(|(r, q)| Candidate {
                    logits: refine::plane(256, 256, |x, y| {
                        let sx = view.x as f32 + (x as f32 + 0.5) * view.w as f32 / 256.0;
                        let sy = view.y as f32 + (y as f32 + 0.5) * view.h as f32 / 256.0;
                        if has(r, sx, sy) {
                            8.0
                        } else {
                            -8.0
                        }
                    }),
                    quality: *q,
                })
                .collect())
        }

        fn fast(&self) -> bool {
            self.fast
        }
    }

    fn stroke(keep: bool, size: f32, points: &[[f32; 2]]) -> Stroke {
        Stroke { keep, size, points: points.to_vec() }
    }

    fn apply(eyes: &mut Fake, mask: &mut GrayImage, s: &Stroke) {
        let rgb = eyes.rgb();
        if let Some(z) = zone(eyes, &rgb, mask, s).unwrap() {
            paint(mask, &z, s.keep);
        }
    }

    fn full(v: u8) -> GrayImage {
        GrayImage::from_pixel(400, 300, image::Luma([v]))
    }

    #[test]
    fn a_dab_takes_the_whole_thing_and_nothing_else() {
        let mut eyes = Fake::new(&[(60, 40, 220, 200, 0.95)]);
        let mut mask = full(255);
        apply(&mut eyes, &mut mask, &stroke(false, 10.0, &[[100.0, 100.0]]));
        // Corner to corner, far beyond the brush.
        for (x, y) in [(62, 42), (277, 42), (62, 237), (277, 237)] {
            assert_eq!(mask.get_pixel(x, y)[0], 0, "{x},{y}");
        }
        for (x, y) in [(50, 100), (290, 100), (100, 30), (100, 250)] {
            assert_eq!(mask.get_pixel(x, y)[0], 255, "{x},{y}");
        }
    }

    #[test]
    fn keep_brings_a_thing_back() {
        let mut eyes = Fake::new(&[(60, 40, 120, 100, 0.95)]);
        let mut mask = full(0);
        apply(&mut eyes, &mut mask, &stroke(true, 10.0, &[[100.0, 100.0]]));
        assert_eq!(mask.get_pixel(64, 44)[0], 255);
        assert_eq!(mask.get_pixel(300, 200)[0], 0);
    }

    #[test]
    fn the_candidate_under_the_whole_stroke_wins() {
        // A wheel on a car: the stroke runs over the car, starting on the wheel.
        let mut eyes = Fake::new(&[(60, 40, 40, 40, 0.8), (40, 30, 200, 120, 0.8)]);
        let mut mask = full(255);
        apply(&mut eyes, &mut mask, &stroke(false, 10.0, &[[80.0, 60.0], [220.0, 60.0]]));
        assert_eq!(mask.get_pixel(200, 120)[0], 0);
        // A dab on the wheel takes the better rated one.
        let mut eyes = Fake::new(&[(60, 40, 40, 40, 0.9), (40, 30, 200, 120, 0.5)]);
        let mut mask = full(255);
        apply(&mut eyes, &mut mask, &stroke(false, 10.0, &[[80.0, 60.0]]));
        assert_eq!(mask.get_pixel(80, 60)[0], 0);
        assert_eq!(mask.get_pixel(200, 120)[0], 255);
    }

    #[test]
    fn remove_passes_over_a_thing_that_is_all_of_the_subject() {
        let mut eyes = Fake::new(&[(60, 40, 40, 40, 0.6), (40, 30, 200, 120, 0.95)]);
        let mut mask = GrayImage::from_fn(400, 300, |x, y| {
            image::Luma([if has(&Rect { x: 40, y: 30, w: 200, h: 120 }, x as f32, y as f32) {
                255
            } else {
                0
            }])
        });
        apply(&mut eyes, &mut mask, &stroke(false, 10.0, &[[80.0, 60.0]]));
        assert_eq!(mask.get_pixel(80, 60)[0], 0);
        assert_eq!(mask.get_pixel(200, 120)[0], 255);
    }

    #[test]
    fn points_stand_on_what_the_stroke_can_change() {
        // Most of the stroke lies on removed background left of the subject.
        let mut eyes = Fake::new(&[(0, 0, 200, 300, 0.95), (200, 100, 60, 60, 0.95)]);
        let mut mask = GrayImage::from_fn(400, 300, |x, _| image::Luma([if x >= 200 { 255 } else { 0 }]));
        apply(&mut eyes, &mut mask, &stroke(false, 10.0, &[[100.0, 130.0], [230.0, 130.0]]));
        assert_eq!(mask.get_pixel(255, 155)[0], 0);
        assert_eq!(mask.get_pixel(300, 130)[0], 255);
    }

    #[test]
    fn an_unsure_answer_stays_near_the_brush() {
        let mut eyes = Fake::new(&[(20, 20, 360, 260, 0.2)]);
        let mut mask = full(255);
        apply(&mut eyes, &mut mask, &stroke(false, 20.0, &[[200.0, 150.0]]));
        assert_eq!(mask.get_pixel(200, 150)[0], 0);
        assert_eq!(mask.get_pixel(240, 150)[0], 255);
    }

    #[test]
    fn a_thin_rim_left_around_the_thing_goes_with_it() {
        // The subject is two pixels larger than what the model drew.
        let mut eyes = Fake::new(&[(60, 40, 120, 100, 0.95)]);
        let mut mask = GrayImage::from_fn(400, 300, |x, y| {
            let rim = has(&Rect { x: 58, y: 38, w: 124, h: 104 }, x as f32, y as f32);
            image::Luma([if rim || x >= 300 { 255 } else { 0 }])
        });
        apply(&mut eyes, &mut mask, &stroke(false, 10.0, &[[100.0, 100.0]]));
        for (x, y) in (50..190).flat_map(|x| (30..150).map(move |y| (x, y))) {
            assert!(mask.get_pixel(x, y)[0] == 0, "{x},{y}: {}", mask.get_pixel(x, y)[0]);
        }
        assert_eq!(mask.get_pixel(350, 100)[0], 255);
    }

    #[test]
    fn a_small_brush_looks_closer_and_the_view_grows_with_the_thing() {
        let mut eyes = Fake::new(&[(100, 100, 1500, 1200, 0.95)]);
        eyes.size = (3000, 2000);
        let rgb = eyes.rgb();
        let mask = GrayImage::from_pixel(3000, 2000, image::Luma([255]));
        let s = stroke(false, 10.0, &[[400.0, 400.0]]);
        let z = zone(&mut eyes, &rgb, &mask, &s).unwrap().unwrap();
        assert!(eyes.views[0].w < 600, "{:?}", eyes.views);
        assert_eq!(*eyes.views.get(1).unwrap(), eyes.views[1]);
        assert!(z.cover.width >= 1500 && z.cover.height >= 1200);
        // A slow encoder does not zoom in for that.
        eyes.views.clear();
        eyes.fast = false;
        zone(&mut eyes, &rgb, &mask, &stroke(false, 40.0, &[[400.0, 400.0]])).unwrap();
        assert_eq!(eyes.views, [Rect::whole(3000, 2000)]);
    }

    #[test]
    fn neighbouring_strokes_share_a_view() {
        let a = first_view(&stroke(false, 20.0, &[[1040.0, 1040.0]]), 6000, 4000, true);
        let b = first_view(&stroke(false, 21.0, &[[1052.0, 1030.0]]), 6000, 4000, true);
        assert_eq!(a, b);
    }

    #[test]
    fn a_stroke_outside_the_picture_takes_nothing() {
        let mut eyes = Fake::new(&[(60, 40, 120, 100, 0.95)]);
        let rgb = eyes.rgb();
        assert!(zone(&mut eyes, &rgb, &full(255), &stroke(false, 10.0, &[[-50.0, 10.0]])).unwrap().is_none());
        assert!(zone(&mut eyes, &rgb, &full(255), &stroke(false, 10.0, &[])).unwrap().is_none());
    }

    #[test]
    fn stroke_json_matches_the_frontend() {
        let s: Stroke = serde_json::from_str(r#"{"keep":true,"size":40,"points":[[1.5,2]]}"#).unwrap();
        assert_eq!(s, stroke(true, 40.0, &[[1.5, 2.0]]));
    }
}
