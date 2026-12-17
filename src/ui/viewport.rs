//! Where the picture sits in the window: zoom and position (spec VW-01,
//! VW-02). Everything is in device pixels, so 100% shows one picture pixel as
//! one pixel of the screen on any display.

pub const LEAST: f64 = 0.01;
pub const MOST: f64 = 32.;

/// The stops of Zoom in and Zoom out.
const STOPS: [f64; 24] = [
    0.01, 0.02, 0.03, 0.05, 0.07, 0.1, 0.15, 0.2, 0.25, 0.33, 0.5, 0.67, 0.75, 1., 1.5, 2., 3., 4.,
    6., 8., 12., 16., 24., 32.,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The whole picture; one smaller than the window keeps its size.
    Whole,
    Width,
    Height,
    /// A zoom chosen by hand.
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    view: (f64, f64),
    picture: (f64, f64),
    zoom: f64,
    /// The picture point in the middle of the view.
    centre: (f64, f64),
    fit: Fit,
    /// Kept free around a fitted picture.
    margin: f64,
    /// How far what is shown reaches past the picture on each side, in its
    /// pixels: a turned picture takes more room than the one it is made from.
    room: (f64, f64),
}

impl Viewport {
    pub fn new() -> Viewport {
        Viewport {
            view: (1., 1.),
            picture: (1., 1.),
            zoom: 1.,
            centre: (0.5, 0.5),
            fit: Fit::Whole,
            margin: 0.,
            room: (0., 0.),
        }
    }

    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    pub fn fit(&self) -> Fit {
        self.fit
    }

    /// The window changed its size: a fitted picture fits again, any other
    /// keeps its zoom.
    pub fn set_view(&mut self, width: f64, height: f64) {
        let view = (width.max(1.), height.max(1.));
        if view != self.view {
            self.view = view;
            self.refit();
        }
    }

    /// Another picture, or the same one after a crop or a turn.
    pub fn set_picture(&mut self, width: u32, height: u32) {
        let picture = (f64::from(width), f64::from(height));
        if picture != self.picture {
            self.picture = picture;
            self.centre = (picture.0 / 2., picture.1 / 2.);
            self.refit();
        }
    }

    pub fn set_fit(&mut self, fit: Fit) {
        self.fit = fit;
        if fit != Fit::Free {
            self.centre = (self.picture.0 / 2., self.picture.1 / 2.);
        }
        self.refit();
    }

    pub fn set_margin(&mut self, margin: f64) {
        self.margin = margin;
        self.refit();
    }

    pub fn set_room(&mut self, room: (f64, f64)) {
        if room != self.room {
            self.room = room;
            self.refit();
        }
    }

    fn refit(&mut self) {
        let across = self.picture.0 + 2. * self.room.0;
        let down = self.picture.1 + 2. * self.room.1;
        let width = (self.view.0 - 2. * self.margin).max(1.) / across;
        let height = (self.view.1 - 2. * self.margin).max(1.) / down;
        self.zoom = match self.fit {
            Fit::Whole => width.min(height).min(1.),
            Fit::Width => width,
            Fit::Height => height,
            Fit::Free => self.zoom,
        }
        .clamp(LEAST, MOST);
        self.hold();
    }

    /// Keep the picture in view: along an axis where it is smaller than the
    /// window it is centred, otherwise its edges stop at the window's.
    fn hold(&mut self) {
        let axis = |centre: f64, view: f64, picture: f64, room: f64| {
            let half = view / self.zoom / 2.;
            if picture + 2. * room <= 2. * half {
                picture / 2.
            } else {
                centre.clamp(half - room, picture + room - half)
            }
        };
        self.centre = (
            axis(self.centre.0, self.view.0, self.picture.0, self.room.0),
            axis(self.centre.1, self.view.1, self.picture.1, self.room.1),
        );
    }

    /// Zoom by `factor` with the picture point under `at` staying there.
    pub fn zoom_by(&mut self, factor: f64, at: (f64, f64)) {
        self.zoom_to(self.zoom * factor, at);
    }

    pub fn zoom_to(&mut self, zoom: f64, at: (f64, f64)) {
        let held = self.to_picture(at);
        self.fit = Fit::Free;
        self.zoom = zoom.clamp(LEAST, MOST);
        self.centre = (
            held.0 - (at.0 - self.view.0 / 2.) / self.zoom,
            held.1 - (at.1 - self.view.1 / 2.) / self.zoom,
        );
        self.hold();
    }

    /// The next stop up or down, around the middle of the view.
    pub fn step(&mut self, up: bool) {
        // A fitted zoom is rarely a stop itself; a hair's difference is not
        // a step.
        let next = if up {
            STOPS.iter().find(|stop| **stop > self.zoom * 1.001)
        } else {
            STOPS.iter().rev().find(|stop| **stop < self.zoom * 0.999)
        };
        if let Some(&zoom) = next {
            self.zoom_to(zoom, (self.view.0 / 2., self.view.1 / 2.));
        }
    }

