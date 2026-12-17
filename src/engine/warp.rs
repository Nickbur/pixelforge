//! Geometry that moves every pixel: turning by any angle (spec GE-03, GE-04),
//! perspective (GE-11), lens distortion (GE-12) and the empty margins of a
//! picture (GE-07).

use super::Area;
use super::job::{Cancelled, Job};
use super::sample::{Method, Sampler, draw, over};
use image::{Rgba, RgbaImage};
use rayon::prelude::*;

/// What becomes of the new corners of a turned picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corners {
    /// The canvas grows and takes this colour, clear included.
    Fill(Rgba<u8>),
    /// Only the largest rectangle without empty corners stays.
    CutOff,
}

/// The size of a turned picture: the box around it, or the largest rectangle
/// inside it.
pub fn turned_size(size: (u32, u32), degrees: f64, cut_off: bool) -> (u32, u32) {
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    let angle = degrees.to_radians();
    let (sin, cos) = (angle.sin().abs(), angle.cos().abs());
    let (wide, high) = if !cut_off {
        (width * cos + height * sin, width * sin + height * cos)
    } else {
        let (long, short) = (width.max(height), width.min(height));
        if short <= 2. * sin * cos * long || (sin - cos).abs() < 1e-9 {
            // Two corners touch the long sides.
            let half = short / 2.;
            if width >= height {
                (half / sin, half / cos)
            } else {
                (half / cos, half / sin)
            }
        } else {
            let part = cos * cos - sin * sin;
            (
                (width * cos - height * sin) / part,
                (height * cos - width * sin) / part,
            )
        }
    };
    // A hair of rounding must not add a column of nothing.
    let side = |length: f64| {
        if cut_off {
            (length + 1e-6).floor().max(1.) as u32
        } else {
            (length - 1e-6).ceil().max(1.) as u32
        }
    };
    (side(wide), side(high))
}

/// Turn clockwise by `degrees`.
pub fn rotate(
    pixels: &RgbaImage,
    degrees: f64,
    method: Method,
    corners: Corners,
    job: &Job,
) -> Result<RgbaImage, Cancelled> {
    let size = turned_size(pixels.dimensions(), degrees, corners == Corners::CutOff);
    let (sin, cos) = degrees.to_radians().sin_cos();
    let middle = (
        f64::from(pixels.width()) / 2.,
        f64::from(pixels.height()) / 2.,
    );
    let new_middle = (f64::from(size.0) / 2., f64::from(size.1) / 2.);
    let under = match corners {
        Corners::Fill(colour) => colour,
        Corners::CutOff => Rgba([0; 4]),
    };
    let sampler = Sampler::new(pixels, method, 1.);
    draw(size, job, |x, y| {
        let (x, y) = (x - new_middle.0, y - new_middle.1);
        let from = (x * cos + y * sin + middle.0, y * cos - x * sin + middle.1);
        over(sampler.at(from.0, from.1), under)
    })
}

/// Four corners, clockwise from the top left.
pub type Quad = [(f64, f64); 4];

/// The plane mapping that takes the unit square's corners to a quad.
#[derive(Clone, Copy, Debug)]
struct Homography([f64; 8]);

impl Homography {
    fn from_unit_square(quad: Quad) -> Homography {
        let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = quad;
        let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
        let (dx1, dy1) = (x1 - x2, y1 - y2);
        let (dx2, dy2) = (x3 - x2, y3 - y2);
        let whole = dx1 * dy2 - dx2 * dy1;
        let (g, h) = if whole.abs() < 1e-12 {
            (0., 0.)
        } else {
            ((sx * dy2 - dx2 * sy) / whole, (dx1 * sy - sx * dy1) / whole)
        };
        Homography([
            x1 - x0 + g * x1,
            x3 - x0 + h * x3,
            x0,
            y1 - y0 + g * y1,
            y3 - y0 + h * y3,
            y0,
            g,
            h,
        ])
    }

    fn map(&self, u: f64, v: f64) -> (f64, f64) {
        let [a, b, c, d, e, f, g, h] = self.0;
        let depth = g * u + h * v + 1.;
        ((a * u + b * v + c) / depth, (d * u + e * v + f) / depth)
    }
}

/// The size of a quad once it is a rectangle: as long as its longer sides.
pub fn straightened_size(quad: Quad) -> (u32, u32) {
    let length = |a: usize, b: usize| (quad[a].0 - quad[b].0).hypot(quad[a].1 - quad[b].1);
    let side = |length: f64| length.round().max(1.) as u32;
    (
        side(length(0, 1).max(length(3, 2))),
        side(length(0, 3).max(length(1, 2))),
    )
}

