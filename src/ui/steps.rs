//! The small arrows next to Undo and Redo (spec PT-11): each opens the list of
//! everything that can be taken back, or made again. Resting on a row shows the
//! picture as it would be there; a click stays there.
//!
//! What is shown is no copy: the picture itself goes along its history, which
//! works exactly in both directions, and comes back when the list is left.

use super::command::Cmd;
use super::crop::CropFrame;
use super::models::{Cut, Marks};
use super::theme::{hsla, palette};
use super::viewport::Viewport;
use super::{Document, Outline, Workbench};
use crate::assets::icon;
use crate::engine::history::{Redraw, State};
use crate::engine::warp::Quad;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::{Duration, Instant};

/// How wide an arrow is.
pub(super) const ARROW: f32 = 14.;

const WIDTH: f32 = 250.;
const ROW: f32 = 26.;

/// The rows seen at once; the rest of the history is scrolled to.
const MOST_ROWS: f32 = 14.;

/// The way to a row goes on for this long at a time, then the window gets its
/// turn: steps that wait on the disk take a while each.
const TURN: Duration = Duration::from_millis(12);

/// The list that is open.
pub(crate) struct Steps {
    undo: bool,
    /// The steps of this direction when the list was opened, the nearest first.
    names: Vec<&'static str>,
    /// How many of them the pointer asks for, down to the row it rests on.
    pub wanted: usize,
    /// How many the picture has gone so far.
    pub gone: usize,
    /// The next turn is on its way.
    goes_on: bool,
    before: Before,
}

/// What steps change that is no part of the history, to be put back.
struct Before {
    viewport: Viewport,
    crop: Option<CropFrame>,
    crop_exact: bool,
    outline: Option<Outline>,
    layer: usize,
    /// What a step to another size drops, as their places would mean nothing
    /// there.
    marks: Marks,
    cut: Option<Cut>,
    quad: Option<Quad>,
    text_at: Option<(f64, f64)>,
}

/// "Undo 3 steps", under the list.
fn sum(undo: bool, count: usize) -> String {
    if count == 0 {
        return "Rest on a step to see the picture there".to_string();
    }
    let what = if undo { "Undo" } else { "Redo" };
    let steps = if count == 1 { "step" } else { "steps" };
    format!("{what} {count} {steps}")
}

impl Workbench {
    /// Take back one step, or make it again, and say what that touched.
    fn step(&mut self, undo: bool, cx: &mut Context<Self>) -> Option<Redraw> {
        let Document {
            frames,
            selection,
            history,
            ..
        } = self.document_mut()?;
        let state = State { frames, selection };
        let made = if undo {
            history.undo(state)
        } else {
            history.redo(state)
        };
        if let Some(text) = history.take_loss() {
            self.say(text, cx);
        }
        made.map(|(_, touched)| touched)
    }

    /// The commands Undo and Redo.
    pub(super) fn undo_or_redo(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        if let Some(touched) = self.step(undo, cx) {
            self.picture_changed(touched, window, cx);
        }
    }

    // Along the history

    pub(super) fn open_steps(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        // What is lifted becomes a step, and stands in the list.
        self.settle_lifted(window, cx);
        let Some(document) = self.document() else {
            return;
        };
        let names = if undo {
            document.history.behind().collect()
        } else {
            document.history.ahead().collect()
        };
        let layer = document.stack().active();
        self.steps = Some(Steps {
            undo,
            names,
            wanted: 0,
            gone: 0,
            goes_on: false,
            before: Before {
                viewport: self.viewport,
                crop: self.crop,
                crop_exact: self.crop_exact,
                outline: self.outline.clone(),
                layer,
                marks: self.marks.clone(),
                cut: self.cut.clone(),
                quad: self.quad,
                text_at: self.text_at,
            },
        });
        cx.notify();
    }

    /// Show the picture as it is after so many steps of the open list.
    pub(super) fn show_step(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(steps) = &mut self.steps
            && steps.wanted != count
        {
            steps.wanted = count;
            self.go_on(Some(TURN), window, cx);
            cx.notify();
        }
    }

