//! 10f, DjVu read in process by `djvu-rs` (MIT, written from the DjVu spec):
//! pages as PNG / JPG (one picture, or a zip like MuPDF's), a PDF of the page
//! images with the hidden text layer and bookmarks, and the text layer as TXT.
//!
//! DjVuLibre's Windows build is only an installer that asks for
//! administrator rights, so it is not a pack (D-040).

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use djvu_rs::djvu_render::{render_pixmap, RenderOptions};
use djvu_rs::pdf::{djvu_to_pdf_to_writer_with_observer, PdfOptions};
use djvu_rs::{DjVuDocument, ExportObserver};
use image::RgbaImage;
use mory_core::{media, JobContext, MoryError, MoryResult};

use super::{mupdf, ConvertParams};

pub const READ: &[&str] = &["djvu", "djv"];

pub fn targets(ext: &str) -> Vec<&'static str> {
    if READ.contains(&ext) {
        vec!["pdf", "png", "jpg", "txt"]
    } else {
        Vec::new()
    }
}

fn err(e: impl std::fmt::Display) -> MoryError {
    MoryError::Image(format!("DjVu: {e}"))
}

fn open(input: &Path) -> MoryResult<DjVuDocument> {
    // An indirect document (pages in separate files) fails here: only
    // bundled files, the usual kind, are read.
    let doc = DjVuDocument::parse(&fs::read(input)?).map_err(err)?;
    if doc.page_count() == 0 {
        return Err(err("no pages"));
    }
    Ok(doc)
}

/// Progress and cancel for the PDF writer.
struct Observer<'a>(&'a JobContext);

impl ExportObserver for Observer<'_> {
    fn on_progress(&mut self, done: usize, total: usize) {
        self.0.progress(0.05 + 0.9 * done as f32 / total.max(1) as f32);
    }
    fn cancelled(&self) -> bool {
        self.0.cancel_token().is_cancelled()
    }
}

pub fn convert(
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<(PathBuf, u32, u32)> {
    let doc = open(input)?;
    ctx.progress(0.05);
    match media::extension(output).as_str() {
        "pdf" => {
            let opts = PdfOptions { output_dpi: p.pdf_dpi.clamp(36, 600), ..PdfOptions::default() };
            let file = BufWriter::new(fs::File::create(output)?);
            let written = djvu_to_pdf_to_writer_with_observer(&doc, &opts, file, &mut Observer(ctx));
            ctx.check()?;
            written.map_err(err)?;
            Ok((output.to_path_buf(), 0, 0))
        }
        "txt" => {
            let mut text = String::new();
            for i in 0..doc.page_count() {
                ctx.check()?;
                if let Some(page) = doc.page(i).map_err(err)?.text().map_err(err)? {
                    text.push_str(page.trim_end());
                    text.push_str("\n\n");
                }
            }
            if text.trim().is_empty() {
                return Err(MoryError::Image("DjVu: this file has no text layer".into()));
            }
            fs::write(output, text)?;
            Ok((output.to_path_buf(), 0, 0))
        }
        "png" | "jpg" => {
            let _ = fs::remove_dir_all(work);
            let pages = work.join("pages");
            fs::create_dir_all(&pages)?;
            let count = doc.page_count();
            for i in 0..count {
                ctx.check()?;
                let page = doc.page(i).map_err(err)?;
                // Pages carry their own resolution (often 300–600 dpi scans).
                let width = (u32::from(page.width()) * p.pdf_dpi.clamp(36, 600)
                    / u32::from(page.dpi().max(1)))
                .max(1);
                let pixmap = render_pixmap(page, &RenderOptions::fit_to_width(page, width)).map_err(err)?;
                let rgba = RgbaImage::from_raw(pixmap.width, pixmap.height, pixmap.data)
                    .ok_or_else(|| err("bad page size"))?;
                rgba.save(pages.join(format!("page-{}.png", i + 1))).map_err(crate::imageio::img_err)?;
                ctx.progress(0.05 + 0.6 * (i + 1) as f32 / count as f32);
            }
            let made = mupdf::pages_to_output(&pages, input, output, p, work, ctx);
            let _ = fs::remove_dir_all(&pages);
            made
        }
        other => Err(MoryError::Unsupported(format!("djvu → {other}"))),
    }
}
