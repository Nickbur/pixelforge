//! Photoshop files (spec 9.1): the finished picture every PSD and PSB carries,
//! in 8, 16 or 32 bits, and the layers next to it when they look like it.

use super::details::Details;
use super::psd_layers::{Frame, looks_like};
use super::{colour, packet, psd_layers};
use crate::engine::layers::Stack;
use image::{Rgba, RgbaImage};
use std::sync::Arc;

pub(super) struct Cursor<'a> {
    pub rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(count)?;
        self.rest = rest;
        Some(taken)
    }

    pub fn short(&mut self) -> Option<usize> {
        Some(usize::from(u16::from_be_bytes(
            self.take(2)?.try_into().ok()?,
        )))
    }

    pub fn long(&mut self) -> Option<usize> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?) as usize)
    }

    /// A length: four bytes in a PSD, eight in the places a PSB needs more.
    pub fn length(&mut self, large: bool) -> Option<usize> {
        if large {
            usize::try_from(u64::from_be_bytes(self.take(8)?.try_into().ok()?)).ok()
        } else {
            self.long()
        }
    }
}

const GREY: usize = 1;
const INDEXED: usize = 2;
const RGB: usize = 3;
const CMYK: usize = 4;
const DUOTONE: usize = 8;
const LAB: usize = 9;

pub struct Decoded {
    pub pixels: RgbaImage,
    /// Parts of it may be clear.
    pub has_alpha: bool,
    pub details: Details,
    pub layers: Option<Stack>,
    /// The file holds more about its layers than that: see
    /// [`super::Picture::simplified`].
    pub simplified: bool,
    /// See [`super::Picture::reduced`].
    pub reduced: bool,
}

