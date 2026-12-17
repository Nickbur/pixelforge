//! Help for placing things (spec PT-10): the grid, the rulers along the
//! canvas, the guides pulled out of them, and what all of it holds fast.

use super::theme::{MONO, hsla, palette};
use super::{Drag, Workbench};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// A line across the picture, at whole pixels from its left or top side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Guide {
    pub upright: bool,
    pub at: f64,
}

/// How wide the rulers above and under the canvas are, and those beside it,
/// where the numbers lie across.
const RULER: (f32, f32) = (18., 32.);

/// The marks between the numbers are this long.
const TICK: f32 = 5.;

/// The height of a number.
const LINE: f32 = 11.;

/// The side of the canvas a ruler lies along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Top,
    Left,
    Bottom,
    Right,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Top => "ruler-top",
            Side::Left => "ruler-left",
            Side::Bottom => "ruler-bottom",
            Side::Right => "ruler-right",
        }
    }

    fn is_upright(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }

    /// A mark of this length at a place of the picture, from the canvas
    /// outwards.
    fn mark(self, area: Bounds<Pixels>, at: Point<Pixels>, long: Pixels) -> Bounds<Pixels> {
        let (corner, size) = match self {
            Side::Top => (point(at.x, area.bottom() - long), size(px(1.), long)),
            Side::Bottom => (point(at.x, area.top()), size(px(1.), long)),
            Side::Left => (point(area.right() - long, at.y), size(long, px(1.))),
            Side::Right => (point(area.left(), at.y), size(long, px(1.))),
        };
        Bounds::new(corner, size)
    }

    /// Where the number of a mark starts: beside it, or under it on an upright
    /// ruler, where a long one would not fit across.
    fn label(self, area: Bounds<Pixels>, at: Point<Pixels>, width: Pixels) -> Point<Pixels> {
        match self {
            Side::Top => point(at.x + px(3.), area.top()),
            Side::Bottom => point(at.x + px(3.), area.bottom() - px(LINE + 1.)),
            Side::Left => point(area.left() + px(3.), at.y + px(1.)),
            Side::Right => point(area.right() - width - px(3.), at.y + px(1.)),
        }
    }

    /// The line between the ruler and the canvas.
    fn edge(self, area: Bounds<Pixels>) -> Bounds<Pixels> {
        let whole = area.size;
        match self {
            Side::Top => Bounds::new(
                point(area.left(), area.bottom() - px(1.)),
                size(whole.width, px(1.)),
            ),
            Side::Bottom => Bounds::new(area.origin, size(whole.width, px(1.))),
            Side::Left => Bounds::new(
                point(area.right() - px(1.), area.top()),
                size(px(1.), whole.height),
            ),
            Side::Right => Bounds::new(area.origin, size(px(1.), whole.height)),
        }
    }
}

/// Grid lines closer than this on the screen would only be a tint.
const CLOSEST: f64 = 6.;

/// How close something has to come to a line to be held by it, in window
/// pixels.
const PULL: f32 = 6.;

/// Numbers on a ruler stand at least this far apart.
const NUMBERS: f64 = 60.;

/// The steps between a ruler's numbers and between its ticks, in picture
/// pixels, for this many window pixels per picture pixel.
fn steps(scale: f64) -> (f64, f64) {
    let wanted = NUMBERS / scale;
    let tens = 10f64.powf(wanted.log10().floor()).max(1.);
    for part in [1., 2., 5., 10.] {
        if tens * part >= wanted {
            let numbers = tens * part;
            return (
                numbers,
                (numbers / if part == 2. { 4. } else { 5. }).max(1.),
            );
        }
    }
    (tens * 10., tens * 2.)
}

/// The line nearest to `value`, when one is within `reach`.
fn nearest(value: f64, lines: impl Iterator<Item = f64>, reach: f64) -> Option<f64> {
    lines
        .filter(|line| (line - value).abs() <= reach)
        .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
}

impl Workbench {
    /// Window pixels for one of the picture.
    fn seen_scale(&self) -> f64 {
        self.viewport.zoom() / f64::from(self.scale)
    }

    /// The lines that hold things in one direction.
    fn lines(&self, upright: bool) -> Vec<f64> {
        let (Some(document), Some((width, height))) = (self.document(), self.picture_size()) else {
            return Vec::new();
        };
        let side = f64::from(if upright { width } else { height });
        let mut lines: Vec<f64> = document
            .guides
            .iter()
            .filter(|guide| guide.upright == upright)
            .map(|guide| guide.at)
            .collect();
        lines.extend([0., side / 2., side]);
        if self.settings.grid {
            let step = f64::from(self.settings.grid_step.max(1.));
            lines.extend(
                (1..)
                    .map(|index| f64::from(index) * step)
                    .take_while(|at| *at < side),
            );
        }
        lines
    }

