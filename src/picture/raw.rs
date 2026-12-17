//! The raw files of cameras through LibRaw (spec 9.1, D4): for viewing. The
//! picture the camera itself made and put into the file is the one its owner
//! knows; only where it is small LibRaw makes one from the sensor's data.

use super::details::Details;
use super::native::{self, functions};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, RgbaImage};
use std::ffi::{c_int, c_uint, c_void};
use std::io::Cursor;
use std::sync::LazyLock;

/// The head of `libraw_processed_image_t`; the data follows it.
#[repr(C)]
struct Processed {
    kind: c_int,
    height: u16,
    width: u16,
    colors: u16,
    bits: u16,
    data_size: c_uint,
    data: [u8; 1],
}

type Raw = *mut c_void;

functions! {
    LibRaw {
        init: "libraw_init" fn(c_uint) -> Raw,
        close: "libraw_close" fn(Raw),
        open: "libraw_open_buffer" fn(Raw, *const c_void, usize) -> c_int,
        unpack: "libraw_unpack" fn(Raw) -> c_int,
        unpack_thumb: "libraw_unpack_thumb" fn(Raw) -> c_int,
        process: "libraw_dcraw_process" fn(Raw) -> c_int,
        image: "libraw_dcraw_make_mem_image" fn(Raw, *mut c_int) -> *mut Processed,
        thumb: "libraw_dcraw_make_mem_thumb" fn(Raw, *mut c_int) -> *mut Processed,
        free: "libraw_dcraw_clear_mem" fn(*mut Processed),
        width: "libraw_get_iwidth" fn(Raw) -> c_int,
        height: "libraw_get_iheight" fn(Raw) -> c_int,
        camera_balance: "libraw_get_cam_mul" fn(Raw, c_int) -> f32,
        set_balance: "libraw_set_user_mul" fn(Raw, c_int, f32),
        set_bits: "libraw_set_output_bps" fn(Raw, c_int),
        set_colour: "libraw_set_output_color" fn(Raw, c_int),
    }
}

static RAW: LazyLock<Option<LibRaw>> = LazyLock::new(|| {
    let library = if cfg!(windows) {
        native::open("raw", "libraw")
    } else {
        native::open("raw", "libraw_r")
    };
    LibRaw::load(library?)
});

const JPEG: c_int = 1;
const BITMAP: c_int = 2;

/// The camera's own picture is taken when it is at least this large, against
/// the sensor.
const LARGE_ENOUGH: f64 = 0.7;

pub fn is_available() -> bool {
    RAW.is_some()
}

pub fn decode(file: &[u8], most: u64) -> Option<(RgbaImage, Details)> {
    let raw = RAW.as_ref()?;
    // SAFETY: the calls follow libraw.h in its order; the file outlives the
    // processor, which is closed once.
    unsafe {
        let processor = (raw.init)(0);
        if processor.is_null() {
            return None;
        }
        let made = ((raw.open)(processor, file.as_ptr().cast(), file.len()) == 0)
            .then(|| raw.picture(processor, file, most))
            .flatten();
        (raw.close)(processor);
        made
    }
}

impl LibRaw {
    /// # Safety
    /// `processor` is live and has a file open.
    unsafe fn picture(
        &self,
        processor: Raw,
        file: &[u8],
        most: u64,
    ) -> Option<(RgbaImage, Details)> {
        unsafe {
            let side = |side: c_int| f64::from(side.max(1));
            let (width, height) = (
                side((self.width)(processor)),
                side((self.height)(processor)),
            );
            if width * height > most as f64 {
                return None;
            }
            let mut details = Details::read(file);
            let mut small = None;
            if (self.unpack_thumb)(processor) == 0 {
                let mut error = 0;
                let thumb = (self.thumb)(processor, &mut error);
                if let Some((own, block)) = self.taken(thumb) {
                    if details.exif.is_none() {
                        details = block;
                    }
                    let long = f64::from(own.width().max(own.height()));
                    if long >= width.max(height) * LARGE_ENOUGH {
                        return Some((own, details));
                    }
                    small = Some(own);
                }
            }
            for channel in 0..4 {
                let part = (self.camera_balance)(processor, channel);
                (self.set_balance)(processor, channel, part);
            }
            (self.set_bits)(processor, 8);
            (self.set_colour)(processor, 1);
            let mut error = 0;
            let processed = (self.unpack)(processor) == 0 && (self.process)(processor) == 0;
            let made = processed
                .then(|| self.taken((self.image)(processor, &mut error)))
                .flatten()
                .map(|(pixels, _)| pixels);
            Some((made.or(small)?, details))
        }
    }

    /// Copy a picture out of LibRaw's memory and let that go.
    ///
    /// # Safety
    /// `from` is null or came from LibRaw and wasn't freed.
    unsafe fn taken(&self, from: *mut Processed) -> Option<(RgbaImage, Details)> {
        unsafe {
            let head = from.as_ref()?;
            let start = std::ptr::addr_of!((*from).data).cast::<u8>();
            let data = std::slice::from_raw_parts(start, head.data_size as usize);
            let made = match head.kind {
                JPEG => upright(data).map(|pixels| (pixels, Details::read(data))),
                BITMAP if head.bits == 8 && head.colors == 3 => {
                    RgbImage::from_raw(u32::from(head.width), u32::from(head.height), data.to_vec())
                        .map(|rgb| (DynamicImage::from(rgb).into_rgba8(), Details::default()))
                }
                _ => None,
            };
            (self.free)(from);
            made
        }
    }
}

fn upright(jpeg: &[u8]) -> Option<RgbaImage> {
    let reader = ImageReader::new(Cursor::new(jpeg))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_no_raw_is_refused() {
        assert!(decode(b"II*\0\x08\0\0\0\0\0\0\0\0\0", 1_000_000).is_none());
        assert!(decode(b"nonsense", 1_000_000).is_none());
        assert!(upright(b"nonsense").is_none());
    }

    /// A DNG as small as one can be: a grey-green sensor of 64x48 in the
    /// usual pattern.
    #[test]
    fn a_dng_is_made_from_its_sensor_data() {
        if !is_available() {
            return;
        }
        let file = crate::testing::dng(64, 48);
        let (pixels, details) = decode(&file, 1_000_000).unwrap();
        assert_eq!(pixels.dimensions(), (64, 48));
        let [r, g, b, a] = pixels.get_pixel(30, 20).0;
        assert!(a == 255 && g > 20, "{r} {g} {b}");
        assert!(details.exif.is_some());
        assert!(decode(&file, 100).is_none(), "too large");
    }
}
