//! The two older ways of describing a picture next to EXIF (spec MD-03): an
//! XMP packet, which is XML, and IPTC records.

use super::details::Fields;
use roxmltree::{Document, Node};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const EXIF: &str = "http://ns.adobe.com/exif/1.0/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";

fn parsed(packet: &[u8]) -> Option<(&str, Document<'_>)> {
    let text = std::str::from_utf8(packet).ok()?;
    // Some writers pad the packet with zeros.
    // unslop-allow: the mark an XMP packet may begin with
    let text = text.trim_matches(['\0', '\u{FEFF}']).trim();
    Some((text, Document::parse(text).ok()?))
}

/// The element of a property, or nothing when it is missing.
fn property<'a, 'b>(document: &'a Document<'b>, space: &str, name: &str) -> Option<Node<'a, 'b>> {
    document
        .descendants()
        .find(|node| node.has_tag_name((space, name)))
}

/// The texts of a property: a plain one, or the members of its list.
fn texts(document: &Document, space: &str, name: &str) -> Vec<String> {
    let as_attribute = document
        .descendants()
        .find_map(|node| node.attribute((space, name)));
    if let Some(value) = as_attribute {
        return vec![value.to_string()];
    }
    let Some(element) = property(document, space, name) else {
        return Vec::new();
    };
    let members: Vec<_> = element
        .descendants()
        .filter(|node| node.has_tag_name((RDF, "li")))
        .filter_map(|node| node.text())
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect();
    if members.is_empty() {
        let own = element.text().unwrap_or_default().trim().to_string();
        return if own.is_empty() {
            Vec::new()
        } else {
            vec![own]
        };
    }
    members
}

pub fn read_xmp(packet: &[u8]) -> Fields {
    let Some((_, document)) = parsed(packet) else {
        return Fields::default();
    };
    let one = |space, name| texts(&document, space, name).into_iter().next();
    let place = || -> Option<(f64, f64)> {
        Some((
            degrees(&one(EXIF, "GPSLatitude")?)?,
            degrees(&one(EXIF, "GPSLongitude")?)?,
        ))
    };
    Fields {
        title: one(DC, "title").unwrap_or_default(),
        author: texts(&document, DC, "creator").join(", "),
        description: one(DC, "description").unwrap_or_default(),
        keywords: texts(&document, DC, "subject").join(", "),
        copyright: one(DC, "rights").unwrap_or_default(),
        taken: one(EXIF, "DateTimeOriginal")
            .or_else(|| one(PHOTOSHOP, "DateCreated"))
            .map(|date| date.chars().take(19).collect::<String>().replace('T', " "))
            .unwrap_or_default(),
        place: place(),
    }
}

