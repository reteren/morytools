// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/algo/src/distort.rs,
// pixelate.rs, stylize.rs and stylize2.rs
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
    /// Voronoi cells around jittered points, each the colour at its point (2.6.9).
    Crystallize {
        cell: u32,
    },
    /// Every channel thresholded against random dots, mixed back by `amount`.
    Mezzotint {
        amount: f32,
    },
    /// Dots of the image's colours on a white canvas, `cell` px apart.
    Pointillize {
        cell: u32,
    },
    /// Four copies offset by `distance` px, averaged.
    Fragment {
        distance: f32,
    },
    /// Thin streaks blown from edges, up to `strength` px long, towards `angle`
    /// (degrees, 0 = rightwards, 90 = down; older effects without it blow right).
    /// `frequency`: the share of edges that start a streak, 0..100 (2.7.2).
    Wind {
        strength: f32,
        #[serde(default)]
        angle: f32,
        #[serde(default = "fifty")]
        frequency: f32,
    },
    /// Sobel edges per channel, dark lines on white.
    FindEdges,
    /// Pixels swapped with a random neighbour. `mode`: 0 normal, 1 darken only, 2 lighten only.
    Diffuse {
        mode: u8,
    },
    /// The image cut into `count` tiles along its short side, each shifted up to
    /// `offset` % of a tile. `fill` (0 background, 1 foreground, 2 inverse,
    /// 3 original) shows in the gaps; the colours come from the colour swatches.
    Tiles {
        count: u32,
        offset: f32,
        fill: u8,
        #[serde(default = "black")]
        foreground: [u8; 3],
        #[serde(default = "white")]
        background: [u8; 3],
    },
    /// Highlights inverted: channels above the middle turn back down.
    Solarize,
    /// Relief from the difference along the light `angle`, `height` px apart,
    /// `amount` % strong, on middle grey.
    Emboss {
        angle: f32,
        height: f32,
        amount: f32,
    },
}

fn black() -> [u8; 3] {
    [0, 0, 0]
}

fn white() -> [u8; 3] {
    [255, 255, 255]
}

fn one() -> f32 {
    1.0
}

fn fifty() -> f32 {
    50.0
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
            Self::Crystallize { cell } | Self::Pointillize { cell } => (1..=1000).contains(&cell),
            Self::Mezzotint { amount } => range(amount, 0.0, 1.0),
            Self::Fragment { distance } => range(distance, 0.0, 1000.0),
            Self::Wind { strength, angle, frequency } => {
                range(strength, 0.0, 1000.0) && angle.is_finite() && range(frequency, 0.0, 100.0)
            }
            Self::Diffuse { mode } => mode <= 2,
            Self::Tiles { count, offset, fill, .. } => {
                (1..=99).contains(&count) && range(offset, 0.0, 100.0) && fill <= 3
            }
            Self::Emboss { angle, height, amount } => {
                angle.is_finite() && range(height, 0.0, 1000.0) && range(amount, 0.0, 1000.0)
            }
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
    let raw = src.as_raw();
    let mut a = vec![[0.0; 4]; w * h];
    par_lines(&mut a, w, |first, chunk| {
        ctx.check()?;
        for (i, p) in chunk.iter_mut().enumerate() {
            let o = (first * w + i) * 4;
            *p = premul(&Rgba([raw[o], raw[o + 1], raw[o + 2], raw[o + 3]]));
        }
        Ok(())
    })?;
    let mut b = vec![[0.0; 4]; a.len()];
    // Three boxes match the Gaussian variance, with work independent of radius.
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let lower = ((ideal.floor() as usize).max(1) - 1) / 2 * 2 + 1;
    let upper = lower + 2;
    let n_lower = ((12.0 * sigma * sigma - 3.0 * (lower * lower) as f32 - 12.0 * lower as f32 - 9.0)
        / (-4.0 * lower as f32 - 4.0))
        .round()
        .clamp(0.0, 3.0) as usize;
    // Every line of a pass is independent, so lines run on all cores. Columns
    // are made rows by a transpose first: same arithmetic, contiguous memory.
    for pass in 0..3 {
        let radius = if pass < n_lower { lower / 2 } else { upper / 2 };
        box_lines(&a, &mut b, w, radius, sigma, ctx)?;
        transpose(&b, &mut a, w, h);
        box_lines(&a, &mut b, h, radius, sigma, ctx)?;
        transpose(&b, &mut a, h, w);
        ctx.progress(0.15 + pass as f32 * 0.2);
    }
    let mut out = vec![0u8; w * h * 4];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let band = h.div_ceil(threads).max(1) * w * 4;
    let a = &a;
    std::thread::scope(|scope| {
        for (i, chunk) in out.chunks_mut(band).enumerate() {
            scope.spawn(move || {
                for (j, px) in chunk.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    px.copy_from_slice(&straight(a[i * band / 4 + j]).0);
                }
            });
        }
    });
    ctx.check()?;
    Ok(RgbaImage::from_raw(src.width(), src.height(), out).expect("same size"))
}

