// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/algo/src/distort.rs
//! Cancellable layer filters. Spatial sampling and blurring use premultiplied alpha.

use std::path::Path;

use image::{Rgba, RgbaImage};
use mory_core::{JobContext, MoryResult};
use serde::{Deserialize, Serialize};

use super::{invalid, load_png};
use crate::imageio::img_err;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Filter {
    GaussianBlur {
        radius: f32,
    },
    MotionBlur {
        angle: f32,
        distance: f32,
    },
    Pixelate {
        cell: u32,
    },
    Twirl {
        angle: f32,
        radius: f32,
    },
    /// `radius`: the lens size, 1 = the layer's half width/height (2.6.8;
    /// older effects without it keep that size).
    Spherize {
        amount: f32,
        #[serde(default = "one")]
        radius: f32,
    },
    Sharpen {
        amount: f32,
        radius: f32,
    },
    AddNoise {
        amount: f32,
        mono: bool,
        seed: u32,
    },
    BrightnessContrast {
        brightness: f32,
        contrast: f32,
    },
    HueSaturation {
        hue: f32,
        saturation: f32,
        lightness: f32,
    },
    Invert,
    Desaturate,
    Posterize {
        levels: u8,
    },
    Threshold {
        level: u8,
    },
}

fn one() -> f32 {
    1.0
}

impl Filter {
    fn validate(&self) -> MoryResult<()> {
        let range = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
        let valid = match *self {
            Self::GaussianBlur { radius } => range(radius, 0.0, 4096.0),
            Self::MotionBlur { angle, distance } => angle.is_finite() && range(distance, 0.0, 4096.0),
            Self::Pixelate { cell } => cell > 0,
            Self::Twirl { angle, radius } => range(angle, -9999.0, 9999.0) && range(radius, 0.0, 3.0),
            Self::Spherize { amount, radius } => range(amount, -1.0, 1.0) && range(radius, 0.0, 3.0),
            Self::Sharpen { amount, radius } => range(amount, 0.0, 10.0) && range(radius, 0.0, 4096.0),
            Self::AddNoise { amount, .. } => range(amount, 0.0, 1.0),
            Self::BrightnessContrast { brightness, contrast } => {
                range(brightness, -1.0, 1.0) && range(contrast, -1.0, 1.0)
            }
            Self::HueSaturation { hue, saturation, lightness } => {
                hue.is_finite() && range(saturation, -1.0, 1.0) && range(lightness, -1.0, 1.0)
            }
            Self::Posterize { levels } => levels >= 2,
            _ => true,
        };
        if valid {
            Ok(())
        } else {
            Err(invalid("filter parameters are out of range"))
        }
    }
}

/// The Editor's live path: pixels arrive as raw RGBA from the webview and go
/// back the same way, so no PNG is encoded or written per preview (D-062).
pub fn apply_rgba(
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    filter: &Filter,
    ctx: &JobContext,
) -> MoryResult<Vec<u8>> {
    filter.validate()?;
    let src = RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| invalid("pixel buffer does not match the size"))?;
    Ok(render(&src, filter, ctx)?.into_raw())
}

pub fn apply(
    input: &Path,
    selection: Option<&Path>,
    output: &Path,
    filter: &Filter,
    ctx: &JobContext,
) -> MoryResult<()> {
    ctx.check()?;
    filter.validate()?;
    let original = load_png(input)?;
    let mask = selection.map(load_png).transpose()?;
    if mask.as_ref().is_some_and(|m| m.dimensions() != original.dimensions()) {
        return Err(invalid("selection dimensions must match the layer"));
    }
    ctx.progress(0.1);
    let mut result = render(&original, filter, ctx)?;
    if let Some(mask) = mask {
        for y in 0..original.height() {
            ctx.check()?;
            for x in 0..original.width() {
                let a = u32::from(mask.get_pixel(x, y)[0]);
                let p = result.get_pixel_mut(x, y);
                let src = original.get_pixel(x, y);
                for c in 0..4 {
                    p[c] = ((u32::from(src[c]) * (255 - a) + u32::from(p[c]) * a + 127) / 255) as u8;
                }
            }
        }
    }
    ctx.check()?;
    result.save_with_format(output, image::ImageFormat::Png).map_err(img_err)?;
    ctx.progress(1.0);
    Ok(())
}

