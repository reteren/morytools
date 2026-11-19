// Adapted from Regradient (MIT, reteren), src-tauri/src/grd.rs: the descriptor reader.
//! Photoshop `.grd` gradient presets: read, write, and a folder of them.
//!
//! `.grd` is Adobe's binary "Descriptor" format under an `8BGR` signature:
//! `"8BGR"`, version u16 (5), descriptor version u32 (16), one root
//! descriptor. Every `Grdn`-classed descriptor with colour stops is a
//! gradient; a file may hold many. Noise gradients have no stops and are
//! skipped. The writer produces what Photoshop saves from its Gradient Editor:
//! `null { GrdL: [ Grdn { Grad: Grdn { Nm, GrdF, Intr, Clrs, Trns } } ] }`.

use std::fs;
use std::path::{Path, PathBuf};

use mory_core::MoryResult;
use serde::{Deserialize, Serialize};

use super::descriptor::{gradient_of, Descriptor, Reader, Value, Writer};
use super::invalid;

/// Largest `.grd` read; Photoshop's own preset libraries are well under this.
const MAX_GRD_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorStop {
    /// 0..=1 along the gradient.
    pub position: f64,
    pub color: [u8; 3],
    /// 0..=1: where the 50% mix towards the next stop lies (0.5 = halfway).
    #[serde(default = "half")]
    pub midpoint: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpacityStop {
    pub position: f64,
    /// 0..=1.
    pub alpha: f64,
    #[serde(default = "half")]
    pub midpoint: f64,
}

fn half() -> f64 {
    0.5
}

/// The same shape as `Gradient` in `src/tools/editor/core/gradient.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gradient {
    pub color_stops: Vec<ColorStop>,
    pub opacity_stops: Vec<OpacityStop>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedGradient {
    pub name: String,
    pub gradient: Gradient,
}

/// One gradient of a preset folder: which file it came from and where in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub file: PathBuf,
    pub index: usize,
    pub name: String,
    pub gradient: Gradient,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetFolder {
    pub folder: PathBuf,
    pub presets: Vec<Preset>,
    /// `.grd` files that could not be read (damaged, or not gradients).
    pub broken: Vec<PathBuf>,
}

// ---- reading ------------------------------------------------------------------

fn collect(v: &Value, out: &mut Vec<Descriptor>) {
    match v {
        Value::Descriptor(d) => {
            if d.class_id == "Grdn" {
                out.push(d.clone());
            }
            for (_, item) in &d.items {
                collect(item, out);
            }
        }
        Value::List(items) => items.iter().for_each(|i| collect(i, out)),
        _ => {}
    }
}

/// Every stop gradient in a `.grd` file, in file order.
pub fn parse(bytes: &[u8]) -> MoryResult<Vec<NamedGradient>> {
    if bytes.len() < 10 || &bytes[..4] != b"8BGR" {
        return Err(invalid("not a Photoshop gradient file (.grd)"));
    }
    let mut r = Reader::new(&bytes[4..]);
    let version = r.u16()?;
    if version != 5 {
        return Err(invalid(format!(
            ".grd version {version} is not supported (Photoshop CS and later write 5)"
        )));
    }
    r.u32()?;
    let root = r.descriptor()?;
    let mut found = Vec::new();
    collect(&Value::Descriptor(root), &mut found);
    Ok(found.iter().filter_map(gradient_of).collect())
}

pub fn read(path: &Path) -> MoryResult<Vec<NamedGradient>> {
    if fs::metadata(path)?.len() > MAX_GRD_BYTES {
        return Err(invalid("the .grd file is too large"));
    }
    let mut list = parse(&fs::read(path)?)?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Gradient").to_string();
    // A file of one gradient is named by its file name, which is what people
    // rename (the name inside is often Photoshop's "Custom"); a library of
    // many keeps the names stored in it (Regradient does the same).
    if let [only] = list.as_mut_slice() {
        only.name = stem;
    } else {
        for (i, g) in list.iter_mut().enumerate() {
            if g.name.is_empty() {
                g.name = format!("{stem} {}", i + 1);
            }
        }
    }
    Ok(list)
}

// ---- writing ------------------------------------------------------------------

/// A `.grd` file Photoshop opens: one stop gradient per entry.
pub fn write(gradients: &[NamedGradient]) -> Vec<u8> {
    let mut w = Writer(b"8BGR".to_vec());
    w.0.extend_from_slice(&5u16.to_be_bytes());
    w.u32(16);
    w.descriptor("", "null", 1);
    w.key("GrdL", b"VlLs");
    w.u32(gradients.len() as u32);
    for g in gradients {
        w.0.extend_from_slice(b"Objc");
        w.descriptor("", "Grdn", 1);
        w.gradient("Grad", &g.name, &g.gradient);
    }
    w.0
}

// ---- a folder of presets ------------------------------------------------------------

fn is_grd(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("grd"))
}

