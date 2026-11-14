//! Bitmap edges traced into closed contours.
//!
//! Every edge between a filled and an empty pixel becomes a directed segment
//! with the filled side on its right (y up), so outer contours run clockwise
//! and holes counter-clockwise, as TrueType wants, with no nesting analysis.
//! Where two pixels touch only at a corner the walk turns right, which keeps
//! them in separate contours.

use std::collections::HashMap;

use super::raster::Bitmap;

/// A contour point in font units; `on` false is a quadratic control point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub on: bool,
}

type V = (i32, i32);

/// Closed loops of bitmap-grid vertices.
pub fn trace(bitmap: &Bitmap) -> Vec<Vec<V>> {
    let mut edges: Vec<(V, V)> = Vec::new();
    for y in bitmap.oy..bitmap.oy + bitmap.h {
        for x in bitmap.ox..bitmap.ox + bitmap.w {
            if !bitmap.get(x, y) {
                continue;
            }
            if !bitmap.get(x, y + 1) {
                edges.push(((x, y + 1), (x + 1, y + 1)));
            }
            if !bitmap.get(x + 1, y) {
                edges.push(((x + 1, y + 1), (x + 1, y)));
            }
            if !bitmap.get(x, y - 1) {
                edges.push(((x + 1, y), (x, y)));
            }
            if !bitmap.get(x - 1, y) {
                edges.push(((x, y), (x, y + 1)));
            }
        }
    }
    let mut from: HashMap<V, Vec<usize>> = HashMap::with_capacity(edges.len());
    for (i, e) in edges.iter().enumerate() {
        from.entry(e.0).or_default().push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    for start in 0..edges.len() {
        if used[start] {
            continue;
        }
        let mut contour = Vec::new();
        let mut e = start;
        loop {
            used[e] = true;
            contour.push(edges[e].0);
            let (a, b) = edges[e];
            let dir = (b.0 - a.0, b.1 - a.1);
            let next = from.get(&b).and_then(|out| {
                let open: Vec<usize> = out.iter().copied().filter(|&i| !used[i]).collect();
                match open.len() {
                    0 => None,
                    1 => Some(open[0]),
                    _ => {
                        // Turn right: (dx, dy) → (dy, -dx).
                        let right = (dir.1, -dir.0);
                        open.iter()
                            .copied()
                            .find(|&i| {
                                let (c, d) = edges[i];
                                (d.0 - c.0, d.1 - c.1) == right
                            })
                            .or(Some(open[0]))
                    }
                }
            });
            match next {
                Some(n) => e = n,
                None => break,
            }
        }
        loops.push(contour);
    }
    loops
}

/// Signed area of a contour, negative for clockwise (y up).
#[cfg(test)]
pub fn signed_area(contour: &[Point]) -> f64 {
    let n = contour.len();
    (0..n)
        .map(|i| {
            let (a, b) = (contour[i], contour[(i + 1) % n]);
            a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64
        })
        .sum::<f64>()
        / 2.0
}

fn area_v(c: &[V]) -> f64 {
    let n = c.len();
    (0..n)
        .map(|i| (c[i].0 as f64) * (c[(i + 1) % n].1 as f64) - (c[(i + 1) % n].0 as f64) * (c[i].1 as f64))
        .sum::<f64>()
        / 2.0
}

/// Removes vertices in the middle of straight runs.
fn merge_straight(c: &[V]) -> Vec<V> {
    let n = c.len();
    if n < 3 {
        return c.to_vec();
    }
    (0..n)
        .filter(|&i| {
            let (p, q, r) = (c[(i + n - 1) % n], c[i], c[(i + 1) % n]);
            (q.0 - p.0) * (r.1 - q.1) - (q.1 - p.1) * (r.0 - q.0) != 0
        })
        .map(|i| c[i])
        .collect()
}

/// Pixel mode: square contours, `cell` font units per pixel.
pub fn squares(loops: Vec<Vec<V>>, cell: f32) -> Vec<Vec<Point>> {
    loops
        .into_iter()
        .map(|c| {
            merge_straight(&c)
                .into_iter()
                .map(|(x, y)| Point {
                    x: (x as f32 * cell).round() as i32,
                    y: (y as f32 * cell).round() as i32,
                    on: true,
                })
                .collect::<Vec<_>>()
        })
        .filter(|c| c.len() >= 3)
        .collect()
}

/// Brush mode: the pixel staircase simplified and turned into smooth
/// quadratic curves; sharp turns stay corners. `scale` bitmap px per unit.
pub fn smooth(loops: Vec<Vec<V>>, scale: f32) -> Vec<Vec<Point>> {
    let mut out = Vec::new();
    for c in loops {
        // Specks and pinholes from strokes that nearly meet.
        if area_v(&c).abs() < 6.0 {
            continue;
        }
        let pts: Vec<[f64; 2]> = merge_straight(&c).into_iter().map(|(x, y)| [x as f64, y as f64]).collect();
        let simple = simplify_closed(&pts, 1.1);
        if simple.len() < 3 {
            continue;
        }
        let n = simple.len();
        let mut contour: Vec<Point> = Vec::with_capacity(n);
        for i in 0..n {
            let (p, q, r) = (simple[(i + n - 1) % n], simple[i], simple[(i + 1) % n]);
            let a = (q[0] - p[0], q[1] - p[1]);
            let b = (r[0] - q[0], r[1] - q[1]);
            let (la, lb) = ((a.0 * a.0 + a.1 * a.1).sqrt(), (b.0 * b.0 + b.1 * b.1).sqrt());
            let cos = if la > 0.0 && lb > 0.0 { (a.0 * b.0 + a.1 * b.1) / (la * lb) } else { 1.0 };
            // Turning by more than ~55° is a corner, not a curve.
            let corner = cos < 0.57;
            let s = scale as f64;
            let point = Point { x: (q[0] / s).round() as i32, y: (q[1] / s).round() as i32, on: corner };
            if contour.last().is_some_and(|l: &Point| l.x == point.x && l.y == point.y) {
                continue;
            }
            contour.push(point);
        }
        if contour.len() >= 3 {
            out.push(contour);
        }
    }
    out
}

/// Ramer–Douglas–Peucker on a closed loop.
fn simplify_closed(pts: &[[f64; 2]], eps: f64) -> Vec<[f64; 2]> {
    let n = pts.len();
    if n <= 4 {
        return pts.to_vec();
    }
    let d2 = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
    let far = (1..n).max_by(|&i, &j| d2(pts[0], pts[i]).total_cmp(&d2(pts[0], pts[j]))).unwrap_or(n / 2);
    let mut first: Vec<[f64; 2]> = pts[..=far].to_vec();
    let mut second: Vec<[f64; 2]> = pts[far..].to_vec();
    second.push(pts[0]);
    first = rdp(&first, eps);
    second = rdp(&second, eps);
    first.pop();
    second.pop();
    first.extend(second);
    first
}

fn rdp(pts: &[[f64; 2]], eps: f64) -> Vec<[f64; 2]> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    let dist = |p: [f64; 2]| {
        if len == 0.0 {
            ((p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2)).sqrt()
        } else {
            ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
        }
    };
    let (mut idx, mut max) = (0, 0.0);
    for (i, &p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = dist(p);
        if d > max {
            (idx, max) = (i, d);
        }
    }
    if max <= eps {
        return vec![a, b];
    }
    let mut left = rdp(&pts[..=idx], eps);
    let right = rdp(&pts[idx..], eps);
    left.pop();
    left.extend(right);
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font_maker::raster;

    #[test]
    fn diagonal_pixels_stay_separate_contours() {
        let bitmap = raster::paint_cells(&[[0, 0], [1, 1]]).unwrap();
        let loops = trace(&bitmap);
        assert_eq!(loops.len(), 2);
        let squares = squares(loops, 10.0);
        assert!(squares.iter().all(|c| c.len() == 4));
        // Both outer, both clockwise.
        assert!(squares.iter().all(|c| signed_area(c) < 0.0));
    }
}
