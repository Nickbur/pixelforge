//! Changes that look at the pixels around (spec AD-11 to AD-13, AD-15, AD-16,
//! AD-18 to AD-20): sharpness, blur, noise, shadows and highlights, local
//! contrast, red eye, watermark and frame. Lengths are in pixels of the
//! picture; on a smaller preview they are scaled with it.

use super::Area;
use super::job::{Cancelled, Job};
use super::plane::blur;
use super::tone::{Place, each_pixel, luma, to_hsl};
use image::{Rgba, RgbaImage};
use rayon::prelude::*;

/// The four channels as numbers, colours multiplied by alpha, so clear pixels
/// don't bleed their hidden colour.
struct Planes {
    width: usize,
    channels: [Vec<f32>; 4],
}

impl Planes {
    fn of(pixels: &RgbaImage) -> Planes {
        let channels = std::array::from_fn(|channel| {
            pixels
                .as_raw()
                .par_chunks_exact(4)
                .map(|pixel| {
                    let alpha = f32::from(pixel[3]);
                    if channel == 3 {
                        alpha
                    } else {
                        f32::from(pixel[channel]) * alpha / 255.
                    }
                })
                .collect()
        });
        Planes {
            width: pixels.width() as usize,
            channels,
        }
    }

    fn at(&self, index: usize) -> [f32; 4] {
        std::array::from_fn(|channel| self.channels[channel][index])
    }

    fn into_picture(self) -> RgbaImage {
        let height = self.channels[0].len() / self.width.max(1);
        let mut out = RgbaImage::new(self.width as u32, height as u32);
        out.par_chunks_exact_mut(4)
            .enumerate()
            .for_each(|(index, pixel)| {
                pixel.copy_from_slice(&plain(self.at(index)));
            });
        out
    }
}

