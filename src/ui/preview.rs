//! The live preview of a sub-panel's settings (spec AD-21, CQ-03): the part of
//! the picture on the screen, changed at the size it is seen, off the main
//! thread. While a slider moves only the newest settings are worked on.

use super::Workbench;
use super::canvas::bgra_image;
use super::tools::ToolId;
use super::values::{Value, Values};
use crate::engine::Area;
use crate::engine::filter::{Blur, Detail, Recovery};
use crate::engine::float::keep_selected;
use crate::engine::job::Job;
use crate::engine::layers::{Guest, Layer, Look, Stack};
use crate::engine::mask::Mask;
use crate::engine::recipe::{Mark, Overlay, Recipe, Turn};
use crate::engine::sample::Method;
use crate::engine::shapes::Text;
use crate::engine::tone::{Auto, Effect, Effects, Levels, Light, Place, Tables, auto, table};
use crate::engine::warp::Corners;
use crate::engine::{fill, warp};
use crate::picture::colour::Profile;
use crate::picture::edit::Edit;
use crate::picture::tiles::repeated;
use gpui_kit::*;
use image::{Rgba, RgbaImage};
use std::sync::Arc;

/// What a preview is made of. The same again needs no new work.
#[derive(Clone)]
struct Order {
    recipe: Recipe,
    /// The picture it is made from: its active layer changes.
    stack: Stack,
    selection: Option<Arc<Mask>>,
    level: usize,
    /// The part of the level's picture to change, with the surroundings a
    /// blur reaches for, and the part of it to show.
    part: Area,
    seen: Area,
    /// Enlarged pixels stay squares: each is repeated this often.
    repeat: u32,
    profile: Option<Arc<Profile>>,
}

impl Order {
    fn is_same(&self, other: &Order) -> bool {
        let selection = match (&self.selection, &other.selection) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        selection
            && self.stack.is_same(&other.stack)
            && self.level == other.level
            && self.part == other.part
            && self.repeat == other.repeat
            && self.recipe == other.recipe
    }

    /// Whether a preview made for `other` is still worth finishing: only the
    /// settings or the place have moved on since.
    fn is_akin(&self, other: &Order) -> bool {
        self.stack.is_same(&other.stack)
            && std::mem::discriminant(&self.recipe) == std::mem::discriminant(&other.recipe)
    }
}

const LEVELS: [&str; 5] = [
    "levels.black",
    "levels.middle",
    "levels.white",
    "levels.low",
    "levels.high",
];
const BALANCE: [&str; 3] = ["balance.red", "balance.green", "balance.blue"];

#[derive(Default)]
pub(crate) struct Preview {
    /// What is being worked on.
    running: Option<(Order, Job)>,
    shown: Option<(Order, Made)>,
}

/// A finished preview.
struct Made {
    image: Arc<RenderImage>,
    /// Left, top, right and bottom on the picture.
    edges: (f64, f64, f64, f64),
}

/// A preview of the whole picture is made from a copy no larger than this.
const MOST_PIXELS: u64 = 6_000_000;

/// Pixels around the part in view that a filter may reach for, at least; a
/// wider blur takes as many as it reaches.
const MARGIN: f64 = 48.;

impl Preview {
    pub fn clear(&mut self, window: &mut Window) {
        if let Some((_, job)) = self.running.take() {
            job.cancel();
        }
        if let Some((_, made)) = self.shown.take() {
            let _ = window.drop_image(made.image);
        }
    }

    /// Whether the preview takes the place of the picture instead of lying
    /// over a part of it.
    pub fn replaces_picture(&self) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|(order, _)| !order.recipe.is_local())
    }

    /// The preview's place, left, top, right and bottom on the picture.
    pub fn edges(&self) -> Option<(f64, f64, f64, f64)> {
        self.shown.as_ref().map(|(_, made)| made.edges)
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let Some((_, made)) = &self.shown else {
            return;
        };
        let image = made.image.clone();
        if let Err(e) = window.paint_image(bounds, bounds, Edge::default(), image, 0, false) {
            log::warn!("cannot draw the preview: {e}");
        }
    }
}

type Edge = gpui_kit::Corners<Pixels>;

