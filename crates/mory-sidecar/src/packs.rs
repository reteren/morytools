//! Where packs live and how a tool finds its executable.
//!
//! Layout (docs/ARCHITECTURE.md, "Пакеты"):
//!
//! ```text
//! <local>/packs/   (mory_core::paths: %LOCALAPPDATA%/morytools on Windows)
//!   ffmpeg\        pack.json  bin\ffmpeg.exe  bin\ffprobe.exe  LICENSE*
//!   realesrgan\    pack.json  bin\realesrgan-ncnn-vulkan.exe  models\*.param|*.bin
//!   onnxruntime\   pack.json  bin\onnxruntime.dll  bin\DirectML.dll
//!   birefnet\      pack.json  models\birefnet.onnx      (one pack per model)
//!   sam2\          pack.json  models\encoder.onnx  models\decoder.onnx
//!   libreoffice\   pack.json  program\soffice.com  share\…  (LibreOffice as installed)
//!   mupdf\         pack.json  bin\mutool.exe
//!   calibre\       pack.json  ebook-convert.exe  app\…   (Calibre as installed)
//!   inkscape\      pack.json  bin\inkscape.com  lib\…  share\…
//!   ghostscript\   pack.json  bin\gswin64c.exe  bin\gsdll64.dll  Init\  Font\ …
//!   uniconvertor\  pack.json  uniconvertor.exe  python27.dll  libs\  dlls\ …
//!   pandoc\        pack.json  bin\pandoc.exe
//!   yt-dlp\       pack.json  bin\yt-dlp.exe  (replaced by its updates, ytdlp.rs)
//!   deno\         pack.json  bin\deno.exe
//!   ocr-eng\       pack.json  tessdata\eng.traineddata   (one pack per OCR language)
//!   ...
//! ```
//!
//! Download/verify/install is Phase 6 work; this module is the read side every
//! tool needs from day one.

use std::path::{Path, PathBuf};

use mory_core::{MoryError, MoryResult};

/// Known packs. The id is the folder name and the release-asset prefix.
pub const FFMPEG: &str = "ffmpeg";
pub const REALESRGAN: &str = "realesrgan";
pub const GIFSICLE: &str = "gifsicle";
pub const ONNXRUNTIME: &str = "onnxruntime";
/// Remove-background models, one pack each (they are hundreds of MB).
pub const BIREFNET: &str = "birefnet";
/// SAM 2: what the Keep / Remove brush asks for the thing under it (D-106).
pub const SAM2: &str = "sam2";
/// Documents: LibreOffice headless (Converter 10c).
pub const LIBREOFFICE: &str = "libreoffice";
/// PDF / XPS rendering and pictures → PDF: MuPDF's mutool (Converter 10c).
pub const MUPDF: &str = "mupdf";
/// E-books: Calibre's ebook-convert (Converter 10d).
pub const CALIBRE: &str = "calibre";
/// Vector graphics: Inkscape's command line (Converter 10e).
pub const INKSCAPE: &str = "inkscape";
/// PostScript and EPS: Ghostscript (Converter 10e).
pub const GHOSTSCRIPT: &str = "ghostscript";
/// SK, SK1, FIG, CGM: the sK1 project's UniConvertor (Converter 10f).
pub const UNICONVERTOR: &str = "uniconvertor";
/// DocBook: pandoc (Converter 10f).
pub const PANDOC: &str = "pandoc";
/// Downloads from YouTube, TikTok, Instagram and Facebook (Downloader).
pub const YTDLP: &str = "yt-dlp";
/// The JavaScript runtime yt-dlp needs for YouTube (Downloader).
pub const DENO: &str = "deno";
/// OCR languages for the Tesseract inside MuPDF (PDF Editor), one pack each:
/// `ocr-<code>` with `tessdata\<code>.traineddata`. Display order.
pub const OCR_LANGUAGES: &[&str] =
    &["eng", "rus", "ukr", "deu", "fra", "spa", "ita", "por", "pol", "chi_sim", "jpn", "kor"];

/// The pack id of an OCR language.
pub fn ocr_pack(lang: &str) -> String {
    format!("ocr-{lang}")
}

#[derive(Debug, Clone)]
pub struct Packs {
    root: PathBuf,
}

