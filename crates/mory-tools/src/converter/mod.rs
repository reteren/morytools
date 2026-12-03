//! Converter — from format to format. Spec: docs/tools/converter.md.
//!
//! Engines (`ENGINES`, in order of preference) say what they make out of
//! which extension; `run` hands a pair to the first engine that takes it:
//!
//! * `animation` — GIF ↔ animated WebP and frames, in Rust;
//! * `ffmpeg` (10b) — video and audio through the FFmpeg pack;
//! * `mupdf` (10c) — PDF / XPS pages as pictures, pictures → PDF;
//! * `office` (10c) — documents, spreadsheets, slides: LibreOffice;
//! * `calibre` (10d) — e-books: Calibre's ebook-convert;
//! * `ghostscript`, `inkscape` (10e) — PostScript, EPS, vector formats;
//! * `djvu` (10f, built in), `uniconvertor` and `pandoc` (10f) — DjVu, old
//!   vector formats, DocBook; old word processors and readers go through
//!   the LibreOffice and Calibre engines;
//! * `Images` (10a) — pictures, below.
//!
//! When no engine makes a pair, a chain of two through PDF or PNG may
//! (`CHAINS`): DOCX → PDF → JPG pages, WebP → PNG → PDF.
//!
//! 10a, pictures, all built in: every format below is decoded into pixels
//! (EXIF orientation applied) and encoded into the target. Metadata does not
//! survive (Q2); a non-sRGB colour profile does where the target can carry
//! it (PNG, JPEG, TIFF). Animations become their first frame here; animated
//! GIF ↔ WebP and video belong to 10b (FFmpeg).
//!
//! Readers: `image` for the common formats, `image_dds` for DDS (BCn too),
//! `psd` for the flattened PSD, `resvg` for SVG, `ico` for ICO / CUR, and
//! Windows Imaging Component for HEIC / HEIF and AVIF.

pub mod animation;
pub mod calibre;
pub mod djvu;
pub mod ffmpeg;
pub mod hpgl;
pub mod mupdf;
pub mod office;
pub mod pandoc;
pub mod uniconv;
pub mod vector;
#[cfg(windows)]
mod wic;
pub mod wordproc;

use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use image::codecs::avif::AvifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};

use crate::compress::{self, WebpOptions};
use crate::ico_generator::{self, IcoOutput, IcoParams};
use crate::imageio;

/// What the picture engine reads (lower case, no dot).
pub const READ: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "webp", "avif", "gif", "bmp", "tif", "tiff", "tga", "ico", "cur", "dds",
    "hdr", "qoi", "heic", "heif", "psd", "psb", "svg",
];

/// What the picture engine writes, in the order the UI offers them.
/// Pictures also go into SVG: embedded as they are, or traced into paths.
pub const WRITE_SVG: &str = "svg";

pub const WRITE: &[&str] =
    &["png", "jpg", "webp", "avif", "gif", "bmp", "tiff", "tga", "ico", "cur", "dds", "hdr", "qoi"];

/// One name per format: `jpeg` is `jpg`, `tif` is `tiff`.
fn canonical(ext: &str) -> &str {
    match ext {
        "jpeg" | "jfif" => "jpg",
        "tif" => "tiff",
        "heif" => "heic",
        other => other,
    }
}

/// A way to turn files of some formats into others (spec, "Архитектура").
pub trait Engine: Sync {
    fn id(&self) -> &'static str;
    /// The pack it needs, if any.
    fn pack(&self) -> Option<&'static str>;
    /// Formats it makes out of a file with extension `ext` (lower case).
    fn targets(&self, ext: &str) -> Vec<&'static str>;
}

/// 10a: pictures, built in.
struct Images;

impl Engine for Images {
    fn id(&self) -> &'static str {
        "builtin-image"
    }
    fn pack(&self) -> Option<&'static str> {
        None
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        if !READ.contains(&ext) {
            return Vec::new();
        }
        let mut t: Vec<&'static str> = WRITE.iter().copied().filter(|t| *t != canonical(ext)).collect();
        if ext != "svg" {
            t.push(WRITE_SVG);
        }
        t
    }
}

/// Animations frame by frame, built in.
struct Animation;

impl Engine for Animation {
    fn id(&self) -> &'static str {
        "builtin-animation"
    }
    fn pack(&self) -> Option<&'static str> {
        None
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        match ext {
            "gif" => vec!["webp", "zip"],
            "webp" => vec!["gif", "zip"],
            "zip" => vec!["gif", "webp"],
            _ => Vec::new(),
        }
    }
}

/// 10b: the FFmpeg pack.
struct FfmpegEngine;

impl Engine for FfmpegEngine {
    fn id(&self) -> &'static str {
        "ffmpeg"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("ffmpeg")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        let others = |list: &[&'static str]| list.iter().copied().filter(|t| *t != ext).collect::<Vec<_>>();
        if ffmpeg::is_video(ext) {
            let mut t = others(ffmpeg::VIDEO_OUT);
            t.extend(["gif", "webp", "zip"]);
            t.extend(ffmpeg::AUDIO_OUT);
            t
        } else if ffmpeg::is_audio(ext) {
            others(ffmpeg::AUDIO_OUT)
        } else if matches!(ext, "gif" | "webp" | "zip") {
            ffmpeg::VIDEO_OUT.to_vec()
        } else {
            Vec::new()
        }
    }
}

/// 10c: PDF and XPS pages, pictures → PDF (the MuPDF pack).
struct MupdfEngine;

impl Engine for MupdfEngine {
    fn id(&self) -> &'static str {
        "mupdf"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("mupdf")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        mupdf::targets(ext)
    }
}

/// 10c: documents (the LibreOffice pack).
struct OfficeEngine;

impl Engine for OfficeEngine {
    fn id(&self) -> &'static str {
        "libreoffice"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("libreoffice")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        office::targets(ext)
    }
}

/// 10d: e-books (the Calibre pack).
struct CalibreEngine;

