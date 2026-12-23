//! The layers inside a Photoshop file, and writing one (spec LY-07). What
//! Pixelforge has no name for is turned into plain pixels where that looks the
//! same: a mask or a clipped layer becomes alpha, a group passes its opacity
//! on. Adjustment layers and effects have no pixels; a file that needs them is
//! found out by comparing with the finished picture next to the layers.

use super::details::Details;
use super::psd::{Cursor, unpack};
use crate::engine::blend::Blend;
use crate::engine::layers::{BOTTOM, Layer, Look, Stack, content};
use crate::engine::{Area, fill};
use image::RgbaImage;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use rayon::prelude::*;

/// Layers larger than this together take more memory than a picture is worth.
const MOST_PIXELS: u64 = 500_000_000;

/// The longest side a PSD can have.
pub const LONGEST: u32 = 30_000;

/// Top, left, bottom and right, as the file has them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rect {
    top: i64,
    left: i64,
    bottom: i64,
    right: i64,
}

impl Rect {
    fn read(data: &mut Cursor) -> Option<Rect> {
        let mut side = || Some(i64::from(data.long()? as u32 as i32));
        Some(Rect {
            top: side()?,
            left: side()?,
            bottom: side()?,
            right: side()?,
        })
    }

    fn size(&self) -> (usize, usize) {
        (
            (self.right - self.left).max(0) as usize,
            (self.bottom - self.top).max(0) as usize,
        )
    }
}

/// A grey picture that hides parts of a layer.
#[derive(Clone, Debug)]
struct Cover {
    rect: Rect,
    /// What lies beside it.
    beside: u8,
    plane: Vec<u8>,
}

impl Cover {
    fn at(&self, x: i64, y: i64) -> u8 {
        let Rect {
            top,
            left,
            bottom,
            right,
        } = self.rect;
        if x < left || x >= right || y < top || y >= bottom {
            return self.beside;
        }
        let width = (right - left) as usize;
        let at = (y - top) as usize * width + (x - left) as usize;
        self.plane.get(at).copied().unwrap_or(self.beside)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Pixels,
    /// The top of a group: its name, its look.
    Folder,
    /// The bottom of a group.
    Floor,
}

/// What the file says about a layer before its pixels.
struct Record<'a> {
    rect: Rect,
    /// The meaning of each channel and its packed data.
    channels: Vec<(i16, &'a [u8])>,
    look: Look,
    clipped: bool,
    kind: Kind,
    mask: Option<(Rect, u8)>,
    /// There is more to it than pixels and a look.
    rich: bool,
}

/// What every part of the file needs to know of the whole.
#[derive(Clone, Copy)]
pub struct Frame {
    pub size: (u32, u32),
    /// The file is a PSB, with longer numbers in places.
    pub large: bool,
    /// Grey has one channel where colour has three.
    pub grey: bool,
    /// 8 or 16 bits.
    pub depth: usize,
}

/// What has more to it than its pixels: text, smart objects, shapes, fills,
/// effects.
const RICH: [&[u8; 4]; 13] = [
    b"TySh", b"tySh", b"SoLd", b"SoLE", b"PlLd", b"vmsk", b"vsms", b"lfx2", b"lmfx", b"lrFX",
    b"SoCo", b"GdFl", b"PtFl",
];

/// The layers of the section as they are shown here, and whether that is all
/// the file says about them. `None` when there are none or they can't be read.
pub fn read(section: &[u8], frame: Frame) -> Option<(Stack, bool)> {
    let Frame { size, large, .. } = frame;
    let mut rest = Cursor { rest: section };
    let length = rest.length(large)?;
    let mut info = rest.take(length)?;
    if length == 0 {
        // Deeper pictures keep their layers in a block behind the masks.
        info = deep_block(&mut rest, large)?;
    }
    let mut info = Cursor { rest: info };
    let count = i16::from_be_bytes(info.take(2)?.try_into().ok()?).unsigned_abs();
    let mut heads = Vec::new();
    for _ in 0..count {
        heads.push(head(&mut info, large)?);
    }
    let mut records = Vec::new();
    for (mut record, lengths) in heads {
        for (id, length) in lengths {
            record.channels.push((id, info.take(length)?));
        }
        records.push(record);
    }
    let all: u64 = records
        .iter()
        .map(|record| covered(record.rect, size))
        .sum();
    // Each layer and mask is read whole before what lies off the picture is
    // cut away, and the layers are read side by side: their own rectangles,
    // not only their parts on the picture, decide the memory that takes.
    let whole_rects: u64 = records
        .iter()
        .flat_map(|record| [Some(record.rect), record.mask.map(|(rect, _)| rect)])
        .flatten()
        .map(|rect| {
            let (width, height) = rect.size();
            (width as u64).saturating_mul(height as u64)
        })
        .fold(0, u64::saturating_add);
    if all > MOST_PIXELS || whole_rects > 2 * MOST_PIXELS {
        return None;
    }
    let whole = records.iter().all(|record| {
        record.kind == Kind::Pixels && !record.clipped && !record.rich && record.mask.is_none()
    });
    let layers = arranged(records, frame)?;
    (!layers.is_empty()).then(|| (Stack::of_layers(size, layers), whole))
}

fn covered(rect: Rect, size: (u32, u32)) -> u64 {
    Area::clipped(rect.left, rect.top, rect.right, rect.bottom, size)
        .map_or(0, |area| u64::from(area.width) * u64::from(area.height))
}

/// The layers of a picture with 16 or 32 bits a channel, which lie in a block
/// behind the masks.
pub(super) fn deep_block<'a>(rest: &mut Cursor<'a>, large: bool) -> Option<&'a [u8]> {
    let masks = rest.long()?;
    rest.take(masks)?;
    loop {
        rest.take(4)?;
        let key = rest.take(4)?;
        let long = large
            && [b"Lr16", b"Lr32", b"Mt16", b"Mt32", b"LMsk"]
                .iter()
                .any(|name| name.as_slice() == key);
        let length = rest.length(long)?;
        let data = rest.take(length)?;
        rest.take(length.next_multiple_of(4) - length)?;
        if key == b"Lr16" || key == b"Lr32" {
            return Some(data);
        }
    }
}

