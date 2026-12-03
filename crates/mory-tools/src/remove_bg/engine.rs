//! The model side: ONNX Runtime loaded from the `onnxruntime` pack, one cached
//! session, DirectML on Windows with a fall back to the CPU; a Mac runs on the CPU.
//!
//! Nothing is linked at build time (`ort`'s `load-dynamic`): the installer
//! stays small and a machine without the pack never touches the DLL.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use half::f16;
use image::imageops::FilterType;
use image::RgbImage;
use mory_core::{MoryError, MoryResult};
use ort::session::Session;
use ort::value::{Tensor, TensorElementType};
use serde::{Deserialize, Serialize};

/// What a model expects and returns.
#[derive(Debug, Clone, Copy)]
pub struct ModelSpec {
    /// Pack id; the file is `packs\<id>\models\<id>.onnx`.
    pub id: &'static str,
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// The output is a logit (BiRefNet) rather than a probability (IS-Net).
    pub sigmoid: bool,
    /// Stretch the output to 0–1, as rembg does for IS-Net.
    pub min_max: bool,
}

pub(super) const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub(super) const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];

/// BiRefNet, the one model the tool uses (D-030).
pub const MODEL: ModelSpec =
    ModelSpec { id: "birefnet", mean: IMAGENET_MEAN, std: IMAGENET_STD, sigmoid: true, min_max: false };

/// Where inference ran, shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    DirectMl,
    CoreMl,
    Cpu,
}

/// What runs the models on this system's graphics card. CoreML only on
/// request, for measuring: in CI one picture took 9 minutes with it (D-119).
fn gpu() -> Option<Provider> {
    if cfg!(windows) {
        Some(Provider::DirectMl)
    } else if cfg!(target_os = "macos") && std::env::var_os("MORYTOOLS_COREML").is_some() {
        Some(Provider::CoreMl)
    } else {
        None
    }
}

impl Provider {
    pub(super) fn is_gpu(self) -> bool {
        self != Provider::Cpu
    }
}

/// Side of the square the model runs at when its input is dynamic.
const DEFAULT_SIDE: u32 = 1024;

struct Loaded {
    model: PathBuf,
    session: Session,
    /// The graphics card was asked for, even if the CPU had to do.
    prefer_gpu: bool,
    provider: Provider,
    side: (u32, u32),
    input_f16: bool,
}

static RUNTIME: OnceLock<Result<(), String>> = OnceLock::new();
static SESSION: Mutex<Option<Loaded>> = Mutex::new(None);

pub(super) fn ort_err(e: impl std::fmt::Display) -> MoryError {
    MoryError::Other(format!("onnxruntime: {e}"))
}

/// Loads ONNX Runtime once per process.
///
/// DirectML.dll is loaded first by full path: Windows resolves a DLL's
/// imports from the exe's folder and System32, not from the DLL's own folder,
/// and System32 carries an older DirectML that ONNX Runtime refuses.
pub(super) fn init_runtime(dll: &Path) -> MoryResult<()> {
    RUNTIME
        .get_or_init(|| {
            #[cfg(windows)]
            {
                let dir = dll.parent().unwrap_or(Path::new("."));
                let directml = dir.join("DirectML.dll");
                if directml.is_file() {
                    // SAFETY: a Microsoft DLL from the verified pack; its init only sets up DirectX.
                    match unsafe { libloading::Library::new(&directml) } {
                        // Kept loaded for the life of the process, like onnxruntime itself.
                        Ok(lib) => std::mem::forget(lib),
                        Err(e) => tracing::warn!("DirectML.dll not loaded: {e}"),
                    }
                }
            }
            ort::init_from(dll).map_err(|e| e.to_string())?.with_name("morytools").commit();
            Ok(())
        })
        .clone()
        .map_err(ort_err)
}

pub(super) fn build(model: &Path, provider: Provider) -> ort::Result<Session> {
    if provider.is_gpu() && Some(provider) != gpu() {
        return Err(ort::Error::new(format!("{provider:?} is not available on this system")));
    }

    let mut builder = Session::builder()?;
    #[cfg(windows)]
    if provider == Provider::DirectMl {
        // DirectML wants a fixed memory plan and one stream of execution.
        builder = builder
            .with_memory_pattern(false)?
            .with_parallel_execution(false)?
            .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])?;
    }
    #[cfg(target_os = "macos")]
    if provider == Provider::CoreMl {
        use ort::ep::coreml::{ComputeUnits, ModelFormat};
        // MLProgram: the older format has no half precision and fewer operators.
        builder = builder.with_execution_providers([ort::ep::CoreML::default()
            .with_model_format(ModelFormat::MLProgram)
            .with_compute_units(ComputeUnits::CPUAndGPU)
            .build()
            .error_on_failure()])?;
    }
    builder.commit_from_file(model)
}

/// The graphics card when wanted and possible, the CPU otherwise.
pub(super) fn build_best(model: &Path, prefer_gpu: bool) -> MoryResult<(Session, Provider)> {
    if let Some(gpu) = gpu().filter(|_| prefer_gpu) {
        match build(model, gpu) {
            Ok(session) => return Ok((session, gpu)),
            Err(e) => tracing::warn!("{gpu:?} unavailable, using the CPU: {e}"),
        }
    }
    Ok((build(model, Provider::Cpu).map_err(ort_err)?, Provider::Cpu))
}

