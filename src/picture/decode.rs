//! Opening a file (spec 9.1). What it is, is decided by its first bytes; the
//! ending only helps where the bytes say nothing. Decoders written in Rust read
//! most formats, and native libraries HEIC, AVIF and the raw files of cameras.

use super::colour::{self, Profile};
use super::details::Details;
use super::encode::Stamp;
use super::{Frame, Kind, Picture, heif, jpeg_xl, lossless, old, psd, raw};
use crate::engine::layers::Stack;
use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
use image::metadata::Orientation;
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
};
use std::io::{Cursor, ErrorKind};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Every ending the decoders here take.
pub const EXTENSIONS: [&str; 57] = [
    "jpg", "jpeg", "jpe", "jfif", "png", "apng", "gif", "webp", "bmp", "dib", "tif", "tiff", "tga",
    "qoi", "ico", "cur", "pbm", "pgm", "ppm", "pnm", "pam", "exr", "hdr", "ff", "icb", "vda",
    "vst", "farbfeld", "heic", "heif", "hif", "avif", "jxl", "svg", "svgz", "psd", "psb", "pcx",
    "xbm", "xpm", "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "rw2", "raw", "rwl",
    "raf", "orf", "pef", "srw", "dng", "3fr",
];

/// The raw files that look like a TIFF from the inside.
const RAW_IN_TIFF: [&str; 14] = [
    "cr2", "nef", "nrw", "arw", "srf", "sr2", "rw2", "raw", "rwl", "orf", "pef", "srw", "dng",
    "3fr",
];

/// A picture has at most 200 megapixels (spec CQ-01), and a decoder may take 16
/// bytes for each, the widest format here.
const MOST_PIXELS: u64 = 200_000_000;
const MAX_BYTES: u64 = MOST_PIXELS * 16;

/// An animation, or a file with pages, keeps at most this much decoded, so a
/// long GIF can't take all the memory.
pub(super) const MAX_ANIMATION_BYTES: usize = 1_500_000_000;

/// An SVG has no pixels of its own; a small one is drawn at least this large.
const SVG_SIDE: f32 = 1024.;

/// Why a picture didn't open: what happened, and what to do about it.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenError {
    pub what: String,
    pub advice: &'static str,
}

fn error(what: impl Into<String>, advice: &'static str) -> OpenError {
    OpenError {
        what: what.into(),
        advice,
    }
}

pub fn is_supported(path: &Path) -> bool {
    extension(path).is_some_and(|ending| EXTENSIONS.contains(&ending.as_str()))
}

fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    /// One the `image` crate reads.
    Common(ImageFormat),
    Heif,
    Avif,
    JpegXl,
    Svg,
    Psd,
    Pcx,
    Xbm,
    Xpm,
    Raw,
}

impl Format {
    /// What the file is, by its first bytes and then by its ending.
    fn of(file: &[u8], ending: &str) -> Option<Format> {
        let start = |bytes: &[u8]| file.starts_with(bytes);
        if file.get(4..8) == Some(b"ftyp") {
            return Some(match file.get(8..12)? {
                b"crx " => Format::Raw,
                b"avif" | b"avis" => Format::Avif,
                _ => Format::Heif,
            });
        }
        let raw_head = start(b"FUJIFILMCCD-RAW")
            || start(b"IIRO")
            || start(b"IIRS")
            || start(b"MMOR")
            || start(b"IIU\0")
            || (start(b"II") && file.get(6..14) == Some(b"HEAPCCDR"));
        let tiff = start(b"II*\0") || start(b"MM\0*");
        if raw_head || (tiff && RAW_IN_TIFF.contains(&ending)) {
            return Some(Format::Raw);
        }
        if start(b"\xFF\x0A") || start(b"\0\0\0\x0CJXL \r\n\x87\n") {
            return Some(Format::JpegXl);
        }
        if start(b"8BPS") {
            return Some(Format::Psd);
        }
        if let Ok(format) = image::guess_format(file) {
            return Some(Format::Common(format));
        }
        let text = String::from_utf8_lossy(&file[..file.len().min(4096)]);
        if text.contains("<svg") || (ending == "svgz" && start(b"\x1F\x8B")) {
            return Some(Format::Svg);
        }
        if text.contains("XPM */") {
            return Some(Format::Xpm);
        }
        if text.contains("#define") && text.contains("_width") {
            return Some(Format::Xbm);
        }
        if ending == "pcx" && start(b"\x0A") {
            return Some(Format::Pcx);
        }
        // TGA has no signature to guess by.
        ImageFormat::from_extension(ending)
            .filter(|format| *format == ImageFormat::Tga)
            .map(Format::Common)
    }

