//! Filling: one colour, a pattern or a gradient over a selection or an area
//! of like pixels (spec PT-04, PT-05, SL-07), and everything else that lays a
//! drawn layer over the picture.

use super::Area;
use super::mask::Mask;
use super::paint::{Paint, lay};
use super::sample::over;
use image::{Rgba, RgbaImage};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Linear,
    Radial,
    Conical,
}

/// What lies past the two ends of a gradient.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Past {
    Hold,
    Repeat,
    Mirror,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub shape: Shape,
    pub past: Past,
    pub from: (f64, f64),
    pub to: (f64, f64),
    pub colours: (Rgba<u8>, Rgba<u8>),
}

impl Gradient {
    pub fn at(&self, x: f64, y: f64) -> Rgba<u8> {
        let (dx, dy) = (self.to.0 - self.from.0, self.to.1 - self.from.1);
        let (px, py) = (x - self.from.0, y - self.from.1);
        let length = dx.hypot(dy).max(1e-6);
        let place = match self.shape {
            Shape::Linear => (px * dx + py * dy) / (length * length),
            Shape::Radial => px.hypot(py) / length,
            Shape::Conical => {
                let turn = py.atan2(px) - dy.atan2(dx);
                turn.rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU
            }
        };
        let place = match self.past {
            Past::Hold => place.clamp(0., 1.),
            Past::Repeat => place.rem_euclid(1.),
            Past::Mirror => {
                let twice = place.rem_euclid(2.);
                if twice > 1. { 2. - twice } else { twice }
            }
        };
        let (from, to) = (self.colours.0.0, self.colours.1.0);
        Rgba([0, 1, 2, 3].map(|channel| {
            let (a, b) = (f64::from(from[channel]), f64::from(to[channel]));
            (a + (b - a) * place).round() as u8
        }))
    }
}

/// The picture under `mask` with paint laid on it; the answer is the changed
/// rectangle, to be put over the picture.
pub fn fill(
    pixels: &RgbaImage,
    mask: &Mask,
    opacity: f32,
    paint: impl Fn(u32, u32) -> Paint + Sync,
) -> Option<(Area, RgbaImage)> {
    let area = mask.bounds()?;
    let mut out = crop(pixels, area);
    out.par_chunks_mut(area.width as usize * 4)
        .enumerate()
        .for_each(|(row, line)| {
            let y = area.y + row as u32;
            let chosen = mask.row(y);
            for (pixel, x) in line.as_chunks_mut::<4>().0.iter_mut().zip(area.x..) {
                let part = f32::from(chosen[x as usize]) / 255. * opacity;
                *pixel = lay(paint(x, y), part, Rgba(*pixel)).0;
            }
        });
    Some((area, out))
}

/// Mix a changed copy of one rectangle into the picture by the selection:
/// what a filter does inside one.
pub fn through(
    pixels: &RgbaImage,
    changed: &RgbaImage,
    area: Area,
    selection: Option<&Mask>,
) -> RgbaImage {
    let Some(mask) = selection else {
        return changed.clone();
    };
    let mut out = changed.clone();
    out.par_chunks_mut(area.width as usize * 4)
        .enumerate()
        .for_each(|(row, line)| {
            let y = area.y + row as u32;
            let chosen = mask.row(y);
            for (pixel, x) in line.as_chunks_mut::<4>().0.iter_mut().zip(area.x..) {
                let part = f32::from(chosen[x as usize]) / 255.;
                if part >= 1. {
                    continue;
                }
                let old = pixels.get_pixel(x, y).0;
                *pixel = mix(old, *pixel, part);
            }
        });
    out
}

/// Between two pixels by their alpha, so a clear one adds no colour.
fn mix(old: [u8; 4], new: [u8; 4], part: f32) -> [u8; 4] {
    let (a, b) = (f32::from(old[3]) * (1. - part), f32::from(new[3]) * part);
    let total = a + b;
    if total <= 0. {
        return [0; 4];
    }
    let channel = |index: usize| {
        let sum = f32::from(old[index]) * a + f32::from(new[index]) * b;
        (sum / total).round() as u8
    };
    [channel(0), channel(1), channel(2), total.round() as u8]
}

