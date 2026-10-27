//! EXIF: the fields for the view, and a rebuilt TIFF structure with only the
//! fields a strip mode keeps.
//!
//! Rebuilding goes through `kamadak-exif`'s writer. The maker note and the
//! thumbnail never survive a rebuild: the maker note holds offsets into the
//! old structure (moved, it would point at garbage) and the thumbnail is the
//! uncropped original photo in miniature.

use std::io::Cursor;

use exif::{experimental::Writer, Context, Field, In, Reader, Tag, Value};

/// Tags that identify the camera, its owner or how the shot was taken.
const CAMERA: &[Tag] = &[
    Tag::Make,
    Tag::Model,
    Tag::BodySerialNumber,
    Tag::CameraOwnerName,
    Tag::LensMake,
    Tag::LensModel,
    Tag::LensSerialNumber,
    Tag::LensSpecification,
    Tag::ImageUniqueID,
    Tag::ExposureTime,
    Tag::FNumber,
    Tag::ExposureProgram,
    Tag::PhotographicSensitivity,
    Tag::ISOSpeed,
    Tag::ShutterSpeedValue,
    Tag::ApertureValue,
    Tag::BrightnessValue,
    Tag::ExposureBiasValue,
    Tag::MaxApertureValue,
    Tag::SubjectDistance,
    Tag::MeteringMode,
    Tag::LightSource,
    Tag::Flash,
    Tag::FocalLength,
    Tag::FocalLengthIn35mmFilm,
    Tag::WhiteBalance,
    Tag::ExposureMode,
    Tag::DigitalZoomRatio,
    Tag::SceneCaptureType,
    Tag::GainControl,
    Tag::Contrast,
    Tag::Saturation,
    Tag::Sharpness,
    Tag::SubjectDistanceRange,
    Tag::SensingMethod,
    Tag::FocalPlaneXResolution,
    Tag::FocalPlaneYResolution,
    Tag::FocalPlaneResolutionUnit,
];

/// Tags marked private in the view (GPS is private as a whole).
const PRIVATE: &[Tag] =
    &[Tag::BodySerialNumber, Tag::CameraOwnerName, Tag::LensSerialNumber, Tag::ImageUniqueID];

/// One field as the view shows it.
pub struct Shown {
    pub name: String,
    pub value: String,
    pub gps: bool,
    pub private: bool,
}

pub struct Parsed {
    pub fields: Vec<Shown>,
    /// Decimal degrees, when both coordinates are there.
    pub position: Option<(f64, f64)>,
    pub orientation: Option<u16>,
}

fn read(tiff: &[u8]) -> Option<exif::Exif> {
    let mut reader = Reader::new();
    reader.continue_on_error(true);
    reader.read_raw(tiff.to_vec()).or_else(|e| e.distill_partial_result(|_| {})).ok()
}

/// Long binary values are summarised; the rest is shown as `kamadak-exif` prints it.
fn show_value(field: &Field, exif: &exif::Exif) -> String {
    match &field.value {
        Value::Undefined(bytes, _) if bytes.len() > 64 => format!("({} bytes)", bytes.len()),
        Value::Byte(bytes) if bytes.len() > 64 => format!("({} bytes)", bytes.len()),
        _ => field.display_value().with_unit(exif).to_string(),
    }
}

fn degrees(exif: &exif::Exif, value: Tag, reference: Tag) -> Option<f64> {
    let Value::Rational(parts) = &exif.get_field(value, In::PRIMARY)?.value else { return None };
    let part = |i: usize| parts.get(i).map(|r| r.to_f64()).filter(|v| v.is_finite()).unwrap_or(0.0);
    let deg = part(0) + part(1) / 60.0 + part(2) / 3600.0;
    let negative = exif
        .get_field(reference, In::PRIMARY)
        .map(|f| f.display_value().to_string())
        .is_some_and(|r| r.contains('S') || r.contains('W'));
    Some(if negative { -deg } else { deg })
}

pub fn parse(tiff: &[u8]) -> Option<Parsed> {
    let exif = read(tiff)?;
    let fields = exif
        .fields()
        .filter(|f| !matches!(f.tag, Tag::ExifIFDPointer | Tag::GPSInfoIFDPointer | Tag::InteropIFDPointer))
        .map(|f| {
            let gps = f.tag.context() == Context::Gps;
            let thumb = if f.ifd_num == In::THUMBNAIL { " (thumbnail)" } else { "" };
            Shown {
                name: format!("{}{thumb}", f.tag),
                value: show_value(f, &exif),
                gps,
                private: gps || PRIVATE.contains(&f.tag),
            }
        })
        .collect();
    let position = degrees(&exif, Tag::GPSLatitude, Tag::GPSLatitudeRef).zip(degrees(
        &exif,
        Tag::GPSLongitude,
        Tag::GPSLongitudeRef,
    ));
    let orientation =
        exif.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)).map(|o| o as u16);
    Some(Parsed { fields, position, orientation })
}

