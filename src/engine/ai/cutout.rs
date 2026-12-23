//! Cutting a subject out of its background (spec AI-01 to AI-03): a model
//! finds it, or finds the object under a click, another one works out the edge
//! hair by hair, and the colours along that edge are freed of the background.

use super::{Input, Model, Tensor, Trouble, USUAL, planes, run, stretched};
use crate::engine::fill::crop;
use crate::engine::job::Job;
use crate::engine::mask::Mask;
use crate::engine::plane::blur;
use crate::engine::{Area, Cancelled};
use image::RgbaImage;
use image::imageops::{FilterType, resize};
use rayon::prelude::*;
use std::sync::{Arc, Mutex};

/// The side of the square both finding models look at.
const SIDE: u32 = 1024;

fn mask_of(values: &[f32], size: (u32, u32)) -> Mask {
    let data = values
        .par_iter()
        .map(|value| (value.clamp(0., 1.) * 255.).round() as u8)
        .collect();
    Mask::from_bytes(size.0, size.1, data).expect("one value a pixel")
}

fn chance(value: f32) -> f32 {
    1. / (1. + (-value).exp())
}

/// The main subject of a picture.
pub fn subject(pixels: &RgbaImage, fast: bool, job: &Job) -> Result<Mask, Trouble> {
    let model = if fast {
        Model::CutoutFast
    } else {
        Model::CutoutPrecise
    };
    let small = resize(pixels, SIDE, SIDE, FilterType::Triangle);
    job.step(0.1)?;
    let input = planes(&small, USUAL.0, USUAL.1);
    let made = run(model, vec![("input_image", input.into())], job)?;
    job.step(0.8)?;
    let side = SIDE as usize;
    let (width, height) = pixels.dimensions();
    let chances: Vec<f32> = made[0]
        .data
        .par_iter()
        .map(|value| chance(*value))
        .collect();
    let full = stretched(&chances, (side, side), (width as usize, height as usize));
    Ok(mask_of(&full, (width, height)))
}

/// A place the user pointed at, and whether the object is there or not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: (f64, f64),
    pub inside: bool,
}

/// How much less sure of a larger guess the model may be.
const NEARLY: f32 = 0.2;
const STEEP: f32 = 6.;

type Seen = (Arc<RgbaImage>, Vec<Tensor>);