/// Every gradient in every `.grd` directly in `folder`, files by name.
pub fn list_folder(folder: &Path) -> MoryResult<PresetFolder> {
    fs::create_dir_all(folder)?;
    let mut files: Vec<PathBuf> = fs::read_dir(folder)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && is_grd(p))
        .collect();
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    let mut presets = Vec::new();
    let mut broken = Vec::new();
    for file in files {
        match read(&file) {
            Ok(list) if !list.is_empty() => {
                presets.extend(list.into_iter().enumerate().map(|(index, g)| Preset {
                    file: file.clone(),
                    index,
                    name: g.name,
                    gradient: g.gradient,
                }))
            }
            _ => broken.push(file),
        }
    }
    Ok(PresetFolder { folder: folder.to_path_buf(), presets, broken })
}

/// A file name for `name` in `folder` that is not taken yet.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string();
    let stem = if clean.is_empty() { "Gradient".to_string() } else { clean };
    let mut path = folder.join(format!("{stem}.grd"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem} {n}.grd"));
        n += 1;
    }
    path
}

/// Saves one gradient as `<name>.grd` in `folder` (never over another file).
pub fn save_preset(folder: &Path, name: &str, gradient: &Gradient) -> MoryResult<PathBuf> {
    if gradient.color_stops.is_empty() {
        return Err(invalid("a gradient needs at least one colour stop"));
    }
    fs::create_dir_all(folder)?;
    let path = free_name(folder, name);
    let name = name.trim();
    let named = NamedGradient {
        name: if name.is_empty() { "Gradient".into() } else { name.into() },
        gradient: gradient.clone(),
    };
    fs::write(&path, write(&[named]))?;
    Ok(path)
}