impl Workbench {
    /// What the active tool's settings would do; `None` when they change
    /// nothing or the tool has none.
    pub(super) fn recipe(&self, cx: &App) -> Option<Recipe> {
        if !self.editor {
            return None;
        }
        let number = |id| self.values.number(id);
        let part = |id| self.values.number(id) / 100.;
        Some(match self.tool {
            ToolId::Light => {
                let light = Light {
                    brightness: number("light.brightness"),
                    contrast: number("light.contrast"),
                    exposure: number("light.exposure"),
                    gamma: number("light.gamma"),
                    temperature: number("colour.temperature"),
                    tint: number("colour.tint"),
                    range: self.values.index("colour.range"),
                    hue: number("colour.hue"),
                    saturation: number("colour.saturation"),
                    lightness: number("colour.lightness"),
                    balance: self.balance,
                };
                let recovery = Recovery {
                    shadows: part("light.shadows"),
                    highlights: part("light.highlights"),
                    local: part("light.local"),
                };
                let plain = Light {
                    range: light.range,
                    ..Light::default()
                };
                if light == plain && recovery.is_nothing() {
                    return None;
                }
                Recipe::Light(light, recovery)
            }
            ToolId::Levels => {
                let [all, red, green, blue] = self.levels;
                let tables = Tables::levels(all, [red, green, blue]);
                if tables == Tables::same() {
                    return None;
                }
                Recipe::Tables(Box::new(tables))
            }
            ToolId::Curves => {
                let line = |index: usize| {
                    let curve = &self.curves[index];
                    table(|value| curve.at(value / 255.) * 255.)
                };
                let tables = Tables::joined(line(0), [line(1), line(2), line(3)]);
                if tables == Tables::same() {
                    return None;
                }
                Recipe::Tables(Box::new(tables))
            }
            ToolId::Detail => {
                let detail = Detail {
                    sharpen: part("sharpen.amount"),
                    radius: number("sharpen.radius"),
                    threshold: number("sharpen.threshold"),
                    blur: [Blur::Gaussian, Blur::Box, Blur::Motion][self.values.index("blur.kind")],
                    blur_radius: number("blur.radius"),
                    angle: number("blur.angle"),
                    reduce: part("noise.reduce"),
                    add: part("noise.add"),
                };
                let idle = detail.sharpen == 0.
                    && detail.blur_radius == 0.
                    && detail.reduce == 0.
                    && detail.add == 0.;
                if idle {
                    return None;
                }
                Recipe::Detail(detail)
            }
            ToolId::Effects => {
                let effects = Effects {
                    effect: Effect::ALL[self.values.index("effect.kind")],
                    strength: part("effect.strength"),
                    hue: self.values.number("effect.hue"),
                    mono: self
                        .values
                        .on("mono.on")
                        .then(|| ["mono.red", "mono.green", "mono.blue"].map(part)),
                    vignette: part("vignette.strength"),
                    radius: part("vignette.radius"),
                };
                let idle = effects.effect == Effect::Nothing
                    && effects.mono.is_none()
                    && effects.vignette == 0.;
                if idle {
                    return None;
                }
                Recipe::Effects(effects)
            }
            ToolId::Overlay => {
                let words = self.field_text("mark.text", cx);
                let mark = if self.values.index("mark.kind") == 1 {
                    self.mark_picture.clone().map(Mark::Picture)
                } else {
                    (!words.trim().is_empty()).then(|| {
                        Mark::Text(Text {
                            words,
                            font: "sans-serif".to_string(),
                            size: 100.,
                            colour: self.inks().0,
                            smooth: true,
                            angle: 0.,
                        })
                    })
                };
                let place = self.values.index("mark.place");
                let overlay = Overlay {
                    mark,
                    anchor: ((place % 3) as i8 - 1, (place / 3) as i8 - 1),
                    tiled: self.values.on("mark.tile"),
                    size: f64::from(part("mark.size")),
                    opacity: part("mark.opacity"),
                    angle: f64::from(number("mark.angle")),
                    frame: number("frame.width"),
                    colour: self.inks().0,
                    around: self.values.index("frame.place") == 0,
                };
                if overlay.mark.is_none() && overlay.frame == 0. {
                    return None;
                }
                Recipe::Overlay(overlay)
            }
            // With corners set by hand the picture stays as it is under them.
            ToolId::Warp if self.quad.is_none() => {
                let turn = Turn {
                    degrees: f64::from(number("warp.angle")),
                    lens: number("warp.lens"),
                    method: self.warp_method(),
                    corners: self.warp_corners(),
                };
                if turn.degrees == 0. && turn.lens == 0. {
                    return None;
                }
                Recipe::Turn(turn)
            }
            _ => return None,
        })
    }

