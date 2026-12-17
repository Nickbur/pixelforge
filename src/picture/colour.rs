//! Colour profiles (spec VW-10). A picture keeps its pixels in the colours of
//! its own profile, so saving it loses nothing; they are turned into the
//! screen's sRGB when they are drawn. Colours picked in the program are sRGB
//! and are turned the other way before they are painted.

use image::{Rgba, RgbaImage};
use moxcms::{
    ColorProfile, DataColorSpace, Layout, ProfileText, TransformExecutor, TransformOptions,
};
use rayon::prelude::*;
use std::sync::Arc;

type Transform = Arc<dyn TransformExecutor<u8> + Send + Sync>;

pub struct Profile {
    to_screen: Transform,
    from_screen: Transform,
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Profile")
    }
}

/// Colours this close to sRGB are drawn as they are.
const SAME: u8 = 1;

/// Pixels handed to a transform at once.
const RUN: usize = 4096 * 4;

fn transform(from: &ColorProfile, to: &ColorProfile) -> Option<Transform> {
    from.create_transform_8bit(Layout::Rgba, to, Layout::Rgba, TransformOptions::default())
        .ok()
}

fn apply(transform: &Transform, pixels: &mut [u8]) {
    pixels.par_chunks_mut(RUN).for_each(|run| {
        let source = run.to_vec();
        if let Err(e) = transform.transform(&source, run) {
            log::warn!("cannot turn colours: {e}");
        }
    });
}

impl Profile {
    /// The profile of an RGB picture; `None` when it is sRGB in all but name,
    /// or can't be read.
    pub fn new(icc: &[u8]) -> Option<Arc<Profile>> {
        let profile = ColorProfile::new_from_slice(icc).ok()?;
        if profile.color_space != DataColorSpace::Rgb {
            return None;
        }
        let screen = ColorProfile::new_srgb();
        let made = Profile {
            to_screen: transform(&profile, &screen)?,
            from_screen: transform(&screen, &profile)?,
        };
        let steps = [0u8, 51, 102, 153, 204, 255];
        let differs = steps.iter().any(|r| {
            steps.iter().any(|g| {
                steps.iter().any(|b| {
                    let colour = Rgba([*r, *g, *b, 255]);
                    let shown = made.shown(colour);
                    colour
                        .0
                        .iter()
                        .zip(shown.0)
                        .any(|(a, b)| a.abs_diff(b) > SAME)
                })
            })
        });
        differs.then(|| Arc::new(made))
    }

    /// Pixels of the picture as sRGB, in place.
    pub fn show(&self, pixels: &mut RgbaImage) {
        apply(&self.to_screen, pixels);
    }

    /// The same for a texture in the renderer's BGRA order.
    pub fn show_texture(&self, pixels: &mut [u8]) {
        pixels.par_chunks_mut(RUN).for_each(|run| {
            for pixel in run.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            let source = run.to_vec();
            if let Err(e) = self.to_screen.transform(&source, run) {
                log::warn!("cannot turn colours: {e}");
            }
            for pixel in run.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        });
    }

    pub fn shown(&self, colour: Rgba<u8>) -> Rgba<u8> {
        let mut pixel = colour.0;
        apply(&self.to_screen, &mut pixel);
        Rgba(pixel)
    }

    /// An sRGB colour as the picture keeps it.
    pub fn kept(&self, colour: Rgba<u8>) -> Rgba<u8> {
        let mut pixel = colour.0;
        apply(&self.from_screen, &mut pixel);
        Rgba(pixel)
    }

    /// sRGB pixels from elsewhere as the picture keeps them.
    pub fn keep(&self, pixels: &mut RgbaImage) {
        apply(&self.from_screen, pixels);
    }
}

/// A grey picture with a profile of its own turned to sRGB for good: its one
/// channel can't keep the profile once it is RGB.
pub fn grey_to_screen(icc: &[u8], pixels: &mut RgbaImage) -> bool {
    let turn = || -> Option<Vec<u8>> {
        let profile = ColorProfile::new_from_slice(icc).ok()?;
        if profile.color_space != DataColorSpace::Gray {
            return None;
        }
        let transform = profile
            .create_transform_8bit(
                Layout::Gray,
                &ColorProfile::new_srgb(),
                Layout::Rgb,
                TransformOptions::default(),
            )
            .ok()?;
        let every: Vec<u8> = (0..=255).collect();
        let mut out = vec![0; 256 * 3];
        transform.transform(&every, &mut out).ok()?;
        Some(out)
    };
    let Some(table) = turn() else {
        return false;
    };
    pixels.par_chunks_mut(4).for_each(|pixel| {
        let at = usize::from(pixel[0]) * 3;
        pixel[..3].copy_from_slice(&table[at..at + 3]);
    });
    true
}

