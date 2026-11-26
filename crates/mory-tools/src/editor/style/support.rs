//! What the ported effect renderer took from the rest of PhotoCraft: the
//! integer rectangle, the RGBA buffer, the buffer allocator, the contour curve
//! and the gradient layout.
//!
//! Adapted from PhotoCraft (https://github.com/storytold/photocraft:
//! `crates/geom/src/lib.rs`, `crates/compose/src/lib.rs`,
//! `crates/compose/src/adjust/tone.rs`, `crates/compose/src/fill_layout.rs`),
//! MIT OR Apache-2.0, Copyright (c) 2026 ArtCraft Team and the PhotoCraft
//! contributors (D-057, D-093).

use super::{CurvePoint, GradientStyle};

/// Integer rectangle, half-open: `[x0, x1) × [y0, y1)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub const EMPTY: Rect = Rect { x0: 0, y0: 0, x1: 0, y1: 0 };

    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }
    pub fn width(&self) -> u32 {
        if self.x1 > self.x0 {
            self.x1.abs_diff(self.x0)
        } else {
            0
        }
    }
    pub fn height(&self) -> u32 {
        if self.y1 > self.y0 {
            self.y1.abs_diff(self.y0)
        } else {
            0
        }
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let r = Rect::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1));
        if r.is_empty() {
            Rect::EMPTY
        } else {
            r
        }
    }
    pub fn inflate(&self, d: i32) -> Rect {
        Rect::new(
            self.x0.saturating_sub(d),
            self.y0.saturating_sub(d),
            self.x1.saturating_add(d),
            self.y1.saturating_add(d),
        )
    }
}

/// Straight RGBA `0..=1` over a rectangle, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Buffer {
    pub rect: Rect,
    pub px: Vec<[f32; 4]>,
}

impl Buffer {
    pub fn filled(rect: Rect, c: [f32; 4]) -> Self {
        Buffer { rect, px: vec![c; rect.width() as usize * rect.height() as usize] }
    }

    /// The pixel at document `(x, y)`; transparent outside.
    pub fn get(&self, x: i32, y: i32) -> [f32; 4] {
        let r = self.rect;
        if x < r.x0 || y < r.y0 || x >= r.x1 || y >= r.y1 {
            return [0.0; 4];
        }
        self.px[(y - r.y0) as usize * r.width() as usize + (x - r.x0) as usize]
    }
}

/// How the renderer gets its working buffers (PhotoCraft can fail on huge ones; the editor bounds
/// its regions before it renders, so it never does).
pub trait BufferAlloc {
    type Error: Send;
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error>;
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error>;
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error>;
}

pub struct InfallibleBufferAlloc;

impl BufferAlloc for InfallibleBufferAlloc {
    type Error = std::convert::Infallible;
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
        Ok(Buffer::filled(rect, color))
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
        Ok(buffer.clone())
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        Ok(vec![value; rect.width() as usize * rect.height() as usize])
    }
}

const LUT_SIZE: usize = 4096;

/// A natural spline through `points`, sampled at [`LUT_SIZE`] even inputs.
pub fn curve_lut(points: &[CurvePoint]) -> Vec<f32> {
    let last = (LUT_SIZE - 1) as f32;
    let mut pts: Vec<(f32, f32)> = points.iter().map(|p| (p.input, p.output)).collect();
    pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    if pts.len() < 2 {
        return (0..LUT_SIZE).map(|i| i as f32 / last).collect();
    }
    let n = pts.len();
    // Second derivatives of the natural spline (tridiagonal solve).
    let mut m2 = vec![0.0f64; n];
    if n > 2 {
        let x: Vec<f64> = pts.iter().map(|p| f64::from(p.0)).collect();
        let y: Vec<f64> = pts.iter().map(|p| f64::from(p.1)).collect();
        let mut c = vec![0.0f64; n];
        let mut d = vec![0.0f64; n];
        for i in 1..n - 1 {
            let (h0, h1) = (x[i] - x[i - 1], x[i + 1] - x[i]);
            let a = h0 / 6.0;
            let b = (h0 + h1) / 3.0;
            let cc = h1 / 6.0;
            let r = (y[i + 1] - y[i]) / h1 - (y[i] - y[i - 1]) / h0;
            let denom = b - a * c[i - 1];
            c[i] = cc / denom;
            d[i] = (r - a * d[i - 1]) / denom;
        }
        for i in (1..n - 1).rev() {
            m2[i] = d[i] - c[i] * m2[i + 1];
        }
    }
    (0..LUT_SIZE)
        .map(|k| {
            let xv = k as f32 / last;
            if xv <= pts[0].0 {
                return pts[0].1.clamp(0.0, 1.0);
            }
            if xv >= pts[n - 1].0 {
                return pts[n - 1].1.clamp(0.0, 1.0);
            }
            let i = pts.windows(2).position(|w| xv <= w[1].0).unwrap_or(n - 2);
            let (x0, y0) = (f64::from(pts[i].0), f64::from(pts[i].1));
            let (x1, y1) = (f64::from(pts[i + 1].0), f64::from(pts[i + 1].1));
            let h = x1 - x0;
            let t = f64::from(xv);
            let a = (x1 - t) / h;
            let b = (t - x0) / h;
            let y = a * y0 + b * y1 + ((a * a * a - a) * m2[i] + (b * b * b - b) * m2[i + 1]) * h * h / 6.0;
            (y as f32).clamp(0.0, 1.0)
        })
        .collect()
}