type Pixel = [f32; 4];

fn premul(p: &Rgba<u8>) -> Pixel {
    let a = f32::from(p[3]) / 255.0;
    [f32::from(p[0]) * a, f32::from(p[1]) * a, f32::from(p[2]) * a, f32::from(p[3])]
}

fn straight(p: Pixel) -> Rgba<u8> {
    if p[3] <= 0.0001 {
        return Rgba([0, 0, 0, 0]);
    }
    Rgba([byte(p[0] * 255.0 / p[3]), byte(p[1] * 255.0 / p[3]), byte(p[2] * 255.0 / p[3]), byte(p[3])])
}

fn byte(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Bilinear sampling in associated alpha; repeat the edge outside the layer.
fn sample(src: &RgbaImage, x: f32, y: f32) -> Pixel {
    let x = x.clamp(0.0, (src.width() - 1) as f32);
    let y = y.clamp(0.0, (src.height() - 1) as f32);
    let (ix, iy) = (x as u32, y as u32);
    let (fx, fy) = (x.fract(), y.fract());
    let mut out = [0.0; 4];
    for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            let p = premul(src.get_pixel((ix + dx).min(src.width() - 1), (iy + dy).min(src.height() - 1)));
            for c in 0..4 {
                out[c] += p[c] * wx * wy;
            }
        }
    }
    out
}

