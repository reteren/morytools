//! The patterns a style can paint with: built-in ones drawn here (no
//! Photoshop presets are shipped) and any picture the user picks
//! (`file:<path>`), decoded once and kept.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use mory_core::MoryResult;

use super::Pattern;

/// Built-in patterns: id and name, in the picker's order.
pub const BUILTIN: &[(&str, &str)] = &[
    ("builtin:clouds", "Clouds"),
    ("builtin:noise", "Noise"),
    ("builtin:cells", "Cells"),
    ("builtin:canvas", "Canvas"),
    ("builtin:bricks", "Bricks"),
    ("builtin:checker", "Checker"),
    ("builtin:dots", "Dots"),
    ("builtin:stripes", "Stripes"),
    ("builtin:grid", "Grid"),
    ("builtin:crosshatch", "Crosshatch"),
    ("builtin:waves", "Waves"),
];

/// The largest side a picked picture keeps as a pattern (larger ones are scaled down).
const MAX_SIDE: u32 = 512;

fn hash(x: i64, y: i64, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

/// Smooth value noise on a `cells` × `cells` lattice that wraps, so the tile repeats seamlessly.
fn value_noise(u: f32, v: f32, cells: i64, seed: u32) -> f32 {
    let (x, y) = (u * cells as f32, v * cells as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let at = |i: i64, j: i64| hash(i.rem_euclid(cells), j.rem_euclid(cells), seed);
    let (i, j) = (x0 as i64, y0 as i64);
    let top = at(i, j) * (1.0 - sx) + at(i + 1, j) * sx;
    let bottom = at(i, j + 1) * (1.0 - sx) + at(i + 1, j + 1) * sx;
    top * (1.0 - sy) + bottom * sy
}

/// A grey pattern `size` square from a value function over `0..size`.
fn grey(id: &str, name: &str, size: usize, f: impl Fn(f32, f32) -> f32) -> Pattern {
    let mut px = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let v = f(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
            px.push([v, v, v, 1.0]);
        }
    }
    Pattern { id: id.into(), name: name.into(), w: size, h: size, px }
}

/// The built-in pattern `id`.
pub fn builtin(id: &str) -> Option<Pattern> {
    let name = BUILTIN.iter().find(|(i, _)| *i == id)?.1;
    let tau = std::f32::consts::TAU;
    Some(match id {
        "builtin:clouds" => grey(id, name, 128, |x, y| {
            let (u, v) = (x / 128.0, y / 128.0);
            let n = 0.5 * value_noise(u, v, 4, 1)
                + 0.25 * value_noise(u, v, 8, 2)
                + 0.125 * value_noise(u, v, 16, 3)
                + 0.125 * value_noise(u, v, 32, 4);
            0.25 + 0.6 * n
        }),
        "builtin:noise" => grey(id, name, 64, |x, y| 0.35 + 0.45 * hash(x as i64, y as i64, 7)),
        "builtin:cells" => grey(id, name, 128, |x, y| {
            // Distance to the nearest of 16 wrapped points: a leathery cell texture.
            let cells = 4i64;
            let (cx, cy) = ((x / 32.0).floor() as i64, (y / 32.0).floor() as i64);
            let mut best = f32::MAX;
            for j in -1..=1 {
                for i in -1..=1 {
                    let (gx, gy) = (cx + i, cy + j);
                    let px = (gx as f32 + hash(gx.rem_euclid(cells), gy.rem_euclid(cells), 11)) * 32.0;
                    let py = (gy as f32 + hash(gx.rem_euclid(cells), gy.rem_euclid(cells), 12)) * 32.0;
                    best = best.min(((x - px).powi(2) + (y - py).powi(2)).sqrt());
                }
            }
            0.25 + (best / 28.0).min(1.0) * 0.65
        }),
        "builtin:canvas" => grey(id, name, 32, |x, y| {
            let warp = 0.5 + 0.5 * (tau * x / 8.0).sin() * (tau * y / 32.0).cos();
            let weft = 0.5 + 0.5 * (tau * y / 8.0).sin() * (tau * x / 32.0).cos();
            0.45 + 0.25 * warp.max(weft) + 0.1 * hash(x as i64, y as i64, 21)
        }),
        "builtin:bricks" => grey(id, name, 64, |x, y| {
            let row = (y / 16.0).floor();
            let shift = if row as i64 % 2 == 0 { 0.0 } else { 16.0 };
            let (bx, by) = ((x + shift).rem_euclid(32.0), y.rem_euclid(16.0));
            let mortar = bx < 2.0 || by < 2.0;
            if mortar {
                0.85
            } else {
                0.4 + 0.15 * hash(((x + shift) / 32.0).floor() as i64, row as i64, 31)
            }
        }),
        "builtin:checker" => grey(id, name, 16, |x, y| {
            if ((x / 8.0).floor() + (y / 8.0).floor()) as i64 % 2 == 0 {
                0.8
            } else {
                0.55
            }
        }),
        "builtin:dots" => {
            grey(
                id,
                name,
                12,
                |x, y| if ((x - 6.0).powi(2) + (y - 6.0).powi(2)).sqrt() < 3.0 { 0.35 } else { 0.9 },
            )
        }
        "builtin:stripes" => {
            grey(id, name, 16, |x, y| if (x + y).rem_euclid(16.0) < 8.0 { 0.4 } else { 0.85 })
        }
        "builtin:grid" => grey(id, name, 16, |x, y| if x < 1.0 || y < 1.0 { 0.35 } else { 0.9 }),
        "builtin:crosshatch" => grey(id, name, 16, |x, y| {
            let a = (x + y).rem_euclid(8.0) < 1.5;
            let b = (x - y).rem_euclid(8.0) < 1.5;
            if a || b {
                0.3
            } else {
                0.9
            }
        }),
        "builtin:waves" => {
            grey(id, name, 32, |x, y| 0.6 + 0.3 * (tau * (y / 16.0 + 0.25 * (tau * x / 32.0).sin())).sin())
        }
        _ => return None,
    })
}

fn picture(id: &str, path: &Path) -> MoryResult<Pattern> {
    let decoded = crate::converter::decode(path, &crate::converter::ConvertParams::default())?;
    let mut rgba = decoded.image.to_rgba8();
    if rgba.width() > MAX_SIDE || rgba.height() > MAX_SIDE {
        let k = f64::from(MAX_SIDE) / f64::from(rgba.width().max(rgba.height()));
        let (w, h) = (
            ((f64::from(rgba.width()) * k).round() as u32).max(1),
            ((f64::from(rgba.height()) * k).round() as u32).max(1),
        );
        rgba = image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Lanczos3);
    }
    let px = rgba.pixels().map(|p| p.0.map(|v| f32::from(v) / 255.0)).collect();
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Pattern { id: id.into(), name, w: rgba.width() as usize, h: rgba.height() as usize, px })
}

