//! ICO Generator — multi-size Windows icons (`.ico`), cursors (`.cur`) and a
//! favicon set out of one picture or SVG. Spec: docs/tools/ico-generator.md.
//!
//! Every size is drawn from the source on its own: an SVG is rasterised at
//! that size (sharp 16 px), a raster is resampled with the size's filter, and
//! a size may take its own hand-drawn picture instead. A source that is not
//! square is fitted inside the square and centred on transparency.
//!
//! The other way round, `entries` reads an `.ico` / `.cur` back into images.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Cursor, Write};
use std::path::{Path, PathBuf};

use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use image::{imageops, DynamicImage, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};

use crate::crop_stretch::ResampleFilter;
use crate::imageio;

/// Sizes the tool offers, in pixels.
pub const SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
/// The "Windows" preset: Explorer and the taskbar at 100–250 % scaling.
pub const WINDOWS_SIZES: [u32; 7] = [16, 20, 24, 32, 40, 48, 256];
/// What goes into `favicon.ico` of the favicon set.
pub const FAVICON_ICO_SIZES: [u32; 3] = [16, 32, 48];
/// Every size the favicon set draws: the ICO plus the PNGs.
pub const FAVICON_SIZES: [u32; 6] = [16, 32, 48, 180, 192, 512];
/// ICO and CUR entries cannot be larger.
pub const MAX_ENTRY: u32 = 256;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IcoOutput {
    #[default]
    Ico,
    Cur,
    /// `favicon.ico` + touch and manifest icons + `site.webmanifest`, zipped.
    Favicon,
}

impl IcoOutput {
    /// Extension of the file `write` produces.
    pub fn extension(self) -> &'static str {
        match self {
            IcoOutput::Ico => "ico",
            IcoOutput::Cur => "cur",
            IcoOutput::Favicon => "zip",
        }
    }
}

/// How entries are stored inside the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IcoStorage {
    /// 256 as PNG (smaller), the rest as BMP (read by everything).
    #[default]
    Auto,
    /// Every entry as PNG: smallest, Windows Vista and later.
    Png,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeParams {
    pub size: u32,
    #[serde(default)]
    pub filter: ResampleFilter,
    /// A picture drawn for this size; `None` takes the main source.
    #[serde(default)]
    pub source: Option<PathBuf>,
}

/// Cursor hotspot as a fraction of the side (0–1), so one click serves every size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hotspot {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IcoParams {
    #[serde(default)]
    pub output: IcoOutput,
    /// The entries for ICO and CUR. The favicon set draws `FAVICON_SIZES`
    /// and takes only the filter and picture of a matching entry from here.
    pub sizes: Vec<SizeParams>,
    #[serde(default)]
    pub storage: IcoStorage,
    /// CUR only; top-left when not set.
    #[serde(default)]
    pub hotspot: Option<Hotspot>,
}

impl IcoParams {
    /// The quick action's settings: the Windows preset, Lanczos, ICO.
    pub fn windows() -> IcoParams {
        IcoParams {
            output: IcoOutput::Ico,
            sizes: WINDOWS_SIZES
                .iter()
                .map(|&size| SizeParams { size, filter: ResampleFilter::Lanczos, source: None })
                .collect(),
            storage: IcoStorage::Auto,
            hotspot: None,
        }
    }

    /// Sizes to draw, smallest first, each once.
    fn plan(&self) -> MoryResult<Vec<SizeParams>> {
        let mut plan: Vec<SizeParams> = match self.output {
            IcoOutput::Favicon => FAVICON_SIZES
                .iter()
                .map(|&size| {
                    self.sizes.iter().find(|s| s.size == size).cloned().unwrap_or(SizeParams {
                        size,
                        filter: ResampleFilter::Lanczos,
                        source: None,
                    })
                })
                .collect(),
            IcoOutput::Ico | IcoOutput::Cur => self.sizes.clone(),
        };
        plan.sort_by_key(|s| s.size);
        plan.dedup_by_key(|s| s.size);
        if plan.is_empty() {
            return Err(MoryError::InvalidParams("no sizes selected".into()));
        }
        if self.output != IcoOutput::Favicon {
            if let Some(bad) = plan.iter().find(|s| s.size == 0 || s.size > MAX_ENTRY) {
                return Err(MoryError::InvalidParams(format!("icon size {} is not 1–{MAX_ENTRY}", bad.size)));
            }
        }
        Ok(plan)
    }
}

