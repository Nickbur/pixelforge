//! Three formats older than most of their readers (spec 9.1): PCX, XBM and
//! XPM.

use image::{Rgba, RgbaImage};
use std::collections::HashMap;

fn fits(width: u32, height: u32, most: u64) -> bool {
    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= most
}

pub fn pcx(file: &[u8], most: u64) -> Option<RgbaImage> {
    let head = file.get(..128)?;
    if head[0] != 10 || head[1] > 5 || head[2] > 1 {
        return None;
    }
    let short = |at: usize| u32::from(u16::from_le_bytes([head[at], head[at + 1]]));
    let width = (short(8) + 1).checked_sub(short(4))?;
    let height = (short(10) + 1).checked_sub(short(6))?;
    let (bits, planes) = (usize::from(head[3]), usize::from(head[65]));
    let stride = short(66) as usize;
    let needed = (width as usize * bits).div_ceil(8);
    if !fits(width, height, most) || stride < needed || ![1, 3, 4].contains(&planes) {
        return None;
    }
    let total = stride * planes * height as usize;
    // A packed pair gives at most 63 bytes of the picture, any other byte one: a
    // head that asks for more than the file can hold is wrong, and is refused
    // before memory is set aside for it.
    let rest = file.len() - head.len();
    let most_bytes = if head[2] == 1 {
        rest / 2 * 63 + rest % 2
    } else {
        rest
    };
    if total > most_bytes {
        return None;
    }
    let mut data = Vec::with_capacity(total);
    let mut bytes = file[128..].iter().copied();
    while data.len() < total {
        let byte = bytes.next()?;
        if head[2] == 1 && byte >= 0xC0 {
            let value = bytes.next()?;
            data.extend(std::iter::repeat_n(value, usize::from(byte & 0x3F)));
        } else {
            data.push(byte);
        }
    }
    // A palette of 256 colours lies at the end, behind a mark of its own.
    let large = file
        .len()
        .checked_sub(769)
        .filter(|at| file[*at] == 12)
        .map(|at| &file[at + 1..]);
    let entry = |index: usize| {
        let palette = match large {
            Some(palette) if bits == 8 => palette,
            _ => &head[16..64],
        };
        let at = index * 3;
        let part = |shift| palette.get(at + shift).copied().unwrap_or(0);
        Rgba([part(0), part(1), part(2), 255])
    };
    let grey = bits == 8 && planes == 1 && large.is_none();
    let sample = |x: u32, y: u32, plane: usize| -> usize {
        let start = (y as usize * planes + plane) * stride;
        let bit = x as usize * bits;
        let byte = data[start + bit / 8];
        let shift = 8 - bits - bit % 8;
        usize::from(byte >> shift) & ((1 << bits) - 1)
    };
    if ![1, 2, 4, 8].contains(&bits) {
        return None;
    }
    Some(RgbaImage::from_fn(width, height, |x, y| {
        match (bits, planes) {
            (8, 3 | 4) => Rgba([
                sample(x, y, 0) as u8,
                sample(x, y, 1) as u8,
                sample(x, y, 2) as u8,
                255,
            ]),
            (1, 1) => {
                let level = if sample(x, y, 0) == 1 { 255 } else { 0 };
                Rgba([level, level, level, 255])
            }
            _ if grey => {
                let level = sample(x, y, 0) as u8;
                Rgba([level, level, level, 255])
            }
            // Each plane gives one bit of the colour's number.
            _ => entry(
                (0..planes)
                    .map(|plane| sample(x, y, plane) << (plane * bits))
                    .sum(),
            ),
        }
    }))
}