/// Runs `f(first_line, lines)` over `dst` cut into bands of whole lines, one
/// band per core.
fn par_lines<F>(dst: &mut [Pixel], len: usize, f: F) -> MoryResult<()>
where
    F: Fn(usize, &mut [Pixel]) -> MoryResult<()> + Sync,
{
    let lines = dst.len() / len.max(1);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let band = lines.div_ceil(threads).max(1);
    let f = &f;
    std::thread::scope(|scope| -> MoryResult<()> {
        let jobs: Vec<_> = dst
            .chunks_mut(band * len)
            .enumerate()
            .map(|(i, chunk)| scope.spawn(move || f(i * band, chunk)))
            .collect();
        for job in jobs {
            job.join().map_err(|_| invalid("filter thread panicked"))??;
        }
        Ok(())
    })
}

/// One box (or, below sigma 1, one small three-tap) pass along lines of
/// `len` pixels: `src` and `dst` hold the same lines back to back.
#[allow(clippy::needless_range_loop)] // neighbours by index: i - radius, i + radius
fn box_lines(
    src: &[Pixel],
    dst: &mut [Pixel],
    len: usize,
    radius: usize,
    sigma: f32,
    ctx: &JobContext,
) -> MoryResult<()> {
    par_lines(dst, len, |first, chunk| {
        for (n, out) in chunk.chunks_mut(len).enumerate() {
            ctx.check()?;
            let a = &src[(first + n) * len..(first + n + 1) * len];
            if sigma < 1.0 {
                // Each of six passes contributes sigma²/3 along its axis.
                let weight = sigma * sigma / 6.0;
                for i in 0..len {
                    for c in 0..4 {
                        out[i][c] = a[i][c] * (1.0 - 2.0 * weight)
                            + (a[i.saturating_sub(1)][c] + a[(i + 1).min(len - 1)][c]) * weight;
                    }
                }
                continue;
            }
            let mut sum = [0.0f64; 4];
            for c in 0..4 {
                sum[c] = f64::from(a[0][c]) * (radius + 1) as f64
                    + f64::from(a[len - 1][c]) * radius.saturating_sub(len - 1) as f64;
            }
            for offset in 1..=radius.min(len - 1) {
                for c in 0..4 {
                    sum[c] += f64::from(a[offset][c]);
                }
            }
            for i in 0..len {
                for c in 0..4 {
                    out[i][c] = (sum[c] / (radius * 2 + 1) as f64) as f32;
                }
                let left = i.saturating_sub(radius);
                let right = (i + radius + 1).min(len - 1);
                for c in 0..4 {
                    sum[c] += f64::from(a[right][c]) - f64::from(a[left][c]);
                }
            }
        }
        Ok(())
    })
}

