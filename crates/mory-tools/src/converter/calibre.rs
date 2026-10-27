//! 10d, e-books through the Calibre pack: `ebook-convert in.ext out.ext`.
//!
//! EPUB, MOBI, AZW3, FB2, PDB into each other and into PDF, DOCX, RTF, TXT;
//! 10f adds the old reader formats LRF (Sony), TCR (Psion), RB (Rocket
//! eBook) and SNB (Shanda Bambook), both ways;
//! DOCX, RTF, TXT, PDF, ODT and HTML into the e-book formats (into each
//! other they go through LibreOffice, which keeps the layout better).
//!
//! Calibre runs with its own settings folder in the temp folder, so a
//! Calibre the user has keeps its preferences.

use std::fs;
use std::path::Path;

use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner::{self, Stream};

pub const BOOKS: &[&str] = &["epub", "mobi", "azw3", "fb2", "pdb", "lrf", "tcr", "rb", "snb"];
/// Documents Calibre turns into books.
pub const DOCUMENTS_IN: &[&str] = &["docx", "rtf", "txt", "pdf", "odt", "html", "htm"];
pub const BOOK_OUT: &[&str] =
    &["epub", "mobi", "azw3", "fb2", "pdb", "lrf", "tcr", "rb", "snb", "pdf", "docx", "rtf", "txt"];

/// Inputs Calibre reads besides the five book formats.
const BOOK_ALIASES: &[&str] = &["azw"];

pub fn targets(ext: &str) -> Vec<&'static str> {
    if BOOKS.contains(&ext) || BOOK_ALIASES.contains(&ext) {
        let own = if ext == "azw" { "azw3" } else { ext };
        BOOK_OUT.iter().copied().filter(|t| *t != own).collect()
    } else if DOCUMENTS_IN.contains(&ext) {
        BOOKS.to_vec()
    } else {
        Vec::new()
    }
}

/// `34% Running transforms on e-book…` → 0.34.
fn percent(line: &str) -> Option<f32> {
    let (n, _) = line.trim_start().split_once('%')?;
    let n: f32 = n.trim().parse().ok()?;
    (0.0..=100.0).contains(&n).then_some(n / 100.0)
}

pub fn convert(exe: &Path, input: &Path, output: &Path, work: &Path, ctx: &JobContext) -> MoryResult<()> {
    let source = media::extension(input);
    let target = media::extension(output);
    if !targets(&source).contains(&target.as_str()) {
        return Err(MoryError::Unsupported(format!("{source} → {target}")));
    }
    // A plain name in our own folder, as with LibreOffice.
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work)?;
    let copy = work.join(format!("book.{source}"));
    let made = work.join(format!("out.{target}"));
    fs::copy(input, &copy)?;
    let config = std::env::temp_dir().join("morytools").join("calibre-config");
    fs::create_dir_all(&config)?;
    let args = vec![copy.to_string_lossy().into_owned(), made.to_string_lossy().into_owned()];
    let result =
        runner::run_env(exe, &args, &[("CALIBRE_CONFIG_DIRECTORY", &config)], ctx, |stream, line| {
            (stream == Stream::Stdout).then(|| percent(line)).flatten().map(|f| 0.05 + 0.9 * f)
        });
    let moved = result.and_then(|_| {
        if !made.is_file() {
            return Err(MoryError::Sidecar {
                tool: "Calibre".into(),
                message: format!("could not make {target} out of this {source}"),
            });
        }
        fs::rename(&made, output).or_else(|_| fs::copy(&made, output).map(|_| ()))?;
        Ok(())
    });
    let _ = fs::remove_dir_all(work);
    moved?;
    ctx.progress(1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_and_documents() {
        assert_eq!(
            targets("epub"),
            ["mobi", "azw3", "fb2", "pdb", "lrf", "tcr", "rb", "snb", "pdf", "docx", "rtf", "txt"]
        );
        assert!(targets("snb").contains(&"epub") && !targets("snb").contains(&"snb"));
        assert!(targets("azw").contains(&"epub") && !targets("azw").contains(&"azw3"));
        assert_eq!(targets("docx"), BOOKS);
        assert!(targets("png").is_empty());
    }

    #[test]
    fn progress_lines() {
        assert_eq!(percent("34% Running transforms on e-book..."), Some(0.34));
        assert_eq!(percent("Output saved to   out.epub"), None);
    }
}