/// A black and white picture written as C code.
pub fn xbm(text: &str, most: u64) -> Option<RgbaImage> {
    let defined = |ending: &str| -> Option<u32> {
        text.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            let is_it = words.next()? == "#define" && words.next()?.ends_with(ending);
            is_it.then(|| words.next()?.parse().ok()).flatten()
        })
    };
    let (width, height) = (defined("width")?, defined("height")?);
    if !fits(width, height, most) {
        return None;
    }
    let (_, body) = text.split_once('{')?;
    let (body, _) = body.rsplit_once('}')?;
    let words: Vec<u32> = body
        .split(',')
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .map(|word| {
            let hex = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X"));
            hex.map_or_else(
                || word.parse().ok(),
                |hex| u32::from_str_radix(hex, 16).ok(),
            )
        })
        .collect::<Option<_>>()?;
    let bits = if text.contains("short") { 16 } else { 8 };
    let stride = width.div_ceil(bits);
    if words.len() < (stride * height) as usize {
        return None;
    }
    Some(RgbaImage::from_fn(width, height, |x, y| {
        let word = words[(y * stride + x / bits) as usize];
        let level = if word >> (x % bits) & 1 == 1 { 0 } else { 255 };
        Rgba([level, level, level, 255])
    }))
}

/// A picture of letters, each standing for a colour.
pub fn xpm(text: &str, most: u64) -> Option<RgbaImage> {
    let mut strings = text.split('"').skip(1).step_by(2);
    let head: Vec<usize> = strings
        .next()?
        .split_whitespace()
        .filter_map(|word| word.parse().ok())
        .collect();
    let [width, height, colours, letters, ..] = head[..] else {
        return None;
    };
    let (across, down) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    if !fits(across, down, most) || letters == 0 || letters > 8 {
        return None;
    }
    let mut palette: HashMap<&[u8], Rgba<u8>> = HashMap::new();
    for _ in 0..colours {
        let line = strings.next()?;
        let (key, rest) = line.as_bytes().split_at_checked(letters)?;
        let rest = std::str::from_utf8(rest).ok()?;
        let words: Vec<&str> = rest.split_whitespace().collect();
        let value = words
            .iter()
            .position(|word| *word == "c")
            .or_else(|| words.iter().position(|word| ["g", "m"].contains(word)))
            .map(|at| words[at + 1..].join(" "))?;
        palette.insert(key, named(&value)?);
    }
    let mut out = RgbaImage::new(across, down);
    for y in 0..down {
        let line = strings.next()?.as_bytes();
        for (x, key) in line.chunks_exact(letters).take(width).enumerate() {
            out.put_pixel(x as u32, y, *palette.get(key)?);
        }
    }
    Some(out)
}