    pub(super) fn warp_method(&self) -> Method {
        Method::ALL[self.values.index("warp.resampler")]
    }

    pub(super) fn warp_corners(&self) -> Corners {
        match self.values.index("warp.fill") {
            0 => Corners::Fill(Rgba([0; 4])),
            1 => Corners::Fill(self.inks().1),
            _ => Corners::CutOff,
        }
    }

    /// What the preview should show now.
    fn order(&self, cx: &App) -> Option<Order> {
        if self.compare.is_some() || (self.tool == ToolId::Overlay && !self.overlay_tried) {
            return None;
        }
        let recipe = self.recipe(cx)?;
        let document = self.document()?;
        let stack = document.stack();
        let pyramid = stack.pyramid();
        let detail = pyramid.detail(self.viewport.zoom());
        let full = self.settings.full_preview;
        let mut level = if full { 0 } else { detail.level };
        let mut repeat = 1;
        let size = |level: usize| pyramid.level(level).dimensions();
        let (part, seen) = if recipe.is_local() {
            repeat = detail.repeat;
            let step = f64::from(1u32 << level);
            let view = (
                f64::from(f32::from(self.canvas.size.width) * self.scale),
                f64::from(f32::from(self.canvas.size.height) * self.scale),
            );
            let (left, top) = self.viewport.to_picture((0., 0.));
            let (right, bottom) = self.viewport.to_picture(view);
            let around = |margin: f64| {
                Area::clipped(
                    (left / step - margin).floor() as i64,
                    (top / step - margin).floor() as i64,
                    (right / step + margin).ceil() as i64,
                    (bottom / step + margin).ceil() as i64,
                    size(level),
                )
            };
            let reach = f64::from(recipe.reach()) / step;
            (around(MARGIN.max(reach))?, around(0.)?)
        } else {
            let pixels = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
            while !full && pixels(size(level)) > MOST_PIXELS && level + 1 < pyramid.depth() {
                level += 1;
            }
            let (width, height) = size(level);
            let whole = Area::whole(width, height);
            (whole, whole)
        };
        Some(Order {
            recipe,
            stack: stack.clone(),
            selection: document.selection.clone(),
            level,
            part,
            seen,
            repeat,
            profile: document.picture.profile.clone(),
        })
    }

