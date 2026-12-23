//! The controls the sub-panels and dialogs are made of, square as the
//! passport asks: buttons, sliders, choices, switches, text fields, colour
//! wells, graphs.

use super::command::Cmd;
use super::crop::MARGINS;
use super::queue::BUSY;
use super::run::needs_picture;
use super::theme::{MONO, hsla, palette, tabular_numbers};
use super::tools::{Control, REPLACE_HUE, Section, ToolId};
use super::values::Value;
use super::{Drag, Track, Workbench};
use crate::assets::icon;
use crate::picture::stats;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image::Rgba;

/// An option of a choice picked from its menu.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = pixelforge, no_json)]
pub struct Pick(pub &'static str, pub usize);

/// A font picked from the system's list.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = pixelforge, no_json)]
pub struct PickFont(pub String);

/// Options stand side by side in a dialog while their words fit in this many
/// letters.
const SIDE_BY_SIDE: usize = 30;

/// In the left panel its width decides: what a letter takes, and the edges of
/// an option.
const LETTER: f32 = 6.2;
const OPTION_EDGES: f32 = 9.;

const GRAPH_HEIGHT: f32 = 150.;

/// The ready-made colours: greys, then each hue dark, middle and light.
pub(super) const SWATCHES: [u32; 32] = [
    0x1F1D18, 0x45423B, 0x6B675E, 0x928D82, 0xB8B3A7, 0xDAD6CC, 0xF7F4EE, 0xFFFDF8, 0x6E1F16,
    0x7A3D0C, 0x6B5209, 0x2F5220, 0x14524D, 0x1C456B, 0x4A2F66, 0x6B2148, 0xC2402F, 0xD9772B,
    0xE0B030, 0x5F9645, 0x2F9389, 0x3D7FB8, 0x8559AB, 0xBF4A82, 0xF2B3A8, 0xF7CFA3, 0xF5E3A1,
    0xBFDDAF, 0xA8DAD4, 0xB0D2EC, 0xD5BFE6, 0xF0B9D2,
];

fn rgba(colour: Rgba<u8>) -> Hsla {
    let [r, g, b, _] = colour.0;
    hsla(u32::from_be_bytes([0, r, g, b]))
}

/// A small square of a colour, next to its numbers.
pub(super) fn sample(colour: Rgba<u8>, cx: &App) -> Div {
    div()
        .size(px(11.))
        .flex_none()
        .border_1()
        .border_color(hsla(palette(cx).input))
        .bg(rgba(colour))
}

/// What a slider's positions mean.
#[derive(Clone, Copy)]
pub(super) struct Scale {
    pub range: (f32, f32),
    pub step: f32,
    /// Where nothing changes: the fill grows from here.
    pub zero: f32,
    pub unit: &'static str,
}

/// A whole-number scale from its low end.
pub(super) const fn plain(low: f32, high: f32, unit: &'static str) -> Scale {
    Scale {
        range: (low, high),
        step: 1.,
        zero: low,
        unit,
    }
}

/// A slider's value as written next to it: "24 px", "0.35 EV", "+12%".
fn written(value: f32, scale: Scale) -> String {
    let Scale {
        range, step, unit, ..
    } = scale;
    let sign = if range.0 < 0. && value > 0. { "+" } else { "" };
    let number = if step < 1. {
        format!("{value:.2}")
    } else {
        format!("{value:.0}")
    };
    match unit {
        "" => format!("{sign}{number}"),
        "%" => format!("{sign}{number}%"),
        unit => format!("{sign}{number} {unit}"),
    }
}

impl Workbench {
    // Buttons

    /// An icon of the toolbar or the tool panel, with its name and key on
    /// hover.
    pub(super) fn icon_button(
        &self,
        cmd: Cmd,
        drawing: &'static str,
        active: bool,
        side: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let usable = self.usable(cmd);
        let hint: SharedString = match (self.why_dim(cmd), cmd.key()) {
            (Some(why), _) => why.into(),
            (None, Some(key)) => format!("{} ({key})", cmd.label().trim_end_matches("...")).into(),
            (None, None) => cmd.label().trim_end_matches("...").into(),
        };
        let selector = format!("{cmd:?}");
        div()
            // Not the bare name: two elements with one id share their state, and a
            // dialog's button of the same name would not feel the mouse.
            .id(SharedString::from(format!("icon.{selector}")))
            .debug_selector(move || selector)
            .size(px(side))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .when(active, |button| button.bg(hsla(p.selected)))
            .when(usable, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(hsla(p.hover)))
                    .active(|style| style.bg(hsla(p.selected)))
                    .on_click(cx.listener(move |this, _, window, cx| this.run(cmd, window, cx)))
            })
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .child(
                svg()
                    .path(icon(drawing))
                    .size(px(16.))
                    .text_color(hsla(if active { p.accent } else { p.text }))
                    .when(!usable, |drawing| drawing.opacity(0.3)),
            )
    }

    /// Whether a command would do something now.
    pub(super) fn usable(&self, cmd: Cmd) -> bool {
        match cmd {
            // Work too short to show would only make them blink.
            Cmd::Undo | Cmd::Redo if self.task.is_some() => false,
            Cmd::Undo => {
                self.lifted.is_some() || self.document().is_some_and(|d| d.history.can_undo())
            }
            Cmd::Redo => self.document().is_some_and(|d| d.history.can_redo()),
            Cmd::Previous | Cmd::Next | Cmd::Slideshow => self.siblings.files().len() > 1,
            Cmd::NewLayer
            | Cmd::DuplicateLayer
            | Cmd::DeleteLayer
            | Cmd::LayerUp
            | Cmd::LayerDown
            | Cmd::MergeDown
            | Cmd::MergeLayers
            | Cmd::MergeAll => self.fits_layers(cmd),
            _ => !needs_picture(cmd) || self.document().is_some(),
        }
    }

    /// Why a button does nothing now, for its tooltip.
    pub(super) fn why_dim(&self, cmd: Cmd) -> Option<&'static str> {
        use super::layering::{HOW_TO_CHOOSE, ONE_LAYER};
        if self.usable(cmd) {
            return None;
        }
        let layered = self.document().is_some_and(super::Document::takes_layers);
        Some(match cmd {
            Cmd::Undo | Cmd::Redo if self.task.is_some() => BUSY,
            Cmd::Undo => "Nothing to undo yet",
            Cmd::Redo => "Nothing to redo",
            _ if self.document().is_none() => "Open a picture first",
            Cmd::Previous | Cmd::Next | Cmd::Slideshow => "No other pictures in this folder",
            Cmd::NewLayer
            | Cmd::DuplicateLayer
            | Cmd::DeleteLayer
            | Cmd::LayerUp
            | Cmd::LayerDown
            | Cmd::MergeDown
            | Cmd::MergeLayers
            | Cmd::MergeAll
                if !layered =>
            {
                ONE_LAYER
            }
            Cmd::LayerUp => "The layer is at the top already",
            Cmd::LayerDown | Cmd::MergeDown => "There is no layer under this one",
            Cmd::MergeLayers => HOW_TO_CHOOSE,
            Cmd::MergeAll => "There is one layer only",
            Cmd::DeleteLayer => "A picture keeps one layer at least",
            _ => return None,
        })
    }

    /// Whether a button of a sub-panel has switched something on that waits
    /// for the mouse, and switches it off again.
    pub(super) fn is_on(&self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::QuickMask => self.quick_mask,
            Cmd::PerspectiveCorners => self.quad.is_some(),
            Cmd::Straighten => self.horizon,
            _ => false,
        }
    }

    /// A button with words, outlined.
    pub(super) fn text_button(
        &self,
        label: &'static str,
        cmd: Cmd,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let on = self.is_on(cmd);
        self.plain_button(
            label,
            cx.listener(move |this, _, window, cx| this.run(cmd, window, cx)),
            cx,
        )
        .when(on, |button| {
            button.bg(hsla(p.selected)).text_color(hsla(p.accent))
        })
    }

    pub(super) fn plain_button(
        &self,
        label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Stateful<Div> {
        let p = palette(cx);
        div()
            .id(label)
            .debug_selector(move || label.to_string())
            .h(px(26.))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .border_1()
            .border_color(hsla(p.line))
            .bg(hsla(p.body))
            .cursor_pointer()
            .hover(|style| style.bg(hsla(p.hover)))
            .active(|style| style.bg(hsla(p.selected)))
            .on_click(on_click)
            .child(label)
    }

    /// The one filled button of a dialog or a sub-panel.
    pub(super) fn main_button(
        &self,
        label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Stateful<Div> {
        let p = palette(cx);
        div()
            .id(label)
            .debug_selector(move || label.to_string())
            .h(px(26.))
            .px(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .border_1()
            .border_color(hsla(p.accent))
            .bg(hsla(p.accent))
            .text_color(hsla(p.accent_fg))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|style| style.opacity(0.9))
            .active(|style| style.opacity(0.8))
            .on_click(on_click)
            .child(label)
    }

    // Rows

    pub(super) fn section(
        &mut self,
        section: &'static Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let mut column = div().flex().flex_col().gap(px(10.));
        if !section.title.is_empty() {
            column = column.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.text))
                    .child(section.title),
            );
        }
        for control in section.controls {
            if self.is_needed(control) {
                column = column.child(self.control(control, window, cx));
            }
        }
        column
    }

    /// Whether a control means something with the others set as they are: a
    /// polygon's sides only for a polygon.
    fn is_needed(&self, control: &Control) -> bool {
        match control.id() {
            Some("marquee.width" | "marquee.height") => self.values.index("marquee.size") != 0,
            Some("shape.corner") => self.values.index("shape.kind") == 3,
            Some("shape.sides") => self.values.index("shape.kind") == 5,
            Some("blur.angle") => self.values.index("blur.kind") == 2,
            Some("mark.text") => self.values.index("mark.kind") == 0,
            Some("mono.red" | "mono.green" | "mono.blue") => self.values.on("mono.on"),
            Some("effect.hue") => self.values.index("effect.kind") == REPLACE_HUE,
            _ => true,
        }
    }

    fn control(
        &mut self,
        control: &'static Control,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        match control {
            Control::Slider {
                id,
                label,
                range,
                step,
                zero,
                unit,
                ..
            } => {
                let scale = Scale {
                    range: *range,
                    step: *step,
                    zero: *zero,
                    unit,
                };
                self.slider_row(id, label, scale, cx).into_any_element()
            }
            Control::Choice {
                id, label, options, ..
            } => self.choice_row(id, label, options, cx).into_any_element(),
            Control::Switch { id, label, .. } => self.switch_row(id, label, cx).into_any_element(),
            Control::Field {
                id,
                label,
                unit,
                hint,
            } => self
                .field_row(id, label, unit, hint, window, cx)
                .into_any_element(),
            Control::Anchor { id, label } => self.anchor_row(id, label, cx).into_any_element(),
            Control::Colours => self.colours_row(cx).into_any_element(),
            Control::Mixer => self.mixer(window, cx).into_any_element(),
            Control::Swatches => self.swatches(cx).into_any_element(),
            Control::LevelsGraph => self.levels_graph(cx).into_any_element(),
            Control::CurveGraph => self.curve_graph(cx).into_any_element(),
            Control::Buttons(commands) => div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(
                    commands
                        .iter()
                        .map(|cmd| self.text_button(cmd.label(), *cmd, cx)),
                )
                .into_any_element(),
            Control::Note(text) => div()
                .text_size(px(11.))
                .text_color(hsla(p.muted))
                .child(*text)
                .into_any_element(),
        }
    }

    pub(super) fn slider_row(
        &mut self,
        id: &'static str,
        label: &'static str,
        scale: Scale,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let Value::Number(value) = self.value(id) else {
            panic!("{id} is not a number");
        };
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().text_color(hsla(p.muted)).child(label))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .font_features(tabular_numbers())
                            .when(id == "effect.hue", |row| {
                                row.child(sample(stats::from_hsv(value, 100., 100.), cx))
                            })
                            .child(written(value, scale)),
                    ),
            )
            .child(self.slider(id, scale, value, cx))
    }

    /// The slider itself: an outlined track, filled from its zero to a square
    /// thumb. A double click puts the start back.
    pub(super) fn slider(
        &self,
        id: &'static str,
        scale: Scale,
        value: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const THUMB: f32 = 6.;
        let p = palette(cx);
        let view = cx.entity();
        let (low, high) = scale.range;
        let part = |value: f32| ((value - low) / (high - low)).clamp(0., 1.);
        let (zero, at) = (part(scale.zero), part(value));
        let draw = canvas(
            |_, _, _| {},
            move |area, _, window, cx| {
                view.update(cx, |this, _| {
                    let track = Track {
                        bounds: area,
                        scale,
                    };
                    this.tracks.insert(id, track);
                });
                let room = area.size.width - px(THUMB);
                let x = |part: f32| area.left() + room * part;
                let track = Bounds::new(
                    point(area.left(), area.center().y - px(3.)),
                    size(area.size.width, px(6.)),
                );
                window.paint_quad(outline(track, hsla(p.input), BorderStyle::Solid));
                let filled = Bounds::from_corners(
                    point(x(zero.min(at)), track.top()),
                    point(x(zero.max(at)) + px(THUMB / 2.), track.bottom()),
                );
                window.paint_quad(fill(filled, hsla(p.text)));
                let thumb =
                    Bounds::new(point(x(at), area.top()), size(px(THUMB), area.size.height));
                window.paint_quad(fill(thumb, hsla(p.text)));
            },
        );
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .w_full()
            .h(px(14.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        this.values.reset(id);
                        this.value_changed(id, window, cx);
                        cx.notify();
                    } else {
                        this.drag = Some(Drag::Slider(id));
                        this.slide(id, event.position, window, cx);
                    }
                }),
            )
            .child(draw.size_full())
    }

    /// The slider `id` follows the pointer.
    pub(super) fn slide(
        &mut self,
        id: &'static str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Track { bounds, scale }) = self.tracks.get(id).copied() else {
            return;
        };
        let Scale { range, step, .. } = scale;
        let part = ((position.x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        let value = range.0 + (range.1 - range.0) * part;
        let value = ((value / step).round() * step).clamp(range.0, range.1);
        self.set_value(id, Value::Number(value), window, cx);
    }

    pub(super) fn choice_row(
        &mut self,
        id: &'static str,
        label: &'static str,
        options: &'static [&'static str],
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let Value::Index(chosen) = self.value(id) else {
            panic!("{id} is not a choice");
        };
        let letters: usize = options.iter().map(|option| option.len()).sum();
        let row = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_color(hsla(p.muted)).child(label));
        let fits = match self.room {
            Some(room) => letters as f32 * LETTER + options.len() as f32 * OPTION_EDGES <= room,
            None => letters <= SIDE_BY_SIDE,
        };
        if options.len() <= 4 && fits {
            let parts = options.iter().enumerate().map(|(index, option)| {
                let active = index == chosen;
                div()
                    .id((id, index))
                    .debug_selector(move || format!("{id}.{index}"))
                    .flex_1()
                    .h(px(24.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .when(index > 0, |part| part.border_l_1())
                    .border_color(hsla(p.input))
                    .when(active, |part| {
                        part.bg(hsla(p.selected)).text_color(hsla(p.accent))
                    })
                    .cursor_pointer()
                    .when(!active, |part| part.hover(|style| style.bg(hsla(p.hover))))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_value(id, Value::Index(index), window, cx);
                    }))
                    .child(*option)
            });
            return row.child(
                div()
                    .flex()
                    .border_1()
                    .border_color(hsla(p.input))
                    .children(parts),
            );
        }
        row.child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h(px(26.))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .border_1()
                .border_color(hsla(p.input))
                .cursor_pointer()
                .hover(|style| style.bg(hsla(p.hover)))
                .on_click(cx.listener(move |_, event: &ClickEvent, window, cx| {
                    let mut menu = NativeMenu::new();
                    for (index, option) in options.iter().enumerate() {
                        menu = menu.menu_with_check(
                            *option,
                            index == chosen,
                            Box::new(Pick(id, index)),
                        );
                    }
                    menu.show(event.position(), window, cx);
                }))
                .child(options[chosen])
                .child(
                    svg()
                        .path(icon("chevron-down"))
                        .size(px(12.))
                        .text_color(hsla(p.muted)),
                ),
        )
    }

    pub(super) fn switch_row(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let on = self.value(id) == Value::On(true);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_value(id, Value::On(!on), window, cx);
            }))
            .child(div().min_w_0().child(label))
            .child(
                div()
                    .w(px(30.))
                    .h(px(16.))
                    .p(px(2.))
                    .flex()
                    .flex_none()
                    .border_1()
                    .when(on, |track| {
                        track
                            .justify_end()
                            .bg(hsla(p.accent))
                            .border_color(hsla(p.accent))
                    })
                    .when(!on, |track| track.border_color(hsla(p.input)))
                    .child(div().w(px(11.)).h_full().bg(hsla(if on {
                        p.accent_fg
                    } else {
                        p.input
                    }))),
            )
    }

    /// The nine places of a watermark or a canvas.
    fn anchor_row(&self, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let chosen = self.values.index(id);
        let rows = (0..3).map(|row| {
            div().flex().children((0..3).map(|column| {
                let index = row * 3 + column;
                div()
                    .id((id, index))
                    .debug_selector(move || format!("{id}.{index}"))
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(hsla(p.line))
                    .cursor_pointer()
                    .hover(|style| style.bg(hsla(p.hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_value(id, Value::Index(index), window, cx);
                    }))
                    .child(div().size(px(8.)).bg(hsla(if index == chosen {
                        p.accent
                    } else {
                        p.input
                    })))
            }))
        });
        div()
            .flex()
            .items_start()
            .justify_between()
            .child(div().text_color(hsla(p.muted)).child(label))
            .child(div().flex().flex_col().children(rows))
    }

    // Text fields

    fn field_row(
        &mut self,
        id: &'static str,
        label: &'static str,
        unit: &'static str,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let state = self.field(id, hint, window, cx);
        // Resize measures in what its first choice says.
        let unit = match (unit, self.value("resize.unit")) {
            ("px or %", Value::Index(1)) => "%",
            ("px or %", _) => "px",
            (unit, _) => unit,
        };
        let numeric = !unit.is_empty();
        // Dialogs have the room for longer names.
        let label_width = if self.room.is_none() { 104. } else { 64. };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .w(px(label_width))
                    .flex_none()
                    .text_color(hsla(p.muted))
                    .child(label),
            )
            .child(
                div()
                    .debug_selector(move || id.to_string())
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&state).small().text_size(px(12.))),
            )
            .when(numeric, |row| {
                row.child(
                    div()
                        .w(px(22.))
                        .flex_none()
                        .text_color(hsla(p.muted))
                        .child(unit),
                )
            })
    }

    /// The text field `id`, made when it is first needed.
    pub(super) fn field(
        &mut self,
        id: &'static str,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((state, _)) = self.fields.get(id) {
            return state.clone();
        }
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, window, cx| match event {
                // Text filled in by the program is no typing.
                InputEvent::Change if state.read(cx).focus_handle(cx).is_focused(window) => {
                    this.field_changed(id, window, cx);
                }
                InputEvent::Blur if id == super::layering::NAME => this.take_name(window, cx),
                _ => {}
            },
        );
        self.fields.insert(id, (state.clone(), subscription));
        state
    }

    pub(super) fn fill_field(
        &mut self,
        id: &'static str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.field(id, "", window, cx);
        state.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    /// The crop fields follow the frame, except the one being typed in.
    pub(super) fn show_crop_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(frame), Some(picture)) = (self.crop, self.picture_size()) else {
            return;
        };
        let (_, _, width, height) = frame.pixels(picture);
        let margins = MARGINS.map(|(id, _)| id).into_iter();
        let margins = margins.zip(frame.margins(picture));
        for (id, side) in [("crop.width", width), ("crop.height", height)]
            .into_iter()
            .chain(margins)
        {
            let typing = self
                .fields
                .get(id)
                .is_some_and(|(state, _)| state.read(cx).focus_handle(cx).is_focused(window));
            if !typing && self.field_text(id, cx) != side.to_string() {
                self.fill_field(id, side.to_string(), window, cx);
            }
        }
    }

    pub(super) fn field_text(&self, id: &'static str, cx: &App) -> String {
        self.fields
            .get(id)
            .map(|(state, _)| state.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub(super) fn field_number(&self, id: &'static str, cx: &App) -> Option<f64> {
        self.field_text(id, cx)
            .trim()
            .replace(',', ".")
            .parse()
            .ok()
    }

    // Colours

    /// The foreground over the background, as paint programs show them. A
    /// click opens the colours.
    pub(super) fn colour_wells(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let well = |colour: Rgba<u8>| {
            div()
                .absolute()
                .size(px(19.))
                .bg(rgba(colour))
                .border_1()
                .border_color(hsla(p.input))
        };
        div()
            .id("wells")
            .debug_selector(|| "wells".to_string())
            .relative()
            .size(px(28.))
            .flex_none()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.run(Cmd::Tool(ToolId::Eyedropper), window, cx);
            }))
            .child(well(self.background).right_0().bottom_0())
            .child(well(self.foreground).left_0().top_0())
    }

    fn colours_row(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.colour_wells(cx))
            .child(self.icon_button(Cmd::SwapColours, "swap", false, 24., cx))
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(11.))
                    .text_color(hsla(p.muted))
                    .child(stats::hex(self.foreground)),
            )
    }

    fn mixer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !self.fields.contains_key("mix.hex") {
            let hex = stats::hex(self.foreground);
            self.fill_field("mix.hex", hex, window, cx);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.slider_row("mix.hue", "Hue", plain(0., 360., "deg"), cx))
            .child(self.slider_row("mix.saturation", "Saturation", plain(0., 100., "%"), cx))
            .child(self.slider_row("mix.value", "Value", plain(0., 100., "%"), cx))
            .child(self.field_row("mix.hex", "Hex code", "", "", window, cx))
    }

    fn swatches(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .children(
                self.colours()
                    .into_iter()
                    .enumerate()
                    .map(|(index, colour)| {
                        div()
                            .id(("swatch", index))
                            .debug_selector(move || format!("swatch.{index}"))
                            .size(px(26.))
                            .bg(rgba(colour))
                            .border_1()
                            .border_color(hsla(p.line))
                            .cursor_pointer()
                            .hover(|style| style.border_color(hsla(p.accent)))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, window, cx| {
                                    this.swatch_menu(index, window, cx);
                                }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.foreground = colour;
                                this.refresh_hex(window, cx);
                                cx.notify();
                            }))
                    }),
            )
    }

    // Graphs

    /// The histogram with the black point, the middle and the white point
    /// under it.
    fn levels_graph(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let black = self.values.number("levels.black") / 255.;
        let white = self.values.number("levels.white") / 255.;
        let middle = 0.5_f32.powf(self.values.number("levels.middle"));
        let marks = [
            (black, p.text),
            (black + (white - black) * middle, p.accent),
            (white, p.text),
        ];
        div()
            .flex()
            .flex_col()
            .child(self.histogram(96., 0, None, cx))
            .child(
                canvas(
                    |_, _, _| {},
                    move |area, _, window, _| {
                        for (at, colour) in marks {
                            let x = area.left() + (area.size.width - px(3.)) * at.clamp(0., 1.);
                            let mark =
                                Bounds::new(point(x, area.top()), size(px(3.), area.size.height));
                            window.paint_quad(fill(mark, hsla(colour)));
                        }
                    },
                )
                .w_full()
                .h(px(8.)),
            )
    }

    fn curve_graph(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        const REACH: f32 = 0.05;
        let p = palette(cx);
        let view = cx.entity();
        let curve = self.curves[self.values.index("curves.channel")].clone();
        let draw = canvas(
            |_, _, _| {},
            move |area, _, window, cx| {
                view.update(cx, |this, _| {
                    let track = Track {
                        bounds: area,
                        scale: plain(0., 1., ""),
                    };
                    this.tracks.insert("curve", track);
                });
                let place = |x: f32, y: f32| {
                    point(
                        area.left() + area.size.width * x,
                        area.bottom() - area.size.height * y,
                    )
                };
                for quarter in [0.25, 0.5, 0.75] {
                    for line in [
                        Bounds::new(place(quarter, 1.), size(px(1.), area.size.height)),
                        Bounds::new(place(0., quarter), size(area.size.width, px(1.))),
                    ] {
                        window.paint_quad(fill(line, hsla(p.line)));
                    }
                }
                let mut line = PathBuilder::stroke(px(1.5));
                line.move_to(place(0., curve.at(0.)));
                for step in 1..=64 {
                    let x = step as f32 / 64.;
                    line.line_to(place(x, curve.at(x)));
                }
                if let Ok(path) = line.build() {
                    window.paint_path(path, hsla(p.accent));
                }
                for (x, y) in curve.points() {
                    let dot = Bounds::centered_at(place(*x, *y), size(px(7.), px(7.)));
                    window.paint_quad(fill(dot, hsla(p.text)));
                }
            },
        );
        div()
            .id("curve")
            .debug_selector(|| "curve".to_string())
            .w_full()
            .h(px(GRAPH_HEIGHT))
            .bg(hsla(p.display))
            .border_1()
            .border_color(hsla(p.line))
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let Some(at) = this.on_curve(event.position) else {
                        return;
                    };
                    let channel = this.values.index("curves.channel");
                    let index = this.curves[channel].grab(at, REACH);
                    if event.click_count == 2 {
                        this.curves[channel].remove(index);
                    } else {
                        this.drag = Some(Drag::Curve(index));
                    }
                    cx.notify();
                }),
            )
            .child(draw.size_full())
    }

    /// The pointer's place on the curve graph, from 0 to 1.
    fn on_curve(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let area = self.tracks.get("curve")?.bounds;
        Some((
            (position.x - area.left()) / area.size.width,
            (area.bottom() - position.y) / area.size.height,
        ))
    }

    pub(super) fn bend(&mut self, index: usize, position: Point<Pixels>) {
        if let Some(at) = self.on_curve(position) {
            let channel = self.values.index("curves.channel");
            self.curves[channel].drag(index, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Scale, plain, written};

    #[test]
    fn values_are_written_with_their_units() {
        let scale = |low, step, unit| Scale {
            step,
            ..plain(low, 500., unit)
        };
        assert_eq!(written(24., scale(1., 1., "px")), "24 px");
        assert_eq!(written(12., scale(-100., 1., "%")), "+12%");
        assert_eq!(written(-8., scale(-100., 1., "")), "-8");
        assert_eq!(written(0.35, scale(-5., 0.01, "EV")), "+0.35 EV");
        assert_eq!(written(0., scale(-5., 0.01, "EV")), "0.00 EV");
    }
}
