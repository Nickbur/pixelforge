//! The left panel (spec 2.1): the settings of the active tool, or Info, and the
//! layers under them. The line between the two and the panel's edge are dragged
//! with the mouse, and stay where they were put.

use super::theme::{hsla, palette};
use super::{Drag, Workbench};
use crate::settings::Settings;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// How thick the line and the edge are, to be taken hold of.
const GRIP: f32 = 5.;

/// The panel at its narrowest still has room for every button; the canvas keeps
/// as much at least.
const NARROWEST: f32 = 220.;
const WIDEST: f32 = 560.;

/// The least a part gets: its heading and something of what is in it.
const LEAST_ABOVE: f32 = 96.;
const LEAST_LAYERS: f32 = 132.;

/// The width of the panel in a window that leaves `room` for it and the canvas.
fn held_width(wanted: f32, room: f32) -> f32 {
    wanted.clamp(NARROWEST, WIDEST.min(room - NARROWEST).max(NARROWEST))
}

/// The height of the layers when they get `share` of a panel this high.
fn held_height(share: f32, height: f32) -> f32 {
    let room = height - GRIP;
    (room * share).clamp(LEAST_LAYERS, (room - LEAST_ABOVE).max(LEAST_LAYERS))
}

impl Workbench {
    /// The panel with its edge; `None` when there is nothing to show in it.
    pub(super) fn side_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = palette(cx);
        let strip = if self.editor {
            self.tool_strip_width(window)
        } else {
            0.
        };
        let room = f32::from(window.viewport_size().width) - strip - GRIP;
        let width = held_width(self.settings.panel_width, room);
        let height = self.work_height(window);
        let above = if self.info {
            Some(self.info_panel(window, cx))
        } else if self.editor && self.panel_open && !self.tool.get().sections.is_empty() {
            Some(self.tool_settings(width, window, cx))
        } else {
            None
        };
        let shared = above.is_some();
        let layers = self.shows_layers().then(|| {
            let height = if shared {
                held_height(self.settings.layers_share, height)
            } else {
                height
            };
            self.layers_panel((width, height), window, cx)
        });
        if above.is_none() && layers.is_none() {
            return None;
        }
        let divided = shared && layers.is_some();
        let view = cx.entity();
        let column = div()
            .relative()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .bg(hsla(p.panel))
            .child(
                canvas(
                    move |area, _, cx| view.update(cx, |this, _| this.side = area),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(above)
            .when(divided, |column| {
                column.child(self.grip(Drag::Divider, cx).w_full().h(px(GRIP)))
            })
            .children(layers);
        Some(
            div()
                .h_full()
                .flex()
                .flex_none()
                .child(column)
                .child(self.grip(Drag::Edge, cx).h_full().w(px(GRIP))),
        )
    }

    /// What the mouse takes to change a size; a double click puts the usual one
    /// back.
    fn grip(&self, drag: Drag, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let (name, cursor) = if drag == Drag::Edge {
            ("panel-edge", CursorStyle::ResizeLeftRight)
        } else {
            ("panel-divider", CursorStyle::ResizeUpDown)
        };
        let held = self.drag == Some(drag);
        div()
            .id(name)
            .debug_selector(move || name.to_string())
            .flex_none()
            .cursor(cursor)
            .border_color(hsla(p.line))
            .map(|grip| {
                if drag == Drag::Edge {
                    grip.border_l_1().border_r_1()
                } else {
                    grip.border_t_1().border_b_1()
                }
            })
            .bg(hsla(if held { p.accent } else { p.strip }))
            .when(!held, |grip| grip.hover(|style| style.bg(hsla(p.input))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        let usual = Settings::default();
                        if drag == Drag::Edge {
                            this.settings.panel_width = usual.panel_width;
                        } else {
                            this.settings.layers_share = usual.layers_share;
                        }
                        this.save_settings();
                    } else {
                        this.drag = Some(drag);
                    }
                    cx.notify();
                }),
            )
    }

    /// The edge or the line follows the pointer. What can't be had is not
    /// remembered: the way back starts where the line stands.
    pub(super) fn drag_side(&mut self, drag: Drag, at: Point<Pixels>, window: &Window) {
        let side = self.side;
        if drag == Drag::Edge {
            let room = f32::from(window.viewport_size().width - side.left()) - GRIP;
            let wanted = f32::from(at.x - side.left()) - GRIP / 2.;
            self.settings.panel_width = held_width(wanted, room);
        } else {
            let height = f32::from(side.size.height);
            let wanted = f32::from(side.bottom() - at.y) - GRIP / 2.;
            let share = wanted / (height - GRIP);
            self.settings.layers_share = held_height(share, height) / (height - GRIP);
        }
    }

    /// Over the whole window while a size is dragged, so the cursor stays what
    /// it is and nothing under it lights up.
    pub(super) fn drag_cover(&self) -> Option<Div> {
        let cursor = match self.drag {
            Some(Drag::Edge) => CursorStyle::ResizeLeftRight,
            Some(Drag::Divider) => CursorStyle::ResizeUpDown,
            _ => return None,
        };
        Some(div().absolute().inset_0().occlude().cursor(cursor))
    }
}

#[cfg(test)]
mod tests {
    // Named imports: the glob of GPUI brings its own `test` attribute along.
    use super::{GRIP, LEAST_ABOVE, LEAST_LAYERS, NARROWEST, WIDEST, held_height, held_width};

    #[test]
    fn the_canvas_and_the_panel_both_keep_their_room() {
        assert_eq!(held_width(300., 1200.), 300.);
        assert_eq!(held_width(10., 1200.), NARROWEST);
        assert_eq!(held_width(5000., 1200.), WIDEST);
        assert_eq!(held_width(500., 600.), 380., "a narrow window");
        assert_eq!(held_width(500., 300.), NARROWEST);
    }

    #[test]
    fn neither_part_of_the_panel_is_dragged_away() {
        let height = 800. + GRIP;
        assert_eq!(held_height(0.5, height), 400.);
        assert_eq!(held_height(0., height), LEAST_LAYERS);
        assert_eq!(held_height(1., height), 800. - LEAST_ABOVE);
        assert_eq!(held_height(0.5, 100.), LEAST_LAYERS, "a very low window");
    }
}
