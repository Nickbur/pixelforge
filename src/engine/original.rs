//! What a layer was drawn from (spec LY-04, LY-10): the words of a text, or
//! pixels that lost something when the layer was scaled, turned or moved over
//! the edge of the picture. The Move tool starts from them every time, so
//! nothing is lost by using it often.

use super::float::Floating;
use super::shapes::Text;
use crate::picture::edit::Edit;
use image::RgbaImage;
use std::sync::Arc;

/// The text a layer shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub text: Text,
    /// The top left corner.
    pub at: (f64, f64),
}

/// Pixels as they were first, and how the layer shows them.
#[derive(Clone, Debug)]
pub struct Original {
    pub pixels: Arc<RgbaImage>,
    /// Where the middle lies on the picture.
    pub centre: (f64, f64),
    pub scale: f64,
    /// Clockwise, in degrees.
    pub angle: f64,
    /// Left and right are exchanged, before it is turned.
    pub mirrored: bool,
}

impl PartialEq for Original {
    fn eq(&self, other: &Original) -> bool {
        self.shares(other)
            && self.centre == other.centre
            && self.scale == other.scale
            && self.angle == other.angle
            && self.mirrored == other.mirrored
    }
}

impl Original {
    /// Both show the same pixels, which are in memory once.
    pub fn shares(&self, other: &Original) -> bool {
        Arc::ptr_eq(&self.pixels, &other.pixels)
    }

    /// The same of other pixels.
    fn of(&self, pixels: Arc<RgbaImage>) -> Original {
        Original { pixels, ..*self }
    }

    /// How it lies once the whole picture of `size` was changed. `None` when
    /// width and height no longer go together.
    fn after(&self, edit: Edit, size: (u32, u32)) -> Option<Original> {
        let (width, height) = (f64::from(size.0), f64::from(size.1));
        let (x, y) = self.centre;
        let mut scale = self.scale;
        let (centre, angle) = match edit {
            Edit::RotateRight => ((height - y, x), self.angle + 90.),
            Edit::RotateLeft => ((y, width - x), self.angle - 90.),
            Edit::RotateHalf => ((width - x, height - y), self.angle + 180.),
            Edit::FlipHorizontal => ((width - x, y), -self.angle),
            Edit::FlipVertical => ((x, height - y), 180. - self.angle),
            Edit::Crop(..) | Edit::Canvas { .. } => {
                let (dx, dy) = edit.shift(size)?;
                ((x + dx as f64, y + dy as f64), self.angle)
            }
            Edit::Resize {
                width: across,
                height: down,
                ..
            } => {
                let (across, down) = (f64::from(across) / width, f64::from(down) / height);
                let longest = f64::from(self.pixels.width().max(self.pixels.height()));
                // Whole sides are never in exact proportion; a pixel is.
                if (across - down).abs() * longest * scale >= 1. {
                    return None;
                }
                scale *= (across * down).sqrt();
                ((x * across, y * down), self.angle)
            }
        };
        let turns = matches!(edit, Edit::FlipHorizontal | Edit::FlipVertical);
        Some(Original {
            pixels: self.pixels.clone(),
            centre,
            scale,
            angle: 180. - (180. - angle).rem_euclid(360.),
            mirrored: self.mirrored != turns,
        })
    }
}

/// What the pixels of a layer were drawn from, for as long as they are that and
/// nothing else.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Words(Words),
    Original(Original),
}

impl Source {
    /// What to remember of pixels drawn into a picture of `size`: nothing, when
    /// all of them are there as they are.
    pub fn of(floating: &Floating, size: (u32, u32)) -> Option<Source> {
        (!floating.is_whole_on(size)).then(|| Source::Original(floating.original()))
    }

    pub fn words(&self) -> Option<&Words> {
        match self {
            Source::Words(words) => Some(words),
            Source::Original(_) => None,
        }
    }

    pub fn original(&self) -> Option<&Original> {
        match self {
            Source::Original(original) => Some(original),
            Source::Words(_) => None,
        }
    }

    /// The same once the whole picture of `size` was changed. Text that was
    /// only moved can still be typed in.
    pub fn after(&self, edit: Edit, size: (u32, u32)) -> Option<Source> {
        match self {
            Source::Words(words) => {
                let (x, y) = edit.shift(size)?;
                Some(Source::Words(Words {
                    at: (words.at.0 + x as f64, words.at.1 + y as f64),
                    ..words.clone()
                }))
            }
            Source::Original(original) => original.after(edit, size).map(Source::Original),
        }
    }

