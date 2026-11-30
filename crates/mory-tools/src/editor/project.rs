//! Versioned .mtproj archives: bounded JSON plus PNG layers, bottom layer first.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mory_core::MoryResult;
use serde::{Deserialize, Serialize};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

use super::{invalid, MAX_PIXELS, MAX_PNG_BYTES};

const MAX_LAYERS: usize = 256;
const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_TOTAL_PIXELS: u64 = 512_000_000;
static SAVE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectManifest {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub layers: Vec<ProjectLayer>,
    /// The document's colour space when it is not sRGB (a PSD with a
    /// profile, or untagged in Adobe RGB): the view shows it through this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<super::psd_color::ColorSpace>,
    /// Layer styles' global light, `{angle, altitude}` (D-093).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLayer {
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub blend: String,
    pub x: i32,
    pub y: i32,
    pub locked: bool,
    pub file: String,
    /// Layer tree metadata introduced in manifest version 2. Empty for v1 raster layers.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub params: serde_json::Value,
    #[serde(default)]
    pub children: Vec<ProjectLayer>,
    /// Optional document-sized grayscale mask stored as a PNG entry.
    #[serde(default)]
    pub mask: Option<String>,
}

fn validate(manifest: &ProjectManifest) -> MoryResult<()> {
    if !(1..=2).contains(&manifest.version) {
        return Err(invalid("unsupported editor project version"));
    }
    if manifest.width == 0
        || manifest.height == 0
        || u64::from(manifest.width) * u64::from(manifest.height) > MAX_PIXELS
    {
        return Err(invalid("invalid project dimensions (maximum 100 megapixels)"));
    }
    if manifest.layers.len() > MAX_LAYERS {
        return Err(invalid("project exceeds 256 layers"));
    }
    fn validate_layer(layer: &ProjectLayer, depth: usize) -> MoryResult<()> {
        if depth > 64 {
            return Err(invalid("project layer tree is too deep"));
        }
        if !layer.opacity.is_finite() || !(0.0..=1.0).contains(&layer.opacity) || layer.name.len() > 4096 {
            return Err(invalid("invalid layer opacity or name"));
        }
        if !matches!(
            layer.kind.as_str(),
            "" | "raster"
                | "group"
                | "fill"
                | "gradient"
                | "gradientMap"
                | "modifier"
                | "effect"
                | "smart"
                | "text"
        ) {
            return Err(invalid("unknown project layer kind"));
        }
        if !super::psd::BLENDS.iter().any(|(_, name)| *name == layer.blend) {
            return Err(invalid("unknown layer blend mode"));
        }
        for child in &layer.children {
            validate_layer(child, depth + 1)?;
        }
        Ok(())
    }
    for layer in &manifest.layers {
        validate_layer(layer, 0)?;
    }
    Ok(())
}

