//! Metadata blocks inside JPEG, PNG and WebP files, found and cut out
//! without touching the compressed pixels.
//!
//! Each format is split into a list of [`Block`]s: the bytes of a segment /
//! chunk exactly as stored, plus what kind of metadata it carries (or `None`
//! for the structure the image needs). Writing the file back is the kept
//! blocks in order, so pixels stay bit-for-bit the same.

use mory_core::{MoryError, MoryResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    pub fn sniff(data: &[u8]) -> Option<Format> {
        if data.starts_with(&[0xFF, 0xD8]) {
            Some(Format::Jpeg)
        } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Png)
        } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
            Some(Format::Webp)
        } else {
            None
        }
    }
}

/// What a block holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meta {
    /// A TIFF structure (`II*\0` / `MM\0*`).
    Exif(Vec<u8>),
    /// An XMP packet (XML).
    Xmp(Vec<u8>),
    /// JPEG extended XMP: the tail of a packet too large for one segment.
    XmpExtension,
    /// Photoshop image resources (IPTC lives in resource 0x0404).
    Photoshop(Vec<u8>),
    /// A piece of an ICC profile: `index` of `count` (JPEG splits large
    /// profiles across segments; PNG and WebP have one, already inflated).
    Icc { index: u8, count: u8, data: Vec<u8> },
    /// JPEG `COM`.
    Comment(Vec<u8>),
    /// PNG `tEXt` / `zTXt` / `iTXt`, inflated.
    Text { keyword: String, text: String },
    /// Metadata we only name: `tIME`, JPEG `APP12 Ducky`, `MPF`, …
    Other(String),
}

#[derive(Debug, Clone)]
pub struct Block {
    /// The bytes as stored, header included.
    pub raw: Vec<u8>,
    /// `None` for structure the image needs (headers, tables, pixel data).
    pub meta: Option<Meta>,
}

pub struct Parsed {
    pub format: Format,
    pub blocks: Vec<Block>,
}

fn bad(what: &str) -> MoryError {
    MoryError::Image(format!("metadata: {what}"))
}

pub fn parse(data: &[u8]) -> MoryResult<Parsed> {
    let format =
        Format::sniff(data).ok_or_else(|| MoryError::Unsupported("not a JPEG, PNG or WebP".into()))?;
    let blocks = match format {
        Format::Jpeg => jpeg(data)?,
        Format::Png => png(data)?,
        Format::Webp => webp(data)?,
    };
    Ok(Parsed { format, blocks })
}

// ---- JPEG -----------------------------------------------------------------------

const XMP_SIG: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const XMP_EXT_SIG: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

fn jpeg(data: &[u8]) -> MoryResult<Vec<Block>> {
    let mut blocks = vec![Block { raw: data[..2].to_vec(), meta: None }];
    let mut pos = 2;
    loop {
        // Fill bytes (0xFF runs) may sit between segments.
        while data.get(pos) == Some(&0xFF) && data.get(pos + 1) == Some(&0xFF) {
            pos += 1;
        }
        if data.get(pos) != Some(&0xFF) {
            return Err(bad("broken JPEG segment"));
        }
        let marker = *data.get(pos + 1).ok_or_else(|| bad("truncated JPEG"))?;
        // Standalone markers have no length.
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            blocks.push(Block { raw: data[pos..pos + 2].to_vec(), meta: None });
            pos += 2;
            continue;
        }
        if marker == 0xD9 {
            blocks.push(Block { raw: data[pos..].to_vec(), meta: None });
            return Ok(blocks);
        }
        let len = data
            .get(pos + 2..pos + 4)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
            .ok_or_else(|| bad("truncated JPEG"))?;
        let end = pos + 2 + len;
        if len < 2 || end > data.len() {
            return Err(bad("JPEG segment past the end"));
        }
        if marker == 0xDA {
            // Start of scan: everything from here on is image data.
            blocks.push(Block { raw: data[pos..].to_vec(), meta: None });
            return Ok(blocks);
        }
        let payload = &data[pos + 4..end];
        blocks.push(Block { raw: data[pos..end].to_vec(), meta: jpeg_meta(marker, payload) });
        pos = end;
    }
}

