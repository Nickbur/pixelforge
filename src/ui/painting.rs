//! The paint tools at work (spec section 5), the commands that fill a
//! selection, the clipboard, and pixels lifted off the picture.

use super::command::Cmd;
use super::models::Marks;
use super::tools::ToolId;
use super::values::Value;
use super::{Drag, Workbench};
use crate::engine::Area;
use crate::engine::fill::{self, Gradient, Past};
use crate::engine::float::{Floating, keep_selected, lift};
use crate::engine::history::{Change, Redraw};
use crate::engine::job::Job;
use crate::engine::layers::{Layer, Look, Seat, content};
use crate::engine::mask::Mask;
use crate::engine::original::{Source, Words};
use crate::engine::paint::{Brush, Paint, Pressure, Stroke, Touch};
use crate::engine::sample::Method;
use crate::engine::shapes::{self, Shape, Text};
use crate::picture::colour::Profile;
use crate::picture::details::Details;
use gpui_kit::*;
use image::{Rgba, RgbaImage};
use std::io::Cursor;
use std::sync::Arc;

/// A stroke being drawn.
pub(crate) struct Painting {
    /// What the history will call it.
    label: &'static str,
    stroke: Stroke,
    target: Target,
    /// Where it began, and whether it has left that place: a click means
    /// something else with some tools.
    from: (f64, f64),
    moved: bool,
}

/// The brush that covers parts of a picture for the AI tools.
fn mask_brush(size: f32) -> Brush {
    Brush {
        size,
        hardness: 0.9,
        opacity: 1.,
        paint: Paint::Colour(Rgba([255; 4])),
        aliased: false,
    }
}

/// What a stroke goes over. A mask is painted as a grey picture.
enum Target {
    /// The active layer, and what it was drawn from.
    Layer(Option<Source>),
    Selection {
        sheet: RgbaImage,
        before: Option<Arc<Mask>>,
    },
    Marks {
        sheet: RgbaImage,
        keep: bool,
    },
    /// What the AI eraser is to fill.
    Eraser {
        sheet: RgbaImage,
    },
}

/// A press that moves less than this, in window pixels, is a click.
pub(super) const CLICK: f64 = 4.;

/// As light as a colour looks.
fn grey(colour: Rgba<u8>) -> Rgba<u8> {
    let [r, g, b, _] = colour.0.map(f32::from);
    let light = (0.299 * r + 0.587 * g + 0.114 * b).round() as u8;
    Rgba([light, light, light, 255])
}

/// What was lifted, and what its place takes to bring back.
pub(crate) struct Lifted {
    pub floating: Floating,
    pub seat: Seat,
    label: &'static str,
    /// The part of the layer the pixels came from, as it was with them, and
    /// what the layer was drawn from.
    hole: Option<(Area, RgbaImage, Option<Source>)>,
    /// How pixels taken off the picture lay on it.
    from: Option<Floating>,
    /// Text not fixed yet: the words can still change.
    text: Option<Words>,
}

/// The shapes as the layers made of them are called, in the order of
/// [`shapes::Kind::ALL`].
const SHAPES: [&str; 6] = [
    "Line",
    "Arrow",
    "Rectangle",
    "Rounded rectangle",
    "Ellipse",
    "Polygon",
];

/// What a layer of text is called: how it begins.
fn name_of(words: &str) -> String {
    const LETTERS: usize = 24;
    let line = words.trim().lines().next().unwrap_or_default();
    if line.chars().count() <= LETTERS {
        return line.to_string();
    }
    let start: String = line.chars().take(LETTERS).collect();
    format!("{}...", start.trim_end())
}

impl Workbench {
    // Strokes

    fn brush(&self) -> Option<(&'static str, Brush, Pressure)> {
        let number = |id| self.values.number(id);
        let percent = |id| number(id) / 100.;
        Some(match self.tool {
            ToolId::Brush => (
                "Brush",
                Brush {
                    size: number("brush.size"),
                    hardness: percent("brush.hardness"),
                    opacity: percent("brush.opacity"),
                    paint: Paint::Colour(self.inks().0),
                    aliased: false,
                },
                match self.values.index("brush.pressure") {
                    0 => Pressure::Size,
                    1 => Pressure::Opacity,
                    _ => Pressure::Nothing,
                },
            ),
            ToolId::Pencil => (
                "Pencil",
                Brush {
                    size: number("pencil.size"),
                    hardness: 1.,
                    opacity: 1.,
                    paint: Paint::Colour(self.inks().0),
                    aliased: true,
                },
                Pressure::Nothing,
            ),
            ToolId::Eraser => (
                "Eraser",
                Brush {
                    size: number("eraser.size"),
                    hardness: percent("eraser.hardness"),
                    opacity: percent("eraser.opacity"),
                    paint: if self.values.index("eraser.to") == 0 {
                        Paint::Clear
                    } else {
                        Paint::Colour(self.inks().1)
                    },
                    aliased: false,
                },
                Pressure::Size,
            ),
            ToolId::Cutout => (
                "Fix the mask",
                mask_brush(number("cutout.size")),
                Pressure::Size,
            ),
            ToolId::Retouch => (
                "Remove object",
                mask_brush(number("retouch.size")),
                Pressure::Nothing,
            ),
            _ => return None,
        })
    }

