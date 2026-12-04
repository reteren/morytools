//! Editor IPC. Raw PNG upload is the explicit exception for the webview-owned canvas.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use mory_core::MoryError;
use mory_tools::editor::{
    self,
    filters::Filter,
    project::{self, ProjectManifest},
};
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::{
    commands::{run_job, StagedResult},
    staging::Staging,
    AppState,
};

#[tauri::command]
pub async fn editor_fonts() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(editor::fonts::installed_families).await.unwrap_or_default()
}

/// The file of an installed font family, or None; the Editor loads it as a
/// FontFace when the WebView does not know the family (installed after start).
#[tauri::command]
pub async fn editor_font_file(family: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || editor::fonts::font_file(&family))
        .await
        .ok()
        .flatten()
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn editor_put_png(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<String, MoryError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(MoryError::InvalidParams("expected raw PNG bytes".into()));
    };
    let stem = request.headers().get("x-name").and_then(|v| v.to_str().ok()).map(percent_decode);
    let output = state.staging.new_file(stem.as_deref().filter(|s| !s.is_empty()).unwrap_or("layer"), "png");
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || {
        editor::put_png(&bytes, &output)?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

/// `encodeURIComponent` undone: a header carries only Latin-1, so names come
/// percent-encoded ("Фон.png" in a Russian Editor). Bad escapes stay as they are.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tauri::command]
pub async fn editor_filter(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    input: String,
    selection: Option<String>,
    filter: Filter,
) -> Result<String, MoryError> {
    let output = state.staging.new_file(&Staging::original_stem(Path::new(&input)), "png");
    run_job(&app, &state, &job_id, move |ctx| {
        editor::filters::apply(
            Path::new(&input),
            selection.as_deref().map(Path::new),
            &output,
            &filter,
            ctx,
        )?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
}

/// Live effect layers: raw RGBA in (headers carry the size, the filter and a
/// job id the webview can cancel), raw RGBA out. No PNG, no staging file (D-062).
#[tauri::command]
pub async fn editor_filter_raw(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, MoryError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(MoryError::InvalidParams("expected raw RGBA bytes".into()));
    };
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let width: u32 = header("x-width").parse().map_err(|_| MoryError::InvalidParams("x-width".into()))?;
    let height: u32 = header("x-height").parse().map_err(|_| MoryError::InvalidParams("x-height".into()))?;
    let filter: Filter =
        serde_json::from_str(header("x-filter")).map_err(|e| MoryError::InvalidParams(e.to_string()))?;
    let job_id = header("x-job").to_string();
    let pixels = bytes.clone();
    let token = state.start_job(&job_id);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let ctx = mory_core::JobContext::new(token, |_| {});
        editor::filters::apply_rgba(width, height, pixels, &filter, &ctx)
    })
    .await;
    state.finish_job(&job_id);
    Ok(tauri::ipc::Response::new(result.map_err(|e| MoryError::Other(e.to_string()))??))
}

/// A rect of document pixels: x, y, width, height.
type PixelRect = (i32, i32, u32, u32);

/// Pixels the editor sent for a style render (backdrop, then layer, RGBA), over `rect`, under
/// the key the editor gave them.
struct KeptPixels {
    key: String,
    rect: PixelRect,
    pixels: Arc<Vec<u8>>,
}

/// The pixels of the last few style renders: while the Layer Style dialog moves a slider only
/// the style changes, so the editor sends the style alone and Rust reuses these, cut to the
/// region the style reaches now (3.3.0). Bounded in count and bytes.
static STYLE_PIXELS: LazyLock<Mutex<VecDeque<KeptPixels>>> = LazyLock::new(Default::default);
const STYLE_PIXELS_MAX: usize = 4;
const STYLE_PIXELS_BYTES: usize = 256 << 20;

fn keep_style_pixels(kept: KeptPixels) {
    let mut all = STYLE_PIXELS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|k| k.key != kept.key);
    all.push_back(kept);
    while all.len() > STYLE_PIXELS_MAX
        || (all.len() > 1 && all.iter().map(|k| k.pixels.len()).sum::<usize>() > STYLE_PIXELS_BYTES)
    {
        all.pop_front();
    }
}

fn kept_style_pixels(key: &str) -> Option<(PixelRect, Arc<Vec<u8>>)> {
    let all = STYLE_PIXELS.lock().unwrap_or_else(|e| e.into_inner());
    all.iter().find(|k| k.key == key).map(|k| (k.rect, Arc::clone(&k.pixels)))
}

