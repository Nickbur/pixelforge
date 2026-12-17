//! Pixels lifted off the picture: pasted, cut out with the Move tool, or text
//! not fixed yet (spec SL-05, SL-10, PT-07). They can be moved, scaled and
//! turned any number of times without losing anything, and are drawn into the
//! picture once, at the end. A layer keeps them after that as its
//! [`Original`], when the drawing loses something.

use super::Area;
use super::job::Job;
use super::mask::Mask;
use super::original::Original;
use super::sample::{Method, Sampler, draw, over};
use crate::picture::tiles::Pyramid;
use image::{Rgba, RgbaImage};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Floating {
    /// The pixels and their halves, for seeing them small.
    pyramid: Pyramid,
    /// Where the middle lies on the picture.
    pub centre: (f64, f64),
    pub scale: f64,
    /// Clockwise, in degrees.
    pub angle: f64,
    /// Left and right are exchanged, before they are turned.
    pub mirrored: bool,
}

impl PartialEq for Floating {
    fn eq(&self, other: &Floating) -> bool {
        Arc::ptr_eq(self.pixels(), other.pixels())
            && self.centre == other.centre
            && self.scale == other.scale
            && self.angle == other.angle
            && self.mirrored == other.mirrored
    }
}

impl Floating {
    /// Pixels with their top left corner at `corner`.
    pub fn at_corner(pixels: impl Into<Arc<RgbaImage>>, corner: (f64, f64)) -> Floating {
        let pixels = pixels.into();
        let (width, height) = pixels.dimensions();
        Floating {
            centre: (
                corner.0 + f64::from(width) / 2.,
                corner.1 + f64::from(height) / 2.,
            ),
            pyramid: Pyramid::build(pixels),
            scale: 1.,
            angle: 0.,
            mirrored: false,
        }
    }

    /// The pixels a layer remembers, as it shows them.
    pub fn of(original: &Original) -> Floating {
        let Original {
            ref pixels,
            centre,
            scale,
            angle,
            mirrored,
        } = *original;
        Floating {
            pyramid: Pyramid::build(pixels.clone()),
            centre,
            scale,
            angle,
            mirrored,
        }
    }

    /// The same for a layer to remember.
    pub fn original(&self) -> Original {
        Original {
            pixels: self.pixels().clone(),
            centre: self.centre,
            scale: self.scale,
            angle: self.angle,
            mirrored: self.mirrored,
        }
    }

    /// Neither scaled nor turned nor mirrored.
    pub fn is_only_moved(&self) -> bool {
        self.scale == 1. && self.angle == 0. && !self.mirrored
    }

    /// Only moved, and by whole pixels.
    fn is_on_pixels(&self) -> bool {
        let whole = |value: f64| (value - value.round()).abs() < 1e-6;
        let (left, top, ..) = self.edges();
        self.is_only_moved() && whole(left) && whole(top)
    }

    /// Every pixel is on a picture of `size` as it is.
    pub fn is_whole_on(&self, size: (u32, u32)) -> bool {
        let (left, top, right, bottom) = self.edges();
        let (width, height) = (f64::from(size.0), f64::from(size.1));
        self.is_on_pixels() && left.min(top) > -0.5 && right < width + 0.5 && bottom < height + 0.5
    }

    pub fn pixels(&self) -> &Arc<RgbaImage> {
        self.pyramid.full()
    }

    /// The four corners on the picture, clockwise from the top left one.
    pub fn corners(&self) -> [(f64, f64); 4] {
        let (width, height) = self.pixels().dimensions();
        let (x, y) = (f64::from(width) / 2., f64::from(height) / 2.);
        let (sin, cos) = self.angle.to_radians().sin_cos();
        [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(x, y)| {
            let (x, y) = (x * self.scale, y * self.scale);
            (
                self.centre.0 + x * cos - y * sin,
                self.centre.1 + x * sin + y * cos,
            )
        })
    }

