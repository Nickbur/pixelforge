//! JPEG XL (spec 9): jxl-oxide reads it, libjxl writes it.

use super::details::Details;
use super::native::{self, functions};
use crate::engine::job::{Cancelled, Job};
use image::RgbaImage;
use std::ffi::{c_int, c_void};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

/// `JxlBasicInfo` of libjxl's codestream_header.h.
#[repr(C)]
struct BasicInfo {
    have_container: c_int,
    xsize: u32,
    ysize: u32,
    bits_per_sample: u32,
    exponent_bits_per_sample: u32,
    intensity_target: f32,
    min_nits: f32,
    relative_to_max_display: c_int,
    linear_below: f32,
    uses_original_profile: c_int,
    have_preview: c_int,
    have_animation: c_int,
    orientation: c_int,
    num_color_channels: u32,
    num_extra_channels: u32,
    alpha_bits: u32,
    alpha_exponent_bits: u32,
    alpha_premultiplied: c_int,
    preview: [u32; 2],
    animation: [u32; 4],
    intrinsic: [u32; 2],
    padding: [u8; 100],
}

#[repr(C)]
struct PixelFormat {
    num_channels: u32,
    data_type: c_int,
    endianness: c_int,
    align: usize,
}

/// `JxlColorEncoding` of libjxl's color_encoding.h.
#[repr(C)]
struct ColorEncoding {
    color_space: c_int,
    white_point: c_int,
    white_point_xy: [f64; 2],
    primaries: c_int,
    primaries_red_xy: [f64; 2],
    primaries_green_xy: [f64; 2],
    primaries_blue_xy: [f64; 2],
    transfer_function: c_int,
    gamma: f64,
    rendering_intent: c_int,
}

type Encoder = *mut c_void;
type Runner = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    unsafe extern "C" fn(*mut c_void, usize) -> c_int,
    unsafe extern "C" fn(*mut c_void, u32, usize),
    u32,
    u32,
) -> c_int;

functions! {
    Jxl {
        create: "JxlEncoderCreate" fn(*const c_void) -> Encoder,
        destroy: "JxlEncoderDestroy" fn(Encoder),
        set_runner: "JxlEncoderSetParallelRunner" fn(Encoder, Runner, *mut c_void) -> c_int,
        init_info: "JxlEncoderInitBasicInfo" fn(*mut BasicInfo),
        set_info: "JxlEncoderSetBasicInfo" fn(Encoder, *const BasicInfo) -> c_int,
        srgb: "JxlColorEncodingSetToSRGB" fn(*mut ColorEncoding, c_int),
        set_colour: "JxlEncoderSetColorEncoding" fn(Encoder, *const ColorEncoding) -> c_int,
        settings: "JxlEncoderFrameSettingsCreate" fn(Encoder, *const c_void) -> *mut c_void,
        set_option: "JxlEncoderFrameSettingsSetOption" fn(*mut c_void, c_int, i64) -> c_int,
        set_lossless: "JxlEncoderSetFrameLossless" fn(*mut c_void, c_int) -> c_int,
        set_distance: "JxlEncoderSetFrameDistance" fn(*mut c_void, f32) -> c_int,
        distance: "JxlEncoderDistanceFromQuality" fn(f32) -> f32,
        add_frame: "JxlEncoderAddImageFrame" fn(*mut c_void, *const PixelFormat, *const c_void, usize) -> c_int,
        close: "JxlEncoderCloseInput" fn(Encoder),
        process: "JxlEncoderProcessOutput" fn(Encoder, *mut *mut u8, *mut usize) -> c_int,
    }
}

static JXL: LazyLock<Option<Jxl>> = LazyLock::new(|| {
    Jxl::load(native::open(
        "jxl",
        if cfg!(windows) { "jxl" } else { "libjxl" },
    )?)
});

pub fn is_available() -> bool {
    JXL.is_some()
}

/// Run libjxl's parts on the program's own threads.
unsafe extern "C" fn run(
    _: *mut c_void,
    data: *mut c_void,
    init: unsafe extern "C" fn(*mut c_void, usize) -> c_int,
    work: unsafe extern "C" fn(*mut c_void, u32, usize),
    start: u32,
    end: u32,
) -> c_int {
    use rayon::prelude::*;
    let threads = rayon::current_num_threads() + 1;
    // SAFETY: the data is libjxl's own, handed back to its functions as its
    // header asks: `init` once, then `work` for every index with the number of
    // the thread it runs on.
    unsafe {
        let failed = init(data, threads);
        if failed != 0 {
            return failed;
        }
    }
    let address = data as usize;
    (start..end).into_par_iter().for_each(|index| {
        let thread = rayon::current_thread_index().map_or(0, |index| index + 1);
        // SAFETY: as above.
        unsafe { work(address as *mut c_void, index, thread) };
    });
    0
}

/// What a JPEG XL file holds.
pub struct Read {
    /// The frames with how long an animation holds each.
    pub frames: Vec<(RgbaImage, Duration)>,
    pub has_alpha: bool,
    pub details: Details,
    /// More than 8 bits a channel, which the frames keep only 8 of.
    pub deep: bool,
}

