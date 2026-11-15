// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/psd/src/{layer,compression,pixels,builder,tagged}.rs
// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/codecs/src/lab.rs
//! Bounded PSD v1 raster interchange. File order is bottom-to-top. Group
//! containers are discarded; non-RGB/8 documents import their merged preview.
//! Composite blending follows https://www.w3.org/TR/compositing-1/#blending .

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{Rgba, RgbaImage};
use mory_core::{JobContext, MoryResult};
use serde::Serialize;

use super::{
    invalid, load_png,
    project::{ProjectLayer, ProjectManifest},
    MAX_PIXELS,
};
use crate::imageio::img_err;

const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_PIXELS: u64 = 512_000_000;
const MAX_LAYERS: usize = 256;
static SAVE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PsdNotes {
    /// Missing raster layers and unknown blend modes replaced by normal.
    pub skipped: u32,
    pub flattened_groups: u32,
    pub used_composite: bool,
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
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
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
    fn section(&mut self) -> MoryResult<Reader<'a>> {
        let len = self.u32()? as usize;
        Ok(Self::new(self.take(len)?))
    }
}

#[derive(Clone, Copy)]
struct Header {
    width: u32,
    height: u32,
    channels: usize,
    depth: u16,
    mode: u16,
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
    if r.take(4)? != b"8BPS" || r.u16()? != 1 {
        return Err(invalid("expected PSD version 1 (PSB is not supported)"));
    }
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
    Ok(Header { width, height, channels, depth, mode })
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
        channels.push((r.i16()?, r.u32()? as usize, &[][..]));
    }
    if r.take(4)? != b"8BIM" {
        return Err(invalid("invalid PSD blend signature"));
    }
    let key = r.array::<4>()?;
    let blend = BLENDS.iter().find(|(k, _)| **k == key).map(|(_, name)| *name);
    let opacity = f32::from(r.u8()?) / 255.0;
    // The editor has no clipping or masks: both are baked into the layer's alpha.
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
    let mut locked = flags & 1 != 0;
    while extra.rest().len() >= 12 {
        let sig = extra.take(4)?;
        if sig != b"8BIM" && sig != b"8B64" {
            break;
        }
        let key = extra.array::<4>()?;
        let mut block = extra.section()?;
        match &key {
            b"luni" => {
                let chars = block.u32()? as usize;
                if chars > 4096 {
                    return Err(invalid("PSD layer name exceeds 4096 characters"));
                }
                let units = (0..chars).map(|_| block.u16()).collect::<MoryResult<Vec<_>>>()?;
                name = String::from_utf16_lossy(&units);
            }
            b"lsct" | b"lsdk" => {
                section = block.u32()?;
            }
            b"lspf" => {
                locked |= block.u32()? != 0;
            }
            _ => {}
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

/// Rows `rows` and columns `cols` of one 8-bit plane of `width` x `height`:
/// a layer far bigger than the canvas is decoded only where it can be seen.
fn decode_plane_part(
    data: &[u8],
    width: u32,
    height: u32,
    rows: Range<usize>,
    cols: Range<usize>,
    ctx: &JobContext,
) -> MoryResult<Vec<u8>> {
    let (w, h) = (width as usize, height as usize);
    let mut out = Vec::new();
    out.try_reserve_exact(rows.len() * cols.len())
        .map_err(|_| invalid("not enough memory for PSD channels"))?;
    let mut r = Reader::new(data);
    match r.u16()? {
        0 => {
            r.take(rows.start * w)?;
            for _ in rows {
                ctx.check()?;
                out.extend_from_slice(&r.take(w)?[cols.clone()]);
            }
        }
        1 => {
            let lengths = (0..h).map(|_| r.u16().map(usize::from)).collect::<MoryResult<Vec<_>>>()?;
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
        _ => {
            let all = decode_planes(data, width, height, 8, 1, ctx)?;
            for y in rows {
                out.extend_from_slice(&all[y * w + cols.start..y * w + cols.end]);
            }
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
            let lengths = (0..rows).map(|_| r.u16().map(usize::from)).collect::<MoryResult<Vec<_>>>()?;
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

/// A layer's pixels and where they go, its mask baked into the alpha. A layer
/// too big for the editor keeps only the part over the canvas.
fn layer_pixels(
    record: &Record<'_>,
    canvas: (u32, u32),
    ctx: &JobContext,
) -> MoryResult<Option<(RgbaImage, i32, i32)>> {
    if record.width == 0
        || record.height == 0
        || (0..3).any(|id| !record.channels.iter().any(|(c, n, _)| *c == id && *n > 2))
    {
        return Ok(None);
    }
    let (lx, ly) = (i64::from(record.layer.x), i64::from(record.layer.y));
    let (mut cols, mut rows) = (0..record.width as usize, 0..record.height as usize);
    if dimensions(record.width, record.height).is_err() {
        cols = overlap(lx, record.width, 0, i64::from(canvas.0));
        rows = overlap(ly, record.height, 0, i64::from(canvas.1));
        if cols.is_empty() || rows.is_empty() {
            return Ok(None);
        }
    }
    let (w, h) = (cols.len() as u32, rows.len() as u32);
    dimensions(w, h)?;
    let (x, y) = (lx + cols.start as i64, ly + rows.start as i64);
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
    for (id, _, data) in &record.channels {
        let channel = match *id {
            -1 => 3,
            0..=2 => *id as usize,
            _ => continue,
        };
        let decoded = decode_plane_part(data, record.width, record.height, rows.clone(), cols.clone(), ctx)?;
        for (p, v) in out.pixels_mut().zip(decoded) {
            p[channel] = v;
        }
    }
    let mask_data = record.channels.iter().find(|(c, n, _)| *c == -2 && *n > 2);
    if let (Some(mask), Some((_, _, data))) = (record.mask, mask_data) {
        // Only the part of the mask under the layer is decoded.
        let (mx0, my0) = (i64::from(mask.x), i64::from(mask.y));
        let mc = overlap(mx0, mask.width, x, x + i64::from(w));
        let mr = overlap(my0, mask.height, y, y + i64::from(h));
        let plane = if mc.is_empty() || mr.is_empty() {
            Vec::new()
        } else {
            decode_plane_part(data, mask.width, mask.height, mr.clone(), mc.clone(), ctx)?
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
    let bytes = decode_planes(data, h.width, h.height, h.depth, h.channels, ctx)?;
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

pub fn open_psd(
    path: &Path,
    out_dir: &Path,
    ctx: &JobContext,
) -> MoryResult<(ProjectManifest, Vec<PathBuf>, PsdNotes)> {
    ctx.check()?;
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(invalid("PSD exceeds 2 GiB"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid("PSD exceeds 2 GiB"));
    }
    let mut r = Reader::new(&bytes);
    let h = header(&mut r)?;
    let palette = r.section()?;
    r.section()?; // Image resources: no ICC transform in the raster editor.
    let mut layer_mask = r.section()?;
    let mut records = Vec::new();
    let mut merged_alpha = false;
    if !layer_mask.rest().is_empty() {
        let mut info = layer_mask.section()?;
        if !info.rest().is_empty() {
            let count = info.i16()?;
            merged_alpha = count < 0;
            if count.unsigned_abs() as usize > MAX_LAYERS * 3 {
                return Err(invalid("too many PSD layer records"));
            }
            for _ in 0..count.unsigned_abs() {
                ctx.check()?;
                records.push(record(&mut info)?);
            }
            for rec in &mut records {
                for (_, len, data) in &mut rec.channels {
                    *data = info.take(*len)?;
                }
            }
        }
        // Negative count or explicit merged-transparency block; spot channels alone are not alpha.
        if !layer_mask.rest().is_empty() {
            layer_mask.section()?; // Global mask.
            while layer_mask.rest().len() >= 12 {
                if layer_mask.take(4)? != b"8BIM" {
                    break;
                }
                let key = layer_mask.array::<4>()?;
                let block = layer_mask.section()?;
                if matches!(&key, b"Mtrn" | b"Mt16" | b"Mt32") {
                    merged_alpha = true;
                }
                if matches!(&key, b"Lr16" | b"Lr32") && block.rest().len() >= 2 {
                    merged_alpha |= i16::from_be_bytes(block.rest()[..2].try_into().expect("count")) < 0;
                }
                let pad = (4 - block.data.len() % 4) % 4;
                layer_mask.take(pad)?;
            }
        }
    }
    let mut notes = PsdNotes::default();
    let mut manifest = ProjectManifest { version: 1, width: h.width, height: h.height, layers: Vec::new() };
    let mut paths = Vec::new();
    fs::create_dir_all(out_dir)?;
    let result = (|| {
        let mut pixels = 0u64;
        if h.depth == 8 && h.mode == 3 {
            let count = records.len().max(1);
            // What clipped layers are cut by: the last unclipped layer under them.
            let mut base: Option<(RgbaImage, (i32, i32), bool)> = None;
            for rec in records {
                ctx.check()?;
                if rec.section != 0 {
                    if rec.section == 1 || rec.section == 2 {
                        notes.flattened_groups += 1;
                    }
                    base = None;
                    continue;
                }
                if rec.unknown_blend {
                    notes.skipped += 1;
                }
                let decoded = layer_pixels(&rec, (h.width, h.height), ctx)?;
                if let Some((image, ..)) = &decoded {
                    pixels += u64::from(image.width()) * u64::from(image.height());
                    if pixels > MAX_TOTAL_PIXELS {
                        return Err(invalid("PSD exceeds 512 megapixels across layers"));
                    }
                }
                let Some((mut image, x, y)) = decoded else {
                    if !rec.clipped {
                        base = None;
                    }
                    notes.skipped += 1;
                    continue;
                };
                if manifest.layers.len() >= MAX_LAYERS {
                    return Err(invalid("PSD exceeds 256 raster layers"));
                }
                let mut layer = rec.layer;
                (layer.x, layer.y) = (x, y);
                if !rec.clipped {
                    base = Some((image.clone(), (x, y), layer.visible));
                } else if let Some((b, at, visible)) = &base {
                    clip_to(&mut image, (x, y), b, *at);
                    // A hidden base hides what is clipped to it.
                    layer.visible &= *visible;
                }
                stage_layer(out_dir, &mut manifest, &mut paths, layer, &image)?;
                ctx.progress(0.1 + 0.8 * manifest.layers.len() as f32 / count as f32);
            }
        }
        if manifest.layers.is_empty() {
            notes.used_composite = true;
            let image = composite_pixels(h, palette.data, r.rest(), merged_alpha, ctx)?;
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
            stage_layer(out_dir, &mut manifest, &mut paths, layer, &image)?;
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
    ctx.progress(1.0);
    Ok((manifest, paths, notes))
}

fn stage_layer(
    dir: &Path,
    manifest: &mut ProjectManifest,
    paths: &mut Vec<PathBuf>,
    mut layer: ProjectLayer,
    image: &RgbaImage,
) -> MoryResult<()> {
    let index = paths.len();
    let path = dir.join(format!("{index}.png"));
    let file = OpenOptions::new().write(true).create_new(true).open(&path)?;
    paths.push(path);
    image.write_to(&mut BufWriter::new(file), image::ImageFormat::Png).map_err(img_err)?;
    layer.file = format!("layers/{index}.png");
    manifest.layers.push(layer);
    Ok(())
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
fn dissolve_noise(x: u32, y: u32) -> f32 {
    let mut n = 0x6469_7373 ^ x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846c_a68b);
    n ^= n >> 16;
    (n >> 8) as f32 / 16_777_216.0
}

/// The mixed colour of a blend mode (the editor's blend.ts and its shader do the same).
fn blend(back: [f32; 3], source: [f32; 3], mode: &str) -> [f32; 3] {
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
fn patch32(out: &mut (impl Write + Seek), at: u64, value: u64) -> MoryResult<()> {
    let value = u32::try_from(value).map_err(|_| invalid("PSD section exceeds 4 GiB"))?;
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(at))?;
    put32(out, value)?;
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
    put32(out, bytes.len() as u32)?;
    out.write_all(bytes)?;
    if !bytes.len().is_multiple_of(2) {
        out.write_all(&[0])?;
    }
    Ok(())
}

fn write_record(
    out: &mut (impl Write + Seek),
    layer: &ProjectLayer,
    width: u32,
    height: u32,
) -> MoryResult<Vec<u64>> {
    for v in [
        layer.y,
        layer.x,
        layer.y.checked_add_unsigned(height).ok_or_else(|| invalid("PSD layer offset overflow"))?,
        layer.x.checked_add_unsigned(width).ok_or_else(|| invalid("PSD layer offset overflow"))?,
    ] {
        out.write_all(&v.to_be_bytes())?;
    }
    put16(out, 4)?;
    let mut patches = Vec::new();
    for id in [-1i16, 0, 1, 2] {
        out.write_all(&id.to_be_bytes())?;
        patches.push(out.stream_position()?);
        put32(out, 0)?;
    }
    out.write_all(b"8BIM")?;
    out.write_all(
        BLENDS.iter().find(|(_, n)| *n == layer.blend).ok_or_else(|| invalid("unknown blend mode"))?.0,
    )?;
    out.write_all(&[byte(layer.opacity), 0, u8::from(layer.locked) | if layer.visible { 0 } else { 2 }, 0])?;
    let mut extra = Vec::new();
    put32(&mut extra, 0)?;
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
    put32(out, extra.len() as u32)?;
    out.write_all(&extra)?;
    Ok(patches)
}

fn write_rle(
    out: &mut (impl Write + Seek),
    image: &RgbaImage,
    channels: &[usize],
    matte: bool,
    ctx: &JobContext,
) -> MoryResult<()> {
    put16(out, 1)?;
    let at = out.stream_position()?;
    let mut lengths = vec![0u8; image.height() as usize * channels.len() * 2];
    out.write_all(&lengths)?;
    let mut row = Vec::with_capacity(image.width() as usize);
    let mut packed = Vec::new();
    for (plane, &c) in channels.iter().enumerate() {
        for (y, pixels) in image.rows().enumerate() {
            ctx.check()?;
            row.clear();
            row.extend(pixels.map(|p| {
                if matte && c < 3 {
                    ((u32::from(p[c]) * u32::from(p[3]) + 255 * (255 - u32::from(p[3])) + 127) / 255) as u8
                } else {
                    p[c]
                }
            }));
            packed.clear();
            pack(&row, &mut packed);
            let len =
                u16::try_from(packed.len()).map_err(|_| invalid("PSD compressed row exceeds 65535 bytes"))?;
            let index = 2 * (plane * image.height() as usize + y);
            lengths[index..index + 2].copy_from_slice(&len.to_be_bytes());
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
    save_psd_with_merged(path, manifest, layer_pngs, None, ctx)
}

pub fn save_psd_with_merged(
    path: &Path,
    manifest: &ProjectManifest,
    layer_pngs: &[PathBuf],
    merged_path: Option<&Path>,
    ctx: &JobContext,
) -> MoryResult<()> {
    ctx.check()?;
    dimensions(manifest.width, manifest.height)?;
    if !(1..=2).contains(&manifest.version)
        || manifest.layers.len() != layer_pngs.len()
        || manifest.layers.len() > MAX_LAYERS
    {
        return Err(invalid("invalid PSD layer count or manifest version"));
    }
    let mut sizes = Vec::new();
    let mut pixels = 0;
    for (layer, path) in manifest.layers.iter().zip(layer_pngs) {
        ctx.check()?;
        if !layer.opacity.is_finite()
            || !(0.0..=1.0).contains(&layer.opacity)
            || layer.name.encode_utf16().count() > 4096
            || !BLENDS.iter().any(|(_, n)| *n == layer.blend)
        {
            return Err(invalid("invalid PSD layer metadata"));
        }
        let image = load_png(path)?;
        dimensions(image.width(), image.height())?;
        pixels += u64::from(image.width()) * u64::from(image.height());
        if pixels > MAX_TOTAL_PIXELS {
            return Err(invalid("PSD exceeds 512 megapixels across layers"));
        }
        sizes.push(image.dimensions());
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
        put16(&mut out, 1)?;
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
        put32(&mut out, resources.len() as u32)?;
        out.write_all(&resources)?;
        let mask_at = out.stream_position()?;
        put32(&mut out, 0)?;
        let info_at = out.stream_position()?;
        put32(&mut out, 0)?;
        out.write_all(&(-(manifest.layers.len() as i16)).to_be_bytes())?;
        let mut patches = Vec::new();
        for (layer, &(w, h)) in manifest.layers.iter().zip(&sizes) {
            patches.push(write_record(&mut out, layer, w, h)?);
        }
        let mut merged = RgbaImage::new(manifest.width, manifest.height);
        for (i, ((layer, path), patch)) in manifest.layers.iter().zip(layer_pngs).zip(patches).enumerate() {
            ctx.check()?;
            let image = load_png(path)?;
            if image.dimensions() != sizes[i] {
                return Err(invalid("layer dimensions changed while saving PSD"));
            }
            for (c, at) in [3, 0, 1, 2].into_iter().zip(patch) {
                let begin = out.stream_position()?;
                write_rle(&mut out, &image, &[c], false, ctx)?;
                let end = out.stream_position()?;
                patch32(&mut out, at, end - begin)?;
            }
            composite(&mut merged, &image, layer, ctx)?;
            if out.stream_position()? > MAX_FILE {
                return Err(invalid("PSD exceeds 2 GiB"));
            }
            ctx.progress(0.1 + 0.7 * (i + 1) as f32 / manifest.layers.len().max(1) as f32);
        }
        if let Some(path) = merged_path {
            merged = load_png(path)?;
            if merged.dimensions() != (manifest.width, manifest.height) {
                return Err(invalid("merged PSD preview dimensions do not match document"));
            }
        }
        if (out.stream_position()? - info_at - 4) % 2 != 0 {
            out.write_all(&[0])?;
        }
        let end = out.stream_position()?;
        patch32(&mut out, info_at, end - info_at - 4)?;
        put32(&mut out, 0)?; // Global layer mask.
        block(&mut out, b"Mtrn", &[])?;
        let end = out.stream_position()?;
        patch32(&mut out, mask_at, end - mask_at - 4)?;
        write_rle(&mut out, &merged, &[0, 1, 2, 3], true, ctx)?;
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
    result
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
}
