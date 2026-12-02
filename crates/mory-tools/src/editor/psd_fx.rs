//! What a PSD keeps beyond raster pixels and how the editor shows it
//! (3.0.7, author: "gradient maps are not carried over at all … and fix the
//! rest too"):
//!
//! * the gradient map adjustment (`grdm`, binary) as an editor gradient map;
//! * layer effects (`lfx2` / `lmfx`, descriptors), baked into the layer's
//!   pixels: colour, gradient and pattern-free overlays, stroke, drop shadow,
//!   outer and inner glow, inner shadow. The editor has no layer styles, so a
//!   baked effect is the closest it can show;
//! * vector masks (`vmsk` / `vsms`) of shape layers, rasterised;
//! * Photoshop's simple adjustments applied to pixels, for adjustment layers
//!   clipped to a single layer.

use image::{Rgba, RgbaImage};
use mory_core::{JobContext, MoryResult};

use super::descriptor::{gradient_of, rgb, Descriptor, Value};
use super::grd::{ColorStop, Gradient, OpacityStop};
use super::invalid;

// ---- gradients ------------------------------------------------------------------

/// A gradient map adjustment layer (`grdm`): the gradient, and whether it is reversed.
pub(crate) fn gradient_map(data: &[u8]) -> MoryResult<(Gradient, bool)> {
    let mut r = Bytes(data, 0);
    let version = r.u16()?;
    let reversed = r.u8()? != 0;
    let _dithered = r.u8()?;
    // Version 3 (Photoshop 2020+) carries the interpolation method first:
    // `Gcls` classic, `Perc` perceptual, `Lnr ` linear, `Smoo` smooth.
    if version >= 3 {
        r.skip(4)?;
    }
    let name_len = r.u32()? as usize;
    r.skip(name_len.checked_mul(2).ok_or_else(|| invalid("bad gradient map name"))?)?;
    let colors = r.u16()?;
    let mut color_stops = Vec::new();
    for _ in 0..colors {
        let location = f64::from(r.u32()?) / 4096.0;
        let midpoint = f64::from(r.u32()?) / 100.0;
        let mode = r.u16()?;
        let c = [r.u16()?, r.u16()?, r.u16()?, r.u16()?];
        r.u16()?;
        let color = match mode {
            // Greyscale stores 0..10000.
            8 => {
                let v = (f64::from(c[0]) / 10000.0 * 255.0).round().clamp(0.0, 255.0) as u8;
                [v, v, v]
            }
            _ => [c[0], c[1], c[2]].map(|v| (u32::from(v) * 255 / 65535) as u8),
        };
        color_stops.push(ColorStop {
            position: location.clamp(0.0, 1.0),
            color,
            midpoint: midpoint.clamp(0.0, 1.0),
        });
    }
    let alphas = r.u16()?;
    let mut opacity_stops = Vec::new();
    for _ in 0..alphas {
        let location = f64::from(r.u32()?) / 4096.0;
        let midpoint = f64::from(r.u32()?) / 100.0;
        let opacity = f64::from(r.u16()?) / 255.0;
        opacity_stops.push(OpacityStop {
            position: location.clamp(0.0, 1.0),
            alpha: opacity.clamp(0.0, 1.0),
            midpoint: midpoint.clamp(0.0, 1.0),
        });
    }
    if color_stops.is_empty() {
        return Err(invalid("gradient map without colour stops"));
    }
    Ok((
        Gradient {
            color_stops: super::descriptor::dedup(color_stops, |s| s.position),
            opacity_stops: super::descriptor::dedup(opacity_stops, |s| s.position),
        },
        reversed,
    ))
}

/// The `grdm` block for a gradient, as Photoshop writes it.
pub(crate) fn gradient_map_block(g: &Gradient, reversed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&[u8::from(reversed), 0]);
    let name: Vec<u16> = "Custom".encode_utf16().collect();
    out.extend_from_slice(&(name.len() as u32 + 1).to_be_bytes());
    for u in name {
        out.extend_from_slice(&u.to_be_bytes());
    }
    out.extend_from_slice(&[0, 0]);
    let mut colors = g.color_stops.clone();
    colors.sort_by(|a, b| a.position.total_cmp(&b.position));
    out.extend_from_slice(&(colors.len() as u16).to_be_bytes());
    for s in &colors {
        out.extend_from_slice(&((s.position.clamp(0.0, 1.0) * 4096.0).round() as u32).to_be_bytes());
        out.extend_from_slice(&((s.midpoint.clamp(0.0, 1.0) * 100.0).round() as u32).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        for c in s.color {
            out.extend_from_slice(&(u16::from(c) * 257).to_be_bytes());
        }
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    let mut alphas = g.opacity_stops.clone();
    if alphas.is_empty() {
        alphas = vec![
            OpacityStop { position: 0.0, alpha: 1.0, midpoint: 0.5 },
            OpacityStop { position: 1.0, alpha: 1.0, midpoint: 0.5 },
        ];
    }
    alphas.sort_by(|a, b| a.position.total_cmp(&b.position));
    out.extend_from_slice(&(alphas.len() as u16).to_be_bytes());
    for s in &alphas {
        out.extend_from_slice(&((s.position.clamp(0.0, 1.0) * 4096.0).round() as u32).to_be_bytes());
        out.extend_from_slice(&((s.midpoint.clamp(0.0, 1.0) * 100.0).round() as u32).to_be_bytes());
        out.extend_from_slice(&((s.alpha.clamp(0.0, 1.0) * 255.0).round() as u16).to_be_bytes());
    }
    // Expansion: interpolation 4096 (smooth), mode 32, random seed, no
    // transparency shown, no vector colour, roughness, RGB, min/max colours.
    out.extend_from_slice(&2u16.to_be_bytes());
    out.extend_from_slice(&4096u16.to_be_bytes());
    out.extend_from_slice(&32u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&2048u32.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&[0xff; 8]);
    out.extend_from_slice(&[0, 0]);
    out
}

struct Bytes<'a>(&'a [u8], usize);

