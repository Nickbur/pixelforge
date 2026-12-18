//! Numbers about the picture: the histogram (spec VW-08) and the colour under
//! the pointer (spec VW-09).

use image::{Rgba, RgbaImage};
use std::ops::RangeInclusive;

/// How many pixels have each value, per channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    pub red: [u32; 256],
    pub green: [u32; 256],
    pub blue: [u32; 256],
}

/// Enough pixels for the shape of the curve; a 200 megapixel picture is
/// sampled, not read whole.
const SAMPLES: usize = 2_000_000;

impl Histogram {
    pub fn channels(&self) -> [&[u32; 256]; 3] {
        [&self.red, &self.green, &self.blue]
    }

    pub fn of(pixels: &RgbaImage) -> Histogram {
        let mut histogram = Histogram {
            red: [0; 256],
            green: [0; 256],
            blue: [0; 256],
        };
        let step = (pixels.as_raw().len() / 4 / SAMPLES).max(1);
        for pixel in pixels.pixels().step_by(step) {
            // A fully clear pixel has no colour to count.
            if pixel.0[3] > 0 {
                histogram.red[pixel.0[0] as usize] += 1;
                histogram.green[pixel.0[1] as usize] += 1;
                histogram.blue[pixel.0[2] as usize] += 1;
            }
        }
        histogram
    }

    /// The channel's values squeezed into `bars` columns from 0 to 1. The
    /// square root lifts the thin parts, so a spike doesn't flatten the rest.
    pub fn bars(channel: &[u32; 256], bars: usize) -> Vec<f32> {
        let width = 256usize.div_ceil(bars);
        let sums: Vec<f32> = channel
            .chunks(width)
            .map(|values| (values.iter().sum::<u32>() as f32).sqrt())
            .collect();
        let highest = sums.iter().copied().fold(0., f32::max);
        sums.iter()
            .map(|sum| if highest > 0. { sum / highest } else { 0. })
            .collect()
    }
}

/// The middle of a channel in two ways: the mean, and the value half of the
/// pixels don't reach. `None` when every pixel is clear.
pub fn middle(channel: &[u32; 256]) -> Option<(f64, usize)> {
    let total: u64 = channel.iter().map(|count| u64::from(*count)).sum();
    let sum: f64 = (0..)
        .zip(channel)
        .map(|(value, n)| f64::from(value) * f64::from(*n))
        .sum();
    let mut seen = 0;
    let median = channel.iter().position(|count| {
        seen += u64::from(*count);
        seen * 2 > total
    })?;
    Some((sum / total as f64, median))
}

/// The part of the pixels whose value lies in `values`, in percent.
pub fn share(channel: &[u32; 256], values: RangeInclusive<usize>) -> f64 {
    let count = |part: &[u32]| part.iter().map(|n| f64::from(*n)).sum::<f64>();
    let total = count(channel);
    if total == 0. {
        return 0.;
    }
    100. * count(&channel[values]) / total
}

/// How far two pictures of one size differ at every pixel (spec VW-04): black
/// where they agree.
pub fn difference(a: &RgbaImage, b: &RgbaImage) -> RgbaImage {
    RgbaImage::from_fn(a.width(), a.height(), |x, y| {
        let (a, b) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
        Rgba([
            a[0].abs_diff(b[0]),
            a[1].abs_diff(b[1]),
            a[2].abs_diff(b[2]),
            255,
        ])
    })
}