/// A colour with alpha multiplied in, as the picture keeps it.
fn plain([r, g, b, a]: [f32; 4]) -> [u8; 4] {
    if a < 0.5 {
        return [0; 4];
    }
    let channel = |value: f32| (value * 255. / a).round().clamp(0., 255.) as u8;
    [
        channel(r),
        channel(g),
        channel(b),
        a.round().min(255.) as u8,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blur {
    Gaussian,
    Box,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detail {
    /// From 0 to 3.
    pub sharpen: f32,
    pub radius: f32,
    pub threshold: f32,
    pub blur: Blur,
    pub blur_radius: f32,
    /// Degrees, for the motion blur.
    pub angle: f32,
    /// From 0 to 1.
    pub reduce: f32,
    pub add: f32,
}

impl Detail {
    /// How far from a pixel those it is made of lie, in pixels of the picture:
    /// the room a part needs around it to come out as it does in the whole.
    pub fn reach(&self) -> f32 {
        let blur = match self.blur {
            // The bell of a Gaussian blur fades out at three of its widths.
            Blur::Gaussian => self.blur_radius * 1.5,
            Blur::Box | Blur::Motion => self.blur_radius,
        };
        let sharpen = if self.sharpen > 0. {
            self.radius * 3.
        } else {
            0.
        };
        let noise = if self.reduce > 0. { 4. } else { 0. };
        blur.max(0.) + sharpen + noise
    }

    /// `place` says where the part lies and how many picture pixels one of its
    /// own stands for.
    pub fn apply(
        &self,
        pixels: &RgbaImage,
        place: Place,
        job: &Job,
    ) -> Result<RgbaImage, Cancelled> {
        let scale = 1. / place.step;
        let mut out = pixels.clone();
        if self.reduce > 0. {
            out = smooth_noise(&out, self.reduce, scale, job)?;
        }
        job.step(0.4)?;
        if self.blur_radius > 0. {
            out = blurred(&out, self.blur, self.blur_radius * scale, self.angle, job)?;
        }
        job.step(0.6)?;
        if self.sharpen > 0. {
            out = sharpened(&out, self.sharpen, self.radius * scale, self.threshold, job)?;
        }
        job.step(0.9)?;
        if self.add > 0. {
            let strength = self.add * 80.;
            // The grain lies on the picture: a part shows the grain the whole
            // has there, wherever the part starts.
            let (left, top) = (
                (place.corner.0 * scale).round() as u32,
                (place.corner.1 * scale).round() as u32,
            );
            out = each_pixel(&out, job, |[r, g, b, a], x, y| {
                let grain = noise(x + left, y + top) * strength;
                let [r, g, b] =
                    [r, g, b].map(|value| (f32::from(value) + grain).round().clamp(0., 255.) as u8);
                [r, g, b, a]
            })?;
        }
        Ok(out)
    }
}

/// A value from -1 to 1 that belongs to the place, so a preview drawn twice is
/// the same twice.
fn noise(x: u32, y: u32) -> f32 {
    let mut hash = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77));
    let mut next = || {
        hash ^= hash >> 15;
        hash = hash.wrapping_mul(0x2C1B_3C6D);
        hash ^= hash >> 12;
        hash = hash.wrapping_mul(0x297A_2D39);
        hash ^= hash >> 15;
        hash as f32 / u32::MAX as f32
    };
    // The mean of three is close to the bell of real film grain.
    (next() + next() + next()) / 1.5 - 1.
}

fn blurred(
    pixels: &RgbaImage,
    how: Blur,
    radius: f32,
    angle: f32,
    job: &Job,
) -> Result<RgbaImage, Cancelled> {
    let width = pixels.width() as usize;
    let mut planes = Planes::of(pixels);
    match how {
        Blur::Gaussian => {
            for channel in &mut planes.channels {
                job.check()?;
                blur(channel, width, radius / 2.);
            }
            Ok(planes.into_picture())
        }
        Blur::Box => {
            let reach = radius.round().max(0.) as i64;
            for channel in &mut planes.channels {
                job.check()?;
                box_blur(channel, width, reach);
            }
            Ok(planes.into_picture())
        }
        Blur::Motion => {
            let (sin, cos) = angle.to_radians().sin_cos();
            let steps = (radius.ceil() as i32).max(1);
            let height = pixels.height() as i32;
            each_pixel(pixels, job, |_, x, y| {
                let mut sum = [0f32; 4];
                for step in -steps..=steps {
                    let far = step as f32 / steps as f32 * radius;
                    let column = (x as f32 + cos * far).round() as i32;
                    let row = (y as f32 + sin * far).round() as i32;
                    let column = column.clamp(0, width as i32 - 1) as usize;
                    let row = row.clamp(0, height - 1) as usize;
                    for (sum, value) in sum.iter_mut().zip(planes.at(row * width + column)) {
                        *sum += value;
                    }
                }
                plain(sum.map(|sum| sum / (2 * steps + 1) as f32))
            })
        }
    }
}

fn box_blur(data: &mut Vec<f32>, width: usize, reach: i64) {
    let rows = |data: &mut [f32], width: usize| {
        data.par_chunks_mut(width).for_each(|row| {
            let source = row.to_vec();
            let last = width as i64 - 1;
            let at = |index: i64| f64::from(source[index.clamp(0, last) as usize]);
            let mut sum: f64 = (-reach..=reach).map(at).sum();
            for (index, value) in row.iter_mut().enumerate() {
                *value = (sum / (2 * reach + 1) as f64) as f32;
                sum += at(index as i64 + reach + 1) - at(index as i64 - reach);
            }
        });
    };
    let height = data.len() / width.max(1);
    rows(data, width);
    let mut turned = super::plane::transpose(data, width);
    rows(&mut turned, height);
    *data = super::plane::transpose(&turned, height);
}

/// Unsharp mask: what a blur takes away is added on top.
fn sharpened(
    pixels: &RgbaImage,
    amount: f32,
    radius: f32,
    threshold: f32,
    job: &Job,
) -> Result<RgbaImage, Cancelled> {
    let width = pixels.width() as usize;
    let mut soft = Planes::of(pixels);
    for channel in &mut soft.channels {
        job.check()?;
        blur(channel, width, radius.max(0.2));
    }
    each_pixel(pixels, job, |[r, g, b, a], x, y| {
        let soft = soft.at(y as usize * width + x as usize);
        let full = soft[3].max(1.);
        let mut out = [r, g, b, a];
        for (channel, value) in out[..3].iter_mut().enumerate() {
            let sharp = f32::from(*value);
            let difference = sharp - soft[channel] * 255. / full;
            if difference.abs() >= threshold {
                *value = (sharp + difference * amount).round().clamp(0., 255.) as u8;
            }
        }
        out
    })
}

/// Noise reduction that keeps edges: a pixel is mixed with those around it
/// that look like it.
fn smooth_noise(
    pixels: &RgbaImage,
    strength: f32,
    scale: f32,
    job: &Job,
) -> Result<RgbaImage, Cancelled> {
    let reach = ((strength * 4. * scale).round() as i64).clamp(1, 4);
    let alike = 8. + strength * 45.;
    let (width, height) = (i64::from(pixels.width()), i64::from(pixels.height()));
    let raw = pixels.as_raw();
    each_pixel(pixels, job, |[r, g, b, a], x, y| {
        let own = [r, g, b].map(f32::from);
        let mut sum = [0f32; 3];
        let mut total = 0f32;
        for dy in -reach..=reach {
            let row = (i64::from(y) + dy).clamp(0, height - 1);
            for dx in -reach..=reach {
                let column = (i64::from(x) + dx).clamp(0, width - 1);
                let at = ((row * width + column) * 4) as usize;
                let other = [raw[at], raw[at + 1], raw[at + 2]].map(f32::from);
                let apart: f32 = own.iter().zip(other).map(|(a, b)| (a - b).powi(2)).sum();
                let far = (dx * dx + dy * dy) as f32 / (reach * reach) as f32;
                let weight = (-apart / (2. * alike * alike) - far).exp();
                for (sum, value) in sum.iter_mut().zip(other) {
                    *sum += value * weight;
                }
                total += weight;
            }
        }
        let [r, g, b] = sum.map(|sum| (sum / total).round() as u8);
        [r, g, b, a]
    })
}

/// Shadows and highlights and the local contrast of the Light panel, each from
/// -1 to 1 and the last from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Recovery {
    pub shadows: f32,
    pub highlights: f32,
    pub local: f32,
}

