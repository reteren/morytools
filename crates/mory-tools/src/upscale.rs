//! Upscale — AI enlargement with Real-ESRGAN-ncnn-vulkan, the same principle
//! as Upscayl (docs/tools/upscale.md), with the original MIT binary.
//!
//! 1. The source is decoded here (EXIF orientation applied) and written as a
//!    plain RGB PNG for the binary; alpha, if any, is kept aside.
//! 2. The binary runs at the model's native scale (`-s`), once or twice
//!    ("double"), reporting `12.50%` lines on stderr.
//! 3. The result is resized with Lanczos to the exact target (2×/3×/4× of the
//!    source, a width or a height): the original binary cannot do arbitrary
//!    scales, Upscayl's fork does it inside, we do it after.
//! 4. Alpha is enlarged with Lanczos and merged back; the file is written in
//!    the output's format by our own encoders (metadata dropped).

use std::fs;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, RgbaImage};
use mory_core::{JobContext, MoryError, MoryResult};
use mory_sidecar::progress::parse_percent_line;
use serde::{Deserialize, Serialize};

use crate::imageio;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Target {
    /// 2, 3 or 4 times the source.
    Factor(u32),
    Width(u32),
    Height(u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscaleParams {
    /// Model name, i.e. the `.param` / `.bin` file stem.
    pub model: String,
    pub target: Target,
    /// Two model passes (e.g. 4×·4×) before the final resize.
    #[serde(default)]
    pub double: bool,
    /// Test-time augmentation: 8 runs, a little better, 8× slower.
    #[serde(default)]
    pub tta: bool,
    /// 0 = automatic.
    #[serde(default)]
    pub tile: u32,
    /// `None` = automatic.
    #[serde(default)]
    pub gpu: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscaleModel {
    pub name: String,
    /// Native scales available (one per file for animevideov3, else one).
    pub scales: Vec<u32>,
    /// Folder holding the `.param` / `.bin` pair.
    pub dir: PathBuf,
    /// Shipped in the pack (vs. the user's own models folder).
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscaleOutcome {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// Largest output side we produce.
pub const MAX_SIDE: u32 = 32_768;

/// `realesr-animevideov3` ships one file per scale (`-x2`, `-x3`, `-x4`);
/// the binary takes the base name plus `-s`.
fn split_scaled_name(stem: &str) -> Option<(&str, u32)> {
    let (base, suffix) = stem.rsplit_once("-x")?;
    let scale = suffix.parse().ok().filter(|s| (2..=4).contains(s))?;
    Some((base, scale))
}

/// Native scale guessed from the name (`x4plus`, `4x-UltraSharp`, `-x2`).
fn scale_from_name(name: &str) -> u32 {
    let lower = name.to_ascii_lowercase();
    for s in [2, 3, 4, 8] {
        if lower.contains(&format!("x{s}")) || lower.contains(&format!("{s}x")) {
            return s;
        }
    }
    4
}

/// Every model in `dirs`: pairs of `<name>.param` + `<name>.bin`. The
/// animevideov3 per-scale files collapse into one entry with its best scale.
pub fn list_models(dirs: &[(PathBuf, bool)]) -> Vec<UpscaleModel> {
    let mut models: Vec<UpscaleModel> = Vec::new();
    for (dir, builtin) in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension().is_some_and(|x| x == "param") && p.with_extension("bin").is_file())
                    .then(|| p.file_stem()?.to_str().map(str::to_string))
                    .flatten()
            })
            .collect();
        names.sort();
        for stem in names {
            let (name, scale) = match split_scaled_name(&stem) {
                Some((base, s)) => (base.to_string(), s),
                None => (stem.clone(), scale_from_name(&stem)),
            };
            if let Some(existing) = models.iter_mut().find(|m| m.name == name && &m.dir == dir) {
                if !existing.scales.contains(&scale) {
                    existing.scales.push(scale);
                    existing.scales.sort_unstable();
                }
            } else {
                models.push(UpscaleModel { name, scales: vec![scale], dir: dir.clone(), builtin: *builtin });
            }
        }
    }
    models
}

/// Final size for `target` from a `width × height` source.
pub fn target_size(width: u32, height: u32, target: Target) -> MoryResult<(u32, u32)> {
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let (tw, th) = match target {
        Target::Factor(f) if (1..=16).contains(&f) => (w * f64::from(f), h * f64::from(f)),
        Target::Width(n) if n > 0 => (f64::from(n), h * f64::from(n) / w),
        Target::Height(n) if n > 0 => (w * f64::from(n) / h, f64::from(n)),
        _ => return Err(MoryError::InvalidParams("bad upscale target".into())),
    };
    let (tw, th) = (tw.round().max(1.0) as u32, th.round().max(1.0) as u32);
    if tw > MAX_SIDE || th > MAX_SIDE {
        return Err(MoryError::InvalidParams(format!("the result would exceed {MAX_SIDE} px")));
    }
    Ok((tw, th))
}

/// The model scale to run and the number of passes (1 or 2) so the model
/// output is at least `need`× the source: the smallest native scale that
/// reaches it in one pass, else the largest twice.
fn plan(scales: &[u32], need: f64, double: bool) -> (u32, u32) {
    let largest = scales.iter().copied().max().unwrap_or(4);
    if double {
        return (largest, 2);
    }
    match scales.iter().copied().filter(|&s| f64::from(s) >= need - 1e-6).min() {
        Some(s) => (s, 1),
        None => (largest, 2),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_binary(
    exe: &Path,
    model: &UpscaleModel,
    scale: u32,
    input: &Path,
    output: &Path,
    p: &UpscaleParams,
    ctx: &JobContext,
    range: (f32, f32),
) -> MoryResult<()> {
    let mut args = vec![
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-o".into(),
        output.to_string_lossy().into_owned(),
        "-n".into(),
        model.name.clone(),
        "-s".into(),
        scale.to_string(),
        "-m".into(),
        model.dir.to_string_lossy().into_owned(),
        "-f".into(),
        "png".into(),
        "-t".into(),
        p.tile.to_string(),
    ];
    if let Some(gpu) = p.gpu {
        args.extend(["-g".into(), gpu.to_string()]);
    }
    if p.tta {
        args.push("-x".into());
    }
    let (from, to) = range;
    let out = mory_sidecar::runner::run(exe, &args, ctx, |_, line| {
        parse_percent_line(line).map(|f| from + (to - from) * f)
    })?;
    // The binary reports some failures only in text, with exit code 0.
    if !output.is_file() {
        let detail = out.stderr_tail.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
        return Err(MoryError::Sidecar {
            tool: "realesrgan".into(),
            message: format!("no output. {detail}"),
        });
    }
    Ok(())
}

/// Upscales `input` into `output` (format from its extension).
pub fn run(
    exe: &Path,
    models: &[UpscaleModel],
    input: &Path,
    output: &Path,
    work_dir: &Path,
    p: &UpscaleParams,
    ctx: &JobContext,
) -> MoryResult<UpscaleOutcome> {
    ctx.check()?;
    let model = models
        .iter()
        .find(|m| m.name == p.model)
        .ok_or_else(|| MoryError::InvalidParams(format!("model not found: {}", p.model)))?;
    let source = imageio::load_oriented(input)?;
    let (sw, sh) = source.dimensions();
    let (tw, th) = target_size(sw, sh, p.target)?;
    let need = (f64::from(tw) / f64::from(sw)).max(f64::from(th) / f64::from(sh));
    let alpha = source.color().has_alpha().then(|| source.to_luma_alpha8());

    fs::create_dir_all(work_dir)?;
    let stem = format!("upscale-{}", std::process::id());
    let rgb_in = work_dir.join(format!("{stem}-in.png"));
    DynamicImage::ImageRgb8(source.to_rgb8()).save(&rgb_in).map_err(imageio::img_err)?;
    let (scale, count) = plan(&model.scales, need, p.double);
    let mut current = rgb_in.clone();
    let mut temps = vec![rgb_in];
    let result = (|| -> MoryResult<UpscaleOutcome> {
        for pass in 0..count {
            let next = work_dir.join(format!("{stem}-pass{pass}.png"));
            temps.push(next.clone());
            let share = 0.85 / count as f32;
            let from = 0.05 + share * pass as f32;
            run_binary(exe, model, scale, &current, &next, p, ctx, (from, from + share))?;
            current = next;
        }
        ctx.check()?;
        let upscaled = image::open(&current).map_err(imageio::img_err)?;
        let mut rgba: RgbaImage = if upscaled.dimensions() == (tw, th) {
            upscaled.to_rgba8()
        } else {
            upscaled.resize_exact(tw, th, FilterType::Lanczos3).to_rgba8()
        };
        if let Some(alpha) = &alpha {
            let big = image::imageops::resize(alpha, tw, th, FilterType::Lanczos3);
            for (px, a) in rgba.pixels_mut().zip(big.pixels()) {
                px[3] = a[1];
            }
        }
        ctx.progress(0.95);
        ctx.check()?;
        let image = if alpha.is_some() {
            DynamicImage::ImageRgba8(rgba)
        } else {
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).to_rgb8())
        };
        imageio::save_like(&image, output)?;
        ctx.progress(1.0);
        Ok(UpscaleOutcome { width: tw, height: th, bytes: fs::metadata(output)?.len() })
    })();
    for temp in temps {
        let _ = fs::remove_file(temp);
    }
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_and_passes() {
        assert_eq!(target_size(100, 50, Target::Factor(3)).unwrap(), (300, 150));
        assert_eq!(target_size(100, 50, Target::Width(1000)).unwrap(), (1000, 500));
        assert_eq!(target_size(100, 50, Target::Height(75)).unwrap(), (150, 75));
        assert!(target_size(100, 50, Target::Factor(0)).is_err());
        assert!(target_size(20_000, 10, Target::Factor(4)).is_err());
        assert_eq!(plan(&[4], 3.0, false), (4, 1));
        assert_eq!(plan(&[4], 6.0, false), (4, 2));
        assert_eq!(plan(&[2, 3, 4], 2.0, false), (2, 1));
        assert_eq!(plan(&[2, 3, 4], 2.5, false), (3, 1));
        assert_eq!(plan(&[2, 3, 4], 2.0, true), (4, 2));
    }

    #[test]
    fn lists_model_pairs_and_collapses_scaled_variants() {
        let dir = tempfile::tempdir().unwrap();
        for name in
            ["realesrgan-x4plus", "realesr-animevideov3-x2", "realesr-animevideov3-x4", "4x-UltraSharp"]
        {
            fs::write(dir.path().join(format!("{name}.param")), b"").unwrap();
            fs::write(dir.path().join(format!("{name}.bin")), b"").unwrap();
        }
        fs::write(dir.path().join("orphan.param"), b"").unwrap();
        let models = list_models(&[(dir.path().to_path_buf(), true)]);
        let find = |n: &str| models.iter().find(|m| m.name == n).map(|m| m.scales.clone());
        assert_eq!(find("realesrgan-x4plus"), Some(vec![4]));
        assert_eq!(find("realesr-animevideov3"), Some(vec![2, 4]));
        assert_eq!(find("4x-UltraSharp"), Some(vec![4]));
        assert_eq!(find("orphan"), None);
        assert_eq!(models.len(), 3);
    }
}
