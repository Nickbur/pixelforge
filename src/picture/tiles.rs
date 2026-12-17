//! Pictures of any size on the screen: the picture is kept at full size and
//! at halves of it, and only the tiles in view are handed to the renderer
//! (spec CQ-01). A tile is at most [`TILE`] device pixels plus a border.

use crate::engine::Area;
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::Arc;

/// The side of a tile in texture pixels, without its border.
pub const TILE: u32 = 512;

/// One pixel of the neighbours around every tile. The renderer blends
/// neighbouring pixels when it scales; without the border it would blend the
/// tile's edge with whatever lies next to it in its texture and draw seams.
pub const BORDER: u32 = 1;

/// The picture at full size, then at one half, one quarter and so on.
#[derive(Clone, Debug)]
pub struct Pyramid {
    levels: Vec<Arc<RgbaImage>>,
}

impl Pyramid {
    pub fn build(full: Arc<RgbaImage>) -> Pyramid {
        let depth = depth_of(full.dimensions());
        Pyramid::build_to(full, depth)
    }

    /// With this many sizes: a part of a larger picture needs all the sizes
    /// the whole has.
    pub fn build_to(full: Arc<RgbaImage>, depth: usize) -> Pyramid {
        let mut levels = vec![full];
        while levels.len() < depth {
            levels.push(Arc::new(halve(&levels[levels.len() - 1])));
        }
        Pyramid { levels }
    }

    /// The same part of every size. `area` starts on whole pixels of the
    /// smallest size and ends on them or at the edge of the picture.
    pub fn cut(&self, area: Area) -> Pyramid {
        let part = |(level, pixels): (usize, &Arc<RgbaImage>)| {
            let area = area.halved(level);
            let part =
                image::imageops::crop_imm(&**pixels, area.x, area.y, area.width, area.height);
            Arc::new(part.to_image())
        };
        Pyramid {
            levels: self.levels.iter().enumerate().map(part).collect(),
        }
    }

    /// A picture of `size`, clear but for this one at `corner`, which lies
    /// where [`Pyramid::cut`] allows it to.
    pub fn spread(&self, corner: (u32, u32), size: (u32, u32)) -> Pyramid {
        let whole = Area::whole(size.0, size.1);
        let wide = |(level, part): (usize, &Arc<RgbaImage>)| {
            let size = whole.halved(level);
            let mut wide = RgbaImage::new(size.width, size.height);
            let (x, y) = (i64::from(corner.0 >> level), i64::from(corner.1 >> level));
            image::imageops::replace(&mut wide, &**part, x, y);
            Arc::new(wide)
        };
        Pyramid {
            levels: self.levels.iter().enumerate().map(wide).collect(),
        }
    }

    pub fn full(&self) -> &Arc<RgbaImage> {
        &self.levels[0]
    }

    /// How many sizes there are, the full one included.
    pub fn depth(&self) -> usize {
        self.levels.len()
    }

    /// The picture at one over two to the power of `level`.
    pub fn level(&self, level: usize) -> &Arc<RgbaImage> {
        &self.levels[level]
    }

    /// What the picture and its halves take in memory.
    pub fn bytes(&self) -> u64 {
        self.levels.iter().map(|l| l.as_raw().len() as u64).sum()
    }

    /// A copy of one rectangle of the full picture.
    pub fn copy(&self, area: Area) -> RgbaImage {
        image::imageops::crop_imm(
            self.full().as_ref(),
            area.x,
            area.y,
            area.width,
            area.height,
        )
        .to_image()
    }

    /// Put `pixels` over a rectangle of the full picture.
    pub fn write(&mut self, area: Area, pixels: &RgbaImage) {
        self.change(area, |full| {
            image::imageops::replace(full, pixels, i64::from(area.x), i64::from(area.y));
        });
    }

    /// Change the full picture inside `area` and bring the same part of every
    /// half up to date. The rest is not touched, so a brush stroke costs what
    /// it covers and not what the picture has.
    pub fn change(&mut self, area: Area, change: impl FnOnce(&mut RgbaImage)) {
        change(Arc::make_mut(self.full_mut()));
        self.refresh(area);
    }

    /// The full picture, to be changed in place. [`Pyramid::refresh`] has to
    /// follow.
    pub fn full_mut(&mut self) -> &mut Arc<RgbaImage> {
        &mut self.levels[0]
    }