fn load(dll: &Path, model: &Path, prefer_gpu: bool) -> MoryResult<Loaded> {
    init_runtime(dll)?;
    let started = Instant::now();
    let (session, provider) = build_best(model, prefer_gpu)?;
    let input = session.inputs().first().ok_or_else(|| ort_err("the model has no input"))?;
    let shape = input.dtype().tensor_shape().map(|s| s.to_vec()).unwrap_or_default();
    let dim = |i: usize| shape.get(i).copied().filter(|d| *d > 0).map_or(DEFAULT_SIDE, |d| d as u32);
    let input_f16 = input.dtype().tensor_type() == Some(TensorElementType::Float16);
    tracing::info!(
        "loaded {} on {provider:?} in {:?} (input {shape:?}, f16 {input_f16})",
        model.display(),
        started.elapsed()
    );
    Ok(Loaded {
        model: model.to_path_buf(),
        prefer_gpu,
        session,
        provider,
        side: (dim(3), dim(2)),
        input_f16,
    })
}

/// The model's raw mask for `rgb`, at the model's own resolution (0–1).
pub struct ModelMask {
    pub width: u32,
    pub height: u32,
    pub values: Vec<f32>,
    pub provider: Provider,
}

/// Runs `spec` on `rgb`. The session stays loaded for the next call.
pub fn infer(
    dll: &Path,
    model: &Path,
    spec: &ModelSpec,
    rgb: &RgbImage,
    prefer_gpu: bool,
) -> MoryResult<ModelMask> {
    let prefer_gpu = gpu().is_some() && prefer_gpu;
    let mut guard = SESSION.lock().unwrap_or_else(|p| p.into_inner());
    let reload = guard.as_ref().is_none_or(|l| l.model != model || prefer_gpu != l.prefer_gpu);
    if reload {
        // Free the old session first: two BiRefNets do not fit every GPU.
        *guard = None;
        *guard = Some(load(dll, model, prefer_gpu)?);
    }
    let loaded = guard.as_mut().expect("just loaded");
    match run(loaded, spec, rgb) {
        Ok(mask) => Ok(mask),
        Err(e) if loaded.provider.is_gpu() => {
            // A driver can accept the session and still fail at run time.
            tracing::warn!("{:?} run failed, retrying on the CPU: {e}", loaded.provider);
            *guard = None;
            let loaded = guard.insert(Loaded { prefer_gpu, ..load(dll, model, false)? });
            run(loaded, spec, rgb)
        }
        Err(e) => Err(e),
    }
}

fn run(loaded: &mut Loaded, spec: &ModelSpec, rgb: &RgbImage) -> MoryResult<ModelMask> {
    let (w, h) = loaded.side;
    let small = image::imageops::resize(rgb, w, h, FilterType::Triangle);
    let plane = (w * h) as usize;
    let mut input = vec![0f32; 3 * plane];
    for (i, px) in small.pixels().enumerate() {
        for c in 0..3 {
            input[c * plane + i] = (px[c] as f32 / 255.0 - spec.mean[c]) / spec.std[c];
        }
    }
    let shape = [1usize, 3, h as usize, w as usize];
    let input_name = loaded.session.inputs()[0].name().to_string();
    let started = Instant::now();
    let outputs = if loaded.input_f16 {
        let data: Vec<f16> = input.iter().map(|v| f16::from_f32(*v)).collect();
        let tensor = Tensor::from_array((shape, data)).map_err(ort_err)?;
        loaded.session.run(ort::inputs![input_name => tensor]).map_err(ort_err)?
    } else {
        let tensor = Tensor::from_array((shape, input)).map_err(ort_err)?;
        loaded.session.run(ort::inputs![input_name => tensor]).map_err(ort_err)?
    };
    let output = &outputs[0];
    let (out_shape, mut values): (Vec<i64>, Vec<f32>) = match output.try_extract_tensor::<f32>() {
        Ok((s, v)) => (s.to_vec(), v.to_vec()),
        Err(_) => {
            let (s, v) = output.try_extract_tensor::<f16>().map_err(ort_err)?;
            (s.to_vec(), v.iter().map(|x| x.to_f32()).collect())
        }
    };
    tracing::debug!("inference {:?}, output {out_shape:?}", started.elapsed());
    let ow = *out_shape.last().unwrap_or(&0) as u32;
    let oh = out_shape.get(out_shape.len().wrapping_sub(2)).copied().unwrap_or(0) as u32;
    let plane = (ow * oh) as usize;
    if plane == 0 || values.len() < plane {
        return Err(ort_err(format!("unexpected output shape {out_shape:?}")));
    }
    values.truncate(plane);
    if spec.sigmoid {
        values.iter_mut().for_each(|v| *v = 1.0 / (1.0 + (-*v).exp()));
    }
    if spec.min_max {
        let (lo, hi) = values.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let range = (hi - lo).max(1e-6);
        values.iter_mut().for_each(|v| *v = (*v - lo) / range);
    }
    values.iter_mut().for_each(|v| *v = v.clamp(0.0, 1.0));
    Ok(ModelMask { width: ow, height: oh, values, provider: loaded.provider })
}
