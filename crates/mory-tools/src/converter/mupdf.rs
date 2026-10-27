//! 10c, MuPDF's `mutool convert` (pack `mupdf`): PDF and XPS pages as
//! pictures, PDF → HTML / text, XPS → PDF, pictures → PDF.
//!
//! A document of one page becomes one picture; more pages become a zip of
//! `name_001.png`… (the result then has the `.zip` extension).

use std::fs;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::ImageEncoder;
use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner;

use super::{animation, ConvertParams};
use crate::imageio;

/// Pictures MuPDF opens as one-page documents.
pub const IMAGES_IN: &[&str] = &["png", "jpg", "jpeg", "jfif", "bmp", "gif", "tif", "tiff"];
/// Page-based documents it renders.
pub const DOCS_IN: &[&str] = &["pdf", "xps", "oxps"];

pub fn targets(ext: &str) -> Vec<&'static str> {
    match ext {
        "pdf" => vec!["png", "jpg", "html", "txt"],
        "xps" | "oxps" => vec!["pdf", "png", "jpg"],
        e if IMAGES_IN.contains(&e) => vec!["pdf"],
        _ => Vec::new(),
    }
}

fn mutool(exe: &Path, args: &[String], ctx: &JobContext) -> MoryResult<()> {
    let mut all = vec!["convert".to_string()];
    all.extend(args.iter().cloned());
    runner::run(exe, &all, ctx, |_, _| None)?;
    Ok(())
}

/// Every page as a PNG in `dir`, in page order.
fn render(exe: &Path, input: &Path, dir: &Path, dpi: u32, ctx: &JobContext) -> MoryResult<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let pattern = dir.join("page-%d.png");
    let args = vec![
        "-O".into(),
        format!("resolution={}", dpi.clamp(36, 600)),
        "-o".into(),
        pattern.to_string_lossy().into_owned(),
        input.to_string_lossy().into_owned(),
    ];
    mutool(exe, &args, ctx)?;
    rendered_pages(dir)
}

/// `page-1.png`, `page-2.png`… in `dir`, in page order (MuPDF and
/// Ghostscript both number them so).
fn rendered_pages(dir: &Path) -> MoryResult<Vec<PathBuf>> {
    let mut pages: Vec<(u32, PathBuf)> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| {
            let n = p.file_stem()?.to_str()?.strip_prefix("page-")?.parse().ok()?;
            Some((n, p))
        })
        .collect();
    pages.sort();
    if pages.is_empty() {
        return Err(MoryError::Sidecar { tool: "converter".into(), message: "no pages".into() });
    }
    Ok(pages.into_iter().map(|(_, p)| p).collect())
}

/// Rendered pages (`page-N.png` in `pages`) as the result: one page → one
/// picture at `output`; more → a zip of `name_001.png`… next to it.
pub(crate) fn pages_to_output(
    pages: &Path,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<(PathBuf, u32, u32)> {
    let pages = rendered_pages(pages)?;
    ctx.progress(0.7);
    let target = media::extension(output);
    let (w, h) = imageio::dimensions(&pages[0])?;
    if pages.len() == 1 {
        write_picture(&pages[0], output, p)?;
        return Ok((output.to_path_buf(), w, h));
    }
    let zip = output.with_extension("zip");
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("page");
    let pictures = work.join("out");
    fs::create_dir_all(&pictures)?;
    let mut files = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        ctx.check()?;
        let file = pictures.join(format!("{stem}_{:03}.{target}", i + 1));
        write_picture(page, &file, p)?;
        files.push(file);
    }
    animation::zip_files(&files, &zip, ctx)?;
    Ok((zip, w, h))
}

fn write_picture(png: &Path, output: &Path, p: &ConvertParams) -> MoryResult<()> {
    if media::extension(output) == "png" {
        fs::copy(png, output)?;
        return Ok(());
    }
    let rgb = imageio::load_oriented(png)?.to_rgb8();
    let file = std::io::BufWriter::new(fs::File::create(output)?);
    JpegEncoder::new_with_quality(file, p.jpeg_quality.clamp(1, 100))
        .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(imageio::img_err)
}

/// Converts with mutool; returns where the result went (a zip for many
/// pages) and the size of the first page for pictures.
pub fn convert(
    exe: &Path,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<(PathBuf, u32, u32)> {
    let target = media::extension(output);
    let _ = fs::remove_dir_all(work);
    let result = (|| match target.as_str() {
        "pdf" => {
            mutool(
                exe,
                &["-o".into(), output.to_string_lossy().into_owned(), input.to_string_lossy().into_owned()],
                ctx,
            )?;
            Ok((output.to_path_buf(), 0, 0))
        }
        "html" | "txt" => {
            let format = if target == "txt" { "text" } else { "html" };
            let args = vec![
                "-F".into(),
                format.into(),
                "-o".into(),
                output.to_string_lossy().into_owned(),
                input.to_string_lossy().into_owned(),
            ];
            mutool(exe, &args, ctx)?;
            Ok((output.to_path_buf(), 0, 0))
        }
        "png" | "jpg" => {
            let pages = work.join("pages");
            render(exe, input, &pages, p.pdf_dpi, ctx)?;
            pages_to_output(&pages, input, output, p, work, ctx)
        }
        other => Err(MoryError::Unsupported(other.to_string())),
    })();
    let _ = fs::remove_dir_all(work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_by_input() {
        assert_eq!(targets("pdf"), ["png", "jpg", "html", "txt"]);
        assert_eq!(targets("oxps"), ["pdf", "png", "jpg"]);
        assert_eq!(targets("jpeg"), ["pdf"]);
        assert!(targets("webp").is_empty());
    }
}