    /// The same with other pixels, when it has any.
    pub fn with_pixels(&self, pixels: &Arc<RgbaImage>) -> Source {
        match self {
            Source::Words(_) => self.clone(),
            Source::Original(original) => Source::Original(original.of(pixels.clone())),
        }
    }
}

/// The pixels a source keeps.
pub fn pixels_of(source: Option<&Source>) -> Option<&Arc<RgbaImage>> {
    Some(&source?.original()?.pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::sample::Method;
    use crate::testing::coordinates;
    use image::Rgba;
    use image::imageops::FilterType;

    const SIZE: (u32, u32) = (60, 40);

    /// A picture of `SIZE` with the pixels drawn as they lie.
    fn drawn(original: &Original, size: (u32, u32)) -> RgbaImage {
        let (corner, drawn) = Floating::of(original).settled(Method::Bilinear, size);
        let mut out = RgbaImage::new(size.0, size.1);
        image::imageops::replace(&mut out, &drawn, corner.0, corner.1);
        out
    }

    fn turned() -> Original {
        Original {
            pixels: Arc::new(coordinates(24, 12)),
            centre: (22., 17.),
            scale: 1.5,
            angle: 30.,
            mirrored: false,
        }
    }

    #[test]
    fn it_goes_along_with_the_whole_picture() {
        let original = turned();
        let shown = drawn(&original, SIZE);
        let fill = Rgba([0; 4]);
        for edit in [
            Edit::RotateLeft,
            Edit::RotateRight,
            Edit::RotateHalf,
            Edit::FlipHorizontal,
            Edit::FlipVertical,
            Edit::Crop(5, 3, 40, 30),
            Edit::Canvas {
                width: 80,
                height: 44,
                anchor: (0, 0),
                fill,
            },
        ] {
            let expected = edit.apply(&shown);
            let after = original.after(edit, SIZE).unwrap();
            let found = drawn(&after, expected.dimensions());
            for (x, y, pixel) in expected.enumerate_pixels() {
                let other = found.get_pixel(x, y);
                let apart = pixel.0.iter().zip(other.0).map(|(a, b)| a.abs_diff(b));
                assert!(apart.max() <= Some(1), "{edit:?} at {x}, {y}");
            }
            assert!(after.shares(&original) && after.angle.abs() <= 180.);
        }
    }

    #[test]
    fn mirrored_twice_or_turned_round_it_is_as_it_was() {
        let original = turned();
        for (edit, times) in [
            (Edit::FlipHorizontal, 2),
            (Edit::FlipVertical, 2),
            (Edit::RotateHalf, 2),
        ] {
            let after = (0..times).fold(original.clone(), |o, _| o.after(edit, SIZE).unwrap());
            assert_eq!(after, original, "{edit:?}");
        }
        let right = original.after(Edit::RotateRight, SIZE).unwrap();
        let back = right.after(Edit::RotateLeft, (SIZE.1, SIZE.0)).unwrap();
        assert_eq!(back, original);
    }

    #[test]
    fn a_resize_keeps_it_only_in_proportion() {
        let resize = |width, height| Edit::Resize {
            width,
            height,
            filter: FilterType::Triangle,
        };
        let half = turned().after(resize(30, 20), SIZE).unwrap();
        assert_eq!((half.scale, half.centre), (0.75, (11., 8.5)));
        assert!(turned().after(resize(31, 20), SIZE).is_some(), "rounding");
        assert!(turned().after(resize(60, 20), SIZE).is_none());
    }

    #[test]
    fn only_what_would_be_lost_is_remembered() {
        let mut floating = Floating::at_corner(coordinates(20, 10), (3., 4.));
        assert_eq!(Source::of(&floating, SIZE), None);
        floating.centre.0 += 30.;
        assert!(Source::of(&floating, SIZE).is_none(), "up to the edge");
        floating.centre.0 += 30.;
        let source = Source::of(&floating, SIZE).unwrap();
        assert_eq!(Floating::of(source.original().unwrap()), floating);
        floating.centre.0 -= 60.5;
        assert!(Source::of(&floating, SIZE).is_some(), "between two pixels");
        floating.centre.0 += 0.5;
        floating.scale = 0.2;
        assert!(Source::of(&floating, SIZE).is_some());
        assert!(source.words().is_none() && pixels_of(Some(&source)).is_some());
        assert!(pixels_of(None).is_none());
    }
}