type Head<'a> = (Record<'a>, Vec<(i16, usize)>);

fn head<'a>(info: &mut Cursor<'a>, large: bool) -> Option<Head<'a>> {
    let rect = Rect::read(info)?;
    let count = info.short()?;
    let mut lengths = Vec::new();
    for _ in 0..count {
        lengths.push((info.short()? as i16, info.length(large)?));
    }
    info.take(4)?;
    let blend = info.take(4)?;
    let opacity = info.take(1)?[0];
    let clipped = info.take(1)?[0] == 1;
    let hidden = info.take(1)?[0] & 2 != 0;
    info.take(1)?;
    let length = info.long()?;
    let mut extra = Cursor {
        rest: info.take(length)?,
    };
    let length = extra.long()?;
    let mask = mask(extra.take(length)?, rect);
    let length = extra.long()?;
    extra.take(length)?;
    let length = usize::from(extra.take(1)?[0]);
    let mut name: String = extra.take(length)?.iter().map(|b| *b as char).collect();
    extra.take((length + 1).next_multiple_of(4) - length - 1)?;
    let mut kind = Kind::Pixels;
    let blend = Blend::of_key(blend);
    let mut rich = blend.is_none();
    let mut opacity = f32::from(opacity) / 255.;
    while let Some((key, data)) = block(&mut extra) {
        match key {
            b"luni" => {
                let units: Vec<u16> = data
                    .get(4..)
                    .unwrap_or_default()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair))
                    .filter(|unit| *unit != 0)
                    .collect();
                name = String::from_utf16_lossy(&units);
            }
            b"lsct" | b"lsdk" => {
                kind = match data.get(3) {
                    Some(1 | 2) => Kind::Folder,
                    Some(3) => Kind::Floor,
                    _ => Kind::Pixels,
                };
            }
            // The opacity of the pixels without their effects.
            b"iOpa" => opacity *= f32::from(*data.first()?) / 255.,
            _ => rich |= RICH.contains(&key),
        }
    }
    let record = Record {
        rect,
        channels: Vec::new(),
        look: Look {
            name,
            visible: !hidden,
            opacity,
            blend: blend.unwrap_or_default(),
        },
        clipped,
        kind,
        mask,
        rich,
    };
    Some((record, lengths))
}

/// A numbered piece of what newer versions say about a layer.
fn block<'a>(extra: &mut Cursor<'a>) -> Option<(&'a [u8; 4], &'a [u8])> {
    extra.take(4)?;
    let key = extra.take(4)?.try_into().ok()?;
    let length = extra.long()?;
    let data = extra.take(length)?;
    if length % 2 == 1 {
        extra.take(1);
    }
    Some((key, data))
}

/// Where the layer's mask lies and what is beside it, unless it is off.
fn mask(data: &[u8], layer: Rect) -> Option<(Rect, u8)> {
    let mut data = Cursor { rest: data };
    let mut rect = Rect::read(&mut data)?;
    let beside = data.take(1)?[0];
    let flags = data.take(1)?[0];
    if flags & 2 != 0 {
        return None;
    }
    if flags & 1 != 0 {
        rect = Rect {
            top: rect.top + layer.top,
            left: rect.left + layer.left,
            bottom: rect.bottom + layer.top,
            right: rect.right + layer.left,
        };
    }
    Some((rect, beside))
}

