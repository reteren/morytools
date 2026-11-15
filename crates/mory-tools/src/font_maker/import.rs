//! A font file opened as a Font Maker project (2.10.7, author: "drop a TTF in
//! and start editing it").
//!
//! Every wanted character the font maps becomes one closed outline stroke in
//! the project's units (1000 per em): the glyph's contours flattened to
//! polygons and joined into one polygon by bridges that run there and back
//! from the first contour's start. A bridge walked both ways adds nothing to
//! the winding number, so the polygon filled non-zero (as the brush strokes
//! are, `raster::fill_polygon` and the canvas) is exactly the glyph, holes
//! included, whatever direction the font draws its contours in. The brush and
//! the eraser then work on it like on anything drawn by hand.
//!
//! Reads TrueType and CFF outlines (TTF, OTF, the first face of TTC / OTC)
//! and WOFF 1. WOFF 2 needs its glyph table rebuilt and is refused.

use std::path::Path;

use mory_core::{MoryError, MoryResult};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider};

use super::{Glyph, Metrics, Mode, Project, Spacing, Stroke, UNITS_PER_EM};

/// Font files bigger than this are not fonts anyone draws over.
const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Curves become lines of about this length, in project units.
const STEP: f32 = 6.0;

fn bad(msg: impl Into<String>) -> MoryError {
    MoryError::InvalidParams(msg.into())
}

/// `chars`: the characters to bring in (the tool's set); the others are left out.
pub fn import_font(path: &Path, chars: &[String]) -> MoryResult<Project> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(bad("font file exceeds 64 MiB"));
    }
    let raw = std::fs::read(path)?;
    let data = match raw.get(..4) {
        Some(b"wOFF") => unwoff(&raw)?,
        Some(b"wOF2") => return Err(bad("WOFF2 is not supported: open the TTF or OTF of this font")),
        _ => raw,
    };
    let font = FontRef::from_index(&data, 0).map_err(|e| bad(format!("not a font file: {e}")))?;
    let metrics = font.metrics(Size::unscaled(), LocationRef::default());
    let upem = f32::from(metrics.units_per_em.max(16));
    let scale = UNITS_PER_EM as f32 / upem;
    let units = |v: f32| (v * scale).round() as i32;

    let charmap = font.charmap();
    let outlines = font.outline_glyphs();
    let advances = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let mut project = Project {
        name: family_name(&font).unwrap_or_else(|| file_stem(path)),
        mode: Mode::Vector,
        ..Project::default()
    };
    let cap = metrics.cap_height.filter(|v| *v > 0.0).map(units);
    let x_height = metrics.x_height.filter(|v| *v > 0.0).map(units);
    project.metrics = Metrics {
        ascender: units(metrics.ascent).clamp(100, 2000),
        descender: units(metrics.descent).clamp(-1000, 0),
        cap_height: cap.unwrap_or(700).clamp(50, 2000),
        x_height: x_height.unwrap_or(500).clamp(50, 2000),
    };
    let space = charmap.map(' ').and_then(|g| advances.advance_width(g)).map(units).unwrap_or(300);
    project.spacing = Spacing { space: space.clamp(0, 3000), ..Spacing::default() };

    for ch in chars {
        let Some(c) = ch.chars().next() else { continue };
        let Some(gid) = charmap.map(c) else { continue };
        let Some(glyph) = outlines.get(gid) else { continue };
        let mut pen = Flatten { scale, contours: Vec::new(), last: [0.0; 2] };
        if glyph.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).is_err() {
            continue;
        }
        let contours: Vec<Vec<[f32; 2]>> = pen.contours.into_iter().filter(|c| c.len() >= 3).collect();
        let Some(outline) = join(&contours) else { continue };
        let (lo, hi) = outline.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        let advance = advances.advance_width(gid).map(|a| a * scale).unwrap_or(hi);
        project.glyphs.insert(
            ch.clone(),
            Glyph {
                strokes: vec![Stroke { points: vec![], outline, erase: false }],
                cells: vec![],
                // The ink is shifted so it starts at the left bearing: the font's own bearings keep its widths.
                left: Some(lo.round() as i32),
                right: Some((advance - hi).round() as i32),
            },
        );
    }
    if project.glyphs.is_empty() {
        return Err(bad("the font has no outlines for these characters"));
    }
    Ok(project)
}

fn family_name(font: &FontRef<'_>) -> Option<String> {
    [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME].into_iter().find_map(|id| {
        let name = font.localized_strings(id).english_or_first()?.to_string();
        let name = name.trim().to_string();
        (!name.is_empty()).then_some(name)
    })
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into())
}

/// All contours as one polygon: the first one, then every other one reached
/// from the first one's start and left back to it the same way.
fn join(contours: &[Vec<[f32; 2]>]) -> Option<Vec<[f32; 2]>> {
    let first = contours.first()?;
    let start = first[0];
    let mut out = first.clone();
    out.push(start);
    for c in &contours[1..] {
        out.extend_from_slice(c);
        out.push(c[0]);
        out.push(start);
    }
    // A tenth of a unit is far below what the tracer sees; it keeps projects small.
    for p in &mut out {
        *p = [(p[0] * 10.0).round() / 10.0, (p[1] * 10.0).round() / 10.0];
    }
    Some(out)
}

/// The outline pen: curves cut into short lines, in project units.
struct Flatten {
    scale: f32,
    contours: Vec<Vec<[f32; 2]>>,
    last: [f32; 2],
}

impl Flatten {
    fn point(&mut self, p: [f32; 2]) {
        if let Some(c) = self.contours.last_mut() {
            if c.last() != Some(&p) {
                c.push(p);
            }
        }
        self.last = p;
    }

