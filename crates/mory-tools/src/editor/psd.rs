// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/psd/src/{layer,compression,pixels,builder,tagged}.rs
// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/codecs/src/lab.rs
//! PSD and PSB (the large document format) both ways. File order is
//! bottom-to-top. Groups, gradient maps, the simple adjustments, solid and
//! gradient fills and layer masks become the editor's own layers; layer
//! effects are baked into pixels (psd_fx.rs). RGB, Grayscale, CMYK and Lab
//! layers at 8, 16 and 32 bits are read; other documents import their merged
//! preview. Composite blending follows https://www.w3.org/TR/compositing-1/#blending .

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{Rgba, RgbaImage};
use mory_core::{JobContext, MoryResult};
use serde::Serialize;

use super::{
    descriptor::{self, Descriptor},
    grd::Gradient,
    invalid, load_png,
    project::{ProjectLayer, ProjectManifest},
    psd_color, psd_fx, MAX_PIXELS,
};
use crate::imageio::img_err;

const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_PIXELS: u64 = 512_000_000;
const MAX_LAYERS: usize = 256;
static SAVE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PsdNotes {
    /// Layers without pixels or with an unknown blend mode.
    pub skipped: u32,
    /// Pass-through groups whose layers went up a level.
    pub flattened_groups: u32,
    pub used_composite: bool,
    /// Layer effects baked into pixels.
    pub effects_baked: u32,
    /// What the editor cannot show, by Photoshop's names (Curves, Levels, …).
    pub unsupported: Vec<String>,
}

/// Photoshop's layer blend keys and the editor's names for them (every mode
/// but Pass through, which only groups have).
pub(crate) const BLENDS: [(&[u8; 4], &str); 27] = [
    (b"norm", "normal"),
    (b"mul ", "multiply"),
    (b"scrn", "screen"),
    (b"over", "overlay"),
    (b"dark", "darken"),
    (b"lite", "lighten"),
    (b"div ", "color-dodge"),
    (b"idiv", "color-burn"),
    (b"hLit", "hard-light"),
    (b"sLit", "soft-light"),
    (b"diff", "difference"),
    (b"smud", "exclusion"),
    (b"hue ", "hue"),
    (b"sat ", "saturation"),
    (b"colr", "color"),
    (b"lum ", "luminosity"),
    (b"diss", "dissolve"),
    (b"lbrn", "linear-burn"),
    (b"dkCl", "darker-color"),
    (b"lddg", "linear-dodge"),
    (b"lgCl", "lighter-color"),
    (b"vLit", "vivid-light"),
    (b"lLit", "linear-light"),
    (b"pLit", "pin-light"),
    (b"hMix", "hard-mix"),
    (b"fsub", "subtract"),
    (b"fdiv", "divide"),
];

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    /// A PSB: some lengths are 8 bytes and RLE row counts 4.
    psb: bool,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, psb: false }
    }
    fn rest(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }
    fn take(&mut self, count: usize) -> MoryResult<&'a [u8]> {
        let end = self.pos.checked_add(count).ok_or_else(|| invalid("PSD length overflow"))?;
        let bytes = self.data.get(self.pos..end).ok_or_else(|| invalid("truncated PSD section"))?;
        self.pos = end;
        Ok(bytes)
    }
    fn array<const N: usize>(&mut self) -> MoryResult<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("fixed length"))
    }
    fn u8(&mut self) -> MoryResult<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> MoryResult<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }
    fn i16(&mut self) -> MoryResult<i16> {
        Ok(i16::from_be_bytes(self.array()?))
    }
    fn u32(&mut self) -> MoryResult<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }
    fn i32(&mut self) -> MoryResult<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }
    fn u64(&mut self) -> MoryResult<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }
    /// A length that is 8 bytes in a PSB.
    fn len(&mut self) -> MoryResult<usize> {
        if self.psb {
            usize::try_from(self.u64()?).map_err(|_| invalid("PSB length overflow"))
        } else {
            Ok(self.u32()? as usize)
        }
    }
    fn section(&mut self) -> MoryResult<Reader<'a>> {
        let len = self.u32()? as usize;
        Ok(Self { data: self.take(len)?, pos: 0, psb: self.psb })
    }
    fn long_section(&mut self) -> MoryResult<Reader<'a>> {
        let len = self.len()?;
        Ok(Self { data: self.take(len)?, pos: 0, psb: self.psb })
    }
}

#[derive(Clone, Copy)]
struct Header {
    width: u32,
    height: u32,
    channels: usize,
    depth: u16,
    mode: u16,
    psb: bool,
}

fn dimensions(width: u32, height: u32) -> MoryResult<()> {
    if width == 0
        || height == 0
        || width > 30_000
        || height > 30_000
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(invalid("PSD dimensions must be 1..30000 and at most 100 megapixels"));
    }
    Ok(())
}

fn header(r: &mut Reader<'_>) -> MoryResult<Header> {
    if r.take(4)? != b"8BPS" {
        return Err(invalid("not a PSD or PSB file"));
    }
    let psb = match r.u16()? {
        1 => false,
        2 => true,
        _ => return Err(invalid("unknown PSD version")),
    };
    r.take(6)?;
    let channels = r.u16()? as usize;
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = r.u16()?;
    let mode = r.u16()?;
    dimensions(width, height)?;
    if !(1..=56).contains(&channels) || !matches!(depth, 1 | 8 | 16 | 32) {
        return Err(invalid("invalid PSD channel count or depth"));
    }
    Ok(Header { width, height, channels, depth, mode, psb })
}

/// What a layer is beyond its pixels (3.0.7).
enum Special {
    None,
    /// Gradient map adjustment: the gradient, reversed.
    GradientMap(Gradient, bool),
    /// An adjustment the editor has as a filter: its kind and parameters.
    Modifier(&'static str, serde_json::Value),
    /// An adjustment the editor cannot show, by its Photoshop name.
    Unsupported(&'static str),
    Solid([u8; 3]),
    GradientFill {
        gradient: Gradient,
        style: psd_fx::Style,
        angle: f32,
        scale: f32,
        reverse: bool,
        offset: (f32, f32),
    },
}

struct Record<'a> {
    layer: ProjectLayer,
    width: u32,
    height: u32,
    channels: Vec<(i16, usize, &'a [u8])>,
    section: u32,
    unknown_blend: bool,
    /// Clipped to the layer under it (Alt+click between layers in Photoshop).
    clipped: bool,
    mask: Option<LayerMask>,
    special: Special,
    effects: Option<Descriptor>,
    /// A vector mask (`vmsk` / `vsms`), still to rasterise.
    vector: Option<&'a [u8]>,
    /// Fill opacity (`iOpa`): fades the content but not its effects.
    fill: f32,
    /// A group that passes its blending through (Photoshop's default).
    pass: bool,
}

/// The pixel mask of a layer (channel -2): a rectangle in document
/// coordinates and the value everywhere outside it.
#[derive(Clone, Copy)]
struct LayerMask {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    default: u8,
}

/// Tagged blocks whose length is 8 bytes in a PSB.
const LONG_BLOCKS: [&[u8; 4]; 13] = [
    b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2", b"FEid",
    b"FXid", b"PxSD",
];

fn block_len(r: &mut Reader<'_>, key: &[u8; 4]) -> MoryResult<usize> {
    if r.psb && LONG_BLOCKS.contains(&key) {
        usize::try_from(r.u64()?).map_err(|_| invalid("PSD block too large"))
    } else {
        Ok(r.u32()? as usize)
    }
}

fn adjustment(key: &[u8; 4], data: &[u8]) -> Option<Special> {
    let u16_at = |i: usize| data.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let i16_at = |i: usize| data.get(i..i + 2).map(|b| i16::from_be_bytes([b[0], b[1]]));
    Some(match key {
        b"grdm" => match psd_fx::gradient_map(data) {
            Ok((g, reversed)) => Special::GradientMap(g, reversed),
            Err(_) => Special::Unsupported("Gradient Map"),
        },
        b"nvrt" => Special::Modifier("invert", serde_json::json!({})),
        b"post" => Special::Modifier("posterize", serde_json::json!({ "levels": u16_at(0)?.clamp(2, 255) })),
        b"thrs" => Special::Modifier("threshold", serde_json::json!({ "level": u16_at(0)?.clamp(1, 255) })),
        b"brit" => Special::Modifier(
            "brightnessContrast",
            serde_json::json!({
                "brightness": (f64::from(i16_at(0)?) / 150.0).clamp(-1.0, 1.0),
                "contrast": (f64::from(i16_at(2)?) / 100.0).clamp(-1.0, 1.0),
            }),
        ),
        b"hue2" => {
            // version, colorize, pad, colourise h/s/l, master h/s/l, then ranges.
            if data.get(2).copied().unwrap_or(0) != 0 {
                Special::Unsupported("Hue/Saturation (Colorize)")
            } else {
                Special::Modifier(
                    "hueSaturation",
                    serde_json::json!({
                        "hue": i16_at(10)?.clamp(-180, 180),
                        "saturation": (f64::from(i16_at(12)?) / 100.0).clamp(-1.0, 1.0),
                        "lightness": (f64::from(i16_at(14)?) / 100.0).clamp(-1.0, 1.0),
                    }),
                )
            }
        }
        b"levl" => Special::Unsupported("Levels"),
        b"curv" => Special::Unsupported("Curves"),
        b"blnc" => Special::Unsupported("Color Balance"),
        b"selc" => Special::Unsupported("Selective Color"),
        b"mixr" => Special::Unsupported("Channel Mixer"),
        b"phfl" => Special::Unsupported("Photo Filter"),
        b"vibA" => Special::Unsupported("Vibrance"),
        b"expA" => Special::Unsupported("Exposure"),
        b"blwh" => Special::Unsupported("Black & White"),
        b"clrL" => Special::Unsupported("Color Lookup"),
        b"hue " => Special::Unsupported("Hue/Saturation (old)"),
        _ => return None,
    })
}

fn record<'a>(r: &mut Reader<'a>) -> MoryResult<Record<'a>> {
    let y = r.i32()?;
    let x = r.i32()?;
    let bottom = r.i32()?;
    let right = r.i32()?;
    let width =
        u32::try_from(i64::from(right) - i64::from(x)).map_err(|_| invalid("invalid PSD layer rectangle"))?;
    let height = u32::try_from(i64::from(bottom) - i64::from(y))
        .map_err(|_| invalid("invalid PSD layer rectangle"))?;
    let count = r.u16()?;
    if count > 56 {
        return Err(invalid("too many PSD layer channels"));
    }
    let mut channels = Vec::new();
    for _ in 0..count {
        channels.push((r.i16()?, r.len()?, &[][..]));
    }
    if r.take(4)? != b"8BIM" {
        return Err(invalid("invalid PSD blend signature"));
    }
    let key = r.array::<4>()?;
    let pass = &key == b"pass";
    let blend =
        if pass { Some("normal") } else { BLENDS.iter().find(|(k, _)| **k == key).map(|(_, name)| *name) };
    let opacity = f32::from(r.u8()?) / 255.0;
    let clipped = r.u8()? != 0;
    let flags = r.u8()?;
    r.u8()?;
    let mut extra = r.section()?;
    let mask = mask_info(&mut extra.section()?)?;
    extra.section()?; // Blend ranges.
    let len = extra.u8()? as usize;
    let mut name = String::from_utf8_lossy(extra.take(len)?).into_owned();
    extra.take((4 - (len + 1) % 4) % 4)?;
    let mut section = 0;
    let mut group_pass = pass;
    let mut group_blend = None;
    let mut locked = flags & 1 != 0;
    let mut special = Special::None;
    let (mut effects, mut multi_effects) = (None, None);
    let mut vector = None;
    let mut fill = 1.0;
    while extra.rest().len() >= 12 {
        let sig = extra.take(4)?;
        if sig != b"8BIM" && sig != b"8B64" {
            break;
        }
        let key = extra.array::<4>()?;
        let len = block_len(&mut extra, &key)?;
        let data = extra.take(len)?;
        let mut block = Reader { data, pos: 0, psb: extra.psb };
        match &key {
            b"luni" => {
                let chars = block.u32()? as usize;
                if chars > 4096 {
                    return Err(invalid("PSD layer name exceeds 4096 characters"));
                }
                let units = (0..chars).map(|_| block.u16()).collect::<MoryResult<Vec<_>>>()?;
                name = String::from_utf16_lossy(&units);
                while name.ends_with('\0') {
                    name.pop();
                }
            }
            b"lsct" | b"lsdk" => {
                section = block.u32()?;
                if block.rest().len() >= 8 && block.take(4)? == b"8BIM" {
                    let k = block.array::<4>()?;
                    group_pass = &k == b"pass";
                    group_blend = BLENDS.iter().find(|(b, _)| **b == k).map(|(_, n)| *n);
                }
            }
            b"lspf" => {
                locked |= block.u32()? != 0;
            }
            b"iOpa" => fill = f32::from(block.u8()?) / 255.0,
            b"lfx2" => effects = descriptor::effects(data).ok(),
            b"lmfx" => multi_effects = descriptor::effects(data).ok(),
            b"vmsk" | b"vsms" => vector = Some(data),
            b"SoCo" => {
                if let Some(c) =
                    descriptor::versioned(data).ok().and_then(|d| d.object("Clr ").and_then(descriptor::rgb))
                {
                    special = Special::Solid(c);
                }
            }
            b"GdFl" => {
                special = match descriptor::versioned(data) {
                    Ok(d) => match d.object("Grad").and_then(descriptor::gradient_of) {
                        Some(g) => Special::GradientFill {
                            gradient: g.gradient,
                            style: psd_fx::Style::from_ps(d.enumerated("Type")),
                            angle: d.number("Angl").unwrap_or(90.0) as f32,
                            scale: d.number("Scl ").unwrap_or(100.0) as f32,
                            reverse: d.flag("Rvrs").unwrap_or(false),
                            offset: d.object("Ofst").map_or((0.0, 0.0), |o| {
                                (
                                    o.number("Hrzn").unwrap_or(0.0) as f32,
                                    o.number("Vrtc").unwrap_or(0.0) as f32,
                                )
                            }),
                        },
                        None => Special::Unsupported("Gradient Fill (noise)"),
                    },
                    Err(_) => Special::Unsupported("Gradient Fill"),
                };
            }
            b"CgEd" => {
                // Brightness/Contrast in its descriptor form: wins over the legacy `brit`.
                if let Ok(d) = descriptor::versioned(data) {
                    special = Special::Modifier(
                        "brightnessContrast",
                        serde_json::json!({
                            "brightness": (d.number("Brgh").unwrap_or(0.0) / 150.0).clamp(-1.0, 1.0),
                            "contrast": (d.number("Cntr").unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0),
                        }),
                    );
                }
            }
            other => {
                if matches!(special, Special::None) {
                    if let Some(s) = adjustment(other, data) {
                        special = s;
                    }
                }
            }
        }
        // Photoshop and third-party writers use both two- and four-byte padding.
        let padding = (0..=3).find(|&n| {
            n == extra.rest().len()
                || extra.rest().get(n..n + 4).is_some_and(|s| s == b"8BIM" || s == b"8B64")
        });
        if let Some(n) = padding {
            extra.take(n)?;
        }
    }
    let blend = if section == 1 || section == 2 { group_blend.or(blend) } else { blend };
    Ok(Record {
        layer: ProjectLayer {
            name,
            visible: flags & 2 == 0,
            opacity,
            blend: blend.unwrap_or("normal").into(),
            x,
            y,
            locked,
            file: String::new(),
            kind: "raster".into(),
            params: serde_json::Value::Null,
            children: vec![],
            mask: None,
        },
        width,
        height,
        channels,
        section,
        unknown_blend: blend.is_none(),
        clipped,
        mask,
        special,
        effects: multi_effects.or(effects).filter(|d| psd_fx::effect_count(d) > 0),
        vector,
        fill,
        pass: group_pass,
    })
}