/// Read a file with jxl-oxide; `most` is the largest number of pixels to
/// accept.
pub fn decode(file: &[u8], most: u64) -> Option<Read> {
    let image = jxl_oxide::JxlImage::builder()
        .read(file)
        .inspect_err(|e| log::warn!("cannot read the JPEG XL file: {e}"))
        .ok()?;
    if u64::from(image.width()) * u64::from(image.height()) > most {
        return None;
    }
    let format = image.pixel_format();
    let (grey, has_alpha) = (format.is_grayscale(), format.has_alpha());
    let tick = image
        .image_header()
        .metadata
        .animation
        .as_ref()
        .map_or(0., |animation| {
            f64::from(animation.tps_denominator) / f64::from(animation.tps_numerator.max(1))
        });
    let mut frames = Vec::new();
    let mut bytes = 0;
    for index in 0..image.num_loaded_keyframes() {
        if bytes > super::decode::MAX_ANIMATION_BYTES {
            log::warn!("the animation is cut to {} frames", frames.len());
            break;
        }
        let render = image
            .render_frame(index)
            .inspect_err(|e| log::warn!("cannot draw the JPEG XL file: {e}"))
            .ok()?;
        let mut stream = render.stream();
        let (width, height) = (stream.width(), stream.height());
        let channels = stream.channels() as usize;
        let mut data = vec![0u8; width as usize * height as usize * channels];
        stream.write_to_buffer(&mut data);
        let pixels = data
            .chunks_exact(channels)
            .flat_map(|pixel| match (grey, has_alpha) {
                (true, false) => [pixel[0], pixel[0], pixel[0], 255],
                (true, true) => [pixel[0], pixel[0], pixel[0], pixel[channels - 1]],
                (false, false) => [pixel[0], pixel[1], pixel[2], 255],
                (false, true) => [pixel[0], pixel[1], pixel[2], pixel[channels - 1]],
            })
            .collect();
        let held = Duration::from_secs_f64(f64::from(render.duration()) * tick);
        bytes += width as usize * height as usize * 4;
        frames.push((RgbaImage::from_raw(width, height, pixels)?, held));
    }
    let boxes = image.aux_boxes();
    let exif = match boxes.first_exif() {
        Ok(jxl_oxide::AuxBoxData::Data(block)) => Some(block.payload().to_vec()),
        _ => None,
    };
    let xmp = match boxes.first_xml() {
        jxl_oxide::AuxBoxData::Data(packet) => Some(packet.to_vec()),
        _ => None,
    };
    let details = Details {
        exif,
        xmp,
        icc: Some(Arc::new(image.rendered_icc())),
        ..Details::default()
    };
    let deep = image.image_header().metadata.bit_depth.bits_per_sample() > 8;
    (!frames.is_empty()).then_some(Read {
        frames,
        has_alpha,
        details,
        deep,
    })
}

const EFFORT: c_int = 0;
const MORE_OUTPUT: c_int = 2;

/// `None` when libjxl is missing or refuses the picture.
pub fn encode(
    pixels: &RgbaImage,
    lossless: bool,
    quality: f32,
    effort: i64,
    job: &Job,
) -> Result<Option<Vec<u8>>, Cancelled> {
    let Some(jxl) = JXL.as_ref() else {
        return Ok(None);
    };
    let opaque = pixels.as_raw().chunks(4).all(|pixel| pixel[3] == 255);
    let channels = if opaque { 3 } else { 4 };
    let data: Vec<u8> = if opaque {
        let pairs = pixels.as_raw().as_chunks::<4>().0.iter();
        pairs.flat_map(|[r, g, b, _]| [*r, *g, *b]).collect()
    } else {
        pixels.as_raw().clone()
    };
    // SAFETY: the calls follow the order of libjxl's encode.h; every pointer
    // outlives the call it is given to, and the encoder is destroyed once.
    unsafe {
        let encoder = (jxl.create)(std::ptr::null());
        if encoder.is_null() {
            return Ok(None);
        }
        let work = || -> Result<Option<Vec<u8>>, Cancelled> {
            let mut info = std::mem::zeroed::<BasicInfo>();
            (jxl.init_info)(&mut info);
            info.xsize = pixels.width();
            info.ysize = pixels.height();
            info.bits_per_sample = 8;
            info.num_color_channels = 3;
            if !opaque {
                info.num_extra_channels = 1;
                info.alpha_bits = 8;
            }
            info.uses_original_profile = c_int::from(lossless);
            let mut colour = std::mem::zeroed::<ColorEncoding>();
            (jxl.srgb)(&mut colour, 0);
            let ready = (jxl.set_runner)(encoder, run, std::ptr::null_mut()) == 0
                && (jxl.set_info)(encoder, &info) == 0
                && (jxl.set_colour)(encoder, &colour) == 0;
            if !ready {
                return Ok(None);
            }
            let settings = (jxl.settings)(encoder, std::ptr::null());
            let set = (jxl.set_option)(settings, EFFORT, effort) == 0
                && if lossless {
                    (jxl.set_lossless)(settings, 1) == 0
                } else {
                    (jxl.set_distance)(settings, (jxl.distance)(quality)) == 0
                };
            let format = PixelFormat {
                num_channels: channels,
                data_type: 2,
                endianness: 0,
                align: 0,
            };
            let added = (jxl.add_frame)(settings, &format, data.as_ptr().cast(), data.len()) == 0;
            if !set || !added {
                return Ok(None);
            }
            (jxl.close)(encoder);
            let mut out = Vec::new();
            let mut part = vec![0u8; 1 << 20];
            loop {
                job.check()?;
                let mut next = part.as_mut_ptr();
                let mut left = part.len();
                let state = (jxl.process)(encoder, &mut next, &mut left);
                out.extend_from_slice(&part[..part.len() - left]);
                match state {
                    0 => return Ok(Some(out)),
                    MORE_OUTPUT => {}
                    _ => return Ok(None),
                }
            }
        };
        let made = work();
        (jxl.destroy)(encoder);
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_structs_are_as_long_as_the_library_s() {
        assert_eq!(size_of::<BasicInfo>(), 204);
        assert_eq!(size_of::<PixelFormat>(), 24);
        assert_eq!(size_of::<ColorEncoding>(), 104);
    }
}
