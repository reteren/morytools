// Adapted from Regradient (MIT, reteren), src-tauri/src/grd.rs: the descriptor reader.
//! Adobe's binary "Action Descriptor" format: what `.grd` presets, layer
//! effects (`lfx2`), fill layers (`SoCo`, `GdFl`) and many other PSD blocks
//! are written in. A descriptor is a class id and a list of keyed values;
//! values nest (objects, lists). Only what the editor reads is kept typed;
//! everything else is parsed past as [`Value::Other`].

use mory_core::MoryResult;

use super::grd::{ColorStop, Gradient, NamedGradient, OpacityStop};
use super::invalid;

/// Positions in descriptor gradients are integers out of this.
pub(crate) const LOCATION_SCALE: f64 = 4096.0;

#[derive(Debug, Clone)]
pub(crate) enum Value {
    Descriptor(Descriptor),
    List(Vec<Value>),
    /// Also a number with a unit (`#Ang` degrees, `#Pxl` pixels, `#Prc` percent):
    /// every key has one fixed unit, so it is not kept.
    Double(f64),
    Text(String),
    Enum(String),
    Long(i64),
    Bool(bool),
    Other,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Descriptor {
    pub class_id: String,
    pub items: Vec<(String, Value)>,
}

impl Descriptor {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn object(&self, key: &str) -> Option<&Descriptor> {
        match self.get(key) {
            Some(Value::Descriptor(d)) => Some(d),
            _ => None,
        }
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        number(self.get(key))
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn enumerated(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Value::Enum(e)) => Some(e.as_str()),
            _ => None,
        }
    }

    pub fn list(&self, key: &str) -> &[Value] {
        match self.get(key) {
            Some(Value::List(v)) => v,
            _ => &[],
        }
    }
}

pub(crate) fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Double(d)) => Some(*d),
        Some(Value::Long(l)) => Some(*l as f64),
        _ => None,
    }
}

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, depth: 0 }
    }

    pub fn bytes(&mut self, n: usize) -> MoryResult<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len());
        let Some(end) = end else {
            return Err(invalid(format!("a Photoshop descriptor ends early at byte {}", self.pos)));
        };
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> MoryResult<u8> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> MoryResult<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> MoryResult<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f64(&mut self) -> MoryResult<f64> {
        let b = self.bytes(8)?;
        Ok(f64::from_be_bytes(b.try_into().expect("8 bytes")))
    }

    /// A length-prefixed ID; length zero means a 4-byte OSType code (`"Clrs"`).
    fn id(&mut self) -> MoryResult<String> {
        let len = self.u32()? as usize;
        let n = if len == 0 { 4 } else { len };
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }

    /// u32 count of UTF-16BE units (often with a trailing NUL), then the units.
    pub fn unicode(&mut self) -> MoryResult<String> {
        let len = self.u32()? as usize;
        let raw = self.bytes(len.checked_mul(2).ok_or_else(|| invalid("bad descriptor string"))?)?;
        let mut units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }

    pub fn descriptor(&mut self) -> MoryResult<Descriptor> {
        self.depth += 1;
        if self.depth > 64 {
            return Err(invalid("a Photoshop descriptor nests too deep"));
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
            b"UnFl" => {
                self.bytes(4)?;
                let count = self.u32()?;
                let mut v = Vec::new();
                for _ in 0..count {
                    v.push(Value::Double(self.f64()?));
                }
                Value::List(v)
            }
            b"TEXT" => Value::Text(self.unicode()?),
            b"enum" => {
                let _type = self.id()?;
                Value::Enum(self.id()?)
            }
            b"long" => Value::Long(i64::from(self.u32()? as i32)),
            b"comp" => {
                let b = self.bytes(8)?;
                Value::Long(i64::from_be_bytes(b.try_into().expect("8 bytes")))
            }
            b"bool" => Value::Bool(self.u8()? != 0),
            b"type" | b"GlbC" => {
                self.unicode()?;
                self.id()?;
                Value::Other
            }
            b"alis" | b"tdta" | b"Pth " => {
                let len = self.u32()? as usize;
                self.bytes(len)?;
                Value::Other
            }
            b"obj " => {
                // A reference: a list of typed parts naming a target.
                let count = self.u32()?;
                for _ in 0..count {
                    match self.bytes(4)? {
                        b"prop" => {
                            self.unicode()?;
                            self.id()?;
                            self.id()?;
                        }
                        b"Clss" => {
                            self.unicode()?;
                            self.id()?;
                        }
                        b"Enmr" => {
                            self.unicode()?;
                            self.id()?;
                            self.id()?;
                            self.id()?;
                        }
                        b"rele" => {
                            self.unicode()?;
                            self.id()?;
                            self.u32()?;
                        }
                        b"Idnt" | b"indx" => {
                            self.u32()?;
                        }
                        b"name" => {
                            self.unicode()?;
                            self.id()?;
                            self.unicode()?;
                        }
                        other => {
                            return Err(invalid(format!(
                                "unsupported descriptor reference {:?}",
                                String::from_utf8_lossy(other)
                            )))
                        }
                    }
                }
                Value::Other
            }
            other => {
                return Err(invalid(format!(
                    "unsupported descriptor value {:?} at byte {}",
                    String::from_utf8_lossy(other),
                    self.pos - 4
                )))
            }
        })
    }
}