    /// Left, top, right and bottom around the turned pixels.
    pub fn edges(&self) -> (f64, f64, f64, f64) {
        let corners = self.corners();
        let least =
            |side: fn(&(f64, f64)) -> f64| corners.iter().map(side).fold(f64::MAX, f64::min);
        let most = |side: fn(&(f64, f64)) -> f64| corners.iter().map(side).fold(f64::MIN, f64::max);
        (least(|c| c.0), least(|c| c.1), most(|c| c.0), most(|c| c.1))
    }

    /// The whole pixels of a picture of `size` they reach.
    pub fn area(&self, size: (u32, u32)) -> Option<Area> {
        let (left, top, right, bottom) = self.edges();
        Area::clipped(
            left.floor() as i64,
            top.floor() as i64,
            right.ceil() as i64,
            bottom.ceil() as i64,
            size,
        )
    }

    /// Where a picture point falls on the lifted pixels.
    fn inside(&self, x: f64, y: f64) -> (f64, f64) {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let (dx, dy) = (x - self.centre.0, y - self.centre.1);
        let (width, height) = self.pixels().dimensions();
        let side = if self.mirrored { -1. } else { 1. };
        (
            side * (dx * cos + dy * sin) / self.scale + f64::from(width) / 2.,
            (dy * cos - dx * sin) / self.scale + f64::from(height) / 2.,
        )
    }

    pub fn holds(&self, at: (f64, f64)) -> bool {
        let (x, y) = self.inside(at.0, at.1);
        let (width, height) = self.pixels().dimensions();
        x >= 0. && y >= 0. && x < f64::from(width) && y < f64::from(height)
    }

    /// What of the pixels falls into `area` of the picture halved `level`
    /// times, and where that is.
    pub fn drawn_in(&self, level: usize, area: Area) -> Option<(Area, RgbaImage)> {
        let step = f64::from(1u32 << level);
        let (left, top, right, bottom) = self.edges();
        let end = (area.right(), area.bottom());
        let covered = Area::clipped(
            (left / step).floor() as i64,
            (top / step).floor() as i64,
            (right / step).ceil() as i64,
            (bottom / step).ceil() as i64,
            end,
        )?
        .shared(area)?;
        if self.is_only_moved() && level < self.pyramid.depth() {
            // Only moved: its own half on the nearest pixel is what it looks
            // like, and takes no sampling.
            let corner = (
                (left / step).round() as i64 - i64::from(covered.x),
                (top / step).round() as i64 - i64::from(covered.y),
            );
            let mut drawn = RgbaImage::new(covered.width, covered.height);
            let half = self.pyramid.level(level);
            image::imageops::replace(&mut drawn, &**half, corner.0, corner.1);
            return Some((covered, drawn));
        }
        // The half next larger than what is seen, so little is averaged.
        let shrinks = (step / self.scale).log2().floor().max(0.) as usize;
        let own = shrinks.min(self.pyramid.depth() - 1);
        let half = f64::from(1u32 << own);
        let source = self.pyramid.level(own);
        let sampler = Sampler::new(source, Method::Bilinear, step / self.scale / half);
        let size = (covered.width, covered.height);
        let drawn = draw(size, &Job::default(), |x, y| {
            let (x, y) = (f64::from(covered.x) + x, f64::from(covered.y) + y);
            let (x, y) = self.inside(x * step, y * step);
            over(sampler.at(x / half, y / half), Rgba([0; 4]))
        })
        .expect("nobody cancels this job");
        Some((covered, drawn))
    }

    /// All the pixels as they will be drawn, wherever they lie.
    pub fn alone(&self, method: Method) -> RgbaImage {
        let mut moved = self.clone();
        let (left, top, ..) = self.edges();
        moved.centre.0 -= (left + 1e-6).floor();
        moved.centre.1 -= (top + 1e-6).floor();
        let (.., right, bottom) = moved.edges();
        let side = |end: f64| (end - 1e-6).ceil().max(1.) as u32;
        moved.settled(method, (side(right), side(bottom))).1
    }

