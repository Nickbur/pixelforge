//! What an Apply button does, as one value made from the sub-panel's settings.
//! The same recipe draws the live preview on a smaller copy and the result on
//! the full picture (spec AD-21, CQ-03).

use super::Area;
use super::filter::{Detail, Recovery, frame, mark_places};
use super::float::Floating;
use super::job::{Cancelled, Job};
use super::sample::Method;
use super::shapes::Text;
use super::tone::{Effects, Light, Place, Tables, each_pixel};
use super::warp::{Corners, lens, rotate, turned_size};
use image::{Rgba, RgbaImage};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Recipe {
    Light(Light, Recovery),
    Tables(Box<Tables>),
    Detail(Detail),
    Effects(Effects),
    Overlay(Overlay),
    Turn(Turn),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub degrees: f64,
    pub lens: f32,
    pub method: Method,
    pub corners: Corners,
}

#[derive(Clone, Debug)]
pub enum Mark {
    Text(Text),
    Picture(Arc<RgbaImage>),
}

impl PartialEq for Mark {
    fn eq(&self, other: &Mark) -> bool {
        match (self, other) {
            (Mark::Text(a), Mark::Text(b)) => a == b,
            (Mark::Picture(a), Mark::Picture(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A watermark and a frame (spec AD-19, AD-20).
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub mark: Option<Mark>,
    pub anchor: (i8, i8),
    pub tiled: bool,
    /// The mark's width, as a part of the picture's.
    pub size: f64,
    pub opacity: f32,
    pub angle: f64,
    pub frame: f32,
    pub colour: Rgba<u8>,
    pub around: bool,
}

impl Recipe {
    /// Whether the result has the picture's shape and every pixel depends only
    /// on those near it: then a part can be shown without making the whole.
    /// The local contrast shares its histograms out over the whole picture, so
    /// it is not local in that sense.
    pub fn is_local(&self) -> bool {
        match self {
            Recipe::Overlay(_) | Recipe::Turn(_) => false,
            Recipe::Light(_, recovery) => recovery.local == 0.,
            _ => true,
        }
    }

    /// How far from a pixel those it is made of lie, in pixels of the picture.
    pub fn reach(&self) -> f32 {
        match self {
            Recipe::Light(_, recovery) => recovery.reach(),
            Recipe::Detail(detail) => detail.reach(),
            _ => 0.,
        }
    }

    /// The size it makes of a picture of `size`.
    pub fn made_size(&self, size: (u32, u32)) -> (u32, u32) {
        match self {
            Recipe::Turn(turn) if turn.degrees != 0. => {
                turned_size(size, turn.degrees, turn.corners == Corners::CutOff)
            }
            Recipe::Overlay(overlay) if overlay.around && overlay.frame > 0. => {
                let width = overlay.frame.round() as u32;
                (size.0 + 2 * width, size.1 + 2 * width)
            }
            _ => size,
        }
    }

    /// Whether every place on the picture stays where it was; a selection then
    /// still means something.
    pub fn keeps_shape(&self) -> bool {
        match self {
            Recipe::Overlay(overlay) => overlay.frame == 0. || !overlay.around,
            Recipe::Turn(_) => false,
            _ => true,
        }
    }

    /// Make it, on the picture or on a part of a smaller copy that lies at
    /// `place`.
    pub fn apply(
        &self,
        pixels: &RgbaImage,
        place: Place,
        job: &Job,
    ) -> Result<RgbaImage, Cancelled> {
        let scale = 1. / place.step;
        match self {
            Recipe::Light(light, recovery) => {
                let change = light.prepare();
                let lit = each_pixel(pixels, job, |pixel, _, _| change(pixel))?;
                if recovery.is_nothing() {
                    return Ok(lit);
                }
                recovery.apply(&lit, scale, job)
            }
            Recipe::Tables(tables) => each_pixel(pixels, job, |pixel, _, _| tables.apply(pixel)),
            Recipe::Detail(detail) => detail.apply(pixels, place, job),
            Recipe::Effects(effects) => effects.apply(pixels, place, job),
            Recipe::Overlay(overlay) => overlay.apply(pixels, scale, job),
            Recipe::Turn(turn) => {
                let bent = if turn.lens == 0. {
                    None
                } else {
                    Some(lens(pixels, turn.lens, turn.method, job)?)
                };
                let pixels = bent.as_ref().unwrap_or(pixels);
                if turn.degrees == 0. {
                    return Ok(pixels.clone());
                }
                rotate(pixels, turn.degrees, turn.method, turn.corners, job)
            }
        }
    }
}

impl Overlay {
    fn apply(&self, pixels: &RgbaImage, scale: f32, job: &Job) -> Result<RgbaImage, Cancelled> {
        let mut out = pixels.clone();
        if let Some(mark) = self.drawn_mark(pixels.width()) {
            let places = mark_places(
                pixels.dimensions(),
                mark.dimensions(),
                self.anchor,
                self.tiled,
            );
            for place in places {
                job.check()?;
                let laid = super::fill::lay_over(&out, &mark, place, self.opacity, None);
                if let Some((area, part)) = laid {
                    let Area { x, y, .. } = area;
                    image::imageops::replace(&mut out, &part, i64::from(x), i64::from(y));
                }
            }
        }
        let width = (self.frame * scale).round() as u32;
        // A frame thinner than a preview pixel still shows.
        let width = if self.frame > 0. { width.max(1) } else { 0 };
        Ok(frame(&out, width, self.colour, self.around))
    }

    /// The mark at the size and angle it gets on a picture this wide.
    fn drawn_mark(&self, width: u32) -> Option<RgbaImage> {
        let wanted = (f64::from(width) * self.size).max(1.);
        let mut floating = match self.mark.as_ref()? {
            Mark::Text(text) => {
                // Measured once, then drawn at the size that fits.
                let (_, trial) = text.draw((0., 0.))?;
                let fitting = Text {
                    size: (text.size * wanted / f64::from(trial.width())).max(1.),
                    ..text.clone()
                };
                let (_, drawn) = fitting.draw((0., 0.))?;
                Floating::at_corner(drawn, (0., 0.))
            }
            Mark::Picture(picture) => {
                let mut floating = Floating::at_corner(picture.clone(), (0., 0.));
                floating.scale = wanted / f64::from(picture.width());
                floating
            }
        };
        floating.angle = self.angle;
        Some(floating.alone(Method::Bicubic))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tone::{Effect, table};
    use crate::testing::coordinates;

    fn apply(recipe: &Recipe, pixels: &RgbaImage) -> RgbaImage {
        let (width, height) = pixels.dimensions();
        recipe
            .apply(pixels, Place::whole(width, height), &Job::default())
            .unwrap()
    }

    fn overlay() -> Overlay {
        Overlay {
            mark: None,
            anchor: (0, 0),
            tiled: false,
            size: 0.25,
            opacity: 1.,
            angle: 0.,
            frame: 0.,
            colour: Rgba([255, 0, 0, 255]),
            around: true,
        }
    }

    #[test]
    fn the_local_contrast_is_made_from_the_whole_picture() {
        let light = |local| {
            Recipe::Light(
                Light::default(),
                Recovery {
                    local,
                    ..Recovery::default()
                },
            )
        };
        assert!(light(0.).is_local());
        assert!(!light(0.5).is_local());
    }

    #[test]
    fn the_size_a_recipe_makes_is_known_before_it_is_made() {
        let picture = coordinates(80, 60);
        let turn = |corners| {
            Recipe::Turn(Turn {
                degrees: 30.,
                lens: 0.,
                method: Method::Bilinear,
                corners,
            })
        };
        for corners in [Corners::Fill(Rgba([0; 4])), Corners::CutOff] {
            let recipe = turn(corners);
            let made = apply(&recipe, &picture);
            assert_eq!(recipe.made_size((80, 60)), made.dimensions());
        }
        let framed = Recipe::Overlay(Overlay {
            frame: 7.,
            ..overlay()
        });
        assert_eq!(framed.made_size((80, 60)), (94, 74));
        let inside = Recipe::Overlay(Overlay {
            frame: 7.,
            around: false,
            ..overlay()
        });
        assert_eq!(inside.made_size((80, 60)), (80, 60));
    }

    #[test]
    fn each_recipe_reaches_its_filter() {
        let picture = coordinates(80, 60);
        let invert = Recipe::Tables(Box::new(Tables([table(|value| 255. - value); 3])));
        assert_eq!(
            apply(&invert, &picture).get_pixel(10, 20).0,
            [245, 235, 255, 255]
        );
        let bright = Light {
            brightness: 10.,
            ..Light::default()
        };
        let light = Recipe::Light(bright.clone(), Recovery::default());
        assert!(apply(&light, &picture).get_pixel(10, 20).0[0] > 20);
        let recovered = Recipe::Light(
            bright,
            Recovery {
                shadows: 1.,
                ..Recovery::default()
            },
        );
        assert_ne!(apply(&recovered, &picture), apply(&light, &picture));
        let effects = Recipe::Effects(Effects {
            effect: Effect::Greyscale,
            strength: 1.,
            hue: 0.,
            mono: None,
            vignette: 0.,
            radius: 1.,
        });
        let grey = apply(&effects, &picture).get_pixel(10, 20).0;
        assert_eq!(grey[0], grey[1]);
        for recipe in [light, effects, invert] {
            assert!(recipe.is_local() && recipe.keeps_shape());
        }
    }

    #[test]
    fn a_turn_bends_and_rotates() {
        let picture = coordinates(80, 60);
        let turn = |degrees, lens| {
            Recipe::Turn(Turn {
                degrees,
                lens,
                method: Method::Bilinear,
                corners: Corners::Fill(Rgba([0; 4])),
            })
        };
        assert_eq!(apply(&turn(0., 0.), &picture), picture);
        assert_eq!(apply(&turn(90., 0.), &picture).dimensions(), (60, 80));
        assert_eq!(apply(&turn(0., 50.), &picture).dimensions(), (80, 60));
        assert!(!turn(1., 0.).is_local() && !turn(1., 0.).keeps_shape());
    }

    #[test]
    fn a_mark_takes_its_share_of_the_width() {
        let white = RgbaImage::from_pixel(400, 300, Rgba([255, 255, 255, 255]));
        let black = Arc::new(RgbaImage::from_pixel(10, 5, Rgba([0, 0, 0, 255])));
        let picture = Overlay {
            mark: Some(Mark::Picture(black)),
            ..overlay()
        };
        let marked = apply(&Recipe::Overlay(picture), &white);
        let dark = marked.pixels().filter(|pixel| pixel.0[0] < 128).count();
        assert!(dark.abs_diff(100 * 50) < 300, "{dark}");
        let text = Overlay {
            mark: Some(Mark::Text(Text {
                words: "Olena Koval".to_string(),
                font: "sans-serif".to_string(),
                size: 100.,
                colour: Rgba([0, 0, 0, 255]),
                smooth: true,
                angle: 0.,
            })),
            ..overlay()
        };
        let mark = text.drawn_mark(400).unwrap();
        assert!(mark.width().abs_diff(100) < 6, "{}", mark.width());
        let framed = Overlay { frame: 10., ..text };
        let framed = Recipe::Overlay(framed);
        assert!(!framed.keeps_shape() && Recipe::Overlay(overlay()).keeps_shape());
        assert_eq!(apply(&framed, &white).dimensions(), (420, 320));
        assert_eq!(apply(&Recipe::Overlay(overlay()), &white), white);
    }
}