impl Packs {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self, pack: &str) -> PathBuf {
        self.root.join(pack)
    }

    pub fn is_installed(&self, pack: &str) -> bool {
        self.dir(pack).join("pack.json").is_file()
    }

    /// `packs\<pack>\bin\<exe>.exe`, or `PackMissing`.
    pub fn exe(&self, pack: &str, exe: &str) -> MoryResult<PathBuf> {
        let file = if cfg!(windows) { format!("{exe}.exe") } else { exe.to_string() };
        let path = self.dir(pack).join("bin").join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(pack.to_string()))
        }
    }

    pub fn ffmpeg(&self) -> MoryResult<PathBuf> {
        self.exe(FFMPEG, "ffmpeg")
    }

    pub fn ffprobe(&self) -> MoryResult<PathBuf> {
        self.exe(FFMPEG, "ffprobe")
    }

    pub fn realesrgan(&self) -> MoryResult<PathBuf> {
        self.exe(REALESRGAN, "realesrgan-ncnn-vulkan")
    }

    /// `packs\libreoffice\program\soffice.com` (the console front end, which
    /// waits for the conversion), or `PackMissing`.
    pub fn soffice(&self) -> MoryResult<PathBuf> {
        let file = if cfg!(target_os = "macos") {
            "LibreOffice.app/Contents/MacOS/soffice"
        } else {
            "program/soffice.com"
        };
        let path = self.dir(LIBREOFFICE).join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(LIBREOFFICE.to_string()))
        }
    }

    /// Installed OCR languages: code → its `.traineddata`, in display order.
    pub fn ocr_languages(&self) -> Vec<(String, PathBuf)> {
        OCR_LANGUAGES
            .iter()
            .filter(|l| self.is_installed(&ocr_pack(l)))
            .map(|l| {
                (l.to_string(), self.dir(&ocr_pack(l)).join("tessdata").join(format!("{l}.traineddata")))
            })
            .filter(|(_, f)| f.is_file())
            .collect()
    }

    pub fn mutool(&self) -> MoryResult<PathBuf> {
        self.exe(MUPDF, "mutool")
    }

    /// `packs\inkscape\bin\inkscape.com`, the console front end (waits and
    /// prints), or `PackMissing`.
    pub fn inkscape(&self) -> MoryResult<PathBuf> {
        let file = if cfg!(target_os = "macos") {
            "Inkscape.app/Contents/MacOS/inkscape"
        } else {
            "bin/inkscape.com"
        };
        let path = self.dir(INKSCAPE).join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(INKSCAPE.to_string()))
        }
    }

    pub fn ghostscript(&self) -> MoryResult<PathBuf> {
        self.exe(GHOSTSCRIPT, if cfg!(windows) { "gswin64c" } else { "gs" })
    }

    /// `packs\uniconvertor\uniconvertor.exe` (its Python and libraries sit
    /// next to it), or `PackMissing`.
    pub fn uniconvertor(&self) -> MoryResult<PathBuf> {
        let path = self.dir(UNICONVERTOR).join("uniconvertor.exe");
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(UNICONVERTOR.to_string()))
        }
    }

    pub fn ytdlp(&self) -> MoryResult<PathBuf> {
        self.exe(YTDLP, "yt-dlp")
    }

    pub fn deno(&self) -> MoryResult<PathBuf> {
        self.exe(DENO, "deno")
    }

    pub fn pandoc(&self) -> MoryResult<PathBuf> {
        self.exe(PANDOC, "pandoc")
    }

    /// `packs\calibre\ebook-convert.exe` (it finds its `app` folder next to
    /// itself), or `PackMissing`.
    pub fn ebook_convert(&self) -> MoryResult<PathBuf> {
        let file = if cfg!(target_os = "macos") {
            "calibre.app/Contents/MacOS/ebook-convert"
        } else {
            "ebook-convert.exe"
        };
        let path = self.dir(CALIBRE).join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(CALIBRE.to_string()))
        }
    }

    /// `packs\onnxruntime\bin\onnxruntime.dll` (`libonnxruntime.dylib` on a
    /// Mac), or `PackMissing`.
    pub fn onnxruntime(&self) -> MoryResult<PathBuf> {
        let file = if cfg!(target_os = "macos") { "libonnxruntime.dylib" } else { "onnxruntime.dll" };
        let path = self.dir(ONNXRUNTIME).join("bin").join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(ONNXRUNTIME.to_string()))
        }
    }
}
