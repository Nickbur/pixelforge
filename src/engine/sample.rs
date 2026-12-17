//! Reading a picture between its pixels: what every turn, warp and scaled
//! paste goes through.

use super::job::{Cancelled, Job};
use image::{Rgba, RgbaImage};
use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// In the order the interface lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Lanczos,
    Bicubic,
    Bilinear,
    Nearest,
}

impl Method {
    pub const ALL: [Method; 4] = [
        Method::Lanczos,
        Method::Bicubic,
        Method::Bilinear,
        Method::Nearest,
    ];

    /// How many pixels to each side a place is made of.
    fn reach(self) -> f64 {
        match self {
            Method::Lanczos => 3.,
            Method::Bicubic => 2.,
            Method::Bilinear => 1.,
            Method::Nearest => 0.,
        }
    }

    fn weight(self, x: f64) -> f64 {
        let x = x.abs();
        match self {
            Method::Lanczos if x < 1e-9 => 1.,
            Method::Lanczos if x < 3. => {
                let turn = std::f64::consts::PI * x;
                3. * turn.sin() * (turn / 3.).sin() / (turn * turn)
            }
            // Catmull-Rom.
            Method::Bicubic if x < 1. => (1.5 * x - 2.5) * x * x + 1.,
            Method::Bicubic if x < 2. => ((-0.5 * x + 2.5) * x - 4.) * x + 2.,
            Method::Bilinear if x < 1. => 1. - x,
            _ => 0.,
        }
    }
}

pub struct Sampler<'a> {
    source: &'a RgbaImage,
    method: Method,
    /// How many source pixels fall on one new pixel: above 1 the picture
    /// shrinks and more of them are averaged, so fine detail doesn't flicker.
    stretch: f64,
}

/// The longest row of weights: Lanczos at the strongest shrinking that is
/// still averaged whole.
const MOST_TAPS: usize = 64;

impl<'a> Sampler<'a> {
    pub fn new(source: &'a RgbaImage, method: Method, stretch: f64) -> Sampler<'a> {
        let most = (MOST_TAPS as f64 / 2. - 1.) / method.reach().max(1.);
        Sampler {
            source,
            method,
            stretch: stretch.clamp(1., most),
        }
    }

    /// The colour at a place of the source, its alpha multiplied in. A pixel
    /// covers the unit square from its corner. Beyond the picture all is clear,
    /// so a turned edge comes out smooth.
    pub fn at(&self, x: f64, y: f64) -> [f32; 4] {
        let (width, height) = self.source.dimensions();
        let pixel = |x: i64, y: i64| -> Option<[f32; 4]> {
            let inside = x >= 0 && y >= 0 && x < i64::from(width) && y < i64::from(height);
            inside.then(|| {
                let [r, g, b, a] = self.source.get_pixel(x as u32, y as u32).0.map(f32::from);
                let part = a / 255.;
                [r * part, g * part, b * part, a]
            })
        };
        if self.method == Method::Nearest {
            return pixel(x.floor() as i64, y.floor() as i64).unwrap_or_default();
        }
        let (columns, left, across) = self.taps(x);
        let (rows, top, down) = self.taps(y);
        let mut sum = [0f32; 4];
        for (row, by_row) in rows[..down].iter().enumerate() {
            for (column, by_column) in columns[..across].iter().enumerate() {
                let weight = by_row * by_column;
                if weight == 0. {
                    continue;
                }
                if let Some(colour) = pixel(left + column as i64, top + row as i64) {
                    for (sum, channel) in sum.iter_mut().zip(colour) {
                        *sum += channel * weight;
                    }
                }
            }
        }
        sum
    }

    /// The weights along one side, the first pixel they belong to, and how
    /// many there are. They add up to one.
    fn taps(&self, at: f64) -> ([f32; MOST_TAPS], i64, usize) {
        let reach = self.method.reach() * self.stretch;
        let first = (at - reach - 0.5).ceil() as i64;
        let last = (at + reach - 0.5).floor() as i64;
        let count = ((last - first + 1).max(1) as usize).min(MOST_TAPS);
        let mut weights = [0f64; MOST_TAPS];
        for (index, weight) in weights[..count].iter_mut().enumerate() {
            let middle = (first + index as i64) as f64 + 0.5;
            *weight = self.method.weight((middle - at) / self.stretch);
        }
        let sum: f64 = weights.iter().sum();
        let scale = if sum.abs() > 1e-9 { 1. / sum } else { 0. };
        (weights.map(|weight| (weight * scale) as f32), first, count)
    }
}

/// A colour with its alpha multiplied in, over `under`, as the picture keeps
/// it.
pub fn over(colour: [f32; 4], under: Rgba<u8>) -> Rgba<u8> {
    let alpha = colour[3].clamp(0., 255.);
    let rest = (1. - alpha / 255.) * f32::from(under.0[3]) / 255.;
    let total = alpha / 255. + rest;
    if total <= 0. {
        return Rgba([0; 4]);
    }
    let channel = |index: usize| {
        let mixed = colour[index] + f32::from(under.0[index]) * rest;
        (mixed / total).round().clamp(0., 255.) as u8
    };
    Rgba([
        channel(0),
        channel(1),
        channel(2),
        (total * 255.).round() as u8,
    ])
}

/// A new picture of `size` whose every pixel `make` finds, told the middle of
/// the pixel. The rows are shared between the cores.
pub fn draw(
    size: (u32, u32),
    job: &Job,
    make: impl Fn(f64, f64) -> Rgba<u8> + Sync,
) -> Result<RgbaImage, Cancelled> {
    let mut out = RgbaImage::new(size.0, size.1);
    let done = AtomicUsize::new(0);
    let rows = size.1 as usize;
    out.par_chunks_mut(size.0.max(1) as usize * 4)
        .enumerate()
        .try_for_each(|(y, row)| {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *pixel = make(x as f64 + 0.5, y as f64 + 0.5).0;
            }
            let done = done.fetch_add(1, Ordering::Relaxed) + 1;
            job.step(done as f32 / rows as f32)
        })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::coordinates;