fn blur(src: &RgbaImage, sigma: f32, ctx: &JobContext) -> MoryResult<RgbaImage> {
    if sigma == 0.0 {
        return Ok(src.clone());
    }
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mut a = Vec::with_capacity(w * h);
    for row in src.rows() {
        ctx.check()?;
        a.extend(row.map(premul));
    }
    let mut b = vec![[0.0; 4]; a.len()];
    // Three boxes match the Gaussian variance, with work independent of radius.
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let lower = ((ideal.floor() as usize).max(1) - 1) / 2 * 2 + 1;
    let upper = lower + 2;
    let n_lower = ((12.0 * sigma * sigma - 3.0 * (lower * lower) as f32 - 12.0 * lower as f32 - 9.0)
        / (-4.0 * lower as f32 - 4.0))
        .round()
        .clamp(0.0, 3.0) as usize;
    for pass in 0..3 {
        let radius = if pass < n_lower { lower / 2 } else { upper / 2 };
        for vertical in [false, true] {
            let (lines, len, stride) = if vertical { (w, h, w) } else { (h, w, 1) };
            for line in 0..lines {
                ctx.check()?;
                let base = if vertical { line } else { line * w };
                if sigma < 1.0 {
                    // Each of six passes contributes sigma²/3 along its axis.
                    let weight = sigma * sigma / 6.0;
                    for i in 0..len {
                        for c in 0..4 {
                            b[base + i * stride][c] = a[base + i * stride][c] * (1.0 - 2.0 * weight)
                                + (a[base + i.saturating_sub(1) * stride][c]
                                    + a[base + (i + 1).min(len - 1) * stride][c])
                                    * weight;
                        }
                    }
                    continue;
                }
                let mut sum = [0.0f64; 4];
                for c in 0..4 {
                    sum[c] = f64::from(a[base][c]) * (radius + 1) as f64
                        + f64::from(a[base + (len - 1) * stride][c]) * radius.saturating_sub(len - 1) as f64;
                }
                for offset in 1..=radius.min(len - 1) {
                    for c in 0..4 {
                        sum[c] += f64::from(a[base + offset * stride][c]);
                    }
                }
                for i in 0..len {
                    for c in 0..4 {
                        b[base + i * stride][c] = (sum[c] / (radius * 2 + 1) as f64) as f32;
                    }
                    let left = i.saturating_sub(radius);
                    let right = (i + radius + 1).min(len - 1);
                    for c in 0..4 {
                        sum[c] +=
                            f64::from(a[base + right * stride][c]) - f64::from(a[base + left * stride][c]);
                    }
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
        ctx.progress(0.15 + pass as f32 * 0.2);
    }
    let mut out = src.clone();
    for (y, row) in out.rows_mut().enumerate() {
        ctx.check()?;
        for (x, p) in row.enumerate() {
            *p = straight(a[y * w + x]);
        }
    }
    Ok(out)
}

fn render(src: &RgbaImage, filter: &Filter, ctx: &JobContext) -> MoryResult<RgbaImage> {
    match *filter {
        Filter::GaussianBlur { radius } => return blur(src, radius, ctx),
        Filter::Pixelate { cell: 1 } => return Ok(src.clone()),
        _ => {}
    }
    let mut out = src.clone();
    if let Filter::Pixelate { cell } = *filter {
        let cell = cell.min(src.width().max(src.height()));
        for by in (0..src.height()).step_by(cell as usize) {
            for bx in (0..src.width()).step_by(cell as usize) {
                let (ex, ey) =
                    (bx.saturating_add(cell).min(src.width()), by.saturating_add(cell).min(src.height()));
                let mut sum = [0.0f64; 4];
                for y in by..ey {
                    ctx.check()?;
                    for x in bx..ex {
                        let p = premul(src.get_pixel(x, y));
                        for c in 0..4 {
                            sum[c] += f64::from(p[c]);
                        }
                    }
                }
                let count = f64::from(ex - bx) * f64::from(ey - by);
                let p = straight(sum.map(|v| (v / count) as f32));
                for y in by..ey {
                    ctx.check()?;
                    for x in bx..ex {
                        out.put_pixel(x, y, p);
                    }
                }
            }
            ctx.progress(0.1 + 0.8 * by as f32 / src.height() as f32);
        }
        return Ok(out);
    }
    let blurred =
        if let Filter::Sharpen { radius, .. } = *filter { Some(blur(src, radius, ctx)?) } else { None };
    let (cx, cy) = ((src.width() as f32 - 1.0) / 2.0, (src.height() as f32 - 1.0) / 2.0);
    let width = src.width();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let band = (src.height() as usize).div_ceil(threads).max(1);
    let row_bytes = width as usize * 4;
    let blurred = blurred.as_ref();
    // Every output pixel depends only on the source, so bands of rows run on
    // all cores at once (a live preview waits on this).
    std::thread::scope(|scope| -> MoryResult<()> {
        let jobs: Vec<_> = out
            .chunks_mut(band * row_bytes)
            .enumerate()
            .map(|(i, chunk)| {
                scope.spawn(move || {
                    pixel_band(src, blurred, filter, ctx, chunk, (i * band) as u32, width, cx, cy)
                })
            })
            .collect();
        for job in jobs {
            job.join().map_err(|_| invalid("filter thread panicked"))??;
        }
        Ok(())
    })?;
    ctx.progress(0.9);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn pixel_band(
    src: &RgbaImage,
    blurred: Option<&RgbaImage>,
    filter: &Filter,
    ctx: &JobContext,
    chunk: &mut [u8],
    y0: u32,
    width: u32,
    cx: f32,
    cy: f32,
) -> MoryResult<()> {
    let rows = chunk.len() as u32 / (width * 4);
    for row in 0..rows {
        let y = y0 + row;
        ctx.check()?;
        for x in 0..width {
            let p = src.get_pixel(x, y);
            let mut q = *p;
            match *filter {
                Filter::MotionBlur { angle, distance } if distance > 0.0 => {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    let steps = distance.ceil() as u32 + 1;
                    let mut sum = [0.0; 4];
                    for i in 0..steps {
                        if i % 64 == 0 {
                            ctx.check()?;
                        }
                        let t = (i as f32 / (steps - 1) as f32 - 0.5) * distance;
                        let s = sample(src, x as f32 + t * cos, y as f32 + t * sin);
                        for c in 0..4 {
                            sum[c] += s[c] / steps as f32;
                        }
                    }
                    q = straight(sum);
                }
                Filter::Twirl { angle, radius } if radius > 0.0 && angle != 0.0 => {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    let r = dx.hypot(dy) / (src.width().min(src.height()) as f32 * 0.5 * radius);
                    if r < 1.0 {
                        let (s, c) = (angle.to_radians() * (1.0 - r)).sin_cos();
                        q = straight(sample(src, cx + dx * c - dy * s, cy + dx * s + dy * c));
                    }
                }
                Filter::Spherize { amount, radius } if amount != 0.0 && radius > 0.0 => {
                    let (hx, hy) = (src.width() as f32 / 2.0 * radius, src.height() as f32 / 2.0 * radius);
                    let (u, v) = ((x as f32 - cx) / hx, (y as f32 - cy) / hy);
                    let r = u.hypot(v);
                    if r > 0.0 && r < 1.0 {
                        let target = if amount >= 0.0 {
                            r.asin() * 2.0 / std::f32::consts::PI
                        } else {
                            (r * std::f32::consts::FRAC_PI_2).sin()
                        };
                        let k = (r + amount.abs() * (target - r)) / r;
                        q = straight(sample(src, cx + u * k * hx, cy + v * k * hy));
                    }
                }
                Filter::Sharpen { amount, .. } => {
                    let b = blurred.expect("sharpen blur").get_pixel(x, y);
                    for c in 0..3 {
                        q[c] = byte(f32::from(p[c]) + amount * (f32::from(p[c]) - f32::from(b[c])));
                    }
                }
                Filter::AddNoise { amount, mono, seed } => {
                    for c in 0..3 {
                        let n = noise(seed, x, y, if mono { 0 } else { c as u32 });
                        q[c] = byte(f32::from(p[c]) + (n * 2.0 - 1.0) * amount * 255.0);
                    }
                }
                Filter::BrightnessContrast { brightness, contrast } => {
                    let gain =
                        if contrast >= 0.0 { 1.0 / (1.0 - contrast).max(0.001) } else { 1.0 + contrast };
                    for c in 0..3 {
                        q[c] = byte(((f32::from(p[c]) / 255.0 - 0.5) * gain + 0.5 + brightness) * 255.0);
                    }
                }
                Filter::HueSaturation { hue, saturation, lightness } => {
                    let rgb = hue_saturation(*p, hue, saturation, lightness);
                    q.0[..3].copy_from_slice(&rgb);
                }
                Filter::Invert => {
                    for c in 0..3 {
                        q[c] = 255 - p[c];
                    }
                }
                Filter::Desaturate => {
                    let l = luma(*p);
                    q.0[..3].fill(l);
                }
                Filter::Posterize { levels } => {
                    let n = f32::from(levels - 1);
                    for c in 0..3 {
                        q[c] = byte((f32::from(p[c]) * n / 255.0).round() * 255.0 / n);
                    }
                }
                Filter::Threshold { level } => {
                    q.0[..3].fill(if luma(*p) >= level { 255 } else { 0 });
                }
                _ => {}
            }
            let i = ((row * width + x) * 4) as usize;
            chunk[i..i + 4].copy_from_slice(&q.0);
        }
    }
    Ok(())
}

fn noise(seed: u32, x: u32, y: u32, c: u32) -> f32 {
    let mut n = seed ^ x.wrapping_mul(0x9e3779b9) ^ y.wrapping_mul(0x85ebca6b) ^ c.wrapping_mul(0xc2b2ae35);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846ca68b);
    n ^= n >> 16;
    (n >> 8) as f32 / 16_777_215.0
}

fn luma(p: Rgba<u8>) -> u8 {
    byte(0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]))
}

fn hue_saturation(p: Rgba<u8>, degrees: f32, saturation: f32, lightness: f32) -> [u8; 3] {
    if degrees == 0.0 && saturation == 0.0 && lightness == 0.0 {
        return [p[0], p[1], p[2]];
    }
    let [r, g, b] = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let delta = max - min;
    let mut l = (max + min) / 2.0;
    let mut s = if delta == 0.0 { 0.0 } else { delta / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if delta == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    let h = (h + degrees.rem_euclid(360.0) / 60.0).rem_euclid(6.0);
    s = if saturation < 0.0 { s * (1.0 + saturation) } else { s + (1.0 - s) * saturation };
    l = if lightness < 0.0 { l * (1.0 + lightness) } else { l + (1.0 - l) * lightness };
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = chroma * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let rgb = match h as u8 {
        0 => [chroma, x, 0.0],
        1 => [x, chroma, 0.0],
        2 => [0.0, chroma, x],
        3 => [0.0, x, chroma],
        4 => [x, 0.0, chroma],
        _ => [chroma, 0.0, x],
    };
    rgb.map(|v| byte((v + l - chroma / 2.0) * 255.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filters() -> Vec<Filter> {
        vec![
            Filter::GaussianBlur { radius: 12.0 },
            Filter::MotionBlur { angle: 37.0, distance: 8.0 },
            Filter::Pixelate { cell: 3 },
            Filter::Twirl { angle: 120.0, radius: 0.8 },
            Filter::Spherize { amount: 0.7, radius: 1.0 },
            Filter::Sharpen { amount: 1.5, radius: 2.0 },
            Filter::AddNoise { amount: 0.2, mono: false, seed: 42 },
            Filter::BrightnessContrast { brightness: 0.2, contrast: -0.2 },
            Filter::HueSaturation { hue: 80.0, saturation: 0.3, lightness: -0.1 },
            Filter::Invert,
            Filter::Desaturate,
            Filter::Posterize { levels: 5 },
            Filter::Threshold { level: 120 },
        ]
    }

    fn fixture() -> RgbaImage {
        RgbaImage::from_fn(7, 5, |x, y| Rgba([(x * 35) as u8, (y * 50) as u8, 100, ((x + y) * 23) as u8]))
    }

    #[test]
    fn all_filters_preserve_size_and_respect_empty_selection() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let mask = dir.path().join("mask.png");
        let output = dir.path().join("out.png");
        let source = fixture();
        source.save(&input).unwrap();
        image::GrayImage::new(7, 5).save(&mask).unwrap();
        for filter in filters() {
            apply(&input, None, &output, &filter, &JobContext::detached()).unwrap();
            assert_eq!(load_png(&output).unwrap().dimensions(), source.dimensions(), "{filter:?}");
            apply(&input, Some(&mask), &output, &filter, &JobContext::detached()).unwrap();
            assert_eq!(load_png(&output).unwrap(), source, "{filter:?}");
        }
    }

    #[test]
    fn identities_and_alpha_edges() {
        let ctx = JobContext::detached();
        let src = fixture();
        let inverse = render(&src, &Filter::Invert, &ctx).unwrap();
        assert_eq!(render(&inverse, &Filter::Invert, &ctx).unwrap(), src);
        assert_eq!(render(&src, &Filter::Pixelate { cell: 1 }, &ctx).unwrap(), src);
        let red = RgbaImage::from_fn(
            7,
            5,
            |x, _| if x < 3 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 255, 0, 0]) },
        );
        for filter in [
            Filter::GaussianBlur { radius: 0.5 },
            Filter::GaussianBlur { radius: 4.0 },
            Filter::MotionBlur { angle: 0.0, distance: 4.0 },
        ] {
            let out = render(&red, &filter, &ctx).unwrap();
            for p in out.pixels().filter(|p| p[3] > 0) {
                assert_eq!(&p.0[..3], &[255, 0, 0]);
            }
        }
    }

    #[test]
    fn noise_is_seeded_and_parameters_are_validated() {
        let src = fixture();
        let ctx = JobContext::detached();
        let filter = Filter::AddNoise { amount: 0.5, mono: true, seed: 5 };
        assert_eq!(render(&src, &filter, &ctx).unwrap(), render(&src, &filter, &ctx).unwrap());
        assert!(Filter::GaussianBlur { radius: f32::NAN }.validate().is_err());
        assert!(Filter::Pixelate { cell: 0 }.validate().is_err());
        assert!(Filter::Posterize { levels: 1 }.validate().is_err());
    }

    #[test]
    fn selection_weights_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.png");
        let mask = dir.path().join("mask.png");
        let output = dir.path().join("out.png");
        RgbaImage::from_pixel(3, 1, Rgba([20, 40, 60, 80])).save(&input).unwrap();
        RgbaImage::from_fn(3, 1, |x, _| {
            let v = [0, 128, 255][x as usize];
            Rgba([v, v, v, 255])
        })
        .save(&mask)
        .unwrap();
        apply(&input, Some(&mask), &output, &Filter::Invert, &JobContext::detached()).unwrap();
        let out = load_png(&output).unwrap();
        assert_eq!(*out.get_pixel(0, 0), Rgba([20, 40, 60, 80]));
        assert_eq!(*out.get_pixel(1, 0), Rgba([128, 128, 128, 80]));
        assert_eq!(*out.get_pixel(2, 0), Rgba([235, 215, 195, 80]));
        let cancelled = dir.path().join("cancelled.png");
        let ctx = JobContext::detached();
        ctx.cancel_token().cancel();
        assert!(matches!(
            apply(&input, None, &cancelled, &Filter::Invert, &ctx),
            Err(mory_core::MoryError::Cancelled)
        ));
        assert!(!cancelled.exists());
        image::GrayImage::new(1, 1).save(&mask).unwrap();
        assert!(apply(&input, Some(&mask), &output, &Filter::Invert, &JobContext::detached()).is_err());
    }

    #[test]
    fn large_radius_preserves_constant_one_pixel_axes() {
        for (w, h) in [(1, 1), (1, 7), (9, 1)] {
            let src = RgbaImage::from_pixel(w, h, Rgba([100, 200, 30, 70]));
            assert_eq!(blur(&src, 4096.0, &JobContext::detached()).unwrap(), src);
        }
    }

    #[test]
    fn frontend_filter_payloads_deserialize_and_change_pixels() {
        let payloads = [
            r#"{"kind":"gaussianBlur","radius":5}"#,
            r#"{"kind":"motionBlur","angle":0,"distance":20}"#,
            r#"{"kind":"twirl","angle":120,"radius":0.8}"#,
            r#"{"kind":"spherize","amount":0.6}"#,
            r#"{"kind":"pixelate","cell":10}"#,
            r#"{"kind":"sharpen","amount":1,"radius":1.5}"#,
            r#"{"kind":"addNoise","amount":0.15,"mono":false,"seed":42}"#,
            r#"{"kind":"brightnessContrast","brightness":0.2,"contrast":0.1}"#,
            r#"{"kind":"hueSaturation","hue":0,"saturation":0.3,"lightness":0}"#,
            r#"{"kind":"posterize","levels":4}"#,
            r#"{"kind":"threshold","level":128}"#,
            r#"{"kind":"invert"}"#,
            r#"{"kind":"desaturate"}"#,
        ];
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("layer.png");
        let output = dir.path().join("filtered.png");
        let source = RgbaImage::from_fn(24, 20, |x, y| {
            Rgba([
                ((x * 71 + y * 13) % 245) as u8,
                ((x * 17 + y * 49) % 240) as u8,
                ((x * 37 + y * 19) % 235) as u8,
                255,
            ])
        });
        source.save(&input).unwrap();
        for payload in payloads {
            let filter: Filter = serde_json::from_str(payload).unwrap();
            apply(&input, None, &output, &filter, &JobContext::detached()).unwrap();
            assert_ne!(load_png(&output).unwrap(), source, "{payload}");
        }
    }
}