    /// The name as people write it.
    fn name(self, ending: &str) -> &'static str {
        match self {
            Format::Heif => "HEIC",
            Format::Avif => "AVIF",
            Format::JpegXl => "JPEG XL",
            Format::Svg => "SVG",
            Format::Psd if ending == "psb" => "PSB",
            Format::Psd => "PSD",
            Format::Pcx => "PCX",
            Format::Xbm => "XBM",
            Format::Xpm => "XPM",
            Format::Raw => "Camera RAW",
            Format::Common(format) => match format {
                ImageFormat::Png => "PNG",
                ImageFormat::Jpeg => "JPEG",
                ImageFormat::Gif => "GIF",
                ImageFormat::WebP => "WebP",
                ImageFormat::Pnm => "PNM",
                ImageFormat::Tiff => "TIFF",
                ImageFormat::Tga => "TGA",
                ImageFormat::Bmp => "BMP",
                ImageFormat::Ico if ending == "cur" => "CUR",
                ImageFormat::Ico => "ICO",
                ImageFormat::Hdr => "HDR",
                ImageFormat::OpenExr => "EXR",
                ImageFormat::Farbfeld => "Farbfeld",
                ImageFormat::Qoi => "QOI",
                _ => "Picture",
            },
        }
    }

    /// The library a format needs, when it isn't there.
    fn is_missing_library(self) -> bool {
        match self {
            Format::Heif | Format::Avif => !heif::is_available(),
            Format::Raw => !raw::is_available(),
            _ => false,
        }
    }
}

/// What a decoder made.
struct Decoded {
    frames: Vec<Frame>,
    kind: Kind,
    has_alpha: bool,
    details: Details,
    layers: Option<Stack>,
    simplified: bool,
    reduced: bool,
}

impl Decoded {
    fn new(frames: Vec<Frame>, kind: Kind, has_alpha: bool, details: Details) -> Decoded {
        Decoded {
            frames,
            kind,
            has_alpha,
            details,
            layers: None,
            simplified: false,
            reduced: false,
        }
    }

    fn still(pixels: RgbaImage, has_alpha: bool, details: Details) -> Decoded {
        let frame = Frame {
            pixels: Arc::new(pixels),
            delay: Duration::ZERO,
        };
        Decoded::new(vec![frame], Kind::Still, has_alpha, details)
    }
}

pub fn open(path: &Path) -> Result<Picture, OpenError> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if path.is_dir() {
        return Err(error(
            format!("{name} is a folder"),
            "Open a picture inside it.",
        ));
    }
    let stamp = Stamp::of(path);
    let file = std::fs::read(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => error(
            format!("{name} is gone"),
            "The file was moved, renamed or deleted. Open it from its new place.",
        ),
        ErrorKind::PermissionDenied => error(
            format!("No permission to read {name}"),
            "Change the file's permissions, or copy it to a folder of your own.",
        ),
        _ => error(
            format!("Couldn't read {name}: {e}"),
            "Check that the disk is connected and try again.",
        ),
    })?;
    let ending = extension(path).unwrap_or_default();
    let Some(format) = Format::of(&file, &ending) else {
        return Err(error(
            format!("{name} is not a picture Pixelforge can read"),
            "Open a file of one of the supported formats.",
        ));
    };
    if format.is_missing_library() {
        return Err(error(
            format!("The library for {} files is missing", format.name(&ending)),
            "It belongs in the folder of Pixelforge. Install Pixelforge again.",
        ));
    }
    let decoded = decode(&file, format).map_err(|too_large| {
        if too_large {
            error(
                format!("{name} is larger than 200 megapixels"),
                "Open a smaller copy of it.",
            )
        } else {
            error(
                format!("{name} is damaged"),
                "The file is cut short or has wrong data. Get another copy of it.",
            )
        }
    })?;
    let Decoded {
        mut frames,
        kind,
        has_alpha,
        mut details,
        layers,
        simplified,
        reduced,
    } = decoded;
    let icc = details.icc.clone();
    if let Some(icc) = &icc {
        // A grey profile has no meaning for the RGB the picture is kept in.
        let mut turned = false;
        for frame in &mut frames {
            turned |= colour::grey_to_screen(icc, Arc::make_mut(&mut frame.pixels));
        }
        if turned {
            details.icc = None;
        }
    }
    let is_jpeg = format == Format::Common(ImageFormat::Jpeg);
    // The blocks as the picture is shown: one turned on its side at opening has
    // them turned too.
    let sideways = details
        .exif
        .as_deref()
        .and_then(super::details::orientation)
        .is_some_and(|value| (5..=8).contains(&value));
    let block = is_jpeg
        .then(|| lossless::block(&file))
        .flatten()
        .map(|(across, down)| {
            if sideways {
                (down, across)
            } else {
                (across, down)
            }
        });
    Ok(Picture {
        path: path.to_path_buf(),
        format: format.name(&ending),
        kind,
        frames,
        layers,
        simplified,
        reduced,
        file_size: file.len() as u64,
        has_alpha,
        profile: details.icc.as_deref().and_then(|icc| Profile::new(icc)),
        stamp,
        block,
        details,
    })
}

