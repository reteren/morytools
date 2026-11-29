//! Font Maker (docs/tools/font-maker.md): glyphs drawn in the app become a
//! real font file.
//!
//! The frontend owns the drawing; what arrives here is the project: per
//! character, brush strokes in font units (1000 per em, y up) or, in pixel
//! mode, filled cells of a grid. Each glyph is painted into a bitmap
//! (`raster`), the bitmap's edges are traced into closed contours (`trace`),
//! and the contours are written as TrueType outlines (`sfnt`). Painting first
//! and tracing after means overlapping strokes, erasers and self-crossing
//! lines need no boolean operations on curves (D-073).

pub mod import;
pub mod install;
mod raster;
pub mod render;
mod sfnt;
mod trace;

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Mutex;

use mory_core::{MoryError, MoryResult};
use serde::{Deserialize, Serialize};

pub use trace::Point;

/// Font units per em. The frontend draws in the same units.
pub const UNITS_PER_EM: i32 = 1000;
/// Version of the `.moryfont` project format.
pub const PROJECT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Brush strokes, smooth outlines.
    #[default]
    Vector,
    /// Cells of a grid, square outlines.
    Pixel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Metrics {
    pub ascender: i32,
    pub descender: i32,
    pub cap_height: i32,
    pub x_height: i32,
}