impl Recovery {
    pub fn is_nothing(&self) -> bool {
        *self == Recovery::default()
    }

    /// As [`Detail::reach`]: shadows and highlights are told by a blur of 24.
    pub fn reach(&self) -> f32 {
        if self.shadows != 0. || self.highlights != 0. {
            72.
        } else {
            0.
        }
    }

    pub fn apply(&self, pixels: &RgbaImage, scale: f32, job: &Job) -> Result<RgbaImage, Cancelled> {
        let width = pixels.width() as usize;
        let mut out = pixels.clone();
        if self.shadows != 0. || self.highlights != 0. {
            // What counts as a shadow is decided by the surroundings, so a dark
            // detail in the light keeps its contrast.
            let mut around: Vec<f32> = pixels
                .as_raw()
                .par_chunks_exact(4)
                .map(|p| luma([p[0], p[1], p[2]].map(f32::from)))
                .collect();
            blur(&mut around, width, 24. * scale);
            let settings = *self;
            out = each_pixel(pixels, job, |[r, g, b, a], x, y| {
                let light = around[y as usize * width + x as usize] / 255.;
                let dark = (1. - light / 0.6).clamp(0., 1.).powf(0.8);
                let bright = ((light - 0.4) / 0.6).clamp(0., 1.).powf(0.8);
                let lift = settings.shadows * dark + settings.highlights * bright;
                let power = 2f32.powf(-lift * 1.3);
                let own = luma([r, g, b].map(f32::from)).max(1.) / 255.;
                let gain = own.powf(power) / own;
                let [r, g, b] =
                    [r, g, b].map(|v| (f32::from(v) * gain).round().clamp(0., 255.) as u8);
                [r, g, b, a]
            })?;
        }
        job.step(0.5)?;
        if self.local > 0. {
            out = even_out(&out, self.local, job)?;
        }
        Ok(out)
    }
}