    /// The pixels as they will be drawn into a picture of `size`: their corner
    /// on it, and what they are there. Only what falls on the picture is drawn
    /// anew.
    pub fn settled(&self, method: Method, size: (u32, u32)) -> ((i64, i64), RgbaImage) {
        let (left, top, right, bottom) = self.edges();
        if self.is_on_pixels() {
            return (
                (left.round() as i64, top.round() as i64),
                self.pixels().as_ref().clone(),
            );
        }
        // A hair of rounding must not add an empty column.
        let Some(area) = Area::clipped(
            (left + 1e-6).floor() as i64,
            (top + 1e-6).floor() as i64,
            (right - 1e-6).ceil() as i64,
            (bottom - 1e-6).ceil() as i64,
            size,
        ) else {
            return ((0, 0), RgbaImage::new(1, 1));
        };
        let (left, top) = (f64::from(area.x), f64::from(area.y));
        let sampler = Sampler::new(self.pixels(), method, 1. / self.scale);
        let drawn = draw((area.width, area.height), &Job::default(), |x, y| {
            let (x, y) = self.inside(x + left, y + top);
            over(sampler.at(x, y), Rgba([0; 4]))
        })
        .expect("nobody cancels this job");
        ((i64::from(area.x), i64::from(area.y)), drawn)
    }
}

/// The selected pixels of a picture, as far as each is selected, and where
/// they lie. Without a selection it is all there is.
pub fn lift(pixels: &RgbaImage, selection: Option<&Mask>) -> Option<(Area, RgbaImage)> {
    let area = match selection {
        Some(mask) => mask.bounds()?,
        None => super::layers::content(pixels)?,
    };
    let mut lifted = super::fill::crop(pixels, area);
    if let Some(mask) = selection {
        keep_selected(&mut lifted, area, mask);
    }
    Some((area, lifted))
}