/// A channel's bytes, one for every pixel of `rect`.
fn plane(data: &[u8], rect: Rect, frame: Frame) -> Option<Vec<u8>> {
    let (width, height) = rect.size();
    let wide = frame.depth / 8;
    let row = width * wide;
    let all = row.checked_mul(height)?;
    if all == 0 || all as u64 > MOST_PIXELS * 2 {
        return Some(Vec::new());
    }
    let mut data = Cursor { rest: data };
    let mut bytes = match data.short()? {
        0 => data.take(all)?.to_vec(),
        1 => {
            let lengths: Vec<usize> = (0..height)
                .map(|_| {
                    if frame.large {
                        data.long()
                    } else {
                        data.short()
                    }
                })
                .collect::<Option<_>>()?;
            let mut out = vec![0; all];
            for (line, length) in out.chunks_exact_mut(row).zip(lengths) {
                unpack(data.take(length)?, line);
            }
            out
        }
        packing @ (2 | 3) => {
            let mut out = decompress_to_vec_zlib_with_limit(data.rest, all).ok()?;
            if out.len() != all {
                return None;
            }
            if packing == 3 {
                for line in out.chunks_exact_mut(row) {
                    add_up(line, wide);
                }
            }
            out
        }
        _ => return None,
    };
    if wide == 2 {
        bytes = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| pair[0])
            .collect();
    }
    Some(bytes)
}

/// Every value was kept as its difference from the one before.
fn add_up(line: &mut [u8], wide: usize) {
    if wide == 1 {
        for at in 1..line.len() {
            line[at] = line[at].wrapping_add(line[at - 1]);
        }
        return;
    }
    let mut sum = 0u16;
    for pair in line.as_chunks_mut::<2>().0 {
        sum = sum.wrapping_add(u16::from_be_bytes(*pair));
        *pair = sum.to_be_bytes();
    }
}

struct Read {
    rect: Rect,
    /// `None` for a layer without pixels, such as an adjustment.
    pixels: Option<RgbaImage>,
    cover: Option<Cover>,
}

fn pixels(record: &Record, frame: Frame) -> Option<Read> {
    let rect = record.rect;
    let (width, height) = rect.size();
    let channel = |id: i16, rect: Rect| -> Option<Vec<u8>> {
        let (_, data) = record.channels.iter().find(|(own, _)| *own == id)?;
        plane(data, rect, frame)
    };
    let cover = match record.mask {
        Some((rect, beside)) => Some(Cover {
            rect,
            beside,
            plane: channel(-2, rect)?,
        }),
        None => None,
    };
    if width == 0 || height == 0 || record.kind != Kind::Pixels {
        return Some(Read {
            rect,
            pixels: None,
            cover,
        });
    }
    let red = channel(0, rect)?;
    let (green, blue) = if frame.grey {
        (red.clone(), red.clone())
    } else {
        (channel(1, rect)?, channel(2, rect)?)
    };
    let alpha = match record.channels.iter().any(|(id, _)| *id == -1) {
        true => channel(-1, rect)?,
        false => vec![255; width * height],
    };
    if [&red, &green, &blue, &alpha]
        .iter()
        .any(|plane| plane.len() != width * height)
    {
        return None;
    }
    // Only what lies on the picture is kept.
    let seen = Area::clipped(rect.left, rect.top, rect.right, rect.bottom, frame.size);
    let Some(seen) = seen else {
        return Some(Read {
            rect,
            pixels: None,
            cover,
        });
    };
    let pixels = RgbaImage::from_fn(seen.width, seen.height, |x, y| {
        let column = (i64::from(seen.x + x) - rect.left) as usize;
        let row = (i64::from(seen.y + y) - rect.top) as usize;
        let at = row * width + column;
        image::Rgba([red[at], green[at], blue[at], alpha[at]])
    });
    Some(Read {
        rect: Rect {
            top: i64::from(seen.y),
            left: i64::from(seen.x),
            bottom: i64::from(seen.bottom()),
            right: i64::from(seen.right()),
        },
        pixels: Some(pixels),
        cover,
    })
}

/// The layers from the bottom up, groups and clipping worked into them.
fn arranged(records: Vec<Record>, frame: Frame) -> Option<Vec<Layer>> {
    struct Made {
        look: Look,
        rect: Rect,
        pixels: RgbaImage,
    }
    let read: Vec<Read> = records
        .par_iter()
        .map(|record| pixels(record, frame))
        .collect::<Option<_>>()?;
    let mut made: Vec<Made> = Vec::new();
    // Where the groups not closed yet begin.
    let mut floors: Vec<usize> = Vec::new();
    // The layer the clipped ones above it keep to.
    let mut base: Option<(Look, Option<Cover>)> = None;
    for (record, read) in records.into_iter().zip(read) {
        match record.kind {
            Kind::Floor => {
                floors.push(made.len());
                base = None;
            }
            Kind::Folder => {
                let floor = floors.pop().unwrap_or(0);
                for layer in &mut made[floor..] {
                    layer.look.visible &= record.look.visible;
                    layer.look.opacity *= record.look.opacity;
                    if let Some(cover) = &read.cover {
                        hide(&mut layer.pixels, layer.rect, cover);
                    }
                }
                base = None;
            }
            Kind::Pixels => {
                let mut look = record.look;
                let mut pixels = read.pixels;
                if let (Some(pixels), Some(cover)) = (&mut pixels, &read.cover) {
                    hide(pixels, read.rect, cover);
                }
                if record.clipped {
                    if let Some((under, shape)) = &base {
                        look.visible &= under.visible;
                        look.opacity *= under.opacity;
                        if let (Some(pixels), Some(shape)) = (&mut pixels, shape) {
                            hide(pixels, read.rect, shape);
                        }
                    }
                } else {
                    let shape = pixels.as_ref().map(|pixels| Cover {
                        rect: read.rect,
                        beside: 0,
                        plane: pixels.pixels().map(|pixel| pixel.0[3]).collect(),
                    });
                    base = Some((look.clone(), shape));
                }
                made.push(Made {
                    look,
                    rect: read.rect,
                    pixels: pixels.unwrap_or_else(|| RgbaImage::new(1, 1)),
                });
            }
        }
    }
    let size = frame.size;
    Some(
        made.into_par_iter()
            .map(|Made { look, rect, pixels }| {
                Layer::of_piece(look, size, (rect.left, rect.top), &pixels)
            })
            .collect(),
    )
}