/// The layer mask data block; None when there is none or it is turned off.
fn mask_info(r: &mut Reader<'_>) -> MoryResult<Option<LayerMask>> {
    if r.rest().len() < 18 {
        return Ok(None);
    }
    let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let default = r.u8()?;
    let flags = r.u8()?;
    let (Ok(width), Ok(height)) = (
        u32::try_from(i64::from(right) - i64::from(left)),
        u32::try_from(i64::from(bottom) - i64::from(top)),
    ) else {
        return Ok(None);
    };
    // Bit 1: the mask is turned off.
    if flags & 2 != 0 {
        return Ok(None);
    }
    Ok(Some(LayerMask { x: left, y: top, width, height, default }))
}

/// Rows `rows` and columns `cols` of one plane of `width` x `height` at
/// `depth` bits, as bytes: a layer far bigger than the canvas is decoded only
/// where it can be seen. 16-bit samples keep their high byte, 32-bit ones
/// (linear floats) are clamped and, for colour, put back into sRGB.
#[allow(clippy::too_many_arguments)]
fn decode_plane_part(
    data: &[u8],
    width: u32,
    height: u32,
    rows: Range<usize>,
    cols: Range<usize>,
    depth: u16,
    psb: bool,
    srgb: bool,
    ctx: &JobContext,
) -> MoryResult<Vec<u8>> {
    let (w, h) = (width as usize, height as usize);
    let mut out = Vec::new();
    out.try_reserve_exact(rows.len() * cols.len())
        .map_err(|_| invalid("not enough memory for PSD channels"))?;
    let mut r = Reader::new(data);
    let compression = r.u16()?;
    if depth == 8 && compression <= 1 {
        if compression == 0 {
            r.take(rows.start * w)?;
            for _ in rows {
                ctx.check()?;
                out.extend_from_slice(&r.take(w)?[cols.clone()]);
            }
        } else {
            let lengths = (0..h)
                .map(|_| if psb { r.u32().map(|v| v as usize) } else { r.u16().map(usize::from) })
                .collect::<MoryResult<Vec<_>>>()?;
            let mut row = Vec::with_capacity(w);
            for (i, len) in lengths.into_iter().enumerate() {
                let packed = r.take(len)?;
                if !rows.contains(&i) {
                    continue;
                }
                ctx.check()?;
                row.clear();
                unpack(packed, w, &mut row)?;
                out.extend_from_slice(&row[cols.clone()]);
            }
        }
        return Ok(out);
    }
    let all = decode_planes(data, width, height, depth, 1, psb, ctx)?;
    let bytes = usize::from(depth / 8).max(1);
    for y in rows {
        ctx.check()?;
        for x in cols.clone() {
            let i = (y * w + x) * bytes;
            out.push(match depth {
                16 => all[i],
                32 => {
                    let v = f32::from_be_bytes(all[i..i + 4].try_into().expect("sample")).clamp(0.0, 1.0);
                    let v = if srgb {
                        if v <= 0.003_130_8 {
                            v * 12.92
                        } else {
                            1.055 * v.powf(1.0 / 2.4) - 0.055
                        }
                    } else {
                        v
                    };
                    byte(v)
                }
                // 1-bit planes: set bits are black.
                1 => {
                    if (all[y * w.div_ceil(8) + x / 8] >> (7 - x % 8)) & 1 == 1 {
                        0
                    } else {
                        255
                    }
                }
                _ => all[i],
            });
        }
    }
    Ok(out)
}

/// The part of `0..len` (placed at `at`) that falls inside `lo..hi`.
fn overlap(at: i64, len: u32, lo: i64, hi: i64) -> Range<usize> {
    let a = (lo - at).clamp(0, i64::from(len)) as usize;
    let b = (hi - at).clamp(0, i64::from(len)) as usize;
    a..b.max(a)
}

fn unpack(src: &[u8], expected: usize, out: &mut Vec<u8>) -> MoryResult<()> {
    let target = out.len().checked_add(expected).ok_or_else(|| invalid("PackBits size overflow"))?;
    let mut r = Reader::new(src);
    while out.len() < target {
        let code = r.u8()? as i8;
        if code >= 0 {
            let len = code as usize + 1;
            if len > target - out.len() {
                return Err(invalid("PackBits literal exceeds row"));
            }
            out.extend_from_slice(r.take(len)?);
        } else if code != -128 {
            let len = (1 - i16::from(code)) as usize;
            if len > target - out.len() {
                return Err(invalid("PackBits repeat exceeds row"));
            }
            out.resize(out.len() + len, r.u8()?);
        }
    }
    Ok(())
}

fn pack(src: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < src.len() {
        let mut run = 1;
        while i + run < src.len() && run < 128 && src[i + run] == src[i] {
            run += 1;
        }
        if run >= 2 {
            out.extend_from_slice(&[(1i16 - run as i16) as u8, src[i]]);
            i += run;
        } else {
            let start = i;
            while i < src.len() && i - start < 128 {
                if i + 2 < src.len() && src[i] == src[i + 1] && src[i] == src[i + 2] {
                    break;
                }
                i += 1;
            }
            out.push((i - start - 1) as u8);
            out.extend_from_slice(&src[start..i]);
        }
    }
}