/// CLAHE (spec AD-16): every part of the picture gets a histogram of its own,
/// held so that flat areas don't turn to noise, and the parts blend into each
/// other.
fn even_out(pixels: &RgbaImage, strength: f32, job: &Job) -> Result<RgbaImage, Cancelled> {
    const PARTS: usize = 8;
    let (width, height) = (pixels.width() as usize, pixels.height() as usize);
    let (wide, high) = (width as f32 / PARTS as f32, height as f32 / PARTS as f32);
    let raw = pixels.as_raw();
    let light = |index: usize| {
        let at = index * 4;
        luma([raw[at], raw[at + 1], raw[at + 2]].map(f32::from))
    };
    let tables: Vec<[f32; 256]> = (0..PARTS * PARTS)
        .into_par_iter()
        .map(|part| {
            let (column, row) = (part % PARTS, part / PARTS);
            let edge =
                |index: usize, size: f32, end: usize| ((index as f32 * size) as usize).min(end);
            let columns = edge(column, wide, width)..edge(column + 1, wide, width);
            let mut counts = [0f32; 256];
            let mut total = 0f32;
            for y in edge(row, high, height)..edge(row + 1, high, height) {
                for x in columns.clone() {
                    counts[light(y * width + x) as usize] += 1.;
                    total += 1.;
                }
            }
            if total == 0. {
                return std::array::from_fn(|value| value as f32);
            }
            let most = total / 256. * 4.;
            let over: f32 = counts.iter().map(|count| (count - most).max(0.)).sum();
            let mut sum = 0.;
            std::array::from_fn(|value| {
                sum += counts[value].min(most) + over / 256.;
                sum / total * 255.
            })
        })
        .collect();
    each_pixel(pixels, job, |[r, g, b, a], x, y| {
        let own = light(y as usize * width + x as usize);
        let place = |at: u32, size: f32| {
            let at = ((at as f32 + 0.5) / size - 0.5).clamp(0., PARTS as f32 - 1.);
            let first = (at as usize).min(PARTS - 2);
            (first, at - first as f32)
        };
        let ((column, right), (row, down)) = (place(x, wide), place(y, high));
        let value = |column: usize, row: usize| tables[row * PARTS + column][own as usize];
        let upper = value(column, row) * (1. - right) + value(column + 1, row) * right;
        let lower = value(column, row + 1) * (1. - right) + value(column + 1, row + 1) * right;
        let wanted = upper * (1. - down) + lower * down;
        let gain = (own + (wanted - own) * strength).max(0.) / own.max(1.);
        let [r, g, b] = [r, g, b].map(|v| (f32::from(v) * gain).round().clamp(0., 255.) as u8);
        [r, g, b, a]
    })
}

/// How red a pixel is the way a flash makes an eye red: from 0 to 1.
fn eye_red([r, g, b, _]: [u8; 4]) -> f32 {
    let (red, rest) = (f32::from(r), f32::from(g.max(b)));
    let ratio = red / (rest + 1.);
    ((ratio - 1.5) / 0.7).clamp(0., 1.) * ((red - 50.) / 40.).clamp(0., 1.)
}

/// Take the red out of the pupil around a place (spec AD-18). The answer is
/// the changed rectangle, or nothing when there is no red there.
pub fn fix_eye(pixels: &RgbaImage, at: (u32, u32), radius: u32) -> Option<(Area, RgbaImage)> {
    let reach = i64::from(radius);
    let (x, y) = (i64::from(at.0), i64::from(at.1));
    let area = Area::clipped(
        x - reach,
        y - reach,
        x + reach + 1,
        y + reach + 1,
        pixels.dimensions(),
    )?;
    let mut out = super::fill::crop(pixels, area);
    let mut found = 0;
    for (column, row, pixel) in out.enumerate_pixels_mut() {
        let dx = i64::from(area.x + column) - x;
        let dy = i64::from(area.y + row) - y;
        let inside = 1. - ((dx * dx + dy * dy) as f32).sqrt() / reach.max(1) as f32;
        let part = eye_red(pixel.0) * (inside * 4.).clamp(0., 1.);
        if part > 0. {
            found += 1;
            let dark = (f32::from(pixel.0[1]) + f32::from(pixel.0[2])) / 2. * 0.9;
            for (channel, value) in pixel.0[..3].iter_mut().enumerate() {
                let old = f32::from(*value);
                let share = if channel == 0 { part } else { part * 0.4 };
                *value = (old + (dark - old) * share).round() as u8;
            }
        }
    }
    (found > 0).then_some((area, out))
}