impl Bytes<'_> {
    fn take(&mut self, n: usize) -> MoryResult<&[u8]> {
        let end = self
            .1
            .checked_add(n)
            .filter(|&e| e <= self.0.len())
            .ok_or_else(|| invalid("truncated PSD block"))?;
        let s = &self.0[self.1..end];
        self.1 = end;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> MoryResult<()> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> MoryResult<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> MoryResult<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().expect("2")))
    }
    fn u32(&mut self) -> MoryResult<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().expect("4")))
    }
    fn i32(&mut self) -> MoryResult<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().expect("4")))
    }
}

/// The gradient's colour (0..1) and alpha at `t`, as `gradient.ts` mixes them.
pub(crate) struct Lut(Vec<[f32; 4]>);

impl Lut {
    pub fn new(g: &Gradient) -> Lut {
        fn bias(t: f64, m: f64) -> f64 {
            let m = m.clamp(0.0001, 0.9999);
            if (m - 0.5).abs() < 1e-9 {
                t
            } else {
                t.clamp(0.0, 1.0).powf(0.5f64.ln() / m.ln())
            }
        }
        fn sorted<T: Copy>(v: &[T], pos: impl Fn(&T) -> f64) -> Vec<T> {
            let mut o = v.to_vec();
            o.sort_by(|a, b| pos(a).total_cmp(&pos(b)));
            o
        }
        let colors = sorted(&g.color_stops, |s| s.position);
        let alphas = sorted(&g.opacity_stops, |s| s.position);
        let color_at = |t: f64| -> [f64; 3] {
            let Some(first) = colors.first() else { return [0.0; 3] };
            if t <= first.position {
                return first.color.map(f64::from);
            }
            for w in colors.windows(2) {
                let (a, b) = (w[0], w[1]);
                if t <= b.position {
                    let u = bias(
                        if b.position <= a.position {
                            1.0
                        } else {
                            (t - a.position) / (b.position - a.position)
                        },
                        a.midpoint,
                    );
                    return std::array::from_fn(|i| {
                        f64::from(a.color[i]) + (f64::from(b.color[i]) - f64::from(a.color[i])) * u
                    });
                }
            }
            colors.last().expect("stops").color.map(f64::from)
        };
        let alpha_at = |t: f64| -> f64 {
            let Some(first) = alphas.first() else { return 1.0 };
            if t <= first.position {
                return first.alpha;
            }
            for w in alphas.windows(2) {
                let (a, b) = (w[0], w[1]);
                if t <= b.position {
                    let u = bias(
                        if b.position <= a.position {
                            1.0
                        } else {
                            (t - a.position) / (b.position - a.position)
                        },
                        a.midpoint,
                    );
                    return a.alpha + (b.alpha - a.alpha) * u;
                }
            }
            alphas.last().expect("stops").alpha
        };
        Lut((0..1024)
            .map(|i| {
                let t = f64::from(i) / 1023.0;
                let c = color_at(t);
                [
                    (c[0] / 255.0) as f32,
                    (c[1] / 255.0) as f32,
                    (c[2] / 255.0) as f32,
                    alpha_at(t).clamp(0.0, 1.0) as f32,
                ]
            })
            .collect())
    }

    pub fn at(&self, t: f32) -> [f32; 4] {
        self.0[(t.clamp(0.0, 1.0) * 1023.0).round() as usize]
    }
}

/// Gradient geometry as the editor draws it (`renderGradientPixels`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Style {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

impl Style {
    pub fn from_ps(e: Option<&str>) -> Style {
        match e {
            Some("Rdl ") => Style::Radial,
            Some("Angl") => Style::Angle,
            Some("Rflc") => Style::Reflected,
            Some("Dmnd") => Style::Diamond,
            _ => Style::Linear,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Style::Linear => "linear",
            Style::Radial => "radial",
            Style::Angle => "angle",
            Style::Reflected => "reflected",
            Style::Diamond => "diamond",
        }
    }
}

/// `t` (0..1) at a pixel of a box `w` x `h` whose centre is `(cx, cy)`.
/// `angle` in the editor's sense (Photoshop's negated: y points down).
#[allow(clippy::too_many_arguments)]
fn gradient_t(style: Style, angle: f32, scale: f32, reverse: bool, w: f32, h: f32, dx: f32, dy: f32) -> f32 {
    let rad = angle.to_radians();
    let (cos, sin) = (rad.cos(), rad.sin());
    let factor = scale.clamp(10.0, 1000.0) / 100.0;
    let extent = ((cos.abs() * (w - 1.0) + sin.abs() * (h - 1.0)) * factor).max(1.0);
    let radius = (((w - 1.0) / 2.0).hypot((h - 1.0) / 2.0) * factor).max(1.0);
    let diamond = ((cos.abs() + sin.abs()) * ((w - 1.0) / 2.0 + (h - 1.0) / 2.0) * factor).max(1.0);
    let projection = dx * cos + dy * sin;
    let t = match style {
        Style::Linear => 0.5 + projection / extent,
        Style::Radial => dx.hypot(dy) / radius,
        Style::Reflected => projection.abs() * 2.0 / extent,
        Style::Diamond => (projection.abs() + (-dx * sin + dy * cos).abs()) / diamond,
        Style::Angle => ((dy.atan2(dx) - rad) / std::f32::consts::TAU).rem_euclid(1.0),
    };
    let t = t.clamp(0.0, 1.0);
    if reverse {
        1.0 - t
    } else {
        t
    }
}

