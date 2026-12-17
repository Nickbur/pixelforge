//! The selection as it is seen: a dashed line along its edge, or the red film
//! of the quick mask over what is not selected (spec SL-08). It is drawn as
//! one picture of the visible part, so a selection of a million little pieces
//! costs the same as a rectangle.

use super::theme::Palette;
use super::viewport::Viewport;
use crate::engine::mask::Mask;
use gpui_kit::{Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::Arc;

/// How a mask is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Look {
    /// The dashed line along the edge.
    Edge,
    /// The red film of the quick mask, over what is not selected.
    Quick,
    /// What a brush covered: amber to keep, red to remove.
    Cover { keep: bool },
}

/// What the film was drawn from; the same again needs no new drawing.
#[derive(Clone)]
struct Source {
    /// Held, not just named: the address of a mask let go may be given to the
    /// next one.
    mask: Arc<Mask>,
    viewport: Viewport,
    size: (u32, u32),
    look: Look,
    accent: u32,
}

impl Source {
    fn is_same(&self, other: &Source) -> bool {
        Arc::ptr_eq(&self.mask, &other.mask)
            && self.viewport == other.viewport
            && self.size == other.size
            && self.look == other.look
            && self.accent == other.accent
    }
}

#[derive(Default)]
pub(crate) struct Film {
    drawn: Option<(Source, Arc<RenderImage>)>,
}

impl Film {
    pub fn clear(&mut self, window: &mut Window) {
        if let Some((_, image)) = self.drawn.take() {
            let _ = window.drop_image(image);
        }
    }

    pub fn paint(
        &mut self,
        mask: &Arc<Mask>,
        look: Look,
        viewport: &Viewport,
        view: Bounds<Pixels>,
        p: Palette,
        window: &mut Window,
    ) {
        let scale = window.scale_factor();
        let side = |length: Pixels| (f32::from(length) * scale).round().max(1.) as u32;
        let source = Source {
            mask: mask.clone(),
            viewport: *viewport,
            size: (side(view.size.width), side(view.size.height)),
            look,
            accent: p.accent,
        };
        if self
            .drawn
            .as_ref()
            .is_none_or(|(drawn, _)| !drawn.is_same(&source))
        {
            self.clear(window);
            let reach = scale.round().max(1.) as usize;
            let picture = draw(mask, viewport, source.size, look, reach, p);
            let image = RenderImage::new(vec![image::Frame::new(picture)]);
            self.drawn = Some((source, Arc::new(image)));
        }
        let Some((source, image)) = &self.drawn else {
            return;
        };
        let bounds = Bounds::new(
            point(view.left(), view.top()),
            size(
                px(source.size.0 as f32 / scale),
                px(source.size.1 as f32 / scale),
            ),
        );
        if let Err(e) =
            window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false)
        {
            log::warn!("cannot draw the selection: {e}");
        }
    }
}

/// A colour token in the renderer's BGRA order.
fn bgra(colour: u32, alpha: u8) -> [u8; 4] {
    let [_, r, g, b] = colour.to_be_bytes();
    [b, g, r, alpha]
}

