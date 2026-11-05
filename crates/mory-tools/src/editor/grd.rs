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

use super::invalid;

/// Largest `.grd` read; Photoshop's own preset libraries are well under this.
const MAX_GRD_BYTES: u64 = 32 * 1024 * 1024;
/// Positions in a `.grd` are integers out of this.
const LOCATION_SCALE: f64 = 4096.0;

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

#[derive(Debug, Clone)]
enum Value {
    Descriptor(Descriptor),
    List(Vec<Value>),
    Double(f64),
    Text(String),
    Enum(String),
    Long(i32),
    Other,
}

#[derive(Debug, Clone, Default)]
struct Descriptor {
    class_id: String,
    items: Vec<(String, Value)>,
}

impl Descriptor {
    fn get(&self, key: &str) -> Option<&Value> {
        self.items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> MoryResult<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len());
        let Some(end) = end else {
            return Err(invalid(format!("the .grd file ends early at byte {}", self.pos)));
        };
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> MoryResult<u8> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> MoryResult<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> MoryResult<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f64(&mut self) -> MoryResult<f64> {
        let b = self.bytes(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(f64::from_be_bytes(a))
    }

    /// A length-prefixed ID; length zero means a 4-byte OSType code (`"Clrs"`).
    fn id(&mut self) -> MoryResult<String> {
        let len = self.u32()? as usize;
        let n = if len == 0 { 4 } else { len };
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }

    /// u32 count of UTF-16BE units (with a trailing NUL), then the units.
    fn unicode(&mut self) -> MoryResult<String> {
        let len = self.u32()? as usize;
        let raw = self.bytes(len.checked_mul(2).ok_or_else(|| invalid("bad .grd string"))?)?;
        let mut units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }

    fn descriptor(&mut self) -> MoryResult<Descriptor> {
        self.depth += 1;
        if self.depth > 64 {
            return Err(invalid("the .grd file nests too deep"));
        }
        let _display_name = self.unicode()?;
        let class_id = self.id()?;
        let count = self.u32()?;
        let mut items = Vec::new();
        for _ in 0..count {
            let key = self.id()?;
            let value = self.value()?;
            items.push((key, value));
        }
        self.depth -= 1;
        Ok(Descriptor { class_id, items })
    }

    fn value(&mut self) -> MoryResult<Value> {
        let tag = self.bytes(4)?;
        Ok(match tag {
            b"Objc" | b"GlbO" => Value::Descriptor(self.descriptor()?),
            b"VlLs" => {
                let count = self.u32()?;
                let mut v = Vec::new();
                for _ in 0..count {
                    v.push(self.value()?);
                }
                Value::List(v)
            }
            b"doub" => Value::Double(self.f64()?),
            b"UntF" => {
                self.bytes(4)?;
                Value::Double(self.f64()?)
            }
            b"TEXT" => Value::Text(self.unicode()?),
            b"enum" => {
                let _type = self.id()?;
                Value::Enum(self.id()?)
            }
            b"long" => Value::Long(self.u32()? as i32),
            b"bool" => {
                self.u8()?;
                Value::Other
            }
            b"type" | b"GlbC" => {
                self.unicode()?;
                self.id()?;
                Value::Other
            }
            b"alis" | b"tdta" => {
                let len = self.u32()? as usize;
                self.bytes(len)?;
                Value::Other
            }
            other => {
                return Err(invalid(format!(
                    "unsupported .grd value {:?} at byte {}",
                    String::from_utf8_lossy(other),
                    self.pos - 4
                )))
            }
        })
    }
}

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

fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Double(d)) => Some(*d),
        Some(Value::Long(l)) => Some(f64::from(*l)),
        _ => None,
    }
}

fn location(d: &Descriptor) -> f64 {
    (number(d.get("Lctn")).unwrap_or(0.0) / LOCATION_SCALE).clamp(0.0, 1.0)
}

fn midpoint(d: &Descriptor) -> f64 {
    (number(d.get("Mdpn")).unwrap_or(50.0) / 100.0).clamp(0.0, 1.0)
}

/// Several presets in the wild carry runs of stops at one position ahead of
/// the real ramp; the last of each run is the one that leads on (Regradient).
fn dedup<T>(mut v: Vec<T>, pos: impl Fn(&T) -> f64) -> Vec<T> {
    v.sort_by(|a, b| pos(a).total_cmp(&pos(b)));
    let mut out: Vec<T> = Vec::with_capacity(v.len());
    for item in v {
        if out.last().is_some_and(|last| (pos(last) - pos(&item)).abs() < 1e-9) {
            out.pop();
        }
        out.push(item);
    }
    out
}