    /// The brush of the AI eraser was lifted, or only pressed.
    fn end_eraser(
        &mut self,
        at: (f64, f64),
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        match self.erasing.take() {
            Some(cover) if moved => self.fill_hole(cover, window, cx),
            _ => self.fix_eye_at(at, window, cx),
        }
    }

    /// The brush of the Cut out tool was lifted, or only pressed.
    fn end_marks(
        &mut self,
        at: (f64, f64),
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if !moved && self.values.index("cutout.what") == 1 {
            self.marks = Marks::default();
            let how = self.combine(window.modifiers());
            return self.pick_object(at, how, window, cx);
        }
        self.use_marks(window, cx);
    }

    /// The circle the tip covers, in picture pixels, for the pointer.
    pub(super) fn tip_size(&self) -> Option<f32> {
        self.brush().map(|(_, brush, _)| brush.size)
    }

    pub(super) fn begin_stroke(
        &mut self,
        at: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A stroke whose drag was taken away is finished before the next one.
        self.end_stroke(window, cx);
        let (Some((label, mut brush, pressure)), Some(size)) = (self.brush(), self.picture_size())
        else {
            return;
        };
        if self.is_busy(cx) {
            return;
        }
        // The other end of a pen erases whatever tool is in the hand.
        if self.values.on("brush.tail") && super::pen::is_eraser() {
            brush.paint = Paint::Clear;
        }
        let target = if self.tool == ToolId::Retouch {
            brush.paint = Paint::Colour(Rgba([255; 4]));
            let mask = Mask::empty(size.0, size.1);
            let sheet = mask.to_picture();
            self.erasing = Some(Arc::new(mask));
            Target::Eraser { sheet }
        } else if self.tool == ToolId::Cutout {
            let keep = self.values.index("cutout.brush") == 0;
            brush.paint = Paint::Colour(Rgba([255; 4]));
            let mask = self.marks.side(keep).clone();
            let mask = mask.unwrap_or_else(|| Arc::new(Mask::empty(size.0, size.1)));
            let sheet = mask.to_picture();
            *self.marks.side(keep) = Some(mask);
            Target::Marks { sheet, keep }
        } else if self.quick_mask {
            // On the mask a colour is as light as it selects, and the eraser
            // takes the film away.
            brush.paint = Paint::Colour(match brush.paint {
                Paint::Colour(colour) => grey(colour),
                Paint::Clear => Rgba([255; 4]),
            });
            let before = self.selection().cloned();
            let mask = before.clone();
            let mask = mask.unwrap_or_else(|| Arc::new(Mask::all(size.0, size.1)));
            let sheet = mask.to_picture();
            if let Some(document) = self.document_mut() {
                document.selection = Some(mask);
            }
            Target::Selection { sheet, before }
        } else {
            if !self.may_touch(cx) {
                return;
            }
            let Some(document) = self.document_mut() else {
                return;
            };
            if brush.paint == Paint::Clear {
                document.stack_mut().set_clear();
            }
            Target::Layer(document.stack().layer().source.clone())
        };
        self.stop_playing();
        self.stroke = Some(Painting {
            label,
            stroke: Stroke::new(brush, pressure, size),
            target,
            from: at,
            moved: false,
        });
        self.drag = Some(Drag::Paint);
        self.go_on_stroke(at, window, cx);
    }

