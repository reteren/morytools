//! Every tool lives in its own module and follows the same shape:
//!
//! * a `Params` struct (serde, camelCase) — exactly what the UI sends;
//! * a pure function `run(input, output, &params, &JobContext) -> MoryResult<Outcome>`;
//! * no knowledge of where the output ends up: the app writes into the staging
//!   folder and moves the file on Save (docs/ARCHITECTURE.md, "Поток данных").
//!
//! The spec for each tool is `docs/tools/<id>.md`. Modules appear here when
//! their phase starts (ROADMAP.md); `registry()` reports what exists.

pub mod ascii_art;
pub mod av;
pub mod batch;
pub mod clipboard_image;
pub mod color_picker;
pub mod compress;
pub mod converter;
pub mod crop_stretch;
pub mod downloader;
pub mod editor;
pub mod font_maker;
pub mod ico_generator;
pub mod imageio;
pub mod metadata;
pub mod pdf_editor;
pub mod pixel_art;
pub mod remove_bg;
pub mod repix;
pub mod selftest;
pub mod sprite_sheet;
pub mod text_styler;
pub mod texture_ripper;
pub mod upscale;

use mory_core::{ToolId, ToolInfo, ToolStatus};

/// What the app shows on the home grid. Keep `phase` in sync with ROADMAP.md.
pub fn registry() -> Vec<ToolInfo> {
    use ToolId::*;
    let entry = |id, status, phase| ToolInfo { id, status, phase };
    vec![
        entry(CropStretch, ToolStatus::Preview, 2),
        entry(Compress, ToolStatus::Preview, 3),
        entry(TextureRipper, ToolStatus::Preview, 5),
        entry(Upscale, ToolStatus::Preview, 6),
        entry(RemoveBackground, ToolStatus::Preview, 7),
        entry(IcoGenerator, ToolStatus::Preview, 9),
        entry(Metadata, ToolStatus::Preview, 9),
        entry(ColorPicker, ToolStatus::Preview, 9),
        entry(SpriteSheet, ToolStatus::Preview, 9),
        entry(TextStyler, ToolStatus::Preview, 9),
        entry(Converter, ToolStatus::Preview, 10),
        entry(PdfEditor, ToolStatus::Preview, 11),
        entry(Repix, ToolStatus::Preview, 9),
        entry(Editor, ToolStatus::Preview, 14),
        entry(FontMaker, ToolStatus::Preview, 15),
        entry(Downloader, ToolStatus::Preview, 16),
    ]
}

/// Extensions the image tools decode (the `image` features in Cargo.toml).
const RASTER: &[&str] = &["png", "jpg", "jpeg", "jfif", "gif", "webp", "bmp", "tif", "tiff", "tga", "ico"];

/// Whether `tool` can really process a file with extension `ext` today. The
/// Explorer menu is built from this per extension, so it never offers an
/// action that would fail (a Compress entry on .mp4 before FFmpeg, say).
pub fn opens(tool: ToolId, ext: &str) -> bool {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    match tool {
        ToolId::Compress => compress::EXTENSIONS.contains(&ext.as_str()) || needs_ffmpeg(&ext),
        ToolId::CropStretch => RASTER.contains(&ext.as_str()) || needs_ffmpeg(&ext),
        ToolId::TextureRipper | ToolId::Upscale | ToolId::RemoveBackground | ToolId::Repix => {
            RASTER.contains(&ext.as_str())
        }
        // Cursors are read back by the tool itself; SVG is drawn at each size.
        ToolId::IcoGenerator => RASTER.contains(&ext.as_str()) || matches!(ext.as_str(), "cur" | "svg"),
        ToolId::ColorPicker => RASTER.contains(&ext.as_str()),
        // 10a: pictures only; media, documents and books come with 10b–10f.
        ToolId::Converter => converter::reads(&ext),
        // Video goes in through the FFmpeg pack, frame by frame.
        ToolId::SpriteSheet => {
            RASTER.contains(&ext.as_str()) || av::compress::VIDEO_EXTENSIONS.contains(&ext.as_str())
        }
        ToolId::Metadata => metadata::IMAGE_EXTENSIONS.contains(&ext.as_str()) || needs_ffmpeg(&ext),
        // Through the MuPDF pack; the caller checks it is installed.
        // Pictures become pages of a new PDF.
        ToolId::PdfEditor => ext == "pdf" || mory_core::media::MediaKind::from_extension(&ext).is_raster(),
        _ => false,
    }
}

/// Video and audio that Compress and Crop & Stretch take through the FFmpeg pack; the caller
/// checks the pack is installed.
pub fn needs_ffmpeg(ext: &str) -> bool {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    av::compress::VIDEO_EXTENSIONS.contains(&ext.as_str())
        || av::compress::AUDIO_EXTENSIONS.contains(&ext.as_str())
}

#[cfg(test)]
mod tests {
    #[test]
    fn opens_only_what_is_implemented() {
        use mory_core::ToolId::*;
        assert!(super::opens(Compress, "PNG"));
        assert!(super::opens(CropStretch, ".gif") && super::opens(CropStretch, "mkv"));
        assert!(super::opens(CropStretch, "mp3"));
        assert!(super::opens(Compress, "mp4") && super::needs_ffmpeg("MP4"));
        assert!(!super::opens(Compress, "wmv"));
        assert!(!super::opens(Compress, "avif"));
        assert!(super::opens(Upscale, "png"));
        assert!(super::opens(Metadata, "png") && super::opens(Metadata, "mov"));
        assert!(!super::opens(Metadata, "gif") && !super::opens(Metadata, "pdf"));
        assert!(super::opens(IcoGenerator, "svg") && super::opens(IcoGenerator, "CUR"));
        assert!(!super::opens(IcoGenerator, "mp4"));
        assert!(super::opens(PdfEditor, "PDF") && !super::opens(PdfEditor, "xps"));
        assert!(super::opens(PdfEditor, "heic") && super::opens(PdfEditor, "JPG"));
    }

    #[test]
    fn registry_lists_every_tool_once() {
        let reg = super::registry();
        assert_eq!(reg.len(), mory_core::ToolId::ALL.len());
        for t in mory_core::ToolId::ALL {
            assert_eq!(reg.iter().filter(|e| e.id == t).count(), 1, "{t:?}");
        }
    }
}
