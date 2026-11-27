//! A layer style as the editor sends it (`LayerStyle` in
//! `src/tools/editor/core/layerstyle.ts`): the numbers of Photoshop's Layer
//! Style dialog in its own units (opacity 0..100, sizes in px, angles in
//! degrees …), turned here into the renderer's types.

use serde::{Deserialize, Serialize};

use super::{
    Advanced, Bevel, BevelContour, BevelStyle, BevelTechnique, BevelTexture, BlendMode, Color, Contour,
    CurvePoint, Effect, Effects, FxCommon, FxPaint, GlobalLight, Glow, GlowSource, GlowTechnique, Gradient,
    GradientStyle, Layer, Satin, Shadow, StrokeFx, StrokePosition,
};

/// The whole style of one layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleSpec {
    /// The master switch (the layer's fx eye).
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Blending Options › General: the layer's own mode and opacity (0..100).
    pub blend: String,
    #[serde(default = "hundred")]
    pub opacity: f32,
    /// Advanced Blending.
    #[serde(default = "hundred")]
    pub fill_opacity: f32,
    #[serde(default = "rgb_on")]
    pub channels: [bool; 3],
    pub blend_interior: bool,
    #[serde(default = "yes")]
    pub transparency_shapes: bool,
    /// Blend If: Gray, Red, Green, Blue; each `[this layer, underlying]`, each
    /// `[black low, black high, white low, white high]` on 0..=255.
    pub blend_if: Vec<[[u8; 4]; 2]>,
    /// The document's global light.
    pub light: LightSpec,
    /// First listed is on top, as in the dialog.
    pub effects: Vec<EffectSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LightSpec {
    pub angle: f32,
    pub altitude: f32,
}

impl Default for LightSpec {
    fn default() -> Self {
        LightSpec { angle: 120.0, altitude: 30.0 }
    }
}

fn yes() -> bool {
    true
}
fn hundred() -> f32 {
    100.0
}
fn rgb_on() -> [bool; 3] {
    [true; 3]
}

/// A contour: a built-in curve's points (the editor keeps the presets) or an edited one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContourSpec {
    pub name: String,
    /// `[input, output]`, both 0..=1.
    pub points: Vec<[f32; 2]>,
    pub corners: Vec<bool>,
}

impl ContourSpec {
    fn contour(&self) -> Contour {
        let linear = self.points.len() < 2 || self.points == [[0.0, 0.0], [1.0, 1.0]];
        if linear {
            return Contour::Linear;
        }
        Contour::Custom {
            name: self.name.clone(),
            points: self
                .points
                .iter()
                .take(64)
                .map(|p| CurvePoint { input: p[0].clamp(0.0, 1.0), output: p[1].clamp(0.0, 1.0) })
                .collect(),
            corners: self.corners.iter().copied().take(64).collect(),
        }
    }
}

