//! Animations frame by frame, without FFmpeg: GIF ↔ animated WebP, either
//! of them or a zip of frames → frames, and the frame list FFmpeg reads
//! (concat demuxer) when an animated WebP or a zip of frames becomes video.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, Delay, Frame, RgbaImage};
use mory_core::{media, JobContext, MoryError, MoryResult};
use webp_animation::{
    AnimParams, Encoder, EncoderOptions, EncodingConfig, EncodingType, LossyEncodingConfig,
};

use super::ConvertParams;
use crate::imageio;

/// Frames read from one file at most.
pub const MAX_FRAMES: usize = 5_000;
/// Picture formats a zip of frames may hold.
const FRAME_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "tga", "gif", "tif", "tiff", "qoi"];

/// One frame and how long it is shown.
pub struct Timed {
    pub image: RgbaImage,
    pub delay_ms: u32,
}

fn delay_of(frame: &Frame) -> u32 {
    let (n, d) = frame.delay().numer_denom_ms();
    // Browsers show 0 and 10 ms GIF frames at 100 ms; so do we.
    match n / d.max(1) {
        0..=10 => 100,
        ms => ms,
    }
}

/// More than one frame: a GIF or WebP that moves, or a zip of frames.
pub fn is_animated(path: &Path) -> bool {
    match media::extension(path).as_str() {
        "zip" => true,
        "gif" | "webp" => {
            crate::crop_stretch::probe_animation(path).ok().flatten().is_some_and(|a| a.frame_count > 1)
        }
        _ => false,
    }
}

fn zip_frames(path: &Path, fps: f64) -> MoryResult<Vec<Timed>> {
    let zip_err = |e: zip::result::ZipError| MoryError::Image(format!("zip: {e}"));
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_err)?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .filter(|n| FRAME_EXTENSIONS.contains(&media::extension(Path::new(n)).as_str()))
        .collect();
    // Natural order: frame2 before frame10.
    names.sort_by_key(|n| {
        let digits: String = n.chars().filter(char::is_ascii_digit).collect();
        (digits.len(), digits, n.clone())
    });
    if names.is_empty() {
        return Err(MoryError::InvalidParams("the zip has no pictures".into()));
    }
    let delay_ms = (1000.0 / fps.clamp(0.5, 120.0)).round() as u32;
    names
        .iter()
        .take(MAX_FRAMES)
        .map(|n| {
            let mut bytes = Vec::new();
            zip.by_name(n).map_err(zip_err)?.read_to_end(&mut bytes)?;
            let image = image::load_from_memory(&bytes).map_err(imageio::img_err)?.to_rgba8();
            Ok(Timed { image, delay_ms })
        })
        .collect()
}

fn decoded_frames(path: &Path, fps: f64) -> MoryResult<Vec<Timed>> {
    let collect = |frames: Vec<Frame>| -> Vec<Timed> {
        frames
            .into_iter()
            .take(MAX_FRAMES)
            .map(|f| Timed { delay_ms: delay_of(&f), image: f.into_buffer() })
            .collect()
    };
    match media::extension(path).as_str() {
        "zip" => zip_frames(path, fps),
        "gif" => {
            let decoder = GifDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
            Ok(collect(decoder.into_frames().collect_frames().map_err(imageio::img_err)?))
        }
        "webp" => {
            let decoder = WebPDecoder::new(BufReader::new(File::open(path)?)).map_err(imageio::img_err)?;
            Ok(collect(decoder.into_frames().collect_frames().map_err(imageio::img_err)?))
        }
        other => Err(MoryError::Unsupported(other.to_string())),
    }
}

/// The frames of `path` after the time range and "every N-th frame" of
/// `p`. A dropped frame's time goes to the frame before it, so the
/// animation keeps its length.
pub fn load(path: &Path, p: &ConvertParams) -> MoryResult<Vec<Timed>> {
    let all = decoded_frames(path, p.frames_fps)?;
    let (start, end) = (p.start_ms.unwrap_or(0), p.end_ms.unwrap_or(u64::MAX));
    let every = p.every_nth.max(1) as usize;
    let mut out: Vec<Timed> = Vec::new();
    let mut clock = 0u64;
    let mut index = 0usize;
    for f in all {
        let at = clock;
        clock += u64::from(f.delay_ms);
        if at < start || at >= end {
            continue;
        }
        if index.is_multiple_of(every) {
            out.push(f);
        } else if let Some(last) = out.last_mut() {
            last.delay_ms += f.delay_ms;
        }
        index += 1;
    }
    if out.is_empty() {
        return Err(MoryError::InvalidParams("no frames in that range".into()));
    }
    Ok(out)
}