    /// Move the picture by device pixels.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.centre.0 -= dx / self.zoom;
        self.centre.1 -= dy / self.zoom;
        self.hold();
    }

    /// Whether the picture is larger than the window, across and down: then
    /// the arrow keys move it, otherwise they turn to the next picture.
    pub fn overflows(&self) -> (bool, bool) {
        let over = |picture: f64, view: f64| picture * self.zoom > view + 0.5;
        (
            over(self.picture.0, self.view.0),
            over(self.picture.1, self.view.1),
        )
    }

    pub fn to_picture(self, at: (f64, f64)) -> (f64, f64) {
        (
            self.centre.0 + (at.0 - self.view.0 / 2.) / self.zoom,
            self.centre.1 + (at.1 - self.view.1 / 2.) / self.zoom,
        )
    }

    pub fn to_view(self, at: (f64, f64)) -> (f64, f64) {
        (
            self.view.0 / 2. + (at.0 - self.centre.0) * self.zoom,
            self.view.1 / 2. + (at.1 - self.centre.1) * self.zoom,
        )
    }

    /// Where the picture's top left corner is drawn: on a whole device pixel,
    /// so 100% stays sharp.
    pub fn origin(&self) -> (f64, f64) {
        let (x, y) = self.to_view((0., 0.));
        (x.round(), y.round())
    }
}

/// "12%", "66.7%", "3200%".
pub fn percent(zoom: f64) -> String {
    let value = zoom * 100.;
    if value < 100. && (value - value.round()).abs() > 0.05 {
        format!("{value:.1}%")
    } else {
        format!("{value:.0}%")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport(view: (f64, f64), picture: (u32, u32)) -> Viewport {
        let mut viewport = Viewport::new();
        viewport.set_view(view.0, view.1);
        viewport.set_picture(picture.0, picture.1);
        viewport
    }

    #[test]
    fn what_reaches_past_the_picture_is_fitted_too() {
        let mut view = viewport((1000., 1000.), (2000, 1000));
        assert_eq!(view.zoom(), 0.5);
        view.set_room((250., 400.));
        assert_eq!(view.zoom(), 0.4);
        close(view.to_view((1000., 500.)), (500., 500.));
        view.zoom_to(1., (500., 500.));
        view.pan(5000., 0.);
        close(view.to_picture((0., 0.)), (-250., 0.));
        view.set_fit(Fit::Whole);
        view.set_room((0., 0.));
        assert_eq!(view.zoom(), 0.5);
    }

    fn close(a: (f64, f64), b: (f64, f64)) {
        assert!(
            (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_large_picture_fits_and_a_small_one_keeps_its_size() {
        assert_eq!(viewport((1000., 500.), (4000, 1000)).zoom(), 0.25);
        let mut small = viewport((1000., 500.), (100, 100));
        assert_eq!((small.zoom(), small.origin()), (1., (450., 200.)));
        small.set_fit(Fit::Width);
        assert_eq!(small.zoom(), 10.);
        small.set_fit(Fit::Height);
        assert_eq!((small.zoom(), small.fit()), (5., Fit::Height));
    }

    #[test]
    fn a_fitted_picture_follows_the_window_and_a_zoomed_one_stays() {
        let mut v = viewport((1000., 1000.), (2000, 2000));
        v.set_view(500., 500.);
        assert_eq!(v.zoom(), 0.25);
        v.zoom_to(2., (0., 0.));
        v.set_view(800., 600.);
        assert_eq!((v.zoom(), v.fit()), (2., Fit::Free));
    }

    #[test]
    fn a_margin_stays_free_around_a_fitted_picture() {
        let mut v = viewport((1000., 1000.), (2000, 2000));
        v.set_margin(50.);
        assert_eq!((v.zoom(), v.origin()), (0.45, (50., 50.)));
        v.zoom_to(1., (500., 500.));
        v.set_margin(0.);
        assert_eq!(v.zoom(), 1., "a zoom chosen by hand stays");
    }

    #[test]
    fn zooming_holds_the_point_under_the_pointer() {
        let mut v = viewport((1000., 1000.), (4000, 4000));
        v.zoom_to(1., (500., 500.));
        let at = (300., 720.);
        let held = v.to_picture(at);
        v.zoom_by(3., at);
        close(v.to_picture(at), held);
        close(v.to_view(held), at);
        v.zoom_by(1000., at);
        assert_eq!(v.zoom(), MOST);
        v.zoom_by(1e-9, at);
        assert_eq!(v.zoom(), LEAST);
    }

    #[test]
    fn the_picture_never_leaves_the_window() {
        let mut v = viewport((1000., 1000.), (4000, 400));
        v.zoom_to(1., (500., 500.));
        v.pan(1e6, 1e6);
        assert_eq!(v.origin(), (0., 300.), "left edge held, centred down");
        v.pan(-1e6, 0.);
        assert_eq!(v.origin(), (-3000., 300.));
        assert_eq!(v.overflows(), (true, false));
    }

    #[test]
    fn steps_stop_at_round_zooms() {
        let mut v = viewport((1000., 1000.), (3000, 3000));
        v.step(true);
        assert_eq!(v.zoom(), 0.5);
        v.step(false);
        assert_eq!(v.zoom(), 0.33);
        v.zoom_to(MOST, (0., 0.));
        v.step(true);
        assert_eq!(v.zoom(), MOST);
    }

    #[test]
    fn percents_are_short() {
        for (zoom, text) in [
            (1., "100%"),
            (0.333_333, "33.3%"),
            (0.12, "12%"),
            (32., "3200%"),
            (1.234, "123%"),
        ] {
            assert_eq!(percent(zoom), text);
        }
    }
}