impl Engine for CalibreEngine {
    fn id(&self) -> &'static str {
        "calibre"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("calibre")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        calibre::targets(ext)
    }
}

/// 10e: PostScript and EPS (the Ghostscript pack).
struct GhostscriptEngine;

impl Engine for GhostscriptEngine {
    fn id(&self) -> &'static str {
        "ghostscript"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("ghostscript")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        vector::gs_targets(ext)
    }
}

/// 10e: vector formats (the Inkscape pack).
struct InkscapeEngine;

impl Engine for InkscapeEngine {
    fn id(&self) -> &'static str {
        "inkscape"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("inkscape")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        vector::inkscape_targets(ext)
    }
}

/// 10f: DjVu, in process.
struct DjvuEngine;

impl Engine for DjvuEngine {
    fn id(&self) -> &'static str {
        "builtin-djvu"
    }
    fn pack(&self) -> Option<&'static str> {
        None
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        djvu::targets(ext)
    }
}

/// 10f: SK, SK1, FIG, CGM (the UniConvertor pack).
struct UniconvEngine;

impl Engine for UniconvEngine {
    fn id(&self) -> &'static str {
        "uniconvertor"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("uniconvertor")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        // There is no UniConvertor for macOS: its formats are not offered there.
        if cfg!(target_os = "macos") {
            return Vec::new();
        }
        uniconv::targets(ext)
    }
}

/// 10f: DocBook (the pandoc pack).
struct PandocEngine;

impl Engine for PandocEngine {
    fn id(&self) -> &'static str {
        "pandoc"
    }
    fn pack(&self) -> Option<&'static str> {
        Some("pandoc")
    }
    fn targets(&self, ext: &str) -> Vec<&'static str> {
        pandoc::targets(ext)
    }
}

/// In order of preference for a pair more than one engine makes. Pictures
/// before Inkscape: SVG → PNG is instant in process.
pub static ENGINES: &[&dyn Engine] = &[
    &Animation,
    &FfmpegEngine,
    &MupdfEngine,
    &OfficeEngine,
    &CalibreEngine,
    &Images,
    &GhostscriptEngine,
    &InkscapeEngine,
    &DjvuEngine,
    &UniconvEngine,
    &PandocEngine,
];

/// Two-step routes: through this format, only to these targets.
const CHAINS: &[(&str, &[&str])] = &[
    ("pdf", &["png", "jpg"]),
    ("png", &["pdf"]),
    // EPS / PS (and documents) into vector formats: a PDF first.
    ("pdf", &["svg", "emf", "wmf", "eps", "ps", "plt"]),
    // DocBook into PDF: pandoc's DOCX, then LibreOffice.
    ("docx", &["pdf"]),
];

/// A format a file converts into, and the packs that takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    pub format: &'static str,
    pub packs: Vec<&'static str>,
}

/// Every format the converter writes, with its group for the UI
/// (`image`, `video`, `audio`, `frames`, `document`, `sheet`, `slides`, `ebook`, `vector`),
/// in display order.
pub fn formats() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&'static str, &'static str)> = WRITE.iter().map(|f| (*f, "image")).collect();
    out.extend(["pdf", "docx", "odt", "rtf", "doc", "txt", "html", "dbk"].map(|f| (f, "document")));
    out.extend(["xlsx", "ods", "xls", "csv"].map(|f| (f, "sheet")));
    out.extend(["pptx", "odp", "ppt"].map(|f| (f, "slides")));
    out.extend(calibre::BOOKS.iter().map(|f| (*f, "ebook")));
    out.extend(["svg", "eps", "ps", "emf", "wmf", "plt"].map(|f| (f, "vector")));
    if !cfg!(target_os = "macos") {
        out.extend(["cgm", "sk", "sk1", "fig"].map(|f| (f, "vector")));
    }
    out.extend(ffmpeg::VIDEO_OUT.iter().map(|f| (*f, "video")));
    out.extend(ffmpeg::AUDIO_OUT.iter().map(|f| (*f, "audio")));
    out.push(("zip", "frames"));
    out
}

/// How a pair is made.
enum Route {
    Direct(&'static dyn Engine),
    /// First engine to `mid`, second from `mid` to the target.
    Chain(&'static dyn Engine, &'static str, &'static dyn Engine),
}

fn first_engine(ext: &str, target: &str) -> Option<&'static dyn Engine> {
    ENGINES.iter().copied().find(|e| e.targets(ext).contains(&target))
}

fn chain(ext: &str, target: &str) -> Option<Route> {
    CHAINS.iter().find_map(|(mid, to)| {
        if !to.contains(&target) || ext == *mid || canonical(ext) == target {
            return None;
        }
        let a = first_engine(ext, mid)?;
        let b = first_engine(mid, target)?;
        // Only through a picture of the whole file, or a PDF: not through
        // a video's first frame or the like, nor a scanned DjVu into vector.
        (!matches!(a.id(), "ffmpeg" | "builtin-djvu")).then_some(Route::Chain(a, mid, b))
    })
}

fn packs_of(route: &Route) -> Vec<&'static str> {
    let mut packs = Vec::new();
    let engines: Vec<&dyn Engine> = match route {
        Route::Direct(e) => vec![*e],
        Route::Chain(a, _, b) => vec![*a, *b],
    };
    for e in engines {
        if let Some(p) = e.pack() {
            if !packs.contains(&p) {
                packs.push(p);
            }
        }
    }
    packs
}

fn normalized(ext: &str) -> String {
    ext.trim_start_matches('.').to_ascii_lowercase()
}