fn gradient_of(d: &Descriptor) -> Option<NamedGradient> {
    if matches!(d.get("GrdF"), Some(Value::Enum(v)) if v == "ClNs") {
        return None;
    }
    let Some(Value::List(colors)) = d.get("Clrs") else { return None };
    let mut color_stops = Vec::new();
    for item in colors {
        let Value::Descriptor(stop) = item else { continue };
        // Foreground / background stops ("Type" = FrgC / BckC) carry no colour
        // of their own; Photoshop's defaults are black and white.
        let kind = match stop.get("Type") {
            Some(Value::Enum(t)) => t.as_str(),
            _ => "UsrS",
        };
        let color = match stop.get("Clr ") {
            Some(Value::Descriptor(c)) => rgb(c),
            _ => None,
        }
        .unwrap_or(if kind == "BckC" { [255, 255, 255] } else { [0, 0, 0] });
        color_stops.push(ColorStop { position: location(stop), color, midpoint: midpoint(stop) });
    }
    if color_stops.is_empty() {
        return None;
    }
    let mut opacity_stops = Vec::new();
    if let Some(Value::List(items)) = d.get("Trns") {
        for item in items {
            let Value::Descriptor(stop) = item else { continue };
            let alpha = (number(stop.get("Opct")).unwrap_or(100.0) / 100.0).clamp(0.0, 1.0);
            opacity_stops.push(OpacityStop { position: location(stop), alpha, midpoint: midpoint(stop) });
        }
    }
    let name = match d.get("Nm  ") {
        Some(Value::Text(s)) if !s.trim().is_empty() => strip_resource_name(s),
        _ => String::new(),
    };
    Some(NamedGradient {
        name,
        gradient: Gradient {
            color_stops: dedup(color_stops, |s| s.position),
            opacity_stops: dedup(opacity_stops, |s| s.position),
        },
    })
}

/// Photoshop's built-in names look like `$$$/DefaultGradient/BlackWhite=Black, White`.
fn strip_resource_name(s: &str) -> String {
    match s.strip_prefix("$$$/").and_then(|rest| rest.split_once('=')) {
        Some((_, shown)) => shown.to_string(),
        None => s.to_string(),
    }
}

/// Colour as RGB bytes; HSB, Lab, CMYK and greyscale stops become their RGB.
fn rgb(c: &Descriptor) -> Option<[u8; 3]> {
    let f = |k: &str| number(c.get(k));
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    match c.class_id.as_str() {
        "RGBC" => Some([byte(f("Rd  ")?), byte(f("Grn ")?), byte(f("Bl  ")?)]),
        "HSBC" => {
            let (h, s, b) = (f("H   ")?, f("Strt")? / 100.0, f("Brgh")? / 100.0);
            let c = b * s;
            let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
            let (r, g, bl) = match (h.rem_euclid(360.0) / 60.0) as u32 {
                0 => (c, x, 0.0),
                1 => (x, c, 0.0),
                2 => (0.0, c, x),
                3 => (0.0, x, c),
                4 => (x, 0.0, c),
                _ => (c, 0.0, x),
            };
            let m = b - c;
            Some([byte((r + m) * 255.0), byte((g + m) * 255.0), byte((bl + m) * 255.0)])
        }
        "Grsc" => {
            let v = byte((1.0 - f("Gry ")? / 100.0) * 255.0);
            Some([v, v, v])
        }
        "CMYC" => {
            let k = 1.0 - f("Blck")? / 100.0;
            let ch = |v: f64| byte((1.0 - v / 100.0) * k * 255.0);
            Some([ch(f("Cyn ")?), ch(f("Mgnt")?), ch(f("Ylw ")?)])
        }
        "LbCl" => {
            let (l, a, b) = (f("Lmnc")?, f("A   ")?, f("B   ")?);
            let fy = (l + 16.0) / 116.0;
            let inv = |t: f64| {
                if t > 6.0 / 29.0 {
                    t * t * t
                } else {
                    3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0)
                }
            };
            let (x, y, z) = (0.950_47 * inv(fy + a / 500.0), inv(fy), 1.088_83 * inv(fy - b / 200.0));
            let gamma = |v: f64| {
                let v = v.clamp(0.0, 1.0);
                if v <= 0.003_130_8 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                }
            };
            Some([
                byte(gamma(3.2406 * x - 1.5372 * y - 0.4986 * z) * 255.0),
                byte(gamma(-0.9689 * x + 1.8758 * y + 0.0415 * z) * 255.0),
                byte(gamma(0.0557 * x - 0.2040 * y + 1.0570 * z) * 255.0),
            ])
        }
        _ => None,
    }
}