/// One drawn size.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub size: u32,
    pub image: RgbaImage,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IcoOutcome {
    pub bytes: u64,
    /// Largest size drawn, for the name template.
    pub size: u32,
}

/// A decoded source, kept while drawing every size from it.
enum Source {
    Raster(RgbaImage),
    Svg(Box<usvg::Tree>),
}

fn is_svg(path: &Path) -> bool {
    matches!(media::extension(path).as_str(), "svg" | "svgz")
}

/// An SVG file parsed for drawing, with system fonts for `<text>`.
pub(crate) fn svg_tree(path: &Path) -> MoryResult<usvg::Tree> {
    let mut options =
        usvg::Options { resources_dir: path.parent().map(Path::to_path_buf), ..Default::default() };
    options.fontdb_mut().load_system_fonts();
    usvg::Tree::from_data(&fs::read(path)?, &options).map_err(|e| MoryError::Image(format!("svg: {e}")))
}

fn load_source(path: &Path) -> MoryResult<Source> {
    if is_svg(path) {
        return Ok(Source::Svg(Box::new(svg_tree(path)?)));
    }
    if matches!(media::extension(path).as_str(), "ico" | "cur") {
        // The image crate reads only ICO, and only one entry: take the largest.
        let largest = entries(path)?
            .into_iter()
            .max_by_key(|e| e.image.width() * e.image.height())
            .ok_or_else(|| MoryError::Image("the icon has no images".into()))?;
        return Ok(Source::Raster(largest.image));
    }
    Ok(Source::Raster(imageio::load_oriented(path)?.to_rgba8()))
}

/// `source` drawn into a `size` square: fitted, centred, transparent around.
fn draw(source: &Source, size: u32, filter: ResampleFilter) -> MoryResult<RgbaImage> {
    match source {
        Source::Raster(img) => {
            let (w, h) = img.dimensions();
            if (w, h) == (size, size) {
                return Ok(img.clone());
            }
            let scale = f64::from(size) / f64::from(w.max(h));
            let fw = ((f64::from(w) * scale).round() as u32).clamp(1, size);
            let fh = ((f64::from(h) * scale).round() as u32).clamp(1, size);
            let resized = imageops::resize(img, fw, fh, filter.to_image());
            let mut canvas = RgbaImage::new(size, size);
            imageops::overlay(&mut canvas, &resized, i64::from((size - fw) / 2), i64::from((size - fh) / 2));
            Ok(canvas)
        }
        Source::Svg(tree) => {
            let view = tree.size();
            let scale = size as f32 / view.width().max(view.height());
            let dx = (size as f32 - view.width() * scale) / 2.0;
            let dy = (size as f32 - view.height() * scale) / 2.0;
            let mut pixmap = tiny_skia::Pixmap::new(size, size)
                .ok_or_else(|| MoryError::Image("svg: empty size".into()))?;
            resvg::render(
                tree,
                tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
                &mut pixmap.as_mut(),
            );
            RgbaImage::from_raw(size, size, pixmap.take_demultiplied())
                .ok_or_else(|| MoryError::Image("svg: bad pixel buffer".into()))
        }
    }
}

/// Draws every size of `params` from `input` (or the size's own picture).
pub fn render(input: &Path, params: &IcoParams, ctx: &JobContext) -> MoryResult<Vec<Rendered>> {
    render_from(input, None, params, ctx)
}

/// `render` with the main source already decoded (the converter reads
/// HEIC, PSD, DDS… which `load_source` does not).
pub fn render_image(image: RgbaImage, params: &IcoParams, ctx: &JobContext) -> MoryResult<Vec<Rendered>> {
    render_from(Path::new(""), Some(Source::Raster(image)), params, ctx)
}

/// A photo is many times larger than any icon: Lanczos from 18 Mpx down to
/// each size took seconds per size. Shrinking once to 4× the largest size
/// (bilinear, still far more pixels than the filters need) makes it instant.
/// Small sources (pixel art) are never touched, so Nearest stays exact.
fn shrunk(source: Source, largest: u32) -> Source {
    let limit = largest.saturating_mul(4);
    match source {
        Source::Raster(img) if img.width().max(img.height()) > limit => {
            let scale = f64::from(limit) / f64::from(img.width().max(img.height()));
            let w = ((f64::from(img.width()) * scale).round() as u32).max(1);
            let h = ((f64::from(img.height()) * scale).round() as u32).max(1);
            Source::Raster(imageops::resize(&img, w, h, imageops::FilterType::Triangle))
        }
        other => other,
    }
}

