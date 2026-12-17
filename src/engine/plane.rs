//! One channel of a picture as bytes: the blur and the distances that
//! selections and filters share.

use rayon::prelude::*;

/// The widths of three box blurs that together come close to a Gaussian of
/// `sigma`.
fn boxes(sigma: f32) -> [usize; 3] {
    const PASSES: f32 = 3.;
    let ideal = (12. * sigma * sigma / PASSES + 1.).sqrt();
    let mut low = ideal.floor() as i64;
    if low % 2 == 0 {
        low -= 1;
    }
    let low = low.max(1);
    let wide = low as f32;
    let narrow = ((12. * sigma * sigma - PASSES * wide * wide - 4. * PASSES * wide - 3. * PASSES)
        / (-4. * wide - 4.))
        .round();
    [0, 1, 2].map(|pass| {
        let width = if (pass as f32) < narrow { low } else { low + 2 };
        width as usize
    })
}

/// A running mean over `width` samples; the ends repeat.
fn box_line(source: &[f32], out: &mut [f32], width: usize) {
    let reach = width / 2;
    let last = source.len() - 1;
    let at = |index: isize| source[index.clamp(0, last as isize) as usize];
    let mut sum: f64 = (-(reach as isize)..=reach as isize)
        .map(|offset| f64::from(at(offset)))
        .sum();
    let scale = 1. / width as f64;
    for (index, value) in out.iter_mut().enumerate() {
        *value = (sum * scale) as f32;
        let index = index as isize;
        sum += f64::from(at(index + reach as isize + 1)) - f64::from(at(index - reach as isize));
    }
}

fn blur_rows(data: &mut [f32], width: usize, boxes: [usize; 3]) {
    data.par_chunks_mut(width).for_each(|row| {
        let mut spare = vec![0.; width];
        for size in boxes {
            box_line(row, &mut spare, size);
            row.copy_from_slice(&spare);
        }
    });
}

pub fn transpose(data: &[f32], width: usize) -> Vec<f32> {
    let height = data.len() / width;
    let mut out = vec![0.; data.len()];
    out.par_chunks_mut(height)
        .enumerate()
        .for_each(|(column, line)| {
            for (row, value) in line.iter_mut().enumerate() {
                *value = data[row * width + column];
            }
        });
    out
}

/// Blur a channel by a Gaussian of `sigma` pixels.
pub fn blur(data: &mut Vec<f32>, width: usize, sigma: f32) {
    if sigma <= 0.05 || data.is_empty() {
        return;
    }
    let boxes = boxes(sigma);
    let height = data.len() / width;
    blur_rows(data, width, boxes);
    let mut turned = transpose(data, width);
    blur_rows(&mut turned, height, boxes);
    *data = transpose(&turned, height);
}

/// Further than any pixel of a picture can be.
const FAR: f32 = 1e12;

/// The lower envelope of parabolas along one line (Felzenszwalb and
/// Huttenlocher): squared distances in one pass.
fn distance_line(source: &[f32], out: &mut [f32]) {
    let count = source.len();
    let mut places = vec![0usize; count];
    let mut starts = vec![0f32; count + 1];
    let mut last = 0;
    starts[0] = -FAR;
    starts[1] = FAR;
    let meet = |a: usize, b: usize| {
        let (x, y) = (a as f32, b as f32);
        ((source[a] + x * x) - (source[b] + y * y)) / (2. * x - 2. * y)
    };
    for place in 1..count {
        let mut start = meet(place, places[last]);
        while start <= starts[last] && last > 0 {
            last -= 1;
            start = meet(place, places[last]);
        }
        if start > starts[last] {
            last += 1;
        }
        places[last] = place;
        starts[last] = start.max(-FAR);
        starts[last + 1] = FAR;
    }
    let mut at = 0;
    for (index, value) in out.iter_mut().enumerate() {
        while starts[at + 1] < index as f32 {
            at += 1;
        }
        let gap = index as f32 - places[at] as f32;
        *value = gap * gap + source[places[at]];
    }
}

/// How far every pixel is from the nearest one where `inside` is true.
pub fn distances(inside: &[bool], width: usize) -> Vec<f32> {
    let height = inside.len() / width;
    let mut field: Vec<f32> = inside
        .par_iter()
        .map(|inside| if *inside { 0. } else { FAR })
        .collect();
    let pass = |field: &mut Vec<f32>, width: usize| {
        field.par_chunks_mut(width).for_each(|row| {
            let source = row.to_vec();
            distance_line(&source, row);
        });
    };
    pass(&mut field, width);
    let mut turned = transpose(&field, width);
    pass(&mut turned, height);
    let mut field = transpose(&turned, height);
    field.par_iter_mut().for_each(|value| *value = value.sqrt());
    field
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_keeps_the_sum_and_spreads_evenly() {
        let (width, height) = (41, 41);
        let mut data = vec![0f32; width * height];
        data[20 * width + 20] = 1000.;
        blur(&mut data, width, 3.);
        assert!((data.iter().sum::<f32>() - 1000.).abs() < 1.);
        let at = |x: usize, y: usize| data[y * width + x];
        assert!((at(17, 20) - at(23, 20)).abs() < 1e-3);
        assert!((at(20, 17) - at(17, 20)).abs() < 1e-3);
        // One sigma from the middle a Gaussian falls to 0.607 of its top.
        let fall = at(23, 20) / at(20, 20);
        assert!((fall - 0.607).abs() < 0.05, "{fall}");
    }

    #[test]
    fn a_flat_channel_stays_flat_and_no_blur_changes_nothing() {
        let mut flat = vec![7f32; 30];
        blur(&mut flat, 6, 4.);
        assert!(flat.iter().all(|value| (value - 7.).abs() < 1e-4));
        let mut data = vec![1., 2., 3., 4.];
        blur(&mut data, 2, 0.);
        assert_eq!(data, [1., 2., 3., 4.]);
    }

    #[test]
    fn distances_are_measured_in_a_straight_line() {
        let (width, height) = (9, 7);
        let mut inside = vec![false; width * height];
        inside[3 * width + 2] = true;
        inside[3 * width + 8] = true;
        let field = distances(&inside, width);
        for y in 0..height {
            for x in 0..width {
                let to =
                    |px: usize| ((x as f32 - px as f32).powi(2) + (y as f32 - 3.).powi(2)).sqrt();
                let expected = to(2).min(to(8));
                assert!((field[y * width + x] - expected).abs() < 1e-3, "{x} {y}");
            }
        }
    }
}