fn decode_planes(
    data: &[u8],
    width: u32,
    height: u32,
    depth: u16,
    planes: usize,
    psb: bool,
    ctx: &JobContext,
) -> MoryResult<Vec<u8>> {
    let row_bytes = (width as usize * depth as usize).div_ceil(8);
    let rows = height as usize * planes;
    let expected = rows
        .checked_mul(row_bytes)
        .filter(|&n| n as u64 <= MAX_FILE)
        .ok_or_else(|| invalid("PSD decoded channels exceed 2 GiB"))?;
    let mut r = Reader::new(data);
    let compression = r.u16()?;
    ctx.check()?;
    let mut out = match compression {
        0 => r.take(expected)?.to_vec(),
        1 => {
            let lengths = (0..rows)
                .map(|_| if psb { r.u32().map(|v| v as usize) } else { r.u16().map(usize::from) })
                .collect::<MoryResult<Vec<_>>>()?;
            let mut out = Vec::new();
            out.try_reserve_exact(expected).map_err(|_| invalid("not enough memory for PSD channels"))?;
            for len in lengths {
                ctx.check()?;
                unpack(r.take(len)?, row_bytes, &mut out)?;
            }
            out
        }
        2 | 3 => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(r.rest(), expected)
            .map_err(|_| invalid("invalid or oversized PSD ZIP channel"))?,
        _ => return Err(invalid("unsupported PSD channel compression")),
    };
    if out.len() != expected {
        return Err(invalid("PSD channel size mismatch"));
    }
    if compression == 3 {
        let mut scratch = vec![0; row_bytes];
        for row in out.chunks_exact_mut(row_bytes) {
            ctx.check()?;
            match depth {
                1 | 8 => {
                    for i in 1..row.len() {
                        row[i] = row[i].wrapping_add(row[i - 1]);
                    }
                }
                16 => {
                    for i in 1..width as usize {
                        let a = u16::from_be_bytes([row[2 * i], row[2 * i + 1]]);
                        let b = u16::from_be_bytes([row[2 * i - 2], row[2 * i - 1]]);
                        row[2 * i..2 * i + 2].copy_from_slice(&a.wrapping_add(b).to_be_bytes());
                    }
                }
                32 => {
                    for i in 1..row.len() {
                        row[i] = row[i].wrapping_add(row[i - 1]);
                    }
                    scratch.copy_from_slice(row);
                    for i in 0..width as usize {
                        for c in 0..4 {
                            row[4 * i + c] = scratch[c * width as usize + i];
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    ctx.check()?;
    Ok(out)
}

/// Colour channels a document mode stores per pixel.
fn color_channels(mode: u16) -> Option<usize> {
    match mode {
        1 => Some(1),
        3 | 9 => Some(3),
        4 => Some(4),
        _ => None,
    }
}

/// A layer's pixels and where they go, its masks baked into the alpha. A
/// layer too big for the editor keeps only the part over the canvas.
fn layer_pixels(
    record: &Record<'_>,
    h: Header,
    ctx: &JobContext,
) -> MoryResult<Option<(RgbaImage, i32, i32)>> {
    let Some(colors) = color_channels(h.mode) else { return Ok(None) };
    if record.width == 0
        || record.height == 0
        || (0..colors as i16).any(|id| !record.channels.iter().any(|(c, n, _)| *c == id && *n > 2))
    {
        return Ok(None);
    }
    let (lx, ly) = (i64::from(record.layer.x), i64::from(record.layer.y));
    let (mut cols, mut rows) = (0..record.width as usize, 0..record.height as usize);
    if dimensions(record.width, record.height).is_err() {
        cols = overlap(lx, record.width, 0, i64::from(h.width));
        rows = overlap(ly, record.height, 0, i64::from(h.height));
        if cols.is_empty() || rows.is_empty() {
            return Ok(None);
        }
    }
    let (w, ht) = (cols.len() as u32, rows.len() as u32);
    dimensions(w, ht)?;
    let (x, y) = (lx + cols.start as i64, ly + rows.start as i64);
    let n = (w * ht) as usize;
    let mut planes: Vec<Vec<u8>> = vec![Vec::new(); colors];
    let mut alpha = vec![255u8; n];
    for (id, _, data) in &record.channels {
        let target = match *id {
            -1 => None,
            c if c >= 0 && (c as usize) < colors => Some(c as usize),
            _ => continue,
        };
        let srgb = target.is_some() && h.mode == 3;
        let decoded = decode_plane_part(
            data,
            record.width,
            record.height,
            rows.clone(),
            cols.clone(),
            h.depth,
            h.psb,
            srgb,
            ctx,
        )?;
        match target {
            Some(c) => planes[c] = decoded,
            None => alpha = decoded,
        }
    }
    let mut out = RgbaImage::new(w, ht);
    for (i, p) in out.pixels_mut().enumerate() {
        let get = |c: usize| f32::from(planes[c][i]) / 255.0;
        let rgb = match h.mode {
            1 => [get(0); 3],
            4 => [get(0) * get(3), get(1) * get(3), get(2) * get(3)],
            9 => lab_rgb([get(0), get(1), get(2)]),
            _ => {
                p.0 = [planes[0][i], planes[1][i], planes[2][i], alpha[i]];
                continue;
            }
        };
        p.0 = [byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), alpha[i]];
    }
    let mask_data = record.channels.iter().find(|(c, n, _)| *c == -2 && *n > 2);
    if let (Some(mask), Some((_, _, data))) = (record.mask, mask_data) {
        // Only the part of the mask under the layer is decoded.
        let (mx0, my0) = (i64::from(mask.x), i64::from(mask.y));
        let mc = overlap(mx0, mask.width, x, x + i64::from(w));
        let mr = overlap(my0, mask.height, y, y + i64::from(ht));
        let plane = if mc.is_empty() || mr.is_empty() {
            Vec::new()
        } else {
            decode_plane_part(
                data,
                mask.width,
                mask.height,
                mr.clone(),
                mc.clone(),
                h.depth,
                h.psb,
                false,
                ctx,
            )?
        };
        for (py, row) in out.rows_mut().enumerate() {
            ctx.check()?;
            let my = y + py as i64 - my0;
            for (px, p) in row.enumerate() {
                let mx = x + px as i64 - mx0;
                let inside = my >= mr.start as i64
                    && my < mr.end as i64
                    && mx >= mc.start as i64
                    && mx < mc.end as i64;
                let v = if inside {
                    plane[(my as usize - mr.start) * mc.len() + mx as usize - mc.start]
                } else {
                    mask.default
                };
                p[3] = mul(p[3], v);
            }
        }
    }
    Ok(Some((out, x as i32, y as i32)))
}

/// A layer's own mask (channel -2) times its vector mask, as alpha over the
/// whole document; None when it has neither.
fn document_mask(record: &Record<'_>, h: Header, ctx: &JobContext) -> MoryResult<Option<Vec<u8>>> {
    let (w, ht) = (h.width as usize, h.height as usize);
    let mut out: Option<Vec<u8>> = None;
    let mask_data = record.channels.iter().find(|(c, n, _)| *c == -2 && *n > 2);
    if let Some(mask) = record.mask {
        let (mx0, my0) = (i64::from(mask.x), i64::from(mask.y));
        let mc = overlap(mx0, mask.width, 0, i64::from(h.width));
        let mr = overlap(my0, mask.height, 0, i64::from(h.height));
        let plane = match mask_data {
            Some((_, _, data)) if !mc.is_empty() && !mr.is_empty() => decode_plane_part(
                data,
                mask.width,
                mask.height,
                mr.clone(),
                mc.clone(),
                h.depth,
                h.psb,
                false,
                ctx,
            )?,
            _ => Vec::new(),
        };
        let mut m = vec![mask.default; w * ht];
        if !plane.is_empty() {
            for (row, y) in mr.clone().enumerate() {
                let dy = (my0 + y as i64) as usize;
                let dx = (mx0 + mc.start as i64) as usize;
                m[dy * w + dx..dy * w + dx + mc.len()]
                    .copy_from_slice(&plane[row * mc.len()..(row + 1) * mc.len()]);
            }
        }
        out = Some(m);
    }
    if let Some(data) = record.vector {
        if let Some(v) = psd_fx::vector_mask(data, (h.width, h.height), ctx)? {
            out = Some(match out {
                Some(m) => m.iter().zip(&v).map(|(&a, &b)| mul(a, b)).collect(),
                None => v,
            });
        }
    }
    Ok(out)
}

/// Multiplies a document mask into a layer's alpha.
fn mask_alpha(image: &mut RgbaImage, at: (i32, i32), mask: &[u8], doc: (u32, u32)) {
    for (px, py, p) in image.enumerate_pixels_mut() {
        let (x, y) = (i64::from(at.0) + i64::from(px), i64::from(at.1) + i64::from(py));
        let v = if x >= 0 && y >= 0 && x < i64::from(doc.0) && y < i64::from(doc.1) {
            mask[y as usize * doc.0 as usize + x as usize]
        } else {
            0
        };
        p[3] = mul(p[3], v);
    }
}

fn mul(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 127) / 255) as u8
}

/// Clipping baked in: the layer keeps its alpha only where the base under it has some.
fn clip_to(image: &mut RgbaImage, at: (i32, i32), base: &RgbaImage, base_at: (i32, i32)) {
    for (px, py, p) in image.enumerate_pixels_mut() {
        let bx = i64::from(at.0) + i64::from(px) - i64::from(base_at.0);
        let by = i64::from(at.1) + i64::from(py) - i64::from(base_at.1);
        let inside = bx >= 0 && by >= 0 && bx < i64::from(base.width()) && by < i64::from(base.height());
        let a = if inside { base.get_pixel(bx as u32, by as u32)[3] } else { 0 };
        p[3] = mul(p[3], a);
    }
}

fn lab_rgb(n: [f32; 3]) -> [f32; 3] {
    let fy = (n[0] * 100.0 + 16.0) / 116.0;
    let fx = fy + (n[1] * 255.0 - 128.0) / 500.0;
    let fz = fy - (n[2] * 255.0 - 128.0) / 200.0;
    let inv =
        |t: f32| if t > 6.0 / 29.0 { t.powi(3) } else { 3.0 * (6.0f32 / 29.0).powi(2) * (t - 4.0 / 29.0) };
    let xyz = [inv(fx) * 0.964_22, inv(fy), inv(fz) * 0.825_21];
    [
        [3.133_856, -1.616_867, -0.490_615],
        [-0.978_768, 1.916_142, 0.033_454],
        [0.071_945, -0.228_991, 1.405_243],
    ]
    .map(|r| {
        let v = (r[0] * xyz[0] + r[1] * xyz[1] + r[2] * xyz[2]).clamp(0.0, 1.0);
        if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    })
}

fn composite_pixels(
    h: Header,
    palette: &[u8],
    data: &[u8],
    has_alpha: bool,
    ctx: &JobContext,
) -> MoryResult<RgbaImage> {
    let color_channels = match h.mode {
        0..=2 | 8 => 1,
        3 | 9 => 3,
        4 => 4,
        _ => return Err(invalid("unsupported PSD composite color mode")),
    };
    if h.channels < color_channels {
        return Err(invalid("PSD has too few color channels"));
    }
    if h.mode == 2 && palette.len() < 768 {
        return Err(invalid("PSD indexed palette is missing"));
    }
    let bytes = decode_planes(data, h.width, h.height, h.depth, h.channels, h.psb, ctx)?;
    let row_bytes = (h.width as usize * h.depth as usize).div_ceil(8);
    let plane_bytes = row_bytes * h.height as usize;
    let sample = |channel: usize, x: usize, y: usize| -> f32 {
        let row = channel * plane_bytes + y * row_bytes;
        match h.depth {
            1 => 1.0 - f32::from((bytes[row + x / 8] >> (7 - x % 8)) & 1),
            8 => f32::from(bytes[row + x]) / 255.0,
            16 => f32::from(u16::from_be_bytes([bytes[row + 2 * x], bytes[row + 2 * x + 1]])) / 65535.0,
            32 => f32::from_be_bytes(bytes[row + 4 * x..row + 4 * x + 4].try_into().expect("sample"))
                .clamp(0.0, 1.0),
            _ => unreachable!(),
        }
    };
    let mut out = RgbaImage::new(h.width, h.height);
    for (y, row) in out.rows_mut().enumerate() {
        ctx.check()?;
        for (x, p) in row.enumerate() {
            let alpha =
                if has_alpha && h.channels > color_channels { sample(color_channels, x, y) } else { 1.0 };
            let get = |c| sample(c, x, y);
            let mut rgb = match h.mode {
                3 => [get(0), get(1), get(2)],
                4 => [get(0) * get(3), get(1) * get(3), get(2) * get(3)],
                9 => lab_rgb([get(0), get(1), get(2)]),
                2 => {
                    let index = (get(0) * 255.0).round() as usize;
                    [0, 1, 2].map(|c| f32::from(palette[c * 256 + index]) / 255.0)
                }
                _ => [get(0); 3],
            };
            // RGB merged channels in PSD are matted against white, unlike layer channels.
            if h.mode == 3 && alpha > 0.0 && alpha < 1.0 {
                rgb = rgb.map(|c| (c + alpha - 1.0) / alpha);
            }
            *p = Rgba([byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), byte(alpha)]);
        }
    }
    Ok(out)
}

/// One image resource by id.
fn resource(resources: &[u8], want: u16) -> Option<&[u8]> {
    let mut r = Reader::new(resources);
    while r.rest().len() >= 12 {
        if r.take(4).ok()? != b"8BIM" {
            return None;
        }
        let id = r.u16().ok()?;
        let name_len = usize::from(r.u8().ok()?);
        r.take((name_len + 1) % 2 + name_len).ok()?;
        let size = r.u32().ok()? as usize;
        let data = r.take(size).ok()?;
        if size % 2 == 1 {
            r.take(1).ok()?;
        }
        if id == want {
            return Some(data);
        }
    }
    None
}

/// Photoshop's global light angle (image resource 1037), for effects that use it.
fn global_angle(resources: &[u8]) -> Option<f32> {
    let data = resource(resources, 1037)?;
    Some(i32::from_be_bytes(data.get(..4)?.try_into().ok()?) as f32)
}

/// The layer records of a layer info structure (count, records, channel data).
fn layer_info<'a>(
    info: &mut Reader<'a>,
    merged_alpha: &mut bool,
    ctx: &JobContext,
) -> MoryResult<Vec<Record<'a>>> {
    let mut records = Vec::new();
    if info.rest().is_empty() {
        return Ok(records);
    }
    let count = info.i16()?;
    *merged_alpha |= count < 0;
    if count.unsigned_abs() as usize > MAX_LAYERS * 4 {
        return Err(invalid("too many PSD layer records"));
    }
    for _ in 0..count.unsigned_abs() {
        ctx.check()?;
        records.push(record(info)?);
    }
    for rec in &mut records {
        for (_, len, data) in &mut rec.channels {
            *data = info.take(*len)?;
        }
    }
    Ok(records)
}

/// A layer on its way into the editor's project.
struct Node {
    layer: ProjectLayer,
    content: Content,
    /// Alpha over the whole document.
    mask: Option<Vec<u8>>,
}

enum Content {
    Pixels(RgbaImage),
    /// Adjustments and generated fills: their pixels are drawn by the editor.
    Empty,
    Group(Vec<Node>),
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn count_nodes(nodes: &[Node]) -> usize {
    nodes.iter().map(|n| 1 + if let Content::Group(c) = &n.content { count_nodes(c) } else { 0 }).sum()
}

/// Whether a pass-through group has to give its layers to its parent to look
/// right: the editor's groups are isolated, so an adjustment or a blend mode
/// inside would only see the group's own layers.
fn needs_pass_through(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| {
        n.layer.blend != "normal"
            || matches!(n.layer.kind.as_str(), "gradientMap" | "modifier")
            || matches!(&n.content, Content::Group(c) if needs_pass_through(c))
    })
}

/// A group's visibility, opacity and mask handed down to one of its layers.
fn inherit(node: &mut Node, visible: bool, opacity: f32, mask: Option<&[u8]>, doc: (u32, u32)) {
    node.layer.visible &= visible;
    node.layer.opacity *= opacity;
    if let Some(m) = mask {
        match &mut node.content {
            Content::Pixels(image) if node.layer.kind == "raster" => {
                mask_alpha(image, (node.layer.x, node.layer.y), m, doc);
            }
            Content::Group(_) | Content::Pixels(_) | Content::Empty => {
                node.mask = Some(match node.mask.take() {
                    Some(own) => own.iter().zip(m).map(|(&a, &b)| mul(a, b)).collect(),
                    None => m.to_vec(),
                });
            }
        }
    }
}

struct Build<'n> {
    h: Header,
    angle: f32,
    notes: &'n mut PsdNotes,
    pixels: u64,
}

