//! The crop frame (spec GE-05, GE-06): a rectangle on the picture with eight
//! handles, held inside the picture and, when asked, to a ratio.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropFrame {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// What a press on the frame takes hold of: an edge per axis (-1 the left or
/// the top, 1 the right or the bottom), or the whole frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    Edge(i8, i8),
    Whole,
}

/// The eight handles.
pub const GRIPS: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

impl CropFrame {
    pub fn whole(width: u32, height: u32) -> CropFrame {
        CropFrame {
            left: 0.,
            top: 0.,
            right: f64::from(width),
            bottom: f64::from(height),
        }
    }

    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }

    /// Where a handle sits.
    pub fn handle(&self, (x, y): (i8, i8)) -> (f64, f64) {
        let place = |low: f64, high: f64, side: i8| low + (high - low) * f64::from(side + 1) / 2.;
        (
            place(self.left, self.right, x),
            place(self.top, self.bottom, y),
        )
    }

    /// What lies under `at`; `reach` is how far from an edge still counts.
    pub fn grip(&self, at: (f64, f64), reach: f64) -> Option<Grip> {
        let near = |value: f64, low: f64, high: f64| {
            if (value - low).abs() <= reach {
                -1
            } else if (value - high).abs() <= reach {
                1
            } else {
                0
            }
        };
        let within =
            |value: f64, low: f64, high: f64| value >= low - reach && value <= high + reach;
        if !within(at.0, self.left, self.right) || !within(at.1, self.top, self.bottom) {
            return None;
        }
        match (
            near(at.0, self.left, self.right),
            near(at.1, self.top, self.bottom),
        ) {
            (0, 0) => Some(Grip::Whole),
            (x, y) => Some(Grip::Edge(x, y)),
        }
    }

    /// Move what was grabbed to `to`. `held` is the pointer's place inside the
    /// frame at the press, for moving the whole frame.
    pub fn drag(
        &mut self,
        grip: Grip,
        to: (f64, f64),
        held: (f64, f64),
        picture: (u32, u32),
        ratio: Option<f64>,
    ) {
        let (max_x, max_y) = (f64::from(picture.0), f64::from(picture.1));
        match grip {
            Grip::Whole => {
                let (width, height) = (self.width(), self.height());
                // Not `clamp`: it panics when its bounds cross, and a release
                // build ends on a panic.
                self.left = (to.0 - held.0).min(max_x - width).max(0.);
                self.top = (to.1 - held.1).min(max_y - height).max(0.);
                self.right = self.left + width;
                self.bottom = self.top + height;
            }
            Grip::Edge(x, y) => {
                match x {
                    -1 => self.left = to.0.min(self.right - 1.).max(0.),
                    1 => self.right = to.0.max(self.left + 1.).min(max_x),
                    _ => {}
                }
                match y {
                    -1 => self.top = to.1.min(self.bottom - 1.).max(0.),
                    1 => self.bottom = to.1.max(self.top + 1.).min(max_y),
                    _ => {}
                }
                if let Some(ratio) = ratio {
                    self.hold_ratio(ratio, (x, y), (max_x, max_y));
                }
            }
        }
    }

    /// Give the frame `ratio`, as large as fits inside it, around its middle.
    pub fn set_ratio(&mut self, ratio: f64) {
        let fitted = self.width().min(self.height() * ratio);
        // A side under a pixel could not be dragged again.
        let width = fitted.max(1.).min(self.width());
        let height = (fitted / ratio).max(1.).min(self.height());
        let middle = self.handle((0, 0));
        *self = CropFrame {
            left: middle.0 - width / 2.,
            top: middle.1 - height / 2.,
            right: middle.0 + width / 2.,
            bottom: middle.1 + height / 2.,
        };
    }

    /// After an edge moved: the other side follows, away from the edge that
    /// stays, and the frame shrinks where the picture ends.
    fn hold_ratio(&mut self, ratio: f64, (x, y): (i8, i8), (max_x, max_y): (f64, f64)) {
        let room = |side: i8, low: f64, high: f64, max: f64| match side {
            -1 => high,
            1 => max - low,
            _ => 2. * ((low + high) / 2.).min(max - (low + high) / 2.),
        };
        let wanted = if x == 0 {
            self.height() * ratio
        } else {
            self.width()
        };
        // Both sides keep a pixel, even where the ratio then can't be held.
        let width = wanted
            .min(room(x, self.left, self.right, max_x))
            .min(room(y, self.top, self.bottom, max_y) * ratio)
            .max(ratio.max(1.))
            .min(max_x);
        let height = (width / ratio).max(1.).min(max_y);
        let place = |side: i8, low: f64, high: f64, size: f64, max: f64| {
            let start = match side {
                -1 => high - size,
                1 => low,
                _ => (low + high - size) / 2.,
            };
            let start = start.min(max - size).max(0.);
            (start, start + size)
        };
        (self.left, self.right) = place(x, self.left, self.right, width, max_x);
        (self.top, self.bottom) = place(y, self.top, self.bottom, height, max_y);
    }

    /// Cut exactly `by` pixels off a side, an edge or a corner named as in
    /// [`Grip::Edge`]; the other sides stay, and a pixel of the picture too.
    pub fn cut(&mut self, (x, y): (i8, i8), by: f64, picture: (u32, u32)) {
        let by = by.max(0.);
        let far = |side: i8, whole: u32| if side > 0 { f64::from(whole) - by } else { by };
        let to = (far(x, picture.0), far(y, picture.1));
        self.drag(Grip::Edge(x, y), to, (0., 0.), picture, None);
    }

    /// What is cut off, in whole pixels: left, top, right, bottom.
    pub fn margins(&self, picture: (u32, u32)) -> [u32; 4] {
        let (left, top, width, height) = self.pixels(picture);
        [
            left,
            top,
            picture.0 - left - width,
            picture.1 - top - height,
        ]
    }

    /// Whole pixels: left, top, width, height.
    pub fn pixels(&self, picture: (u32, u32)) -> (u32, u32, u32, u32) {
        let left = (self.left.round().max(0.) as u32).min(picture.0 - 1);
        let top = (self.top.round().max(0.) as u32).min(picture.1 - 1);
        let right = (self.right.round() as u32).clamp(left + 1, picture.0);
        let bottom = (self.bottom.round() as u32).clamp(top + 1, picture.1);
        (left, top, right - left, bottom - top)
    }
}

