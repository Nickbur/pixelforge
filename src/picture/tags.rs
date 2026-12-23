//! The tag structure of TIFF, which EXIF blocks share. A change is written as
//! new directories at the end and the header is pointed at them: all that was
//! there keeps its place, so a camera maker's private notes, which point into
//! the block by position, stay readable.

/// The directories a changed tag may belong to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Main,
    Exif,
    Gps,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Bytes(Vec<u8>),
    Undefined(Vec<u8>),
    Short(u16),
    Long(u32),
    Rational(Vec<(u32, u32)>),
    /// A type by its number and the bytes as the block keeps them.
    Raw(u16, Vec<u8>),
}

/// One tag to write, or to take away.
pub struct Change {
    pub place: Place,
    pub tag: u16,
    pub value: Option<Value>,
}

#[derive(Clone, Debug)]
struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    /// The four bytes that hold the value or its place.
    raw: [u8; 4],
}

const EXIF_POINTER: u16 = 0x8769;
const GPS_POINTER: u16 = 0x8825;
const INTEROP_POINTER: u16 = 0xA005;

/// Tags about how a TIFF keeps its pixels, and blocks carried on their own:
/// they mean nothing in an EXIF block of another file.
const ABOUT_PIXELS: [std::ops::RangeInclusive<u16>; 9] = [
    0x00FE..=0x0107,
    0x0111..=0x0111,
    0x0115..=0x0119,
    0x011C..=0x011D,
    0x013D..=0x0153,
    0x015B..=0x0214,
    0x02BC..=0x02BC,
    0x8649..=0x8773,
    0x83BB..=0x83BB,
];

struct Reader<'a> {
    bytes: &'a [u8],
    little: bool,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Option<Reader<'a>> {
        let little = match bytes.get(..4)? {
            [b'I', b'I', 42, 0] => true,
            [b'M', b'M', 0, 42] => false,
            _ => return None,
        };
        Some(Reader { bytes, little })
    }

    fn short(&self, at: usize) -> Option<u16> {
        let bytes = self.bytes.get(at..at + 2)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    }

    fn long(&self, at: usize) -> Option<u32> {
        let bytes = self.bytes.get(at..at + 4)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    }

    /// The entries at `at` and the place of the next directory.
    fn directory(&self, at: u32) -> Option<(Vec<Entry>, u32)> {
        let at = at as usize;
        let count = usize::from(self.short(at)?);
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let start = at + 2 + index * 12;
            entries.push(Entry {
                tag: self.short(start)?,
                kind: self.short(start + 2)?,
                count: self.long(start + 4)?,
                raw: self.bytes.get(start + 8..start + 12)?.try_into().ok()?,
            });
        }
        Some((entries, self.long(at + 2 + count * 12).unwrap_or(0)))
    }

    fn pointer(&self, entries: &[Entry], tag: u16) -> Option<u32> {
        let entry = entries.iter().find(|entry| entry.tag == tag)?;
        Some(if self.little {
            u32::from_le_bytes(entry.raw)
        } else {
            u32::from_be_bytes(entry.raw)
        })
    }

    /// The bytes of an entry's value, wherever they are.
    fn value(&self, entry: &Entry) -> Option<Vec<u8>> {
        let size = match entry.kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        };
        let length = (entry.count as usize).checked_mul(size)?;
        if length <= 4 {
            return Some(entry.raw[..length].to_vec());
        }
        let at = if self.little {
            u32::from_le_bytes(entry.raw)
        } else {
            u32::from_be_bytes(entry.raw)
        } as usize;
        Some(self.bytes.get(at..at.checked_add(length)?)?.to_vec())
    }
}

struct Writer {
    bytes: Vec<u8>,
    little: bool,
}

impl Writer {
    fn short(&self, value: u16) -> [u8; 2] {
        if self.little {
            value.to_le_bytes()
        } else {
            value.to_be_bytes()
        }
    }

    fn long(&self, value: u32) -> [u8; 4] {
        if self.little {
            value.to_le_bytes()
        } else {
            value.to_be_bytes()
        }
    }

    /// Put `data` at the end on an even place.
    fn append(&mut self, data: &[u8]) -> u32 {
        if self.bytes.len() % 2 == 1 {
            self.bytes.push(0);
        }
        let at = self.bytes.len() as u32;
        self.bytes.extend(data);
        at
    }