/// "#RGB" of any length, "None", or one of the names files use.
fn named(text: &str) -> Option<Rgba<u8>> {
    let lower = text.to_ascii_lowercase();
    if lower == "none" {
        return Some(Rgba([0; 4]));
    }
    if let Some(hex) = lower.strip_prefix('#') {
        let each = hex.len() / 3;
        if !(1..=4).contains(&each) || hex.len() % 3 != 0 || !hex.is_ascii() {
            return None;
        }
        let part = |index: usize| -> Option<u8> {
            let digits = &hex[index * each..(index + 1) * each];
            let value = u32::from_str_radix(digits, 16).ok()?;
            Some((value * 255 / (16u32.pow(each as u32) - 1)) as u8)
        };
        return Some(Rgba([part(0)?, part(1)?, part(2)?, 255]));
    }
    // The names of X11 are those of CSS, with "gray50" and the like besides.
    if let Some(level) = lower
        .strip_prefix("gray")
        .or_else(|| lower.strip_prefix("grey"))
        .and_then(|level| level.parse::<u32>().ok())
    {
        let level = (level.min(100) * 255 / 100) as u8;
        return Some(Rgba([level, level, level, 255]));
    }
    let colour: svgtypes::Color = lower.replace(' ', "").parse().ok()?;
    Some(Rgba([colour.red, colour.green, colour.blue, 255]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(bits: u8, planes: u8, stride: u16) -> Vec<u8> {
        let mut head = vec![0; 128];
        head[..4].copy_from_slice(&[10, 5, 1, bits]);
        head[8] = 3;
        head[10] = 1;
        head[65] = planes;
        head[66..68].copy_from_slice(&stride.to_le_bytes());
        (head[19], head[20], head[21]) = (200, 100, 50);
        head
    }

    #[test]
    fn a_pcx_opens_at_every_depth() {
        let mut colour = head(8, 3, 4);
        for value in [10, 20, 30, 40, 50, 60] {
            colour.extend([0xC4, value]);
        }
        let read = pcx(&colour, 100).unwrap();
        assert_eq!(read.dimensions(), (4, 2));
        assert_eq!(read.get_pixel(3, 1).0, [40, 50, 60, 255]);

        let mut indexed = head(8, 1, 4);
        indexed.extend([1, 2, 3, 4, 5, 6, 7, 8, 12]);
        indexed.extend((0..=255u8).flat_map(|value| [value, 0, 255 - value]));
        assert_eq!(
            pcx(&indexed, 100).unwrap().get_pixel(1, 1).0,
            [6, 0, 249, 255]
        );

        let mut grey = head(8, 1, 4);
        grey.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(pcx(&grey, 100).unwrap().get_pixel(0, 1).0, [5, 5, 5, 255]);

        let mut line = head(1, 1, 2);
        line.extend([0b0100_0000, 0, 0, 0]);
        assert_eq!(pcx(&line, 100).unwrap().get_pixel(1, 0).0, [255; 4]);

        let mut planes = head(1, 4, 2);
        planes.extend([0b1000_0000]);
        planes.extend([0; 15]);
        assert_eq!(
            pcx(&planes, 100).unwrap().get_pixel(0, 0).0,
            [200, 100, 50, 255]
        );

        assert!(pcx(&colour[..130], 100).is_none(), "cut short");
        let mut huge = head(8, 4, u16::MAX);
        huge[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
        huge.extend([0xFF, 0]);
        assert!(
            pcx(&huge, u64::MAX).is_none(),
            "more than the file can hold, refused before it is reserved"
        );
        assert!(pcx(&colour, 7).is_none(), "too large");
        assert!(pcx(b"nonsense", 100).is_none());
    }

    #[test]
    fn an_xbm_opens() {
        let text = "#define dot_width 10\n#define dot_height 2\nstatic char dot_bits[] = {\n 0x01, 0x02, 0xff, 3, };";
        let read = xbm(text, 100).unwrap();
        let level = |x, y| read.get_pixel(x, y).0[0];
        assert_eq!((level(0, 0), level(1, 0), level(9, 0)), (0, 255, 0));
        assert_eq!((level(7, 1), level(9, 1)), (0, 0));
        assert!(xbm("#define a_width 9", 100).is_none());
        let backwards = "#define a_width 1\n#define a_height 1\n} 0x01 {";
        assert!(
            xbm(backwards, 100).is_none(),
            "the braces the wrong way round"
        );
        assert!(xbm(text, 5).is_none());
    }

    #[test]
    fn an_xpm_opens() {
        let text = "/* XPM */\nstatic char *x[] = {\n\"3 2 4 1\",\n\"a c #FF8000\",\n\"b c None\",\n\"c s edge c dark green\",\n\"d c gray50\",\n\"abc\",\n\"cad\"};";
        let read = xpm(text, 100).unwrap();
        assert_eq!(read.get_pixel(0, 0).0, [255, 128, 0, 255]);
        assert_eq!(read.get_pixel(1, 0).0, [0; 4]);
        assert_eq!(read.get_pixel(0, 1).0, [0, 100, 0, 255]);
        assert_eq!(read.get_pixel(2, 1).0, [127, 127, 127, 255]);
        assert_eq!(named("#ffff80000000"), Some(Rgba([255, 127, 0, 255])));
        assert_eq!(named("#12"), None);
        assert!(xpm("\"9 9\"", 100).is_none());
        assert!(xpm(text, 5).is_none());
    }
}