/// The film for a view of `size` device pixels; the line is `reach` of them
/// wide.
fn draw(
    mask: &Mask,
    viewport: &Viewport,
    size: (u32, u32),
    look: Look,
    reach: usize,
    p: Palette,
) -> RgbaImage {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let origin = viewport.origin();
    let zoom = viewport.zoom();
    // The mask's column or row under a device pixel, with `reach` more of them
    // before the first and after the last.
    let places = |count: usize, origin: f64, end: u32| -> Vec<Option<u32>> {
        (0..count + 2 * reach)
            .map(|index| {
                let at = ((index as f64 - reach as f64 + 0.5 - origin) / zoom).floor();
                (at >= 0. && at < f64::from(end)).then_some(at as u32)
            })
            .collect()
    };
    let columns = places(width, origin.0, mask.size().0);
    let rows = places(height, origin.1, mask.size().1);
    let mut film = RgbaImage::new(size.0, size.1);
    let light = bgra(p.accent, 255);
    let dark = bgra(p.accent_fg, 255);
    film.par_chunks_mut(width * 4)
        .enumerate()
        .for_each(|(y, line)| {
            let here = rows[y + reach].map(|row| mask.row(row));
            let above = rows[y].map(|row| mask.row(row));
            let below = rows[y + 2 * reach].map(|row| mask.row(row));
            let value = |row: Option<&[u8]>, column: usize| {
                row.zip(columns[column])
                    .map_or(0, |(row, column)| row[column as usize])
            };
            for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let column = x + reach;
                let cover = value(here, column);
                match look {
                    Look::Edge => {}
                    Look::Quick => {
                        if here.is_some() && columns[column].is_some() {
                            *pixel = bgra(p.danger, (255 - cover) / 2);
                        }
                        continue;
                    }
                    Look::Cover { keep } => {
                        *pixel = bgra(if keep { p.accent } else { p.danger }, cover / 2);
                        continue;
                    }
                }
                if cover < 128 {
                    continue;
                }
                let edge = value(here, column - reach) < 128
                    || value(here, column + reach) < 128
                    || value(above, column) < 128
                    || value(below, column) < 128;
                if edge {
                    let dash = ((x + y) / (4 * reach)).is_multiple_of(2);
                    *pixel = if dash { light } else { dark };
                }
            }
        });
    film
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Palette = super::super::theme::DARK;

    fn viewport(picture: u32, view: f64) -> Viewport {
        let mut viewport = Viewport::new();
        viewport.set_view(view, view);
        viewport.set_picture(picture, picture);
        viewport
    }

    #[test]
    fn only_the_edge_of_a_selection_is_drawn() {
        let mask = Mask::rectangle((40, 40), (10., 10., 30., 30.));
        let film = draw(&mask, &viewport(40, 40.), (40, 40), Look::Edge, 1, P);
        let alpha = |x, y| film.get_pixel(x, y).0[3];
        assert_eq!(
            (alpha(10, 20), alpha(29, 20), alpha(20, 10)),
            (255, 255, 255)
        );
        assert_eq!((alpha(20, 20), alpha(9, 20), alpha(5, 5)), (0, 0, 0));
        let colours: std::collections::HashSet<_> =
            (10..30).map(|x| film.get_pixel(x, 10).0).collect();
        assert_eq!(colours.len(), 2, "light and dark dashes");
    }

    #[test]
    fn a_selection_up_to_the_picture_s_edge_is_closed_there() {
        let film = draw(
            &Mask::all(20, 20),
            &viewport(20, 40.),
            (40, 40),
            Look::Edge,
            2,
            P,
        );
        let alpha = |x, y| film.get_pixel(x, y).0[3];
        assert_eq!((alpha(10, 20), alpha(11, 20), alpha(13, 20)), (255, 255, 0));
        assert_eq!(alpha(3, 3), 0, "nothing beside the picture");
    }

    #[test]
    fn the_quick_mask_covers_what_is_not_selected() {
        let mask = Mask::rectangle((40, 40), (0., 0., 20., 40.));
        let film = draw(&mask, &viewport(40, 40.), (40, 40), Look::Quick, 1, P);
        assert_eq!(film.get_pixel(5, 5).0[3], 0);
        assert_eq!(film.get_pixel(30, 5).0, bgra(P.danger, 127));
        for (keep, colour) in [(true, P.accent), (false, P.danger)] {
            let film = draw(
                &mask,
                &viewport(40, 40.),
                (40, 40),
                Look::Cover { keep },
                1,
                P,
            );
            assert_eq!(film.get_pixel(5, 5).0, bgra(colour, 127));
            assert_eq!(film.get_pixel(30, 5).0[3], 0);
        }
    }
}