    /// Bring the halves up to date after the full picture changed in `area`.
    pub fn refresh(&mut self, area: Area) {
        let mut area = area;
        for level in 1..self.levels.len() {
            let (done, rest) = self.levels.split_at_mut(level);
            let half = Arc::make_mut(&mut rest[0]);
            let left = area.x / 2;
            let top = area.y / 2;
            area = Area {
                x: left,
                y: top,
                width: area.right().div_ceil(2) - left,
                height: area.bottom().div_ceil(2) - top,
            };
            halve_into(&done[level - 1], half, area);
        }
    }

    /// How to draw at `zoom` device pixels per picture pixel: the smallest
    /// level that still has a texture pixel for every device pixel, or the
    /// full picture with each pixel repeated, so it stays sharp when enlarged.
    pub fn detail(&self, zoom: f64) -> Detail {
        if zoom > 1. {
            return Detail {
                level: 0,
                repeat: (zoom.ceil() as u32).min(MAX_REPEAT),
            };
        }
        let level = (1. / zoom).log2().floor().max(0.) as usize;
        Detail {
            level: level.min(self.levels.len() - 1),
            repeat: 1,
        }
    }

    /// The picture pixels one tile covers at `detail`.
    pub fn span(detail: Detail) -> u32 {
        (TILE / detail.repeat) << detail.level
    }

    /// The texture of the tile at column `x`, row `y`, in the renderer's
    /// BGRA order.
    pub fn tile(&self, detail: Detail, x: u32, y: u32) -> Tile {
        let source = &self.levels[detail.level];
        Tile::of(source, (0, 0), source.dimensions(), detail, (x, y))
    }
}

/// How many sizes a picture has: halves down to one tile.
pub fn depth_of((width, height): (u32, u32)) -> usize {
    let mut longest = width.max(height);
    let mut depth = 1;
    while longest > TILE {
        longest = longest.div_ceil(2);
        depth += 1;
    }
    depth
}

impl Tile {
    /// The part of a level of `size` that a tile takes its pixels from.
    pub fn source(size: (u32, u32), detail: Detail, (x, y): (u32, u32)) -> Area {
        let side = i64::from(TILE / detail.repeat);
        let (left, top) = (i64::from(x) * side, i64::from(y) * side);
        let border = i64::from(BORDER);
        Area::clipped(
            left - border,
            top - border,
            left + side + border,
            top + side + border,
            size,
        )
        .expect("only tiles of the picture are asked for")
    }

