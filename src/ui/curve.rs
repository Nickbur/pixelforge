//! The tone curve (spec AD-05): points from 0 to 1 joined by a smooth line
//! that never overshoots them, so bending one place can't clip another.

#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    points: Vec<(f32, f32)>,
}

impl Default for Curve {
    fn default() -> Self {
        Curve {
            points: vec![(0., 0.), (1., 1.)],
        }
    }
}

/// Two points closer than this would make a step.
const GAP: f32 = 0.02;

impl Curve {
    pub fn points(&self) -> &[(f32, f32)] {
        &self.points
    }

    /// The point within `reach` of `at`, or a new one on the line there.
    pub fn grab(&mut self, at: (f32, f32), reach: f32) -> usize {
        let near = self
            .points
            .iter()
            .position(|p| (p.0 - at.0).hypot(p.1 - at.1) <= reach);
        if let Some(index) = near {
            return index;
        }
        let index = self
            .points
            .iter()
            .position(|p| p.0 > at.0)
            .unwrap_or(self.points.len());
        if index == 0 || index == self.points.len() {
            // Past an end the end itself moves.
            return index.min(self.points.len() - 1);
        }
        self.points.insert(index, (at.0, at.1.clamp(0., 1.)));
        index
    }

    /// Move a point; it stays between its neighbours.
    pub fn drag(&mut self, index: usize, to: (f32, f32)) {
        let low = if index == 0 {
            0.
        } else {
            self.points[index - 1].0 + GAP
        };
        let high = self.points.get(index + 1).map_or(1., |next| next.0 - GAP);
        self.points[index] = (to.0.clamp(low, high.max(low)), to.1.clamp(0., 1.));
    }

    /// Take a point away; the two ends stay.
    pub fn remove(&mut self, index: usize) {
        if index > 0 && index + 1 < self.points.len() {
            self.points.remove(index);
        }
    }

    /// The curve's height at `x`: monotone cubic interpolation (Fritsch and
    /// Carlson).
    pub fn at(&self, x: f32) -> f32 {
        let p = &self.points;
        let last = p.len() - 1;
        if x <= p[0].0 {
            return p[0].1;
        }
        if x >= p[last].0 {
            return p[last].1;
        }
        let i = p.partition_point(|point| point.0 <= x) - 1;
        let slope = |k: usize| (p[k + 1].1 - p[k].1) / (p[k + 1].0 - p[k].0);
        let tangent = |k: usize| {
            if k == 0 {
                return slope(0);
            }
            if k == last {
                return slope(last - 1);
            }
            let (before, after) = (slope(k - 1), slope(k));
            if before * after <= 0. {
                0.
            } else {
                2. * before * after / (before + after)
            }
        };
        let width = p[i + 1].0 - p[i].0;
        let t = (x - p[i].0) / width;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2. * t3 - 3. * t2 + 1.) * p[i].1
            + (t3 - 2. * t2 + t) * width * tangent(i)
            + (3. * t2 - 2. * t3) * p[i + 1].1
            + (t3 - t2) * width * tangent(i + 1);
        y.clamp(0., 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_curve_changes_nothing() {
        let curve = Curve::default();
        for step in 0..=10 {
            let x = step as f32 / 10.;
            assert!((curve.at(x) - x).abs() < 1e-6);
        }
        assert_eq!((curve.at(-1.), curve.at(2.)), (0., 1.));
    }

    #[test]
    fn a_bent_curve_passes_its_points_and_never_turns_back() {
        let mut curve = Curve::default();
        let index = curve.grab((0.3, 0.3), 0.02);
        curve.drag(index, (0.3, 0.6));
        let second = curve.grab((0.7, 0.8), 0.02);
        assert_eq!((index, second), (1, 2));
        assert!((curve.at(0.3) - 0.6).abs() < 1e-6);
        let mut last = 0.;
        for step in 0..=100 {
            let y = curve.at(step as f32 / 100.);
            assert!(y >= last - 1e-6, "falls at {step}");
            last = y;
        }
    }

    #[test]
    fn points_stay_between_their_neighbours() {
        let mut curve = Curve::default();
        let index = curve.grab((0.5, 0.5), 0.02);
        curve.drag(index, (3., 3.));
        assert_eq!(curve.points()[1], (0.98, 1.));
        assert_eq!(curve.grab((0.98, 1.), 0.005), 1, "grabs it again");
        curve.remove(1);
        curve.remove(0);
        assert_eq!(curve, Curve::default(), "the ends stay");
        curve.drag(0, (0.2, 0.));
        assert_eq!(curve.grab((0.05, 0.4), 0.01), 0, "left of the first point");
    }
}
