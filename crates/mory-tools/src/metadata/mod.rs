//! Metadata — see and strip hidden data in files. Spec: docs/tools/metadata.md.
//!
//! Images (JPEG, PNG, WebP) are handled here, block by block, never
//! re-encoding pixels (`blocks`). Video and audio go through the FFmpeg pack
//! (`av`). Stripping always keeps what changes how the picture looks:
//!
//! * the EXIF orientation (as a one-field EXIF): the pixels are stored
//!   turned and only the tag sets them upright, so "applying" it would mean
//!   re-encoding (D-008, D-032);
//! * a non-sRGB ICC profile: without it a P3 / Adobe RGB photo looks dull.

pub mod av;
pub mod blocks;
pub mod exif_block;

use std::fs;
use std::path::Path;

use image::ImageReader;
use mory_core::{media, JobContext, MoryResult};
use serde::{Deserialize, Serialize};

use blocks::{Block, Meta};
use exif_block::Keep;

/// What a strip removes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StripMode {
    /// Everything but orientation and a non-sRGB colour profile.
    #[default]
    All,
    /// Location only: EXIF GPS and an XMP packet that has GPS in it.
    Gps,
    /// Camera, lens, serial numbers and shot settings.
    Camera,
    /// Everything but the EXIF copyright and artist and the PNG
    /// `Copyright` / `Author` texts.
    KeepCopyright,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StripParams {
    #[serde(default)]
    pub mode: StripMode,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaField {
    pub name: String,
    pub value: String,
    /// Says where the photo was taken or who owns the camera.
    pub private: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaGroup {
    /// `file`, `exif`, `gps`, `xmp`, `iptc`, `icc`, `text`, `comment`,
    /// `other`, `tags`; the UI titles groups by id.
    pub id: String,
    pub fields: Vec<MetaField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataReport {
    pub groups: Vec<MetaGroup>,
    /// Where it was taken, for the "copy a map link" button.
    pub position: Option<GeoPoint>,
    /// Strip modes this file supports (video and audio: only `all`).
    pub modes: Vec<StripMode>,
    /// Width and height, when the file is an image.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StripOutcome {
    pub bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Image formats whose metadata is read and stripped here.
pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "jfif", "png", "apng", "webp"];

pub fn is_image(path: &Path) -> bool {
    IMAGE_EXTENSIONS.contains(&media::extension(path).as_str())
}

fn field(name: impl Into<String>, value: impl Into<String>, private: bool) -> MetaField {
    MetaField { name: name.into(), value: value.into(), private }
}

fn push_group(groups: &mut Vec<MetaGroup>, id: &str, fields: Vec<MetaField>) {
    if !fields.is_empty() {
        groups.push(MetaGroup { id: id.into(), fields });
    }
}

pub(crate) fn format_bytes(n: u64) -> String {
    match n {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / f64::from(1u32 << 20)),
        n if n >= 1 << 10 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{n} B"),
    }
}

// ---- reading -----------------------------------------------------------------------

/// The ICC profile split across JPEG segments, joined in order.
fn joined_icc(blocks: &[Block]) -> Option<Vec<u8>> {
    let mut pieces: Vec<(u8, &[u8])> = blocks
        .iter()
        .filter_map(|b| match &b.meta {
            Some(Meta::Icc { index, data, .. }) => Some((*index, data.as_slice())),
            _ => None,
        })
        .collect();
    if pieces.is_empty() {
        return None;
    }
    pieces.sort_by_key(|p| p.0);
    Some(pieces.into_iter().flat_map(|p| p.1.iter().copied()).collect())
}

/// The profile's own name: ICC v2 `desc` (ASCII) or v4 `mluc` (UTF-16BE).
pub fn icc_description(icc: &[u8]) -> Option<String> {
    let u32_at =
        |at: usize| icc.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let count = u32_at(128)?;
    for i in 0..count.min(256) {
        let entry = 132 + i * 12;
        if icc.get(entry..entry + 4)? != b"desc" {
            continue;
        }
        let (offset, size) = (u32_at(entry + 4)?, u32_at(entry + 8)?);
        let tag = icc.get(offset..offset + size)?;
        return match tag.get(0..4)? {
            b"desc" => {
                let len = u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) as usize;
                let text = tag.get(12..12 + len)?;
                Some(String::from_utf8_lossy(text).trim_end_matches('\0').to_string())
            }
            b"mluc" => {
                let len = u32::from_be_bytes(tag.get(20..24)?.try_into().ok()?) as usize;
                let at = u32::from_be_bytes(tag.get(24..28)?.try_into().ok()?) as usize;
                let units: Vec<u16> = tag
                    .get(at..at + len)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c))
                    .collect();
                Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
            }
            _ => None,
        };
    }
    None
}

