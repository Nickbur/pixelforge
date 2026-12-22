//! Writing a picture (spec 9.2): ten formats, each with its options. The
//! save dialog's size comes from the same code as the file.

use super::colour::Profile;
use super::details::Details;
use super::lossless::{self, Turn};
use super::{jpeg_xl, psd_layers, tags};
use crate::engine::job::{Cancelled, Job};
use crate::engine::layers::Stack;
use image::codecs::avif::AvifEncoder;
use image::codecs::gif::GifEncoder;
use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageFormat, Rgba, RgbaImage};
use rayon::prelude::*;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// The formats in the order the save dialog lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    Tiff,
    JpegXl,
    Avif,
    Gif,
    Bmp,
    Ico,
    /// The one that keeps layers.
    Psd,
}

impl Format {
    pub const ALL: [Format; 10] = [
        Format::Jpeg,
        Format::Png,
        Format::WebP,
        Format::Tiff,
        Format::JpegXl,
        Format::Avif,
        Format::Gif,
        Format::Bmp,
        Format::Ico,
        Format::Psd,
    ];

    /// The name as people write it, and the file ending.
    pub const fn names(self) -> (&'static str, &'static str) {
        match self {
            Format::Jpeg => ("JPEG", "jpg"),
            Format::Png => ("PNG", "png"),
            Format::WebP => ("WebP", "webp"),
            Format::Tiff => ("TIFF", "tiff"),
            Format::JpegXl => ("JPEG XL", "jxl"),
            Format::Avif => ("AVIF", "avif"),
            Format::Gif => ("GIF", "gif"),
            Format::Bmp => ("BMP", "bmp"),
            Format::Ico => ("ICO", "ico"),
            Format::Psd => ("PSD", "psd"),
        }
    }

    pub fn of_ending(ending: &str) -> Option<Format> {
        let ending = ending.to_ascii_lowercase();
        Some(match ending.as_str() {
            "jpeg" | "jpe" | "jfif" => Format::Jpeg,
            "tif" => Format::Tiff,
            "dib" => Format::Bmp,
            _ => {
                return Format::ALL
                    .into_iter()
                    .find(|format| format.names().1 == ending);
            }
        })
    }

    /// The longest side a file of the format can have.
    fn longest(self) -> u32 {
        match self {
            Format::WebP => 16_383,
            Format::Jpeg | Format::Gif | Format::Avif => 65_535,
            Format::Psd => psd_layers::LONGEST,
            _ => u32::MAX,
        }
    }

