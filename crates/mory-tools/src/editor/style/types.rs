//! Layer styles (effects): the renderer's data, as the ported code reads it.
//!
//! Adapted from PhotoCraft (https://github.com/storytold/photocraft,
//! `crates/doc/src/effects.rs`), MIT OR Apache-2.0, Copyright (c) 2026 ArtCraft
//! Team and the PhotoCraft contributors (D-057, D-093). Serde and the colour
//! modes are gone: the editor sends its own JSON (`super::wire`), always RGB.
//!
//! Angles are in degrees, counter-clockwise from 3 o'clock, and give the
//! direction the light comes *from* (Photoshop convention). Sizes and
//! distances are in pixels, opacities and percentages in `0..=1`.

use super::blend::BlendMode;

/// The range of a style's pattern scale as a fraction (1 = 100 %).
pub const PATTERN_SCALE_RANGE: (f32, f32) = (0.01, 10.0);

/// A colour, straight RGB `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub c: [f32; 3],
}

impl Color {
    pub const BLACK: Color = Color { c: [0.0; 3] };
    pub const WHITE: Color = Color { c: [1.0; 3] };
}

/// A point of a curve, `0..=1` both ways.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    pub input: f32,
    pub output: f32,
}

/// Gradient geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GradientStyle {
    #[default]
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

/// A gradient: colour stops plus transparency stops (both at `0..=1`).
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub stops: Vec<(f32, Color)>,
    /// Opacity stops; empty means fully opaque.
    pub opacity_stops: Vec<(f32, f32)>,
    pub style: GradientStyle,
    pub angle: f32,
    pub scale: f32,
    pub reverse: bool,
    /// Align the gradient with the layer bounds (else the canvas).
    pub align: bool,
    /// Centre offset as a fraction of the bounds.
    pub offset: (f32, f32),
}

impl Default for Gradient {
    fn default() -> Self {
        Gradient {
            stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
            opacity_stops: Vec::new(),
            style: GradientStyle::Linear,
            angle: 90.0,
            scale: 1.0,
            reverse: false,
            align: true,
            offset: (0.0, 0.0),
        }
    }
}

/// Effect contour (transfer curve applied to the effect's coverage).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Contour {
    #[default]
    Linear,
    /// Custom curve (input → output), both `0..=1`.
    Custom {
        name: String,
        points: Vec<CurvePoint>,
        /// Corner flags, parallel to `points`: the curve bends sharply there. Missing entries are smooth.
        corners: Vec<bool>,
    },
}

impl Contour {
    pub fn is_corner(&self, i: usize) -> bool {
        match self {
            Contour::Linear => false,
            Contour::Custom { corners, .. } => corners.get(i).copied().unwrap_or(false),
        }
    }
}

