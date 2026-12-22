//! Shapes and text (spec PT-06, PT-07). Both are written as a small SVG and
//! drawn by resvg, the renderer SVG files open with: one place for smooth
//! edges, joins and fonts.

use super::Area;
use image::{Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::fmt::Write;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Line,
    Arrow,
    Rectangle,
    Rounded,
    Ellipse,
    Polygon,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Line,
        Kind::Arrow,
        Kind::Rectangle,
        Kind::Rounded,
        Kind::Ellipse,
        Kind::Polygon,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub kind: Kind,
    /// Where the mouse went down and where it is now.
    pub from: (f64, f64),
    pub to: (f64, f64),
    pub outline: Option<Rgba<u8>>,
    pub fill: Option<Rgba<u8>>,
    pub thickness: f64,
    pub corner: f64,
    pub sides: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub words: String,
    /// A family name, or one of the CSS generic ones.
    pub font: String,
    pub size: f64,
    pub colour: Rgba<u8>,
    pub smooth: bool,
    /// Clockwise, in degrees.
    pub angle: f64,
}

/// The system's fonts, read once when the first text is drawn.
pub fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        let (sans, serif, mono) = if cfg!(windows) {
            ("Segoe UI", "Georgia", "Consolas")
        } else {
            ("Helvetica Neue", "Georgia", "Menlo")
        };
        fonts.set_sans_serif_family(sans);
        fonts.set_serif_family(serif);
        fonts.set_monospace_family(mono);
        Arc::new(fonts)
    });
    FONTS.clone()
}

fn colour(colour: Rgba<u8>) -> (String, f64) {
    let [r, g, b, a] = colour.0;
    (format!("#{r:02x}{g:02x}{b:02x}"), f64::from(a) / 255.)
}

fn parse(body: &str, area: Area) -> Option<usvg::Tree> {
    let Area {
        x,
        y,
        width,
        height,
    } = area;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{x} {y} {width} {height}">{body}</svg>"#
    );
    let options = usvg::Options {
        fontdb: fonts(),
        ..usvg::Options::default()
    };
    usvg::Tree::from_str(&svg, &options)
        .inspect_err(|e| log::error!("cannot draw a shape: {e}"))
        .ok()
}

/// Draw SVG elements over `area` of the picture. The answer covers exactly
/// that area.
fn render(body: &str, area: Area) -> Option<RgbaImage> {
    let tree = parse(body, area)?;
    let mut map = tiny_skia::Pixmap::new(area.width, area.height)?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut map.as_mut());
    Some(from_pixmap(map))
}

/// resvg multiplies alpha into the colours; pictures here keep them apart.
pub fn from_pixmap(map: tiny_skia::Pixmap) -> RgbaImage {
    let (width, height) = (map.width(), map.height());
    let bytes = map
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect();
    RgbaImage::from_raw(width, height, bytes).expect("the pixmap has this size")
}

impl Shape {
    /// Left, top, right and bottom of the two corners.
    fn edges(&self) -> (f64, f64, f64, f64) {
        (
            self.from.0.min(self.to.0),
            self.from.1.min(self.to.1),
            self.from.0.max(self.to.0),
            self.from.1.max(self.to.1),
        )
    }

    pub fn is_closed(&self) -> bool {
        !matches!(self.kind, Kind::Line | Kind::Arrow)
    }

    /// The paint of its line. An open shape has no inside, so with no outline
    /// the line takes the fill's paint, or nothing would be seen.
    pub fn stroke(&self) -> Option<Rgba<u8>> {
        self.outline
            .or_else(|| self.fill.filter(|_| !self.is_closed()))
    }

    /// The shape as a line through points, for showing it while it is drawn.
    pub fn outline(&self) -> Vec<(f64, f64)> {
        let (left, top, right, bottom) = self.edges();
        let middle = ((left + right) / 2., (top + bottom) / 2.);
        let (across, down) = ((right - left) / 2., (bottom - top) / 2.);
        let around = |count: u32| {
            (0..count)
                .map(|step| {
                    let turn = f64::from(step) / f64::from(count) * std::f64::consts::TAU;
                    (middle.0 + turn.sin() * across, middle.1 - turn.cos() * down)
                })
                .collect()
        };
        match self.kind {
            Kind::Line | Kind::Arrow => vec![self.from, self.to],
            Kind::Rectangle | Kind::Rounded => {
                vec![(left, top), (right, top), (right, bottom), (left, bottom)]
            }
            Kind::Ellipse => around(72),
            Kind::Polygon => around(self.sides.max(3)),
        }
    }