/// `src` is `h` lines of `w` pixels; `dst` becomes `w` lines of `h`.
fn transpose(src: &[Pixel], dst: &mut [Pixel], w: usize, h: usize) {
    const TILE: usize = 32;
    // Cannot fail: the closure never returns an error.
    let _ = par_lines(dst, h, |first, chunk| {
        let lines = chunk.len() / h;
        for y0 in (0..h).step_by(TILE) {
            for x in 0..lines {
                let col = first + x;
                for y in y0..(y0 + TILE).min(h) {
                    chunk[x * h + y] = src[y * w + col];
                }
            }
        }
        Ok(())
    });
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
                Filter::Crystallize { cell } if cell > 1 => {
                    let (gx, gy) = nearest_point(x, y, cell as f32);
                    let (px, py) = cell_point(gx, gy, cell as f32);
                    q = *at(src, px.floor() as i64, py.floor() as i64);
                }
                Filter::Mezzotint { amount } => {
                    for c in 0..3 {
                        let v = f32::from(p[c]);
                        let dot = if v / 255.0 > noise(MEZZO_SEED, x, y, c as u32) { 255.0 } else { 0.0 };
                        q[c] = byte(v + (dot - v) * amount);
                    }
                }
                Filter::Pointillize { cell } if cell > 1 => {
                    q = pointillize_pixel(src, p, x, y, cell as f32);
                }
                Filter::Fragment { distance } if distance > 0.0 => {
                    let d = distance.round() as i64;
                    let (x, y) = (i64::from(x), i64::from(y));
                    let mut sum = [0.0; 4];
                    for (dx, dy) in [(-d, 0), (d, 0), (0, -d), (0, d)] {
                        let s = premul(at(src, x + dx, y + dy));
                        for c in 0..4 {
                            sum[c] += s[c] * 0.25;
                        }
                    }
                    q = straight(sum);
                }
                Filter::Wind { strength, angle, frequency } if strength >= 1.0 => {
                    q = wind_pixel(src, p, x, y, (strength, angle, frequency));
                }
                Filter::FindEdges => {
                    let (x, y) = (i64::from(x), i64::from(y));
                    for c in 0..3 {
                        let g = |dx: i64, dy: i64| f32::from(at(src, x + dx, y + dy)[c]);
                        let gx =
                            (g(1, -1) + 2.0 * g(1, 0) + g(1, 1)) - (g(-1, -1) + 2.0 * g(-1, 0) + g(-1, 1));
                        let gy =
                            (g(-1, 1) + 2.0 * g(0, 1) + g(1, 1)) - (g(-1, -1) + 2.0 * g(0, -1) + g(1, -1));
                        q[c] = byte(255.0 - gx.hypot(gy));
                    }
                }
                Filter::Diffuse { mode } => {
                    let dx = (noise(DIFFUSE_SEED, x, y, 1) * 3.0) as i64 - 1;
                    let dy = (noise(DIFFUSE_SEED, x, y, 2) * 3.0) as i64 - 1;
                    let n = *at(src, i64::from(x) + dx, i64::from(y) + dy);
                    // Darken / lighten only never pull a hole into an opaque pixel.
                    let solid = n[3] > 0 || p[3] == 0;
                    let take = match mode {
                        1 => solid && luma(n) < luma(*p),
                        2 => solid && luma(n) > luma(*p),
                        _ => true,
                    };
                    if take {
                        q = n;
                    }
                }
                Filter::Tiles { count, offset, fill, foreground, background } => {
                    q = tile_pixel(src, p, x, y, (count, offset, fill), foreground, background);
                }
                Filter::Solarize => {
                    for c in 0..3 {
                        if p[c] > 127 {
                            q[c] = 255 - p[c];
                        }
                    }
                }
                Filter::Emboss { angle, height, amount } => {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    let h = height.max(1.0);
                    let (dx, dy) = ((cos * h).round() as i64, (-sin * h).round() as i64);
                    let (x, y) = (i64::from(x), i64::from(y));
                    let (a, b) = (at(src, x + dx, y + dy), at(src, x - dx, y - dy));
                    let k = amount / 100.0;
                    for c in 0..3 {
                        q[c] = byte(128.0 + k * (f32::from(a[c]) - f32::from(b[c])));
                    }
                }
                _ => {}
            }
            let i = ((row * width + x) * 4) as usize;
            chunk[i..i + 4].copy_from_slice(&q.0);
        }
    }
    Ok(())
}

const MEZZO_SEED: u32 = 0x6d65_7a7a;
const WIND_SEED: u32 = 0x7769_6e64;
const DIFFUSE_SEED: u32 = 0x6469_6666;
const CELL_SEED: u32 = 0x6365_6c6c;

/// The source pixel at (x, y); outside the layer, the nearest edge pixel.
fn at(src: &RgbaImage, x: i64, y: i64) -> &Rgba<u8> {
    let x = x.clamp(0, i64::from(src.width()) - 1) as u32;
    let y = y.clamp(0, i64::from(src.height()) - 1) as u32;
    src.get_pixel(x, y)
}

/// 0..1, fixed per grid cell (cells may lie left of or above the layer).
fn hash(gx: i32, gy: i32, c: u32) -> f32 {
    noise(CELL_SEED, gx as u32, gy as u32, c)
}