    fn steps(&self, len: f32) -> usize {
        ((len / STEP).ceil() as usize).clamp(1, 64)
    }

    fn at(&self, x: f32, y: f32) -> [f32; 2] {
        [x * self.scale, y * self.scale]
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl OutlinePen for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Vec::new());
        let p = self.at(x, y);
        self.point(p);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.point(p);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (a, b, c) = (self.last, self.at(cx0, cy0), self.at(x, y));
        let n = self.steps(dist(a, b) + dist(b, c));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = [0, 1].map(|k| u * u * a[k] + 2.0 * u * t * b[k] + t * t * c[k]);
            self.point(p);
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.last, self.at(cx0, cy0), self.at(cx1, cy1), self.at(x, y));
        let n = self.steps(dist(a, b) + dist(b, c) + dist(c, d));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = [0, 1].map(|k| {
                u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * d[k]
            });
            self.point(p);
        }
    }

    fn close(&mut self) {
        // The polygon closes itself; a last point equal to the first adds nothing.
        if let Some(c) = self.contours.last_mut() {
            if c.len() > 1 && c.first() == c.last() {
                c.pop();
            }
        }
    }
}

/// WOFF 1 back to the plain font it wraps: the same tables, inflated.
fn unwoff(woff: &[u8]) -> MoryResult<Vec<u8>> {
    let u16_at = |at: usize| -> MoryResult<u16> {
        Ok(u16::from_be_bytes(woff.get(at..at + 2).ok_or_else(|| bad("truncated WOFF"))?.try_into().unwrap()))
    };
    let u32_at = |at: usize| -> MoryResult<u32> {
        Ok(u32::from_be_bytes(woff.get(at..at + 4).ok_or_else(|| bad("truncated WOFF"))?.try_into().unwrap()))
    };
    let flavor = u32_at(4)?;
    let count = usize::from(u16_at(12)?);
    if count == 0 || count > 1024 {
        return Err(bad("invalid WOFF table count"));
    }
    let mut tables = Vec::with_capacity(count);
    for i in 0..count {
        let at = 44 + 20 * i;
        let tag = woff.get(at..at + 4).ok_or_else(|| bad("truncated WOFF"))?;
        let (offset, comp, orig, sum) =
            (u32_at(at + 4)? as usize, u32_at(at + 8)? as usize, u32_at(at + 12)? as usize, u32_at(at + 16)?);
        let src = woff.get(offset..offset + comp).ok_or_else(|| bad("truncated WOFF table"))?;
        let bytes = if comp < orig {
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(src, orig)
                .map_err(|_| bad("invalid WOFF table data"))?
        } else {
            src.to_vec()
        };
        if bytes.len() != orig {
            return Err(bad("WOFF table size mismatch"));
        }
        tables.push((<[u8; 4]>::try_from(tag).unwrap(), sum, bytes));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&flavor.to_be_bytes());
    let n = count as u16;
    let entry = 15 - n.leading_zeros() as u16;
    let range = (1u16 << entry) * 16;
    for v in [n, range, entry, n * 16 - range] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut offset = 12 + 16 * count;
    for (tag, sum, bytes) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&sum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        offset += bytes.len().div_ceil(4) * 4;
    }
    for (_, _, bytes) in &tables {
        out.extend_from_slice(bytes);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_contours_keep_holes() {
        // An outer square and a smaller one inside it, drawn the other way.
        let outer = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let inner = vec![[25.0, 25.0], [25.0, 75.0], [75.0, 75.0], [75.0, 25.0]];
        let poly = join(&[outer, inner]).unwrap();
        let stroke = Stroke { points: vec![], outline: poly, erase: false };
        let bitmap = super::super::raster::paint_strokes(&[stroke], 1.0).unwrap();
        assert!(bitmap.get(10, 10));
        assert!(!bitmap.get(50, 50), "the hole stays empty");
        assert!(bitmap.get(90, 50));
    }

    #[test]
    fn a_built_font_comes_back_as_a_project() {
        // A font made by Font Maker itself: one square "I" and an "O" with a hole.
        let mut p = Project::default();
        let square = |x0: f32, y0: f32, x1: f32, y1: f32, erase: bool| Stroke {
            points: vec![],
            outline: vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            erase,
        };
        p.glyphs.insert(
            "I".into(),
            Glyph { strokes: vec![square(0.0, 0.0, 100.0, 700.0, false)], ..Glyph::default() },
        );
        p.glyphs.insert(
            "O".into(),
            Glyph {
                strokes: vec![
                    square(0.0, 0.0, 500.0, 700.0, false),
                    square(150.0, 150.0, 350.0, 550.0, true),
                ],
                ..Glyph::default()
            },
        );
        p.name = "Round Trip".into();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.ttf");
        std::fs::write(&path, super::super::build_bytes(&p, super::super::Format::Ttf).unwrap()).unwrap();
        let back = import_font(&path, &["I".into(), "O".into(), "Z".into()]).unwrap();
        assert_eq!(back.name, "Round Trip");
        assert_eq!(back.glyphs.len(), 2, "Z is not in the font");
        let o = &back.glyphs["O"];
        assert_eq!(o.strokes.len(), 1);
        let bitmap = super::super::raster::paint_strokes(&o.strokes, 0.1).unwrap();
        let (lx, rx) = (o.left.unwrap() as f32, o.left.unwrap() as f32 + 500.0);
        assert!(bitmap.get(((lx + 50.0) * 0.1) as i32, 35), "the ring is filled");
        assert!(!bitmap.get(((lx + rx) * 0.05) as i32, 35), "the hole is empty");
        assert_eq!(back.spacing.space, p.spacing.space);
    }
}
