//! SAM 2 (Segment Anything 2, Hiera-small), what the brush asks "which thing
//! is this?" (D-106).
//!
//! BiRefNet only answers "what is the subject of this picture" and cannot be
//! told where to look. SAM takes points: the encoder looks at a picture once
//! (the slow part, on the graphics card), then the decoder answers any number
//! of strokes on it in about 20 ms on the CPU.

use std::path::PathBuf;
use std::sync::Mutex;

use image::imageops::FilterType;
use image::RgbImage;
use mory_core::{MoryError, MoryResult};
use ort::session::Session;
use ort::value::{Tensor, TensorRef};

use super::engine::{self, Provider};
use super::refine::Plane;
use super::Model;

/// Pack id; its folder holds `models\encoder.onnx` and `models\decoder.onnx`.
pub const PACK: &str = "sam2";
/// Side of the square the encoder sees.
const SIDE: u32 = 1024;
/// Side of the decoder's masks.
pub const CELLS: usize = 256;
/// The most points of one prompt. Never padded to it: the decoder adds the one
/// padding point it was trained with itself, and more of them blind it.
pub const POINTS: usize = 8;

struct Loaded {
    dir: PathBuf,
    gpu: bool,
    encoder: Session,
    provider: Provider,
    decoder: Session,
}

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);

fn load(model: &Model, gpu: bool) -> MoryResult<Loaded> {
    let (encoder, decoder) = (model.brush.join("encoder.onnx"), model.brush.join("decoder.onnx"));
    if !encoder.is_file() || !decoder.is_file() {
        return Err(MoryError::PackMissing(PACK.into()));
    }
    engine::init_runtime(&model.runtime)?;
    let (encoder, provider) = engine::build_best(&encoder, gpu)?;
    // The decoder is small: the CPU answers as fast, without a warm-up.
    let decoder = engine::build(&decoder, Provider::Cpu).map_err(engine::ort_err)?;
    Ok(Loaded { dir: model.brush.clone(), gpu: model.gpu, encoder, provider, decoder })
}

fn with<T>(model: &Model, f: impl Fn(&mut Loaded) -> MoryResult<T>) -> MoryResult<T> {
    let mut guard = LOADED.lock().unwrap_or_else(|p| p.into_inner());
    if guard.as_ref().is_none_or(|l| l.dir != model.brush || l.gpu != model.gpu) {
        *guard = None;
        *guard = Some(load(model, model.gpu)?);
    }
    let loaded = guard.as_mut().expect("just loaded");
    match f(loaded) {
        Err(e) if loaded.provider == Provider::DirectMl => {
            // A driver can accept the session and still fail at run time.
            tracing::warn!("SAM on DirectML failed, retrying on the CPU: {e}");
            *guard = None;
            f(guard.insert(load(model, false)?))
        }
        other => other,
    }
}

/// What the encoder saw in one picture.
pub struct Embedding {
    high0: Vec<f32>,
    high1: Vec<f32>,
    embed: Vec<f32>,
    pub provider: Provider,
}

fn floats(outputs: &ort::session::SessionOutputs, name: &str) -> MoryResult<Vec<f32>> {
    let value = outputs.get(name).ok_or_else(|| engine::ort_err(format!("no output {name}")))?;
    Ok(value.try_extract_tensor::<f32>().map_err(engine::ort_err)?.1.to_vec())
}

pub fn encode(model: &Model, rgb: &RgbImage) -> MoryResult<Embedding> {
    let small = image::imageops::resize(rgb, SIDE, SIDE, FilterType::Triangle);
    let plane = (SIDE * SIDE) as usize;
    let mut input = vec![0f32; 3 * plane];
    for (i, px) in small.pixels().enumerate() {
        for c in 0..3 {
            input[c * plane + i] =
                (px[c] as f32 / 255.0 - engine::IMAGENET_MEAN[c]) / engine::IMAGENET_STD[c];
        }
    }
    with(model, |l| {
        let shape = [1usize, 3, SIDE as usize, SIDE as usize];
        let tensor = TensorRef::from_array_view((shape, input.as_slice())).map_err(engine::ort_err)?;
        let out = l.encoder.run(ort::inputs!["image" => tensor]).map_err(engine::ort_err)?;
        Ok(Embedding {
            high0: floats(&out, "high_res_feats_0")?,
            high1: floats(&out, "high_res_feats_1")?,
            embed: floats(&out, "image_embed")?,
            provider: l.provider,
        })
    })
}

/// One of the decoder's three answers: logits, `> 0` is inside.
pub struct Candidate {
    pub logits: Plane,
    /// How good the model thinks the mask is, 0–1.
    pub quality: f32,
}

fn tensor<const N: usize>(shape: [usize; N], data: &[f32]) -> MoryResult<Tensor<f32>> {
    Tensor::from_array((shape, data.to_vec())).map_err(engine::ort_err)
}

/// The things at `points` (0–1 of the picture, at most [`POINTS`]); `prior`
/// is a mask (logits) to start from.
pub fn decode(
    model: &Model,
    seen: &Embedding,
    points: &[[f32; 2]],
    prior: Option<&Plane>,
) -> MoryResult<Vec<Candidate>> {
    let points = &points[..points.len().min(POINTS)];
    let count = points.len();
    let coords: Vec<f32> = points.iter().flatten().map(|c| c * SIDE as f32).collect();
    let labels = vec![1f32; count];
    let mask: Vec<f32> = match prior {
        Some(p) => p.data.iter().map(|v| v.clamp(-20.0, 20.0)).collect(),
        None => vec![0.0; CELLS * CELLS],
    };
    let has_mask = if prior.is_some() { 1.0 } else { 0.0 };
    with(model, |l| {
        let out = l
            .decoder
            .run(ort::inputs![
                "image_embed" => tensor([1, 256, 64, 64], &seen.embed)?,
                "high_res_feats_0" => tensor([1, 32, 256, 256], &seen.high0)?,
                "high_res_feats_1" => tensor([1, 64, 128, 128], &seen.high1)?,
                "point_coords" => tensor([1, count, 2], &coords)?,
                "point_labels" => tensor([1, count], &labels)?,
                "mask_input" => tensor([1, 1, CELLS, CELLS], &mask)?,
                "has_mask_input" => tensor([1], &[has_mask])?,
            ])
            .map_err(engine::ort_err)?;
        let masks = floats(&out, "masks")?;
        let quality = floats(&out, "iou_predictions")?;
        let plane = CELLS * CELLS;
        if masks.len() < plane * quality.len() {
            return Err(engine::ort_err(format!("unexpected mask size {}", masks.len())));
        }
        Ok(quality
            .iter()
            .enumerate()
            .map(|(i, q)| Candidate {
                logits: Plane::new(CELLS as u32, CELLS as u32, masks[i * plane..(i + 1) * plane].to_vec()),
                quality: *q,
            })
            .collect())
    })
}