pub fn decode(file: &[u8], most: u64) -> Option<Decoded> {
    let mut file = Cursor { rest: file };
    if file.take(4)? != b"8BPS" {
        return None;
    }
    let large = file.short()? == 2;
    file.take(6)?;
    let channels = file.short()?;
    let (height, width) = (file.long()?, file.long()?);
    let depth = file.short()?;
    let mode = file.short()?;
    if (width as u64).checked_mul(height as u64)? > most
        || width == 0
        || height == 0
        || ![1, 8, 16, 32].contains(&depth)
    {
        return None;
    }
    let length = file.long()?;
    let palette = file.take(length)?;
    let length = file.long()?;
    let resources = file.take(length)?;
    let details = details(resources);
    let length = file.length(large)?;
    let layers = file.take(length)?;
    let packed = file.short()? == 1;

    let used = channels.min(5);
    let row = (width * depth).div_ceil(8);
    let lengths: Vec<usize> = if packed {
        (0..channels * height)
            .map(|_| if large { file.long() } else { file.short() })
            .collect::<Option<_>>()?
    } else {
        Vec::new()
    };
    // The rows read here have to be in the file: a head that promises more is
    // refused before memory is set aside for it. A packed row gives at most 128
    // bytes for every two of its own.
    let enough = if packed {
        let rows = &lengths[..used * height];
        rows.iter().all(|length| *length >= row.div_ceil(128) * 2)
            && rows.iter().sum::<usize>() <= file.rest.len()
    } else {
        used * height * row <= file.rest.len()
    };
    if !enough {
        return None;
    }
    let mut planes = vec![vec![0u8; width * height]; used];
    let mut line = vec![0u8; row];
    for (index, plane) in planes.iter_mut().enumerate() {
        for (y, out) in plane.chunks_exact_mut(width).enumerate() {
            if packed {
                let data = file.take(lengths[index * height + y])?;
                unpack(data, &mut line);
            } else {
                line.copy_from_slice(file.take(row)?);
            }
            match depth {
                8 => out.copy_from_slice(&line),
                16 => {
                    for (value, pair) in out.iter_mut().zip(line.as_chunks::<2>().0) {
                        *value = pair[0];
                    }
                }
                32 => {
                    for (value, four) in out.iter_mut().zip(line.as_chunks::<4>().0) {
                        *value = colour::from_linear(f32::from_be_bytes(*four));
                    }
                }
                1 => {
                    for (x, value) in out.iter_mut().enumerate() {
                        let set = line[x / 8] >> (7 - x % 8) & 1 == 1;
                        *value = if set { 0 } else { 255 };
                    }
                }
                _ => return None,
            }
        }
    }

    let colours = match mode {
        0 | GREY | INDEXED | DUOTONE => 1,
        RGB | LAB => 3,
        CMYK => 4,
        _ => return None,
    };
    if planes.len() < colours {
        return None;
    }
    // A negative layer count says the first extra channel is the picture's
    // transparency, not a saved selection.
    let has_alpha = planes.len() > colours && layers_have_alpha(layers, large);
    let alpha = |at: usize| if has_alpha { planes[colours][at] } else { 255 };
    let pixel = |at: usize| -> [u8; 4] {
        match mode {
            RGB => [planes[0][at], planes[1][at], planes[2][at], alpha(at)],
            INDEXED => {
                let index = usize::from(planes[0][at]);
                let part = |shift: usize| palette.get(shift * 256 + index).copied().unwrap_or(0);
                [part(0), part(1), part(2), alpha(at)]
            }
            LAB => {
                let [r, g, b] = from_lab(planes[0][at], planes[1][at], planes[2][at]);
                [r, g, b, alpha(at)]
            }
            _ => {
                let grey = planes[0][at];
                [grey, grey, grey, alpha(at)]
            }
        }
    };
    let (width, height) = (width as u32, height as u32);
    let mut pixels = if mode == CMYK {
        // Photoshop keeps ink the other way round: 0 is all of it.
        let ink: Vec<u8> = (0..planes[0].len())
            .flat_map(|at| [0, 1, 2, 3].map(|ink: usize| 255 - planes[ink][at]))
            .collect();
        let icc = details.icc.as_deref().map(Vec::as_slice);
        let mut pixels = colour::cmyk_to_screen(&ink, width, height, icc);
        for (at, pixel) in pixels.pixels_mut().enumerate() {
            pixel.0[3] = alpha(at);
        }
        pixels
    } else {
        RgbaImage::from_fn(width, height, |x, y| Rgba(pixel((y * width + x) as usize)))
    };
    if has_alpha {
        // The colours are laid over white; take the white out again.
        for pixel in pixels.pixels_mut() {
            let part = u32::from(pixel.0[3]);
            if (1..255).contains(&part) {
                for value in &mut pixel.0[..3] {
                    let over = u32::from(*value).saturating_sub(255 - part);
                    *value = (over * 255 / part).min(255) as u8;
                }
            }
        }
    }
    let details = if mode == RGB {
        details
    } else {
        // The pixels are sRGB now, not what the profile says.
        Details {
            icc: None,
            ..details
        }
    };
    let has_layers = layers.len() > 8;
    let readable = matches!(mode, RGB | GREY) && matches!(depth, 8 | 16);
    let frame = Frame {
        size: (width, height),
        large,
        grey: mode == GREY,
        depth,
    };
    let read = (has_layers && readable)
        .then(|| psd_layers::read(layers, frame))
        .flatten();
    let (stack, whole) = read.map_or((None, false), |(stack, whole)| (Some(stack), whole));
    if let Some(stack) = &stack
        && !is_finished(resources)
    {
        // Saved to be small: the picture next to the layers is empty.
        pixels = stack.flat().as_ref().clone();
    }
    let stack = stack.filter(|stack| looks_like(stack, &pixels));
    // A PSD is saved in RGB at 8 bits, with a transparency and nothing else.
    let reduced = depth > 8
        || matches!(mode, CMYK | LAB | DUOTONE)
        || channels > colours + usize::from(has_alpha);
    Some(Decoded {
        pixels,
        has_alpha,
        details,
        simplified: has_layers && !(whole && stack.is_some()),
        reduced,
        layers: stack,
    })
}

/// Whether the head of a file names a picture of more than `most` pixels.
pub fn too_large(file: &[u8], most: u64) -> bool {
    let side = |at: usize| {
        let bytes = file.get(at..at + 4)?.try_into().ok()?;
        Some(u64::from(u32::from_be_bytes(bytes)))
    };
    matches!((side(14), side(18)), (Some(height), Some(width)) if height * width > most)
}