/// XMP properties as `prefix:Name` → value; lists joined with "; ".
fn xmp_fields(packet: &[u8]) -> Vec<MetaField> {
    let text = String::from_utf8_lossy(packet);
    // Packets are wrapped in <?xpacket?> and may carry padding after it.
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return vec![field("XMP", format!("({} bytes, unreadable)", packet.len()), false)];
    };
    let qualified = |n: roxmltree::Node| {
        let prefix = n.lookup_prefix(n.tag_name().namespace().unwrap_or("")).unwrap_or("");
        format!("{prefix}:{}", n.tag_name().name())
    };
    let skip = |name: &str| name.starts_with("rdf:") || name.starts_with("x:") || name == ":xmpmeta";
    let mut out: Vec<MetaField> = Vec::new();
    let mut add = |name: String, value: &str| {
        let value = value.trim();
        if value.is_empty() || skip(&name) {
            return;
        }
        let private = ["GPS", "SerialNumber", "OwnerName"].iter().any(|k| name.contains(k));
        match out.iter_mut().find(|f| f.name == name) {
            Some(f) => {
                f.value.push_str("; ");
                f.value.push_str(value);
            }
            None => out.push(field(name, value, private)),
        }
    };
    for node in doc.descendants().filter(|n| n.is_element()) {
        for a in node.attributes() {
            let ns = a.namespace().unwrap_or("");
            let prefix = node.lookup_prefix(ns).unwrap_or("");
            if !prefix.is_empty() {
                add(format!("{prefix}:{}", a.name()), a.value());
            }
        }
        // Text belongs to the nearest ancestor that is a property, not RDF scaffolding.
        if let Some(text) = node.children().find(|c| c.is_text()).and_then(|c| c.text()) {
            if node.children().all(|c| !c.is_element()) {
                let owner = node.ancestors().find(|a| a.is_element() && !skip(&qualified(*a)));
                if let Some(owner) = owner {
                    add(qualified(owner), text);
                }
            }
        }
    }
    out
}

