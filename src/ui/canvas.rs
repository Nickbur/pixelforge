//! The middle of the window: the picture, what lies over it (the crop frame,
//! a selection, the pixel grid) and what the mouse does to it.

use super::command::{Cmd, Run};
use super::crop::{self, CropFrame, GRIPS, Grip};
use super::overlay::Look;
use super::painting::CLICK;
use super::theme::{self, Palette, hsla, palette};
use super::tools::ToolId;
use super::viewport::Viewport;
use super::{Drag, Outline, Shown, Workbench};
use crate::assets::icon;
use crate::engine::Area;
use crate::engine::float::Floating;
use crate::engine::layers::{Guest, Seat, Stack};
use crate::engine::mask::Combine;
use crate::picture::colour::Profile;
use crate::picture::stats;
use crate::picture::tiles::{BORDER, Detail, Pyramid};
use crate::settings::Wheel;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image::{Rgba, RgbaImage};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// One wheel notch zooms by this much.
const WHEEL_STEP: f64 = 1.2;

/// The squares of the checkerboard behind clear pixels.
const CHECKER: f32 = 10.;

/// Lines between pixels appear from this zoom up.
const PIXEL_GRID_FROM: f64 = 8.;

/// Tiles kept past the ones in view, so moving back shows them at once. At
/// two megabytes a tile this is about 250 MB.
const SPARE_TILES: usize = 128;

/// How often the picture moves while the pointer is past the canvas.
const EDGE_TICK: Duration = Duration::from_millis(16);

/// How close to an edge of the crop frame a press takes hold of it.
const REACH: f32 = 9.;

/// The textures of a picture's tiles handed to the renderer.
#[derive(Default)]
pub(crate) struct TileCache {
    tiles: HashMap<(usize, Detail, u32, u32), Held>,
    draws: u64,
}

struct Held {
    image: Arc<RenderImage>,
    /// The size without the border, in pixels of the tile's level.
    size: (u32, u32),
    drawn: u64,
}

impl TileCache {
    pub fn clear(&mut self, window: &mut Window) {
        for (_, held) in self.tiles.drain() {
            let _ = window.drop_image(held.image);
        }
    }

    /// Let go of the tiles that show any of `area`, at every size.
    pub fn forget(&mut self, frame: usize, area: Area, window: &mut Window) {
        self.tiles.retain(|(of, detail, column, row), held| {
            if *of != frame {
                return true;
            }
            let span = Pyramid::span(*detail);
            // The border around a tile shows its neighbours' pixels.
            let border = BORDER << detail.level;
            let apart = |start: u32, from: u32, to: u32| {
                (start + 1) * span + border <= from || start * span >= to + border
            };
            let keep = apart(*column, area.x, area.right()) || apart(*row, area.y, area.bottom());
            if !keep {
                let _ = window.drop_image(held.image.clone());
            }
            keep
        });
    }

    /// Let go of the tiles not drawn for the longest time.
    fn trim(&mut self, window: &mut Window) {
        let draws = self.draws;
        let mut spare: Vec<_> = self
            .tiles
            .iter()
            .filter(|(_, held)| held.drawn != draws)
            .map(|(key, held)| (held.drawn, *key))
            .collect();
        if spare.len() <= SPARE_TILES {
            return;
        }
        spare.sort_unstable_by_key(|(drawn, _)| *drawn);
        for (_, key) in &spare[..spare.len() - SPARE_TILES] {
            if let Some(held) = self.tiles.remove(key) {
                let _ = window.drop_image(held.image);
            }
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.tiles.len()
    }
}

/// A picture to draw: one frame, what lies on it for the moment, its textures,
/// how far it is moved, and the colours it is kept in.
struct Sheet<'a> {
    stack: &'a Stack,
    guest: Option<Guest<'a>>,
    frame: usize,
    tiles: &'a mut TileCache,
    offset: (f64, f64),
    profile: Option<&'a Profile>,
}

/// Draw the tiles of a picture that fall into `view`.
fn paint_picture(sheet: Sheet, viewport: &Viewport, view: Bounds<Pixels>, window: &mut Window) {
    let Sheet {
        stack,
        guest,
        frame,
        tiles,
        offset,
        profile,
    } = sheet;
    let scale = f64::from(window.scale_factor());
    let zoom = viewport.zoom();
    let origin = viewport.origin();
    let origin = (origin.0 + offset.0 * zoom, origin.1 + offset.1 * zoom);
    let (width, height) = stack.size();
    let detail = stack.pyramid().detail(zoom);
    let span = f64::from(Pyramid::span(detail));
    let view_size = (
        f64::from(f32::from(view.size.width)) * scale,
        f64::from(f32::from(view.size.height)) * scale,
    );
    let range = |origin: f64, view: f64, picture: u32| {
        let first = (-origin / zoom / span).floor().max(0.) as u32;
        let past = ((view - origin) / zoom).min(f64::from(picture)).max(0.);
        first..(past / span).ceil() as u32
    };
    // A picture point's place in the window, on a whole device pixel, so
    // neighbouring tiles share their edge exactly.
    let place = |x: f64, y: f64| {
        point(
            view.left() + px(((origin.0 + x * zoom).round() / scale) as f32),
            view.top() + px(((origin.1 + y * zoom).round() / scale) as f32),
        )
    };
    tiles.draws += 1;
    let draws = tiles.draws;
    for row in range(origin.1, view_size.1, height) {
        for column in range(origin.0, view_size.0, width) {
            let held = tiles
                .tiles
                .entry((frame, detail, column, row))
                .or_insert_with(|| {
                    let mut tile = stack.tile(detail, (column, row), guest.as_ref());
                    if let Some(profile) = profile {
                        profile.show_texture(&mut tile.texture);
                    }
                    Held {
                        image: Arc::new(RenderImage::new(vec![image::Frame::new(tile.texture)])),
                        size: (tile.width, tile.height),
                        drawn: draws,
                    }
                });
            held.drawn = draws;
            // Pixels of the full picture per pixel of the tile's level.
            let step = f64::from(1u32 << detail.level);
            let (left, top) = (f64::from(column) * span, f64::from(row) * span);
            let right = (left + f64::from(held.size.0) * step).min(f64::from(width));
            let bottom = (top + f64::from(held.size.1) * step).min(f64::from(height));
            let inner = Bounds::from_corners(place(left, top), place(right, bottom));
            // The border around the tile, at the scale the tile is drawn.
            let border = |length: Pixels, pixels: u32| {
                length * (BORDER as f32 / (pixels * detail.repeat) as f32)
            };
            let outer = inner.extend(Edges {
                left: border(inner.size.width, held.size.0),
                right: border(inner.size.width, held.size.0),
                top: border(inner.size.height, held.size.1),
                bottom: border(inner.size.height, held.size.1),
            });
            if let Err(e) = window.paint_image(
                inner,
                outer,
                Corners::default(),
                held.image.clone(),
                0,
                false,
            ) {
                log::warn!("cannot draw a tile: {e}");
            }
        }
    }
    tiles.trim(window);
}