/// Lay a drawn picture over this one with its corner at `place`, through the
/// selection. Shapes, text and pasted pixels end here.
pub fn lay_over(
    pixels: &RgbaImage,
    layer: &RgbaImage,
    place: (i64, i64),
    opacity: f32,
    selection: Option<&Mask>,
) -> Option<(Area, RgbaImage)> {
    let area = Area::clipped(
        place.0,
        place.1,
        place.0 + i64::from(layer.width()),
        place.1 + i64::from(layer.height()),
        pixels.dimensions(),
    )?;
    let mut out = crop(pixels, area);
    out.par_chunks_mut(area.width as usize * 4)
        .enumerate()
        .for_each(|(row, line)| {
            let y = area.y + row as u32;
            let chosen = selection.map(|mask| mask.row(y));
            let from = (i64::from(y) - place.1) as u32;
            for (pixel, x) in line.as_chunks_mut::<4>().0.iter_mut().zip(area.x..) {
                let colour = layer.get_pixel((i64::from(x) - place.0) as u32, from).0;
                let inside = chosen.map_or(1., |row| f32::from(row[x as usize]) / 255.);
                let alpha = f32::from(colour[3]) / 255. * opacity * inside;
                if alpha > 0. {
                    let [r, g, b, _] = colour.map(f32::from);
                    let colour = [r * alpha, g * alpha, b * alpha, 255. * alpha];
                    *pixel = over(colour, Rgba(*pixel)).0;
                }
            }
        });
    Some((area, out))
}

pub fn crop(pixels: &RgbaImage, area: Area) -> RgbaImage {
    image::imageops::crop_imm(pixels, area.x, area.y, area.width, area.height).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
    const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);

    fn gradient(shape: Shape, past: Past) -> Gradient {
        Gradient {
            shape,
            past,
            from: (10., 0.),
            to: (20., 0.),
            colours: (BLACK, WHITE),
        }
    }

    #[test]
    fn gradients_run_between_their_ends() {
        let level = |shape, past, x, y| gradient(shape, past).at(x, y).0[0];
        use {Past::*, Shape::*};
        assert_eq!(level(Linear, Hold, 5., 9.), 0);
        assert_eq!(level(Linear, Hold, 15., 99.), 128);
        assert_eq!(level(Linear, Hold, 30., 0.), 255);
        assert_eq!(level(Linear, Repeat, 22., 0.), 51);
        assert_eq!(level(Linear, Mirror, 22., 0.), 204);
        assert_eq!(level(Linear, Mirror, 8., 0.), 51);
        assert_eq!(level(Radial, Hold, 10., 5.), 128);
        assert_eq!(level(Conical, Hold, 5., 0.), 128);
        assert_eq!(level(Conical, Hold, 10., 5.), 64);
    }

    #[test]
    fn a_fill_stays_inside_the_mask() {
        let picture = RgbaImage::from_pixel(20, 10, WHITE);
        let mask = Mask::rectangle((20, 10), (4., 2., 8., 6.));
        let (area, filled) = fill(&picture, &mask, 0.5, |_, _| Paint::Colour(BLACK)).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (4, 2, 4, 4));
        assert!(filled.pixels().all(|pixel| pixel.0 == [128, 128, 128, 255]));
        let none = Mask::empty(20, 10);
        assert!(fill(&picture, &none, 1., |_, _| Paint::Clear).is_none());
    }

    #[test]
    fn a_filter_shows_by_as_much_as_is_selected() {
        let picture = RgbaImage::from_pixel(3, 1, Rgba([100, 0, 0, 255]));
        let changed = RgbaImage::from_pixel(3, 1, Rgba([200, 0, 0, 255]));
        let mask = Mask::from_bytes(3, 1, vec![0, 128, 255]).unwrap();
        let whole = Area::whole(3, 1);
        let mixed = through(&picture, &changed, whole, Some(&mask));
        let reds: Vec<u8> = mixed.pixels().map(|pixel| pixel.0[0]).collect();
        assert_eq!(reds, [100, 150, 200]);
        assert_eq!(through(&picture, &changed, whole, None), changed);
        assert_eq!(mix([9, 9, 9, 0], [80, 0, 0, 255], 0.5), [80, 0, 0, 128]);
        assert_eq!(mix([9; 4], [0; 4], 1.), [0; 4]);
    }

    #[test]
    fn a_layer_hanging_over_the_edge_is_cut() {
        let picture = RgbaImage::from_pixel(10, 10, WHITE);
        let layer = RgbaImage::from_pixel(6, 6, BLACK);
        let (area, laid) = lay_over(&picture, &layer, (-2, 7), 1., None).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (0, 7, 4, 3));
        assert!(laid.pixels().all(|pixel| *pixel == BLACK));
        let half = Mask::rectangle((10, 10), (0., 0., 2., 10.));
        let (_, laid) = lay_over(&picture, &layer, (-2, 7), 1., Some(&half)).unwrap();
        assert_eq!(
            (*laid.get_pixel(1, 0), *laid.get_pixel(2, 0)),
            (BLACK, WHITE)
        );
        assert!(lay_over(&picture, &layer, (40, 0), 1., None).is_none());
    }
}