/// Whether the corners go around without crossing, so a picture fits between
/// them.
pub fn is_convex(quad: Quad) -> bool {
    (0..4).all(|index| {
        let (a, b, c) = (quad[index], quad[(index + 1) % 4], quad[(index + 2) % 4]);
        (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) > 1e-6
    })
}

/// Make a rectangle of `size` out of what lies between four corners.
pub fn straighten(
    pixels: &RgbaImage,
    quad: Quad,
    size: (u32, u32),
    method: Method,
    under: Rgba<u8>,
    job: &Job,
) -> Result<RgbaImage, Cancelled> {
    let plane = Homography::from_unit_square(quad);
    let sampler = Sampler::new(pixels, method, 1.);
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    draw(size, job, |x, y| {
        let (x, y) = plane.map(x / width, y / height);
        over(sampler.at(x, y), under)
    })
}

/// The steepest lean of a wall the search for one looks at, as sideways
/// pixels per pixel down.
const MOST_LEAN: f64 = 0.35;

/// The corners that make leaning walls upright, or `None` when the picture has
/// no clear ones. Edges near upright vote for how much they lean; the lean is
/// taken to change evenly from left to right, as it does in a photo taken from
/// below.
pub fn upright_quad(pixels: &RgbaImage) -> Option<Quad> {
    const SIDE: u32 = 600;
    const LEANS: usize = 71;
    let (width, height) = pixels.dimensions();
    let shrink = (f64::from(width.max(height)) / f64::from(SIDE)).max(1.);
    let (small_width, small_height) = (
        (f64::from(width) / shrink) as usize,
        (f64::from(height) / shrink) as usize,
    );
    if small_width < 16 || small_height < 16 {
        return None;
    }
    let sampler = Sampler::new(pixels, Method::Bilinear, shrink);
    let grey: Vec<f32> = (0..small_width * small_height)
        .into_par_iter()
        .map(|index| {
            let x = ((index % small_width) as f64 + 0.5) * shrink;
            let y = ((index / small_width) as f64 + 0.5) * shrink;
            let [r, g, b, _] = sampler.at(x, y);
            0.299 * r + 0.587 * g + 0.114 * b
        })
        .collect();
    let at = |x: usize, y: usize| grey[y * small_width + x];
    let middle = small_height as f64 / 2.;
    // Votes by lean and by where the line crosses the middle row.
    let mut votes = vec![0f32; LEANS * small_width];
    for y in 1..small_height - 1 {
        for x in 1..small_width - 1 {
            let across = at(x + 1, y - 1) + 2. * at(x + 1, y) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2. * at(x - 1, y)
                - at(x - 1, y + 1);
            let down = at(x - 1, y + 1) + 2. * at(x, y + 1) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2. * at(x, y - 1)
                - at(x + 1, y - 1);
            if across.abs() < 60. || down.abs() > across.abs() * 0.5 {
                continue;
            }
            for lean in 0..LEANS {
                let slope = lean_of(lean, LEANS);
                let crossing = x as f64 - slope * (y as f64 - middle);
                if crossing >= 0. && (crossing as usize) < small_width {
                    votes[lean * small_width + crossing as usize] += 1.;
                }
            }
        }
    }
    // Each stretch of the picture gives its strongest line.
    const PARTS: usize = 12;
    let mut lines = Vec::new();
    for part in 0..PARTS {
        let columns = part * small_width / PARTS..(part + 1) * small_width / PARTS;
        let best = (0..LEANS)
            .flat_map(|lean| columns.clone().map(move |column| (lean, column)))
            .max_by(|a, b| {
                let votes = |(lean, column): &(usize, usize)| votes[lean * small_width + column];
                votes(a).total_cmp(&votes(b))
            });
        if let Some((lean, column)) = best {
            let weight = votes[lean * small_width + column];
            if weight > small_height as f32 * 0.25 {
                let x = column as f64 / small_width as f64;
                lines.push((x, lean_of(lean, LEANS), f64::from(weight)));
            }
        }
    }
    let apart = lines.iter().map(|line| line.0).fold(f64::MAX, f64::min)
        < lines.iter().map(|line| line.0).fold(f64::MIN, f64::max) - 0.25;
    if lines.len() < 2 || !apart {
        return None;
    }
    // The line through the leans that fits the votes best.
    let total: f64 = lines.iter().map(|l| l.2).sum();
    let mean_x = lines.iter().map(|l| l.0 * l.2).sum::<f64>() / total;
    let mean_lean = lines.iter().map(|l| l.1 * l.2).sum::<f64>() / total;
    let spread: f64 = lines.iter().map(|l| l.2 * (l.0 - mean_x).powi(2)).sum();
    let change: f64 = lines
        .iter()
        .map(|l| l.2 * (l.0 - mean_x) * (l.1 - mean_lean))
        .sum();
    let lean = |x: f64| mean_lean + change / spread * (x - mean_x);
    let (width, height) = (f64::from(width), f64::from(height));
    let (left, right) = (lean(0.) * height / 2., lean(1.) * height / 2.);
    let quad = [
        (-left, 0.),
        (width - right, 0.),
        (width + right, height),
        (left, height),
    ];
    is_convex(quad).then_some(quad)
}