/// What a file with extension `ext` converts into, in `formats()` order;
/// empty when no engine reads it.
pub fn targets(ext: &str) -> Vec<Target> {
    let ext = normalized(ext);
    let mut found: Vec<Target> = Vec::new();
    for engine in ENGINES {
        for format in engine.targets(&ext) {
            if !found.iter().any(|t| t.format == format) {
                found.push(Target { format, packs: engine.pack().into_iter().collect() });
            }
        }
    }
    for (_, to) in CHAINS {
        for format in to.iter().copied() {
            if found.iter().any(|t| t.format == format) {
                continue;
            }
            if let Some(route) = chain(&ext, format) {
                found.push(Target { format, packs: packs_of(&route) });
            }
        }
    }
    let order = formats();
    found.sort_by_key(|t| order.iter().position(|(f, _)| *f == t.format).unwrap_or(usize::MAX));
    found
}

pub fn reads(ext: &str) -> bool {
    !targets(ext).is_empty()
}

/// Reading this file at all takes the FFmpeg pack.
pub fn input_needs_ffmpeg(ext: &str) -> bool {
    let ext = normalized(ext);
    ffmpeg::is_video(&ext) || ffmpeg::is_audio(&ext)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DdsFormat {
    /// DXT1: RGB with 1-bit alpha, smallest.
    Bc1,
    /// DXT5: RGBA.
    Bc3,
    /// Best quality RGBA (DirectX 11+).
    #[default]
    Bc7,
    /// Uncompressed RGBA8.
    Rgba,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GifDither {
    /// FFmpeg's default: fine noise, smallest banding.
    #[default]
    Sierra,
    /// Ordered pattern: compresses best.
    Bayer,
    FloydSteinberg,
    None,
}

/// A picture into SVG.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SvgMode {
    /// The pixels inside an SVG, exactly.
    #[default]
    Embed,
    /// Traced into coloured shapes (logos, drawings, pixel art).
    Trace,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConvertParams {
    /// JPEG quality, 1–100.
    pub jpeg_quality: u8,
    /// Under transparent pixels for targets without alpha (JPEG, HDR).
    pub background: [u8; 3],
    pub webp_lossless: bool,
    /// Lossy WebP quality, 0–100.
    pub webp_quality: u8,
    /// AVIF quality 1–100 and encoder speed 1 (slow, small) – 10 (fast).
    pub avif_quality: u8,
    pub avif_speed: u8,
    pub dds_format: DdsFormat,
    pub dds_mipmaps: bool,
    /// SVG input: drawn at its own size times this.
    pub svg_scale: f32,
    /// Video quality 0–100 (100 best) when it has to be encoded.
    pub video_quality: u8,
    /// Copy streams the target container can hold instead of encoding them.
    pub remux: bool,
    /// Audio bit rate when it is encoded, kbit/s.
    pub audio_kbps: u32,
    /// Video → GIF / WebP: frames per second and width (0 = the source's).
    pub anim_fps: f64,
    pub anim_width: u32,
    pub gif_dither: GifDither,
    /// GIF / WebP repeat forever (otherwise play once).
    pub loop_forever: bool,
    /// Frames: keep every N-th.
    pub every_nth: u32,
    /// Part of a video or animation, ms.
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    /// A zip of frames plays at this rate.
    pub frames_fps: f64,
    /// Never use the graphics card for video.
    pub cpu_only: bool,
    /// PDF / XPS pages as pictures: dots per inch.
    pub pdf_dpi: u32,
    pub svg_mode: SvgMode,
}

impl Default for ConvertParams {
    fn default() -> Self {
        Self {
            jpeg_quality: 100,
            background: [255, 255, 255],
            webp_lossless: false,
            webp_quality: 100,
            avif_quality: 100,
            avif_speed: 6,
            dds_format: DdsFormat::Bc7,
            dds_mipmaps: true,
            svg_scale: 1.0,
            video_quality: 80,
            remux: true,
            audio_kbps: 192,
            anim_fps: 15.0,
            anim_width: 480,
            gif_dither: GifDither::Sierra,
            loop_forever: true,
            every_nth: 1,
            start_ms: None,
            end_ms: None,
            frames_fps: 12.0,
            cpu_only: false,
            pdf_dpi: 150,
            svg_mode: SvgMode::Embed,
        }
    }
}

/// The FFmpeg pack's programs, when it is installed.
pub struct Media {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// The programs of every pack that is installed.
#[derive(Default)]
pub struct Tools {
    pub media: Option<Media>,
    pub soffice: Option<PathBuf>,
    pub mutool: Option<PathBuf>,
    pub ebook_convert: Option<PathBuf>,
    pub inkscape: Option<PathBuf>,
    pub ghostscript: Option<PathBuf>,
    pub uniconvertor: Option<PathBuf>,
    pub pandoc: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertOutcome {
    /// Where the result is: the output path, or a zip next to it when a
    /// document of many pages became pictures.
    #[serde(skip)]
    pub path: PathBuf,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
}

// ---- reading ---------------------------------------------------------------------------

/// Pixels plus the colour profile worth keeping (not sRGB: that is assumed).
pub struct Decoded {
    pub image: DynamicImage,
    pub icc: Option<Vec<u8>>,
}

fn plain(image: DynamicImage) -> Decoded {
    Decoded { image, icc: None }
}

fn decode_svg(path: &Path, scale: f32) -> MoryResult<Decoded> {
    use resvg::tiny_skia;
    if !(0.01..=64.0).contains(&scale) {
        return Err(MoryError::InvalidParams("SVG scale must be 0.01–64".into()));
    }
    let tree = ico_generator::svg_tree(path)?;
    let size = tree.size();
    let w = (size.width() * scale).round().max(1.0) as u32;
    let h = (size.height() * scale).round().max(1.0) as u32;
    if w > 16_384 || h > 16_384 {
        return Err(MoryError::InvalidParams("the SVG would be larger than 16384 px".into()));
    }
    let mut pixmap =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| MoryError::Image("svg: empty size".into()))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let rgba = RgbaImage::from_raw(w, h, pixmap.take_demultiplied())
        .ok_or_else(|| MoryError::Image("svg: bad pixel buffer".into()))?;
    Ok(plain(DynamicImage::ImageRgba8(rgba)))
}

fn decode_dds(path: &Path) -> MoryResult<Decoded> {
    let dds = image_dds::ddsfile::Dds::read(BufReader::new(File::open(path)?))
        .map_err(|e| MoryError::Image(format!("DDS: {e}")))?;
    let rgba = image_dds::image_from_dds(&dds, 0).map_err(|e| MoryError::Image(format!("DDS: {e}")))?;
    Ok(plain(DynamicImage::ImageRgba8(rgba)))
}

fn decode_psd(path: &Path) -> MoryResult<Decoded> {
    let parsed = psd::Psd::from_bytes(&fs::read(path)?)
        .map_err(|e| MoryError::Image(format!("PSD: {e}")))
        .and_then(|psd| {
            RgbaImage::from_raw(psd.width(), psd.height(), psd.rgba())
                .ok_or_else(|| MoryError::Image("PSD: bad pixel buffer".into()))
        });
    // PSB (and what the psd crate cannot read): the picture Photoshop stored.
    let rgba = match parsed {
        Ok(rgba) => rgba,
        Err(e) => {
            let ctx = mory_core::JobContext::new(mory_core::CancelToken::new(), |_| {});
            crate::editor::psd::merged_image(path, &ctx).map_err(|_| e)?
        }
    };
    Ok(plain(DynamicImage::ImageRgba8(rgba)))
}

#[cfg(windows)]
fn decode_wic(path: &Path) -> MoryResult<Decoded> {
    Ok(plain(DynamicImage::ImageRgba8(wic::decode(path)?)))
}

/// macOS: ImageIO through the system's `sips`, which reads HEIC and AVIF
/// (macOS 13+) into a PNG next to nothing of the user's (a temp folder).
#[cfg(target_os = "macos")]
fn decode_wic(path: &Path) -> MoryResult<Decoded> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let png = std::env::temp_dir().join("morytools").join(format!(
        "sips-{}-{}.png",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    if let Some(dir) = png.parent() {
        fs::create_dir_all(dir)?;
    }
    let out = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "png"])
        .arg(path)
        .arg("--out")
        .arg(&png)
        .output()?;
    let image = if out.status.success() && png.is_file() {
        image::open(&png).map_err(crate::imageio::img_err)
    } else {
        tracing::warn!(
            "sips could not read .{}: {}",
            media::extension(path),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Err(MoryError::CodecMissing(media::extension(path)))
    };
    let _ = fs::remove_file(&png);
    Ok(plain(DynamicImage::ImageRgba8(image?.to_rgba8())))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn decode_wic(path: &Path) -> MoryResult<Decoded> {
    Err(MoryError::CodecMissing(media::extension(path)))
}

/// The first image of any readable file, upright.
pub fn decode(path: &Path, params: &ConvertParams) -> MoryResult<Decoded> {
    match canonical(&media::extension(path)) {
        "svg" => decode_svg(path, params.svg_scale),
        "dds" => decode_dds(path),
        "psd" | "psb" => decode_psd(path),
        "heic" | "avif" => decode_wic(path),
        "ico" | "cur" => {
            let largest = ico_generator::entries(path)?
                .into_iter()
                .max_by_key(|e| e.image.width() * e.image.height())
                .ok_or_else(|| MoryError::Image("the icon has no images".into()))?;
            Ok(plain(DynamicImage::ImageRgba8(largest.image)))
        }
        _ => {
            let reader = ImageReader::open(path)?.with_guessed_format()?;
            let mut decoder = reader.into_decoder().map_err(imageio::img_err)?;
            let orientation = decoder.orientation().map_err(imageio::img_err)?;
            let icc = decoder.icc_profile().ok().flatten().filter(|icc| !compress::is_srgb(icc));
            let mut image = DynamicImage::from_decoder(decoder).map_err(imageio::img_err)?;
            image.apply_orientation(orientation);
            Ok(Decoded { image, icc })
        }
    }
}

// ---- writing ---------------------------------------------------------------------------

/// RGBA blended over `bg`, for targets without alpha.
fn flatten(image: &DynamicImage, bg: [u8; 3]) -> image::RgbImage {
    let rgba = image.to_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let Rgba([r, g, b, a]) = *rgba.get_pixel(x, y);
        let mix = |c: u8, under: u8| {
            ((u16::from(c) * u16::from(a) + u16::from(under) * (255 - u16::from(a)) + 127) / 255) as u8
        };
        image::Rgb([mix(r, bg[0]), mix(g, bg[1]), mix(b, bg[2])])
    })
}

/// Writes `image` with `encoder`, embedding `icc` when the encoder can.
fn with_icc<E: ImageEncoder>(mut encoder: E, image: &DynamicImage, icc: Option<&[u8]>) -> MoryResult<()> {
    if let Some(icc) = icc {
        // Unsupported by an encoder is not an error: the colours just stay unmanaged.
        let _ = encoder.set_icc_profile(icc.to_vec());
    }
    encoder
        .write_image(image.as_bytes(), image.width(), image.height(), image.color().into())
        .map_err(imageio::img_err)
}

fn encode(
    decoded: &Decoded,
    target: &str,
    output: &Path,
    p: &ConvertParams,
    ctx: &JobContext,
) -> MoryResult<()> {
    let image = &decoded.image;
    let icc = decoded.icc.as_deref();
    let file = || -> MoryResult<BufWriter<File>> { Ok(BufWriter::new(File::create(output)?)) };
    let simple = |img: DynamicImage, format: ImageFormat| {
        img.save_with_format(output, format).map_err(imageio::img_err)
    };
    match target {
        "png" => {
            // PNG takes 8 and 16 bits; float goes down to 16.
            let image = match image {
                DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
                    &DynamicImage::ImageRgba16(image.to_rgba16())
                }
                other => other,
            };
            with_icc(PngEncoder::new(file()?), image, icc)
        }
        "jpg" => {
            let rgb = DynamicImage::ImageRgb8(flatten(image, p.background));
            with_icc(JpegEncoder::new_with_quality(file()?, p.jpeg_quality.clamp(1, 100)), &rgb, icc)
        }
        "webp" => {
            let opts = if p.webp_lossless {
                WebpOptions { quality: 100.0, method: 6, lossless: true, near_lossless: 100, exact: false }
            } else {
                WebpOptions {
                    quality: f32::from(p.webp_quality.min(100)),
                    method: 5,
                    lossless: false,
                    near_lossless: 100,
                    exact: false,
                }
            };
            fs::write(output, compress::webp::encode_still(&image.to_rgba8(), &opts)?)?;
            Ok(())
        }
        "avif" => {
            let rgba = DynamicImage::ImageRgba8(image.to_rgba8());
            let encoder = AvifEncoder::new_with_speed_quality(
                file()?,
                p.avif_speed.clamp(1, 10),
                p.avif_quality.clamp(1, 100),
            );
            with_icc(encoder, &rgba, None)
        }
        "gif" => imageio::save_gif_frames(vec![image::Frame::new(image.to_rgba8())], output),
        "bmp" => simple(DynamicImage::ImageRgba8(image.to_rgba8()), ImageFormat::Bmp),
        "tga" => simple(DynamicImage::ImageRgba8(image.to_rgba8()), ImageFormat::Tga),
        "qoi" => simple(DynamicImage::ImageRgba8(image.to_rgba8()), ImageFormat::Qoi),
        "hdr" => {
            let rgb = DynamicImage::ImageRgb8(flatten(image, p.background));
            simple(DynamicImage::ImageRgb32F(rgb.to_rgb32f()), ImageFormat::Hdr)
        }
        "tiff" => {
            fs::write(output, compress::other::encode_tiff(image)?)?;
            Ok(())
        }
        "svg" => fs::write(output, raster_svg(image, p.svg_mode)?).map_err(Into::into),
        "ico" | "cur" => {
            let mut params = IcoParams::windows();
            if target == "cur" {
                params.output = IcoOutput::Cur;
                params.sizes.retain(|s| s.size <= 128);
            }
            let rendered = ico_generator::render_image(image.to_rgba8(), &params, ctx)?;
            ico_generator::write(&rendered, output, &params)?;
            Ok(())
        }
        "dds" => {
            use image_dds::{ImageFormat as Bc, Mipmaps, Quality};
            let format = match p.dds_format {
                DdsFormat::Bc1 => Bc::BC1RgbaUnormSrgb,
                DdsFormat::Bc3 => Bc::BC3RgbaUnormSrgb,
                DdsFormat::Bc7 => Bc::BC7RgbaUnormSrgb,
                DdsFormat::Rgba => Bc::Rgba8UnormSrgb,
            };
            let mipmaps = if p.dds_mipmaps { Mipmaps::GeneratedAutomatic } else { Mipmaps::Disabled };
            let dds = image_dds::dds_from_image(&image.to_rgba8(), format, Quality::Normal, mipmaps)
                .map_err(|e| MoryError::Image(format!("DDS: {e}")))?;
            dds.write(&mut file()?).map_err(|e| MoryError::Image(format!("DDS: {e}")))
        }
        other => Err(MoryError::Unsupported(other.to_string())),
    }
}

/// The route for a pair: the first engine that makes it (the animation one
/// only when the file really moves, or for frames), else a chain.
/// The engines that would turn `input` into `target`, first to last (one,
/// or two for a chain); empty when nothing can. The batch queue picks a
/// file's lane by them (`crate::batch`).
pub fn engine_ids(input: &Path, target: &str) -> Vec<&'static str> {
    let ext = media::extension(input);
    let target = canonical(&normalized(target)).to_string();
    let same_picture =
        canonical(&ext) == target && READ.contains(&ext.as_str()) && WRITE.contains(&target.as_str());
    if same_picture {
        return vec![Images.id()];
    }
    match route(input, &ext, &target) {
        Some(Route::Direct(engine)) => vec![engine.id()],
        Some(Route::Chain(a, _, b)) => vec![a.id(), b.id()],
        None => Vec::new(),
    }
}