fn cache() -> &'static Mutex<HashMap<String, Arc<Pattern>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Pattern>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The pattern `id` (built-in, or `file:<path>`), made once; `None` when it is unknown or the
/// picture does not open.
pub fn resolve(id: &str) -> Option<Arc<Pattern>> {
    if let Some(p) = cache().lock().ok()?.get(id) {
        return Some(p.clone());
    }
    let made = if let Some(path) = id.strip_prefix("file:") {
        picture(id, Path::new(path)).ok()?
    } else {
        builtin(id)?
    };
    let made = Arc::new(made);
    cache().lock().ok()?.insert(id.to_string(), made.clone());
    Some(made)
}

/// The pattern as RGBA bytes behind its width and height (u32 little-endian): what the picker
/// draws its swatch from.
pub fn raw(id: &str) -> Option<Vec<u8>> {
    let p = resolve(id)?;
    let mut out = Vec::with_capacity(8 + p.px.len() * 4);
    out.extend_from_slice(&(p.w as u32).to_le_bytes());
    out.extend_from_slice(&(p.h as u32).to_le_bytes());
    for q in &p.px {
        out.extend(q.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
    }
    Some(out)
}

/// The patterns a style paints with, resolved (unknown ids are left out).
pub fn for_style(ids: &[String]) -> Vec<Pattern> {
    ids.iter().filter_map(|id| resolve(id)).map(|p| (*p).clone()).collect()
}
