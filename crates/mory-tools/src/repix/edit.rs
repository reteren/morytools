//! Hand edits on top of a Repix result. The UI paints them live on its own
//! canvas and sends the same list here, so the saved file is made from the
//! picture the user saw (`src/tools/repix/edit.ts` is the mirror; keep the
//! fill rule identical).

use std::collections::VecDeque;

use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

/// Inclusive pixel rectangle `[x0, y0, x1, y1]`.
pub type Rect = [u32; 4];

/// The largest RGB distance (black to white), the 100 % of the fill tolerance.
const MAX_DISTANCE: f32 = 441.673;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Edit {
    /// Draw (a colour) or erase (`None`) these pixels. The UI has already
    /// joined the stroke into pixels and kept them inside the selection.
    Pixels { color: Option<[u8; 3]>, pixels: Vec<[u32; 2]> },
    /// Paint bucket from `(x, y)`: the connected area of the clicked colour,
    /// or every matching pixel when `global`. `tolerance` is 0–100 % of the
    /// largest RGB distance; transparency is a colour of its own.
    Fill { x: u32, y: u32, color: [u8; 3], tolerance: u32, global: bool, selection: Option<Rect> },
    /// Make a rectangle transparent (Del on a selection).
    Clear { rect: Rect },
}

const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);

/// Applies `edits` in order. Coordinates outside the picture are ignored.
pub fn apply(img: &mut RgbaImage, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Pixels { color, pixels } => {
                let value = color.map_or(CLEAR, |[r, g, b]| Rgba([r, g, b, 255]));
                for &[x, y] in pixels {
                    if x < img.width() && y < img.height() {
                        img.put_pixel(x, y, value);
                    }
                }
            }
            Edit::Fill { x, y, color, tolerance, global, selection } => {
                fill(img, *x, *y, *color, *tolerance, *global, *selection)
            }
            Edit::Clear { rect } => {
                if let Some([x0, y0, x1, y1]) = clip(img, Some(*rect)) {
                    for y in y0..=y1 {
                        for x in x0..=x1 {
                            img.put_pixel(x, y, CLEAR);
                        }
                    }
                }
            }
        }
    }
}

/// The selection clipped to the picture, or the whole picture.
fn clip(img: &RgbaImage, rect: Option<Rect>) -> Option<Rect> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let [x0, y0, x1, y1] = rect.unwrap_or([0, 0, w - 1, h - 1]);
    let (x1, y1) = (x1.min(w - 1), y1.min(h - 1));
    (x0 <= x1 && y0 <= y1).then_some([x0, y0, x1, y1])
}