/// "#9DB7C4".
pub fn hex(colour: Rgba<u8>) -> String {
    let [r, g, b, _] = colour.0;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Hue in degrees, saturation and value in percent.
pub fn hsv(colour: Rgba<u8>) -> (f32, f32, f32) {
    let [r, g, b, _] = colour.0.map(|channel| f32::from(channel) / 255.);
    let high = r.max(g).max(b);
    let range = high - r.min(g).min(b);
    let hue = if range == 0. {
        0.
    } else if high == r {
        60. * ((g - b) / range).rem_euclid(6.)
    } else if high == g {
        60. * ((b - r) / range + 2.)
    } else {
        60. * ((r - g) / range + 4.)
    };
    let saturation = if high == 0. { 0. } else { range / high };
    (hue, saturation * 100., high * 100.)
}

pub fn from_hsv(hue: f32, saturation: f32, value: f32) -> Rgba<u8> {
    let (s, v) = (saturation / 100., value / 100.);
    let channel = |offset: f32| {
        let k = (offset + hue / 60.).rem_euclid(6.);
        let level = v - v * s * k.min(4. - k).clamp(0., 1.);
        (level * 255.).round() as u8
    };
    Rgba([channel(5.), channel(3.), channel(1.), 255])
}

/// A colour typed as "#9DB7C4", "9db7c4" or "#9bc".
pub fn parse_hex(text: &str) -> Option<Rgba<u8>> {
    let digits = text.trim().trim_start_matches('#');
    let whole: String = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.to_string(),
        _ => return None,
    };
    let value = u32::from_str_radix(&whole, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some(Rgba([r, g, b, 255]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_histogram_counts_visible_pixels() {
        let mut picture = RgbaImage::from_pixel(10, 1, Rgba([200, 10, 0, 255]));
        picture.put_pixel(0, 0, Rgba([50, 50, 50, 0]));
        let histogram = Histogram::of(&picture);
        assert_eq!(histogram.red[200], 9);
        assert_eq!(histogram.red[50], 0, "a clear pixel has no colour");
        let bars = Histogram::bars(&histogram.red, 64);
        assert_eq!((bars.len(), bars[50], bars[0]), (64, 1., 0.));
        assert_eq!(Histogram::bars(&[0; 256], 4), [0.; 4]);
    }

    #[test]
    fn a_channel_has_a_middle_and_shares() {
        let mut channel = [0; 256];
        (channel[10], channel[20], channel[250]) = (2, 5, 1);
        let (mean, median) = middle(&channel).unwrap();
        assert_eq!((mean, median), (46.25, 20));
        assert_eq!(share(&channel, 8..=11), 25.);
        assert_eq!(share(&channel, 0..=255), 100.);
        assert_eq!((middle(&[0; 256]), share(&[0; 256], 0..=9)), (None, 0.));
    }

    #[test]
    fn equal_pictures_have_a_black_difference() {
        let a = RgbaImage::from_pixel(2, 1, Rgba([10, 200, 0, 255]));
        let mut b = a.clone();
        b.put_pixel(1, 0, Rgba([40, 100, 0, 255]));
        let difference = difference(&a, &b);
        assert_eq!(difference.get_pixel(0, 0).0, [0, 0, 0, 255]);
        assert_eq!(difference.get_pixel(1, 0).0, [30, 100, 0, 255]);
    }

    #[test]
    fn colours_convert_both_ways() {
        for (rgb, expected) in [
            ([255, 0, 0], (0., 100., 100.)),
            ([0, 255, 0], (120., 100., 100.)),
            ([0, 0, 255], (240., 100., 100.)),
            ([128, 128, 128], (0., 0., 50.)),
            ([0, 0, 0], (0., 0., 0.)),
        ] {
            let colour = Rgba([rgb[0], rgb[1], rgb[2], 255]);
            let (h, s, v) = hsv(colour);
            assert_eq!((h.round(), s.round(), v.round()), expected);
            assert_eq!(from_hsv(h, s, v), colour);
        }
        let amber = Rgba([0xF2, 0xA9, 0x3B, 255]);
        let (h, s, v) = hsv(amber);
        assert_eq!(from_hsv(h, s, v), amber);
    }

    #[test]
    fn hex_colours_are_written_and_read() {
        assert_eq!(hex(Rgba([157, 183, 196, 255])), "#9DB7C4");
        assert_eq!(parse_hex("9db7c4"), Some(Rgba([157, 183, 196, 255])));
        assert_eq!(parse_hex(" #fa0 "), Some(Rgba([255, 170, 0, 255])));
        for wrong in ["", "#12", "#GGGGGG", "amber"] {
            assert_eq!(parse_hex(wrong), None, "{wrong}");
        }
    }
}
