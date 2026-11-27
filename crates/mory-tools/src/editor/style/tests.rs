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