fn jpeg_meta(marker: u8, p: &[u8]) -> Option<Meta> {
    match marker {
        0xE1 if p.starts_with(b"Exif\0\0") => Some(Meta::Exif(p[6..].to_vec())),
        0xE1 if p.starts_with(XMP_SIG) => Some(Meta::Xmp(p[XMP_SIG.len()..].to_vec())),
        0xE1 if p.starts_with(XMP_EXT_SIG) => Some(Meta::XmpExtension),
        0xED if p.starts_with(b"Photoshop 3.0\0") => Some(Meta::Photoshop(p[14..].to_vec())),
        0xE2 if p.starts_with(b"ICC_PROFILE\0") && p.len() >= 14 => {
            Some(Meta::Icc { index: p[12], count: p[13], data: p[14..].to_vec() })
        }
        0xFE => Some(Meta::Comment(p.to_vec())),
        // JFIF (APP0) and Adobe (APP14, colour transform) shape how the
        // pixels decode: structure, not metadata. A JFXX thumbnail is not.
        0xE0 if p.starts_with(b"JFIF\0") => None,
        0xEE if p.starts_with(b"Adobe") => None,
        0xE0..=0xEF => Some(Meta::Other(app_name(marker, p))),
        _ => None,
    }
}

/// `APP12 Ducky`: the marker and the printable start of its signature.
fn app_name(marker: u8, p: &[u8]) -> String {
    let sig: String = p.iter().take_while(|&&b| b.is_ascii_graphic()).take(24).map(|&b| b as char).collect();
    format!("APP{} {sig}", marker - 0xE0).trim_end().to_string()
}

pub fn jpeg_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let len = (payload.len() + 2) as u16;
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

// ---- PNG ------------------------------------------------------------------------

fn png(data: &[u8]) -> MoryResult<Vec<Block>> {
    let mut blocks = vec![Block { raw: data[..8].to_vec(), meta: None }];
    let mut pos = 8;
    while pos < data.len() {
        let head = data.get(pos..pos + 8).ok_or_else(|| bad("truncated PNG chunk"))?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let end = pos + 12 + len;
        if end > data.len() {
            return Err(bad("PNG chunk past the end"));
        }
        let kind: [u8; 4] = [head[4], head[5], head[6], head[7]];
        let body = &data[pos + 8..pos + 8 + len];
        blocks.push(Block { raw: data[pos..end].to_vec(), meta: png_meta(&kind, body) });
        pos = end;
        if &kind == b"IEND" {
            break;
        }
    }
    Ok(blocks)
}

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    // Generation workflows can be large, but not this large.
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, 64 << 20).ok()
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

fn png_meta(kind: &[u8; 4], body: &[u8]) -> Option<Meta> {
    let split = |b: &[u8]| b.iter().position(|&c| c == 0).map(|i| (latin1(&b[..i]), i + 1));
    match kind {
        b"eXIf" => Some(Meta::Exif(body.to_vec())),
        b"iCCP" => {
            let (_, at) = split(body)?;
            let data = inflate(body.get(at + 1..)?)?;
            Some(Meta::Icc { index: 1, count: 1, data })
        }
        b"tEXt" => {
            let (keyword, at) = split(body)?;
            Some(Meta::Text { keyword, text: latin1(&body[at..]) })
        }
        b"zTXt" => {
            let (keyword, at) = split(body)?;
            let text = latin1(&inflate(body.get(at + 1..)?)?);
            Some(Meta::Text { keyword, text })
        }
        b"iTXt" => {
            let (keyword, at) = split(body)?;
            let compressed = *body.get(at)? == 1;
            let rest = body.get(at + 2..)?;
            let lang_end = rest.iter().position(|&c| c == 0)?;
            let rest = &rest[lang_end + 1..];
            let tk_end = rest.iter().position(|&c| c == 0)?;
            let text = &rest[tk_end + 1..];
            let text = if compressed { inflate(text)? } else { text.to_vec() };
            if keyword == "XML:com.adobe.xmp" {
                return Some(Meta::Xmp(text));
            }
            Some(Meta::Text { keyword, text: String::from_utf8_lossy(&text).into_owned() })
        }
        b"tIME" => Some(Meta::Other("tIME".into())),
        _ => None,
    }
}

