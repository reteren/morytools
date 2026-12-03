//! PDF Editor — iLovePDF's page and document tools, offline. Spec:
//! docs/tools/pdf-editor.md, decision D-043.
//!
//! One engine does nearly everything: MuPDF's `mutool` from the `mupdf`
//! pack (the Converter already uses it).
//!
//! * `mutool run edit.js` — pages from several files in any order, turned,
//!   blank pages (Merge, Split, Organize, Remove / Extract, Rotate), crop
//!   boxes, marks drawn onto pages (text in a system font, pictures, shapes,
//!   ink: Page numbers, Watermark, Edit, Sign), redaction that removes what
//!   is under the area, page sizes and text lines (Compare);
//! * `mutool clean` — Compress (images re-encoded and downsampled, objects
//!   deduplicated), Repair, Protect (AES-256) and Unlock;
//! * `mutool draw -F ocr.pdf` — OCR with the Tesseract built into MuPDF and
//!   the language files of the `ocr-<lang>` packs;
//! * Ghostscript (`ghostscript` pack) — PDF/A-2b.
//!
//! Every op writes a new file: the editor keeps the versions for undo.
//! Coordinates are "visual": points, top-left origin of the page as shown.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use image::{ImageDecoder, ImageEncoder};
use mory_core::{media, JobContext, MoryError, MoryResult};
use mory_sidecar::runner::{self, Stream};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{converter, imageio};

const SCRIPT: &str = include_str!("edit.js");

/// One page as shown: size in points after its rotation, and the rotation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub width: f32,
    pub height: f32,
    pub rotation: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfInfo {
    pub pages: Vec<PageInfo>,
    /// Encrypted with a user password that was not given (or was wrong).
    pub needs_password: bool,
    /// MuPDF had to rebuild a broken structure to open it: worth a Repair.
    #[serde(default)]
    pub repaired: bool,
    /// Encrypted (a password or restrictions): worth an Unlock.
    #[serde(default)]
    pub encrypted: bool,
    /// Some text on the first pages; without it (scans, pictures) OCR helps.
    #[serde(default)]
    pub has_text: bool,
}

/// One page of an assembled document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PageSource {
    /// Page `index` (0-based) of `path`, turned by `rotate` degrees (a
    /// multiple of 90, clockwise) on top of its own rotation.
    #[serde(rename_all = "camelCase")]
    Page { path: String, index: u32, rotate: i32 },
    /// An empty page, in points.
    Blank { width: f32, height: f32 },
    /// A picture as a page of its own shape, the long side as long as A4's.
    Image { path: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SplitMode {
    /// One file per range of `ranges` ("1-3, 5, 8-10").
    Ranges,
    /// A file every `every` pages.
    Every,
    /// One file per page.
    Each,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompressLevel {
    /// Lossless: objects, fonts and streams only.
    Low,
    /// Pictures as JPEG 75, down to 150 dpi.
    #[default]
    Recommended,
    /// Pictures as JPEG 45, down to 96 dpi.
    Extreme,
}

/// The font a text mark is set in: a Windows font, with fallbacks for
/// characters it lacks (CJK, symbols).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontFace {
    #[default]
    Sans,
    Serif,
    Mono,
    /// Handwriting, for typed signatures.
    Script,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Anchor {
    #[default]
    Left,
    Center,
    Right,
}

/// Something drawn onto a page. `page` is 0-based; x / y are visual points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Mark {
    /// `(x, y)` is the baseline point the anchor refers to; the text turns
    /// about it.
    #[serde(rename_all = "camelCase")]
    Text {
        page: u32,
        x: f32,
        y: f32,
        size: f32,
        text: String,
        #[serde(default)]
        font: FontFace,
        #[serde(default)]
        anchor: Anchor,
        #[serde(default)]
        color: [u8; 3],
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
    },
    /// A picture file filling the rectangle, turned about its centre.
    #[serde(rename_all = "camelCase")]
    Image {
        page: u32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        path: String,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
    },
    #[serde(rename_all = "camelCase")]
    Rect {
        page: u32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        stroke: Option<[u8; 3]>,
        fill: Option<[u8; 3]>,
        #[serde(default = "one")]
        line_width: f32,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
    },
    #[serde(rename_all = "camelCase")]
    Ellipse {
        page: u32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        stroke: Option<[u8; 3]>,
        fill: Option<[u8; 3]>,
        #[serde(default = "one")]
        line_width: f32,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
    },
    #[serde(rename_all = "camelCase")]
    Line {
        page: u32,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: [u8; 3],
        #[serde(default = "one")]
        line_width: f32,
        #[serde(default = "one")]
        opacity: f32,
    },
    /// Freehand strokes (drawing, a drawn signature).
    #[serde(rename_all = "camelCase")]
    Ink {
        page: u32,
        strokes: Vec<Vec<[f32; 2]>>,
        color: [u8; 3],
        #[serde(default = "one")]
        line_width: f32,
        #[serde(default = "one")]
        opacity: f32,
    },
}

fn one() -> f32 {
    1.0
}

/// An area to black out, in visual points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Area {
    pub page: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where on the page: a 3 × 3 grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Position {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    #[default]
    Bottom,
    BottomRight,
}

/// 1-based page range, both ends included; `to: None` is the last page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRange {
    pub from: u32,
    pub to: Option<u32>,
}