fn zip_error(e: zip::result::ZipError) -> mory_core::MoryError {
    invalid(format!("invalid editor archive: {e}"))
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\\', ':', '\0'])
        && !name.starts_with('/')
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

fn layer_name(name: &str) -> bool {
    safe_name(name)
        && name
            .strip_prefix("layers/")
            .and_then(|s| s.strip_suffix(".png"))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn mask_name(name: &str) -> bool {
    safe_name(name)
        && name
            .strip_prefix("masks/")
            .and_then(|s| s.strip_suffix(".png"))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn validate_png(bytes: &[u8], pixels: &mut u64) -> MoryResult<()> {
    let image = super::decode_png(std::io::Cursor::new(bytes))?;
    *pixels += u64::from(image.width()) * u64::from(image.height());
    if *pixels > MAX_TOTAL_PIXELS {
        return Err(invalid("project exceeds 512 megapixels across layers"));
    }
    Ok(())
}

/// Write alongside the destination, flush, then atomically replace it. A failed
/// save never truncates the prior project; each concurrent save has its own temp.
pub fn save(path: &Path, manifest: &ProjectManifest, layer_pngs: &[PathBuf]) -> MoryResult<()> {
    save_with_masks(path, manifest, layer_pngs, &[])
}

/// Save a tree and optional grayscale mask PNGs. `mask_pngs` follows the same
/// depth-first layer order as `layer_pngs`; an empty slice preserves the legacy API.
pub fn save_with_masks(
    path: &Path,
    manifest: &ProjectManifest,
    layer_pngs: &[PathBuf],
    mask_pngs: &[Option<PathBuf>],
) -> MoryResult<()> {
    validate(manifest)?;
    let mut manifest = manifest.clone();
    fn assign_files(layers: &mut [ProjectLayer], next: &mut usize) {
        for layer in layers {
            layer.file = format!("layers/{}.png", *next);
            *next += 1;
            assign_files(&mut layer.children, next);
        }
    }
    let mut next_file = 0;
    assign_files(&mut manifest.layers, &mut next_file);
    fn count_nodes(layers: &[ProjectLayer]) -> usize {
        layers.iter().map(|l| 1 + count_nodes(&l.children)).sum()
    }
    if !mask_pngs.is_empty() && mask_pngs.len() != count_nodes(&manifest.layers) {
        return Err(invalid("mask count does not match project layers"));
    }
    fn collect<'a>(layers: &'a [ProjectLayer], out: &mut Vec<&'a ProjectLayer>) {
        for layer in layers {
            out.push(layer);
            collect(&layer.children, out);
        }
    }
    if !mask_pngs.is_empty() {
        fn assign_masks(layers: &mut [ProjectLayer], masks: &[Option<PathBuf>], next: &mut usize) {
            for layer in layers {
                if masks[*next].is_some() {
                    layer.mask = Some(format!("masks/{}.png", *next));
                }
                *next += 1;
                assign_masks(&mut layer.children, masks, next);
            }
        }
        let mut next = 0;
        assign_masks(&mut manifest.layers, mask_pngs, &mut next);
    }
    let mut flat = Vec::new();
    collect(&manifest.layers, &mut flat);
    if flat.len() != layer_pngs.len() {
        return Err(invalid("layer count does not match project"));
    }
    let json = serde_json::to_vec(&manifest).map_err(|e| invalid(e.to_string()))?;
    if json.len() as u64 > MAX_MANIFEST {
        return Err(invalid("project manifest exceeds 1 MiB"));
    }
    let name = path.file_name().ok_or_else(|| invalid("project path needs a file name"))?.to_string_lossy();
    let temporary = path.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        SAVE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    let result = (|| {
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("manifest.json", options).map_err(zip_error)?;
        zip.write_all(&json)?;
        let (mut total, mut pixels) = (0, 0);
        for (index, (layer, source)) in flat.iter().zip(layer_pngs).enumerate() {
            let mut file = File::open(source)?;
            let size = file.metadata()?.len();
            total += size;
            if size > MAX_PNG_BYTES || total > MAX_TOTAL_BYTES {
                return Err(invalid("project PNG data exceeds size limits"));
            }
            let mut bytes = Vec::new();
            (&mut file).take(MAX_PNG_BYTES + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != size {
                return Err(invalid("layer changed during save"));
            }
            validate_png(&bytes, &mut pixels)?;
            zip.start_file(&layer.file, options).map_err(zip_error)?;
            zip.write_all(&bytes)?;
            if let Some(mask_source) = mask_pngs.get(index).and_then(|m| m.as_ref()) {
                let mut mask = File::open(mask_source)?;
                let size = mask.metadata()?.len();
                if size > MAX_PNG_BYTES || total + size > MAX_TOTAL_BYTES {
                    return Err(invalid("project mask data exceeds size limits"));
                }
                let mut bytes = Vec::new();
                (&mut mask).take(MAX_PNG_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 != size {
                    return Err(invalid("mask changed during save"));
                }
                validate_png(&bytes, &mut pixels)?;
                zip.start_file(layer.mask.as_deref().unwrap(), options).map_err(zip_error)?;
                zip.write_all(&bytes)?;
            }
        }
        zip.finish().map_err(zip_error)?.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Never join an archive-controlled path to the filesystem. After validating
/// every entry, write each layer to a fresh numbered file with create_new.
pub fn open(path: &Path, out_dir: &Path) -> MoryResult<(ProjectManifest, Vec<PathBuf>)> {
    let mut zip = ZipArchive::new(File::open(path)?).map_err(zip_error)?;
    if zip.len() > MAX_LAYERS * 2 + 1 {
        return Err(invalid("too many project entries"));
    }
    let mut names = HashSet::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(zip_error)?;
        let entry_name = entry.name().map_err(zip_error)?;
        let name = entry_name.as_ref();
        if !safe_name(name)
            || (name != "manifest.json" && !layer_name(name) && !mask_name(name))
            || !names.insert(name.to_owned())
            || entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
        {
            return Err(invalid("unsafe or duplicate project entry"));
        }
        let limit = if name == "manifest.json" { MAX_MANIFEST } else { MAX_PNG_BYTES };
        total = total.checked_add(entry.size()).ok_or_else(|| invalid("archive size overflow"))?;
        if entry.size() > limit || total > MAX_TOTAL_BYTES + MAX_MANIFEST {
            return Err(invalid("project exceeds size limits"));
        }
    }
    let mut json = Vec::new();
    zip.by_name("manifest.json").map_err(zip_error)?.take(MAX_MANIFEST + 1).read_to_end(&mut json)?;
    if json.len() as u64 > MAX_MANIFEST {
        return Err(invalid("project manifest exceeds 1 MiB"));
    }
    let manifest: ProjectManifest = serde_json::from_slice(&json).map_err(|e| invalid(e.to_string()))?;
    validate(&manifest)?;
    fn collect<'a>(layers: &'a [ProjectLayer], out: &mut Vec<&'a ProjectLayer>) {
        for layer in layers {
            out.push(layer);
            collect(&layer.children, out);
        }
    }
    let mut flat = Vec::new();
    collect(&manifest.layers, &mut flat);
    let mut referenced = HashSet::new();
    for layer in &flat {
        if !layer_name(&layer.file) || !names.contains(&layer.file) || !referenced.insert(&layer.file) {
            return Err(invalid("invalid or duplicate layer file reference"));
        }
        if let Some(mask) = &layer.mask {
            if !mask_name(mask) || !names.contains(mask) || !referenced.insert(mask) {
                return Err(invalid("invalid or duplicate mask file reference"));
            }
        }
    }
    if names.len() != referenced.len() + 1 {
        return Err(invalid("unreferenced project entries"));
    }
    fs::create_dir_all(out_dir)?;
    let mut paths = Vec::new();
    let result = (|| {
        let mut pixels = 0;
        for (i, layer) in flat.iter().enumerate() {
            let mut bytes = Vec::new();
            zip.by_name(&layer.file).map_err(zip_error)?.take(MAX_PNG_BYTES + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_PNG_BYTES {
                return Err(invalid("layer exceeds 256 MiB"));
            }
            validate_png(&bytes, &mut pixels)?;
            let dest = out_dir.join(format!("{i}.png"));
            let mut file = OpenOptions::new().write(true).create_new(true).open(&dest)?;
            paths.push(dest);
            file.write_all(&bytes)?;
            if let Some(mask_name) = &layer.mask {
                let mut mask_bytes = Vec::new();
                zip.by_name(mask_name)
                    .map_err(zip_error)?
                    .take(MAX_PNG_BYTES + 1)
                    .read_to_end(&mut mask_bytes)?;
                validate_png(&mask_bytes, &mut pixels)?;
                let mask_dest = out_dir.join(format!("{i}-mask.png"));
                let mut mask_file = OpenOptions::new().write(true).create_new(true).open(&mask_dest)?;
                paths.push(mask_dest);
                mask_file.write_all(&mask_bytes)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        for path in &paths {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    Ok((manifest, paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> ProjectManifest {
        ProjectManifest {
            color: None,
            light: None,
            version: 1,
            width: 3,
            height: 2,
            layers: vec![ProjectLayer {
                name: "Layer α".into(),
                visible: true,
                opacity: 0.7,
                blend: "multiply".into(),
                x: -3,
                y: 5,
                locked: true,
                file: String::new(),
                kind: "raster".into(),
                params: serde_json::Value::Null,
                children: vec![],
                mask: None,
            }],
        }
    }

    #[test]
    fn round_trip_and_atomic_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let layer = dir.path().join("source.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 30, 10, 50])).save(&layer).unwrap();
        let path = dir.path().join("test.mtproj");
        let mut expected = manifest();
        save(&path, &expected, std::slice::from_ref(&layer)).unwrap();
        save(&path, &expected, std::slice::from_ref(&layer)).unwrap();
        let saved = fs::read(&path).unwrap();
        assert!(save(&path, &expected, &[dir.path().join("missing.png")]).is_err());
        assert_eq!(fs::read(&path).unwrap(), saved);
        let (actual, files) = open(&path, &dir.path().join("out")).unwrap();
        expected.layers[0].file = "layers/0.png".into();
        assert_eq!(actual, expected);
        assert_eq!(fs::read(&files[0]).unwrap(), fs::read(&layer).unwrap());
    }

    #[test]
    fn rejects_unsafe_archives_and_invalid_manifests() {
        for name in
            ["../escape.png", "layers/../../escape.png", "C:/escape.png", "layers\\0.png", "/absolute.png"]
        {
            let dir = tempfile::tempdir().unwrap();
            let archive = dir.path().join("bad.mtproj");
            let mut zip = ZipWriter::new(File::create(&archive).unwrap());
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"bad").unwrap();
            zip.finish().unwrap();
            assert!(open(&archive, &dir.path().join("out")).is_err());
            assert!(!dir.path().join("out").exists());
        }
        let mut m = manifest();
        m.version = 3;
        assert!(validate(&m).is_err());
        m.version = 1;
        m.layers[0].opacity = f32::NAN;
        assert!(validate(&m).is_err());
    }

    #[test]
    fn nested_tree_round_trip_preserves_order_and_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<_> = (0..3)
            .map(|i| {
                let path = dir.path().join(format!("{i}.png"));
                image::RgbaImage::from_pixel(2, 2, image::Rgba([i as u8, 20, 30, 255])).save(&path).unwrap();
                path
            })
            .collect();
        let manifest = ProjectManifest {
            color: None,
            light: None,
            version: 2,
            width: 2,
            height: 2,
            layers: vec![ProjectLayer {
                name: "Group".into(),
                visible: true,
                opacity: 1.0,
                blend: "normal".into(),
                x: 0,
                y: 0,
                locked: false,
                file: String::new(),
                kind: "group".into(),
                params: serde_json::json!({"collapsed": true}),
                mask: None,
                children: vec![ProjectLayer {
                    name: "Nested".into(),
                    visible: false,
                    opacity: 0.5,
                    blend: "screen".into(),
                    x: -1,
                    y: 1,
                    locked: true,
                    file: String::new(),
                    kind: "fill".into(),
                    params: serde_json::json!({"fillColor":"#112233"}),
                    mask: None,
                    children: vec![ProjectLayer {
                        name: "Leaf".into(),
                        visible: true,
                        opacity: 0.25,
                        blend: "multiply".into(),
                        x: 2,
                        y: 3,
                        locked: false,
                        file: String::new(),
                        kind: "raster".into(),
                        params: serde_json::Value::Null,
                        children: vec![],
                        mask: None,
                    }],
                }],
            }],
        };
        let archive = dir.path().join("nested.mtproj");
        save(&archive, &manifest, &files).unwrap();
        let (opened, paths) = open(&archive, &dir.path().join("out")).unwrap();
        assert_eq!(paths.len(), 3);
        assert_eq!(opened.layers[0].children[0].children[0].name, "Leaf");
        assert_eq!(opened.layers[0].children[0].params["fillColor"], "#112233");
        assert_eq!(opened.layers[0].children[0].children[0].blend, "multiply");
    }

    #[test]
    fn text_layer_keeps_its_words_and_placement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])).save(&path).unwrap();
        let text = serde_json::json!({
            "text": {"value": "Hi\nthere", "font": "Arial", "size": 32, "color": [10, 20, 30], "align": "center"},
            "textMatrix": [0, 1, -1, 0, 5, 7]
        });
        let mut manifest = manifest();
        manifest.version = 2;
        manifest.layers[0].kind = "text".into();
        manifest.layers[0].params = text.clone();
        let archive = dir.path().join("text.mtproj");
        save(&archive, &manifest, &[path]).unwrap();
        let (opened, _) = open(&archive, &dir.path().join("out")).unwrap();
        assert_eq!(opened.layers[0].kind, "text");
        assert_eq!(opened.layers[0].params, text);
    }

    #[test]
    fn smart_object_keeps_its_contents_as_children() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<_> = (0..2)
            .map(|i| {
                let path = dir.path().join(format!("{i}.png"));
                image::RgbaImage::from_pixel(2, 2, image::Rgba([i as u8, 20, 30, 255])).save(&path).unwrap();
                path
            })
            .collect();
        let quad = serde_json::json!([{"x":0,"y":0},{"x":4,"y":0},{"x":4,"y":4},{"x":0,"y":4}]);
        let mut manifest = manifest();
        manifest.version = 2;
        manifest.layers[0].kind = "smart".into();
        manifest.layers[0].params = serde_json::json!({"smartId": 7, "width": 2, "height": 2, "quad": quad});
        let mut inner = manifest.layers[0].clone();
        inner.name = "Inside".into();
        inner.kind = "raster".into();
        inner.params = serde_json::Value::Null;
        manifest.layers[0].children = vec![inner];
        let archive = dir.path().join("smart.mtproj");
        save(&archive, &manifest, &files).unwrap();
        let (opened, paths) = open(&archive, &dir.path().join("out")).unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(opened.layers[0].kind, "smart");
        assert_eq!(opened.layers[0].params["smartId"], 7);
        assert_eq!(opened.layers[0].params["quad"], quad);
        assert_eq!(opened.layers[0].children[0].name, "Inside");
    }

    #[test]
    fn optional_mask_png_is_archived_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        let layer = dir.path().join("layer.png");
        let mask = dir.path().join("mask.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255])).save(&layer).unwrap();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255])).save(&mask).unwrap();
        let mut manifest = manifest();
        manifest.version = 2;
        let archive = dir.path().join("mask.mtproj");
        save_with_masks(&archive, &manifest, &[layer], &[Some(mask)]).unwrap();
        let zip = ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        assert!(zip.file_names().flatten().any(|name| name == "masks/0.png"));
        let (opened, _) = open(&archive, &dir.path().join("out-mask")).unwrap();
        assert_eq!(opened.layers[0].mask.as_deref(), Some("masks/0.png"));
    }
}