/// A layer-style contour curve: [`curve_lut`], except that the curve bends sharply at corner
/// points (`corners[i]`): each run between corners is its own natural spline, so all-corner
/// points make a polyline. Missing flags are smooth.
pub fn contour_curve_lut(points: &[CurvePoint], corners: &[bool]) -> Vec<f32> {
    let mut pts: Vec<(CurvePoint, bool)> =
        points.iter().enumerate().map(|(i, p)| (*p, corners.get(i).copied().unwrap_or(false))).collect();
    if !pts.iter().any(|p| p.1) {
        return curve_lut(points);
    }
    pts.sort_by(|a, b| a.0.input.partial_cmp(&b.0.input).unwrap_or(std::cmp::Ordering::Equal));
    pts.dedup_by(|a, b| (a.0.input - b.0.input).abs() < 1e-6);
    let mut out: Vec<f32> = Vec::new();
    let mut start = 0usize;
    let last = pts.len().saturating_sub(1);
    for i in 1..=last {
        let corner = pts.get(i).is_some_and(|p| p.1);
        if !(corner || i == last) {
            continue;
        }
        let Some(seg) = pts.get(start..=i) else { break };
        let from = seg.first().map_or(0.0, |p| p.0.input);
        let lut = curve_lut(&seg.iter().map(|p| p.0).collect::<Vec<_>>());
        if out.is_empty() {
            out = lut;
        } else {
            for (k, (o, v)) in out.iter_mut().zip(lut).enumerate() {
                if k as f32 / (LUT_SIZE - 1) as f32 >= from {
                    *o = v;
                }
            }
        }
        start = i;
    }
    if out.is_empty() {
        curve_lut(points)
    } else {
        out
    }
}

/// Photoshop's layout of a Linear or Reflected gradient over `frame`: the end points snapped to
/// the pixel grid, then the angle, scale and offset that reproduce them. Other styles pass
/// through unchanged.
pub fn gradient_layout(
    style: GradientStyle,
    angle: f32,
    scale: f32,
    offset: (f32, f32),
    frame: Rect,
) -> (f32, f32, (f32, f32)) {
    let unchanged = (angle, scale, offset);
    if !matches!(style, GradientStyle::Linear | GradientStyle::Reflected)
        || !angle.is_finite()
        || !scale.is_finite()
        || !offset.0.is_finite()
        || !offset.1.is_finite()
    {
        return unchanged;
    }
    let w = f64::from(frame.width().max(1));
    let h = f64::from(frame.height().max(1));
    let (cx, cy) = (
        f64::from(frame.x0) + w / 2.0 + f64::from(offset.0) * w,
        f64::from(frame.y0) + h / 2.0 + f64::from(offset.1) * h,
    );
    // Unscaled chord length along `a` (radians), as `paint::gradient_t`.
    let chord_of = |a: f64| {
        let (s, c) = a.sin_cos();
        (w / c.abs().max(1e-6)).min(h / s.abs().max(1e-6)).max(1.0)
    };
    let a = f64::from(angle).to_radians();
    let scale64 = f64::from(scale.max(1e-3));
    let half = chord_of(a) * scale64 / 2.0;
    let (s, c) = a.sin_cos();
    let (dx, dy) = (c * half, -s * half);
    // Truncate to the pixel grid (with a little slack for rounding error in exact cases).
    let snap = |v: f64| (v + 1e-4).floor();
    let end = (snap(cx + dx), snap(cy + dy));
    let (start, mid) = match style {
        GradientStyle::Reflected => ((cx, cy), (cx, cy)),
        _ => {
            let s0 = (snap(cx - dx), snap(cy - dy));
            (s0, ((s0.0 + end.0) / 2.0, (s0.1 + end.1) / 2.0))
        }
    };
    let v = (end.0 - start.0, end.1 - start.1);
    let len = v.0.hypot(v.1);
    if len < 0.5 {
        return unchanged;
    }
    let a2 = (-v.1).atan2(v.0);
    // Reflected spans half the chord from the centre; Linear the whole chord.
    let span = if style == GradientStyle::Reflected { 2.0 * len } else { len };
    let scale2 = span / chord_of(a2);
    let shift = (((mid.0 - cx) / w) as f32, ((mid.1 - cy) / h) as f32);
    (a2.to_degrees() as f32, scale2 as f32, (offset.0 + shift.0, offset.1 + shift.1))
}