/// Every stop gradient in a `.grd` file, in file order.
pub fn parse(bytes: &[u8]) -> MoryResult<Vec<NamedGradient>> {
    if bytes.len() < 10 || &bytes[..4] != b"8BGR" {
        return Err(invalid("not a Photoshop gradient file (.grd)"));
    }
    let mut r = Reader { data: &bytes[4..], pos: 0, depth: 0 };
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

struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    fn id(&mut self, id: &str) {
        if id.len() == 4 {
            self.u32(0);
        } else {
            self.u32(id.len() as u32);
        }
        self.0.extend_from_slice(id.as_bytes());
    }

    fn unicode(&mut self, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        self.u32(units.len() as u32 + 1);
        for u in units {
            self.0.extend_from_slice(&u.to_be_bytes());
        }
        self.0.extend_from_slice(&[0, 0]);
    }

    fn descriptor(&mut self, name: &str, class: &str, items: usize) {
        self.unicode(name);
        self.id(class);
        self.u32(items as u32);
    }

    fn key(&mut self, key: &str, tag: &[u8; 4]) {
        self.id(key);
        self.0.extend_from_slice(tag);
    }

    fn double(&mut self, key: &str, v: f64) {
        self.key(key, b"doub");
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    fn long(&mut self, key: &str, v: i32) {
        self.key(key, b"long");
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    fn enumerated(&mut self, key: &str, kind: &str, value: &str) {
        self.key(key, b"enum");
        self.id(kind);
        self.id(value);
    }
}

fn loc(p: f64) -> i32 {
    (p.clamp(0.0, 1.0) * LOCATION_SCALE).round() as i32
}

fn mid(m: f64) -> i32 {
    (m.clamp(0.0, 1.0) * 100.0).round().clamp(5.0, 95.0) as i32
}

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
        w.key("Grad", b"Objc");
        w.descriptor("Gradient", "Grdn", 5);
        w.key("Nm  ", b"TEXT");
        w.unicode(&g.name);
        w.enumerated("GrdF", "GrdF", "CstS");
        w.double("Intr", LOCATION_SCALE);
        let mut colors = g.gradient.color_stops.clone();
        colors.sort_by(|a, b| a.position.total_cmp(&b.position));
        w.key("Clrs", b"VlLs");
        w.u32(colors.len() as u32);
        for s in &colors {
            w.0.extend_from_slice(b"Objc");
            w.descriptor("", "Clrt", 4);
            w.key("Clr ", b"Objc");
            w.descriptor("", "RGBC", 3);
            w.double("Rd  ", f64::from(s.color[0]));
            w.double("Grn ", f64::from(s.color[1]));
            w.double("Bl  ", f64::from(s.color[2]));
            w.enumerated("Type", "Clry", "UsrS");
            w.long("Lctn", loc(s.position));
            w.long("Mdpn", mid(s.midpoint));
        }
        let mut opacity = g.gradient.opacity_stops.clone();
        if opacity.is_empty() {
            opacity = vec![
                OpacityStop { position: 0.0, alpha: 1.0, midpoint: 0.5 },
                OpacityStop { position: 1.0, alpha: 1.0, midpoint: 0.5 },
            ];
        }
        opacity.sort_by(|a, b| a.position.total_cmp(&b.position));
        w.key("Trns", b"VlLs");
        w.u32(opacity.len() as u32);
        for s in &opacity {
            w.0.extend_from_slice(b"Objc");
            w.descriptor("", "TrnS", 3);
            w.key("Opct", b"UntF");
            w.0.extend_from_slice(b"#Prc");
            w.0.extend_from_slice(&(s.alpha.clamp(0.0, 1.0) * 100.0).to_be_bytes());
            w.long("Lctn", loc(s.position));
            w.long("Mdpn", mid(s.midpoint));
        }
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