/// Leave of pixels that lie at `area` only what is selected.
pub fn keep_selected(pixels: &mut RgbaImage, area: Area, mask: &Mask) {
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let part = u32::from(mask.at(area.x + x, area.y + y));
        pixel.0[3] = ((u32::from(pixel.0[3]) * part + 127) / 255) as u8;
        if pixel.0[3] == 0 {
            *pixel = Rgba([0; 4]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::coordinates;

    #[test]
    fn pixels_only_moved_stay_exactly_as_they_were() {
        let picture = coordinates(8, 5);
        let mut floating = Floating::at_corner(picture.clone(), (3., 4.));
        let settled = floating.settled(Method::Bicubic, (20, 20));
        assert_eq!(settled, ((3, 4), picture.clone()));
        floating.centre.0 -= 10.;
        let settled = floating.settled(Method::Bicubic, (20, 20));
        assert_eq!(settled, ((-7, 4), picture));
        assert!(floating.holds((-6.5, 4.5)) && !floating.holds((1.5, 4.5)));
    }

    #[test]
    fn scaled_and_turned_pixels_take_their_new_place() {
        let red = RgbaImage::from_pixel(20, 10, Rgba([255, 0, 0, 255]));
        let mut floating = Floating::at_corner(red, (20., 20.));
        floating.scale = 2.;
        assert_eq!(floating.edges(), (10., 15., 50., 35.));
        floating.angle = 90.;
        let ((x, y), drawn) = floating.settled(Method::Bilinear, (100, 100));
        assert!((x, y) == (20, 5) && drawn.width().abs_diff(20) <= 1);
        assert!(drawn.height().abs_diff(40) <= 1);
        let middle = drawn.get_pixel(drawn.width() / 2, drawn.height() / 2);
        assert_eq!(middle.0, [255, 0, 0, 255]);
        assert!(floating.holds((30., 44.)) && !floating.holds((44., 25.)));
        // What lies beside the picture is not drawn.
        let ((x, y), drawn) = floating.settled(Method::Bilinear, (100, 30));
        assert_eq!(((x, y), drawn.height()), ((20, 5), 25));
        let (_, drawn) = floating.settled(Method::Bilinear, (10, 100));
        assert_eq!(drawn, RgbaImage::new(1, 1));
    }

    #[test]
    fn mirrored_pixels_are_seen_and_drawn_the_other_way_round() {
        let mut floating = Floating::at_corner(coordinates(8, 4), (2., 1.));
        floating.mirrored = true;
        let (corner, drawn) = floating.settled(Method::Bilinear, (20, 20));
        assert_eq!((corner, drawn.dimensions()), ((2, 1), (8, 4)));
        assert_eq!(drawn.get_pixel(0, 3).0, [7, 3, 0, 255]);
        let (held, seen) = floating.drawn_in(0, Area::whole(20, 20)).unwrap();
        assert_eq!((held.x, held.y), (2, 1));
        assert_eq!(seen.get_pixel(7, 0).0, [0, 0, 0, 255]);
        assert!(!floating.is_only_moved() && !floating.is_whole_on((20, 20)));
    }

    #[test]
    fn the_part_in_view_is_drawn_at_the_size_it_is_seen() {
        let mut floating = Floating::at_corner(coordinates(40, 20), (10., 6.));
        let view = Area {
            x: 0,
            y: 8,
            width: 30,
            height: 100,
        };
        let (held, drawn) = floating.drawn_in(0, view).unwrap();
        assert_eq!((held.x, held.y, held.width, held.height), (10, 8, 20, 18));
        assert_eq!(drawn.get_pixel(3, 4).0, [3, 6, 0, 255]);
        // Smaller than its own halves go: it is sampled.
        let (held, drawn) = floating.drawn_in(1, Area::whole(100, 100)).unwrap();
        assert_eq!((held.x, held.y, held.width, held.height), (5, 3, 20, 10));
        let [r, g, _, a] = drawn.get_pixel(4, 5).0;
        assert!(
            r.abs_diff(9) <= 1 && g.abs_diff(11) <= 1 && a == 255,
            "{r} {g}"
        );
        floating.scale = 2.;
        let (held, drawn) = floating.drawn_in(0, Area::whole(100, 100)).unwrap();
        assert_eq!((held.x, held.y, held.width, held.height), (0, 0, 70, 36));
        assert!(drawn.get_pixel(60, 30).0[0] > 30);
        floating.centre = (-500., 0.);
        assert!(floating.drawn_in(0, view).is_none());
    }

    #[test]
    fn lifting_takes_what_is_selected_and_as_far_as_it_is() {
        let picture = coordinates(10, 10);
        let (area, whole) = lift(&picture, None).unwrap();
        assert_eq!((area, whole), (Area::whole(10, 10), picture.clone()));
        let mut sparse = RgbaImage::new(10, 10);
        sparse.put_pixel(4, 2, Rgba([9, 9, 9, 40]));
        sparse.put_pixel(6, 5, Rgba([9, 9, 9, 255]));
        let (area, _) = lift(&sparse, None).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (4, 2, 3, 4));
        assert!(lift(&RgbaImage::new(10, 10), None).is_none());
        let mut bytes = vec![0; 100];
        bytes[33] = 255;
        bytes[34] = 128;
        let mask = Mask::from_bytes(10, 10, bytes).unwrap();
        let (area, part) = lift(&picture, Some(&mask)).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (3, 3, 2, 1));
        assert_eq!(part.get_pixel(0, 0).0, [3, 3, 0, 255]);
        assert_eq!(part.get_pixel(1, 0).0, [4, 3, 0, 128]);
        assert!(lift(&picture, Some(&Mask::empty(10, 10))).is_none());
    }
}