    /// The tile at column `x`, row `y` of a level of `size`, from the part of
    /// it that starts at `corner`.
    pub fn of(
        source: &RgbaImage,
        corner: (u32, u32),
        size: (u32, u32),
        detail: Detail,
        (x, y): (u32, u32),
    ) -> Tile {
        let side = TILE / detail.repeat;
        let (left, top) = (x * side, y * side);
        let width = side.min(size.0 - left);
        let height = side.min(size.1 - top);
        let repeat = detail.repeat;
        let (out_width, out_height) = (width * repeat + 2 * BORDER, height * repeat + 2 * BORDER);
        let (last_x, last_y) = (size.0 - 1, size.1 - 1);
        // The source pixel of a texture pixel: the border belongs to the
        // neighbours, or repeats the edge where the picture ends.
        let source_at = |out: u32, start: u32, last: u32, corner: u32| {
            let offset = i64::from(out) - i64::from(BORDER);
            let pixel = i64::from(start) + offset.div_euclid(i64::from(repeat));
            pixel.clamp(0, i64::from(last)) as u32 - corner
        };
        let columns: Vec<usize> = (0..out_width)
            .map(|out| source_at(out, left, last_x, corner.0) as usize * 4)
            .collect();
        let row_bytes = source.width() as usize * 4;
        let raw = source.as_raw();
        let mut texture = Vec::with_capacity((out_width * out_height * 4) as usize);
        for out in 0..out_height {
            let start = source_at(out, top, last_y, corner.1) as usize * row_bytes;
            let row = &raw[start..start + row_bytes];
            for &column in &columns {
                let pixel = &row[column..column + 4];
                texture.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        Tile {
            width,
            height,
            texture: RgbaImage::from_raw(out_width, out_height, texture)
                .expect("the buffer holds the tile"),
        }
    }
}

/// Every pixel `times` over, across and down.
pub fn repeated(pixels: &RgbaImage, times: u32) -> RgbaImage {
    if times == 1 {
        return pixels.clone();
    }
    let (width, height) = pixels.dimensions();
    RgbaImage::from_fn(width * times, height * times, |x, y| {
        *pixels.get_pixel(x / times, y / times)
    })
}

/// At more than this a texture pixel covers several device pixels; the blend
/// between them is then too narrow to see.
const MAX_REPEAT: u32 = 32;

/// Which level a tile comes from, and how often its pixels repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Detail {
    pub level: usize,
    pub repeat: u32,
}

pub struct Tile {
    /// The pixels of the level the tile covers, without the border.
    pub width: u32,
    pub height: u32,
    pub texture: RgbaImage,
}

/// The picture at half its size.
fn halve(source: &RgbaImage) -> RgbaImage {
    let (width, height) = (source.width().div_ceil(2), source.height().div_ceil(2));
    let mut half = RgbaImage::new(width, height);
    halve_into(source, &mut half, Area::whole(width, height));
    half
}

/// Fill `area` of the half: every pixel is the mean of four, weighted by their
/// alpha so clear pixels don't darken an edge.
fn halve_into(source: &RgbaImage, half: &mut RgbaImage, area: Area) {
    let stride = source.width() as usize * 4;
    let (last_x, last_y) = (source.width() as usize - 1, source.height() as usize - 1);
    let raw = source.as_raw();
    let out_stride = half.width() as usize * 4;
    let (left, right) = (area.x as usize, area.right() as usize);
    half.par_chunks_mut(out_stride)
        .enumerate()
        .skip(area.y as usize)
        .take(area.height as usize)
        .for_each(|(y, row)| {
            let upper = 2 * y * stride;
            let lower = (2 * y + 1).min(last_y) * stride;
            let row = &mut row[left * 4..right * 4];
            for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(left..) {
                let left = 2 * x * 4;
                let right = (2 * x + 1).min(last_x) * 4;
                let four = [upper + left, upper + right, lower + left, lower + right];
                let alpha: u32 = four.iter().map(|&at| u32::from(raw[at + 3])).sum();
                if alpha == 0 {
                    *pixel = [0; 4];
                    continue;
                }
                for channel in 0..3 {
                    let sum: u32 = four
                        .iter()
                        .map(|&at| u32::from(raw[at + channel]) * u32::from(raw[at + 3]))
                        .sum();
                    pixel[channel] = ((sum + alpha / 2) / alpha) as u8;
                }
                pixel[3] = ((alpha + 2) / 4) as u8;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::coordinates;
    use image::Rgba;

    #[test]
    fn halves_go_down_to_one_tile() {
        let pyramid = Pyramid::build(Arc::new(RgbaImage::new(2000, 900)));
        let sizes: Vec<_> = pyramid.levels.iter().map(|l| l.dimensions()).collect();
        assert_eq!(sizes, [(2000, 900), (1000, 450), (500, 225)]);
        assert_eq!(pyramid.full().width(), 2000);
    }

    #[test]
    fn a_part_keeps_every_size_and_finds_its_place_again() {
        let mut source = RgbaImage::new(1500, 1100);
        image::imageops::replace(&mut source, &coordinates(203, 77), 900, 1023);
        let whole = Pyramid::build(Arc::new(source));
        assert_eq!(whole.depth(), depth_of((1500, 1100)));
        let area = Area {
            x: 900,
            y: 1020,
            width: 204,
            height: 80,
        };
        let part = whole.cut(area);
        let sizes: Vec<_> = part.levels.iter().map(|l| l.dimensions()).collect();
        assert_eq!(sizes, [(204, 80), (102, 40), (51, 20)]);
        let anew = Pyramid::build_to(part.full().clone(), 3);
        let again = part.spread((900, 1020), (1500, 1100));
        for level in 0..3 {
            assert!(part.level(level) == anew.level(level), "level {level}");
            assert!(again.level(level) == whole.level(level), "level {level}");
        }
    }

    #[test]
    fn a_tile_comes_from_the_part_it_names() {
        let source = image::imageops::resize(
            &coordinates(200, 100),
            1100,
            900,
            image::imageops::FilterType::Nearest,
        );
        let pyramid = Pyramid::build(Arc::new(source.clone()));
        for (detail, places) in [
            (1, [(0, 0), (1, 1), (2, 0)]),
            (5, [(0, 0), (3, 2), (10, 8)]),
        ] {
            let detail = Detail {
                level: 0,
                repeat: detail,
            };
            for place in places {
                let area = Tile::source(source.dimensions(), detail, place);
                let part = pyramid.copy(area);
                let tile = Tile::of(&part, (area.x, area.y), source.dimensions(), detail, place);
                let whole = pyramid.tile(detail, place.0, place.1);
                assert!(tile.texture == whole.texture, "{detail:?} {place:?}");
            }
        }
    }

    #[test]
    fn a_half_averages_by_alpha() {
        let mut source = RgbaImage::from_pixel(3, 1, Rgba([100, 0, 0, 255]));
        source.put_pixel(1, 0, Rgba([0, 255, 0, 0]));
        let half = halve(&source);
        assert_eq!(half.dimensions(), (2, 1));
        assert_eq!(half.get_pixel(0, 0).0, [100, 0, 0, 128]);
        assert_eq!(half.get_pixel(1, 0).0, [100, 0, 0, 255], "the odd edge");
        assert_eq!(halve(&RgbaImage::new(2, 2)).get_pixel(0, 0).0, [0; 4]);
    }

    #[test]
    fn a_change_in_one_place_gives_the_same_halves_as_building_them_anew() {
        let source = image::imageops::resize(
            &coordinates(200, 180),
            1701,
            1203,
            image::imageops::FilterType::Triangle,
        );
        let mut pyramid = Pyramid::build(Arc::new(source.clone()));
        let area = Area {
            x: 333,
            y: 1101,
            width: 1368,
            height: 102,
        };
        let paint = RgbaImage::from_pixel(area.width, area.height, Rgba([9, 200, 30, 120]));
        let before = pyramid.copy(area);
        pyramid.write(area, &paint);
        let mut changed = source.clone();
        image::imageops::replace(&mut changed, &paint, 333, 1101);
        let anew = Pyramid::build(Arc::new(changed));
        for (level, (kept, built)) in pyramid.levels.iter().zip(&anew.levels).enumerate() {
            assert!(kept == built, "level {level}");
        }
        pyramid.write(area, &before);
        assert!(pyramid.full().as_ref() == &source);
        assert!(pyramid.bytes() > source.as_raw().len() as u64);
    }

    #[test]
    fn the_detail_follows_the_zoom() {
        let pyramid = Pyramid::build(Arc::new(RgbaImage::new(4096, 10)));
        let at = |zoom| {
            let detail = pyramid.detail(zoom);
            (detail.level, detail.repeat)
        };
        assert_eq!(at(1.), (0, 1));
        assert_eq!(at(0.6), (0, 1));
        assert_eq!(at(0.5), (1, 1));
        assert_eq!(at(0.13), (2, 1));
        assert_eq!(at(0.001), (3, 1), "never past the smallest level");
        assert_eq!(at(2.5), (0, 3));
        assert_eq!(at(32.), (0, 32));
        assert_eq!(Pyramid::span(pyramid.detail(0.25)), 2048);
        assert_eq!(Pyramid::span(pyramid.detail(32.)), 16);
    }

    #[test]
    fn a_tile_carries_its_neighbours_in_the_border() {
        let mut source = coordinates(200, 100);
        source = image::imageops::resize(&source, 600, 100, image::imageops::FilterType::Nearest);
        let pyramid = Pyramid::build(Arc::new(source.clone()));
        let whole = Detail {
            level: 0,
            repeat: 1,
        };
        let tile = pyramid.tile(whole, 1, 0);
        assert_eq!((tile.width, tile.height), (88, 100));
        assert_eq!(tile.texture.dimensions(), (90, 102));
        let red = |x: u32, y: u32| tile.texture.get_pixel(x, y).0[2];
        assert_eq!(
            red(0, 1),
            source.get_pixel(511, 0).0[0],
            "the left neighbour"
        );
        assert_eq!(red(1, 1), source.get_pixel(512, 0).0[0]);
        assert_eq!(
            red(89, 1),
            source.get_pixel(599, 0).0[0],
            "the edge repeats"
        );
    }

    #[test]
    fn an_enlarged_pixel_stays_a_square() {
        let pyramid = Pyramid::build(Arc::new(coordinates(8, 8)));
        let tile = pyramid.tile(
            Detail {
                level: 0,
                repeat: 4,
            },
            0,
            0,
        );
        assert_eq!(tile.texture.dimensions(), (34, 34));
        let columns: Vec<u8> = (1..9).map(|x| tile.texture.get_pixel(x, 1).0[2]).collect();
        assert_eq!(columns, [0, 0, 0, 0, 1, 1, 1, 1]);
    }
}
