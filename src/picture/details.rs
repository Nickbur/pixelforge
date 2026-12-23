//! What a file says besides its pixels (spec 8): its EXIF, XMP and IPTC
//! blocks, the colour profile and the print resolution. The blocks travel from
//! the opened file to the saved one, and the fields people fill in are written
//! into all of them alike.

use super::packet;
use super::tags::{self, Change, Place, Value};
use img_parts::jpeg::{Jpeg, JpegSegment, markers};
use img_parts::png::{Png, PngChunk};
use img_parts::riff::{RiffChunk, RiffContent};
use img_parts::webp::WebP;
use img_parts::{Bytes, ImageEXIF, ImageICC};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    /// An EXIF block, without the name JPEG puts before it.
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
    pub iptc: Option<Vec<u8>>,
    pub icc: Option<Arc<Vec<u8>>>,
    pub dpi: Option<f32>,
}

/// The fields of the Metadata dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields {
    pub title: String,
    pub author: String,
    pub description: String,
    /// Separated by commas.
    pub keywords: String,
    pub copyright: String,
    /// "2026-06-14 18:32:05".
    pub taken: String,
    /// Latitude and longitude in degrees.
    pub place: Option<(f64, f64)>,
}

const ARTIST: u16 = 0x013B;
const DESCRIPTION: u16 = 0x010E;
const ORIENTATION: u16 = 0x0112;
const X_RESOLUTION: u16 = 0x011A;
const Y_RESOLUTION: u16 = 0x011B;
const RESOLUTION_UNIT: u16 = 0x0128;
const SOFTWARE: u16 = 0x0131;
const COPYRIGHT: u16 = 0x8298;
const TITLE: u16 = 0x9C9B;
const TAKEN: u16 = 0x9003;
const PIXELS_ACROSS: u16 = 0xA002;
const PIXELS_DOWN: u16 = 0xA003;
const XMP: u16 = 0x02BC;
const IPTC: u16 = 0x83BB;

const XMP_HEAD: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXIF_HEAD: &[u8] = b"Exif\0\0";
const XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp\0\0\0\0\0";

/// The longest block a JPEG segment holds.
const SEGMENT: usize = 65_533;

impl Fields {
    pub fn keyword_list(&self) -> Vec<&str> {
        self.keywords
            .split([',', ';'])
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .collect()
    }

    /// Empty fields take the other's value.
    fn or(self, other: Fields) -> Fields {
        let pick = |own: String, other: String| if own.is_empty() { other } else { own };
        Fields {
            title: pick(self.title, other.title),
            author: pick(self.author, other.author),
            description: pick(self.description, other.description),
            keywords: pick(self.keywords, other.keywords),
            copyright: pick(self.copyright, other.copyright),
            taken: pick(self.taken, other.taken),
            place: self.place.or(other.place),
        }
    }
}

/// "2026-6-14 18:32" as the full form, or `None` when it is no date.
pub fn full_date(text: &str) -> Option<String> {
    let mut parts = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u32>().ok());
    let mut next = |least: u32, most: u32, missing: Option<u32>| -> Option<u32> {
        match parts.next() {
            Some(part) => part.filter(|part| (least..=most).contains(part)),
            None => missing,
        }
    };
    let (year, month, day) = (
        next(1000, 9999, None)?,
        next(1, 12, None)?,
        next(1, 31, None)?,
    );
    let (hour, minute, second) = (
        next(0, 23, Some(0))?,
        next(0, 59, Some(0))?,
        next(0, 59, Some(0))?,
    );
    Some(format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
    ))
}

/// The orientation an EXIF block gives.
pub fn orientation(block: &[u8]) -> Option<u16> {
    let value: [u8; 2] = tags::main_tag(block, ORIENTATION)?
        .get(..2)?
        .try_into()
        .ok()?;
    Some(if block.starts_with(b"II") {
        u16::from_le_bytes(value)
    } else {
        u16::from_be_bytes(value)
    })
}

