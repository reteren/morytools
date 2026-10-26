//! Crop & Stretch for video (docs/tools/crop-stretch.md, "Scale и Stretch"):
//! `crop` and `scale` filters, re-encoded with the source codec at a high
//! quality (NVENC first, the CPU when it does not open). Audio and, in MKV,
//! subtitles are copied. 4:2:0 video needs even sides, so the result is
//! rounded down to even numbers.

use std::fs;
use std::path::Path;

use mory_core::{media, JobContext, MoryError, MoryResult};

use super::compress::{encode, ffmpeg_run, video_args, VideoCodec, VIDEO_EXTENSIONS};
use super::probe::probe;
use crate::crop_stretch::{
    validate_params, validate_rect, CropRect, CropStretchOutcome, CropStretchParams, OutputSize,
    ResampleFilter,
};

/// Strength 0 of Compress: CRF 18 / CQ 19, visually the same picture.
const QUALITY_STRENGTH: u8 = 0;

/// Rounds a size down to even sides (at least 2 px): yuv420p wants them.
pub fn even(size: OutputSize) -> OutputSize {
    OutputSize { width: (size.width & !1).max(2), height: (size.height & !1).max(2) }
}

fn scale_flags(filter: ResampleFilter) -> &'static str {
    match filter {
        ResampleFilter::Lanczos => "lanczos",
        ResampleFilter::Bicubic => "bicubic",
        ResampleFilter::Bilinear => "bilinear",
        ResampleFilter::Nearest => "neighbor",
    }
}

/// The `-vf` chain and the result size for a source of `width` × `height`
/// (as displayed: FFmpeg rotates the frames before the filters). `None` when
/// the picture stays as it is.
fn filters(p: &CropStretchParams, width: u32, height: u32) -> MoryResult<(Option<String>, OutputSize)> {
    let mut rect = validate_rect(p.crop, width, height)?;
    let size = match p.output {
        Some(size) => even(size),
        None => {
            // No stretch asked: drop the odd column / row instead of resampling.
            let size = even(OutputSize { width: rect.width, height: rect.height });
            if size.width > rect.width || size.height > rect.height {
                return Err(MoryError::CropEmpty);
            }
            rect = CropRect { width: size.width, height: size.height, ..rect };
            size
        }
    };
    let mut chain = Vec::new();
    if rect != (CropRect { x: 0, y: 0, width, height }) {
        chain.push(format!("crop={}:{}:{}:{}", rect.width, rect.height, rect.x, rect.y));
    }
    if size.width != rect.width || size.height != rect.height {
        // setsar=1: a stretch is meant literally, players must not undo it.
        chain.push(format!("scale={}:{}:flags={},setsar=1", size.width, size.height, scale_flags(p.filter)));
    }
    Ok(((!chain.is_empty()).then(|| chain.join(",")), size))
}

/// Crops and/or stretches a video into `output` (same extension).
pub fn run(
    ffmpeg: &Path,
    ffprobe: &Path,
    input: &Path,
    output: &Path,
    p: &CropStretchParams,
    cpu_only: bool,
    ctx: &JobContext,
) -> MoryResult<CropStretchOutcome> {
    ctx.check()?;
    validate_params(p)?;
    let ext = media::extension(input);
    if input == output || media::extension(output) != ext {
        return Err(MoryError::InvalidParams(
            "output must be a different path with the same extension".into(),
        ));
    }
    if !VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(MoryError::Unsupported(ext));
    }
    if p.start_ms.is_some() || p.end_ms.is_some() || p.speed != 1.0 {
        return Err(MoryError::InvalidParams("video trim and speed are not available yet".into()));
    }
    let info = probe(ffprobe, input, ctx)?;
    let v = info.video.as_ref().ok_or_else(|| MoryError::Unsupported(format!("{ext} without video")))?;
    let codec = VideoCodec::pick(&v.codec, &ext)
        .ok_or_else(|| MoryError::Unsupported(format!("{} video", v.codec)))?;
    let (chain, size) = filters(p, v.width, v.height)?;
    ctx.progress(0.02);

    let attempt = |gpu: bool| {
        let mut args = video_args(&info, codec, gpu, QUALITY_STRENGTH, None, &ext);
        if let Some(chain) = &chain {
            args.extend(["-vf".into(), chain.clone()]);
        }
        args.extend(["-c:a".into(), "copy".into()]);
        ffmpeg_run(ffmpeg, input, output, &args, &info, ctx)
    };
    if let Err(e) = encode(codec, cpu_only, ctx, attempt) {
        let _ = fs::remove_file(output);
        return Err(e);
    }
    ctx.progress(1.0);
    Ok(CropStretchOutcome { width: size.width, height: size.height, bytes: fs::metadata(output)?.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(crop: Option<CropRect>, output: Option<OutputSize>) -> CropStretchParams {
        CropStretchParams {
            crop,
            output,
            filter: ResampleFilter::Lanczos,
            start_ms: None,
            end_ms: None,
            speed: 1.0,
        }
    }

    #[test]
    fn sides_round_down_to_even() {
        assert_eq!(even(OutputSize { width: 641, height: 1 }), OutputSize { width: 640, height: 2 });
    }

    #[test]
    fn untouched_video_has_no_filters() {
        let (chain, size) = filters(&params(None, None), 1920, 1080).unwrap();
        assert_eq!(chain, None);
        assert_eq!(size, OutputSize { width: 1920, height: 1080 });
    }

    #[test]
    fn odd_crop_loses_a_column_instead_of_resampling() {
        let rect = CropRect { x: 10, y: 20, width: 301, height: 201 };
        let (chain, size) = filters(&params(Some(rect), None), 1920, 1080).unwrap();
        assert_eq!(chain.as_deref(), Some("crop=300:200:10:20"));
        assert_eq!(size, OutputSize { width: 300, height: 200 });
    }

    #[test]
    fn stretch_scales_to_an_even_size() {
        let p = CropStretchParams {
            filter: ResampleFilter::Nearest,
            ..params(None, Some(OutputSize { width: 961, height: 1081 }))
        };
        let (chain, size) = filters(&p, 1920, 1080).unwrap();
        assert_eq!(chain.as_deref(), Some("scale=960:1080:flags=neighbor,setsar=1"));
        assert_eq!(size, OutputSize { width: 960, height: 1080 });
    }

    #[test]
    fn crop_outside_the_frame_fails() {
        let rect = CropRect { x: 1900, y: 0, width: 100, height: 100 };
        assert!(matches!(filters(&params(Some(rect), None), 1920, 1080), Err(MoryError::CropOutOfBounds)));
    }
}