/// Decode a file of this format; the error says whether it is too large.
fn decode(file: &[u8], format: Format) -> Result<Decoded, bool> {
    // The decoders with no error of their own say only that they can't.
    let damaged = |made: Option<Decoded>| made.ok_or(false);
    let text = || String::from_utf8_lossy(file).into_owned();
    let still = |pixels: RgbaImage| {
        let clear = pixels.pixels().any(|pixel| pixel.0[3] < 255);
        Decoded::still(pixels, clear, Details::default())
    };
    let plain = |pixels: Option<RgbaImage>| damaged(pixels.map(still));
    match format {
        Format::Common(format) => common(file, format),
        Format::Heif | Format::Avif => damaged(
            heif::decode(file, MOST_PIXELS)
                .map(|(pixels, alpha, details)| Decoded::still(pixels, alpha, details)),
        ),
        Format::Raw => damaged(
            raw::decode(file, MOST_PIXELS)
                .map(|(pixels, details)| Decoded::still(pixels, false, details)),
        ),
        Format::Psd => psd::decode(file, MOST_PIXELS)
            .map(|read| Decoded {
                layers: read.layers,
                simplified: read.simplified,
                reduced: read.reduced,
                ..Decoded::still(read.pixels, read.has_alpha, read.details)
            })
            .ok_or_else(|| psd::too_large(file, MOST_PIXELS)),
        Format::JpegXl => damaged(jpeg_xl::decode(file, MOST_PIXELS).map(|read| {
            let reduced = read.deep;
            let kind = if read.frames.len() > 1 {
                Kind::Animation
            } else {
                Kind::Still
            };
            let frames = read.frames.into_iter().map(|(pixels, delay)| Frame {
                pixels: Arc::new(pixels),
                delay: held(delay),
            });
            Decoded {
                reduced,
                ..Decoded::new(frames.collect(), kind, read.has_alpha, read.details)
            }
        })),
        Format::Svg => drawing(file).map(still),
        Format::Pcx => plain(old::pcx(file, MOST_PIXELS)),
        Format::Xbm => plain(old::xbm(&text(), MOST_PIXELS)),
        Format::Xpm => plain(old::xpm(&text(), MOST_PIXELS)),
    }
}

/// Draw an SVG at its own size, or a whole number of times larger when that is
/// small. The error says whether it is too large.
fn drawing(file: &[u8]) -> Result<RgbaImage, bool> {
    use resvg::{tiny_skia, usvg};
    let options = usvg::Options {
        fontdb: crate::engine::shapes::fonts(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(file, &options)
        .inspect_err(|e| log::warn!("cannot read the SVG: {e}"))
        .map_err(|_| false)?;
    let size = tree.size();
    let long = size.width().max(size.height());
    let scale = (SVG_SIDE / long).ceil().max(1.);
    let (width, height) = (
        (size.width() * scale).round().max(1.),
        (size.height() * scale).round().max(1.),
    );
    if f64::from(width) * f64::from(height) > MOST_PIXELS as f64 {
        return Err(true);
    }
    let mut map = tiny_skia::Pixmap::new(width as u32, height as u32).ok_or(false)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut map.as_mut(),
    );
    Ok(crate::engine::shapes::from_pixmap(map))
}

/// The formats of the `image` crate, with the cases it leaves out.
fn common(file: &[u8], format: ImageFormat) -> Result<Decoded, bool> {
    let damaged = |e: image::ImageError| {
        log::warn!("cannot decode the file: {e}");
        matches!(e, image::ImageError::Limits(_))
    };
    let mut details = Details::read(file);
    if format == ImageFormat::Tiff
        && let Some(decoded) = pages(file, &details)
    {
        return Ok(decoded);
    }
    if format == ImageFormat::Jpeg
        && let Some(pixels) = printed(file, &details)
    {
        details.icc = None;
        return Ok(Decoded {
            reduced: true,
            ..Decoded::still(pixels, false, details)
        });
    }
    match animation(file, format) {
        Ok(Some(frames)) => return Ok(Decoded::new(frames, Kind::Animation, true, details)),
        Ok(None) => {}
        // One the decoder can't play, a 16-bit APNG say, still shows its
        // first picture.
        Err(image::ImageError::Unsupported(e)) => {
            log::warn!("the animation can't be played: {e}");
        }
        Err(e) => return Err(damaged(e)),
    }
    let mut reader = ImageReader::with_format(Cursor::new(file), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(damaged)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(true);
    }
    // EXIF orientation is applied at open (spec MD-04).
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    if details.icc.is_none() {
        details.icc = decoder.icc_profile().ok().flatten().map(Arc::new);
    }
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(damaged)?;
    decoded.apply_orientation(orientation);
    let colour = decoded.color();
    let deep = colour.bytes_per_pixel() > colour.channel_count();
    Ok(Decoded {
        reduced: deep,
        ..Decoded::still(eight_bits(decoded), colour.has_alpha(), details)
    })
}

/// The picture at 8 bits a channel; linear light is curved for the screen.
fn eight_bits(image: DynamicImage) -> RgbaImage {
    if !matches!(
        image,
        DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_)
    ) {
        return image.into_rgba8();
    }
    let light = image.into_rgba32f();
    let (width, height) = light.dimensions();
    let pixels = light
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, a]| {
            let alpha = (a.clamp(0., 1.) * 255.).round() as u8;
            let [r, g, b] = [*r, *g, *b].map(colour::from_linear);
            [r, g, b, alpha]
        })
        .collect();
    RgbaImage::from_raw(width, height, pixels).expect("four channels a pixel")
}

