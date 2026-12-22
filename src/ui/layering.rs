//! The layers of the open picture (spec LY): the commands that change their
//! list, and the lower part of the left panel that shows it.

use super::canvas::bgra_image;
use super::command::{Cmd, Run};
use super::controls::plain;
use super::panels::PANEL_RIGHT;
use super::queue::BUSY;
use super::theme::{hsla, palette};
use super::{Drag, Workbench};
use crate::assets::icon;
use crate::engine::blend::Blend;
use crate::engine::float::lift;
use crate::engine::history::{Change, Redraw};
use crate::engine::job::Job;
use crate::engine::layers::{Layer, Look, Stack};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::Arc;

/// A layer that covers less of the picture than this counts as almost empty.
const THIN: f64 = 0.05;

/// The field a layer's name is typed in.
pub(super) const NAME: &str = "layer.name";

pub(super) const ONE_LAYER: &str =
    "Only a still picture has layers: save this frame as a picture first";

pub(super) const HOW_TO_CHOOSE: &str = if cfg!(target_os = "macos") {
    "Select the layers to merge first: Cmd+click adds one, Shift+click all up to it"
} else {
    "Select the layers to merge first: Ctrl+click adds one, Shift+click all up to it"
};

/// In the order of [`Blend::ALL`].
const BLENDS: [&str; 16] = [
    "Normal",
    "Darken",
    "Multiply",
    "Color burn",
    "Lighten",
    "Screen",
    "Color dodge",
    "Add",
    "Overlay",
    "Soft light",
    "Hard light",
    "Difference",
    "Hue",
    "Saturation",
    "Color",
    "Luminosity",
];

const ROW: f32 = 44.;
/// Lower than this, the mode and the opacity scroll along with the rows: kept in
/// place they would leave no room for them.
const ROOMY: f32 = 262.;
const THUMBNAIL: f32 = 32.;
/// The squares behind its clear parts.
const CHECKER: f32 = 4.;

/// The layers chosen in the list besides the active one. They count only while
/// the layer they were chosen with is the active one, so whatever makes another
/// layer active ends the choice, and undo brings it back.
#[derive(Default)]
pub(crate) struct Together {
    with: u64,
    others: Vec<u64>,
}

/// How a layer looked before its opacity was taken hold of.
pub(crate) struct Before {
    layer: usize,
    look: Look,
}

/// The small pictures of the panel: each with the mark of the pixels and the
/// theme it was made from.
#[derive(Default)]
pub(crate) struct Thumbnails {
    made: HashMap<u64, ((u64, u32), Arc<RenderImage>)>,
    /// Where the rows start in the window, scrolled as they are.
    top: Pixels,
}

impl Workbench {
    // What the tools ask

    /// Whether a tool may change the active layer. Nobody sees what happens to
    /// a hidden one.
    pub(super) fn may_touch(&mut self, cx: &mut Context<Self>) -> bool {
        let visible = self.look().is_none_or(|look| look.visible);
        if !visible {
            self.say("This layer is hidden: show it first", cx);
        }
        visible
    }

    /// The same for a tool that only changes the pixels there are. When there
    /// are hardly any, the status bar says so: otherwise the tool would seem to
    /// do nothing.
    pub(super) fn may_recolour(&mut self, cx: &mut Context<Self>) -> bool {
        let may = self.may_touch(cx);
        if may && let Some(why) = self.thin_layer() {
            self.say(why, cx);
        }
        may
    }

    /// What to say when only the active layer changes and it has next to
    /// nothing to show for it, a line drawn a moment ago for one.
    pub(super) fn thin_layer(&self) -> Option<String> {
        let stack = self.document()?.stack();
        let layer = stack.layer();
        let thin = stack.layers().len() > 1 && layer.cover(stack.size()) < THIN;
        thin.then(|| {
            format!(
                "Only the layer \"{}\" changes, and it is almost empty: choose another one under Layers",
                layer.look.name
            )
        })
    }

    pub(super) fn look(&self) -> Option<&Look> {
        Some(&self.document()?.stack().layer().look)
    }

    pub(super) fn shows_layers(&self) -> bool {
        self.editor && self.settings.layers
    }