impl Build<'_> {
    fn count(&mut self, image: &RgbaImage) -> MoryResult<()> {
        self.pixels += u64::from(image.width()) * u64::from(image.height());
        if self.pixels > MAX_TOTAL_PIXELS {
            return Err(invalid("PSD exceeds 512 megapixels across layers"));
        }
        Ok(())
    }

    fn doc(&self) -> (u32, u32) {
        (self.h.width, self.h.height)
    }

    fn unsupported(&mut self, what: &str) {
        if !self.notes.unsupported.iter().any(|u| u == what) {
            self.notes.unsupported.push(what.to_string());
        }
    }

    /// Effects baked into pixels; fill opacity goes in with them.
    fn bake(
        &mut self,
        rec: &Record<'_>,
        image: RgbaImage,
        at: (i32, i32),
        ctx: &JobContext,
    ) -> MoryResult<(RgbaImage, i32, i32, f32)> {
        let Some(fx) = &rec.effects else { return Ok((image, at.0, at.1, rec.fill)) };
        let (baked, origin, done) = psd_fx::bake(&image, at, fx, self.doc(), self.angle, rec.fill, ctx)?;
        self.notes.effects_baked += done.applied;
        if done.unsupported > 0 {
            self.unsupported("Bevel / Satin / Pattern Overlay");
        }
        Ok((baked, origin.0, origin.1, 1.0))
    }

    /// One record as a node with its effects: baked into it, or (when they
    /// must blend on their own) as layers under and over it, bottom first.
    #[allow(clippy::type_complexity)]
    fn layer(
        &mut self,
        rec: Record<'_>,
        ctx: &JobContext,
    ) -> MoryResult<Option<(Node, Vec<Node>, Vec<Node>)>> {
        if rec.unknown_blend {
            self.notes.skipped += 1;
        }
        let doc = self.doc();
        let mut layer = rec.layer.clone();
        let full =
            |color: [u8; 3]| RgbaImage::from_pixel(doc.0, doc.1, Rgba([color[0], color[1], color[2], 255]));
        let solid = match &rec.special {
            Special::Solid(c) => Some(full(*c)),
            Special::GradientFill { gradient, style, angle, scale, reverse, offset }
                if rec.effects.is_some() =>
            {
                Some(psd_fx::render_gradient(gradient, *style, -*angle, *scale, *reverse, doc, *offset))
            }
            _ => None,
        };
        match &rec.special {
            Special::Unsupported(name) => {
                self.unsupported(name);
                return Ok(None);
            }
            Special::GradientMap(g, reversed) => {
                layer.kind = "gradientMap".into();
                layer.params = serde_json::json!({
                    "gradient": g,
                    "style": "linear",
                    "params": { "angle": 0, "scale": 100, "reverse": reversed },
                });
                layer.opacity *= rec.fill;
                return Ok(Some((
                    Node { layer, content: Content::Empty, mask: document_mask(&rec, self.h, ctx)? },
                    Vec::new(),
                    Vec::new(),
                )));
            }
            Special::Modifier(kind, params) => {
                layer.kind = "modifier".into();
                layer.params = serde_json::json!({ "filterKind": kind, "filterParams": params });
                layer.opacity *= rec.fill;
                return Ok(Some((
                    Node { layer, content: Content::Empty, mask: document_mask(&rec, self.h, ctx)? },
                    Vec::new(),
                    Vec::new(),
                )));
            }
            Special::GradientFill { gradient, style, angle, scale, reverse, offset }
                if rec.effects.is_none() =>
            {
                layer.kind = "gradient".into();
                layer.params = serde_json::json!({
                    "gradient": gradient,
                    "style": style.name(),
                    "params": {
                        "angle": -angle,
                        "scale": scale,
                        "reverse": reverse,
                        "center": {
                            "x": (doc.0 as f32 - 1.0) / 2.0 + offset.0 / 100.0 * doc.0 as f32,
                            "y": (doc.1 as f32 - 1.0) / 2.0 + offset.1 / 100.0 * doc.1 as f32,
                        },
                    },
                });
                layer.opacity *= rec.fill;
                (layer.x, layer.y) = (0, 0);
                return Ok(Some((
                    Node { layer, content: Content::Empty, mask: document_mask(&rec, self.h, ctx)? },
                    Vec::new(),
                    Vec::new(),
                )));
            }
            Special::Solid(c) if rec.effects.is_none() => {
                layer.kind = "fill".into();
                layer.params = serde_json::json!({ "fillColor": hex(*c) });
                layer.opacity *= rec.fill;
                (layer.x, layer.y) = (0, 0);
                let image = full(*c);
                self.count(&image)?;
                return Ok(Some((
                    Node { layer, content: Content::Pixels(image), mask: document_mask(&rec, self.h, ctx)? },
                    Vec::new(),
                    Vec::new(),
                )));
            }
            _ => {}
        }
        // Pixels: the layer's own, or a fill with effects drawn out to bake them.
        let decoded = match solid {
            Some(mut image) => {
                if let Some(m) = document_mask(&rec, self.h, ctx)? {
                    mask_alpha(&mut image, (0, 0), &m, doc);
                }
                Some((image, 0, 0))
            }
            None => {
                let decoded = layer_pixels(&rec, self.h, ctx)?;
                match (decoded, rec.vector) {
                    (Some((mut image, x, y)), Some(data)) => {
                        if let Some(v) = psd_fx::vector_mask(data, doc, ctx)? {
                            mask_alpha(&mut image, (x, y), &v, doc);
                        }
                        Some((image, x, y))
                    }
                    (d, _) => d,
                }
            }
        };
        let Some((image, x, y)) = decoded else {
            self.notes.skipped += 1;
            return Ok(None);
        };
        let split = rec.effects.as_ref().is_some_and(|fx| psd_fx::needs_parts(fx, &rec.layer.blend));
        if split {
            let fx = rec.effects.as_ref().expect("effects");
            let (below, above, done) = psd_fx::parts(&image, (x, y), fx, doc, self.angle, ctx)?;
            self.notes.effects_baked += done.applied;
            if done.unsupported > 0 {
                self.unsupported("Bevel / Satin / Pattern Overlay");
            }
            let mut make = |p: psd_fx::Part| -> MoryResult<Node> {
                self.count(&p.image)?;
                let mut l = rec.layer.clone();
                l.name = format!("{} · {}", rec.layer.name.trim(), p.name);
                l.blend = p.blend.into();
                l.opacity = rec.layer.opacity * p.opacity;
                l.kind = "raster".into();
                (l.x, l.y) = p.at;
                Ok(Node { layer: l, content: Content::Pixels(p.image), mask: None })
            };
            let below = below.into_iter().map(&mut make).collect::<MoryResult<Vec<_>>>()?;
            let above = above.into_iter().map(&mut make).collect::<MoryResult<Vec<_>>>()?;
            self.count(&image)?;
            layer.kind = "raster".into();
            layer.opacity *= rec.fill;
            (layer.x, layer.y) = (x, y);
            return Ok(Some((Node { layer, content: Content::Pixels(image), mask: None }, below, above)));
        }
        let (image, x, y, fill) = self.bake(&rec, image, (x, y), ctx)?;
        self.count(&image)?;
        layer.kind = "raster".into();
        layer.opacity *= fill;
        (layer.x, layer.y) = (x, y);
        Ok(Some((Node { layer, content: Content::Pixels(image), mask: None }, Vec::new(), Vec::new())))
    }
}

/// The records (bottom first) as a tree of nodes.
fn build(records: Vec<Record<'_>>, b: &mut Build<'_>, ctx: &JobContext) -> MoryResult<Vec<Node>> {
    struct Level {
        nodes: Vec<Node>,
        /// The layer clipped layers are cut by: the last unclipped one.
        base: Option<usize>,
    }
    let mut stack = vec![Level { nodes: Vec::new(), base: None }];
    let count = records.len().max(1);
    for (i, rec) in records.into_iter().enumerate() {
        ctx.check()?;
        ctx.progress(0.05 + 0.8 * i as f32 / count as f32);
        match rec.section {
            3 => {
                stack.push(Level { nodes: Vec::new(), base: None });
                continue;
            }
            1 | 2 => {
                let children = if stack.len() > 1 { stack.pop().expect("level").nodes } else { Vec::new() };
                let mask = document_mask(&rec, b.h, ctx)?;
                if rec.effects.is_some() {
                    b.unsupported("Group layer styles");
                }
                let mut layer = rec.layer;
                layer.kind = "group".into();
                layer.opacity *= rec.fill;
                let level = stack.last_mut().expect("root");
                level.base = None;
                if rec.pass && needs_pass_through(&children) {
                    // Its layers go up a level so their blending reaches what is below.
                    b.notes.flattened_groups += 1;
                    for mut child in children {
                        inherit(
                            &mut child,
                            layer.visible,
                            layer.opacity,
                            mask.as_deref(),
                            (b.h.width, b.h.height),
                        );
                        level.nodes.push(child);
                    }
                } else {
                    if rec.pass {
                        layer.blend = "normal".into();
                    }
                    (layer.x, layer.y) = (0, 0);
                    level.nodes.push(Node { layer, content: Content::Group(children), mask });
                }
                continue;
            }
            _ => {}
        }
        let level = stack.last_mut().expect("level");
        let base = if rec.clipped { level.base } else { None };
        if let Some(bi) = base {
            // Clipped: an adjustment changes only the base; a layer is cut by it.
            let (base_visible, base_at) =
                (level.nodes[bi].layer.visible, (level.nodes[bi].layer.x, level.nodes[bi].layer.y));
            let adjust = match &rec.special {
                Special::GradientMap(g, r) => Some(psd_fx::Adjustment::GradientMap(g.clone(), *r)),
                Special::Modifier("invert", _) => Some(psd_fx::Adjustment::Invert),
                Special::Modifier("posterize", p) => {
                    Some(psd_fx::Adjustment::Posterize(p["levels"].as_u64().unwrap_or(4) as u16))
                }
                Special::Modifier("threshold", p) => {
                    Some(psd_fx::Adjustment::Threshold(p["level"].as_u64().unwrap_or(128) as u16))
                }
                _ => None,
            };
            if let Some(adj) = adjust {
                if rec.layer.visible {
                    let mask = document_mask(&rec, b.h, ctx)?;
                    let (w, _) = (b.h.width, b.h.height);
                    let amount = rec.layer.opacity * rec.fill;
                    if let Content::Pixels(image) = &mut level.nodes[bi].content {
                        let at = |x: i64, y: i64| -> f32 {
                            match &mask {
                                Some(m)
                                    if x >= 0
                                        && y >= 0
                                        && (x as u32) < w
                                        && (y as usize) < m.len() / w as usize =>
                                {
                                    f32::from(m[y as usize * w as usize + x as usize]) / 255.0
                                }
                                Some(_) => 0.0,
                                None => 1.0,
                            }
                        };
                        psd_fx::adjust_pixels(image, base_at, &adj, Some(&at), amount);
                    }
                }
                continue;
            }
            if matches!(rec.special, Special::Modifier(..) | Special::GradientFill { .. }) {
                b.unsupported("Adjustment clipped to a layer");
                continue;
            }
            let Some((mut node, below, above)) = b.layer(rec, ctx)? else { continue };
            let level = stack.last_mut().expect("level");
            if let (Content::Pixels(image), Content::Pixels(base_image)) =
                (&mut node.content, &level.nodes[bi].content)
            {
                clip_to(image, (node.layer.x, node.layer.y), base_image, base_at);
            }
            // A hidden base hides what is clipped to it.
            node.layer.visible &= base_visible;
            level.nodes.extend(below);
            level.nodes.push(node);
            level.nodes.extend(above);
            continue;
        }
        let Some((node, below, above)) = b.layer(rec, ctx)? else {
            stack.last_mut().expect("level").base = None;
            continue;
        };
        let level = stack.last_mut().expect("level");
        let is_pixels = matches!(node.content, Content::Pixels(_));
        level.nodes.extend(below);
        level.nodes.push(node);
        let base = level.nodes.len() - 1;
        level.nodes.extend(above);
        level.base = is_pixels.then_some(base);
    }
    // Unclosed groups (a broken file): their layers join the root.
    while stack.len() > 1 {
        let nodes = stack.pop().expect("level").nodes;
        stack.last_mut().expect("root").nodes.extend(nodes);
    }
    Ok(stack.pop().expect("root").nodes)
}

/// A whole PSD / PSB file, read up to the merged picture.
struct Parsed<'a> {
    h: Header,
    palette: &'a [u8],
    angle: f32,
    records: Vec<Record<'a>>,
    merged_alpha: bool,
    /// The merged picture's channel data.
    image: &'a [u8],
    /// The embedded ICC profile (image resource 1039).
    icc: Option<&'a [u8]>,
}

fn read_file(path: &Path) -> MoryResult<Vec<u8>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(invalid("PSD exceeds 2 GiB"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid("PSD exceeds 2 GiB"));
    }
    Ok(bytes)
}

