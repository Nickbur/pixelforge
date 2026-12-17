//! A selection (spec section 4): how much of every pixel is selected, from 0
//! to 255. Painting, filters and fills all go through it.

use super::Area;
use super::plane::{blur, distances};
use image::RgbaImage;
use rayon::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

/// What a new selection does to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combine {
    Replace,
    Add,
    Subtract,
    Intersect,
}

/// Half selected: from here a pixel counts as inside.
const HALF: u8 = 128;

/// Lines per pixel row when a slanted edge is drawn.
const SUBROWS: usize = 8;

impl Mask {
    pub fn empty(width: u32, height: u32) -> Mask {
        Mask {
            width,
            height,
            data: vec![0; width as usize * height as usize],
        }
    }

    pub fn all(width: u32, height: u32) -> Mask {
        let mut mask = Mask::empty(width, height);
        mask.data.fill(255);
        mask
    }

    /// A mask from its bytes, a row after a row.
    pub fn from_bytes(width: u32, height: u32, data: Vec<u8>) -> Option<Mask> {
        (data.len() == width as usize * height as usize).then_some(Mask {
            width,
            height,
            data,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub fn at(&self, x: u32, y: u32) -> u8 {
        self.data[y as usize * self.width as usize + x as usize]
    }

    pub fn row(&self, y: u32) -> &[u8] {
        let start = y as usize * self.width as usize;
        &self.data[start..start + self.width as usize]
    }

    /// What a saved selection, or any picture, selects: its opaque parts when it
    /// has clear ones, its light parts when not.
    pub fn of_picture(pixels: &RgbaImage) -> Mask {
        let clear = pixels.as_raw().par_chunks(4).any(|pixel| pixel[3] < 255);
        let data = pixels
            .as_raw()
            .par_chunks(4)
            .map(|pixel| {
                if clear {
                    return pixel[3];
                }
                let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(f32::from);
                (0.299 * r + 0.587 * g + 0.114 * b).round() as u8
            })
            .collect();
        Mask {
            data,
            width: pixels.width(),
            height: pixels.height(),
        }
    }

    /// The mask as a grey picture, for painting on it like on any other.
    pub fn to_picture(&self) -> RgbaImage {
        let bytes = self.data.iter().flat_map(|v| [*v, *v, *v, 255]).collect();
        RgbaImage::from_raw(self.width, self.height, bytes).expect("four bytes a pixel")
    }

    /// Take one rectangle back from the grey picture.
    pub fn take_from(&mut self, picture: &RgbaImage, area: Area) {
        for y in area.y..area.bottom() {
            let start = y as usize * self.width as usize;
            for x in area.x..area.right() {
                self.data[start + x as usize] = picture.get_pixel(x, y).0[0];
            }
        }
    }

    /// Left, top, right and bottom in picture pixels.
    pub fn rectangle(size: (u32, u32), edges: (f64, f64, f64, f64)) -> Mask {
        let (left, top, right, bottom) = edges;
        let corners = [(left, top), (right, top), (right, bottom), (left, bottom)];
        Mask::polygon(size, &corners)
    }

    pub fn ellipse(size: (u32, u32), edges: (f64, f64, f64, f64)) -> Mask {
        let (left, top, right, bottom) = edges;
        let (middle_x, middle_y) = ((left + right) / 2., (top + bottom) / 2.);
        let (across, down) = ((right - left) / 2., (bottom - top) / 2.);
        Mask::scan(size, top, bottom, |y| {
            let part = (y - middle_y) / down;
            let reach = across * (1. - part * part).max(0.).sqrt();
            vec![middle_x - reach, middle_x + reach]
        })
    }

    /// The inside of a closed line; where it crosses itself, the even-odd
    /// rule decides.
    pub fn polygon(size: (u32, u32), points: &[(f64, f64)]) -> Mask {
        if points.len() < 3 {
            return Mask::empty(size.0, size.1);
        }
        let top = points.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        let bottom = points.iter().map(|p| p.1).fold(f64::MIN, f64::max);
        Mask::scan(size, top, bottom, |y| {
            let mut crossings: Vec<f64> = points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .filter(|(a, b)| (a.1 <= y) != (b.1 <= y))
                .map(|(a, b)| a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0))
                .collect();
            crossings.sort_by(f64::total_cmp);
            crossings
        })
    }

    /// Fill between the pairs of crossings every line gives, with the edges
    /// covered by as much as they cover.
    fn scan(
        size: (u32, u32),
        top: f64,
        bottom: f64,
        crossings: impl Fn(f64) -> Vec<f64> + Sync,
    ) -> Mask {
        let mut mask = Mask::empty(size.0, size.1);
        let width = size.0 as usize;
        let share = 1. / SUBROWS as f32;
        mask.data
            .par_chunks_mut(width.max(1))
            .enumerate()
            .filter(|(row, _)| *row as f64 + 1. > top && (*row as f64) < bottom)
            .for_each(|(row, line)| {
                let mut cover = vec![0f32; width];
                for sub in 0..SUBROWS {
                    let y = row as f64 + (sub as f64 + 0.5) / SUBROWS as f64;
                    if y < top || y >= bottom {
                        continue;
                    }
                    for pair in crossings(y).as_chunks::<2>().0 {
                        add_span(&mut cover, pair[0], pair[1], share);
                    }
                }
                for (value, cover) in line.iter_mut().zip(cover) {
                    *value = (cover.min(1.) * 255.).round() as u8;
                }
            });
        mask
    }

    /// The pixels like the one at `seed` (spec SL-03, SL-04): the touching
    /// ones, or all of them in the picture.
    pub fn similar(pixels: &RgbaImage, seed: (u32, u32), tolerance: u8, touching: bool) -> Mask {
        let (width, height) = pixels.dimensions();
        let wanted = pixels.get_pixel(seed.0, seed.1).0;
        let alike: Vec<bool> = pixels
            .as_raw()
            .par_chunks_exact(4)
            .map(|pixel| {
                pixel
                    .iter()
                    .zip(wanted)
                    .all(|(a, b)| a.abs_diff(b) <= tolerance)
            })
            .collect();
        let mut mask = Mask::empty(width, height);
        if !touching {
            mask.data
                .par_iter_mut()
                .zip(&alike)
                .for_each(|(value, alike)| *value = if *alike { 255 } else { 0 });
            return mask;
        }
        let width = width as usize;
        let mut waiting = vec![(seed.0 as usize, seed.1 as usize)];
        while let Some((x, y)) = waiting.pop() {
            let start = y * width;
            if mask.data[start + x] != 0 || !alike[start + x] {
                continue;
            }
            let mut left = x;
            while left > 0 && alike[start + left - 1] && mask.data[start + left - 1] == 0 {
                left -= 1;
            }
            let mut right = x + 1;
            while right < width && alike[start + right] && mask.data[start + right] == 0 {
                right += 1;
            }
            mask.data[start + left..start + right].fill(255);
            let rows = [
                y.checked_sub(1),
                Some(y + 1).filter(|y| *y < height as usize),
            ];
            for next in rows.into_iter().flatten() {
                // One seed for every run of like pixels in the next row.
                let mut open = false;
                for column in left..right {
                    let at = next * width + column;
                    let free = alike[at] && mask.data[at] == 0;
                    if free && !open {
                        waiting.push((column, next));
                    }
                    open = free;
                }
            }
        }
        mask
    }

    pub fn combined(&self, how: Combine, new: &Mask) -> Mask {
        let join = |old: u8, new: u8| match how {
            Combine::Replace => new,
            Combine::Add => old.max(new),
            Combine::Subtract => old.min(255 - new),
            Combine::Intersect => old.min(new),
        };
        self.map(|index, old| join(old, new.data[index]))
    }

    pub fn inverted(&self) -> Mask {
        self.map(|_, value| 255 - value)
    }

    fn map(&self, change: impl Fn(usize, u8) -> u8 + Sync) -> Mask {
        Mask {
            width: self.width,
            height: self.height,
            data: self
                .data
                .par_iter()
                .enumerate()
                .map(|(index, value)| change(index, *value))
                .collect(),
        }
    }

    /// The selection moved, scaled and turned around its own middle (the Move
    /// tool's "Frame only").
    pub fn moved(&self, shift: (f64, f64), scale: f64, degrees: f64) -> Mask {
        let Some(area) = self.bounds() else {
            return self.clone();
        };
        let middle = (
            f64::from(area.x) + f64::from(area.width) / 2.,
            f64::from(area.y) + f64::from(area.height) / 2.,
        );
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (width, height) = (i64::from(self.width), i64::from(self.height));
        let value = |x: i64, y: i64| {
            let inside = x >= 0 && y >= 0 && x < width && y < height;
            if inside {
                f64::from(self.at(x as u32, y as u32))
            } else {
                0.
            }
        };
        self.map(|index, _| {
            let x = (index % self.width as usize) as f64 + 0.5 - middle.0 - shift.0;
            let y = (index / self.width as usize) as f64 + 0.5 - middle.1 - shift.1;
            let from = (
                (x * cos + y * sin) / scale + middle.0 - 0.5,
                (y * cos - x * sin) / scale + middle.1 - 0.5,
            );
            let (left, top) = (from.0.floor(), from.1.floor());
            let (right, down) = (from.0 - left, from.1 - top);
            let (left, top) = (left as i64, top as i64);
            let upper = value(left, top) * (1. - right) + value(left + 1, top) * right;
            let lower = value(left, top + 1) * (1. - right) + value(left + 1, top + 1) * right;
            (upper * (1. - down) + lower * down).round() as u8
        })
    }

    /// The rectangle around everything selected, or `None` when nothing is.
    pub fn bounds(&self) -> Option<Area> {
        let rows: Vec<Option<(usize, usize)>> = self
            .data
            .par_chunks(self.width.max(1) as usize)
            .map(|row| {
                let first = row.iter().position(|value| *value > 0)?;
                let last = row.iter().rposition(|value| *value > 0)?;
                Some((first, last))
            })
            .collect();
        let top = rows.iter().position(Option::is_some)?;
        let bottom = rows.iter().rposition(Option::is_some)?;
        let (mut left, mut right) = (usize::MAX, 0);
        for (first, last) in rows.iter().flatten() {
            left = left.min(*first);
            right = right.max(*last);
        }
        Some(Area {
            x: left as u32,
            y: top as u32,
            width: (right - left + 1) as u32,
            height: (bottom - top + 1) as u32,
        })
    }

    fn blurred(&self, sigma: f32) -> Vec<f32> {
        let mut data: Vec<f32> = self.data.par_iter().map(|v| f32::from(*v)).collect();
        blur(&mut data, self.width as usize, sigma);
        data
    }

    /// Soften the edge over about `radius` pixels to each side (spec SL-06).
    pub fn feathered(&self, radius: f32) -> Mask {
        let soft = self.blurred(radius / 2.);
        self.map(|index, _| soft[index].round().clamp(0., 255.) as u8)
    }

    pub fn grown(&self, radius: f32) -> Mask {
        let inside: Vec<bool> = self.data.par_iter().map(|v| *v >= HALF).collect();
        if !inside.contains(&true) {
            return self.clone();
        }
        let field = distances(&inside, self.width as usize);
        self.map(|index, old| {
            let cover = (radius + 1. - field[index]).clamp(0., 1.);
            old.max((cover * 255.).round() as u8)
        })
    }

    /// The edge moves in, except where the picture itself ends.
    pub fn shrunk(&self, radius: f32) -> Mask {
        self.inverted().grown(radius).inverted()
    }

    /// Only a band along the edge, half of `width` to each side. Where the
    /// selection ends with the picture, that end is an edge too.
    pub fn bordered(&self, width: f32) -> Mask {
        let half = width / 2.;
        let wide = self.framed();
        let band = wide
            .grown(half)
            .combined(Combine::Subtract, &wide.shrunk(half));
        let columns = band.width as usize;
        let data = band
            .data
            .par_chunks(columns)
            .skip(1)
            .take(self.height as usize)
            .flat_map_iter(|row| row[1..columns - 1].iter().copied())
            .collect();
        Mask { data, ..*self }
    }

    /// The same selection with a row of nothing around the picture.
    fn framed(&self) -> Mask {
        let mut wide = Mask::empty(self.width + 2, self.height + 2);
        let columns = wide.width as usize;
        for y in 0..self.height {
            let start = (y as usize + 1) * columns + 1;
            wide.data[start..start + self.width as usize].copy_from_slice(self.row(y));
        }
        wide
    }

    /// Round off corners and close notches smaller than `radius`.
    pub fn smoothed(&self, radius: f32) -> Mask {
        // How much steeper than the blur the new edge is: about a pixel wide.
        let steep = (radius * 1.25).max(1.);
        let soft = self.blurred(radius / 2.);
        self.map(|index, _| ((soft[index] - 127.5) * steep + 127.5).clamp(0., 255.) as u8)
    }
}

/// Add `share` to the pixels between two places on a row, and a part of it to
/// the two pixels the places fall into.
fn add_span(cover: &mut [f32], from: f64, to: f64, share: f32) {
    let width = cover.len() as f64;
    let (from, to) = (from.clamp(0., width), to.clamp(0., width));
    if to <= from {
        return;
    }
    let (first, last) = (from.floor() as usize, (to.ceil() as usize).min(cover.len()));
    for (index, value) in cover.iter_mut().enumerate().take(last).skip(first) {
        let left = from.max(index as f64);
        let right = to.min(index as f64 + 1.);
        *value += (right - left) as f32 * share;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const SIZE: (u32, u32) = (20, 12);

    fn sum(mask: &Mask) -> f64 {
        mask.bytes().iter().map(|v| f64::from(*v) / 255.).sum()
    }

    #[test]
    fn a_rectangle_takes_whole_pixels_and_parts_of_its_edges() {
        let mask = Mask::rectangle(SIZE, (2., 3., 6., 8.));
        assert_eq!(sum(&mask), 20.);
        let area = mask.bounds().unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (2, 3, 4, 5));
        let part = Mask::rectangle(SIZE, (2.5, 3., 6., 4.));
        assert_eq!((part.at(2, 3), part.at(3, 3)), (128, 255));
        assert_eq!(Mask::empty(5, 5).bounds(), None);
        assert_eq!(
            Mask::rectangle(SIZE, (-9., -9., 99., 99.)),
            Mask::all(20, 12)
        );
    }

    #[test]
    fn an_ellipse_covers_its_area_with_a_smooth_edge() {
        let mask = Mask::ellipse((100, 80), (10., 10., 90., 70.));
        let expected = std::f64::consts::PI * 40. * 30.;
        assert!((sum(&mask) - expected).abs() < expected * 0.005);
        assert!(mask.bytes().iter().any(|v| *v > 0 && *v < 255));
        assert_eq!((mask.at(50, 40), mask.at(11, 11)), (255, 0));
    }

    #[test]
    fn a_line_that_crosses_itself_leaves_a_hole() {
        let star = [(0., 0.), (12., 0.), (12., 12.), (0., 12.), (0., 0.)];
        let hole = [(4., 4.), (8., 4.), (8., 8.), (4., 8.), (4., 4.)];
        let line: Vec<_> = star.iter().chain(&hole).copied().collect();
        let mask = Mask::polygon(SIZE, &line);
        assert_eq!((mask.at(1, 6), mask.at(6, 6)), (255, 0));
        assert_eq!(Mask::polygon(SIZE, &line[..2]), Mask::empty(20, 12));
    }

    #[test]
    fn selections_add_subtract_and_meet() {
        let left = Mask::rectangle(SIZE, (0., 0., 10., 12.));
        let middle = Mask::rectangle(SIZE, (5., 0., 15., 12.));
        let columns = |how| sum(&left.combined(how, &middle)) / 12.;
        assert_eq!(columns(Combine::Replace), 10.);
        assert_eq!(columns(Combine::Add), 15.);
        assert_eq!(columns(Combine::Subtract), 5.);
        assert_eq!(columns(Combine::Intersect), 5.);
        assert_eq!(sum(&left.inverted()) / 12., 10.);
    }

    #[test]
    fn the_wand_stops_at_another_colour() {
        let mut picture = RgbaImage::from_pixel(20, 12, Rgba([100, 100, 100, 255]));
        for y in 0..12 {
            picture.put_pixel(9, y, Rgba([200, 100, 100, 255]));
            picture.put_pixel(3, y, Rgba([110, 100, 100, 255]));
        }
        let touching = Mask::similar(&picture, (0, 0), 20, true);
        assert_eq!(sum(&touching), 9. * 12.);
        assert_eq!(sum(&Mask::similar(&picture, (0, 0), 20, false)), 19. * 12.);
        assert_eq!(sum(&Mask::similar(&picture, (0, 0), 5, true)), 3. * 12.);
        assert_eq!(sum(&Mask::similar(&picture, (9, 4), 0, true)), 12.);
    }

    #[test]
    fn the_wand_finds_its_way_around_a_wall() {
        let mut picture = RgbaImage::from_pixel(9, 9, Rgba([0, 0, 0, 255]));
        for step in 0..8 {
            picture.put_pixel(4, step, Rgba([255, 255, 255, 255]));
        }
        let mask = Mask::similar(&picture, (0, 0), 0, true);
        assert_eq!((mask.at(8, 0), mask.at(4, 0)), (255, 0));
        assert_eq!(sum(&mask), 81. - 8.);
    }

    #[test]
    fn edges_move_out_and_in_by_pixels() {
        let mask = Mask::rectangle((40, 40), (10., 10., 30., 30.));
        let grown = mask.grown(3.).bounds().unwrap();
        assert_eq!((grown.x, grown.width), (7, 26));
        let shrunk = mask.shrunk(3.).bounds().unwrap();
        assert_eq!((shrunk.x, shrunk.width), (13, 14));
        let band = mask.bordered(4.);
        assert_eq!(
            (band.at(20, 20), band.at(10, 20), band.at(8, 20)),
            (0, 255, 255)
        );
        assert_eq!(Mask::all(9, 9).shrunk(2.), Mask::all(9, 9));
        let frame = Mask::all(20, 20).bordered(4.);
        assert_eq!(
            (frame.at(0, 9), frame.at(1, 9), frame.at(9, 9)),
            (255, 255, 0)
        );
        assert_eq!(Mask::empty(9, 9).grown(2.), Mask::empty(9, 9));
    }

    #[test]
    fn a_feather_is_half_at_the_old_edge_and_smoothing_cuts_corners() {
        let mask = Mask::rectangle((60, 60), (20., 0., 60., 60.));
        let soft = mask.feathered(10.);
        assert!(soft.at(19, 30).abs_diff(soft.at(20, 30)) < 30);
        assert!((100..156).contains(&soft.at(20, 30)));
        assert!(soft.at(12, 30) > 0 && soft.at(2, 30) == 0);
        let square = Mask::rectangle((60, 60), (20., 20., 40., 40.));
        let round = square.smoothed(12.);
        assert_eq!((round.at(20, 20), round.at(30, 30)), (0, 255));
    }

    #[test]
    fn a_selection_moves_scales_and_turns_by_itself() {
        let mask = Mask::rectangle((60, 60), (20., 25., 40., 35.));
        assert_eq!(mask.moved((0., 0.), 1., 0.), mask);
        let moved = mask.moved((5., -3.), 1., 0.);
        assert_eq!(moved, Mask::rectangle((60, 60), (25., 22., 45., 32.)));
        let half = mask.moved((0., 0.), 0.5, 0.).bounds().unwrap();
        assert!((half.width, half.height) == (10, 6) || half.width.abs_diff(10) <= 1);
        let turned = mask.moved((0., 0.), 1., 90.).bounds().unwrap();
        assert!(turned.height.abs_diff(20) <= 1 && turned.width.abs_diff(10) <= 1);
        assert_eq!(Mask::empty(5, 5).moved((1., 1.), 1., 0.), Mask::empty(5, 5));
    }

    #[test]
    fn a_mask_is_read_back_from_its_bytes() {
        let mask = Mask::ellipse(SIZE, (1., 1., 9., 9.));
        let again = Mask::from_bytes(20, 12, mask.bytes().to_vec()).unwrap();
        assert_eq!((again.size(), again.row(4)), (SIZE, mask.row(4)));
        assert_eq!(again, mask);
        assert_eq!(Mask::from_bytes(20, 12, vec![0; 3]), None);
    }
}