    /// Whether the command would do something to the layers there are.
    pub(super) fn fits_layers(&self, cmd: Cmd) -> bool {
        let Some(document) = self.document().filter(|d| d.takes_layers()) else {
            return false;
        };
        let stack = document.stack();
        let (active, count) = (stack.active(), stack.layers().len());
        let chosen = self.chosen_layers().len();
        match cmd {
            Cmd::DeleteLayer => chosen < count,
            Cmd::MergeAll => count > 1,
            Cmd::LayerUp => active + 1 < count,
            Cmd::LayerDown => active > 0,
            Cmd::MergeDown => active > 0 || chosen > 1,
            Cmd::MergeLayers => chosen > 1,
            _ => true,
        }
    }

    /// The layers can change now; otherwise the status bar says what is in
    /// the way. Work going on was started for the layers as they are.
    fn may_arrange(&mut self, cmd: Cmd, cx: &mut Context<Self>) -> bool {
        if self.is_busy(cx) {
            return false;
        }
        if !self.document().is_some_and(super::Document::takes_layers) {
            self.say(ONE_LAYER, cx);
            return false;
        }
        let fits = self.fits_layers(cmd);
        if !fits && cmd == Cmd::MergeLayers {
            self.say(HOW_TO_CHOOSE, cx);
        }
        fits
    }

    /// Give the active layer new pixels of the same size as one step.
    pub(super) fn replace_pixels(
        &mut self,
        label: &'static str,
        pixels: RgbaImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shows_layers = self.shows_layers();
        let Some(document) = self.document_mut() else {
            return;
        };
        let frame = document.frame;
        let stack = document.stack_mut();
        let at = stack.active();
        let before = stack.replace(pixels);
        let told = (stack.layers().len() > 1 && !shows_layers)
            .then(|| format!("{label}: the layer {} was changed", before.look.name));
        let change = Change::Layers {
            frame,
            at,
            take: 1,
            put: vec![before],
            active: at,
        };
        document.history.push(label, change, None);
        self.picture_changed(Redraw::Layers, window, cx);
        if let Some(told) = told {
            self.say(told, cx);
        }
    }

    // The list

    /// Put a layer at this place from the bottom and make it the active one.
    pub(super) fn add_layer(
        &mut self,
        label: &'static str,
        at: usize,
        layer: Layer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.arrange(label, at, 0, vec![layer], at, window, cx);
    }

    /// `take` layers from `at` up give way to `put`, as one step.
    #[expect(clippy::too_many_arguments, reason = "GPUI's two among them")]
    fn arrange(
        &mut self,
        label: &'static str,
        at: usize,
        take: usize,
        put: Vec<Layer>,
        active: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let frame = document.frame;
        let stack = document.stack_mut();
        let (was, count) = (stack.active(), put.len());
        let change = Change::Layers {
            frame,
            at,
            take: count,
            put: stack.splice(at, take, put, active),
            active: was,
        };
        document.history.push(label, change, None);
        self.picture_changed(Redraw::Layers, window, cx);
    }

    /// Make a layer the active one, and the only one chosen. Not a step of the
    /// history: nothing of the picture changes.
    pub(super) fn choose_layer(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settle_lifted(window, cx);
        self.choose_layers(index, &[index], cx);
    }

    /// Choose the layers at `all`, with `active` among them.
    pub(super) fn choose_layers(&mut self, active: usize, all: &[usize], cx: &mut Context<Self>) {
        let Some(stack) = self.document().map(super::Document::stack) else {
            return;
        };
        let other = stack.active() != active;
        if other && self.work.is_some() {
            self.say(BUSY, cx);
            return;
        }
        let id = |at: usize| stack.layers()[at].id;
        let others = all.iter().copied().filter(|at| *at != active).map(id);
        self.together = Together {
            with: id(active),
            others: others.collect(),
        };
        if other && let Some(document) = self.document_mut() {
            document.stack_mut().set_active(active);
            self.refresh_histogram(cx);
        }
        cx.notify();
    }