    pub(super) fn go_on_stroke(
        &mut self,
        at: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let touch = Touch {
            x: at.0,
            y: at.1,
            pressure: super::pen::pressure(),
            widen: if self.values.on("brush.tilt") {
                1. + super::pen::lean()
            } else {
                1.
            },
        };
        let click = CLICK * f64::from(self.scale) / self.viewport.zoom();
        let (Some(painting), super::Shown::Picture(document)) = (&mut self.stroke, &mut self.shown)
        else {
            return;
        };
        let from = painting.from;
        painting.moved |= (at.0 - from.0).hypot(at.1 - from.1) > click;
        let (sheet, mask) = match &mut painting.target {
            Target::Layer(_) => (None, &mut document.selection),
            Target::Selection { sheet, .. } => (Some(sheet), &mut document.selection),
            Target::Marks { sheet, keep } => (Some(sheet), self.marks.side(*keep)),
            Target::Eraser { sheet } => (Some(sheet), &mut self.erasing),
        };
        if let Some(sheet) = sheet {
            if let Some(area) = painting.stroke.go(touch, sheet, None)
                && let Some(mask) = mask
            {
                Arc::make_mut(mask).take_from(sheet, area);
                cx.notify();
            }
            return;
        }
        let frame = document.frame;
        let selection = document.selection.clone();
        let pyramid = document.stack_mut().pyramid_mut();
        let pixels = Arc::make_mut(pyramid.full_mut());
        if let Some(area) = painting.stroke.go(touch, pixels, selection.as_deref()) {
            pyramid.refresh(area);
            document.tiles.forget(frame, area, window);
            cx.notify();
        }
    }

    pub(super) fn end_stroke(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(painting) = self.stroke.take() else {
            return;
        };
        let source = match painting.target {
            Target::Marks { .. } => {
                return self.end_marks(painting.from, painting.moved, window, cx);
            }
            Target::Eraser { .. } => {
                return self.end_eraser(painting.from, painting.moved, window, cx);
            }
            Target::Selection { before, .. } => {
                if let Some(document) = self.document_mut() {
                    let change = Change::Nothing;
                    document.history.push("Quick mask", change, Some(before));
                }
                return self.picture_changed(Redraw::Selection, window, cx);
            }
            Target::Layer(source) => source,
        };
        let Some(document) = self.document_mut() else {
            return;
        };
        let Some((area, before)) = painting.stroke.finish() else {
            // It went beside the picture, so text is still text.
            return document.stack_mut().set_source(source);
        };
        let frame = document.frame;
        let change = Change::patch(frame, document.stack(), area, before, source);
        document.history.push(painting.label, change, None);
        self.picture_changed(Redraw::Area(frame, area), window, cx);
    }

    // Fills

    /// Lay a drawn part over the picture as one step.
    fn put(
        &mut self,
        label: &'static str,
        drawn: Option<(Area, RgbaImage)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((area, pixels)) = drawn {
            self.patch(label, area, &pixels, window, cx);
        }
    }

    /// The Fill tool at a picture point (spec PT-04).
    pub(super) fn fill_at(&mut self, at: (f64, f64), window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_touch(cx) {
            return;
        }
        let (Some(seed), Some(document)) = (self.pixel_at(at), self.document()) else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let selection = document.selection.clone();
        let area = self.values.index("fill.area");
        let tolerance = self.values.number("fill.tolerance") as u8;
        let opacity = self.values.number("fill.opacity") / 100.;
        let paint = Paint::Colour(self.inks().0);
        let (width, height) = pixels.dimensions();
        self.work_on(
            "Fill",
            window,
            cx,
            move |_| {
                let like = match area {
                    0 => Mask::similar(&pixels, seed, tolerance, true),
                    1 => Mask::similar(&pixels, seed, tolerance, false),
                    _ => Mask::all(width, height),
                };
                let mask = match &selection {
                    Some(chosen) => like.combined(crate::engine::mask::Combine::Intersect, chosen),
                    None => like,
                };
                Ok(fill::fill(&pixels, &mask, opacity, |_, _| paint))
            },
            |this, drawn, window, cx| this.put("Fill", drawn, window, cx),
        );
    }

    /// Fill, Stroke and Pattern inside the selection (spec SL-07).
    pub(super) fn fill_selection(
        &mut self,
        cmd: Cmd,
        pattern: Option<RgbaImage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mask) = self.selection().cloned() else {
            self.say("Select something first", cx);
            return;
        };
        if !self.may_touch(cx) {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let colour = self.inks().0;
        let width = self.values.number("selection.edge");
        let label = cmd.label().trim_end_matches("...");
        self.work_on(
            label,
            window,
            cx,
            move |_| {
                let mask = if cmd == Cmd::StrokeSelection {
                    mask.bordered(width)
                } else {
                    mask.as_ref().clone()
                };
                Ok(fill::fill(&pixels, &mask, 1., |x, y| {
                    Paint::Colour(match &pattern {
                        Some(tile) => *tile.get_pixel(x % tile.width(), y % tile.height()),
                        None => colour,
                    })
                }))
            },
            move |this, drawn, window, cx| this.put(label, drawn, window, cx),
        );
    }

