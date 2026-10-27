//! 10e, vector graphics: Inkscape's command line (pack `inkscape`) and
//! Ghostscript (pack `ghostscript`) for PostScript.
//!
//! * Ghostscript: EPS and PS → PDF and PNG (pages, like MuPDF), and old
//!   PostScript-based AI files on their way into Inkscape.
//! * Inkscape: SVG, PDF (first page), AI, EMF, WMF and PLT / HPGL (read by
//!   `hpgl`) → SVG, PDF, PNG, EMF, WMF, EPS, PS, PLT. EPS / PS → SVG / EMF…
//!   go through a PDF made by Ghostscript (the router's chain).
//!
//! Inkscape keeps its settings in a profile folder of ours, so the user's
//! Inkscape is left alone.

use std::fs;
use std::path::{Path, PathBuf};

use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner;

use super::{hpgl, mupdf, ConvertParams};

pub const GS_IN: &[&str] = &["eps", "ps"];
pub const INKSCAPE_IN: &[&str] = &["svg", "svgz", "pdf", "ai", "emf", "wmf", "plt", "hpgl"];
pub const INKSCAPE_OUT: &[&str] = &["svg", "pdf", "png", "emf", "wmf", "eps", "ps", "plt"];

pub fn gs_targets(ext: &str) -> Vec<&'static str> {
    if GS_IN.contains(&ext) {
        vec!["pdf", "png"]
    } else {
        Vec::new()
    }
}

pub fn inkscape_targets(ext: &str) -> Vec<&'static str> {
    if !INKSCAPE_IN.contains(&ext) {
        return Vec::new();
    }
    let own = match ext {
        "svgz" => "svg",
        "hpgl" => "plt",
        e => e,
    };
    INKSCAPE_OUT
        .iter()
        .copied()
        // PDF and AI pages as pictures are MuPDF's; AI → PDF is a copy at best.
        .filter(|t| *t != own && !(matches!(ext, "pdf" | "ai") && *t == "png"))
        .collect()
}

fn fresh(work: &Path) -> MoryResult<()> {
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work)?;
    Ok(())
}