fn parse<'a>(bytes: &'a [u8], ctx: &JobContext) -> MoryResult<Parsed<'a>> {
    let mut r = Reader::new(bytes);
    let h = header(&mut r)?;
    r.psb = h.psb;
    let palette = r.section()?;
    let resources = r.section()?;
    let angle = global_angle(resources.data).unwrap_or(120.0);
    let icc = resource(resources.data, 1039);
    let mut layer_mask = r.long_section()?;
    let mut records = Vec::new();
    let mut merged_alpha = false;
    if !layer_mask.rest().is_empty() {
        let mut info = layer_mask.long_section()?;
        records = layer_info(&mut info, &mut merged_alpha, ctx)?;
        // Negative count or explicit merged-transparency block; spot channels alone are not alpha.
        if !layer_mask.rest().is_empty() {
            layer_mask.section()?; // Global mask.
            while layer_mask.rest().len() >= 12 {
                let sig = layer_mask.take(4)?;
                if sig != b"8BIM" && sig != b"8B64" {
                    break;
                }
                let key = layer_mask.array::<4>()?;
                let len = block_len(&mut layer_mask, &key)?;
                let data = layer_mask.take(len)?;
                if matches!(&key, b"Mtrn" | b"Mt16" | b"Mt32") {
                    merged_alpha = true;
                }
                // 16- and 32-bit documents keep their layers here.
                if matches!(&key, b"Lr16" | b"Lr32") && records.is_empty() {
                    let mut info = Reader { data, pos: 0, psb: h.psb };
                    records = layer_info(&mut info, &mut merged_alpha, ctx)?;
                }
                let pad = (4 - len % 4) % 4;
                layer_mask.take(pad.min(layer_mask.rest().len()))?;
            }
        }
    }
    Ok(Parsed { h, palette: palette.data, angle, records, merged_alpha, image: r.rest(), icc })
}

/// The picture Photoshop stored as the whole document (its own composite).
pub fn merged_image(path: &Path, ctx: &JobContext) -> MoryResult<RgbaImage> {
    let bytes = read_file(path)?;
    let p = parse(&bytes, ctx)?;
    let mut image = composite_pixels(p.h, p.palette, p.image, p.merged_alpha, ctx)?;
    // In sRGB, as other programs expect a picture to be.
    if let Some(space) = psd_color::color_space(p.icc, psd_color::Untagged::Srgb).filter(|_| p.h.mode == 3) {
        psd_color::image_to_srgb(&mut image, &space);
    }
    Ok(image)
}

pub fn open_psd(
    path: &Path,
    out_dir: &Path,
    ctx: &JobContext,
) -> MoryResult<(ProjectManifest, Vec<PathBuf>, PsdNotes)> {
    open_psd_in(path, out_dir, psd_color::Untagged::Srgb, ctx)
}

/// `open_psd`, with the space untagged documents are taken to be in
/// (Photoshop shows them in its working RGB).
pub fn open_psd_in(
    path: &Path,
    out_dir: &Path,
    untagged: psd_color::Untagged,
    ctx: &JobContext,
) -> MoryResult<(ProjectManifest, Vec<PathBuf>, PsdNotes)> {
    ctx.check()?;
    let bytes = read_file(path)?;
    let Parsed { h, palette, angle, records, merged_alpha, image, icc } = parse(&bytes, ctx)?;
    // Only RGB numbers are in a profile's space; Gray, CMYK and Lab are turned into sRGB on reading.
    let space = if h.mode == 3 { psd_color::color_space(icc, untagged) } else { None };
    let mut notes = PsdNotes::default();
    let mut manifest = ProjectManifest {
        version: 2,
        width: h.width,
        height: h.height,
        layers: Vec::new(),
        color: None,
        light: None,
    };
    let mut paths = Vec::new();
    fs::create_dir_all(out_dir)?;
    let result = (|| {
        if color_channels(h.mode).is_some() && matches!(h.depth, 8 | 16 | 32) && !records.is_empty() {
            let mut b = Build { h, angle, notes: &mut notes, pixels: 0 };
            let tree = build(records, &mut b, ctx)?;
            if count_nodes(&tree) > MAX_LAYERS {
                return Err(invalid("PSD exceeds 256 layers"));
            }
            manifest.layers = stage_tree(out_dir, &mut paths, tree, (h.width, h.height), ctx)?;
        }
        if manifest.layers.is_empty() {
            notes.used_composite = true;
            let image = composite_pixels(h, palette, image, merged_alpha, ctx)?;
            let layer = ProjectLayer {
                name: "Composite".into(),
                visible: true,
                opacity: 1.0,
                blend: "normal".into(),
                x: 0,
                y: 0,
                locked: false,
                file: String::new(),
                kind: "raster".into(),
                params: serde_json::Value::Null,
                children: vec![],
                mask: None,
            };
            manifest.layers = stage_tree(
                out_dir,
                &mut paths,
                vec![Node { layer, content: Content::Pixels(image), mask: None }],
                (h.width, h.height),
                ctx,
            )?;
        }
        ctx.check()?;
        Ok(())
    })();
    if let Err(error) = result {
        for path in paths {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    manifest.color = space;
    ctx.progress(1.0);
    Ok((manifest, paths, notes))
}

fn write_png(dir: &Path, paths: &mut Vec<PathBuf>, image: &RgbaImage) -> MoryResult<String> {
    let index = paths.len();
    let path = dir.join(format!("{index}.png"));
    let file = OpenOptions::new().write(true).create_new(true).open(&path)?;
    paths.push(path);
    image.write_to(&mut BufWriter::new(file), image::ImageFormat::Png).map_err(img_err)?;
    Ok(format!("layers/{index}.png"))
}

/// Every node as PNGs in the order the editor reads them back: a layer's
/// pixels, then its mask (white, the mask in the alpha), then its children.
fn stage_tree(
    dir: &Path,
    paths: &mut Vec<PathBuf>,
    nodes: Vec<Node>,
    doc: (u32, u32),
    ctx: &JobContext,
) -> MoryResult<Vec<ProjectLayer>> {
    let mut out = Vec::new();
    for node in nodes {
        ctx.check()?;
        let mut layer = node.layer;
        let children = match node.content {
            Content::Pixels(image) => {
                layer.file = write_png(dir, paths, &image)?;
                Vec::new()
            }
            Content::Empty => {
                layer.file = write_png(dir, paths, &RgbaImage::new(doc.0, doc.1))?;
                Vec::new()
            }
            Content::Group(children) => {
                layer.file = write_png(dir, paths, &RgbaImage::new(1, 1))?;
                children
            }
        };
        if let Some(mask) = node.mask {
            let image = RgbaImage::from_fn(doc.0, doc.1, |x, y| {
                Rgba([255, 255, 255, mask[y as usize * doc.0 as usize + x as usize]])
            });
            layer.mask = Some(write_png(dir, paths, &image)?);
        }
        layer.children = stage_tree(dir, paths, children, doc, ctx)?;
        out.push(layer);
    }
    Ok(out)
}

fn byte(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_lum(c: [f32; 3], value: f32) -> [f32; 3] {
    let mut c = c.map(|x| x + value - lum(c));
    let l = lum(c);
    let min = c[0].min(c[1]).min(c[2]);
    let max = c[0].max(c[1]).max(c[2]);
    if min < 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - min));
    }
    if max > 1.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (max - l));
    }
    c
}

fn set_sat(c: [f32; 3], value: f32) -> [f32; 3] {
    let min = c[0].min(c[1]).min(c[2]);
    let range = sat(c);
    if range == 0.0 {
        [0.0; 3]
    } else {
        c.map(|v| (v - min) * value / range)
    }
}

fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - b) / s).min(1.0)
    }
}

fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 {
        1.0
    } else {
        (b / (1.0 - s)).min(1.0)
    }
}

/// Dissolve's dots, as src/tools/editor/core/blend.ts places them: [0, 1).
pub(crate) fn dissolve_noise(x: u32, y: u32) -> f32 {
    let mut n = 0x6469_7373 ^ x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846c_a68b);
    n ^= n >> 16;
    (n >> 8) as f32 / 16_777_216.0
}

/// The mixed colour of a blend mode (the editor's blend.ts and its shader do the same).
pub(crate) fn blend(back: [f32; 3], source: [f32; 3], mode: &str) -> [f32; 3] {
    let total = |c: [f32; 3]| c[0] + c[1] + c[2];
    match mode {
        "darker-color" => {
            if total(source) < total(back) {
                source
            } else {
                back
            }
        }
        "lighter-color" => {
            if total(source) > total(back) {
                source
            } else {
                back
            }
        }
        "hue" => set_lum(set_sat(source, sat(back)), lum(back)),
        "saturation" => set_lum(set_sat(back, sat(source)), lum(back)),
        "color" => set_lum(source, lum(back)),
        "luminosity" => set_lum(back, lum(source)),
        _ => std::array::from_fn(|i| {
            let (b, s) = (back[i], source[i]);
            match mode {
                "multiply" => b * s,
                "screen" => b + s - b * s,
                "overlay" => {
                    if b <= 0.5 {
                        2.0 * b * s
                    } else {
                        1.0 - 2.0 * (1.0 - b) * (1.0 - s)
                    }
                }
                "darken" => b.min(s),
                "lighten" => b.max(s),
                "color-dodge" => dodge(b, s),
                "color-burn" => burn(b, s),
                "linear-burn" => (b + s - 1.0).max(0.0),
                "linear-dodge" => (b + s).min(1.0),
                "vivid-light" => {
                    if s <= 0.5 {
                        burn(b, 2.0 * s)
                    } else {
                        dodge(b, 2.0 * s - 1.0)
                    }
                }
                "linear-light" => (b + 2.0 * s - 1.0).clamp(0.0, 1.0),
                "pin-light" => {
                    if s <= 0.5 {
                        b.min(2.0 * s)
                    } else {
                        b.max(2.0 * s - 1.0)
                    }
                }
                // On bytes, as Photoshop: white where the two add up to 255 or more.
                "hard-mix" => {
                    if (b + s) * 255.0 >= 254.5 {
                        1.0
                    } else {
                        0.0
                    }
                }
                "subtract" => (b - s).max(0.0),
                "divide" => {
                    if s <= 0.0 {
                        if b <= 0.0 {
                            0.0
                        } else {
                            1.0
                        }
                    } else {
                        (b / s).min(1.0)
                    }
                }
                "hard-light" => {
                    if s <= 0.5 {
                        2.0 * b * s
                    } else {
                        1.0 - 2.0 * (1.0 - b) * (1.0 - s)
                    }
                }
                "soft-light" => {
                    if s <= 0.5 {
                        b - (1.0 - 2.0 * s) * b * (1.0 - b)
                    } else {
                        let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                        b + (2.0 * s - 1.0) * (d - b)
                    }
                }
                "difference" => (b - s).abs(),
                "exclusion" => b + s - 2.0 * b * s,
                _ => s,
            }
        }),
    }
}

fn composite(
    canvas: &mut RgbaImage,
    image: &RgbaImage,
    layer: &ProjectLayer,
    ctx: &JobContext,
) -> MoryResult<()> {
    if !layer.visible {
        return Ok(());
    }
    // Quantize to PSD's opacity byte so the merged result matches its layer records.
    let opacity = f32::from(byte(layer.opacity)) / 255.0;
    for (sy, row) in image.rows().enumerate() {
        ctx.check()?;
        let y = i64::from(layer.y) + sy as i64;
        if y < 0 || y >= i64::from(canvas.height()) {
            continue;
        }
        for (sx, pixel) in row.enumerate() {
            let x = i64::from(layer.x) + sx as i64;
            if x < 0 || x >= i64::from(canvas.width()) {
                continue;
            }
            let mut a = f32::from(pixel[3]) / 255.0 * opacity;
            if layer.blend == "dissolve" {
                a = if a > 0.0 && dissolve_noise(x as u32, y as u32) < a { 1.0 } else { 0.0 };
            }
            if a == 0.0 {
                continue;
            }
            let dst = canvas.get_pixel_mut(x as u32, y as u32);
            let ba = f32::from(dst[3]) / 255.0;
            let source = [pixel[0], pixel[1], pixel[2]].map(|v| f32::from(v) / 255.0);
            let back = [dst[0], dst[1], dst[2]].map(|v| f32::from(v) / 255.0);
            let mixed = blend(back, source, &layer.blend);
            let alpha = a + ba * (1.0 - a);
            for c in 0..3 {
                dst[c] =
                    byte((a * (1.0 - ba) * source[c] + a * ba * mixed[c] + (1.0 - a) * ba * back[c]) / alpha);
            }
            dst[3] = byte(alpha);
        }
    }
    Ok(())
}

fn put16(out: &mut impl Write, v: u16) -> MoryResult<()> {
    out.write_all(&v.to_be_bytes())?;
    Ok(())
}
fn put32(out: &mut impl Write, v: u32) -> MoryResult<()> {
    out.write_all(&v.to_be_bytes())?;
    Ok(())
}
/// A length: 4 bytes in a PSD, 8 in a PSB where `long`.
fn put_len(out: &mut impl Write, v: u64, wide: bool) -> MoryResult<()> {
    if wide {
        out.write_all(&v.to_be_bytes())?;
    } else {
        put32(out, u32::try_from(v).map_err(|_| invalid("PSD section exceeds 4 GiB; save as PSB"))?)?;
    }
    Ok(())
}
fn patch_len(out: &mut (impl Write + Seek), at: u64, value: u64, wide: bool) -> MoryResult<()> {
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(at))?;
    put_len(out, value, wide)?;
    out.seek(SeekFrom::Start(end))?;
    Ok(())
}
fn unicode(out: &mut impl Write, text: &str) -> MoryResult<()> {
    let chars: Vec<_> = text.encode_utf16().collect();
    put32(out, chars.len() as u32)?;
    for c in chars {
        put16(out, c)?;
    }
    Ok(())
}
fn block(out: &mut impl Write, key: &[u8; 4], bytes: &[u8]) -> MoryResult<()> {
    out.write_all(b"8BIM")?;
    out.write_all(key)?;
    let padded = bytes.len() + bytes.len() % 2;
    put32(out, padded as u32)?;
    out.write_all(bytes)?;
    if !bytes.len().is_multiple_of(2) {
        out.write_all(&[0])?;
    }
    Ok(())
}

