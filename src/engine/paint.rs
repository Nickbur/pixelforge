//! Painting by hand: the brush, the pencil, the eraser (spec PT-01 to PT-03)
//! and the same strokes on a mask. A stroke first gathers how much of it
//! covers every pixel, so crossing itself doesn't make it darker, and is mixed
//! with the picture as it was before the stroke.

use super::Area;
use super::mask::Mask;
use super::sample::over;
use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Colour(Rgba<u8>),
    /// The eraser down to clear.
    Clear,
}

/// The tip and what it leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    /// Across, in picture pixels.
    pub size: f32,
    /// From 0, soft to the middle, to 1, a sharp edge.
    pub hardness: f32,
    pub opacity: f32,
    pub paint: Paint,
    /// Whole pixels with no soft edge: the pencil.
    pub aliased: bool,
}

/// A place of the pointer; `pressure` is 1 for a mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub x: f64,
    pub y: f64,
    pub pressure: f32,
    /// How many times wider a leaning pen makes the tip; 1 upright.
    pub widen: f32,
}

/// Dabs are this part of the tip apart: close enough to look like a line.
const SPACING: f64 = 0.12;

/// What pen pressure changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressure {
    Size,
    Opacity,
    Nothing,
}

/// A stroke being drawn.
pub struct Stroke {
    brush: Brush,
    pressure: Pressure,
    size: (u32, u32),
    /// How much of the paint lies on every pixel, over `held`.
    cover: Vec<u8>,
    /// The picture before the stroke, over `held`.
    before: RgbaImage,
    /// The part of the picture the stroke has reached, in whole blocks.
    held: Option<Area>,
    /// What has really changed.
    touched: Option<Area>,
    last: Option<Touch>,
    /// How far the next dab is from the last place.
    rest: f64,
}

/// The stroke's own memory grows by blocks of this side.
const BLOCK: u32 = 256;

impl Stroke {
    pub fn new(brush: Brush, pressure: Pressure, size: (u32, u32)) -> Stroke {
        Stroke {
            brush,
            pressure,
            size,
            cover: Vec::new(),
            before: RgbaImage::new(0, 0),
            held: None,
            touched: None,
            last: None,
            rest: 0.,
        }
    }

    /// Go on to `to`. The answer is the part of the picture that changed,
    /// already drawn into `pixels`.
    pub fn go(
        &mut self,
        to: Touch,
        pixels: &mut RgbaImage,
        selection: Option<&Mask>,
    ) -> Option<Area> {
        let dabs = self.dabs(to);
        let mut changed: Option<Area> = None;
        for dab in dabs {
            let radius = f64::from(self.radius(dab));
            let reach = radius + 1.;
            let Some(area) = Area::clipped(
                (dab.x - reach).floor() as i64,
                (dab.y - reach).floor() as i64,
                (dab.x + reach).ceil() as i64 + 1,
                (dab.y + reach).ceil() as i64 + 1,
                self.size,
            ) else {
                continue;
            };
            self.hold(area, pixels);
            self.dab(dab, area);
            changed = Some(changed.map_or(area, |changed| changed.union(area)));
        }
        let changed = changed?;
        self.mix(changed, pixels, selection);
        self.touched = Some(self.touched.map_or(changed, |area| area.union(changed)));
        Some(changed)
    }

    /// The finished stroke: where it changed the picture, and how that part
    /// was before.
    pub fn finish(self) -> Option<(Area, RgbaImage)> {
        let (touched, held) = (self.touched?, self.held?);
        let before = image::imageops::crop_imm(
            &self.before,
            touched.x - held.x,
            touched.y - held.y,
            touched.width,
            touched.height,
        );
        Some((touched, before.to_image()))
    }

    fn radius(&self, touch: Touch) -> f32 {
        let part = if self.pressure == Pressure::Size {
            touch.pressure.clamp(0.02, 1.)
        } else {
            1.
        };
        (self.brush.size * part * touch.widen / 2.).max(0.5)
    }

    /// The places of the tip between the last touch and this one, evenly
    /// spaced along the whole stroke.
    fn dabs(&mut self, to: Touch) -> Vec<Touch> {
        let Some(from) = self.last.replace(to) else {
            return vec![to];
        };
        let length = (to.x - from.x).hypot(to.y - from.y);
        let step = if self.brush.aliased {
            0.5
        } else {
            (f64::from(self.brush.size) * SPACING).max(0.5)
        };
        let mut dabs = Vec::new();
        let mut at = step - self.rest;
        while at <= length {
            let part = at / length;
            dabs.push(Touch {
                x: from.x + (to.x - from.x) * part,
                y: from.y + (to.y - from.y) * part,
                pressure: from.pressure + (to.pressure - from.pressure) * part as f32,
                widen: from.widen + (to.widen - from.widen) * part as f32,
            });
            at += step;
        }
        self.rest = length - (at - step);
        dabs
    }

