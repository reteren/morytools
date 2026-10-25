//! Mask work at full resolution: scaling the model's mask up, snapping its
//! edges to the photo (guided filter), brush strokes and cleaning the colour
//! of half-transparent edges (foreground estimation).
//!
//! Masks are `f32` planes, 0 = background, 1 = subject.

use image::RgbImage;
use serde::{Deserialize, Serialize};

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
    for y in 0..h {
        let row = &src.data[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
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
    }
    // Vertical running sums, a row of accumulators at a time.
    let mut out = vec![0f32; w * h];
    let mut sums = vec![0f64; w];
    let mut count = 0usize;
    for row in tmp.chunks_exact(w).take(r.min(h - 1) + 1) {
        sums.iter_mut().zip(row).for_each(|(s, v)| *s += *v as f64);
        count += 1;
    }
    for y in 0..h {
        let line = &mut out[y * w..(y + 1) * w];
        line.iter_mut().zip(&sums).for_each(|(o, s)| *o = (*s / count as f64) as f32);
        if y + r + 1 < h {
            sums.iter_mut().zip(&tmp[(y + r + 1) * w..(y + r + 2) * w]).for_each(|(s, v)| *s += *v as f64);
            count += 1;
        }
        if y >= r {
            sums.iter_mut().zip(&tmp[(y - r) * w..(y - r + 1) * w]).for_each(|(s, v)| *s -= *v as f64);
            count -= 1;
        }
    }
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

/// Edge refinement for a slider value 0–100 (0 = the model's mask as is).
pub fn refine_edges(rgb: &RgbImage, mask: &Plane, strength: u8) -> Plane {
    if strength == 0 {
        return mask.clone();
    }
    let side = rgb.width().max(rgb.height()) as f32;
    // 100 → a window about 0.5% of the image side (≈ 20 px on a 4K photo).
    let radius = (side * 0.00005 * strength as f32).round().max(2.0) as u32;
    let refined = guided_filter(&luma(rgb), mask, radius, 1e-4);
    // Where the model was sure, it stays sure: the filter only moves edges.
    let data = mask
        .data
        .iter()
        .zip(&refined.data)
        .map(|(m, r)| if *m <= 0.05 || *m >= 0.95 { blend_sure(*m, *r) } else { *r })
        .collect();
    Plane::new(mask.width, mask.height, data)
}

/// A pixel the model was certain about only changes if the filter strongly
/// disagrees (a real edge the model missed by a few pixels).
fn blend_sure(model: f32, filtered: f32) -> f32 {
    if (model - filtered).abs() > 0.5 {
        filtered
    } else {
        model
    }
}

/// One brush stroke, in source-image pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stroke {
    /// `true` paints the subject back in, `false` erases it.
    pub keep: bool,
    /// Brush diameter in source pixels.
    pub size: f32,
    /// 0 = soft edge all the way to the centre, 1 = hard disc.
    pub hardness: f32,
    pub points: Vec<[f32; 2]>,
}

/// Brush profile at distance `d` from the centre of a dab of radius `r`.
/// The frontend's preview paints the same profile.
pub fn dab_alpha(d: f32, r: f32, hardness: f32) -> f32 {
    let inner = r * hardness.clamp(0.0, 1.0);
    if d <= inner {
        1.0
    } else if d >= r {
        0.0
    } else {
        let t = (d - inner) / (r - inner).max(1e-6);
        // Smoothstep falloff.
        1.0 - t * t * (3.0 - 2.0 * t)
    }
}

