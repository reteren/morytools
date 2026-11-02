//! Colour limiting for Repix: a median-cut palette over the opaque pixels,
//! applied as nearest colour or with Floyd–Steinberg error diffusion.
//! Transparent pixels never take part, so a cut-out keeps a clean silhouette.

use image::RgbaImage;

/// Reduces `img` to at most `max_colors` opaque colours and returns the
/// palette that was applied (empty when nothing is opaque).
pub fn limit_colors(img: &mut RgbaImage, max_colors: u32, dither: bool) -> Vec<[u8; 3]> {
    let pixels: Vec<[u8; 3]> = img.pixels().filter(|p| p[3] != 0).map(|p| [p[0], p[1], p[2]]).collect();
    if pixels.is_empty() {
        return Vec::new();
    }
    let palette = median_cut(pixels, max_colors.max(2) as usize);
    if dither {
        apply_dithered(img, &palette);
    } else {
        apply_nearest(img, &palette);
    }
    palette
}

/// Splits the box with the widest single channel at its median until there
/// are `max_colors` boxes; each box becomes its average colour.
fn median_cut(pixels: Vec<[u8; 3]>, max_colors: usize) -> Vec<[u8; 3]> {
    let mut boxes: Vec<Vec<[u8; 3]>> = vec![pixels];
    while boxes.len() < max_colors {
        let mut best: Option<(usize, usize, u8)> = None;
        for (i, b) in boxes.iter().enumerate() {
            if b.len() < 2 {
                continue;
            }
            for c in 0..3 {
                let (lo, hi) = b.iter().fold((255u8, 0u8), |(lo, hi), px| (lo.min(px[c]), hi.max(px[c])));
                let range = hi - lo;
                if best.is_none_or(|(_, _, r)| range > r) {
                    best = Some((i, c, range));
                }
            }
        }
        let Some((idx, channel, range)) = best else { break };
        if range == 0 {
            break;
        }
        let mut b = boxes.swap_remove(idx);
        b.sort_unstable_by_key(|px| px[channel]);
        let right = b.split_off(b.len() / 2);
        boxes.push(b);
        boxes.push(right);
    }
    boxes
        .into_iter()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let n = b.len() as u64;
            let mut sum = [0u64; 3];
            for px in &b {
                for c in 0..3 {
                    sum[c] += px[c] as u64;
                }
            }
            [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]
        })
        .collect()
}

fn nearest(palette: &[[u8; 3]], r: i32, g: i32, b: i32) -> [u8; 3] {
    let mut best = palette[0];
    let mut best_d = i64::MAX;
    for &p in palette {
        let (dr, dg, db) = ((p[0] as i32 - r) as i64, (p[1] as i32 - g) as i64, (p[2] as i32 - b) as i64);
        let d = dr * dr + dg * dg + db * db;
        if d < best_d {
            best_d = d;
            best = p;
        }
    }
    best
}

fn apply_nearest(img: &mut RgbaImage, palette: &[[u8; 3]]) {
    for px in img.pixels_mut() {
        if px[3] == 0 {
            continue;
        }
        let q = nearest(palette, px[0] as i32, px[1] as i32, px[2] as i32);
        px.0[..3].copy_from_slice(&q);
    }
}

/// Floyd–Steinberg. Transparent pixels neither take nor pass on error.
fn apply_dithered(img: &mut RgbaImage, palette: &[[u8; 3]]) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let mut err = vec![[0f32; 3]; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let px = *img.get_pixel(x as u32, y as u32);
            if px[3] == 0 {
                continue;
            }
            let v: [f32; 3] = std::array::from_fn(|c| (px[c] as f32 + err[idx][c]).clamp(0.0, 255.0));
            let q = nearest(palette, v[0] as i32, v[1] as i32, v[2] as i32);
            let e: [f32; 3] = std::array::from_fn(|c| v[c] - q[c] as f32);
            for (dx, dy, k) in
                [(1, 0, 7.0 / 16.0), (-1, 1, 3.0 / 16.0), (0, 1, 5.0 / 16.0), (1, 1, 1.0 / 16.0)]
            {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || nx >= w || ny >= h || img.get_pixel(nx as u32, ny as u32)[3] == 0 {
                    continue;
                }
                let n = (ny * w + nx) as usize;
                for c in 0..3 {
                    err[n][c] += e[c] * k;
                }
            }
            img.get_pixel_mut(x as u32, y as u32).0[..3].copy_from_slice(&q);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn gradient() -> RgbaImage {
        RgbaImage::from_fn(32, 8, |x, y| {
            if y == 0 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([(x * 8) as u8, 100, 255 - (x * 8) as u8, 255])
            }
        })
    }

    fn colors(img: &RgbaImage) -> std::collections::HashSet<[u8; 3]> {
        img.pixels().filter(|p| p[3] != 0).map(|p| [p[0], p[1], p[2]]).collect()
    }

    #[test]
    fn limits_opaque_colors_and_keeps_transparency() {
        for dither in [false, true] {
            let mut img = gradient();
            let palette = limit_colors(&mut img, 4, dither);
            assert!(palette.len() <= 4);
            assert!(colors(&img).len() <= 4, "dither {dither}");
            assert!((0..32).all(|x| img.get_pixel(x, 0)[3] == 0));
        }
    }

    #[test]
    fn nothing_opaque_gives_an_empty_palette() {
        let mut img = RgbaImage::new(4, 4);
        assert!(limit_colors(&mut img, 8, true).is_empty());
    }
}