    /// Keep the picture as it is now around `area`, before paint falls on it.
    fn hold(&mut self, area: Area, pixels: &RgbaImage) {
        let inside = |held: Area| {
            held.x <= area.x
                && held.y <= area.y
                && held.right() >= area.right()
                && held.bottom() >= area.bottom()
        };
        if self.held.is_some_and(inside) {
            return;
        }
        let wanted = self.held.map_or(area, |held| held.union(area));
        let left = wanted.x / BLOCK * BLOCK;
        let top = wanted.y / BLOCK * BLOCK;
        let grown = Area {
            x: left,
            y: top,
            width: (wanted.right().div_ceil(BLOCK) * BLOCK).min(self.size.0) - left,
            height: (wanted.bottom().div_ceil(BLOCK) * BLOCK).min(self.size.1) - top,
        };
        // The new part comes from the picture, the old one from what was kept:
        // the picture already has paint there.
        let mut before =
            image::imageops::crop_imm(pixels, grown.x, grown.y, grown.width, grown.height)
                .to_image();
        let mut cover = vec![0; grown.width as usize * grown.height as usize];
        if let Some(held) = self.held {
            let (dx, dy) = (held.x - grown.x, held.y - grown.y);
            image::imageops::replace(&mut before, &self.before, i64::from(dx), i64::from(dy));
            for row in 0..held.height as usize {
                let from = row * held.width as usize;
                let to = (row + dy as usize) * grown.width as usize + dx as usize;
                cover[to..to + held.width as usize]
                    .copy_from_slice(&self.cover[from..from + held.width as usize]);
            }
        }
        self.before = before;
        self.cover = cover;
        self.held = Some(grown);
    }

    fn dab(&mut self, dab: Touch, area: Area) {
        let Some(held) = self.held else {
            return;
        };
        let radius = self.radius(dab);
        let flow = if self.pressure == Pressure::Opacity {
            dab.pressure.clamp(0., 1.)
        } else {
            1.
        };
        let hard = self.brush.hardness.clamp(0., 1.) * radius;
        let aliased = self.brush.aliased;
        // A pencil of one pixel marks the pixel it is in.
        let single = aliased && self.brush.size <= 1.;
        for y in area.y..area.bottom() {
            let start = (y - held.y) as usize * held.width as usize;
            for x in area.x..area.right() {
                let dx = f64::from(x) + 0.5 - dab.x;
                let dy = f64::from(y) + 0.5 - dab.y;
                let distance = dx.hypot(dy) as f32;
                let part = if single {
                    f32::from(x == dab.x.floor() as u32 && y == dab.y.floor() as u32)
                } else if aliased {
                    f32::from(distance <= radius)
                } else {
                    tip(distance, radius, hard)
                };
                let cover = &mut self.cover[start + (x - held.x) as usize];
                *cover = (*cover).max((part * flow * 255.).round() as u8);
            }
        }
    }

    /// Lay the gathered paint over the picture as it was.
    fn mix(&self, area: Area, pixels: &mut RgbaImage, selection: Option<&Mask>) {
        let Some(held) = self.held else {
            return;
        };
        for y in area.y..area.bottom() {
            let start = (y - held.y) as usize * held.width as usize;
            let chosen = selection.map(|mask| mask.row(y));
            for x in area.x..area.right() {
                let cover = self.cover[start + (x - held.x) as usize];
                let mut part = f32::from(cover) / 255. * self.brush.opacity;
                if let Some(row) = chosen {
                    part *= f32::from(row[x as usize]) / 255.;
                }
                let under = *self.before.get_pixel(x - held.x, y - held.y);
                pixels.put_pixel(x, y, lay(self.brush.paint, part, under));
            }
        }
    }
}

/// How much a round tip covers at a distance from its middle.
fn tip(distance: f32, radius: f32, hard: f32) -> f32 {
    // Even a hard edge is a pixel soft, so it looks round.
    let edge = (radius + 0.5 - distance).clamp(0., 1.);
    if distance <= hard || hard >= radius {
        return edge;
    }
    let fall = ((distance - hard) / (radius - hard)).clamp(0., 1.);
    let soft = 1. - fall * fall * (3. - 2. * fall);
    soft.min(edge)
}