/// The jittered point of grid cell (gx, gy), cells `cell` px wide.
fn cell_point(gx: i32, gy: i32, cell: f32) -> (f32, f32) {
    ((gx as f32 + 0.1 + 0.8 * hash(gx, gy, 1)) * cell, (gy as f32 + 0.1 + 0.8 * hash(gx, gy, 2)) * cell)
}

/// The cell whose point lies nearest the pixel centre.
fn nearest_point(x: u32, y: u32, cell: f32) -> (i32, i32) {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let (cx, cy) = ((fx / cell).floor() as i32, (fy / cell).floor() as i32);
    let mut best = (cx, cy, f32::MAX);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (px, py) = cell_point(cx + dx, cy + dy, cell);
            let d = (px - fx).powi(2) + (py - fy).powi(2);
            if d < best.2 {
                best = (cx + dx, cy + dy, d);
            }
        }
    }
    (best.0, best.1)
}

/// Wind (2.7.1, author: "ours smears, Photoshop draws thin lines"): looking
/// upwind from the pixel, the nearest streak that reaches it wins. A streak
/// starts at a pixel brighter than the next one downwind by more than 16, on
/// a random share (`frequency`) of such edges;
/// it is one pixel thick, carries that pixel's colour solid and fades only
/// over its last third, so it reads as a crisp line, not a blur.
/// `spec`: strength (px), angle (degrees), frequency (% of edges).
fn wind_pixel(src: &RgbaImage, p: &Rgba<u8>, x: u32, y: u32, spec: (f32, f32, f32)) -> Rgba<u8> {
    let (strength, angle, frequency) = spec;
    let reach = strength.round().max(1.0) as i32;
    let density = frequency / 100.0;
    let (sin, cos) = angle.to_radians().sin_cos();
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let t = (fx * cos + fy * sin).floor() as i32;
    let row = (fy * cos - fx * sin).floor() as i32;
    let (w, h) = (src.width() as i64, src.height() as i64);
    let light = |px: i64, py: i64| f32::from(luma(*at(src, px, py)));
    for k in 1..=reach {
        let (qx, qy) = (fx - cos * k as f32, fy - sin * k as f32);
        let (ix, iy) = (qx.floor() as i64, qy.floor() as i64);
        if ix < 0 || iy < 0 || ix >= w || iy >= h {
            break;
        }
        let ahead = ((qx + cos).floor() as i64, (qy + sin).floor() as i64);
        // Light bleeds into dark, as in Photoshop: only a brighter pixel starts a streak.
        if light(ix, iy) - light(ahead.0, ahead.1) <= 16.0 {
            continue;
        }
        let start = (t - k) as u32;
        if noise(WIND_SEED, start, row as u32, 0) >= density {
            continue;
        }
        let len = (reach as f32 * (0.1 + 0.9 * noise(WIND_SEED, start, row as u32, 1).powi(2))).max(2.0);
        if k as f32 > len {
            continue;
        }
        // A soft end over the last 60% (smoothstep), and the colour of three
        // pixels at the start (it and two upwind) rather than one, so a streak
        // does not carry a single dark outline or freckle pixel (author, 2.7.2:
        // "too much dirt").
        let f = ((len - k as f32) / (0.6 * len)).clamp(0.0, 1.0);
        let weight = f * f * (3.0 - 2.0 * f);
        let mut colour = [0.0f32; 4];
        for j in 0..3 {
            let c = at(src, (qx - cos * j as f32).floor() as i64, (qy - sin * j as f32).floor() as i64);
            for ch in 0..4 {
                colour[ch] += f32::from(c[ch]) / 3.0;
            }
        }
        let mut q = *p;
        for ch in 0..4 {
            let v = f32::from(p[ch]);
            q[ch] = byte(v + (colour[ch] - v) * weight);
        }
        return q;
    }
    *p
}

