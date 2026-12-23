//! Palettes (spec PT-09): the colours a picture is made of, and the files
//! other programs keep colours in.

use image::{Rgba, RgbaImage};

/// The most colours a palette holds here.
pub const MOST: usize = 256;

/// Pixels looked at; more would not change the answer.
const SAMPLE: usize = 60_000;

/// The main colours of a picture, the dark ones first: the pixels are cut into
/// boxes along their widest channel, and each box gives its mean.
pub fn of_picture(pixels: &RgbaImage, count: usize) -> Vec<Rgba<u8>> {
    let total = (pixels.width() * pixels.height()) as usize;
    let step = (total / SAMPLE).max(1);
    // A step that shares no factor with the width takes every column.
    let step = if (pixels.width() as usize).is_multiple_of(step) && step > 1 {
        step + 1
    } else {
        step
    };
    let seen: Vec<[u8; 3]> = pixels
        .pixels()
        .step_by(step)
        .filter(|pixel| pixel.0[3] > 127)
        .map(|pixel| [pixel.0[0], pixel.0[1], pixel.0[2]])
        .collect();
    if seen.is_empty() {
        return Vec::new();
    }
    let spread = |part: &[[u8; 3]]| -> (u8, usize) {
        (0..3)
            .map(|channel| {
                let values = || part.iter().map(|pixel| pixel[channel]);
                let range = values().max().unwrap_or(0) - values().min().unwrap_or(0);
                (range, channel)
            })
            .max()
            .unwrap_or((0, 0))
    };
    let mut boxes = vec![seen];
    while boxes.len() < count {
        // The box with the most to tell apart: wide, and full of pixels.
        let Some((index, (range, channel))) = boxes
            .iter()
            .enumerate()
            .map(|(index, part)| (index, spread(part)))
            .max_by_key(|(index, (range, _))| {
                u64::from(*range) * u64::from(*range) * (boxes[*index].len() as f64).sqrt() as u64
            })
        else {
            break;
        };
        if range < 8 {
            break;
        }
        let mut part = boxes.swap_remove(index);
        part.sort_unstable_by_key(|pixel| pixel[channel]);
        let middle = u16::midpoint(
            u16::from(part[0][channel]),
            u16::from(part[part.len() - 1][channel]),
        );
        let cut = part.partition_point(|pixel| u16::from(pixel[channel]) <= middle);
        let rest = part.split_off(cut);
        boxes.extend([part, rest]);
    }
    let mut colours: Vec<Rgba<u8>> = boxes
        .iter()
        .map(|part| {
            let mean = [0, 1, 2].map(|channel| {
                let sum: u64 = part.iter().map(|pixel| u64::from(pixel[channel])).sum();
                (sum / part.len() as u64) as u8
            });
            Rgba([mean[0], mean[1], mean[2], 255])
        })
        .collect();
    colours.sort_unstable_by_key(|colour| {
        let [r, g, b, _] = colour.0.map(u32::from);
        299 * r + 587 * g + 114 * b
    });
    colours.dedup();
    colours
}

/// The endings of the files read here.
pub const ENDINGS: [&str; 6] = ["gpl", "hex", "txt", "pal", "aco", "ase"];

/// The colours of a palette file, whatever program wrote it.
pub fn read(file: &[u8]) -> Option<Vec<Rgba<u8>>> {
    let mut colours = if file.starts_with(b"ASEF") {
        swatch_exchange(file)?
    } else if file.starts_with(b"RIFF") {
        riff(file)?
    } else if matches!(file.get(..2), Some([0, 1 | 2])) {
        photoshop(file)?
    } else {
        text(&String::from_utf8_lossy(file))
    };
    colours.truncate(MOST);
    (!colours.is_empty()).then_some(colours)
}

