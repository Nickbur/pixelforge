//! Damaged and hostile files (spec 9.1). Whatever bytes a file holds, opening it
//! gives a picture or an error. Release builds end the program on a panic, and
//! with it the unsaved changes of the picture that is open: a broken file met
//! by Next, Compare or a watermark must never do that.

use super::decode::open;
use super::details::Details;
use super::encode::{Level, Options, Order, Packing, Sampling, make};
use crate::engine::job::Job;
use crate::engine::layers::{Layer, Look, Stack};
use crate::testing::{Folder, coordinates};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// A picture with an edge, clear parts and some noise, so the encoders use
/// more of what their formats have.
fn picture() -> RgbaImage {
    let mut pixels = coordinates(23, 17);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        pixel.0[2] = ((x * 37 + y * 91) % 251) as u8;
        if x < 4 {
            pixel.0[3] = (y * 15) as u8;
        }
    }
    pixels
}

/// What the program writes, the details of a camera included.
fn written(options: Options) -> Vec<u8> {
    let mut details = Details::default();
    details.set_fields(&super::details::Fields {
        title: "Podil".into(),
        author: "Olena Koval".into(),
        ..super::details::Fields::default()
    });
    details.dpi = Some(300.);
    let mut stack = Stack::of(Arc::new(picture()), true);
    if options == Options::Psd {
        let square = RgbaImage::from_pixel(6, 5, Rgba([200, 0, 0, 180]));
        let layer = Layer::of_piece(Look::named("Square"), (23, 17), (3, 4), &square);
        stack.splice(1, 0, vec![layer], 1);
    }
    let order = Order {
        picture: stack,
        options,
        details,
        profile: None,
        source: None,
    };
    make(&order, &Job::default()).unwrap().bytes
}

/// What other programs write, in the formats Pixelforge only reads.
fn by_others(format: ImageFormat) -> Vec<u8> {
    let image = match format {
        ImageFormat::Hdr | ImageFormat::OpenExr => {
            DynamicImage::ImageRgb32F(DynamicImage::ImageRgba8(picture()).into_rgb32f())
        }
        ImageFormat::Pnm => {
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(picture()).into_rgb8())
        }
        ImageFormat::Farbfeld => {
            DynamicImage::ImageRgba16(DynamicImage::ImageRgba8(picture()).into_rgba16())
        }
        _ => DynamicImage::ImageRgba8(picture()),
    };
    let mut out = Vec::new();
    image.write_to(&mut Cursor::new(&mut out), format).unwrap();
    out
}

