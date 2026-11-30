//! Mask work at full resolution: scaling the model's mask up, snapping a
//! mask to the photo's edges (guided filter, used by the brush), cleaning the
//! colour of half-transparent edges (foreground estimation) and hard edges.
//!
//! Masks are `f32` planes, 0 = background, 1 = subject.

use image::RgbImage;
use rayon::prelude::*;

/// A plane of `f32`, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn new(width: u32, height: u32, data: Vec<f32>) -> Self {
        debug_assert_eq!(data.len(), (width * height) as usize);
        Self { width, height, data }
    }

    #[cfg(test)]
    fn filled(width: u32, height: u32, value: f32) -> Self {
        Self::new(width, height, vec![value; (width * height) as usize])
    }
}

/// An 8-bit mask as 0–1.
pub fn from_gray(gray: &image::GrayImage) -> Plane {
    Plane::new(gray.width(), gray.height(), gray.as_raw().iter().map(|v| *v as f32 / 255.0).collect())
}

/// Bilinear scale with pixel centres aligned (no half-pixel shift).
pub fn resize(src: &Plane, width: u32, height: u32) -> Plane {
    if src.width == width && src.height == height {
        return src.clone();
    }
    let (sw, sh) = (src.width as usize, src.height as usize);
    let fx = sw as f32 / width as f32;
    let fy = sh as f32 / height as f32;
    // Precomputed column taps: the inner loop is two loads and a lerp.
    let cols: Vec<(usize, usize, f32)> = (0..width as usize)
        .map(|x| {
            let sx = ((x as f32 + 0.5) * fx - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx as usize;
            (x0, (x0 + 1).min(sw - 1), sx - x0 as f32)
        })
        .collect();
    let mut data = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height as usize {
        let sy = ((y as f32 + 0.5) * fy - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = sy - y0 as f32;
        let r0 = &src.data[y0 * sw..(y0 + 1) * sw];
        let r1 = &src.data[y1 * sw..(y1 + 1) * sw];
        for &(x0, x1, tx) in &cols {
            let top = r0[x0] + (r0[x1] - r0[x0]) * tx;
            let bottom = r1[x0] + (r1[x1] - r1[x0]) * tx;
            data.push(top + (bottom - top) * ty);
        }
    }
    Plane::new(width, height, data)
}

/// Mean over a (2r+1)² window, clamped at the borders, in O(n) per pass.
fn box_mean(src: &Plane, r: usize) -> Plane {
    let (w, h) = (src.width as usize, src.height as usize);
    let mut tmp = vec![0f32; w * h];
    // Horizontal running sums.
    tmp.par_chunks_exact_mut(w).zip(src.data.par_chunks_exact(w)).for_each(|(out, row)| {
        let mut sum = 0f64;
        let mut count = 0usize;
        for v in row.iter().take(r.min(w - 1) + 1) {
            sum += *v as f64;
            count += 1;
        }
        for x in 0..w {
            out[x] = (sum / count as f64) as f32;
            if x + r + 1 < w {
                sum += row[x + r + 1] as f64;
                count += 1;
            }
            if x >= r {
                sum -= row[x - r] as f64;
                count -= 1;
            }
        }
    });
    // Vertical running sums, a row of accumulators at a time; bands of rows
    // in parallel, each starting with sums of its own.
    let mut out = vec![0f32; w * h];
    let band = h.div_ceil(rayon::current_num_threads().max(1)).max(2 * r + 1);
    out.par_chunks_mut(band * w).enumerate().for_each(|(n, lines)| {
        let first = n * band;
        let mut sums = vec![0f64; w];
        let mut count = 0usize;
        for row in tmp.chunks_exact(w).take((first + r).min(h - 1) + 1).skip(first.saturating_sub(r)) {
            sums.iter_mut().zip(row).for_each(|(s, v)| *s += *v as f64);
            count += 1;
        }
        for (k, line) in lines.chunks_exact_mut(w).enumerate() {
            let y = first + k;
            line.iter_mut().zip(&sums).for_each(|(o, s)| *o = (*s / count as f64) as f32);
            if y + r + 1 < h {
                let row = &tmp[(y + r + 1) * w..(y + r + 2) * w];
                sums.iter_mut().zip(row).for_each(|(s, v)| *s += *v as f64);
                count += 1;
            }
            if y >= r {
                sums.iter_mut().zip(&tmp[(y - r) * w..(y - r + 1) * w]).for_each(|(s, v)| *s -= *v as f64);
                count -= 1;
            }
        }
    });
    Plane::new(src.width, src.height, out)
}

fn zip_map(a: &Plane, b: &Plane, f: impl Fn(f32, f32) -> f32) -> Plane {
    Plane::new(a.width, a.height, a.data.iter().zip(&b.data).map(|(x, y)| f(*x, *y)).collect())
}

/// Luma of `rgb` as 0–1.
pub fn luma(rgb: &RgbImage) -> Plane {
    let data = rgb
        .pixels()
        .map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0)
        .collect();
    Plane::new(rgb.width(), rgb.height(), data)
}

/// Fast guided filter (He & Sun, 2015): the mask's edges follow the edges of
/// `guide`, so hair and fur the model blurred get their strands back.
///
/// The coefficients are solved on a copy shrunk by `step` and applied to the
/// full-resolution guide, which keeps the detail and costs a fraction.
pub fn guided_filter(guide: &Plane, mask: &Plane, radius: u32, eps: f32) -> Plane {
    let (w, h) = (guide.width, guide.height);
    let step = (radius / 4).max(1);
    let (sw, sh) = (w.div_ceil(step).max(1), h.div_ceil(step).max(1));
    let r = (radius / step).max(1) as usize;
    let i = resize(guide, sw, sh);
    let p = resize(mask, sw, sh);
    let mean_i = box_mean(&i, r);
    let mean_p = box_mean(&p, r);
    let corr_ip = box_mean(&zip_map(&i, &p, |a, b| a * b), r);
    let corr_ii = box_mean(&Plane::new(sw, sh, i.data.iter().map(|v| v * v).collect()), r);
    let n = (sw * sh) as usize;
    let mut a = vec![0f32; n];
    let mut b = vec![0f32; n];
    for k in 0..n {
        let var = corr_ii.data[k] - mean_i.data[k] * mean_i.data[k];
        let cov = corr_ip.data[k] - mean_i.data[k] * mean_p.data[k];
        a[k] = cov / (var + eps);
        b[k] = mean_p.data[k] - a[k] * mean_i.data[k];
    }
    let mean_a = resize(&box_mean(&Plane::new(sw, sh, a), r), w, h);
    let mean_b = resize(&box_mean(&Plane::new(sw, sh, b), r), w, h);
    let data = guide
        .data
        .iter()
        .zip(mean_a.data.iter().zip(&mean_b.data))
        .map(|(g, (a, b))| (a * g + b).clamp(0.0, 1.0))
        .collect();
    Plane::new(w, h, data)
}

/// One blur-fusion step of Forte & Pitié, "Approximate Fast Foreground
/// Colour Estimation" (2021), on one colour channel.
fn blur_fusion(f: &Plane, b: &Plane, image: &Plane, alpha: &Plane, r: usize) -> (Plane, Plane) {
    let blurred_alpha = box_mean(alpha, r);
    let blurred_fa = box_mean(&zip_map(f, alpha, |f, a| f * a), r);
    let blurred_b1a = box_mean(&zip_map(b, alpha, |b, a| b * (1.0 - a)), r);
    let n = alpha.data.len();
    let mut new_f = vec![0f32; n];
    let mut new_b = vec![0f32; n];
    for k in 0..n {
        let ba = blurred_alpha.data[k];
        let bf = blurred_fa.data[k] / (ba + 1e-5);
        let bb = blurred_b1a.data[k] / ((1.0 - ba) + 1e-5);
        let a = alpha.data[k];
        new_f[k] = (bf + a * (image.data[k] - a * bf - (1.0 - a) * bb)).clamp(0.0, 1.0);
        new_b[k] = bb;
    }
    (Plane::new(alpha.width, alpha.height, new_f), Plane::new(alpha.width, alpha.height, new_b))
}

/// The subject's own colour under half-transparent edges, so a dark-haired
/// portrait cut from a white wall does not keep a white halo.
/// Opaque and fully transparent pixels keep the source colour.
pub fn decontaminate(rgb: &RgbImage, alpha: &Plane) -> RgbImage {
    let (w, h) = rgb.dimensions();
    let side = w.max(h) as f32;
    // The paper's radii (90, 6) are for ~1–2 MP; scale them with the image.
    let r_wide = ((side / 1500.0) * 90.0).round().clamp(8.0, 400.0) as usize;
    let r_fine = ((side / 1500.0) * 6.0).round().clamp(2.0, 30.0) as usize;
    let channels: Vec<Plane> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..3)
            .map(|c| {
                scope.spawn(move || {
                    let image =
                        Plane::new(w, h, rgb.pixels().map(|p| p[c] as f32 / 255.0).collect::<Vec<_>>());
                    let (f, b) = blur_fusion(&image, &image, &image, alpha, r_wide);
                    blur_fusion(&f, &b, &image, alpha, r_fine).0
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("decontaminate worker")).collect()
    });
    let mut out = rgb.clone();
    for (k, px) in out.pixels_mut().enumerate() {
        let a = alpha.data[k];
        if a > 0.002 && a < 0.998 {
            for c in 0..3 {
                px[c] = (channels[c].data[k] * 255.0).round() as u8;
            }
        }
    }
    out
}

/// Hard edges: half-transparent pixels become opaque or vanish.
pub fn harden(alpha: &mut Plane) {
    alpha.data.iter_mut().for_each(|a| *a = if *a >= 0.5 { 1.0 } else { 0.0 });
}

#[cfg(test)]
pub(crate) fn plane(width: u32, height: u32, f: impl Fn(u32, u32) -> f32) -> Plane {
    let mut p = Plane::filled(width, height, 0.0);
    for y in 0..height {
        for x in 0..width {
            p.data[(y * width + x) as usize] = f(x, y);
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_mean_matches_brute_force() {
        let p = plane(13, 7, |x, y| ((x * 7 + y * 3) % 5) as f32);
        let r = 2usize;
        let fast = box_mean(&p, r);
        for y in 0..7i64 {
            for x in 0..13i64 {
                let (mut s, mut n) = (0.0, 0);
                for yy in (y - r as i64).max(0)..=(y + r as i64).min(6) {
                    for xx in (x - r as i64).max(0)..=(x + r as i64).min(12) {
                        s += p.data[(yy * 13 + xx) as usize];
                        n += 1;
                    }
                }
                assert!((fast.data[(y * 13 + x) as usize] - s / n as f32).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn resize_keeps_constant_and_scales_corners() {
        let p = Plane::filled(4, 4, 0.25);
        assert!(resize(&p, 9, 5).data.iter().all(|v| (*v - 0.25).abs() < 1e-6));
        let ramp = plane(2, 1, |x, _| x as f32);
        let up = resize(&ramp, 8, 1);
        assert_eq!(up.data[0], 0.0);
        assert_eq!(up.data[7], 1.0);
        assert!(up.data.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn guided_filter_snaps_a_blurry_mask_to_the_guide_edge() {
        // The photo has a hard edge at x = 32; the model's mask is a soft ramp.
        let guide = plane(64, 32, |x, _| if x < 32 { 0.9 } else { 0.1 });
        let mask = plane(64, 32, |x, _| ((x as f32 - 24.0) / 16.0).clamp(0.0, 1.0));
        let mask = Plane::new(64, 32, mask.data.iter().map(|v| 1.0 - v).collect());
        let out = guided_filter(&guide, &mask, 8, 1e-4);
        let at = |x: u32| out.data[(16 * 64 + x) as usize];
        let before = |x: u32| mask.data[(16 * 64 + x) as usize];
        // Both sides of the photo's edge move towards sure values.
        assert!(at(30) > before(30) + 0.1, "inside: {} vs {}", at(30), before(30));
        assert!(at(34) < before(34) - 0.1, "outside: {} vs {}", at(34), before(34));
        assert!(at(20) > 0.9 && at(44) < 0.1, "{} {}", at(20), at(44));
    }

    #[test]
    fn decontaminate_removes_the_background_tint_from_edges() {
        // A red subject on a white wall; the edge column is half transparent
        // and its colour is the 50/50 mix the camera saw.
        let rgb = RgbImage::from_fn(60, 20, |x, _| match x {
            0..30 => image::Rgb([200, 20, 20]),
            30 => image::Rgb([228, 138, 138]),
            _ => image::Rgb([255, 255, 255]),
        });
        let alpha = plane(60, 20, |x, _| match x {
            0..30 => 1.0,
            30 => 0.5,
            _ => 0.0,
        });
        let out = decontaminate(&rgb, &alpha);
        let edge = out.get_pixel(30, 10);
        assert!(edge[1] < 60 && edge[0] > 150, "edge became {edge:?}");
        assert_eq!(out.get_pixel(5, 10), rgb.get_pixel(5, 10));
    }

    #[test]
    fn harden_drops_the_half_transparent() {
        let mut a = Plane::new(4, 1, vec![0.0, 0.49, 0.5, 0.9]);
        harden(&mut a);
        assert_eq!(a.data, vec![0.0, 0.0, 1.0, 1.0]);
    }
}
