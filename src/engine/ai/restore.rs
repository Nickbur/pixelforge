//! Larger, cleaner, coloured (spec AI-07 to AI-09): models that make every
//! pixel anew, a tile at a time.

use super::cutout::fade;
use super::{Model, Tensor, Trouble, planes, run, stretched};
use crate::engine::job::Job;
use image::RgbaImage;
use image::imageops::{FilterType, resize};
use rayon::prelude::*;

/// How much of a tile's side is thrown away: there the model doesn't see enough
/// of what is around.
const MARGIN: u32 = 16;

/// Run a model over a picture in tiles of `side` pixels, each `scale` times
/// larger in the answer and then `shrink` times smaller, square by square, so
/// only the final size is ever kept whole. Transparency isn't a colour; it is
/// scaled by itself.
fn in_tiles(
    pixels: &RgbaImage,
    model: Model,
    side: u32,
    (scale, shrink): (u32, u32),
    job: &Job,
) -> Result<RgbaImage, Trouble> {
    let (width, height) = pixels.dimensions();
    let grown = scale / shrink;
    let step = side - 4 * MARGIN;
    let starts = |length: u32| -> Vec<i64> {
        (0..length.div_ceil(step))
            .map(|index| i64::from(index * step) - i64::from(2 * MARGIN))
            .collect()
    };
    let (columns, rows) = (starts(width), starts(height));
    let count = (columns.len() * rows.len()) as f32;
    let (wide, high) = ((width * grown) as usize, (height * grown) as usize);
    let mut sums = vec![[0f32; 4]; wide * high];
    let mirrored = |at: i64, length: u32| -> u32 {
        let length = i64::from(length);
        let at = if at < 0 { -at } else { at };
        let turned = if at >= length {
            2 * length - 2 - at
        } else {
            at
        };
        turned.clamp(0, length - 1) as u32
    };
    for (index, (top, left)) in rows
        .iter()
        .flat_map(|top| columns.iter().map(move |left| (*top, *left)))
        .enumerate()
    {
        job.step(index as f32 / count)?;
        let tile = RgbaImage::from_fn(side, side, |x, y| {
            *pixels.get_pixel(
                mirrored(left + i64::from(x), width),
                mirrored(top + i64::from(y), height),
            )
        });
        let input = planes(&tile, [0.; 3], [1.; 3]);
        let made = run(model, vec![("image", input.into())], job)?;
        let Tensor { data, .. } = &made[0];
        let big = (side * scale) as usize;
        let inner = MARGIN * scale;
        let used = side * scale - 2 * inner;
        let square = (shrink * shrink) as f32;
        // Where an answer's pixel goes; the places left of and above the
        // picture are mirrored ones.
        let place = |start: i64, at: u32, length: usize| {
            let at = start * i64::from(scale) + i64::from(at + inner);
            (at >= 0)
                .then(|| (at / i64::from(shrink)) as usize)
                .filter(|place| *place < length)
        };
        for y in (0..used).step_by(shrink as usize) {
            let Some(row) = place(top, y, high) else {
                continue;
            };
            for x in (0..used).step_by(shrink as usize) {
                let Some(column) = place(left, x, wide) else {
                    continue;
                };
                let part = fade(x, used, 2 * inner) * fade(y, used, 2 * inner);
                let sum = &mut sums[row * wide + column];
                for (channel, sum) in sum[..3].iter_mut().enumerate() {
                    let plane = &data[channel * big * big..];
                    let mut value = 0.;
                    for down in 0..shrink {
                        let from = (y + inner + down) as usize * big + (x + inner) as usize;
                        value += plane[from..from + shrink as usize].iter().sum::<f32>();
                    }
                    *sum += value / square * part;
                }
                sum[3] += part;
            }
        }
    }
    let mut out = RgbaImage::new(wide as u32, high as u32);
    out.par_chunks_exact_mut(4)
        .zip(&sums)
        .for_each(|(pixel, [r, g, b, weight])| {
            let channel =
                |value: f32| (value / weight.max(1e-6) * 255.).round().clamp(0., 255.) as u8;
            pixel.copy_from_slice(&[channel(*r), channel(*g), channel(*b), 255]);
        });
    drop(sums);
    if pixels.as_raw().par_chunks(4).any(|pixel| pixel[3] < 255) {
        let alpha: Vec<f32> = pixels
            .as_raw()
            .par_chunks(4)
            .map(|pixel| f32::from(pixel[3]))
            .collect();
        let alpha = stretched(&alpha, (width as usize, height as usize), (wide, high));
        out.par_chunks_exact_mut(4)
            .zip(&alpha)
            .for_each(|(pixel, alpha)| pixel[3] = alpha.round() as u8);
    }
    Ok(out)
}

