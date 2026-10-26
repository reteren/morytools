//! Texture Ripper — flat rectangles out of quadrilaterals drawn over a photo
//! (a sign, a wall, a book cover at an angle). Spec: docs/tools/texture-ripper.md.
//!
//! Each region is rectified with a homography that maps the output rectangle
//! onto its quad (inverse mapping, bilinear sampling). One region → a PNG of
//! its size; several → one PNG with the pieces shelf-packed and the empty
//! space transparent (Q13). Always PNG: the alpha is the point.

use std::fs;
use std::path::Path;

use image::{imageops, Rgba, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

use crate::imageio;

/// Gap between packed pieces, in pixels.
pub const PADDING: u32 = 2;
/// Largest output side, like Crop & Stretch.
pub const MAX_SIDE: u32 = 16_384;
/// Plausible focal lengths, in image diagonals (ultra-wide … long tele), and
/// the guess when the quad cannot tell (≈ a 30 mm full-frame lens).
const FOCAL_MIN: f64 = 0.3;
const FOCAL_MAX: f64 = 4.0;
const FOCAL_GUESS: f64 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    /// Source pixels, in the order top-left, top-right, bottom-right,
    /// bottom-left of the flat result.
    pub corners: [Point; 4],
    /// `None` = automatic, from the edge lengths.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Clockwise quarter turns applied to the result, 0–3.
    #[serde(default)]
    pub rotate: u8,
    /// Mirror the result horizontally (after rotating).
    #[serde(default)]
    pub flip: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RipParams {
    pub regions: Vec<Region>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RipOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

fn distance(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Automatic output size. The quad is a rectangle seen in perspective, and
/// its edge lengths understate the side turned away from the camera, so the
/// real width : height comes from the perspective itself (Zhang & He,
/// "Whiteboard scanning and image enhancement", 2007), taking the image
/// centre as the point the camera looked at. The mean length of each pair of
/// opposite edges sets the resolution: neither side ends up below it.
pub fn auto_size(c: &[Point; 4], image_w: u32, image_h: u32) -> (u32, u32) {
    let mut w = ((distance(c[0], c[1]) + distance(c[3], c[2])) / 2.0).max(1.0);
    let mut h = ((distance(c[0], c[3]) + distance(c[1], c[2])) / 2.0).max(1.0);
    if let Some(ratio) = true_aspect(c, f64::from(image_w), f64::from(image_h)) {
        // A nearly degenerate quad gives wild estimates: trust at most 4×.
        let ratio = ratio.clamp(w / h / 4.0, w / h * 4.0);
        if w / h < ratio {
            w = h * ratio;
        } else {
            h = w / ratio;
        }
    }
    let fit = (f64::from(MAX_SIDE) / w.max(h)).min(1.0);
    ((w * fit).round().max(1.0) as u32, (h * fit).round().max(1.0) as u32)
}

/// Width : height of the rectangle behind the quad; `None` for a degenerate
/// quad. The focal length is measured from the two vanishing points. With
/// only one (an axis without perspective, e.g. a level camera) or with an
/// implausible estimate (hand-placed corners are noisy), it assumes a phone-
/// like wide lens: a longer guess would over-correct a wide shot more than a
/// shorter one under-corrects a long one.
fn true_aspect(c: &[Point; 4], image_w: f64, image_h: f64) -> Option<f64> {
    let (cx, cy) = (image_w / 2.0, image_h / 2.0);
    let m = |p: Point| [p.x - cx, p.y - cy, 1.0];
    let (m1, m2, m3, m4) = (m(c[0]), m(c[1]), m(c[3]), m(c[2]));
    let k2 = dot(cross(m1, m4), m3) / dot(cross(m2, m4), m3);
    let k3 = dot(cross(m1, m4), m2) / dot(cross(m3, m4), m2);
    let n2 = [k2 * m2[0] - m1[0], k2 * m2[1] - m1[1], k2 - 1.0];
    let n3 = [k3 * m3[0] - m1[0], k3 * m3[1] - m1[1], k3 - 1.0];
    let diag2 = image_w * image_w + image_h * image_h;
    let mut f2 = -(n2[0] * n3[0] + n2[1] * n3[1]) / (n2[2] * n3[2]);
    if !(f2 >= FOCAL_MIN * FOCAL_MIN * diag2 && f2 <= FOCAL_MAX * FOCAL_MAX * diag2) {
        f2 = FOCAL_GUESS * FOCAL_GUESS * diag2;
    }
    let len = |n: [f64; 3]| ((n[0] * n[0] + n[1] * n[1]) / f2 + n[2] * n[2]).sqrt();
    let ratio = len(n2) / len(n3);
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Projective map of the unit square onto a quad (Heckbert's closed form):
/// (0,0)→c0, (1,0)→c1, (1,1)→c2, (0,1)→c3.
struct Homography {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
    g: f64,
    h: f64,
}

impl Homography {
    fn square_to_quad(q: &[Point; 4]) -> MoryResult<Self> {
        let [p0, p1, p2, p3] = *q;
        let (dx1, dx2, dx3) = (p1.x - p2.x, p3.x - p2.x, p0.x - p1.x + p2.x - p3.x);
        let (dy1, dy2, dy3) = (p1.y - p2.y, p3.y - p2.y, p0.y - p1.y + p2.y - p3.y);
        let (g, h) = if dx3.abs() < 1e-12 && dy3.abs() < 1e-12 {
            (0.0, 0.0)
        } else {
            let den = dx1 * dy2 - dx2 * dy1;
            if den.abs() < 1e-12 {
                return Err(MoryError::InvalidParams(
                    "the region is degenerate (its corners are on one line)".into(),
                ));
            }
            ((dx3 * dy2 - dx2 * dy3) / den, (dx1 * dy3 - dx3 * dy1) / den)
        };
        Ok(Self {
            a: p1.x - p0.x + g * p1.x,
            b: p3.x - p0.x + h * p3.x,
            c: p0.x,
            d: p1.y - p0.y + g * p1.y,
            e: p3.y - p0.y + h * p3.y,
            f: p0.y,
            g,
            h,
        })
    }

    fn map(&self, u: f64, v: f64) -> Point {
        let w = self.g * u + self.h * v + 1.0;
        Point { x: (self.a * u + self.b * v + self.c) / w, y: (self.d * u + self.e * v + self.f) / w }
    }
}

/// Bilinear sample at a continuous pixel position; transparent outside.
fn sample(img: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
    let (w, h) = (img.width() as f64, img.height() as f64);
    // Pixel centres sit at +0.5.
    let (fx, fy) = (x - 0.5, y - 0.5);
    if fx < -0.5 || fy < -0.5 || fx > w - 0.5 || fy > h - 0.5 {
        return Rgba([0, 0, 0, 0]);
    }
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let clamp = |v: f64, max: f64| v.clamp(0.0, max - 1.0) as u32;
    let (xa, xb) = (clamp(x0, w), clamp(x0 + 1.0, w));
    let (ya, yb) = (clamp(y0, h), clamp(y0 + 1.0, h));
    let px = |x: u32, y: u32| img.get_pixel(x, y).0;
    let (p00, p10, p01, p11) = (px(xa, ya), px(xb, ya), px(xa, yb), px(xb, yb));
    let mut out = [0u8; 4];
    for i in 0..4 {
        let top = f64::from(p00[i]) * (1.0 - tx) + f64::from(p10[i]) * tx;
        let bottom = f64::from(p01[i]) * (1.0 - tx) + f64::from(p11[i]) * tx;
        out[i] = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
    }
    Rgba(out)
}

/// Flattens one region to `width × height` (before rotate / flip).
pub fn rectify(img: &RgbaImage, corners: &[Point; 4], width: u32, height: u32) -> MoryResult<RgbaImage> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(MoryError::InvalidParams(format!("region size must be 1..{MAX_SIDE} px per side")));
    }
    let hom = Homography::square_to_quad(corners)?;
    Ok(RgbaImage::from_fn(width, height, |x, y| {
        let p = hom.map((f64::from(x) + 0.5) / f64::from(width), (f64::from(y) + 0.5) / f64::from(height));
        sample(img, p.x, p.y)
    }))
}

fn orient(piece: RgbaImage, rotate: u8, flip: bool) -> RgbaImage {
    let turned = match rotate % 4 {
        1 => imageops::rotate90(&piece),
        2 => imageops::rotate180(&piece),
        3 => imageops::rotate270(&piece),
        _ => piece,
    };
    if flip {
        imageops::flip_horizontal(&turned)
    } else {
        turned
    }
}

/// Shelf packing: tallest first, rows about as wide as a square of the total
/// area. Returns each piece's top-left and the sheet size.
pub fn pack(sizes: &[(u32, u32)], padding: u32) -> (Vec<(u32, u32)>, u32, u32) {
    let area: f64 = sizes.iter().map(|&(w, h)| f64::from(w + padding) * f64::from(h + padding)).sum();
    let widest = sizes.iter().map(|&(w, _)| w).max().unwrap_or(0);
    let row_limit = widest.max((area.sqrt() * 1.1).ceil() as u32);
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i].1));
    let mut places = vec![(0, 0); sizes.len()];
    let (mut x, mut y, mut row_h, mut sheet_w) = (0u32, 0u32, 0u32, 0u32);
    for i in order {
        let (w, h) = sizes[i];
        if x > 0 && x + w > row_limit {
            y += row_h + padding;
            x = 0;
            row_h = 0;
        }
        places[i] = (x, y);
        sheet_w = sheet_w.max(x + w);
        row_h = row_h.max(h);
        x += w + padding;
    }
    (places, sheet_w, y + row_h)
}