/// Every kind of file that opens, with the ending it is saved under.
fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let mut out = vec![
        (
            "jpg",
            written(Options::Jpeg {
                quality: 80,
                sampling: Sampling::Half,
                progressive: false,
                keeps: false,
            }),
        ),
        (
            "jpg",
            written(Options::Jpeg {
                quality: 60,
                sampling: Sampling::Quarter,
                progressive: true,
                keeps: false,
            }),
        ),
        (
            "png",
            written(Options::Png {
                level: Level::Fast,
                deep: false,
            }),
        ),
        (
            "png",
            written(Options::Png {
                level: Level::Normal,
                deep: true,
            }),
        ),
        (
            "webp",
            written(Options::WebP {
                lossless: true,
                quality: 80.,
                effort: 2,
            }),
        ),
        (
            "webp",
            written(Options::WebP {
                lossless: false,
                quality: 70.,
                effort: 2,
            }),
        ),
        ("tif", written(Options::Tiff(Packing::Deflate))),
        ("tif", written(Options::Tiff(Packing::Lzw))),
        ("bmp", written(Options::Bmp)),
        ("gif", written(Options::Gif)),
        ("ico", written(Options::Ico)),
        ("psd", written(Options::Psd)),
        (
            "avif",
            written(Options::Avif {
                quality: 70,
                speed: 10,
            }),
        ),
        ("tga", by_others(ImageFormat::Tga)),
        ("qoi", by_others(ImageFormat::Qoi)),
        ("ppm", by_others(ImageFormat::Pnm)),
        ("ff", by_others(ImageFormat::Farbfeld)),
        ("hdr", by_others(ImageFormat::Hdr)),
        ("exr", by_others(ImageFormat::OpenExr)),
        (
            "svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect x="4" y="3" width="20" height="10" fill="#c84"/><circle cx="30" cy="20" r="6" stroke="red"/><text x="2" y="28">Podil</text></svg>"##.to_vec(),
        ),
        (
            "xpm",
            b"/* XPM */\nstatic char *x[] = {\n\"3 2 3 1\",\n\"a c #FF8000\",\n\"b c None\",\n\"c c gray50\",\n\"abc\",\n\"cba\"};".to_vec(),
        ),
        (
            "xbm",
            b"#define dot_width 10\n#define dot_height 2\nstatic char dot_bits[] = {\n 0x01, 0x02, 0xff, 3, };".to_vec(),
        ),
    ];
    // A PCX of 4 by 2 pixels, packed, in three planes.
    let mut pcx = vec![0; 128];
    pcx[..4].copy_from_slice(&[10, 5, 1, 8]);
    (pcx[8], pcx[10], pcx[65], pcx[66]) = (3, 1, 3, 4);
    for value in [10, 20, 30, 40, 50, 60] {
        pcx.extend([0xC4, value]);
    }
    out.push(("pcx", pcx));
    // An animation and a file with pages.
    let mut gif = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
        for side in [1u8, 2] {
            let pixels = RgbaImage::from_pixel(7, 5, Rgba([side * 90, 0, 0, 255]));
            encoder.encode_frame(image::Frame::new(pixels)).unwrap();
        }
    }
    out.push(("gif", gif));
    let mut tiff = Vec::new();
    {
        use tiff::encoder::{TiffEncoder, colortype};
        let mut encoder = TiffEncoder::new(Cursor::new(&mut tiff)).unwrap();
        encoder
            .write_image::<colortype::RGB8>(2, 1, &[9, 8, 7, 6, 5, 4])
            .unwrap();
        encoder
            .write_image::<colortype::Gray16>(1, 2, &[1000, 2000])
            .unwrap();
    }
    out.push(("tif", tiff));
    if super::heif::is_available() {
        out.push(("heic", include_bytes!("samples/tiny.heic").to_vec()));
    }
    if super::jpeg_xl::is_available() {
        out.push((
            "jxl",
            written(Options::JpegXl {
                lossless: false,
                quality: 2.,
                effort: 3,
            }),
        ));
    }
    out
}

/// Numbers that make sizes, counts and places go wrong.
const EDGES: [&[u8]; 5] = [
    &[0xFF, 0xFF, 0xFF, 0xFF],
    &[0x7F, 0xFF, 0xFF, 0xFF],
    &[0x80, 0, 0, 0],
    &[0, 0, 0, 0],
    &[0xFF, 0xFF],
];

/// The same file spoilt in many ways, the same ones on every run: cut short,
/// with bytes changed anywhere, and with numbers at the edges written over
/// the head, where the sizes are.
fn spoilt(file: &[u8], seed: u64) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let length = file.len();
    let cuts = (0..length.min(24)).chain((1..32).map(|part| length * part / 32));
    for cut in cuts {
        out.push((format!("cut at {cut}"), file[..cut].to_vec()));
    }
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..400 {
        let mut changed = file.to_vec();
        for _ in 0..1 + round % 4 {
            let at = (next() % length as u64) as usize;
            changed[at] = next() as u8;
        }
        out.push((format!("changed bytes, round {round}"), changed));
    }
    for at in (0..length.min(160)).step_by(2) {
        for edge in EDGES {
            let mut changed = file.to_vec();
            let end = (at + edge.len()).min(length);
            changed[at..end].copy_from_slice(&edge[..end - at]);
            out.push((format!("{edge:02X?} at {at}"), changed));
        }
    }
    out
}

#[test]
fn a_damaged_file_of_any_format_is_an_error_not_a_crash() {
    let folder = Folder::new("damaged");
    let mut crashed = Vec::new();
    let mut tried = 0;
    for (index, (ending, file)) in samples().into_iter().enumerate() {
        let path = folder.0.join(format!("sample-{index}.{ending}"));
        std::fs::write(&path, &file).unwrap();
        open(&path).unwrap_or_else(|e| panic!("the sample {ending} {index}: {e:?}"));
        for (how, bytes) in spoilt(&file, index as u64 + 1) {
            std::fs::write(&path, &bytes).unwrap();
            tried += 1;
            if catch_unwind(AssertUnwindSafe(|| open(&path))).is_err() {
                crashed.push(format!("{ending} {index}: {how}"));
            }
        }
    }
    assert!(tried > 10_000, "{tried}");
    assert!(
        crashed.is_empty(),
        "{} of {tried} crashed:\n{}",
        crashed.len(),
        crashed.join("\n")
    );
}