    /// Go towards the step that is asked for, for as long as `turn` says, and
    /// plan the next turn when that was too short.
    fn go_on(&mut self, turn: Option<Duration>, window: &mut Window, cx: &mut Context<Self>) {
        let started = Instant::now();
        let mut redraw: Option<Redraw> = None;
        while let Some((undo, gone, wanted)) =
            self.steps.as_ref().map(|s| (s.undo, s.gone, s.wanted))
            && gone != wanted
        {
            let further = gone < wanted;
            let touched = self.step(undo == further, cx);
            if let Some(steps) = &mut self.steps {
                match touched {
                    Some(_) if further => steps.gone += 1,
                    Some(_) => steps.gone -= 1,
                    // A step that can't be read back ends the list where the
                    // picture got to, with the way home still there.
                    None if further && gone > 0 => {
                        steps.names.truncate(gone);
                        steps.wanted = gone;
                    }
                    // With no way home, what the list would put back no
                    // longer fits the picture.
                    None => self.steps = None,
                }
            }
            redraw = match (redraw, touched) {
                (Some(before), Some(touched)) => Some(before.joined(touched)),
                (before, touched) => before.or(touched),
            };
            if turn.is_some_and(|turn| started.elapsed() >= turn) {
                break;
            }
        }
        if let Some(redraw) = redraw {
            self.redraw_touched(redraw, window, cx);
            cx.notify();
        }
        let Some(steps) = &mut self.steps else {
            self.follow_pixels(window, cx);
            return;
        };
        if steps.gone == steps.wanted || std::mem::replace(&mut steps.goes_on, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(steps) = &mut this.steps {
                    steps.goes_on = false;
                    this.go_on(Some(TURN), window, cx);
                }
            });
        })
        .detach();
    }

    /// Close the list and put everything back as it was. Says whether there was
    /// one.
    pub(super) fn leave_steps(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(steps) = &mut self.steps else {
            return false;
        };
        steps.wanted = 0;
        self.go_on(None, window, cx);
        if let Some(Steps { before, .. }) = self.steps.take() {
            self.viewport = before.viewport;
            self.crop = before.crop;
            self.crop_exact = before.crop_exact;
            self.outline = before.outline;
            self.marks = before.marks;
            self.cut = before.cut;
            self.quad = before.quad;
            self.text_at = before.text_at;
            if let Some(document) = self.document_mut() {
                document.stack_mut().set_active(before.layer);
            }
        }
        cx.notify();
        true
    }

    /// Close the list and stay after so many of its steps.
    fn take_steps(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(steps) = &mut self.steps else {
            return;
        };
        steps.wanted = count;
        self.go_on(None, window, cx);
        self.steps = None;
        self.follow_pixels(window, cx);
        cx.notify();
    }

    // What is drawn

    /// The arrow, with its list under it when that is open.
    pub(super) fn steps_button(&self, undo: bool, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (name, cmd, hint) = if undo {
            ("undo-steps", Cmd::Undo, "Undo history")
        } else {
            ("redo-steps", Cmd::Redo, "Redo history")
        };
        let usable = self.usable(cmd);
        let hint = self.why_dim(cmd).unwrap_or(hint);
        let open = self.steps.as_ref().filter(|steps| steps.undo == undo);
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id(name)
                    .debug_selector(move || name.to_string())
                    .w(px(ARROW))
                    .h(px(super::panels::BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(open.is_some(), |arrow| arrow.bg(hsla(p.selected)))
                    .when(usable, |arrow| {
                        arrow
                            .cursor_pointer()
                            .hover(|style| style.bg(hsla(p.hover)))
                            .active(|style| style.bg(hsla(p.selected)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_steps(undo, window, cx);
                            }))
                    })
                    // It would lie over the first row of the list.
                    .when(open.is_none(), |arrow| {
                        arrow.tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                    })
                    .child(
                        svg()
                            .path(icon("chevron-down"))
                            .size(px(10.))
                            .text_color(hsla(p.text))
                            .when(!usable, |drawing| drawing.opacity(0.3)),
                    ),
            )
            .children(open.map(|steps| {
                let list = anchored()
                    .snap_to_window()
                    .child(self.steps_list(steps, cx));
                div()
                    .absolute()
                    .top(px(super::panels::BUTTON + 2.))
                    .left(px(-super::panels::BUTTON))
                    .child(deferred(list))
            }))
    }

    fn steps_list(&self, steps: &Steps, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let rows = steps.names.iter().enumerate().map(|(index, name)| {
            let goes = index < steps.wanted;
            div()
                .id(("step", index))
                .debug_selector(move || format!("step.{index}"))
                .h(px(ROW))
                .px(px(10.))
                .flex()
                .flex_none()
                .items_center()
                .when(goes, |row| {
                    row.bg(hsla(p.selected)).text_color(hsla(p.accent))
                })
                .cursor_pointer()
                .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                    if *over {
                        this.show_step(index + 1, window, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.take_steps(index + 1, window, cx);
                }))
                .child(div().truncate().child(*name))
        });
        let height = (steps.names.len() as f32).min(MOST_ROWS) * ROW;
        div()
            .id("steps")
            .debug_selector(|| "steps".to_string())
            .occlude()
            // Beside the list the picture is as it was.
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                if !*over {
                    this.show_step(0, window, cx);
                }
            }))
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .bg(hsla(p.panel))
            .border_1()
            .border_color(hsla(p.input))
            .text_color(hsla(p.text))
            .text_size(px(12.))
            .child(
                div().h(px(height)).child(
                    div()
                        .id("steps-rows")
                        .size_full()
                        .flex()
                        .flex_col()
                        .children(rows)
                        .overflow_y_scrollbar(),
                ),
            )
            .child(
                div()
                    .h(px(ROW))
                    .px(px(10.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .border_t_1()
                    .border_color(hsla(p.line))
                    .text_color(hsla(p.muted))
                    .text_size(px(11.))
                    .child(sum(steps.undo, steps.wanted)),
            )
    }

    /// Under the open list and over everything else: a press beside the list
    /// closes it and does nothing more.
    pub(super) fn steps_cover(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.steps.as_ref()?;
        let cover = div().id("steps-cover").absolute().inset_0().occlude();
        Some(
            [MouseButton::Left, MouseButton::Right]
                .into_iter()
                .fold(cover, |cover, button| {
                    let close = cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.leave_steps(window, cx);
                    });
                    cover.on_mouse_down(button, close)
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::sum;
    use crate::settings::Settings;
    use crate::ui::window_tests::Window;
    use std::time::{Duration, Instant};

    /// A picture mirrored this many times, with no step but the newest kept in
    /// memory.
    fn mirrored(name: &str, times: usize) -> Window {
        let settings = Settings {
            undo_megabytes: 0,
            ..Settings::default()
        };
        let mut window = Window::new(name, settings);
        let path = window.folder.picture("a.png", 90, 70);
        window.open(path);
        for _ in 0..times {
            window.command("shift-h");
        }
        window
    }

    /// Delete what waits on the disk, once all of it is there.
    fn lose_scratch(window: &Window, count: usize) {
        let scratch = window.folder.0.join("scratch");
        let files = || std::fs::read_dir(&scratch).into_iter().flatten().flatten();
        let written = || files().filter(|file| file.metadata().is_ok_and(|m| m.len() > 0));
        let deadline = Instant::now() + Duration::from_secs(20);
        while written().count() < count {
            assert!(
                Instant::now() < deadline,
                "the steps never reached the disk"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // A file is there a moment before the step counts as written.
        std::thread::sleep(Duration::from_millis(100));
        for file in files() {
            std::fs::remove_file(file.path()).expect("a scratch file");
        }
    }

    fn notice(window: &mut Window) -> String {
        window.read(|this| this.notice.clone().unwrap_or_default().to_string())
    }

    #[test]
    fn a_step_lost_from_the_disk_is_told_in_the_status_bar() {
        let mut window = mirrored("steps-lost", 3);
        lose_scratch(&window, 2);
        window.command("z");
        window.command("z");
        assert!(notice(&mut window).starts_with("Couldn't read the older steps"));
        let left = window.read(|this| this.document().unwrap().history.behind().count());
        assert_eq!(left, 0);
    }

    #[test]
    fn a_list_of_steps_ends_at_the_one_that_is_lost() {
        let mut window = mirrored("steps-lost-list", 3);
        let start = window.read(|this| this.document().unwrap().stack().flat());
        lose_scratch(&window, 2);
        window.click("undo-steps");
        window.update(|this, window, cx| this.show_step(3, window, cx));
        let list = window.read(|this| {
            let steps = this.steps.as_ref().unwrap();
            (steps.gone, steps.names.len())
        });
        assert_eq!(list, (1, 1));
        window.keys("escape");
        assert!(window.read(|this| this.document().unwrap().stack().flat()) == start);
    }

    #[test]
    fn the_line_under_the_list_counts_the_steps() {
        assert!(sum(true, 0).starts_with("Rest on a step"));
        assert_eq!(sum(true, 1), "Undo 1 step");
        assert_eq!(sum(false, 12), "Redo 12 steps");
    }
}