    fn fill_gradient(
        &mut self,
        from: (f64, f64),
        to: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.may_touch(cx) {
            return;
        }
        let gradient = self.gradient(from, to);
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let selection = document.selection.clone();
        let opacity = self.values.number("gradient.opacity") / 100.;
        self.work_on(
            "Gradient",
            window,
            cx,
            move |_| {
                let (width, height) = pixels.dimensions();
                let mask = selection.unwrap_or_else(|| Arc::new(Mask::all(width, height)));
                Ok(fill::fill(&pixels, &mask, opacity, |x, y| {
                    Paint::Colour(gradient.at(f64::from(x) + 0.5, f64::from(y) + 0.5))
                }))
            },
            |this, drawn, window, cx| this.put("Gradient", drawn, window, cx),
        );
    }

    fn gradient(&self, from: (f64, f64), to: (f64, f64)) -> Gradient {
        Gradient {
            shape: [
                fill::Shape::Linear,
                fill::Shape::Radial,
                fill::Shape::Conical,
            ][self.values.index("gradient.kind")],
            past: [Past::Hold, Past::Repeat, Past::Mirror][self.values.index("gradient.repeat")],
            from,
            to,
            colours: self.inks(),
        }
    }

    // Shapes and gradients drawn from one point to another

    pub(super) fn shape(&self, from: (f64, f64), to: (f64, f64)) -> Shape {
        let paint = self.values.index("shape.paint");
        Shape {
            kind: shapes::Kind::ALL[self.values.index("shape.kind")],
            from,
            to,
            // With both, the outline takes the foreground and the inside the
            // background, as paint programs do.
            outline: (paint != 1).then_some(self.inks().0),
            fill: match paint {
                0 => None,
                1 => Some(self.inks().0),
                _ => Some(self.inks().1),
            },
            thickness: f64::from(self.values.number("shape.thickness")),
            corner: f64::from(self.values.number("shape.corner")),
            sides: self.values.number("shape.sides") as u32,
        }
    }

    /// The far end of a drawn line or shape; Shift makes a square, or turns a
    /// line to the nearest eighth.
    pub(super) fn held_end(&self, from: (f64, f64), to: (f64, f64), shift: bool) -> (f64, f64) {
        if !shift {
            return to;
        }
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let line = self.tool == ToolId::Gradient || self.values.index("shape.kind") < 2;
        if line {
            let eighth = std::f64::consts::FRAC_PI_4;
            let turn = (dy.atan2(dx) / eighth).round() * eighth;
            let length = dx.hypot(dy);
            (from.0 + length * turn.cos(), from.1 + length * turn.sin())
        } else {
            let side = dx.abs().min(dy.abs());
            (from.0 + side * dx.signum(), from.1 + side * dy.signum())
        }
    }