/// IPTC-IIM datasets from Photoshop image resource 0x0404.
fn iptc_fields(resources: &[u8]) -> Vec<MetaField> {
    let mut iim: &[u8] = &[];
    let mut pos = 0;
    while pos + 12 <= resources.len() && &resources[pos..pos + 4] == b"8BIM" {
        let id = u16::from_be_bytes([resources[pos + 4], resources[pos + 5]]);
        let name_len = usize::from(resources[pos + 6]);
        let name_end = pos + 6 + ((name_len + 2) & !1);
        let Some(size) = resources.get(name_end..name_end + 4) else { break };
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let data_end = (name_end + 4 + size).min(resources.len());
        if id == 0x0404 {
            iim = &resources[name_end + 4..data_end];
        }
        pos = name_end + 4 + ((size + 1) & !1);
    }
    let name = |ds: u8| match ds {
        5 => "ObjectName",
        25 => "Keywords",
        40 => "SpecialInstructions",
        55 => "DateCreated",
        60 => "TimeCreated",
        80 => "By-line",
        85 => "By-lineTitle",
        90 => "City",
        92 => "Sub-location",
        95 => "Province-State",
        101 => "Country",
        103 => "OriginalTransmissionReference",
        105 => "Headline",
        110 => "Credit",
        115 => "Source",
        116 => "CopyrightNotice",
        120 => "Caption-Abstract",
        122 => "Writer-Editor",
        _ => "",
    };
    let mut out: Vec<MetaField> = Vec::new();
    let mut at = 0;
    while at + 5 <= iim.len() && iim[at] == 0x1C {
        let (record, ds) = (iim[at + 1], iim[at + 2]);
        let len = usize::from(u16::from_be_bytes([iim[at + 3], iim[at + 4]]));
        let Some(value) = iim.get(at + 5..at + 5 + len) else { break };
        at += 5 + len;
        let label = name(ds);
        if record != 2 || label.is_empty() {
            continue;
        }
        let value = String::from_utf8_lossy(value).into_owned();
        let private = matches!(ds, 90 | 92 | 95 | 101);
        match out.iter_mut().find(|f| f.name == label) {
            Some(f) => {
                f.value.push_str("; ");
                f.value.push_str(&value);
            }
            None => out.push(field(label, value, private)),
        }
    }
    out
}

/// Size and pixel format, read from the header only.
fn pixel_facts(path: &Path) -> Option<(u32, u32, image::ColorType)> {
    use image::ImageDecoder;
    let decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    Some((w, h, decoder.color_type()))
}

fn image_report(path: &Path, data: &[u8], parsed: &blocks::Parsed) -> MetadataReport {
    let mut file = vec![
        field("Format", media::extension(path).to_uppercase(), false),
        field("Size", format_bytes(data.len() as u64), false),
    ];
    let (mut width, mut height) = (None, None);
    if let Some((w, h, color)) = pixel_facts(path) {
        (width, height) = (Some(w), Some(h));
        file.push(field("Dimensions", format!("{w} × {h}"), false));
        file.push(field(
            "Color",
            format!(
                "{color:?}, {} bit per channel{}",
                color.bits_per_pixel() / u16::from(color.channel_count()),
                if color.has_alpha() { ", alpha" } else { "" }
            ),
            false,
        ));
    }
    let mut groups = vec![MetaGroup { id: "file".into(), fields: file }];
    let (mut exif, mut gps, mut xmp, mut iptc, mut text, mut comment, mut other) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut position = None;
    for block in &parsed.blocks {
        match &block.meta {
            Some(Meta::Exif(tiff)) => match exif_block::parse(tiff) {
                Some(p) => {
                    position = position.or(p.position.map(|(lat, lon)| GeoPoint { lat, lon }));
                    for f in p.fields {
                        let target = if f.gps { &mut gps } else { &mut exif };
                        target.push(field(f.name, f.value, f.private));
                    }
                }
                None => exif.push(field("EXIF", format!("({} bytes, unreadable)", tiff.len()), false)),
            },
            Some(Meta::Xmp(packet)) => xmp.extend(xmp_fields(packet)),
            Some(Meta::XmpExtension) => {
                xmp.push(field("Extended XMP", format_bytes(block.raw.len() as u64), false))
            }
            Some(Meta::Photoshop(res)) => iptc.extend(iptc_fields(res)),
            Some(Meta::Comment(c)) => comment.push(field("Comment", String::from_utf8_lossy(c), false)),
            Some(Meta::Text { keyword, text: t }) => text.push(field(keyword.clone(), t.clone(), false)),
            Some(Meta::Other(name)) => {
                other.push(field(name.clone(), format_bytes(block.raw.len() as u64), false))
            }
            Some(Meta::Icc { .. }) | None => {}
        }
    }
    push_group(&mut groups, "exif", exif);
    push_group(&mut groups, "gps", gps);
    push_group(&mut groups, "xmp", xmp);
    push_group(&mut groups, "iptc", iptc);
    if let Some(icc) = joined_icc(&parsed.blocks) {
        let name = icc_description(&icc).unwrap_or_else(|| "?".into());
        push_group(
            &mut groups,
            "icc",
            vec![field("Profile", name, false), field("Size", format_bytes(icc.len() as u64), false)],
        );
    }
    push_group(&mut groups, "text", text);
    push_group(&mut groups, "comment", comment);
    push_group(&mut groups, "other", other);
    MetadataReport {
        groups,
        position,
        modes: vec![StripMode::All, StripMode::Gps, StripMode::Camera, StripMode::KeepCopyright],
        width,
        height,
    }
}