/// GIMP's and Paint Shop's lists of numbers, or one hex code a line.
fn text(file: &str) -> Vec<Rgba<u8>> {
    file.lines()
        .filter_map(|line| {
            let line = line.trim();
            let numbers: Vec<u8> = line
                .split_whitespace()
                .map_while(|word| word.parse().ok())
                .collect();
            if let [r, g, b, ..] = numbers[..] {
                return Some(Rgba([r, g, b, 255]));
            }
            let word = line.split([' ', ',', ';', '\t']).next()?;
            let digits = word.trim_start_matches('#');
            // Eight digits are alpha and a colour, as Paint.NET writes them.
            // The cut is by bytes, and a word of other letters has no byte
            // boundary to promise there.
            let digits = if digits.len() == 8 {
                digits.get(2..)?
            } else {
                digits
            };
            (digits.len() == 6 && digits.is_ascii())
                .then(|| crate::picture::stats::parse_hex(digits))
                .flatten()
        })
        .collect()
}

fn short(file: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(file.get(at..at + 2)?.try_into().ok()?))
}

/// Photoshop's .aco: a kind and four numbers for each colour.
fn photoshop(file: &[u8]) -> Option<Vec<Rgba<u8>>> {
    let count = usize::from(short(file, 2)?);
    let colours = (0..count).filter_map(|index| {
        let at = 4 + index * 10;
        let part = |shift: usize| short(file, at + 2 + shift * 2);
        let byte = |value: u16| (value >> 8) as u8;
        Some(match short(file, at)? {
            0 => Rgba([byte(part(0)?), byte(part(1)?), byte(part(2)?), 255]),
            1 => crate::picture::stats::from_hsv(
                f32::from(part(0)?) / 65_535. * 360.,
                f32::from(part(1)?) / 655.35,
                f32::from(part(2)?) / 655.35,
            ),
            2 => {
                let ink = [part(0)?, part(1)?, part(2)?, part(3)?].map(|ink| 255 - byte(ink));
                inks(ink.map(|ink| f32::from(ink) / 255.))
            }
            8 => {
                let level = 255 - (u32::from(part(0)?) * 255 / 10_000).min(255) as u8;
                Rgba([level, level, level, 255])
            }
            _ => return None,
        })
    });
    Some(colours.collect())
}

fn inks([c, m, y, k]: [f32; 4]) -> Rgba<u8> {
    let part = |ink: f32| ((1. - ink) * (1. - k) * 255.).round() as u8;
    Rgba([part(c), part(m), part(y), 255])
}

/// Adobe's Swatch Exchange: blocks, of which the colours are one kind.
fn swatch_exchange(file: &[u8]) -> Option<Vec<Rgba<u8>>> {
    let mut out = Vec::new();
    let mut at = 12;
    while let Some(kind) = short(file, at) {
        let length = u32::from_be_bytes(file.get(at + 2..at + 6)?.try_into().ok()?) as usize;
        let block = file.get(at + 6..at + 6 + length)?;
        at += 6 + length;
        if kind != 1 {
            continue;
        }
        let start = 2 + usize::from(short(block, 0)?) * 2;
        let number = |index: usize| -> Option<f32> {
            let at = start + 4 + index * 4;
            Some(f32::from_be_bytes(block.get(at..at + 4)?.try_into().ok()?).clamp(0., 1.))
        };
        let byte = |value: f32| (value * 255.).round() as u8;
        match block.get(start..start + 4)? {
            b"RGB " => out.push(Rgba([
                byte(number(0)?),
                byte(number(1)?),
                byte(number(2)?),
                255,
            ])),
            b"CMYK" => out.push(inks([number(0)?, number(1)?, number(2)?, number(3)?])),
            b"Gray" => {
                let level = byte(number(0)?);
                out.push(Rgba([level, level, level, 255]));
            }
            _ => {}
        }
    }
    Some(out)
}

/// Microsoft's .pal.
fn riff(file: &[u8]) -> Option<Vec<Rgba<u8>>> {
    let start = file.windows(4).position(|part| part == b"data")? + 12;
    let entries = file.get(start..)?.as_chunks::<4>().0;
    Some(
        entries
            .iter()
            .map(|[r, g, b, _]| Rgba([*r, *g, *b, 255]))
            .collect(),
    )
}