fn route(input: &Path, ext: &str, target: &str) -> Option<Route> {
    for engine in ENGINES.iter().copied() {
        if !engine.targets(ext).contains(&target) {
            continue;
        }
        if engine.id() == "builtin-animation" && target != "zip" && !animation::is_animated(input) {
            continue;
        }
        return Some(Route::Direct(engine));
    }
    chain(ext, target)
}

/// A picture as SVG: the PNG inside (`Embed`) or vtracer's colour shapes.
fn raster_svg(image: &DynamicImage, mode: SvgMode) -> MoryResult<String> {
    let rgba = image.to_rgba8();
    let (w, h) = rgba.dimensions();
    match mode {
        SvgMode::Embed => {
            let mut png = Vec::new();
            PngEncoder::new(&mut png)
                .write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8)
                .map_err(imageio::img_err)?;
            Ok(format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n  <image width=\"{w}\" height=\"{h}\" href=\"data:image/png;base64,{}\"/>\n</svg>\n",
                base64(&png)
            ))
        }
        SvgMode::Trace => {
            if u64::from(w) * u64::from(h) > 16_000_000 {
                return Err(MoryError::InvalidParams("tracing takes pictures up to 16 megapixels".into()));
            }
            let img = vtracer::ColorImage { pixels: rgba.into_raw(), width: w as usize, height: h as usize };
            let config = vtracer::Config::from_preset(vtracer::Preset::Poster);
            let svg = vtracer::convert(img, config).map_err(|e| MoryError::Image(format!("tracing: {e}")))?;
            Ok(svg.to_string())
        }
    }
}