/// Everything readable in a JPEG, PNG or WebP.
pub fn read_image(path: &Path) -> MoryResult<MetadataReport> {
    let data = fs::read(path)?;
    let parsed = blocks::parse(&data)?;
    Ok(image_report(path, &data, &parsed))
}

// ---- stripping ---------------------------------------------------------------------

/// Things in XMP that describe the camera.
const XMP_CAMERA: &[&str] = &["tiff:Make", "tiff:Model", "aux:", "exifEX:Lens", "exifEX:BodySerial"];

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// The file's blocks after a strip in `mode`.
fn strip_blocks(parsed: &blocks::Parsed, mode: StripMode) -> Vec<Block> {
    use StripMode::*;
    let srgb = joined_icc(&parsed.blocks).is_some_and(|icc| crate::compress::is_srgb(&icc));
    let all_or_copyright = matches!(mode, All | KeepCopyright);
    let mut out = Vec::with_capacity(parsed.blocks.len());
    for block in &parsed.blocks {
        let keep = match &block.meta {
            None => true,
            Some(Meta::Exif(tiff)) => {
                let keep = match mode {
                    All => Keep::Orientation,
                    Gps => Keep::NoGps,
                    Camera => Keep::NoCamera,
                    KeepCopyright => Keep::Copyright,
                };
                if let Some(rebuilt) = exif_block::rebuild(tiff, keep) {
                    out.push(blocks::exif_block(parsed.format, &rebuilt));
                }
                false
            }
            Some(Meta::Xmp(packet)) => match mode {
                All | KeepCopyright => false,
                Gps => !contains(packet, "GPS"),
                Camera => !XMP_CAMERA.iter().any(|k| contains(packet, k)),
            },
            Some(Meta::Icc { .. }) => !(all_or_copyright && srgb),
            Some(Meta::Text { keyword, .. }) => match mode {
                All => false,
                KeepCopyright => matches!(keyword.as_str(), "Copyright" | "Author"),
                Gps | Camera => true,
            },
            Some(Meta::XmpExtension | Meta::Photoshop(_) | Meta::Comment(_) | Meta::Other(_)) => {
                !all_or_copyright
            }
        };
        if keep {
            out.push(block.clone());
        }
    }
    out
}

/// Image bytes with the metadata `mode` removes cut out; pixels untouched.
pub fn strip_image_bytes(data: &[u8], mode: StripMode) -> MoryResult<Vec<u8>> {
    let parsed = blocks::parse(data)?;
    Ok(blocks::assemble(parsed.format, &strip_blocks(&parsed, mode)))
}

