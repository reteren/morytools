//! JPEG: re-encode with mozjpeg (trellis quantisation, optimised Huffman,
//! progressive scans) at a quality a little below the source.

use mory_core::{JobContext, MoryError, MoryResult};
use mozjpeg::{ColorSpace, Compress};
use serde::{Deserialize, Serialize};

use super::{curve, load_source, Encoded};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Subsampling {
    /// Full colour resolution.
    S444,
    S422,
    /// Half colour resolution both ways; the usual choice for photos.
    S420,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JpegOptions {
    /// 1–100.
    pub quality: u8,
    pub subsampling: Subsampling,
    pub progressive: bool,
    /// 0–100; softens blocky noise before encoding.
    pub smoothing: u8,
}

impl JpegOptions {
    pub fn from_strength(s: u8) -> Self {
        Self {
            quality: curve(s, &[(0, 92.0), (40, 78.0), (100, 45.0)]).round() as u8,
            subsampling: if s < 10 { Subsampling::S444 } else { Subsampling::S420 },
            progressive: true,
            smoothing: 0,
        }
    }
}

pub(crate) fn compress(data: &[u8], opts: &JpegOptions, ctx: &JobContext) -> MoryResult<Encoded> {
    let source = load_source(data)?;
    let rgb = source.image.to_rgb8();
    let (width, height) = rgb.dimensions();
    ctx.check()?;
    ctx.progress(0.3);
    let mut comp = Compress::new(ColorSpace::JCS_RGB);
    comp.set_size(width as usize, height as usize);
    comp.set_quality(f32::from(opts.quality.clamp(1, 100)));
    let sampling = match opts.subsampling {
        Subsampling::S444 => ((1, 1), (1, 1)),
        Subsampling::S422 => ((2, 1), (2, 1)),
        Subsampling::S420 => ((2, 2), (2, 2)),
    };
    comp.set_chroma_sampling_pixel_sizes(sampling.0, sampling.1);
    if opts.progressive {
        comp.set_progressive_mode();
    }
    comp.set_optimize_coding(true);
    comp.set_optimize_scans(true);
    comp.set_smoothing_factor(opts.smoothing.min(100));
    let io = |e: std::io::Error| MoryError::Image(format!("JPEG: {e}"));
    let mut started = comp.start_compress(Vec::new()).map_err(io)?;
    if let Some(icc) = &source.icc {
        started.write_icc_profile(icc);
    }
    started.write_scanlines(rgb.as_raw()).map_err(io)?;
    ctx.check()?;
    let bytes = started.finish().map_err(io)?;
    Ok(Encoded { bytes, width, height })
}

#[cfg(test)]
mod tests {
    use super::super::{run, test_images, CompressParams};
    use super::*;
    use image::codecs::jpeg::JpegEncoder;

    #[test]
    fn reencodes_a_high_quality_jpeg_smaller() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.jpg");
        let output = dir.path().join("out.jpg");
        let photo = test_images::photo(160, 120);
        let file = std::fs::File::create(&input).unwrap();
        JpegEncoder::new_with_quality(file, 98).encode_image(&photo).unwrap();
        let out = run(&input, &output, &CompressParams::with_strength(40), &JobContext::detached()).unwrap();
        assert!(out.bytes < out.original_bytes);
        assert_eq!(image::open(&output).unwrap().to_rgb8().dimensions(), (160, 120));
    }

    #[test]
    fn quality_follows_strength() {
        assert_eq!(JpegOptions::from_strength(40).quality, 78);
        assert!(JpegOptions::from_strength(100).quality < JpegOptions::from_strength(0).quality);
    }
}