    /// An entry with these value bytes, kept inside it when they fit.
    fn entry(&mut self, tag: u16, kind: u16, count: u32, data: &[u8]) -> Entry {
        let mut raw = [0; 4];
        if data.len() <= 4 {
            raw[..data.len()].copy_from_slice(data);
        } else {
            let at = self.append(data);
            raw = self.long(at);
        }
        Entry {
            tag,
            kind,
            count,
            raw,
        }
    }

    fn value(&mut self, tag: u16, value: &Value) -> Entry {
        let (kind, count, data) = match value {
            Value::Text(text) => {
                let mut data = text.as_bytes().to_vec();
                data.push(0);
                (2, data.len(), data)
            }
            Value::Raw(kind, data) => {
                let size = match kind {
                    3 | 8 => 2,
                    4 | 9 | 11 | 13 => 4,
                    5 | 10 | 12 => 8,
                    _ => 1,
                };
                (*kind, data.len() / size, data.clone())
            }
            Value::Bytes(data) => (1, data.len(), data.clone()),
            Value::Undefined(data) => (7, data.len(), data.clone()),
            Value::Short(value) => (3, 1, self.short(*value).to_vec()),
            Value::Long(value) => (4, 1, self.long(*value).to_vec()),
            Value::Rational(parts) => {
                let data = parts
                    .iter()
                    .flat_map(|(a, b)| [self.long(*a), self.long(*b)])
                    .flatten()
                    .collect();
                (5, parts.len(), data)
            }
        };
        self.entry(tag, kind, count as u32, &data)
    }

    fn directory(&mut self, mut entries: Vec<Entry>, next: u32) -> u32 {
        entries.sort_by_key(|entry| entry.tag);
        let mut data = self.short(entries.len() as u16).to_vec();
        for entry in &entries {
            data.extend(self.short(entry.tag));
            data.extend(self.short(entry.kind));
            data.extend(self.long(entry.count));
            data.extend(entry.raw);
        }
        data.extend(self.long(next));
        self.append(&data)
    }
}

fn changed(
    entries: &mut Vec<Entry>,
    changes: &[Change],
    place: Place,
    writer: &mut Writer,
) -> bool {
    let mut any = false;
    for change in changes.iter().filter(|change| change.place == place) {
        let length = entries.len();
        entries.retain(|entry| entry.tag != change.tag);
        any |= entries.len() != length;
        if let Some(value) = &change.value {
            entries.push(writer.value(change.tag, value));
            any = true;
        }
    }
    any
}

/// `block` with the changes; an empty or a broken one starts anew. An EXIF
/// block loses its thumbnail, which shows the picture as it was; a TIFF file
/// keeps its other pages (`keep_next`).
pub fn edit(block: &[u8], changes: &[Change], keep_next: bool) -> Vec<u8> {
    let reader = Reader::new(block);
    let little = reader.as_ref().is_none_or(|reader| reader.little);
    let (mut main, next) = reader
        .as_ref()
        .and_then(|reader| reader.directory(reader.long(4)?))
        .unwrap_or_default();
    let mut writer = Writer {
        bytes: if reader.is_some() {
            block.to_vec()
        } else {
            vec![b'I', b'I', 42, 0, 8, 0, 0, 0]
        },
        little,
    };
    changed(&mut main, changes, Place::Main, &mut writer);
    for (place, pointer) in [(Place::Exif, EXIF_POINTER), (Place::Gps, GPS_POINTER)] {
        let mut entries = reader
            .as_ref()
            .and_then(|reader| Some(reader.directory(reader.pointer(&main, pointer)?)?.0))
            .unwrap_or_default();
        if !changed(&mut entries, changes, place, &mut writer) {
            continue;
        }
        main.retain(|entry| entry.tag != pointer);
        if !entries.is_empty() {
            let at = writer.directory(entries, 0);
            main.push(writer.value(pointer, &Value::Long(at)));
        }
    }
    let at = writer.directory(main, if keep_next { next } else { 0 });
    let start = writer.long(at);
    writer.bytes[4..8].copy_from_slice(&start);
    writer.bytes
}

/// A camera maker's notes and a DNG's private data: often most of a block, and
/// read only by the maker's own programs.
const PRIVATE: [u16; 2] = [0x927C, 0xC634];

/// A block of its own with the tags of `source`, a TIFF file or an EXIF block
/// grown too long: nothing about pixels, no thumbnail, nothing unused.
pub fn compact(source: &[u8]) -> Option<Vec<u8>> {
    compacted(source, &[])
}

/// [`compact`] without the private notes of [`PRIVATE`], for a block that has
/// to fit into the 64 KB a JPEG gives it.
pub fn compact_small(source: &[u8]) -> Option<Vec<u8>> {
    compacted(source, &PRIVATE)
}