/// Strips an image file into `output` (same format).
pub fn strip_image(
    input: &Path,
    output: &Path,
    params: &StripParams,
    ctx: &JobContext,
) -> MoryResult<StripOutcome> {
    ctx.check()?;
    let data = fs::read(input)?;
    let stripped = strip_image_bytes(&data, params.mode)?;
    ctx.check()?;
    fs::write(output, &stripped)?;
    ctx.progress(1.0);
    let (width, height) =
        crate::imageio::dimensions(output).map_or((None, None), |(w, h)| (Some(w), Some(h)));
    Ok(StripOutcome { bytes: stripped.len() as u64, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn jpeg_with_everything() -> Vec<u8> {
        let mut plain = Vec::new();
        RgbImage::from_pixel(8, 8, Rgb([200, 30, 30]))
            .write_to(&mut std::io::Cursor::new(&mut plain), image::ImageFormat::Jpeg)
            .unwrap();
        let xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="55,45N"><dc:creator><rdf:Seq><rdf:li>Ann</rdf:li><rdf:li>Bob</rdf:li></rdf:Seq></dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let mut iim = vec![0x1C, 2, 116, 0, 2, b'M', b'e'];
        iim.extend([0x1C, 2, 90, 0, 3, b'R', b'i', b'o']);
        let mut ps = b"Photoshop 3.0\08BIM\x04\x04\0\0".to_vec();
        ps.extend((iim.len() as u32).to_be_bytes());
        ps.extend(&iim);
        let mut out = plain[..2].to_vec();
        out.extend(blocks::jpeg_segment(
            0xE1,
            &[b"Exif\0\0".as_slice(), &exif_block::tests::sample()].concat(),
        ));
        out.extend(blocks::jpeg_segment(0xE1, &[b"http://ns.adobe.com/xap/1.0/\0".as_slice(), xmp].concat()));
        out.extend(blocks::jpeg_segment(0xED, &ps));
        out.extend(blocks::jpeg_segment(0xFE, b"shot on holiday"));
        out.extend(&plain[2..]);
        out
    }

    fn group<'a>(r: &'a MetadataReport, id: &str) -> Option<&'a MetaGroup> {
        r.groups.iter().find(|g| g.id == id)
    }

    fn report(bytes: &[u8], ext: &str) -> MetadataReport {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("a.{ext}"));
        fs::write(&path, bytes).unwrap();
        read_image(&path).unwrap()
    }

    #[test]
    fn reads_every_group_of_a_jpeg() {
        let r = report(&jpeg_with_everything(), "jpg");
        assert!(group(&r, "file").unwrap().fields.iter().any(|f| f.value == "8 × 8"));
        assert!(group(&r, "exif").unwrap().fields.iter().any(|f| f.name == "Model"));
        assert!(group(&r, "gps").unwrap().fields.iter().all(|f| f.private));
        let xmp = group(&r, "xmp").unwrap();
        assert!(xmp.fields.iter().any(|f| f.name == "dc:creator" && f.value == "Ann; Bob"));
        assert!(xmp.fields.iter().any(|f| f.name == "exif:GPSLatitude" && f.private));
        let iptc = group(&r, "iptc").unwrap();
        assert!(iptc.fields.iter().any(|f| f.name == "CopyrightNotice" && f.value == "Me"));
        assert!(iptc.fields.iter().any(|f| f.name == "City" && f.private));
        assert_eq!(group(&r, "comment").unwrap().fields[0].value, "shot on holiday");
        assert!(r.position.is_some());
    }

    #[test]
    fn strip_all_keeps_pixels_and_orientation_only() {
        let data = jpeg_with_everything();
        let stripped = strip_image_bytes(&data, StripMode::All).unwrap();
        let r = report(&stripped, "jpg");
        let ids: Vec<&str> = r.groups.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["file", "exif"]);
        assert_eq!(group(&r, "exif").unwrap().fields.len(), 1);
        assert!(r.position.is_none());
        // Same pixels, byte for byte: the scan data is untouched.
        let tail = |d: &[u8]| d[d.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap()..].to_vec();
        assert_eq!(tail(&stripped), tail(&data));
        assert!(stripped.len() < data.len());
    }

    #[test]
    fn strip_gps_only() {
        let stripped = strip_image_bytes(&jpeg_with_everything(), StripMode::Gps).unwrap();
        let r = report(&stripped, "jpg");
        assert!(group(&r, "gps").is_none() && r.position.is_none());
        // The XMP had a GPS field, so it went; IPTC and the comment stay.
        assert!(group(&r, "xmp").is_none());
        assert!(group(&r, "iptc").is_some() && group(&r, "comment").is_some());
        assert!(group(&r, "exif").unwrap().fields.iter().any(|f| f.name == "Model"));
    }

    #[test]
    fn png_texts_and_webp_flags() {
        let mut png = Vec::new();
        RgbImage::new(4, 4).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let iend = png.len() - 12;
        let mut with = png[..iend].to_vec();
        with.extend(blocks::png_chunk(b"tEXt", b"parameters\0a cat, steps: 20"));
        with.extend(blocks::png_chunk(b"tEXt", b"Copyright\0Me"));
        with.extend(&png[iend..]);
        let r = report(&with, "png");
        let text = group(&r, "text").unwrap();
        assert!(text.fields.iter().any(|f| f.name == "parameters" && f.value == "a cat, steps: 20"));
        let kept = report(&strip_image_bytes(&with, StripMode::KeepCopyright).unwrap(), "png");
        assert_eq!(group(&kept, "text").unwrap().fields.len(), 1);
        assert!(group(&report(&strip_image_bytes(&with, StripMode::All).unwrap(), "png"), "text").is_none());
        image::load_from_memory(&strip_image_bytes(&with, StripMode::All).unwrap()).unwrap();

        // WebP: an EXIF chunk behind VP8X, flag set; strip clears both.
        let vp8l = {
            let mut out = Vec::new();
            image::RgbaImage::new(2, 2)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::WebP)
                .unwrap();
            out[12..].to_vec()
        };
        // VP8X with the EXIF flag set.
        let mut vp8x = vec![0x08, 0, 0, 0];
        vp8x.extend([1, 0, 0, 1, 0, 0]);
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend(blocks::webp_chunk(b"VP8X", &vp8x));
        webp.extend(&vp8l);
        webp.extend(blocks::webp_chunk(b"EXIF", &exif_block::tests::sample()));
        let size = (webp.len() - 8) as u32;
        webp[4..8].copy_from_slice(&size.to_le_bytes());
        assert!(group(&report(&webp, "webp"), "gps").is_some());
        let stripped = strip_image_bytes(&webp, StripMode::Gps).unwrap();
        assert_eq!(&stripped[4..8], &((stripped.len() - 8) as u32).to_le_bytes());
        assert!(group(&report(&stripped, "webp"), "gps").is_none());
        let all = strip_image_bytes(&webp, StripMode::All).unwrap();
        // Orientation 6 stays, so the EXIF flag stays too.
        assert_eq!(all[20] & 0x08, 0x08);
        image::load_from_memory(&all).unwrap();
    }

    #[test]
    fn icc_names_v2_and_v4() {
        let mut v2 = vec![0u8; 128];
        v2.extend(1u32.to_be_bytes());
        v2.extend(b"desc");
        v2.extend(144u32.to_be_bytes());
        let mut tag = b"desc\0\0\0\0".to_vec();
        tag.extend(10u32.to_be_bytes());
        tag.extend(b"Display P3");
        v2.extend((tag.len() as u32).to_be_bytes());
        v2.extend(&tag);
        assert_eq!(icc_description(&v2).as_deref(), Some("Display P3"));

        let mut v4 = vec![0u8; 128];
        v4.extend(1u32.to_be_bytes());
        v4.extend(b"desc");
        v4.extend(144u32.to_be_bytes());
        let name: Vec<u8> = "sRGB".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let mut tag = b"mluc\0\0\0\0".to_vec();
        tag.extend(1u32.to_be_bytes());
        tag.extend(12u32.to_be_bytes());
        tag.extend(b"enUS");
        tag.extend((name.len() as u32).to_be_bytes());
        tag.extend(28u32.to_be_bytes());
        tag.extend(&name);
        v4.extend((tag.len() as u32).to_be_bytes());
        v4.extend(&tag);
        assert_eq!(icc_description(&v4).as_deref(), Some("sRGB"));
    }
}