fn render_from(
    input: &Path,
    main: Option<Source>,
    params: &IcoParams,
    ctx: &JobContext,
) -> MoryResult<Vec<Rendered>> {
    let plan = params.plan()?;
    let largest = plan.iter().map(|s| s.size).max().unwrap_or(256);
    let mut sources: Vec<(PathBuf, Source)> =
        main.map(|s| (input.to_path_buf(), shrunk(s, largest))).into_iter().collect();
    let mut out = Vec::with_capacity(plan.len());
    for (i, spec) in plan.iter().enumerate() {
        ctx.check()?;
        let path = spec.source.clone().unwrap_or_else(|| input.to_path_buf());
        let index = match sources.iter().position(|(p, _)| *p == path) {
            Some(index) => index,
            None => {
                sources.push((path.clone(), shrunk(load_source(&path)?, largest)));
                sources.len() - 1
            }
        };
        out.push(Rendered { size: spec.size, image: draw(&sources[index].1, spec.size, spec.filter)? });
        ctx.progress((i + 1) as f32 / plan.len() as f32 * 0.9);
    }
    Ok(out)
}

fn hotspot_at(hotspot: Option<Hotspot>, size: u32) -> (u16, u16) {
    let at = |f: f64| ((f.clamp(0.0, 1.0) * f64::from(size)).floor() as u32).min(size - 1) as u16;
    hotspot.map_or((0, 0), |h| (at(h.x), at(h.y)))
}

/// An ICO or CUR file of `images` in memory.
fn encode_icon(images: &[&Rendered], params: &IcoParams) -> MoryResult<Vec<u8>> {
    let cursor = params.output == IcoOutput::Cur;
    let mut dir = IconDir::new(if cursor { ResourceType::Cursor } else { ResourceType::Icon });
    for r in images {
        let mut icon = IconImage::from_rgba_data(r.size, r.size, r.image.as_raw().clone());
        if cursor {
            icon.set_cursor_hotspot(Some(hotspot_at(params.hotspot, r.size)));
        }
        let png = params.storage == IcoStorage::Png || r.size >= MAX_ENTRY;
        let entry =
            if png { IconDirEntry::encode_as_png(&icon)? } else { IconDirEntry::encode_as_bmp(&icon)? };
        dir.add_entry(entry);
    }
    let mut bytes = Vec::new();
    dir.write(&mut bytes)?;
    Ok(bytes)
}

fn png_bytes(img: &RgbaImage) -> MoryResult<Vec<u8>> {
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .map_err(imageio::img_err)?;
    Ok(bytes)
}

const WEBMANIFEST: &str = r#"{
  "icons": [
    { "src": "/icon-192.png", "sizes": "192x192", "type": "image/png" },
    { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png" }
  ]
}
"#;

/// The favicon set as one zip: the files a site puts in its root.
fn write_favicon_zip(rendered: &[Rendered], params: &IcoParams, output: &Path) -> MoryResult<()> {
    let by_size = |size: u32| {
        rendered
            .iter()
            .find(|r| r.size == size)
            .ok_or_else(|| MoryError::InvalidParams(format!("size {size} was not drawn")))
    };
    let ico: Vec<&Rendered> = FAVICON_ICO_SIZES.iter().map(|&s| by_size(s)).collect::<MoryResult<_>>()?;
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("favicon.ico", encode_icon(&ico, params)?),
        ("apple-touch-icon.png", png_bytes(&by_size(180)?.image)?),
        ("icon-192.png", png_bytes(&by_size(192)?.image)?),
        ("icon-512.png", png_bytes(&by_size(512)?.image)?),
        ("site.webmanifest", WEBMANIFEST.as_bytes().to_vec()),
    ];
    let zip_err = |e: zip::result::ZipError| MoryError::Other(format!("zip: {e}"));
    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(output)?));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in files {
        zip.start_file(name, options).map_err(zip_err)?;
        zip.write_all(&bytes)?;
    }
    zip.finish().map_err(zip_err)?.flush()?;
    Ok(())
}