/// Rectifies every region of `input` into one PNG at `output`.
pub fn run(input: &Path, output: &Path, p: &RipParams, ctx: &JobContext) -> MoryResult<RipOutcome> {
    ctx.check()?;
    if p.regions.is_empty() {
        return Err(MoryError::InvalidParams("add at least one region".into()));
    }
    if media::extension(output) != "png" {
        return Err(MoryError::InvalidParams("Texture Ripper writes PNG".into()));
    }
    let img = imageio::load_oriented(input)?.to_rgba8();
    ctx.progress(0.1);
    let mut pieces = Vec::with_capacity(p.regions.len());
    for (i, region) in p.regions.iter().enumerate() {
        ctx.check()?;
        let (auto_w, auto_h) = auto_size(&region.corners, img.width(), img.height());
        let piece =
            rectify(&img, &region.corners, region.width.unwrap_or(auto_w), region.height.unwrap_or(auto_h))?;
        pieces.push(orient(piece, region.rotate, region.flip));
        ctx.progress(0.1 + 0.75 * (i + 1) as f32 / p.regions.len() as f32);
    }
    let sheet = if pieces.len() == 1 {
        pieces.pop().expect("one piece")
    } else {
        let sizes: Vec<(u32, u32)> = pieces.iter().map(|piece| piece.dimensions()).collect();
        let (places, w, h) = pack(&sizes, PADDING);
        if w > MAX_SIDE || h > MAX_SIDE {
            return Err(MoryError::InvalidParams(format!("the packed sheet exceeds {MAX_SIDE} px")));
        }
        let mut sheet = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
        for (piece, (x, y)) in pieces.iter().zip(places) {
            imageops::replace(&mut sheet, piece, i64::from(x), i64::from(y));
        }
        sheet
    };
    ctx.check()?;
    sheet.save_with_format(output, image::ImageFormat::Png).map_err(imageio::img_err)?;
    ctx.progress(1.0);
    Ok(RipOutcome { width: sheet.width(), height: sheet.height(), bytes: fs::metadata(output)?.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn checker(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            if (x / 4 + y / 4) % 2 == 0 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 255])
            }
        })
    }

    #[test]
    fn axis_aligned_region_is_a_plain_crop() {
        let img = checker(32, 32);
        let corners = [pt(4.0, 8.0), pt(20.0, 8.0), pt(20.0, 24.0), pt(4.0, 24.0)];
        assert_eq!(auto_size(&corners, 32, 32), (16, 16));
        let out = rectify(&img, &corners, 16, 16).unwrap();
        assert_eq!(out, imageops::crop_imm(&img, 4, 8, 16, 16).to_image());
    }

    #[test]
    fn perspective_quad_maps_corners_and_flattens() {
        // A square drawn in perspective: the far edge is shorter.
        let mut img = RgbaImage::from_pixel(100, 100, Rgba([10, 10, 10, 255]));
        let quad = [pt(30.0, 20.0), pt(70.0, 20.0), pt(90.0, 80.0), pt(10.0, 80.0)];
        let hom = Homography::square_to_quad(&quad).unwrap();
        for (u, v, want) in
            [(0.0, 0.0, quad[0]), (1.0, 0.0, quad[1]), (1.0, 1.0, quad[2]), (0.0, 1.0, quad[3])]
        {
            let p = hom.map(u, v);
            assert!(distance(p, want) < 1e-9, "{u},{v} -> {p:?}");
        }
        // Paint the quad's centre mark where the homography says it is.
        let centre = hom.map(0.5, 0.5);
        img.put_pixel(centre.x as u32, centre.y as u32, Rgba([255, 255, 255, 255]));
        let out = rectify(&img, &quad, 41, 41).unwrap();
        let mid = out.get_pixel(20, 20);
        assert!(mid[0] > 40, "centre of the flat result comes from the quad centre: {mid:?}");
    }

    /// A 2 : 1 rectangle turned away from a camera with focal length `f`,
    /// projected onto a 2000 × 2000 image.
    fn seen(f: f64, yaw: f64, pitch: f64) -> [Point; 4] {
        let p = |x: f64, y: f64| {
            let (x, z) = (x * yaw.cos(), x * yaw.sin());
            let (y, z) = (y * pitch.cos() - z * pitch.sin(), y * pitch.sin() + z * pitch.cos());
            pt(1000.0 + f * x / (5.0 + z), 1000.0 + f * y / (5.0 + z))
        };
        [p(-1.0, -0.5), p(1.0, -0.5), p(1.0, 0.5), p(-1.0, 0.5)]
    }

    #[test]
    fn auto_size_undoes_perspective() {
        // Two vanishing points: the true 2 : 1 for any lens, though the edges
        // alone say about 1.3 : 1.
        for f in [1000.0, 2000.0, 5000.0] {
            let (w, h) = auto_size(&seen(f, 1.05, 0.4), 2000, 2000);
            let ratio = f64::from(w) / f64::from(h);
            assert!((ratio - 2.0).abs() < 0.02, "f {f}: {w}x{h}");
        }
        // One vanishing point, a lens like the guess: close as well.
        let (w, h) = auto_size(&seen(0.7 * 2000f64.hypot(2000.0), 1.05, 0.0), 2000, 2000);
        assert!((f64::from(w) / f64::from(h) - 2.0).abs() < 0.05, "{w}x{h}");
        // Never below the edge lengths on either side.
        let q = seen(2000.0, 1.05, 0.4);
        let (w, h) = auto_size(&q, 2000, 2000);
        assert!(f64::from(w) >= distance(q[0], q[1]).min(distance(q[3], q[2])));
        assert!(f64::from(h) >= distance(q[0], q[3]).min(distance(q[1], q[2])));
    }

    #[test]
    fn outside_the_image_is_transparent_and_degenerate_is_an_error() {
        let img = checker(10, 10);
        let out =
            rectify(&img, &[pt(-10.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0), pt(-10.0, 10.0)], 20, 10).unwrap();
        assert_eq!(out.get_pixel(0, 5)[3], 0);
        assert_eq!(out.get_pixel(19, 5)[3], 255);
        let line = [pt(0.0, 0.0), pt(5.0, 5.0), pt(10.0, 10.0), pt(2.0, 2.0)];
        assert!(rectify(&img, &line, 4, 4).is_err());
    }

    #[test]
    fn packs_without_overlap() {
        let sizes = [(30, 10), (10, 30), (20, 20), (5, 5)];
        let (places, w, h) = pack(&sizes, PADDING);
        for (i, (&(wi, hi), &(xi, yi))) in sizes.iter().zip(&places).enumerate() {
            assert!(xi + wi <= w && yi + hi <= h);
            for (&(wj, hj), &(xj, yj)) in sizes.iter().zip(&places).skip(i + 1) {
                let apart = xi + wi + PADDING <= xj
                    || xj + wj + PADDING <= xi
                    || yi + hi + PADDING <= yj
                    || yj + hj + PADDING <= yi;
                assert!(apart, "pieces overlap");
            }
        }
    }

    #[test]
    fn several_regions_make_one_png_with_transparent_gaps_and_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.png");
        let output = dir.path().join("out.png");
        checker(64, 64).save(&input).unwrap();
        let rect = |x: f64, y: f64, w: f64, h: f64| [pt(x, y), pt(x + w, y), pt(x + w, y + h), pt(x, y + h)];
        let params = RipParams {
            regions: vec![
                Region {
                    corners: rect(0.0, 0.0, 30.0, 10.0),
                    width: None,
                    height: None,
                    rotate: 1,
                    flip: false,
                },
                Region {
                    corners: rect(10.0, 10.0, 20.0, 20.0),
                    width: Some(8),
                    height: Some(8),
                    rotate: 0,
                    flip: true,
                },
            ],
        };
        let out = run(&input, &output, &params, &JobContext::detached()).unwrap();
        let sheet = image::open(&output).unwrap().to_rgba8();
        assert_eq!((out.width, out.height), sheet.dimensions());
        // The first region turned a quarter: 10 wide, 30 tall.
        assert!(sheet.height() >= 30);
        assert!(sheet.pixels().any(|p| p[3] == 0), "empty space is transparent");
        assert!(matches!(
            run(&input, &output, &RipParams { regions: vec![] }, &JobContext::detached()),
            Err(MoryError::InvalidParams(_))
        ));
    }
}