impl Default for Metrics {
    fn default() -> Self {
        Metrics { ascender: 800, descender: -200, cap_height: 700, x_height: 500 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Spacing {
    /// Space left of the ink, unless the glyph sets its own.
    pub left: i32,
    pub right: i32,
    /// Advance of the space character.
    pub space: i32,
}

impl Default for Spacing {
    fn default() -> Self {
        Spacing { left: 50, right: 50, space: 300 }
    }
}

/// One stroke in font units: the brush's `points` `[x, y, radius]`, a chain
/// of discs joined by their hulls (2.9.8, again since 3.4.0), or a closed
/// `outline` filled non-zero (an imported font's glyph, a brush stroke of
/// 2.9.9–3.3.9). An eraser stroke clears what the strokes before it painted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Stroke {
    pub points: Vec<[f32; 3]>,
    pub outline: Vec<[f32; 2]>,
    pub erase: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Glyph {
    pub strokes: Vec<Stroke>,
    /// Pixel mode: filled cells `[column, row]`, row 0 on the baseline, up positive.
    pub cells: Vec<[i32; 2]>,
    /// Side bearings of this glyph; None takes the project's.
    pub left: Option<i32>,
    pub right: Option<i32>,
}

impl Glyph {
    fn is_empty(&self, mode: Mode) -> bool {
        match mode {
            Mode::Vector => {
                !self.strokes.iter().any(|s| !s.erase && (!s.points.is_empty() || s.outline.len() >= 3))
            }
            Mode::Pixel => self.cells.is_empty(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Project {
    pub version: u32,
    /// Font family name.
    pub name: String,
    pub mode: Mode,
    pub metrics: Metrics,
    /// Pixel mode: cells per em.
    pub grid: u32,
    pub spacing: Spacing,
    /// Character (one char as a string) → its drawing.
    pub glyphs: BTreeMap<String, Glyph>,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            version: PROJECT_VERSION,
            name: "My Font".into(),
            mode: Mode::Vector,
            metrics: Metrics::default(),
            grid: 16,
            spacing: Spacing::default(),
            glyphs: BTreeMap::new(),
        }
    }
}

/// A glyph ready for the font: contours in font units, shifted so the ink
/// starts at the left side bearing.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub contours: Vec<Vec<Point>>,
    pub advance: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    Ttf,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Ttf => "ttf",
        }
    }
}

/// Outlines of finished glyphs, by a hash of what drew them: the live preview
/// rebuilds the font after every stroke, and only the changed glyph is traced again.
static OUTLINES: Mutex<Option<HashMap<u64, Option<Outline>>>> = Mutex::new(None);

/// The glyph's outline, or None when nothing is drawn.
pub fn outline(project: &Project, glyph: &Glyph) -> Option<Outline> {
    if glyph.is_empty(project.mode) {
        return None;
    }
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(glyph).unwrap_or_default().hash(&mut h);
        (project.mode == Mode::Pixel).hash(&mut h);
        project.grid.hash(&mut h);
        project.spacing.left.hash(&mut h);
        project.spacing.right.hash(&mut h);
        h.finish()
    };
    if let Some(found) =
        OUTLINES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(&key)
    {
        return found.clone();
    }
    let made = make_outline(project, glyph);
    let mut cache = OUTLINES.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if cache.len() > 4096 {
        cache.clear();
    }
    cache.insert(key, made.clone());
    made
}

fn make_outline(project: &Project, glyph: &Glyph) -> Option<Outline> {
    let contours = match project.mode {
        Mode::Vector => {
            let bitmap = raster::paint_strokes(&glyph.strokes, raster::VECTOR_SCALE)?;
            trace::smooth(trace::trace(&bitmap), raster::VECTOR_SCALE)
        }
        Mode::Pixel => {
            let cell = UNITS_PER_EM as f32 / project.grid.clamp(4, 256) as f32;
            let bitmap = raster::paint_cells(&glyph.cells)?;
            trace::squares(trace::trace(&bitmap), cell)
        }
    };
    if contours.is_empty() {
        return None;
    }
    let (min_x, max_x) =
        contours.iter().flatten().fold((i32::MAX, i32::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
    let left = glyph.left.unwrap_or(project.spacing.left);
    let right = glyph.right.unwrap_or(project.spacing.right);
    let dx = left - min_x;
    let contours =
        contours.into_iter().map(|c| c.into_iter().map(|p| Point { x: p.x + dx, ..p }).collect()).collect();
    let advance = (max_x - min_x + left + right).clamp(1, u16::MAX as i32) as u16;
    Some(Outline { contours, advance })
}

/// Family name as written into the font: trimmed, never empty.
pub fn family_name(project: &Project) -> String {
    let name: String = project.name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if name.is_empty() {
        "My Font".into()
    } else {
        name.chars().take(63).collect()
    }
}

/// PostScript name: ASCII letters, digits and '-' only, as the spec requires.
pub fn postscript_name(project: &Project) -> String {
    let base: String =
        family_name(project).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let base = if base.is_empty() { "MyFont".to_string() } else { base };
    format!("{}-Regular", base.chars().take(50).collect::<String>())
}

/// The font as bytes.
pub fn build_bytes(project: &Project, format: Format) -> MoryResult<Vec<u8>> {
    let mut glyphs: Vec<(char, Outline)> = Vec::new();
    for (key, glyph) in &project.glyphs {
        let mut chars = key.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { continue };
        if c == ' ' || c == '\u{a0}' {
            continue;
        }
        if let Some(o) = outline(project, glyph) {
            glyphs.push((c, o));
        }
    }
    match format {
        Format::Ttf => Ok(sfnt::ttf(project, &glyphs)),
    }
}

/// Writes the font to `output`.
pub fn build(project: &Project, format: Format, output: &Path) -> MoryResult<()> {
    let bytes = build_bytes(project, format)?;
    std::fs::write(output, bytes)?;
    Ok(())
}

/// Reads a `.moryfont` project.
pub fn load_project(path: &Path) -> MoryResult<Project> {
    let text = std::fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(|e| MoryError::Other(format!("font project: {e}")))
}

/// Writes a `.moryfont` project, replacing the file only once it is complete.
pub fn save_project(path: &Path, project: &Project) -> MoryResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string(project).map_err(|e| MoryError::Other(e.to_string()))?;
    let tmp = path.with_extension("moryfont.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(points: &[[f32; 3]]) -> Stroke {
        Stroke { points: points.to_vec(), ..Stroke::default() }
    }

    pub(crate) fn sample_project() -> Project {
        let mut p = Project::default();
        // "I": one vertical bar.
        p.glyphs.insert(
            "I".into(),
            Glyph { strokes: vec![stroke(&[[300.0, 0.0, 40.0], [300.0, 700.0, 40.0]])], ..Glyph::default() },
        );
        // "O": a ring, which must trace into two contours.
        let ring: Vec<[f32; 3]> = (0..=48)
            .map(|i| {
                let a = i as f32 / 48.0 * std::f32::consts::TAU;
                [350.0 + 250.0 * a.cos(), 350.0 + 330.0 * a.sin(), 45.0]
            })
            .collect();
        p.glyphs.insert("O".into(), Glyph { strokes: vec![stroke(&ring)], ..Glyph::default() });
        p.glyphs.insert(
            "Ж".into(),
            Glyph { strokes: vec![stroke(&[[0.0, 0.0, 30.0], [600.0, 700.0, 30.0]])], ..Glyph::default() },
        );
        p
    }

    #[test]
    fn ring_traces_into_outer_and_hole_with_opposite_turns() {
        let p = sample_project();
        let o = outline(&p, &p.glyphs["O"]).unwrap();
        assert_eq!(o.contours.len(), 2);
        let areas: Vec<f64> = o.contours.iter().map(|c| trace::signed_area(c)).collect();
        assert!(areas[0].signum() != areas[1].signum(), "{areas:?}");
    }

    #[test]
    fn ink_starts_at_the_left_bearing() {
        let p = sample_project();
        let o = outline(&p, &p.glyphs["I"]).unwrap();
        let min_x = o.contours.iter().flatten().map(|pt| pt.x).min().unwrap();
        assert_eq!(min_x, p.spacing.left);
        // About 80 units of ink plus both bearings.
        assert!((170..=200).contains(&o.advance), "{}", o.advance);
    }

    #[test]
    fn eraser_and_empty_glyphs() {
        let mut p = Project::default();
        let erased = Glyph {
            strokes: vec![
                stroke(&[[0.0, 0.0, 40.0], [0.0, 500.0, 40.0]]),
                Stroke {
                    points: vec![[0.0, -100.0, 80.0], [0.0, 600.0, 80.0]],
                    erase: true,
                    ..Stroke::default()
                },
            ],
            ..Glyph::default()
        };
        assert_eq!(outline(&p, &erased), None);
        assert_eq!(outline(&p, &Glyph::default()), None);
        p.mode = Mode::Pixel;
        assert_eq!(outline(&p, &Glyph::default()), None);
    }

    #[test]
    fn outline_strokes_fill_like_brush_strokes() {
        let p = Project::default();
        // A 100 × 600 rectangle as a brush outline.
        let rect = Stroke {
            outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 600.0], [0.0, 600.0]],
            ..Stroke::default()
        };
        let o = outline(&p, &Glyph { strokes: vec![rect.clone()], ..Glyph::default() }).unwrap();
        assert_eq!(o.contours.len(), 1);
        assert!((195..=205).contains(&o.advance), "{}", o.advance);
        // An eraser outline cuts a hole through the middle.
        let hole = Stroke {
            outline: vec![[30.0, 200.0], [70.0, 200.0], [70.0, 400.0], [30.0, 400.0]],
            erase: true,
            ..Stroke::default()
        };
        let o = outline(&p, &Glyph { strokes: vec![rect, hole], ..Glyph::default() }).unwrap();
        assert_eq!(o.contours.len(), 2);
    }