pub fn write_gif(frames: &[Timed], output: &Path, loop_forever: bool, ctx: &JobContext) -> MoryResult<()> {
    let mut encoder = GifEncoder::new_with_speed(BufWriter::new(File::create(output)?), 10);
    encoder
        .set_repeat(if loop_forever { Repeat::Infinite } else { Repeat::Finite(0) })
        .map_err(imageio::img_err)?;
    for (i, f) in frames.iter().enumerate() {
        ctx.check()?;
        let frame = Frame::from_parts(f.image.clone(), 0, 0, Delay::from_numer_denom_ms(f.delay_ms, 1));
        encoder.encode_frame(frame).map_err(imageio::img_err)?;
        ctx.progress(0.3 + 0.7 * (i + 1) as f32 / frames.len() as f32);
    }
    Ok(())
}

/// Frames of different sizes (a zip) are placed on the first frame's canvas.
fn canvas(frames: &[Timed]) -> (u32, u32) {
    (
        frames.iter().map(|f| f.image.width()).max().unwrap_or(1),
        frames.iter().map(|f| f.image.height()).max().unwrap_or(1),
    )
}

fn fit(image: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if image.dimensions() == (w, h) {
        return image.clone();
    }
    let mut c = RgbaImage::new(w, h);
    image::imageops::replace(
        &mut c,
        image,
        i64::from((w - image.width()) / 2),
        i64::from((h - image.height()) / 2),
    );
    c
}

pub fn write_webp(frames: &[Timed], output: &Path, p: &ConvertParams, ctx: &JobContext) -> MoryResult<()> {
    let (w, h) = canvas(frames);
    let encoding_type = if p.webp_lossless {
        EncodingType::Lossless
    } else {
        EncodingType::Lossy(LossyEncodingConfig::default())
    };
    let options = EncoderOptions {
        anim_params: AnimParams { loop_count: if p.loop_forever { 0 } else { 1 } },
        encoding_config: Some(EncodingConfig {
            encoding_type,
            quality: if p.webp_lossless { 75.0 } else { f32::from(p.webp_quality.min(100)) },
            method: 4,
        }),
        ..Default::default()
    };
    let webp_err = |e: webp_animation::Error| MoryError::Image(format!("WebP: {e}"));
    let mut encoder = Encoder::new_with_options((w, h), options).map_err(webp_err)?;
    let mut t = 0i32;
    for (i, f) in frames.iter().enumerate() {
        ctx.check()?;
        encoder.add_frame(fit(&f.image, w, h).as_raw(), t).map_err(webp_err)?;
        t += f.delay_ms.max(1) as i32;
        ctx.progress(0.3 + 0.7 * (i + 1) as f32 / frames.len() as f32);
    }
    fs::write(output, &*encoder.finalize(t).map_err(webp_err)?)?;
    Ok(())
}

/// `name_0000.png`… in one zip.
pub fn write_zip(frames: &[Timed], stem: &str, output: &Path, ctx: &JobContext) -> MoryResult<()> {
    let zip_err = |e: zip::result::ZipError| MoryError::Other(format!("zip: {e}"));
    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(output)?));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (i, f) in frames.iter().enumerate() {
        ctx.check()?;
        zip.start_file(format!("{stem}_{i:04}.png"), options).map_err(zip_err)?;
        let mut png = Vec::new();
        f.image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(imageio::img_err)?;
        zip.write_all(&png)?;
        ctx.progress(0.3 + 0.7 * (i + 1) as f32 / frames.len() as f32);
    }
    zip.finish().map_err(zip_err)?.flush()?;
    Ok(())
}

