//! Turning, mirroring and cropping a JPEG without decoding it (spec GE-10):
//! the blocks it is made of are moved as they are.

use turbojpeg::{Decompressor, Transform, TransformCrop, TransformOp, Transformer};

/// A change that blocks can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Left,
    Right,
    Half,
    Mirror,
    Flip,
    /// Left, top, width, height.
    Crop(u32, u32, u32, u32),
}

/// The sides of the blocks a JPEG is made of: 8 pixels, or 16 where the
/// colours are kept at half the size.
pub fn block(jpeg: &[u8]) -> Option<(u32, u32)> {
    let header = Decompressor::new().ok()?.read_header(jpeg).ok()?;
    Some((
        header.subsamp.mcu_width() as u32,
        header.subsamp.mcu_height() as u32,
    ))
}

/// The turns that bring a picture with this EXIF orientation upright.
fn upright(orientation: u16) -> &'static [Turn] {
    match orientation {
        2 => &[Turn::Mirror],
        3 => &[Turn::Half],
        4 => &[Turn::Flip],
        5 => &[Turn::Right, Turn::Mirror],
        6 => &[Turn::Right],
        7 => &[Turn::Left, Turn::Mirror],
        8 => &[Turn::Left],
        _ => &[],
    }
}

/// The file with the turns made, or `None` when a block would have to be cut:
/// then the picture has to be encoded again.
pub fn apply(jpeg: &[u8], orientation: u16, turns: &[Turn]) -> Option<Vec<u8>> {
    let mut transformer = Transformer::new().ok()?;
    let mut out = jpeg.to_vec();
    for turn in upright(orientation).iter().chain(turns) {
        let mut transform = match *turn {
            Turn::Left => Transform::op(TransformOp::Rot270),
            Turn::Right => Transform::op(TransformOp::Rot90),
            Turn::Half => Transform::op(TransformOp::Rot180),
            Turn::Mirror => Transform::op(TransformOp::Hflip),
            Turn::Flip => Transform::op(TransformOp::Vflip),
            Turn::Crop(x, y, width, height) => {
                let (across, down) = block(&out)?;
                if !x.is_multiple_of(across) || !y.is_multiple_of(down) {
                    return None;
                }
                let mut transform = Transform::default();
                transform.crop = Some(TransformCrop {
                    x: x as usize,
                    y: y as usize,
                    width: Some(width as usize),
                    height: Some(height as usize),
                });
                transform
            }
        };
        transform.perfect = true;
        transform.optimize = true;
        out = transformer.transform_to_vec(&transform, &out).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::edit::Edit;
    use image::{Rgba, RgbaImage};
    use turbojpeg::{Image, PixelFormat, Subsamp};

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let pixels = RgbaImage::from_fn(width, height, |x, y| {
            Rgba([(x * 2) as u8, (y * 2) as u8, 90, 255])
        });
        let image = Image {
            pixels: pixels.as_raw().as_slice(),
            width: width as usize,
            pitch: width as usize * 4,
            height: height as usize,
            format: PixelFormat::RGBA,
        };
        turbojpeg::compress(image, 92, Subsamp::Sub2x2)
            .unwrap()
            .to_vec()
    }

    fn decoded(jpeg: &[u8]) -> RgbaImage {
        image::load_from_memory(jpeg).unwrap().into_rgba8()
    }

    fn near(a: &RgbaImage, b: &RgbaImage) {
        assert_eq!(a.dimensions(), b.dimensions());
        let far = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .filter(|(a, b)| a.abs_diff(**b) > 3)
            .count();
        assert!(far * 200 < a.as_raw().len(), "{far} values differ");
    }

    #[test]
    fn whole_blocks_turn_as_the_pixels_do() {
        let file = jpeg(96, 64);
        let pixels = decoded(&file);
        for (turn, edit) in [
            (Turn::Left, Edit::RotateLeft),
            (Turn::Right, Edit::RotateRight),
            (Turn::Half, Edit::RotateHalf),
            (Turn::Mirror, Edit::FlipHorizontal),
            (Turn::Flip, Edit::FlipVertical),
            (Turn::Crop(16, 32, 50, 20), Edit::Crop(16, 32, 50, 20)),
        ] {
            let turned = apply(&file, 1, &[turn]).unwrap();
            near(&decoded(&turned), &edit.apply(&pixels));
        }
        let around = apply(&file, 1, &[Turn::Left, Turn::Right]).unwrap();
        assert_eq!(decoded(&around), pixels, "not a level is lost");
        assert_eq!(block(&file), Some((16, 16)));
    }

    #[test]
    fn a_cut_block_needs_encoding() {
        let odd = jpeg(90, 60);
        assert!(apply(&odd, 1, &[Turn::Mirror]).is_none());
        assert!(apply(&odd, 1, &[Turn::Crop(8, 0, 20, 20)]).is_none());
        assert!(apply(&odd, 1, &[Turn::Crop(16, 16, 20, 20)]).is_some());
        assert!(apply(b"nonsense", 1, &[Turn::Left]).is_none());
    }

    #[test]
    fn every_orientation_comes_upright() {
        use image::metadata::Orientation;
        let file = jpeg(64, 32);
        for orientation in 1..=8 {
            let mut expected = image::DynamicImage::ImageRgba8(decoded(&file));
            expected.apply_orientation(Orientation::from_exif(orientation as u8).unwrap());
            let turned = apply(&file, orientation, &[]).unwrap();
            near(&decoded(&turned), &expected.into_rgba8());
        }
    }
}
