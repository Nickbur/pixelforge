//! Everything around the picture: the toolbar, the tool panel with its
//! sub-panel, the Info panel, the frame bar and the status bar.

use super::command::{Cmd, Run, WINDOW};
use super::controls::{Pick, PickFont, plain, sample};
use super::guides::Side;
use super::palettes::Swatch;
use super::steps::ARROW;
use super::theme::{MONO, hsla, palette, tabular_numbers};
use super::tools::{GROUPS, Tool};
use super::viewport::{Fit, percent};
use super::{Drag, Shown, Workbench};
use crate::engine::warp::is_convex;
use crate::picture::{Kind, colour, human_size};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const MENU_HEIGHT: f32 = 26.;
const TOOLBAR_HEIGHT: f32 = 40.;
const STATUS_HEIGHT: f32 = 24.;
/// The whole of a long message of the status bar wraps at this width.
const NOTICE_WIDTH: f32 = 420.;
pub(super) const BUTTON: f32 = 32.;
const TOOL: f32 = 28.;
/// The colour wells under the tools, with a little air above them.
const WELLS: f32 = 32.;
/// The small button under the wells: one column of tools or two.
const FOLD: f32 = 18.;
/// The right margin in the left panel: the scrollbar lies in it, not over the
/// values.
pub(super) const PANEL_RIGHT: f32 = 18.;

/// The toolbar's groups, the switch of the editor first and then in the order of
/// XnView: how soon a button gives way in a narrow window (0 stays the longest),
/// its command and its icon. Each is in the menus too.
const TOOLBAR: [&[(u8, Cmd, &str)]; 7] = [
    &[(0, Cmd::Editor, "edit")],
    &[(0, Cmd::Open, "open"), (0, Cmd::Save, "save")],
    &[(3, Cmd::Undo, "undo"), (3, Cmd::Redo, "redo")],
    &[
        (4, Cmd::Resize, "resize"),
        (2, Cmd::RotateLeft, "rotate-left"),
        (2, Cmd::RotateRight, "rotate-right"),
        (2, Cmd::FlipHorizontal, "flip-h"),
        (2, Cmd::FlipVertical, "flip-v"),
        (4, Cmd::AutoColour, "auto"),
        (4, Cmd::CutOut, "cutout"),
    ],
    // The zoom stands as a number after the first one.
    &[
        (1, Cmd::ZoomOut, "zoom-out"),
        (1, Cmd::ZoomIn, "zoom-in"),
        (1, Cmd::ZoomFit, "fit"),
        (1, Cmd::ZoomActual, "actual"),
    ],
    &[
        (0, Cmd::Previous, "previous"),
        (0, Cmd::Next, "next"),
        (5, Cmd::Slideshow, "slideshow"),
        (5, Cmd::Info, "info"),
    ],
    &[
        (5, Cmd::FullScreen, "fullscreen"),
        (5, Cmd::Compare, "compare"),
        (5, Cmd::Rulers, "ruler"),
    ],
];

/// The room the toolbar's margins take.
const MARGINS: f32 = 8.;
const GROUP_GAP: f32 = 13.;
/// "66.7%" and "3200%" fit, so the buttons stay in place while zooming.
const ZOOM_WIDTH: f32 = 50.;

/// The groups with the buttons that fit into `width`, the least needed ones
/// left out first.
fn fitting(width: f32) -> Vec<Vec<(Cmd, &'static str)>> {
    let up_to = |most: u8| -> Vec<Vec<(Cmd, &'static str)>> {
        TOOLBAR
            .iter()
            .map(|group| {
                let stay = group.iter().filter(|(rank, ..)| *rank <= most);
                stay.map(|(_, cmd, icon)| (*cmd, *icon)).collect::<Vec<_>>()
            })
            .filter(|group| !group.is_empty())
            .collect()
    };
    let room = |groups: &[Vec<(Cmd, &str)>]| -> f32 {
        let buttons: usize = groups.iter().map(Vec::len).sum();
        let listed = |(cmd, _): &&(Cmd, &str)| matches!(cmd, Cmd::Undo | Cmd::Redo);
        let arrows = groups.iter().flatten().filter(listed).count() as f32 * ARROW;
        arrows + buttons as f32 * BUTTON + groups.len() as f32 * GROUP_GAP + ZOOM_WIDTH + MARGINS
    };
    (1..=5)
        .rev()
        .map(up_to)
        .find(|groups| room(groups) <= width)
        .unwrap_or_else(|| up_to(0))
}

