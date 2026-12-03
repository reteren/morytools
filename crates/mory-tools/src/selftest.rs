//! Self-test: the tools that need no pack run once on pictures made here, so a
//! machine nobody here can sit at (a Mac) reports what works on it. Nothing of
//! the user's is read: the inputs are drawn in code, the outputs stay in
//! `work`. `src-tauri` adds the system, the packs and the log, and zips it.

use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use mory_core::{JobContext, MoryError, MoryResult};
use serde::Serialize;

use crate::{
    ascii_art, color_picker, compress, converter, crop_stretch, ico_generator, metadata, repix, sprite_sheet,
    text_styler, texture_ripper,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub ms: u64,
    /// What came out (size, count), or the error.
    pub detail: String,
}

/// Inputs made by [`fixtures`].
struct Fixtures {
    /// 240 x 160, gradients, a transparent hole.
    png: PathBuf,
    /// The same, opaque, as JPEG.
    jpg: PathBuf,
    /// Four 64 x 48 frames.
    gif: PathBuf,
    /// A 4 x 2 grid of 32 px cells.
    sheet: PathBuf,
}

fn fixtures(dir: &Path) -> MoryResult<Fixtures> {
    fs::create_dir_all(dir)?;
    let save = |img: &RgbaImage, name: &str| -> MoryResult<PathBuf> {
        let path = dir.join(name);
        img.save_with_format(&path, ImageFormat::Png).map_err(crate::imageio::img_err)?;
        Ok(path)
    };
    let picture = RgbaImage::from_fn(240, 160, |x, y| {
        let hole = (90..150).contains(&x) && (50..110).contains(&y);
        let tile = ((x / 20) + (y / 20)) % 2 == 0;
        Rgba([x as u8, (y * 3 / 2) as u8, if tile { 220 } else { 40 }, if hole { 0 } else { 255 }])
    });
    // Written fast and unfiltered, as cameras and screenshots often are: there
    // is something for Compress to win.
    let png = dir.join("picture.png");
    {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use image::ImageEncoder;
        let file = std::io::BufWriter::new(fs::File::create(&png)?);
        PngEncoder::new_with_quality(file, CompressionType::Fast, FilterType::NoFilter)
            .write_image(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgba8)
            .map_err(crate::imageio::img_err)?;
    }

    let jpg = dir.join("photo.jpg");
    let opaque = RgbImage::from_fn(240, 160, |x, y| Rgb([x as u8, (y * 3 / 2) as u8, ((x + y) / 2) as u8]));
    opaque.save_with_format(&jpg, ImageFormat::Jpeg).map_err(crate::imageio::img_err)?;

    let gif = dir.join("frames.gif");
    {
        let file = fs::File::create(&gif)?;
        let mut encoder = GifEncoder::new(file);
        encoder.set_repeat(Repeat::Infinite).map_err(crate::imageio::img_err)?;
        for i in 0..4u32 {
            let frame = RgbaImage::from_fn(64, 48, |x, y| {
                let on = x / 16 == i;
                Rgba([if on { 240 } else { 30 }, (y * 5) as u8, 90, 255])
            });
            encoder
                .encode_frame(Frame::from_parts(frame, 0, 0, Delay::from_numer_denom_ms(100, 1)))
                .map_err(crate::imageio::img_err)?;
        }
    }

    let sheet_img = RgbaImage::from_fn(128, 64, |x, y| {
        let (cx, cy) = (x % 32, y % 32);
        let inside = (6..26).contains(&cx) && (6..26).contains(&cy);
        if inside {
            Rgba([(x / 32 * 60) as u8, (y / 32 * 120) as u8, 200, 255])
        } else {
            Rgba([0, 0, 0, 0])
        }
    });
    let sheet = save(&sheet_img, "sheet.png")?;
    Ok(Fixtures { png, jpg, gif, sheet })
}

fn size_of(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(m) => format!("{} bytes", m.len()),
        Err(e) => format!("no output: {e}"),
    }
}

