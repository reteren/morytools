//! Color Picker — the palette half (docs/tools/color-picker.md). The
//! eyedropper itself lives in the UI, which reads pixels straight from the
//! image; this module extracts the main colours of a picture and writes a
//! palette in the formats other programs read.
//!
//! Extraction: k-means in OKLab (distances there match what the eye sees),
//! seeded with k-means++ from a fixed seed so the same picture always gives
//! the same palette; or median cut in RGB, faster and blunter.

use std::fs;
use std::path::Path;

use image::{imageops, Rgba, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

use crate::imageio;

pub const MIN_COLORS: u32 = 2;
pub const MAX_COLORS: u32 = 32;
/// Pixels looked at; bigger pictures are sampled on a grid.
const SAMPLE_PIXELS: usize = 200_000;
const KMEANS_ROUNDS: usize = 24;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaletteMethod {
    #[default]
    Kmeans,
    MedianCut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaletteParams {
    pub count: u32,
    #[serde(default)]
    pub method: PaletteMethod,
    /// Leave out near-white and near-black pixels (a background).
    #[serde(default)]
    pub ignore_extremes: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaletteColor {
    pub rgb: [u8; 3],
    /// Fraction of the counted pixels, 0–1.
    pub share: f64,
}

// ---- OKLab (Björn Ottosson, 2020) ---------------------------------------------------

fn to_linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f64) -> u8 {
    let c = if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn oklab([r, g, b]: [u8; 3]) -> [f64; 3] {
    let (r, g, b) = (to_linear(r), to_linear(g), to_linear(b));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

pub fn from_oklab([l, a, b]: [f64; 3]) -> [u8; 3] {
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        from_linear(4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_),
        from_linear(-1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_),
        from_linear(-0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_),
    ]
}

fn dist2(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

// ---- sampling --------------------------------------------------------------------------

/// Opaque-enough pixels, on a grid when the picture is large.
fn samples(img: &RgbaImage, ignore_extremes: bool) -> Vec<[u8; 3]> {
    let total = img.width() as usize * img.height() as usize;
    let step = ((total as f64 / SAMPLE_PIXELS as f64).sqrt().ceil() as u32).max(1);
    let mut out = Vec::with_capacity(total.min(SAMPLE_PIXELS * 2));
    for y in (0..img.height()).step_by(step as usize) {
        for x in (0..img.width()).step_by(step as usize) {
            let Rgba([r, g, b, a]) = *img.get_pixel(x, y);
            if a < 128 {
                continue;
            }
            if ignore_extremes {
                let l = oklab([r, g, b])[0];
                if !(0.08..=0.96).contains(&l) {
                    continue;
                }
            }
            out.push([r, g, b]);
        }
    }
    out
}

/// A small deterministic generator for k-means++ (no `rand` dependency).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn kmeans(points: &[[f64; 3]], k: usize, ctx: &JobContext) -> MoryResult<Vec<([f64; 3], usize)>> {
    let mut rng = Lcg(0x5EED);
    let mut centers = vec![points[(rng.next() * points.len() as f64) as usize % points.len()]];
    let mut nearest: Vec<f64> = points.iter().map(|p| dist2(p, &centers[0])).collect();
    while centers.len() < k {
        let sum: f64 = nearest.iter().sum();
        if sum <= 0.0 {
            break; // fewer distinct colours than asked
        }
        let mut target = rng.next() * sum;
        let mut pick = points.len() - 1;
        for (i, d) in nearest.iter().enumerate() {
            target -= d;
            if target <= 0.0 {
                pick = i;
                break;
            }
        }
        centers.push(points[pick]);
        for (n, p) in nearest.iter_mut().zip(points) {
            *n = n.min(dist2(p, &points[pick]));
        }
    }
    let mut assign = vec![0usize; points.len()];
    for round in 0..KMEANS_ROUNDS {
        ctx.check()?;
        let mut moved = false;
        for (i, p) in points.iter().enumerate() {
            let best = (0..centers.len())
                .min_by(|&a, &b| dist2(p, &centers[a]).total_cmp(&dist2(p, &centers[b])))
                .unwrap_or(0);
            if assign[i] != best {
                assign[i] = best;
                moved = true;
            }
        }
        let mut sums = vec![([0.0f64; 3], 0usize); centers.len()];
        for (p, &c) in points.iter().zip(&assign) {
            for (sum, v) in sums[c].0.iter_mut().zip(p) {
                *sum += v;
            }
            sums[c].1 += 1;
        }
        for (c, (sum, n)) in centers.iter_mut().zip(&sums) {
            if *n > 0 {
                *c = [sum[0] / *n as f64, sum[1] / *n as f64, sum[2] / *n as f64];
            }
        }
        ctx.progress(0.1 + 0.85 * (round + 1) as f32 / KMEANS_ROUNDS as f32);
        if !moved && round > 0 {
            break;
        }
    }
    let mut counts = vec![0usize; centers.len()];
    for &c in &assign {
        counts[c] += 1;
    }
    Ok(centers.into_iter().zip(counts).filter(|(_, n)| *n > 0).collect())
}

/// Median cut: split the box with the widest channel until there are `k`
/// boxes; each box's mean is a colour. The cut goes at the middle of the
/// channel's range rather than at the median pixel, so two flat colours
/// never end up mixed in one box.
fn median_cut(points: &[[u8; 3]], k: usize) -> Vec<([u8; 3], usize)> {
    let mut boxes: Vec<Vec<[u8; 3]>> = vec![points.to_vec()];
    while boxes.len() < k {
        let widest = boxes
            .iter()
            .enumerate()
            .filter(|(_, b)| b.len() > 1)
            .map(|(i, b)| {
                let range = |c: usize| {
                    let (lo, hi) = b.iter().fold((255u8, 0u8), |(lo, hi), p| (lo.min(p[c]), hi.max(p[c])));
                    (hi - lo, c)
                };
                let (span, channel) = (0..3).map(range).max().unwrap_or((0, 0));
                (i, span, channel)
            })
            .max_by_key(|&(_, span, _)| span);
        let Some((i, span, channel)) = widest else { break };
        if span == 0 {
            break;
        }
        let mut b = boxes.swap_remove(i);
        b.sort_unstable_by_key(|p| p[channel]);
        let mid = (u16::from(b[0][channel]) + u16::from(b[b.len() - 1][channel])) / 2;
        let at = b.partition_point(|p| u16::from(p[channel]) <= mid);
        let upper = b.split_off(at);
        boxes.push(b);
        boxes.push(upper);
    }
    boxes
        .into_iter()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let n = b.len();
            let mut sum = [0u64; 3];
            for p in &b {
                for (s, &v) in sum.iter_mut().zip(p) {
                    *s += u64::from(v);
                }
            }
            let mean = |c: usize| ((sum[c] + n as u64 / 2) / n as u64) as u8;
            ([mean(0), mean(1), mean(2)], n)
        })
        .collect()
}

/// The main colours of a picture, biggest share first.
pub fn palette_of(
    img: &RgbaImage,
    params: &PaletteParams,
    ctx: &JobContext,
) -> MoryResult<Vec<PaletteColor>> {
    if !(MIN_COLORS..=MAX_COLORS).contains(&params.count) {
        return Err(MoryError::InvalidParams(format!("colors must be {MIN_COLORS}–{MAX_COLORS}")));
    }
    let pixels = samples(img, params.ignore_extremes);
    if pixels.is_empty() {
        return Ok(Vec::new());
    }
    ctx.progress(0.1);
    let k = params.count as usize;
    let clusters: Vec<([u8; 3], usize)> = match params.method {
        PaletteMethod::Kmeans => {
            let lab: Vec<[f64; 3]> = pixels.iter().map(|&p| oklab(p)).collect();
            kmeans(&lab, k, ctx)?.into_iter().map(|(c, n)| (from_oklab(c), n)).collect()
        }
        PaletteMethod::MedianCut => median_cut(&pixels, k),
    };
    let total = clusters.iter().map(|c| c.1).sum::<usize>().max(1) as f64;
    let mut out: Vec<PaletteColor> =
        clusters.into_iter().map(|(rgb, n)| PaletteColor { rgb, share: n as f64 / total }).collect();
    out.sort_by(|a, b| b.share.total_cmp(&a.share));
    ctx.progress(1.0);
    Ok(out)
}

pub fn palette(input: &Path, params: &PaletteParams, ctx: &JobContext) -> MoryResult<Vec<PaletteColor>> {
    let img = imageio::load_oriented(input)?.to_rgba8();
    palette_of(&img, params, ctx)
}

// ---- similar colours -------------------------------------------------------------------

/// How far (OKLab distance) a pixel may be from the picked colour to count
/// as similar; the highlight fades out up to `FADE` × that.
pub const SIMILAR_RADIUS: f64 = 0.1;
const FADE: f64 = 1.5;
/// Long side of the highlight mask; the UI stretches it over the picture.
const MASK_SIDE: u32 = 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Similar {
    /// Shades among the similar pixels, darkest first; `share` is their
    /// part of the similar pixels.
    pub colors: Vec<PaletteColor>,
    /// Part of the picture's opaque pixels that is similar, 0–1.
    pub coverage: f64,
}

/// Colours of the picture close to `rgb`: up to `count` shades of them, and
/// at `mask` a PNG of the picture's shape whose alpha is opaque where
/// pixels are not similar (the UI dims there) and clear where they are.
pub fn similar_of(
    img: &RgbaImage,
    rgb: [u8; 3],
    count: u32,
    mask: Option<&Path>,
    ctx: &JobContext,
) -> MoryResult<Similar> {
    if !(1..=MAX_COLORS).contains(&count) {
        return Err(MoryError::InvalidParams(format!("colors must be 1–{MAX_COLORS}")));
    }
    let target = oklab(rgb);
    let distance = |p: [u8; 3]| dist2(&oklab(p), &target).sqrt();
    let pixels = samples(img, false);
    let opaque = pixels.len().max(1);
    let near: Vec<[f64; 3]> =
        pixels.into_iter().filter(|&p| distance(p) <= SIMILAR_RADIUS).map(oklab).collect();
    ctx.progress(0.2);
    let mut colors: Vec<PaletteColor> = if near.is_empty() {
        Vec::new()
    } else {
        let total = near.len() as f64;
        kmeans(&near, count as usize, ctx)?
            .into_iter()
            .map(|(c, n)| PaletteColor { rgb: from_oklab(c), share: n as f64 / total })
            .collect()
    };
    colors.sort_by(|a, b| oklab(a.rgb)[0].total_cmp(&oklab(b.rgb)[0]));
    colors.dedup_by_key(|c| c.rgb);
    if let Some(mask) = mask {
        let small = if img.width().max(img.height()) > MASK_SIDE {
            imageops::thumbnail(img, scaled(img.width(), img), scaled(img.height(), img))
        } else {
            img.clone()
        };
        let alpha = RgbaImage::from_fn(small.width(), small.height(), |x, y| {
            let Rgba([r, g, b, a]) = *small.get_pixel(x, y);
            let t = if a < 128 {
                1.0
            } else {
                let d = distance([r, g, b]);
                ((d - SIMILAR_RADIUS) / (SIMILAR_RADIUS * (FADE - 1.0))).clamp(0.0, 1.0)
            };
            Rgba([255, 255, 255, (t * 255.0).round() as u8])
        });
        alpha.save(mask).map_err(imageio::img_err)?;
    }
    ctx.progress(1.0);
    Ok(Similar { colors, coverage: near.len() as f64 / opaque as f64 })
}

fn scaled(side: u32, img: &RgbaImage) -> u32 {
    let long = img.width().max(img.height());
    ((u64::from(side) * u64::from(MASK_SIDE) / u64::from(long)) as u32).max(1)
}

pub fn similar(input: &Path, rgb: [u8; 3], count: u32, mask: &Path, ctx: &JobContext) -> MoryResult<Similar> {
    let img = imageio::load_oriented(input)?.to_rgba8();
    similar_of(&img, rgb, count, Some(mask), ctx)
}

// ---- export ----------------------------------------------------------------------------

/// Palette file formats, by extension.
pub const EXPORT_FORMATS: &[&str] = &["png", "gpl", "ase", "hex", "css", "json"];
/// Side of one swatch in the PNG strip.
const SWATCH: u32 = 64;

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

fn ase(colors: &[PaletteColor]) -> Vec<u8> {
    let mut out = b"ASEF".to_vec();
    out.extend(1u16.to_be_bytes());
    out.extend(0u16.to_be_bytes());
    out.extend((colors.len() as u32).to_be_bytes());
    for c in colors {
        let name: Vec<u16> = format!("#{}", hex(c.rgb)).encode_utf16().chain([0]).collect();
        let mut block = (name.len() as u16).to_be_bytes().to_vec();
        block.extend(name.iter().flat_map(|u| u.to_be_bytes()));
        block.extend(b"RGB ");
        for v in c.rgb {
            block.extend((f32::from(v) / 255.0).to_be_bytes());
        }
        block.extend(2u16.to_be_bytes()); // normal (not global / spot)
        out.extend(1u16.to_be_bytes()); // colour entry
        out.extend((block.len() as u32).to_be_bytes());
        out.extend(block);
    }
    out
}

/// Writes `colors` in the format of `output`'s extension.
pub fn export(colors: &[PaletteColor], name: &str, output: &Path) -> MoryResult<u64> {
    if colors.is_empty() {
        return Err(MoryError::InvalidParams("the palette is empty".into()));
    }
    let ext = media::extension(output);
    match ext.as_str() {
        "png" => {
            let mut strip = RgbaImage::new(SWATCH * colors.len() as u32, SWATCH);
            for (i, c) in colors.iter().enumerate() {
                let [r, g, b] = c.rgb;
                let swatch = RgbaImage::from_pixel(SWATCH, SWATCH, Rgba([r, g, b, 255]));
                imageops::replace(&mut strip, &swatch, i64::from(i as u32 * SWATCH), 0);
            }
            strip.save(output).map_err(imageio::img_err)?;
        }
        "gpl" => {
            let mut s = format!("GIMP Palette\nName: {name}\nColumns: {}\n#\n", colors.len().min(16));
            for c in colors {
                let [r, g, b] = c.rgb;
                s.push_str(&format!("{r:3} {g:3} {b:3}\t#{}\n", hex(c.rgb)));
            }
            fs::write(output, s)?;
        }
        "ase" => fs::write(output, ase(colors))?,
        "hex" => fs::write(output, colors.iter().map(|c| hex(c.rgb) + "\n").collect::<String>())?,
        "css" => {
            let vars: String = colors
                .iter()
                .enumerate()
                .map(|(i, c)| format!("  --color-{}: #{};\n", i + 1, hex(c.rgb)))
                .collect();
            fs::write(output, format!(":root {{\n{vars}}}\n"))?;
        }
        "json" => {
            let list: Vec<serde_json::Value> = colors
                .iter()
                .map(|c| serde_json::json!({ "hex": format!("#{}", hex(c.rgb)), "rgb": c.rgb, "share": c.share }))
                .collect();
            let json = serde_json::to_string_pretty(&serde_json::json!({ "name": name, "colors": list }))
                .map_err(|e| MoryError::Other(e.to_string()))?;
            fs::write(output, json)?;
        }
        other => return Err(MoryError::Unsupported(other.to_string())),
    }
    Ok(fs::metadata(output)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three flat colours in 50 / 30 / 20 % of the picture.
    fn three() -> RgbaImage {
        RgbaImage::from_fn(100, 10, |x, _| match x {
            0..50 => Rgba([220, 20, 60, 255]),
            50..80 => Rgba([30, 144, 255, 255]),
            _ => Rgba([255, 215, 0, 255]),
        })
    }

    fn params(count: u32, method: PaletteMethod) -> PaletteParams {
        PaletteParams { count, method, ignore_extremes: false }
    }

    #[test]
    fn oklab_round_trips() {
        for rgb in [[0, 0, 0], [255, 255, 255], [220, 20, 60], [12, 200, 99]] {
            assert_eq!(from_oklab(oklab(rgb)), rgb);
        }
        // White is L = 1, a = b = 0.
        let w = oklab([255, 255, 255]);
        assert!((w[0] - 1.0).abs() < 1e-4 && w[1].abs() < 1e-4 && w[2].abs() < 1e-4);
    }

    #[test]
    fn both_methods_find_the_colours_and_shares() {
        for method in [PaletteMethod::Kmeans, PaletteMethod::MedianCut] {
            let p = palette_of(&three(), &params(3, method), &JobContext::detached()).unwrap();
            assert_eq!(p.len(), 3, "{method:?}");
            assert_eq!(p[0].rgb, [220, 20, 60]);
            assert!((p[0].share - 0.5).abs() < 0.01 && (p[2].share - 0.2).abs() < 0.01, "{method:?}");
        }
        // Asking for more colours than there are gives what there is.
        let p = palette_of(&three(), &params(8, PaletteMethod::Kmeans), &JobContext::detached()).unwrap();
        assert_eq!(p.len(), 3);
    }

    #[test]
    fn transparent_and_extreme_pixels_are_left_out() {
        let mut img = three();
        for x in 0..50 {
            for y in 0..10 {
                img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        img.put_pixel(99, 9, Rgba([0, 0, 0, 0]));
        let p = palette_of(
            &img,
            &PaletteParams { count: 4, method: PaletteMethod::Kmeans, ignore_extremes: true },
            &JobContext::detached(),
        )
        .unwrap();
        assert!(p.iter().all(|c| c.rgb != [255, 255, 255]));
        assert_eq!(p.len(), 2);
        assert!(matches!(
            palette_of(&img, &params(1, PaletteMethod::Kmeans), &JobContext::detached()),
            Err(MoryError::InvalidParams(_))
        ));
    }

    #[test]
    fn similar_finds_shades_near_the_pick_and_masks_the_rest() {
        // Two reds close to each other, a blue far away.
        let img = RgbaImage::from_fn(90, 10, |x, _| match x {
            0..30 => Rgba([200, 30, 40, 255]),
            30..60 => Rgba([170, 20, 30, 255]),
            _ => Rgba([30, 60, 220, 255]),
        });
        let dir = tempfile::tempdir().unwrap();
        let mask = dir.path().join("m.png");
        let s = similar_of(&img, [190, 25, 35], 3, Some(&mask), &JobContext::detached()).unwrap();
        assert_eq!(s.colors.len(), 2);
        assert_eq!(s.colors[0].rgb, [170, 20, 30]); // darkest first
        assert!((s.coverage - 2.0 / 3.0).abs() < 0.02);
        let m = image::open(&mask).unwrap().to_rgba8();
        assert_eq!(m.get_pixel(5, 5)[3], 0);
        assert_eq!(m.get_pixel(80, 5)[3], 255);
    }

    #[test]
    fn exports_every_format() {
        let dir = tempfile::tempdir().unwrap();
        let colors = vec![
            PaletteColor { rgb: [255, 0, 0], share: 0.75 },
            PaletteColor { rgb: [0, 128, 255], share: 0.25 },
        ];
        for ext in EXPORT_FORMATS {
            let out = dir.path().join(format!("p.{ext}"));
            assert!(export(&colors, "photo", &out).unwrap() > 0, "{ext}");
        }
        let strip = image::open(dir.path().join("p.png")).unwrap().to_rgba8();
        assert_eq!(strip.dimensions(), (128, 64));
        assert_eq!(strip.get_pixel(100, 10).0, [0, 128, 255, 255]);
        let gpl = fs::read_to_string(dir.path().join("p.gpl")).unwrap();
        assert!(gpl.starts_with("GIMP Palette\nName: photo\n") && gpl.contains("255   0   0\t#ff0000"));
        assert_eq!(fs::read_to_string(dir.path().join("p.hex")).unwrap(), "ff0000\n0080ff\n");
        assert!(fs::read_to_string(dir.path().join("p.css")).unwrap().contains("--color-2: #0080ff;"));
        let ase = fs::read(dir.path().join("p.ase")).unwrap();
        assert_eq!(&ase[0..4], b"ASEF");
        assert_eq!(u32::from_be_bytes([ase[8], ase[9], ase[10], ase[11]]), 2);
        assert!(export(&[], "x", &dir.path().join("e.gpl")).is_err());
        assert!(export(&colors, "x", &dir.path().join("e.txt")).is_err());
    }
}
