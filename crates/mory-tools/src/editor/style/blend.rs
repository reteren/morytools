//! Blend modes for layer effects: the editor's own formulas (`psd::blend`, the
//! same as `blend.ts` and its shader), mixed by the W3C compositing formula on
//! straight-alpha pixels, as PhotoCraft's `psblend::composite` does.

/// A blend mode by the editor's name (`multiply`, `color-dodge` …).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    #[default]
    Normal,
    Dissolve,
    /// Groups only; effects never use it.
    PassThrough,
    Other(&'static str),
}

impl BlendMode {
    /// The mode for an editor name; unknown names are Normal.
    pub fn named(name: &str) -> BlendMode {
        match name {
            "normal" | "" => BlendMode::Normal,
            "dissolve" => BlendMode::Dissolve,
            "pass-through" => BlendMode::PassThrough,
            other => crate::editor::psd::BLENDS
                .iter()
                .find(|(_, n)| *n == other)
                .map_or(BlendMode::Normal, |(_, n)| BlendMode::Other(n)),
        }
    }

    pub const MULTIPLY: BlendMode = BlendMode::Other("multiply");
    pub const SCREEN: BlendMode = BlendMode::Other("screen");
}

/// Straight-alpha `source` over straight-alpha `backdrop` in `mode`, at `opacity`.
#[inline]
pub fn composite(mode: BlendMode, backdrop: [f32; 4], source: [f32; 4], opacity: f32) -> [f32; 4] {
    let ab = backdrop[3];
    let as_ = source[3] * opacity;
    if as_ <= 0.0 {
        return backdrop;
    }
    let ao = as_ + ab * (1.0 - as_);
    if ao <= 0.0 {
        return [0.0; 4];
    }
    let cb = [backdrop[0], backdrop[1], backdrop[2]];
    let cs = [source[0], source[1], source[2]];
    let b = match mode {
        BlendMode::Other(name) => crate::editor::psd::blend(cb, cs, name),
        _ => cs,
    };
    let mut out = [0.0f32; 4];
    for i in 0..3 {
        out[i] = ((1.0 - as_) * ab * cb[i] + (1.0 - ab) * as_ * cs[i] + as_ * ab * b[i]) / ao;
    }
    out[3] = ao;
    out
}

/// [`composite`]; the editor has no text gamma, so `gamma` is always 1.
#[inline]
pub fn composite_gamma(
    mode: BlendMode,
    backdrop: [f32; 4],
    source: [f32; 4],
    opacity: f32,
    _gamma: f32,
) -> [f32; 4] {
    composite(mode, backdrop, source, opacity)
}

/// Dissolve's fixed dot pattern in document pixels, `0..1` (as the layer's own Dissolve).
pub fn dissolve_noise(x: i32, y: i32) -> f32 {
    crate::editor::psd::dissolve_noise(x as u32, y as u32)
}