/// Runs every check into `work` (created; outputs land in `work/out`).
/// `on_check` hears each result as it comes; `ctx` hears the progress.
pub fn run(work: &Path, ctx: &JobContext, mut on_check: impl FnMut(&Check)) -> MoryResult<Vec<Check>> {
    let input = fixtures(&work.join("in"))?;
    let out = work.join("out");
    fs::create_dir_all(&out)?;
    let o = |name: &str| out.join(name);

    type Step<'a> = (&'static str, Box<dyn FnOnce() -> MoryResult<String> + 'a>);
    #[allow(unused_mut)]
    let mut steps: Vec<Step> = vec![
        (
            "crop-stretch png",
            Box::new(|| {
                let p = crop_stretch::CropStretchParams {
                    crop: Some(crop_stretch::CropRect { x: 20, y: 10, width: 200, height: 140 }),
                    output: Some(crop_stretch::fraction(200, 140, 2)),
                    filter: crop_stretch::ResampleFilter::default(),
                    start_ms: None,
                    end_ms: None,
                    speed: 1.0,
                    tracks: Default::default(),
                };
                let r = crop_stretch::run(&input.png, &o("crop.png"), &p, ctx)?;
                Ok(format!("{}x{}, {} bytes", r.width, r.height, r.bytes))
            }),
        ),
        (
            "crop-stretch gif",
            Box::new(|| {
                let p = crop_stretch::CropStretchParams {
                    crop: None,
                    output: Some(crop_stretch::fraction(64, 48, 2)),
                    filter: crop_stretch::ResampleFilter::default(),
                    start_ms: None,
                    end_ms: None,
                    speed: 2.0,
                    tracks: Default::default(),
                };
                let r = crop_stretch::run(&input.gif, &o("crop.gif"), &p, ctx)?;
                Ok(format!("{}x{}, {} bytes", r.width, r.height, r.bytes))
            }),
        ),
        ("compress png", Box::new(|| compressed(&input.png, &o("compress.png"), ctx))),
        ("compress jpg", Box::new(|| compressed(&input.jpg, &o("compress.jpg"), ctx))),
        ("convert webp", Box::new(|| converted(&input.png, &o("convert.webp"), work, ctx))),
        ("convert avif", Box::new(|| converted(&input.png, &o("convert.avif"), work, ctx))),
        ("convert jpg", Box::new(|| converted(&input.png, &o("convert.jpg"), work, ctx))),
        ("convert tiff", Box::new(|| converted(&input.png, &o("convert.tiff"), work, ctx))),
        ("convert gif to webp", Box::new(|| converted(&input.gif, &o("convert-anim.webp"), work, ctx))),
        (
            "ico",
            Box::new(|| {
                let p = ico_generator::IcoParams {
                    output: ico_generator::IcoOutput::Ico,
                    sizes: ico_generator::WINDOWS_SIZES
                        .iter()
                        .map(|&size| ico_generator::SizeParams {
                            size,
                            filter: crop_stretch::ResampleFilter::Lanczos,
                            source: None,
                        })
                        .collect(),
                    storage: ico_generator::IcoStorage::Auto,
                    hotspot: None,
                };
                let r = ico_generator::run(&input.png, &o("icon.ico"), &p, ctx)?;
                Ok(format!("{} bytes", r.bytes))
            }),
        ),
        (
            "palette",
            Box::new(|| {
                let p = color_picker::PaletteParams {
                    count: 8,
                    method: color_picker::PaletteMethod::Kmeans,
                    ignore_extremes: false,
                };
                let colors = color_picker::palette(&input.png, &p, ctx)?;
                color_picker::export(&colors, "selftest", &o("palette.png"))?;
                Ok(format!("{} colours", colors.len()))
            }),
        ),
        (
            "sprite sheet slice",
            Box::new(|| {
                let p = sprite_sheet::SliceParams {
                    method: sprite_sheet::SliceMethod::Grid,
                    cell_w: 32,
                    cell_h: 32,
                    margin_x: 0,
                    margin_y: 0,
                    spacing_x: 0,
                    spacing_y: 0,
                    skip_empty: true,
                    output: sprite_sheet::SliceOutput::Gif,
                    fps: 12.0,
                };
                let r = sprite_sheet::slice(&input.sheet, &o("slice.gif"), &p, ctx)?;
                Ok(format!("{} frames, {} bytes", r.frames, r.bytes))
            }),
        ),
        (
            "sprite sheet pack",
            Box::new(|| {
                let p = sprite_sheet::PackParams {
                    layout: sprite_sheet::PackLayout::Maxrects,
                    columns: None,
                    trim: true,
                    padding: 2,
                    extrude: 0,
                    power_of_two: false,
                    max_size: 4096,
                    every_nth: 1,
                };
                let inputs = [input.png.clone(), input.sheet.clone(), input.gif.clone()];
                let atlas = sprite_sheet::pack(&inputs, &o("atlas.png"), &p, None, &work.join("pack"), ctx)?;
                sprite_sheet::write_atlas(&o("atlas.png"), &atlas, sprite_sheet::JsonFormat::TexturePacker)?;
                Ok(format!("{} frames, {}x{}", atlas.frames.len(), atlas.width, atlas.height))
            }),
        ),
        (
            "texture ripper",
            Box::new(|| {
                let pt = |x, y| texture_ripper::Point { x, y };
                let region = texture_ripper::Region {
                    corners: [pt(20.0, 20.0), pt(200.0, 30.0), pt(210.0, 140.0), pt(30.0, 130.0)],
                    width: Some(128),
                    height: Some(96),
                    rotate: 0,
                    flip: false,
                };
                let p = texture_ripper::RipParams { regions: vec![region] };
                let r = texture_ripper::run(&input.jpg, &o("rip.png"), &p, ctx)?;
                Ok(format!("{}x{}, {} bytes", r.width, r.height, r.bytes))
            }),
        ),
        (
            "metadata",
            Box::new(|| {
                let report = metadata::read_image(&input.jpg)?;
                let p = metadata::StripParams { mode: metadata::StripMode::All };
                let r = metadata::strip_image(&input.jpg, &o("stripped.jpg"), &p, ctx)?;
                Ok(format!("{} groups read, {} bytes stripped", report.groups.len(), r.bytes))
            }),
        ),
        (
            "repix",
            Box::new(|| {
                let p = repix::RepixParams { remove_bg: false, limit_colors: true, ..Default::default() };
                let r = repix::run(&input.png, None, &o("repix.png"), &p, ctx)?;
                Ok(format!("{}x{}, {} colours", r.width, r.height, r.palette.len()))
            }),
        ),
        (
            "text styler",
            Box::new(|| {
                let styled = text_styler::style("cursed", "morytools", &text_styler::TextParams::default())?;
                let (w, h) =
                    text_styler::render(&styled, &text_styler::TextImageParams::default(), &o("text.png"))?;
                Ok(format!("{w}x{h}"))
            }),
        ),
        (
            "ascii art",
            Box::new(|| {
                let a = ascii_art::run(&input.png, &o("ascii.png"), &ascii_art::AsciiParams::default(), ctx)?;
                Ok(format!("{} x {} characters, {}", a.columns, a.rows, size_of(&o("ascii.png"))))
            }),
        ),
    ];

    // HEIC through ImageIO (`sips`): a picture made by macOS itself, read back.
    #[cfg(target_os = "macos")]
    steps.push((
        "convert heic (macOS)",
        Box::new(|| {
            let heic = work.join("in").join("photo.heic");
            let made = std::process::Command::new("/usr/bin/sips")
                .args(["-s", "format", "heic"])
                .arg(&input.jpg)
                .arg("--out")
                .arg(&heic)
                .output()?;
            if !made.status.success() {
                return Err(MoryError::Other(format!(
                    "sips could not write HEIC: {}",
                    String::from_utf8_lossy(&made.stderr).trim()
                )));
            }
            converted(&heic, &o("from-heic.png"), work, ctx)
        }),
    ));
    let count = steps.len();
    let mut checks = Vec::with_capacity(count);
    for (i, (name, step)) in steps.into_iter().enumerate() {
        ctx.check()?;
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(step)).unwrap_or_else(|panic| {
            let text = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            Err(MoryError::Other(format!("panicked: {text}")))
        });
        let check = Check {
            name: name.to_string(),
            ok: result.is_ok(),
            ms: started.elapsed().as_millis() as u64,
            detail: match result {
                Ok(detail) => detail,
                Err(e) => e.to_string(),
            },
        };
        on_check(&check);
        checks.push(check);
        ctx.progress((i + 1) as f32 / count as f32);
    }
    Ok(checks)
}

fn compressed(input: &Path, output: &Path, ctx: &JobContext) -> MoryResult<String> {
    let p = compress::CompressParams::with_strength(compress::DEFAULT_STRENGTH);
    let r = compress::run(input, output, &p, ctx)?;
    Ok(format!("{} -> {} bytes", r.original_bytes, r.bytes))
}

fn converted(input: &Path, output: &Path, work: &Path, ctx: &JobContext) -> MoryResult<String> {
    let p = converter::ConvertParams::default();
    let r = converter::run(input, output, &p, &converter::Tools::default(), &work.join("convert"), ctx)?;
    Ok(format!("{}x{}, {} bytes", r.width, r.height, r.bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_check_runs_and_the_portable_ones_pass() {
        let dir = tempfile::tempdir().unwrap();
        let mut heard = 0;
        let checks = run(dir.path(), &JobContext::detached(), |_| heard += 1).unwrap();
        assert_eq!(heard, checks.len());
        let failed: Vec<_> = checks.iter().filter(|c| !c.ok).collect();
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