/// Writes what `render` drew as the file `params.output` asks for.
pub fn write(rendered: &[Rendered], output: &Path, params: &IcoParams) -> MoryResult<IcoOutcome> {
    match params.output {
        IcoOutput::Favicon => write_favicon_zip(rendered, params, output)?,
        IcoOutput::Ico | IcoOutput::Cur => {
            let images: Vec<&Rendered> = rendered.iter().collect();
            fs::write(output, encode_icon(&images, params)?)?;
        }
    }
    Ok(IcoOutcome {
        bytes: fs::metadata(output)?.len(),
        size: rendered.iter().map(|r| r.size).max().unwrap_or(0),
    })
}

/// `render` + `write`, for the CLI and the Explorer quick action.
pub fn run(input: &Path, output: &Path, params: &IcoParams, ctx: &JobContext) -> MoryResult<IcoOutcome> {
    let rendered = render(input, params, ctx)?;
    ctx.check()?;
    let outcome = write(&rendered, output, params)?;
    ctx.progress(1.0);
    Ok(outcome)
}

// ---------------------------------------------------------------------------
// reading icons back
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryInfo {
    pub width: u32,
    pub height: u32,
    pub bits_per_pixel: u16,
    /// Stored as PNG (otherwise BMP).
    pub png: bool,
    /// Cursors only.
    pub hotspot: Option<(u16, u16)>,
}

pub struct Entry {
    pub info: EntryInfo,
    pub image: RgbaImage,
}