    pub(super) fn end_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, to)) = self.line.take() else {
            return;
        };
        if (to.0 - from.0).hypot(to.1 - from.1) < 1. {
            return;
        }
        if self.tool == ToolId::Gradient {
            self.fill_gradient(from, to, window, cx);
            return;
        }
        if self.tool == ToolId::Warp {
            self.level_line(from, to);
            return;
        }
        let shape = self.shape(from, to);
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let selection = document.selection.clone();
        if document.takes_layers() {
            let at = document.stack().active() + 1;
            let size = document.stack().size();
            let name = SHAPES[self.values.index("shape.kind")];
            let draw = move |_: &Job| {
                Ok(shape.draw(size).map(|(area, mut drawn)| {
                    if let Some(mask) = &selection {
                        keep_selected(&mut drawn, area, mask);
                    }
                    let corner = (i64::from(area.x), i64::from(area.y));
                    Layer::of_piece(Look::named(name), size, corner, &drawn)
                }))
            };
            return self.work_on("Shape", window, cx, draw, move |this, layer, window, cx| {
                if let Some(layer) = layer {
                    this.add_layer("Shape", at, layer, window, cx);
                }
            });
        }
        self.work_on(
            "Shape",
            window,
            cx,
            move |_| {
                Ok(shape.draw(pixels.dimensions()).and_then(|(area, drawn)| {
                    let corner = (i64::from(area.x), i64::from(area.y));
                    fill::lay_over(&pixels, &drawn, corner, 1., selection.as_deref())
                }))
            },
            |this, drawn, window, cx| this.put("Shape", drawn, window, cx),
        );
    }

    // Text

    fn text(&self, cx: &App) -> Text {
        let font = match self.values.index("text.font") {
            0 => "sans-serif".to_string(),
            1 => "serif".to_string(),
            2 => "monospace".to_string(),
            _ => self.font.clone(),
        };
        let mut colour = self.inks().0;
        colour.0[3] = (self.values.number("text.opacity") * 2.55).round() as u8;
        Text {
            words: self.field_text("text.words", cx),
            font,
            size: f64::from(self.values.number("text.size")),
            colour,
            smooth: self.values.on("text.smooth"),
            angle: 0.,
        }
    }

    /// Put the typed words on the picture, not fixed yet. Without any, the ones
    /// typed next appear there. A click on text of a layer takes that up again.
    pub(super) fn place_text(
        &mut self,
        at: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lifted.as_ref().is_some_and(|l| l.floating.holds(at)) {
            self.drag = Some(Drag::Lifted(at));
            return;
        }
        self.settle_lifted(window, cx);
        if self.is_busy(cx) {
            return;
        }
        self.stop_playing();
        if self.take_up_text(at, window, cx) {
            return;
        }
        self.text_at = Some(at);
        self.refresh_text(cx);
        if self.lifted.is_none() {
            self.panel_open = true;
            self.info = false;
            let field = self.field("text.words", "", window, cx);
            field.update(cx, |field, cx| field.focus(window, cx));
            // The press would give the keys back to the picture.
            window.prevent_default();
            self.say("Type the text: it appears where you clicked", cx);
        }
    }

    /// The topmost text under a click: its layer becomes the active one and
    /// its words go back into the sub-panel.
    fn take_up_text(
        &mut self,
        at: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(document) = self.document() else {
            return false;
        };
        let layers = document.stack().layers().iter().enumerate().rev();
        let found = layers
            .filter(|(_, layer)| layer.look.visible)
            .find_map(|(index, layer)| {
                let words = layer.source.as_ref()?.words()?.clone();
                let (corner, pixels) = words.text.draw(words.at)?;
                let corner = (corner.0 as f64, corner.1 as f64);
                let floating = Floating::at_corner(pixels, corner);
                floating.holds(at).then_some((index, words, floating))
            });
        let Some((index, words, floating)) = found else {
            return false;
        };
        self.choose_layer(index, window, cx);
        self.show_words(&words, window, cx);
        self.lifted = Some(Lifted {
            from: Some(floating.clone()),
            floating,
            seat: Seat::Instead,
            label: "Text",
            hole: None,
            text: Some(words),
        });
        self.drag = Some(Drag::Lifted(at));
        cx.notify();
        true
    }

    /// Set the sub-panel as it was when these words were written.
    fn show_words(&mut self, words: &Words, window: &mut Window, cx: &mut Context<Self>) {
        let Text {
            words,
            font,
            size,
            colour,
            smooth,
            ..
        } = &words.text;
        let place = ["sans-serif", "serif", "monospace"]
            .iter()
            .position(|generic| generic == font);
        if place.is_none() {
            self.font = font.clone();
        }
        let opacity = (f32::from(colour.0[3]) / 2.55).round();
        let shown = self
            .profile()
            .map_or(*colour, |profile| profile.shown(*colour));
        self.foreground = Rgba([shown.0[0], shown.0[1], shown.0[2], 255]);
        for (id, value) in [
            ("text.font", Value::Index(place.unwrap_or(3))),
            ("text.size", Value::Number(*size as f32)),
            ("text.opacity", Value::Number(opacity)),
            ("text.smooth", Value::On(*smooth)),
        ] {
            self.values.set(id, value);
        }
        self.fill_field("text.words", words.clone(), window, cx);
        self.refresh_hex(window, cx);
    }

    /// The words or their look changed: draw the text not fixed yet again, or
    /// for the first time where the picture was clicked.
    pub(super) fn refresh_text(&mut self, cx: &mut Context<Self>) {
        let place = |lifted: &Lifted| lifted.text.as_ref().map(|words| words.at);
        let clicked = self
            .text_at
            .filter(|_| self.lifted.is_none() && self.tool == ToolId::Text && self.work.is_none());
        let Some(at) = self.lifted.as_ref().and_then(place).or(clicked) else {
            return;
        };
        let Some(layered) = self.document().map(super::Document::takes_layers) else {
            return;
        };
        let text = self.text(cx);
        // The words come to lie on the frame on the screen.
        self.stop_playing();
        match (text.draw(at), &mut self.lifted) {
            (Some((corner, pixels)), lifted) => {
                let floating = Floating::at_corner(pixels, (corner.0 as f64, corner.1 as f64));
                let lifted = lifted.get_or_insert_with(|| Lifted {
                    floating: floating.clone(),
                    seat: if layered { Seat::Above } else { Seat::With },
                    label: "Text",
                    hole: None,
                    from: None,
                    text: None,
                });
                lifted.floating = floating;
                lifted.text = Some(Words { text, at });
                self.text_at = None;
            }
            // All of a new text was deleted: what is typed next goes there.
            (None, Some(lifted)) if lifted.from.is_none() => {
                self.lifted = None;
                self.text_at = Some(at);
            }
            (None, _) => {}
        }
        cx.notify();
    }

    // Lifted pixels

    /// Take the selected pixels off the active layer, or all it has.
    pub(super) fn lift_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lifted.is_some() || self.is_busy(cx) || !self.may_touch(cx) {
            return;
        }
        let Some(document) = self.document_mut() else {
            return;
        };
        let frame = document.frame;
        let selection = document.selection.clone();
        // All of the layer goes on from what it was drawn from.
        if selection.is_none()
            && let Some(original) = document.stack().layer().original()
        {
            let floating = Floating::of(original);
            return self.take_off(floating, None, cx);
        }
        let pixels = document.stack().pixels().clone();
        let Some((area, content)) = lift(&pixels, selection.as_deref()) else {
            self.say("This layer is empty: there is nothing to move", cx);
            return;
        };
        let hole = selection.map(|mask| {
            let hole = fill::crop(&pixels, area);
            let source = document.stack().layer().source.clone();
            let cleared = fill::fill(&pixels, &mask, 1., |_, _| Paint::Clear);
            drop(pixels);
            if let Some((area, cleared)) = cleared {
                document.stack_mut().write(area, &cleared);
                document.tiles.forget(frame, area, window);
            }
            (area, hole, source)
        });
        let floating = Floating::at_corner(content, (f64::from(area.x), f64::from(area.y)));
        self.take_off(floating, hole, cx);
    }

    fn take_off(
        &mut self,
        floating: Floating,
        hole: Option<(Area, RgbaImage, Option<Source>)>,
        cx: &mut Context<Self>,
    ) {
        self.stop_playing();
        self.lifted = Some(Lifted {
            from: Some(floating.clone()),
            floating,
            seat: if hole.is_some() {
                Seat::With
            } else {
                Seat::Instead
            },
            label: "Move",
            hole,
            text: None,
        });
        cx.notify();
    }

    /// The Move tool's scale or angle was set: it goes to what is lifted, or to
    /// what the tool lifts for it.
    pub(super) fn apply_move_value(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = f64::from(self.values.number(id));
        self.lift_content(window, cx);
        if let Some(lifted) = self.lifted.as_mut().filter(|l| l.text.is_none()) {
            match id {
                "move.scale" => lifted.floating.scale = value / 100.,
                _ => lifted.floating.angle = value,
            }
        }
    }

    /// The scale and the angle of what the Move tool works on.
    fn lie(&self) -> (f64, f64) {
        if let Some(Lifted { floating, .. }) = &self.lifted {
            return (floating.scale, floating.angle);
        }
        self.document()
            .filter(|document| document.selection.is_none())
            .and_then(|document| document.stack().layer().original())
            .map_or((1., 0.), |original| (original.scale, original.angle))
    }

    /// The sliders of the Move tool stand where the layer is.
    pub(super) fn show_move_values(&mut self) {
        if self.values.index("move.what") == 0 {
            let (scale, angle) = self.lie();
            let percent = Value::Number((scale * 100.) as f32);
            self.values.set("move.scale", percent);
            self.values.set("move.angle", Value::Number(angle as f32));
        }
    }

    /// The Reset button of the Move tool: as large as it was first, and not
    /// turned.
    pub(super) fn reset_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lie() != (1., 0.) {
            self.lift_content(window, cx);
        }
        if let Some(lifted) = &mut self.lifted {
            (lifted.floating.scale, lifted.floating.angle) = (1., 0.);
        }
    }

    pub(super) fn move_lifted(&mut self, by: (f64, f64)) {
        if let Some(lifted) = &mut self.lifted {
            lifted.floating.centre.0 += by.0;
            lifted.floating.centre.1 += by.1;
            if let Some(words) = &mut lifted.text {
                words.at.0 += by.0;
                words.at.1 += by.1;
            }
        }
    }

    /// Draw the lifted pixels into the picture where they are now. Lifting and
    /// settling are one step of the history.
    pub(super) fn settle_lifted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lifted) = self.lifted.take() else {
            return;
        };
        for id in ["move.scale", "move.angle"] {
            self.values.reset(id);
        }
        let Some(document) = self.document_mut() else {
            return;
        };
        let floating = &lifted.floating;
        let same = match &lifted.text {
            Some(words) => {
                let source = document.stack().layer().source.as_ref();
                source.and_then(Source::words) == Some(words)
            }
            None => lifted.from.as_ref() == Some(floating),
        };
        if same && lifted.seat != Seat::Above {
            self.lifted = Some(lifted);
            return self.return_lifted(window, cx);
        }
        let frame = document.frame;
        let stack = document.stack_mut();
        let size = stack.size();
        let (corner, drawn) = floating.settled(Method::Bicubic, size);
        if lifted.seat == Seat::Above {
            if floating.area(size).is_none() {
                // Dropped beside the picture.
                return cx.notify();
            }
            let name = match &lifted.text {
                Some(words) => name_of(&words.text.words),
                None => "Pasted".to_string(),
            };
            let mut layer = Layer::of_piece(Look::named(name), size, corner, &drawn);
            layer.source = match lifted.text {
                Some(words) => Some(Source::Words(words)),
                None => Source::of(floating, size),
            };
            let at = stack.active() + 1;
            return self.add_layer(lifted.label, at, layer, window, cx);
        }
        let pixels = stack.pixels().clone();
        let laid = match lifted.seat {
            Seat::With => fill::lay_over(&pixels, &drawn, corner, 1., None),
            // The layer has nothing else: its old place is cleared as well.
            _ => {
                let areas = [content(&pixels), floating.area(size)];
                let all = areas.into_iter().flatten().reduce(Area::union);
                all.map(|area| {
                    let mut all = RgbaImage::new(area.width, area.height);
                    let place = (corner.0 - i64::from(area.x), corner.1 - i64::from(area.y));
                    image::imageops::replace(&mut all, &drawn, place.0, place.1);
                    (area, all)
                })
            }
        };
        drop(pixels);
        let hole = lifted.hole.as_ref().map(|(area, ..)| *area);
        let areas = [laid.as_ref().map(|(area, _)| *area), hole];
        let Some(changed) = areas.into_iter().flatten().reduce(Area::union) else {
            return cx.notify();
        };
        let mut before = stack.pyramid().copy(changed);
        let mut source = stack.layer().source.clone();
        if let Some((hole, pixels, whole)) = lifted.hole {
            let place = (hole.x - changed.x, hole.y - changed.y);
            image::imageops::replace(&mut before, &pixels, i64::from(place.0), i64::from(place.1));
            source = whole;
        }
        if let Some((area, pixels)) = &laid {
            stack.write(*area, pixels);
        }
        // Text only moved can still be typed in.
        let shifted = || {
            let from = lifted.from.filter(|_| floating.is_only_moved())?.centre;
            let words = source.as_ref()?.words()?.clone();
            let by = (floating.centre.0 - from.0, floating.centre.1 - from.1);
            Some(Words {
                at: (words.at.0 + by.0, words.at.1 + by.1),
                ..words
            })
        };
        stack.set_source(match lifted.seat {
            Seat::Instead => match lifted.text.or_else(shifted) {
                Some(words) => Some(Source::Words(words)),
                None => Source::of(floating, size),
            },
            _ => None,
        });
        let change = Change::patch(frame, stack, changed, before, source);
        // The selection goes with the pixels it belonged to.
        let selection = document.selection.take_if(|_| hole.is_some());
        let selection = selection.is_some().then_some(selection);
        document.history.push(lifted.label, change, selection);
        self.picture_changed(Redraw::Area(frame, changed), window, cx);
    }

    /// Lifted pixels come to lie on a guide or an edge near them.
    pub(super) fn settle_on_lines(&mut self) {
        let Some(edges) = self.lifted.as_ref().map(|lifted| lifted.floating.edges()) else {
            return;
        };
        let pull = self.pull_of_box(edges);
        self.move_lifted(pull);
        if let Some(Drag::Lifted(at)) = &mut self.drag {
            // The hand stays where it is against the pixels, so going on
            // pulls them off the line again.
            *at = (at.0 + pull.0, at.1 + pull.1);
        }
    }

    /// Escape: what was lifted goes back where it came from.
    pub(super) fn return_lifted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lifted) = self.lifted.take() else {
            return;
        };
        for id in ["move.scale", "move.angle"] {
            self.values.reset(id);
        }
        if let (Some((area, pixels, source)), Some(document)) = (lifted.hole, self.document_mut()) {
            document.stack_mut().write(area, &pixels);
            document.stack_mut().set_source(source);
            document.tiles.forget(document.frame, area, window);
        }
        cx.notify();
    }

    /// Move the frame of the selection without its content.
    pub(super) fn move_frame(
        &mut self,
        by: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = f64::from(self.values.number("move.scale")) / 100.;
        let angle = f64::from(self.values.number("move.angle"));
        let Some(mask) = self.selection() else {
            self.say("Select something first", cx);
            return;
        };
        let moved = mask.moved(by, scale, angle);
        for id in ["move.scale", "move.angle"] {
            self.values.reset(id);
        }
        self.select("Move the frame", Some(moved), window, cx);
    }

    // The clipboard (spec SL-10)

    /// The two colours as the open picture keeps them.
    pub(super) fn inks(&self) -> (Rgba<u8>, Rgba<u8>) {
        let (first, second) = (self.foreground, self.background);
        match self.profile() {
            Some(profile) => (profile.kept(first), profile.kept(second)),
            None => (first, second),
        }
    }

    /// What is in the viewer's crop frame, as a selection.
    fn framed(&self) -> Option<Arc<Mask>> {
        let frame = self.crop.filter(|_| !self.editor)?;
        let size = self.picture_size()?;
        let (x, y, width, height) = frame.pixels(size);
        let edges = [x, y, x + width, y + height].map(f64::from);
        let mask = Mask::rectangle(size, edges.into());
        Some(Arc::new(mask))
    }

    /// The editor copies from the active layer, the viewer what is seen.
    pub(super) fn copy(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_lifted(window, cx);
        if cut && !self.may_touch(cx) {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        let stack = document.stack().clone();
        let seen = !self.editor && !cut;
        let selection = self.framed().or_else(|| document.selection.clone());
        let profile = self.profile().cloned();
        let label = if cut { "Cut" } else { "Copy" };
        let make = move |_: &Job| {
            let pixels = if seen {
                stack.flat()
            } else {
                stack.pixels().clone()
            };
            let Some((_, mut content)) = lift(&pixels, selection.as_deref()) else {
                return Ok(None);
            };
            if let Some(profile) = profile {
                profile.show(&mut content);
            }
            let mut png = Cursor::new(Vec::new());
            if let Err(e) = content.write_to(&mut png, image::ImageFormat::Png) {
                log::error!("cannot copy: {e}");
                return Ok(None);
            }
            let (width, height) = pixels.dimensions();
            let mask = selection.unwrap_or_else(|| Arc::new(Mask::all(width, height)));
            let hole = cut
                .then(|| fill::fill(&pixels, &mask, 1., |_, _| Paint::Clear))
                .flatten();
            Ok(Some((png.into_inner(), hole)))
        };
        self.work_on(label, window, cx, make, move |this, made, window, cx| {
            let Some((png, hole)) = made else {
                this.say("There is nothing to copy", cx);
                return;
            };
            let picture = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, png);
            cx.write_to_clipboard(ClipboardItem::new_image(&picture));
            if hole.is_some() {
                this.put("Cut", hole, window, cx);
            } else {
                this.say("Copied", cx);
            }
        });
    }

    pub(super) fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Put down while work runs, the pasted layer would become the active one
        // and take what that work writes.
        if self.is_busy(cx) {
            return;
        }
        self.settle_lifted(window, cx);
        let Some(layered) = self.document().map(super::Document::takes_layers) else {
            return;
        };
        let picture = cx.read_from_clipboard().and_then(|item| {
            item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::Image(picture) => Some(picture.bytes().to_vec()),
                _ => None,
            })
        });
        let Some(bytes) = picture else {
            self.say("There is no picture in the clipboard", cx);
            return;
        };
        let pixels = match image::load_from_memory(&bytes) {
            Ok(pixels) => {
                let mut pixels = pixels.into_rgba8();
                let icc = Details::read(&bytes).icc;
                if let Some(profile) = icc.and_then(|icc| Profile::new(&icc)) {
                    profile.show(&mut pixels);
                }
                self.keep_colours(&mut pixels);
                pixels
            }
            Err(e) => {
                log::warn!("cannot read the clipboard: {e}");
                self.say("The picture in the clipboard can't be read", cx);
                return;
            }
        };
        // In the middle of what is seen, on whole pixels.
        let (x, y) = self.viewport.to_picture(self.view_middle());
        let (width, height) = pixels.dimensions();
        let corner = (
            (x - f64::from(width) / 2.).round(),
            (y - f64::from(height) / 2.).round(),
        );
        self.editor = true;
        self.info = false;
        self.tool = ToolId::Move;
        self.panel_open = true;
        self.values.set("move.what", Value::Index(0));
        self.prepare_crop();
        self.stop_playing();
        self.lifted = Some(Lifted {
            floating: Floating::at_corner(pixels, corner),
            seat: if layered { Seat::Above } else { Seat::With },
            label: "Paste",
            hole: None,
            from: None,
            text: None,
        });
        cx.notify();
    }
}
