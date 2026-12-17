//! HEIC and AVIF through libheif (spec 9.1), which reads them with libde265
//! and dav1d.

use super::details::Details;
use super::native::{self, functions};
use image::RgbaImage;
use std::ffi::{c_char, c_int, c_void};
use std::sync::{Arc, LazyLock};

/// `heif_error`, returned by value.
#[repr(C)]
struct Outcome {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

/// The head of `heif_color_profile_nclx`: the rest is of no use here.
#[repr(C)]
struct Nclx {
    version: u8,
    primaries: c_int,
    transfer: c_int,
    matrix: c_int,
}

type Context = *mut c_void;
type Handle = *mut c_void;
type Image = *mut c_void;

functions! {
    Heif {
        context: "heif_context_alloc" fn() -> Context,
        free_context: "heif_context_free" fn(Context),
        read: "heif_context_read_from_memory_without_copy" fn(Context, *const c_void, usize, *const c_void) -> Outcome,
        primary: "heif_context_get_primary_image_handle" fn(Context, *mut Handle) -> Outcome,
        free_handle: "heif_image_handle_release" fn(Handle),
        has_alpha: "heif_image_handle_has_alpha_channel" fn(Handle) -> c_int,
        is_premultiplied: "heif_image_handle_is_premultiplied_alpha" fn(Handle) -> c_int,
        width: "heif_image_handle_get_width" fn(Handle) -> c_int,
        height: "heif_image_handle_get_height" fn(Handle) -> c_int,
        icc_size: "heif_image_handle_get_raw_color_profile_size" fn(Handle) -> usize,
        icc: "heif_image_handle_get_raw_color_profile" fn(Handle, *mut c_void) -> Outcome,
        nclx: "heif_image_handle_get_nclx_color_profile" fn(Handle, *mut *mut Nclx) -> Outcome,
        free_nclx: "heif_nclx_color_profile_free" fn(*mut Nclx),
        block_count: "heif_image_handle_get_number_of_metadata_blocks" fn(Handle, *const c_char) -> c_int,
        block_ids: "heif_image_handle_get_list_of_metadata_block_IDs" fn(Handle, *const c_char, *mut u32, c_int) -> c_int,
        block_size: "heif_image_handle_get_metadata_size" fn(Handle, u32) -> usize,
        block: "heif_image_handle_get_metadata" fn(Handle, u32, *mut c_void) -> Outcome,
        decode: "heif_decode_image" fn(Handle, *mut Image, c_int, c_int, *const c_void) -> Outcome,
        free_image: "heif_image_release" fn(Image),
        image_width: "heif_image_get_primary_width" fn(Image) -> c_int,
        image_height: "heif_image_get_primary_height" fn(Image) -> c_int,
        plane: "heif_image_get_plane_readonly" fn(Image, c_int, *mut c_int) -> *const u8,
    }
}

static HEIF: LazyLock<Option<Heif>> = LazyLock::new(|| {
    Heif::load(native::open(
        "heif",
        if cfg!(windows) { "heif" } else { "libheif" },
    )?)
});

const RGB: c_int = 1;
const INTERLEAVED_RGBA: c_int = 11;
const INTERLEAVED: c_int = 10;

pub fn is_available() -> bool {
    HEIF.is_some()
}

/// The main picture, upright, with its details; `None` for a file libheif
/// can't read. `most` is the largest number of pixels to accept.
pub fn decode(file: &[u8], most: u64) -> Option<(RgbaImage, bool, Details)> {
    let heif = HEIF.as_ref()?;
    // SAFETY: the calls follow libheif's headers; the file outlives the
    // context that reads from it, and all that is made is released once, the
    // context last.
    unsafe {
        let context = (heif.context)();
        let mut handle: Handle = std::ptr::null_mut();
        let opened = (heif.read)(context, file.as_ptr().cast(), file.len(), std::ptr::null()).code
            == 0
            && (heif.primary)(context, &mut handle).code == 0;
        let made = if opened {
            let pixels = u64::from((heif.width)(handle).unsigned_abs())
                * u64::from((heif.height)(handle).unsigned_abs());
            let made = (pixels <= most)
                .then(|| heif.pixels(handle))
                .flatten()
                .map(|(pixels, alpha)| (pixels, alpha, heif.details(handle)));
            (heif.free_handle)(handle);
            made
        } else {
            None
        };
        (heif.free_context)(context);
        made
    }
}

impl Heif {
    /// # Safety
    /// `handle` is a live image handle.
    unsafe fn pixels(&self, handle: Handle) -> Option<(RgbaImage, bool)> {
        unsafe {
            let mut image: Image = std::ptr::null_mut();
            let outcome =
                (self.decode)(handle, &mut image, RGB, INTERLEAVED_RGBA, std::ptr::null());
            if outcome.code != 0 {
                log::warn!("libheif: error {} {}", outcome.code, outcome.subcode);
                return None;
            }
            let (width, height) = (
                (self.image_width)(image).max(0) as usize,
                (self.image_height)(image).max(0) as usize,
            );
            let mut stride = 0;
            let plane = (self.plane)(image, INTERLEAVED, &mut stride);
            let alpha = (self.has_alpha)(handle) != 0;
            let made = (!plane.is_null() && stride as usize >= width * 4).then(|| {
                let mut out = Vec::with_capacity(width * height * 4);
                for row in 0..height {
                    let start = plane.add(row * stride as usize);
                    out.extend_from_slice(std::slice::from_raw_parts(start, width * 4));
                }
                if alpha && (self.is_premultiplied)(handle) != 0 {
                    for pixel in out.as_chunks_mut::<4>().0 {
                        let part = u32::from(pixel[3]).max(1);
                        for value in &mut pixel[..3] {
                            *value = (u32::from(*value) * 255 / part).min(255) as u8;
                        }
                    }
                }
                out
            });
            (self.free_image)(image);
            let pixels = RgbaImage::from_raw(width as u32, height as u32, made?)?;
            Some((pixels, alpha))
        }
    }