/// CRC-32 (ISO-HDLC) over a PNG chunk's type and data.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

pub fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out.extend_from_slice(&crc32(&out[4..]).to_be_bytes());
    out
}

// ---- WebP -----------------------------------------------------------------------

/// VP8X feature flags.
const WEBP_ICC: u8 = 0x20;
const WEBP_EXIF: u8 = 0x08;
const WEBP_XMP: u8 = 0x04;

fn webp(data: &[u8]) -> MoryResult<Vec<Block>> {
    let mut blocks = vec![Block { raw: data[..12].to_vec(), meta: None }];
    let mut pos = 12;
    while pos + 8 <= data.len() {
        let kind = &data[pos..pos + 4];
        let len = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
        let end = (pos + 8 + len + (len & 1)).min(data.len());
        if pos + 8 + len > data.len() {
            return Err(bad("WebP chunk past the end"));
        }
        let body = &data[pos + 8..pos + 8 + len];
        let meta = match kind {
            b"EXIF" => {
                // Some writers keep JPEG's "Exif\0\0" in front.
                let tiff = body.strip_prefix(b"Exif\0\0").unwrap_or(body);
                Some(Meta::Exif(tiff.to_vec()))
            }
            b"XMP " => Some(Meta::Xmp(body.to_vec())),
            b"ICCP" => Some(Meta::Icc { index: 1, count: 1, data: body.to_vec() }),
            _ => None,
        };
        blocks.push(Block { raw: data[pos..end].to_vec(), meta });
        pos = end;
    }
    Ok(blocks)
}

pub fn webp_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = kind.to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

// ---- writing back ----------------------------------------------------------------

/// The file made of `blocks`. For WebP the RIFF size and the VP8X flags are
/// set to what is left.
pub fn assemble(format: Format, blocks: &[Block]) -> Vec<u8> {
    let mut out: Vec<u8> = blocks.iter().flat_map(|b| b.raw.iter().copied()).collect();
    if format == Format::Webp {
        let has = |m: fn(&Meta) -> bool| blocks.iter().any(|b| b.meta.as_ref().is_some_and(m));
        let mut clear = 0u8;
        if !has(|m| matches!(m, Meta::Icc { .. })) {
            clear |= WEBP_ICC;
        }
        if !has(|m| matches!(m, Meta::Exif(_))) {
            clear |= WEBP_EXIF;
        }
        if !has(|m| matches!(m, Meta::Xmp(_))) {
            clear |= WEBP_XMP;
        }
        if out.len() >= 21 && &out[12..16] == b"VP8X" {
            out[20] &= !clear;
        }
        let size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&size.to_le_bytes());
    }
    out
}

/// A block of `format` that carries the TIFF structure `tiff`.
pub fn exif_block(format: Format, tiff: &[u8]) -> Block {
    let raw = match format {
        Format::Jpeg => jpeg_segment(0xE1, &[b"Exif\0\0".as_slice(), tiff].concat()),
        Format::Png => png_chunk(b"eXIf", tiff),
        Format::Webp => webp_chunk(b"EXIF", tiff),
    };
    Block { raw, meta: Some(Meta::Exif(tiff.to_vec())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_crc_matches_the_spec_example() {
        // IEND has a fixed CRC.
        assert_eq!(png_chunk(b"IEND", &[]), [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    }

    #[test]
    fn jpeg_segments_round_trip() {
        let mut data = vec![0xFF, 0xD8];
        data.extend(jpeg_segment(0xE0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0"));
        data.extend(jpeg_segment(0xE1, b"Exif\0\0MM\0*\0\0\0\x08\0\0\0\0\0\0"));
        data.extend(jpeg_segment(0xFE, b"hello"));
        data.extend([0xFF, 0xDA, 0, 2, 1, 2, 3, 0xFF, 0xD9]);
        let parsed = parse(&data).unwrap();
        assert_eq!(parsed.format, Format::Jpeg);
        assert!(matches!(parsed.blocks[2].meta, Some(Meta::Exif(_))));
        assert_eq!(parsed.blocks[3].meta, Some(Meta::Comment(b"hello".to_vec())));
        assert_eq!(assemble(Format::Jpeg, &parsed.blocks), data);
    }
}