/// Every image inside an `.ico` / `.cur`, in file order.
pub fn entries(path: &Path) -> MoryResult<Vec<Entry>> {
    let dir = IconDir::read(BufReader::new(File::open(path)?))
        .map_err(|e| MoryError::Image(format!("icon: {e}")))?;
    dir.entries()
        .iter()
        .map(|e| {
            let icon = e.decode().map_err(|err| MoryError::Image(format!("icon: {err}")))?;
            let (width, height) = (icon.width(), icon.height());
            let image = RgbaImage::from_raw(width, height, icon.into_rgba_data())
                .ok_or_else(|| MoryError::Image("icon: bad pixel buffer".into()))?;
            let info = EntryInfo {
                width,
                height,
                bits_per_pixel: e.bits_per_pixel(),
                png: e.is_png(),
                hotspot: e.cursor_hotspot(),
            };
            Ok(Entry { info, image })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn sizes(list: &[u32], filter: ResampleFilter) -> Vec<SizeParams> {
        list.iter().map(|&size| SizeParams { size, filter, source: None }).collect()
    }

    /// A wide picture: red left half, blue right half.
    fn wide(dir: &Path) -> PathBuf {
        let path = dir.join("wide.png");
        RgbaImage::from_fn(
            200,
            100,
            |x, _| if x < 100 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 255]) },
        )
        .save(&path)
        .unwrap();
        path
    }

    #[test]
    fn ico_has_every_size_square_and_256_as_png() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let output = dir.path().join("out.ico");
        let out = run(&input, &output, &IcoParams::windows(), &JobContext::detached()).unwrap();
        assert_eq!(out.size, 256);
        let read = entries(&output).unwrap();
        let got: Vec<u32> = read.iter().map(|e| e.info.width).collect();
        assert_eq!(got, WINDOWS_SIZES.to_vec());
        for e in &read {
            assert_eq!(e.info.width, e.info.height);
            assert_eq!(e.info.png, e.info.width == 256, "{}", e.info.width);
        }
        // Fitted inside the square: transparent above and below, colour in the middle.
        let big = &read.last().unwrap().image;
        assert_eq!(big.get_pixel(128, 2)[3], 0);
        assert_eq!(big.get_pixel(10, 128).0, [255, 0, 0, 255]);
        assert_eq!(big.get_pixel(245, 128).0, [0, 0, 255, 255]);
    }

    #[test]
    fn all_png_storage_and_dedup() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let output = dir.path().join("out.ico");
        let params = IcoParams {
            sizes: sizes(&[32, 16, 32], ResampleFilter::Nearest),
            storage: IcoStorage::Png,
            ..IcoParams::windows()
        };
        run(&input, &output, &params, &JobContext::detached()).unwrap();
        let read = entries(&output).unwrap();
        assert_eq!(read.iter().map(|e| e.info.width).collect::<Vec<_>>(), vec![16, 32]);
        assert!(read.iter().all(|e| e.info.png));
    }

    #[test]
    fn cursor_keeps_the_hotspot_per_size() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let output = dir.path().join("out.cur");
        let params = IcoParams {
            output: IcoOutput::Cur,
            sizes: sizes(&[32, 48], ResampleFilter::Lanczos),
            hotspot: Some(Hotspot { x: 0.5, y: 1.0 }),
            ..IcoParams::windows()
        };
        run(&input, &output, &params, &JobContext::detached()).unwrap();
        let read = entries(&output).unwrap();
        assert_eq!(read[0].info.hotspot, Some((16, 31)));
        assert_eq!(read[1].info.hotspot, Some((24, 47)));
    }

    #[test]
    fn own_picture_replaces_one_size() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let own = dir.path().join("own16.png");
        RgbaImage::from_pixel(16, 16, Rgba([0, 255, 0, 255])).save(&own).unwrap();
        let output = dir.path().join("out.ico");
        let mut list = sizes(&[16, 32], ResampleFilter::Lanczos);
        list[0].source = Some(own);
        let params = IcoParams { sizes: list, ..IcoParams::windows() };
        run(&input, &output, &params, &JobContext::detached()).unwrap();
        let read = entries(&output).unwrap();
        assert!(read[0].image.pixels().all(|p| p.0 == [0, 255, 0, 255]));
        assert_eq!(read[1].image.get_pixel(2, 16).0, [255, 0, 0, 255]);
    }

    #[test]
    fn svg_is_drawn_at_each_size() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("logo.svg");
        fs::write(
            &input,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="0" y="0" width="10" height="10" fill="#00ff00"/></svg>"##,
        )
        .unwrap();
        let rendered = render(&input, &IcoParams::windows(), &JobContext::detached()).unwrap();
        for r in &rendered {
            assert_eq!(r.image.dimensions(), (r.size, r.size));
            assert_eq!(r.image.get_pixel(r.size / 2, r.size / 2).0, [0, 255, 0, 255]);
            // Edge to edge, no blur at the border.
            assert_eq!(r.image.get_pixel(0, 0).0, [0, 255, 0, 255]);
        }
    }

    #[test]
    fn favicon_set_is_a_zip_of_five_files() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let output = dir.path().join("favicon.zip");
        let params = IcoParams { output: IcoOutput::Favicon, sizes: vec![], ..IcoParams::windows() };
        let out = run(&input, &output, &params, &JobContext::detached()).unwrap();
        assert_eq!(out.size, 512);
        let mut zip = zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
        let mut names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(
            names,
            ["apple-touch-icon.png", "favicon.ico", "icon-192.png", "icon-512.png", "site.webmanifest"]
        );
        let ico = dir.path().join("favicon.ico");
        std::io::copy(&mut zip.by_name("favicon.ico").unwrap(), &mut File::create(&ico).unwrap()).unwrap();
        assert_eq!(entries(&ico).unwrap().iter().map(|e| e.info.width).collect::<Vec<_>>(), vec![16, 32, 48]);
    }

    #[test]
    fn rejects_empty_and_oversized_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let ctx = JobContext::detached();
        let empty = IcoParams { sizes: vec![], ..IcoParams::windows() };
        assert!(matches!(render(&input, &empty, &ctx), Err(MoryError::InvalidParams(_))));
        let big = IcoParams { sizes: sizes(&[512], ResampleFilter::Lanczos), ..IcoParams::windows() };
        assert!(matches!(render(&input, &big, &ctx), Err(MoryError::InvalidParams(_))));
    }

    #[test]
    fn an_icon_is_a_source_too() {
        let dir = tempfile::tempdir().unwrap();
        let input = wide(dir.path());
        let ico = dir.path().join("in.ico");
        run(&input, &ico, &IcoParams::windows(), &JobContext::detached()).unwrap();
        let params = IcoParams { sizes: sizes(&[16], ResampleFilter::Lanczos), ..IcoParams::windows() };
        let rendered = render(&ico, &params, &JobContext::detached()).unwrap();
        assert_eq!(rendered[0].image.dimensions(), (16, 16));
    }
}