/// Places that look like red eyes: small, round, red, with skin or white
/// around them. Middle and radius of each.
pub fn find_eyes(pixels: &RgbaImage) -> Vec<((u32, u32), u32)> {
    let (width, height) = pixels.dimensions();
    let red: Vec<bool> = pixels
        .as_raw()
        .par_chunks_exact(4)
        .map(|p| eye_red([p[0], p[1], p[2], p[3]]) > 0.6)
        .collect();
    let mut seen = vec![false; red.len()];
    let mut eyes = Vec::new();
    let largest = (width.min(height) / 12).max(4);
    for start in 0..red.len() {
        if !red[start] || seen[start] {
            continue;
        }
        let mut waiting = vec![start];
        seen[start] = true;
        let (mut left, mut right) = (u32::MAX, 0);
        let (mut top, mut bottom) = (u32::MAX, 0);
        let mut count = 0u32;
        while let Some(index) = waiting.pop() {
            let (x, y) = (index as u32 % width, index as u32 / width);
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
            count += 1;
            let near = [
                (x > 0).then(|| index - 1),
                (x + 1 < width).then_some(index + 1),
                (y > 0).then(|| index - width as usize),
                (y + 1 < height).then_some(index + width as usize),
            ];
            for next in near.into_iter().flatten() {
                if red[next] && !seen[next] {
                    seen[next] = true;
                    waiting.push(next);
                }
            }
        }
        let (across, down) = (right - left + 1, bottom - top + 1);
        let round = across * 2 >= down && down * 2 >= across;
        let full = count * 2 >= across * down;
        let size = across.max(down);
        if !(round && full && (4..=largest).contains(&size)) {
            continue;
        }
        let middle = (left + across / 2, top + down / 2);
        if is_in_face(pixels, middle, size) {
            eyes.push((middle, size * 3 / 4 + 1));
        }
    }
    eyes
}

/// An eye lies in skin; a red lamp or a berry doesn't.
fn is_in_face(pixels: &RgbaImage, (x, y): (u32, u32), size: u32) -> bool {
    let reach = f64::from(size) * 2.5;
    let skin = (0..24)
        .filter(|step| {
            let turn = f64::from(*step) / 24. * std::f64::consts::TAU;
            let column = f64::from(x) + turn.cos() * reach;
            let row = f64::from(y) + turn.sin() * reach;
            if column < 0. || row < 0. {
                return false;
            }
            let Some(pixel) = pixels.get_pixel_checked(column as u32, row as u32) else {
                return false;
            };
            let [r, g, b, _] = pixel.0.map(f32::from);
            let (hue, saturation, lightness) = to_hsl([r, g, b]);
            (hue < 45. || hue > 340.) && (0.1..0.8).contains(&saturation) && lightness > 0.15
        })
        .count();
    skin >= 14
}

/// A band of one colour around the picture or over its edge (spec AD-20).
pub fn frame(pixels: &RgbaImage, width: u32, colour: Rgba<u8>, around: bool) -> RgbaImage {
    if width == 0 {
        return pixels.clone();
    }
    let size = pixels.dimensions();
    if around {
        let mut out = RgbaImage::from_pixel(size.0 + 2 * width, size.1 + 2 * width, colour);
        image::imageops::replace(&mut out, pixels, i64::from(width), i64::from(width));
        return out;
    }
    let mut out = pixels.clone();
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let edge = x.min(y).min(size.0 - 1 - x).min(size.1 - 1 - y);
        if edge < width {
            *pixel = colour;
        }
    }
    out
}