/// GIMP's format, which most other programs read too.
pub fn write(name: &str, colours: &[Rgba<u8>]) -> String {
    let mut out = format!("GIMP Palette\nName: {name}\nColumns: 8\n#\n");
    for colour in colours {
        let [r, g, b, _] = colour.0;
        out += &format!("{r:3} {g:3} {b:3}\t#{r:02X}{g:02X}{b:02X}\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(r: u8, g: u8, b: u8) -> Rgba<u8> {
        Rgba([r, g, b, 255])
    }

    #[test]
    fn a_picture_gives_the_colours_it_is_made_of() {
        let picture = RgbaImage::from_fn(90, 30, |x, _| match x / 30 {
            0 => rgb(20, 30, 40),
            1 => rgb(200, 60, 40),
            _ => rgb(240, 240, 230),
        });
        let colours = of_picture(&picture, 8);
        assert_eq!(
            colours,
            [rgb(20, 30, 40), rgb(200, 60, 40), rgb(240, 240, 230)]
        );
        let ramp = RgbaImage::from_fn(256, 4, |x, _| rgb(x as u8, x as u8, x as u8));
        assert_eq!(of_picture(&ramp, 8).len(), 8);
        assert!(of_picture(&RgbaImage::new(9, 9), 8).is_empty(), "all clear");
    }

    #[test]
    fn a_palette_comes_back_from_its_file() {
        let colours = vec![rgb(1, 2, 3), rgb(200, 100, 50)];
        let file = write("Podil", &colours);
        assert_eq!(read(file.as_bytes()).unwrap(), colours);
    }

    #[test]
    fn the_files_of_other_programs_are_read() {
        let jasc = b"JASC-PAL\r\n0100\r\n2\r\n10 20 30\r\n40 50 60\r\n";
        assert_eq!(read(jasc).unwrap(), [rgb(10, 20, 30), rgb(40, 50, 60)]);
        let hex = b"; a list\n9DB7C4\n#102030\nFFc80000\n";
        assert_eq!(
            read(hex).unwrap(),
            [rgb(0x9D, 0xB7, 0xC4), rgb(16, 32, 48), rgb(200, 0, 0)]
        );
        let mut aco = vec![0, 1, 0, 4];
        aco.extend([0, 0, 255, 255, 128, 0, 0, 0, 0, 0]);
        aco.extend([0, 1, 0, 0, 255, 255, 255, 255, 0, 0]);
        aco.extend([0, 2, 255, 255, 255, 255, 255, 255, 0, 0]);
        aco.extend([0, 8, 0x27, 0x10, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            read(&aco).unwrap(),
            [rgb(255, 128, 0), rgb(255, 0, 0), rgb(0, 0, 0), rgb(0, 0, 0)]
        );
        let mut riff = b"RIFF\x18\0\0\0PAL data\x0C\0\0\0\0\x03\x02\0".to_vec();
        riff.extend([1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(read(&riff).unwrap(), [rgb(1, 2, 3), rgb(4, 5, 6)]);
        assert_eq!(read(b"shopping list"), None);
    }

    #[test]
    fn a_word_of_eight_bytes_that_is_no_colour_is_passed_over() {
        let file = "a\u{e9}12345\n#102030\n".as_bytes();
        assert_eq!(read(file).unwrap(), [rgb(16, 32, 48)]);
    }

    #[test]
    fn a_swatch_exchange_file_is_read() {
        let mut file = b"ASEF\0\x01\0\0\0\0\0\x03".to_vec();
        let mut add = |model: &[u8; 4], numbers: &[f32]| {
            let mut block = vec![0, 2, 0, b'A', 0, 0];
            block.extend(model);
            block.extend(numbers.iter().flat_map(|number| number.to_be_bytes()));
            block.extend([0, 0]);
            file.extend([0, 1]);
            file.extend((block.len() as u32).to_be_bytes());
            file.extend(block);
        };
        add(b"RGB ", &[1., 0.5, 0.]);
        add(b"CMYK", &[0., 1., 1., 0.]);
        add(b"Gray", &[0.2]);
        assert_eq!(
            read(&file).unwrap(),
            [rgb(255, 128, 0), rgb(255, 0, 0), rgb(51, 51, 51)]
        );
    }
}
