//! The list of tools. One enum, mirrored by `src/lib/tools/registry.ts`
//! (same kebab-case ids). Add a tool here first, then there.

use serde::{Deserialize, Serialize};

use crate::media::MediaKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolId {
    Compress,
    /// Also reads `resize`: Resize was folded into Crop & Stretch.
    #[serde(alias = "resize")]
    CropStretch,
    Converter,
    Upscale,
    TextureRipper,
    RemoveBackground,
    IcoGenerator,
    Metadata,
    ColorPicker,
    SpriteSheet,
    PdfEditor,
    Editor,
    TextStyler,
    Repix,
    FontMaker,
    Downloader,
}

impl ToolId {
    pub const ALL: [ToolId; 16] = [
        ToolId::Compress,
        ToolId::CropStretch,
        ToolId::Converter,
        ToolId::Upscale,
        ToolId::TextureRipper,
        ToolId::RemoveBackground,
        ToolId::IcoGenerator,
        ToolId::Metadata,
        ToolId::ColorPicker,
        ToolId::SpriteSheet,
        ToolId::PdfEditor,
        ToolId::Editor,
        ToolId::TextStyler,
        ToolId::Repix,
        ToolId::FontMaker,
        ToolId::Downloader,
    ];

    /// The kebab-case id, as used in file names (`{tool}` in the name
    /// template), on the command line and in the frontend registry.
    pub fn as_str(self) -> &'static str {
        match self {
            ToolId::Compress => "compress",
            ToolId::CropStretch => "crop-stretch",
            ToolId::Converter => "converter",
            ToolId::Upscale => "upscale",
            ToolId::TextureRipper => "texture-ripper",
            ToolId::RemoveBackground => "remove-background",
            ToolId::IcoGenerator => "ico-generator",
            ToolId::Metadata => "metadata",
            ToolId::ColorPicker => "color-picker",
            ToolId::SpriteSheet => "sprite-sheet",
            ToolId::PdfEditor => "pdf-editor",
            ToolId::Editor => "editor",
            ToolId::TextStyler => "text-styler",
            ToolId::Repix => "repix",
            ToolId::FontMaker => "font-maker",
            ToolId::Downloader => "downloader",
        }
    }

    pub fn parse(s: &str) -> Option<ToolId> {
        if s == "resize" {
            return Some(ToolId::CropStretch);
        }
        ToolId::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// File kinds the tool opens. Drives which cards light up when files are
    /// dropped on the home screen and which Explorer submenus list the tool.
    pub fn accepts(self) -> &'static [MediaKind] {
        use MediaKind::*;
        match self {
            ToolId::Compress => &[Image, Animated, Video, Audio],
            ToolId::CropStretch => &[Image, Animated, Video, Audio],
            ToolId::Converter => &[Image, Animated, Video, Audio, Vector, Pdf, Document, Ebook],
            ToolId::Upscale => &[Image],
            ToolId::TextureRipper => &[Image],
            ToolId::RemoveBackground => &[Image],
            ToolId::IcoGenerator => &[Image, Vector],
            ToolId::Metadata => &[Image, Animated, Video, Audio, Pdf],
            ToolId::ColorPicker => &[Image, Animated],
            ToolId::SpriteSheet => &[Image, Animated, Video],
            ToolId::PdfEditor => &[Pdf],
            ToolId::Editor => &[Image],
            // Typed or pasted text; pictures for the ASCII tab.
            ToolId::TextStyler => &[Image, Animated],
            ToolId::Repix => &[Image],
            // Drawn in the tool, no files.
            ToolId::FontMaker => &[],
            // Pasted links, no files.
            ToolId::Downloader => &[],
        }
    }

    /// Whether the tool may appear in the Explorer right-click menu at all.
    pub fn in_explorer(self) -> bool {
        !matches!(self, ToolId::Editor | ToolId::TextStyler | ToolId::FontMaker | ToolId::Downloader)
    }

    /// Short suffix for output names: `photo_compressed.png` reads better than
    /// `photo_compress.png`.
    pub fn file_suffix(self) -> &'static str {
        match self {
            ToolId::Compress => "compressed",
            ToolId::CropStretch => "cropped",
            ToolId::Converter => "converted",
            ToolId::Upscale => "upscaled",
            ToolId::TextureRipper => "ripped",
            ToolId::RemoveBackground => "nobg",
            ToolId::IcoGenerator => "icon",
            ToolId::Metadata => "clean",
            ToolId::ColorPicker => "palette",
            ToolId::SpriteSheet => "sheet",
            ToolId::PdfEditor => "edited",
            ToolId::Editor => "edited",
            ToolId::TextStyler => "styled",
            ToolId::Repix => "pixel",
            ToolId::FontMaker => "font",
            ToolId::Downloader => "downloaded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolStatus {
    /// Usable end to end.
    Ready,
    /// Partly working; the UI shows a "preview" badge.
    Preview,
    /// Exists only in the roadmap; the UI shows the card with a phase badge.
    Planned,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: ToolId,
    pub status: ToolStatus,
    /// Roadmap phase the tool is scheduled in (ROADMAP.md).
    pub phase: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for t in ToolId::ALL {
            assert_eq!(ToolId::parse(t.as_str()), Some(t));
            let json = serde_json::to_string(&t).unwrap();
            assert_eq!(json, format!("\"{}\"", t.as_str()));
        }
    }

    #[test]
    fn old_resize_id_opens_crop_stretch() {
        assert_eq!(ToolId::parse("resize"), Some(ToolId::CropStretch));
        assert_eq!(serde_json::from_str::<ToolId>("\"resize\"").unwrap(), ToolId::CropStretch);
    }
}
