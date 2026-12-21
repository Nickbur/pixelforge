//! The layers of a picture (spec LY): what each holds, how they look
//! together, and how they are put in order. A picture from a file without
//! layers is a stack of one, and nothing about it costs more for that.
//!
//! The active layer covers the whole picture, so every tool works in the
//! picture's own coordinates. The others rest: they keep only the rectangle
//! that has something in it, so a line of text on a large photo takes a
//! megabyte and not a hundred.

use super::Area;
use super::blend::{self, Blend};
use super::fill;
use super::float::Floating;
use super::original::{Original, Source, pixels_of};
use crate::picture::tiles::{Detail, Pyramid, Tile, depth_of};
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The name a picture's own pixels get.
pub const BOTTOM: &str = "Background";

/// What the panel sets for a layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub name: String,
    pub visible: bool,
    /// From 0 to 1.
    pub opacity: f32,
    pub blend: Blend,
}

impl Look {
    pub fn named(name: impl Into<String>) -> Look {
        Look {
            name: name.into(),
            visible: true,
            opacity: 1.,
            blend: Blend::Normal,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Layer {
    /// Its own for as long as it lives.
    pub id: u64,
    pub look: Look,
    pub source: Option<Source>,
    /// Another one after every change of the pixels.
    mark: u64,
    /// Some of the picture is not covered by it.
    clear: bool,
    /// Where its pixels start on the picture.
    corner: (u32, u32),
    pyramid: Pyramid,
}

/// A number nothing had before.
fn fresh() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn has_clear(pixels: &RgbaImage) -> bool {
    pixels
        .as_raw()
        .par_chunks(1 << 16)
        .any(|part| part.as_chunks::<4>().0.iter().any(|pixel| pixel[3] < 255))
}

/// The smallest rectangle with everything that is not clear.
pub fn content(pixels: &RgbaImage) -> Option<Area> {
    let width = pixels.width().max(1) as usize;
    pixels
        .as_raw()
        .par_chunks(width * 4)
        .enumerate()
        .filter_map(|(y, row)| {
            let row = row.as_chunks::<4>().0;
            let left = row.iter().position(|pixel| pixel[3] > 0)?;
            let right = row.iter().rposition(|pixel| pixel[3] > 0)?;
            Some(Area {
                x: left as u32,
                y: y as u32,
                width: (right - left) as u32 + 1,
                height: 1,
            })
        })
        .reduce_with(Area::union)
}

/// The rectangle grown to whole pixels of the picture's smallest size.
fn aligned(area: Area, size: (u32, u32)) -> Area {
    let step = 1 << (depth_of(size) - 1);
    let (x, y) = (area.x / step * step, area.y / step * step);
    Area {
        x,
        y,
        width: (area.right().div_ceil(step) * step).min(size.0) - x,
        height: (area.bottom().div_ceil(step) * step).min(size.1) - y,
    }
}

impl Layer {
    /// A layer that covers the whole picture. `clear` says whether any of its
    /// pixels lets through what is under it.
    fn whole(look: Look, pixels: Arc<RgbaImage>, clear: bool) -> Layer {
        Layer {
            id: fresh(),
            look,
            source: None,
            mark: fresh(),
            clear,
            corner: (0, 0),
            pyramid: Pyramid::build(pixels),
        }
    }

    /// Pixels of their own size with their top left corner at `corner` of a
    /// picture of `size`. What lies beside the picture is cut off.
    pub fn of_piece(look: Look, size: (u32, u32), corner: (i64, i64), piece: &RgbaImage) -> Layer {
        let covered = Area::clipped(
            corner.0,
            corner.1,
            corner.0 + i64::from(piece.width()),
            corner.1 + i64::from(piece.height()),
            size,
        );
        let area = aligned(covered.unwrap_or(Area::whole(1, 1)), size);
        let mut pixels = RgbaImage::new(area.width, area.height);
        let place = (corner.0 - i64::from(area.x), corner.1 - i64::from(area.y));
        image::imageops::replace(&mut pixels, piece, place.0, place.1);
        Layer {
            id: fresh(),
            look,
            source: None,
            mark: fresh(),
            clear: true,
            corner: (area.x, area.y),
            pyramid: Pyramid::build_to(Arc::new(pixels), depth_of(size)),
        }
    }

    /// Where its pixels lie on the picture.
    pub fn place(&self) -> Area {
        let (width, height) = self.pyramid.full().dimensions();
        Area {
            x: self.corner.0,
            y: self.corner.1,
            width,
            height,
        }
    }

    /// What it holds, as far as it is kept: see [`Layer::place`].
    pub fn kept(&self) -> &Arc<RgbaImage> {
        self.pyramid.full()
    }

    /// How much of a picture of `size` it covers, from 0 to 1, as its smallest
    /// size tells.
    pub fn cover(&self, size: (u32, u32)) -> f64 {
        let level = self.pyramid.depth() - 1;
        let whole = Area::whole(size.0, size.1).halved(level);
        let small = self.pyramid.level(level).as_raw().as_chunks::<4>().0;
        let opaque: u64 = small.iter().map(|pixel| u64::from(pixel[3])).sum();
        opaque as f64 / (255. * f64::from(whole.width) * f64::from(whole.height))
    }

    pub fn mark(&self) -> u64 {
        self.mark
    }

    fn covers(&self, size: (u32, u32)) -> bool {
        self.pyramid.full().dimensions() == size
    }

    /// Keep only the rectangle with something in it.
    fn rest(&mut self, size: (u32, u32)) {
        if !self.clear || !self.covers(size) {
            return;
        }
        let held = content(self.pyramid.full()).unwrap_or(Area::whole(1, 1));
        let area = aligned(held, size);
        let pixels = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
        // Cutting copies; it has to be worth it.
        if pixels((area.width, area.height)) * 4 < pixels(size) * 3 {
            self.pyramid = self.pyramid.cut(area);
            self.corner = (area.x, area.y);
        }
    }

    /// Cover the whole picture.
    fn wake(&mut self, size: (u32, u32)) {
        if !self.covers(size) {
            self.pyramid = self.pyramid.spread(self.corner, size);
            self.corner = (0, 0);
        }
    }

    /// What it was before it was scaled, turned or cut off, when it was.
    pub fn original(&self) -> Option<&Original> {
        self.source.as_ref()?.original()
    }

    /// Every picture it keeps, in the order [`Layer::fill`] takes them.
    pub fn pictures(&self) -> impl Iterator<Item = &Arc<RgbaImage>> {
        std::iter::once(self.kept()).chain(pixels_of(self.source.as_ref()))
    }

    /// The same without its pixels, for what is kept on the disk. It
    /// remembers how many sizes there were.
    pub fn bare(&self) -> Layer {
        let nothing = Arc::new(RgbaImage::new(1, 1));
        Layer {
            look: self.look.clone(),
            source: self.source.as_ref().map(|s| s.with_pixels(&nothing)),
            pyramid: Pyramid::build_to(nothing, self.pyramid.depth()),
            ..*self
        }
    }

    /// Give a bare layer its pixels again.
    pub fn fill<E>(&mut self, mut next: impl FnMut() -> Result<RgbaImage, E>) -> Result<(), E> {
        self.pyramid = Pyramid::build_to(Arc::new(next()?), self.pyramid.depth());
        if let Some(Source::Original(original)) = &mut self.source {
            original.pixels = Arc::new(next()?);
        }
        Ok(())
    }

    pub fn bytes(&self) -> u64 {
        let original = pixels_of(self.source.as_ref());
        self.pyramid.bytes() + original.map_or(0, |pixels| pixels.as_raw().len() as u64)
    }

    /// Its row `y` at this size as far as it lies in `area`, and the column of
    /// the area it starts at.
    fn row(&self, level: usize, y: u32, area: Area) -> Option<(usize, &[[u8; 4]])> {
        let pixels = self.pyramid.level(level);
        let held = Area {
            x: self.corner.0 >> level,
            y: self.corner.1 >> level,
            width: pixels.width(),
            height: pixels.height(),
        };
        let shared = held.shared(Area {
            y,
            height: 1,
            ..area
        })?;
        Some((
            (shared.x - area.x) as usize,
            part_of_row(pixels, held, shared),
        ))
    }
}

/// The one row of `shared` out of pixels that lie at `held`.
fn part_of_row(pixels: &RgbaImage, held: Area, shared: Area) -> &[[u8; 4]] {
    let start = (shared.y - held.y) as usize * held.width as usize + (shared.x - held.x) as usize;
    &pixels.as_raw().as_chunks::<4>().0[start..start + shared.width as usize]
}

/// Where lifted pixels belong among the layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    /// On the active layer, over what is left of it.
    With,
    /// Over the active layer: they become a layer of their own.
    Above,
    /// In place of everything the active layer has.
    Instead,
}

/// What is seen with the active layer for the moment, or in its place.
pub enum Guest<'a> {
    Lifted(&'a Floating, Seat),
    /// The active layer as it would be; these pixels cover just the area asked
    /// for.
    Pixels(&'a RgbaImage),
}

/// The layers of one picture, from the bottom up.
#[derive(Clone, Debug)]
pub struct Stack {
    size: (u32, u32),
    layers: Vec<Layer>,
    active: usize,
}

impl Stack {
    /// A picture without layers. `clear` says whether it may have clear parts.
    pub fn of(pixels: Arc<RgbaImage>, clear: bool) -> Stack {
        Stack {
            size: pixels.dimensions(),
            layers: vec![Layer::whole(Look::named(BOTTOM), pixels, clear)],
            active: 0,
        }
    }

    /// `layers` made for a picture of `size`; the top one is active. There has
    /// to be at least one.
    pub fn of_layers(size: (u32, u32), mut layers: Vec<Layer>) -> Stack {
        let active = layers.len() - 1;
        layers[active].wake(size);
        Stack {
            size,
            layers,
            active,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn layer(&self) -> &Layer {
        &self.layers[self.active]
    }

    /// The pixels the tools work on: the active layer's.
    pub fn pixels(&self) -> &Arc<RgbaImage> {
        self.pyramid().full()
    }

    pub fn pyramid(&self) -> &Pyramid {
        &self.layer().pyramid
    }

    /// The same, to be changed. After that the layer is no longer the text or
    /// the original it was drawn from.
    pub fn pyramid_mut(&mut self) -> &mut Pyramid {
        let layer = &mut self.layers[self.active];
        layer.mark = fresh();
        layer.source = None;
        &mut layer.pyramid
    }

    pub fn set_source(&mut self, source: Option<Source>) {
        self.layers[self.active].source = source;
    }

    /// The eraser went over the active layer.
    pub fn set_clear(&mut self) {
        self.layers[self.active].clear = true;
    }

    /// Put `pixels` over a rectangle of the active layer.
    pub fn write(&mut self, area: Area, pixels: &RgbaImage) {
        self.pyramid_mut().write(area, pixels);
        if has_clear(pixels) {
            self.set_clear();
        }
    }

    /// Give the active layer other pixels of the same size; the answer is the
    /// layer as it was.
    pub fn replace(&mut self, pixels: RgbaImage) -> Layer {
        let layer = &mut self.layers[self.active];
        let mut before = layer.clone();
        before.rest(self.size);
        layer.mark = fresh();
        layer.source = None;
        layer.clear = has_clear(&pixels);
        layer.pyramid = Pyramid::build(Arc::new(pixels));
        before
    }

    /// Whether the picture is just the pixels of its one layer.
    pub fn is_plain(&self) -> bool {
        let look = &self.layer().look;
        self.layers.len() == 1 && look.visible && look.opacity >= 1.
    }

    /// Whether something may show through the whole picture.
    pub fn is_clear(&self) -> bool {
        !self.layers.iter().any(|layer| {
            !layer.clear
                && layer.look.visible
                && layer.look.opacity >= 1.
                && layer.covers(self.size)
        })
    }

    pub fn is_same(&self, other: &Stack) -> bool {
        self.active == other.active
            && self.layers.len() == other.layers.len()
            && self
                .layers
                .iter()
                .zip(&other.layers)
                .all(|(a, b)| a.mark == b.mark && a.look == b.look)
    }

    pub fn bytes(&self) -> u64 {
        self.layers.iter().map(Layer::bytes).sum()
    }

    /// The same without any pixels: see [`Layer::bare`].
    pub fn bare(&self) -> Stack {
        Stack {
            layers: self.layers.iter().map(Layer::bare).collect(),
            ..*self
        }
    }

    /// Give every bare layer the pixels `next` has for it.
    pub fn fill<E>(&mut self, mut next: impl FnMut() -> Result<RgbaImage, E>) -> Result<(), E> {
        self.layers
            .iter_mut()
            .try_for_each(|layer| layer.fill(&mut next))
    }

    // Order

    pub fn set_active(&mut self, index: usize) {
        if index != self.active {
            self.layers[self.active].rest(self.size);
            self.layers[index].wake(self.size);
            self.active = index;
        }
    }

    /// Take `take` layers out at `at` and put others there, then make `active`
    /// the active one. At least one layer has to be left.
    pub fn splice(&mut self, at: usize, take: usize, put: Vec<Layer>, active: usize) -> Vec<Layer> {
        self.layers[self.active].rest(self.size);
        let taken: Vec<Layer> = self.layers.splice(at..at + take, put).collect();
        self.layers[active].wake(self.size);
        self.active = active;
        taken
    }

    /// Move the layer at `from` to `to`; the active one stays the active one.
    pub fn carry(&mut self, from: usize, to: usize) {
        let held = self.layer().id;
        let layer = self.layers.remove(from);
        self.layers.insert(to, layer);
        self.active = self
            .layers
            .iter()
            .position(|layer| layer.id == held)
            .expect("no layer left the list");
    }

    pub fn swap_look(&mut self, index: usize, look: Look) -> Look {
        std::mem::replace(&mut self.layers[index].look, look)
    }

    /// "Layer 4": the first number no layer has.
    pub fn free_name(&self) -> String {
        (self.layers.len()..)
            .map(|number| format!("Layer {number}"))
            .find(|name| !self.layers.iter().any(|layer| layer.look.name == *name))
            .expect("there are more numbers than layers")
    }

    /// The layer again, for the place above it.
    pub fn doubled(&self, index: usize) -> Layer {
        let mut layer = self.layers[index].clone();
        layer.id = fresh();
        layer.look.name = format!("{} copy", layer.look.name);
        layer.rest(self.size);
        layer
    }

    /// The layers from the lowest of `which` to the highest that are not among
    /// them. `which` goes from the bottom up, here and below.
    pub fn between(&self, which: &[usize]) -> Vec<Layer> {
        (which[0]..=which[which.len() - 1])
            .filter(|index| !which.contains(index))
            .map(|index| self.layers[index].clone())
            .collect()
    }

    /// These layers as one, under the name of the lowest.
    fn merged(&self, which: &[usize]) -> Layer {
        let some = Stack {
            size: self.size,
            layers: which.iter().map(|at| self.layers[*at].clone()).collect(),
            active: 0,
        };
        let lowest = &self.layers[which[0]].look;
        let mut layer = some.joined();
        layer.look.name = lowest.name.clone();
        layer.look.blend = lowest.blend;
        layer.rest(self.size);
        layer
    }

    /// What stands from the lowest of `which` to the highest once these are one
    /// layer, and where among it that one is: in the place of the highest. One
    /// without clear parts hides all under it, so there the highest of that kind
    /// gives the place, or the layers over it would be gone from sight.
    pub fn gathered(&self, which: &[usize]) -> (Vec<Layer>, usize) {
        let fills = |at: &&usize| {
            let layer = &self.layers[**at];
            layer.covers(self.size) && !(layer.clear && has_clear(layer.kept()))
        };
        let highest = &which[which.len() - 1];
        let place = *which.iter().rev().find(fills).unwrap_or(highest);
        let below = (which[0]..place).filter(|at| !which.contains(at)).count();
        let mut all = self.between(which);
        all.insert(below, self.merged(which));
        (all, below)
    }

    /// All that is seen as one layer.
    pub fn joined(&self) -> Layer {
        let pixels = self.flat();
        let clear = self.is_clear() && has_clear(&pixels);
        Layer::whole(Look::named(BOTTOM), pixels, clear)
    }

    /// Make every layer anew. `make` gets its pixels, as large as the picture,
    /// and whether new area there takes a colour: only a bottom that covers
    /// the picture does. `source` says what becomes of what a layer was drawn
    /// from.
    pub fn remade<E>(
        &self,
        source: impl Fn(&Source) -> Option<Source>,
        mut make: impl FnMut(&RgbaImage, bool) -> Result<RgbaImage, E>,
    ) -> Result<Stack, E> {
        let mut layers = Vec::with_capacity(self.layers.len());
        for (index, layer) in self.layers.iter().enumerate() {
            let mut whole = layer.clone();
            whole.wake(self.size);
            let pixels = whole.pyramid.full();
            let takes_colour = self.layers.len() == 1 || (index == 0 && !has_clear(pixels));
            let pixels = make(pixels, takes_colour)?;
            drop(whole);
            let clear = has_clear(&pixels);
            let mut made = Layer::whole(layer.look.clone(), Arc::new(pixels), clear);
            made.id = layer.id;
            made.source = layer.source.as_ref().and_then(&source);
            layers.push(made);
        }
        let size = layers[0].pyramid.full().dimensions();
        for (index, layer) in layers.iter_mut().enumerate() {
            if index != self.active {
                layer.rest(size);
            }
        }
        Ok(Stack {
            size,
            layers,
            active: self.active,
        })
    }

    // Looks

    /// How the layers look together in `area` of the picture halved `level`
    /// times.
    pub fn shown(&self, level: usize, area: Area, guest: Option<&Guest>) -> RgbaImage {
        if guest.is_none() && self.is_plain() {
            return fill::crop(self.pyramid().level(level), area);
        }
        let lifted = match guest {
            Some(Guest::Lifted(floating, seat)) => floating
                .drawn_in(level, area)
                .map(|(held, pixels)| (held, pixels, *seat)),
            _ => None,
        };
        let width = area.width as usize;
        let mut out = RgbaImage::new(area.width, area.height);
        out.par_chunks_mut(width * 4).enumerate().for_each_init(
            || (vec![[0f32; 4]; width], vec![[0u8; 4]; width]),
            |(sums, mixed), (row, line)| {
                let y = area.y + row as u32;
                sums.fill([0.; 4]);
                let lifted = lifted.as_ref().and_then(|(held, pixels, seat)| {
                    let shared = held.shared(Area {
                        y,
                        height: 1,
                        ..area
                    })?;
                    let start = (shared.x - area.x) as usize;
                    Some((start, part_of_row(pixels, *held, shared), *seat))
                });
                for (index, layer) in self.layers.iter().enumerate() {
                    let look = &layer.look;
                    let active = index == self.active;
                    if look.visible {
                        let own = || layer.row(level, y, area);
                        let pixels = match (guest, lifted) {
                            (Some(Guest::Pixels(pixels)), _) if active => {
                                let all = pixels.as_raw().as_chunks::<4>().0;
                                Some((0, &all[row * width..(row + 1) * width]))
                            }
                            (Some(Guest::Lifted(_, Seat::Instead)), lifted) if active => {
                                lifted.map(|(start, pixels, _)| (start, pixels))
                            }
                            (_, Some((start, pixels, Seat::With))) if active => {
                                mix_rows(mixed, own(), (start, pixels));
                                Some((0, mixed.as_slice()))
                            }
                            _ => own(),
                        };
                        if let Some((start, pixels)) = pixels {
                            blend::lay(&mut sums[start..], pixels, look.blend, look.opacity);
                        }
                    }
                    if active && let Some((start, pixels, Seat::Above)) = lifted {
                        blend::lay(&mut sums[start..], pixels, Blend::Normal, 1.);
                    }
                }
                for (pixel, sum) in line.as_chunks_mut::<4>().0.iter_mut().zip(sums) {
                    *pixel = blend::finished(*sum);
                }
            },
        );
        out
    }

    /// The whole picture as it looks, at full size.
    pub fn flat(&self) -> Arc<RgbaImage> {
        self.flat_at(0)
    }

    /// The whole picture as it looks, halved `level` times.
    pub fn flat_at(&self, level: usize) -> Arc<RgbaImage> {
        if self.is_plain() {
            return self.pyramid().level(level).clone();
        }
        let (width, height) = self.size;
        Arc::new(self.shown(level, Area::whole(width, height).halved(level), None))
    }

    /// The texture of one tile, as [`Pyramid::tile`] has it.
    pub fn tile(&self, detail: Detail, at: (u32, u32), guest: Option<&Guest>) -> Tile {
        if guest.is_none() && self.is_plain() {
            return self.pyramid().tile(detail, at.0, at.1);
        }
        let size = self.pyramid().level(detail.level).dimensions();
        let area = Tile::source(size, detail, at);
        let part = self.shown(detail.level, area, guest);
        Tile::of(&part, (area.x, area.y), size, detail, at)
    }

    /// One layer alone, at its place, no larger than `side`.
    pub fn thumbnail(&self, index: usize, side: u32) -> RgbaImage {
        let layer = &self.layers[index];
        let level = layer.pyramid.depth() - 1;
        let (width, height) = self.size;
        let whole = Area::whole(width, height).halved(level);
        let mut small = RgbaImage::new(whole.width, whole.height);
        let (x, y) = (layer.corner.0 >> level, layer.corner.1 >> level);
        let pixels = layer.pyramid.level(level);
        image::imageops::replace(&mut small, &**pixels, i64::from(x), i64::from(y));
        let part = (f64::from(side) / f64::from(whole.width.max(whole.height))).min(1.);
        let sized = |length: u32| ((f64::from(length) * part).round() as u32).max(1);
        image::imageops::thumbnail(&small, sized(whole.width), sized(whole.height))
    }
}

/// A row of a layer with the lifted pixels over it.
fn mix_rows(out: &mut [[u8; 4]], own: Option<(usize, &[[u8; 4]])>, over: (usize, &[[u8; 4]])) {
    out.fill([0; 4]);
    if let Some((start, pixels)) = own {
        out[start..start + pixels.len()].copy_from_slice(pixels);
    }
    let (start, pixels) = over;
    for (under, over) in out[start..].iter_mut().zip(pixels) {
        let mut sum = [[0f32; 4]];
        blend::lay(&mut sum, &[*under], Blend::Normal, 1.);
        blend::lay(&mut sum, &[*over], Blend::Normal, 1.);
        *under = blend::finished(sum[0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::coordinates;
    use image::Rgba;

    const RED: Rgba<u8> = Rgba([200, 0, 0, 255]);

    /// A picture of coordinates with a red square on a layer of its own.
    fn two(side: u32, at: (i64, i64)) -> Stack {
        let mut stack = Stack::of(Arc::new(coordinates(side, side)), false);
        let square = RgbaImage::from_pixel(20, 20, RED);
        let layer = Layer::of_piece(Look::named("Square"), stack.size(), at, &square);
        stack.splice(1, 0, vec![layer], 1);
        stack
    }

    fn at(stack: &Stack, x: u32, y: u32) -> [u8; 4] {
        let area = Area {
            x,
            y,
            width: 1,
            height: 1,
        };
        stack.shown(0, area, None).get_pixel(0, 0).0
    }

    #[test]
    fn a_layer_knows_how_much_of_the_picture_it_covers() {
        let stack = two(200, (40, 60));
        let cover = |index: usize| stack.layers()[index].cover(stack.size());
        assert_eq!(cover(0), 1.);
        assert!((cover(1) - 0.01).abs() < 0.001, "{}", cover(1));
        let large = two(3000, (1000, 1000));
        assert!(large.layers()[1].cover(large.size()) < 0.001);
        let nothing = Layer::of_piece(
            Look::named("New"),
            (200, 200),
            (0, 0),
            &RgbaImage::new(1, 1),
        );
        assert_eq!(nothing.cover((200, 200)), 0.);
    }

    #[test]
    fn a_picture_without_layers_is_its_own_pixels() {
        let pixels = Arc::new(coordinates(700, 30));
        let mut stack = Stack::of(pixels.clone(), false);
        assert!(stack.is_plain() && !stack.is_clear());
        assert!(Arc::ptr_eq(&stack.flat(), &pixels), "nothing is copied");
        assert_eq!(stack.flat_at(1).dimensions(), (350, 15));
        let look = Look {
            opacity: 0.5,
            ..stack.layer().look.clone()
        };
        let before = stack.swap_look(0, look);
        assert_eq!(before.name, BOTTOM);
        assert!(!stack.is_plain() && stack.is_clear());
        assert_eq!(at(&stack, 9, 4), [9, 4, 0, 128]);
    }

    #[test]
    fn layers_lie_over_each_other_in_their_order() {
        let mut stack = two(100, (30, 40));
        assert_eq!(at(&stack, 35, 45), RED.0);
        assert_eq!(at(&stack, 29, 45), [29, 45, 0, 255]);
        assert!(!stack.is_plain() && !stack.is_clear());
        let hidden = Look {
            visible: false,
            ..stack.layers()[1].look.clone()
        };
        let shown = stack.swap_look(1, hidden);
        assert_eq!(at(&stack, 35, 45), [35, 45, 0, 255]);
        stack.swap_look(1, shown);
        stack.carry(1, 0);
        assert_eq!(stack.layer().look.name, "Square", "it stays the active one");
        assert_eq!((stack.active(), at(&stack, 35, 45)), (0, [35, 45, 0, 255]));
    }

    #[test]
    fn a_resting_layer_keeps_only_what_it_has() {
        let mut stack = two(1500, (1010, 333));
        let whole = stack.flat();
        assert_eq!(stack.layer().place(), Area::whole(1500, 1500));
        let large = stack.bytes();
        stack.set_active(0);
        let place = stack.layers()[1].place();
        assert_eq!(
            (place.x, place.y),
            (1008, 332),
            "on whole pixels of a quarter"
        );
        assert!(place.width <= 24 && place.height <= 24, "{place:?}");
        assert!(stack.bytes() < large * 6 / 10);
        assert!(stack.flat() == whole);
        for level in [1, 2] {
            let rested = stack.flat_at(level);
            stack.set_active(1);
            assert!(stack.flat_at(level) == rested, "level {level}");
            stack.set_active(0);
        }
        stack.set_active(1);
        assert_eq!(stack.pixels().dimensions(), (1500, 1500));
        assert_eq!(stack.pixels().get_pixel(1015, 340), &RED);
    }

    #[test]
    fn an_empty_or_a_far_away_piece_is_a_clear_layer() {
        let stack = two(1500, (4000, 10));
        assert_eq!(at(&stack, 35, 45), [35, 45, 0, 255]);
        assert_eq!(content(stack.pixels()), None);
        let mut stack = two(1500, (-10, -5));
        assert_eq!(at(&stack, 9, 14), RED.0);
        assert_eq!(at(&stack, 10, 14), [10, 14, 0, 255]);
        stack.replace(RgbaImage::new(1500, 1500));
        stack.set_active(0);
        assert!(stack.layers()[1].place().width <= 4);
    }

    #[test]
    fn tools_change_the_active_layer_alone() {
        let mut stack = two(60, (0, 0));
        let marks: Vec<u64> = stack.layers().iter().map(Layer::mark).collect();
        stack.set_source(Some(Source::Words(crate::engine::original::Words {
            text: crate::engine::shapes::Text {
                words: "Sea".into(),
                font: "serif".into(),
                size: 12.,
                colour: RED,
                smooth: true,
                angle: 0.,
            },
            at: (0., 0.),
        })));
        let same = stack.clone();
        assert!(stack.is_same(&same));
        let area = Area {
            x: 5,
            y: 5,
            width: 2,
            height: 2,
        };
        stack.write(area, &RgbaImage::new(2, 2));
        assert!(!stack.is_same(&same));
        assert_eq!(at(&stack, 5, 5), [5, 5, 0, 255], "the one below shows");
        assert_eq!(stack.layers()[0].mark(), marks[0]);
        assert_ne!(stack.layers()[1].mark(), marks[1]);
        assert!(stack.layer().source.is_none(), "it is no text any more");
    }

    #[test]
    fn opacity_and_the_mode_count_in_what_is_seen() {
        let mut stack = two(60, (0, 0));
        let half = Look {
            opacity: 0.5,
            ..Look::named("Square")
        };
        stack.swap_look(1, half);
        assert_eq!(at(&stack, 10, 10), [105, 5, 0, 255]);
        let add = Look {
            blend: Blend::Add,
            ..Look::named("Square")
        };
        stack.swap_look(1, add);
        assert_eq!(at(&stack, 10, 10), [210, 10, 0, 255]);
        let (merged, place) = stack.gathered(&[0, 1]);
        assert_eq!((merged.len(), place), (1, 0));
        assert_eq!(merged[0].look, Look::named(BOTTOM));
        let seen = stack.flat();
        stack.splice(0, 2, merged, 0);
        assert!(stack.is_plain() && stack.flat() == seen);
    }

    #[test]
    fn layers_apart_become_one_and_hide_nothing_new() {
        let size = (80, 60);
        let square = |name: &str, corner: (i64, i64), colour: [u8; 4]| {
            let pixels = RgbaImage::from_pixel(20, 20, Rgba(colour));
            Layer::of_piece(Look::named(name), size, corner, &pixels)
        };
        let full = |name: &str, colour: [u8; 4]| {
            let pixels = RgbaImage::from_pixel(80, 60, Rgba(colour));
            Layer::whole(Look::named(name), Arc::new(pixels), true)
        };
        let names = |layers: &[Layer]| -> Vec<String> {
            layers.iter().map(|layer| layer.look.name.clone()).collect()
        };
        let (grey, red, green, blue) = (
            [90, 90, 90, 255],
            [250, 0, 0, 255],
            [0, 250, 0, 255],
            [0, 0, 250, 255],
        );
        let stack = Stack::of_layers(
            size,
            vec![
                full("Photo", grey),
                square("Red", (0, 0), red),
                square("Green", (10, 10), green),
                square("Blue", (40, 0), blue),
            ],
        );
        assert_eq!(names(&stack.between(&[0, 3])), ["Red", "Green"]);
        assert!(stack.between(&[1, 2]).is_empty());

        // Red goes up to the place of blue, over the green one.
        let (all, place) = stack.gathered(&[1, 3]);
        assert_eq!(
            (names(&all), place),
            (vec!["Green".into(), "Red".into()], 1)
        );
        let mut merged = stack.clone();
        let taken = merged.splice(1, 3, all, 2);
        assert_eq!(names(&taken), ["Red", "Green", "Blue"]);
        assert_eq!(at(&stack, 15, 15), green);
        assert_eq!(at(&merged, 15, 15), red);
        assert_eq!(at(&merged, 45, 5), blue);

        // The photo stays at the bottom: green is still seen over it.
        let (all, place) = stack.gathered(&[0, 1, 3]);
        assert_eq!(
            (names(&all), place),
            (vec!["Photo".into(), "Green".into()], 0)
        );
        let mut merged = stack.clone();
        merged.splice(0, 4, all, 0);
        assert_eq!(merged.flat(), stack.flat());

        // What a full layer hid before stays hidden.
        let white = [255; 4];
        let stack = Stack::of_layers(
            size,
            vec![
                square("Red", (0, 0), red),
                square("Green", (0, 0), green),
                full("Paper", white),
                square("Blue", (0, 0), blue),
                square("Small", (40, 0), red),
            ],
        );
        let (all, place) = stack.gathered(&[0, 2, 4]);
        assert_eq!(
            (names(&all), place),
            (vec!["Green".into(), "Red".into(), "Blue".into()], 1)
        );
        let mut merged = stack.clone();
        merged.splice(0, 5, all, 1);
        assert_eq!(merged.flat(), stack.flat());
    }

    #[test]
    fn lifted_pixels_take_their_seat() {
        let stack = two(60, (0, 0));
        let blue = RgbaImage::from_pixel(10, 10, Rgba([0, 0, 250, 255]));
        let floating = Floating::at_corner(blue, (15., 15.));
        let seen = |seat, x, y| {
            let guest = Guest::Lifted(&floating, seat);
            let whole = stack.shown(0, Area::whole(60, 60), Some(&guest));
            whole.get_pixel(x, y).0
        };
        let blue = [0, 0, 250, 255];
        for seat in [Seat::With, Seat::Above] {
            assert_eq!((seen(seat, 2, 2), seen(seat, 17, 17)), (RED.0, blue));
        }
        assert_eq!(seen(Seat::Instead, 2, 2), [2, 2, 0, 255]);
        assert_eq!(seen(Seat::Instead, 24, 24), blue);
        let mut dim = stack.clone();
        dim.swap_look(
            1,
            Look {
                opacity: 0.,
                ..Look::named("Square")
            },
        );
        let seen = |seat| {
            let guest = Guest::Lifted(&floating, seat);
            let whole = dim.shown(0, Area::whole(60, 60), Some(&guest));
            whole.get_pixel(17, 17).0
        };
        assert_eq!(
            seen(Seat::With),
            [17, 17, 0, 255],
            "the layer's opacity counts"
        );
        assert_eq!(seen(Seat::Above), blue, "a layer to be has its own");
    }

    #[test]
    fn other_pixels_stand_in_for_the_active_layer() {
        let stack = two(60, (0, 0));
        let area = Area {
            x: 18,
            y: 0,
            width: 4,
            height: 2,
        };
        let stand_in = RgbaImage::from_pixel(4, 2, Rgba([7, 7, 7, 255]));
        let shown = stack.shown(0, area, Some(&Guest::Pixels(&stand_in)));
        assert!(shown.pixels().all(|pixel| pixel.0 == [7, 7, 7, 255]));
    }

    #[test]
    fn tiles_show_all_the_layers() {
        let stack = two(1300, (505, 0));
        let detail = Detail {
            level: 0,
            repeat: 1,
        };
        let flat = Pyramid::build(stack.flat());
        for place in [(0, 0), (1, 0), (2, 2)] {
            let tile = stack.tile(detail, place, None);
            let whole = flat.tile(detail, place.0, place.1);
            assert!(tile.texture == whole.texture, "{place:?}");
        }
        let plain = Stack::of(stack.flat(), false);
        assert!(plain.tile(detail, (1, 0), None).texture == flat.tile(detail, 1, 0).texture);
    }

    #[test]
    fn a_change_of_shape_reaches_every_layer() {
        let mut stack = two(1500, (30, 40));
        stack.set_active(0);
        let made: Result<Stack, ()> = stack.remade(
            |_| None,
            |pixels, bottom| {
                let fill = if bottom { RED } else { Rgba([0; 4]) };
                let mut wide = RgbaImage::from_pixel(1600, 1500, fill);
                image::imageops::replace(&mut wide, pixels, 100, 0);
                Ok(wide)
            },
        );
        let made = made.unwrap();
        assert_eq!((made.size(), made.active()), ((1600, 1500), 0));
        assert_eq!(made.layers()[1].id, stack.layers()[1].id);
        assert!(made.layers()[1].place().width < 100, "it rests again");
        assert_eq!(at(&made, 135, 45), RED.0);
        assert_eq!(at(&made, 5, 5), RED.0, "new area of the bottom");
        assert_eq!(at(&made, 170, 45), [70, 45, 0, 255]);
        assert!(
            stack
                .remade(|_| None, |_, _| Err::<RgbaImage, _>(()))
                .is_err()
        );
    }

    #[test]
    fn names_copies_and_pictures_of_the_panel() {
        let mut stack = two(600, (300, 300));
        assert_eq!(stack.free_name(), "Layer 2");
        let copy = stack.doubled(1);
        assert_eq!(copy.look.name, "Square copy");
        assert_ne!(copy.id, stack.layers()[1].id);
        stack.splice(2, 0, vec![copy], 2);
        stack.swap_look(2, Look::named("Layer 3"));
        assert_eq!(stack.free_name(), "Layer 4");
        let small = stack.thumbnail(1, 60);
        assert_eq!(small.dimensions(), (60, 60));
        assert_eq!(small.get_pixel(31, 31), &RED);
        assert_eq!(small.get_pixel(5, 5).0[3], 0);
        let layer = &stack.layers()[1];
        let mut again = layer.bare();
        assert!(again.bytes() < 10);
        let pixels = layer.kept().as_ref().clone();
        again.fill(|| Ok::<_, ()>(pixels.clone())).unwrap();
        assert_eq!((again.mark(), again.place()), (layer.mark(), layer.place()));
    }
}