/// A JPEG made for print, in the four inks.
fn printed(file: &[u8], details: &Details) -> Option<RgbaImage> {
    let mut decompressor = turbojpeg::Decompressor::new().ok()?;
    let header = decompressor.read_header(file).ok()?;
    if !matches!(
        header.colorspace,
        turbojpeg::Colorspace::CMYK | turbojpeg::Colorspace::YCCK
    ) {
        return None;
    }
    let (width, height) = (header.width, header.height);
    if width as u64 * height as u64 > MOST_PIXELS {
        return None;
    }
    let mut ink = turbojpeg::Image {
        pixels: vec![0; width * height * 4],
        width,
        pitch: width * 4,
        height,
        format: turbojpeg::PixelFormat::CMYK,
    };
    decompressor.decompress(file, ink.as_deref_mut()).ok()?;
    // Photoshop, and everyone after it, writes 0 for full ink and says so with
    // a mark of Adobe's.
    if file
        .windows(7)
        .take(1 << 16)
        .any(|part| part == b"\xFF\xEE\0\x0EAdo")
    {
        for value in &mut ink.pixels {
            *value = 255 - *value;
        }
    }
    let icc = details.icc.as_deref().map(Vec::as_slice);
    let pixels = colour::cmyk_to_screen(&ink.pixels, width as u32, height as u32, icc);
    let turn = details
        .exif
        .as_deref()
        .and_then(super::details::orientation)
        .and_then(|value| Orientation::from_exif(value as u8));
    let mut image = DynamicImage::from(pixels);
    image.apply_orientation(turn.unwrap_or(Orientation::NoTransforms));
    Some(image.into_rgba8())
}

/// The pages of a TIFF. A page in a layout not read here ends the list; when it
/// is the first one, `image` gets its try at the file.
fn pages(file: &[u8], details: &Details) -> Option<Decoded> {
    use tiff::decoder::{Decoder, Limits as TiffLimits};
    use tiff::tags::Tag;
    let mut limits = TiffLimits::default();
    limits.decoding_buffer_size = MAX_BYTES as usize;
    limits.intermediate_buffer_size = MAX_BYTES as usize;
    let mut decoder = Decoder::new(Cursor::new(file)).ok()?.with_limits(limits);
    // What the pages are kept with; every page is read with the file's own
    // profile, which CMYK pages need.
    let mut kept = details.clone();
    let mut out = Vec::new();
    let mut has_alpha = false;
    let mut reduced = false;
    let mut bytes = 0;
    let all_read = loop {
        let (width, height) = decoder.dimensions().ok()?;
        if u64::from(width) * u64::from(height) > MOST_PIXELS {
            break false;
        }
        let turn = decoder
            .get_tag_unsigned::<u16>(Tag::Orientation)
            .ok()
            .and_then(|value| Orientation::from_exif(value as u8));
        let Some(read) = page(&mut decoder, details) else {
            break false;
        };
        if read.inks {
            kept.icc = None;
        }
        has_alpha |= read.alpha;
        reduced |= read.inks || read.deep;
        let mut image = DynamicImage::from(read.pixels);
        image.apply_orientation(turn.unwrap_or(Orientation::NoTransforms));
        let pixels = image.into_rgba8();
        bytes += pixels.as_raw().len();
        out.push(Frame {
            pixels: Arc::new(pixels),
            delay: Duration::ZERO,
        });
        if !decoder.more_images() {
            break true;
        }
        if bytes > MAX_ANIMATION_BYTES {
            log::warn!("the file is cut to {} pages", out.len());
            break false;
        }
        if decoder.next_image().is_err() {
            break false;
        }
    };
    if out.is_empty() {
        return None;
    }
    let kind = if out.len() > 1 {
        Kind::Pages
    } else {
        Kind::Still
    };
    Some(Decoded {
        // Saving over the file would drop the pages not read.
        reduced: reduced || !all_read,
        ..Decoded::new(out, kind, has_alpha, kept)
    })
}

/// One page of a TIFF.
struct Page {
    pixels: RgbaImage,
    /// It has clear parts.
    alpha: bool,
    /// It was made of printing inks.
    inks: bool,
    /// It had more than 8 bits a channel.
    deep: bool,
}