/// What an effect paints with.
#[derive(Clone, Debug, PartialEq)]
pub enum FxPaint {
    Color(Color),
    Gradient(Gradient),
    Pattern { name: String, id: String, scale: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FxCommon {
    pub enabled: bool,
    pub blend: BlendMode,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shadow {
    pub common: FxCommon,
    pub color: Color,
    pub angle: f32,
    pub use_global_light: bool,
    pub distance: f32,
    /// Spread (drop shadow) or choke (inner shadow), `0..=1`.
    pub spread: f32,
    pub size: f32,
    pub contour: Contour,
    pub anti_alias: bool,
    pub noise: f32,
    /// Layer Knocks Out Drop Shadow.
    pub knocks_out: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlowTechnique {
    #[default]
    Softer,
    Precise,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlowSource {
    Center,
    #[default]
    Edge,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Glow {
    pub common: FxCommon,
    pub paint: FxPaint,
    pub technique: GlowTechnique,
    /// Spread (outer) or choke (inner), `0..=1`.
    pub spread: f32,
    pub size: f32,
    pub contour: Contour,
    pub anti_alias: bool,
    pub range: f32,
    pub jitter: f32,
    pub noise: f32,
    /// Inner glow only.
    pub source: GlowSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokePosition {
    Outside,
    Inside,
    Center,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeFx {
    pub common: FxCommon,
    pub size: f32,
    pub position: StrokePosition,
    pub paint: FxPaint,
    pub overprint: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Satin {
    pub common: FxCommon,
    pub color: Color,
    pub angle: f32,
    pub distance: f32,
    pub size: f32,
    pub contour: Contour,
    pub anti_alias: bool,
    pub invert: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BevelStyle {
    OuterBevel,
    #[default]
    InnerBevel,
    Emboss,
    PillowEmboss,
    StrokeEmboss,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BevelTechnique {
    #[default]
    Smooth,
    ChiselHard,
    ChiselSoft,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bevel {
    pub enabled: bool,
    pub style: BevelStyle,
    pub technique: BevelTechnique,
    /// Depth, `0.01..=10` (1 = 100 %).
    pub depth: f32,
    /// Direction Up (else Down).
    pub up: bool,
    pub size: f32,
    pub soften: f32,
    pub angle: f32,
    pub altitude: f32,
    pub use_global_light: bool,
    pub gloss_contour: Contour,
    pub gloss_anti_alias: bool,
    pub highlight: FxCommon,
    pub highlight_color: Color,
    pub shadow: FxCommon,
    pub shadow_color: Color,
    /// The Contour sub-effect, when on.
    pub contour: Option<BevelContour>,
    /// The Texture sub-effect, when on.
    pub texture: Option<BevelTexture>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BevelContour {
    pub contour: Contour,
    /// Range, `0..=1`.
    pub range: f32,
    pub anti_alias: bool,
}

impl Default for BevelContour {
    fn default() -> Self {
        BevelContour { contour: Contour::Linear, range: 0.5, anti_alias: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BevelTexture {
    pub name: String,
    pub id: String,
    /// Scale as a fraction (1 = 100 %).
    pub scale: f32,
    /// Depth, `-10..=10` (1 = +100 %).
    pub depth: f32,
    pub invert: bool,
    pub link: bool,
    pub phase: (f32, f32),
}

/// One layer effect. Several instances of the same kind are allowed
/// (Photoshop's multiple strokes, shadows and overlays).
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    DropShadow(Shadow),
    InnerShadow(Shadow),
    OuterGlow(Glow),
    InnerGlow(Glow),
    Stroke(StrokeFx),
    ColorOverlay {
        common: FxCommon,
        color: Color,
    },
    GradientOverlay {
        common: FxCommon,
        gradient: Gradient,
    },
    PatternOverlay {
        common: FxCommon,
        name: String,
        id: String,
        scale: f32,
        /// Rotation in degrees (counter-clockwise).
        angle: f32,
        /// "Link with Layer": the pattern origin follows the layer (else the canvas).
        link: bool,
        /// Phase (origin offset) in pixels.
        phase: (f32, f32),
    },
    Satin(Satin),
    BevelEmboss(Bevel),
}

impl Effect {
    pub fn enabled(&self) -> bool {
        match self {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => s.common.enabled,
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.common.enabled,
            Effect::Stroke(s) => s.common.enabled,
            Effect::ColorOverlay { common, .. }
            | Effect::GradientOverlay { common, .. }
            | Effect::PatternOverlay { common, .. } => common.enabled,
            Effect::Satin(s) => s.common.enabled,
            Effect::BevelEmboss(b) => b.enabled,
        }
    }
}

/// Photoshop's global light: the angle and altitude effects share when they use it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlobalLight {
    pub angle: f32,
    pub altitude: f32,
}

impl Default for GlobalLight {
    fn default() -> Self {
        GlobalLight { angle: 120.0, altitude: 30.0 }
    }
}

/// A layer's effects: the list (first listed is on top) and the master switch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub enabled: bool,
    pub items: Vec<Effect>,
    /// The effects' reference point (linked patterns tile from it), document pixels.
    pub reference: Option<(f64, f64)>,
}

/// Blending Options › Advanced Blending.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advanced {
    /// Blend Interior Effects as Group.
    pub blend_interior: bool,
    /// Transparency Shapes Layer.
    pub transparency_shapes: bool,
}

impl Default for Advanced {
    fn default() -> Self {
        Advanced { blend_interior: false, transparency_shapes: true }
    }
}

/// What the renderer needs of a layer: its mode, opacities and effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub blend: BlendMode,
    /// Layer opacity, applies to the layer and its effects.
    pub opacity: f32,
    /// Fill opacity, applies to the layer's own pixels only.
    pub fill_opacity: f32,
    pub advanced: Advanced,
    pub effects: Effects,
}