    #[test]
    fn every_method_gives_a_pixel_back_at_its_middle() {
        let picture = coordinates(20, 20);
        for method in Method::ALL {
            let sampler = Sampler::new(&picture, method, 1.);
            let colour = sampler.at(7.5, 9.5);
            assert!((colour[0] - 7.).abs() < 1e-3, "{method:?} {colour:?}");
            assert!((colour[1] - 9.).abs() < 1e-3 && (colour[3] - 255.).abs() < 1e-2);
        }
    }

    #[test]
    fn places_between_pixels_are_mixed_and_past_the_edge_they_fade() {
        let picture = coordinates(20, 20);
        for method in [Method::Lanczos, Method::Bicubic, Method::Bilinear] {
            let sampler = Sampler::new(&picture, method, 1.);
            assert!((sampler.at(8., 9.5)[0] - 7.5).abs() < 0.05, "{method:?}");
            assert!((sampler.at(0., 9.5)[3] - 127.5).abs() < 1., "{method:?}");
            assert_eq!(sampler.at(-9., 9.5), [0.; 4]);
        }
        let nearest = Sampler::new(&picture, Method::Nearest, 1.);
        assert_eq!(
            (nearest.at(7.99, 0.)[0], nearest.at(-0.1, 0.)),
            (7., [0.; 4])
        );
    }

    #[test]
    fn shrinking_averages_instead_of_skipping() {
        let stripes = RgbaImage::from_fn(64, 64, |x, _| {
            let level = if x % 2 == 0 { 0 } else { 200 };
            Rgba([level, level, level, 255])
        });
        for method in [Method::Lanczos, Method::Bicubic, Method::Bilinear] {
            let sampler = Sampler::new(&stripes, method, 4.);
            for x in [30.1, 30.9, 31.6] {
                let level = sampler.at(x, 32.)[0];
                assert!((level - 100.).abs() < 6., "{method:?} {level}");
            }
        }
        // Far past what the weights hold it still answers.
        assert!(Sampler::new(&stripes, Method::Lanczos, 900.).at(32., 32.)[3] > 200.);
    }

    #[test]
    fn colours_lie_over_each_other_by_their_alpha() {
        let under = Rgba([0, 0, 200, 255]);
        assert_eq!(over([127.5, 0., 0., 127.5], under).0, [128, 0, 100, 255]);
        assert_eq!(over([0.; 4], Rgba([0; 4])).0, [0; 4]);
        assert_eq!(
            over([100., 50., 0., 127.5], Rgba([0; 4])).0,
            [200, 100, 0, 128]
        );
    }

    #[test]
    fn drawing_reports_its_progress_and_stops() {
        let job = Job::default();
        let picture = draw((3, 2), &job, |x, y| Rgba([x as u8, y as u8, 0, 255])).unwrap();
        assert_eq!(picture, coordinates(3, 2));
        assert_eq!(job.done(), 1.);
        job.cancel();
        assert_eq!(draw((3, 2), &job, |_, _| Rgba([0; 4])), Err(Cancelled));
    }
}