fn page<R: std::io::Read + std::io::Seek>(
    decoder: &mut tiff::decoder::Decoder<R>,
    details: &Details,
) -> Option<Page> {
    use tiff::ColorType;
    use tiff::decoder::DecodingResult;
    let (width, height) = decoder.dimensions().ok()?;
    let kind = decoder.colortype().ok()?;
    let (data, deep) = match decoder.read_image().ok()? {
        DecodingResult::U8(data) => (data, false),
        DecodingResult::U16(data) => (
            data.into_iter().map(|value| (value >> 8) as u8).collect(),
            true,
        ),
        DecodingResult::F32(data) => (data.into_iter().map(colour::from_linear).collect(), true),
        _ => return None,
    };
    let page = |pixels, alpha, inks| {
        Some(Page {
            pixels,
            alpha,
            inks,
            deep,
        })
    };
    let (columns, rows) = (width as usize, height as usize);
    let data = match kind {
        ColorType::Gray(bits @ (1 | 2 | 4)) => {
            // Several pixels share a byte, and a row starts with a new one.
            let bits = usize::from(bits);
            let stride = (columns * bits).div_ceil(8);
            let most = (1u16 << bits) - 1;
            let mut out = Vec::with_capacity(columns * rows);
            for row in data.chunks_exact(stride).take(rows) {
                out.extend((0..columns).map(|x| {
                    let shift = 8 - bits - x * bits % 8;
                    let value = u16::from(row[x * bits / 8] >> shift) & most;
                    (value * 255 / most) as u8
                }));
            }
            out
        }
        _ => data,
    };
    let each = |channels: usize, pixel: fn(&[u8]) -> [u8; 4]| {
        RgbaImage::from_raw(
            width,
            height,
            data.chunks_exact(channels).flat_map(pixel).collect(),
        )
    };
    let pixels = match kind {
        ColorType::Gray(1 | 2 | 4 | 8 | 16 | 32) => each(1, |p| [p[0], p[0], p[0], 255])?,
        ColorType::GrayA(8 | 16) => {
            return page(each(2, |p| [p[0], p[0], p[0], p[1]])?, true, false);
        }
        ColorType::RGB(8 | 16 | 32) => each(3, |p| [p[0], p[1], p[2], 255])?,
        ColorType::RGBA(8 | 16) => {
            return page(each(4, |p| [p[0], p[1], p[2], p[3]])?, true, false);
        }
        ColorType::CMYK(8 | 16) => {
            let icc = details.icc.as_deref().map(Vec::as_slice);
            if data.len() < columns * rows * 4 {
                return None;
            }
            return page(
                colour::cmyk_to_screen(&data, width, height, icc),
                false,
                true,
            );
        }
        _ => return None,
    };
    page(pixels, false, false)
}

/// Browsers play a frame with no delay at 10 a second; files are made with
/// that in mind.
fn held(delay: Duration) -> Duration {
    if delay < Duration::from_millis(20) {
        Duration::from_millis(100)
    } else {
        delay
    }
}