/// The part of `view` a picture of this size covers.
fn drawn_area(
    viewport: &Viewport,
    (width, height): (u32, u32),
    offset: (f64, f64),
    view: Bounds<Pixels>,
    scale: f32,
) -> Bounds<Pixels> {
    let scale = f64::from(scale);
    let zoom = viewport.zoom();
    let (x, y) = viewport.origin();
    let corner = point(
        view.left() + px(((x + offset.0 * zoom) / scale) as f32),
        view.top() + px(((y + offset.1 * zoom) / scale) as f32),
    );
    let size = size(
        px((f64::from(width) * zoom / scale) as f32),
        px((f64::from(height) * zoom / scale) as f32),
    );
    Bounds::new(corner, size).intersect(&view)
}

/// Pixels as the renderer takes them, in the colours of the screen.
pub(super) fn bgra_image(mut pixels: RgbaImage, profile: Option<&Profile>) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    if let Some(profile) = profile {
        profile.show_texture(&mut pixels);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// Squares behind the clear parts of a picture.
fn paint_checker(area: Bounds<Pixels>, p: Palette, window: &mut Window) {
    window.paint_quad(fill(area, hsla(p.panel)));
    let (columns, rows) = (
        (f32::from(area.size.width) / CHECKER).ceil() as usize,
        (f32::from(area.size.height) / CHECKER).ceil() as usize,
    );
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            let corner = point(
                area.left() + px(column as f32 * CHECKER),
                area.top() + px(row as f32 * CHECKER),
            );
            let square = Bounds::new(corner, size(px(CHECKER), px(CHECKER)));
            window.paint_quad(fill(square.intersect(&area), hsla(p.input).opacity(0.45)));
        }
    }
}

/// The nearest place on a picture of this size.
fn inside(at: (f64, f64), (width, height): (u32, u32)) -> (f64, f64) {
    (
        at.0.clamp(0., f64::from(width)),
        at.1.clamp(0., f64::from(height)),
    )
}

/// From where to where a side of an outline goes, in whole pixels.
fn span(start: f64, length: f64, backwards: bool) -> (f64, f64) {
    let end = if backwards {
        start - length
    } else {
        start + length
    };
    (start.min(end).round(), start.max(end).round())
}

/// What the mouse can take hold of.
fn paint_handle(at: Point<Pixels>, p: Palette, window: &mut Window) {
    window.paint_quad(quad(
        Bounds::centered_at(at, size(px(9.), px(9.))),
        theme::RADIUS,
        hsla(p.accent),
        px(1.),
        hsla(p.accent_fg),
        BorderStyle::Solid,
    ));
}

fn colour_of(colour: Rgba<u8>) -> Hsla {
    let [r, g, b, a] = colour.0;
    hsla(u32::from_be_bytes([0, r, g, b])).opacity(f32::from(a) / 255.)
}

impl Workbench {
    /// A picture point's place in the window.
    pub(super) fn place(&self, at: (f64, f64)) -> Point<Pixels> {
        let (x, y) = self.viewport.to_view(at);
        let scale = f64::from(self.scale);
        point(
            self.canvas.left() + px((x / scale) as f32),
            self.canvas.top() + px((y / scale) as f32),
        )
    }

    /// The same on a whole device pixel, where the tiles have their edges.
    fn on_device(&self, at: (f64, f64)) -> Point<Pixels> {
        let (x, y) = self.viewport.to_view(at);
        let scale = f64::from(self.scale);
        point(
            self.canvas.left() + px((x.round() / scale) as f32),
            self.canvas.top() + px((y.round() / scale) as f32),
        )
    }

    /// The window place in device pixels from the canvas corner.
    pub(super) fn in_view(&self, at: Point<Pixels>) -> (f64, f64) {
        let scale = f64::from(self.scale);
        let mut x = f64::from(f32::from(at.x - self.canvas.left()));
        // The second picture of a comparison shows the same places.
        let half = f64::from(f32::from(self.canvas.size.width));
        if self.side_by_side() && x > half {
            x -= half;
        }
        (
            x * scale,
            f64::from(f32::from(at.y - self.canvas.top())) * scale,
        )
    }

    pub(super) fn in_picture(&self, at: Point<Pixels>) -> (f64, f64) {
        self.viewport.to_picture(self.in_view(at))
    }

    fn side_by_side(&self) -> bool {
        self.compare
            .as_ref()
            .is_some_and(|compare| !compare.show_difference)
    }