/// Files as they are, by name, into one zip (pages rendered by MuPDF).
pub fn zip_files(files: &[PathBuf], output: &Path, ctx: &JobContext) -> MoryResult<()> {
    let zip_err = |e: zip::result::ZipError| MoryError::Other(format!("zip: {e}"));
    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(output)?));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for f in files {
        ctx.check()?;
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("page");
        zip.start_file(name, options).map_err(zip_err)?;
        zip.write_all(&fs::read(f)?)?;
    }
    zip.finish().map_err(zip_err)?.flush()?;
    Ok(())
}

/// PNGs of `frames` in `dir` and an FFmpeg concat list with their
/// durations; the frames share one canvas and even sides for video.
pub fn write_concat(frames: &[Timed], dir: &Path, ctx: &JobContext) -> MoryResult<PathBuf> {
    fs::create_dir_all(dir)?;
    let (w, h) = canvas(frames);
    let (w, h) = (w + w % 2, h + h % 2);
    let mut list = String::from("ffconcat version 1.0\n");
    for (i, f) in frames.iter().enumerate() {
        ctx.check()?;
        let name = format!("f{i:05}.png");
        fit(&f.image, w, h).save(dir.join(&name)).map_err(imageio::img_err)?;
        list.push_str(&format!("file '{name}'\nduration {:.3}\n", f64::from(f.delay_ms) / 1000.0));
    }
    // The last frame again: concat ignores the last duration otherwise.
    if let Some(i) = frames.len().checked_sub(1) {
        list.push_str(&format!("file 'f{i:05}.png'\n"));
    }
    let path = dir.join("frames.txt");
    fs::write(&path, list)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(n: u32) -> Vec<Timed> {
        (0..n)
            .map(|i| Timed {
                image: RgbaImage::from_pixel(6, 4, image::Rgba([(i * 40 % 256) as u8, 0, 0, 255])),
                delay_ms: 100,
            })
            .collect()
    }

    #[test]
    fn gif_and_webp_round_trip_with_timing() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = JobContext::detached();
        let gif = dir.path().join("a.gif");
        write_gif(&frames(4), &gif, true, &ctx).unwrap();
        let p = ConvertParams::default();
        let back = load(&gif, &p).unwrap();
        assert_eq!(back.len(), 4);
        assert_eq!(back[1].delay_ms, 100);
        let webp = dir.path().join("a.webp");
        write_webp(&back, &webp, &ConvertParams { webp_lossless: true, ..p.clone() }, &ctx).unwrap();
        assert!(is_animated(&webp));
        let again = load(&webp, &p).unwrap();
        assert_eq!(again.len(), 4);
        // The GIF palette may move a colour by a step or two.
        assert!(again[3].image.get_pixel(1, 1)[0].abs_diff(120) <= 3);
    }

    #[test]
    fn every_nth_and_range_keep_the_length() {
        let dir = tempfile::tempdir().unwrap();
        let gif = dir.path().join("a.gif");
        write_gif(&frames(6), &gif, true, &JobContext::detached()).unwrap();
        let p = ConvertParams { every_nth: 2, ..Default::default() };
        let half = load(&gif, &p).unwrap();
        assert_eq!(half.len(), 3);
        assert!(half.iter().all(|f| f.delay_ms == 200));
        let p = ConvertParams { start_ms: Some(150), end_ms: Some(450), ..Default::default() };
        assert_eq!(load(&gif, &p).unwrap().len(), 3); // frames at 200, 300, 400
    }

    #[test]
    fn zip_frames_in_natural_order_and_concat_list() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = JobContext::detached();
        let zip = dir.path().join("f.zip");
        write_zip(&frames(12), "f", &zip, &ctx).unwrap();
        let p = ConvertParams { frames_fps: 25.0, ..Default::default() };
        let back = load(&zip, &p).unwrap();
        assert_eq!(back.len(), 12);
        assert_eq!(back[10].image.get_pixel(0, 0)[0], 144); // 10 * 40 mod 256
        assert_eq!(back[0].delay_ms, 40);
        let list = fs::read_to_string(write_concat(&back, &dir.path().join("c"), &ctx).unwrap()).unwrap();
        assert!(list.starts_with("ffconcat version 1.0\nfile 'f00000.png'\nduration 0.040\n"));
        assert!(list.ends_with("file 'f00011.png'\n"));
    }
}