/// A block that is `u32 version (16)` then one descriptor (`SoCo`, `GdFl`, …).
pub(crate) fn versioned(data: &[u8]) -> MoryResult<Descriptor> {
    let mut r = Reader::new(data);
    if r.u32()? != 16 {
        return Err(invalid("unsupported descriptor version"));
    }
    r.descriptor()
}

/// `lfx2` / `lmfx`: `u32 object version (0)`, `u32 descriptor version (16)`, a descriptor.
pub(crate) fn effects(data: &[u8]) -> MoryResult<Descriptor> {
    let mut r = Reader::new(data);
    r.u32()?;
    if r.u32()? != 16 {
        return Err(invalid("unsupported layer effects version"));
    }
    r.descriptor()
}

fn location(d: &Descriptor) -> f64 {
    (d.number("Lctn").unwrap_or(0.0) / LOCATION_SCALE).clamp(0.0, 1.0)
}

fn midpoint(d: &Descriptor) -> f64 {
    (d.number("Mdpn").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0)
}

/// Several presets in the wild carry runs of stops at one position ahead of
/// the real ramp; the last of each run is the one that leads on (Regradient).
pub(crate) fn dedup<T>(mut v: Vec<T>, pos: impl Fn(&T) -> f64) -> Vec<T> {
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

/// A `Grdn` object (stop gradient). Noise gradients (`ClNs`) have no stops: None.
pub(crate) fn gradient_of(d: &Descriptor) -> Option<NamedGradient> {
    if d.enumerated("GrdF") == Some("ClNs") {
        return None;
    }
    let mut color_stops = Vec::new();
    for item in d.list("Clrs") {
        let Value::Descriptor(stop) = item else { continue };
        // Foreground / background stops ("Type" = FrgC / BckC) carry no colour
        // of their own; Photoshop's defaults are black and white.
        let kind = stop.enumerated("Type").unwrap_or("UsrS");
        let color = stop.object("Clr ").and_then(rgb).unwrap_or(if kind == "BckC" {
            [255, 255, 255]
        } else {
            [0, 0, 0]
        });
        color_stops.push(ColorStop { position: location(stop), color, midpoint: midpoint(stop) });
    }
    if color_stops.is_empty() {
        return None;
    }
    let mut opacity_stops = Vec::new();
    for item in d.list("Trns") {
        let Value::Descriptor(stop) = item else { continue };
        let alpha = (stop.number("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0);
        opacity_stops.push(OpacityStop { position: location(stop), alpha, midpoint: midpoint(stop) });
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
pub(crate) fn strip_resource_name(s: &str) -> String {
    match s.strip_prefix("$$$/").and_then(|rest| rest.split_once('=')) {
        Some((_, shown)) => shown.to_string(),
        None => s.to_string(),
    }
}

/// Colour as RGB bytes; HSB, Lab, CMYK and greyscale become their RGB.
pub(crate) fn rgb(c: &Descriptor) -> Option<[u8; 3]> {
    let f = |k: &str| c.number(k);
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    match c.class_id.as_str() {
        // Photoshop 2021+ may write the float form ("redFloat", 0..1) as well.
        "RGBC" => match (f("Rd  "), f("Grn "), f("Bl  ")) {
            (Some(r), Some(g), Some(b)) => Some([byte(r), byte(g), byte(b)]),
            _ => Some([
                byte(f("redFloat")? * 255.0),
                byte(f("greenFloat")? * 255.0),
                byte(f("blueFloat")? * 255.0),
            ]),
        },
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

// ---- writing ------------------------------------------------------------------

/// Builds descriptors the way Photoshop writes them.
pub(crate) struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    pub fn id(&mut self, id: &str) {
        if id.len() == 4 {
            self.u32(0);
        } else {
            self.u32(id.len() as u32);
        }
        self.0.extend_from_slice(id.as_bytes());
    }

    pub fn unicode(&mut self, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        self.u32(units.len() as u32 + 1);
        for u in units {
            self.0.extend_from_slice(&u.to_be_bytes());
        }
        self.0.extend_from_slice(&[0, 0]);
    }

    pub fn descriptor(&mut self, name: &str, class: &str, items: usize) {
        self.unicode(name);
        self.id(class);
        self.u32(items as u32);
    }

    pub fn key(&mut self, key: &str, tag: &[u8; 4]) {
        self.id(key);
        self.0.extend_from_slice(tag);
    }

    pub fn double(&mut self, key: &str, v: f64) {
        self.key(key, b"doub");
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    pub fn unit(&mut self, key: &str, unit: &[u8; 4], v: f64) {
        self.key(key, b"UntF");
        self.0.extend_from_slice(unit);
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    pub fn long(&mut self, key: &str, v: i32) {
        self.key(key, b"long");
        self.0.extend_from_slice(&v.to_be_bytes());
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn boolean(&mut self, key: &str, v: bool) {
        self.key(key, b"bool");
        self.0.push(u8::from(v));
    }

    pub fn enumerated(&mut self, key: &str, kind: &str, value: &str) {
        self.key(key, b"enum");
        self.id(kind);
        self.id(value);
    }

    pub fn text(&mut self, key: &str, v: &str) {
        self.key(key, b"TEXT");
        self.unicode(v);
    }

    /// `key: Objc RGBC { Rd, Grn, Bl }`.
    pub fn color(&mut self, key: &str, c: [u8; 3]) {
        self.key(key, b"Objc");
        self.descriptor("", "RGBC", 3);
        self.double("Rd  ", f64::from(c[0]));
        self.double("Grn ", f64::from(c[1]));
        self.double("Bl  ", f64::from(c[2]));
    }

    /// The `Grdn` object Photoshop writes for a stop gradient.
    pub fn gradient(&mut self, key: &str, name: &str, g: &Gradient) {
        let loc = |p: f64| (p.clamp(0.0, 1.0) * LOCATION_SCALE).round() as i32;
        let mid = |m: f64| (m.clamp(0.0, 1.0) * 100.0).round().clamp(5.0, 95.0) as i32;
        self.key(key, b"Objc");
        self.descriptor("Gradient", "Grdn", 5);
        self.text("Nm  ", name);
        self.enumerated("GrdF", "GrdF", "CstS");
        self.double("Intr", LOCATION_SCALE);
        let mut colors = g.color_stops.clone();
        colors.sort_by(|a, b| a.position.total_cmp(&b.position));
        self.key("Clrs", b"VlLs");
        self.u32(colors.len() as u32);
        for s in &colors {
            self.0.extend_from_slice(b"Objc");
            self.descriptor("", "Clrt", 4);
            self.color("Clr ", s.color);
            self.enumerated("Type", "Clry", "UsrS");
            self.long("Lctn", loc(s.position));
            self.long("Mdpn", mid(s.midpoint));
        }
        let mut opacity = g.opacity_stops.clone();
        if opacity.is_empty() {
            opacity = vec![
                OpacityStop { position: 0.0, alpha: 1.0, midpoint: 0.5 },
                OpacityStop { position: 1.0, alpha: 1.0, midpoint: 0.5 },
            ];
        }
        opacity.sort_by(|a, b| a.position.total_cmp(&b.position));
        self.key("Trns", b"VlLs");
        self.u32(opacity.len() as u32);
        for s in &opacity {
            self.0.extend_from_slice(b"Objc");
            self.descriptor("", "TrnS", 3);
            self.unit("Opct", b"#Prc", s.alpha.clamp(0.0, 1.0) * 100.0);
            self.long("Lctn", loc(s.position));
            self.long("Mdpn", mid(s.midpoint));
        }
    }
}