/// Whether the tool panel has room for a single column in `height`. Paint
/// programs fold theirs in a low window too.
fn one_column_fits(height: f32) -> bool {
    let tools: usize = GROUPS.iter().map(|group| group.len()).sum();
    // The button of the layers stands over the wells behind a line of its own.
    let rows = tools + 1;
    let gaps = GROUPS.len() as f32 * 9. + 10.;
    rows as f32 * TOOL + gaps + WELLS + FOLD <= height
}

impl Workbench {
    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let width = f32::from(window.viewport_size().width);
        let mut bar = div()
            .w_full()
            .h(px(TOOLBAR_HEIGHT))
            .px(px(4.))
            .flex()
            .flex_none()
            .items_center()
            .bg(hsla(p.strip))
            .border_b_1()
            .border_color(hsla(p.line));
        for (index, group) in fitting(width).into_iter().enumerate() {
            if index > 0 {
                bar = bar.child(div().w(px(1.)).h(px(20.)).mx(px(6.)).bg(hsla(p.line)));
            }
            for (cmd, drawing) in group {
                let active = match cmd {
                    Cmd::Editor => self.editor,
                    Cmd::Info => self.info,
                    Cmd::Rulers => self.settings.rulers,
                    Cmd::ZoomFit => self.document().is_some() && self.viewport.fit() == Fit::Whole,
                    Cmd::Compare => self.compare.is_some(),
                    _ => false,
                };
                bar = bar.child(self.icon_button(cmd, drawing, active, BUTTON, cx));
                bar = match cmd {
                    Cmd::ZoomOut => bar.child(self.zoom_number(cx)),
                    Cmd::Undo | Cmd::Redo => bar.child(self.steps_button(cmd == Cmd::Undo, cx)),
                    _ => bar,
                };
            }
        }
        bar
    }

    /// The zoom between the minus and the plus.
    fn zoom_number(&self, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .debug_selector(|| "zoom".to_string())
            .w(px(ZOOM_WIDTH))
            .h(px(16.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_r_1()
            .border_color(hsla(p.line))
            .font_features(tabular_numbers())
            .when(self.document().is_none(), |number| number.opacity(0.3))
            .child(percent(self.viewport.zoom()))
    }

    fn tool_panel(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let free = one_column_fits(self.work_height(window));
        let two = !free || self.settings.two_columns;
        let width = if two { 2. * TOOL } else { TOOL };
        let mut panel = div()
            .w(px(self.tool_strip_width(window)))
            .h_full()
            .p(px(5.))
            .flex()
            .flex_col()
            .flex_none()
            .bg(hsla(p.strip))
            .border_r_1()
            .border_color(hsla(p.line));
        let line = || div().h(px(1.)).my(px(4.)).bg(hsla(p.line));
        for (index, group) in GROUPS.iter().enumerate() {
            if index > 0 {
                panel = panel.child(line());
            }
            panel = panel.child(
                div().flex().flex_wrap().w(px(width)).children(
                    group
                        .iter()
                        .map(|tool: &Tool| {
                            let active = self.tool == tool.id;
                            self.icon_button(Cmd::Tool(tool.id), tool.icon, active, TOOL, cx)
                        })
                        .collect::<Vec<_>>(),
                ),
            );
        }
        // Not tools, so they stand apart at the bottom, in the middle of the
        // panel however many columns it has.
        let middle = || div().pl(px((width - 28.) / 2.)).flex_none();
        let layers = self.shows_layers();
        let layers = self.icon_button(Cmd::Layers, "layers", layers, TOOL, cx);
        panel
            .child(div().flex_1())
            .child(line())
            .child(middle().child(layers))
            .child(middle().pt(px(4.)).child(self.colour_wells(cx)))
            .child(self.fold_button(two, free, cx))
    }

    /// One column of tools or two. In a window too low for one (`free` is
    /// false) it stays dim and says why.
    fn fold_button(&self, two: bool, free: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let (drawing, hint) = match (free, two) {
            (false, _) => ("narrow", "One column needs a taller window"),
            (true, true) => ("narrow", "One column of tools"),
            (true, false) => ("widen", "Two columns of tools"),
        };
        div()
            .id("fold")
            .debug_selector(|| "fold".to_string())
            .w_full()
            .h(px(FOLD - 4.))
            .mt(px(4.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .when(free, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(hsla(p.hover)))
                    .active(|style| style.bg(hsla(p.selected)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.two_columns = !this.settings.two_columns;
                        this.save_settings();
                        cx.notify();
                    }))
            })
            .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
            .child(
                svg()
                    .path(crate::assets::icon(drawing))
                    .size(px(12.))
                    .text_color(hsla(p.muted))
                    .when(!free, |drawing| drawing.opacity(0.3)),
            )
    }

    /// The height between the toolbar and the status bar.
    pub(super) fn work_height(&self, window: &Window) -> f32 {
        let menus = if self.menu_bar.is_some() {
            MENU_HEIGHT
        } else {
            0.
        };
        f32::from(window.viewport_size().height) - menus - TOOLBAR_HEIGHT - STATUS_HEIGHT
    }

    /// The tools with their margins and the line beside them.
    pub(super) fn tool_strip_width(&self, window: &Window) -> f32 {
        let two = self.settings.two_columns || !one_column_fits(self.work_height(window));
        if two { 2. * TOOL + 11. } else { TOOL + 11. }
    }

    /// The upper part of the left panel: its heading, and what scrolls under it.
    fn sub_panel(&self, title: impl Into<SharedString>, cx: &App) -> (Div, Stateful<Div>) {
        let p = palette(cx);
        let frame = div()
            .debug_selector(|| "sub-panel".to_string())
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(32.))
                    .px(px(12.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().truncate().child(title.into())),
            );
        let body = div()
            .id("sub-panel-body")
            .flex()
            .flex_col()
            .gap(px(18.))
            .p(px(12.))
            .pr(px(PANEL_RIGHT));
        (frame, body)
    }

    /// The settings and commands of the active tool, in a panel this wide.
    pub(super) fn tool_settings(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.room = Some(width - 12. - PANEL_RIGHT);
        self.show_crop_size(window, cx);
        let tool = self.tool.get();
        if tool.id == super::tools::ToolId::Move {
            self.show_move_values();
        }
        let p = palette(cx);
        let (frame, mut body) = self.sub_panel(tool.label, cx);
        if tool.id.changes_layer()
            && let Some(why) = self.thin_layer()
        {
            body = body.child(
                div()
                    .debug_selector(|| "thin-layer".to_string())
                    .text_size(px(11.))
                    .child(why),
            );
        }
        for section in tool.sections {
            body = body.child(self.section(section, window, cx));
        }
        frame
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(body.size_full().overflow_y_scrollbar()),
            )
            .when(tool.applies, |frame| {
                frame.child(
                    div()
                        .p(px(12.))
                        .pr(px(PANEL_RIGHT))
                        .flex()
                        .flex_none()
                        .gap(px(8.))
                        .border_t_1()
                        .border_color(hsla(p.line))
                        .child(self.text_button("Reset", Cmd::Reset, cx))
                        .child(div().flex_1())
                        .child(self.main_button(
                            "Apply",
                            cx.listener(|this, _, window, cx| this.run(Cmd::Apply, window, cx)),
                            cx,
                        )),
                )
            })
    }

    /// What is known about the picture (spec 8).
    pub(super) fn info_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let histogram = self.histogram_section(window, cx);
        let (frame, mut body) = self.sub_panel("Info", cx);
        let Some(document) = self.document() else {
            return frame.child(
                body.text_color(hsla(p.muted))
                    .child("Open a picture to see its size, histogram and EXIF."),
            );
        };
        let picture = &document.picture;
        let (width, height) = document.stack().size();
        let clear = document.stack().is_clear();
        let megapixels = f64::from(width) * f64::from(height) / 1e6;
        let mut facts = vec![
            ("Name".to_string(), picture.name()),
            (
                "Folder".to_string(),
                picture
                    .path
                    .parent()
                    .map(|folder| folder.display().to_string())
                    .unwrap_or_default(),
            ),
            ("Format".to_string(), picture.format.to_string()),
            ("File size".to_string(), human_size(picture.file_size)),
            ("Pixels".to_string(), format!("{width} x {height}")),
            (
                "Megapixels".to_string(),
                if megapixels < 0.1 {
                    "under 0.1".to_string()
                } else {
                    format!("{megapixels:.1}")
                },
            ),
            (
                "Alpha channel".to_string(),
                if clear { "Yes" } else { "No" }.to_string(),
            ),
        ];
        if let Some(dpi) = picture.details.dpi {
            facts.push(("Resolution".to_string(), format!("{dpi:.0} dpi")));
        }
        let profile = picture.details.icc.as_deref();
        facts.push((
            "Colors".to_string(),
            profile
                .and_then(|icc| colour::name(icc))
                .unwrap_or_else(|| "sRGB".to_string()),
        ));
        for (name, count) in [
            ("Frames", document.frames.len()),
            ("Layers", document.stack().layers().len()),
        ] {
            if count > 1 {
                facts.push((name.to_string(), count.to_string()));
            }
        }
        let exif = picture.rows();
        let changes: Vec<&str> = document.history.labels().collect();
        let rows = |rows: Vec<(String, String)>| {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(rows.into_iter().enumerate().map(|(index, (name, value))| {
                    // A folder is cut in the middle; resting on it shows it whole.
                    let folder = name == "Folder";
                    let measured = folder || name == "Pixels";
                    let whole = SharedString::from(value.clone());
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(84.))
                                .flex_none()
                                .text_color(hsla(p.muted))
                                .truncate()
                                .child(name),
                        )
                        .child(
                            div()
                                .id(index)
                                .flex_1()
                                .min_w_0()
                                .when(measured, |text| text.font_family(MONO).text_size(px(11.)))
                                .when(folder, |text| {
                                    text.overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_middle()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(whole.clone()).build(window, cx)
                                        })
                                })
                                .child(value),
                        )
                }))
        };
        let heading = |text: &'static str| div().font_weight(FontWeight::MEDIUM).child(text);
        body = body.child(rows(facts)).child(histogram).child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(heading("EXIF"))
                .map(|section| {
                    if exif.is_empty() {
                        section.child(
                            div()
                                .text_color(hsla(p.muted))
                                .child("This file has no EXIF."),
                        )
                    } else {
                        section.child(rows(exif))
                    }
                })
                .child(div().flex().child(self.text_button(
                    "Edit metadata...",
                    Cmd::EditMetadata,
                    cx,
                ))),
        );
        if !changes.is_empty() {
            let list = changes.join(", ");
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(heading("Changes"))
                    .child(div().text_color(hsla(p.muted)).child(list)),
            );
        }
        frame.child(
            div()
                .flex_1()
                .min_h_0()
                .child(body.size_full().overflow_y_scrollbar()),
        )
    }

    /// Play, step and save under an animation or a file with pages.
    fn frame_bar(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let document = self.document()?;
        let count = document.frames.len();
        let kind = document.picture.kind;
        if count < 2 {
            return None;
        }
        let (frame, playing) = (document.frame, document.playing);
        let page = if kind == Kind::Pages { "Page" } else { "Frame" };
        let bar = div()
            .w_full()
            .h(px(36.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .bg(hsla(p.strip))
            .border_t_1()
            .border_color(hsla(p.line))
            .child(self.icon_button(Cmd::FrameBack, "step-back", false, 28., cx))
            .when(kind == Kind::Animation, |bar| {
                let drawing = if playing { "pause" } else { "play" };
                bar.child(self.icon_button(Cmd::PlayPause, drawing, false, 28., cx))
            })
            .child(self.icon_button(Cmd::FrameForward, "step-forward", false, 28., cx))
            .child(div().flex_1().mx(px(8.)).child(self.slider(
                "frames.at",
                plain(1., count as f32, ""),
                frame as f32 + 1.,
                cx,
            )))
            .child(
                div()
                    .w(px(104.))
                    .flex_none()
                    .text_center()
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .child(format!("{page} {} / {count}", frame + 1)),
            )
            .when(kind == Kind::Animation, |bar| {
                let speed = ["1x speed", "2x speed", "0.5x speed"][self.speed];
                bar.child(self.text_button(speed, Cmd::Speed, cx))
            })
            .child(self.text_button("Save frame...", Cmd::SaveFrame, cx));
        Some(bar)
    }

    /// Under two compared pictures.
    fn compare_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let compare = self.compare.as_ref()?;
        let (first, second) = (
            self.document()?.picture.name(),
            compare.document.picture.name(),
        );
        let label = if compare.show_difference {
            "Side by side"
        } else {
            "Difference"
        };
        let name = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(hsla(p.muted))
                .child(text)
        };
        let half = || {
            div()
                .flex_1()
                .min_w_0()
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
        };
        let hint = if cfg!(target_os = "macos") {
            "Option and drag lines them up"
        } else {
            "Alt and drag lines them up"
        };
        // Each name stands under its picture.
        Some(
            div()
                .w_full()
                .h(px(36.))
                .flex()
                .flex_none()
                .items_center()
                .bg(hsla(p.strip))
                .border_t_1()
                .border_color(hsla(p.line))
                .child(
                    half()
                        .child(name(first))
                        .child(div().text_color(hsla(p.muted)).child(hint)),
                )
                .child(
                    half()
                        .child(name(second))
                        .child(self.text_button(label, Cmd::Difference, cx))
                        .child(self.text_button("Stop comparing", Cmd::Compare, cx)),
                ),
        )
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let mono = |text: String| div().flex_none().font_family(MONO).child(text);
        let mut bar = div()
            .debug_selector(|| "status".to_string())
            .w_full()
            .h(px(STATUS_HEIGHT))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .bg(hsla(p.body))
            .border_t_1()
            .border_color(hsla(p.line))
            .text_size(px(11.))
            .text_color(hsla(p.muted));
        let (place, total) = self.siblings.place();
        if total > 0 && !matches!(self.shown, Shown::Nothing) {
            bar = bar.child(mono(format!("{place} / {total}")));
        }
        // A task with what waits behind it, and a notice, take the middle;
        // otherwise what the pointer is on.
        if let Some(task) = &self.task {
            bar = bar
                .child(self.task_view(task.label.clone(), task.done, task.job.is_some(), cx))
                .children(self.queue_view(cx));
        }
        if let Some(notice) = &self.notice {
            // A long file name can push the advice off the line.
            let whole = notice.clone();
            bar = bar.child(
                div()
                    .id("notice")
                    .debug_selector(|| "notice".to_string())
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(p.text))
                    .tooltip(move |window, cx| {
                        let whole = whole.clone();
                        Tooltip::element(move |_, _| {
                            div()
                                .debug_selector(|| "whole-notice".to_string())
                                .child(whole.clone())
                        })
                        .max_w(px(NOTICE_WIDTH))
                        .build(window, cx)
                    })
                    .child(notice.clone()),
            );
        } else if self.task.is_none()
            && let Some(((x, y), colour)) = self.under_pointer()
        {
            bar = bar.child(mono(format!("{x}, {y}"))).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(sample(colour, cx))
                    .child(mono(Self::colour_words(colour))),
            );
        }
        bar = bar.child(div().flex_1());
        if let Some(document) = self.document() {
            let (width, height) = document.stack().size();
            bar = bar
                .child(mono(format!("{width} x {height}")))
                .child(div().flex_none().child(format!(
                    "{}, {}",
                    document.picture.format,
                    human_size(document.picture.file_size)
                )))
                .child(mono(percent(self.viewport.zoom())));
        }
        bar
    }

    fn task_view(
        &self,
        label: String,
        done: Option<f32>,
        cancellable: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(hsla(p.text))
            .child(match done {
                Some(done) => format!("{label}, {:.0}%", done * 100.),
                None => format!("{label}..."),
            })
            .children(done.map(|done| {
                div()
                    .w(px(120.))
                    .h(px(6.))
                    .border_1()
                    .border_color(hsla(p.input))
                    .child(div().h_full().w(relative(done)).bg(hsla(p.accent)))
            }))
            .when(cancellable, |row| {
                row.child(
                    status_link("cancel-task", "Cancel", cx).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run(Cmd::CancelTask, window, cx);
                        },
                    )),
                )
            })
    }

    /// What waits for the task in the status bar (spec UX-04).
    fn queue_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let words = self.queue_words()?;
        let clear = cx.listener(|this, _, _, cx| {
            this.waiting.clear();
            cx.notify();
        });
        Some(
            div()
                .debug_selector(|| "queue".to_string())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(words)
                .child(status_link("clear-queue", "Clear queue", cx).on_click(clear)),
        )
    }
}