/// Standard base64, for the embedded PNG.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Converts `input` into `output`; the target format is `output`'s
/// extension. `tools` are the installed packs; `work` is a scratch folder.
pub fn run(
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    tools: &Tools,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<ConvertOutcome> {
    let ext = media::extension(input);
    let target = canonical(&media::extension(output)).to_string();
    // A picture into its own format is a plain re-encode: the UI does not
    // offer it, the CLI and tests may ask for it.
    let same_picture =
        canonical(&ext) == target && READ.contains(&ext.as_str()) && WRITE.contains(&target.as_str());
    let route = if same_picture { Some(Route::Direct(&Images)) } else { route(input, &ext, &target) };
    let route = route.ok_or_else(|| MoryError::Unsupported(format!("{ext} → {target}")))?;
    ctx.check()?;
    let result = match route {
        Route::Direct(engine) => with_engine(engine, input, output, p, tools, &work.join("a"), ctx),
        Route::Chain(a, mid, b) => {
            fs::create_dir_all(work)?;
            // Named like the source: page pictures inside a zip are named after it.
            let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("document");
            let step = work.join(format!("{stem}.{mid}"));
            let first = with_engine(a, input, &step, p, tools, &work.join("a"), ctx);
            let second =
                first.and_then(|(made, _, _)| with_engine(b, &made, output, p, tools, &work.join("b"), ctx));
            let _ = fs::remove_file(&step);
            second
        }
    };
    let _ = fs::remove_dir_all(work);
    let (path, width, height) = match result {
        Ok(made) => made,
        Err(e) => {
            let _ = fs::remove_file(output);
            return Err(e);
        }
    };
    ctx.progress(1.0);
    Ok(ConvertOutcome { bytes: fs::metadata(&path)?.len(), path, width, height })
}

/// One engine, one step; where the result went and its size.
fn with_engine(
    engine: &dyn Engine,
    input: &Path,
    output: &Path,
    p: &ConvertParams,
    tools: &Tools,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<(PathBuf, u32, u32)> {
    let missing = || MoryError::PackMissing(engine.pack().unwrap_or_default().to_string());
    let at = |(w, h): (u32, u32)| (output.to_path_buf(), w, h);
    match engine.id() {
        "builtin-animation" => run_animation(input, output, p, ctx).map(at),
        "ffmpeg" => {
            ffmpeg::convert(tools.media.as_ref().ok_or_else(missing)?, input, output, p, work, ctx).map(at)
        }
        "mupdf" => mupdf::convert(tools.mutool.as_deref().ok_or_else(missing)?, input, output, p, work, ctx),
        "ghostscript" => vector::ghostscript(
            tools.ghostscript.as_deref().ok_or_else(missing)?,
            input,
            output,
            p,
            work,
            ctx,
        ),
        "inkscape" => vector::inkscape(
            tools.inkscape.as_deref().ok_or_else(missing)?,
            tools.ghostscript.as_deref(),
            input,
            output,
            p,
            work,
            ctx,
        )
        .map(|()| {
            // A PNG from Inkscape: its size for the name template.
            let (w, h) = imageio::dimensions(output).unwrap_or((0, 0));
            (output.to_path_buf(), w, h)
        }),
        "builtin-djvu" => djvu::convert(input, output, p, work, ctx),
        "uniconvertor" => {
            uniconv::convert(tools.uniconvertor.as_deref().ok_or_else(missing)?, input, output, p, work, ctx)
                .map(|()| {
                    let (w, h) = imageio::dimensions(output).unwrap_or((0, 0));
                    (output.to_path_buf(), w, h)
                })
        }
        "pandoc" => pandoc::convert(tools.pandoc.as_deref().ok_or_else(missing)?, input, output, work, ctx)
            .map(|()| (output.to_path_buf(), 0, 0)),
        "calibre" => {
            calibre::convert(tools.ebook_convert.as_deref().ok_or_else(missing)?, input, output, work, ctx)
                .map(|()| (output.to_path_buf(), 0, 0))
        }
        "libreoffice" => {
            office::convert(tools.soffice.as_deref().ok_or_else(missing)?, input, output, work, ctx)
                .map(|()| (output.to_path_buf(), 0, 0))
        }
        _ => {
            let target = canonical(&media::extension(output)).to_string();
            run_image(input, output, &target, p, ctx).map(at)
        }
    }
}

fn run_animation(input: &Path, output: &Path, p: &ConvertParams, ctx: &JobContext) -> MoryResult<(u32, u32)> {
    let frames = animation::load(input, p)?;
    ctx.progress(0.3);
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("frame");
    match media::extension(output).as_str() {
        "gif" => animation::write_gif(&frames, output, p.loop_forever, ctx)?,
        "webp" => animation::write_webp(&frames, output, p, ctx)?,
        "zip" => animation::write_zip(&frames, stem, output, ctx)?,
        other => return Err(MoryError::Unsupported(other.to_string())),
    }
    Ok(frames[0].image.dimensions())
}

fn run_image(
    input: &Path,
    output: &Path,
    target: &str,
    p: &ConvertParams,
    ctx: &JobContext,
) -> MoryResult<(u32, u32)> {
    let decoded = decode(input, p)?;
    ctx.progress(0.4);
    ctx.check()?;
    encode(&decoded, target, output, p, ctx)?;
    Ok(match target {
        // The largest icon size, not the source.
        "ico" | "cur" => ico_generator::entries(output)?
            .iter()
            .map(|e| (e.info.width, e.info.height))
            .max()
            .unwrap_or((0, 0)),
        _ => (decoded.image.width(), decoded.image.height()),
    })
}

/// Quick checks a converted file decodes: used by tests and the CLI.
pub fn probe(path: &Path) -> MoryResult<(u32, u32)> {
    let d = decode(path, &ConvertParams::default())?;
    Ok((d.image.width(), d.image.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `run` without FFmpeg, as the picture tests need.
    fn run_t(input: &Path, output: &Path, p: &ConvertParams, ctx: &JobContext) -> MoryResult<ConvertOutcome> {
        run(input, output, p, &Tools::default(), &std::env::temp_dir().join("morytools-convert-test"), ctx)
    }

    fn fmts(ext: &str) -> Vec<&'static str> {
        targets(ext).into_iter().map(|t| t.format).collect()
    }

    /// 40 × 30: left half opaque red, right half transparent.
    fn source(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("src.png");
        RgbaImage::from_fn(40, 30, |x, _| if x < 20 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 0]) })
            .save(&path)
            .unwrap();
        path
    }

    #[test]
    fn targets_leave_out_the_own_format() {
        assert!(!fmts("JPEG").contains(&"jpg") && fmts("jpeg").contains(&"png"));
        assert!(!fmts("tif").contains(&"tiff"));
        // SVG: every picture writer, and the vector formats through Inkscape.
        let svg = fmts("svg");
        assert!(svg.contains(&"png") && svg.contains(&"pdf") && svg.contains(&"emf") && svg.contains(&"plt"));
        assert_eq!(targets("svg").iter().find(|t| t.format == "png").unwrap().packs, Vec::<&str>::new());
        // EPS: PDF and PNG by Ghostscript, SVG through a PDF into Inkscape.
        assert!(targets("eps").contains(&Target { format: "pdf", packs: vec!["ghostscript"] }));
        assert!(targets("eps").contains(&Target { format: "svg", packs: vec!["ghostscript", "inkscape"] }));
        // Pictures into SVG need nothing.
        assert!(targets("png").contains(&Target { format: "svg", packs: vec![] }));
        // 10f: old vector files with UniConvertor; FIG into SVG through a PDF.
        if cfg!(target_os = "macos") {
            assert!(targets("sk1").is_empty() && targets("fig").is_empty());
            assert!(!fmts("svg").contains(&"cgm"));
        } else {
            assert!(targets("sk1").contains(&Target { format: "svg", packs: vec!["uniconvertor"] }));
            assert!(
                targets("fig").contains(&Target { format: "svg", packs: vec!["uniconvertor", "inkscape"] })
            );
            assert!(!fmts("cgm").contains(&"fig") && fmts("svg").contains(&"cgm"));
        }
        // DjVu built in; DocBook into PDF through pandoc's DOCX and LibreOffice.
        assert_eq!(fmts("djvu"), ["png", "jpg", "pdf", "txt"]);
        assert!(targets("djvu").iter().all(|t| t.packs.is_empty()));
        assert!(targets("dbk").contains(&Target { format: "pdf", packs: vec!["pandoc", "libreoffice"] }));
        assert!(targets("docx").contains(&Target { format: "dbk", packs: vec!["pandoc"] }));
        // Old word processors through LibreOffice, old readers through Calibre.
        assert!(targets("kwd").contains(&Target { format: "docx", packs: vec!["libreoffice"] }));
        assert!(fmts("aw").contains(&"html") && fmts("abw").contains(&"pdf"));
        assert!(targets("lrf").contains(&Target { format: "epub", packs: vec!["calibre"] }));
        // Video: other containers, GIF, frames and sound, all through FFmpeg.
        let mp4 = targets("mp4");
        assert!(mp4.iter().all(|t| t.packs == ["ffmpeg"]));
        let mp4: Vec<_> = mp4.iter().map(|t| t.format).collect();
        assert!(
            mp4.contains(&"mkv") && mp4.contains(&"gif") && mp4.contains(&"mp3") && !mp4.contains(&"mp4")
        );
        // GIF: WebP and frames built in, video with the pack, in display order.
        let gif = targets("gif");
        assert!(gif.contains(&Target { format: "webp", packs: vec![] }));
        assert!(gif.contains(&Target { format: "mp4", packs: vec!["ffmpeg"] }));
        let order: Vec<_> = gif.iter().map(|t| t.format).collect();
        assert!(order.iter().position(|f| *f == "png") < order.iter().position(|f| *f == "mp4"));
        assert_eq!(fmts("flac"), ["mp3", "m4a", "aac", "ogg", "opus", "wav", "aiff", "wma"]);
        // Documents: LibreOffice directly, pictures of the pages through a PDF.
        let docx = targets("docx");
        assert!(docx.contains(&Target { format: "pdf", packs: vec!["libreoffice"] }));
        assert!(docx.contains(&Target { format: "jpg", packs: vec!["libreoffice", "mupdf"] }));
        let pdf = fmts("pdf");
        assert!(
            pdf.contains(&"png") && pdf.contains(&"docx") && pdf.contains(&"pptx") && !pdf.contains(&"xlsx")
        );
        // A picture MuPDF cannot open goes to PDF through PNG.
        assert!(targets("webp").contains(&Target { format: "pdf", packs: vec!["mupdf"] }));
        assert!(targets("png").contains(&Target { format: "pdf", packs: vec!["mupdf"] }));
        // ...but a video does not become a PDF of its first frame.
        assert!(!fmts("mp4").contains(&"pdf"));
        // E-books: Calibre; a DOCX goes to PDF through LibreOffice still, to EPUB through Calibre.
        assert!(targets("epub").contains(&Target { format: "mobi", packs: vec!["calibre"] }));
        assert!(targets("docx").contains(&Target { format: "pdf", packs: vec!["libreoffice"] }));
        assert!(targets("docx").contains(&Target { format: "epub", packs: vec!["calibre"] }));
        // ...and a book's pages as pictures go through its PDF.
        assert!(targets("epub").contains(&Target { format: "jpg", packs: vec!["calibre", "mupdf"] }));
    }

    #[test]
    fn every_writer_round_trips_through_its_reader() {
        let dir = tempfile::tempdir().unwrap();
        let input = source(dir.path());
        let ctx = JobContext::detached();
        for target in WRITE {
            let output = dir.path().join(format!("out.{target}"));
            let out = run_t(&input, &output, &ConvertParams::default(), &ctx)
                .unwrap_or_else(|e| panic!("{target}: {e}"));
            assert!(out.bytes > 0, "{target}");
            // AVIF is read back through Windows only; the rest here.
            if *target != "avif" {
                let (w, h) = probe(&output).unwrap_or_else(|e| panic!("{target} read back: {e}"));
                if !matches!(*target, "ico" | "cur") {
                    assert_eq!((w, h), (40, 30), "{target}");
                }
            }
        }
    }

    #[test]
    fn jpeg_flattens_onto_the_background() {
        let dir = tempfile::tempdir().unwrap();
        let input = source(dir.path());
        let output = dir.path().join("out.jpg");
        let p = ConvertParams { background: [0, 255, 0], jpeg_quality: 100, ..Default::default() };
        run_t(&input, &output, &p, &JobContext::detached()).unwrap();
        let img = image::open(&output).unwrap().to_rgb8();
        let px = img.get_pixel(35, 15).0;
        assert!(px[1] > 230 && px[0] < 30, "{px:?}");
        assert!(img.get_pixel(5, 15).0[0] > 230);
    }

    #[test]
    fn svg_is_drawn_at_scale_and_dds_keeps_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("a.svg");
        fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="#ff0000"/></svg>"##).unwrap();
        let png = dir.path().join("a.png");
        let out = run_t(
            &svg,
            &png,
            &ConvertParams { svg_scale: 3.0, ..Default::default() },
            &JobContext::detached(),
        )
        .unwrap();
        assert_eq!((out.width, out.height), (30, 15));
        let dds = dir.path().join("a.dds");
        let p = ConvertParams { dds_format: DdsFormat::Rgba, dds_mipmaps: false, ..Default::default() };
        run_t(&png, &dds, &p, &JobContext::detached()).unwrap();
        let back = decode(&dds, &ConvertParams::default()).unwrap().image.to_rgba8();
        assert_eq!(back.get_pixel(4, 4).0, [255, 0, 0, 255]);
    }

    #[test]
    fn non_srgb_profile_survives_into_png() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("p3.png");
        let mut bytes = Vec::new();
        {
            let mut enc = PngEncoder::new(&mut bytes);
            enc.set_icc_profile(b"fake profile: Display P3".to_vec()).unwrap();
            enc.write_image(&[1, 2, 3, 4, 5, 6], 2, 1, image::ExtendedColorType::Rgb8).unwrap();
        }
        fs::write(&input, &bytes).unwrap();
        let output = dir.path().join("out.png");
        run_t(&input, &output, &ConvertParams::default(), &JobContext::detached()).unwrap();
        let mut decoder = ImageReader::open(&output).unwrap().into_decoder().unwrap();
        assert!(decoder.icc_profile().unwrap().is_some_and(|icc| icc.ends_with(b"Display P3")));
    }

    #[test]
    fn pictures_into_svg() {
        let dir = tempfile::tempdir().unwrap();
        let input = source(dir.path());
        let ctx = JobContext::detached();
        let embed = dir.path().join("e.svg");
        run_t(&input, &embed, &ConvertParams::default(), &ctx).unwrap();
        let text = fs::read_to_string(&embed).unwrap();
        assert!(text.contains("data:image/png;base64,iVBORw0KGgo"));
        // The embedded picture draws back the same.
        assert_eq!(probe(&embed).unwrap(), (40, 30));
        let traced = dir.path().join("t.svg");
        run_t(&input, &traced, &ConvertParams { svg_mode: SvgMode::Trace, ..Default::default() }, &ctx)
            .unwrap();
        assert!(fs::read_to_string(&traced).unwrap().contains("<path"));
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    /// The matrix the window and the Explorer menu offer (`targets`) is the
    /// one `run` executes: every pair has a route, and it takes the packs
    /// the window asks to install.
    #[test]
    fn every_offered_pair_has_a_route_with_those_packs() {
        use mory_core::MediaKind;
        let kinds = [
            MediaKind::Image,
            MediaKind::Animated,
            MediaKind::Video,
            MediaKind::Audio,
            MediaKind::Vector,
            MediaKind::Pdf,
            MediaKind::Document,
            MediaKind::Ebook,
        ];
        let mut exts: Vec<&str> = kinds.iter().flat_map(|k| k.extensions().iter().copied()).collect();
        exts.extend(READ);
        exts.extend(formats().iter().map(|(f, _)| *f));
        let mut pairs = 0;
        for ext in exts {
            for t in targets(ext) {
                // Not on disk: a GIF or WebP counts as still (the animation
                // engine steps aside, as for most real files), a zip as frames.
                let route = route(Path::new(&format!("missing.{ext}")), ext, t.format)
                    .unwrap_or_else(|| panic!("{ext} → {}: offered, but no route", t.format));
                let mut packs = packs_of(&route);
                let mut offered = t.packs.clone();
                packs.sort_unstable();
                offered.sort_unstable();
                assert_eq!(packs, offered, "{ext} → {}: packs", t.format);
                pairs += 1;
            }
        }
        assert!(pairs > 500, "only {pairs} pairs");
    }

    #[test]
    fn unsupported_pairs_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let input = source(dir.path());
        let ctx = JobContext::detached();
        assert!(matches!(
            run_t(&input, &dir.path().join("o.xlsx"), &ConvertParams::default(), &ctx),
            Err(MoryError::Unsupported(_))
        ));
        // An animated GIF to video without the pack says which pack.
        let gif = dir.path().join("a.gif");
        let frames: Vec<animation::Timed> = (0..3)
            .map(|i| animation::Timed {
                image: RgbaImage::from_pixel(4, 4, Rgba([i * 80, 0, 0, 255])),
                delay_ms: 100,
            })
            .collect();
        animation::write_gif(&frames, &gif, true, &ctx).unwrap();
        assert!(matches!(
            run_t(&gif, &dir.path().join("o.mp4"), &ConvertParams::default(), &ctx),
            Err(MoryError::PackMissing(_))
        ));
        // ...while GIF → WebP stays animated without it.
        let webp = dir.path().join("o.webp");
        run_t(&gif, &webp, &ConvertParams::default(), &ctx).unwrap();
        assert!(animation::is_animated(&webp));
    }
}