/// "50,27.0168N" or "50,27,1.2N" as degrees.
fn degrees(text: &str) -> Option<f64> {
    let side = text.chars().last()?;
    let parts = text[..text.len() - side.len_utf8()].split(',');
    let mut whole = 0.;
    for (part, share) in parts.zip([1., 60., 3600.]) {
        whole += part.trim().parse::<f64>().ok()? / share;
    }
    Some(if matches!(side, 'S' | 'W') {
        -whole
    } else {
        whole
    })
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `packet` with the fields set, a new one when there is none that can be
/// read. Everything else in it stays as it was, letter for letter.
pub fn write_xmp(packet: Option<&[u8]>, fields: &Fields) -> Vec<u8> {
    const EMPTY: &str = concat!(
        // unslop-allow: the standard has this mark in the first line
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n",
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
        "</rdf:RDF>\n",
        "</x:xmpmeta>\n",
        "<?xpacket end=\"w\"?>"
    );
    let old = packet
        .and_then(parsed)
        .filter(|(_, document)| property(document, RDF, "RDF").is_some());
    let (text, document) = match &old {
        Some((text, document)) => (*text, document),
        None => (EMPTY, &Document::parse(EMPTY).expect("a constant")),
    };
    let names = [
        (DC, "title"),
        (DC, "creator"),
        (DC, "description"),
        (DC, "subject"),
        (DC, "rights"),
        (EXIF, "DateTimeOriginal"),
        (PHOTOSHOP, "DateCreated"),
        (EXIF, "GPSLatitude"),
        (EXIF, "GPSLongitude"),
    ];
    // The old values go, wherever they stand.
    let mut cuts: Vec<std::ops::Range<usize>> = document
        .descendants()
        .filter(|node| {
            names
                .iter()
                .any(|(space, name)| node.has_tag_name((*space, *name)))
        })
        .map(|node| node.range())
        .collect();
    cuts.extend(document.descendants().flat_map(|node| {
        node.attributes()
            .filter(|attribute| {
                names.contains(&(attribute.namespace().unwrap_or(""), attribute.name()))
            })
            .map(|attribute| attribute.range())
            .collect::<Vec<_>>()
    }));
    cuts.sort_by_key(|range| range.start);
    let mut kept = String::with_capacity(text.len() + 1024);
    let mut at = 0;
    for cut in cuts {
        if cut.start >= at {
            kept.push_str(&text[at..cut.start]);
            at = cut.end;
        }
    }
    kept.push_str(&text[at..]);

    let list = |kind: &str, name: &str, members: &[&str]| {
        let members: String = members
            .iter()
            .map(|text| {
                let language = if kind == "Alt" {
                    " xml:lang=\"x-default\""
                } else {
                    ""
                };
                format!("<rdf:li{language}>{}</rdf:li>", escaped(text))
            })
            .collect();
        format!("<dc:{name}><rdf:{kind}>{members}</rdf:{kind}></dc:{name}>\n")
    };
    let mut new = String::new();
    for (kind, name, text) in [
        ("Alt", "title", &fields.title),
        ("Seq", "creator", &fields.author),
        ("Alt", "description", &fields.description),
        ("Alt", "rights", &fields.copyright),
    ] {
        if !text.is_empty() {
            new += &list(kind, name, &[text]);
        }
    }
    let keywords = fields.keyword_list();
    if !keywords.is_empty() {
        new += &list("Bag", "subject", &keywords);
    }
    if !fields.taken.is_empty() {
        let date = fields.taken.replace(' ', "T");
        new += &format!("<exif:DateTimeOriginal>{date}</exif:DateTimeOriginal>\n");
        new += &format!("<photoshop:DateCreated>{date}</photoshop:DateCreated>\n");
    }
    if let Some((latitude, longitude)) = fields.place {
        let minutes = |value: f64, sides: [char; 2]| {
            let side = sides[usize::from(value < 0.)];
            let whole = value.abs().trunc();
            format!("{whole},{:.6}{side}", (value.abs() - whole) * 60.)
        };
        new += &format!(
            "<exif:GPSLatitude>{}</exif:GPSLatitude>\n<exif:GPSLongitude>{}</exif:GPSLongitude>\n",
            minutes(latitude, ['N', 'S']),
            minutes(longitude, ['E', 'W'])
        );
    }
    if !new.is_empty() {
        let end = kept.rfind("</").and_then(|_| {
            let document = Document::parse(&kept).ok()?;
            let rdf = property(&document, RDF, "RDF")?.range();
            kept[rdf.clone()].rfind("</").map(|at| rdf.start + at)
        });
        let description = format!(
            "<rdf:Description xmlns:rdf=\"{RDF}\" rdf:about=\"\" xmlns:dc=\"{DC}\" xmlns:exif=\"{EXIF}\" xmlns:photoshop=\"{PHOTOSHOP}\">\n{new}</rdf:Description>\n"
        );
        if let Some(end) = end {
            kept.insert_str(end, &description);
        }
    }
    kept.into_bytes()
}

// IPTC: records of a marker, two numbers, a length and the text.

const MARKER: u8 = 0x1C;

fn records(block: &[u8]) -> Vec<((u8, u8), &[u8])> {
    let mut out = Vec::new();
    let mut rest = block;
    while let [MARKER, record, set, high, low, tail @ ..] = rest {
        let length = usize::from(u16::from_be_bytes([*high, *low]));
        // Lengths past 32 KB are written another way, and hold no text.
        if length > tail.len() {
            break;
        }
        out.push(((*record, *set), &tail[..length]));
        rest = &tail[length..];
    }
    out
}

const TITLE: u8 = 5;
const KEYWORD: u8 = 25;
const DATE: u8 = 55;
const TIME: u8 = 60;
const AUTHOR: u8 = 80;
const COPYRIGHT: u8 = 116;
const DESCRIPTION: u8 = 120;

pub fn read_iptc(block: &[u8]) -> Fields {
    let records = records(block);
    let all = |set: u8| -> Vec<String> {
        records
            .iter()
            .filter(|(id, _)| *id == (2, set))
            .map(|(_, text)| String::from_utf8_lossy(text).trim().to_string())
            .filter(|text| !text.is_empty())
            .collect()
    };
    let one = |set| all(set).into_iter().next().unwrap_or_default();
    let (date, time) = (one(DATE), one(TIME));
    let taken = match (date.get(..4), date.get(4..6), date.get(6..8)) {
        (Some(year), Some(month), Some(day)) => {
            let time = match (time.get(..2), time.get(2..4), time.get(4..6)) {
                (Some(hour), Some(minute), Some(second)) => format!("{hour}:{minute}:{second}"),
                _ => "00:00:00".to_string(),
            };
            format!("{year}-{month}-{day} {time}")
        }
        _ => String::new(),
    };
    Fields {
        title: one(TITLE),
        author: all(AUTHOR).join(", "),
        description: one(DESCRIPTION),
        keywords: all(KEYWORD).join(", "),
        copyright: one(COPYRIGHT),
        taken,
        place: None,
    }
}

pub fn write_iptc(block: Option<&[u8]>, fields: &Fields) -> Vec<u8> {
    let ours = [TITLE, KEYWORD, DATE, TIME, AUTHOR, COPYRIGHT, DESCRIPTION];
    let mut out = Vec::new();
    let mut put = |id: (u8, u8), text: &[u8]| {
        let text = &text[..text.len().min(32_000)];
        out.extend([MARKER, id.0, id.1]);
        out.extend((text.len() as u16).to_be_bytes());
        out.extend(text);
    };
    // The escape sequence that says the texts are UTF-8.
    put((1, 90), b"\x1B%G");
    let digits: String = fields.taken.chars().filter(char::is_ascii_digit).collect();
    let mut new: Vec<(u8, &str)> = vec![
        (TITLE, &fields.title),
        (AUTHOR, &fields.author),
        (COPYRIGHT, &fields.copyright),
        (DESCRIPTION, &fields.description),
        (DATE, digits.get(..8).unwrap_or_default()),
        (TIME, digits.get(8..14).unwrap_or_default()),
    ];
    new.extend(
        fields
            .keyword_list()
            .into_iter()
            .map(|word| (KEYWORD, word)),
    );
    for (id, text) in records(block.unwrap_or_default()) {
        if id != (1, 90) && !(id.0 == 2 && ours.contains(&id.1)) {
            put(id, text);
        }
    }
    for (set, text) in new.iter().filter(|(_, text)| !text.is_empty()) {
        put((2, *set), text.as_bytes());
    }
    out
}

const PHOTOSHOP_HEAD: &[u8] = b"Photoshop 3.0\0";
const IPTC_RESOURCE: u16 = 0x0404;

/// A part of a Photoshop segment: number, name with its length, and data.
type Resource<'a> = (u16, &'a [u8], &'a [u8]);

/// The parts of a JPEG's Photoshop segment.
fn resources(segment: &[u8]) -> Vec<Resource<'_>> {
    let mut out = Vec::new();
    let mut rest = segment.strip_prefix(PHOTOSHOP_HEAD).unwrap_or_default();
    while let Some(tail) = rest.strip_prefix(b"8BIM") {
        let read = || -> Option<(Resource, &[u8])> {
            let id = u16::from_be_bytes(tail.get(..2)?.try_into().ok()?);
            let name = (usize::from(*tail.get(2)?) + 2) & !1;
            let head = 2 + name;
            let size = u32::from_be_bytes(tail.get(head..head + 4)?.try_into().ok()?) as usize;
            let start = head + 4;
            let data = tail.get(start..start.checked_add(size)?)?;
            let next = tail.get(start + ((size + 1) & !1)..).unwrap_or_default();
            Some(((id, &tail[2..head], data), next))
        };
        let Some((resource, next)) = read() else {
            break;
        };
        out.push(resource);
        rest = next;
    }
    out
}