    /// The active layer and all chosen together with it, from the bottom up.
    pub(super) fn chosen_layers(&self) -> Vec<usize> {
        let Some(stack) = self.document().map(super::Document::stack) else {
            return Vec::new();
        };
        // Nothing happens to layers nobody sees as chosen.
        let together = self.shows_layers() && self.together.with == stack.layer().id;
        let is_chosen = |at: usize| {
            at == stack.active()
                || together && self.together.others.contains(&stack.layers()[at].id)
        };
        (0..stack.layers().len())
            .filter(|at| is_chosen(*at))
            .collect()
    }

    /// A press on a row of the list: alone it chooses the layer, with Cmd or Ctrl
    /// it adds the layer to the chosen ones or takes it out, with Shift it
    /// chooses all from the active layer to this one.
    fn press_layer(
        &mut self,
        id: u64,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The other button reaches a row while a stroke goes on.
        self.let_go(window, cx);
        self.take_name(window, cx);
        // What is lifted can become a layer of its own and move others up.
        self.settle_lifted(window, cx);
        let Some(stack) = self.document().map(super::Document::stack) else {
            return;
        };
        let active = stack.active();
        let Some(index) = stack.layers().iter().position(|layer| layer.id == id) else {
            return;
        };
        let mut chosen = self.chosen_layers();
        if event.button == MouseButton::Right {
            // The menu is for all that are chosen, when this is one of them.
            if !chosen.contains(&index) {
                chosen = vec![index];
            }
            self.choose_layers(index, &chosen, cx);
            let several = self.chosen_layers().len() > 1;
            layer_menu(several).show(event.position, window, cx);
        } else if event.modifiers.secondary(cx) {
            match chosen.iter().position(|at| *at == index) {
                Some(_) if chosen.len() == 1 => {}
                Some(place) => {
                    chosen.remove(place);
                }
                None => chosen.push(index),
            }
            let nearest = chosen.iter().min_by_key(|at| at.abs_diff(active));
            self.choose_layers(*nearest.unwrap_or(&active), &chosen, cx);
        } else if event.modifiers.shift {
            let range: Vec<usize> = (active.min(index)..=active.max(index)).collect();
            self.choose_layers(active, &range, cx);
        } else {
            self.choose_layers(index, &[index], cx);
            if event.click_count == 2 {
                // The press would take the focus from the field.
                window.prevent_default();
                self.name_layer(window, cx);
            } else {
                self.hand = event.position;
                self.drag = Some(Drag::Layer(index));
            }
        }
    }

