#![allow(clippy::excessive_precision)]
//! Colour spaces of PSD documents (3.0.8, author: "ours is paler and uglier
//! than Photoshop's"). Photoshop shows a document's numbers in its colour
//! space: the embedded ICC profile (image resource 1039) or, for an untagged
//! file, its working RGB. The editor works in sRGB, so on import the numbers
//! are carried from that space into sRGB, and a saved PSD carries an sRGB
//! profile so Photoshop shows it as the editor did.
//!
//! Matrix/TRC RGB profiles are read (Adobe RGB, Display P3, ProPhoto, camera
//! and monitor profiles); anything else (LUT-based profiles) is taken as sRGB.
//!
//! The numbers stay as they are: Photoshop blends layers in the document's
//! space and turns only the finished picture into screen colours, so the
//! editor does the same. A document carries its [`ColorSpace`]; the view and
//! raster exports pass the composite through it (an SVG filter in the
//! webview: per-channel tables, then a matrix in linear light), and a saved
//! PSD carries the profile back.

use image::RgbaImage;
use serde::{Deserialize, Serialize};

/// The space untagged documents are in (Settings › Editor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Untagged {
    #[default]
    Srgb,
    AdobeRgb,
}

impl Untagged {
    pub fn parse(s: &str) -> Untagged {
        match s {
            "adobeRgb" => Untagged::AdobeRgb,
            _ => Untagged::Srgb,
        }
    }
}

/// XYZ (D50, the ICC connection space) to linear sRGB (Bradford-adapted).
const XYZ_D50_TO_SRGB: [[f32; 3]; 3] = [
    [3.133_856_1, -1.616_866_7, -0.490_614_6],
    [-0.978_768_4, 1.916_141_5, 0.033_454],
    [0.071_945_3, -0.228_991_4, 1.405_242_7],
];

/// Adobe RGB (1998) primaries in D50, the matrix of its ICC profile.
const ADOBE_RGB_D50: [[f32; 3]; 3] = [
    [0.609_755_9, 0.205_240_1, 0.149_224],
    [0.311_124_2, 0.625_656, 0.063_219_7],
    [0.019_481_1, 0.060_890_2, 0.744_838_7],
];

/// sRGB primaries in D50 (the matrix of its ICC profile).
const SRGB_D50: [[f32; 3]; 3] = [
    [0.436_074_7, 0.385_064_9, 0.143_080_4],
    [0.222_504_5, 0.716_878_6, 0.060_616_9],
    [0.013_932_2, 0.097_104_5, 0.714_173_3],
];

/// A colour space to carry pixels out of: per channel a table to linear light,
/// then a matrix into linear sRGB.
pub struct Transform {
    to_linear: [[f32; 256]; 3],
    matrix: [[f32; 3]; 3],
    /// Linear 0..1 (4096 steps) to sRGB bytes.
    encode: Vec<u8>,
}