fn lean_of(index: usize, count: usize) -> f64 {
    (index as f64 / (count - 1) as f64 * 2. - 1.) * MOST_LEAN
}

/// Bend the picture: `amount` from -100 (pincushion) to 100 (barrel). The
/// picture stays filled to its edges.
pub fn lens(
    pixels: &RgbaImage,
    amount: f32,
    method: Method,
    job: &Job,
) -> Result<RgbaImage, Cancelled> {
    let size = pixels.dimensions();
    let (across, down) = (f64::from(size.0) / 2., f64::from(size.1) / 2.);
    let corner = across.hypot(down);
    let bend = f64::from(amount) / 100. * 0.3;
    // The place whose distance stays: the corners when the picture bulges, the
    // nearest edge when it is drawn in.
    let still = if bend >= 0. {
        1.
    } else {
        across.min(down) / corner
    };
    let scale = 1. / (1. + bend * still * still);
    let sampler = Sampler::new(pixels, method, 1.);
    draw(size, job, |x, y| {
        let (x, y) = ((x - across) / corner, (y - down) / corner);
        let part = (1. + bend * (x * x + y * y)) * scale;
        // Half a pixel inside, so the border doesn't fade.
        let from = |value: f64, middle: f64| {
            (value * part * corner + middle).clamp(0.5, 2. * middle - 0.5)
        };
        over(sampler.at(from(x, across), from(y, down)), Rgba([0; 4]))
    })
}