impl Default for PageRange {
    fn default() -> Self {
        PageRange { from: 1, to: None }
    }
}

impl PageRange {
    /// 0-based indices of `count` pages this range takes.
    pub fn indices(&self, count: usize) -> Vec<u32> {
        let from = self.from.max(1) as usize;
        let to = self.to.map_or(count, |t| (t as usize).min(count));
        (from..=to).map(|n| (n - 1) as u32).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NumberParams {
    pub position: Position,
    /// Distance from the page edge, points.
    pub margin: f32,
    /// `{n}` the number, `{total}` the last number: "{n}", "{n} / {total}", "Page {n}".
    pub template: String,
    pub size: f32,
    pub color: [u8; 3],
    pub font: FontFace,
    /// Number of the first numbered page.
    pub start: u32,
    pub range: PageRange,
}

impl Default for NumberParams {
    fn default() -> Self {
        NumberParams {
            position: Position::Bottom,
            margin: 28.0,
            template: "{n}".into(),
            size: 11.0,
            color: [0, 0, 0],
            font: FontFace::Sans,
            start: 1,
            range: PageRange::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatermarkParams {
    /// Text, unless `image` is set.
    pub text: String,
    /// A picture file instead of text.
    pub image: Option<String>,
    /// Text size in points.
    pub size: f32,
    /// Picture width as a share of the page width.
    pub scale: f32,
    pub color: [u8; 3],
    pub font: FontFace,
    pub opacity: f32,
    /// Degrees, counter-clockwise as seen (45 is the usual diagonal).
    pub rotation: f32,
    pub position: Position,
    /// Repeat over the whole page.
    pub tile: bool,
    pub range: PageRange,
}

impl Default for WatermarkParams {
    fn default() -> Self {
        WatermarkParams {
            text: "CONFIDENTIAL".into(),
            image: None,
            size: 60.0,
            scale: 0.4,
            color: [200, 30, 30],
            font: FontFace::Sans,
            opacity: 0.3,
            rotation: 45.0,
            position: Position::Center,
            tile: false,
            range: PageRange::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum PdfOp {
    /// Merge, Organize, Remove / Extract pages, Rotate: a new document from
    /// these pages.
    Assemble {
        pages: Vec<PageSource>,
    },
    #[serde(rename_all = "camelCase")]
    Split {
        input: String,
        mode: SplitMode,
        ranges: String,
        every: u32,
    },
    Compress {
        input: String,
        level: CompressLevel,
    },
    Repair {
        input: String,
    },
    PdfA {
        input: String,
    },
    #[serde(rename_all = "camelCase")]
    Protect {
        input: String,
        user_password: String,
        /// Empty: a random one, so the restrictions hold.
        owner_password: String,
        allow_print: bool,
        allow_copy: bool,
        allow_edit: bool,
    },
    Unlock {
        input: String,
        password: String,
    },
    Ocr {
        input: String,
        languages: Vec<String>,
    },
    /// `rect`: left, top, right, bottom as shares of each page (0..1).
    Crop {
        input: String,
        pages: Vec<u32>,
        rect: [f32; 4],
    },
    PageNumbers {
        input: String,
        params: NumberParams,
    },
    Watermark {
        input: String,
        params: WatermarkParams,
    },
    /// Edit and Sign: marks drawn onto the pages.
    Stamp {
        input: String,
        marks: Vec<Mark>,
    },
    Redact {
        input: String,
        areas: Vec<Area>,
    },
}

impl PdfOp {
    /// What the op writes: a PDF, or a zip of PDFs (Split).
    pub fn output_extension(&self) -> &'static str {
        match self {
            PdfOp::Split { .. } => "zip",
            _ => "pdf",
        }
    }

    /// The file the op starts from (Assemble: its first page's file).
    pub fn input(&self) -> Option<&str> {
        match self {
            PdfOp::Assemble { pages } => pages.iter().find_map(|p| match p {
                PageSource::Page { path, .. } | PageSource::Image { path } => Some(path.as_str()),
                PageSource::Blank { .. } => None,
            }),
            PdfOp::Split { input, .. }
            | PdfOp::Compress { input, .. }
            | PdfOp::Repair { input }
            | PdfOp::PdfA { input }
            | PdfOp::Protect { input, .. }
            | PdfOp::Unlock { input, .. }
            | PdfOp::Ocr { input, .. }
            | PdfOp::Crop { input, .. }
            | PdfOp::PageNumbers { input, .. }
            | PdfOp::Watermark { input, .. }
            | PdfOp::Stamp { input, .. }
            | PdfOp::Redact { input, .. } => Some(input),
        }
    }
}

/// Programs and data the ops use, from the installed packs.
#[derive(Debug, Clone, Default)]
pub struct PdfTools {
    pub mutool: Option<PathBuf>,
    pub ghostscript: Option<PathBuf>,
    /// Installed OCR languages: Tesseract code → its `.traineddata`.
    pub languages: Vec<(String, PathBuf)>,
}

impl PdfTools {
    fn mutool(&self) -> MoryResult<&Path> {
        self.mutool.as_deref().ok_or_else(|| MoryError::PackMissing(mory_sidecar::packs::MUPDF.into()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfOutcome {
    pub path: PathBuf,
    pub bytes: u64,
    /// The pages of the result (empty for Split's zip).
    pub pages: Vec<PageInfo>,
    /// Files in Split's zip.
    pub parts: u32,
}

// ---- running the script ----------------------------------------------------------

/// Turns MuPDF's complaints into codes the UI can explain.
fn mutool_error(e: MoryError) -> MoryError {
    match &e {
        MoryError::Sidecar { message, .. }
            if message.contains("mory:password") || message.contains("cannot authenticate password") =>
        {
            MoryError::WrongPassword
        }
        _ => e,
    }
}

fn run_mutool(mutool: &Path, args: &[String], ctx: &JobContext) -> MoryResult<()> {
    runner::run(mutool, args, ctx, |_, _| None).map(|_| ()).map_err(mutool_error)
}

/// Runs one op of `edit.js` and returns its answer.
fn script(mutool: &Path, work: &Path, mut job: Value, ctx: &JobContext) -> MoryResult<Value> {
    fs::create_dir_all(work)?;
    let script = work.join("edit.js");
    fs::write(&script, SCRIPT)?;
    let result = work.join("result.json");
    let _ = fs::remove_file(&result);
    job["result"] = json!(result.to_string_lossy());
    let job_file = work.join("job.json");
    fs::write(&job_file, serde_json::to_vec(&job).map_err(|e| MoryError::Other(e.to_string()))?)?;
    let args = vec!["run".to_string(), path_arg(&script), path_arg(&job_file)];
    run_mutool(mutool, &args, ctx)?;
    let text = fs::read_to_string(&result).map_err(|_| MoryError::Sidecar {
        tool: "mutool".into(),
        message: "the PDF script gave no answer".into(),
    })?;
    serde_json::from_str(&text).map_err(|e| MoryError::Other(e.to_string()))
}

fn path_arg(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn pages_of(answer: &Value) -> Vec<PageInfo> {
    serde_json::from_value(answer["pages"].clone()).unwrap_or_default()
}

/// Page sizes, or `needs_password` when it is locked (`password` unlocks).
pub fn info(mutool: &Path, input: &Path, password: Option<&str>, work: &Path) -> MoryResult<PdfInfo> {
    let job = json!({ "op": "info", "input": input, "password": password });
    let answer = script(mutool, work, job, &JobContext::detached())?;
    serde_json::from_value(answer).map_err(|e| MoryError::Other(e.to_string()))
}

/// Pages as PNG pictures in `dir` (`p-1.png`…), at `dpi`; only `page`
/// (0-based) when given. Returns the files in page order.
pub fn render(
    mutool: &Path,
    input: &Path,
    dir: &Path,
    dpi: u32,
    page: Option<u32>,
    ctx: &JobContext,
) -> MoryResult<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let mut args = vec![
        "draw".to_string(),
        "-q".into(),
        "-r".into(),
        dpi.clamp(10, 600).to_string(),
        "-o".into(),
        path_arg(&dir.join("p-%d.png")),
        path_arg(input),
    ];
    if let Some(p) = page {
        args.push((p + 1).to_string());
    }
    let mut done = 0u32;
    runner::run(mutool, &args, ctx, |stream, line| {
        (stream == Stream::Stderr && line.starts_with("page ")).then(|| {
            done += 1;
            0.0
        })
    })
    .map_err(mutool_error)?;
    let mut files: Vec<(u32, PathBuf)> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| {
            let n = p.file_stem()?.to_str()?.strip_prefix("p-")?.parse().ok()?;
            Some((n, p))
        })
        .collect();
    files.sort_by_key(|(n, _)| *n);
    Ok(files.into_iter().map(|(_, p)| p).collect())
}

// ---- ops ---------------------------------------------------------------------------

pub fn run(
    op: &PdfOp,
    output: &Path,
    tools: &PdfTools,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<PdfOutcome> {
    ctx.progress(0.02);
    let mutool = tools.mutool()?;
    let mut parts = 0;
    let answer = match op {
        PdfOp::Assemble { pages } => {
            if pages.is_empty() {
                return Err(MoryError::InvalidParams("no pages".into()));
            }
            let pictures = work.join("pictures");
            let pages = pages
                .iter()
                .enumerate()
                .map(|(n, p)| match p {
                    PageSource::Image { path } => {
                        ctx.check()?;
                        let path = path_arg(&pdf_picture(Path::new(path), &pictures, n)?);
                        Ok(PageSource::Image { path })
                    }
                    other => Ok(other.clone()),
                })
                .collect::<MoryResult<Vec<_>>>()?;
            Some(script(mutool, work, json!({ "op": "assemble", "pages": pages, "output": output }), ctx)?)
        }
        PdfOp::Split { input, mode, ranges, every } => {
            let count = info(mutool, Path::new(input), None, work)?.pages.len();
            let groups = split_groups(*mode, ranges, *every, count)?;
            parts = groups.len() as u32;
            let dir = work.join("parts");
            fs::create_dir_all(&dir)?;
            let stem = Path::new(input).file_stem().and_then(|s| s.to_str()).unwrap_or("part").to_string();
            let outputs: Vec<PathBuf> =
                (1..=groups.len()).map(|n| dir.join(format!("{stem}_{n:03}.pdf"))).collect();
            script(
                mutool,
                work,
                json!({ "op": "split", "input": input, "parts": groups, "outputs": outputs }),
                ctx,
            )?;
            zip_files(&outputs, output)?;
            None
        }
        PdfOp::Compress { input, level } => {
            let mut args =
                vec!["clean".to_string(), "-gggg".into(), "-z".into(), "-f".into(), "-i".into(), "-Z".into()];
            let lossy = match level {
                CompressLevel::Low => None,
                CompressLevel::Recommended => Some((75, 150)),
                CompressLevel::Extreme => Some((45, 96)),
            };
            if let Some((quality, dpi)) = lossy {
                let jpeg = format!("jpeg:{quality}");
                // Above 1.5 × the target, pictures come down to it.
                let sub = format!("{},{dpi}", dpi * 3 / 2);
                for kind in ["color", "gray"] {
                    args.extend([format!("--{kind}-lossy-image-recompress-method"), jpeg.clone()]);
                    args.extend([format!("--{kind}-lossless-image-recompress-method"), jpeg.clone()]);
                    args.extend([format!("--{kind}-image-subsample-dpi"), sub.clone()]);
                    args.extend([format!("--{kind}-image-subsample-method"), "bicubic".into()]);
                }
            }
            args.extend([input.clone(), path_arg(output)]);
            run_mutool(mutool, &args, ctx)?;
            // Like Compress for pictures (Q3): never a file that is not smaller.
            if fs::metadata(output)?.len() >= fs::metadata(input)?.len() {
                let _ = fs::remove_file(output);
                return Err(MoryError::NoGain);
            }
            None
        }
        PdfOp::Repair { input } => {
            run_mutool(
                mutool,
                &["clean".into(), "-gggg".into(), "-z".into(), input.clone(), path_arg(output)],
                ctx,
            )?;
            None
        }
        PdfOp::PdfA { input } => {
            pdf_a(tools, Path::new(input), output, work, ctx)?;
            None
        }
        PdfOp::Protect { input, user_password, owner_password, allow_print, allow_copy, allow_edit } => {
            if user_password.is_empty()
                && owner_password.is_empty()
                && *allow_print
                && *allow_copy
                && *allow_edit
            {
                return Err(MoryError::InvalidParams("nothing to protect".into()));
            }
            let owner = if owner_password.is_empty() { random_password() } else { owner_password.clone() };
            let args = vec![
                "clean".to_string(),
                "-E".into(),
                "aes-256".into(),
                "-U".into(),
                user_password.clone(),
                "-O".into(),
                owner,
                "-P".into(),
                permissions(*allow_print, *allow_copy, *allow_edit).to_string(),
                input.clone(),
                path_arg(output),
            ];
            run_mutool(mutool, &args, ctx)?;
            None
        }
        PdfOp::Unlock { input, password } => {
            let args = vec![
                "clean".to_string(),
                "-p".into(),
                password.clone(),
                "-D".into(),
                input.clone(),
                path_arg(output),
            ];
            run_mutool(mutool, &args, ctx)?;
            None
        }
        PdfOp::Ocr { input, languages } => {
            ocr(mutool, tools, Path::new(input), languages, output, work, ctx)?;
            None
        }
        PdfOp::Crop { input, pages, rect } => {
            let [l, t, r, b] = *rect;
            if !(0.0..=1.0).contains(&l)
                || !(0.0..=1.0).contains(&b)
                || r - l < 0.01
                || b - t < 0.01
                || t < 0.0
                || r > 1.0
            {
                return Err(MoryError::CropEmpty);
            }
            let pages = if pages.is_empty() {
                (0..info(mutool, Path::new(input), None, work)?.pages.len() as u32).collect()
            } else {
                pages.clone()
            };
            Some(script(
                mutool,
                work,
                json!({ "op": "crop", "input": input, "pages": pages, "rect": rect, "output": output }),
                ctx,
            )?)
        }
        PdfOp::PageNumbers { input, params } => {
            let pages = info(mutool, Path::new(input), None, work)?.pages;
            let marks = number_marks(params, &pages);
            Some(stamp(mutool, input, &marks, output, work, ctx)?)
        }
        PdfOp::Watermark { input, params } => {
            let pages = info(mutool, Path::new(input), None, work)?.pages;
            let marks = watermark_marks(params, &pages)?;
            Some(stamp(mutool, input, &marks, output, work, ctx)?)
        }
        PdfOp::Stamp { input, marks } => {
            if marks.is_empty() {
                return Err(MoryError::InvalidParams("nothing to add".into()));
            }
            Some(stamp(mutool, input, marks, output, work, ctx)?)
        }
        PdfOp::Redact { input, areas } => {
            if areas.is_empty() {
                return Err(MoryError::InvalidParams("no areas".into()));
            }
            Some(script(
                mutool,
                work,
                json!({ "op": "redact", "input": input, "areas": areas, "output": output }),
                ctx,
            )?)
        }
    };
    ctx.check()?;
    let pages = match (answer, op) {
        (Some(a), _) => pages_of(&a),
        (None, PdfOp::Split { .. }) => Vec::new(),
        (None, _) => info(mutool, output, None, work)?.pages,
    };
    ctx.progress(1.0);
    Ok(PdfOutcome { path: output.to_path_buf(), bytes: fs::metadata(output)?.len(), pages, parts })
}

fn stamp(
    mutool: &Path,
    input: &str,
    marks: &[Mark],
    output: &Path,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<Value> {
    let pictures = work.join("pictures");
    let marks: Vec<Value> =
        marks.iter().enumerate().map(|(n, m)| script_mark(m, &pictures, n)).collect::<MoryResult<_>>()?;
    script(mutool, work, json!({ "op": "stamp", "input": input, "marks": marks, "output": output }), ctx)
}

/// A mark as the script wants it: text marks carry font files, pictures
/// come in a format MuPDF reads (copies go to `pictures`).
fn script_mark(mark: &Mark, pictures: &Path, n: usize) -> MoryResult<Value> {
    let mut value = serde_json::to_value(mark).map_err(|e| MoryError::Other(e.to_string()))?;
    if let Mark::Text { font, .. } = mark {
        let (main, fallbacks) = font_files(*font)?;
        value["font"] = json!(main);
        value["fallbacks"] = json!(fallbacks);
    }
    if let Mark::Image { path, .. } = mark {
        if !Path::new(path).is_file() {
            return Err(MoryError::InvalidParams(format!("no picture {path}")));
        }
        value["path"] = json!(path_arg(&pdf_picture(Path::new(path), pictures, n)?));
    }
    Ok(value)
}

/// `path` itself when MuPDF reads it as it should look (PNG, or a JPEG
/// without an EXIF turn), else an upright copy in `dir`: a JPEG for opaque
/// pictures, a PNG for ones with see-through pixels. Any picture the
/// converter decodes works: WebP, AVIF, HEIC, TIFF, PSD, DDS, ICO, GIF…
pub fn pdf_picture(path: &Path, dir: &Path, n: usize) -> MoryResult<PathBuf> {
    let ext = media::extension(path);
    let as_is = match ext.as_str() {
        "png" => true,
        "jpg" | "jpeg" | "jfif" => image::ImageReader::open(path)?
            .with_guessed_format()?
            .into_decoder()
            .and_then(|mut d| d.orientation())
            .is_ok_and(|o| o == image::metadata::Orientation::NoTransforms),
        _ => false,
    };
    if as_is {
        return Ok(path.to_path_buf());
    }
    let image = converter::decode(path, &converter::ConvertParams::default())?.image;
    fs::create_dir_all(dir)?;
    let opaque = !image.color().has_alpha() || image.to_rgba8().pixels().all(|p| p[3] == 255);
    if opaque {
        let file = dir.join(format!("picture-{n}.jpg"));
        let rgb = image.to_rgb8();
        let out = std::io::BufWriter::new(fs::File::create(&file)?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(out, 95)
            .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
            .map_err(imageio::img_err)?;
        Ok(file)
    } else {
        let file = dir.join(format!("picture-{n}.png"));
        image.to_rgba8().save(&file).map_err(imageio::img_err)?;
        Ok(file)
    }
}

fn fonts_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        return PathBuf::from("/System/Library/Fonts/Supplemental");
    }
    let windir =
        std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    windir.join("Fonts")
}

/// The system's font files for a face, and fallbacks for other scripts.
fn font_files(face: FontFace) -> MoryResult<(PathBuf, Vec<PathBuf>)> {
    let dir = fonts_dir();
    let candidates: &[&str] = match face {
        FontFace::Sans => &["arial.ttf", "Arial.ttf", "segoeui.ttf"],
        FontFace::Serif => &["times.ttf", "georgia.ttf", "Times New Roman.ttf"],
        FontFace::Mono => &["cour.ttf", "consola.ttf", "Courier New.ttf"],
        FontFace::Script => &["segoesc.ttf", "Inkfree.ttf", "segoepr.ttf", "Bradley Hand Bold.ttf"],
    };
    let main = candidates
        .iter()
        .map(|f| dir.join(f))
        .find(|p| p.is_file())
        .or_else(|| {
            ["arial.ttf", "Arial.ttf", "segoeui.ttf"].iter().map(|f| dir.join(f)).find(|p| p.is_file())
        })
        .ok_or_else(|| MoryError::Other("no system font found".into()))?;
    let fallbacks = [
        "segoeui.ttf",
        "seguisym.ttf",
        "msyh.ttc",
        "msgothic.ttc",
        "malgun.ttf",
        "Nirmala.ttf",
        "seguiemj.ttf",
        "Arial Unicode.ttf",
    ]
    .iter()
    .map(|f| dir.join(f))
    .filter(|p| p.is_file() && *p != main)
    .collect();
    Ok((main, fallbacks))
}

/// PDF permission bits (ISO 32000 table 22) with the reserved ones set.
fn permissions(print: bool, copy: bool, edit: bool) -> i32 {
    let mut p: i32 = -3904; // bits 7, 8, 13–32 set; every right off
    if print {
        p |= 4 | 2048;
    }
    if copy {
        p |= 16 | 512;
    }
    if edit {
        p |= 8 | 32 | 256 | 1024;
    }
    p
}

fn random_password() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()),
        );
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// Pages of each part, 0-based.
pub fn split_groups(mode: SplitMode, ranges: &str, every: u32, count: usize) -> MoryResult<Vec<Vec<u32>>> {
    let n = count as u32;
    let groups: Vec<Vec<u32>> = match mode {
        SplitMode::Each => (0..n).map(|i| vec![i]).collect(),
        SplitMode::Every => {
            let every = every.max(1);
            (0..n).step_by(every as usize).map(|start| (start..(start + every).min(n)).collect()).collect()
        }
        SplitMode::Ranges => {
            let mut out = Vec::new();
            for part in ranges.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
                let bad = || MoryError::InvalidParams(format!("range {part}"));
                let (a, b) = match part.split_once('-') {
                    Some((a, b)) => {
                        let a: u32 = a.trim().parse().map_err(|_| bad())?;
                        let b: u32 =
                            if b.trim().is_empty() { n } else { b.trim().parse().map_err(|_| bad())? };
                        (a, b)
                    }
                    None => {
                        let a: u32 = part.parse().map_err(|_| bad())?;
                        (a, a)
                    }
                };
                if a == 0 || a > b || b > n {
                    return Err(bad());
                }
                out.push((a - 1..b).collect());
            }
            out
        }
    };
    if groups.is_empty() {
        return Err(MoryError::InvalidParams("no pages to split".into()));
    }
    Ok(groups)
}

fn zip_files(files: &[PathBuf], output: &Path) -> MoryResult<()> {
    let zip_err = |e: zip::result::ZipError| MoryError::Other(format!("zip: {e}"));
    let mut zip = zip::ZipWriter::new(fs::File::create(output)?);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for file in files {
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("part.pdf");
        zip.start_file(name, options).map_err(zip_err)?;
        zip.write_all(&fs::read(file)?)?;
    }
    zip.finish().map_err(zip_err)?;
    Ok(())
}

/// The anchor point and alignment of a grid position on a page.
fn spot(position: Position, page: &PageInfo, margin: f32, size: f32) -> (f32, f32, Anchor) {
    use Position::*;
    let (x, anchor) = match position {
        TopLeft | Left | BottomLeft => (margin, Anchor::Left),
        Top | Center | Bottom => (page.width / 2.0, Anchor::Center),
        TopRight | Right | BottomRight => (page.width - margin, Anchor::Right),
    };
    // y is the baseline: cap height ≈ 0.72 of the size.
    let y = match position {
        TopLeft | Top | TopRight => margin + size * 0.72,
        Left | Center | Right => page.height / 2.0 + size * 0.36,
        BottomLeft | Bottom | BottomRight => page.height - margin,
    };
    (x, y, anchor)
}

pub fn number_marks(params: &NumberParams, pages: &[PageInfo]) -> Vec<Mark> {
    let indices = params.range.indices(pages.len());
    let last = params.start + indices.len().saturating_sub(1) as u32;
    indices
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            let n = params.start + k as u32;
            let text = params.template.replace("{n}", &n.to_string()).replace("{total}", &last.to_string());
            let (x, y, anchor) = spot(params.position, &pages[i as usize], params.margin, params.size);
            Mark::Text {
                page: i,
                x,
                y,
                size: params.size,
                text,
                font: params.font,
                anchor,
                color: params.color,
                opacity: 1.0,
                rotation: 0.0,
            }
        })
        .collect()
}

pub fn watermark_marks(params: &WatermarkParams, pages: &[PageInfo]) -> MoryResult<Vec<Mark>> {
    // Counter-clockwise as the user thinks of it; marks turn clockwise.
    let rotation = -params.rotation;
    let image = match &params.image {
        Some(path) => {
            let (w, h) = image::image_dimensions(path).map_err(|e| MoryError::Image(e.to_string()))?;
            Some((path.clone(), h as f32 / w.max(1) as f32))
        }
        None if params.text.trim().is_empty() => {
            return Err(MoryError::InvalidParams("empty watermark".into()))
        }
        None => None,
    };
    let mut marks = Vec::new();
    for i in params.range.indices(pages.len()) {
        let page = &pages[i as usize];
        // Centres of the copies.
        let (item_w, item_h) = match &image {
            Some((_, aspect)) => {
                let w = page.width * params.scale.clamp(0.01, 1.0);
                (w, w * aspect)
            }
            // Text width is estimated here (the script measures it exactly).
            None => (params.text.chars().count() as f32 * params.size * 0.55, params.size),
        };
        let centres: Vec<(f32, f32)> = if params.tile {
            // A grid along the turned text: rows in its direction, spaced
            // across it, over the page's whole diagonal, kept where they show.
            let (sx, sy) = (item_w + params.size.max(item_h) * 2.5, item_h * 3.5 + 24.0);
            let r = rotation.to_radians();
            let (c, s) = (r.cos(), r.sin());
            let (mx, my) = (page.width / 2.0, page.height / 2.0);
            let reach = (page.width.hypot(page.height) / 2.0) + sx.max(sy);
            let mut out = Vec::new();
            let rows = (reach / sy).ceil() as i32;
            let cols = (reach / sx).ceil() as i32;
            for row in -rows..=rows {
                let shift = if row.rem_euclid(2) == 1 { sx / 2.0 } else { 0.0 };
                for col in -cols..=cols {
                    let (u, v) = (col as f32 * sx + shift, row as f32 * sy);
                    let (x, y) = (mx + u * c - v * s, my + u * s + v * c);
                    let pad = item_w.max(item_h) / 2.0;
                    if x > -pad && x < page.width + pad && y > -pad && y < page.height + pad {
                        out.push((x, y));
                    }
                }
            }
            out
        } else {
            let margin = 36.0;
            let (x, y, _) = spot(params.position, page, margin, 0.0);
            let cx = match params.position {
                Position::TopLeft | Position::Left | Position::BottomLeft => x + item_w / 2.0,
                Position::TopRight | Position::Right | Position::BottomRight => x - item_w / 2.0,
                _ => x,
            };
            let cy = match params.position {
                Position::TopLeft | Position::Top | Position::TopRight => margin + item_h / 2.0,
                Position::BottomLeft | Position::Bottom | Position::BottomRight => {
                    page.height - margin - item_h / 2.0
                }
                _ => y,
            };
            vec![(cx, cy)]
        };
        for (cx, cy) in centres {
            marks.push(match &image {
                Some((path, _)) => Mark::Image {
                    page: i,
                    x: cx - item_w / 2.0,
                    y: cy - item_h / 2.0,
                    width: item_w,
                    height: item_h,
                    path: path.clone(),
                    opacity: params.opacity,
                    rotation,
                },
                None => {
                    // Baseline a third of the size below the centre, along the turn.
                    let r = rotation.to_radians();
                    let d = params.size * 0.36;
                    Mark::Text {
                        page: i,
                        x: cx - r.sin() * d,
                        y: cy + r.cos() * d,
                        size: params.size,
                        text: params.text.clone(),
                        font: params.font,
                        anchor: Anchor::Center,
                        color: params.color,
                        opacity: params.opacity,
                        rotation,
                    }
                }
            });
        }
    }
    Ok(marks)
}

/// sRGB profile every Windows and Mac has, for the PDF/A output intent.
fn srgb_profile() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let path = PathBuf::from("/System/Library/ColorSync/Profiles/sRGB Profile.icc");
        return path.is_file().then_some(path);
    }
    let windir =
        std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let path = windir.join(r"System32\spool\drivers\color\sRGB Color Space Profile.icm");
    path.is_file().then_some(path)
}

/// PDF/A-2b through Ghostscript, with an sRGB output intent.
fn pdf_a(tools: &PdfTools, input: &Path, output: &Path, work: &Path, ctx: &JobContext) -> MoryResult<()> {
    let gs = tools
        .ghostscript
        .as_deref()
        .ok_or_else(|| MoryError::PackMissing(mory_sidecar::packs::GHOSTSCRIPT.into()))?;
    let profile = srgb_profile().ok_or_else(|| MoryError::Other("no sRGB profile in the system".into()))?;
    fs::create_dir_all(work)?;
    let ps_path = |p: &Path| p.to_string_lossy().replace('\\', "/").replace('(', "\\(").replace(')', "\\)");
    let def = work.join("pdfa_def.ps");
    fs::write(
        &def,
        format!(
            "%!\n/ICCProfile ({}) def\n\
             [/_objdef {{icc_PDFA}} /type /stream /OBJ pdfmark\n\
             [{{icc_PDFA}} <</N 3>> /PUT pdfmark\n\
             [{{icc_PDFA}} ICCProfile (r) file /PUT pdfmark\n\
             [/_objdef {{OutputIntent_PDFA}} /type /dict /OBJ pdfmark\n\
             [{{OutputIntent_PDFA}} << /Type /OutputIntent /S /GTS_PDFA1 /DestOutputProfile {{icc_PDFA}} \
             /OutputConditionIdentifier (sRGB) >> /PUT pdfmark\n\
             [{{Catalog}} <</OutputIntents [ {{OutputIntent_PDFA}} ]>> /PUT pdfmark\n",
            ps_path(&profile)
        ),
    )?;
    let profile_dir = profile.parent().map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let args = vec![
        "-q".to_string(),
        "-dPDFA=2".into(),
        "-dBATCH".into(),
        "-dNOPAUSE".into(),
        "-sColorConversionStrategy=RGB".into(),
        "-dPDFACompatibilityPolicy=1".into(),
        format!("--permit-file-read={profile_dir}/"),
        "-sDEVICE=pdfwrite".into(),
        format!("-sOutputFile={}", output.display()),
        path_arg(&def),
        path_arg(input),
    ];
    runner::run(gs, &args, ctx, |_, _| None)?;
    if !output.is_file() {
        return Err(MoryError::Sidecar { tool: "ghostscript".into(), message: "no PDF/A written".into() });
    }
    Ok(())
}

/// A searchable PDF: pages as pictures with Tesseract's text under them.
fn ocr(
    mutool: &Path,
    tools: &PdfTools,
    input: &Path,
    languages: &[String],
    output: &Path,
    work: &Path,
    ctx: &JobContext,
) -> MoryResult<()> {
    if languages.is_empty() {
        return Err(MoryError::InvalidParams("no OCR language".into()));
    }
    // mutool takes one folder: the chosen languages' files, linked together.
    let dir = work.join("tessdata");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    for lang in languages {
        let (_, file) = tools
            .languages
            .iter()
            .find(|(code, _)| code == lang)
            .ok_or_else(|| MoryError::PackMissing(format!("ocr-{lang}")))?;
        let dest = dir.join(format!("{lang}.traineddata"));
        if fs::hard_link(file, &dest).is_err() {
            fs::copy(file, &dest)?;
        }
    }
    let total = info(mutool, input, None, work)?.pages.len().max(1) as f32;
    let args = vec![
        "draw".to_string(),
        "-r".into(),
        "300".into(),
        "-F".into(),
        "ocr.pdf".into(),
        "-t".into(),
        languages.join("+"),
        "-d".into(),
        path_arg(&dir),
        "-o".into(),
        path_arg(output),
        path_arg(input),
    ];
    let mut done = 0.0;
    runner::run(mutool, &args, ctx, |stream, line| {
        (stream == Stream::Stderr && line.starts_with("page ")).then(|| {
            done += 1.0;
            (done / total).min(0.98)
        })
    })
    .map_err(mutool_error)?;
    Ok(())
}

// ---- Compare PDF -------------------------------------------------------------------------

/// A text line and its box, visual points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A line that is only in one of the two files.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub page: u32,
    pub line: TextLine,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    /// Lines of the first file that the second does not have.
    pub removed: Vec<Change>,
    /// Lines of the second file that the first does not have.
    pub added: Vec<Change>,
    pub pages_a: Vec<PageInfo>,
    pub pages_b: Vec<PageInfo>,
}

pub fn text(mutool: &Path, input: &Path, work: &Path, ctx: &JobContext) -> MoryResult<Vec<Vec<TextLine>>> {
    let answer = script(mutool, work, json!({ "op": "text", "input": input }), ctx)?;
    serde_json::from_value(answer["text"].clone()).map_err(|e| MoryError::Other(e.to_string()))
}

pub fn compare(mutool: &Path, a: &Path, b: &Path, work: &Path, ctx: &JobContext) -> MoryResult<Comparison> {
    let ta = text(mutool, a, &work.join("a"), ctx)?;
    ctx.progress(0.4);
    let tb = text(mutool, b, &work.join("b"), ctx)?;
    ctx.progress(0.8);
    let (removed, added) = diff_lines(&ta, &tb);
    Ok(Comparison {
        removed,
        added,
        pages_a: info(mutool, a, None, &work.join("a"))?.pages,
        pages_b: info(mutool, b, None, &work.join("b"))?.pages,
    })
}

fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Line-level difference: lines of `a` not matched in `b` and the other
/// way round, by the longest common subsequence of normalised lines.
/// Very long documents are compared page by page to bound the memory.
pub fn diff_lines(a: &[Vec<TextLine>], b: &[Vec<TextLine>]) -> (Vec<Change>, Vec<Change>) {
    let flat = |doc: &[Vec<TextLine>]| -> Vec<(u32, TextLine, String)> {
        doc.iter()
            .enumerate()
            .flat_map(|(p, lines)| lines.iter().map(move |l| (p as u32, l.clone(), normalize(&l.text))))
            .collect()
    };
    let (fa, fb) = (flat(a), flat(b));
    if fa.len() * fb.len() > 16_000_000 {
        let mut removed = Vec::new();
        let mut added = Vec::new();
        for p in 0..a.len().max(b.len()) {
            let pa = a.get(p).cloned().map_or_else(Vec::new, |l| vec![l]);
            let pb = b.get(p).cloned().map_or_else(Vec::new, |l| vec![l]);
            let (r, ad) = diff_lines(&pa, &pb);
            removed.extend(r.into_iter().map(|c| Change { page: p as u32, ..c }));
            added.extend(ad.into_iter().map(|c| Change { page: p as u32, ..c }));
        }
        return (removed, added);
    }
    let (n, m) = (fa.len(), fb.len());
    // lcs[i][j]: LCS length of fa[i..] and fb[j..].
    let mut lcs = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[at(i, j)] = if fa[i].2 == fb[j].2 {
                lcs[at(i + 1, j + 1)] + 1
            } else {
                lcs[at(i + 1, j)].max(lcs[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut removed = Vec::new();
    let mut added = Vec::new();
    while i < n && j < m {
        if fa[i].2 == fb[j].2 {
            i += 1;
            j += 1;
        } else if lcs[at(i + 1, j)] >= lcs[at(i, j + 1)] {
            removed.push(Change { page: fa[i].0, line: fa[i].1.clone() });
            i += 1;
        } else {
            added.push(Change { page: fb[j].0, line: fb[j].1.clone() });
            j += 1;
        }
    }
    removed.extend(fa[i..].iter().map(|(p, l, _)| Change { page: *p, line: l.clone() }));
    added.extend(fb[j..].iter().map(|(p, l, _)| Change { page: *p, line: l.clone() }));
    (removed, added)
}

#[cfg(test)]
mod tests;
