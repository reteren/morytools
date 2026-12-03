//! 10c, documents through the LibreOffice pack, headless:
//! `soffice --convert-to <filter> --outdir <dir> <file>`.
//!
//! Word processor files (DOC, DOCX, ODT, RTF, …) into each other and PDF,
//! spreadsheets (XLS, XLSX, ODS, CSV) and presentations (PPT, PPTX, ODP)
//! likewise, HTML → PDF / DOCX, and PDF → DOCX / ODT / PPTX / ODP through
//! LibreOffice's own PDF import (text boxes at their places, not flowing
//! text: D-037).
//!
//! 10f: AbiWord (ABW) and OpenOffice 1.x (SXW) open as they are; Applix
//! Words (AW) and KWord (KWD) are read by `wordproc` into HTML first.
//!
//! LibreOffice runs with its own profile in the temp folder, so a user's open
//! LibreOffice is never touched, and one conversion at a time: two
//! instances on one profile block each other.

use std::fs;
use std::path::Path;
use std::sync::Mutex;

use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner;

use super::wordproc;

pub const WRITER_IN: &[&str] = &[
    "doc", "docx", "docm", "dot", "dotx", "odt", "rtf", "txt", "html", "htm", "sxw", "abw", "zabw", "aw",
    "kwd",
];
pub const CALC_IN: &[&str] = &["xls", "xlsx", "xlsm", "ods", "csv"];
pub const IMPRESS_IN: &[&str] = &["ppt", "pptx", "pps", "ppsx", "odp"];
pub const WRITER_OUT: &[&str] = &["pdf", "docx", "odt", "rtf", "doc", "txt", "html"];
pub const CALC_OUT: &[&str] = &["pdf", "xlsx", "ods", "xls", "csv"];
pub const IMPRESS_OUT: &[&str] = &["pdf", "pptx", "odp", "ppt"];

/// One name per format.
fn canonical(ext: &str) -> &str {
    match ext {
        "htm" => "html",
        other => other,
    }
}

/// What LibreOffice makes out of `ext`.
pub fn targets(ext: &str) -> Vec<&'static str> {
    let others = |list: &[&'static str]| list.iter().copied().filter(|t| *t != canonical(ext)).collect();
    if WRITER_IN.contains(&ext) {
        others(WRITER_OUT)
    } else if CALC_IN.contains(&ext) {
        others(CALC_OUT)
    } else if IMPRESS_IN.contains(&ext) {
        others(IMPRESS_OUT)
    } else if ext == "pdf" {
        vec!["docx", "odt", "pptx", "odp"]
    } else {
        Vec::new()
    }
}

/// `--convert-to` with the export filter, so each format comes out the
/// same way whatever the source (CSV as UTF-8 with commas, …).
fn filter(target: &str) -> &'static str {
    match target {
        "pdf" => "pdf",
        "docx" => "docx:MS Word 2007 XML",
        "doc" => "doc:MS Word 97",
        "odt" => "odt",
        "rtf" => "rtf",
        "txt" => "txt:Text (encoded):UTF8",
        "html" => "html:XHTML Writer File:UTF8",
        "xlsx" => "xlsx:Calc MS Excel 2007 XML",
        "xls" => "xls:MS Excel 97",
        "ods" => "ods",
        "csv" => "csv:Text - txt - csv (StarCalc):44,34,76",
        "pptx" => "pptx:Impress MS PowerPoint 2007 XML",
        "ppt" => "ppt:MS PowerPoint 97",
        "odp" => "odp",
        _ => "",
    }
}

/// PDF opens in Writer for text documents and in Impress for slides.
fn import_filter(source: &str, target: &str) -> Option<&'static str> {
    let program = if matches!(target, "pptx" | "odp") { "impress_pdf_import" } else { "writer_pdf_import" };
    (source == "pdf").then_some(program)
}

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// `input` → `output` (its extension is the target).
pub fn convert(soffice: &Path, input: &Path, output: &Path, work: &Path, ctx: &JobContext) -> MoryResult<()> {
    let source = media::extension(input);
    let target = media::extension(output);
    let filter = filter(&target);
    if filter.is_empty() || !targets(&source).contains(&target.as_str()) {
        return Err(MoryError::Unsupported(format!("{source} → {target}")));
    }
    // A plain ASCII name inside our own folder: no surprises with spaces,
    // accents or a file another program holds open.
    let inbox = work.join("in");
    let outbox = work.join("out");
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(&inbox)?;
    fs::create_dir_all(&outbox)?;
    let copy = match source.as_str() {
        "aw" | "kwd" => {
            let bytes = fs::read(input)?;
            let html = if source == "aw" {
                wordproc::applix_to_html(&bytes)?
            } else {
                wordproc::kword_to_html(&bytes)?
            };
            if target == "html" {
                fs::write(output, html)?;
                let _ = fs::remove_dir_all(work);
                ctx.progress(1.0);
                return Ok(());
            }
            let path = inbox.join("document.html");
            fs::write(&path, html)?;
            path
        }
        _ => {
            let path = inbox.join(format!("document.{source}"));
            fs::copy(input, &path)?;
            path
        }
    };
    let profile = std::env::temp_dir().join("morytools").join("libreoffice-profile");
    let profile_url =
        format!("file:///{}", profile.to_string_lossy().replace('\\', "/").trim_start_matches('/'));
    let mut args: Vec<String> = vec![
        "--headless".into(),
        "--norestore".into(),
        "--nolockcheck".into(),
        "--nodefault".into(),
        format!("-env:UserInstallation={profile_url}"),
    ];
    if let Some(import) = import_filter(&source, &target) {
        args.push(format!("--infilter={import}"));
    }
    args.extend([
        "--convert-to".into(),
        filter.into(),
        "--outdir".into(),
        outbox.to_string_lossy().into_owned(),
    ]);
    args.push(copy.to_string_lossy().into_owned());
    let made = outbox.join(format!("document.{target}"));
    let result = {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        ctx.check()?;
        ctx.progress(0.1);
        runner::run(soffice, &args, ctx, |_, _| None)
    };
    result?;
    if !made.is_file() {
        let _ = fs::remove_dir_all(work);
        return Err(MoryError::Sidecar {
            tool: "LibreOffice".into(),
            message: format!("could not make {target} out of this {source}"),
        });
    }
    fs::rename(&made, output).or_else(|_| fs::copy(&made, output).map(|_| ()))?;
    let _ = fs::remove_dir_all(work);
    ctx.progress(1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_by_family() {
        assert!(targets("docx").contains(&"pdf") && !targets("docx").contains(&"docx"));
        assert!(targets("dotx").contains(&"docx"));
        assert_eq!(targets("htm"), ["pdf", "docx", "odt", "rtf", "doc", "txt"]);
        assert!(targets("xlsx").contains(&"csv") && !targets("xlsx").contains(&"docx"));
        assert_eq!(targets("pdf"), ["docx", "odt", "pptx", "odp"]);
        assert!(targets("png").is_empty());
    }

    #[test]
    fn pdf_opens_in_the_right_program() {
        assert_eq!(import_filter("pdf", "docx"), Some("writer_pdf_import"));
        assert_eq!(import_filter("pdf", "odp"), Some("impress_pdf_import"));
        assert_eq!(import_filter("docx", "pdf"), None);
        assert_eq!(filter("csv"), "csv:Text - txt - csv (StarCalc):44,34,76");
    }
}
