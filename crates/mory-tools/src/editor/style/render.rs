//! The editor's entry: one styled layer composited onto what is beneath it.
//!
//! The editor sends a region of the document (the layer's pixels plus the
//! reach of its effects): the picture beneath the layer there, the layer's own
//! pixels there, and the style. Back comes the region with the layer and its
//! effects composited, Blend If and the channel switches applied.

use rayon::prelude::*;

use super::{
    build_maps, composite_with_effects, has_effects, psblend, BlendMode, Buffer, GlobalLight, Layer, Pattern,
    Rect, StyleSpec, TextureCtx, PIECE,
};

/// One render: a `width` × `height` region at document `origin`.
pub struct RenderInput<'a> {
    pub origin: (i32, i32),
    pub width: u32,
    pub height: u32,
    /// Straight RGBA bytes of what lies beneath the layer, over the region.
    pub backdrop: &'a [u8],
    /// Straight RGBA bytes of the layer's own pixels (its mask applied), over the region.
    pub layer: &'a [u8],
    /// The layer's frame in document pixels: aligned gradients and linked patterns use it.
    pub bounds: (i32, i32, i32, i32),
    pub style: &'a StyleSpec,
    pub patterns: &'a [Pattern],
}

fn buffer(rect: Rect, bytes: &[u8]) -> Buffer {
    let px = bytes
        .par_chunks_exact(4)
        .with_min_len(PIECE)
        .map(|p| {
            [
                f32::from(p[0]) / 255.0,
                f32::from(p[1]) / 255.0,
                f32::from(p[2]) / 255.0,
                f32::from(p[3]) / 255.0,
            ]
        })
        .collect();
    Buffer { rect, px }
}

fn bytes(b: &Buffer) -> Vec<u8> {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut out = vec![0u8; b.px.len() * 4];
    out.par_chunks_exact_mut(4).zip(b.px.par_iter()).with_min_len(PIECE).for_each(|(o, p)| {
        if p[3] > 0.0 {
            o.copy_from_slice(&[q(p[0]), q(p[1]), q(p[2]), q(p[3])]);
        }
    });
    out
}