/// One layer record on its way into the file, bottom first.
struct OutLayer {
    layer: ProjectLayer,
    /// `lsct`: 0 a layer, 1 an open folder, 3 the bottom of a group.
    section: u32,
    /// Pixels and where they go; None for groups and adjustments.
    image: Option<RgbaImage>,
    /// Alpha over the whole document.
    mask: Option<Vec<u8>>,
    blocks: Vec<([u8; 4], Vec<u8>)>,
}

/// What saving had to leave out (filters with no Photoshop adjustment, baked filters).
#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PsdSaved {
    pub skipped: u32,
}

fn descriptor_block(build: impl FnOnce(&mut descriptor::Writer)) -> Vec<u8> {
    let mut w = descriptor::Writer(16u32.to_be_bytes().to_vec());
    build(&mut w);
    w.0
}

/// Photoshop's adjustment block for an editor filter, if it has one.
fn adjustment_block(kind: &str, p: &serde_json::Value) -> Option<([u8; 4], Vec<u8>)> {
    let num = |k: &str, d: f64| p.get(k).and_then(serde_json::Value::as_f64).unwrap_or(d);
    let hue2 = |hue: f64, sat: f64, light: f64| {
        let mut b = Vec::new();
        b.extend_from_slice(&2u16.to_be_bytes());
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&[0u8; 6]);
        for v in [hue, sat, light] {
            b.extend_from_slice(&(v.round() as i16).to_be_bytes());
        }
        // Six colour ranges (red .. magenta), all unchanged.
        let ranges: [[i16; 4]; 6] = [
            [315, 345, 15, 45],
            [15, 45, 75, 105],
            [75, 105, 135, 165],
            [135, 165, 195, 225],
            [195, 225, 255, 285],
            [255, 285, 315, 345],
        ];
        for r in ranges {
            for v in r {
                b.extend_from_slice(&v.to_be_bytes());
            }
            b.extend_from_slice(&[0u8; 6]);
        }
        (*b"hue2", b)
    };
    Some(match kind {
        "invert" => (*b"nvrt", Vec::new()),
        "posterize" => (*b"post", [(num("levels", 4.0).round() as u16).to_be_bytes(), [0, 0]].concat()),
        "threshold" => (*b"thrs", [(num("level", 128.0).round() as u16).to_be_bytes(), [0, 0]].concat()),
        "brightnessContrast" => {
            let (b, c) = (num("brightness", 0.0) * 150.0, num("contrast", 0.0) * 100.0);
            let mut out = Vec::new();
            out.extend_from_slice(&(b.round() as i16).to_be_bytes());
            out.extend_from_slice(&(c.round() as i16).to_be_bytes());
            out.extend_from_slice(&127u16.to_be_bytes());
            out.extend_from_slice(&[0, 0]);
            (*b"brit", out)
        }
        "hueSaturation" => {
            hue2(num("hue", 0.0), num("saturation", 0.0) * 100.0, num("lightness", 0.0) * 100.0)
        }
        "desaturate" => hue2(0.0, -100.0, 0.0),
        _ => return None,
    })
}

fn load_mask(path: &Path, doc: (u32, u32)) -> MoryResult<Vec<u8>> {
    let image = load_png(path)?;
    if image.dimensions() != doc {
        return Err(invalid("layer mask must be the size of the document"));
    }
    Ok(image.pixels().map(|p| p[3]).collect())
}

#[allow(clippy::too_many_arguments)]
/// The project tree as PSD records, bottom first. Files and masks follow the
/// tree in the order the editor stages them (a layer, then its children).
fn flatten(
    nodes: &[ProjectLayer],
    files: &[PathBuf],
    masks: &[Option<PathBuf>],
    next: &mut usize,
    doc: (u32, u32),
    out: &mut Vec<OutLayer>,
    saved: &mut PsdSaved,
    ctx: &JobContext,
) -> MoryResult<()> {
    for node in nodes {
        ctx.check()?;
        let index = *next;
        *next += 1;
        let file = files.get(index).ok_or_else(|| invalid("PSD layer files do not match the layers"))?;
        let mask = match masks.get(index) {
            Some(Some(m)) => Some(load_mask(m, doc)?),
            _ => None,
        };
        let mut layer = node.clone();
        layer.children = Vec::new();
        let baked = node.params.get("baked").and_then(serde_json::Value::as_bool).unwrap_or(false);
        match node.kind.as_str() {
            "group" => {
                let mut divider = layer.clone();
                divider.name = "</Layer group>".into();
                (divider.blend, divider.opacity, divider.visible) = ("normal".into(), 1.0, true);
                out.push(OutLayer {
                    layer: divider,
                    section: 3,
                    image: None,
                    mask: None,
                    blocks: Vec::new(),
                });
                flatten(&node.children, files, masks, next, doc, out, saved, ctx)?;
                out.push(OutLayer { layer, section: 1, image: None, mask, blocks: Vec::new() });
            }
            "gradientMap" if !baked => {
                let gradient: Option<Gradient> =
                    node.params.get("gradient").cloned().and_then(|g| serde_json::from_value(g).ok());
                let reverse = node
                    .params
                    .pointer("/params/reverse")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                match gradient {
                    Some(g) => out.push(OutLayer {
                        layer,
                        section: 0,
                        image: None,
                        mask,
                        blocks: vec![(*b"grdm", psd_fx::gradient_map_block(&g, reverse))],
                    }),
                    None => saved.skipped += 1,
                }
            }
            "modifier" if !baked => {
                let kind = node.params.get("filterKind").and_then(serde_json::Value::as_str).unwrap_or("");
                let params = node.params.get("filterParams").cloned().unwrap_or(serde_json::Value::Null);
                match adjustment_block(kind, &params) {
                    Some(b) => out.push(OutLayer { layer, section: 0, image: None, mask, blocks: vec![b] }),
                    None => saved.skipped += 1,
                }
            }
            "gradientMap" | "modifier" | "effect" => saved.skipped += 1,
            "gradient" => {
                let image = match (
                    node.params
                        .get("gradient")
                        .cloned()
                        .and_then(|g| serde_json::from_value::<Gradient>(g).ok()),
                    node.params.get("params"),
                ) {
                    (Some(g), Some(p)) => {
                        let style = match node.params.get("style").and_then(serde_json::Value::as_str) {
                            Some("radial") => psd_fx::Style::Radial,
                            Some("angle") => psd_fx::Style::Angle,
                            Some("reflected") => psd_fx::Style::Reflected,
                            Some("diamond") => psd_fx::Style::Diamond,
                            _ => psd_fx::Style::Linear,
                        };
                        let f = |k: &str, d: f64| {
                            p.get(k).and_then(serde_json::Value::as_f64).unwrap_or(d) as f32
                        };
                        let center = (
                            p.pointer("/center/x")
                                .and_then(serde_json::Value::as_f64)
                                .map_or((doc.0 as f32 - 1.0) / 2.0, |v| v as f32),
                            p.pointer("/center/y")
                                .and_then(serde_json::Value::as_f64)
                                .map_or((doc.1 as f32 - 1.0) / 2.0, |v| v as f32),
                        );
                        let reverse = p.get("reverse").and_then(serde_json::Value::as_bool).unwrap_or(false);
                        psd_fx::render_gradient_at(
                            &g,
                            style,
                            f("angle", 0.0),
                            f("scale", 100.0),
                            reverse,
                            doc,
                            center,
                        )
                    }
                    _ => load_png(file)?,
                };
                layer.kind = "raster".into();
                (layer.x, layer.y) = (0, 0);
                out.push(OutLayer { layer, section: 0, image: Some(image), mask, blocks: Vec::new() });
            }
            "fill" => {
                let image = load_png(file)?;
                let color = node
                    .params
                    .get("fillColor")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| {
                        let v = u32::from_str_radix(s.trim_start_matches('#'), 16).ok()?;
                        Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
                    })
                    .unwrap_or([0, 0, 0]);
                let soco = descriptor_block(|w| {
                    w.descriptor("", "null", 1);
                    w.color("Clr ", color);
                });
                out.push(OutLayer {
                    layer,
                    section: 0,
                    image: Some(image),
                    mask,
                    blocks: vec![(*b"SoCo", soco)],
                });
            }
            _ => {
                let image = load_png(file)?;
                out.push(OutLayer { layer, section: 0, image: Some(image), mask, blocks: Vec::new() });
            }
        }
    }
    Ok(())
}

fn write_record(
    out: &mut (impl Write + Seek),
    l: &OutLayer,
    doc: (u32, u32),
    wide: bool,
) -> MoryResult<Vec<(i16, u64)>> {
    let layer = &l.layer;
    let (w, h) = l.image.as_ref().map_or((0, 0), |i| i.dimensions());
    let (x, y) = if l.image.is_some() { (layer.x, layer.y) } else { (0, 0) };
    for v in [
        y,
        x,
        y.checked_add_unsigned(h).ok_or_else(|| invalid("PSD layer offset overflow"))?,
        x.checked_add_unsigned(w).ok_or_else(|| invalid("PSD layer offset overflow"))?,
    ] {
        out.write_all(&v.to_be_bytes())?;
    }
    let mut ids = vec![-1i16, 0, 1, 2];
    if l.mask.is_some() {
        ids.push(-2);
    }
    put16(out, ids.len() as u16)?;
    let mut patches = Vec::new();
    for id in ids {
        out.write_all(&id.to_be_bytes())?;
        patches.push((id, out.stream_position()?));
        put_len(out, 0, wide)?;
    }
    out.write_all(b"8BIM")?;
    let key = BLENDS.iter().find(|(_, n)| *n == layer.blend).ok_or_else(|| invalid("unknown blend mode"))?.0;
    out.write_all(key)?;
    // Bit 3: bit 4 is meaningful; bit 4 set: the pixels do not matter (adjustments).
    let empty = if l.image.is_none() && l.section == 0 { 0x18 } else { 0x08 };
    out.write_all(&[
        byte(layer.opacity),
        0,
        u8::from(layer.locked) | if layer.visible { 0 } else { 2 } | empty,
        0,
    ])?;
    let mut extra = Vec::new();
    if l.mask.is_some() {
        put32(&mut extra, 20)?;
        for v in [0, 0, doc.1, doc.0] {
            put32(&mut extra, v)?;
        }
        extra.extend_from_slice(&[0, 0, 0, 0]);
    } else {
        put32(&mut extra, 0)?;
    }
    put32(&mut extra, 0)?;
    let legacy: Vec<_> =
        layer.name.chars().take(255).map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect();
    extra.push(legacy.len() as u8);
    extra.extend_from_slice(&legacy);
    while extra.len() % 4 != 0 {
        extra.push(0);
    }
    let mut name = Vec::new();
    unicode(&mut name, &layer.name)?;
    block(&mut extra, b"luni", &name)?;
    block(&mut extra, b"lspf", &if layer.locked { 7u32 } else { 0 }.to_be_bytes())?;
    if l.section != 0 {
        let mut s = l.section.to_be_bytes().to_vec();
        if l.section == 1 {
            s.extend_from_slice(b"8BIM");
            s.extend_from_slice(key);
        }
        block(&mut extra, b"lsct", &s)?;
    }
    for (k, data) in &l.blocks {
        block(&mut extra, k, data)?;
    }
    put32(out, extra.len() as u32)?;
    out.write_all(&extra)?;
    Ok(patches)
}

/// One plane, RLE: `row(y, buffer)` fills each row.
fn write_rle_plane(
    out: &mut (impl Write + Seek),
    width: u32,
    height: u32,
    wide: bool,
    ctx: &JobContext,
    mut row: impl FnMut(usize, &mut Vec<u8>),
) -> MoryResult<()> {
    put16(out, 1)?;
    let count = if wide { 4 } else { 2 };
    let at = out.stream_position()?;
    let mut lengths = vec![0u8; height as usize * count];
    out.write_all(&lengths)?;
    let mut buffer = Vec::with_capacity(width as usize);
    let mut packed = Vec::new();
    for y in 0..height as usize {
        ctx.check()?;
        buffer.clear();
        row(y, &mut buffer);
        packed.clear();
        pack(&buffer, &mut packed);
        if wide {
            lengths[4 * y..4 * y + 4].copy_from_slice(&(packed.len() as u32).to_be_bytes());
        } else {
            let len =
                u16::try_from(packed.len()).map_err(|_| invalid("PSD compressed row exceeds 65535 bytes"))?;
            lengths[2 * y..2 * y + 2].copy_from_slice(&len.to_be_bytes());
        }
        out.write_all(&packed)?;
    }
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(at))?;
    out.write_all(&lengths)?;
    out.seek(SeekFrom::Start(end))?;
    Ok(())
}