/// The picture twice or four times as large.
pub fn upscaled(
    pixels: &RgbaImage,
    twice: bool,
    drawing: bool,
    job: &Job,
) -> Result<RgbaImage, Trouble> {
    match (twice, drawing) {
        (true, false) => in_tiles(pixels, Model::UpscalePhoto2, 512, (2, 1), job),
        (false, false) => in_tiles(pixels, Model::UpscalePhoto4, 256, (4, 1), job),
        (false, true) => in_tiles(pixels, Model::UpscaleDrawing, 256, (4, 1), job),
        // The drawing model knows four times only: each square of its answer
        // is made half as large again.
        (true, true) => in_tiles(pixels, Model::UpscaleDrawing, 256, (4, 2), job),
    }
}

/// The picture without its noise; `strength` from 0 to 1 is how much of the
/// model's answer is taken.
pub fn denoised(pixels: &RgbaImage, strength: f32, job: &Job) -> Result<RgbaImage, Trouble> {
    let mut clean = in_tiles(pixels, Model::Denoise, 512, (1, 1), job)?;
    clean
        .par_iter_mut()
        .zip(pixels.as_raw())
        .for_each(|(clean, own)| {
            let own = f32::from(*own);
            *clean = (own + (f32::from(*clean) - own) * strength).round() as u8;
        });
    Ok(clean)
}

/// The side of the square the colours are guessed at.
const COLOUR_SIDE: u32 = 512;

/// The picture in colours a model finds likely. Its own light stays to the
/// last pixel: only colour is added.
pub fn colourized(pixels: &RgbaImage, job: &Job) -> Result<RgbaImage, Trouble> {
    let mut grey = resize(pixels, COLOUR_SIDE, COLOUR_SIDE, FilterType::Triangle);
    for pixel in grey.pixels_mut() {
        let level = from_lab([to_lab(pixel.0)[0], 0., 0.]);
        pixel.0[..3].copy_from_slice(&level);
    }
    job.step(0.1)?;
    let input = planes(&grey, [0.; 3], [1.; 3]);
    let made = run(Model::Colorize, vec![("image", input.into())], job)?;
    job.step(0.9)?;
    let side = COLOUR_SIDE as usize;
    let (width, height) = (pixels.width() as usize, pixels.height() as usize);
    let planes: Vec<Vec<f32>> = made[0]
        .data
        .chunks_exact(side * side)
        .map(|plane| stretched(plane, (side, side), (width, height)))
        .collect();
    let mut out = pixels.clone();
    out.par_chunks_exact_mut(4)
        .enumerate()
        .for_each(|(at, pixel)| {
            let light = to_lab([pixel[0], pixel[1], pixel[2], 255])[0];
            pixel[..3].copy_from_slice(&from_lab([light, planes[0][at], planes[1][at]]));
        });
    Ok(out)
}