/// The frames of a moving GIF, APNG or WebP; `None` for a still picture.
fn animation(file: &[u8], format: ImageFormat) -> image::ImageResult<Option<Vec<Frame>>> {
    // Every frame is drawn on a canvas of the file's size, so that size is
    // judged before the first one is made.
    let canvas = |decoder: &dyn ImageDecoder| {
        let (width, height) = decoder.dimensions();
        if u64::from(width) * u64::from(height) > MOST_PIXELS {
            return Err(image::ImageError::Limits(
                image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
            ));
        }
        Ok(())
    };
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_BYTES);
    let frames = match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(Cursor::new(file))?;
            canvas(&decoder)?;
            decoder.set_limits(limits)?;
            decoder.into_frames()
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(Cursor::new(file), limits)?;
            if !decoder.is_apng()? {
                return Ok(None);
            }
            canvas(&decoder)?;
            decoder.apng()?.into_frames()
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(Cursor::new(file))?;
            if !decoder.has_animation() {
                return Ok(None);
            }
            canvas(&decoder)?;
            decoder.set_limits(limits)?;
            decoder.into_frames()
        }
        _ => return Ok(None),
    };
    let mut out = Vec::new();
    let mut bytes = 0;
    for frame in frames {
        // A file cut short still plays the frames it has.
        let frame = match frame {
            Ok(frame) => frame,
            Err(e) if out.is_empty() => return Err(e),
            Err(e) => {
                log::warn!("the animation stops after {} frames: {e}", out.len());
                break;
            }
        };
        let delay = Duration::from(frame.delay());
        let pixels = frame.into_buffer();
        bytes += pixels.as_raw().len();
        out.push(Frame {
            pixels: Arc::new(pixels),
            delay: held(delay),
        });
        if bytes > MAX_ANIMATION_BYTES {
            log::warn!("the animation is cut to {} frames", out.len());
            break;
        }
    }
    Ok((out.len() > 1).then_some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, coordinates};
    use image::codecs::gif::GifEncoder;
    use std::fs::File;

    #[test]
    fn common_formats_open_with_their_pixels() {
        let folder = Folder::new("formats");
        for (name, format) in [
            ("a.png", "PNG"),
            ("a.bmp", "BMP"),
            ("a.tiff", "TIFF"),
            ("a.tga", "TGA"),
            ("a.qoi", "QOI"),
            ("a.webp", "WebP"),
            ("a.ppm", "PNM"),
        ] {
            let picture = open(&folder.picture(name, 12, 7)).unwrap();
            assert_eq!(picture.format, format);
            assert_eq!(picture.frames[0].pixels.dimensions(), (12, 7), "{name}");
            assert_eq!(picture.kind, Kind::Still);
            assert_eq!(
                picture.frames[0].pixels.get_pixel(5, 3).0,
                [5, 3, 0, 255],
                "{name}"
            );
            assert!(picture.file_size > 0);
            assert_eq!(picture.name(), name);
        }
        let photo = open(&folder.picture("photo.jpg", 64, 48)).unwrap();
        assert_eq!(
            (photo.format, photo.frames[0].pixels.dimensions()),
            ("JPEG", (64, 48))
        );
        assert!(!photo.has_alpha);
    }

    #[test]
    fn a_wrong_ending_does_not_fool_the_reader() {
        let folder = Folder::new("ending");
        let png = folder.picture("a.png", 4, 4);
        let renamed = folder.0.join("a-png-inside.jpg");
        std::fs::rename(png, &renamed).unwrap();
        assert_eq!(open(&renamed).unwrap().format, "PNG");
    }

    #[test]
    fn a_gif_plays_its_frames() {
        let folder = Folder::new("gif");
        let path = folder.0.join("a.gif");
        let mut encoder = GifEncoder::new(File::create(&path).unwrap());
        for delay in [0, 200] {
            encoder
                .encode_frame(image::Frame::from_parts(
                    coordinates(6, 6),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(delay, 1),
                ))
                .unwrap();
        }
        drop(encoder);
        let picture = open(&path).unwrap();
        assert_eq!(picture.kind, Kind::Animation);
        let delays: Vec<_> = picture.frames.iter().map(|f| f.delay.as_millis()).collect();
        assert_eq!(delays, [100, 200], "a frame with no delay gets a tenth");
    }

    #[test]
    fn a_jpeg_turned_at_opening_has_its_blocks_turned_too() {
        use crate::engine::job::Job;
        use crate::picture::encode::{Options, Order, Sampling, make};
        use crate::picture::tags::{self, Change, Place, Value};
        use img_parts::{Bytes, ImageEXIF, jpeg::Jpeg};
        let folder = Folder::new("turned-blocks");
        let order = Order {
            picture: Stack::of(Arc::new(coordinates(32, 16)), false),
            options: Options::Jpeg {
                quality: 90,
                sampling: Sampling::Half,
                progressive: false,
                keeps: false,
            },
            details: Details::default(),
            profile: None,
            source: None,
        };
        let plain = make(&order, &Job::default()).unwrap().bytes;
        let mut jpeg = Jpeg::from_bytes(Bytes::from(plain.clone())).unwrap();
        let exif = tags::edit(
            &[],
            &[Change {
                place: Place::Main,
                tag: 0x0112,
                value: Some(Value::Short(6)),
            }],
            false,
        );
        jpeg.set_exif(Some(Bytes::from(exif)));
        let turned = jpeg.encoder().bytes().to_vec();
        let upright = written(&folder, "upright.jpg", &plain).block.unwrap();
        let sideways = written(&folder, "sideways.jpg", &turned).block.unwrap();
        assert_eq!(upright, (16, 8));
        assert_eq!(sideways, (8, 16));
    }

    #[test]
    fn an_animation_too_large_to_draw_is_refused_before_its_first_frame() {
        let folder = Folder::new("huge-gif");
        let mut file = Vec::new();
        GifEncoder::new(&mut file)
            .encode_frame(image::Frame::new(coordinates(1, 1)))
            .unwrap();
        // The canvas every frame is drawn on: 65535 by 65535, 17 GB.
        file[6..10].copy_from_slice(&[0xFF; 4]);
        let path = folder.0.join("huge.gif");
        std::fs::write(&path, &file).unwrap();
        let error = open(&path).unwrap_err();
        assert_eq!(error.what, "huge.gif is larger than 200 megapixels");
    }

    /// A PNG chunk with its length and checksum.
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut crc = !0u32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        let length = (data.len() as u32).to_be_bytes();
        [&length[..], kind, data, &(!crc).to_be_bytes()].concat()
    }

    #[test]
    fn an_animation_that_can_t_be_played_shows_its_picture() {
        // One pixel at 16 bits a channel, as an animation of one frame: the
        // player takes 8 bits only.
        let mut head = 1u32.to_be_bytes().repeat(2);
        head.extend([16, 6, 0, 0, 0]);
        let control = [1u32, 0].map(u32::to_be_bytes).concat();
        let mut frame = [0u32, 1, 1, 0, 0].map(u32::to_be_bytes).concat();
        frame.extend([0, 1, 0, 1, 0, 0]);
        let row = [0u8, 0xFF, 0xFF, 0x80, 0, 0x10, 0, 0xFF, 0xFF];
        let file = [
            b"\x89PNG\r\n\x1A\n".to_vec(),
            chunk(b"IHDR", &head),
            chunk(b"acTL", &control),
            chunk(b"fcTL", &frame),
            chunk(
                b"IDAT",
                &miniz_oxide::deflate::compress_to_vec_zlib(&row, 6),
            ),
            chunk(b"IEND", &[]),
        ]
        .concat();
        let picture = written(&Folder::new("apng-16"), "deep.png", &file);
        assert_eq!(picture.kind, Kind::Still);
        assert_eq!(
            picture.frames[0].pixels.get_pixel(0, 0).0,
            [255, 128, 16, 255]
        );
        assert!(picture.reduced, "16 bits a channel");
    }

    #[test]
    fn a_file_with_more_than_is_kept_is_marked() {
        use tiff::encoder::{TiffEncoder, colortype};
        let folder = Folder::new("reduced");
        let plain = std::fs::read(folder.picture("plain.png", 4, 4)).unwrap();
        assert!(!written(&folder, "plain.png", &plain).reduced);
        let mut deep = Vec::new();
        image::DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
            2,
            2,
            image::Rgba([1000u16, 2000, 3000, 65535]),
        ))
        .write_to(&mut Cursor::new(&mut deep), ImageFormat::Png)
        .unwrap();
        assert!(written(&folder, "deep.png", &deep).reduced);

        let path = folder.0.join("scan.tiff");
        let mut encoder = TiffEncoder::new(File::create(&path).unwrap()).unwrap();
        encoder
            .write_image::<colortype::RGB8>(1, 1, &[9, 8, 7])
            .unwrap();
        encoder
            .write_image::<colortype::RGBA32Float>(1, 1, &[0.5; 4])
            .unwrap();
        drop(encoder);
        let picture = open(&path).unwrap();
        assert_eq!(picture.frames.len(), 1, "a page Pixelforge can't read");
        assert!(picture.reduced, "saving over it would drop that page");
    }

    #[test]
    fn a_tiff_opens_with_its_pages() {
        use tiff::encoder::{TiffEncoder, colortype};
        let folder = Folder::new("pages");
        let path = folder.0.join("scan.tiff");
        let mut encoder = TiffEncoder::new(File::create(&path).unwrap()).unwrap();
        encoder
            .write_image::<colortype::RGB8>(2, 1, &[9, 8, 7, 6, 5, 4])
            .unwrap();
        encoder
            .write_image::<colortype::Gray8>(1, 3, &[1, 2, 3])
            .unwrap();
        encoder
            .write_image::<colortype::RGBA8>(1, 1, &[1, 2, 3, 4])
            .unwrap();
        drop(encoder);
        let picture = open(&path).unwrap();
        assert_eq!(picture.kind, Kind::Pages);
        let sizes: Vec<_> = picture
            .frames
            .iter()
            .map(|f| f.pixels.dimensions())
            .collect();
        assert_eq!(sizes, [(2, 1), (1, 3), (1, 1)]);
        assert_eq!(picture.frames[1].pixels.get_pixel(0, 2).0, [3, 3, 3, 255]);
    }

    #[test]
    fn every_failure_says_what_happened_and_what_to_do() {
        let folder = Folder::new("failures");
        let write = |name: &str, bytes: &[u8]| {
            let path = folder.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let whole = std::fs::read(folder.picture("whole.png", 40, 40)).unwrap();
        for (path, what) in [
            (folder.0.join("gone.png"), "gone.png is gone"),
            (
                write("cut.png", &whole[..whole.len() / 2]),
                "cut.png is damaged",
            ),
            (
                write("notes.txt", b"shopping"),
                "notes.txt is not a picture Pixelforge can read",
            ),
            (
                write("phone.HEIC", b"...."),
                "phone.HEIC is not a picture Pixelforge can read",
            ),
            (write("cut.psd", b"8BPS\0\x01"), "cut.psd is damaged"),
            (
                write(
                    "huge.psb",
                    &[
                        &b"8BPS\0\x02\0\0\0\0\0\0\0\x03"[..],
                        &20_000u32.to_be_bytes(),
                        &20_000u32.to_be_bytes(),
                        b"\0\x08\0\x03",
                    ]
                    .concat(),
                ),
                "huge.psb is larger than 200 megapixels",
            ),
            (
                write(
                    "huge.svg",
                    br#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="20000"/>"#,
                ),
                "huge.svg is larger than 200 megapixels",
            ),
        ] {
            let error = open(&path).unwrap_err();
            assert_eq!(error.what, what);
            assert!(!error.advice.is_empty());
        }
        if cfg!(unix) {
            assert!(open(&folder.0).unwrap_err().what.ends_with("is a folder"));
        }
    }

    #[test]
    fn supported_endings_are_known_in_any_case() {
        assert!(is_supported(Path::new("A.JPG")));
        assert!(is_supported(Path::new("a.heic")));
        assert!(!is_supported(Path::new("README")));
        assert!(RAW_IN_TIFF.iter().all(|ending| EXTENSIONS.contains(ending)));
    }

    fn written(folder: &Folder, name: &str, bytes: &[u8]) -> Picture {
        let path = folder.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        open(&path).unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    #[test]
    fn a_phone_s_photo_opens() {
        if !heif::is_available() {
            return;
        }
        let folder = Folder::new("heic");
        let picture = written(&folder, "a.heic", include_bytes!("samples/tiny.heic"));
        assert_eq!(picture.format, "HEIC");
        let pixels = &picture.frames[0].pixels;
        assert_eq!(pixels.dimensions(), (64, 48));
        let shown = picture.profile.as_ref().map_or_else(
            || *pixels.get_pixel(40, 20),
            |profile| profile.shown(*pixels.get_pixel(40, 20)),
        );
        let [r, g, b, _] = shown.0;
        let near = r.abs_diff(120) < 12 && g.abs_diff(80) < 12 && b.abs_diff(90) < 12;
        assert!(near, "{r} {g} {b}");
    }

    #[test]
    fn a_raw_file_opens_for_viewing() {
        if !raw::is_available() {
            return;
        }
        let folder = Folder::new("raw");
        let picture = written(&folder, "a.dng", &crate::testing::dng(64, 48));
        assert_eq!(picture.format, "Camera RAW");
        assert_eq!(picture.frames[0].pixels.dimensions(), (64, 48));
    }

    #[test]
    fn a_drawing_opens_large_enough_to_see() {
        let folder = Folder::new("svg");
        let drawing = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="10" fill="#c80000"/></svg>"##;
        let picture = written(&folder, "a.svg", drawing);
        assert_eq!(picture.format, "SVG");
        let pixels = &picture.frames[0].pixels;
        assert_eq!(pixels.dimensions(), (1040, 520));
        assert_eq!(pixels.get_pixel(100, 100).0, [200, 0, 0, 255]);
        assert!(picture.has_alpha && pixels.get_pixel(1000, 100).0[3] == 0);
    }

    #[test]
    fn the_oldest_formats_open_by_what_is_in_them() {
        let folder = Folder::new("old");
        let xbm = b"#define a_width 8\n#define a_height 1\nstatic char a_bits[] = { 0x01 };";
        assert_eq!(written(&folder, "a.xbm", xbm).format, "XBM");
        let xpm = b"/* XPM */ static char *a[] = {\"1 1 1 1\", \"a c red\", \"a\"};";
        assert_eq!(written(&folder, "a.xpm", xpm).format, "XPM");
        let mut pcx = vec![0; 128];
        pcx[..4].copy_from_slice(&[10, 5, 1, 8]);
        (pcx[65], pcx[66]) = (1, 2);
        pcx.extend([7, 7]);
        let picture = written(&folder, "a.pcx", &pcx);
        assert_eq!(picture.frames[0].pixels.get_pixel(0, 0).0, [7, 7, 7, 255]);
    }

    #[test]
    fn a_scan_with_eight_pixels_in_a_byte_opens() {
        use tiff::encoder::{TiffEncoder, colortype};
        let folder = Folder::new("scan");
        let path = folder.0.join("deep.tiff");
        let mut encoder = TiffEncoder::new(File::create(&path).unwrap()).unwrap();
        encoder
            .write_image::<colortype::Gray16>(2, 1, &[0, 40_000])
            .unwrap();
        encoder
            .write_image::<colortype::CMYK8>(1, 1, &[0, 255, 255, 0])
            .unwrap();
        drop(encoder);
        let picture = open(&path).unwrap();
        assert_eq!(picture.frames[0].pixels.get_pixel(1, 0).0[0], 156);
        assert_eq!(picture.frames[1].pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn light_past_white_is_curved_and_held() {
        use image::{ImageBuffer, Rgb};
        let folder = Folder::new("exr");
        let path = folder.0.join("a.exr");
        let light: ImageBuffer<Rgb<f32>, Vec<f32>> =
            ImageBuffer::from_fn(2, 1, |x, _| Rgb([x as f32 * 4., 0.214, 0.]));
        DynamicImage::ImageRgb32F(light).save(&path).unwrap();
        let picture = open(&path).unwrap();
        assert_eq!(picture.format, "EXR");
        assert_eq!(
            picture.frames[0].pixels.get_pixel(1, 0).0,
            [255, 127, 0, 255]
        );
    }

    #[test]
    fn a_jpeg_for_print_opens_in_its_colours() {
        let folder = Folder::new("cmyk");
        let ink = turbojpeg::Image {
            pixels: [0u8, 255, 255, 255].repeat(64),
            width: 8,
            pitch: 32,
            height: 8,
            format: turbojpeg::PixelFormat::CMYK,
        };
        let mut compressor = turbojpeg::Compressor::new().unwrap();
        compressor
            .set_colorspace(turbojpeg::Colorspace::CMYK)
            .unwrap();
        compressor.set_subsamp(turbojpeg::Subsamp::None).unwrap();
        let file = compressor.compress_to_vec(ink.as_deref()).unwrap();
        let picture = written(&folder, "a.jpg", &file);
        let [r, g, b, _] = picture.frames[0].pixels.get_pixel(3, 3).0;
        // libjpeg-turbo marks its CMYK the way Photoshop does, so full ink is 0.
        assert!(r < 5 && g > 250 && b > 250, "{r} {g} {b}");
        assert!(picture.reduced, "saved over, the inks would be RGB");
    }

    #[test]
    fn a_jpeg_xl_opens_with_its_frames() {
        use crate::picture::encode::{Options, Order, make};
        if !jpeg_xl::is_available() {
            return;
        }
        let folder = Folder::new("jxl");
        let order = Order {
            picture: Stack::of(Arc::new(coordinates(30, 20)), false),
            options: Options::JpegXl {
                lossless: true,
                quality: 100.,
                effort: 1,
            },
            details: Details::default(),
            profile: None,
            source: None,
        };
        let file = make(&order, &Default::default()).unwrap().bytes;
        let picture = written(&folder, "a.jxl", &file);
        assert_eq!((picture.format, picture.kind), ("JPEG XL", Kind::Still));
        assert_eq!(*picture.frames[0].pixels, coordinates(30, 20));
        assert!(picture.profile.is_none() && !picture.has_alpha);
    }
}