/// A gradient as the editor keeps it (`Gradient` in `core/gradient.ts`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GradientSpec {
    pub color_stops: Vec<StopSpec>,
    pub opacity_stops: Vec<OpacityStopSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StopSpec {
    pub position: f32,
    /// RGB bytes.
    pub color: [u8; 3],
    pub midpoint: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OpacityStopSpec {
    pub position: f32,
    pub alpha: f32,
    pub midpoint: Option<f32>,
}

/// The midpoint bias of `core/gradient.ts`: the segment's 50 % falls at `midpoint`.
fn bias(t: f32, midpoint: f32) -> f32 {
    let m = midpoint.clamp(0.0001, 0.9999);
    if (m - 0.5).abs() < 1e-9 {
        t
    } else {
        t.clamp(0.0, 1.0).powf(0.5f32.ln() / m.ln())
    }
}

fn sorted<T: Copy>(stops: &[T], pos: impl Fn(&T) -> f32) -> Vec<T> {
    let mut s: Vec<T> = stops.to_vec();
    s.sort_by(|a, b| pos(a).total_cmp(&pos(b)));
    // The last stop at a shared position wins.
    let mut out: Vec<T> = Vec::new();
    for (i, x) in s.iter().enumerate() {
        if i + 1 < s.len() && pos(x) == pos(&s[i + 1]) {
            continue;
        }
        out.push(*x);
    }
    out
}

/// Colour stops and opacity stops, as the renderer's `Gradient` holds them.
type Stops = (Vec<(f32, Color)>, Vec<(f32, f32)>);

impl GradientSpec {
    /// The gradient sampled into 256 straight stops, so the midpoints come out as the editor
    /// draws them (the renderer mixes stops linearly).
    fn stops(&self) -> Stops {
        let colors = sorted(&self.color_stops, |s| s.position);
        let alphas = sorted(&self.opacity_stops, |s| s.position);
        let color_at = |t: f32| -> [f32; 3] {
            let unit = |c: [u8; 3]| c.map(|v| f32::from(v) / 255.0);
            let Some(first) = colors.first() else { return [0.0; 3] };
            if t <= first.position {
                return unit(first.color);
            }
            for w in colors.windows(2) {
                let (a, b) = (w[0], w[1]);
                if t <= b.position {
                    let u = bias(
                        if b.position <= a.position {
                            1.0
                        } else {
                            (t - a.position) / (b.position - a.position)
                        },
                        a.midpoint.unwrap_or(0.5),
                    );
                    let (ca, cb) = (unit(a.color), unit(b.color));
                    return std::array::from_fn(|i| ca[i] + (cb[i] - ca[i]) * u);
                }
            }
            unit(colors[colors.len() - 1].color)
        };
        let alpha_at = |t: f32| -> f32 {
            let Some(first) = alphas.first() else { return 1.0 };
            if t <= first.position {
                return first.alpha.clamp(0.0, 1.0);
            }
            for w in alphas.windows(2) {
                let (a, b) = (w[0], w[1]);
                if t <= b.position {
                    let u = bias(
                        if b.position <= a.position {
                            1.0
                        } else {
                            (t - a.position) / (b.position - a.position)
                        },
                        a.midpoint.unwrap_or(0.5),
                    );
                    return (a.alpha + (b.alpha - a.alpha) * u).clamp(0.0, 1.0);
                }
            }
            alphas[alphas.len() - 1].alpha.clamp(0.0, 1.0)
        };
        let n = 256;
        let t = |i: usize| i as f32 / (n - 1) as f32;
        let color = (0..n).map(|i| (t(i), Color { c: color_at(t(i)) })).collect();
        let alpha =
            if alphas.is_empty() { Vec::new() } else { (0..n).map(|i| (t(i), alpha_at(t(i)))).collect() };
        (color, alpha)
    }
}

fn style_of(name: &str) -> GradientStyle {
    match name {
        "radial" => GradientStyle::Radial,
        "angle" => GradientStyle::Angle,
        "reflected" => GradientStyle::Reflected,
        "diamond" => GradientStyle::Diamond,
        _ => GradientStyle::Linear,
    }
}

/// A gradient fill of an overlay, a glow or a stroke.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GradientFillSpec {
    pub gradient: GradientSpec,
    pub style: String,
    pub angle: f32,
    /// 10..150 %.
    pub scale: f32,
    pub reverse: bool,
    /// Align with Layer.
    pub align: bool,
}

impl Default for GradientFillSpec {
    fn default() -> Self {
        GradientFillSpec {
            gradient: GradientSpec::default(),
            style: "linear".into(),
            angle: 90.0,
            scale: 100.0,
            reverse: false,
            align: true,
        }
    }
}

impl GradientFillSpec {
    fn gradient(&self) -> Gradient {
        let (stops, opacity_stops) = self.gradient.stops();
        Gradient {
            stops,
            opacity_stops,
            style: style_of(&self.style),
            angle: self.angle,
            scale: (self.scale / 100.0).clamp(0.01, 10.0),
            reverse: self.reverse,
            align: self.align,
            offset: (0.0, 0.0),
        }
    }
}

/// What an effect paints with: `color`, `gradient` or `pattern` (Fill Type).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PaintSpec {
    pub fill: String,
    pub color: String,
    pub gradient: GradientFillSpec,
    pub pattern: String,
    /// Pattern scale, 1..1000 %.
    pub pattern_scale: Option<f32>,
}

impl PaintSpec {
    fn paint(&self) -> FxPaint {
        match self.fill.as_str() {
            "gradient" => FxPaint::Gradient(self.gradient.gradient()),
            "pattern" => FxPaint::Pattern {
                name: String::new(),
                id: self.pattern.clone(),
                scale: pct(self.pattern_scale.unwrap_or(100.0)).clamp(0.01, 10.0),
            },
            _ => FxPaint::Color(color(&self.color)),
        }
    }
}