/// Whether the file has a finished picture, as it says itself.
fn is_finished(section: &[u8]) -> bool {
    let segment = [b"Photoshop 3.0\0", section].concat();
    let version = packet::photoshop_parts(&segment).find(|(id, _)| *id == 0x0421);
    version.is_none_or(|(_, data)| data.get(4) != Some(&0))
}

fn layers_have_alpha(section: &[u8], large: bool) -> bool {
    let mut section = Cursor { rest: section };
    let mut count = || -> Option<i16> {
        let length = section.length(large)?;
        let mut info = section.take(length)?;
        if length == 0 {
            info = psd_layers::deep_block(&mut section, large)?;
        }
        Some(i16::from_be_bytes(info.get(..2)?.try_into().ok()?))
    };
    count().is_some_and(|count| count < 0)
}

/// PackBits: a count, then that many bytes, or one byte to repeat.
pub(super) fn unpack(data: &[u8], out: &mut [u8]) {
    let mut data = data.iter().copied();
    let mut at = 0;
    while at < out.len() {
        let Some(head) = data.next() else {
            break;
        };
        match head as i8 {
            -128 => {}
            count @ 0.. => {
                for _ in 0..=count {
                    if let (Some(value), Some(place)) = (data.next(), out.get_mut(at)) {
                        *place = value;
                    }
                    at += 1;
                }
            }
            count => {
                let value = data.next().unwrap_or(0);
                let end = (at + 1 + usize::from(count.unsigned_abs())).min(out.len());
                out[at..end].fill(value);
                at = end;
            }
        }
    }
}

/// The colour profile, EXIF, XMP, IPTC and the resolution among the image
/// resources.
fn details(section: &[u8]) -> Details {
    let mut details = Details::default();
    let segment = [b"Photoshop 3.0\0", section].concat();
    for (id, data) in packet::photoshop_parts(&segment) {
        match id {
            0x0404 => details.iptc = Some(data.to_vec()),
            0x040F => details.icc = Some(Arc::new(data.to_vec())),
            0x0422 => details.exif = Some(data.to_vec()),
            0x0424 => details.xmp = Some(data.to_vec()),
            0x03ED => {
                details.dpi = data
                    .get(..4)
                    .and_then(|fixed| fixed.try_into().ok())
                    .map(|fixed| u32::from_be_bytes(fixed) as f32 / 65536.);
            }
            _ => {}
        }
    }
    details
}