/// The numbered parts of a Photoshop segment.
pub fn photoshop_parts(segment: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    resources(segment)
        .into_iter()
        .map(|(id, _, data)| (id, data))
}

/// The IPTC records inside a JPEG's Photoshop segment.
pub fn from_photoshop(segment: &[u8]) -> Option<Vec<u8>> {
    resources(segment)
        .into_iter()
        .find(|(id, ..)| *id == IPTC_RESOURCE)
        .map(|(.., data)| data.to_vec())
}

/// The segment with these records; the other resources in it stay.
pub fn into_photoshop(segment: Option<&[u8]>, iptc: &[u8]) -> Vec<u8> {
    let mut out = PHOTOSHOP_HEAD.to_vec();
    let mut put = |id: u16, name: &[u8], data: &[u8]| {
        out.extend(b"8BIM");
        out.extend(id.to_be_bytes());
        out.extend(name);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    };
    for (id, name, data) in resources(segment.unwrap_or_default()) {
        if id != IPTC_RESOURCE {
            put(id, name, data);
        }
    }
    put(IPTC_RESOURCE, &[0, 0], iptc);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Fields {
        Fields {
            title: "Dnipro at dusk".into(),
            author: "Olena Koval".into(),
            description: "Pier & boats <2>".into(),
            keywords: "Kyiv, river, \u{43C}\u{456}\u{441}\u{442}".into(),
            copyright: "CC BY 4.0".into(),
            taken: "2026-06-14 18:32:05".into(),
            place: Some((50.45, -30.52)),
        }
    }

    fn near(a: &Fields, b: &Fields) {
        let (x, y) = (a.place.unwrap(), b.place.unwrap());
        assert!((x.0 - y.0).abs() < 1e-6 && (x.1 - y.1).abs() < 1e-6);
        let same = Fields {
            place: b.place,
            ..a.clone()
        };
        assert_eq!(&same, b);
    }

    #[test]
    fn a_new_packet_keeps_every_field() {
        let packet = write_xmp(None, &fields());
        near(&read_xmp(&packet), &fields());
        let again = write_xmp(Some(&packet), &fields());
        near(&read_xmp(&again), &fields());
        assert_eq!(read_xmp(b"<broken"), Fields::default());
    }

    #[test]
    fn an_old_packet_keeps_what_is_not_changed() {
        let old = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:exif="http://ns.adobe.com/exif/1.0/" xmp:Rating="4" exif:DateTimeOriginal="2020-01-02T03:04:05"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Old</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let read = read_xmp(old);
        assert_eq!(
            (read.title.as_str(), read.taken.as_str()),
            ("Old", "2020-01-02 03:04:05")
        );
        let new = write_xmp(Some(old), &fields());
        let text = std::str::from_utf8(&new).unwrap();
        assert!(
            text.contains(r#"xmp:Rating="4""#) && !text.contains("Old") && !text.contains("2020")
        );
        near(&read_xmp(&new), &fields());
        let cleared = write_xmp(Some(&new), &Fields::default());
        assert_eq!(read_xmp(&cleared), Fields::default());
    }

    #[test]
    fn iptc_records_go_both_ways() {
        let mut old = vec![MARKER, 2, 15, 0, 3];
        old.extend(b"NEW");
        let block = write_iptc(Some(&old), &fields());
        let read = read_iptc(&block);
        let expected = Fields {
            place: None,
            ..fields()
        };
        assert_eq!(read, expected);
        assert!(
            records(&block).contains(&((2, 15), b"NEW")),
            "the category stays"
        );
        let once = write_iptc(Some(&block), &fields());
        assert_eq!(once.len(), block.len());
    }

    #[test]
    fn the_photoshop_segment_keeps_its_other_parts() {
        let mut old = PHOTOSHOP_HEAD.to_vec();
        old.extend(b"8BIM\x03\xED\0\0\0\0\0\x03abc\0");
        assert_eq!(from_photoshop(&old), None);
        let new = into_photoshop(Some(&old), b"records");
        assert_eq!(from_photoshop(&new).unwrap(), b"records");
        assert_eq!(resources(&new).len(), 2);
        assert_eq!(resources(&new)[0], (0x03ED, &[0, 0][..], &b"abc"[..]));
    }
}
