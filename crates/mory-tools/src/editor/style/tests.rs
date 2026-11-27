//! The editor's entry on simple shapes: where each effect lands and what it does.

use super::{render, Pattern, RenderInput, StyleSpec};

const W: u32 = 60;

/// A 60 × 60 region at the origin: a transparent backdrop and a 20 × 20 square of `color` at 20, 20.
fn square(color: [u8; 4]) -> (Vec<u8>, Vec<u8>) {
    let backdrop = vec![0u8; (W * W * 4) as usize];
    let mut layer = vec![0u8; (W * W * 4) as usize];
    for y in 20..40 {
        for x in 20..40 {
            let i = ((y * W + x) * 4) as usize;
            layer[i..i + 4].copy_from_slice(&color);
        }
    }
    (backdrop, layer)
}

fn style(json: &str) -> StyleSpec {
    serde_json::from_str(json).expect("style json")
}

fn run(backdrop: &[u8], layer: &[u8], spec: &StyleSpec, patterns: &[Pattern]) -> Vec<u8> {
    render(&RenderInput {
        origin: (0, 0),
        width: W,
        height: W,
        backdrop,
        layer,
        bounds: (20, 20, 40, 40),
        style: spec,
        patterns,
    })
}

fn px(out: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [out[i], out[i + 1], out[i + 2], out[i + 3]]
}

#[test]
fn no_effects_draws_the_layer_at_fill_and_opacity() {
    let (b, l) = square([255, 0, 0, 255]);
    let out = run(&b, &l, &style(r#"{"opacity": 50}"#), &[]);
    assert_eq!(px(&out, 30, 30), [255, 0, 0, 128]);
    assert_eq!(px(&out, 10, 10)[3], 0);
}

#[test]
fn drop_shadow_falls_away_from_the_light() {
    let (b, l) = square([255, 255, 255, 255]);
    let spec = style(
        r##"{"effects": [{"kind": "dropShadow", "blend": "multiply", "opacity": 75, "color": "#000000",
            "angle": 120, "useGlobalLight": false, "distance": 5, "spread": 0, "size": 0, "knocksOut": true}]}"##,
    );
    let out = run(&b, &l, &spec, &[]);
    // Light from the upper left: the shadow shows below and right of the square, not above it.
    let below = px(&out, 30, 42);
    assert!(below[3] > 150 && below[0] < 20, "{below:?}");
    assert_eq!(px(&out, 30, 17)[3], 0);
    // The square itself stays white.
    assert_eq!(px(&out, 30, 30), [255, 255, 255, 255]);
}

#[test]
fn outside_stroke_has_its_width() {
    let (b, l) = square([255, 255, 255, 255]);
    let spec = style(
        r##"{"effects": [{"kind": "stroke", "size": 3, "position": "outside", "fill": "color", "color": "#ff0000"}]}"##,
    );
    let out = run(&b, &l, &spec, &[]);
    assert_eq!(px(&out, 18, 30), [255, 0, 0, 255]);
    assert_eq!(px(&out, 15, 30)[3], 0);
    assert_eq!(px(&out, 30, 30), [255, 255, 255, 255]);
}

