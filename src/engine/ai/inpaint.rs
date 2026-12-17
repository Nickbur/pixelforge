//! Filling a hole with what could be there (spec AI-05, AI-06).

use super::{Model, Trouble, planes, run, stretched};
use crate::engine::Area;
use crate::engine::fill::crop;
use crate::engine::job::Job;
use crate::engine::mask::Mask;
use image::RgbaImage;
use image::imageops::{FilterType, resize};
use rayon::prelude::*;

/// The side of the square the model fills.
const SIDE: u32 = 512;

/// How much wider than the hole the model looks, to see what surrounds it.
const VIEW: f64 = 2.2;

/// Fill the covered part of a picture. The answer is the changed rectangle and
/// its new pixels, or nothing when nothing is covered.
pub fn filled(
    pixels: &RgbaImage,
    cover: &Mask,
    job: &Job,
) -> Result<Option<(Area, RgbaImage)>, Trouble> {
    let (width, height) = pixels.dimensions();
    let longest = width.max(height);
    // The shade around an object belongs to it as well.
    let cover = cover.grown((f64::from(longest) / 500.).clamp(2., 8.) as f32);
    let Some(hole) = cover.bounds() else {
        return Ok(None);
    };
    let view = view(hole, (width, height));
    job.step(0.1)?;
    let part = crop(pixels, view);
    let small = resize(&part, SIDE, SIDE, FilterType::Triangle);
    let inside = |x: u32, y: u32| f32::from(cover.at(view.x + x, view.y + y)) / 255.;
    let covered: Vec<f32> = (0..view.height)
        .flat_map(|y| (0..view.width).map(move |x| (x, y)))
        .map(|(x, y)| inside(x, y))
        .collect();
    let side = SIDE as usize;
    let shape = (view.width as usize, view.height as usize);
    let mut holes = stretched(&covered, shape, (side, side));
    for value in &mut holes {
        *value = if *value > 0.05 { 1. } else { 0. };
    }
    let image = planes(&small, [0.; 3], [1.; 3]);
    let holes = super::Tensor {
        shape: vec![1, 1, side, side],
        data: holes,
    };
    let made = run(
        Model::Inpaint,
        vec![("image", image.into()), ("mask", holes.into())],
        job,
    )?;
    job.step(0.9)?;
    let full: Vec<Vec<f32>> = made[0]
        .data
        .chunks_exact(side * side)
        .map(|plane| stretched(plane, (side, side), shape))
        .collect();
    let soft = cover.feathered(1.5);
    let mut out = crop(pixels, hole);
    out.par_chunks_exact_mut(4 * hole.width as usize)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (column, line) = (hole.x + x as u32, hole.y + y as u32);
                let part = f32::from(soft.at(column, line)) / 255.;
                let at = (line - view.y) as usize * shape.0 + (column - view.x) as usize;
                for (channel, value) in pixel[..3].iter_mut().enumerate() {
                    let old = f32::from(*value);
                    let new = full[channel][at].clamp(0., 255.);
                    *value = (old + (new - old) * part).round() as u8;
                }
                // A hole in a clear part becomes solid: there is something now.
                let solid = f32::from(pixel[3]);
                pixel[3] = (solid + (255. - solid) * part).round() as u8;
            }
        });
    Ok(Some((hole, out)))
}

/// A square around the hole with enough of its surroundings, inside the
/// picture.
fn view(hole: Area, size: (u32, u32)) -> Area {
    let wanted = (f64::from(hole.width.max(hole.height)) * VIEW).max(f64::from(SIDE)) as u32;
    let axis = |start: u32, length: u32, side: u32| {
        let wide = wanted.min(side);
        let middle = start + length / 2;
        (middle.saturating_sub(wide / 2).min(side - wide), wide)
    };
    let (x, width) = axis(hole.x, hole.width, size.0);
    let (y, height) = axis(hole.y, hole.height, size.1);
    Area {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_sees_the_hole_and_what_is_around_it() {
        let hole = Area {
            x: 900,
            y: 10,
            width: 300,
            height: 100,
        };
        let seen = view(hole, (4000, 3000));
        assert_eq!((seen.width, seen.height), (660, 660));
        assert!(seen.x < 900 && seen.right() > 1200 && seen.y == 0);
        let small = view(hole, (1300, 200));
        assert_eq!((small.height, small.right()), (200, 1300));
    }

    #[test]
    fn nothing_covered_is_nothing_to_do() {
        let pixels = RgbaImage::new(20, 20);
        let made = filled(&pixels, &Mask::empty(20, 20), &Job::default());
        assert_eq!(made.unwrap(), None);
    }

    #[test]
    fn a_spot_on_an_even_wall_is_gone() {
        use image::Rgba;
        if !Model::Inpaint.is_there() {
            return;
        }
        let wall = Rgba([180, 170, 150, 255]);
        let mut pixels = RgbaImage::from_pixel(300, 200, wall);
        for x in 140..160 {
            for y in 90..110 {
                pixels.put_pixel(x, y, Rgba([20, 20, 200, 255]));
            }
        }
        let cover = Mask::rectangle((300, 200), (136., 86., 164., 114.));
        let (area, new) = filled(&pixels, &cover, &Job::default()).unwrap().unwrap();
        let middle = new.get_pixel(150 - area.x, 100 - area.y).0;
        for (a, b) in middle.iter().zip(wall.0) {
            assert!(a.abs_diff(b) < 20, "{middle:?}");
        }
    }
}
