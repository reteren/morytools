//! The pseudo-pixel pitch of "pixel art" that was drawn big: AI pictures and
//! upscaled sprites are blocks of near-flat colour some N source pixels wide,
//! with soft, uneven edges. Repix lands on a clean grid when one sprite pixel
//! covers one block, i.e. size = longest side / N.
//!
//! Edges between blocks repeat every N pixels along rows and columns, so the
//! summed edge profile has an autocorrelation peak at N. The smallest strong
//! peak wins (2N, 3N… peak too).

use image::RgbaImage;

pub struct Pitch {
    /// Source pixels per pseudo-pixel.
    pub pitch: u32,
    /// Autocorrelation at the pitch, 0–1; below ~0.2 the guess is weak.
    pub confidence: f32,
}

fn profile(img: &RgbaImage, along_x: bool) -> Vec<f32> {
    let (w, h) = img.dimensions();
    let lum = |x: u32, y: u32| {
        let p = img.get_pixel(x, y);
        let a = f32::from(p[3]) / 255.0;
        (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])) * a
    };
    let (len, across) = if along_x { (w, h) } else { (h, w) };
    // Sampling every row of a big photo is wasted work; 512 lines are plenty.
    let step = (across / 512).max(1);
    (0..len.saturating_sub(1))
        .map(|i| {
            (0..across)
                .step_by(step as usize)
                .map(|j| {
                    let (a, b) =
                        if along_x { (lum(i, j), lum(i + 1, j)) } else { (lum(j, i), lum(j, i + 1)) };
                    (a - b).abs()
                })
                .sum()
        })
        .collect()
}

fn autocorr(e: &[f32], max_p: usize) -> Vec<f32> {
    let n = e.len();
    let mut r = vec![0.0; max_p + 1];
    if n < 8 {
        return r;
    }
    let m = e.iter().sum::<f32>() / n as f32;
    let d: Vec<f32> = e.iter().map(|v| v - m).collect();
    let var: f32 = d.iter().map(|v| v * v).sum::<f32>() / n as f32;
    if var <= f32::EPSILON {
        return r;
    }
    for (p, slot) in r.iter_mut().enumerate().skip(1) {
        if p >= n {
            break;
        }
        let s: f32 = (0..n - p).map(|i| d[i] * d[i + p]).sum();
        *slot = s / (n - p) as f32 / var;
    }
    r
}

/// The pitch and the two edge profiles it came from.
fn estimate_with(img: &RgbaImage) -> Option<(Pitch, Vec<f32>, Vec<f32>)> {
    let (w, h) = img.dimensions();
    let max_p = (w.min(h) / 6).clamp(3, 96) as usize;
    let (ex, ey) = (profile(img, true), profile(img, false));
    let rx = autocorr(&ex, max_p);
    let ry = autocorr(&ey, max_p);
    let r: Vec<f32> = rx.iter().zip(&ry).map(|(a, b)| (a + b) / 2.0).collect();
    // Local maxima from 3 px up (1–2 px is plain pixel art or noise).
    let peaks: Vec<(usize, f32)> = (3..max_p)
        .filter(|&p| r[p] > r[p - 1] && r[p] >= r[p + 1] && r[p] > 0.0)
        .map(|p| (p, r[p]))
        .collect();
    let best = peaks.iter().map(|(_, v)| *v).fold(0.0f32, f32::max);
    if best < 0.12 {
        return None;
    }
    let (p, v) = peaks.into_iter().find(|(_, v)| *v >= best * 0.8)?;
    Some((Pitch { pitch: p as u32, confidence: v.min(1.0) }, ex, ey))
}

/// Where the blocks start: the offset `o` in `0..p` whose boundaries
/// (x + 1 ≡ o mod p) carry the most edge; neighbours count half, since
/// AI blocks wobble by a pixel or two.
fn phase(e: &[f32], p: u32) -> u32 {
    let p = p as usize;
    let at = |i: isize| if i >= 0 && (i as usize) < e.len() { e[i as usize] } else { 0.0 };
    (0..p)
        .map(|o| {
            let score: f32 = (0..e.len())
                .filter(|x| (x + 1) % p == o)
                .map(|x| {
                    let x = x as isize;
                    at(x) + 0.5 * (at(x - 1) + at(x + 1))
                })
                .sum();
            (o, score)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(o, _)| o as u32)
}

/// How to Repix a blown-up sprite so one sprite pixel lands on one block.
pub struct Grid {
    pub pitch: Pitch,
    /// Part of the picture made of whole blocks: x, y, width, height.
    pub crop: (u32, u32, u32, u32),
    /// Sprite side: the crop's longest side in blocks.
    pub size: u32,
}

pub fn grid(img: &RgbaImage) -> Option<Grid> {
    let (pitch, ex, ey) = estimate_with(img)?;
    let p = pitch.pitch;
    let (w, h) = img.dimensions();
    let (ox, oy) = (phase(&ex, p), phase(&ey, p));
    let (cw, ch) = ((w - ox) / p * p, (h - oy) / p * p);
    if cw == 0 || ch == 0 {
        return None;
    }
    let size = (cw.max(ch) / p).clamp(1, 1024);
    Some(Grid { pitch, crop: (ox, oy, cw, ch), size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn finds_the_block_size_of_blown_up_pixel_art() {
        // 20×20 random-colour blocks, each 12 px.
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8
        };
        let cells: Vec<[u8; 3]> = (0..400).map(|_| [rnd(), rnd(), rnd()]).collect();
        let img = RgbaImage::from_fn(240, 240, |x, y| {
            let c = cells[((y / 12) * 20 + x / 12) as usize];
            Rgba([c[0], c[1], c[2], 255])
        });
        let g = grid(&img).expect("pitch");
        assert_eq!(g.pitch.pitch, 12);
        assert_eq!(g.size, 20);
        assert_eq!(g.crop, (0, 0, 240, 240));
    }

    #[test]
    fn finds_where_the_blocks_start() {
        // Same blocks shifted by 5 px: the grid must start at 5.
        let mut seed = 11u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8
        };
        let cells: Vec<[u8; 3]> = (0..484).map(|_| [rnd(), rnd(), rnd()]).collect();
        let img = RgbaImage::from_fn(250, 250, |x, y| {
            let (cx, cy) = ((x + 12 - 5) / 12, (y + 12 - 5) / 12);
            let c = cells[(cy * 22 + cx) as usize];
            Rgba([c[0], c[1], c[2], 255])
        });
        let g = grid(&img).expect("pitch");
        assert_eq!(g.pitch.pitch, 12);
        assert_eq!((g.crop.0, g.crop.1), (5, 5));
        assert_eq!(g.size, 20);
    }

    #[test]
    fn a_flat_picture_has_no_pitch() {
        assert!(grid(&RgbaImage::from_pixel(100, 100, Rgba([9, 9, 9, 255]))).is_none());
    }
}