#[test]
fn color_overlay_recolours_the_layer() {
    let (b, l) = square([255, 255, 255, 255]);
    let spec = style(r##"{"effects": [{"kind": "colorOverlay", "color": "#00ff00", "opacity": 100}]}"##);
    let out = run(&b, &l, &spec, &[]);
    assert_eq!(px(&out, 30, 30), [0, 255, 0, 255]);
    assert_eq!(px(&out, 10, 10)[3], 0);
}

#[test]
fn fill_zero_keeps_the_effects_only() {
    let (b, l) = square([255, 255, 255, 255]);
    let spec = style(
        r##"{"fillOpacity": 0, "effects": [{"kind": "stroke", "size": 2, "position": "inside", "fill": "color", "color": "#0000ff"}]}"##,
    );
    let out = run(&b, &l, &spec, &[]);
    assert_eq!(px(&out, 30, 30)[3], 0);
    assert_eq!(px(&out, 20, 30), [0, 0, 255, 255]);
}

#[test]
fn hidden_master_switch_draws_the_plain_layer() {
    let (b, l) = square([255, 255, 255, 255]);
    let spec = style(r##"{"enabled": false, "effects": [{"kind": "colorOverlay", "color": "#00ff00"}]}"##);
    assert_eq!(px(&run(&b, &l, &spec, &[]), 30, 30), [255, 255, 255, 255]);
}

#[test]
fn blend_if_hides_dark_pixels_of_the_layer() {
    let (b, mut l) = square([200, 200, 200, 255]);
    // The left half of the square dark.
    for y in 20..40 {
        for x in 20..30 {
            let i = ((y * W + x) * 4) as usize;
            l[i..i + 3].copy_from_slice(&[20, 20, 20]);
        }
    }
    let spec = style(r#"{"blendIf": [[[128, 128, 255, 255], [0, 0, 255, 255]]]}"#);
    let out = run(&b, &l, &spec, &[]);
    assert_eq!(px(&out, 25, 30)[3], 0);
    assert_eq!(px(&out, 35, 30), [200, 200, 200, 255]);
}

#[test]
fn inner_bevel_lights_the_top_left_edge() {
    let (b, l) = square([128, 128, 128, 255]);
    let spec = style(
        r##"{"effects": [{"kind": "bevelEmboss", "enabled": true, "style": "inner", "technique": "smooth", "depth": 100,
            "direction": "up", "size": 5, "soften": 0, "angle": 120, "altitude": 30, "useGlobalLight": false,
            "highlightBlend": "screen", "highlightColor": "#ffffff", "highlightOpacity": 75,
            "shadowBlend": "multiply", "shadowColor": "#000000", "shadowOpacity": 75}]}"##,
    );
    let out = run(&b, &l, &spec, &[]);
    let lit = px(&out, 21, 21)[0];
    let dark = px(&out, 38, 38)[0];
    assert!(lit > 150 && dark < 100, "lit {lit}, dark {dark}");
    assert_eq!(px(&out, 30, 30)[0], 128);
}

#[test]
fn pattern_overlay_tiles_the_pattern() {
    let (b, l) = square([255, 255, 255, 255]);
    // A 2 × 1 pattern: red, blue.
    let pattern = Pattern {
        id: "two".into(),
        name: "two".into(),
        w: 2,
        h: 1,
        px: vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]],
    };
    let spec = style(
        r##"{"effects": [{"kind": "patternOverlay", "pattern": "two", "scale": 100, "link": false}]}"##,
    );
    let out = run(&b, &l, &spec, &[pattern]);
    assert_eq!(px(&out, 30, 30), [255, 0, 0, 255]);
    assert_eq!(px(&out, 31, 30), [0, 0, 255, 255]);
}

#[test]
fn the_editor_json_round_trips() {
    let json = r##"{"enabled": true, "blend": "multiply", "opacity": 80, "fillOpacity": 60, "channels": [true, false, true],
        "light": {"angle": 90, "altitude": 45},
        "effects": [{"kind": "gradientOverlay", "blend": "normal", "opacity": 100, "style": "radial", "angle": 0, "scale": 100,
            "gradient": {"colorStops": [{"position": 0, "color": [0, 0, 0]}, {"position": 1, "color": [255, 255, 255], "midpoint": 0.3}],
            "opacityStops": []}},
            {"kind": "outerGlow", "fill": "gradient", "technique": "precise", "size": 7}]}"##;
    let spec: StyleSpec = serde_json::from_str(json).unwrap();
    assert_eq!(spec.effects.len(), 2);
    let back: StyleSpec = serde_json::from_str(&serde_json::to_string(&spec).unwrap()).unwrap();
    assert_eq!(back, spec);
    let layer = spec.layer();
    assert!((layer.fill_opacity - 0.6).abs() < 1e-6);
    assert_eq!(layer.effects.items.len(), 2);
}