/// The merged picture: every plane, one after another, matted against white.
fn write_merged(
    out: &mut (impl Write + Seek),
    image: &RgbaImage,
    wide: bool,
    ctx: &JobContext,
) -> MoryResult<()> {
    put16(out, 1)?;
    let (w, h) = image.dimensions();
    let count = if wide { 4 } else { 2 };
    let at = out.stream_position()?;
    let mut lengths = vec![0u8; h as usize * 4 * count];
    out.write_all(&lengths)?;
    let mut row = Vec::with_capacity(w as usize);
    let mut packed = Vec::new();
    for (plane, c) in [0usize, 1, 2, 3].into_iter().enumerate() {
        for (y, pixels) in image.rows().enumerate() {
            ctx.check()?;
            row.clear();
            row.extend(pixels.map(|p| {
                if c < 3 {
                    ((u32::from(p[c]) * u32::from(p[3]) + 255 * (255 - u32::from(p[3])) + 127) / 255) as u8
                } else {
                    p[c]
                }
            }));
            packed.clear();
            pack(&row, &mut packed);
            let index = plane * h as usize + y;
            if wide {
                lengths[4 * index..4 * index + 4].copy_from_slice(&(packed.len() as u32).to_be_bytes());
            } else {
                let len = u16::try_from(packed.len())
                    .map_err(|_| invalid("PSD compressed row exceeds 65535 bytes"))?;
                lengths[2 * index..2 * index + 2].copy_from_slice(&len.to_be_bytes());
            }
            out.write_all(&packed)?;
        }
    }
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(at))?;
    out.write_all(&lengths)?;
    out.seek(SeekFrom::Start(end))?;
    Ok(())
}

pub fn save_psd(
    path: &Path,
    manifest: &ProjectManifest,
    layer_pngs: &[PathBuf],
    ctx: &JobContext,
) -> MoryResult<()> {
    save_psd_with_merged(path, manifest, layer_pngs, &[], None, ctx).map(|_| ())
}