fn hide(pixels: &mut RgbaImage, rect: Rect, cover: &Cover) {
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let part = u32::from(cover.at(rect.left + i64::from(x), rect.top + i64::from(y)));
        pixel.0[3] = ((u32::from(pixel.0[3]) * part + 127) / 255) as u8;
    }
}

/// Whether the layers look like the finished picture next to them. A few
/// pixels may differ: programs round in their own ways.
pub fn looks_like(stack: &Stack, finished: &RgbaImage) -> bool {
    const FAR: i32 = 16;
    const MOST_OFF: f64 = 0.002;
    let seen = stack.flat();
    if seen.dimensions() != finished.dimensions() {
        return false;
    }
    let off = seen
        .as_raw()
        .par_chunks(4096)
        .zip(finished.as_raw().par_chunks(4096))
        .map(|(a, b)| {
            let pairs = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
            pairs.filter(|(a, b)| differ(**a, **b, FAR)).count()
        })
        .sum::<usize>();
    let all = f64::from(finished.width()) * f64::from(finished.height());
    off as f64 <= all * MOST_OFF
}

/// Over white, where two clear pixels are the same whatever their colours.
fn differ(a: [u8; 4], b: [u8; 4], far: i32) -> bool {
    let on_white = |[r, g, b, alpha]: [u8; 4]| {
        [r, g, b].map(|channel| 255 - (255 - i32::from(channel)) * i32::from(alpha) / 255)
    };
    let (x, y) = (on_white(a), on_white(b));
    (i32::from(a[3]) - i32::from(b[3])).abs() > far
        || x.iter().zip(y).any(|(x, y)| (x - y).abs() > far)
}

// Writing

/// Photoshop opens a PSD of at most 2 GB, and the lengths inside one hold no
/// more: a larger file would come out broken.
pub const MOST_BYTES: usize = i32::MAX as usize;