/// What is left without the empty margins (spec GE-07). Their colour is the
/// one of the corners, or of each edge by itself.
pub fn content(pixels: &RgbaImage, by_corners: bool, tolerance: u8) -> Option<Area> {
    let (width, height) = pixels.dimensions();
    let same = |a: Rgba<u8>, b: Rgba<u8>| {
        (a.0[3] == 0 && b.0[3] == 0) || a.0.iter().zip(b.0).all(|(a, b)| a.abs_diff(b) <= tolerance)
    };
    let corners = [
        (0, 0),
        (width - 1, 0),
        (width - 1, height - 1),
        (0, height - 1),
    ]
    .map(|(x, y)| *pixels.get_pixel(x, y));
    // The colour most corners share; with four different ones, the first.
    let common = *corners.iter().max_by_key(|colour| {
        corners
            .iter()
            .filter(|other| same(**colour, **other))
            .count()
    })?;
    let empty_row =
        |y: u32, colour: Rgba<u8>| (0..width).all(|x| same(*pixels.get_pixel(x, y), colour));
    let empty_column =
        |x: u32, colour: Rgba<u8>| (0..height).all(|y| same(*pixels.get_pixel(x, y), colour));
    let colour = |corner: usize| if by_corners { common } else { corners[corner] };
    let top = (0..height).find(|y| !empty_row(*y, colour(0)))?;
    let bottom = (0..height).rev().find(|y| !empty_row(*y, colour(2)))?;
    let left = (0..width).find(|x| !empty_column(*x, colour(0)))?;
    let right = (0..width).rev().find(|x| !empty_column(*x, colour(2)))?;
    (left <= right && top <= bottom).then(|| Area {
        x: left,
        y: top,
        width: right - left + 1,
        height: bottom - top + 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::coordinates;

    const CLEAR: Rgba<u8> = Rgba([0; 4]);

    fn turn(pixels: &RgbaImage, degrees: f64, corners: Corners) -> RgbaImage {
        rotate(pixels, degrees, Method::Bilinear, corners, &Job::default()).unwrap()
    }

    #[test]
    fn a_quarter_turn_by_angle_is_a_quarter_turn() {
        let picture = coordinates(7, 4);
        let turned = turn(&picture, 90., Corners::Fill(CLEAR));
        assert_eq!(turned, image::imageops::rotate90(&picture));
        assert_eq!(turn(&picture, 0., Corners::CutOff), picture);
    }

    #[test]
    fn new_corners_take_their_colour_or_are_cut_off() {
        let picture = RgbaImage::from_pixel(200, 100, Rgba([10, 20, 30, 255]));
        let red = Rgba([255, 0, 0, 255]);
        let turned = turn(&picture, 10., Corners::Fill(red));
        assert_eq!(turned.dimensions(), (215, 134));
        assert_eq!(*turned.get_pixel(0, 0), red);
        assert_eq!(turned.get_pixel(107, 67).0, [10, 20, 30, 255]);
        for degrees in [3., 10., 44.9, -30.] {
            let cut = turn(&picture, degrees, Corners::CutOff);
            assert!(cut.width() > 20 && cut.width() < 200);
            let (right, bottom) = (cut.width() - 1, cut.height() - 1);
            for (x, y) in [(0, 0), (right, 0), (right, bottom), (0, bottom)] {
                let alpha = cut.get_pixel(x, y).0[3];
                assert!(alpha > 180, "{degrees}: {alpha} at {x} {y}");
            }
        }
    }

    #[test]
    fn four_corners_become_a_rectangle() {
        // A page photographed at an angle: white inside the quad.
        let quad = [(20., 10.), (90., 20.), (80., 90.), (10., 70.)];
        let page = crate::engine::mask::Mask::polygon((100, 100), &quad);
        let photo = RgbaImage::from_fn(100, 100, |x, y| {
            let level = page.at(x, y);
            Rgba([level, level, level, 255])
        });
        assert!(is_convex(quad));
        let size = straightened_size(quad);
        let flat =
            straighten(&photo, quad, size, Method::Bilinear, CLEAR, &Job::default()).unwrap();
        assert_eq!(flat.dimensions(), size);
        let edge = [
            (1, 1),
            (size.0 - 2, 1),
            (size.0 - 2, size.1 - 2),
            (1, size.1 - 2),
        ];
        for (x, y) in edge {
            assert!(flat.get_pixel(x, y).0[0] > 200, "{x} {y}");
        }
        assert!(!is_convex([quad[0], quad[2], quad[1], quad[3]]));
    }

    #[test]
    fn a_rectangle_for_corners_gives_the_picture_back() {
        let picture = coordinates(30, 20);
        let whole = [(0., 0.), (30., 0.), (30., 20.), (0., 20.)];
        let same = straighten(
            &picture,
            whole,
            straightened_size(whole),
            Method::Bicubic,
            CLEAR,
            &Job::default(),
        );
        assert_eq!(same.unwrap(), picture);
    }

    #[test]
    fn leaning_walls_are_found_and_made_upright() {
        // Bars that lean inward at the top, as a tall house does.
        let (width, height) = (600., 400.);
        let lean = |x: f64| (0.5 - x / width) * 0.4;
        let photo = RgbaImage::from_fn(600, 400, |x, y| {
            let wall = (0..7).any(|bar| {
                let foot = 60. + f64::from(bar) * 80.;
                let at = foot - lean(foot) * (f64::from(y) - height / 2.);
                (f64::from(x) - at).abs() < 8.
            });
            let level = if wall { 30 } else { 220 };
            Rgba([level, level, level, 255])
        });
        let quad = upright_quad(&photo).expect("the walls are clear");
        // The lean at the left edge is -0.2: the top left corner lies inside.
        assert!((quad[0].0 - 40.).abs() < 12., "{quad:?}");
        assert!((quad[1].0 - 560.).abs() < 12., "{quad:?}");
        assert_eq!(upright_quad(&RgbaImage::new(300, 300)), None);
        assert_eq!(upright_quad(&RgbaImage::new(8, 8)), None);
    }

    #[test]
    fn a_lens_bends_the_middle_and_leaves_no_gaps() {
        let picture = RgbaImage::from_fn(101, 61, |x, _| Rgba([x as u8, 0, 0, 255]));
        for amount in [-100., 100.] {
            let bent = lens(&picture, amount, Method::Bilinear, &Job::default()).unwrap();
            assert_eq!(bent.get_pixel(50, 30).0, [50, 0, 0, 255]);
            assert!(bent.pixels().all(|pixel| pixel.0[3] == 255), "{amount}");
            // Near the edge; a pixel half way stands still when drawn in.
            assert_ne!(bent.get_pixel(5, 30), picture.get_pixel(5, 30));
        }
        let same = lens(&picture, 0., Method::Bilinear, &Job::default()).unwrap();
        assert_eq!(same, picture);
    }

    #[test]
    fn margins_are_found_by_corner_or_by_edge() {
        let mut scan = RgbaImage::from_pixel(50, 40, Rgba([250, 250, 250, 255]));
        for y in 10..30 {
            for x in 5..45 {
                scan.put_pixel(x, y, Rgba([40, 40, 40, 255]));
            }
        }
        let expected = Area {
            x: 5,
            y: 10,
            width: 40,
            height: 20,
        };
        assert_eq!(content(&scan, true, 10), Some(expected));
        // The right side has a margin of its own colour.
        for y in 0..40 {
            for x in 45..50 {
                scan.put_pixel(x, y, Rgba([9, 9, 9, 255]));
            }
        }
        assert_eq!(content(&scan, true, 10).unwrap().width, 45);
        assert_eq!(content(&scan, false, 10).unwrap().right(), 45);
        assert_eq!(content(&RgbaImage::new(9, 9), true, 0), None);
    }
}