    fn path(&self) -> String {
        let (left, top, right, bottom) = self.edges();
        let (width, height) = (right - left, bottom - top);
        let (middle_x, middle_y) = ((left + right) / 2., (top + bottom) / 2.);
        let ((x1, y1), (x2, y2)) = (self.from, self.to);
        match self.kind {
            Kind::Line => format!(r#"<path d="M{x1} {y1} L{x2} {y2}""#),
            Kind::Arrow => {
                let length = (x2 - x1).hypot(y2 - y1).max(1e-6);
                let (ux, uy) = ((x2 - x1) / length, (y2 - y1) / length);
                let head = (self.thickness * 4.).clamp(8., length.max(8.));
                let wing = |side: f64| {
                    (
                        x2 - (ux - uy * side * 0.5) * head,
                        y2 - (uy + ux * side * 0.5) * head,
                    )
                };
                let ((ax, ay), (bx, by)) = (wing(1.), wing(-1.));
                format!(r#"<path d="M{x1} {y1} L{x2} {y2} M{ax} {ay} L{x2} {y2} L{bx} {by}""#)
            }
            Kind::Rectangle => {
                format!(r#"<rect x="{left}" y="{top}" width="{width}" height="{height}""#)
            }
            Kind::Rounded => {
                let corner = self.corner.min(width / 2.).min(height / 2.);
                format!(
                    r#"<rect x="{left}" y="{top}" width="{width}" height="{height}" rx="{corner}""#
                )
            }
            Kind::Ellipse => format!(
                r#"<ellipse cx="{middle_x}" cy="{middle_y}" rx="{}" ry="{}""#,
                width / 2.,
                height / 2.
            ),
            Kind::Polygon => {
                let points = self
                    .outline()
                    .iter()
                    .fold(String::new(), |mut points, (x, y)| {
                        let _ = write!(points, "{x},{y} ");
                        points
                    });
                format!(r#"<polygon points="{points}""#)
            }
        }
    }

    /// The shape drawn for a picture of `size`, and where it goes.
    pub fn draw(&self, size: (u32, u32)) -> Option<(Area, RgbaImage)> {
        let (left, top, right, bottom) = self.edges();
        let open = !self.is_closed();
        if !open && (right - left < 0.5 || bottom - top < 0.5) {
            return None;
        }
        // A mitred corner and an arrow's wings reach past the points.
        let reach = self.thickness * 4. + 10.;
        let area = Area::clipped(
            (left - reach).floor() as i64,
            (top - reach).floor() as i64,
            (right + reach).ceil() as i64,
            (bottom + reach).ceil() as i64,
            size,
        )?;
        let (stroke, stroke_alpha) = self.stroke().map_or(("none".into(), 0.), colour);
        let (fill, fill_alpha) = match self.fill {
            Some(paint) if !open => colour(paint),
            _ => ("none".into(), 0.),
        };
        let body = format!(
            r#"{} stroke="{stroke}" stroke-opacity="{stroke_alpha}" stroke-width="{}" fill="{fill}" fill-opacity="{fill_alpha}"/>"#,
            self.path(),
            self.thickness
        );
        Some((area, render(&body, area)?))
    }
}

/// The families the system has, in order.
pub fn families() -> Vec<String> {
    let mut names: Vec<String> = fonts()
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        // The system's own hidden fonts start with a dot.
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// The distance between lines of text, in letter heights.
const LINE: f64 = 1.2;

impl Text {
    fn escaped(&self) -> impl Iterator<Item = String> {
        self.words.lines().map(|line| {
            line.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        })
    }

    fn element(&self, (x, y): (f64, f64)) -> String {
        let (fill, alpha) = colour(self.colour);
        let font = self.font.replace(['"', '<', '&'], "");
        let smooth = if self.smooth {
            "geometricPrecision"
        } else {
            "optimizeSpeed"
        };
        let mut body = format!(
            // unslop-allow: the name of an SVG attribute
            r#"<g font-family="{font}" font-size="{}" fill="{fill}" fill-opacity="{alpha}" text-rendering="{smooth}" transform="rotate({} {x} {y})">"#,
            self.size, self.angle
        );
        for (index, line) in self.escaped().enumerate() {
            // The first line hangs from the place, as it does in an editor.
            let y = y + self.size * (0.8 + LINE * index as f64);
            let _ = write!(
                body,
                r#"<text x="{x}" y="{y}" xml:space="preserve">{line}</text>"#
            );
        }
        body + "</g>"
    }

    /// The text with its top left corner at `place`, cut to its letters.
    /// `None` when there is nothing to see.
    pub fn draw(&self, place: (f64, f64)) -> Option<((i64, i64), RgbaImage)> {
        if self.words.trim().is_empty() || self.size < 1. {
            return None;
        }
        // Measured around the zero point, where the numbers stay exact; the
        // part of a pixel the place falls on is kept.
        let (whole_x, whole_y) = (place.0.floor(), place.1.floor());
        let body = self.element((place.0 - whole_x, place.1 - whole_y));
        let tree = parse(&body, Area::whole(16, 16))?;
        let around = tree.root().abs_bounding_box();
        let (left, top) = (around.left().floor() - 1., around.top().floor() - 1.);
        let width = (around.right().ceil() + 1. - left) as u32;
        let height = (around.bottom().ceil() + 1. - top) as u32;
        let mut map = tiny_skia::Pixmap::new(width, height)?;
        let moved = tiny_skia::Transform::from_translate(-left, -top);
        resvg::render(&tree, moved, &mut map.as_mut());
        let mut drawn = from_pixmap(map);
        if !self.smooth {
            for pixel in drawn.pixels_mut() {
                pixel.0[3] = if pixel.0[3] >= 128 { 255 } else { 0 };
            }
        }
        // The measured box has the font's own margins around the letters.
        let letters = letters(&drawn)?;
        let corner = (
            whole_x as i64 + left as i64 + i64::from(letters.x),
            whole_y as i64 + top as i64 + i64::from(letters.y),
        );
        Some((corner, super::fill::crop(&drawn, letters)))
    }
}

/// The rectangle around everything not clear.
fn letters(drawn: &RgbaImage) -> Option<Area> {
    let alpha = drawn.pixels().map(|pixel| pixel.0[3]).collect();
    super::mask::Mask::from_bytes(drawn.width(), drawn.height(), alpha)?.bounds()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
    const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);

    fn shape(kind: Kind) -> Shape {
        Shape {
            kind,
            from: (20., 20.),
            to: (80., 60.),
            outline: Some(RED),
            fill: Some(BLUE),
            thickness: 4.,
            corner: 15.,
            sides: 6,
        }
    }

    /// The pixel of a drawn shape at a place of the picture.
    fn at((area, drawn): &(Area, RgbaImage), x: u32, y: u32) -> Rgba<u8> {
        *drawn.get_pixel(x - area.x, y - area.y)
    }

    #[test]
    fn closed_shapes_have_an_outline_and_a_fill() {
        let closed = [Kind::Rectangle, Kind::Rounded, Kind::Ellipse, Kind::Polygon];
        for kind in closed {
            let drawn = shape(kind).draw((200, 200)).unwrap();
            assert_eq!(at(&drawn, 50, 40), BLUE, "{kind:?}");
            assert_eq!(at(&drawn, 50, 21), RED, "{kind:?}");
        }
        let corner = |kind| at(&shape(kind).draw((200, 200)).unwrap(), 21, 21).0[3];
        assert_eq!((corner(Kind::Rectangle), corner(Kind::Rounded)), (255, 0));
        let flat = Shape {
            to: (80., 20.),
            ..shape(Kind::Ellipse)
        };
        assert!(flat.draw((200, 200)).is_none());
    }

    #[test]
    fn lines_and_arrows_are_only_an_outline() {
        for kind in [Kind::Line, Kind::Arrow] {
            let drawn = shape(kind).draw((200, 200)).unwrap();
            assert_eq!(at(&drawn, 50, 40), RED, "{kind:?}");
            assert_eq!(at(&drawn, 70, 25).0[3], 0);
        }
        let count = |kind| {
            let (_, drawn) = shape(kind).draw((200, 200)).unwrap();
            drawn.pixels().filter(|pixel| pixel.0[3] > 128).count()
        };
        assert!(count(Kind::Arrow) > count(Kind::Line) + 40, "the head");
        let outside = Shape {
            from: (900., 900.),
            to: (990., 990.),
            ..shape(Kind::Line)
        };
        assert!(outside.draw((200, 200)).is_none());
    }

    #[test]
    fn a_line_with_only_a_fill_is_drawn_in_it() {
        for kind in [Kind::Line, Kind::Arrow] {
            let filled = Shape {
                outline: None,
                ..shape(kind)
            };
            let drawn = filled.draw((200, 200)).unwrap();
            assert_eq!(at(&drawn, 50, 40), BLUE, "{kind:?}");
        }
        let closed = Shape {
            outline: None,
            ..shape(Kind::Rectangle)
        };
        assert_eq!(closed.stroke(), None);
    }

    fn text(words: &str) -> Text {
        Text {
            words: words.to_string(),
            font: "sans-serif".to_string(),
            size: 40.,
            colour: RED,
            smooth: true,
            angle: 0.,
        }
    }

    #[test]
    fn text_is_cut_to_its_letters_and_hangs_from_its_place() {
        let ((x, y), drawn) = text("Olena").draw((100., 50.)).unwrap();
        assert!((98..110).contains(&x) && (50..66).contains(&y), "{x} {y}");
        assert!((70..140).contains(&drawn.width()), "{}", drawn.width());
        assert!((26..36).contains(&drawn.height()), "{}", drawn.height());
        assert!(drawn.pixels().any(|pixel| *pixel == RED));
        let two = text("Olena\nKoval").draw((100., 50.)).unwrap().1;
        assert!(two.height() > drawn.height() + 40);
        let turned = Text {
            angle: 90.,
            ..text("Olena")
        };
        let turned = turned.draw((100., 50.)).unwrap().1;
        assert!(turned.height() > turned.width() * 2);
    }

    #[test]
    fn the_system_s_fonts_are_listed_once() {
        let names = families();
        assert!(names.len() > 5);
        assert!(names.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn cyrillic_signs_and_hard_edges_are_drawn() {
        let drawn = text("Їжак <3 & \"друзі\"").draw((0., 0.)).unwrap().1;
        assert!(drawn.width() > 200);
        let hard = Text {
            smooth: false,
            ..text("Olena")
        };
        let (_, drawn) = hard.draw((0., 0.)).unwrap();
        assert!(drawn.pixels().all(|pixel| matches!(pixel.0[3], 0 | 255)));
        assert!(text("  \n ").draw((0., 0.)).is_none());
    }
}