    /// Take the size the canvas has in this frame, before anything is painted:
    /// the rulers around it show the same places.
    fn measure_canvas(
        &mut self,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut view = area;
        if self.side_by_side() {
            view.size.width = area.size.width / 2.;
        }
        self.canvas = view;
        self.scale = window.scale_factor();
        let zoom = self.viewport.zoom();
        self.viewport.set_view(
            f64::from(f32::from(view.size.width) * self.scale),
            f64::from(f32::from(view.size.height) * self.scale),
        );
        // The toolbar and the status bar of this frame have the zoom from
        // before already.
        if self.viewport.zoom() != zoom {
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        self.refresh_preview(window, cx);
        // A turned or framed picture is larger than the one under it.
        let room = match self.preview.edges() {
            Some((left, top, ..)) if self.preview.replaces_picture() => {
                ((-left).max(0.), (-top).max(0.))
            }
            _ => (0., 0.),
        };
        self.viewport.set_room(room);
    }

    fn paint_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = palette(cx);
        let view = self.canvas;
        self.follow_lifted(window);
        let viewport = self.viewport;
        // A turned picture is shown instead of the one it is made from.
        let instead = self.preview.replaces_picture();
        let Shown::Picture(document) = &mut self.shown else {
            return;
        };
        let picture = document.stack().size();
        let has_alpha = document.stack().is_clear();
        let shown_area = drawn_area(&viewport, picture, (0., 0.), view, self.scale);
        window.with_content_mask(Some(ContentMask { bounds: view }), |window| {
            if instead {
                return;
            }
            if has_alpha {
                paint_checker(shown_area, p, window);
            }
            let difference = self
                .compare
                .as_mut()
                .filter(|compare| compare.show_difference)
                .and_then(|compare| compare.difference.as_mut());
            match difference {
                Some((stack, tiles)) => {
                    paint_picture(
                        Sheet {
                            stack,
                            guest: None,
                            frame: 0,
                            tiles,
                            offset: (0., 0.),
                            profile: None,
                        },
                        &viewport,
                        view,
                        window,
                    );
                }
                None => {
                    let frame = document.frame;
                    let lifted = self.lifted.as_ref();
                    paint_picture(
                        Sheet {
                            stack: &document.frames[frame],
                            guest: lifted.map(|l| Guest::Lifted(&l.floating, l.seat)),
                            frame,
                            tiles: &mut document.tiles,
                            offset: (0., 0.),
                            profile: document.picture.profile.as_deref(),
                        },
                        &viewport,
                        view,
                        window,
                    );
                }
            }
        });
        if self.side_by_side()
            && let Some(compare) = &mut self.compare
        {
            let second = Bounds::new(point(view.right(), view.top()), view.size);
            let scale = self.scale;
            window.with_content_mask(Some(ContentMask { bounds: second }), |window| {
                let other = &mut compare.document;
                if other.frames[0].is_clear() {
                    let picture = other.frames[0].size();
                    let area = drawn_area(&viewport, picture, compare.offset, second, scale);
                    paint_checker(area, p, window);
                }
                paint_picture(
                    Sheet {
                        stack: &other.frames[0],
                        guest: None,
                        frame: 0,
                        tiles: &mut other.tiles,
                        offset: compare.offset,
                        profile: other.picture.profile.as_deref(),
                    },
                    &viewport,
                    second,
                    window,
                );
            });
            let edge = Bounds::new(second.origin, size(px(1.), second.size.height));
            window.paint_quad(fill(edge, hsla(p.line)));
        }
        window.with_content_mask(Some(ContentMask { bounds: view }), |window| {
            if let Some((left, top, right, bottom)) = self.preview.edges() {
                let corners = [(left, top), (right, bottom)].map(|at| self.on_device(at));
                let bounds = Bounds::from_corners(corners[0], corners[1]);
                if has_alpha || instead {
                    paint_checker(bounds.intersect(&view), p, window);
                }
                self.preview.paint(bounds, window);
            }
            if self.settings.pixel_grid && viewport.zoom() >= PIXEL_GRID_FROM {
                self.paint_pixel_grid(shown_area, p, window);
            }
            self.paint_grid(window, cx);
            if let Some(mask) = self.selection().cloned() {
                let look = if self.quick_mask {
                    Look::Quick
                } else {
                    Look::Edge
                };
                self.film.paint(&mask, look, &viewport, view, p, window);
            }
            let marks = [
                (&self.marks.keep, true),
                (&self.marks.remove, false),
                (&self.erasing, false),
            ];
            for (film, (mask, keep)) in self.mark_films.iter_mut().zip(marks) {
                match mask {
                    Some(mask) => {
                        film.paint(mask, Look::Cover { keep }, &viewport, view, p, window);
                    }
                    None => film.clear(window),
                }
            }
            if let Some(outline) = &self.outline {
                self.paint_outline(outline, p, window);
            }
            if let Some(lifted) = &self.lifted {
                self.paint_around(&lifted.floating, p, window);
            }
            self.paint_line(p, window);
            self.paint_corners(p, window);
            self.paint_tip(p, window);
            self.paint_crop(p, window);
        });
    }

    /// Let go of the tiles that show lifted pixels where they are no longer,
    /// and of those that don't show them yet.
    fn follow_lifted(&mut self, window: &mut Window) {
        let now = self.lifted.as_ref().map(|l| (l.floating.clone(), l.seat));
        if now == self.raised {
            return;
        }
        let before = std::mem::replace(&mut self.raised, now.clone());
        let Shown::Picture(document) = &mut self.shown else {
            return;
        };
        let instead = |lifted: &Option<(Floating, Seat)>| {
            lifted
                .as_ref()
                .is_some_and(|(_, seat)| *seat == Seat::Instead)
        };
        if instead(&before) != instead(&now) {
            // The layer itself comes or goes, wherever it had something.
            return document.tiles.clear(window);
        }
        let size = document.stack().size();
        for (floating, _) in [before, now].into_iter().flatten() {
            if let Some(area) = floating.area(size) {
                document.tiles.forget(document.frame, area, window);
            }
        }
    }

    fn paint_pixel_grid(&self, area: Bounds<Pixels>, p: Palette, window: &mut Window) {
        let colour = hsla(p.input).opacity(0.5);
        let (left, top) = self.in_picture(area.origin);
        let (right, bottom) = self.in_picture(area.bottom_right());
        let hair = px(1. / self.scale);
        for column in left.ceil() as i64..=right.floor() as i64 {
            let x = self.place((column as f64, 0.)).x;
            let line = Bounds::new(point(x, area.top()), size(hair, area.size.height));
            window.paint_quad(fill(line, colour));
        }
        for row in top.ceil() as i64..=bottom.floor() as i64 {
            let y = self.place((0., row as f64)).y;
            let line = Bounds::new(point(area.left(), y), size(area.size.width, hair));
            window.paint_quad(fill(line, colour));
        }
    }