/// Paints `strokes` over `mask` in order. Inside one stroke the coverage of
/// overlapping dabs is the maximum (not a sum), so a slow stroke is no
/// darker than a fast one; then it is blended like a paint layer.
pub fn apply_strokes(mask: &mut Plane, strokes: &[Stroke]) {
    let (w, h) = (mask.width as i64, mask.height as i64);
    for stroke in strokes {
        let r = (stroke.size / 2.0).max(0.5);
        let Some(first) = stroke.points.first() else { continue };
        // Bounding box of the stroke; coverage lives only there.
        let (mut x0, mut y0, mut x1, mut y1) = (first[0], first[1], first[0], first[1]);
        for p in &stroke.points {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let bx0 = ((x0 - r).floor() as i64).clamp(0, w);
        let by0 = ((y0 - r).floor() as i64).clamp(0, h);
        let bx1 = ((x1 + r).ceil() as i64 + 1).clamp(0, w);
        let by1 = ((y1 + r).ceil() as i64 + 1).clamp(0, h);
        if bx0 >= bx1 || by0 >= by1 {
            continue;
        }
        let bw = (bx1 - bx0) as usize;
        let mut cover = vec![0f32; bw * (by1 - by0) as usize];
        // Dabs every quarter radius along each segment.
        let mut dabs = vec![*first];
        for pair in stroke.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            let n = (len / (r * 0.25).max(0.5)).ceil().max(1.0) as usize;
            for k in 1..=n {
                let t = k as f32 / n as f32;
                dabs.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        for [cx, cy] in dabs {
            let dx0 = ((cx - r).floor() as i64).max(bx0);
            let dy0 = ((cy - r).floor() as i64).max(by0);
            let dx1 = ((cx + r).ceil() as i64 + 1).min(bx1);
            let dy1 = ((cy + r).ceil() as i64 + 1).min(by1);
            for y in dy0..dy1 {
                let row = (y - by0) as usize * bw;
                let fy = y as f32 + 0.5 - cy;
                for x in dx0..dx1 {
                    let fx = x as f32 + 0.5 - cx;
                    let a = dab_alpha((fx * fx + fy * fy).sqrt(), r, stroke.hardness);
                    let c = &mut cover[row + (x - bx0) as usize];
                    *c = c.max(a);
                }
            }
        }
        for y in by0..by1 {
            let crow = (y - by0) as usize * bw;
            let mrow = (y * w) as usize;
            for x in bx0..bx1 {
                let a = cover[crow + (x - bx0) as usize];
                if a <= 0.0 {
                    continue;
                }
                let m = &mut mask.data[mrow + x as usize];
                *m = if stroke.keep { a + *m * (1.0 - a) } else { *m * (1.0 - a) };
            }
        }
    }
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

/// Smallest rectangle holding every pixel with any opacity, or `None`.
pub fn bounds(alpha: &Plane) -> Option<(u32, u32, u32, u32)> {
    let w = alpha.width as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (y, row) in alpha.data.chunks_exact(w).enumerate() {
        let mut any = false;
        for (x, a) in row.iter().enumerate() {
            if *a >= 0.5 / 255.0 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                any = true;
            }
        }
        if any {
            y0 = y0.min(y);
            y1 = y;
        }
    }
    (x0 != usize::MAX).then(|| (x0 as u32, y0 as u32, (x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32))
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
    fn strokes_keep_and_erase() {
        let mut m = Plane::filled(40, 40, 0.0);
        let keep = Stroke { keep: true, size: 10.0, hardness: 1.0, points: vec![[10.0, 20.0], [30.0, 20.0]] };
        apply_strokes(&mut m, &[keep]);
        assert_eq!(m.data[20 * 40 + 20], 1.0);
        assert_eq!(m.data[5 * 40 + 20], 0.0);
        let erase = Stroke { keep: false, size: 4.0, hardness: 1.0, points: vec![[20.0, 20.0]] };
        apply_strokes(&mut m, &[erase]);
        assert_eq!(m.data[20 * 40 + 20], 0.0);
        assert_eq!(m.data[20 * 40 + 12], 1.0);
        // A soft brush falls off towards its edge, and dabs do not add up.
        let mut s = Plane::filled(40, 40, 0.0);
        let soft = Stroke { keep: true, size: 20.0, hardness: 0.0, points: vec![[20.0, 20.0]; 30] };
        apply_strokes(&mut s, &[soft]);
        let centre = s.data[20 * 40 + 20];
        let edge = s.data[20 * 40 + 28];
        assert!(centre > 0.95 && edge > 0.0 && edge < 0.3, "{centre} {edge}");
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
    fn bounds_find_the_subject() {
        let a = plane(10, 8, |x, y| if (3..6).contains(&x) && (2..4).contains(&y) { 1.0 } else { 0.0 });
        assert_eq!(bounds(&a), Some((3, 2, 3, 2)));
        assert_eq!(bounds(&Plane::filled(4, 4, 0.0)), None);
    }
}