fn fill(
    img: &mut RgbaImage,
    sx: u32,
    sy: u32,
    color: [u8; 3],
    tolerance: u32,
    global: bool,
    selection: Option<Rect>,
) {
    let Some([bx0, by0, bx1, by1]) = clip(img, selection) else { return };
    if sx < bx0 || sx > bx1 || sy < by0 || sy > by1 {
        return;
    }
    let seed = *img.get_pixel(sx, sy);
    let new = Rgba([color[0], color[1], color[2], 255]);
    if seed == new {
        return;
    }
    let tol = tolerance.min(100) as f32 / 100.0 * MAX_DISTANCE;
    let matches = |p: &Rgba<u8>| {
        if (p[3] == 0) != (seed[3] == 0) {
            return false;
        }
        if seed[3] == 0 {
            return true;
        }
        let d: f32 = (0..3).map(|c| (p[c] as f32 - seed[c] as f32).powi(2)).sum();
        d.sqrt() <= tol
    };
    if global {
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                if matches(img.get_pixel(x, y)) {
                    img.put_pixel(x, y, new);
                }
            }
        }
        return;
    }
    // Matching is against the seed colour, not the neighbour, and every pixel
    // is visited once, so a filled pixel is never tested again.
    let w = img.width() as usize;
    let mut seen = vec![false; w * img.height() as usize];
    let mut queue = VecDeque::from([(sx, sy)]);
    seen[sy as usize * w + sx as usize] = true;
    while let Some((x, y)) = queue.pop_front() {
        if !matches(img.get_pixel(x, y)) {
            continue;
        }
        img.put_pixel(x, y, new);
        let mut visit = |nx: u32, ny: u32| {
            let i = ny as usize * w + nx as usize;
            if !seen[i] {
                seen[i] = true;
                queue.push_back((nx, ny));
            }
        };
        if x > bx0 {
            visit(x - 1, y);
        }
        if x < bx1 {
            visit(x + 1, y);
        }
        if y > by0 {
            visit(x, y - 1);
        }
        if y < by1 {
            visit(x, y + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 3] = [255, 0, 0];

    /// 6×4: left half white, right half black, a transparent column at x = 5.
    fn board() -> RgbaImage {
        RgbaImage::from_fn(6, 4, |x, _| match x {
            0..=2 => Rgba([255, 255, 255, 255]),
            5 => CLEAR,
            _ => Rgba([0, 0, 0, 255]),
        })
    }

    #[test]
    fn edits_parse_from_the_ui() {
        let json = r#"[{"kind":"pixels","color":null,"pixels":[[1,2]]},
            {"kind":"fill","x":0,"y":0,"color":[1,2,3],"tolerance":10,"global":false,"selection":[0,0,2,2]},
            {"kind":"clear","rect":[0,0,1,1]}]"#;
        let edits: Vec<Edit> = serde_json::from_str(json).unwrap();
        assert_eq!(edits.len(), 3);
        assert!(matches!(edits[1], Edit::Fill { selection: Some([0, 0, 2, 2]), .. }));
    }

    #[test]
    fn fill_stays_in_the_connected_colour() {
        let mut img = board();
        apply(
            &mut img,
            &[Edit::Fill { x: 0, y: 0, color: RED, tolerance: 0, global: false, selection: None }],
        );
        assert_eq!(img.get_pixel(2, 3).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(3, 0).0, [0, 0, 0, 255]);
        assert_eq!(img.get_pixel(5, 0).0, [0, 0, 0, 0]);
    }

    #[test]
    fn transparency_is_its_own_colour() {
        let mut img = board();
        apply(
            &mut img,
            &[Edit::Fill { x: 5, y: 1, color: RED, tolerance: 100, global: false, selection: None }],
        );
        assert!((0..4).all(|y| img.get_pixel(5, y).0 == [255, 0, 0, 255]));
        assert_eq!(img.get_pixel(4, 0).0, [0, 0, 0, 255]);
    }

    #[test]
    fn selection_bounds_fill_and_global_fill() {
        let mut img = board();
        apply(
            &mut img,
            &[Edit::Fill {
                x: 0,
                y: 0,
                color: RED,
                tolerance: 0,
                global: false,
                selection: Some([0, 0, 1, 1]),
            }],
        );
        assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(2, 2).0, [255, 255, 255, 255]);

        let mut img = board();
        img.put_pixel(4, 3, Rgba([255, 255, 255, 255])); // a white island in the black
        apply(
            &mut img,
            &[Edit::Fill { x: 0, y: 0, color: RED, tolerance: 0, global: true, selection: None }],
        );
        assert_eq!(img.get_pixel(4, 3).0, [255, 0, 0, 255]);
    }

    #[test]
    fn pixels_and_clear() {
        let mut img = board();
        apply(
            &mut img,
            &[
                Edit::Pixels { color: Some(RED), pixels: vec![[0, 0], [99, 99]] },
                Edit::Pixels { color: None, pixels: vec![[1, 0]] },
                Edit::Clear { rect: [3, 2, 9, 9] },
            ],
        );
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(1, 0).0, [0, 0, 0, 0]);
        assert_eq!(img.get_pixel(4, 3).0, [0, 0, 0, 0]);
        assert_eq!(img.get_pixel(4, 1).0, [0, 0, 0, 255]);
    }
}