/// A gradient over the whole document. `angle` in the editor's sense,
/// `center` in document pixels.
pub(crate) fn render_gradient_at(
    g: &Gradient,
    style: Style,
    angle: f32,
    scale: f32,
    reverse: bool,
    doc: (u32, u32),
    center: (f32, f32),
) -> RgbaImage {
    let lut = Lut::new(g);
    let (w, h) = (doc.0 as f32, doc.1 as f32);
    RgbaImage::from_fn(doc.0, doc.1, |x, y| {
        let c =
            lut.at(gradient_t(style, angle, scale, reverse, w, h, x as f32 - center.0, y as f32 - center.1));
        Rgba(c.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
    })
}

/// Photoshop's gradient fill: `offset` in percent of the document from its centre.
pub(crate) fn render_gradient(
    g: &Gradient,
    style: Style,
    angle: f32,
    scale: f32,
    reverse: bool,
    doc: (u32, u32),
    offset: (f32, f32),
) -> RgbaImage {
    let center = (
        (doc.0 as f32 - 1.0) / 2.0 + offset.0 / 100.0 * doc.0 as f32,
        (doc.1 as f32 - 1.0) / 2.0 + offset.1 / 100.0 * doc.1 as f32,
    );
    render_gradient_at(g, style, angle, scale, reverse, doc, center)
}

// ---- blend modes ------------------------------------------------------------------

/// Photoshop's `BlnM` enum names, as the editor names them.
pub(crate) fn blend_of(e: Option<&str>) -> &'static str {
    match e.unwrap_or("Nrml") {
        "Dslv" => "dissolve",
        "Mltp" => "multiply",
        "Scrn" => "screen",
        "Ovrl" => "overlay",
        "Drkn" => "darken",
        "Lghn" => "lighten",
        "CDdg" => "color-dodge",
        "CBrn" => "color-burn",
        "HrdL" => "hard-light",
        "SftL" => "soft-light",
        "Dfrn" => "difference",
        "Xclu" => "exclusion",
        "H   " => "hue",
        "Strt" => "saturation",
        "Clr " => "color",
        "Lmns" => "luminosity",
        "linearBurn" => "linear-burn",
        "linearDodge" => "linear-dodge",
        "vividLight" => "vivid-light",
        "linearLight" => "linear-light",
        "pinLight" => "pin-light",
        "hardMix" => "hard-mix",
        "darkerColor" => "darker-color",
        "lighterColor" => "lighter-color",
        "blendSubtraction" => "subtract",
        "blendDivide" => "divide",
        _ => "normal",
    }
}

/// Puts `src` (straight colour, alpha `a`) over `dst` with a blend mode.
fn over(dst: &mut [f32; 4], src: [f32; 3], a: f32, mode: &str) {
    if a <= 0.0 {
        return;
    }
    let ba = dst[3];
    let back = [dst[0], dst[1], dst[2]];
    let mixed = super::psd::blend(back, src, mode);
    let alpha = a + ba * (1.0 - a);
    for c in 0..3 {
        dst[c] = (a * (1.0 - ba) * src[c] + a * ba * mixed[c] + (1.0 - a) * ba * back[c]) / alpha.max(1e-6);
    }
    dst[3] = alpha;
}

// ---- layer effects ----------------------------------------------------------------

/// What effects did to a layer, for the notes shown after opening.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Baked {
    pub applied: u32,
    /// Bevel, satin, pattern overlay and the like: left out.
    pub unsupported: u32,
}

/// One effect read from the descriptor.
struct Fx<'a> {
    kind: &'a str,
    d: &'a Descriptor,
}

fn enabled(d: &Descriptor) -> bool {
    d.flag("enab").unwrap_or(true)
}