    #[test]
    fn pixel_o_gives_two_square_contours() {
        let mut p = Project { mode: Mode::Pixel, grid: 10, ..Project::default() };
        let mut cells = Vec::new();
        for x in 0..3 {
            for y in 0..3 {
                if (x, y) != (1, 1) {
                    cells.push([x, y]);
                }
            }
        }
        p.glyphs.insert("o".into(), Glyph { cells, ..Glyph::default() });
        let o = outline(&p, &p.glyphs["o"]).unwrap();
        assert_eq!(o.contours.len(), 2);
        assert!(o.contours.iter().all(|c| c.len() == 4 && c.iter().all(|pt| pt.on)));
        assert_eq!(o.advance as i32, 300 + 100);
    }

    #[test]
    fn names_are_clean() {
        let p = Project { name: "  Моя рука 2!  ".into(), ..Project::default() };
        assert_eq!(family_name(&p), "Моя рука 2!");
        assert_eq!(postscript_name(&p), "2-Regular");
        assert_eq!(postscript_name(&Project { name: "".into(), ..Project::default() }), "MyFont-Regular");
    }

    #[test]
    fn project_round_trips_and_old_files_fill_defaults() {
        let p = sample_project();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.moryfont");
        save_project(&path, &p).unwrap();
        assert_eq!(load_project(&path).unwrap(), p);
        let partial: Project = serde_json::from_str(r#"{"name":"X","glyphs":{"a":{"strokes":[]}}}"#).unwrap();
        assert_eq!(partial.metrics, Metrics::default());
        assert_eq!(partial.mode, Mode::Vector);
    }
}