    /// Bring the preview in line with the settings, the zoom and the place.
    /// Called with every drawing of the window; mostly there is nothing to do.
    pub(super) fn refresh_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(order) = self.order(cx) else {
            if self.preview.shown.is_some() || self.preview.running.is_some() {
                self.preview.clear(window);
                cx.notify();
            }
            return;
        };
        let shown = self.preview.shown.as_ref();
        if shown.is_some_and(|(shown, _)| shown.is_same(&order)) {
            return;
        }
        if let Some((running, job)) = &self.preview.running {
            // Its end starts the newest order. While a slider moves, each
            // preview is finished: one always dropped for the next would show
            // nothing until the hand stops.
            if !running.is_akin(&order) {
                job.cancel();
            }
            return;
        }
        let job = Job::default();
        self.preview.running = Some((order.clone(), job.clone()));
        let work = cx.background_spawn(async move { make(&order, &job).map(|made| (order, made)) });
        cx.spawn_in(window, async move |this, cx| {
            let made = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.preview.running = None;
                if let Ok(made) = made {
                    if let Some((_, old)) = this.preview.shown.take() {
                        let _ = window.drop_image(old.image);
                    }
                    this.preview.shown = Some(made);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The Apply button of a tool with a preview.
    pub(super) fn apply_recipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(recipe) = self.recipe(cx) else {
            self.say("Change a setting first", cx);
            return;
        };
        let (tool, label) = (self.tool, self.tool.get().label);
        self.in_turn(label, window, cx, move |this, window, cx| {
            // Another tool may be in the hand by then, with settings of its own.
            let done = move |this: &mut Self| this.reset_settings(tool);
            this.make(label, recipe, done, window, cx);
        });
    }

    /// Change the picture by a recipe, inside the selection when the picture
    /// keeps its shape.
    fn make(
        &mut self,
        label: &'static str,
        recipe: Recipe,
        done: impl FnOnce(&mut Self) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let made = self.picture_size().map(|size| recipe.made_size(size));
        if let Some((width, height)) = made
            && !super::run::is_size_allowed(f64::from(width), f64::from(height))
        {
            return self.say(
                "The picture would grow past 200 megapixels: make it smaller or crop it first",
                cx,
            );
        }
        let layered = self.document().is_some_and(super::Document::takes_layers);
        let recipe = match recipe {
            Recipe::Overlay(overlay) if layered => {
                return self.lay_overlay(label, overlay, done, window, cx);
            }
            recipe => recipe,
        };
        let keeps_shape = recipe.keeps_shape();
        let selection = self.selection().cloned().filter(|_| keeps_shape);
        let make = move |recipe: &Recipe, pixels: &RgbaImage, job: &Job| {
            let (width, height) = pixels.dimensions();
            let changed = recipe.apply(pixels, Place::whole(width, height), job)?;
            Ok(match &selection {
                Some(mask) => {
                    fill::through(pixels, &changed, Area::whole(width, height), Some(mask))
                }
                None => changed,
            })
        };
        if keeps_shape {
            let make = move |pixels: &RgbaImage, job: &Job| make(&recipe, pixels, job);
            return self.recolour(label, window, cx, make, done);
        }
        // The corners a turned layer leaves show the layer under it.
        let over = match &recipe {
            Recipe::Turn(turn) if matches!(turn.corners, Corners::Fill(_)) => Recipe::Turn(Turn {
                corners: Corners::Fill(Rgba([0; 4])),
                ..*turn
            }),
            recipe => recipe.clone(),
        };
        let make = move |pixels: &RgbaImage, bottom: bool, job: &Job| {
            make(if bottom { &recipe } else { &over }, pixels, job)
        };
        self.remake(label, false, window, cx, |_| None, make, done);
    }

    /// A watermark or a frame becomes a layer on top of the others. A frame
    /// around the picture needs room, which all of them get.
    fn lay_overlay(
        &mut self,
        label: &'static str,
        overlay: Overlay,
        done: impl FnOnce(&mut Self) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document() else {
            return;
        };
        let stack = document.stack().clone();
        let name = if overlay.mark.is_some() {
            "Watermark"
        } else {
            "Frame"
        };
        let recipe = Recipe::Overlay(overlay.clone());
        let keeps_shape = recipe.keeps_shape();
        let selection = self.selection().cloned().filter(|_| keeps_shape);
        let make = move |job: &Job| {
            let (width, height) = stack.size();
            let clear = RgbaImage::new(width, height);
            let mut made = recipe.apply(&clear, Place::whole(width, height), job)?;
            if let Some(mask) = &selection {
                keep_selected(&mut made, Area::whole(width, height), mask);
            }
            let size = made.dimensions();
            let layer = Layer::of_piece(Look::named(name), size, (0, 0), &made);
            if keeps_shape {
                return Ok((None, layer));
            }
            let wider = Edit::Canvas {
                width: size.0,
                height: size.1,
                anchor: (0, 0),
                fill: overlay.colour,
            };
            let before = stack.size();
            let mut stack = stack.remade(
                |source| source.after(wider, before),
                |pixels, bottom| {
                    job.check()?;
                    Ok(if bottom { wider } else { wider.over() }.apply(pixels))
                },
            )?;
            let top = stack.layers().len();
            stack.splice(top, 0, vec![layer.clone()], top);
            Ok((Some(stack), layer))
        };
        self.work_on(label, window, cx, make, move |this, made, window, cx| {
            match made {
                (Some(stack), _) => this.put_frames(label, false, vec![stack], window, cx),
                (None, layer) => {
                    let top = this.document().map_or(0, |d| d.stack().layers().len());
                    this.add_layer(label, top, layer, window, cx);
                }
            }
            done(this);
        });
    }

    /// The automatic corrections (spec AD-10).
    pub(super) fn correct(
        &mut self,
        label: &'static str,
        how: Auto,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        // Counting 200 megapixels takes a while, so it is done off the window's
        // thread, as the correction itself is.
        let count = move |_: &Job| Ok(auto(&pixels, how));
        self.work_on(label, window, cx, count, move |this, tables, window, cx| {
            if tables == Tables::same() {
                let why = this.thin_layer();
                this.say(
                    why.unwrap_or_else(|| format!("{label}: nothing to correct")),
                    cx,
                );
                return;
            }
            this.make(label, Recipe::Tables(Box::new(tables)), |_| {}, window, cx);
        });
    }

    /// Put every setting of the active tool back to its start.
    pub(super) fn reset_tool(&mut self) {
        self.overlay_tried = false;
        self.reset_settings(self.tool);
    }

    /// The same for any tool. A watermark's settings stay, to be used on the
    /// next picture; only its preview goes.
    fn reset_settings(&mut self, tool: ToolId) {
        if tool == ToolId::Overlay {
            self.overlay_tried = false;
            return;
        }
        self.values.reset_all(tool.get().sections);
        match tool {
            ToolId::Curves => self.curves = Default::default(),
            ToolId::Levels => self.levels = Default::default(),
            ToolId::Light => self.balance = Default::default(),
            ToolId::Warp => {
                self.quad = None;
                self.horizon = false;
            }
            _ => {}
        }
    }

    // Perspective

    /// Make what lies between the four corners the whole picture.
    pub(super) fn apply_quad(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quad) = self.quad else {
            return;
        };
        if !warp::is_convex(quad) {
            self.say("The four corners must not cross", cx);
            return;
        }
        let method = self.warp_method();
        let under = match self.warp_corners() {
            Corners::Fill(colour) => colour,
            Corners::CutOff => Rgba([0; 4]),
        };
        let size = warp::straightened_size(quad);
        if !super::run::is_size_allowed(f64::from(size.0), f64::from(size.1)) {
            self.say(
                "The corners make a picture larger than 200 megapixels: bring them closer together",
                cx,
            );
            return;
        }
        let make = move |pixels: &RgbaImage, bottom: bool, job: &Job| {
            let under = if bottom { under } else { Rgba([0; 4]) };
            warp::straighten(pixels, quad, size, method, under, job)
        };
        // Asked for while other work goes on, it waits its turn (spec UX-04).
        self.in_turn("Perspective", window, cx, move |this, window, cx| {
            let done = |this: &mut Self| this.quad = None;
            this.remake("Perspective", false, window, cx, |_| None, make, done);
        });
    }

    /// Four corners to drag, a little inside the picture's own.
    pub(super) fn set_corners(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tool != ToolId::Warp {
            self.take_tool(ToolId::Warp, window, cx);
        }
        self.horizon = false;
        let Some((width, height)) = self.picture_size() else {
            return;
        };
        if self.quad.take().is_some() {
            return;
        }
        let (width, height) = (f64::from(width), f64::from(height));
        let (x, y) = (width / 8., height / 8.);
        self.quad = Some([
            (x, y),
            (width - x, y),
            (width - x, height - y),
            (x, height - y),
        ]);
        self.say(
            "Drag the corners onto what should be a rectangle, then press Apply",
            cx,
        );
    }

    /// Find walls that lean and set the corners that make them upright.
    pub(super) fn find_walls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        let stack = document.stack().clone();
        if self.tool != ToolId::Warp {
            self.take_tool(ToolId::Warp, window, cx);
        }
        self.horizon = false;
        let find = move |_: &Job| Ok(warp::upright_quad(&stack.flat()));
        self.work_on(
            "Looking for walls",
            window,
            cx,
            find,
            |this, quad, _, cx| {
                this.quad = quad;
                this.say(
                    if quad.is_some() {
                        "The walls are found: check the corners, then press Apply"
                    } else {
                        "No clear walls here: set the four corners by hand"
                    },
                    cx,
                );
            },
        );
    }