fn compacted(source: &[u8], left_out: &[u16]) -> Option<Vec<u8>> {
    let reader = Reader::new(source)?;
    let (main, _) = reader.directory(reader.long(4)?)?;
    let mut writer = Writer {
        bytes: source[..8].to_vec(),
        little: reader.little,
    };
    let copy = |entries: &[Entry], writer: &mut Writer, main: bool| -> Option<Vec<Entry>> {
        let mut out = Vec::new();
        for entry in entries {
            let pointer = [EXIF_POINTER, GPS_POINTER, INTEROP_POINTER].contains(&entry.tag);
            let pixels = main && ABOUT_PIXELS.iter().any(|range| range.contains(&entry.tag));
            if pointer || pixels || left_out.contains(&entry.tag) {
                continue;
            }
            if let Some(data) = reader.value(entry) {
                out.push(writer.entry(entry.tag, entry.kind, entry.count, &data));
            }
            if writer.bytes.len() > most_copied(source) {
                return None;
            }
        }
        Some(out)
    };
    let mut out = copy(&main, &mut writer, true)?;
    for pointer in [EXIF_POINTER, GPS_POINTER] {
        let Some((entries, _)) = reader
            .pointer(&main, pointer)
            .and_then(|at| reader.directory(at))
        else {
            continue;
        };
        let entries = copy(&entries, &mut writer, false)?;
        let at = writer.directory(entries, 0);
        out.push(writer.value(pointer, &Value::Long(at)));
    }
    if out.is_empty() {
        return None;
    }
    let at = writer.directory(out, 0);
    let start = writer.long(at);
    writer.bytes[4..8].copy_from_slice(&start);
    Some(writer.bytes)
}

/// `file`, a TIFF, with the tags of an EXIF block and these changes.
pub fn merge(file: &[u8], block: &[u8], changes: &[Change]) -> Vec<u8> {
    let little = |bytes: &[u8]| !bytes.starts_with(b"MM");
    let turned = little(file) != little(block);
    let mut all_changes: Vec<Change> = all(&compact(block).unwrap_or_default())
        .into_iter()
        .map(|(place, tag, kind, mut data)| {
            let size = match kind {
                3 | 8 => 2,
                4 | 5 | 9 | 10 | 11 | 13 => 4,
                12 => 8,
                _ => 1,
            };
            if turned && size > 1 {
                data.chunks_exact_mut(size).for_each(<[u8]>::reverse);
            }
            Change {
                place,
                tag,
                value: Some(Value::Raw(kind, data)),
            }
        })
        .collect();
    all_changes.extend(changes.iter().map(|change| Change {
        value: change.value.clone(),
        ..*change
    }));
    edit(file, &all_changes, true)
}

/// The bytes of one tag of the main directory.
pub fn main_tag(block: &[u8], tag: u16) -> Option<Vec<u8>> {
    let reader = Reader::new(block)?;
    let (main, _) = reader.directory(reader.long(4)?)?;
    reader.value(main.iter().find(|entry| entry.tag == tag)?)
}

/// A tag as it is kept: its directory, number, type and value.
pub type Kept = (Place, u16, u16, Vec<u8>);

/// Every tag of the main and the EXIF directory with its type, count and
/// value, for a file that keeps them as tags of its own.
pub fn all(block: &[u8]) -> Vec<Kept> {
    let read = || -> Option<Vec<Kept>> {
        let reader = Reader::new(block)?;
        let (main, _) = reader.directory(reader.long(4)?)?;
        let mut out = Vec::new();
        let mut copied = 0;
        let mut add = |place, entries: &[Entry]| -> Option<()> {
            for entry in entries {
                if ![EXIF_POINTER, GPS_POINTER, INTEROP_POINTER].contains(&entry.tag)
                    && let Some(value) = reader.value(entry)
                {
                    copied += value.len();
                    if copied > most_copied(block) {
                        return None;
                    }
                    out.push((place, entry.tag, entry.kind, value));
                }
            }
            Some(())
        };
        add(Place::Main, &main)?;
        for (place, pointer) in [(Place::Exif, EXIF_POINTER), (Place::Gps, GPS_POINTER)] {
            if let Some((entries, _)) = reader
                .pointer(&main, pointer)
                .and_then(|at| reader.directory(at))
            {
                add(place, &entries)?;
            }
        }
        Some(out)
    };
    read().unwrap_or_default()
}