/// Every enabled effect of an `lfx2` / `lmfx` descriptor, Photoshop's keys.
fn effects_of(root: &Descriptor) -> Vec<Fx<'_>> {
    if root.flag("masterFXSwitch") == Some(false) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (key, value) in &root.items {
        let kind = match key.as_str() {
            "dropShadowMulti" => "DrSh",
            "innerShadowMulti" => "IrSh",
            "solidFillMulti" => "SoFi",
            "gradientFillMulti" => "GrFl",
            "frameFXMulti" => "FrFX",
            other => other,
        };
        match value {
            Value::Descriptor(d) if enabled(d) => out.push(Fx { kind, d }),
            Value::List(items) => {
                for item in items {
                    if let Value::Descriptor(d) = item {
                        if enabled(d) {
                            out.push(Fx { kind, d });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn opacity(d: &Descriptor) -> f32 {
    (d.number("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32
}

fn color(d: &Descriptor) -> [f32; 3] {
    d.object("Clr ").and_then(rgb).unwrap_or([0, 0, 0]).map(|v| f32::from(v) / 255.0)
}

fn px(d: &Descriptor, key: &str, scale: f32) -> f32 {
    (d.number(key).unwrap_or(0.0) as f32 * scale).max(0.0)
}

/// Exact Euclidean distance to the nearest `inside` pixel (Felzenszwalb).
fn distance(inside: &[bool], w: usize, h: usize) -> Vec<f32> {
    const INF: f32 = 1e20;
    fn pass(f: &[f32], out: &mut [f32], v: &mut [usize], z: &mut [f32]) {
        let n = f.len();
        let mut k = 0;
        v[0] = 0;
        z[0] = -INF;
        z[1] = INF;
        for q in 1..n {
            let mut s;
            loop {
                let p = v[k];
                s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * (q as f32 - p as f32));
                if s <= z[k] && k > 0 {
                    k -= 1;
                } else {
                    break;
                }
            }
            if s <= z[k] {
                // k == 0 and the new parabola is lower everywhere.
                v[0] = q;
                z[0] = -INF;
                z[1] = INF;
                continue;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = INF;
        }
        k = 0;
        for (q, o) in out.iter_mut().enumerate() {
            while z[k + 1] < q as f32 {
                k += 1;
            }
            let p = v[k];
            let d = q as f32 - p as f32;
            *o = d * d + f[p];
        }
    }
    let mut grid: Vec<f32> = inside.iter().map(|&i| if i { 0.0 } else { INF }).collect();
    let n = w.max(h);
    let (mut f, mut o, mut v, mut z) = (vec![0.0; n], vec![0.0; n], vec![0usize; n], vec![0.0; n + 1]);
    for x in 0..w {
        for y in 0..h {
            f[y] = grid[y * w + x];
        }
        pass(&f[..h], &mut o[..h], &mut v, &mut z);
        for y in 0..h {
            grid[y * w + x] = o[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&grid[y * w..(y + 1) * w]);
        pass(&f[..w], &mut o[..w], &mut v, &mut z);
        grid[y * w..(y + 1) * w].copy_from_slice(&o[..w]);
    }
    grid.iter().map(|d| d.sqrt()).collect()
}

/// Three box blurs: close to a Gaussian of about `radius`.
fn blur(src: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let r = (radius / 3.0).round() as usize;
    if r == 0 {
        return src.to_vec();
    }
    let mut a = src.to_vec();
    let mut b = vec![0.0; a.len()];
    let line = |from: &[f32], to: &mut [f32], len: usize, stride: usize, start: usize| {
        let norm = 1.0 / (2 * r + 1) as f32;
        let at = |i: isize| -> f32 {
            if i < 0 || i >= len as isize {
                0.0
            } else {
                from[start + i as usize * stride]
            }
        };
        let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for i in 0..len {
            to[start + i * stride] = sum * norm;
            sum += at(i as isize + r as isize + 1) - at(i as isize - r as isize);
        }
    };
    for _ in 0..3 {
        for y in 0..h {
            line(&a, &mut b, w, 1, y * w);
        }
        for x in 0..w {
            line(&b, &mut a, h, w, x);
        }
    }
    a
}

/// Shadows and glows: the shape grown by `spread`% of `size`, softened by the rest.
fn soft(alpha: &[f32], w: usize, h: usize, size: f32, spread: f32) -> Vec<f32> {
    let grow = size * spread;
    let base: Vec<f32> = if grow >= 0.5 {
        let inside: Vec<bool> = alpha.iter().map(|&a| a >= 0.5).collect();
        let d = distance(&inside, w, h);
        d.iter().zip(alpha).map(|(&d, &a)| a.max((grow + 0.5 - d).clamp(0.0, 1.0))).collect()
    } else {
        alpha.to_vec()
    };
    blur(&base, w, h, size * (1.0 - spread))
}

fn shifted(src: &[f32], w: usize, h: usize, dx: i32, dy: i32, outside: f32) -> Vec<f32> {
    let mut out = vec![outside; src.len()];
    for y in 0..h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        for x in 0..w as i32 {
            let sx = x - dx;
            if sx >= 0 && sx < w as i32 {
                out[(y as usize) * w + x as usize] = src[sy as usize * w + sx as usize];
            }
        }
    }
    out
}

/// Bakes the effects of `root` into a layer at `(x, y)`. `doc` is the
/// document size, `global_angle` Photoshop's global light (degrees),
/// `fill` the layer's fill opacity (0..1). Returns the new pixels and their
/// place; effects reach outside the old rectangle, so it grows.
pub(crate) fn bake(
    image: &RgbaImage,
    at: (i32, i32),
    root: &Descriptor,
    doc: (u32, u32),
    global_angle: f32,
    fill: f32,
    ctx: &JobContext,
) -> MoryResult<(RgbaImage, (i32, i32), Baked)> {
    let mut baked = Baked::default();
    let scale = (root.number("Scl ").unwrap_or(100.0) / 100.0) as f32;
    let effects = effects_of(root);
    let mut margin = 0.0f32;
    for fx in &effects {
        match fx.kind {
            "DrSh" | "OrGl" => {
                margin = margin.max(px(fx.d, "Dstn", scale) + px(fx.d, "blur", scale) * 1.2 + 2.0)
            }
            "FrFX" => margin = margin.max(px(fx.d, "Sz  ", scale) + 2.0),
            _ => {}
        }
    }
    // Never more than the document around the layer: what is outside is never seen.
    let m = margin.ceil().min(doc.0.max(doc.1) as f32) as i32;
    let (w, h) = ((image.width() as i32 + 2 * m) as usize, (image.height() as i32 + 2 * m) as usize);
    if (w as u64) * (h as u64) > super::MAX_PIXELS {
        return Err(invalid("layer effects reach too far"));
    }
    let origin = (at.0 - m, at.1 - m);
    // Straight colour and alpha of the content, on the grown canvas.
    let mut alpha = vec![0.0f32; w * h];
    let mut content = vec![[0.0f32; 4]; w * h];
    for (x, y, p) in image.enumerate_pixels() {
        let i = (y as usize + m as usize) * w + x as usize + m as usize;
        alpha[i] = f32::from(p[3]) / 255.0;
        content[i] = [f32::from(p[0]) / 255.0, f32::from(p[1]) / 255.0, f32::from(p[2]) / 255.0, alpha[i]];
    }
    // Interior effects work on the shape at full strength; fill opacity fades only the content.
    let mut inner: Vec<[f32; 4]> = content.iter().map(|c| [c[0], c[1], c[2], c[3] * fill]).collect();
    let (lw, lh) = (image.width() as f32, image.height() as f32);
    let order = ["GrFl", "SoFi", "IrGl", "IrSh"];
    for kind in order {
        for fx in effects.iter().filter(|f| f.kind == kind) {
            ctx.check()?;
            let d = fx.d;
            let mode = blend_of(d.enumerated("Md  "));
            let o = opacity(d);
            match kind {
                "SoFi" => {
                    let c = color(d);
                    for (p, &a) in inner.iter_mut().zip(&alpha) {
                        over(p, c, a * o, mode);
                    }
                }
                "GrFl" => {
                    let Some(g) = d.object("Grad").and_then(gradient_of) else {
                        baked.unsupported += 1;
                        continue;
                    };
                    let lut = Lut::new(&g.gradient);
                    let style = Style::from_ps(d.enumerated("Type"));
                    let angle = -(d.number("Angl").unwrap_or(90.0) as f32);
                    let gscale = d.number("Scl ").unwrap_or(100.0) as f32;
                    let reverse = d.flag("Rvrs").unwrap_or(false);
                    // Aligned with the layer: the gradient spans the layer's box; else the document.
                    let (bw, bh, bx, by) = if d.flag("Algn").unwrap_or(true) {
                        (lw, lh, m as f32, m as f32)
                    } else {
                        (doc.0 as f32, doc.1 as f32, -origin.0 as f32, -origin.1 as f32)
                    };
                    let off = d.object("Ofst");
                    let ox = off.and_then(|o| o.number("Hrzn")).unwrap_or(0.0) as f32 / 100.0 * bw;
                    let oy = off.and_then(|o| o.number("Vrtc")).unwrap_or(0.0) as f32 / 100.0 * bh;
                    let (cx, cy) = (bx + (bw - 1.0) / 2.0 + ox, by + (bh - 1.0) / 2.0 + oy);
                    for y in 0..h {
                        for x in 0..w {
                            let i = y * w + x;
                            if alpha[i] <= 0.0 {
                                continue;
                            }
                            let t = gradient_t(
                                style,
                                angle,
                                gscale,
                                reverse,
                                bw,
                                bh,
                                x as f32 - cx,
                                y as f32 - cy,
                            );
                            let c = lut.at(t);
                            over(&mut inner[i], [c[0], c[1], c[2]], alpha[i] * o * c[3], mode);
                        }
                    }
                }
                "IrSh" | "IrGl" => {
                    let size = px(d, "blur", scale);
                    let choke = (d.number("Ckmt").unwrap_or(0.0) / 100.0) as f32;
                    let outside: Vec<f32> = alpha.iter().map(|a| 1.0 - a).collect();
                    let amount = if kind == "IrSh" {
                        let (dx, dy) = offset(d, scale, global_angle);
                        soft(&shifted(&outside, w, h, dx, dy, 1.0), w, h, size, choke)
                    } else {
                        let edge = soft(&outside, w, h, size, choke);
                        if d.enumerated("glwS") == Some("SrcC") {
                            edge.iter().map(|v| 1.0 - v).collect()
                        } else {
                            edge
                        }
                    };
                    let c = color(d);
                    for i in 0..w * h {
                        over(&mut inner[i], c, (amount[i] * alpha[i] * o).clamp(0.0, 1.0), mode);
                    }
                }
                _ => {}
            }
            baked.applied += 1;
        }
    }
    // The interior is clipped to the shape: what the effects added keeps the content's alpha.
    for (p, &a) in inner.iter_mut().zip(&alpha) {
        p[3] = p[3].min(a);
    }
    // Outer effects go under the layer, the stroke over it.
    let mut out = vec![[0.0f32; 4]; w * h];
    for kind in ["DrSh", "OrGl"] {
        for fx in effects.iter().filter(|f| f.kind == kind) {
            ctx.check()?;
            let d = fx.d;
            let size = px(d, "blur", scale);
            let spread = (d.number("Ckmt").unwrap_or(0.0) / 100.0) as f32;
            let mut shade = soft(&alpha, w, h, size, spread);
            if kind == "DrSh" {
                let (dx, dy) = offset(d, scale, global_angle);
                shade = shifted(&shade, w, h, dx, dy, 0.0);
            }
            let (c, o) = (color(d), opacity(d));
            // Baked under the content with their own blend mode against nothing:
            // the editor cannot blend a layer's parts with what lies below it.
            for (p, s) in out.iter_mut().zip(&shade) {
                over(p, c, s * o, "normal");
            }
            baked.applied += 1;
        }
    }
    for (p, s) in out.iter_mut().zip(&inner) {
        over(p, [s[0], s[1], s[2]], s[3], "normal");
    }
    for fx in effects.iter().filter(|f| f.kind == "FrFX") {
        ctx.check()?;
        let d = fx.d;
        let size = px(d, "Sz  ", scale);
        let inside: Vec<bool> = alpha.iter().map(|&a| a >= 0.5).collect();
        let outside: Vec<bool> = inside.iter().map(|i| !i).collect();
        let d_out = distance(&inside, w, h);
        let d_in = distance(&outside, w, h);
        let c = match d.enumerated("PntT") {
            Some("GrFl") => d
                .object("Grad")
                .and_then(gradient_of)
                .and_then(|g| g.gradient.color_stops.first().map(|s| s.color.map(|v| f32::from(v) / 255.0)))
                .unwrap_or([0.0; 3]),
            _ => color(d),
        };
        let (o, mode) = (opacity(d), blend_of(d.enumerated("Md  ")));
        for i in 0..w * h {
            let a = alpha[i];
            let s = match d.enumerated("Styl") {
                // Distances run between pixel centres; the shape's edge lies half a pixel out.
                Some("InsF") => (size + 1.0 - d_in[i]).clamp(0.0, 1.0) * a,
                Some("CtrF") => {
                    let half = size / 2.0;
                    if a >= 0.5 {
                        (half + 1.0 - d_in[i]).clamp(0.0, 1.0)
                    } else {
                        (half + 1.0 - d_out[i]).clamp(0.0, 1.0)
                    }
                }
                _ => (size + 1.0 - d_out[i]).clamp(0.0, 1.0) * (1.0 - a),
            };
            over(&mut out[i], c, s * o, mode);
        }
        baked.applied += 1;
    }
    baked.unsupported += effects
        .iter()
        .filter(|f| matches!(f.kind, "ebbl" | "ChFX" | "patternFill" | "BvlE" | "Satin"))
        .count() as u32;
    let mut result = RgbaImage::new(w as u32, h as u32);
    for (p, c) in result.pixels_mut().zip(&out) {
        *p = Rgba([
            (c[0] * 255.0).round().clamp(0.0, 255.0) as u8,
            (c[1] * 255.0).round().clamp(0.0, 255.0) as u8,
            (c[2] * 255.0).round().clamp(0.0, 255.0) as u8,
            (c[3] * 255.0).round().clamp(0.0, 255.0) as u8,
        ]);
    }
    Ok((result, origin, baked))
}

/// One effect as a layer of its own, beside the layer it belongs to.
pub(crate) struct Part {
    pub name: &'static str,
    pub blend: &'static str,
    pub opacity: f32,
    pub image: RgbaImage,
    pub at: (i32, i32),
}

/// Whether the effects have to stay apart from the layer to look right: the
/// layer blends in a mode, or an effect has a mode of its own. Baked into a
/// layer in Soft light, a Screen glow would turn Soft light too (3.0.8,
/// author: "ours is paler than Photoshop's").
pub(crate) fn needs_parts(root: &Descriptor, layer_blend: &str) -> bool {
    let effects = effects_of(root);
    !effects.is_empty()
        && (layer_blend != "normal" || effects.iter().any(|f| blend_of(f.d.enumerated("Md  ")) != "normal"))
}

fn label(kind: &str) -> &'static str {
    match kind {
        "DrSh" => "Drop Shadow",
        "OrGl" => "Outer Glow",
        "IrGl" => "Inner Glow",
        "IrSh" => "Inner Shadow",
        "SoFi" => "Color Overlay",
        "GrFl" => "Gradient Overlay",
        _ => "Stroke",
    }
}

/// The layer's effects as separate layers, each with its own blend mode and
/// opacity: those that go under the layer (shadow, outer glow) and those over
/// it (overlays, inner glow and shadow, stroke), bottom first.
pub(crate) fn parts(
    image: &RgbaImage,
    at: (i32, i32),
    root: &Descriptor,
    doc: (u32, u32),
    global_angle: f32,
    ctx: &JobContext,
) -> MoryResult<(Vec<Part>, Vec<Part>, Baked)> {
    let mut baked = Baked::default();
    let scale = (root.number("Scl ").unwrap_or(100.0) / 100.0) as f32;
    let effects = effects_of(root);
    let mut margin = 0.0f32;
    for fx in &effects {
        match fx.kind {
            "DrSh" | "OrGl" => {
                margin = margin.max(px(fx.d, "Dstn", scale) + px(fx.d, "blur", scale) * 1.2 + 2.0)
            }
            "FrFX" => margin = margin.max(px(fx.d, "Sz  ", scale) + 2.0),
            _ => {}
        }
    }
    let m = margin.ceil().min(doc.0.max(doc.1) as f32) as i32;
    let (w, h) = ((image.width() as i32 + 2 * m) as usize, (image.height() as i32 + 2 * m) as usize);
    if (w as u64) * (h as u64) > super::MAX_PIXELS {
        return Err(invalid("layer effects reach too far"));
    }
    let origin = (at.0 - m, at.1 - m);
    let mut alpha = vec![0.0f32; w * h];
    for (x, y, p) in image.enumerate_pixels() {
        alpha[(y as usize + m as usize) * w + x as usize + m as usize] = f32::from(p[3]) / 255.0;
    }
    let (lw, lh) = (image.width() as f32, image.height() as f32);
    // A part: straight colour per pixel and its alpha, cropped to what it covers.
    let part = |kind: &str, d: &Descriptor, pixel: &dyn Fn(usize) -> ([f32; 3], f32)| -> Option<Part> {
        let mut out = RgbaImage::new(w as u32, h as u32);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for (i, p) in out.pixels_mut().enumerate() {
            let (c, a) = pixel(i);
            if a <= 0.002 {
                continue;
            }
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            *p = Rgba([
                (c[0] * 255.0).round().clamp(0.0, 255.0) as u8,
                (c[1] * 255.0).round().clamp(0.0, 255.0) as u8,
                (c[2] * 255.0).round().clamp(0.0, 255.0) as u8,
                (a * 255.0).round().clamp(0.0, 255.0) as u8,
            ]);
        }
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let image = image::imageops::crop_imm(&out, x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32)
            .to_image();
        Some(Part {
            name: label(kind),
            blend: blend_of(d.enumerated("Md  ")),
            opacity: opacity(d),
            image,
            at: (origin.0 + x0 as i32, origin.1 + y0 as i32),
        })
    };
    let (mut below, mut above) = (Vec::new(), Vec::new());
    for kind in ["DrSh", "OrGl"] {
        for fx in effects.iter().filter(|f| f.kind == kind) {
            ctx.check()?;
            let d = fx.d;
            let size = px(d, "blur", scale);
            let spread = (d.number("Ckmt").unwrap_or(0.0) / 100.0) as f32;
            let mut shade = soft(&alpha, w, h, size, spread);
            if kind == "DrSh" {
                let (dx, dy) = offset(d, scale, global_angle);
                shade = shifted(&shade, w, h, dx, dy, 0.0);
            }
            // Outside the shape only, as Photoshop knocks the layer out of its own shadow.
            let c = color(d);
            if let Some(p) = part(kind, d, &|i| (c, shade[i] * (1.0 - alpha[i]))) {
                below.push(p);
            }
            baked.applied += 1;
        }
    }
    for kind in ["GrFl", "SoFi", "IrGl", "IrSh", "FrFX"] {
        for fx in effects.iter().filter(|f| f.kind == kind) {
            ctx.check()?;
            let d = fx.d;
            let made = match kind {
                "SoFi" => {
                    let c = color(d);
                    part(kind, d, &|i| (c, alpha[i]))
                }
                "GrFl" => {
                    let Some(g) = d.object("Grad").and_then(gradient_of) else {
                        baked.unsupported += 1;
                        continue;
                    };
                    let lut = Lut::new(&g.gradient);
                    let style = Style::from_ps(d.enumerated("Type"));
                    let angle = -(d.number("Angl").unwrap_or(90.0) as f32);
                    let gscale = d.number("Scl ").unwrap_or(100.0) as f32;
                    let reverse = d.flag("Rvrs").unwrap_or(false);
                    let (bw, bh, bx, by) = if d.flag("Algn").unwrap_or(true) {
                        (lw, lh, m as f32, m as f32)
                    } else {
                        (doc.0 as f32, doc.1 as f32, -origin.0 as f32, -origin.1 as f32)
                    };
                    let off = d.object("Ofst");
                    let ox = off.and_then(|o| o.number("Hrzn")).unwrap_or(0.0) as f32 / 100.0 * bw;
                    let oy = off.and_then(|o| o.number("Vrtc")).unwrap_or(0.0) as f32 / 100.0 * bh;
                    let (cx, cy) = (bx + (bw - 1.0) / 2.0 + ox, by + (bh - 1.0) / 2.0 + oy);
                    part(kind, d, &|i| {
                        if alpha[i] <= 0.0 {
                            return ([0.0; 3], 0.0);
                        }
                        let t = gradient_t(
                            style,
                            angle,
                            gscale,
                            reverse,
                            bw,
                            bh,
                            (i % w) as f32 - cx,
                            (i / w) as f32 - cy,
                        );
                        let c = lut.at(t);
                        ([c[0], c[1], c[2]], alpha[i] * c[3])
                    })
                }
                "IrSh" | "IrGl" => {
                    let size = px(d, "blur", scale);
                    let choke = (d.number("Ckmt").unwrap_or(0.0) / 100.0) as f32;
                    let outside: Vec<f32> = alpha.iter().map(|a| 1.0 - a).collect();
                    let amount = if kind == "IrSh" {
                        let (dx, dy) = offset(d, scale, global_angle);
                        soft(&shifted(&outside, w, h, dx, dy, 1.0), w, h, size, choke)
                    } else {
                        let edge = soft(&outside, w, h, size, choke);
                        if d.enumerated("glwS") == Some("SrcC") {
                            edge.iter().map(|v| 1.0 - v).collect()
                        } else {
                            edge
                        }
                    };
                    let c = color(d);
                    part(kind, d, &|i| (c, (amount[i] * alpha[i]).clamp(0.0, 1.0)))
                }
                _ => {
                    let size = px(d, "Sz  ", scale);
                    let inside: Vec<bool> = alpha.iter().map(|&a| a >= 0.5).collect();
                    let outside: Vec<bool> = inside.iter().map(|i| !i).collect();
                    let (d_out, d_in) = (distance(&inside, w, h), distance(&outside, w, h));
                    let c = match d.enumerated("PntT") {
                        Some("GrFl") => d
                            .object("Grad")
                            .and_then(gradient_of)
                            .and_then(|g| {
                                g.gradient.color_stops.first().map(|s| s.color.map(|v| f32::from(v) / 255.0))
                            })
                            .unwrap_or([0.0; 3]),
                        _ => color(d),
                    };
                    let style = d.enumerated("Styl").map(str::to_string);
                    part(kind, d, &|i| {
                        let a = alpha[i];
                        let s = match style.as_deref() {
                            Some("InsF") => (size + 1.0 - d_in[i]).clamp(0.0, 1.0) * a,
                            Some("CtrF") => {
                                if a >= 0.5 {
                                    (size / 2.0 + 1.0 - d_in[i]).clamp(0.0, 1.0)
                                } else {
                                    (size / 2.0 + 1.0 - d_out[i]).clamp(0.0, 1.0)
                                }
                            }
                            _ => (size + 1.0 - d_out[i]).clamp(0.0, 1.0) * (1.0 - a),
                        };
                        (c, s)
                    })
                }
            };
            if let Some(p) = made {
                above.push(p);
            }
            baked.applied += 1;
        }
    }
    baked.unsupported += effects
        .iter()
        .filter(|f| matches!(f.kind, "ebbl" | "ChFX" | "patternFill" | "BvlE" | "Satin"))
        .count() as u32;
    Ok((below, above, baked))
}

/// Where a shadow falls: away from the light, `Dstn` pixels.
fn offset(d: &Descriptor, scale: f32, global_angle: f32) -> (i32, i32) {
    let angle =
        if d.flag("uglg").unwrap_or(true) { global_angle } else { d.number("lagl").unwrap_or(120.0) as f32 };
    let dist = px(d, "Dstn", scale);
    let rad = angle.to_radians();
    ((-rad.cos() * dist).round() as i32, (rad.sin() * dist).round() as i32)
}

/// How many enabled effects a descriptor holds.
pub(crate) fn effect_count(root: &Descriptor) -> usize {
    effects_of(root).len()
}

// ---- vector masks ---------------------------------------------------------------

/// A vector mask (`vmsk` / `vsms`) as coverage 0..255 over the document;
/// None when it is turned off.
pub(crate) fn vector_mask(data: &[u8], doc: (u32, u32), ctx: &JobContext) -> MoryResult<Option<Vec<u8>>> {
    let mut r = Bytes(data, 0);
    let _version = r.u32()?;
    let flags = r.u32()?;
    if flags & 4 != 0 {
        return Ok(None);
    }
    let invert = flags & 1 != 0;
    let (dw, dh) = (doc.0 as f32, doc.1 as f32);
    let mut paths: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut knots: Vec<[(f32, f32); 3]> = Vec::new();
    let mut closed = true;
    let mut left = 0usize;
    let flush = |knots: &mut Vec<[(f32, f32); 3]>, closed: bool, paths: &mut Vec<Vec<(f32, f32)>>| {
        if knots.len() < 2 {
            knots.clear();
            return;
        }
        let mut poly = Vec::new();
        let n = knots.len();
        let segments = if closed { n } else { n - 1 };
        for k in 0..segments {
            let (a, b) = (knots[k], knots[(k + 1) % n]);
            let (p0, p1, p2, p3) = (a[1], a[2], b[0], b[1]);
            for s in 0..16 {
                let t = s as f32 / 16.0;
                let u = 1.0 - t;
                poly.push((
                    u * u * u * p0.0 + 3.0 * u * u * t * p1.0 + 3.0 * u * t * t * p2.0 + t * t * t * p3.0,
                    u * u * u * p0.1 + 3.0 * u * u * t * p1.1 + 3.0 * u * t * t * p2.1 + t * t * t * p3.1,
                ));
            }
        }
        paths.push(poly);
        knots.clear();
    };
    while r.0.len() - r.1 >= 26 {
        let rec = r.take(26)?;
        let mut b = Bytes(rec, 0);
        let selector = b.u16()?;
        match selector {
            0 | 3 => {
                flush(&mut knots, closed, &mut paths);
                left = usize::from(b.u16()?);
                closed = selector == 0;
            }
            1 | 2 | 4 | 5 if left > 0 => {
                let mut pts = [(0.0, 0.0); 3];
                for p in &mut pts {
                    let y = b.i32()? as f32 / 16_777_216.0 * dh;
                    let x = b.i32()? as f32 / 16_777_216.0 * dw;
                    *p = (x, y);
                }
                knots.push(pts);
                left -= 1;
            }
            _ => {}
        }
    }
    flush(&mut knots, closed, &mut paths);
    // Even-odd fill, 4 x 4 samples a pixel.
    let (w, h) = (doc.0 as usize, doc.1 as usize);
    let mut cover = vec![0u16; w * h];
    let mut xs = Vec::new();
    for sy in 0..h * 4 {
        if sy % 64 == 0 {
            ctx.check()?;
        }
        let y = (sy as f32 + 0.5) / 4.0;
        xs.clear();
        for poly in &paths {
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if (a.1 <= y) != (b.1 <= y) {
                    xs.push(a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0));
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.as_chunks::<2>().0 {
            let from = ((pair[0] * 4.0 - 0.5).ceil().max(0.0)) as usize;
            let to = ((pair[1] * 4.0 - 0.5).floor().min((w * 4) as f32 - 1.0)) as isize;
            for sx in from as isize..=to {
                cover[(sy / 4) * w + sx as usize / 4] += 1;
            }
        }
    }
    Ok(Some(
        cover
            .into_iter()
            .map(|c| {
                let v = (u32::from(c.min(16)) * 255 / 16) as u8;
                if invert {
                    255 - v
                } else {
                    v
                }
            })
            .collect(),
    ))
}

// ---- adjustments on pixels -----------------------------------------------------------

/// Photoshop's simple adjustments the editor has as filters, applied straight
/// to pixels (an adjustment clipped to one layer changes only that layer).
pub(crate) fn adjust_pixels(
    image: &mut RgbaImage,
    at: (i32, i32),
    kind: &Adjustment,
    mask: Option<&dyn Fn(i64, i64) -> f32>,
    amount: f32,
) {
    let lut = match kind {
        Adjustment::GradientMap(g, reverse) => Some((Lut::new(g), *reverse)),
        _ => None,
    };
    for (x, y, p) in image.enumerate_pixels_mut() {
        if p[3] == 0 {
            continue;
        }
        let k =
            amount * mask.map_or(1.0, |m| m(i64::from(at.0) + i64::from(x), i64::from(at.1) + i64::from(y)));
        if k <= 0.0 {
            continue;
        }
        let c = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
        let n = match kind {
            Adjustment::Invert => c.map(|v| 1.0 - v),
            Adjustment::Posterize(levels) => {
                let l = f32::from((*levels).max(2)) - 1.0;
                c.map(|v| (v * l).round() / l)
            }
            Adjustment::Threshold(level) => {
                let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                [if luma * 255.0 >= f32::from(*level) { 1.0 } else { 0.0 }; 3]
            }
            Adjustment::GradientMap(..) => {
                let (lut, reverse) = lut.as_ref().expect("lut");
                let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                let g = lut.at(if *reverse { 1.0 - luma } else { luma });
                // The map's own transparency lets the colour under it through.
                std::array::from_fn(|i| c[i] + (g[i] - c[i]) * g[3])
            }
        };
        for i in 0..3 {
            p[i] = ((c[i] + (n[i] - c[i]) * k) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Adjustments the importer can bake into pixels when they are clipped to a layer.
#[derive(Debug, Clone)]
pub(crate) enum Adjustment {
    Invert,
    Posterize(u16),
    Threshold(u16),
    GradientMap(Gradient, bool),
}

#[cfg(test)]
mod tests {
    use super::*;
    use mory_core::CancelToken;

    fn ctx() -> JobContext {
        JobContext::new(CancelToken::new(), |_| {})
    }

    #[test]
    fn gradient_map_block_round_trips() {
        let g = Gradient {
            color_stops: vec![
                ColorStop { position: 0.0, color: [0, 20, 0], midpoint: 0.5 },
                ColorStop { position: 1.0, color: [120, 255, 90], midpoint: 0.5 },
            ],
            opacity_stops: vec![
                OpacityStop { position: 0.0, alpha: 1.0, midpoint: 0.5 },
                OpacityStop { position: 1.0, alpha: 1.0, midpoint: 0.5 },
            ],
        };
        let (back, reversed) = gradient_map(&gradient_map_block(&g, true)).unwrap();
        assert!(reversed);
        assert_eq!(
            back.color_stops.iter().map(|s| s.color).collect::<Vec<_>>(),
            vec![[0, 20, 0], [120, 255, 90]]
        );
        assert_eq!(back.opacity_stops.len(), 2);
    }

    #[test]
    fn distance_is_euclidean() {
        let (w, h) = (7, 5);
        let mut inside = vec![false; w * h];
        inside[2 * w + 3] = true;
        let d = distance(&inside, w, h);
        assert_eq!(d[2 * w + 3], 0.0);
        assert!((d[2 * w + 6] - 3.0).abs() < 1e-4);
        assert!((d[w * 4 + 5] - 8f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn vector_rectangle_covers_its_area() {
        // One closed subpath of four corner knots: (0.25, 0.25) .. (0.75, 0.75) of a 8 x 8 document.
        let mut data = vec![0, 0, 0, 3, 0, 0, 0, 0];
        let mut rec = |sel: u16, body: &[i32]| {
            let mut r = sel.to_be_bytes().to_vec();
            for v in body {
                r.extend_from_slice(&v.to_be_bytes());
            }
            r.resize(26, 0);
            data.extend(r);
        };
        let q = 1 << 22; // 0.25 in 8.24
        rec(6, &[]);
        rec(0, &[4 << 16]);
        for (y, x) in [(q, q), (q, 3 * q), (3 * q, 3 * q), (3 * q, q)] {
            rec(1, &[y, x, y, x, y, x]);
        }
        let m = vector_mask(&data, (8, 8), &ctx()).unwrap().unwrap();
        assert_eq!(m[3 * 8 + 3], 255);
        assert_eq!(m[0], 0);
        assert_eq!(m[7 * 8 + 7], 0);
        assert_eq!(m.iter().filter(|&&v| v == 255).count(), 16);
    }

    #[test]
    fn color_overlay_and_stroke_bake() {
        // A 2 x 2 white square; a red overlay at 100 % and a 1 px outside stroke.
        let image = RgbaImage::from_pixel(2, 2, Rgba([255, 255, 255, 255]));
        let mut w = super::super::descriptor::Writer(Vec::new());
        w.descriptor("", "null", 2);
        w.key("SoFi", b"Objc");
        w.descriptor("", "SoFi", 4);
        w.boolean("enab", true);
        w.enumerated("Md  ", "BlnM", "Nrml");
        w.unit("Opct", b"#Prc", 100.0);
        w.color("Clr ", [255, 0, 0]);
        w.key("FrFX", b"Objc");
        w.descriptor("", "FrFX", 6);
        w.boolean("enab", true);
        w.enumerated("Styl", "FStl", "OutF");
        w.enumerated("PntT", "FrFl", "SClr");
        w.unit("Sz  ", b"#Pxl", 1.0);
        w.unit("Opct", b"#Prc", 100.0);
        w.color("Clr ", [0, 0, 255]);
        let root = super::super::descriptor::Reader::new(&w.0).descriptor().unwrap();
        let (out, at, baked) = bake(&image, (5, 5), &root, (20, 20), 120.0, 1.0, &ctx()).unwrap();
        assert_eq!(baked.applied, 2);
        assert_eq!(at, (2, 2));
        let inside = out.get_pixel(3, 3).0;
        assert_eq!(inside, [255, 0, 0, 255]);
        let ring = out.get_pixel(2, 3).0;
        assert_eq!(ring, [0, 0, 255, 255]);
        assert_eq!(out.get_pixel(0, 0)[3], 0);
    }
}