    /// The next line drawn on the picture is what should be level.
    pub(super) fn ask_horizon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tool != ToolId::Warp {
            self.take_tool(ToolId::Warp, window, cx);
        }
        self.quad = None;
        self.horizon = true;
        self.say("Draw a line along the horizon, or along a wall", cx);
    }

    /// Turn by what makes a drawn line level, or upright when it was closer to
    /// that (spec GE-04).
    pub(super) fn level_line(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.horizon = false;
        let line = (to.1 - from.1).atan2(to.0 - from.0).to_degrees();
        let off = (line + 45.).rem_euclid(90.) - 45.;
        // The line was drawn over the picture as it was turned already.
        let turned = f64::from(self.values.number("warp.angle")) - off;
        let held = (turned.clamp(-45., 45.) * 100.).round() / 100.;
        self.values.set("warp.angle", Value::Number(held as f32));
    }

    /// The corner of the perspective frame under the pointer.
    pub(super) fn corner_at(&self, at: (f64, f64), reach: f64) -> Option<usize> {
        self.quad?
            .iter()
            .position(|corner| (corner.0 - at.0).hypot(corner.1 - at.1) <= reach)
    }

    // Values kept once for every channel or tone

    /// Levels are set for one channel at a time and the balance for one range
    /// of tones; the sliders show the chosen one.
    pub(super) fn keep_part(&mut self, id: &'static str) {
        let number = |values: &Values, id| values.number(id);
        match id {
            "levels.channel" => {
                let levels = self.levels[self.values.index(id)];
                for (id, value) in LEVELS.into_iter().zip([
                    levels.black,
                    levels.middle,
                    levels.white,
                    levels.low,
                    levels.high,
                ]) {
                    self.values.set(id, Value::Number(value));
                }
            }
            "balance.tones" => {
                let tones = self.balance[self.values.index(id)];
                for (id, value) in BALANCE.into_iter().zip(tones) {
                    self.values.set(id, Value::Number(value));
                }
            }
            _ if LEVELS.contains(&id) => {
                let [black, middle, white, low, high] = LEVELS.map(|id| number(&self.values, id));
                self.levels[self.values.index("levels.channel")] = Levels {
                    black,
                    middle,
                    white,
                    low,
                    high,
                };
            }
            _ if BALANCE.contains(&id) => {
                let tones = BALANCE.map(|id| number(&self.values, id));
                self.balance[self.values.index("balance.tones")] = tones;
            }
            _ => {}
        }
    }

    /// The watermark in the colours of the open picture.
    pub(super) fn fit_mark(&mut self) {
        self.mark_picture = self.mark_source.clone().map(|mut mark| {
            if self.profile().is_some() {
                self.keep_colours(Arc::make_mut(&mut mark));
            }
            mark
        });
    }

    /// Choose the picture of a watermark.
    pub(super) fn pick_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_picture("Watermark", window, cx, |this, picked, _, cx| {
            match picked {
                Some(pixels) => {
                    this.mark_source = Some(Arc::new(pixels));
                    this.fit_mark();
                    this.overlay_tried = true;
                }
                None if this.mark_picture.is_none() => this.values.reset("mark.kind"),
                None => {}
            }
            cx.notify();
        });
    }
}