/// Where a mark lies on the picture (spec AD-19): one place, or many side by
/// side.
pub fn mark_places(
    picture: (u32, u32),
    mark: (u32, u32),
    anchor: (i8, i8),
    tiled: bool,
) -> Vec<(i64, i64)> {
    let margin = f64::from(picture.0.min(picture.1)) * 0.03;
    let place = |picture: u32, mark: u32, side: i8| {
        let room = f64::from(picture) - f64::from(mark) - 2. * margin;
        (margin + room * f64::from(side + 1) / 2.).round() as i64
    };
    let first = (
        place(picture.0, mark.0, anchor.0),
        place(picture.1, mark.1, anchor.1),
    );
    if !tiled {
        return vec![first];
    }
    let step = |mark: u32| (f64::from(mark) * 1.6).ceil().max(8.) as i64;
    let (across, down) = (step(mark.0), step(mark.1));
    let start = |first: i64, step: i64, mark: u32| {
        first - (first + i64::from(mark)).div_euclid(step) * step
    };
    let mut places = Vec::new();
    let mut y = start(first.1, down, mark.1);
    let mut odd = false;
    while y < i64::from(picture.1) {
        let shift = if odd { across / 2 } else { 0 };
        let mut x = start(first.0 + shift, across, mark.0);
        while x < i64::from(picture.0) {
            places.push((x, y));
            x += across;
        }
        y += down;
        odd = !odd;
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{coordinates, portrait};

    const NOTHING: Detail = Detail {
        sharpen: 0.,
        radius: 1.,
        threshold: 0.,
        blur: Blur::Gaussian,
        blur_radius: 0.,
        angle: 0.,
        reduce: 0.,
        add: 0.,
    };

    fn detail(detail: Detail, pixels: &RgbaImage) -> RgbaImage {
        let (width, height) = pixels.dimensions();
        detail
            .apply(pixels, Place::whole(width, height), &Job::default())
            .unwrap()
    }

    /// Black on the left, white on the right.
    fn edge() -> RgbaImage {
        RgbaImage::from_fn(60, 40, |x, _| {
            let level = if x < 30 { 60 } else { 190 };
            Rgba([level, level, level, 255])
        })
    }

    #[test]
    fn no_detail_changes_nothing() {
        let picture = coordinates(50, 40);
        assert_eq!(detail(NOTHING, &picture), picture);
    }

    #[test]
    fn every_blur_softens_an_edge_and_leaves_flat_parts() {
        for blur in [Blur::Gaussian, Blur::Box, Blur::Motion] {
            let soft = detail(
                Detail {
                    blur,
                    blur_radius: 8.,
                    ..NOTHING
                },
                &edge(),
            );
            let level = |x: u32| soft.get_pixel(x, 20).0[0];
            assert!((100..150).contains(&level(30)), "{blur:?} {}", level(30));
            assert_eq!((level(2), level(57)), (60, 190), "{blur:?}");
        }
        let down = Detail {
            blur: Blur::Motion,
            blur_radius: 8.,
            angle: 90.,
            ..NOTHING
        };
        assert_eq!(detail(down, &edge()), edge(), "along the edge");
    }

    #[test]
    fn a_blur_does_not_bleed_hidden_colours() {
        let mut picture = RgbaImage::from_pixel(40, 40, Rgba([255, 0, 0, 0]));
        for y in 0..40 {
            for x in 0..20 {
                picture.put_pixel(x, y, Rgba([0, 0, 200, 255]));
            }
        }
        let soft = detail(
            Detail {
                blur_radius: 10.,
                ..NOTHING
            },
            &picture,
        );
        let pixel = soft.get_pixel(22, 20).0;
        assert!(pixel[3] > 20 && pixel[0] < 3 && pixel[2] > 195, "{pixel:?}");
    }

    #[test]
    fn sharpening_lifts_edges_past_the_threshold() {
        let strong = Detail {
            sharpen: 1.,
            radius: 2.,
            ..NOTHING
        };
        let sharp = detail(strong, &edge());
        assert!(sharp.get_pixel(29, 20).0[0] < 40 && sharp.get_pixel(30, 20).0[0] > 210);
        assert_eq!(sharp.get_pixel(5, 20).0[0], 60);
        let held = Detail {
            threshold: 200.,
            ..strong
        };
        assert_eq!(detail(held, &edge()), edge());
    }

    #[test]
    fn a_part_gets_the_grain_the_whole_has_there() {
        let grain = Detail {
            add: 0.4,
            ..NOTHING
        };
        let whole = detail(grain, &edge());
        let part = image::imageops::crop_imm(&edge(), 10, 7, 30, 20).to_image();
        let place = Place {
            whole: (60., 40.),
            corner: (10., 7.),
            step: 1.,
        };
        let made = grain.apply(&part, place, &Job::default()).unwrap();
        assert_eq!(
            made,
            image::imageops::crop_imm(&whole, 10, 7, 30, 20).to_image()
        );
    }

    #[test]
    fn a_wider_filter_reaches_further() {
        let blur = |radius| Detail {
            blur_radius: radius,
            ..NOTHING
        };
        assert_eq!(NOTHING.reach(), 0.);
        assert!(blur(100.).reach() > blur(10.).reach());
        let sharp = Detail {
            sharpen: 1.,
            radius: 4.,
            ..NOTHING
        };
        assert_eq!(sharp.reach(), 12.);
        assert_eq!(Recovery::default().reach(), 0.);
        let lifted = Recovery {
            shadows: 0.5,
            ..Recovery::default()
        };
        assert_eq!(lifted.reach(), 72.);
    }

    #[test]
    fn noise_is_added_and_taken_away_again() {
        let grainy = detail(
            Detail {
                add: 0.4,
                ..NOTHING
            },
            &edge(),
        );
        let rough = |picture: &RgbaImage| -> f32 {
            let part = (2..28).flat_map(|x| (2..38).map(move |y| (x, y)));
            let squares =
                part.map(|(x, y)| (f32::from(picture.get_pixel(x, y).0[0]) - 60.).powi(2));
            squares.sum::<f32>().sqrt()
        };
        let clean = detail(
            Detail {
                reduce: 1.,
                ..NOTHING
            },
            &grainy,
        );
        assert!(rough(&clean) < rough(&grainy) * 0.5);
        let step = clean.get_pixel(33, 20).0[0] - clean.get_pixel(26, 20).0[0];
        assert!(step > 100, "the edge stays: {step}");
    }

    #[test]
    fn shadows_open_and_highlights_come_down() {
        let halves = RgbaImage::from_fn(200, 100, |x, _| {
            let level = if x < 100 { 40 } else { 220 };
            Rgba([level, level, level, 255])
        });
        let apply = |recovery: Recovery| recovery.apply(&halves, 1., &Job::default()).unwrap();
        let level = |picture: &RgbaImage, x: u32| picture.get_pixel(x, 50).0[0];
        let open = apply(Recovery {
            shadows: 0.6,
            ..Recovery::default()
        });
        assert!(level(&open, 10) > 60 && level(&open, 190) == 220);
        let down = apply(Recovery {
            highlights: -0.6,
            ..Recovery::default()
        });
        assert!(level(&down, 190) < 210 && level(&down, 10) == 40);
        assert!(Recovery::default().is_nothing());
    }

    #[test]
    fn local_contrast_spreads_a_dull_part() {
        let dull = RgbaImage::from_fn(160, 160, |x, y| {
            let level = 100 + ((x / 4 + y / 4) % 2) as u8 * 12;
            Rgba([level, level, level, 255])
        });
        let recovery = Recovery {
            local: 1.,
            ..Recovery::default()
        };
        let clear = recovery.apply(&dull, 1., &Job::default()).unwrap();
        let levels: Vec<u8> = clear.pixels().map(|pixel| pixel.0[0]).collect();
        let spread = levels.iter().max().unwrap() - levels.iter().min().unwrap();
        // Two levels hold the whole histogram here, the case it is held back
        // the most in; they were 12 apart.
        assert!(spread > 14, "{spread}");
    }

    #[test]
    fn red_eyes_are_found_in_a_face_and_darkened() {
        let mut picture = portrait();
        let eyes = find_eyes(&picture);
        assert_eq!(eyes.len(), 2, "{eyes:?}");
        for (at, radius) in eyes {
            assert!(at.0.abs_diff(70) < 2 || at.0.abs_diff(130) < 2);
            let (area, fixed) = fix_eye(&picture, at, radius).unwrap();
            image::imageops::replace(&mut picture, &fixed, area.x.into(), area.y.into());
        }
        let pupil = picture.get_pixel(70, 80).0;
        assert!(pupil[0] < 60, "{pupil:?}");
        assert_eq!(picture.get_pixel(250, 60).0[0], 200, "the berry stays red");
        assert!(fix_eye(&picture, (10, 180), 8).is_none());
    }

    #[test]
    fn a_frame_goes_around_or_over_the_edge() {
        let picture = coordinates(20, 10);
        let red = Rgba([255, 0, 0, 255]);
        let around = frame(&picture, 3, red, true);
        assert_eq!(around.dimensions(), (26, 16));
        assert_eq!(*around.get_pixel(3, 3), *picture.get_pixel(0, 0));
        let over = frame(&picture, 3, red, false);
        assert_eq!(over.dimensions(), (20, 10));
        assert_eq!((*over.get_pixel(2, 5), over.get_pixel(3, 5).0[0]), (red, 3));
        assert_eq!(frame(&picture, 0, red, true), picture);
    }

    #[test]
    fn marks_stand_in_their_corner_or_all_over() {
        let places = |anchor, tiled| mark_places((1000, 500), (100, 40), anchor, tiled);
        assert_eq!(places((-1, -1), false), [(15, 15)]);
        assert_eq!(places((1, 1), false), [(885, 445)]);
        assert_eq!(places((0, 0), false), [(450, 230)]);
        let many = places((0, 0), true);
        assert!(many.len() > 40, "{}", many.len());
        let covers = |x: i64, y: i64| {
            many.iter()
                .any(|(left, top)| (x - left).abs() < 165 && (y - top).abs() < 70)
        };
        assert!(covers(0, 0) && covers(999, 499) && covers(0, 499));
    }
}