    /// A picture point, moved onto the lines near it.
    pub(super) fn held(&self, at: (f64, f64)) -> (f64, f64) {
        if !self.settings.snap {
            return at;
        }
        let reach = f64::from(PULL) / self.seen_scale();
        let hold = |value: f64, upright: bool| {
            nearest(value, self.lines(upright).into_iter(), reach).unwrap_or(value)
        };
        (hold(at.0, true), hold(at.1, false))
    }

    /// How far a box has to go for one of its sides, or its middle, to lie on
    /// a line.
    pub(super) fn pull_of_box(&self, edges: (f64, f64, f64, f64)) -> (f64, f64) {
        if !self.settings.snap {
            return (0., 0.);
        }
        let reach = f64::from(PULL) / self.seen_scale();
        let pull = |from: f64, to: f64, upright: bool| {
            let lines = self.lines(upright);
            [from, f64::midpoint(from, to), to]
                .into_iter()
                .filter_map(|side| Some(nearest(side, lines.iter().copied(), reach)? - side))
                .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                .unwrap_or(0.)
        };
        (pull(edges.0, edges.2, true), pull(edges.1, edges.3, false))
    }

    /// The guide under a window place.
    pub(super) fn guide_at(&self, at: Point<Pixels>) -> Option<usize> {
        if !self.settings.rulers {
            return None;
        }
        let reach = f64::from(PULL) / 2. / self.seen_scale();
        let (x, y) = self.in_picture(at);
        self.document()?.guides.iter().position(|guide| {
            let off = if guide.upright { x } else { y } - guide.at;
            off.abs() <= reach
        })
    }

    pub(super) fn move_guide(&mut self, index: usize, to: Point<Pixels>) {
        let (x, y) = self.in_picture(to);
        let step = f64::from(self.settings.grid_step.max(1.));
        let on_grid = self.settings.grid && self.settings.snap;
        let Some(document) = self.document_mut() else {
            return;
        };
        if let Some(guide) = document.guides.get_mut(index) {
            let at = if guide.upright { x } else { y };
            guide.at = if on_grid {
                (at / step).round() * step
            } else {
                at.round()
            };
        }
    }

    /// A guide let go beside the picture is gone.
    pub(super) fn drop_guide(&mut self, index: usize) {
        let Some((width, height)) = self.picture_size() else {
            return;
        };
        if let Some(document) = self.document_mut()
            && let Some(guide) = document.guides.get(index)
        {
            let side = f64::from(if guide.upright { width } else { height });
            if !(0. ..=side).contains(&guide.at) {
                document.guides.remove(index);
            }
        }
    }

    pub(super) fn paint_grid(&self, window: &mut Window, cx: &App) {
        let Some((width, height)) = self.picture_size() else {
            return;
        };
        let p = palette(cx);
        let (from, to) = (
            self.place((0., 0.)),
            self.place((f64::from(width), f64::from(height))),
        );
        let hair = px(1. / self.scale);
        if self.settings.grid {
            let step = f64::from(self.settings.grid_step.max(1.));
            // Every line, or every second, fourth and so on when they crowd.
            let mut shown = step;
            while shown * self.seen_scale() < CLOSEST {
                shown *= 2.;
            }
            let colour = hsla(p.input).opacity(0.6);
            let count = |side: u32| (f64::from(side) / shown).ceil() as u32;
            for index in 1..count(width) {
                let x = self.place((f64::from(index) * shown, 0.)).x;
                let line = Bounds::new(point(x, from.y), size(hair, to.y - from.y));
                window.paint_quad(fill(line, colour));
            }
            for index in 1..count(height) {
                let y = self.place((0., f64::from(index) * shown)).y;
                let line = Bounds::new(point(from.x, y), size(to.x - from.x, hair));
                window.paint_quad(fill(line, colour));
            }
        }
        if !self.settings.rulers {
            return;
        }
        let colour = hsla(p.accent);
        for guide in self.document().map_or(&[][..], |d| &d.guides) {
            let line = if guide.upright {
                let x = self.place((guide.at, 0.)).x;
                Bounds::new(
                    point(x, self.canvas.top()),
                    size(px(1.), self.canvas.size.height),
                )
            } else {
                let y = self.place((0., guide.at)).y;
                Bounds::new(
                    point(self.canvas.left(), y),
                    size(self.canvas.size.width, px(1.)),
                )
            };
            window.paint_quad(fill(line, colour));
        }
    }