    fn has_alpha(self) -> bool {
        self != Format::Jpeg
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampling {
    Full,
    Half,
    Quarter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Normal,
    Fast,
    Smallest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packing {
    None,
    Deflate,
    Lzw,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Options {
    Jpeg {
        quality: u8,
        sampling: Sampling,
        progressive: bool,
        /// Nobody asked for another encoding, so one is made only if the
        /// picture's own can't be kept.
        keeps: bool,
    },
    Png {
        level: Level,
        deep: bool,
    },
    WebP {
        lossless: bool,
        quality: f32,
        effort: u8,
    },
    Tiff(Packing),
    JpegXl {
        lossless: bool,
        quality: f32,
        effort: u8,
    },
    Avif {
        quality: u8,
        speed: u8,
    },
    Gif,
    Bmp,
    Ico,
    Psd,
}

impl Options {
    pub fn format(&self) -> Format {
        match self {
            Options::Jpeg { .. } => Format::Jpeg,
            Options::Png { .. } => Format::Png,
            Options::WebP { .. } => Format::WebP,
            Options::Tiff(_) => Format::Tiff,
            Options::JpegXl { .. } => Format::JpegXl,
            Options::Avif { .. } => Format::Avif,
            Options::Gif => Format::Gif,
            Options::Bmp => Format::Bmp,
            Options::Ico => Format::Ico,
            Options::Psd => Format::Psd,
        }
    }

    /// Packing takes so long that the dialog guesses the size from a part.
    fn is_slow(&self) -> bool {
        !matches!(
            self,
            Options::Jpeg { .. }
                | Options::Bmp
                | Options::Ico
                | Options::Psd
                | Options::Tiff(Packing::None)
        )
    }
}

/// How a file was when it was read; a file changed since is another picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    length: u64,
    changed: Option<SystemTime>,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Stamp> {
        let data = std::fs::metadata(path).ok()?;
        Some(Stamp {
            length: data.len(),
            changed: data.modified().ok(),
        })
    }
}

/// The JPEG a picture came from, and what was done to it since, all of it
/// possible without decoding.
#[derive(Clone, Debug)]
pub struct Source {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub turns: Vec<Turn>,
}

/// Everything a file is made from.
#[derive(Clone)]
pub struct Order {
    pub picture: Stack,
    pub options: Options,
    pub details: Details,
    pub profile: Option<Arc<Profile>>,
    pub source: Option<Source>,
}

#[derive(Debug, PartialEq)]
pub struct Made {
    pub bytes: Vec<u8>,
    /// The JPEG's own blocks were kept.
    pub lossless: bool,
    /// Clear parts became white: the format has no transparency.
    pub flattened: bool,
}

/// Why a picture couldn't be saved: what happened and what to do.
#[derive(Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    Told(String),
}

impl From<Cancelled> for Failure {
    fn from(_: Cancelled) -> Failure {
        Failure::Cancelled
    }
}

fn told(text: impl Into<String>) -> Failure {
    Failure::Told(text.into())
}

/// Clear parts over white, for a format without an alpha channel.
fn on_white(pixels: &RgbaImage) -> Vec<u8> {
    pixels
        .as_raw()
        .par_chunks_exact(4)
        .flat_map_iter(|pixel| {
            let alpha = u32::from(pixel[3]);
            let channel = move |value: u8| {
                ((u32::from(value) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
            };
            [channel(pixel[0]), channel(pixel[1]), channel(pixel[2])]
        })
        .collect()
}

fn is_opaque(pixels: &RgbaImage) -> bool {
    pixels
        .as_raw()
        .par_chunks_exact(4)
        .all(|pixel| pixel[3] == 255)
}

/// Encode the picture with its details.
pub fn make(order: &Order, job: &Job) -> Result<Made, Failure> {
    let format = order.options.format();
    let (width, height) = order.picture.size();
    let longest = format.longest();
    if width > longest || height > longest {
        return Err(told(format!(
            "A {} picture is at most {longest} px on a side: pick another format or make it smaller",
            format.names().0
        )));
    }
    if let Some(bytes) = kept(order) {
        // The blocks are the file's own, still in its colours: a CMYK or grey
        // profile, which the picture on the screen no longer needs, stays theirs.
        let details = Details {
            icc: Details::read(&bytes).icc,
            ..order.details.clone()
        };
        let bytes = details
            .write(bytes, (width, height))
            .ok_or_else(|| told("The file's own data can't be read: save it as another file"))?;
        return Ok(Made {
            bytes,
            lossless: true,
            flattened: false,
        });
    }
    if format == Format::Psd {
        job.step(0.1)?;
        let bytes = psd_layers::write(&order.picture, &order.details.fitted((width, height)));
        if bytes.len() > psd_layers::MOST_BYTES {
            return Err(told(
                "A PSD file holds at most 2 GB, and these layers need more: merge or delete some of them",
            ));
        }
        return Ok(Made {
            bytes,
            lossless: false,
            flattened: false,
        });
    }
    let mut pixels = order.picture.flat();
    let flattened = !format.has_alpha() && !is_opaque(&pixels);
    let mut details = order.details.clone();
    let takes_profile = matches!(
        format,
        Format::Jpeg | Format::Png | Format::WebP | Format::Tiff
    );
    if !takes_profile && let Some(profile) = &order.profile {
        // The format doesn't carry the profile here, so the colours become
        // the ones everything takes for granted.
        profile.show(Arc::make_mut(&mut pixels));
        details.icc = None;
    }
    job.step(0.1)?;
    let bytes = encode(&pixels, &order.options, job)?;
    job.step(0.9)?;
    let bytes = match format {
        Format::Tiff => with_tags(&bytes, &details.fitted((width, height))),
        _ if takes_profile => details.write(bytes, (width, height)).ok_or_else(|| {
            told("The details don't fit into the file: switch off Keep EXIF, IPTC and XMP")
        })?,
        _ => bytes,
    };
    Ok(Made {
        bytes,
        lossless: false,
        flattened,
    })
}

/// The picture's own JPEG blocks, when all that was done to them can be done
/// without decoding.
fn kept(order: &Order) -> Option<Vec<u8>> {
    let (Options::Jpeg { keeps: true, .. }, Some(source)) = (&order.options, &order.source) else {
        return None;
    };
    if Stamp::of(&source.path)? != source.stamp {
        return None;
    }
    let file = std::fs::read(&source.path).ok()?;
    let orientation = Details::read(&file)
        .exif
        .and_then(|exif| super::details::orientation(&exif))
        .unwrap_or(1);
    lossless::apply(&file, orientation, &source.turns)
}

fn encode(pixels: &RgbaImage, options: &Options, job: &Job) -> Result<Vec<u8>, Failure> {
    let (width, height) = pixels.dimensions();
    let refused = |e: &dyn std::fmt::Display| {
        log::error!("cannot encode the picture: {e}");
        told("The picture couldn't be packed: try another format")
    };
    let mut out = Cursor::new(Vec::new());
    match *options {
        Options::Jpeg {
            quality,
            sampling,
            progressive,
            ..
        } => {
            let rgb = on_white(pixels);
            let image = turbojpeg::Image {
                pixels: rgb.as_slice(),
                width: width as usize,
                pitch: width as usize * 3,
                height: height as usize,
                format: turbojpeg::PixelFormat::RGB,
            };
            let compress = || -> turbojpeg::Result<Vec<u8>> {
                let mut compressor = turbojpeg::Compressor::new()?;
                compressor.set_quality(i32::from(quality.clamp(1, 100)))?;
                compressor.set_subsamp(match sampling {
                    Sampling::Full => turbojpeg::Subsamp::None,
                    Sampling::Half => turbojpeg::Subsamp::Sub2x1,
                    Sampling::Quarter => turbojpeg::Subsamp::Sub2x2,
                })?;
                compressor.set_optimize(true)?;
                compressor.set_progressive(progressive)?;
                compressor.compress_to_vec(image)
            };
            return compress().map_err(|e| refused(&e));
        }
        Options::Png { level, deep } => {
            let level = match level {
                Level::Normal => CompressionType::Default,
                Level::Fast => CompressionType::Fast,
                Level::Smallest => CompressionType::Best,
            };
            let encoder = PngEncoder::new_with_quality(&mut out, level, FilterType::Adaptive);
            let opaque = is_opaque(pixels);
            let mut data = if opaque {
                on_white(pixels)
            } else {
                pixels.as_raw().clone()
            };
            if deep {
                // The same byte twice is the exact value at 16 bits.
                data = data.iter().flat_map(|value| [*value; 2]).collect();
            }
            let kind = match (opaque, deep) {
                (true, false) => ExtendedColorType::Rgb8,
                (false, false) => ExtendedColorType::Rgba8,
                (true, true) => ExtendedColorType::Rgb16,
                (false, true) => ExtendedColorType::Rgba16,
            };
            encoder
                .write_image(&data, width, height, kind)
                .map_err(|e| refused(&e))?;
        }
        Options::WebP {
            lossless,
            quality,
            effort,
        } => {
            let mut config =
                webp::WebPConfig::new().map_err(|()| refused(&"no WebP configuration"))?;
            config.lossless = i32::from(lossless);
            config.quality = if lossless { 75. } else { quality };
            config.method = i32::from(effort.min(6));
            config.thread_level = 1;
            let opaque = is_opaque(pixels);
            let rgb = if opaque { on_white(pixels) } else { Vec::new() };
            let encoder = if opaque {
                webp::Encoder::from_rgb(&rgb, width, height)
            } else {
                webp::Encoder::from_rgba(pixels, width, height)
            };
            let made = encoder
                .encode_advanced(&config)
                .map_err(|e| refused(&format!("{e:?}")))?;
            return Ok(made.to_vec());
        }
        Options::Tiff(packing) => {
            use tiff::encoder::{Compression, Predictor, TiffEncoder, colortype};
            let write = |out: &mut Cursor<Vec<u8>>| -> tiff::TiffResult<()> {
                let mut encoder = TiffEncoder::new(out)?;
                if packing != Packing::None {
                    encoder = encoder
                        .with_compression(match packing {
                            Packing::Lzw => Compression::Lzw,
                            _ => Compression::Deflate(Default::default()),
                        })
                        .with_predictor(Predictor::Horizontal);
                }
                if is_opaque(pixels) {
                    let rgb = on_white(pixels);
                    encoder.write_image::<colortype::RGB8>(width, height, &rgb)
                } else {
                    encoder.write_image::<colortype::RGBA8>(width, height, pixels)
                }
            };
            write(&mut out).map_err(|e| refused(&e))?;
        }
        Options::JpegXl {
            lossless,
            quality,
            effort,
        } => {
            if !jpeg_xl::is_available() {
                return Err(told(
                    "The JPEG XL library is missing from Pixelforge's folder: install Pixelforge again",
                ));
            }
            return jpeg_xl::encode(pixels, lossless, quality, i64::from(effort), job)?
                .ok_or_else(|| refused(&"libjxl refused the picture"));
        }
        Options::Avif { quality, speed } => {
            let encoder =
                AvifEncoder::new_with_speed_quality(&mut out, speed.clamp(1, 10), quality);
            encoder
                .write_image(pixels, width, height, ExtendedColorType::Rgba8)
                .map_err(|e| refused(&e))?;
        }
        Options::Gif => {
            GifEncoder::new_with_speed(&mut out, 10)
                .encode(pixels, width, height, ExtendedColorType::Rgba8)
                .map_err(|e| refused(&e))?;
        }
        Options::Bmp => {
            let image = DynamicImage::ImageRgba8(pixels.clone());
            let image = if is_opaque(pixels) {
                DynamicImage::ImageRgb8(image.into_rgb8())
            } else {
                image
            };
            image
                .write_to(&mut out, ImageFormat::Bmp)
                .map_err(|e| refused(&e))?;
        }
        Options::Ico => icon(pixels, &mut out).map_err(|e| refused(&e))?,
        Options::Psd => return Err(refused(&"a PSD is written with its layers")),
    }
    job.check()?;
    Ok(out.into_inner())
}

/// The picture on a clear square, at every size a system asks an icon for.
fn icon(pixels: &RgbaImage, out: &mut Cursor<Vec<u8>>) -> image::ImageResult<()> {
    const SIZES: [u32; 5] = [256, 64, 48, 32, 16];
    let longest = pixels.width().max(pixels.height());
    let own = longest.min(SIZES[0]);
    let mut frames = Vec::new();
    for size in std::iter::once(own).chain(SIZES.into_iter().filter(|size| *size < own)) {
        let scale = f64::from(size) / f64::from(longest);
        let side = |side: u32| ((f64::from(side) * scale).round() as u32).clamp(1, size);
        let (width, height) = (side(pixels.width()), side(pixels.height()));
        let small =
            image::imageops::resize(pixels, width, height, image::imageops::FilterType::Lanczos3);
        let mut square = RgbaImage::from_pixel(size, size, Rgba([0; 4]));
        let place = |room: u32, side: u32| i64::from((room - side) / 2);
        image::imageops::replace(&mut square, &small, place(size, width), place(size, height));
        frames.push(IcoFrame::as_png(
            &square,
            size,
            size,
            ExtendedColorType::Rgba8,
        )?);
    }
    IcoEncoder::new(out).encode_images(&frames)
}

/// A TIFF just written, with the details among its tags.
fn with_tags(file: &[u8], details: &Details) -> Vec<u8> {
    use tags::{Change, Place, Value};
    let main = |tag, value| Change {
        place: Place::Main,
        tag,
        value: Some(value),
    };
    let mut changes = Vec::new();
    if let Some(dpi) = details.dpi {
        let across = Value::Rational(vec![((dpi * 100.).round() as u32, 100)]);
        changes.push(main(0x011A, across.clone()));
        changes.push(main(0x011B, across));
        changes.push(main(0x0128, Value::Short(2)));
    }
    for (tag, data) in [(0x02BC, &details.xmp), (0x83BB, &details.iptc)] {
        if let Some(data) = data {
            changes.push(main(tag, Value::Undefined(data.clone())));
        }
    }
    if let Some(icc) = &details.icc {
        changes.push(main(0x8773, Value::Undefined(icc.to_vec())));
    }
    let block = details.exif.as_deref().unwrap_or_default();
    tags::merge(file, block, &changes)
}

/// How large the file will be. Formats that take long are packed in part, so
/// the answer comes at once; it is close, not exact.
pub fn size(order: &Order, job: &Job) -> Option<u64> {
    const SAMPLE: u32 = 1024;
    const PATCH: u32 = 128;
    let (width, height) = order.picture.size();
    let all = u64::from(width) * u64::from(height);
    let part = u64::from(SAMPLE) * u64::from(SAMPLE);
    let fits = width.max(height) <= order.options.format().longest();
    if !fits || !order.options.is_slow() || all <= part * 2 {
        return make(order, job).ok().map(|made| made.bytes.len() as u64);
    }
    // Squares from all over the picture, set side by side.
    let count = SAMPLE / PATCH;
    let pixels = order.picture.flat();
    let mut sample = RgbaImage::new(SAMPLE, SAMPLE);
    for row in 0..count {
        for column in 0..count {
            let place = |index: u32, side: u32| {
                let room = u64::from(side.saturating_sub(PATCH));
                (room * u64::from(index) / u64::from(count - 1)) as u32
            };
            let square = image::imageops::crop_imm(
                &*pixels,
                place(column, width),
                place(row, height),
                PATCH,
                PATCH,
            );
            image::imageops::replace(
                &mut sample,
                &square.to_image(),
                i64::from(column * PATCH),
                i64::from(row * PATCH),
            );
        }
    }
    let bytes = encode(&sample, &order.options, job).ok()?;
    let details = order.details.exif.as_ref().map_or(0, Vec::len)
        + order.details.xmp.as_ref().map_or(0, Vec::len)
        + order.details.icc.as_ref().map_or(0, |icc| icc.len());
    Some((bytes.len() as u64 * all) / part + details as u64)
}

/// Put `bytes` at `path`. The file is written next to its place first and
/// takes it in one step, so a full disk or a crash leaves the old file whole.
pub fn write(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let draft = path.with_file_name(format!(".{name}.pixelforge"));
    let put = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&draft)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(old) = std::fs::metadata(path) {
            file.set_permissions(old.permissions())?;
        }
        drop(file);
        std::fs::rename(&draft, path)
    };
    put().map_err(|e| {
        let _ = std::fs::remove_file(&draft);
        log::error!("cannot write {}: {e}", path.display());
        told(match e.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
                format!("No permission to write {name} here: pick another folder with Save as")
            }
            std::io::ErrorKind::StorageFull => {
                format!("The disk is full: {name} was not saved")
            }
            std::io::ErrorKind::NotFound => {
                format!("The folder of {name} is gone: pick another one with Save as")
            }
            _ => format!("Couldn't write {name}: {e}"),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::details::Fields;
    use crate::testing::{Folder, coordinates};

    fn jpeg(keeps: bool) -> Options {
        Options::Jpeg {
            quality: 90,
            sampling: Sampling::Quarter,
            progressive: false,
            keeps,
        }
    }

    fn every() -> Vec<Options> {
        let mut all = vec![
            jpeg(false),
            Options::Jpeg {
                quality: 60,
                sampling: Sampling::Half,
                progressive: true,
                keeps: false,
            },
            Options::Tiff(Packing::None),
            Options::Tiff(Packing::Deflate),
            Options::Tiff(Packing::Lzw),
            Options::Avif {
                quality: 80,
                speed: 10,
            },
            Options::Gif,
            Options::Bmp,
            Options::Ico,
        ];
        for level in [Level::Normal, Level::Fast, Level::Smallest] {
            all.push(Options::Png {
                level,
                deep: level == Level::Fast,
            });
        }
        for lossless in [true, false] {
            all.push(Options::WebP {
                lossless,
                quality: 80.,
                effort: 4,
            });
        }
        all
    }

    fn order(pixels: RgbaImage, options: Options) -> Order {
        Order {
            picture: Stack::of(Arc::new(pixels), true),
            options,
            details: Details::default(),
            profile: None,
            source: None,
        }
    }

    fn bytes(order: &Order) -> Vec<u8> {
        make(order, &Job::default()).unwrap().bytes
    }

    #[test]
    fn every_format_is_written_and_read_back() {
        let picture = coordinates(64, 48);
        for options in every() {
            let file = bytes(&order(picture.clone(), options));
            if matches!(options, Options::Avif { .. }) {
                assert_eq!(&file[4..12], b"ftypavif");
                continue;
            }
            let read = image::load_from_memory(&file).unwrap().into_rgba8();
            let exact = matches!(
                options,
                Options::Png { .. }
                    | Options::Tiff(_)
                    | Options::Bmp
                    | Options::WebP { lossless: true, .. }
            );
            if exact {
                assert_eq!(read, picture, "{options:?}");
            } else if options == Options::Ico {
                assert_eq!(read.dimensions(), (64, 64), "an icon is square");
            } else {
                assert_eq!(read.dimensions(), (64, 48), "{options:?}");
                let pixel = read.get_pixel(30, 20).0;
                assert!(
                    pixel[0].abs_diff(30) < 14 && pixel[1].abs_diff(20) < 14,
                    "{options:?} {pixel:?}"
                );
            }
        }
    }

    #[test]
    fn clear_parts_stay_clear_where_the_format_can() {
        let mut picture = coordinates(32, 32);
        for x in 0..16 {
            for y in 0..32 {
                picture.put_pixel(x, y, Rgba([0; 4]));
            }
        }
        for options in every() {
            if matches!(options, Options::Avif { .. }) {
                continue;
            }
            let file = bytes(&order(picture.clone(), options));
            let read = image::load_from_memory(&file).unwrap().into_rgba8();
            let corner = read.get_pixel(2, 2).0;
            if options.format().has_alpha() {
                assert_eq!(corner[3], 0, "{options:?}");
            } else {
                assert!(corner[..3].iter().all(|value| *value > 245), "{options:?}");
            }
        }
    }

    #[test]
    fn jpeg_xl_goes_through_its_library() {
        let options = Options::JpegXl {
            lossless: true,
            quality: 90.,
            effort: 3,
        };
        let made = make(&order(coordinates(64, 48), options), &Job::default());
        if !jpeg_xl::is_available() {
            assert!(matches!(made, Err(Failure::Told(_))));
            return;
        }
        let read = jxl_oxide::JxlImage::builder()
            .read(made.unwrap().bytes.as_slice())
            .unwrap();
        assert_eq!((read.width(), read.height()), (64, 48));
        let lossy = Options::JpegXl {
            lossless: false,
            quality: 30.,
            effort: 3,
        };
        let mut clear = coordinates(200, 200);
        clear.put_pixel(0, 0, Rgba([0; 4]));
        let small = bytes(&order(clear, lossy));
        assert!(small.len() < 8000, "{}", small.len());
    }

    #[test]
    fn the_details_go_into_the_file() {
        let mut details = Details::default();
        let fields = Fields {
            title: "Podil".into(),
            author: "Olena Koval".into(),
            ..Fields::default()
        };
        details.set_fields(&fields);
        details.dpi = Some(240.);
        for options in [
            jpeg(false),
            Options::Tiff(Packing::Deflate),
            Options::WebP {
                lossless: false,
                quality: 70.,
                effort: 2,
            },
            Options::Png {
                level: Level::Fast,
                deep: false,
            },
        ] {
            let order = Order {
                details: details.clone(),
                ..order(coordinates(40, 30), options)
            };
            let read = Details::read(&bytes(&order));
            assert_eq!(read.fields(), fields, "{options:?}");
            assert_eq!(read.dpi.map(f32::round), Some(240.), "{options:?}");
        }
    }

    #[test]
    fn a_wide_profile_is_kept_or_turned_to_srgb() {
        let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let profile = Profile::new(&icc);
        let red = RgbaImage::from_pixel(16, 16, Rgba([200, 60, 40, 255]));
        let order = |options| Order {
            details: Details {
                icc: Some(Arc::new(icc.clone())),
                ..Details::default()
            },
            profile: profile.clone(),
            ..order(red.clone(), options)
        };
        let png = bytes(&order(Options::Png {
            level: Level::Normal,
            deep: false,
        }));
        assert!(Details::read(&png).icc.is_some());
        let bmp = image::load_from_memory(&bytes(&order(Options::Bmp))).unwrap();
        assert!(bmp.into_rgba8().get_pixel(0, 0).0[0] > 205);
    }

    #[test]
    fn a_jpeg_only_turned_is_not_encoded_again() {
        let folder = Folder::new("kept");
        let path = folder.0.join("a.jpg");
        let picture = coordinates(64, 48);
        std::fs::write(&path, bytes(&order(picture.clone(), jpeg(false)))).unwrap();
        let source = Source {
            stamp: Stamp::of(&path).unwrap(),
            path: path.clone(),
            turns: vec![Turn::Right],
        };
        let turned = Order {
            source: Some(source),
            ..order(picture.clone(), jpeg(true))
        };
        let made = make(&turned, &Job::default()).unwrap();
        assert!(made.lossless);
        let read = image::load_from_memory(&made.bytes).unwrap();
        assert_eq!((read.width(), read.height()), (48, 64));
        let asked = Order {
            options: jpeg(false),
            ..turned.clone()
        };
        assert!(!make(&asked, &Job::default()).unwrap().lossless);
        std::fs::write(&path, b"another file").unwrap();
        assert!(!make(&turned, &Job::default()).unwrap().lossless);
    }

    #[test]
    fn a_photo_turned_at_opening_is_saved_upright() {
        use super::super::details::orientation;
        use super::tags::{Change, Place, Value};
        // A phone's portrait: the camera's tag says to turn it, and opening
        // did so already.
        let exif = tags::edit(
            &[],
            &[Change {
                place: Place::Main,
                tag: 0x0112,
                value: Some(Value::Short(6)),
            }],
            false,
        );
        let upright = |options: Options| Order {
            details: Details {
                exif: Some(exif.clone()),
                ..Details::default()
            },
            ..order(coordinates(30, 40), options)
        };
        let tiff = bytes(&upright(Options::Tiff(Packing::Deflate)));
        let read = Details::read(&tiff).exif.unwrap();
        assert_eq!(orientation(&read), Some(1), "TIFF");
        let psd = bytes(&upright(Options::Psd));
        let read = super::super::psd::decode(&psd, u64::MAX).unwrap();
        assert_eq!(orientation(&read.details.exif.unwrap()), Some(1), "PSD");
    }

    #[test]
    fn a_jpeg_only_turned_keeps_its_own_profile() {
        let folder = Folder::new("kept-profile");
        let path = folder.0.join("a.jpg");
        let picture = coordinates(64, 48);
        // A grey or CMYK profile is gone from the picture once it is shown,
        // but the blocks that are kept are still in the file's own colours.
        let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let with_profile = Order {
            details: Details {
                icc: Some(Arc::new(icc.clone())),
                ..Details::default()
            },
            ..order(picture.clone(), jpeg(false))
        };
        std::fs::write(&path, bytes(&with_profile)).unwrap();
        let turned = Order {
            source: Some(Source {
                stamp: Stamp::of(&path).unwrap(),
                path: path.clone(),
                turns: vec![Turn::Left],
            }),
            ..order(picture, jpeg(true))
        };
        let made = make(&turned, &Job::default()).unwrap();
        assert!(made.lossless);
        assert_eq!(Details::read(&made.bytes).icc.as_deref(), Some(&icc));
    }

    #[test]
    fn sizes_past_the_format_s_limit_are_told() {
        let long = order(
            RgbaImage::new(16_400, 1),
            Options::WebP {
                lossless: true,
                quality: 1.,
                effort: 0,
            },
        );
        let Err(Failure::Told(text)) = make(&long, &Job::default()) else {
            panic!("a WebP can't be that long");
        };
        assert!(text.contains("16383"));
        assert_eq!(size(&long, &Job::default()), None);
    }

    #[test]
    fn a_guessed_size_is_close() {
        let picture = RgbaImage::from_fn(2200, 1600, |x, y| {
            let wave = ((x as f32 / 37.).sin() * (y as f32 / 23.).cos() * 60.) as i32;
            let level = (128 + wave + ((x * 7 + y * 13) % 11) as i32) as u8;
            Rgba([level, level / 2, 255 - level, 255])
        });
        let webp = order(
            picture,
            Options::WebP {
                lossless: false,
                quality: 80.,
                effort: 0,
            },
        );
        let guessed = size(&webp, &Job::default()).unwrap() as f64;
        let real = bytes(&webp).len() as f64;
        assert!((guessed / real - 1.).abs() < 0.35, "{guessed} {real}");
    }

    #[test]
    fn a_file_is_replaced_in_one_step() {
        let folder = Folder::new("write");
        let path = folder.0.join("a.png");
        write(&path, b"one").unwrap();
        write(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let files = std::fs::read_dir(&folder.0).unwrap().count();
        assert_eq!(files, 1, "no draft stays behind");
        let Err(Failure::Told(text)) = write(&folder.0.join("gone/a.png"), b"x") else {
            panic!("there is no such folder");
        };
        assert!(text.contains("folder"));
    }

    #[test]
    fn endings_name_their_format() {
        for format in Format::ALL {
            assert_eq!(Format::of_ending(format.names().1), Some(format));
        }
        assert_eq!(Format::of_ending("JPEG"), Some(Format::Jpeg));
        assert_eq!(Format::of_ending("heic"), None);
    }
}
