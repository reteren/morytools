//! 10f, DocBook through pandoc (pack `pandoc`): DocBook XML into DOCX, ODT,
//! HTML, EPUB, RTF and text, and DOCX, ODT, HTML, EPUB into DocBook.
//! LibreOffice opens DocBook too, but runs every section into one block of
//! text; pandoc keeps headings, lists and paragraphs. A PDF goes on from the
//! DOCX through LibreOffice (the router's chain).

use std::fs;
use std::path::Path;

use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner;

pub const DOCBOOK: &[&str] = &["dbk"];
const FROM_DOCBOOK: &[&str] = &["docx", "odt", "html", "epub", "rtf", "txt"];
/// What pandoc reads to write DocBook.
const INTO_DOCBOOK: &[&str] = &["docx", "odt", "html", "htm", "epub"];

pub fn targets(ext: &str) -> Vec<&'static str> {
    if DOCBOOK.contains(&ext) {
        FROM_DOCBOOK.to_vec()
    } else if INTO_DOCBOOK.contains(&ext) {
        vec!["dbk"]
    } else {
        Vec::new()
    }
}

/// pandoc's name for a format.
fn name(ext: &str) -> &str {
    match ext {
        "dbk" => "docbook",
        "htm" => "html",
        "txt" => "plain",
        other => other,
    }
}

pub fn convert(exe: &Path, input: &Path, output: &Path, work: &Path, ctx: &JobContext) -> MoryResult<()> {
    let source = media::extension(input);
    let target = media::extension(output);
    if !targets(&source).contains(&target.as_str()) {
        return Err(MoryError::Unsupported(format!("{source} → {target}")));
    }
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work)?;
    let made = work.join(format!("out.{target}"));
    let args: Vec<String> = vec![
        "--from".into(),
        name(&source).into(),
        "--to".into(),
        name(&target).into(),
        // A whole document (with its head), not a fragment.
        "--standalone".into(),
        // Pictures of a DOCX or EPUB go inside where the format allows.
        format!("--resource-path={}", input.parent().unwrap_or(Path::new(".")).display()),
        "--output".into(),
        made.to_string_lossy().into_owned(),
        input.to_string_lossy().into_owned(),
    ];
    ctx.progress(0.1);
    let result = runner::run(exe, &args, ctx, |_, _| None).and_then(|_| {
        if !made.is_file() {
            return Err(MoryError::Sidecar {
                tool: "pandoc".into(),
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
    fn docbook_both_ways() {
        assert_eq!(targets("dbk"), FROM_DOCBOOK);
        assert_eq!(targets("docx"), ["dbk"]);
        assert!(targets("pdf").is_empty());
        assert_eq!(name("txt"), "plain");
    }
}