    pub(super) fn new_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_arrange(Cmd::NewLayer, cx) {
            return;
        }
        let Some(stack) = self.document().map(super::Document::stack) else {
            return;
        };
        let at = stack.active() + 1;
        let look = Look::named(stack.free_name());
        let layer = Layer::of_piece(look, stack.size(), (0, 0), &RgbaImage::new(1, 1));
        self.add_layer("New layer", at, layer, window, cx);
    }

    /// The layer again, or what is selected of it, on a layer above.
    pub(super) fn duplicate_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_arrange(Cmd::DuplicateLayer, cx) {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        let stack = document.stack();
        let at = stack.active() + 1;
        let layer = match &document.selection {
            Some(mask) => {
                let Some((area, pixels)) = lift(stack.pixels(), Some(mask)) else {
                    return;
                };
                let corner = (i64::from(area.x), i64::from(area.y));
                Layer::of_piece(
                    Look::named(stack.free_name()),
                    stack.size(),
                    corner,
                    &pixels,
                )
            }
            None => stack.doubled(stack.active()),
        };
        self.add_layer("Duplicate layer", at, layer, window, cx);
    }

    /// Every chosen layer goes.
    pub(super) fn delete_layers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_arrange(Cmd::DeleteLayer, cx) {
            return;
        }
        let chosen = self.chosen_layers();
        let Some(stay) = self.document().map(|d| d.stack().between(&chosen)) else {
            return;
        };
        let (label, at) = match chosen.len() {
            1 => ("Delete layer", chosen[0]),
            _ => ("Delete layers", chosen[0]),
        };
        let take = chosen.len() + stay.len();
        self.arrange(label, at, take, stay, at.saturating_sub(1), window, cx);
    }

    pub(super) fn shift_layer(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = if up { Cmd::LayerUp } else { Cmd::LayerDown };
        if !self.may_arrange(cmd, cx) {
            return;
        }
        let Some(from) = self.document().map(|d| d.stack().active()) else {
            return;
        };
        self.carry_layer(from, if up { from + 1 } else { from - 1 }, window, cx);
    }

    fn carry_layer(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        document.stack_mut().carry(from, to);
        let back = Change::Order { from: to, to: from };
        document.history.push("Layer order", back, None);
        self.picture_changed(Redraw::Layers, window, cx);
    }

    /// The chosen layers become one. A single one goes into the layer under it.
    pub(super) fn merge_layers(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_arrange(cmd, cx) {
            return;
        }
        let Some(stack) = self.document().map(|d| d.stack().clone()) else {
            return;
        };
        let mut chosen = self.chosen_layers();
        let cmd = if chosen.len() > 1 {
            Cmd::MergeLayers
        } else {
            chosen.insert(0, chosen[0] - 1);
            Cmd::MergeDown
        };
        if !chosen.iter().all(|at| stack.layers()[*at].look.visible) {
            self.say("One of the layers to merge is hidden: show it first", cx);
            return;
        }
        let (label, at) = (cmd.label(), chosen[0]);
        let take = chosen[chosen.len() - 1] - at + 1;
        let merge = move |_: &Job| Ok(stack.gathered(&chosen));
        let done =
            move |this: &mut Self, (put, place), window: &mut Window, cx: &mut Context<_>| {
                this.arrange(label, at, take, put, at + place, window, cx);
            };
        self.work_on(label, window, cx, merge, done);
    }

    pub(super) fn merge_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_arrange(Cmd::MergeAll, cx) {
            return;
        }
        let Some(stack) = self.document().map(|d| d.stack().clone()) else {
            return;
        };
        let count = stack.layers().len();
        let label = Cmd::MergeAll.label();
        let merge = move |_: &Job| Ok(stack.joined());
        self.work_on(label, window, cx, merge, move |this, layer, window, cx| {
            this.arrange(label, 0, count, vec![layer], 0, window, cx);
        });
    }

    // Looks

    /// Change how a layer looks, as one step.
    fn change_look(
        &mut self,
        label: &'static str,
        layer: usize,
        change: impl FnOnce(&mut Look),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let stack = document.stack_mut();
        let mut look = stack.layers()[layer].look.clone();
        change(&mut look);
        if look == stack.layers()[layer].look {
            return;
        }
        let look = stack.swap_look(layer, look);
        let change = Change::Look { layer, look };
        document.history.push(label, change, None);
        self.picture_changed(Redraw::Layers, window, cx);
    }

    pub(super) fn set_blend(&mut self, blend: Blend, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(active) = self.arranged_layer(cx) {
            self.change_look("Blend mode", active, |look| look.blend = blend, window, cx);
        }
    }

    /// The active layer, when the picture can have more than one.
    fn arranged_layer(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        if !self.may_arrange(Cmd::NewLayer, cx) {
            return None;
        }
        self.document().map(|d| d.stack().active())
    }

    /// While the slider moves only the screen follows; the step is made when
    /// the hand lets go.
    pub(super) fn set_opacity(
        &mut self,
        opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.arranged_layer(cx) else {
            return;
        };
        let Some(document) = self.document_mut() else {
            return;
        };
        let stack = document.stack_mut();
        let look = Look {
            opacity,
            ..stack.layer().look.clone()
        };
        let before = stack.swap_look(active, look);
        document.tiles.clear(window);
        self.look_before.get_or_insert(Before {
            layer: active,
            look: before,
        });
        if self.drag != Some(Drag::Slider("layer.opacity")) {
            self.keep_opacity(window, cx);
        }
        cx.notify();
    }

    pub(super) fn keep_opacity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Before { layer, look }) = self.look_before.take() else {
            return;
        };
        let Some(document) = self.document_mut() else {
            return;
        };
        if document.stack().layers()[layer].look == look {
            return;
        }
        let change = Change::Look { layer, look };
        document.history.push("Layer opacity", change, None);
        self.picture_changed(Redraw::Layers, window, cx);
    }

    /// Type another name for the active layer.
    pub(super) fn name_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.arranged_layer(cx) else {
            return;
        };
        let Some(document) = self.document() else {
            return;
        };
        let layer = &document.stack().layers()[active];
        let (id, name) = (layer.id, layer.look.name.clone());
        self.editor = true;
        self.settings.layers = true;
        self.naming = Some(id);
        self.fill_field(NAME, name, window, cx);
        let field = self.field(NAME, "", window, cx);
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            // Typing gives another name at once.
            field.select_all(window, cx);
        });
        cx.notify();
    }

    /// The name is typed: Enter, or a click somewhere else.
    pub(super) fn take_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.naming.take() else {
            return;
        };
        let name = self.field_text(NAME, cx).trim().to_string();
        let find = |stack: &Stack| stack.layers().iter().position(|layer| layer.id == id);
        if let Some(index) = self.document().and_then(|d| find(d.stack()))
            && !name.is_empty()
        {
            self.change_look("Rename layer", index, |look| look.name = name, window, cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // Dragging a row

    /// The layer whose row is under this place of the window.
    fn layer_at(&self, y: Pixels) -> usize {
        let count = self.document().map_or(1, |d| d.stack().layers().len());
        let row = (f32::from(y - self.thumbnails.top) / ROW).floor().max(0.) as usize;
        count - 1 - row.min(count - 1)
    }

    pub(super) fn drop_layer(&mut self, from: usize, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.layer_at(self.hand.y);
        if to != from && self.may_arrange(Cmd::NewLayer, cx) {
            self.carry_layer(from, to, window, cx);
        }
    }

    // The panel

    /// The small picture of a layer, made when its pixels have changed.
    fn thumbnail(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        let p = palette(cx);
        let scale = window.scale_factor();
        let side = (THUMBNAIL * scale).round() as u32;
        let document = self.document()?;
        let stack = document.stack();
        let (id, mark) = {
            let layer = &stack.layers()[index];
            (layer.id, (layer.mark(), p.panel))
        };
        if let Some((of, image)) = self.thumbnails.made.get(&id)
            && *of == mark
        {
            return Some(image.clone());
        }
        let profile = document.picture.profile.as_deref();
        let mut small = stack.thumbnail(index, side);
        let square = (CHECKER * scale).round().max(1.) as u32;
        lay_on_squares(&mut small, square, [p.panel, p.line]);
        let image = bgra_image(small, profile);
        if let Some((_, old)) = self.thumbnails.made.insert(id, (mark, image.clone())) {
            let _ = window.drop_image(old);
        }
        Some(image)
    }

    /// Let go of the pictures of layers that are gone.
    fn trim_thumbnails(&mut self, window: &mut Window) {
        let here: Vec<u64> = self
            .document()
            .map(|d| d.stack().layers().iter().map(|layer| layer.id).collect())
            .unwrap_or_default();
        self.thumbnails.made.retain(|id, (_, image)| {
            let stays = here.contains(id);
            if !stays {
                let _ = window.drop_image(image.clone());
            }
            stays
        });
    }

    /// The layers in a part of the left panel of this width and height.
    pub(super) fn layers_panel(
        &mut self,
        (width, height): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        self.trim_thumbnails(window);
        self.room = Some(width - 12. - PANEL_RIGHT);
        let chosen = self.chosen_layers().len();
        let frame = div()
            .debug_selector(|| "layers-panel".to_string())
            .w_full()
            .h(px(height))
            .flex()
            .flex_col()
            .flex_none()
            .child(
                div()
                    .h(px(32.))
                    .pl(px(12.))
                    .pr(px(PANEL_RIGHT))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .child(div().font_weight(FontWeight::MEDIUM).child("Layers"))
                    .when(chosen > 1, |head| {
                        head.child(
                            div()
                                .debug_selector(|| "layers-chosen".to_string())
                                .text_size(px(11.))
                                .text_color(hsla(p.muted))
                                .child(format!("{chosen} selected")),
                        )
                    }),
            );
        let Some((count, layered)) = self
            .document()
            .map(|d| (d.stack().layers().len(), d.takes_layers()))
        else {
            return frame.child(
                div()
                    .p(px(12.))
                    .text_color(hsla(p.muted))
                    .child("Open a picture to see its layers."),
            );
        };
        let rows: Vec<AnyElement> = (0..count)
            .rev()
            .map(|index| self.layer_row(index, window, cx).into_any_element())
            .collect();
        let view = cx.entity();
        let list = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .children(rows)
            .child(
                canvas(
                    move |area, _, cx| {
                        view.update(cx, |this, _| this.thumbnails.top = area.top());
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        let merge = if chosen > 1 {
            Cmd::MergeLayers
        } else {
            Cmd::MergeDown
        };
        let buttons = [
            (Cmd::NewLayer, "layer-add"),
            (Cmd::DuplicateLayer, "duplicate"),
            (Cmd::LayerUp, "up"),
            (Cmd::LayerDown, "down"),
            (merge, "merge"),
            (Cmd::DeleteLayer, "delete"),
        ];
        let buttons = buttons.map(|(cmd, drawing)| self.icon_button(cmd, drawing, false, 28., cx));
        let looks = layered.then(|| {
            div()
                .p(px(12.))
                .pr(px(PANEL_RIGHT))
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(10.))
                .border_b_1()
                .border_color(hsla(p.line))
                .child(self.choice_row("layer.blend", "Blend", &BLENDS, cx))
                .child(self.slider_row("layer.opacity", "Opacity", plain(0., 100., "%"), cx))
        });
        let (kept, scrolled) = if height >= ROOMY {
            (looks, None)
        } else {
            (None, looks)
        };
        frame
            .children(kept)
            .child(
                div()
                    .id("layers")
                    .flex_1()
                    .min_h_0()
                    .children(scrolled)
                    .child(list)
                    .when(!layered, |list| {
                        list.child(
                            div()
                                .p(px(12.))
                                .text_size(px(11.))
                                .text_color(hsla(p.muted))
                                .child(format!("{ONE_LAYER}.")),
                        )
                    })
                    .overflow_y_scrollbar(),
            )
            .child(
                div()
                    .h(px(36.))
                    .px(px(8.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .border_t_1()
                    .border_color(hsla(p.line))
                    .children(buttons),
            )
    }

    fn layer_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let picture = self.thumbnail(index, window, cx);
        let stack = self
            .document()
            .expect("the panel has rows only for a picture")
            .stack();
        let layer = &stack.layers()[index];
        let (id, look) = (layer.id, layer.look.clone());
        let active = index == stack.active();
        let all_chosen = self.chosen_layers();
        let chosen = all_chosen.contains(&index);
        // The one the tools work on stands out among the chosen ones.
        let first = active && all_chosen.len() > 1;
        let naming = self.naming == Some(id);
        let mut set: Vec<String> = Vec::new();
        if look.blend != Blend::Normal {
            let place = Blend::ALL.iter().position(|blend| *blend == look.blend);
            set.extend(place.map(|place| BLENDS[place].to_string()));
        }
        if look.opacity < 1. {
            set.push(format!("{:.0}%", look.opacity * 100.));
        }
        let name = if naming {
            let field = self.field(NAME, "", window, cx);
            div()
                .debug_selector(|| NAME.to_string())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(Input::new(&field).small().text_size(px(12.)))
        } else {
            div().truncate().child(look.name.clone())
        };
        // Where a dragged layer would go: over this row or under it.
        let target = match self.drag {
            Some(Drag::Layer(from)) if self.layer_at(self.hand.y) == index && from != index => {
                Some(from < index)
            }
            _ => None,
        };
        let eye = if look.visible { "eye" } else { "eye-off" };
        let hint = if look.visible {
            "Hide the layer"
        } else {
            "Show the layer"
        };
        div()
            .id(("layer", id))
            .debug_selector(move || format!("layer.{index}"))
            .relative()
            .h(px(ROW))
            .w_full()
            .pr(px(18.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .when(chosen, |row| row.bg(hsla(p.selected)))
            .cursor_pointer()
            .when(!chosen, |row| row.hover(|style| style.bg(hsla(p.hover))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    this.press_layer(id, event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event, window, cx| {
                    this.press_layer(id, event, window, cx);
                }),
            )
            .child(
                div()
                    .id(("layer-eye", id))
                    .debug_selector(move || format!("layer.{index}.eye"))
                    .w(px(30.))
                    .h_full()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settle_lifted(window, cx);
                        if this.may_arrange(Cmd::NewLayer, cx) {
                            let label = if this.is_visible(index) {
                                "Hide layer"
                            } else {
                                "Show layer"
                            };
                            let turn = |look: &mut Look| look.visible = !look.visible;
                            this.change_look(label, index, turn, window, cx);
                        }
                    }))
                    .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                    .child(
                        svg()
                            .path(icon(eye))
                            .size(px(16.))
                            .text_color(hsla(if look.visible { p.text } else { p.muted })),
                    ),
            )
            .child(
                div()
                    .size(px(THUMBNAIL + 2.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(hsla(p.line))
                    .bg(hsla(p.display))
                    .children(picture.map(|picture| {
                        let size = picture.size(0);
                        let scale = window.scale_factor();
                        let side = |length: DevicePixels| px(i32::from(length) as f32 / scale);
                        img(ImageSource::Render(picture))
                            .w(side(size.width))
                            .h(side(size.height))
                            .when(!look.visible, |picture| picture.opacity(0.4))
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(first, |column| column.font_weight(FontWeight::SEMIBOLD))
                    .text_color(hsla(match (look.visible, active) {
                        (false, _) => p.muted,
                        (true, true) => p.accent,
                        (true, false) => p.text,
                    }))
                    .child(name)
                    .when(!set.is_empty() && !naming, |column| {
                        column.child(
                            div()
                                .text_size(px(11.))
                                .text_color(hsla(p.muted))
                                .child(set.join(", ")),
                        )
                    }),
            )
            .children(target.map(|over| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(hsla(p.accent))
                    .map(|line| if over { line.top_0() } else { line.bottom_0() })
            }))
    }

    fn is_visible(&self, index: usize) -> bool {
        self.document()
            .is_some_and(|d| d.stack().layers()[index].look.visible)
    }
}

/// Show what is clear as squares of two colours, so light text stands out as
/// well as dark.
fn lay_on_squares(pixels: &mut RgbaImage, side: u32, colours: [u32; 2]) {
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let [_, r, g, b] = colours[((x / side + y / side) % 2) as usize].to_be_bytes();
        let part = u32::from(pixel.0[3]);
        for (value, under) in pixel.0.iter_mut().zip([r, g, b]) {
            *value = ((u32::from(*value) * part + u32::from(under) * (255 - part)) / 255) as u8;
        }
        pixel.0[3] = 255;
    }
}

fn layer_menu(several: bool) -> NativeMenu {
    let merge = if several {
        Cmd::MergeLayers
    } else {
        Cmd::MergeDown
    };
    let groups: [&[Cmd]; 3] = [
        &[Cmd::RenameLayer, Cmd::DuplicateLayer],
        &[merge, Cmd::MergeAll],
        &[Cmd::DeleteLayer],
    ];
    let mut menu = NativeMenu::new();
    for (index, group) in groups.iter().enumerate() {
        if index > 0 {
            menu = menu.separator();
        }
        for cmd in *group {
            menu = menu.menu(cmd.label(), Box::new(Run(*cmd)));
        }
    }
    menu
}

#[cfg(test)]
mod tests {
    // Named imports: the glob of GPUI brings its own `test` attribute along.
    use super::{BLENDS, Blend, RgbaImage, lay_on_squares};

    #[test]
    fn every_mode_has_its_name() {
        let name = |blend: Blend| {
            let place = Blend::ALL.iter().position(|other| *other == blend);
            BLENDS[place.unwrap()]
        };
        assert_eq!(name(Blend::ColourBurn), "Color burn");
        assert_eq!(name(Blend::Add), "Add");
        assert_eq!(name(Blend::Luminosity), "Luminosity");
    }

    #[test]
    fn clear_parts_of_a_small_picture_show_squares() {
        let mut small = RgbaImage::new(8, 4);
        small.put_pixel(0, 0, image::Rgba([9, 9, 9, 255]));
        small.put_pixel(1, 0, image::Rgba([255, 255, 255, 51]));
        lay_on_squares(&mut small, 2, [0x102030, 0x646464]);
        let row: Vec<u8> = (0..5).map(|x| small.get_pixel(x, 0).0[0]).collect();
        assert_eq!(row, [9, 63, 100, 100, 16]);
        assert!(small.pixels().all(|pixel| pixel.0[3] == 255));
    }
}
