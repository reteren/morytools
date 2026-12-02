//! PLT / HPGL (plotter and cutter files) read into SVG. Inkscape 1.4.4 on
//! Windows ships its HPGL import without the `pyparsing` module it needs,
//! so reading is ours; writing PLT stays with Inkscape (`hpgl` export).
//!
//! The subset cutters and CAD exports use: `IN`, `SP` (pen → colour), `PU` /
//! `PD` with coordinate lists, `PA` / `PR` (absolute / relative). Plotter
//! units are 40 per millimetre; the Y axis points up, so it is flipped.

use std::fmt::Write as _;

use mory_core::{MoryError, MoryResult};

const UNITS_PER_MM: f64 = 40.0;
/// Pen colours, as a plotter's carousel: pen 1 black, 2 red, …
const PENS: &[&str] =
    &["#000000", "#000000", "#e00000", "#00a000", "#0000e0", "#c0c000", "#c000c0", "#00c0c0"];

struct Stroke {
    pen: usize,
    points: Vec<(f64, f64)>,
}

fn numbers(args: &str) -> Vec<f64> {
    args.split([',', ' ']).filter(|s| !s.trim().is_empty()).filter_map(|s| s.trim().parse().ok()).collect()
}

/// HPGL text → an SVG document; error when it draws nothing.
pub fn to_svg(text: &str) -> MoryResult<String> {
    let mut strokes: Vec<Stroke> = Vec::new();
    let (mut x, mut y) = (0.0f64, 0.0f64);
    let mut down = false;
    let mut relative = false;
    let mut pen = 1usize;
    for command in text.split([';', '\n', '\r']).map(str::trim).filter(|c| c.len() >= 2) {
        let (op, args) = command.split_at(2);
        let op = op.to_ascii_uppercase();
        let coords = numbers(args);
        match op.as_str() {
            "IN" => {
                (x, y, down, relative, pen) = (0.0, 0.0, false, false, 1);
            }
            "SP" => pen = coords.first().map_or(1, |p| *p as usize),
            "PA" => relative = false,
            "PR" => relative = true,
            "PU" => down = false,
            "PD" => down = true,
            _ => continue,
        }
        if !matches!(op.as_str(), "PU" | "PD" | "PA" | "PR") {
            continue;
        }
        for pair in coords.as_chunks::<2>().0 {
            let (nx, ny) = if relative { (x + pair[0], y + pair[1]) } else { (pair[0], pair[1]) };
            if down {
                let start_new =
                    strokes.last().is_none_or(|s| s.pen != pen || s.points.last() != Some(&(x, y)));
                if start_new {
                    strokes.push(Stroke { pen, points: vec![(x, y)] });
                }
                strokes.last_mut().expect("just pushed").points.push((nx, ny));
            }
            (x, y) = (nx, ny);
        }
    }
    strokes.retain(|s| s.points.len() > 1);
    if strokes.is_empty() {
        return Err(MoryError::Image("PLT: nothing is drawn in this file".into()));
    }
    let all = strokes.iter().flat_map(|s| s.points.iter());
    let (min_x, min_y, max_x, max_y) = all
        .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(a, b, c, d), (px, py)| {
            (a.min(*px), b.min(*py), c.max(*px), d.max(*py))
        });
    let margin = 2.0 * UNITS_PER_MM;
    let (w, h) = (max_x - min_x + 2.0 * margin, max_y - min_y + 2.0 * margin);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.2}mm\" height=\"{:.2}mm\" viewBox=\"0 0 {w:.0} {h:.0}\">\n",
        w / UNITS_PER_MM,
        h / UNITS_PER_MM,
    );
    for s in &strokes {
        let color = PENS.get(s.pen).copied().unwrap_or("#000000");
        let mut d = String::new();
        for (i, (px, py)) in s.points.iter().enumerate() {
            let (sx, sy) = (px - min_x + margin, max_y - py + margin);
            let _ = write!(d, "{}{sx:.1},{sy:.1}", if i == 0 { "M" } else { " L" });
        }
        let _ = writeln!(
            svg,
            "  <path d=\"{d}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{:.1}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
            0.35 * UNITS_PER_MM
        );
    }
    svg.push_str("</svg>\n");
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_with_absolute_and_relative_moves() {
        let svg =
            to_svg("IN;SP1;PU0,0;PD400,0,400,400;PR;PD-400,0,0,-400;PU;SP2;PA;PU800,0;PD800,400;").unwrap();
        // A 20 mm square and a red line, 2 mm margins: 24 x 14 mm.
        assert!(svg.contains("width=\"24.00mm\""), "{svg}");
        assert!(svg.contains("M80.0,480.0 L480.0,480.0 L480.0,80.0 L80.0,80.0 L80.0,480.0"), "{svg}");
        assert!(svg.contains("stroke=\"#e00000\""));
    }

    #[test]
    fn nothing_drawn_is_an_error() {
        assert!(to_svg("IN;PU100,100;").is_err());
    }

    #[test]
    fn inkscape_style_export() {
        let svg = to_svg("IN;PU;SP1;PU0,0;PD0,90;PU116,486;PD121,484,125,481,126,476;").unwrap();
        assert_eq!(svg.matches("<path").count(), 2);
    }
}