/// Copies `.grd` files into `folder`; each must hold at least one gradient.
/// Returns how many were copied.
pub fn import(folder: &Path, files: &[PathBuf]) -> MoryResult<usize> {
    fs::create_dir_all(folder)?;
    let mut copied = 0;
    for file in files {
        if !is_grd(file) || read(file).map(|l| l.is_empty()).unwrap_or(true) {
            return Err(invalid(format!("{} is not a gradient preset file", file.display())));
        }
        if file.parent().is_some_and(|p| same_dir(p, folder)) {
            continue;
        }
        let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("Gradient");
        fs::copy(file, free_name(folder, stem))?;
        copied += 1;
    }
    Ok(copied)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Removes one gradient: the file goes when it was the only one in it, else
/// the file is written again without it.
pub fn delete_preset(file: &Path, index: usize) -> MoryResult<()> {
    let mut list = read(file)?;
    if index >= list.len() {
        return Err(invalid("that gradient is no longer in the file"));
    }
    list.remove(index);
    if list.is_empty() {
        fs::remove_file(file)?;
    } else {
        fs::write(file, write(&list))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/grd")
    }

    fn sample_gradient() -> Gradient {
        Gradient {
            color_stops: vec![
                ColorStop { position: 0.0, color: [10, 20, 30], midpoint: 0.3 },
                ColorStop { position: 0.6, color: [200, 100, 50], midpoint: 0.5 },
                ColorStop { position: 1.0, color: [255, 255, 255], midpoint: 0.5 },
            ],
            opacity_stops: vec![
                OpacityStop { position: 0.0, alpha: 1.0, midpoint: 0.5 },
                OpacityStop { position: 1.0, alpha: 0.25, midpoint: 0.7 },
            ],
        }
    }

    #[test]
    fn reads_every_regradient_sample() {
        let mut files = 0;
        for entry in fs::read_dir(samples()).unwrap() {
            let path = entry.unwrap().path();
            let list = read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(list.len(), 1, "{}", path.display());
            let g = &list[0].gradient;
            assert!(g.color_stops.len() >= 2, "{}", path.display());
            assert!(g.color_stops.iter().all(|s| (0.0..=1.0).contains(&s.position)));
            assert!(g.color_stops.windows(2).all(|w| w[0].position < w[1].position));
            files += 1;
        }
        assert_eq!(files, 8);
    }

    #[test]
    fn written_file_reads_back_the_same() {
        let named = vec![
            NamedGradient { name: "Ржавчина".into(), gradient: sample_gradient() },
            NamedGradient { name: "Two".into(), gradient: sample_gradient() },
        ];
        let back = parse(&write(&named)).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].name, "Ржавчина");
        let (a, b) = (&named[0].gradient, &back[0].gradient);
        assert_eq!(a.color_stops.len(), b.color_stops.len());
        for (x, y) in a.color_stops.iter().zip(&b.color_stops) {
            assert_eq!(x.color, y.color);
            assert!((x.position - y.position).abs() < 1.0 / 4096.0);
            assert!((x.midpoint - y.midpoint).abs() < 0.01);
        }
        for (x, y) in a.opacity_stops.iter().zip(&b.opacity_stops) {
            assert!((x.alpha - y.alpha).abs() < 1e-9);
            assert!((x.midpoint - y.midpoint).abs() < 0.01);
        }
    }

    #[test]
    fn folder_save_import_delete() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("presets");
        let a = save_preset(&folder, "My: gradient?", &sample_gradient()).unwrap();
        let b = save_preset(&folder, "My: gradient?", &sample_gradient()).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.file_name().unwrap(), "My_ gradient_.grd");
        let copied = import(&folder, &[samples().join("gold.grd"), samples().join("lava.grd")]).unwrap();
        assert_eq!(copied, 2);
        let listed = list_folder(&folder).unwrap();
        assert_eq!(listed.presets.len(), 4);
        assert!(listed.broken.is_empty());
        let gold = listed.presets.iter().find(|p| p.file.file_name().unwrap() == "gold.grd").unwrap();
        delete_preset(&gold.file, gold.index).unwrap();
        assert!(!gold.file.exists());
        fs::write(folder.join("junk.grd"), b"nope").unwrap();
        let listed = list_folder(&folder).unwrap();
        assert_eq!(listed.presets.len(), 3);
        assert_eq!(listed.broken.len(), 1);
        assert!(import(&folder, &[folder.join("junk.grd")]).is_err());
    }

    #[test]
    fn deleting_one_of_many_rewrites_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lib.grd");
        let named: Vec<_> = ["A", "B", "C"]
            .iter()
            .map(|n| NamedGradient { name: (*n).into(), gradient: sample_gradient() })
            .collect();
        fs::write(&file, write(&named)).unwrap();
        delete_preset(&file, 1).unwrap();
        let names: Vec<_> = read(&file).unwrap().into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["A", "C"]);
    }

    #[test]
    fn rejects_garbage_and_truncation() {
        assert!(parse(b"hello").is_err());
        let bytes = write(&[NamedGradient { name: "x".into(), gradient: sample_gradient() }]);
        for cut in [10, 40, bytes.len() / 2, bytes.len() - 1] {
            assert!(parse(&bytes[..cut]).is_err(), "cut at {cut}");
        }
    }
}