    /// What the mouse is drawing: amber dashes over a dark line, seen on any
    /// picture.
    fn paint_outline(&self, outline: &Outline, p: Palette, window: &mut Window) {
        let draw = |builder: &mut PathBuilder| match outline {
            Outline::Rectangle(left, top, right, bottom) => {
                let corners = [
                    (*left, *top),
                    (*right, *top),
                    (*right, *bottom),
                    (*left, *bottom),
                ];
                builder.add_polygon(&corners.map(|corner| self.place(corner)), true);
            }
            Outline::Ellipse(left, top, right, bottom) => {
                let points: Vec<_> = (0..72)
                    .map(|step| {
                        let turn = f64::from(step) * std::f64::consts::TAU / 72.;
                        self.place((
                            (left + right + (right - left) * turn.cos()) / 2.,
                            (top + bottom + (bottom - top) * turn.sin()) / 2.,
                        ))
                    })
                    .collect();
                builder.add_polygon(&points, true);
            }
            Outline::Lasso(points) => {
                let points: Vec<_> = points.iter().map(|at| self.place(*at)).collect();
                builder.add_polygon(&points, true);
            }
            Outline::Corners(points, _) => {
                let next = self.pointer.into_iter();
                let points: Vec<_> = points.iter().copied().chain(next).collect();
                let points: Vec<_> = points.into_iter().map(|at| self.place(at)).collect();
                builder.add_polygon(&points, false);
            }
        };
        let mut under = PathBuilder::stroke(px(1.5));
        draw(&mut under);
        let mut dashes = PathBuilder::stroke(px(1.5)).dash_array(&[px(5.), px(4.)]);
        draw(&mut dashes);
        for (builder, colour) in [(under, p.accent_fg), (dashes, p.accent)] {
            // An outline of no size can't be drawn.
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(colour));
            }
        }
    }

    /// The frame around lifted pixels.
    fn paint_around(&self, floating: &Floating, p: Palette, window: &mut Window) {
        let corners = floating.corners().map(|corner| self.place(corner));
        self.paint_dashes(&corners, true, p, window);
    }

    fn paint_dashes(
        &self,
        points: &[Point<Pixels>],
        closed: bool,
        p: Palette,
        window: &mut Window,
    ) {
        let under = PathBuilder::stroke(px(1.5));
        let dashes = PathBuilder::stroke(px(1.5)).dash_array(&[px(5.), px(4.)]);
        for (mut builder, colour) in [(under, p.accent_fg), (dashes, p.accent)] {
            builder.add_polygon(points, closed);
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(colour));
            }
        }
    }

    /// The shape or the gradient being drawn, or how far the selection's frame
    /// has been moved.
    fn paint_line(&self, p: Palette, window: &mut Window) {
        let Some((from, to)) = self.line else {
            return;
        };
        let (a, b) = (self.place(from), self.place(to));
        if self.tool != ToolId::Shape {
            self.paint_dashes(&[a, b], false, p, window);
            for end in [a, b] {
                paint_handle(end, p, window);
            }
            return;
        }
        let shape = self.shape(from, to);
        let points: Vec<_> = shape.outline().iter().map(|at| self.place(*at)).collect();
        let wide = shape.thickness * self.viewport.zoom() / f64::from(self.scale);
        let paints = [
            (
                PathBuilder::fill(),
                shape.fill.filter(|_| shape.is_closed()),
            ),
            (PathBuilder::stroke(px(wide.max(1.) as f32)), shape.stroke()),
        ];
        for (mut builder, colour) in paints {
            let Some(colour) = colour else {
                continue;
            };
            let colour = self
                .profile()
                .map_or(colour, |profile| profile.shown(colour));
            builder.add_polygon(&points, shape.is_closed());
            if let Ok(path) = builder.build() {
                window.paint_path(path, colour_of(colour));
            }
        }
    }

    /// The frame of a perspective and its four handles.
    fn paint_corners(&self, p: Palette, window: &mut Window) {
        let Some(quad) = self.quad else {
            return;
        };
        let corners = quad.map(|corner| self.place(corner));
        self.paint_dashes(&corners, true, p, window);
        for corner in corners {
            paint_handle(corner, p, window);
        }
    }

    /// The size of the brush around the pointer.
    fn paint_tip(&self, p: Palette, window: &mut Window) {
        let (Some(at), Some(across)) = (self.pointer, self.tip_size()) else {
            return;
        };
        if !self.editor {
            return;
        }
        let across = f64::from(across) * self.viewport.zoom() / f64::from(self.scale);
        // Smaller than this the crosshair alone shows the place.
        if across < 4. {
            return;
        }
        let middle = self.place(at);
        for (grow, colour) in [(1., p.accent_fg), (0., p.accent)] {
            let side = px((across + grow * 2.) as f32);
            window.paint_quad(quad(
                Bounds::centered_at(middle, size(side, side)),
                side / 2.,
                transparent_black(),
                px(1.),
                hsla(colour),
                BorderStyle::Solid,
            ));
        }
    }

    /// The crop frame: what falls away is dimmed, the frame and its handles
    /// are amber with the passport's light glow.
    fn paint_crop(&self, p: Palette, window: &mut Window) {
        let (Some(frame), Some((width, height))) = (&self.crop, self.picture_size()) else {
            return;
        };
        let whole = Bounds::from_corners(
            self.place((0., 0.)),
            self.place((f64::from(width), f64::from(height))),
        );
        let kept = Bounds::from_corners(
            self.place((frame.left, frame.top)),
            self.place((frame.right, frame.bottom)),
        );
        let dim = hsla(p.display).opacity(0.65);
        for outside in [
            Bounds::from_corners(whole.origin, point(whole.right(), kept.top())),
            Bounds::from_corners(point(whole.left(), kept.bottom()), whole.bottom_right()),
            Bounds::from_corners(
                point(whole.left(), kept.top()),
                point(kept.left(), kept.bottom()),
            ),
            Bounds::from_corners(
                point(kept.right(), kept.top()),
                point(whole.right(), kept.bottom()),
            ),
        ] {
            window.paint_quad(fill(outside, dim));
        }
        let line = hsla(0xFFF6E3).opacity(0.45);
        for at in crop::grid(self.values.index("crop.grid")) {
            let x = kept.left() + kept.size.width * *at as f32;
            let y = kept.top() + kept.size.height * *at as f32;
            for hair in [
                Bounds::new(point(x, kept.top()), size(px(1.), kept.size.height)),
                Bounds::new(point(kept.left(), y), size(kept.size.width, px(1.))),
            ] {
                window.paint_quad(fill(hair, line));
            }
        }
        let accent = hsla(p.accent);
        for (grow, opacity) in [(3., 0.12), (1.5, 0.25)] {
            let halo = quad(
                kept.extend(Edges::all(px(grow))),
                theme::RADIUS,
                transparent_black(),
                px(grow),
                accent.opacity(opacity),
                BorderStyle::Solid,
            );
            window.paint_quad(halo);
        }
        window.paint_quad(outline(kept, accent, BorderStyle::Solid));
        for grip in GRIPS {
            paint_handle(self.place(frame.handle(grip)), p, window);
        }
    }

    // The mouse

    /// Whether another button may take hold of the picture: a second button
    /// pressed during a drag must not replace it.
    fn is_hand_free(&self) -> bool {
        self.drag.is_none() && self.dialog.is_none() && self.document().is_some()
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.document().is_none() {
            return;
        }
        let at = self.in_picture(event.position);
        if self.compare.is_some() {
            self.drag = Some(if event.modifiers.alt {
                Drag::Align(event.position)
            } else {
                Drag::Pan(event.position)
            });
            return;
        }
        let takes_guides = !self.editor || matches!(self.tool, ToolId::Hand | ToolId::Move);
        if takes_guides && let Some(guide) = self.guide_at(event.position) {
            self.drag = Some(Drag::Guide(guide));
            return;
        }
        if !self.editor {
            if event.click_count == 2 {
                self.toggle_actual_size(event.position);
                cx.notify();
            } else if self.slideshow.is_some() {
                self.drag = Some(Drag::Pan(event.position));
            } else {
                self.drag = self.take_frame(at).or(Some(Drag::Draw(event.position)));
            }
            return;
        }
        let held = self.held(at);
        match self.tool {
            ToolId::Hand => self.drag = Some(Drag::Pan(event.position)),
            ToolId::Lasso if self.values.index("lasso.kind") == 1 => {
                self.add_corner(at, event, window, cx);
            }
            ToolId::Marquee | ToolId::Lasso => {
                let how = self.combine(event.modifiers);
                let from = if self.tool == ToolId::Marquee {
                    held
                } else {
                    at
                };
                self.outline = None;
                self.drag = Some(Drag::Select(from, how));
            }
            ToolId::Crop => self.drag = self.take_frame(at),
            ToolId::Eyedropper => {
                if let Some(colour) = self.colour_at(at) {
                    self.foreground = Rgba([colour.0[0], colour.0[1], colour.0[2], 255]);
                    self.refresh_hex(window, cx);
                }
            }
            ToolId::Wand => self.pick_similar(at, event.modifiers, window, cx),
            ToolId::Brush | ToolId::Pencil | ToolId::Eraser | ToolId::Cutout | ToolId::Retouch => {
                self.begin_stroke(at, window, cx)
            }
            ToolId::Fill => self.fill_at(at, window, cx),
            ToolId::Gradient | ToolId::Shape => {
                self.line = None;
                self.drag = Some(Drag::Line(held));
            }
            ToolId::Text => self.place_text(at, window, cx),
            ToolId::Warp if self.horizon => {
                self.line = None;
                self.drag = Some(Drag::Line(at));
            }
            ToolId::Warp => {
                let reach = f64::from(REACH * self.scale) / self.viewport.zoom();
                self.drag = Some(match self.corner_at(at, reach) {
                    Some(corner) => Drag::Corner(corner),
                    None => Drag::Pan(event.position),
                });
            }
            ToolId::Light
            | ToolId::Levels
            | ToolId::Curves
            | ToolId::Detail
            | ToolId::Effects
            | ToolId::Overlay
            | ToolId::Restore => self.drag = Some(Drag::Pan(event.position)),
            ToolId::Move if self.values.index("move.what") == 1 => {
                self.drag = Some(Drag::Frame(at));
            }
            ToolId::Move => {
                self.lift_content(window, cx);
                self.drag = Some(Drag::Lifted(at));
            }
        }
        cx.notify();
    }

    /// Take hold of the crop frame, when there is something of it here.
    fn take_frame(&self, at: (f64, f64)) -> Option<Drag> {
        let reach = f64::from(REACH * self.scale) / self.viewport.zoom();
        let frame = self.crop.as_ref()?;
        let grip = frame.grip(at, reach)?;
        let held = (at.0 - frame.left, at.1 - frame.top);
        Some(Drag::Crop { grip, held })
    }

    /// The lasso by corners: each click sets one, a double click or a click on
    /// the first one closes the outline.
    fn add_corner(
        &mut self,
        at: (f64, f64),
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reach = f64::from(REACH * self.scale) / self.viewport.zoom();
        let how = self.combine(event.modifiers);
        match &mut self.outline {
            Some(Outline::Corners(points, how)) => {
                let first = points[0];
                let closes = (first.0 - at.0).hypot(first.1 - at.1) <= reach && points.len() > 2;
                let how = *how;
                if event.click_count == 2 || closes {
                    self.finish_outline(how, window, cx);
                } else {
                    points.push(at);
                }
            }
            _ => {
                self.outline = Some(Outline::Corners(vec![at], how));
                self.say(
                    "Click corner by corner; a double click closes the outline",
                    cx,
                );
            }
        }
    }

    /// A double click goes between the fitted picture and its actual size
    /// around the pointer.
    fn toggle_actual_size(&mut self, at: Point<Pixels>) {
        if (self.viewport.zoom() - 1.).abs() < 1e-6 {
            self.viewport.set_fit(super::viewport::Fit::Whole);
        } else {
            let at = self.in_view(at);
            self.viewport.zoom_to(1., at);
        }
    }

    /// The colour of a picture pixel; the mean of nine when the eyedropper is
    /// set to it.
    fn colour_at(&self, at: (f64, f64)) -> Option<Rgba<u8>> {
        let stack = self.document()?.stack();
        self.pixel_at(at)?;
        let (x, y) = (at.0.floor() as i64, at.1.floor() as i64);
        let reach = i64::from(
            self.editor
                && self.tool == ToolId::Eyedropper
                && self.values.index("eyedropper.area") == 1,
        );
        let around = Area::clipped(
            x - reach,
            y - reach,
            x + reach + 1,
            y + reach + 1,
            stack.size(),
        )?;
        let mut sum = [0u32; 4];
        for pixel in stack.shown(0, around, None).pixels() {
            for (total, channel) in sum.iter_mut().zip(pixel.0) {
                *total += u32::from(channel);
            }
        }
        let count = around.width * around.height;
        let colour = Rgba(sum.map(|total| ((total + count / 2) / count) as u8));
        Some(
            self.profile()
                .map_or(colour, |profile| profile.shown(colour)),
        )
    }

    /// The pointer's pixel and its colour, for the status bar.
    pub(super) fn under_pointer(&self) -> Option<((i64, i64), Rgba<u8>)> {
        let at = self.pointer?;
        let colour = self.colour_at(at)?;
        Some(((at.0.floor() as i64, at.1.floor() as i64), colour))
    }

    /// While something is drawn past the edge of the canvas, the picture comes
    /// along (spec VW-02).
    fn pan_at_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edge_pans {
            return;
        }
        self.edge_pans = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(EDGE_TICK).await;
                let goes_on = this.update_in(cx, |this, window, cx| {
                    let by = this.past_edge();
                    let Some(drag) = this.drag.filter(|_| by != (0., 0.)) else {
                        this.edge_pans = false;
                        return false;
                    };
                    this.viewport.pan(-by.0, -by.1);
                    this.drag_to(drag, this.hand, false, window, cx);
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// How far to pan in one tick for the pointer's place past the canvas, in
    /// device pixels.
    fn past_edge(&self) -> (f64, f64) {
        let past = |at: Pixels, from: Pixels, to: Pixels| {
            let off = if at < from {
                at - from
            } else if at > to {
                at - to
            } else {
                px(0.)
            };
            f64::from(f32::from(off).clamp(-60., 60.) * 0.3 * self.scale)
        };
        let area = self.canvas;
        (
            past(self.hand.x, area.left(), area.right()),
            past(self.hand.y, area.top(), area.bottom()),
        )
    }

    /// The pointer moved with the button held.
    pub(super) fn drag_to(
        &mut self,
        drag: Drag,
        position: Point<Pixels>,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = f64::from(self.scale);
        let moved = |from: Point<Pixels>| {
            (
                f64::from(f32::from(position.x - from.x)) * scale,
                f64::from(f32::from(position.y - from.y)) * scale,
            )
        };
        let at = self.in_picture(position);
        let picture = self.picture_size().unwrap_or((1, 1));
        self.hand = position;
        let draws = !matches!(
            drag,
            Drag::Pan(_)
                | Drag::Align(_)
                | Drag::Slider(_)
                | Drag::Curve(_)
                | Drag::Guide(_)
                | Drag::Layer(_)
                | Drag::Press(_)
                | Drag::Draw(_)
                | Drag::Edge
                | Drag::Divider
        );
        if draws && self.past_edge() != (0., 0.) {
            self.pan_at_edge(window, cx);
        }
        match drag {
            Drag::Pan(last) => {
                let (dx, dy) = moved(last);
                self.viewport.pan(dx, dy);
                self.drag = Some(Drag::Pan(position));
            }
            Drag::Align(last) => {
                let (dx, dy) = moved(last);
                self.align((dx, dy), window, cx);
                self.drag = Some(Drag::Align(position));
            }
            // Shift pressed to add to a selection doesn't square the new one.
            Drag::Select(from, how) => {
                let square = shift && how == Combine::Replace;
                let to = if self.tool == ToolId::Marquee {
                    self.held(at)
                } else {
                    at
                };
                self.draw_outline(from, to, square, picture);
            }
            Drag::Press(from) | Drag::Draw(from) => {
                let far = f32::from(position.x - from.x).hypot(f32::from(position.y - from.y));
                if f64::from(far) > CLICK && self.may_mark() {
                    self.settle_lifted(window, cx);
                    let start = self.held(self.in_picture(from));
                    let drag = match drag {
                        // The viewer's hand.
                        Drag::Press(_) if !self.editor => Drag::Pan(from),
                        Drag::Press(_) => Drag::Mark(start, self.combine(window.modifiers())),
                        _ => Drag::Mark(start, Combine::Replace),
                    };
                    self.drag = Some(drag);
                    self.drag_to(drag, position, shift, window, cx);
                }
            }
            Drag::Mark(from, how) => {
                let (from, to) = (inside(from, picture), inside(self.held(at), picture));
                let (across, down) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
                let (wide, high) = if shift && how == Combine::Replace {
                    (across.min(down), across.min(down))
                } else {
                    (across, down)
                };
                let (left, right) = span(from.0, wide, to.0 < from.0);
                let (top, bottom) = span(from.1, high, to.1 < from.1);
                if self.editor {
                    self.outline = Some(Outline::Rectangle(left, top, right, bottom));
                } else {
                    self.crop = Some(CropFrame {
                        left,
                        top,
                        right,
                        bottom,
                    });
                    self.show_frame_size();
                }
            }
            Drag::Crop { grip, held } => {
                // Shift keeps the frame's own proportions.
                let ratio = self.crop_ratio().or_else(|| {
                    let frame = self.crop.as_ref()?;
                    (shift && grip != Grip::Whole).then(|| frame.width() / frame.height())
                });
                let at = if grip == Grip::Whole {
                    at
                } else {
                    self.held(at)
                };
                if let Some(frame) = &mut self.crop {
                    frame.drag(grip, at, held, picture, ratio);
                    self.crop_exact = false;
                }
                self.show_frame_size();
            }
            Drag::Slider(id) => self.slide(id, position, window, cx),
            Drag::Curve(index) => self.bend(index, position),
            Drag::Paint => self.go_on_stroke(at, window, cx),
            Drag::Line(from) => {
                let to = if shift { at } else { self.held(at) };
                self.line = Some((from, self.held_end(from, to, shift)));
            }
            Drag::Guide(index) => self.move_guide(index, position),
            // The panel shows where it would go.
            Drag::Layer(_) => {}
            Drag::Edge | Drag::Divider => self.drag_side(drag, position, window),
            Drag::Lifted(last) => {
                // Whole pixels, so moved pixels stay as sharp as they were.
                let by = ((at.0 - last.0).round(), (at.1 - last.1).round());
                self.move_lifted(by);
                self.drag = Some(Drag::Lifted((last.0 + by.0, last.1 + by.1)));
                self.settle_on_lines();
            }
            Drag::Frame(from) => self.line = Some((from, at)),
            Drag::Corner(index) => {
                let at = self.held(at);
                if let Some(quad) = &mut self.quad {
                    quad[index] = at;
                }
            }
        }
        cx.notify();
    }

    /// Shift adds to the selection there is, Alt takes away from it, both
    /// keep what they share.
    pub(super) fn combine(&self, modifiers: Modifiers) -> Combine {
        match (self.selection().is_some(), modifiers.shift, modifiers.alt) {
            (true, true, true) => Combine::Intersect,
            (true, true, false) => Combine::Add,
            (true, false, true) => Combine::Subtract,
            _ => Combine::Replace,
        }
    }

    /// Whether a button held and moved does anything but open the menu here. It
    /// doesn't while two pictures are compared, slides go by, or an outline is
    /// set corner by corner.
    fn may_mark(&self) -> bool {
        self.compare.is_none()
            && self.slideshow.is_none()
            && !matches!(self.outline, Some(Outline::Corners(..)))
    }

    /// The viewer's status bar shows the crop frame's size while it is drawn
    /// (spec 2.2); the keys that go on come once it is let go.
    fn show_frame_size(&mut self) {
        if !self.editor
            && let (Some(frame), Some(size)) = (self.crop, self.picture_size())
        {
            let (.., width, height) = self.on_blocks(frame.pixels(size));
            self.notice = Some(format!("{width} x {height} px").into());
        }
    }

    /// The crop frame of the viewer stays as it was left. Its size stands in the
    /// status bar, with the keys that go on from here.
    pub(super) fn finish_frame(&mut self, cx: &mut Context<Self>) {
        let (Some(frame), Some(picture), false) = (self.crop, self.picture_size(), self.editor)
        else {
            return;
        };
        if frame.width() < 1. || frame.height() < 1. {
            return self.prepare_crop();
        }
        let (.., width, height) = self.on_blocks(frame.pixels(picture));
        let keys = "Enter crops, Escape removes the frame";
        self.say(format!("{width} x {height} px: {keys}"), cx);
    }

    /// The button came up: what it drew is the viewer's crop frame, a selection,
    /// or the frame of the crop tool.
    pub(super) fn finish_mark(
        &mut self,
        how: Combine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editor {
            return self.finish_frame(cx);
        }
        let ratio = self.crop_ratio();
        match (&mut self.crop, &self.outline) {
            (Some(frame), Some(Outline::Rectangle(left, top, right, bottom))) => {
                if right - left >= 1. && bottom - top >= 1. {
                    *frame = CropFrame {
                        left: *left,
                        top: *top,
                        right: *right,
                        bottom: *bottom,
                    };
                    if let Some(ratio) = ratio {
                        frame.set_ratio(ratio);
                    }
                }
                self.outline = None;
            }
            _ => self.finish_outline(how, window, cx),
        }
    }

    fn draw_outline(
        &mut self,
        from: (f64, f64),
        to: (f64, f64),
        square: bool,
        picture: (u32, u32),
    ) {
        let (from, to) = (inside(from, picture), inside(to, picture));
        if self.tool == ToolId::Lasso {
            match &mut self.outline {
                Some(Outline::Lasso(points)) => points.push(to),
                _ => self.outline = Some(Outline::Lasso(vec![from, to])),
            }
            return;
        }
        let (across, down) = (to.0 - from.0, to.1 - from.1);
        let typed = self.marquee_size;
        let (wide, high) = match (self.values.index("marquee.size"), typed) {
            // A fixed size follows the pointer by its corner.
            (2, (wide, high)) if wide > 0. && high > 0. => (wide, high),
            (1, (wide, high)) if wide > 0. && high > 0. => {
                let part = (across.abs() / wide).min(down.abs() / high);
                (wide * part, high * part)
            }
            _ if square => {
                let side = across.abs().min(down.abs());
                (side, side)
            }
            _ => (across.abs(), down.abs()),
        };
        let (left, right) = span(from.0, wide, across < 0.);
        let (top, bottom) = span(from.1, high, down < 0.);
        self.outline = Some(if self.values.index("marquee.shape") == 0 {
            Outline::Rectangle(left, top, right, bottom)
        } else {
            Outline::Ellipse(left, top, right, bottom)
        });
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let zooms = event.modifiers.secondary(cx) || event.modifiers.control;
        // Turning over would end a comparison.
        let turns = self.settings.mouse_wheel == Wheel::Pictures && self.compare.is_none();
        if let ScrollDelta::Lines(lines) = event.delta
            && turns
            && !zooms
        {
            return self.turn_by_wheel(lines.y, window, cx);
        }
        if self.document().is_none() {
            return;
        }
        let at = self.in_view(event.position);
        match event.delta {
            ScrollDelta::Pixels(delta) if !zooms => {
                let scale = f64::from(self.scale);
                self.viewport.pan(
                    f64::from(f32::from(delta.x)) * scale,
                    f64::from(f32::from(delta.y)) * scale,
                );
            }
            ScrollDelta::Pixels(delta) => {
                let notches = f64::from(f32::from(delta.y)) / 40.;
                self.viewport.zoom_by(WHEEL_STEP.powf(notches), at);
            }
            ScrollDelta::Lines(lines) => {
                // A fast spin arrives as many lines at once.
                let notches = f64::from(lines.y).clamp(-3., 3.);
                self.viewport.zoom_by(WHEEL_STEP.powf(notches), at);
            }
        }
        cx.notify();
    }

    /// To the picture before or after, also from one that couldn't be opened.
    fn turn_by_wheel(&mut self, lines: f32, window: &mut Window, cx: &mut Context<Self>) {
        // A picture doesn't go while the mouse does something with it.
        if self.drag.is_some() {
            return;
        }
        let notches = self.notches.turn(lines);
        let cmd = if notches > 0 {
            Cmd::Previous
        } else {
            Cmd::Next
        };
        for _ in 0..notches.abs() {
            self.run(cmd, window, cx);
        }
    }

    fn cursor(&self) -> CursorStyle {
        if matches!(self.drag, Some(Drag::Pan(_) | Drag::Align(_))) {
            return CursorStyle::ClosedHand;
        }
        if matches!(self.drag, Some(Drag::Mark(..))) {
            return CursorStyle::Crosshair;
        }
        if !self.editor && self.compare.is_none() && self.slideshow.is_none() {
            return match self.crop_cursor() {
                CursorStyle::Arrow if self.document().is_some() => CursorStyle::Crosshair,
                cursor => cursor,
            };
        }
        if !self.editor || self.compare.is_some() {
            return if self.viewport.overflows() == (false, false) {
                CursorStyle::Arrow
            } else {
                CursorStyle::OpenHand
            };
        }
        match self.tool {
            ToolId::Hand => CursorStyle::OpenHand,
            ToolId::Move => CursorStyle::Arrow,
            ToolId::Text => CursorStyle::IBeam,
            ToolId::Crop => self.crop_cursor(),
            ToolId::Warp if !self.horizon => CursorStyle::OpenHand,
            ToolId::Light
            | ToolId::Levels
            | ToolId::Curves
            | ToolId::Detail
            | ToolId::Effects
            | ToolId::Overlay
            | ToolId::Restore => CursorStyle::OpenHand,
            _ => CursorStyle::Crosshair,
        }
    }

    fn crop_cursor(&self) -> CursorStyle {
        let reach = f64::from(REACH * self.scale) / self.viewport.zoom();
        let grip = match (self.drag, self.pointer, &self.crop) {
            (Some(Drag::Crop { grip, .. }), ..) => Some(grip),
            (_, Some(at), Some(frame)) => frame.grip(at, reach),
            _ => None,
        };
        match grip {
            Some(Grip::Whole) => CursorStyle::OpenHand,
            Some(Grip::Edge(0, _)) => CursorStyle::ResizeUpDown,
            Some(Grip::Edge(_, 0)) => CursorStyle::ResizeLeftRight,
            Some(Grip::Edge(x, y)) if x == y => CursorStyle::ResizeUpLeftDownRight,
            Some(Grip::Edge(..)) => CursorStyle::ResizeUpRightDownLeft,
            None => CursorStyle::Arrow,
        }
    }

    /// `bare` is full screen: nothing but the picture, on black.
    pub(super) fn canvas_view(
        &mut self,
        bare: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (p, around) = if bare {
            // Words have to be read on it in the light theme too.
            (theme::DARK, theme::FULL_SCREEN)
        } else {
            (palette(cx), palette(cx).display)
        };
        let view = cx.entity();
        let measured = view.clone();
        div()
            .id("canvas")
            .debug_selector(|| "canvas".to_string())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(hsla(around))
            .cursor(self.cursor())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if this.is_hand_free() {
                        this.drag = Some(Drag::Pan(event.position));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if this.is_hand_free() {
                        this.drag = Some(Drag::Press(event.position));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.pointer = Some(this.in_picture(event.position));
                cx.notify();
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.pointer = None;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(Self::scroll))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                let at = this.in_view(event.position);
                this.viewport.zoom_by(1. + f64::from(event.delta), at);
                cx.notify();
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open(path.clone(), window, cx);
                }
            }))
            .child(
                canvas(
                    move |area, window, cx| {
                        measured.update(cx, |this, cx| this.measure_canvas(area, window, cx));
                    },
                    move |_, _, window, cx| {
                        view.update(cx, |this, cx| this.paint_canvas(window, cx));
                    },
                )
                .absolute()
                .size_full(),
            )
            .map(|canvas| match &self.shown {
                Shown::Nothing if self.work.is_none() => canvas.child(self.message(
                    p,
                    "open",
                    "No picture open".into(),
                    "Drop a picture here, or open one.".into(),
                    false,
                    cx,
                )),
                Shown::Failed(error) => {
                    let (what, advice) = (error.what.clone(), error.advice);
                    canvas.child(self.message(p, "close", what.into(), advice.into(), true, cx))
                }
                _ => canvas,
            })
    }

    /// The menu of a right click: what is done most with a picture, or with a
    /// selection on it.
    pub(super) fn canvas_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document().is_none() || self.dialog.is_some() {
            return;
        }
        let mut menu = NativeMenu::new();
        for (index, group) in self.menu_groups().iter().enumerate() {
            if index > 0 {
                menu = menu.separator();
            }
            for cmd in *group {
                menu = menu.menu(cmd.label(), Box::new(Run(*cmd)));
            }
        }
        menu.show(window.mouse_position(), window, cx);
    }

    /// The commands of that menu. It starts with Crop while there is a
    /// selection or a crop frame, in both modes (spec 2.2).
    pub(super) fn menu_groups(&self) -> &'static [&'static [Cmd]] {
        match (self.selection().is_some(), self.editor) {
            (true, true) => &[
                &[Cmd::Crop, Cmd::Cut, Cmd::Copy, Cmd::Paste],
                &[Cmd::Deselect, Cmd::InvertSelection, Cmd::Feather],
                &[Cmd::FillSelection, Cmd::StrokeSelection],
            ],
            (true, false) => &[
                &[Cmd::Crop, Cmd::Copy],
                &[Cmd::Deselect, Cmd::InvertSelection],
                &[Cmd::SaveAs, Cmd::Info, Cmd::Editor],
            ],
            (false, false) if self.crop.is_some() => &[
                &[Cmd::Crop, Cmd::Copy],
                &[Cmd::ZoomFit, Cmd::ZoomActual, Cmd::FullScreen],
                &[Cmd::SaveAs, Cmd::Info, Cmd::Editor],
            ],
            (false, true) if self.crop.is_some() => &[
                &[Cmd::Crop, Cmd::Copy, Cmd::Paste],
                &[Cmd::RotateLeft, Cmd::RotateRight, Cmd::FlipHorizontal],
                &[Cmd::ZoomFit, Cmd::ZoomActual, Cmd::FullScreen],
                &[Cmd::SaveAs, Cmd::Info, Cmd::Editor],
            ],
            (false, _) => &[
                &[Cmd::Copy, Cmd::Paste],
                &[Cmd::RotateLeft, Cmd::RotateRight, Cmd::FlipHorizontal],
                &[Cmd::ZoomFit, Cmd::ZoomActual, Cmd::FullScreen],
                &[Cmd::SaveAs, Cmd::Info, Cmd::Editor],
            ],
        }
    }

    /// The middle of an empty window: what it is waiting for, or what went
    /// wrong and what to do.
    fn message(
        &self,
        p: Palette,
        drawing: &'static str,
        title: SharedString,
        text: SharedString,
        failed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let next = failed && self.siblings.files().len() > 1;
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(24.))
            .child(
                svg()
                    .path(icon(drawing))
                    .size(px(32.))
                    .text_color(hsla(if failed { p.danger } else { p.muted })),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_center()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(if failed { p.danger } else { p.text }))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(460.))
                    .text_center()
                    .text_color(hsla(p.muted))
                    .child(text),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .mt(px(8.))
                    .when(next, |row| {
                        row.child(self.text_button("Next picture", super::command::Cmd::Next, cx))
                    })
                    .child(self.main_button(
                        "Open...",
                        cx.listener(|this, _, window, cx| {
                            this.run(super::command::Cmd::Open, window, cx)
                        }),
                        cx,
                    )),
            )
    }

    /// "#9DB7C4  157 183 196  201 20% 77%".
    pub(super) fn colour_words(colour: Rgba<u8>) -> String {
        let [r, g, b, _] = colour.0;
        let (hue, saturation, value) = stats::hsv(colour);
        format!(
            "{}  RGB {r} {g} {b}  HSV {hue:.0} {saturation:.0} {value:.0}",
            stats::hex(colour)
        )
    }
}