/// One pixel of paint over what is there.
pub fn lay(paint: Paint, part: f32, under: Rgba<u8>) -> Rgba<u8> {
    if part <= 0. {
        return under;
    }
    match paint {
        Paint::Colour(colour) => {
            let [r, g, b, a] = colour.0.map(f32::from);
            let alpha = a / 255. * part;
            over([r * alpha, g * alpha, b * alpha, 255. * alpha], under)
        }
        Paint::Clear => {
            let [r, g, b, a] = under.0;
            let alpha = (f32::from(a) * (1. - part)).round() as u8;
            // A clear pixel keeps no hidden colour.
            if alpha == 0 {
                Rgba([0; 4])
            } else {
                Rgba([r, g, b, alpha])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);

    fn brush(size: f32) -> Brush {
        Brush {
            size,
            hardness: 1.,
            opacity: 1.,
            paint: Paint::Colour(RED),
            aliased: false,
        }
    }

    fn touch(x: f64, y: f64) -> Touch {
        Touch {
            x,
            y,
            pressure: 1.,
            widen: 1.,
        }
    }

    fn draw(brush: Brush, places: &[(f64, f64)], selection: Option<&Mask>) -> RgbaImage {
        let mut picture = RgbaImage::from_pixel(400, 300, WHITE);
        let mut stroke = Stroke::new(brush, Pressure::Nothing, picture.dimensions());
        for (x, y) in places {
            stroke.go(touch(*x, *y), &mut picture, selection);
        }
        picture
    }

    #[test]
    fn a_stroke_is_a_line_as_wide_as_the_brush() {
        let picture = draw(brush(20.), &[(50., 100.), (350., 100.)], None);
        for x in [50, 137, 255, 256, 350] {
            assert_eq!(*picture.get_pixel(x, 100), RED, "{x}");
            assert_eq!(*picture.get_pixel(x, 92), RED, "{x}");
            assert_eq!(*picture.get_pixel(x, 112), WHITE, "{x}");
        }
        assert_eq!(*picture.get_pixel(30, 100), WHITE);
    }

    #[test]
    fn crossing_a_half_clear_stroke_does_not_darken_it() {
        let half = Brush {
            opacity: 0.5,
            ..brush(20.)
        };
        let there_and_back = [(50., 100.), (350., 100.), (50., 100.)];
        let picture = draw(half, &there_and_back, None);
        assert_eq!(picture.get_pixel(200, 100).0, [255, 128, 128, 255]);
    }

    #[test]
    fn a_soft_tip_fades_and_a_pencil_does_not() {
        let soft = Brush {
            hardness: 0.,
            ..brush(60.)
        };
        let picture = draw(soft, &[(200., 150.)], None);
        let green = |x: u32| picture.get_pixel(x, 150).0[1];
        assert!(green(200) < 5 && green(230) > 250);
        assert!((100..160).contains(&green(215)), "{}", green(215));
        let pencil = Brush {
            aliased: true,
            ..brush(9.)
        };
        let picture = draw(pencil, &[(20., 20.), (200., 133.)], None);
        assert!(
            picture
                .pixels()
                .all(|pixel| *pixel == RED || *pixel == WHITE)
        );
        let dot = Brush {
            aliased: true,
            ..brush(1.)
        };
        let picture = draw(dot, &[(20.9, 20.1)], None);
        assert_eq!(picture.pixels().filter(|p| **p == RED).count(), 1);
        assert_eq!(*picture.get_pixel(20, 20), RED);
    }

    #[test]
    fn the_eraser_clears_and_the_selection_holds_the_paint() {
        let eraser = Brush {
            paint: Paint::Clear,
            ..brush(20.)
        };
        let left = Mask::rectangle((400, 300), (0., 0., 200., 300.));
        let picture = draw(eraser, &[(150., 100.), (250., 100.)], Some(&left));
        assert_eq!(picture.get_pixel(180, 100).0, [0; 4]);
        assert_eq!(*picture.get_pixel(220, 100), WHITE);
    }

    #[test]
    fn a_stroke_tells_what_to_put_back() {
        let mut picture = crate::testing::coordinates(700, 600);
        let before = picture.clone();
        let mut stroke = Stroke::new(brush(30.), Pressure::Nothing, (700, 600));
        for (x, y) in [(20., 20.), (600., 500.), (900., 700.), (300., 10.)] {
            stroke.go(touch(x, y), &mut picture, None);
        }
        assert_ne!(picture, before);
        let (area, patch) = stroke.finish().unwrap();
        image::imageops::replace(&mut picture, &patch, i64::from(area.x), i64::from(area.y));
        assert_eq!(picture, before);
        let mut aside = Stroke::new(brush(30.), Pressure::Nothing, (700, 600));
        assert_eq!(aside.go(touch(-90., -90.), &mut picture, None), None);
        assert!(aside.finish().is_none());
    }

    #[test]
    fn pressure_narrows_or_thins_the_stroke() {
        let light = Touch {
            x: 200.,
            y: 150.,
            pressure: 0.5,
            widen: 1.,
        };
        let dot = |pressure| {
            let mut picture = RgbaImage::from_pixel(400, 300, WHITE);
            Stroke::new(brush(40.), pressure, (400, 300)).go(light, &mut picture, None);
            picture
        };
        assert_eq!(*dot(Pressure::Size).get_pixel(215, 150), WHITE);
        assert_eq!(*dot(Pressure::Nothing).get_pixel(215, 150), RED);
        assert_eq!(
            dot(Pressure::Opacity).get_pixel(215, 150).0,
            [255, 127, 127, 255]
        );
    }
}