/// What may be copied out of a block of tags. The values of a real one are
/// parts of it, each in a place of its own; a block whose tags point at the
/// same bytes again and again would ask for gigabytes out of a small file.
fn most_copied(block: &[u8]) -> usize {
    block.len() * 2 + 4096
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::{In, Reader as Exif, Tag};

    fn text(block: &[u8], tag: Tag) -> Option<String> {
        let read = Exif::new().read_raw(block.to_vec()).unwrap();
        let field = read.get_field(tag, In::PRIMARY)?;
        Some(
            field
                .display_value()
                .to_string()
                .trim_matches('"')
                .to_string(),
        )
    }

    fn set(place: Place, tag: u16, value: Value) -> Change {
        Change {
            place,
            tag,
            value: Some(value),
        }
    }

    fn sample() -> Vec<u8> {
        let changes = [
            set(Place::Main, 0x013B, Value::Text("Olena Koval".into())),
            set(Place::Main, 0x0112, Value::Short(6)),
            set(
                Place::Exif,
                0x9003,
                Value::Text("2026:06:14 18:32:05".into()),
            ),
            set(Place::Exif, 0x927C, Value::Undefined(vec![7; 40])),
            set(
                Place::Gps,
                2,
                Value::Rational(vec![(50, 1), (27, 1), (0, 1)]),
            ),
        ];
        edit(&[], &changes, false)
    }

    #[test]
    fn a_new_block_is_read_by_others() {
        let block = sample();
        assert_eq!(text(&block, Tag::Artist).unwrap(), "Olena Koval");
        assert_eq!(
            text(&block, Tag::DateTimeOriginal).unwrap(),
            "2026-06-14 18:32:05"
        );
        assert!(
            text(&block, Tag::GPSLatitude)
                .unwrap()
                .starts_with("50 deg 27 min")
        );
        assert_eq!(main_tag(&block, 0x0112).unwrap(), [6, 0]);
    }

    #[test]
    fn a_change_leaves_everything_else_in_its_place() {
        let block = sample();
        let changes = [
            set(Place::Main, 0x8298, Value::Text("CC BY 4.0".into())),
            Change {
                place: Place::Main,
                tag: 0x013B,
                value: None,
            },
            set(Place::Exif, 0xA002, Value::Long(640)),
        ];
        let edited = edit(&block, &changes, false);
        assert_eq!(edited[8..block.len()], block[8..], "only the header moved");
        assert_eq!(text(&edited, Tag::Copyright).unwrap(), "CC BY 4.0");
        assert_eq!(text(&edited, Tag::Artist), None);
        assert_eq!(text(&edited, Tag::PixelXDimension).unwrap(), "640");
        assert_eq!(
            text(&edited, Tag::DateTimeOriginal).unwrap(),
            "2026-06-14 18:32:05"
        );
        let small = compact(&edited).unwrap();
        assert!(small.len() < edited.len());
        assert_eq!(text(&small, Tag::Copyright).unwrap(), "CC BY 4.0");
        assert_eq!(all(&small).len(), 6);
    }

    #[test]
    fn a_big_endian_block_stays_one() {
        let mut block = b"MM\0\x2A\0\0\0\x08".to_vec();
        block.extend([0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        let edited = edit(&block, &[set(Place::Main, 0x0112, Value::Short(1))], false);
        assert_eq!(&edited[..2], b"MM");
        assert_eq!(main_tag(&edited, 0x0112).unwrap(), [0, 1]);
    }

    #[test]
    fn nonsense_is_no_block() {
        assert!(compact(b"II*\0\xFF\xFF\xFF\x7F").is_none());
        assert!(all(b"hello").is_empty());

        // Every tag says its value is the whole block: copied, 200 of them
        // would make the block 200 times its own size.
        let count = 200u16;
        let length = 8 + 2 + 12 * u32::from(count) + 4;
        let mut echo = b"II*\0\x08\0\0\0".to_vec();
        echo.extend(count.to_le_bytes());
        for index in 0..count {
            echo.extend((0xC000 + index).to_le_bytes());
            echo.extend(1u16.to_le_bytes());
            echo.extend(length.to_le_bytes());
            echo.extend(0u32.to_le_bytes());
        }
        echo.extend([0; 4]);
        assert!(compact(&echo).is_none());
        assert!(all(&echo).is_empty());
        let fresh = edit(
            b"nonsense",
            &[set(Place::Main, 0x013B, Value::Text("A".into()))],
            false,
        );
        assert_eq!(text(&fresh, Tag::Artist).unwrap(), "A");
    }
}