/// The Layer Style dialog closed: the kept pixels go.
#[tauri::command]
pub fn editor_style_forget() {
    STYLE_PIXELS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// `pixels` (backdrop then layer, both over `from`) cut to `to`, which lies inside `from`;
/// None when it does not.
fn cut_style_pixels(pixels: &[u8], from: PixelRect, to: PixelRect) -> Option<Vec<u8>> {
    let (fx, fy, fw, fh) = (i64::from(from.0), i64::from(from.1), i64::from(from.2), i64::from(from.3));
    let (tx, ty, tw, th) = (i64::from(to.0), i64::from(to.1), i64::from(to.2), i64::from(to.3));
    if tx < fx || ty < fy || tx + tw > fx + fw || ty + th > fy + fh || pixels.len() as i64 != fw * fh * 8 {
        return None;
    }
    let half = (fw * fh * 4) as usize;
    let row = (tw * 4) as usize;
    let mut out = Vec::with_capacity(row * th as usize * 2);
    for plane in [&pixels[..half], &pixels[half..]] {
        for y in 0..th {
            let at = (((ty - fy + y) * fw + (tx - fx)) * 4) as usize;
            out.extend_from_slice(&plane[at..at + row]);
        }
    }
    Some(out)
}

/// A layer style (D-093): the body is the style's JSON (after its length, u32 LE), then raw
/// RGBA of the backdrop and of the layer's pixels (headers carry the region to render, its
/// origin, the layer's frame and a job id); raw RGBA of the region with the styled layer
/// composited out. `x-scale` below 1 marks a preview drawn that much smaller than the document,
/// the style scaled to it. With `x-pixels-key` the pixels are kept under that key: they may then cover
/// a larger rect (`x-pixels-rect`, x,y,w,h) that holds the region, and a later body of the style
/// alone reuses them; an empty answer then means they are gone (send them again).
#[tauri::command]
pub async fn editor_style_raw(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, MoryError> {
    use mory_tools::editor::style;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(MoryError::InvalidParams("expected raw RGBA bytes".into()));
    };
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let number = |name: &str| header(name).parse::<i64>().map_err(|_| MoryError::InvalidParams(name.into()));
    let width = u32::try_from(number("x-width")?).map_err(|_| MoryError::InvalidParams("x-width".into()))?;
    let height =
        u32::try_from(number("x-height")?).map_err(|_| MoryError::InvalidParams("x-height".into()))?;
    let origin = (number("x-x")? as i32, number("x-y")? as i32);
    let bounds: Vec<i32> = header("x-bounds").split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let [bx0, by0, bx1, by1] = bounds[..] else {
        return Err(MoryError::InvalidParams("x-bounds".into()));
    };
    let bad = || MoryError::InvalidParams("style region does not match its pixels".into());
    let len =
        bytes.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(bad)?;
    let json = bytes.get(4..4 + len).ok_or_else(bad)?;
    let spec: style::StyleSpec =
        serde_json::from_slice(json).map_err(|e| MoryError::InvalidParams(e.to_string()))?;
    // A preview at the screen's resolution (`x-scale` < 1): the pixels come shrunk, the style
    // is shrunk with them.
    let spec = match header("x-scale").parse::<f32>() {
        Ok(scale) if scale > 0.0 && scale < 1.0 => spec.scaled(scale),
        _ => spec,
    };
    let n = width as usize * height as usize * 4;
    if n == 0 || u64::from(width) * u64::from(height) > 100_000_000 {
        return Err(bad());
    }
    let region = (origin.0, origin.1, width, height);
    let key = header("x-pixels-key").to_string();
    let sent: Vec<i64> = header("x-pixels-rect").split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let sent = match sent[..] {
        [x, y, w, h] if w > 0 && h > 0 && w * h <= 100_000_000 => (x as i32, y as i32, w as u32, h as u32),
        _ => region,
    };
    let body = &bytes[4 + len..];
    let (from, kept) = if !body.is_empty() {
        if body.len() as u64 != u64::from(sent.2) * u64::from(sent.3) * 8 {
            return Err(bad());
        }
        let pixels = Arc::new(body.to_vec());
        if !key.is_empty() {
            keep_style_pixels(KeptPixels { key, rect: sent, pixels: Arc::clone(&pixels) });
        }
        (sent, pixels)
    } else if !key.is_empty() {
        match kept_style_pixels(&key) {
            Some(found) => found,
            None => return Ok(tauri::ipc::Response::new(Vec::<u8>::new())),
        }
    } else {
        return Err(bad());
    };
    let pixels = if from == region {
        kept
    } else {
        match cut_style_pixels(&kept, from, region) {
            Some(cut) => Arc::new(cut),
            // Kept for a smaller region than the one wanted now: send them again.
            None => return Ok(tauri::ipc::Response::new(Vec::<u8>::new())),
        }
    };
    let job_id = header("x-job").to_string();
    let _token = state.start_job(&job_id);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let patterns = style::presets::for_style(&spec.pattern_ids());
        style::render(&style::RenderInput {
            origin,
            width,
            height,
            backdrop: &pixels[..n],
            layer: &pixels[n..],
            bounds: (bx0, by0, bx1, by1),
            style: &spec,
            patterns: &patterns,
        })
    })
    .await;
    state.finish_job(&job_id);
    Ok(tauri::ipc::Response::new(result.map_err(|e| MoryError::Other(e.to_string()))?))
}