/// A 24 × 12 bar at 18, 24: no symmetry a turn of the light could hide.
fn bar() -> (Vec<u8>, Vec<u8>) {
    let backdrop = vec![255u8; (W * W * 4) as usize];
    let mut layer = vec![0u8; (W * W * 4) as usize];
    for y in 24..36 {
        for x in 18..42 {
            let i = ((y * W + x) * 4) as usize;
            layer[i..i + 4].copy_from_slice(&[160, 160, 160, 255]);
        }
    }
    (backdrop, layer)
}

/// Every angle dial of the Layer Style dialog changes the picture (author, 3.3.0: "в туле satin
/// угол вообще ничего не делает"): each effect with an angle, drawn at two angles.
#[test]
fn every_angle_dial_moves_its_effect() {
    let (b, l) = bar();
    let stripes = Pattern {
        id: "stripes".into(),
        name: "stripes".into(),
        w: 2,
        h: 1,
        px: vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]],
    };
    let grad = r#""gradient": {"colorStops": [{"position": 0, "color": [0, 0, 0]}, {"position": 1, "color": [255, 255, 255]}], "opacityStops": [{"position": 0, "alpha": 1}, {"position": 1, "alpha": 1}]}"#;
    let gaussian = r#""contour": {"name": "Gaussian", "points": [[0, 0], [0.117, 0.023], [0.305, 0.234], [0.523, 0.688], [0.805, 0.953], [1, 1]]}"#;
    let effects = [
        format!(r##"{{"kind": "satin", "blend": "multiply", "opacity": 50, "color": "#000000", "distance": 11, "size": 14, {gaussian}, "antiAlias": true, "invert": true, "angle": ANGLE}}"##),
        r##"{"kind": "satin", "blend": "multiply", "opacity": 100, "color": "#000000", "distance": 4, "size": 2, "invert": false, "angle": ANGLE}"##.to_string(),
        r##"{"kind": "dropShadow", "blend": "multiply", "opacity": 75, "color": "#000000", "useGlobalLight": false, "distance": 5, "size": 3, "angle": ANGLE}"##.to_string(),
        r##"{"kind": "innerShadow", "blend": "multiply", "opacity": 75, "color": "#000000", "useGlobalLight": false, "distance": 4, "size": 2, "angle": ANGLE}"##.to_string(),
        r##"{"kind": "bevelEmboss", "enabled": true, "style": "inner", "technique": "smooth", "depth": 100, "direction": "up", "size": 5, "soften": 0, "altitude": 30, "useGlobalLight": false, "highlightBlend": "screen", "highlightColor": "#ffffff", "highlightOpacity": 75, "shadowBlend": "multiply", "shadowColor": "#000000", "shadowOpacity": 75, "angle": ANGLE}"##.to_string(),
        format!(r#"{{"kind": "gradientOverlay", "blend": "normal", "opacity": 100, {grad}, "style": "linear", "scale": 100, "reverse": false, "align": true, "angle": ANGLE}}"#),
        format!(r##"{{"kind": "stroke", "blend": "normal", "opacity": 100, "size": 3, "position": "outside", "fill": "gradient", "gradient": {{{grad}, "style": "linear", "scale": 100, "reverse": false, "align": true, "angle": ANGLE}}}}"##),
        r#"{"kind": "patternOverlay", "blend": "normal", "opacity": 100, "pattern": "stripes", "scale": 100, "link": false, "angle": ANGLE}"#.to_string(),
    ];
    for fx in &effects {
        let at = |angle: f32| {
            let spec = style(&format!(r#"{{"effects": [{}]}}"#, fx.replace("ANGLE", &angle.to_string())));
            run(&b, &l, &spec, std::slice::from_ref(&stripes))
        };
        for (a, b2) in [(19.0, -98.0), (0.0, 90.0), (45.0, -45.0)] {
            assert_ne!(at(a), at(b2), "{a}° and {b2}° draw the same: {fx}");
        }
    }
    // With Use Global Light the dial turns the document's light: shadows and the bevel follow it.
    for fx in &effects[2..5] {
        let lit = |angle: f32| {
            let one =
                fx.replace("\"useGlobalLight\": false", "\"useGlobalLight\": true").replace("ANGLE", "0");
            let spec =
                style(&format!(r#"{{"light": {{"angle": {angle}, "altitude": 30}}, "effects": [{one}]}}"#));
            run(&b, &l, &spec, &[])
        };
        assert_ne!(lit(120.0), lit(-60.0), "global light does not turn: {fx}");
    }
}

/// A preview drawn at half size with the style scaled to it (`StyleSpec::scaled`) looks like the
/// full-size picture shrunk: what the Layer Style dialog shows while a slider moves (3.3.1).
#[test]
fn a_half_size_preview_matches_the_full_picture_shrunk() {
    const F: u32 = 160;
    let shape = |w: u32, k: u32| {
        let mut layer = vec![0u8; (w * w * 4) as usize];
        for y in 40 / k..120 / k {
            for x in 30 / k..130 / k {
                let i = ((y * w + x) * 4) as usize;
                layer[i..i + 4].copy_from_slice(&[200, 120, 60, 255]);
            }
        }
        (vec![255u8; (w * w * 4) as usize], layer)
    };
    let draw = |w: u32, k: u32, spec: &StyleSpec| {
        let (b, l) = shape(w, k);
        render(&RenderInput {
            origin: (0, 0),
            width: w,
            height: w,
            backdrop: &b,
            layer: &l,
            bounds: (0, 0, 0, 0),
            style: spec,
            patterns: &[],
        })
    };
    let styles = [
        r##"{"effects": [{"kind": "dropShadow", "blend": "multiply", "opacity": 75, "color": "#000000", "useGlobalLight": false, "angle": 120, "distance": 10, "size": 12}]}"##,
        r##"{"effects": [{"kind": "innerShadow", "blend": "multiply", "opacity": 75, "color": "#000000", "useGlobalLight": false, "angle": 120, "distance": 8, "size": 10}]}"##,
        r##"{"effects": [{"kind": "bevelEmboss", "enabled": true, "style": "inner", "technique": "smooth", "depth": 300, "direction": "up", "size": 14, "soften": 4, "angle": 120, "altitude": 30, "useGlobalLight": false, "highlightBlend": "screen", "highlightColor": "#ffffff", "highlightOpacity": 75, "shadowBlend": "multiply", "shadowColor": "#000000", "shadowOpacity": 75}]}"##,
        r##"{"effects": [{"kind": "outerGlow", "blend": "normal", "opacity": 90, "fill": "color", "color": "#0080ff", "size": 16}]}"##,
        r##"{"effects": [{"kind": "satin", "blend": "multiply", "opacity": 60, "color": "#000000", "angle": 19, "distance": 12, "size": 14, "invert": true}]}"##,
        r##"{"effects": [{"kind": "stroke", "blend": "normal", "opacity": 100, "size": 6, "position": "outside", "fill": "color", "color": "#000000"}]}"##,
    ];
    for json in styles {
        let spec = style(json);
        let full = draw(F, 1, &spec);
        let half = draw(F / 2, 2, &spec.scaled(0.5));
        // The full picture shrunk by 2 × 2 averages, against the half-size preview.
        let (mut sum, mut worst, n) = (0.0f64, 0.0f64, (F / 2) * (F / 2) * 4);
        for y in 0..F / 2 {
            for x in 0..F / 2 {
                for c in 0..4usize {
                    let at = |xx: u32, yy: u32| f64::from(full[((yy * F + xx) * 4) as usize + c]);
                    let shrunk = (at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1))
                        / 4.0;
                    let d = (shrunk - f64::from(half[((y * F / 2 + x) * 4) as usize + c])).abs();
                    sum += d;
                    worst = worst.max(d);
                }
            }
        }
        let mean = sum / f64::from(n);
        eprintln!("{mean:.2} mean, {worst:.0} worst: {}", &json[16..40]);
        assert!(mean < 3.0, "the preview strays {mean:.2}/255 on average: {json}");
    }
}
