//! Patterns for Pattern Overlay, pattern strokes and glows, and the Bevel &
//! Emboss texture: a picture tiled over the document.
//!
//! Sampling adapted from PhotoCraft (https://github.com/storytold/photocraft,
//! `crates/compose/src/pattern.rs`), MIT OR Apache-2.0, Copyright (c) 2026
//! ArtCraft Team and the PhotoCraft contributors (D-057, D-093). The editor's
//! patterns are plain RGBA pictures, so the colour modes and banding are gone.

/// A pattern: straight RGBA `0..=1`, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub id: String,
    pub name: String,
    pub w: usize,
    pub h: usize,
    pub px: Vec<[f32; 4]>,
}

/// What [`PreparedPatterns::new`] used to budget; the editor's patterns are small.
pub const PREPARED_PATTERN_BYTES: usize = 0;

/// A pattern ready to sample: premultiplied texels.
pub struct Tile {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Tile {
    pub fn new(p: &Pattern) -> Option<Tile> {
        if p.w == 0 || p.h == 0 || p.px.len() != p.w * p.h {
            return None;
        }
        let px = p.px.iter().map(|q| [q[0] * q[3], q[1] * q[3], q[2] * q[3], q[3]]).collect();
        Some(Tile { w: p.w, h: p.h, px })
    }

    fn at(&self, x: i64, y: i64) -> [f32; 4] {
        let xi = x.rem_euclid(self.w as i64) as usize;
        let yi = y.rem_euclid(self.h as i64) as usize;
        self.px.get(yi * self.w + xi).copied().unwrap_or_default()
    }

    /// Bilinear, wrapping sample at tile coordinates `(u, v)`, straight alpha.
    pub fn sample(&self, u: f64, v: f64) -> [f32; 4] {
        unpremultiply(self.sample_premul(u, v))
    }

    /// The pattern at the centre `(x, y)` of a document pixel, filtered over the pixel's
    /// footprint in the tile when the placement shrinks it. Returns straight alpha.
    pub fn sample_area(&self, place: &Placement, x: f64, y: f64) -> [f32; 4] {
        let n = pixel_taps(place.inv_scale);
        if n == 1 {
            let (u, v) = place.map(x, y);
            return self.sample(u, v);
        }
        let mut acc = [0.0f32; 4];
        for j in 0..n {
            for i in 0..n {
                let (u, v) = place.map(x + tap_offset(i, n), y + tap_offset(j, n));
                let q = self.sample_premul(u, v);
                for c in 0..4 {
                    acc[c] += q[c];
                }
            }
        }
        let k = 1.0 / (n * n) as f32;
        unpremultiply([acc[0] * k, acc[1] * k, acc[2] * k, acc[3] * k])
    }

    fn sample_premul(&self, u: f64, v: f64) -> [f32; 4] {
        let (u, v) = (u - 0.5, v - 0.5);
        let (x0, y0) = (u.floor(), v.floor());
        let (fx, fy) = ((u - x0) as f32, (v - y0) as f32);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let mut acc = [0.0f32; 4];
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            if wy == 0.0 {
                continue;
            }
            for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                if wx == 0.0 {
                    continue;
                }
                let p = self.at(x0.saturating_add(dx), y0.saturating_add(dy));
                let k = wx * wy;
                for c in 0..4 {
                    acc[c] += p[c] * k;
                }
            }
        }
        acc
    }
}

/// The patterns a render may use, prepared once.
pub struct PreparedPatterns<'a> {
    patterns: &'a [Pattern],
    tiles: Vec<Option<Tile>>,
}

impl<'a> PreparedPatterns<'a> {
    pub fn new(patterns: &'a [Pattern], _budget: usize) -> Self {
        PreparedPatterns { patterns, tiles: patterns.iter().map(Tile::new).collect() }
    }

    /// The pattern with `id` (else the first called `name`).
    pub fn get(&self, id: &str, name: &str) -> Option<&Tile> {
        let i = self
            .patterns
            .iter()
            .position(|p| p.id == id)
            .or_else(|| self.patterns.iter().position(|p| !name.is_empty() && p.name == name))?;
        self.tiles.get(i)?.as_ref()
    }
}

/// Most samples per axis a shrunk pattern takes for one pixel.
const MAX_TAPS: usize = 8;
const MIN_PLACEMENT_SCALE: f64 = 1e-6;

fn pixel_taps(inv_scale: f64) -> usize {
    let s = inv_scale as f32;
    if s.is_finite() && s > 1.0 {
        (s.ceil() as usize).min(MAX_TAPS)
    } else {
        1
    }
}

/// Offset in document pixels of tap `i` of `n`, centred on the pixel.
fn tap_offset(i: usize, n: usize) -> f64 {
    (i as f64 + 0.5) / n as f64 - 0.5
}

fn unpremultiply(acc: [f32; 4]) -> [f32; 4] {
    if acc[3] <= 0.0 {
        return [0.0; 4];
    }
    [acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3], acc[3].min(1.0)]
}

/// Where a pattern sits: document point → tile coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    origin: (f64, f64),
    /// Inverse rotation (cos, sin) and inverse scale.
    cs: (f64, f64),
    inv_scale: f64,
}

impl Placement {
    /// The linked origin given as a point (`link`: from it, else from the document's corner);
    /// `phase` in pixels; `scale` as a fraction; `angle` in degrees counter-clockwise.
    pub fn anchored(anchor: (f64, f64), link: bool, phase: (f32, f32), scale: f32, angle: f32) -> Placement {
        let base = if link { anchor } else { (0.0, 0.0) };
        let origin = (base.0 + f64::from(phase.0), base.1 + f64::from(phase.1));
        let s = f64::from(scale);
        let inv_scale = if s.is_finite() && s > 0.0 { 1.0 / s.max(MIN_PLACEMENT_SCALE) } else { 1.0 };
        let a = f64::from(angle).to_radians();
        Placement { origin, cs: (a.cos(), a.sin()), inv_scale }
    }

    /// Tile coordinates of the document point `(x, y)`.
    #[inline]
    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let (dx, dy) = (x - self.origin.0, y - self.origin.1);
        // Undo a counter-clockwise rotation (y points down on screen).
        let (c, s) = self.cs;
        let (rx, ry) = (dx * c - dy * s, dx * s + dy * c);
        (rx * self.inv_scale, ry * self.inv_scale)
    }
}