#[derive(Serialize)]
pub struct PatternEntry {
    id: &'static str,
    name: &'static str,
}

/// The built-in patterns of the Layer Style dialog.
#[tauri::command]
pub fn editor_patterns() -> Vec<PatternEntry> {
    mory_tools::editor::style::presets::BUILTIN.iter().map(|(id, name)| PatternEntry { id, name }).collect()
}

/// A pattern's pixels for its swatch: width, height (u32 LE) and RGBA bytes.
#[tauri::command]
pub async fn editor_pattern_raw(id: String) -> Result<tauri::ipc::Response, MoryError> {
    let bytes = tauri::async_runtime::spawn_blocking(move || mory_tools::editor::style::presets::raw(&id))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
        .ok_or_else(|| MoryError::InvalidParams("unknown pattern".into()))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The `.grd` preset folder: the one in settings, else Documents\morytools\Gradients.
fn gradient_folder(app: &AppHandle, state: &AppState, folder: Option<String>) -> Result<PathBuf, MoryError> {
    use tauri::Manager;
    if let Some(f) = folder.filter(|f| !f.trim().is_empty()) {
        return Ok(PathBuf::from(f));
    }
    if let Some(f) = state.settings().editor.gradient_folder {
        return Ok(f);
    }
    let docs = app.path().document_dir().map_err(|e| MoryError::Other(e.to_string()))?;
    Ok(docs.join("morytools").join("Gradients"))
}

/// Every gradient of every `.grd` in the preset folder (created if missing).
#[tauri::command]
pub async fn editor_gradient_presets(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
) -> Result<editor::grd::PresetFolder, MoryError> {
    let dir = gradient_folder(&app, &state, folder)?;
    tauri::async_runtime::spawn_blocking(move || editor::grd::list_folder(&dir))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_save_gradient(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
    name: String,
    gradient: editor::grd::Gradient,
) -> Result<String, MoryError> {
    let dir = gradient_folder(&app, &state, folder)?;
    tauri::async_runtime::spawn_blocking(move || {
        editor::grd::save_preset(&dir, &name, &gradient).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_import_gradients(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
    files: Vec<String>,
) -> Result<usize, MoryError> {
    let dir = gradient_folder(&app, &state, folder)?;
    tauri::async_runtime::spawn_blocking(move || {
        editor::grd::import(&dir, &files.into_iter().map(PathBuf::from).collect::<Vec<_>>())
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_delete_gradient(file: String, index: usize) -> Result<(), MoryError> {
    tauri::async_runtime::spawn_blocking(move || editor::grd::delete_preset(Path::new(&file), index))
        .await
        .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_save_project(
    path: String,
    manifest: ProjectManifest,
    layers: Vec<String>,
    masks: Option<Vec<Option<String>>>,
) -> Result<(), MoryError> {
    tauri::async_runtime::spawn_blocking(move || {
        let layer_paths = layers.into_iter().map(PathBuf::from).collect::<Vec<_>>();
        let mask_paths =
            masks.unwrap_or_default().into_iter().map(|p| p.map(PathBuf::from)).collect::<Vec<_>>();
        project::save_with_masks(Path::new(&path), &manifest, &layer_paths, &mask_paths)
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedProject {
    manifest: ProjectManifest,
    layers: Vec<String>,
}

#[tauri::command]
pub async fn editor_open_project(
    state: State<'_, AppState>,
    path: String,
) -> Result<OpenedProject, MoryError> {
    let output = state.staging.new_file("editor-project", "");
    tauri::async_runtime::spawn_blocking(move || {
        let (manifest, layers) = project::open(Path::new(&path), &output)?;
        Ok(OpenedProject {
            manifest,
            layers: layers.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_export(
    state: State<'_, AppState>,
    input: String,
    format: String,
    quality: Option<u8>,
    background: Option<String>,
) -> Result<StagedResult, MoryError> {
    if !matches!(format.as_str(), "png" | "jpg" | "webp" | "bmp" | "tiff") {
        return Err(MoryError::Unsupported(format));
    }
    let output = state.staging.new_file(&Staging::original_stem(Path::new(&input)), &format);
    tauri::async_runtime::spawn_blocking(move || {
        let (width, height) =
            editor::export(Path::new(&input), &output, &format, quality, background.as_deref())?;
        Ok(StagedResult {
            bytes: std::fs::metadata(&output)?.len(),
            path: output.to_string_lossy().into_owned(),
            width: Some(width),
            height: Some(height),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn editor_decode(state: State<'_, AppState>, path: String) -> Result<StagedResult, MoryError> {
    let output = state.staging.new_file(&Staging::original_stem(Path::new(&path)), "png");
    tauri::async_runtime::spawn_blocking(move || {
        let (width, height) = editor::decode(Path::new(&path), &output)?;
        Ok(StagedResult {
            bytes: std::fs::metadata(&output)?.len(),
            path: output.to_string_lossy().into_owned(),
            width: Some(width),
            height: Some(height),
        })
    })
    .await
    .map_err(|e| MoryError::Other(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedPsd {
    manifest: ProjectManifest,
    layers: Vec<String>,
    notes: editor::psd::PsdNotes,
}

/// A PSD as editor layers (PNG per layer in a staging folder), bottom first.
#[tauri::command]
pub async fn editor_open_psd(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
) -> Result<OpenedPsd, MoryError> {
    let output = state.staging.new_file("editor-psd", "");
    let untagged = editor::psd_color::Untagged::parse(&state.settings().editor.psd_untagged);
    run_job(&app, &state, &job_id, move |ctx| {
        let (manifest, layers, notes) = editor::psd::open_psd_in(Path::new(&path), &output, untagged, ctx)?;
        Ok(OpenedPsd {
            manifest,
            layers: layers.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            notes,
        })
    })
    .await
}

/// Writes the document as a layered PSD, or PSB by the file's extension (plus
/// the merged image Photoshop shows in previews). `masks` follow the layers
/// (the same tree order), None for a layer without one.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn editor_save_psd(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    path: String,
    manifest: ProjectManifest,
    layers: Vec<String>,
    masks: Vec<Option<String>>,
    merged: Option<String>,
) -> Result<editor::psd::PsdSaved, MoryError> {
    let layers: Vec<PathBuf> = layers.into_iter().map(PathBuf::from).collect();
    let masks: Vec<Option<PathBuf>> = masks.into_iter().map(|m| m.map(PathBuf::from)).collect();
    let merged = merged.map(PathBuf::from);
    run_job(&app, &state, &job_id, move |ctx| {
        editor::psd::save_psd_with_merged(
            Path::new(&path),
            &manifest,
            &layers,
            &masks,
            merged.as_deref(),
            ctx,
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{cut_style_pixels, percent_decode};

    #[test]
    fn layer_names_come_percent_encoded() {
        assert_eq!(percent_decode("%D0%A4%D0%BE%D0%BD.png"), "Фон.png");
        assert_eq!(percent_decode("Layer%201"), "Layer 1");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zzb%4"), "a%zzb%4");
    }

    /// Backdrop and layer planes over a 4 × 3 rect at (10, 20): each pixel's red is its index,
    /// the layer plane's green marks it as the layer.
    fn planes() -> Vec<u8> {
        let mut out = Vec::new();
        for plane in 0..2u8 {
            for i in 0..12u8 {
                out.extend_from_slice(&[i, plane, 0, 255]);
            }
        }
        out
    }

    #[test]
    fn cuts_the_region_out_of_both_planes() {
        let cut = cut_style_pixels(&planes(), (10, 20, 4, 3), (11, 21, 2, 2)).expect("inside");
        let reds: Vec<u8> = cut.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        let planes: Vec<u8> = cut.as_chunks::<4>().0.iter().map(|p| p[1]).collect();
        // Row 1, columns 1..3 and row 2, columns 1..3: pixels 5, 6, 9, 10 of each plane.
        assert_eq!(reds, [5, 6, 9, 10, 5, 6, 9, 10]);
        assert_eq!(planes, [0, 0, 0, 0, 1, 1, 1, 1]);
    }

    #[test]
    fn refuses_a_region_reaching_outside() {
        assert!(cut_style_pixels(&planes(), (10, 20, 4, 3), (9, 20, 2, 2)).is_none());
        assert!(cut_style_pixels(&planes(), (10, 20, 4, 3), (12, 21, 3, 1)).is_none());
        assert!(cut_style_pixels(&planes()[..40], (10, 20, 4, 3), (10, 20, 1, 1)).is_none());
    }
}