/// CIE Lab at the D50 of print, as sRGB.
fn from_lab(l: u8, a: u8, b: u8) -> [u8; 3] {
    let l = f32::from(l) / 255. * 100.;
    let (a, b) = (f32::from(a) - 128., f32::from(b) - 128.);
    let y = (l + 16.) / 116.;
    let back = |value: f32| {
        if value > 6. / 29. {
            value.powi(3)
        } else {
            (value - 4. / 29.) * 3. * (6f32 / 29.).powi(2)
        }
    };
    let (x, y, z) = (
        0.9642 * back(y + a / 500.),
        back(y),
        0.8249 * back(y - b / 200.),
    );
    [
        3.1339 * x - 1.6169 * y - 0.4906 * z,
        -0.9788 * x + 1.9161 * y + 0.0335 * z,
        0.0719 * x - 0.2290 * y + 1.4052 * z,
    ]
    .map(colour::from_linear)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sample {
        mode: u16,
        depth: u16,
        planes: Vec<Vec<u8>>,
        palette: Vec<u8>,
        alpha: bool,
        packed: bool,
        large: bool,
    }

    const PLAIN: Sample = Sample {
        mode: 3,
        depth: 8,
        planes: Vec::new(),
        palette: Vec::new(),
        alpha: false,
        packed: false,
        large: false,
    };

    /// A picture of 4x2 pixels.
    fn file(sample: &Sample) -> Vec<u8> {
        let mut out = b"8BPS".to_vec();
        out.extend(if sample.large { [0, 2] } else { [0, 1] });
        out.extend([0; 6]);
        out.extend((sample.planes.len() as u16).to_be_bytes());
        out.extend(2u32.to_be_bytes());
        out.extend(4u32.to_be_bytes());
        out.extend(sample.depth.to_be_bytes());
        out.extend(sample.mode.to_be_bytes());
        out.extend((sample.palette.len() as u32).to_be_bytes());
        out.extend(&sample.palette);
        let resolution =
            b"8BIM\x03\xED\0\0\0\0\0\x10\x01\x2C\0\0\0\x01\0\x01\x01\x2C\0\0\0\x01\0\x01";
        out.extend((resolution.len() as u32).to_be_bytes());
        out.extend(resolution);
        let layers: &[u8] = if sample.alpha {
            &[0, 0, 0, 2, 0xFF, 0xFF]
        } else {
            &[]
        };
        let layers = if sample.large && sample.alpha {
            vec![0, 0, 0, 0, 0, 0, 0, 2, 0xFF, 0xFF]
        } else {
            layers.to_vec()
        };
        if sample.large {
            out.extend((layers.len() as u64).to_be_bytes());
        } else {
            out.extend((layers.len() as u32).to_be_bytes());
        }
        out.extend(layers);
        out.extend([0, u8::from(sample.packed)]);
        if sample.packed {
            let rows: Vec<Vec<u8>> = sample
                .planes
                .iter()
                .flat_map(|plane| plane.chunks(4))
                .map(|row| {
                    if row.iter().all(|value| *value == row[0]) {
                        vec![(-3i8) as u8, row[0]]
                    } else {
                        [&[3u8], row].concat()
                    }
                })
                .collect();
            for row in &rows {
                if sample.large {
                    out.extend((row.len() as u32).to_be_bytes());
                } else {
                    out.extend((row.len() as u16).to_be_bytes());
                }
            }
            out.extend(rows.concat());
        } else {
            out.extend(sample.planes.concat());
        }
        out
    }

    fn ramp(step: u8) -> Vec<u8> {
        (0..8).map(|index| index * step).collect()
    }

    #[test]
    fn an_rgb_picture_opens_plain_and_packed() {
        for (packed, large) in [(false, false), (true, false), (true, true)] {
            let file = file(&Sample {
                planes: vec![ramp(10), ramp(20), vec![90; 8]],
                packed,
                large,
                ..PLAIN
            });
            let read = decode(&file, 1000).unwrap();
            assert_eq!((read.pixels.dimensions(), read.has_alpha), ((4, 2), false));
            assert_eq!(read.pixels.get_pixel(1, 1).0, [50, 100, 90, 255]);
            assert_eq!(read.details.dpi, Some(300.));
            assert!(read.layers.is_none() && !read.simplified);
            assert!(decode(&file, 7).is_none(), "too large");
            assert!(decode(&file[..file.len() - 3], 1000).is_none(), "cut short");
        }
    }

    #[test]
    fn transparency_is_told_from_a_saved_selection() {
        let planes = vec![vec![191; 8], vec![191; 8], vec![191; 8], vec![128; 8]];
        let sample = |alpha| Sample {
            planes: planes.clone(),
            alpha,
            ..PLAIN
        };
        let read = decode(&file(&sample(true)), 1000).unwrap();
        assert!(read.has_alpha);
        let [r, .., a] = read.pixels.get_pixel(0, 0).0;
        assert!(r.abs_diff(127) < 2 && a == 128, "{r}");
        let read = decode(&file(&sample(false)), 1000).unwrap();
        assert!(!read.has_alpha);
        assert_eq!(read.pixels.get_pixel(0, 0).0, [191, 191, 191, 255]);
    }

    #[test]
    fn the_other_modes_become_rgb() {
        let first = |sample: Sample| {
            let read = decode(&file(&sample), 1000).unwrap();
            read.pixels.get_pixel(1, 0).0
        };
        let grey = Sample {
            mode: 1,
            planes: vec![ramp(30)],
            ..PLAIN
        };
        assert_eq!(first(grey), [30, 30, 30, 255]);
        let deep = Sample {
            mode: 1,
            depth: 16,
            planes: vec![ramp(1).iter().flat_map(|value| [value * 9, 0]).collect()],
            ..PLAIN
        };
        assert_eq!(first(deep), [9, 9, 9, 255]);
        let mut palette = vec![0; 768];
        (palette[1], palette[257], palette[513]) = (11, 22, 33);
        let indexed = Sample {
            mode: 2,
            planes: vec![ramp(1)],
            palette,
            ..PLAIN
        };
        assert_eq!(first(indexed), [11, 22, 33, 255]);
        let cmyk = Sample {
            mode: 4,
            planes: vec![vec![0; 8], vec![255; 8], vec![255; 8], vec![255; 8]],
            ..PLAIN
        };
        assert_eq!(first(cmyk), [0, 255, 255, 255]);
        let lab = Sample {
            mode: 9,
            planes: vec![vec![255; 8], vec![128; 8], vec![128; 8]],
            ..PLAIN
        };
        assert!(first(lab)[..3].iter().all(|value| *value > 250));
        let line = Sample {
            mode: 0,
            depth: 1,
            planes: vec![vec![0b0100_0000, 0]],
            ..PLAIN
        };
        assert_eq!(first(line), [0, 0, 0, 255]);
        let float = Sample {
            depth: 32,
            planes: vec![1f32.to_be_bytes().repeat(8); 3],
            ..PLAIN
        };
        assert_eq!(first(float), [255; 4]);
        let unknown = Sample {
            mode: 7,
            planes: vec![ramp(1)],
            ..PLAIN
        };
        assert!(decode(&file(&unknown), 1000).is_none());
    }

    #[test]
    fn what_saving_over_the_file_would_lose_is_told() {
        let reduced = |sample: Sample| decode(&file(&sample), 1000).unwrap().reduced;
        let colour = || vec![ramp(1), ramp(2), ramp(3)];
        assert!(!reduced(Sample {
            planes: colour(),
            ..PLAIN
        }));
        assert!(!reduced(Sample {
            mode: 2,
            planes: vec![ramp(1)],
            palette: vec![0; 768],
            ..PLAIN
        }));
        assert!(
            reduced(Sample {
                mode: 1,
                depth: 16,
                planes: vec![vec![0; 16]],
                ..PLAIN
            }),
            "16 bits"
        );
        assert!(
            reduced(Sample {
                mode: 4,
                planes: vec![vec![0; 8]; 4],
                ..PLAIN
            }),
            "inks"
        );
        let selection = [colour(), vec![ramp(4)]].concat();
        assert!(
            reduced(Sample {
                planes: selection.clone(),
                ..PLAIN
            }),
            "a saved selection"
        );
        assert!(
            !reduced(Sample {
                planes: selection,
                alpha: true,
                ..PLAIN
            }),
            "the transparency"
        );
    }

    #[test]
    fn a_head_that_promises_more_than_the_file_holds_is_refused_at_once() {
        let good = || {
            file(&Sample {
                planes: vec![ramp(1), ramp(2), ramp(3)],
                ..PLAIN
            })
        };
        let mut deep = good();
        deep[22..24].copy_from_slice(&u16::MAX.to_be_bytes());
        assert!(decode(&deep, u64::MAX).is_none(), "65535 bits a channel");
        for packed in [false, true] {
            let mut wide = file(&Sample {
                planes: vec![ramp(1), ramp(2), ramp(3)],
                packed,
                ..PLAIN
            });
            wide[18..22].copy_from_slice(&199_000_000u32.to_be_bytes());
            assert!(decode(&wide, u64::MAX).is_none(), "packed: {packed}");
        }
    }

    #[test]
    fn a_deep_picture_tells_its_transparency_in_a_block_of_its_own() {
        let section = |count: [u8; 2]| {
            let mut out = vec![0; 8];
            out.extend(b"8BIMLr16");
            out.extend(4u32.to_be_bytes());
            out.extend(count);
            out.extend([0, 0]);
            out
        };
        assert!(layers_have_alpha(&section([0xFF, 0xFF]), false));
        assert!(!layers_have_alpha(&section([0, 1]), false));
        assert!(!layers_have_alpha(&[0; 8], false), "no such block");
    }
}