fn mul(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn srgb_encode(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// A tone curve: what an encoded 0..1 value is in linear light.
#[derive(Clone)]
enum Curve {
    Gamma(f32),
    Table(Vec<f32>),
    /// ICC parametric curve: type and up to seven parameters.
    Param(u16, [f32; 7]),
}

impl Curve {
    fn eval(&self, x: f32) -> f32 {
        match self {
            Curve::Gamma(g) => x.powf(*g),
            Curve::Table(t) => {
                let p = x * (t.len() - 1) as f32;
                let i = (p.floor() as usize).min(t.len() - 2);
                t[i] + (t[i + 1] - t[i]) * (p - i as f32)
            }
            Curve::Param(kind, p) => {
                let [g, a, b, c, d, e, f] = *p;
                match kind {
                    0 => x.powf(g),
                    1 => {
                        if x >= -b / a {
                            (a * x + b).powf(g)
                        } else {
                            0.0
                        }
                    }
                    2 => {
                        if x >= -b / a {
                            (a * x + b).powf(g) + c
                        } else {
                            c
                        }
                    }
                    3 => {
                        if x >= d {
                            (a * x + b).powf(g)
                        } else {
                            c * x
                        }
                    }
                    _ => {
                        if x >= d {
                            (a * x + b).powf(g) + e
                        } else {
                            c * x + f
                        }
                    }
                }
            }
        }
        .clamp(0.0, 1.0)
    }
}

impl Transform {
    fn new(curves: [Curve; 3], primaries: [[f32; 3]; 3]) -> Transform {
        let mut to_linear = [[0.0f32; 256]; 3];
        for (c, curve) in curves.iter().enumerate() {
            for (i, v) in to_linear[c].iter_mut().enumerate() {
                *v = curve.eval(i as f32 / 255.0);
            }
        }
        let encode = (0..4096).map(|i| (srgb_encode(i as f32 / 4095.0) * 255.0).round() as u8).collect();
        Transform { to_linear, matrix: mul(XYZ_D50_TO_SRGB, primaries), encode }
    }

    fn adobe_rgb() -> Transform {
        let g = Curve::Gamma(563.0 / 256.0);
        Transform::new([g.clone(), g.clone(), g], ADOBE_RGB_D50)
    }

    pub fn color(&self, c: [u8; 3]) -> [u8; 3] {
        let lin = [0, 1, 2].map(|i| self.to_linear[i][usize::from(c[i])]);
        std::array::from_fn(|i| {
            let m = self.matrix[i];
            let v = (m[0] * lin[0] + m[1] * lin[1] + m[2] * lin[2]).clamp(0.0, 1.0);
            self.encode[(v * 4095.0).round() as usize]
        })
    }

    pub fn image(&self, image: &mut RgbaImage) {
        for p in image.pixels_mut() {
            if p[3] == 0 {
                continue;
            }
            let c = self.color([p[0], p[1], p[2]]);
            p[0] = c[0];
            p[1] = c[1];
            p[2] = c[2];
        }
    }
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn s15(d: &[u8], at: usize) -> Option<f32> {
    Some(be32(d, at)? as i32 as f32 / 65536.0)
}

/// The transform an ICC profile asks for; None when it is sRGB already or
/// not a matrix/TRC RGB profile (then the numbers are used as they are).
fn from_icc(icc: &[u8]) -> Option<Transform> {
    if icc.get(16..20)? != b"RGB " {
        return None;
    }
    let count = be32(icc, 128)? as usize;
    let tag = |sig: &[u8; 4]| -> Option<&[u8]> {
        (0..count.min(256)).find_map(|k| {
            let at = 132 + 12 * k;
            if icc.get(at..at + 4)? != sig {
                return None;
            }
            let (off, len) = (be32(icc, at + 4)? as usize, be32(icc, at + 8)? as usize);
            icc.get(off..off.checked_add(len)?)
        })
    };
    let xyz = |sig: &[u8; 4]| -> Option<[f32; 3]> {
        let t = tag(sig)?;
        (t.get(..4)? == b"XYZ ").then_some(())?;
        Some([s15(t, 8)?, s15(t, 12)?, s15(t, 16)?])
    };
    let curve = |sig: &[u8; 4]| -> Option<Curve> {
        let t = tag(sig)?;
        match t.get(..4)? {
            b"curv" => {
                let n = be32(t, 8)? as usize;
                match n {
                    0 => Some(Curve::Gamma(1.0)),
                    1 => Some(Curve::Gamma(
                        f32::from(u16::from_be_bytes(t.get(12..14)?.try_into().ok()?)) / 256.0,
                    )),
                    _ => Some(Curve::Table(
                        (0..n.min(65536))
                            .map(|i| {
                                t.get(12 + 2 * i..14 + 2 * i)
                                    .map(|b| f32::from(u16::from_be_bytes([b[0], b[1]])) / 65535.0)
                            })
                            .collect::<Option<Vec<_>>>()?,
                    )),
                }
            }
            b"para" => {
                let kind = u16::from_be_bytes(t.get(8..10)?.try_into().ok()?);
                let n = [1, 3, 4, 5, 7].get(usize::from(kind))?;
                let mut p = [0.0f32; 7];
                for (i, v) in p.iter_mut().take(*n).enumerate() {
                    *v = s15(t, 12 + 4 * i)?;
                }
                Some(Curve::Param(kind, p))
            }
            _ => None,
        }
    };
    let (r, g, b) = (xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?);
    let primaries = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let curves = [curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?];
    // sRGB itself (within the rounding of s15Fixed16): nothing to do.
    let close = primaries.iter().flatten().zip(SRGB_D50.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.002);
    let srgb_like = (0..=255).step_by(15).all(|i| {
        let x = i as f32 / 255.0;
        let want = if x <= 0.040_45 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
        curves.iter().all(|c| (c.eval(x) - want).abs() < 0.004)
    });
    if close && srgb_like {
        return None;
    }
    Some(Transform::new(curves, primaries))
}

/// What a document's numbers need to become sRGB: its embedded profile, or
/// the space chosen for untagged files. None: they are sRGB already.
pub fn document_transform(icc: Option<&[u8]>, untagged: Untagged) -> Option<Transform> {
    match icc {
        Some(icc) => from_icc(icc),
        None => match untagged {
            Untagged::Srgb => None,
            Untagged::AdobeRgb => Some(Transform::adobe_rgb()),
        },
    }
}

/// A matrix/TRC ICC profile (v2): `primaries` (D50 columns), a tone curve.
fn matrix_profile(name: &str, primaries: [[f32; 3]; 3], curve: impl Fn(f32) -> f32) -> Vec<u8> {
    fn s15f(v: f32) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }
    fn xyz(v: [f32; 3]) -> Vec<u8> {
        let mut t = b"XYZ \0\0\0\0".to_vec();
        for c in v {
            t.extend_from_slice(&s15f(c));
        }
        t
    }
    let desc = {
        let mut ascii = name.as_bytes().to_vec();
        ascii.push(0);
        let mut t = b"desc\0\0\0\0".to_vec();
        t.extend_from_slice(&(ascii.len() as u32).to_be_bytes());
        t.extend_from_slice(&ascii);
        t.extend_from_slice(&[0; 4 + 4 + 2 + 1 + 67]);
        t
    };
    let trc = {
        let mut t = b"curv\0\0\0\0".to_vec();
        t.extend_from_slice(&1024u32.to_be_bytes());
        for i in 0..1024 {
            let v = curve(i as f32 / 1023.0);
            t.extend_from_slice(&((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_be_bytes());
        }
        t
    };
    let cprt = b"text\0\0\0\0No copyright, use freely\0".to_vec();
    let col = |i: usize| [primaries[0][i], primaries[1][i], primaries[2][i]];
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", desc),
        (b"cprt", cprt),
        (b"wtpt", xyz([0.964_2, 1.0, 0.824_9])),
        (b"rXYZ", xyz(col(0))),
        (b"gXYZ", xyz(col(1))),
        (b"bXYZ", xyz(col(2))),
        (b"rTRC", trc.clone()),
        (b"gTRC", trc.clone()),
        (b"bTRC", trc),
    ];
    let mut data = Vec::new();
    let mut table = Vec::new();
    let base = 128 + 4 + 12 * tags.len();
    for (sig, body) in &tags {
        while data.len() % 4 != 0 {
            data.push(0);
        }
        table.extend_from_slice(*sig);
        table.extend_from_slice(&((base + data.len()) as u32).to_be_bytes());
        table.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(body);
    }
    let size = base + data.len();
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(&(size as u32).to_be_bytes());
    out.extend_from_slice(b"none");
    out.extend_from_slice(&[2, 0x10, 0, 0]);
    out.extend_from_slice(b"mntrRGB XYZ ");
    out.extend_from_slice(&[0; 12]); // date
    out.extend_from_slice(b"acsp");
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&[0, 0, 0, 0]); // perceptual intent
    for v in [0.964_2f32, 1.0, 0.824_9] {
        out.extend_from_slice(&s15f(v));
    }
    out.resize(128, 0);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    out.extend_from_slice(&table);
    out.extend_from_slice(&data);
    out
}

/// A small sRGB ICC profile, so Photoshop shows a saved file in sRGB whatever
/// its working space is.
pub fn srgb_profile() -> Vec<u8> {
    matrix_profile("sRGB IEC61966-2.1", SRGB_D50, |x| {
        if x <= 0.040_45 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// Adobe RGB (1998), for documents taken to be in it.
pub fn adobe_rgb_profile() -> Vec<u8> {
    matrix_profile("Adobe RGB (1998)", ADOBE_RGB_D50, |x| x.powf(563.0 / 256.0))
}

/// A document's colour space, as the editor keeps and shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorSpace {
    /// The profile's own name ("Adobe RGB (1998)").
    pub name: String,
    /// The ICC profile, written back into a saved PSD.
    pub icc: Vec<u8>,
    /// Per channel, 256 entries: the document's value as the sRGB-coded
    /// number of the same linear light (what the view filter looks up first).
    pub tables: Vec<Vec<u8>>,
    /// Linear document RGB to linear sRGB, row major (the filter's matrix).
    pub matrix: [f32; 9],
}

fn profile_name(icc: &[u8]) -> String {
    let count = be32(icc, 128).unwrap_or(0) as usize;
    (0..count.min(256))
        .find_map(|k| {
            let at = 132 + 12 * k;
            if icc.get(at..at + 4)? != b"desc" {
                return None;
            }
            let (off, len) = (be32(icc, at + 4)? as usize, be32(icc, at + 8)? as usize);
            let t = icc.get(off..off + len)?;
            match t.get(..4)? {
                b"desc" => {
                    let n = be32(t, 8)? as usize;
                    Some(String::from_utf8_lossy(t.get(12..12 + n)?).trim_end_matches('\0').to_string())
                }
                // v4 "mluc": the first record, UTF-16BE.
                b"mluc" => {
                    let (len, off) = (be32(t, 20)? as usize, be32(t, 24)? as usize);
                    let units: Vec<u16> = t
                        .get(off..off + len)?
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes(*c))
                        .collect();
                    Some(String::from_utf16_lossy(&units))
                }
                _ => None,
            }
        })
        .unwrap_or_else(|| "ICC profile".into())
}

/// The space of a document: its profile, or the one chosen for untagged
/// files. None when it is sRGB (or a profile the editor cannot read).
pub fn color_space(icc: Option<&[u8]>, untagged: Untagged) -> Option<ColorSpace> {
    let generated;
    let icc = match (icc, untagged) {
        (Some(icc), _) => icc,
        (None, Untagged::Srgb) => return None,
        (None, Untagged::AdobeRgb) => {
            generated = adobe_rgb_profile();
            &generated
        }
    };
    let t = from_icc(icc)?;
    let tables = (0..3)
        .map(|c| {
            t.to_linear[c].iter().map(|&v| (srgb_encode(v) * 255.0).round().clamp(0.0, 255.0) as u8).collect()
        })
        .collect();
    let m = t.matrix;
    Some(ColorSpace {
        name: profile_name(icc),
        icc: icc.to_vec(),
        tables,
        matrix: [m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]],
    })
}

/// The picture in sRGB: what the view shows, for a document in `space`.
pub fn image_to_srgb(image: &mut RgbaImage, space: &ColorSpace) {
    if let Some(t) = from_icc(&space.icc) {
        t.image(image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adobe_rgb_greens_become_more_saturated_in_srgb() {
        let t = document_transform(None, Untagged::AdobeRgb).unwrap();
        // White and black stay; a mid green turns greener (out of sRGB's gamut, clipped).
        assert_eq!(t.color([255, 255, 255]), [255, 255, 255]);
        assert_eq!(t.color([0, 0, 0]), [0, 0, 0]);
        let g = t.color([60, 160, 40]);
        assert!(g[0] < 60 && g[1] >= 160, "{g:?}");
        assert!(document_transform(None, Untagged::Srgb).is_none());
    }

    #[test]
    fn our_srgb_profile_reads_back_as_srgb() {
        let icc = srgb_profile();
        assert_eq!(u32::from_be_bytes(icc[..4].try_into().unwrap()) as usize, icc.len());
        assert!(document_transform(Some(&icc), Untagged::AdobeRgb).is_none());
        assert!(color_space(Some(&icc), Untagged::AdobeRgb).is_none());
    }

    #[test]
    fn untagged_adobe_rgb_is_a_space_with_its_name() {
        let space = color_space(None, Untagged::AdobeRgb).unwrap();
        assert_eq!(space.name, "Adobe RGB (1998)");
        assert_eq!(space.tables.len(), 3);
        assert_eq!((space.tables[0][0], space.tables[0][255]), (0, 255));
        // Red of Adobe RGB is redder than sRGB can show: it spills over 1.
        assert!(space.matrix[0] > 1.3);
    }
}