fn read_exif(block: &[u8]) -> Fields {
    use exif::{In, Tag, Value as Read};
    let Ok(read) = exif::Reader::new().read_raw(block.to_vec()) else {
        return Fields::default();
    };
    let text = |tag| -> String {
        let Some(field) = read.get_field(tag, In::PRIMARY) else {
            return String::new();
        };
        let Read::Ascii(parts) = &field.value else {
            return String::new();
        };
        let parts: Vec<_> = parts
            .iter()
            .map(|part| String::from_utf8_lossy(part).trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        parts.join(", ")
    };
    let title = tags::main_tag(block, TITLE)
        .map(|bytes| {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            String::from_utf16_lossy(&units)
                .trim_matches(['\0', ' '])
                .to_string()
        })
        .unwrap_or_default();
    let angle = |tag, side| -> Option<f64> {
        let Read::Rational(parts) = &read.get_field(tag, In::PRIMARY)?.value else {
            return None;
        };
        let whole: f64 = parts
            .iter()
            .zip([1., 60., 3600.])
            .map(|(part, share)| part.to_f64() / share)
            .sum();
        let side = read
            .get_field(side, In::PRIMARY)?
            .display_value()
            .to_string();
        let sign = if side.contains(['S', 'W']) { -1. } else { 1. };
        whole.is_finite().then_some(whole * sign)
    };
    let latitude = angle(Tag::GPSLatitude, Tag::GPSLatitudeRef);
    let longitude = angle(Tag::GPSLongitude, Tag::GPSLongitudeRef);
    Fields {
        title,
        author: text(Tag::Artist),
        description: text(Tag::ImageDescription),
        keywords: String::new(),
        copyright: text(Tag::Copyright),
        taken: full_date(&text(Tag::DateTimeOriginal)).unwrap_or_default(),
        place: latitude.zip(longitude),
    }
}

/// The changes that write `fields` into an EXIF block.
fn exif_changes(fields: &Fields) -> Vec<Change> {
    let text = |place, tag, text: &str| Change {
        place,
        tag,
        value: (!text.is_empty()).then(|| Value::Text(text.to_string())),
    };
    let title = (!fields.title.is_empty()).then(|| {
        let units = fields.title.encode_utf16().chain([0]);
        Value::Bytes(units.flat_map(u16::to_le_bytes).collect())
    });
    let date = fields.taken.replacen('-', ":", 2);
    let mut out = vec![
        text(Place::Main, ARTIST, &fields.author),
        text(Place::Main, DESCRIPTION, &fields.description),
        text(Place::Main, COPYRIGHT, &fields.copyright),
        Change {
            place: Place::Main,
            tag: TITLE,
            value: title,
        },
        text(Place::Exif, TAKEN, &date),
    ];
    let angle = |value: f64| {
        let seconds = (value.abs() * 3600. * 10_000.).round() as u64;
        let (whole, rest) = (seconds / 36_000_000, seconds % 36_000_000);
        Value::Rational(vec![
            (whole as u32, 1),
            ((rest / 600_000) as u32, 1),
            ((rest % 600_000) as u32, 10_000),
        ])
    };
    let side = |value: f64, sides: [&str; 2]| Value::Text(sides[usize::from(value < 0.)].into());
    let place = fields.place;
    let gps = [
        (0, place.map(|_| Value::Bytes(vec![2, 3, 0, 0]))),
        (1, place.map(|(latitude, _)| side(latitude, ["N", "S"]))),
        (2, place.map(|(latitude, _)| angle(latitude))),
        (3, place.map(|(_, longitude)| side(longitude, ["E", "W"]))),
        (4, place.map(|(_, longitude)| angle(longitude))),
    ];
    out.extend(gps.map(|(tag, value)| Change {
        place: Place::Gps,
        tag,
        value,
    }));
    out
}

fn rational(value: f32) -> Value {
    Value::Rational(vec![((value * 100.).round() as u32, 100)])
}

impl Details {
    /// The blocks of a JPEG, PNG, WebP or TIFF file; other files give nothing.
    pub fn read(file: &[u8]) -> Details {
        let bytes = || Bytes::copy_from_slice(file);
        let mut details = match file {
            [0xFF, 0xD8, ..] => Jpeg::from_bytes(bytes()).ok().map(|jpeg| {
                let part = |marker, head: &[u8]| {
                    jpeg.segments_by_marker(marker)
                        .find_map(|segment| segment.contents().strip_prefix(head))
                        .map(<[u8]>::to_vec)
                };
                let dpi = part(markers::APP0, b"JFIF\0").and_then(|jfif| {
                    let across = f32::from(u16::from_be_bytes([*jfif.get(3)?, *jfif.get(4)?]));
                    match jfif.get(2)? {
                        1 => Some(across),
                        2 => Some(across * 2.54),
                        _ => None,
                    }
                });
                Details {
                    exif: part(markers::APP1, EXIF_HEAD),
                    xmp: part(markers::APP1, XMP_HEAD),
                    iptc: jpeg
                        .segments_by_marker(markers::APP13)
                        .find_map(|segment| packet::from_photoshop(segment.contents())),
                    icc: jpeg.icc_profile().map(|icc| Arc::new(icc.to_vec())),
                    dpi,
                }
            }),
            [0x89, b'P', b'N', b'G', ..] => Png::from_bytes(bytes()).ok().map(|png| {
                let dpi = png.chunk_by_type(*b"pHYs").and_then(|chunk| {
                    let data = chunk.contents();
                    let across = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
                    (data.get(8) == Some(&1)).then_some(across as f32 * 0.0254)
                });
                Details {
                    exif: png.exif().map(|exif| exif.to_vec()),
                    xmp: png
                        .chunks_by_type(*b"iTXt")
                        .find_map(|chunk| chunk.contents().strip_prefix(XMP_KEYWORD))
                        .map(<[u8]>::to_vec),
                    iptc: None,
                    icc: png.icc_profile().map(|icc| Arc::new(icc.to_vec())),
                    dpi,
                }
            }),
            [b'R', b'I', b'F', b'F', ..] => WebP::from_bytes(bytes()).ok().map(|webp| Details {
                exif: webp.exif().map(|exif| {
                    let exif = exif.strip_prefix(EXIF_HEAD).unwrap_or(&exif);
                    exif.to_vec()
                }),
                xmp: webp
                    .chunk_by_id(*b"XMP ")
                    .and_then(|chunk| chunk.content().data())
                    .map(|data| data.to_vec()),
                iptc: None,
                icc: webp.icc_profile().map(|icc| Arc::new(icc.to_vec())),
                dpi: None,
            }),
            [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some(Details {
                exif: tags::compact(file),
                xmp: tags::main_tag(file, XMP),
                iptc: tags::main_tag(file, IPTC),
                icc: tags::main_tag(file, 0x8773).map(Arc::new),
                dpi: None,
            }),
            _ => None,
        }
        .unwrap_or_default();
        details.dpi = details
            .dpi
            .or_else(|| details.exif_dpi())
            .filter(|dpi| (1. ..=100_000.).contains(dpi));
        details
    }

    fn exif_dpi(&self) -> Option<f32> {
        use exif::{In, Tag, Value as Read};
        let read = exif::Reader::new().read_raw(self.exif.clone()?).ok()?;
        let Read::Rational(across) = &read.get_field(Tag::XResolution, In::PRIMARY)?.value else {
            return None;
        };
        let across = across.first()?.to_f32();
        let unit = read.get_field(Tag::ResolutionUnit, In::PRIMARY);
        match unit.and_then(|unit| unit.value.get_uint(0)) {
            Some(3) => Some(across * 2.54),
            _ => Some(across),
        }
    }

    pub fn fields(&self) -> Fields {
        let exif = self.exif.as_deref().map(read_exif).unwrap_or_default();
        let xmp = self
            .xmp
            .as_deref()
            .map(packet::read_xmp)
            .unwrap_or_default();
        let iptc = self
            .iptc
            .as_deref()
            .map(packet::read_iptc)
            .unwrap_or_default();
        // XMP is the one that can't mangle letters; the date and the place are
        // the camera's.
        let taken = exif.taken.clone();
        let place = exif.place;
        let mut fields = xmp.or(iptc).or(exif);
        if !taken.is_empty() {
            fields.taken = taken;
        }
        fields.place = place.or(fields.place);
        fields
    }

    pub fn set_fields(&mut self, fields: &Fields) {
        let block = self.exif.as_deref().unwrap_or_default();
        self.exif = Some(tags::edit(block, &exif_changes(fields), false));
        self.xmp = Some(packet::write_xmp(self.xmp.as_deref(), fields));
        if self.iptc.is_some() {
            self.iptc = Some(packet::write_iptc(self.iptc.as_deref(), fields));
        }
    }

    /// The blocks for a picture of this size, turned upright already (spec
    /// MD-04).
    pub fn fitted(&self, size: (u32, u32)) -> Details {
        let mut out = self.clone();
        let resolution = self.dpi.map(rational);
        let Some(block) = &self.exif else {
            return out;
        };
        let main = |tag, value| Change {
            place: Place::Main,
            tag,
            value: Some(value),
        };
        let mut changes = vec![
            main(ORIENTATION, Value::Short(1)),
            main(SOFTWARE, Value::Text(crate::config::PRODUCT_NAME.into())),
        ];
        for (tag, side) in [(PIXELS_ACROSS, size.0), (PIXELS_DOWN, size.1)] {
            changes.push(Change {
                place: Place::Exif,
                tag,
                value: Some(Value::Long(side)),
            });
        }
        if let Some(value) = resolution {
            changes.push(main(X_RESOLUTION, value.clone()));
            changes.push(main(Y_RESOLUTION, value));
            changes.push(main(RESOLUTION_UNIT, Value::Short(2)));
        }
        out.exif = Some(tags::edit(block, &changes, false));
        out
    }

    /// Put the blocks into an encoded JPEG, PNG or WebP file, in place of those
    /// it has. The pixels are not touched. `None` for a file of another kind.
    pub fn write(&self, file: Vec<u8>, size: (u32, u32)) -> Option<Vec<u8>> {
        self.fitted(size).put(file)
    }

    fn put(self, file: Vec<u8>) -> Option<Vec<u8>> {
        match &file[..file.len().min(4)] {
            [0xFF, 0xD8, ..] => self.into_jpeg(file),
            [0x89, b'P', b'N', b'G'] => self.into_png(file),
            b"RIFF" => self.into_webp(file),
            _ => None,
        }
    }

    /// A file with the fields written into it and nothing else changed, not
    /// even how it is turned. `None` for a file that can't take them.
    pub fn with_fields(file: Vec<u8>, fields: &Fields) -> Option<Vec<u8>> {
        if file.starts_with(b"II*\0") || file.starts_with(b"MM\0*") {
            return Details::write_tiff(&file, fields);
        }
        let mut details = Details::read(&file);
        details.set_fields(fields);
        details.put(file)
    }

    fn into_jpeg(self, file: Vec<u8>) -> Option<Vec<u8>> {
        let mut jpeg = Jpeg::from_bytes(file.into()).ok()?;
        let photoshop = jpeg
            .segments_by_marker(markers::APP13)
            .map(|segment| segment.contents().to_vec())
            .next();
        jpeg.set_icc_profile(self.icc.map(|icc| Bytes::copy_from_slice(&icc)));
        let dpi = self.dpi;
        jpeg.segments_mut().retain_mut(|segment| {
            let data = segment.contents();
            let ours = data.starts_with(EXIF_HEAD) || data.starts_with(XMP_HEAD);
            match segment.marker() {
                markers::APP1 => !ours,
                markers::APP13 => false,
                markers::APP0 if data.starts_with(b"JFIF\0") && data.len() >= 12 => {
                    if let Some(dpi) = dpi {
                        let mut jfif = data.to_vec();
                        let across = (dpi.round().min(65_535.) as u16).to_be_bytes();
                        jfif[7] = 1;
                        jfif[8..10].copy_from_slice(&across);
                        jfif[10..12].copy_from_slice(&across);
                        *segment = JpegSegment::new_with_contents(markers::APP0, jfif.into());
                    }
                    true
                }
                _ => true,
            }
        });
        // Right after the JFIF header, where readers look first.
        let at = usize::from(
            jpeg.segments()
                .first()
                .is_some_and(|segment| segment.marker() == markers::APP0),
        );
        let fits = |exif: &Vec<u8>| exif.len() + EXIF_HEAD.len() <= SEGMENT;
        let exif = self.exif.map(|exif| {
            let exif = if fits(&exif) {
                exif
            } else {
                // The thumbnail goes first, then the camera's private notes,
                // so the author, the dates and the place stay.
                tags::compact(&exif)
                    .filter(fits)
                    .or_else(|| tags::compact_small(&exif))
                    .unwrap_or_default()
            };
            (markers::APP1, [EXIF_HEAD, &exif].concat())
        });
        let xmp = self
            .xmp
            .map(|xmp| (markers::APP1, [XMP_HEAD, &xmp].concat()));
        let iptc = match (self.iptc, photoshop) {
            (Some(iptc), old) => Some(packet::into_photoshop(old.as_deref(), &iptc)),
            (None, old) => old,
        };
        let iptc = iptc.map(|segment| (markers::APP13, segment));
        let new = [exif, xmp, iptc].into_iter().flatten();
        let fitting = new.filter(|(_, data)| {
            let fits = data.len() <= SEGMENT;
            if !fits {
                log::warn!("a block of {} bytes doesn't fit into a JPEG", data.len());
            }
            fits
        });
        for (index, (marker, data)) in fitting.enumerate() {
            let segment = JpegSegment::new_with_contents(marker, data.into());
            jpeg.segments_mut().insert(at + index, segment);
        }
        Some(jpeg.encoder().bytes().to_vec())
    }

    fn into_png(self, file: Vec<u8>) -> Option<Vec<u8>> {
        let mut png = Png::from_bytes(file.into()).ok()?;
        png.set_icc_profile(self.icc.map(|icc| Bytes::copy_from_slice(&icc)));
        png.set_exif(self.exif.map(Bytes::from));
        let is_xmp = |chunk: &PngChunk| {
            chunk.kind() == *b"iTXt" && chunk.contents().starts_with(b"XML:com.adobe.xmp\0")
        };
        png.chunks_mut()
            .retain(|chunk| !is_xmp(chunk) && chunk.kind() != *b"pHYs");
        if let Some(xmp) = self.xmp {
            let data = [XMP_KEYWORD, &xmp].concat();
            png.chunks_mut()
                .insert(1, PngChunk::new(*b"iTXt", data.into()));
        }
        if let Some(dpi) = self.dpi {
            let across = ((dpi / 0.0254).round() as u32).to_be_bytes();
            let data = [across.as_slice(), &across, &[1]].concat();
            png.chunks_mut()
                .insert(1, PngChunk::new(*b"pHYs", data.into()));
        }
        Some(png.encoder().bytes().to_vec())
    }

    fn into_webp(self, file: Vec<u8>) -> Option<Vec<u8>> {
        let mut webp = WebP::from_bytes(file.into()).ok()?;
        webp.remove_chunks_by_id(*b"XMP ");
        webp.set_icc_profile(self.icc.map(|icc| Bytes::copy_from_slice(&icc)));
        if let Some(xmp) = self.xmp {
            webp.chunks_mut()
                .push(RiffChunk::new(*b"XMP ", RiffContent::Data(xmp.into())));
        }
        // Last: it brings the file's header in line with its blocks.
        webp.set_exif(self.exif.map(Bytes::from));
        Some(webp.encoder().bytes().to_vec())
    }

    /// A TIFF file with the fields written into its first page's tags; the
    /// pixels stay where they are.
    fn write_tiff(file: &[u8], fields: &Fields) -> Option<Vec<u8>> {
        tags::main_tag(file, 0x0100)?;
        let mut own = Details::read(file);
        own.set_fields(fields);
        let mut changes = exif_changes(fields);
        let iptc = packet::write_iptc(own.iptc.as_deref(), fields);
        for (tag, data) in [(XMP, own.xmp.unwrap_or_default()), (IPTC, iptc)] {
            changes.push(Change {
                place: Place::Main,
                tag,
                value: Some(Value::Undefined(data)),
            });
        }
        Some(tags::edit(file, &changes, true))
    }

    /// The fields for the Info panel that EXIF doesn't show itself.
    pub fn rows(&self) -> Vec<(String, String)> {
        let fields = self.fields();
        let mut rows = Vec::new();
        for (name, value) in [
            ("Title", fields.title),
            ("Author", fields.author),
            ("Description", fields.description),
            ("Keywords", fields.keywords),
            ("Copyright", fields.copyright),
        ] {
            if !value.is_empty() {
                rows.push((name.to_string(), value));
            }
        }
        if let Some((latitude, longitude)) = fields.place {
            rows.push((
                "Place".to_string(),
                format!("{latitude:.5}, {longitude:.5}"),
            ));
        }
        rows
    }

    /// What EXIF, XMP and IPTC say is dropped; the colours and the resolution
    /// belong to the picture itself.
    pub fn without_blocks(&self) -> Details {
        Details {
            icc: self.icc.clone(),
            dpi: self.dpi,
            ..Details::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, coordinates};

    fn fields() -> Fields {
        Fields {
            title: "Dnipro at dusk".into(),
            author: "Olena Koval".into(),
            description: "The pier in Podil".into(),
            keywords: "Kyiv, river".into(),
            copyright: "CC BY 4.0".into(),
            taken: "2026-06-14 18:32:05".into(),
            place: Some((50.45, 30.52)),
        }
    }

    fn file(folder: &Folder, name: &str) -> Vec<u8> {
        std::fs::read(folder.picture(name, 20, 10)).unwrap()
    }

    fn assert_same(read: &Fields, expected: &Fields) {
        let (a, b) = (read.place.unwrap(), expected.place.unwrap());
        assert!((a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5);
        let read = Fields {
            place: expected.place,
            ..read.clone()
        };
        assert_eq!(&read, expected);
    }

    #[test]
    fn a_camera_s_long_notes_give_way_so_the_rest_fits_into_a_jpeg() {
        let folder = Folder::new("long-notes");
        let exif = tags::edit(
            &[],
            &[
                Change {
                    place: Place::Main,
                    tag: 0x013B,
                    value: Some(Value::Text("Olena Koval".into())),
                },
                Change {
                    place: Place::Exif,
                    tag: 0x927C,
                    value: Some(Value::Undefined(vec![7; 70_000])),
                },
            ],
            false,
        );
        let details = Details {
            exif: Some(exif),
            ..Details::default()
        };
        let written = details.write(file(&folder, "a.jpg"), (20, 10)).unwrap();
        let kept = Details::read(&written).exif.unwrap();
        assert_eq!(tags::main_tag(&kept, 0x013B).unwrap(), b"Olena Koval\0");
        assert!(kept.len() < 1000, "{}", kept.len());
    }

    #[test]
    fn fields_travel_through_every_container() {
        let folder = Folder::new("containers");
        for name in ["a.jpg", "a.png", "a.webp"] {
            let mut details = Details::read(&file(&folder, name));
            assert_eq!(details.fields(), Fields::default(), "{name}");
            details.set_fields(&fields());
            details.iptc = Some(packet::write_iptc(None, &fields()));
            details.icc = Some(Arc::new(vec![7; 300]));
            details.dpi = Some(300.);
            let written = details.write(file(&folder, name), (20, 10)).unwrap();
            let pixels = image::load_from_memory(&written).unwrap();
            assert_eq!((pixels.width(), pixels.height()), (20, 10), "{name}");
            let read = Details::read(&written);
            assert_same(&read.fields(), &fields());
            assert_eq!(read.icc, details.icc, "{name}");
            assert!((read.dpi.unwrap() - 300.).abs() < 0.1, "{name}");
            let twice = read.write(written.clone(), (20, 10)).unwrap();
            assert_eq!(Details::read(&twice).fields(), read.fields(), "{name}");
        }
        let bmp = file(&folder, "a.bmp");
        assert_eq!(Details::read(&bmp), Details::default());
        assert!(Details::default().write(bmp, (20, 10)).is_none());
    }

    #[test]
    fn each_block_alone_is_enough_to_read_the_fields() {
        let mut full = Details::default();
        full.set_fields(&fields());
        let exif = Details {
            xmp: None,
            ..full.clone()
        };
        let expected = Fields {
            keywords: String::new(),
            ..fields()
        };
        assert_same(&exif.fields(), &expected);
        let xmp = Details {
            exif: None,
            ..full.clone()
        };
        assert_same(&xmp.fields(), &fields());
        assert_eq!(full.rows().len(), 6);
        let bare = full.without_blocks();
        assert!(bare.exif.is_none() && bare.rows().is_empty());
    }

    #[test]
    fn a_saved_picture_stands_upright() {
        let turned = tags::edit(
            &[],
            &[Change {
                place: Place::Main,
                tag: ORIENTATION,
                value: Some(Value::Short(6)),
            }],
            false,
        );
        let details = Details {
            exif: Some(turned),
            ..Details::default()
        };
        let folder = Folder::new("upright");
        let written = details.write(file(&folder, "a.jpg"), (20, 10)).unwrap();
        let exif = Details::read(&written).exif.unwrap();
        assert_eq!(tags::main_tag(&exif, ORIENTATION).unwrap(), [1, 0]);
    }

    #[test]
    fn writing_the_fields_alone_leaves_the_picture_turned() {
        let folder = Folder::new("fields-alone");
        let exif = tags::edit(
            &[],
            &[Change {
                place: Place::Main,
                tag: ORIENTATION,
                value: Some(Value::Short(6)),
            }],
            false,
        );
        let turned = Details {
            exif: Some(exif),
            ..Details::default()
        };
        let photo = turned.put(file(&folder, "a.jpg")).unwrap();
        let written = Details::with_fields(photo, &fields()).unwrap();
        let read = Details::read(&written);
        assert_same(&read.fields(), &fields());
        let exif = read.exif.unwrap();
        assert_eq!(tags::main_tag(&exif, ORIENTATION).unwrap(), [6, 0]);
        assert!(Details::with_fields(file(&folder, "a.bmp"), &fields()).is_none());
    }

    #[test]
    fn a_tiff_takes_the_fields_into_its_own_tags() {
        let folder = Folder::new("tiff-fields");
        let before = file(&folder, "a.tiff");
        let after = Details::with_fields(before.clone(), &fields()).unwrap();
        assert_eq!(after[8..before.len()], before[8..], "the pixels stay");
        let read = image::load_from_memory(&after).unwrap().into_rgba8();
        assert_eq!(read, coordinates(20, 10));
        let details = Details::read(&after);
        assert_same(&details.fields(), &fields());
        assert!(details.iptc.is_some() && details.xmp.is_some());
        assert!(Details::write_tiff(b"II*\0\x08\0\0\0\0\0", &fields()).is_none());
    }

    #[test]
    fn dates_are_read_the_ways_people_write_them() {
        for (text, full) in [
            ("2026:06:14 18:32:05", Some("2026-06-14 18:32:05")),
            ("2026-6-4", Some("2026-06-04 00:00:00")),
            ("2026/06/14 7:05", Some("2026-06-14 07:05:00")),
            ("14.06.2026", None),
            ("2026-13-01", None),
            ("", None),
        ] {
            assert_eq!(full_date(text).as_deref(), full, "{text}");
        }
    }
}