/// Pointillize: dots of random size coloured from the image at their centre,
/// on white; the dot the pixel lies deepest inside wins.
fn pointillize_pixel(src: &RgbaImage, p: &Rgba<u8>, x: u32, y: u32, cell: f32) -> Rgba<u8> {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let (cx, cy) = ((fx / cell).floor() as i32, (fy / cell).floor() as i32);
    let mut best: Option<(f32, i32, i32)> = None;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (gx, gy) = (cx + dx, cy + dy);
            let (px, py) = cell_point(gx, gy, cell);
            let radius = cell * (0.45 + 0.35 * hash(gx, gy, 13));
            let depth = radius - (px - fx).hypot(py - fy);
            if depth > -0.5 && best.is_none_or(|b| depth > b.0) {
                best = Some((depth, gx, gy));
            }
        }
    }
    let mut q = Rgba([255, 255, 255, p[3]]);
    if let Some((depth, gx, gy)) = best {
        let (px, py) = cell_point(gx, gy, cell);
        let dot = at(src, px.floor() as i64, py.floor() as i64);
        // A little brightness jitter per dot, as in painted points.
        let jitter = (hash(gx, gy, 17) - 0.5) * 20.0;
        let k = (depth + 0.5).clamp(0.0, 1.0);
        for c in 0..4 {
            let d = f32::from(dot[c]) + if c < 3 { jitter } else { 0.0 };
            q[c] = byte(f32::from(q[c]) + (d - f32::from(q[c])) * k);
        }
    }
    q
}

/// Tiles: the topmost shifted tile over the pixel, or the gap fill.
/// `spec`: tile count along the short side, the shift in % of a tile, the fill.
fn tile_pixel(
    src: &RgbaImage,
    p: &Rgba<u8>,
    x: u32,
    y: u32,
    spec: (u32, f32, u8),
    foreground: [u8; 3],
    background: [u8; 3],
) -> Rgba<u8> {
    let (count, offset, fill) = spec;
    let (w, h) = (src.width() as f32, src.height() as f32);
    let size = (w.min(h) / count.clamp(1, 99) as f32).max(1.0);
    let reach = offset.clamp(0.0, 100.0) / 100.0 * size;
    let shift =
        |gx: i32, gy: i32| ((hash(gx, gy, 31) * 2.0 - 1.0) * reach, (hash(gx, gy, 32) * 2.0 - 1.0) * reach);
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let (gx, gy) = ((fx / size).floor() as i32, (fy / size).floor() as i32);
    // Tiles are laid row by row, so the one later in that order lies on top.
    let mut hit: Option<((i32, i32), f32, f32)> = None;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (gx + dx, gy + dy);
            if cx < 0 || cy < 0 || cx as f32 * size >= w || cy as f32 * size >= h {
                continue;
            }
            let (ox, oy) = shift(cx, cy);
            let (u, v) = (fx - ox - cx as f32 * size, fy - oy - cy as f32 * size);
            if u >= 0.0 && v >= 0.0 && u < size && v < size && hit.is_none_or(|(o, ..)| (cy, cx) > o) {
                hit = Some(((cy, cx), ox, oy));
            }
        }
    }
    match hit {
        Some((_, ox, oy)) => *at(src, (fx - ox).floor() as i64, (fy - oy).floor() as i64),
        None => match fill {
            0 => Rgba([background[0], background[1], background[2], 255]),
            1 => Rgba([foreground[0], foreground[1], foreground[2], 255]),
            2 => Rgba([255 - p[0], 255 - p[1], 255 - p[2], p[3]]),
            _ => *p,
        },
    }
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
            Filter::Crystallize { cell: 3 },
            Filter::Mezzotint { amount: 1.0 },
            Filter::Pointillize { cell: 3 },
            Filter::Fragment { distance: 2.0 },
            Filter::Wind { strength: 5.0, angle: 0.0, frequency: 50.0 },
            Filter::Wind { strength: 5.0, angle: 135.0, frequency: 90.0 },
            Filter::FindEdges,
            Filter::Diffuse { mode: 0 },
            Filter::Diffuse { mode: 1 },
            Filter::Tiles { count: 2, offset: 30.0, fill: 0, foreground: [0; 3], background: [255; 3] },
            Filter::Solarize,
            Filter::Emboss { angle: 135.0, height: 2.0, amount: 150.0 },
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
            r#"{"kind":"crystallize","cell":6}"#,
            r#"{"kind":"mezzotint","amount":1}"#,
            r#"{"kind":"pointillize","cell":6}"#,
            r#"{"kind":"fragment","distance":4}"#,
            r#"{"kind":"wind","strength":20}"#,
            r#"{"kind":"findEdges"}"#,
            r#"{"kind":"diffuse","mode":0}"#,
            r#"{"kind":"tiles","count":3,"offset":20,"fill":1,"foreground":[10,20,30],"background":[250,250,250]}"#,
            r#"{"kind":"solarize"}"#,
            r#"{"kind":"emboss","angle":135,"height":3,"amount":100}"#,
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