/// A PSD with the layers, and the finished picture for programs that read no
/// layers.
pub fn write(stack: &Stack, details: &Details) -> Vec<u8> {
    let (width, height) = stack.size();
    let finished = stack.flat();
    let clear = finished.pixels().any(|pixel| pixel.0[3] < 255);
    let mut out = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
    out.extend((if clear { 4u16 } else { 3 }).to_be_bytes());
    out.extend(height.to_be_bytes());
    out.extend(width.to_be_bytes());
    out.extend([0, 8, 0, 3]);
    out.extend([0; 4]);
    with_length(&mut out, |out| resources(out, details));

    let only = stack.layers()[0].look == Look::named(BOTTOM) && stack.layers().len() == 1;
    with_length(&mut out, |out| {
        if only && !clear {
            return;
        }
        with_length(out, |out| {
            let count = stack.layers().len() as i16;
            // Below zero it says that the finished picture has alpha.
            out.extend((if clear { -count } else { count }).to_be_bytes());
            let packed: Vec<_> = stack.layers().par_iter().map(packed_layer).collect();
            for (head, _) in &packed {
                out.extend(head);
            }
            for (_, data) in &packed {
                out.extend(data);
            }
            if out.len() % 2 == 1 {
                out.push(0);
            }
        });
        out.extend([0; 4]);
    });

    // The finished picture has its colours laid over white.
    let channel = |at: usize| -> Vec<u8> {
        let matted = |pixel: &image::Rgba<u8>| {
            let alpha = u32::from(pixel.0[3]);
            let value = u32::from(pixel.0[at]);
            ((value * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        };
        finished
            .pixels()
            .map(|pixel| if at == 3 { pixel.0[3] } else { matted(pixel) })
            .collect()
    };
    let planes: Vec<_> = (0..if clear { 4 } else { 3 })
        .into_par_iter()
        .map(|at| packed_rows(&channel(at), width as usize))
        .collect();
    out.extend([0, 1]);
    for (lengths, _) in &planes {
        out.extend(lengths);
    }
    for (_, rows) in &planes {
        out.extend(rows);
    }
    out
}

/// Write what `fill` makes with its length before it.
fn with_length(out: &mut Vec<u8>, fill: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend([0; 4]);
    fill(out);
    let length = (out.len() - start - 4) as u32;
    out[start..start + 4].copy_from_slice(&length.to_be_bytes());
}

/// The resolution, the profile and the blocks about the picture.
fn resources(out: &mut Vec<u8>, details: &Details) {
    let mut put = |id: u16, data: &[u8]| {
        out.extend(b"8BIM");
        out.extend(id.to_be_bytes());
        out.extend([0, 0]);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    };
    let dpi = ((details.dpi.unwrap_or(72.) * 65536.) as u32).to_be_bytes();
    // Dots per inch, shown in inches, both ways.
    put(
        0x03ED,
        &[&dpi[..], &[0, 1, 0, 1], &dpi, &[0, 1, 0, 1]].concat(),
    );
    let blocks = [
        (0x0404, details.iptc.as_deref()),
        (0x040F, details.icc.as_deref().map(Vec::as_slice)),
        (0x0422, details.exif.as_deref()),
        (0x0424, details.xmp.as_deref()),
    ];
    for (id, data) in blocks {
        if let Some(data) = data {
            put(id, data);
        }
    }
    // The finished picture is a real one, and who wrote it.
    let mut version = vec![0, 0, 0, 1, 1];
    for _ in 0..2 {
        unicode(&mut version, crate::config::PRODUCT_NAME);
    }
    version.extend([0, 0, 0, 1]);
    put(0x0421, &version);
}

fn unicode(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend((units.len() as u32).to_be_bytes());
    out.extend(units.iter().flat_map(|unit| unit.to_be_bytes()));
}

/// The record of a layer and the data of its channels.
fn packed_layer(layer: &Layer) -> (Vec<u8>, Vec<u8>) {
    let place = layer.place();
    let held = content(layer.kept());
    let area = held.map(|held| Area {
        x: place.x + held.x,
        y: place.y + held.y,
        ..held
    });
    let pixels = held.map(|held| fill::crop(layer.kept(), held));
    let mut data = Vec::new();
    let mut head = Vec::new();
    let sides = area.map_or([0; 4], |a| [a.y, a.x, a.bottom(), a.right()]);
    head.extend(sides.iter().flat_map(|side| side.to_be_bytes()));
    head.extend(4u16.to_be_bytes());
    for (id, at) in [(-1i16, 3), (0, 0), (1, 1), (2, 2)] {
        let start = data.len();
        match &pixels {
            Some(pixels) => {
                let plane: Vec<u8> = pixels.pixels().map(|pixel| pixel.0[at]).collect();
                let (lengths, rows) = packed_rows(&plane, pixels.width() as usize);
                data.extend([0, 1]);
                data.extend(lengths);
                data.extend(rows);
            }
            None => data.extend([0, 0]),
        }
        head.extend(id.to_be_bytes());
        head.extend(((data.len() - start) as u32).to_be_bytes());
    }
    let look = &layer.look;
    head.extend(b"8BIM");
    head.extend(look.blend.key());
    let flags = if look.visible { 8 } else { 8 | 2 };
    head.extend([(look.opacity * 255.).round() as u8, 0, flags, 0]);
    with_length(&mut head, |head| {
        // No mask, no ranges to blend in.
        head.extend([0; 8]);
        let short: Vec<u8> = look
            .name
            .chars()
            .take(31)
            .map(|letter| {
                if letter.is_ascii() {
                    letter as u8
                } else {
                    b'?'
                }
            })
            .collect();
        head.push(short.len() as u8);
        head.extend(&short);
        let padding = (short.len() + 1).next_multiple_of(4) - short.len() - 1;
        head.extend(vec![0; padding]);
        head.extend(b"8BIMluni");
        with_length(head, |head| {
            unicode(head, &look.name);
            if look.name.encode_utf16().count() % 2 == 1 {
                head.extend([0, 0]);
            }
        });
    });
    (head, data)
}

/// The rows packed one by one, and the list of their lengths.
fn packed_rows(plane: &[u8], width: usize) -> (Vec<u8>, Vec<u8>) {
    let mut rows: Vec<Vec<u8>> = plane.par_chunks(width).map(pack).collect();
    let all: usize = rows.iter().map(Vec::len).sum();
    if let Some(last) = rows.last_mut().filter(|_| all % 2 == 1) {
        // Some programs take a channel to have an even length. This byte means
        // nothing to PackBits.
        last.push(0x80);
    }
    let lengths = rows
        .iter()
        .flat_map(|row| (row.len() as u16).to_be_bytes())
        .collect();
    (lengths, rows.concat())
}

/// PackBits: runs of one byte, and stretches without any.
fn pack(row: &[u8]) -> Vec<u8> {
    const LONGEST_RUN: usize = 128;
    let mut out = Vec::with_capacity(row.len() / 4);
    let mut at = 0;
    while at < row.len() {
        let run = run_at(row, at).min(LONGEST_RUN);
        if run >= 3 {
            out.extend([(257 - run) as u8, row[at]]);
            at += run;
            continue;
        }
        let start = at;
        while at < row.len() && at - start < LONGEST_RUN && run_at(row, at) < 3 {
            at += 1;
        }
        out.push((at - start - 1) as u8);
        out.extend(&row[start..at]);
    }
    out
}

fn run_at(row: &[u8], at: usize) -> usize {
    let same = |value: &&u8| **value == row[at];
    row[at..].iter().take(128).take_while(same).count()
}

#[cfg(test)]
mod tests {
    use super::super::psd::decode;
    use super::*;
    use crate::testing::coordinates;
    use image::Rgba;
    use std::sync::Arc;

    const RED: Rgba<u8> = Rgba([200, 0, 0, 255]);

    fn square(name: &str, size: (u32, u32), at: (i64, i64), colour: Rgba<u8>) -> Layer {
        let pixels = RgbaImage::from_pixel(10, 8, colour);
        Layer::of_piece(Look::named(name), size, at, &pixels)
    }

    #[test]
    fn layers_come_back_as_they_were_saved() {
        let size = (90, 70);
        let mut stack = Stack::of(Arc::new(coordinates(90, 70)), false);
        let mut soft = square("Тінь і світло", size, (5, 6), Rgba([0, 90, 0, 120]));
        soft.look.opacity = 0.5;
        soft.look.blend = Blend::Multiply;
        let mut hidden = square("Hidden", size, (40, 40), RED);
        hidden.look.visible = false;
        let empty = Layer::of_piece(Look::named("Empty"), size, (0, 0), &RgbaImage::new(1, 1));
        stack.splice(1, 0, vec![soft, hidden, empty], 1);
        let details = Details {
            dpi: Some(300.),
            xmp: Some(b"<x:xmpmeta/>".to_vec()),
            exif: Some(b"II*\0\x08\0\0\0\0\0".to_vec()),
            iptc: Some(vec![0x1C, 2, 0, 0, 1, 9]),
            icc: None,
        };
        let file = write(&stack, &details);
        let read = decode(&file, 1 << 20).unwrap();
        assert!(!read.simplified && !read.has_alpha);
        assert_eq!(read.details.dpi, Some(300.));
        assert_eq!(
            (&read.details.xmp, &read.details.exif, &read.details.iptc),
            (&details.xmp, &details.exif, &details.iptc)
        );
        assert!(read.pixels == *stack.flat(), "the finished picture");
        let layers = read.layers.unwrap();
        let looks = |stack: &Stack| -> Vec<Look> {
            stack.layers().iter().map(|l| l.look.clone()).collect()
        };
        let (before, after) = (looks(&stack), looks(&layers));
        assert_eq!(after.len(), 4);
        for (a, b) in before.iter().zip(&after) {
            assert_eq!((&a.name, a.visible, a.blend), (&b.name, b.visible, b.blend));
            assert!((a.opacity - b.opacity).abs() < 0.003);
        }
        assert!(looks_like(&layers, &stack.flat()));
        let held = content(layers.layers()[2].kept()).unwrap();
        assert_eq!((held.width, held.height), (10, 8));
    }

    #[test]
    fn a_picture_without_layers_is_written_without_them() {
        let stack = Stack::of(Arc::new(coordinates(30, 20)), false);
        let read = decode(&write(&stack, &Details::default()), 1000).unwrap();
        assert!(read.layers.is_none() && !read.simplified);
        assert_eq!(read.pixels, coordinates(30, 20));
        let mut clear = coordinates(30, 20);
        clear.put_pixel(3, 3, Rgba([100, 50, 0, 128]));
        clear.put_pixel(4, 3, Rgba([0; 4]));
        let stack = Stack::of(Arc::new(clear.clone()), true);
        let read = decode(&write(&stack, &Details::default()), 1000).unwrap();
        assert!(read.has_alpha);
        let layers = read.layers.expect("a layer keeps its clear parts exactly");
        assert_eq!(**layers.pixels(), clear);
        let [r, .., a] = read.pixels.get_pixel(3, 3).0;
        assert!(a == 128 && r.abs_diff(100) < 3);
    }

    #[test]
    fn rows_are_packed_and_unpacked() {
        let mut row: Vec<u8> = (0..200).collect();
        row.extend([7; 300]);
        row.extend([1, 1, 2, 2, 2, 3]);
        for row in [&row[..], &row[..1], &row[198..460], &[5, 5][..]] {
            let mut out = vec![0; row.len()];
            unpack(&pack(row), &mut out);
            assert_eq!(out, row);
        }
        assert!(pack(&[7; 300]).len() <= 6);
        for width in [1, 2, 5] {
            let (lengths, rows) = packed_rows(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 0], width);
            assert_eq!((rows.len() % 2, lengths.len()), (0, 20 / width));
        }
    }

    /// A layer as another program writes it.
    struct Sample {
        rect: [i32; 4],
        /// Channel and value, every pixel the same.
        planes: Vec<(i16, u8)>,
        key: &'static [u8; 4],
        opacity: u8,
        clipped: bool,
        /// Left, top, right and bottom of a mask that shows what is inside.
        mask: Option<([i32; 4], u8)>,
        blocks: Vec<(&'static [u8; 4], Vec<u8>)>,
    }

    fn sample(rect: [i32; 4], colour: [u8; 4]) -> Sample {
        let [r, g, b, a] = colour;
        Sample {
            rect,
            planes: vec![(-1, a), (0, r), (1, g), (2, b)],
            key: b"norm",
            opacity: 255,
            clipped: false,
            mask: None,
            blocks: Vec::new(),
        }
    }

    fn divider(kind: u8) -> Sample {
        Sample {
            blocks: vec![(b"lsct", vec![0, 0, 0, kind])],
            ..sample([0; 4], [0; 4])
        }
    }

    /// The records and the channels, packed the way `packing` says.
    fn info(samples: &[Sample], packing: u16) -> Vec<u8> {
        let mut heads = (samples.len() as u16).to_be_bytes().to_vec();
        let mut data = Vec::new();
        let wide = if packing == 3 { 2 } else { 1 };
        let mut plane = |rect: [i32; 4], value: u8| -> usize {
            let [left, top, right, bottom] = rect;
            let (width, height) = ((right - left) as usize, (bottom - top) as usize);
            let start = data.len();
            data.extend(packing.to_be_bytes());
            if packing == 3 {
                // The first value of a row, then no difference.
                let mut row = vec![0; width * wide];
                if width > 0 {
                    row[0] = value;
                }
                let rows = row.repeat(height);
                data.extend(miniz_oxide::deflate::compress_to_vec_zlib(&rows, 6));
            } else {
                data.extend(vec![value; width * height]);
            }
            data.len() - start
        };
        for sample in samples {
            let [left, top, right, bottom] = sample.rect;
            for side in [top, left, bottom, right] {
                heads.extend(side.to_be_bytes());
            }
            let count = sample.planes.len() + usize::from(sample.mask.is_some());
            heads.extend((count as u16).to_be_bytes());
            for (id, value) in &sample.planes {
                heads.extend(id.to_be_bytes());
                heads.extend((plane(sample.rect, *value) as u32).to_be_bytes());
            }
            if let Some((rect, _)) = sample.mask {
                heads.extend((-2i16).to_be_bytes());
                heads.extend((plane(rect, 255) as u32).to_be_bytes());
            }
            heads.extend(b"8BIM");
            heads.extend(sample.key);
            heads.extend([sample.opacity, u8::from(sample.clipped), 0, 0]);
            with_length(&mut heads, |out| {
                with_length(out, |out| {
                    if let Some(([left, top, right, bottom], flags)) = sample.mask {
                        for side in [top, left, bottom, right] {
                            out.extend(side.to_be_bytes());
                        }
                        out.extend([0, flags, 0, 0]);
                    }
                });
                out.extend([0; 4]);
                out.extend(b"\x02ab\0");
                for (key, data) in &sample.blocks {
                    out.extend(b"8BIM");
                    out.extend(*key);
                    with_length(out, |out| out.extend(data));
                }
            });
        }
        [heads, data].concat()
    }

    fn section(samples: &[Sample]) -> Vec<u8> {
        let mut out = Vec::new();
        with_length(&mut out, |out| out.extend(info(samples, 0)));
        out
    }

    const FRAME: Frame = Frame {
        size: (40, 30),
        large: false,
        grey: false,
        depth: 8,
    };

    fn at(stack: &Stack, x: u32, y: u32) -> [u8; 4] {
        stack.flat().get_pixel(x, y).0
    }

    const WHOLE: [i32; 4] = [0, 0, 40, 30];
    const BLUE: [u8; 4] = [0, 0, 250, 255];

    #[test]
    fn groups_masks_and_clipping_become_alpha() {
        let masked = Sample {
            mask: Some(([5, 5, 10, 10], 0)),
            ..sample([2, 2, 20, 20], RED.0)
        };
        let clipped = Sample {
            clipped: true,
            ..sample(WHOLE, [0, 180, 0, 255])
        };
        let mut folder = divider(1);
        folder.opacity = 128;
        let base = sample([25, 5, 30, 10], RED.0);
        let samples = [
            sample(WHOLE, BLUE),
            divider(3),
            masked,
            folder,
            base,
            clipped,
        ];
        let (stack, whole) = read(&section(&samples), FRAME).unwrap();
        assert!(!whole, "the group and the masks are gone");
        assert_eq!(stack.layers().len(), 4);
        assert_eq!(at(&stack, 3, 3), BLUE, "the mask hides it");
        assert_eq!(at(&stack, 7, 7), [100, 0, 125, 255], "half by its group");
        assert_eq!(at(&stack, 27, 7), [0, 180, 0, 255], "over its base");
        assert_eq!(at(&stack, 35, 7), BLUE, "and nowhere else");
        assert_eq!(stack.layers()[0].look.name, "ab");
    }

    #[test]
    fn what_the_file_says_beyond_pixels_is_noticed() {
        let alone = |sample: Sample| read(&section(&[sample]), FRAME).unwrap().1;
        assert!(alone(sample(WHOLE, BLUE)));
        let rich = |key| Sample {
            blocks: vec![(key, vec![0; 4])],
            ..sample(WHOLE, BLUE)
        };
        assert!(!alone(rich(b"TySh")) && alone(rich(b"lyid")));
        assert!(!alone(Sample {
            key: b"diss",
            ..sample(WHOLE, BLUE)
        }));
        // A mask switched off, one that moves with its layer, and the opacity
        // of the pixels alone.
        let off = Sample {
            mask: Some(([0, 0, 1, 1], 2)),
            ..sample(WHOLE, BLUE)
        };
        assert!(alone(off));
        let moved = Sample {
            mask: Some(([0, 0, 5, 5], 1)),
            blocks: vec![(b"iOpa", vec![51, 0, 0, 0])],
            ..sample([10, 10, 20, 20], BLUE)
        };
        let (stack, _) = read(&section(&[moved]), FRAME).unwrap();
        assert_eq!((at(&stack, 12, 12)[3], at(&stack, 17, 17)[3]), (51, 0));
    }

    #[test]
    fn deep_and_grey_layers_are_read_from_their_own_places() {
        let grey = Sample {
            planes: vec![(0, 77)],
            ..sample([-5, -5, 10, 10], RED.0)
        };
        let frame = Frame {
            grey: true,
            depth: 16,
            ..FRAME
        };
        let mut section = vec![0; 4];
        with_length(&mut section, |out| out.extend([0; 6]));
        section.extend(b"8BIMPatt");
        with_length(&mut section, |out| out.extend([1, 2, 3]));
        section.push(0);
        section.extend(b"8BIMLr16");
        with_length(&mut section, |out| out.extend(info(&[grey], 3)));
        section.extend([0; 3]);
        let (stack, whole) = read(&section, frame).unwrap();
        assert!(whole);
        assert_eq!(at(&stack, 9, 9), [77, 77, 77, 255]);
        assert_eq!(at(&stack, 10, 9), [0; 4]);
        let mut line = [10, 5, 255];
        add_up(&mut line, 1);
        assert_eq!(line, [10, 15, 14]);
    }

    #[test]
    fn layers_that_look_otherwise_are_left_to_the_finished_picture() {
        let photo = Arc::new(coordinates(60, 50));
        let mut stack = Stack::of(photo, false);
        stack.splice(1, 0, vec![square("Sky", (60, 50), (5, 5), RED)], 1);
        let file = write(&stack, &Details::default());
        // As if an adjustment layer had changed the finished picture.
        let mut other = stack.flat().as_ref().clone();
        image::imageops::invert(&mut other);
        assert!(!looks_like(&stack, &other));
        assert!(!looks_like(&stack, &RgbaImage::new(3, 3)));
        let changed = write(
            &Stack::of(Arc::new(other.clone()), false),
            &Details::default(),
        );
        let finished = |file: &[u8]| {
            let layers = layers_end(file);
            file[layers..].to_vec()
        };
        let end = layers_end(&file);
        let mixed = [&file[..end], &finished(&changed)].concat();
        let read = decode(&mixed, 1 << 20).unwrap();
        assert!(read.layers.is_none() && read.simplified);
        assert_eq!(read.pixels, other);

        // Saved without a finished picture: the layers are all there is.
        let at = file
            .windows(6)
            .position(|part| part == [0x38, 0x42, 0x49, 0x4D, 0x04, 0x21])
            .unwrap();
        let mut bare = mixed.clone();
        bare[at + 6 + 2 + 4 + 4] = 0;
        let read = decode(&bare, 1 << 20).unwrap();
        assert!(read.layers.is_some() && read.pixels == *stack.flat());
    }

    /// Where the section of the layers ends in a file of ours.
    fn layers_end(file: &[u8]) -> usize {
        let long = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        // Behind the head, no palette and the resources.
        let layers = 34 + long(30);
        layers + 4 + long(layers)
    }

    #[test]
    fn a_broken_file_is_refused_and_never_stops_the_program() {
        let samples = [sample(WHOLE, BLUE), sample([2, 2, 9, 9], RED.0)];
        let good = section(&samples);
        for length in 0..good.len() {
            let _ = read(&good[..length], FRAME);
        }
        for at in 0..good.len().min(600) {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = read(&bad, FRAME);
            }
        }
        assert!(read(&section(&[]), FRAME).is_none());
        let huge = Sample {
            planes: Vec::new(),
            ..sample([0, 0, 30_000, 30_000], RED.0)
        };
        let large = Frame {
            size: (30_000, 30_000),
            ..FRAME
        };
        assert!(read(&section(&[huge]), large).is_none(), "too much memory");
    }

    #[test]
    fn a_layer_far_larger_than_the_picture_is_refused_before_it_is_read() {
        // 40 by 100 million pixels with no transparency of their own: read
        // whole, the opaque alpha alone would take 4 GB.
        let mut info = 1u16.to_be_bytes().to_vec();
        for side in [0, 0, 100_000_000, 40i32] {
            info.extend(side.to_be_bytes());
        }
        info.extend(3u16.to_be_bytes());
        for id in [0i16, 1, 2] {
            info.extend(id.to_be_bytes());
            info.extend(2u32.to_be_bytes());
        }
        info.extend(b"8BIMnorm");
        info.extend([255, 0, 0, 0]);
        info.extend(12u32.to_be_bytes());
        info.extend([0; 12]);
        info.extend([0; 6]);
        let mut section = Vec::new();
        with_length(&mut section, |out| out.extend(info));
        assert!(read(&section, FRAME).is_none());
    }
}