/// `#rrggbb` (or `#rgb`) as a colour; black when it does not parse.
fn color(hex: &str) -> Color {
    let h = hex.trim_start_matches('#');
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    let rgb = match h.len() {
        6 => (|| Some([byte(&h[0..2])?, byte(&h[2..4])?, byte(&h[4..6])?]))(),
        3 => (|| Some([byte(&h[0..1])? * 17, byte(&h[1..2])? * 17, byte(&h[2..3])? * 17]))(),
        _ => None,
    };
    Color { c: rgb.unwrap_or([0, 0, 0]).map(|v| f32::from(v) / 255.0) }
}

fn pct(v: f32) -> f32 {
    if v.is_finite() {
        v / 100.0
    } else {
        0.0
    }
}

fn px(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 250.0)
    } else {
        0.0
    }
}

/// The parts every effect has: on, mode, opacity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CommonSpec {
    pub enabled: bool,
    pub blend: String,
    /// 0..100.
    pub opacity: f32,
}

impl Default for CommonSpec {
    fn default() -> Self {
        CommonSpec { enabled: true, blend: "normal".into(), opacity: 100.0 }
    }
}

impl CommonSpec {
    fn common(&self) -> FxCommon {
        FxCommon {
            enabled: self.enabled,
            blend: BlendMode::named(&self.blend),
            opacity: pct(self.opacity).clamp(0.0, 1.0),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShadowSpec {
    #[serde(flatten)]
    pub common: CommonSpec,
    pub color: String,
    pub angle: f32,
    pub use_global_light: bool,
    pub distance: f32,
    /// Spread (drop) or choke (inner), 0..100.
    pub spread: f32,
    pub size: f32,
    pub contour: ContourSpec,
    pub anti_alias: bool,
    /// 0..100.
    pub noise: f32,
    pub knocks_out: bool,
}

impl ShadowSpec {
    fn shadow(&self) -> Shadow {
        Shadow {
            common: self.common.common(),
            color: color(&self.color),
            angle: self.angle,
            use_global_light: self.use_global_light,
            distance: self.distance.clamp(0.0, 30000.0),
            spread: pct(self.spread).clamp(0.0, 1.0),
            size: px(self.size),
            contour: self.contour.contour(),
            anti_alias: self.anti_alias,
            noise: pct(self.noise).clamp(0.0, 1.0),
            knocks_out: self.knocks_out,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GlowSpec {
    #[serde(flatten)]
    pub common: CommonSpec,
    #[serde(flatten)]
    pub paint: PaintSpec,
    /// `softer` or `precise`.
    pub technique: String,
    /// Inner glow: `edge` or `center`.
    pub source: String,
    /// Spread (outer) or choke (inner), 0..100.
    pub spread: f32,
    pub size: f32,
    pub contour: ContourSpec,
    pub anti_alias: bool,
    /// 1..100.
    pub range: f32,
    /// 0..100.
    pub jitter: f32,
    pub noise: f32,
}

impl GlowSpec {
    fn glow(&self) -> Glow {
        Glow {
            common: self.common.common(),
            paint: self.paint.paint(),
            technique: if self.technique == "precise" {
                GlowTechnique::Precise
            } else {
                GlowTechnique::Softer
            },
            spread: pct(self.spread).clamp(0.0, 1.0),
            size: px(self.size),
            contour: self.contour.contour(),
            anti_alias: self.anti_alias,
            range: pct(self.range).clamp(0.01, 1.0),
            jitter: pct(self.jitter).clamp(0.0, 1.0),
            noise: pct(self.noise).clamp(0.0, 1.0),
            source: if self.source == "center" { GlowSource::Center } else { GlowSource::Edge },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StrokeSpec {
    #[serde(flatten)]
    pub common: CommonSpec,
    #[serde(flatten)]
    pub paint: PaintSpec,
    pub size: f32,
    /// `outside`, `inside` or `center`.
    pub position: String,
    pub overprint: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SatinSpec {
    #[serde(flatten)]
    pub common: CommonSpec,
    pub color: String,
    pub angle: f32,
    pub distance: f32,
    pub size: f32,
    pub contour: ContourSpec,
    pub anti_alias: bool,
    pub invert: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BevelSpec {
    pub enabled: bool,
    /// `outer`, `inner`, `emboss`, `pillow` or `stroke`.
    pub style: String,
    /// `smooth`, `chiselHard` or `chiselSoft`.
    pub technique: String,
    /// 1..1000 %.
    pub depth: f32,
    /// `up` or `down`.
    pub direction: String,
    pub size: f32,
    pub soften: f32,
    pub angle: f32,
    pub altitude: f32,
    pub use_global_light: bool,
    pub gloss_contour: ContourSpec,
    pub gloss_anti_alias: bool,
    pub highlight_blend: String,
    pub highlight_color: String,
    pub highlight_opacity: f32,
    pub shadow_blend: String,
    pub shadow_color: String,
    pub shadow_opacity: f32,
    /// The Contour sub-effect.
    pub contour_on: bool,
    pub contour: ContourSpec,
    pub contour_anti_alias: bool,
    /// 1..100.
    pub contour_range: f32,
    /// The Texture sub-effect.
    pub texture_on: bool,
    pub texture: String,
    /// 1..1000 %.
    pub texture_scale: f32,
    /// -1000..1000 %.
    pub texture_depth: f32,
    pub texture_invert: bool,
    pub texture_link: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EffectSpec {
    DropShadow(ShadowSpec),
    InnerShadow(ShadowSpec),
    OuterGlow(GlowSpec),
    InnerGlow(GlowSpec),
    Stroke(StrokeSpec),
    #[serde(rename_all = "camelCase")]
    ColorOverlay {
        #[serde(flatten)]
        common: CommonSpec,
        #[serde(default)]
        color: String,
    },
    #[serde(rename_all = "camelCase")]
    GradientOverlay {
        #[serde(flatten)]
        common: CommonSpec,
        #[serde(flatten)]
        fill: GradientFillSpec,
    },
    #[serde(rename_all = "camelCase")]
    PatternOverlay {
        #[serde(flatten)]
        common: CommonSpec,
        #[serde(default)]
        pattern: String,
        /// 1..1000 %.
        #[serde(default = "hundred")]
        scale: f32,
        #[serde(default)]
        angle: f32,
        #[serde(default = "yes")]
        link: bool,
    },
    Satin(SatinSpec),
    BevelEmboss(BevelSpec),
}

impl EffectSpec {
    pub fn effect(&self) -> Effect {
        match self {
            EffectSpec::DropShadow(s) => Effect::DropShadow(s.shadow()),
            EffectSpec::InnerShadow(s) => Effect::InnerShadow(s.shadow()),
            EffectSpec::OuterGlow(g) => Effect::OuterGlow(g.glow()),
            EffectSpec::InnerGlow(g) => Effect::InnerGlow(g.glow()),
            EffectSpec::Stroke(s) => Effect::Stroke(StrokeFx {
                common: s.common.common(),
                size: px(s.size),
                position: match s.position.as_str() {
                    "inside" => StrokePosition::Inside,
                    "center" => StrokePosition::Center,
                    _ => StrokePosition::Outside,
                },
                paint: s.paint.paint(),
                overprint: s.overprint,
            }),
            EffectSpec::ColorOverlay { common, color: c } => {
                Effect::ColorOverlay { common: common.common(), color: color(c) }
            }
            EffectSpec::GradientOverlay { common, fill } => {
                Effect::GradientOverlay { common: common.common(), gradient: fill.gradient() }
            }
            EffectSpec::PatternOverlay { common, pattern, scale, angle, link } => Effect::PatternOverlay {
                common: common.common(),
                name: String::new(),
                id: pattern.clone(),
                scale: pct(*scale).clamp(0.01, 10.0),
                angle: *angle,
                link: *link,
                phase: (0.0, 0.0),
            },
            EffectSpec::Satin(s) => Effect::Satin(Satin {
                common: s.common.common(),
                color: color(&s.color),
                angle: s.angle,
                distance: px(s.distance),
                size: px(s.size),
                contour: s.contour.contour(),
                anti_alias: s.anti_alias,
                invert: s.invert,
            }),
            EffectSpec::BevelEmboss(b) => Effect::BevelEmboss(Bevel {
                enabled: b.enabled,
                style: match b.style.as_str() {
                    "outer" => BevelStyle::OuterBevel,
                    "emboss" => BevelStyle::Emboss,
                    "pillow" => BevelStyle::PillowEmboss,
                    "stroke" => BevelStyle::StrokeEmboss,
                    _ => BevelStyle::InnerBevel,
                },
                technique: match b.technique.as_str() {
                    "chiselHard" => BevelTechnique::ChiselHard,
                    "chiselSoft" => BevelTechnique::ChiselSoft,
                    _ => BevelTechnique::Smooth,
                },
                depth: pct(b.depth).clamp(0.01, 10.0),
                up: b.direction != "down",
                size: px(b.size),
                soften: b.soften.clamp(0.0, 16.0),
                angle: b.angle,
                altitude: b.altitude.clamp(0.0, 90.0),
                use_global_light: b.use_global_light,
                gloss_contour: b.gloss_contour.contour(),
                gloss_anti_alias: b.gloss_anti_alias,
                highlight: FxCommon {
                    enabled: true,
                    blend: BlendMode::named(&b.highlight_blend),
                    opacity: pct(b.highlight_opacity).clamp(0.0, 1.0),
                },
                highlight_color: color(&b.highlight_color),
                shadow: FxCommon {
                    enabled: true,
                    blend: BlendMode::named(&b.shadow_blend),
                    opacity: pct(b.shadow_opacity).clamp(0.0, 1.0),
                },
                shadow_color: color(&b.shadow_color),
                contour: b.contour_on.then(|| BevelContour {
                    contour: b.contour.contour(),
                    range: pct(b.contour_range).clamp(0.01, 1.0),
                    anti_alias: b.contour_anti_alias,
                }),
                texture: b.texture_on.then(|| BevelTexture {
                    name: String::new(),
                    id: b.texture.clone(),
                    scale: pct(b.texture_scale).clamp(0.01, 10.0),
                    depth: pct(b.texture_depth).clamp(-10.0, 10.0),
                    invert: b.texture_invert,
                    link: b.texture_link,
                    phase: (0.0, 0.0),
                }),
            }),
        }
    }
}

impl StyleSpec {
    /// The renderer's layer: mode, opacities, advanced options and effects.
    pub fn layer(&self) -> Layer {
        Layer {
            blend: BlendMode::named(&self.blend),
            opacity: pct(self.opacity).clamp(0.0, 1.0),
            fill_opacity: pct(self.fill_opacity).clamp(0.0, 1.0),
            advanced: Advanced {
                blend_interior: self.blend_interior,
                transparency_shapes: self.transparency_shapes,
            },
            effects: Effects {
                enabled: self.enabled,
                items: self.effects.iter().map(EffectSpec::effect).collect(),
                reference: None,
            },
        }
    }

    pub fn light(&self) -> GlobalLight {
        GlobalLight { angle: self.light.angle, altitude: self.light.altitude.clamp(0.0, 90.0) }
    }

    /// The pattern ids the style paints with (overlays, strokes, glows, bevel textures).
    /// The style for the picture drawn `s` times its size: a preview at the screen's resolution
    /// while the Layer Style dialog moves a slider (3.3.1). Every length in pixels and every
    /// pattern scale follows `s`; percentages, angles and colours stay.
    pub fn scaled(&self, s: f32) -> StyleSpec {
        let mut out = self.clone();
        if !(s.is_finite() && s > 0.0) || (s - 1.0).abs() < 1e-6 {
            return out;
        }
        let paint = |p: &mut PaintSpec| p.pattern_scale = Some(p.pattern_scale.unwrap_or(100.0) * s);
        for e in &mut out.effects {
            match e {
                EffectSpec::DropShadow(sh) | EffectSpec::InnerShadow(sh) => {
                    sh.distance *= s;
                    sh.size *= s;
                }
                EffectSpec::OuterGlow(g) | EffectSpec::InnerGlow(g) => {
                    g.size *= s;
                    paint(&mut g.paint);
                }
                EffectSpec::Stroke(st) => {
                    st.size *= s;
                    paint(&mut st.paint);
                }
                EffectSpec::Satin(sa) => {
                    sa.distance *= s;
                    sa.size *= s;
                }
                EffectSpec::PatternOverlay { scale, .. } => *scale *= s,
                EffectSpec::BevelEmboss(b) => {
                    b.size *= s;
                    b.soften *= s;
                    b.texture_scale *= s;
                }
                EffectSpec::ColorOverlay { .. } | EffectSpec::GradientOverlay { .. } => {}
            }
        }
        out
    }

    pub fn pattern_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut add = |id: &str| {
            if !id.is_empty() && !out.iter().any(|o: &String| o == id) {
                out.push(id.to_string());
            }
        };
        for e in &self.effects {
            match e {
                EffectSpec::PatternOverlay { pattern, .. } => add(pattern),
                EffectSpec::Stroke(s) if s.paint.fill == "pattern" => add(&s.paint.pattern),
                EffectSpec::OuterGlow(g) | EffectSpec::InnerGlow(g) if g.paint.fill == "pattern" => {
                    add(&g.paint.pattern)
                }
                EffectSpec::BevelEmboss(b) if b.texture_on => add(&b.texture),
                _ => {}
            }
        }
        out
    }
}