/// A word of the status bar that can be clicked.
fn status_link(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .px(px(6.))
        .text_color(hsla(p.accent))
        .cursor_pointer()
        .hover(|style| style.bg(hsla(p.hover)))
        .child(label)
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        // Full screen shows the picture and nothing else (spec VW-05).
        let bare = window.is_fullscreen();
        let side = if bare {
            None
        } else {
            self.side_panel(window, cx)
        };
        let frames = if bare { None } else { self.frame_bar(cx) };
        let compared = if bare { None } else { self.compare_bar(cx) };
        let dialog = self
            .dialog
            .clone()
            .map(|dialog| self.dialog_view(dialog, window, cx));
        div()
            .key_context(WINDOW)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, Run(cmd): &Run, window, cx| this.run(*cmd, window, cx)))
            .on_action(cx.listener(|this, pick: &Pick, window, cx| this.pick(pick, window, cx)))
            .on_action(cx.listener(|this, pick: &PickFont, _, cx| this.pick_font(pick, cx)))
            .on_action(cx.listener(|this, swatch: &Swatch, _, cx| this.change_swatch(swatch, cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(hsla(p.body))
            .text_color(hsla(p.text))
            .text_size(px(12.))
            .when(!bare, |window_view| {
                window_view
                    .children(self.menu_bar.clone().map(|menus| {
                        div()
                            .w_full()
                            .h(px(MENU_HEIGHT))
                            .flex_none()
                            .bg(hsla(p.strip))
                            .child(menus)
                    }))
                    .child(self.toolbar(window, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .when(self.editor && !bare, |row| {
                        row.child(self.tool_panel(window, cx))
                    })
                    .children(side)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .map(|column| {
                                if bare || !self.settings.rulers || self.document().is_none() {
                                    return column.child(self.canvas_view(bare, cx));
                                }
                                column
                                    .child(self.ruler(Side::Top, cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .w_full()
                                            .flex()
                                            .child(self.ruler(Side::Left, cx))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h_full()
                                                    .flex()
                                                    .flex_col()
                                                    .child(self.canvas_view(false, cx)),
                                            )
                                            .child(self.ruler(Side::Right, cx)),
                                    )
                                    .child(self.ruler(Side::Bottom, cx))
                            })
                            .children(frames)
                            .children(compared),
                    ),
            )
            .when(!bare, |window_view| window_view.child(self.status_bar(cx)))
            .children(self.steps_cover(cx))
            .children(dialog)
            .children(self.drag_cover())
            .child(drag_tracker(cx.entity()))
    }
}

/// While something is dragged the pointer is followed wherever it goes, and
/// the drag ends wherever the button comes up: a listener on an element hears
/// the pointer only over that element.
fn drag_tracker(workbench: Entity<Workbench>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let moving = workbench.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                moving.update(cx, |this, cx| {
                    let Some(drag) = this.drag else {
                        return;
                    };
                    if event.pressed_button.is_some() {
                        this.drag_to(drag, event.position, event.modifiers.shift, window, cx);
                    } else {
                        // The button came up where the window heard nothing.
                        this.end_drag(window, cx);
                    }
                });
            });
            let releasing = workbench.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    releasing.update(cx, |this, cx| this.end_drag(window, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

impl Workbench {
    /// A command or another picture comes while the mouse holds something: it
    /// ends first, as when the button comes up, so that nothing goes on with a
    /// place on a picture or in a list that is about to change.
    pub(super) fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag {
            // The menu answers a click, and this is none.
            Some(Drag::Press(_)) => self.drag = None,
            _ => self.end_drag(window, cx),
        }
        // Another button pressed meanwhile takes the drag and leaves the stroke.
        self.end_stroke(window, cx);
    }

    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            match drag {
                Drag::Select(_, how) => self.finish_outline(how, window, cx),
                Drag::Press(_) => self.canvas_menu(window, cx),
                Drag::Mark(_, how) => self.finish_mark(how, window, cx),
                // A click beside the frame.
                Drag::Draw(_) => self.prepare_crop(),
                Drag::Crop { .. } => self.finish_frame(cx),
                Drag::Paint => self.end_stroke(window, cx),
                Drag::Line(_) => self.end_line(window, cx),
                Drag::Corner(_) if self.quad.is_some_and(|quad| !is_convex(quad)) => {
                    self.say("The four corners must not cross", cx);
                }
                Drag::Guide(index) => self.drop_guide(index),
                Drag::Layer(from) => self.drop_layer(from, window, cx),
                Drag::Slider("layer.opacity") => self.keep_opacity(window, cx),
                Drag::Edge | Drag::Divider => self.save_settings(),
                Drag::Frame(_) => {
                    if let Some((from, to)) = self.line.take() {
                        let by = ((to.0 - from.0).round(), (to.1 - from.1).round());
                        self.move_frame(by, window, cx);
                    }
                }
                _ => {}
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    // Named imports: the glob of GPUI brings its own `test` attribute along.
    use super::{Cmd, MENU_HEIGHT, STATUS_HEIGHT, TOOLBAR_HEIGHT, fitting, one_column_fits};
    use crate::assets::has_icon;

    #[test]
    fn a_narrow_toolbar_keeps_what_is_needed_most() {
        let shown = |width| -> Vec<_> { fitting(width).into_iter().flatten().collect() };
        let commands =
            |width| -> Vec<Cmd> { shown(width).into_iter().map(|(cmd, _)| cmd).collect() };
        assert_eq!(commands(1280.).len(), 23);
        let narrower = commands(700.);
        assert!(narrower.contains(&Cmd::RotateLeft) && !narrower.contains(&Cmd::Slideshow));
        assert_eq!(
            commands(200.),
            [Cmd::Editor, Cmd::Open, Cmd::Save, Cmd::Previous, Cmd::Next]
        );
        for (_, drawing) in shown(2000.) {
            assert!(has_icon(drawing), "{drawing}");
        }
    }

    #[test]
    fn a_low_window_folds_the_tools_into_two_columns() {
        // A new window is 930 high with its title bar, and on Windows it has a
        // menu row too.
        assert!(one_column_fits(
            930. - 32. - MENU_HEIGHT - TOOLBAR_HEIGHT - STATUS_HEIGHT
        ));
        assert!(!one_column_fits(500.));
    }
}
