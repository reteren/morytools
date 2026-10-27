//! 10f, old vector formats through UniConvertor 2 (pack `uniconvertor`,
//! the sK1 project's converter): `uniconvertor in out`.
//!
//! Sketch / Skencil (SK), sK1 0.9 (SK1), XFig (FIG) and CGM into PDF, PNG and
//! SVG and into each other; SVG, WMF and PLT into the four. Pairs that fail
//! inside UniConvertor 2.0rc5 on real files are not offered: a FIG goes only
//! into PDF and PNG (its writers for SVG, SK, SK1 and CGM trip on FIG shapes;
//! SVG comes through a PDF and Inkscape instead), and a CGM not into FIG.
//!
//! UniConvertor keeps settings and a log under the user's home folder; it
//! gets a home of ours in the temp folder.

use std::fs;
use std::path::Path;

use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner;

use super::ConvertParams;

pub const LEGACY: &[&str] = &["sk", "sk1", "fig", "cgm"];
/// Modern vector files it writes into the old formats.
const OTHERS_IN: &[&str] = &["svg", "wmf", "plt"];
const OUT: &[&str] = &["pdf", "png", "svg", "sk", "sk1", "fig", "cgm"];

pub fn targets(ext: &str) -> Vec<&'static str> {
    if ext == "fig" {
        vec!["pdf", "png"]
    } else if LEGACY.contains(&ext) {
        OUT.iter().copied().filter(|t| *t != ext && !(ext == "cgm" && *t == "fig")).collect()
    } else if OTHERS_IN.contains(&ext) {
        LEGACY.to_vec()
    } else {
        Vec::new()
    }
}

pub fn convert(
    exe: &Path,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<()> {
    let source = media::extension(input);
    let target = media::extension(output);
    if !targets(&source).contains(&target.as_str()) {
        return Err(MoryError::Unsupported(format!("{source} → {target}")));
    }
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work)?;
    let copy = work.join(format!("in.{source}"));
    let made = work.join(format!("out.{target}"));
    fs::copy(input, &copy)?;
    let mut args = Vec::new();
    if target == "png" {
        // A point is a pixel at scale 1.
        args.push(format!("--image-scale={:.3}", p.pdf_dpi.clamp(36, 600) as f32 / 72.0));
    }
    args.push(copy.to_string_lossy().into_owned());
    args.push(made.to_string_lossy().into_owned());
    let home = std::env::temp_dir().join("morytools").join("uniconvertor-home");
    fs::create_dir_all(&home)?;
    ctx.progress(0.1);
    let result = runner::run_env(exe, &args, &[("USERPROFILE", &home), ("HOME", &home)], ctx, |_, _| None)
        .and_then(|_| {
            if !made.is_file() {
                return Err(MoryError::Sidecar {
                    tool: "UniConvertor".into(),
                    message: format!("could not make {target} out of this {source}"),
                });
            }
            fs::rename(&made, output).or_else(|_| fs::copy(&made, output).map(|_| ()))?;
            Ok(())
        });
    let _ = fs::remove_dir_all(work);
    result?;
    ctx.progress(1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_by_kind() {
        assert_eq!(targets("sk"), ["pdf", "png", "svg", "sk1", "fig", "cgm"]);
        assert_eq!(targets("fig"), ["pdf", "png"]);
        assert!(!targets("cgm").contains(&"fig") && targets("cgm").contains(&"sk"));
        assert_eq!(targets("svg"), ["sk", "sk1", "fig", "cgm"]);
        assert!(targets("pdf").is_empty());
    }
}
