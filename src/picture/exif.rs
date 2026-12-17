//! The EXIF fields shown in the Info panel (spec MD-01).

use exif::{In, Reader, Tag};

/// The fields people look for, in the order they are shown.
const FIRST: [(Tag, &str); 12] = [
    (Tag::Make, "Camera maker"),
    (Tag::Model, "Camera"),
    (Tag::LensModel, "Lens"),
    (Tag::DateTimeOriginal, "Taken"),
    (Tag::ExposureTime, "Exposure"),
    (Tag::FNumber, "Aperture"),
    (Tag::PhotographicSensitivity, "ISO"),
    (Tag::FocalLength, "Focal length"),
    (Tag::Artist, "Author"),
    (Tag::ImageDescription, "Description"),
    (Tag::Copyright, "Copyright"),
    (Tag::Software, "Software"),
];

/// Values longer than this are binary blocks, not something to read.
const LONGEST: usize = 120;

/// The fields of an EXIF block, the familiar ones first. One that can't be read
/// has none, which is not an error.
pub fn rows(block: &[u8]) -> Vec<(String, String)> {
    let Ok(exif) = Reader::new().read_raw(block.to_vec()) else {
        return Vec::new();
    };
    let text = |field: &exif::Field| {
        let value = field.display_value().with_unit(&exif).to_string();
        let value = value.trim_matches('"').trim().to_string();
        (!value.is_empty() && value.chars().count() <= LONGEST).then_some(value)
    };
    let mut rows = Vec::new();
    for (tag, label) in FIRST {
        if let Some(value) = exif.get_field(tag, In::PRIMARY).and_then(text) {
            rows.push((label.to_string(), value));
        }
    }
    for field in exif.fields().filter(|field| field.ifd_num == In::PRIMARY) {
        if !FIRST.iter().any(|(tag, _)| *tag == field.tag)
            && field.tag.description().is_some()
            && let Some(value) = text(field)
        {
            rows.push((field.tag.to_string(), value));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::experimental::Writer;
    use exif::{Field, Rational, Value};
    use std::io::Cursor;

    fn block(fields: &[Field]) -> Vec<u8> {
        let mut writer = Writer::new();
        for field in fields {
            writer.push_field(field);
        }
        let mut block = Cursor::new(Vec::new());
        writer.write(&mut block, false).unwrap();
        block.into_inner()
    }

    fn field(tag: Tag, value: Value) -> Field {
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        }
    }

    #[test]
    fn familiar_fields_come_first_with_their_units() {
        let block = block(&[
            field(Tag::ResolutionUnit, Value::Short(vec![2])),
            field(Tag::Model, Value::Ascii(vec![b"NIKON Z 8".to_vec()])),
            field(
                Tag::ExposureTime,
                Value::Rational(vec![Rational { num: 1, denom: 250 }]),
            ),
            field(Tag::MakerNote, Value::Undefined(vec![7; 400], 0)),
        ]);
        let rows = rows(&block);
        assert_eq!(rows[0], ("Camera".to_string(), "NIKON Z 8".to_string()));
        assert_eq!(rows[1], ("Exposure".to_string(), "1/250 s".to_string()));
        assert_eq!(rows[2].0, "ResolutionUnit");
        assert_eq!(rows.len(), 3, "the maker's binary block stays out");
    }

    #[test]
    fn a_broken_block_has_no_fields() {
        assert!(rows(b"nonsense").is_empty());
    }
}
