//! The live line as a picture: text set in the project's glyphs and saved
//! as PNG, without building or installing the font first.

use std::path::Path;

use mory_core::{MoryError, MoryResult};
use resvg::tiny_skia;
use serde::{Deserialize, Serialize};

use super::{outline, Mode, Point, Project};
use crate::imageio;

const MAX_SIDE: f32 = 16384.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextPng {
    /// Pixels per em.
    pub size: u32,
    pub color: [u8; 3],
    /// None: transparent.
    pub background: Option<[u8; 3]>,
    /// Space around the text, in ems.
    pub padding: f32,
}

impl Default for TextPng {
    fn default() -> Self {
        TextPng { size: 64, color: [0, 0, 0], background: None, padding: 0.25 }
    }
}

/// One TrueType contour (on- and off-curve points) as a closed path.
fn contour(pb: &mut tiny_skia::PathBuilder, c: &[Point], at: impl Fn(Point) -> (f32, f32)) {
    let n = c.len();
    if n < 3 {
        return;
    }
    let mid = |a: Point, b: Point| {
        let (ax, ay) = at(a);
        let (bx, by) = at(b);
        ((ax + bx) / 2.0, (ay + by) / 2.0)
    };
    // Start on an on-curve point, or between two control points.
    let start_i = c.iter().position(|p| p.on);
    let start = match start_i {
        Some(i) => at(c[i]),
        None => mid(c[n - 1], c[0]),
    };
    pb.move_to(start.0, start.1);
    let mut pending: Option<(f32, f32)> = None;
    // From the point after the start round to the start again; with no
    // on-curve point, every point in order, closing on the midpoint.
    let order: Vec<Point> = match start_i {
        Some(i) => (1..=n).map(|k| c[(i + k) % n]).collect(),
        None => c.to_vec(),
    };
    for p in order {
        let xy = at(p);
        if p.on {
            match pending.take() {
                Some(q) => pb.quad_to(q.0, q.1, xy.0, xy.1),
                None => pb.line_to(xy.0, xy.1),
            }
        } else {
            if let Some(q) = pending {
                let m = ((q.0 + xy.0) / 2.0, (q.1 + xy.1) / 2.0);
                pb.quad_to(q.0, q.1, m.0, m.1);
            }
            pending = Some(xy);
        }
    }
    if let Some(q) = pending {
        pb.quad_to(q.0, q.1, start.0, start.1);
    }
    pb.close();
}

/// Draws `text` (lines split on '\n') into a PNG at `output`; returns its size.
/// Characters that are not drawn leave a space-wide gap.
pub fn render_text(project: &Project, text: &str, p: &TextPng, output: &Path) -> MoryResult<(u32, u32)> {
    if text.trim().is_empty() {
        return Err(MoryError::InvalidParams("there is no text to draw".into()));
    }
    let size = p.size.clamp(4, 1000) as f32;
    let k = size / super::UNITS_PER_EM as f32;
    let m = &project.metrics;
    let ascent = m.ascender.max(1) as f32 * k;
    let line = (m.ascender - m.descender).max(1) as f32 * k * 1.2;
    let pad = (size * p.padding.clamp(0.0, 4.0)).round();
    let space = project.spacing.space.max(0) as f32 * k;

    let mut pb = tiny_skia::PathBuilder::new();
    let mut width: f32 = 0.0;
    let lines: Vec<&str> = text.split('\n').collect();
    for (row, l) in lines.iter().enumerate() {
        let baseline = pad + ascent + row as f32 * line;
        let mut x = pad;
        for ch in l.chars() {
            let drawn = project.glyphs.get(&ch.to_string()).and_then(|g| outline(project, g));
            match drawn {
                Some(o) if ch != ' ' => {
                    let x0 = x;
                    for c in &o.contours {
                        contour(&mut pb, c, |pt| (x0 + pt.x as f32 * k, baseline - pt.y as f32 * k));
                    }
                    x += o.advance as f32 * k;
                }
                _ => x += space,
            }
        }
        width = width.max(x);
    }
    let w = (width + pad).ceil().max(1.0);
    let h = (pad * 2.0 + ascent + (lines.len() as f32 - 1.0) * line + (-m.descender).max(0) as f32 * k)
        .ceil()
        .max(1.0);
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(MoryError::InvalidParams("the picture would be too big".into()));
    }
    let mut canvas =
        tiny_skia::Pixmap::new(w as u32, h as u32).ok_or_else(|| MoryError::Image("empty picture".into()))?;
    if let Some(bg) = p.background {
        canvas.fill(tiny_skia::Color::from_rgba8(bg[0], bg[1], bg[2], 255));
    }
    if let Some(path) = pb.finish() {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(p.color[0], p.color[1], p.color[2], 255);
        // Pixel fonts stay crisp.
        paint.anti_alias = project.mode != Mode::Pixel;
        canvas.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
    }
    let (cw, ch) = (canvas.width(), canvas.height());
    let img = image::RgbaImage::from_raw(cw, ch, canvas.take_demultiplied())
        .ok_or_else(|| MoryError::Image("bad picture size".into()))?;
    img.save_with_format(output, image::ImageFormat::Png).map_err(imageio::img_err)?;
    Ok((cw, ch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font_maker::tests::sample_project;

    #[test]
    fn draws_the_line_with_ink() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("t.png");
        let (w, h) =
            render_text(&sample_project(), "IO I", &TextPng { size: 100, ..TextPng::default() }, &out)
                .unwrap();
        assert!(w > 150 && h > 100, "{w}x{h}");
        let img = image::open(&out).unwrap().to_rgba8();
        let inked = img.pixels().filter(|p| p[3] > 128).count();
        assert!(inked > 1000, "{inked}");
        // Transparent around the letters.
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert!(render_text(&sample_project(), "  ", &TextPng::default(), &out).is_err());
    }
}