/// sRGB as CIE Lab under daylight, as the model learned it.
fn to_lab([r, g, b, _]: [u8; 4]) -> [f32; 3] {
    let line = |value: u8| {
        let value = f32::from(value) / 255.;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (line(r), line(g), line(b));
    let bend = |value: f32| {
        if value > 0.008_856 {
            value.cbrt()
        } else {
            7.787 * value + 16. / 116.
        }
    };
    let x = bend((0.412_453 * r + 0.357_58 * g + 0.180_423 * b) / 0.950_456);
    let y = bend(0.212_671 * r + 0.715_16 * g + 0.072_169 * b);
    let z = bend((0.019_334 * r + 0.119_193 * g + 0.950_227 * b) / 1.088_754);
    [116. * y - 16., 500. * (x - y), 200. * (y - z)]
}

fn from_lab([l, a, b]: [f32; 3]) -> [u8; 3] {
    let y = (l + 16.) / 116.;
    let back = |value: f32| {
        let cube = value.powi(3);
        if cube > 0.008_856 {
            cube
        } else {
            (value - 16. / 116.) / 7.787
        }
    };
    let (x, y, z) = (
        back(y + a / 500.) * 0.950_456,
        back(y),
        back(y - b / 200.) * 1.088_754,
    );
    [
        3.240_479 * x - 1.537_15 * y - 0.498_535 * z,
        -0.969_256 * x + 1.875_991 * y + 0.041_556 * z,
        0.055_648 * x - 0.204_043 * y + 1.057_311 * z,
    ]
    .map(crate::picture::colour::from_linear)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// A step of light with some grain on it.
    fn grainy(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            let grain = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 41;
            let level = if x < width / 2 { 60 } else { 170 } + grain as u8;
            Rgba([level, level, level, 255])
        })
    }

    #[test]
    fn lab_goes_both_ways() {
        for colour in [
            [200, 60, 40, 255],
            [12, 200, 140, 255],
            [128, 128, 128, 255],
        ] {
            let back = from_lab(to_lab(colour));
            for (a, b) in colour.iter().zip(back) {
                assert!(a.abs_diff(b) <= 1, "{colour:?} {back:?}");
            }
        }
        assert!(to_lab([128, 128, 128, 255])[1].abs() < 0.1);
    }

    #[test]
    fn noise_goes_and_the_edge_stays() {
        if !Model::Denoise.is_there() {
            return;
        }
        let picture = grainy(300, 120);
        let clean = denoised(&picture, 1., &Job::default()).unwrap();
        assert_eq!(clean.dimensions(), picture.dimensions());
        let rough = |picture: &RgbaImage| {
            let values: Vec<f32> = (20..120)
                .flat_map(|x| (20..100).map(move |y| (x, y)))
                .map(|(x, y)| f32::from(picture.get_pixel(x, y).0[0]))
                .collect();
            let mean = values.iter().sum::<f32>() / values.len() as f32;
            values
                .iter()
                .map(|value| (value - mean).powi(2))
                .sum::<f32>()
        };
        assert!(rough(&clean) < rough(&picture) * 0.2);
        let step = clean.get_pixel(170, 60).0[0].abs_diff(clean.get_pixel(130, 60).0[0]);
        assert!(step > 80, "{step}");
    }

    #[test]
    fn a_picture_grows_and_keeps_its_clear_parts() {
        if !Model::UpscaleDrawing.is_there() {
            return;
        }
        let mut picture = grainy(60, 40);
        for y in 0..40 {
            picture.put_pixel(0, y, Rgba([0; 4]));
        }
        let large = upscaled(&picture, false, true, &Job::default()).unwrap();
        assert_eq!(large.dimensions(), (240, 160));
        assert!(large.get_pixel(0, 80).0[3] < 30 && large.get_pixel(100, 80).0[3] == 255);
        let twice = upscaled(&picture, true, true, &Job::default()).unwrap();
        assert_eq!(twice.dimensions(), (120, 80));
        let level = twice.get_pixel(90, 40).0[0];
        assert!(level > 150, "{level}");
    }

    #[test]
    fn colours_are_added_to_the_same_light() {
        if !Model::Colorize.is_there() {
            return;
        }
        let picture = grainy(200, 150);
        let coloured = colourized(&picture, &Job::default()).unwrap();
        let light = |pixel: &Rgba<u8>| to_lab(pixel.0)[0];
        for (a, b) in picture.pixels().zip(coloured.pixels()).step_by(97) {
            assert!((light(a) - light(b)).abs() < 6.);
        }
    }
}