/// Writes a PSD, or a PSB when the file name ends in `.psb`.
pub fn save_psd_with_merged(
    path: &Path,
    manifest: &ProjectManifest,
    layer_pngs: &[PathBuf],
    mask_pngs: &[Option<PathBuf>],
    merged_path: Option<&Path>,
    ctx: &JobContext,
) -> MoryResult<PsdSaved> {
    ctx.check()?;
    dimensions(manifest.width, manifest.height)?;
    let wide = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("psb"));
    fn validate(nodes: &[ProjectLayer], count: &mut usize) -> MoryResult<()> {
        for l in nodes {
            *count += 1;
            if !l.opacity.is_finite()
                || !(0.0..=1.0).contains(&l.opacity)
                || l.name.encode_utf16().count() > 4096
                || !BLENDS.iter().any(|(_, n)| *n == l.blend)
            {
                return Err(invalid("invalid PSD layer metadata"));
            }
            validate(&l.children, count)?;
        }
        Ok(())
    }
    let mut count = 0;
    validate(&manifest.layers, &mut count)?;
    if !(1..=2).contains(&manifest.version)
        || count != layer_pngs.len()
        || (!mask_pngs.is_empty() && mask_pngs.len() != count)
        || count > MAX_LAYERS
    {
        return Err(invalid("invalid PSD layer count or manifest version"));
    }
    let doc = (manifest.width, manifest.height);
    let mut saved = PsdSaved::default();
    let mut layers = Vec::new();
    flatten(&manifest.layers, layer_pngs, mask_pngs, &mut 0, doc, &mut layers, &mut saved, ctx)?;
    let mut pixels = 0;
    for l in &layers {
        if let Some(image) = &l.image {
            dimensions(image.width(), image.height())?;
            pixels += u64::from(image.width()) * u64::from(image.height());
            if pixels > MAX_TOTAL_PIXELS {
                return Err(invalid("PSD exceeds 512 megapixels across layers"));
            }
        }
    }
    let name = path.file_name().ok_or_else(|| invalid("PSD path needs a file name"))?.to_string_lossy();
    let temporary = path.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        SAVE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    let result = (|| {
        let mut out = BufWriter::new(file);
        out.write_all(b"8BPS")?;
        put16(&mut out, if wide { 2 } else { 1 })?;
        out.write_all(&[0; 6])?;
        put16(&mut out, 4)?;
        put32(&mut out, manifest.height)?;
        put32(&mut out, manifest.width)?;
        put16(&mut out, 8)?;
        put16(&mut out, 3)?;
        put32(&mut out, 0)?; // Color mode data.
        let mut version = Vec::new();
        put32(&mut version, 1)?;
        version.push(1);
        unicode(&mut version, "morytools")?;
        unicode(&mut version, "morytools")?;
        put32(&mut version, 1)?;
        let mut resources = Vec::new();
        resources.extend_from_slice(b"8BIM");
        put16(&mut resources, 1057)?;
        resources.extend_from_slice(&[0, 0]);
        put32(&mut resources, version.len() as u32)?;
        resources.extend(version);
        if resources.len() % 2 != 0 {
            resources.push(0);
        }
        // The document's own profile (sRGB when it has none): Photoshop shows the
        // file as the editor did, whatever its working space is.
        let icc = manifest.color.as_ref().map_or_else(psd_color::srgb_profile, |c| c.icc.clone());
        resources.extend_from_slice(b"8BIM");
        put16(&mut resources, 1039)?;
        resources.extend_from_slice(&[0, 0]);
        put32(&mut resources, icc.len() as u32)?;
        resources.extend_from_slice(&icc);
        if resources.len() % 2 != 0 {
            resources.push(0);
        }
        put32(&mut out, resources.len() as u32)?;
        out.write_all(&resources)?;
        let mask_at = out.stream_position()?;
        put_len(&mut out, 0, wide)?;
        let info_at = out.stream_position()?;
        put_len(&mut out, 0, wide)?;
        let info_start = out.stream_position()?;
        out.write_all(&(-(layers.len() as i16)).to_be_bytes())?;
        let mut patches = Vec::new();
        for l in &layers {
            patches.push(write_record(&mut out, l, doc, wide)?);
        }
        let mut merged = RgbaImage::new(manifest.width, manifest.height);
        let total = layers.len().max(1);
        for (i, (l, patch)) in layers.iter().zip(patches).enumerate() {
            ctx.check()?;
            for (id, at) in patch {
                let begin = out.stream_position()?;
                match (id, &l.image, &l.mask) {
                    (-2, _, Some(mask)) => write_rle_plane(&mut out, doc.0, doc.1, wide, ctx, |y, row| {
                        row.extend_from_slice(&mask[y * doc.0 as usize..(y + 1) * doc.0 as usize])
                    })?,
                    (c, Some(image), _) if c >= -1 => {
                        let channel = if c == -1 { 3 } else { c as usize };
                        write_rle_plane(&mut out, image.width(), image.height(), wide, ctx, |y, row| {
                            row.extend((0..image.width()).map(|x| image.get_pixel(x, y as u32)[channel]))
                        })?
                    }
                    // An empty rectangle: raw, no rows.
                    _ => put16(&mut out, 0)?,
                }
                let end = out.stream_position()?;
                patch_len(&mut out, at, end - begin, wide)?;
            }
            if let (Some(image), 0) = (&l.image, l.section) {
                let mut shown = image.clone();
                if let Some(m) = &l.mask {
                    mask_alpha(&mut shown, (l.layer.x, l.layer.y), m, doc);
                }
                composite(&mut merged, &shown, &l.layer, ctx)?;
            }
            if out.stream_position()? > MAX_FILE {
                return Err(invalid("PSD exceeds 2 GiB"));
            }
            ctx.progress(0.1 + 0.7 * (i + 1) as f32 / total as f32);
        }
        if let Some(path) = merged_path {
            merged = load_png(path)?;
            if merged.dimensions() != doc {
                return Err(invalid("merged PSD preview dimensions do not match document"));
            }
        }
        if (out.stream_position()? - info_start) % 2 != 0 {
            out.write_all(&[0])?;
        }
        let end = out.stream_position()?;
        patch_len(&mut out, info_at, end - info_start, wide)?;
        put32(&mut out, 0)?; // Global layer mask.
                             // The merged picture has transparency (an 8-byte length in a PSB).
        out.write_all(b"8BIMMtrn")?;
        put_len(&mut out, 0, wide)?;
        let end = out.stream_position()?;
        patch_len(&mut out, mask_at, end - mask_at - if wide { 8 } else { 4 }, wide)?;
        write_merged(&mut out, &merged, wide, ctx)?;
        if out.stream_position()? > MAX_FILE {
            return Err(invalid("PSD exceeds 2 GiB"));
        }
        ctx.check()?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    if result.is_ok() {
        ctx.progress(1.0);
    }
    result.map(|_| saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mory_core::CancelToken;

    fn ctx() -> JobContext {
        JobContext::new(CancelToken::new(), |_| {})
    }

    fn layer(name: &str, blend: &str, opacity: f32, x: i32, y: i32, visible: bool) -> ProjectLayer {
        ProjectLayer {
            name: name.into(),
            visible,
            opacity,
            blend: blend.into(),
            x,
            y,
            locked: false,
            file: String::new(),
            kind: "raster".into(),
            params: serde_json::Value::Null,
            children: vec![],
            mask: None,
        }
    }

    #[test]
    fn round_trip_keeps_layers() {
        let dir = tempfile::tempdir().unwrap();
        let bottom = RgbaImage::from_fn(8, 6, |x, y| Rgba([200, (x * 30) as u8, (y * 40) as u8, 255]));
        // Soft alpha and an offset that starts left of the canvas.
        let top = RgbaImage::from_fn(5, 4, |x, y| Rgba([10, 220, 30, (40 * (x + y)) as u8]));
        let (pb, pt) = (dir.path().join("b.png"), dir.path().join("t.png"));
        bottom.save(&pb).unwrap();
        top.save(&pt).unwrap();
        let manifest = ProjectManifest {
            color: None,
            light: None,
            version: 1,
            width: 8,
            height: 6,
            layers: vec![
                layer("Background", "normal", 1.0, 0, 0, true),
                layer("Верх ☃", "multiply", 0.5, -2, 3, false),
            ],
        };
        let psd = dir.path().join("a.psd");
        save_psd(&psd, &manifest, &[pb, pt], &ctx()).unwrap();
        assert_eq!(&fs::read(&psd).unwrap()[..4], b"8BPS");

        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let (m, files, notes) = open_psd(&psd, &out, &ctx()).unwrap();
        assert_eq!((m.width, m.height), (8, 6));
        assert_eq!(m.layers.len(), 2);
        assert_eq!(notes.skipped, 0);
        let t = &m.layers[1];
        assert_eq!(t.name, "Верх ☃");
        assert_eq!(t.blend, "multiply");
        assert!((t.opacity - 0.5).abs() < 0.01);
        assert_eq!((t.x, t.y), (-2, 3));
        assert!(!t.visible);
        assert_eq!(image::open(&files[0]).unwrap().to_rgba8(), bottom);
        assert_eq!(image::open(&files[1]).unwrap().to_rgba8(), top);
    }

    #[test]
    fn photoshop_only_modes_mix_and_survive_a_round_trip() {
        let (b, s) = ([0.6, 0.2, 1.0], [0.6, 0.5, 0.0]);
        let near = |m: &str, want: [f32; 3]| {
            let got = blend(b, s, m);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5), "{m}: {got:?}");
        };
        near("linear-burn", [0.2, 0.0, 0.0]);
        near("linear-dodge", [1.0, 0.7, 1.0]);
        near("subtract", [0.0, 0.0, 1.0]);
        near("divide", [1.0, 0.4, 1.0]);
        near("linear-light", [0.8, 0.2, 0.0]);
        near("pin-light", [0.6, 0.2, 0.0]);
        near("hard-mix", [1.0, 0.0, 1.0]);
        near("vivid-light", [0.75, 0.2, 1.0]);
        near("darker-color", s);
        near("lighter-color", b);

        let dir = tempfile::tempdir().unwrap();
        let pixels = RgbaImage::from_pixel(2, 2, Rgba([90, 90, 90, 255]));
        let modes = ["dissolve", "linear-dodge", "hard-mix", "divide"];
        let mut files = Vec::new();
        for i in 0..modes.len() {
            let f = dir.path().join(format!("{i}.png"));
            pixels.save(&f).unwrap();
            files.push(f);
        }
        let manifest = ProjectManifest {
            color: None,
            light: None,
            version: 1,
            width: 2,
            height: 2,
            layers: modes.iter().map(|m| layer(m, m, 1.0, 0, 0, true)).collect(),
        };
        let psd = dir.path().join("modes.psd");
        save_psd(&psd, &manifest, &files, &ctx()).unwrap();
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let (m, _, notes) = open_psd(&psd, &out, &ctx()).unwrap();
        assert_eq!(notes.skipped, 0);
        assert_eq!(m.layers.iter().map(|l| l.blend.as_str()).collect::<Vec<_>>(), modes);
    }

    #[test]
    fn rejects_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bad.psd");
        fs::write(&p, b"8BPS\0\x01not a real file").unwrap();
        assert!(open_psd(&p, dir.path(), &ctx()).is_err());
    }

    /// One layer record of a hand-built PSD: rectangle, clipping, an optional
    /// mask (rectangle + default), and every channel as one RLE value per row.
    type Rect = (i32, i32, u32, u32);

    struct Hand {
        rect: Rect,
        clipped: bool,
        mask: Option<(Rect, u8, u8)>,
        rgba: [u8; 4],
    }

    fn rle_plane(width: u32, height: u32, value: u8) -> Vec<u8> {
        let mut row = Vec::new();
        let mut left = width as usize;
        while left > 0 {
            let run = left.min(128);
            row.extend_from_slice(&[(1i16 - run as i16) as u8, value]);
            left -= run;
        }
        let mut out = 1u16.to_be_bytes().to_vec();
        for _ in 0..height {
            out.extend_from_slice(&(row.len() as u16).to_be_bytes());
        }
        for _ in 0..height {
            out.extend_from_slice(&row);
        }
        out
    }

    fn hand_psd(width: u32, height: u32, layers: &[Hand]) -> Vec<u8> {
        let mut records = Vec::new();
        let mut data = Vec::new();
        for l in layers {
            let (x, y, w, h) = l.rect;
            let mut channels: Vec<(i16, Vec<u8>)> = [-1i16, 0, 1, 2]
                .iter()
                .map(|&c| (c, rle_plane(w, h, l.rgba[(c + 4) as usize % 4])))
                .collect();
            if let Some(((_, _, mw, mh), _, value)) = l.mask {
                channels.push((-2, rle_plane(mw, mh, value)));
            }
            for v in [y, x, y + h as i32, x + w as i32] {
                records.extend_from_slice(&v.to_be_bytes());
            }
            records.extend_from_slice(&(channels.len() as u16).to_be_bytes());
            for (id, bytes) in &channels {
                records.extend_from_slice(&id.to_be_bytes());
                records.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                data.extend_from_slice(bytes);
            }
            records.extend_from_slice(b"8BIMnorm");
            records.extend_from_slice(&[255, u8::from(l.clipped), 0, 0]);
            let mut extra = Vec::new();
            match l.mask {
                Some(((mx, my, mw, mh), default, _)) => {
                    extra.extend_from_slice(&20u32.to_be_bytes());
                    for v in [my, mx, my + mh as i32, mx + mw as i32] {
                        extra.extend_from_slice(&v.to_be_bytes());
                    }
                    extra.extend_from_slice(&[default, 0, 0, 0]);
                }
                None => extra.extend_from_slice(&0u32.to_be_bytes()),
            }
            extra.extend_from_slice(&0u32.to_be_bytes());
            extra.extend_from_slice(&[1, b'L', 0, 0]);
            records.extend_from_slice(&(extra.len() as u32).to_be_bytes());
            records.extend_from_slice(&extra);
        }
        let mut info = (layers.len() as i16).to_be_bytes().to_vec();
        info.extend_from_slice(&records);
        info.extend_from_slice(&data);
        if info.len() % 2 == 1 {
            info.push(0);
        }
        let mut out = b"8BPS\0\x01\0\0\0\0\0\0\0\x04".to_vec();
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[0, 8, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut section = (info.len() as u32).to_be_bytes().to_vec();
        section.extend_from_slice(&info);
        section.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&(section.len() as u32).to_be_bytes());
        out.extend_from_slice(&section);
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend(std::iter::repeat_n(0u8, (width * height * 4) as usize));
        out
    }

    #[test]
    fn masks_and_clipping_are_baked_and_huge_layers_cropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hand.psd");
        let psd = hand_psd(
            4,
            2,
            &[
                // Base: the left half only.
                Hand { rect: (0, 0, 2, 2), clipped: false, mask: None, rgba: [255, 0, 0, 255] },
                // Clipped to it: the whole canvas, seen only over the base.
                Hand { rect: (0, 0, 4, 2), clipped: true, mask: None, rgba: [0, 0, 255, 255] },
                // Masked: the lower row; the mask covers columns 2..4 at 50 %, nothing elsewhere.
                Hand {
                    rect: (0, 1, 4, 1),
                    clipped: false,
                    mask: Some(((2, 0, 2, 2), 0, 128)),
                    rgba: [0, 255, 0, 255],
                },
                // Wider than the editor allows: kept only over the canvas.
                Hand { rect: (-10, 0, 30_001, 1), clipped: false, mask: None, rgba: [9, 9, 9, 255] },
            ],
        );
        fs::write(&path, psd).unwrap();
        let (manifest, paths, _) = open_psd(&path, &dir.path().join("out"), &ctx()).unwrap();
        assert_eq!(manifest.layers.len(), 4);
        let alpha = |i: usize| -> Vec<u8> { load_png(&paths[i]).unwrap().pixels().map(|p| p[3]).collect() };
        assert_eq!(alpha(1), vec![255, 255, 0, 0, 255, 255, 0, 0]);
        assert_eq!(alpha(2), vec![0, 0, 128, 128]);
        let wide = load_png(&paths[3]).unwrap();
        assert_eq!(wide.dimensions(), (4, 1));
        assert_eq!((manifest.layers[3].x, manifest.layers[3].y), (0, 0));
        assert_eq!(wide.get_pixel(0, 0).0, [9, 9, 9, 255]);
    }

    #[test]
    fn tree_of_kinds_survives_psd_and_psb() {
        let dir = tempfile::tempdir().unwrap();
        let (w, h) = (6u32, 4u32);
        let png = |name: &str, image: &RgbaImage| {
            let p = dir.path().join(name);
            image.save(&p).unwrap();
            p
        };
        let raster = png("r.png", &RgbaImage::from_pixel(3, 2, Rgba([200, 100, 50, 255])));
        let fill = png("f.png", &RgbaImage::from_pixel(w, h, Rgba([0, 0, 255, 255])));
        let empty = png("e.png", &RgbaImage::new(w, h));
        let group_png = png("g.png", &RgbaImage::new(1, 1));
        // Left half shown, right half hidden.
        let mask = png(
            "m.png",
            &RgbaImage::from_fn(w, h, |x, _| Rgba([255, 255, 255, if x < 3 { 255 } else { 0 }])),
        );
        let gradient = serde_json::json!({
            "gradient": {
                "colorStops": [
                    { "position": 0.0, "color": [0, 0, 0], "midpoint": 0.5 },
                    { "position": 1.0, "color": [25, 119, 20], "midpoint": 0.5 }
                ],
                "opacityStops": []
            },
            "style": "linear",
            "params": { "angle": 0, "scale": 100, "reverse": true }
        });
        let mut group = layer("Group", "multiply", 0.5, 0, 0, true);
        group.kind = "group".into();
        let mut map = layer("Map", "normal", 0.8, 0, 0, true);
        map.kind = "gradientMap".into();
        map.params = gradient;
        let mut inv = layer("Invert", "normal", 1.0, 0, 0, false);
        inv.kind = "modifier".into();
        inv.params = serde_json::json!({ "filterKind": "invert", "filterParams": {} });
        let mut blur = layer("Blur", "normal", 1.0, 0, 0, true);
        blur.kind = "effect".into();
        blur.params = serde_json::json!({ "filterKind": "gaussianBlur", "filterParams": { "radius": 3 } });
        group.children = vec![layer("Pixels", "normal", 1.0, 1, 1, true), map];
        let mut solid = layer("Solid", "normal", 1.0, 0, 0, true);
        solid.kind = "fill".into();
        solid.params = serde_json::json!({ "fillColor": "#0000ff" });
        let manifest = ProjectManifest {
            version: 2,
            width: w,
            height: h,
            layers: vec![solid, group, inv, blur],
            color: None,
            light: None,
        };
        // Tree order: Solid, Group, Pixels, Map, Invert, Blur.
        let files = vec![fill, group_png, raster, empty.clone(), empty.clone(), empty];
        let masks = vec![Some(mask), None, None, None, None, None];
        for ext in ["psd", "psb"] {
            let path = dir.path().join(format!("tree.{ext}"));
            let saved = save_psd_with_merged(&path, &manifest, &files, &masks, None, &ctx()).unwrap();
            assert_eq!(saved.skipped, 1, "the blur has no Photoshop adjustment");
            assert_eq!(fs::read(&path).unwrap()[5], if ext == "psb" { 2 } else { 1 });
            let out = dir.path().join(format!("out-{ext}"));
            let (m, paths, notes) = open_psd(&path, &out, &ctx()).unwrap();
            assert!(notes.unsupported.is_empty(), "{notes:?}");
            let kinds: Vec<_> = m.layers.iter().map(|l| (l.name.as_str(), l.kind.as_str())).collect();
            assert_eq!(kinds, [("Solid", "fill"), ("Group", "group"), ("Invert", "modifier")]);
            let g = &m.layers[1];
            assert_eq!(g.blend, "multiply");
            assert!((g.opacity - 0.5).abs() < 0.01);
            assert_eq!(
                g.children.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(),
                ["raster", "gradientMap"]
            );
            let map = &g.children[1];
            assert_eq!(map.params["params"]["reverse"], true);
            assert_eq!(map.params["gradient"]["colorStops"][1]["color"], serde_json::json!([25, 119, 20]));
            assert!(!m.layers[2].visible);
            assert_eq!(m.layers[0].params["fillColor"], "#0000ff");
            // The fill's mask came back as the second file, its alpha the mask.
            assert!(m.layers[0].mask.is_some());
            let back = load_png(&paths[1]).unwrap();
            assert_eq!((back.get_pixel(0, 0)[3], back.get_pixel(5, 0)[3]), (255, 0));
        }
    }

    /// A real file, by hand: `MORY_PSD=<path> cargo test -p mory-tools open_real_psd -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn open_real_psd() {
        let path = std::env::var("MORY_PSD").expect("MORY_PSD");
        let out = std::env::var("MORY_PSD_OUT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| tempfile::tempdir().unwrap().keep());
        let space = psd_color::Untagged::parse(&std::env::var("MORY_PSD_SPACE").unwrap_or_default());
        let (m, files, notes) = open_psd_in(Path::new(&path), &out, space, &ctx()).unwrap();
        fn show(layers: &[ProjectLayer], depth: usize) {
            for l in layers.iter().rev() {
                let params = l.params.to_string();
                println!(
                    "{}{} [{}] vis={} op={:.2} {} at=({},{}) mask={} {}",
                    "  ".repeat(depth),
                    l.name,
                    l.kind,
                    l.visible,
                    l.opacity,
                    l.blend,
                    l.x,
                    l.y,
                    l.mask.is_some(),
                    &params[..params.len().min(160)]
                );
                show(&l.children, depth + 1);
            }
        }
        show(&m.layers, 0);
        println!("{notes:?}, {} files in {}", files.len(), out.display());
        merged_image(Path::new(&path), &ctx()).unwrap().save(out.join("photoshop.png")).unwrap();
        // Our own flattening of the top-level pixel layers, to set beside Photoshop's.
        let mut ours = RgbaImage::new(m.width, m.height);
        let mut i = 0;
        for l in &m.layers {
            let image = load_png(&files[i]).unwrap();
            i += 1 + usize::from(l.mask.is_some());
            if matches!(l.kind.as_str(), "raster" | "fill") {
                let mut image = image;
                if l.mask.is_some() {
                    let mask: Vec<u8> = load_png(&files[i - 1]).unwrap().pixels().map(|p| p[3]).collect();
                    mask_alpha(&mut image, (l.x, l.y), &mask, (m.width, m.height));
                }
                composite(&mut ours, &image, l, &ctx()).unwrap();
            }
        }
        ours.save(out.join("ours.png")).unwrap();
        // Back out again, as PSD and PSB: files and masks in tree order.
        fn split(
            layers: &[ProjectLayer],
            paths: &[PathBuf],
            i: &mut usize,
            files: &mut Vec<PathBuf>,
            masks: &mut Vec<Option<PathBuf>>,
        ) {
            for l in layers {
                files.push(paths[*i].clone());
                *i += 1;
                masks.push(l.mask.as_ref().map(|_| {
                    *i += 1;
                    paths[*i - 1].clone()
                }));
                split(&l.children, paths, i, files, masks);
            }
        }
        let (mut layer_files, mut masks) = (Vec::new(), Vec::new());
        split(&m.layers, &files, &mut 0, &mut layer_files, &mut masks);
        for ext in ["psd", "psb"] {
            let saved = save_psd_with_merged(
                &out.join(format!("roundtrip.{ext}")),
                &m,
                &layer_files,
                &masks,
                None,
                &ctx(),
            )
            .unwrap();
            println!("{ext}: {saved:?}");
        }
    }
}