    /// A ruler along one side of the canvas, in pixels of the picture. A press on
    /// it pulls a guide out.
    pub(super) fn ruler(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let view = cx.entity();
        let upright = side.is_upright();
        let draw = canvas(
            |_, _, _| {},
            move |area, _, window, cx| {
                view.update(cx, |this, cx| this.paint_ruler(side, area, window, cx));
            },
        );
        div()
            .id(side.name())
            .debug_selector(move || side.name().to_string())
            .flex_none()
            .map(|ruler| {
                if upright {
                    ruler.w(px(RULER.1)).h_full()
                } else {
                    ruler.h(px(RULER.0)).w_full()
                }
            })
            .bg(hsla(p.strip))
            .cursor(if upright {
                CursorStyle::ResizeLeftRight
            } else {
                CursorStyle::ResizeUpDown
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let Some(document) = this.document_mut() else {
                        return;
                    };
                    document.guides.push(Guide { upright, at: -1. });
                    let index = document.guides.len() - 1;
                    this.drag = Some(Drag::Guide(index));
                    this.move_guide(index, event.position);
                    cx.notify();
                }),
            )
            .child(draw.size_full())
    }

    fn paint_ruler(&self, side: Side, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let p = palette(cx);
        let Some((width, height)) = self.picture_size() else {
            return;
        };
        let upright = side.is_upright();
        let length = f64::from(if upright { height } else { width });
        let (numbers, ticks) = steps(self.seen_scale());
        let (first, last) = {
            let from = self.in_picture(self.canvas.origin);
            let to = self.in_picture(self.canvas.bottom_right());
            if upright {
                (from.1, to.1)
            } else {
                (from.0, to.0)
            }
        };
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            let mut at = (first.max(0.) / ticks).floor() * ticks;
            while at <= last.min(length) {
                let numbered = (at / numbers).fract().abs() < 1e-6;
                let long = if numbered {
                    if upright { RULER.1 } else { RULER.0 }
                } else {
                    TICK
                };
                let place = self.place((at, at));
                let mark = side.mark(area, place, px(long));
                window.paint_quad(fill(mark, hsla(p.input)));
                if numbered {
                    let label = SharedString::from(format!("{at:.0}"));
                    let run = TextRun {
                        len: label.len(),
                        font: font(MONO),
                        color: hsla(p.muted),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let letters = window.text_system().shape_line(label, px(9.), &[run], None);
                    let origin = side.label(area, place, letters.width());
                    if let Err(e) =
                        letters.paint(origin, px(LINE), TextAlign::Left, None, window, cx)
                    {
                        log::warn!("cannot draw the ruler: {e}");
                    }
                }
                at += ticks;
            }
            // Where the pointer is.
            if let Some(at) = self.pointer {
                let mark = side.mark(area, self.place(at), area.size.width.max(area.size.height));
                window.paint_quad(fill(mark, hsla(p.accent)));
            }
        });
        window.paint_quad(fill(side.edge(area), hsla(p.line)));
    }
}

#[cfg(test)]
mod tests {
    use super::{LINE, RULER, Side, TICK, nearest, steps};
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn marks_and_numbers_start_at_the_canvas_on_every_side() {
        let flat = Bounds::new(point(px(100.), px(50.)), size(px(400.), px(RULER.0)));
        let upright = Bounds::new(point(px(100.), px(50.)), size(px(RULER.1), px(400.)));
        let at = point(px(120.), px(90.));
        for (side, area) in [
            (Side::Top, flat),
            (Side::Bottom, flat),
            (Side::Left, upright),
            (Side::Right, upright),
        ] {
            let (mark, edge) = (side.mark(area, at, px(TICK)), side.edge(area));
            assert!(
                mark.intersects(&edge),
                "{side:?}: a tick touches the canvas"
            );
            assert_eq!(side.is_upright(), mark.size.width == px(TICK));
            // "65535" in nine pixels.
            let width = px(27.);
            let label = Bounds::new(side.label(area, at, width), size(width, px(LINE)));
            assert_eq!(
                label.intersect(&area),
                label,
                "{side:?}: nothing is cut off"
            );
        }
    }

    #[test]
    fn a_ruler_s_numbers_are_round_and_apart() {
        for (scale, expected) in [
            (1., (100., 20.)),
            (0.5, (200., 50.)),
            (0.13, (500., 100.)),
            (4., (20., 5.)),
            (60., (1., 1.)),
            (0.01, (10_000., 2_000.)),
        ] {
            assert_eq!(steps(scale), expected, "{scale}");
        }
    }

    #[test]
    fn the_nearest_line_holds() {
        let lines = || [0., 50., 100.].into_iter();
        assert_eq!(nearest(47., lines(), 5.), Some(50.));
        assert_eq!(nearest(40., lines(), 5.), None);
        assert_eq!(nearest(99., lines(), 60.), Some(100.));
    }
}