/// Make a preview and the picture the renderer takes.
fn make(order: &Order, job: &Job) -> Result<Made, crate::engine::job::Cancelled> {
    let Order { part, level, .. } = *order;
    let step = f64::from(1u32 << level);
    let (whole_width, whole_height) = order.stack.size();
    let source = if order.recipe.is_local() {
        fill::crop(order.stack.pyramid().level(level), part)
    } else {
        // All the layers turn or get their frame together.
        order.stack.shown(level, part, None)
    };
    let place = Place {
        whole: (whole_width as f32, whole_height as f32),
        corner: (
            (f64::from(part.x) * step) as f32,
            (f64::from(part.y) * step) as f32,
        ),
        step: step as f32,
    };
    let mut made = order.recipe.apply(&source, place, job)?;
    if order.recipe.keeps_shape()
        && let Some(mask) = &order.selection
    {
        let (right, bottom) = (whole_width - 1, whole_height - 1);
        let shrunk = Mask::from_bytes(
            part.width,
            part.height,
            (0..part.height)
                .flat_map(|y| (0..part.width).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let x = ((part.x + x) << level).min(right);
                    let y = ((part.y + y) << level).min(bottom);
                    mask.at(x, y)
                })
                .collect(),
        );
        let all = Area::whole(part.width, part.height);
        made = fill::through(&source, &made, all, shrunk.as_ref());
    }
    let edges = if order.recipe.is_local() {
        let Area { x, y, .. } = order.seen;
        let inner = Area {
            x: x - part.x,
            y: y - part.y,
            ..order.seen
        };
        made = fill::crop(&made, inner);
        if !order.stack.is_plain() {
            made = order
                .stack
                .shown(level, order.seen, Some(&Guest::Pixels(&made)));
        }
        made = repeated(&made, order.repeat);
        let end = |end: u32, whole: u32| (f64::from(end) * step).min(f64::from(whole));
        (
            f64::from(x) * step,
            f64::from(y) * step,
            end(order.seen.right(), whole_width),
            end(order.seen.bottom(), whole_height),
        )
    } else {
        // A picture of another shape stands on the same middle.
        let (width, height) = made.dimensions();
        let middle = (f64::from(whole_width) / 2., f64::from(whole_height) / 2.);
        let (across, down) = (f64::from(width) * step / 2., f64::from(height) * step / 2.);
        (
            middle.0 - across,
            middle.1 - down,
            middle.0 + across,
            middle.1 + down,
        )
    };
    let image = bgra_image(made, order.profile.as_deref());
    Ok(Made { image, edges })
}
