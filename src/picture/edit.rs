//! Changes to the whole picture that need no settings but a size: mirror,
//! quarter turns, crop, resize and canvas size (spec GE-01, GE-02, GE-05,
//! GE-08, GE-09).

use super::lossless::Turn;
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    RotateLeft,
    RotateRight,
    RotateHalf,
    FlipHorizontal,
    FlipVertical,
    /// Left, top, width, height in pixels.
    Crop(u32, u32, u32, u32),
    Resize {
        width: u32,
        height: u32,
        filter: FilterType,
    },
    /// The new size, and where the picture sits on it: -1, 0 or 1 across and
    /// down. New area takes `fill`.
    Canvas {
        width: u32,
        height: u32,
        anchor: (i8, i8),
        fill: Rgba<u8>,
    },
}

impl Edit {
    pub fn label(self) -> &'static str {
        match self {
            Edit::RotateLeft => "Rotate left",
            Edit::RotateRight => "Rotate right",
            Edit::RotateHalf => "Rotate 180 degrees",
            Edit::FlipHorizontal => "Flip horizontally",
            Edit::FlipVertical => "Flip vertically",
            Edit::Crop(..) => "Crop",
            Edit::Resize { .. } => "Resize",
            Edit::Canvas { .. } => "Canvas size",
        }
    }

    /// The same on the blocks of a JPEG (spec GE-10).
    pub fn turn(self) -> Option<Turn> {
        Some(match self {
            Edit::RotateLeft => Turn::Left,
            Edit::RotateRight => Turn::Right,
            Edit::RotateHalf => Turn::Half,
            Edit::FlipHorizontal => Turn::Mirror,
            Edit::FlipVertical => Turn::Flip,
            Edit::Crop(x, y, width, height) => Turn::Crop(x, y, width, height),
            Edit::Resize { .. } | Edit::Canvas { .. } => return None,
        })
    }

    /// The same for a layer that lets the one under it through: new area there
    /// stays clear.
    pub fn over(self) -> Edit {
        match self {
            Edit::Canvas {
                width,
                height,
                anchor,
                ..
            } => Edit::Canvas {
                width,
                height,
                anchor,
                fill: Rgba([0; 4]),
            },
            edit => edit,
        }
    }

    /// How far everything on a picture of `size` moves, when moving is all it
    /// does.
    pub fn shift(self, size: (u32, u32)) -> Option<(i64, i64)> {
        match self {
            Edit::Crop(x, y, ..) => Some((-i64::from(x), -i64::from(y))),
            Edit::Canvas {
                width,
                height,
                anchor,
                ..
            } => Some((
                placed(width, size.0, anchor.0),
                placed(height, size.1, anchor.1),
            )),
            _ => None,
        }
    }

    pub fn apply(self, pixels: &RgbaImage) -> RgbaImage {
        match self {
            Edit::RotateLeft => imageops::rotate270(pixels),
            Edit::RotateRight => imageops::rotate90(pixels),
            Edit::RotateHalf => imageops::rotate180(pixels),
            Edit::FlipHorizontal => imageops::flip_horizontal(pixels),
            Edit::FlipVertical => imageops::flip_vertical(pixels),
            Edit::Crop(x, y, width, height) => {
                imageops::crop_imm(pixels, x, y, width.max(1), height.max(1)).to_image()
            }
            Edit::Resize {
                width,
                height,
                filter,
            } => imageops::resize(pixels, width.max(1), height.max(1), filter),
            Edit::Canvas {
                width,
                height,
                anchor,
                fill,
            } => {
                let mut canvas = RgbaImage::from_pixel(width.max(1), height.max(1), fill);
                imageops::replace(
                    &mut canvas,
                    pixels,
                    placed(width, pixels.width(), anchor.0),
                    placed(height, pixels.height(), anchor.1),
                );
                canvas
            }
        }
    }
}

/// Where the inner length starts on the outer one, set to its -1, 0 or 1 side.
fn placed(outer: u32, inner: u32, side: i8) -> i64 {
    (i64::from(outer) - i64::from(inner)) * i64::from(side + 1) / 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::coordinates;

    fn pixel(image: &RgbaImage, x: u32, y: u32) -> (u8, u8) {
        let [column, row, ..] = image.get_pixel(x, y).0;
        (column, row)
    }

    #[test]
    fn turns_and_mirrors_move_the_corner_where_they_should() {
        let picture = coordinates(5, 3);
        let left = Edit::RotateLeft.apply(&picture);
        assert_eq!((left.dimensions(), pixel(&left, 0, 0)), ((3, 5), (4, 0)));
        let right = Edit::RotateRight.apply(&picture);
        assert_eq!((right.dimensions(), pixel(&right, 0, 0)), ((3, 5), (0, 2)));
        assert_eq!(pixel(&Edit::FlipHorizontal.apply(&picture), 0, 0), (4, 0));
        assert_eq!(pixel(&Edit::FlipVertical.apply(&picture), 0, 0), (0, 2));
        assert_eq!(pixel(&Edit::RotateHalf.apply(&picture), 0, 0), (4, 2));
    }

    #[test]
    fn crop_and_resize_give_the_asked_size() {
        let cropped = Edit::Crop(2, 1, 4, 3).apply(&coordinates(10, 10));
        assert_eq!(
            (cropped.dimensions(), pixel(&cropped, 0, 0)),
            ((4, 3), (2, 1))
        );
        let edit = Edit::Resize {
            width: 20,
            height: 0,
            filter: FilterType::Nearest,
        };
        assert_eq!(edit.apply(&coordinates(10, 10)).dimensions(), (20, 1));
    }

    #[test]
    fn the_canvas_grows_and_shrinks_around_its_anchor() {
        let fill = Rgba([9, 9, 9, 255]);
        let canvas = |width, height, anchor| {
            Edit::Canvas {
                width,
                height,
                anchor,
                fill,
            }
            .apply(&coordinates(4, 4))
        };
        let centred = canvas(8, 8, (0, 0));
        assert_eq!(
            (pixel(&centred, 0, 0), pixel(&centred, 2, 2)),
            ((9, 9), (0, 0))
        );
        assert_eq!(pixel(&canvas(8, 8, (1, 1)), 4, 4), (0, 0));
        assert_eq!(pixel(&canvas(2, 2, (-1, -1)), 1, 1), (1, 1));
        assert_eq!(pixel(&canvas(2, 2, (1, 1)), 0, 0), (2, 2));
    }

    #[test]
    fn a_layer_above_gets_clear_area_and_text_moves_along() {
        let canvas = Edit::Canvas {
            width: 8,
            height: 6,
            anchor: (1, 0),
            fill: Rgba([9, 9, 9, 255]),
        };
        let over = canvas.over().apply(&coordinates(4, 4));
        assert_eq!(over.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(pixel(&over, 4, 1), (0, 0));
        assert_eq!(canvas.shift((4, 4)), Some((4, 1)));
        assert_eq!(Edit::Crop(3, 2, 1, 1).shift((9, 9)), Some((-3, -2)));
        assert_eq!(Edit::RotateHalf.over(), Edit::RotateHalf);
        assert_eq!(Edit::RotateHalf.shift((9, 9)), None);
    }
}
