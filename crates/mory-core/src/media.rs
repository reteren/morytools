//! What kind of file is this, judged by extension.
//!
//! Good enough to decide which tools to offer. Tools that actually decode a
//! file still sniff its content (`image::ImageReader::with_guessed_format`,
//! `ffprobe`), because extensions lie.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaKind {
    /// Still raster image.
    Image,
    /// GIF / APNG / animated WebP. Treated as an image by image tools and as a
    /// clip by Crop & Stretch and the converter.
    Animated,
    Video,
    Audio,
    Vector,
    Pdf,
    Document,
    Ebook,
    Unknown,
}

const IMAGE: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "webp", "bmp", "tif", "tiff", "tga", "ico", "cur", "dds", "hdr", "avif",
    "heic", "heif", "psd", "psb", "qoi",
];
const ANIMATED: &[&str] = &["gif", "apng"];
const VIDEO: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "wmv", "flv", "m4v", "mpg", "mpeg", "ts", "3gp"];
const AUDIO: &[&str] = &["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma", "aiff", "aif"];
const VECTOR: &[&str] = &["svg", "ai", "eps", "ps", "wmf", "emf", "plt", "cgm", "fig", "sk", "sk1"];
const DOCUMENT: &[&str] = &[
    "doc", "docx", "docm", "dot", "dotx", "odt", "rtf", "xps", "sxw", "djvu", "djv", "kwd", "dbk", "aw",
    "abw", "zabw", "txt", "xls", "xlsx", "ods", "ppt", "pptx", "odp", "html", "htm",
];
const EBOOK: &[&str] = &["epub", "mobi", "pdb", "azw3", "fb2", "lrf", "tcr", "rb", "snb"];

/// Lower-case extension without the dot, or "" when there is none.
pub fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default()
}

impl MediaKind {
    pub fn from_extension(ext: &str) -> MediaKind {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        let e = ext.as_str();
        if IMAGE.contains(&e) {
            MediaKind::Image
        } else if ANIMATED.contains(&e) {
            MediaKind::Animated
        } else if VIDEO.contains(&e) {
            MediaKind::Video
        } else if AUDIO.contains(&e) {
            MediaKind::Audio
        } else if e == "pdf" {
            MediaKind::Pdf
        } else if VECTOR.contains(&e) {
            MediaKind::Vector
        } else if DOCUMENT.contains(&e) {
            MediaKind::Document
        } else if EBOOK.contains(&e) {
            MediaKind::Ebook
        } else {
            MediaKind::Unknown
        }
    }

    pub fn from_path(path: &Path) -> MediaKind {
        MediaKind::from_extension(&extension(path))
    }

    /// Extensions that map to this kind (lower case, no dot). The Explorer
    /// menu is registered per extension from these lists.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            MediaKind::Image => IMAGE,
            MediaKind::Animated => ANIMATED,
            MediaKind::Video => VIDEO,
            MediaKind::Audio => AUDIO,
            MediaKind::Vector => VECTOR,
            MediaKind::Pdf => &["pdf"],
            MediaKind::Document => DOCUMENT,
            MediaKind::Ebook => EBOOK,
            MediaKind::Unknown => &[],
        }
    }

    /// Raster content an image tool can open (still or animated).
    pub fn is_raster(self) -> bool {
        matches!(self, MediaKind::Image | MediaKind::Animated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_extensions() {
        assert_eq!(MediaKind::from_extension("PNG"), MediaKind::Image);
        assert_eq!(MediaKind::from_extension(".gif"), MediaKind::Animated);
        assert_eq!(MediaKind::from_extension("mp4"), MediaKind::Video);
        assert_eq!(MediaKind::from_extension("flac"), MediaKind::Audio);
        assert_eq!(MediaKind::from_extension("pdf"), MediaKind::Pdf);
        assert_eq!(MediaKind::from_extension("svg"), MediaKind::Vector);
        assert_eq!(MediaKind::from_extension("epub"), MediaKind::Ebook);
        assert_eq!(MediaKind::from_extension("xyz"), MediaKind::Unknown);
    }

    #[test]
    fn extension_lists_round_trip() {
        for kind in [
            MediaKind::Image,
            MediaKind::Animated,
            MediaKind::Video,
            MediaKind::Audio,
            MediaKind::Vector,
            MediaKind::Pdf,
            MediaKind::Document,
            MediaKind::Ebook,
        ] {
            for ext in kind.extensions() {
                assert_eq!(MediaKind::from_extension(ext), kind, "{ext}");
            }
        }
    }

    #[test]
    fn extension_is_lowercased() {
        assert_eq!(extension(Path::new(r"C:\a\B.JPEG")), "jpeg");
        assert_eq!(extension(Path::new("noext")), "");
    }
}
