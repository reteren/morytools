//! Glyph drawings painted into a 1-bit bitmap, the input of the tracer.

use super::Stroke;

/// Bitmap pixels per font unit for brush glyphs: 500 px per em. Finer adds
/// nothing visible after smoothing and makes tracing slower.
pub const VECTOR_SCALE: f32 = 0.5;

/// Filled pixels; pixel (x, y) covers [x, x+1) × [y, y+1) in bitmap
/// coordinates, y up, with `(ox, oy)` the bottom-left pixel.
pub struct Bitmap {
    pub ox: i32,
    pub oy: i32,
    pub w: i32,
    pub h: i32,
    data: Vec<bool>,
}

impl Bitmap {
    fn new(ox: i32, oy: i32, w: i32, h: i32) -> Bitmap {
        Bitmap { ox, oy, w, h, data: vec![false; (w.max(0) * h.max(0)) as usize] }
    }

    pub fn get(&self, x: i32, y: i32) -> bool {
        let (i, j) = (x - self.ox, y - self.oy);
        i >= 0 && j >= 0 && i < self.w && j < self.h && self.data[(j * self.w + i) as usize]
    }

    fn set(&mut self, x: i32, y: i32, v: bool) {
        let (i, j) = (x - self.ox, y - self.oy);
        if i >= 0 && j >= 0 && i < self.w && j < self.h {
            self.data[(j * self.w + i) as usize] = v;
        }
    }

    fn any(&self) -> bool {
        self.data.iter().any(|&v| v)
    }
}

/// Paints the strokes in order (erasers clear); None when nothing is left.
pub fn paint_strokes(strokes: &[Stroke], scale: f32) -> Option<Bitmap> {
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for s in strokes.iter().filter(|s| !s.erase) {
        for p in &s.points {
            let r = p[2].abs();
            lo = [lo[0].min(p[0] - r), lo[1].min(p[1] - r)];
            hi = [hi[0].max(p[0] + r), hi[1].max(p[1] + r)];
        }
        if s.outline.len() >= 3 {
            for p in &s.outline {
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
        }
    }
    if lo[0] > hi[0] || !lo.iter().chain(&hi).all(|v| v.is_finite()) {
        return None;
    }
    // Far outside any glyph: a broken project, not a drawing.
    let limit = 20_000.0;
    if lo.iter().chain(&hi).any(|v| v.abs() > limit) {
        return None;
    }
    let ox = (lo[0] * scale).floor() as i32 - 2;
    let oy = (lo[1] * scale).floor() as i32 - 2;
    let w = (hi[0] * scale).ceil() as i32 + 2 - ox;
    let h = (hi[1] * scale).ceil() as i32 + 2 - oy;
    let mut bitmap = Bitmap::new(ox, oy, w, h);
    for s in strokes {
        if s.outline.len() >= 3 {
            let poly: Vec<[f32; 2]> = s.outline.iter().map(|p| [p[0] * scale, p[1] * scale]).collect();
            fill_polygon(&mut bitmap, &poly, !s.erase);
            continue;
        }
        let points = thin(&s.points);
        let scaled: Vec<[f32; 3]> =
            points.iter().map(|p| [p[0] * scale, p[1] * scale, p[2].abs() * scale]).collect();
        match scaled.as_slice() {
            [] => {}
            [only] => capsule(&mut bitmap, *only, *only, !s.erase),
            many => {
                for pair in many.windows(2) {
                    capsule(&mut bitmap, pair[0], pair[1], !s.erase);
                }
            }
        }
    }
    bitmap.any().then_some(bitmap)
}

/// Drops points closer to the last kept one than a third of the radius:
/// they add no shape, only work.
fn thin(points: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let mut out: Vec<[f32; 3]> = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let keep = match out.last() {
            None => true,
            Some(q) => {
                let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
                d >= (p[2].abs().min(q[2].abs()) * 0.33).max(1.0) || i == points.len() - 1
            }
        };
        if keep {
            out.push(*p);
        }
    }
    out
}

/// A segment whose radius goes from `a[2]` to `b[2]`: every pixel whose
/// centre is within the radius at its nearest point of the segment.
fn capsule(bitmap: &mut Bitmap, a: [f32; 3], b: [f32; 3], value: bool) {
    let r = a[2].max(b[2]).max(0.5);
    let x0 = (a[0].min(b[0]) - r).floor() as i32;
    let x1 = (a[0].max(b[0]) + r).ceil() as i32;
    let y0 = (a[1].min(b[1]) - r).floor() as i32;
    let y1 = (a[1].max(b[1]) + r).ceil() as i32;
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let t =
                if len2 > 0.0 { (((cx - a[0]) * dx + (cy - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let (px, py) = (a[0] + dx * t - cx, a[1] + dy * t - cy);
            let rad = (a[2] + (b[2] - a[2]) * t).max(0.5);
            if px * px + py * py <= rad * rad {
                bitmap.set(x, y, value);
            }
        }
    }
}

/// A closed polygon, non-zero winding: every pixel whose centre is inside.
fn fill_polygon(bitmap: &mut Bitmap, poly: &[[f32; 2]], value: bool) {
    let (y_lo, y_hi) = poly.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
    if !y_lo.is_finite() || !y_hi.is_finite() {
        return;
    }
    let n = poly.len();
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for y in (y_lo.floor() as i32)..=(y_hi.ceil() as i32) {
        let cy = y as f32 + 0.5;
        crossings.clear();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            if (a[1] <= cy && b[1] > cy) || (b[1] <= cy && a[1] > cy) {
                let x = a[0] + (cy - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                crossings.push((x, if b[1] > a[1] { 1 } else { -1 }));
            }
        }
        crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            if winding != 0 {
                // Pixels whose centre lies in [x0, x1).
                let x0 = (pair[0].0 - 0.5).ceil() as i32;
                let x1 = (pair[1].0 - 0.5).ceil() as i32;
                for x in x0..x1 {
                    bitmap.set(x, y, value);
                }
            }
        }
    }
}

/// Pixel mode: one bitmap pixel per cell.
pub fn paint_cells(cells: &[[i32; 2]]) -> Option<Bitmap> {
    let (lo, hi) = cells.iter().fold(([i32::MAX; 2], [i32::MIN; 2]), |(lo, hi), c| {
        ([lo[0].min(c[0]), lo[1].min(c[1])], [hi[0].max(c[0]), hi[1].max(c[1])])
    });
    if cells.is_empty() || hi[0] - lo[0] > 4096 || hi[1] - lo[1] > 4096 {
        return None;
    }
    let mut bitmap = Bitmap::new(lo[0], lo[1], hi[0] - lo[0] + 1, hi[1] - lo[1] + 1);
    for c in cells {
        bitmap.set(c[0], c[1], true);
    }
    Some(bitmap)
}