/// Which fields a rebuild keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Orientation only: the pixels are stored turned.
    Orientation,
    /// Everything but GPS.
    NoGps,
    /// Everything but the camera, lens and shot settings.
    NoCamera,
    /// Copyright and artist (and orientation).
    Copyright,
}

impl Keep {
    fn keeps(self, f: &Field) -> bool {
        if f.ifd_num != In::PRIMARY || f.tag == Tag::MakerNote {
            return false;
        }
        match self {
            Keep::Orientation => f.tag == Tag::Orientation,
            Keep::NoGps => f.tag.context() != Context::Gps,
            Keep::NoCamera => !CAMERA.contains(&f.tag),
            Keep::Copyright => matches!(f.tag, Tag::Orientation | Tag::Copyright | Tag::Artist),
        }
    }
}

/// A new TIFF structure with the kept fields; `None` when nothing is kept
/// (or the old one cannot be read), meaning the block goes away.
pub fn rebuild(tiff: &[u8], keep: Keep) -> Option<Vec<u8>> {
    let exif = read(tiff)?;
    let kept: Vec<&Field> = exif.fields().filter(|f| keep.keeps(f)).collect();
    // An orientation of 1 says nothing.
    if kept.is_empty() || (keep == Keep::Orientation && kept.iter().all(|f| f.value.get_uint(0) == Some(1))) {
        return None;
    }
    let mut writer = Writer::new();
    for f in &kept {
        writer.push_field(f);
    }
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, exif.little_endian()).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use exif::Rational;

    /// A TIFF structure with a camera, an orientation, GPS and a copyright.
    pub fn sample() -> Vec<u8> {
        let r = |n: u32| Rational { num: n, denom: 1 };
        let ascii = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
        let fields = [
            Field { tag: Tag::Make, ifd_num: In::PRIMARY, value: ascii("Canon") },
            Field { tag: Tag::Model, ifd_num: In::PRIMARY, value: ascii("EOS R5") },
            Field { tag: Tag::Orientation, ifd_num: In::PRIMARY, value: Value::Short(vec![6]) },
            Field { tag: Tag::Copyright, ifd_num: In::PRIMARY, value: ascii("Me") },
            Field { tag: Tag::Software, ifd_num: In::PRIMARY, value: ascii("Lightroom") },
            Field { tag: Tag::BodySerialNumber, ifd_num: In::PRIMARY, value: ascii("123456") },
            Field { tag: Tag::GPSLatitudeRef, ifd_num: In::PRIMARY, value: ascii("N") },
            Field {
                tag: Tag::GPSLatitude,
                ifd_num: In::PRIMARY,
                value: Value::Rational(vec![r(55), r(45), r(0)]),
            },
            Field { tag: Tag::GPSLongitudeRef, ifd_num: In::PRIMARY, value: ascii("W") },
            Field {
                tag: Tag::GPSLongitude,
                ifd_num: In::PRIMARY,
                value: Value::Rational(vec![r(37), r(30), r(0)]),
            },
        ];
        let mut writer = Writer::new();
        for f in &fields {
            writer.push_field(f);
        }
        let mut out = Cursor::new(Vec::new());
        writer.write(&mut out, false).unwrap();
        out.into_inner()
    }

    fn names(tiff: &[u8]) -> Vec<String> {
        parse(tiff).unwrap().fields.into_iter().map(|f| f.name).collect()
    }

    #[test]
    fn reads_fields_position_and_privacy() {
        let p = parse(&sample()).unwrap();
        assert_eq!(p.orientation, Some(6));
        let (lat, lon) = p.position.unwrap();
        assert!((lat - 55.75).abs() < 1e-9 && (lon + 37.5).abs() < 1e-9);
        assert!(p.fields.iter().any(|f| f.name == "Model" && f.value.contains("EOS R5") && !f.private));
        assert!(p.fields.iter().any(|f| f.name == "BodySerialNumber" && f.private));
        assert!(p.fields.iter().filter(|f| f.gps).all(|f| f.private));
    }

    #[test]
    fn rebuilds_keep_what_each_mode_says() {
        let tiff = sample();
        assert_eq!(names(&rebuild(&tiff, Keep::Orientation).unwrap()), ["Orientation"]);
        let no_gps = names(&rebuild(&tiff, Keep::NoGps).unwrap());
        assert!(no_gps.contains(&"Model".to_string()) && !no_gps.iter().any(|n| n.starts_with("GPS")));
        let no_camera = names(&rebuild(&tiff, Keep::NoCamera).unwrap());
        assert!(
            !no_camera.contains(&"Model".to_string()) && !no_camera.contains(&"BodySerialNumber".to_string())
        );
        assert!(
            no_camera.contains(&"GPSLatitude".to_string()) && no_camera.contains(&"Software".to_string())
        );
        let mut copyright = names(&rebuild(&tiff, Keep::Copyright).unwrap());
        copyright.sort();
        assert_eq!(copyright, ["Copyright", "Orientation"]);
    }
}