    /// # Safety
    /// `handle` is a live image handle.
    unsafe fn details(&self, handle: Handle) -> Details {
        unsafe {
            let block = |kind: *const c_char| -> Vec<Vec<u8>> {
                let count = (self.block_count)(handle, kind).max(0);
                let mut ids = vec![0u32; count as usize];
                (self.block_ids)(handle, kind, ids.as_mut_ptr(), count);
                ids.into_iter()
                    .filter_map(|id| {
                        let mut data = vec![0u8; (self.block_size)(handle, id)];
                        let outcome = (self.block)(handle, id, data.as_mut_ptr().cast());
                        (outcome.code == 0).then_some(data)
                    })
                    .collect()
            };
            // Four bytes say where the EXIF block itself starts.
            let exif = block(c"Exif".as_ptr()).into_iter().find_map(|data| {
                let skip = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
                data.get(4 + skip..).map(<[u8]>::to_vec)
            });
            let xmp = block(c"mime".as_ptr())
                .into_iter()
                .find(|data| data.windows(9).any(|part| part == b"x:xmpmeta"));
            let size = (self.icc_size)(handle);
            let mut icc = vec![0u8; size];
            let has_icc = size > 0 && (self.icc)(handle, icc.as_mut_ptr().cast()).code == 0;
            let icc = if has_icc {
                Some(icc)
            } else {
                self.profile_by_numbers(handle)
            };
            Details {
                exif,
                xmp,
                icc: icc.map(Arc::new),
                ..Details::default()
            }
        }
    }

    /// AVIF files name their colours by numbers instead of a profile.
    ///
    /// # Safety
    /// `handle` is a live image handle.
    unsafe fn profile_by_numbers(&self, handle: Handle) -> Option<Vec<u8>> {
        use moxcms::{
            CicpColorPrimaries, CicpProfile, ColorProfile, MatrixCoefficients,
            TransferCharacteristics,
        };
        unsafe {
            let mut found: *mut Nclx = std::ptr::null_mut();
            if (self.nclx)(handle, &mut found).code != 0 || found.is_null() {
                return None;
            }
            let (primaries, transfer) = ((*found).primaries, (*found).transfer);
            (self.free_nclx)(found);
            // 2 stands for "not said", 1 for the primaries of sRGB.
            if [1, 2].contains(&primaries) && [1, 2, 6, 13].contains(&transfer) {
                return None;
            }
            let numbers = CicpProfile {
                color_primaries: CicpColorPrimaries::try_from(primaries as u8).ok()?,
                transfer_characteristics: TransferCharacteristics::try_from(transfer as u8).ok()?,
                matrix_coefficients: MatrixCoefficients::Identity,
                full_range: true,
            };
            ColorProfile::new_from_cicp(numbers).encode().ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::encode::{Options, Order, make};
    use crate::testing::coordinates;

    #[test]
    fn an_avif_comes_back() {
        if !is_available() {
            return;
        }
        let mut picture = coordinates(64, 48);
        for x in 0..20 {
            for y in 0..48 {
                picture.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
            }
        }
        let order = Order {
            picture: crate::engine::layers::Stack::of(Arc::new(picture), false),
            options: Options::Avif {
                quality: 90,
                speed: 10,
            },
            details: Details::default(),
            profile: None,
            source: None,
        };
        let file = make(&order, &Default::default()).unwrap().bytes;
        let (pixels, alpha, details) = decode(&file, 1_000_000).unwrap();
        assert_eq!(pixels.dimensions(), (64, 48));
        assert!(alpha && pixels.get_pixel(3, 3).0[3] < 10);
        let [r, g, ..] = pixels.get_pixel(50, 30).0;
        assert!(r.abs_diff(50) < 8 && g.abs_diff(30) < 8, "{r} {g}");
        assert!(details.icc.is_none(), "sRGB needs no profile");
        assert!(decode(&file, 10).is_none(), "too large");
        assert!(decode(&file[..60], 1_000_000).is_none());
    }
}