/// Ghostscript `input` → `output` (PDF, or PNG pages: one picture or a zip).
pub fn ghostscript(
    gs: &Path,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<(PathBuf, u32, u32)> {
    fresh(work)?;
    let source = media::extension(input);
    let copy = work.join(format!("in.{source}"));
    fs::copy(input, &copy)?;
    let target = media::extension(output);
    let mut args: Vec<String> =
        ["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-dEPSCrop"].iter().map(|s| s.to_string()).collect();
    let result = (|| match target.as_str() {
        "pdf" => {
            let made = work.join("out.pdf");
            args.extend(["-sDEVICE=pdfwrite".into(), format!("-sOutputFile={}", made.display())]);
            args.push(copy.to_string_lossy().into_owned());
            runner::run(gs, &args, ctx, |_, _| None)?;
            move_into(&made, output)?;
            Ok((output.to_path_buf(), 0, 0))
        }
        "png" | "jpg" => {
            let pages = work.join("pages");
            fs::create_dir_all(&pages)?;
            args.extend([
                "-sDEVICE=pngalpha".into(),
                format!("-r{}", p.pdf_dpi.clamp(36, 600)),
                "-dTextAlphaBits=4".into(),
                "-dGraphicsAlphaBits=4".into(),
                format!("-sOutputFile={}", pages.join("page-%d.png").display()),
            ]);
            args.push(copy.to_string_lossy().into_owned());
            runner::run(gs, &args, ctx, |_, _| None)?;
            mupdf::pages_to_output(&pages, input, output, p, work, ctx)
        }
        other => Err(MoryError::Unsupported(other.to_string())),
    })();
    let _ = fs::remove_dir_all(work);
    result
}

fn move_into(made: &Path, output: &Path) -> MoryResult<()> {
    if !made.is_file() {
        return Err(MoryError::Sidecar { tool: "converter".into(), message: "nothing was written".into() });
    }
    fs::rename(made, output).or_else(|_| fs::copy(made, output).map(|_| ()))?;
    Ok(())
}

/// An AI file is a PDF inside since Illustrator 9; older ones are
/// PostScript and need Ghostscript first.
fn ai_is_pdf(path: &Path) -> MoryResult<bool> {
    let mut head = [0u8; 1024];
    use std::io::Read;
    let n = fs::File::open(path)?.read(&mut head)?;
    Ok(head[..n].windows(5).any(|w| w == b"%PDF-"))
}

/// Inkscape `input` → `output`; `gs` for PostScript-based AI files.
pub fn inkscape(
    exe: &Path,
    gs: Option<&Path>,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<()> {
    fresh(work)?;
    let source = media::extension(input);
    let target = media::extension(output);
    let result = (|| {
        // What Inkscape opens: our SVG for plotter files, a PDF for an AI.
        let opened = match source.as_str() {
            "plt" | "hpgl" => {
                let text = String::from_utf8_lossy(&fs::read(input)?).into_owned();
                let svg = hpgl::to_svg(&text)?;
                if target == "svg" {
                    fs::write(output, svg)?;
                    return Ok(());
                }
                let path = work.join("in.svg");
                fs::write(&path, svg)?;
                path
            }
            "ai" if ai_is_pdf(input)? => {
                let path = work.join("in.pdf");
                fs::copy(input, &path)?;
                path
            }
            "ai" => {
                let gs = gs.ok_or_else(|| MoryError::PackMissing("ghostscript".into()))?;
                let path = work.join("in.pdf");
                ghostscript(gs, input, &path, p, &work.join("gs"), ctx)?;
                path
            }
            _ => {
                let path = work.join(format!("in.{source}"));
                fs::copy(input, &path)?;
                path
            }
        };
        // Inkscape names PLT "hpgl".
        let (kind, made) = match target.as_str() {
            "plt" => ("hpgl", work.join("out.hpgl")),
            t => (t, work.join(format!("out.{t}"))),
        };
        let mut args = vec![
            opened.to_string_lossy().into_owned(),
            format!("--export-type={kind}"),
            format!("--export-filename={}", made.display()),
        ];
        if target == "png" {
            args.push(format!("--export-dpi={}", p.pdf_dpi.clamp(36, 600)));
        }
        if matches!(target.as_str(), "eps" | "ps" | "pdf") {
            // Text stays text where the format allows; fonts are embedded.
            args.push("--export-text-to-path=false".into());
        }
        let profile = std::env::temp_dir().join("morytools").join("inkscape-profile");
        fs::create_dir_all(&profile)?;
        ctx.progress(0.1);
        runner::run_env(exe, &args, &[("INKSCAPE_PROFILE_DIR", &profile)], ctx, |_, _| None)?;
        move_into(&made, output)
    })();
    let _ = fs::remove_dir_all(work);
    result?;
    ctx.progress(1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert_eq!(gs_targets("eps"), ["pdf", "png"]);
        assert_eq!(inkscape_targets("svg"), ["pdf", "png", "emf", "wmf", "eps", "ps", "plt"]);
        assert_eq!(inkscape_targets("pdf"), ["svg", "emf", "wmf", "eps", "ps", "plt"]);
        assert!(inkscape_targets("ai").contains(&"pdf"));
        assert!(!inkscape_targets("hpgl").contains(&"plt") && inkscape_targets("plt").contains(&"svg"));
        assert!(inkscape_targets("png").is_empty());
    }

    #[test]
    fn ai_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join("a.ai");
        fs::write(&new, b"%PDF-1.5\n%\xe2\xe3\xcf\xd3 Adobe Illustrator").unwrap();
        let old = dir.path().join("b.ai");
        fs::write(&old, b"%!PS-Adobe-2.0 EPSF-1.2\n%%Creator: Adobe Illustrator(TM) 3.2").unwrap();
        assert!(ai_is_pdf(&new).unwrap() && !ai_is_pdf(&old).unwrap());
    }
}