/// The fields that say how much is cut off, with the edge each one moves, in
/// the order of [`CropFrame::margins`].
pub const MARGINS: [(&str, (i8, i8)); 4] = [
    ("crop.left", (-1, 0)),
    ("crop.top", (0, -1)),
    ("crop.right", (1, 0)),
    ("crop.bottom", (0, 1)),
];

/// Where the grid lines cross a side, from 0 to 1.
pub fn grid(kind: usize) -> &'static [f64] {
    match kind {
        0 => &[1. / 3., 2. / 3.],
        1 => &[0.381_966, 0.618_034],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: (u32, u32) = (300, 200);

    fn frame(left: f64, top: f64, right: f64, bottom: f64) -> CropFrame {
        CropFrame {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn a_press_finds_corners_edges_and_the_middle() {
        let f = frame(50., 40., 250., 160.);
        assert_eq!(f.grip((52., 41.), 5.), Some(Grip::Edge(-1, -1)));
        assert_eq!(f.grip((150., 163.), 5.), Some(Grip::Edge(0, 1)));
        assert_eq!(f.grip((250., 100.), 5.), Some(Grip::Edge(1, 0)));
        assert_eq!(f.grip((150., 100.), 5.), Some(Grip::Whole));
        assert_eq!(f.grip((10., 100.), 5.), None);
        assert_eq!(f.handle((1, -1)), (250., 40.));
        assert_eq!(f.handle((0, 1)), (150., 160.));
    }

    #[test]
    fn edges_stop_at_the_picture_and_at_each_other() {
        let mut f = CropFrame::whole(300, 200);
        f.drag(Grip::Edge(1, 1), (900., 900.), (0., 0.), PICTURE, None);
        assert_eq!(f, CropFrame::whole(300, 200));
        f.drag(Grip::Edge(-1, 0), (500., 0.), (0., 0.), PICTURE, None);
        assert_eq!((f.left, f.right), (299., 300.));
        f.drag(Grip::Edge(0, -1), (0., -20.), (0., 0.), PICTURE, None);
        assert_eq!(f.top, 0.);
    }

    #[test]
    fn the_whole_frame_moves_and_keeps_its_size() {
        let mut f = frame(0., 0., 100., 50.);
        f.drag(Grip::Whole, (60., 30.), (10., 10.), PICTURE, None);
        assert_eq!(f, frame(50., 20., 150., 70.));
        f.drag(Grip::Whole, (900., -90.), (10., 10.), PICTURE, None);
        assert_eq!(f, frame(200., 0., 300., 50.));
    }

    #[test]
    fn a_ratio_holds_while_dragging() {
        for grip in [(1, 1), (-1, -1), (0, 1), (1, 0), (-1, 0)] {
            let mut f = frame(50., 50., 150., 150.);
            f.drag(
                Grip::Edge(grip.0, grip.1),
                (190., 190.),
                (0., 0.),
                PICTURE,
                Some(1.),
            );
            assert!((f.width() - f.height()).abs() < 1e-9, "{grip:?}: {f:?}");
            assert!(f.left >= 0. && f.top >= 0. && f.right <= 300. && f.bottom <= 200.);
        }
        let mut f = CropFrame::whole(300, 200);
        f.set_ratio(1.);
        assert_eq!(f, frame(50., 0., 250., 200.));
    }

    #[test]
    fn a_corner_dragged_past_the_other_keeps_both_sides_a_pixel() {
        for ratio in [16. / 9., 9. / 16.] {
            let mut f = frame(50., 50., 150., 150.);
            f.drag(Grip::Edge(1, 1), (0., 0.), (0., 0.), PICTURE, Some(ratio));
            assert!(f.width() >= 1. && f.height() >= 1., "{ratio}: {f:?}");
            f.drag(
                Grip::Edge(0, -1),
                (0., 500.),
                (0., 0.),
                PICTURE,
                Some(ratio),
            );
            assert!(f.width() >= 1. && f.height() >= 1., "{ratio}: {f:?}");
        }
        let mut thin = CropFrame::whole(1, 200);
        thin.set_ratio(16. / 9.);
        assert!(thin.width() >= 1. && thin.height() >= 1., "{thin:?}");
    }

    #[test]
    fn a_frame_larger_than_the_picture_is_dragged_back_into_it() {
        for grip in [Grip::Whole, Grip::Edge(-1, -1), Grip::Edge(1, 1)] {
            let mut f = frame(400., 300., 900., 700.);
            f.drag(grip, (10., 10.), (0., 0.), PICTURE, None);
        }
    }

    #[test]
    fn exact_margins_are_cut_and_read_back() {
        let mut f = CropFrame::whole(300, 200);
        for (side, by) in [((-1, 0), 10.), ((0, -1), 20.), ((1, 0), 30.), ((0, 1), 40.)] {
            f.cut(side, by, PICTURE);
        }
        assert_eq!(f, frame(10., 20., 270., 160.));
        assert_eq!(f.margins(PICTURE), [10, 20, 30, 40]);
        // As much as there is room for, and never more than nothing back.
        f.cut((-1, 0), 900., PICTURE);
        assert_eq!(f.margins(PICTURE), [269, 20, 30, 40]);
        f.cut((-1, 0), -5., PICTURE);
        assert_eq!(f.margins(PICTURE), [0, 20, 30, 40]);
    }

    #[test]
    fn the_result_is_whole_pixels_inside_the_picture() {
        assert_eq!(
            frame(10.4, 20.6, 110.5, 80.2).pixels(PICTURE),
            (10, 21, 101, 59)
        );
        assert_eq!(
            frame(299.9, 199.9, 300., 200.).pixels(PICTURE),
            (299, 199, 1, 1)
        );
        assert_eq!((grid(0).len(), grid(1).len(), grid(2).len()), (2, 2, 0));
    }
}