/// CMYK pixels, 0 for no ink, as sRGB: by their own profile, or by plain
/// arithmetic without one.
pub fn cmyk_to_screen(ink: &[u8], width: u32, height: u32, icc: Option<&[u8]>) -> RgbaImage {
    let mut out = RgbaImage::new(width, height);
    let exact = icc.and_then(|icc| {
        let profile = ColorProfile::new_from_slice(icc).ok()?;
        if profile.color_space != DataColorSpace::Cmyk {
            return None;
        }
        // Four inks go in where RGBA would.
        profile
            .create_transform_8bit(
                Layout::Rgba,
                &ColorProfile::new_srgb(),
                Layout::Rgba,
                TransformOptions::default(),
            )
            .ok()
    });
    out.par_chunks_mut(RUN)
        .zip(ink.par_chunks(RUN))
        .for_each(|(out, ink)| {
            let done = exact
                .as_ref()
                .is_some_and(|transform| transform.transform(ink, out).is_ok());
            for (pixel, ink) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(ink.as_chunks::<4>().0)
            {
                if !done {
                    let [c, m, y, k] = ink.map(|part| 255 - u32::from(part));
                    let channel = |part: u32| ((part * k + 127) / 255) as u8;
                    *pixel = [channel(c), channel(m), channel(y), 255];
                }
                pixel[3] = 255;
            }
        });
    out
}

/// Linear light, as EXR and HDR files keep it, as an sRGB level.
pub fn from_linear(value: f32) -> u8 {
    let value = value.clamp(0., 1.);
    let curved = if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    };
    (curved * 255.).round() as u8
}

/// The profile's own name, for the Info panel.
pub fn name(icc: &[u8]) -> Option<String> {
    let text = match ColorProfile::new_from_slice(icc).ok()?.description? {
        ProfileText::PlainString(text) => text,
        ProfileText::Localizable(texts) => texts.into_iter().next()?.value,
        ProfileText::Description(text) => text.ascii_string,
    };
    let text = text.trim_matches(['\0', ' ']).to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_needs_no_turning() {
        let icc = ColorProfile::new_srgb().encode().unwrap();
        assert!(Profile::new(&icc).is_none());
        assert!(Profile::new(b"nonsense").is_none());
        assert!(name(&icc).unwrap().contains("sRGB"));
    }

    #[test]
    fn a_wide_profile_is_shown_and_kept() {
        let icc = ColorProfile::new_display_p3().encode().unwrap();
        let wide = Profile::new(&icc).unwrap();
        let red = Rgba([200, 60, 40, 255]);
        let shown = wide.shown(red);
        assert!(shown.0[0] > 205, "a P3 red is stronger in sRGB: {shown:?}");
        let back = wide.kept(shown);
        for (a, b) in red.0.iter().zip(back.0) {
            assert!(a.abs_diff(b) <= 2, "{red:?} {back:?}");
        }
        assert_eq!(wide.shown(Rgba([128, 128, 128, 77])).0, [128, 128, 128, 77]);
        let mut texture = [40, 60, 200, 255];
        wide.show_texture(&mut texture);
        assert_eq!(texture, [shown.0[2], shown.0[1], shown.0[0], 255]);
        let mut many = RgbaImage::from_pixel(100, 90, shown);
        wide.keep(&mut many);
        assert_eq!(*many.get_pixel(99, 89), back);
    }

    #[test]
    fn grey_profiles_are_turned_for_good() {
        let icc = ColorProfile::new_gray_with_gamma(1.).encode().unwrap();
        let mut pixels = RgbaImage::from_pixel(2, 2, Rgba([64, 64, 64, 9]));
        assert!(grey_to_screen(&icc, &mut pixels));
        let [r, g, b, a] = pixels.get_pixel(1, 1).0;
        assert!(r > 120 && r == g && g == b && a == 9, "{r}");
        assert!(!grey_to_screen(b"nonsense", &mut pixels));
    }

    #[test]
    fn inks_become_colours() {
        let ink = [0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 0, 128, 0, 128];
        let shown = cmyk_to_screen(&ink, 4, 1, None);
        let pixels: Vec<_> = shown.pixels().map(|pixel| pixel.0).collect();
        assert_eq!(pixels[..3], [[255; 4], [0, 255, 255, 255], [0, 0, 0, 255]]);
        assert_eq!(pixels[3], [127, 63, 127, 255]);
    }

    #[test]
    fn linear_light_is_curved() {
        assert_eq!(
            (from_linear(0.), from_linear(1.), from_linear(9.)),
            (0, 255, 255)
        );
        assert_eq!((from_linear(0.2140), from_linear(0.002)), (127, 7));
    }
}