/// What the model saw in the last picture: the next click on it needs only the
/// quick half of the work.
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// Let go of what was seen: it holds all the pixels of a layer.
pub(super) fn forget() {
    *SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// The object at the points.
pub fn object(pixels: &Arc<RgbaImage>, points: &[Point], job: &Job) -> Result<Mask, Trouble> {
    let seen = SEEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .filter(|(of, _)| Arc::ptr_eq(of, pixels));
    let seen = match seen {
        Some((_, seen)) => seen,
        None => {
            let small = resize(&**pixels, SIDE, SIDE, FilterType::Triangle);
            job.step(0.1)?;
            let input = planes(&small, USUAL.0, USUAL.1);
            let seen = run(Model::ObjectSee, vec![("pixel_values", input.into())], job)?;
            *SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                Some((pixels.clone(), seen.clone()));
            seen
        }
    };
    job.step(0.6)?;
    let (width, height) = pixels.dimensions();
    let places = points
        .iter()
        .flat_map(|point| {
            [
                (point.at.0 / f64::from(width) * f64::from(SIDE)) as f32,
                (point.at.1 / f64::from(height) * f64::from(SIDE)) as f32,
            ]
        })
        .collect();
    let labels = points.iter().map(|point| i64::from(point.inside)).collect();
    let count = points.len();
    let mut inputs: Vec<(&'static str, Input)> = vec![
        (
            "input_points",
            Tensor {
                shape: vec![1, 1, count, 2],
                data: places,
            }
            .into(),
        ),
        ("input_labels", Input::Labels(vec![1, 1, count], labels)),
        (
            "input_boxes",
            Tensor {
                shape: vec![1, 0, 4],
                data: Vec::new(),
            }
            .into(),
        ),
    ];
    let names = [
        "image_embeddings.0",
        "image_embeddings.1",
        "image_embeddings.2",
    ];
    inputs.extend(names.into_iter().zip(seen.into_iter().map(Input::from)));
    let made = run(Model::ObjectPoint, inputs, job)?;
    let (scores, masks) = (&made[0].data, &made[1]);
    let [.., high, wide] = masks.shape[..] else {
        return Err(Trouble::Told(
            "The AI model gave an answer of the wrong shape".into(),
        ));
    };
    // Three guesses: a part, more of it, the whole.
    let guess = |index: usize| &masks.data[index * wide * high..(index + 1) * wide * high];
    let best = scores.iter().take(3).copied().fold(0f32, f32::max);
    let surest = (0..3).rfind(|index| scores[*index] >= best).unwrap_or(0);
    let chosen = if count > 1 {
        surest
    } else {
        // One click says little about how much is meant: the whole object, when
        // the model is nearly as sure of it.
        (0..3)
            .filter(|index| scores[*index] >= best - NEARLY)
            .max_by_key(|index| guess(*index).iter().filter(|value| **value > 0.).count())
            .unwrap_or(surest)
    };
    let full = stretched(
        guess(chosen),
        (wide, high),
        (width as usize, height as usize),
    );
    // The numbers say how sure the model is, not how clear a pixel is, so the
    // edge is made steep.
    let chances: Vec<f32> = full
        .par_iter()
        .map(|value| chance(*value * STEEP))
        .collect();
    Ok(mask_of(&chances, (width, height)))
}

/// The longest side the edge is worked out at; past it hairs are finer than
/// the model can tell.
const EDGE_SIDE: u32 = 2048;
/// The tiles of that work, and how much neighbours share.
const TILE: u32 = 640;
const SHARED: u32 = 64;

/// Work out the edge of a mask from the picture itself (spec AI-03): hair, fur
/// and glass get their true share of transparency.
pub fn refined(pixels: &RgbaImage, mask: &Mask, job: &Job) -> Result<Mask, Trouble> {
    let (width, height) = pixels.dimensions();
    let shrink = f64::from(EDGE_SIDE) / f64::from(width.max(height));
    let scale = shrink.min(1.);
    let side = |side: u32| ((f64::from(side) * scale).round() as u32).max(32);
    let size = (side(width), side(height));
    let small = if size == (width, height) {
        pixels.clone()
    } else {
        resize(pixels, size.0, size.1, FilterType::Triangle)
    };
    let rough: Vec<f32> = mask
        .bytes()
        .par_iter()
        .map(|value| f32::from(*value))
        .collect();
    let rough = stretched(
        &rough,
        (width as usize, height as usize),
        (size.0 as usize, size.1 as usize),
    );
    let rough = mask_of(
        &rough.iter().map(|value| value / 255.).collect::<Vec<_>>(),
        size,
    );
    job.check()?;
    let reach = (size.0.max(size.1) as f32 * 0.012).max(6.);
    let sure = threshold(&rough, 235).shrunk(reach);
    let maybe = threshold(&rough, 20).grown(reach);
    // 0 for the background, 1 for the subject, a half for what is asked.
    let asked: Vec<f32> = sure
        .bytes()
        .par_iter()
        .zip(maybe.bytes())
        .map(|(sure, maybe)| match (*sure > 127, *maybe > 127) {
            (true, _) => 1.,
            (_, true) => 0.5,
            _ => 0.,
        })
        .collect();

    let row = size.0 as usize;
    let mut alpha = vec![0f32; asked.len()];
    let mut weight = vec![0f32; asked.len()];
    let tiles = tiles(size, TILE, SHARED);
    let count = tiles.len() as f32;
    for (index, tile) in tiles.into_iter().enumerate() {
        job.step(0.1 + 0.8 * index as f32 / count)?;
        let has_work = (tile.y..tile.bottom()).any(|y| {
            let start = y as usize * row;
            asked[start + tile.x as usize..start + tile.right() as usize].contains(&0.5)
        });
        if !has_work {
            continue;
        }
        // The model takes sides that are whole thirty-seconds.
        let whole = |side: u32| side.next_multiple_of(32) as usize;
        let (wide, high) = (whole(tile.width), whole(tile.height));
        let part = crop(&small, tile);
        let padded = RgbaImage::from_fn(wide as u32, high as u32, |x, y| {
            *part.get_pixel(x.min(tile.width - 1), y.min(tile.height - 1))
        });
        let mut input = planes(&padded, [0.5; 3], [0.5; 3]);
        input.shape[1] = 4;
        for y in 0..high as u32 {
            let start = (tile.y + y.min(tile.height - 1)) as usize * row + tile.x as usize;
            for x in 0..wide {
                input
                    .data
                    .push(asked[start + x.min(tile.width as usize - 1)]);
            }
        }
        let made = run(Model::Matting, vec![("pixel_values", input.into())], job)?;
        for y in 0..tile.height {
            let start = (tile.y + y) as usize * row + tile.x as usize;
            for x in 0..tile.width {
                let part = fade(x, tile.width, SHARED) * fade(y, tile.height, SHARED);
                let at = start + x as usize;
                alpha[at] += made[0].data[y as usize * wide + x as usize] * part;
                weight[at] += part;
            }
        }
    }
    let settled: Vec<f32> = asked
        .par_iter()
        .zip(alpha.par_iter().zip(&weight))
        .map(|(asked, (alpha, weight))| {
            if *asked == 0.5 && *weight > 0. {
                (alpha / weight).clamp(0., 1.)
            } else {
                *asked
            }
        })
        .collect();
    let full = stretched(
        &settled,
        (size.0 as usize, size.1 as usize),
        (width as usize, height as usize),
    );
    Ok(mask_of(&full, (width, height)))
}

/// Overlapping tiles that cover a picture.
pub(super) fn tiles(size: (u32, u32), side: u32, shared: u32) -> Vec<Area> {
    let starts = |length: u32| -> Vec<u32> {
        if length <= side {
            return vec![0];
        }
        let step = side - shared;
        let mut starts: Vec<u32> = (0..)
            .map(|index| index * step)
            .take_while(|start| start + side < length)
            .collect();
        starts.push(length - side);
        starts
    };
    let columns = starts(size.0);
    starts(size.1)
        .into_iter()
        .flat_map(|y| {
            columns.iter().map(move |x| Area {
                x: *x,
                y,
                width: side.min(size.0),
                height: side.min(size.1),
            })
        })
        .collect()
}

/// How much a pixel of a tile counts: less towards the sides shared with the
/// next one, so no seam shows.
pub(super) fn fade(at: u32, side: u32, shared: u32) -> f32 {
    let edge = at.min(side - 1 - at) + 1;
    (edge as f32 / shared.max(1) as f32).min(1.)
}

fn threshold(mask: &Mask, from: u8) -> Mask {
    let data = mask
        .bytes()
        .par_iter()
        .map(|value| if *value >= from { 255 } else { 0 })
        .collect();
    let (width, height) = mask.size();
    Mask::from_bytes(width, height, data).expect("the same size")
}

/// Move what counts as the subject: at a half nothing changes, below it more of
/// what the model was unsure about stays, above it less.
pub fn at_threshold(mask: &Mask, part: f32) -> Mask {
    let part = part.clamp(0.02, 0.98);
    let table: [u8; 256] = std::array::from_fn(|value| {
        let value = value as f32 / 255.;
        let moved = if value < part {
            value / part / 2.
        } else {
            0.5 + (value - part) / (1. - part) / 2.
        };
        (moved * 255.).round() as u8
    });
    let data = mask
        .bytes()
        .par_iter()
        .map(|value| table[*value as usize])
        .collect();
    let (width, height) = mask.size();
    Mask::from_bytes(width, height, data).expect("the same size")
}

/// The picture with the mask as its transparency. Along a soft edge the colour
/// of a pixel is part background; that part is estimated from around it and
/// taken out, so hair doesn't bring a halo of the old background along.
pub fn cut(pixels: &RgbaImage, mask: &Mask, job: &Job) -> Result<RgbaImage, Cancelled> {
    let width = pixels.width() as usize;
    let mut out = pixels.clone();
    let parts: Vec<f32> = mask
        .bytes()
        .par_iter()
        .map(|value| f32::from(*value) / 255.)
        .collect();
    let soft = parts.par_iter().any(|part| (0.02..0.98).contains(part));
    if soft {
        let sigma = (pixels.width().max(pixels.height()) as f32 / 160.).clamp(3., 40.);
        // Pixels that are all subject, or all background, say best what colour
        // that is; mixed ones hardly count.
        let near = |part: f32| part.powi(8);
        let far = |part: f32| (1. - part).powi(8);
        let total = |share: &(dyn Fn(f32) -> f32 + Sync)| {
            let mut total: Vec<f32> = parts.par_iter().map(|part| share(*part)).collect();
            blur(&mut total, width, sigma);
            total
        };
        let (near_total, far_total) = (total(&near), total(&far));
        for channel in 0..3 {
            job.step(0.2 + 0.25 * channel as f32)?;
            let values: Vec<f32> = pixels
                .as_raw()
                .par_chunks_exact(4)
                .map(|pixel| f32::from(pixel[channel]))
                .collect();
            let mean = |share: &(dyn Fn(f32) -> f32 + Sync), total: &[f32]| {
                let mut sum: Vec<f32> = values
                    .par_iter()
                    .zip(&parts)
                    .map(|(value, part)| value * share(*part))
                    .collect();
                blur(&mut sum, width, sigma);
                sum.par_iter_mut()
                    .zip(total)
                    .for_each(|(sum, total)| *sum /= total.max(1e-5));
                sum
            };
            let subject = mean(&near, &near_total);
            let background = mean(&far, &far_total);
            out.par_chunks_exact_mut(4)
                .enumerate()
                .for_each(|(at, pixel)| {
                    let part = parts[at];
                    if !(0.02..0.98).contains(&part) {
                        return;
                    }
                    let guess = part * subject[at] + (1. - part) * background[at];
                    let own = subject[at] + part * (values[at] - guess);
                    pixel[channel] = own.round().clamp(0., 255.) as u8;
                });
        }
    }
    out.par_chunks_exact_mut(4)
        .zip(mask.bytes())
        .for_each(|(pixel, part)| {
            pixel[3] = (u32::from(pixel[3]) * u32::from(*part) / 255) as u8;
        });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// A red disc with a soft edge on green.
    fn disc() -> (RgbaImage, Mask) {
        let part = |x: u32, y: u32| {
            let far = (x as f32 - 100.).hypot(y as f32 - 80.);
            ((60. - far) / 8. + 0.5).clamp(0., 1.)
        };
        let pixels = RgbaImage::from_fn(200, 160, |x, y| {
            let part = part(x, y);
            Rgba([(220. * part) as u8, (200. * (1. - part)) as u8, 30, 255])
        });
        let data = (0..160)
            .flat_map(|y| (0..200).map(move |x| (part(x, y) * 255.) as u8))
            .collect();
        (pixels, Mask::from_bytes(200, 160, data).unwrap())
    }

    #[test]
    fn letting_the_models_go_lets_go_of_the_last_picture_too() {
        let pixels = Arc::new(RgbaImage::new(8, 8));
        *SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((pixels.clone(), Vec::new()));
        crate::engine::ai::unload();
        assert_eq!(Arc::strong_count(&pixels), 1);
    }

    #[test]
    fn a_soft_edge_loses_the_colour_of_the_background() {
        let (pixels, mask) = disc();
        let cut = cut(&pixels, &mask, &Job::default()).unwrap();
        assert_eq!(cut.get_pixel(100, 80).0, [220, 0, 30, 255]);
        assert_eq!(cut.get_pixel(5, 5).0[3], 0);
        let edge = (0..200)
            .map(|x| cut.get_pixel(x, 80).0)
            .find(|pixel| (100..160).contains(&pixel[3]))
            .unwrap();
        assert!(edge[0] > 180 && edge[1] < 40, "no green left: {edge:?}");
    }

    #[test]
    fn the_threshold_moves_only_the_unsure_part() {
        let mask = Mask::from_bytes(5, 1, vec![0, 60, 128, 200, 255]).unwrap();
        assert_eq!(at_threshold(&mask, 0.5).bytes(), [0, 60, 128, 200, 255]);
        let less = at_threshold(&mask, 0.8);
        assert!(less.bytes()[2] < 90 && less.bytes()[4] == 255);
        let more = at_threshold(&mask, 0.2);
        assert!(more.bytes()[1] > 120 && more.bytes()[0] == 0);
    }

    #[test]
    fn tiles_cover_everything_and_share_their_sides() {
        assert_eq!(tiles((300, 200), 640, 64).len(), 1);
        let many = tiles((1500, 700), 640, 64);
        assert_eq!(many.len(), 6);
        assert!(
            many.iter()
                .all(|tile| tile.right() <= 1500 && tile.bottom() <= 700)
        );
        assert_eq!(many.last().unwrap().right(), 1500);
        assert!(fade(0, 640, 64) < 0.02 && fade(300, 640, 64) == 1.);
    }
}