/// The bounds of the non-transparent pixels of `b`, document coordinates; empty when there are none.
fn alpha_bounds(b: &Buffer) -> Rect {
    let w = b.rect.width() as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for (i, p) in b.px.iter().enumerate() {
        if p[3] > 0.0 {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    if x0 == usize::MAX {
        return Rect::EMPTY;
    }
    Rect::new(b.rect.x0 + x0 as i32, b.rect.y0 + y0 as i32, b.rect.x0 + x1 as i32, b.rect.y0 + y1 as i32)
}

/// Premultiplied linear interpolation between two straight-alpha pixels.
fn mix(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    let alpha = a[3] + (b[3] - a[3]) * k;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let c = |i: usize| ((a[i] * a[3] + (b[i] * b[3] - a[i] * a[3]) * k) / alpha).clamp(0.0, 1.0);
    [c(0), c(1), c(2), alpha]
}

/// The layer without effects: its pixels at fill opacity in its mode, at layer opacity.
fn plain(layer: &Layer, content: &Buffer, backdrop: &mut Buffer) {
    let rect = backdrop.rect;
    let w = rect.width() as usize;
    backdrop.px.par_iter_mut().zip(content.px.par_iter()).enumerate().with_min_len(PIECE).for_each(
        |(i, (b, p))| {
            if p[3] <= 0.0 {
                return;
            }
            let before = *b;
            let lay = [p[0], p[1], p[2], p[3] * layer.fill_opacity];
            if layer.blend == BlendMode::Dissolve {
                let (x, y) = (rect.x0 + (i % w) as i32, rect.y0 + (i / w) as i32);
                let a = lay[3] * layer.opacity;
                if a > 0.0 && psblend::dissolve_noise(x, y) < a {
                    *b = [p[0], p[1], p[2], 1.0];
                }
                return;
            }
            let blended = psblend::composite(layer.blend, before, lay, 1.0);
            *b = mix(before, blended, layer.opacity);
        },
    );
}

/// Blend If's weight for one range pair at value `v` (0..=255): Photoshop's 8-bit split ramp.
fn range_weight(r: [u8; 4], v: f32) -> f32 {
    let ramp = |lo: u8, hi: u8, x: f32| -> f32 {
        let (lo, hi) = (f32::from(lo), f32::from(hi));
        let lo_end = lo - 1.0;
        if hi <= lo {
            if x >= lo {
                1.0
            } else {
                0.0
            }
        } else {
            ((x - lo_end) / (hi - lo_end)).clamp(0.0, 1.0)
        }
    };
    let lo = ramp(r[0], r[1], v);
    let hi = ramp(255 - r[3], 255 - r[2], 255.0 - v);
    lo * hi
}

const FULL: [u8; 4] = [0, 0, 255, 255];

/// How much of a pixel shows through Blend If, given the layer's own colour and the colour
/// beneath (each `None` where transparent). Gray is Photoshop's (30 R + 59 G + 11 B) / 100.
fn blend_if_weight(ranges: &[[[u8; 4]; 2]], this: Option<[f32; 4]>, under: Option<[f32; 4]>) -> f32 {
    let mut k = 1.0;
    for (side, px) in [this, under].into_iter().enumerate() {
        let Some(p) = px else { continue };
        let v = |c: usize| (p[c].clamp(0.0, 1.0) * 255.0).round();
        let gray = ((30.0 * v(0) + 59.0 * v(1) + 11.0 * v(2) + 49.0) / 100.0).floor();
        let values = [gray, v(0), v(1), v(2)];
        for (entry, value) in ranges.iter().zip(values) {
            let r = entry[side];
            if r != FULL {
                k *= range_weight(r, value);
            }
        }
        if k <= 0.0 {
            return 0.0;
        }
    }
    k
}

/// Renders the styled layer over `input.backdrop`; returns the region's new straight RGBA bytes.
pub fn render(input: &RenderInput) -> Vec<u8> {
    let rect = Rect::new(
        input.origin.0,
        input.origin.1,
        input.origin.0 + input.width as i32,
        input.origin.1 + input.height as i32,
    );
    let n = input.width as usize * input.height as usize;
    if input.backdrop.len() != n * 4 || input.layer.len() != n * 4 {
        return input.backdrop.to_vec();
    }
    let before = buffer(rect, input.backdrop);
    let content = buffer(rect, input.layer);
    let layer = input.style.layer();
    let light: GlobalLight = input.style.light();
    let (bx0, by0, bx1, by1) = input.bounds;
    let given = Rect::new(bx0, by0, bx1, by1);
    // No frame given: the pixels' own bounds within the region (Photoshop's layer bounds).
    let bounds = if given.is_empty() { alpha_bounds(&content) } else { given };
    let mut out = before.clone();
    if has_effects(&layer) {
        let shape: Vec<f32> = content.px.iter().map(|p| p[3]).collect();
        let tex = TextureCtx {
            rect,
            patterns: input.patterns,
            anchor: (f64::from(bounds.x0), f64::from(bounds.y0)),
        };
        let maps = build_maps(&layer, shape, rect, &light, &tex);
        composite_with_effects(
            &layer,
            &content,
            &mut out,
            &maps,
            if bounds.is_empty() { rect } else { bounds },
            input.patterns,
        );
    } else {
        plain(&layer, &content, &mut out);
    }
    let ranges = &input.style.blend_if;
    if ranges.iter().flatten().any(|r| *r != FULL) {
        out.px
            .par_iter_mut()
            .zip(before.px.par_iter())
            .zip(content.px.par_iter())
            .with_min_len(PIECE)
            .for_each(|((o, b), p)| {
                let this = Some(*p).filter(|q| q[3] > 0.0);
                let under = Some(*b).filter(|q| q[3] > 0.0);
                let k = blend_if_weight(ranges, this, under);
                if k < 1.0 {
                    *o = mix(*b, *o, k);
                }
            });
    }
    let channels = input.style.channels;
    if channels.iter().any(|c| !c) {
        // A channel left out keeps what was beneath (nothing, where the backdrop is empty).
        out.px.par_iter_mut().zip(before.px.par_iter()).with_min_len(PIECE).for_each(|(o, b)| {
            for (c, on) in channels.iter().enumerate() {
                if !on {
                    o[c] = if b[3] > 0.0 { b[c] } else { 0.0 };
                }
            }
        });
    }
    bytes(&out)
}
