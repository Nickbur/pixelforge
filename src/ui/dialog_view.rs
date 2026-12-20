//! The dialogs over the window: Save as, Resize, Canvas size, the metadata
//! fields, Settings, About and the question about unsaved changes.

use super::Workbench;
use super::command::keyed;
use super::dialogs::{ABOUT_PAGE, Dialog, GENERAL_PAGE, KEYBOARD_PAGE, SETTINGS};
use super::run::dialog_sections;
use super::theme::{hsla, palette};
use crate::picture::human_size;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl Workbench {
    pub(super) fn dialog_view(
        &mut self,
        dialog: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        self.room = None;
        let (title, accept, width) = match &dialog {
            Dialog::Save => ("Save as", "Save", 400.),
            Dialog::Resize => ("Resize", "Resize", 360.),
            Dialog::Canvas => ("Canvas size", "Change size", 360.),
            Dialog::Metadata => ("Metadata", "Save", 440.),
            Dialog::Settings(_) => ("Settings", "Done", 640.),
            Dialog::About => ("About", "Close", 360.),
            Dialog::Unsaved(_) => ("Unsaved changes", "Save...", 400.),
        };
        let body = match &dialog {
            Dialog::Settings(page) => self.settings_view(*page, window, cx),
            Dialog::About => div().p(px(16.)).child(self.about(cx)),
            Dialog::Unsaved(_) => div().p(px(16.)).child(self.unsaved_question()),
            _ => {
                let format = self.values.index("save.format");
                let mut body = div().p(px(16.)).flex().flex_col().gap(px(10.));
                for section in dialog_sections(&dialog, format) {
                    body = body.child(self.section(section, window, cx));
                }
                if dialog == Dialog::Save {
                    if let Some(format) = self.drops_layers() {
                        body = body.child(div().child(format!(
                            "{format} has no layers: the file gets the picture as it looks. PSD keeps them."
                        )));
                    }
                    body = body.child(self.file_size_line(cx));
                }
                body
            }
        };
        let quiet = matches!(dialog, Dialog::Settings(_) | Dialog::About);
        let buttons = div()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(hsla(p.line))
            .children(self.dialog_error.clone().map(|error| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(hsla(p.danger))
                    .child(error)
            }))
            .when(self.dialog_error.is_none(), |row| row.child(div().flex_1()))
            .when_some(
                match &dialog {
                    Dialog::Unsaved(then) => Some(then.clone()),
                    _ => None,
                },
                |row, then| {
                    row.child(self.plain_button(
                        "Don't save",
                        cx.listener(move |this, _, window, cx| {
                            this.discard(then.clone(), window, cx);
                        }),
                        cx,
                    ))
                },
            )
            .when(!quiet, |row| {
                row.child(self.plain_button(
                    "Cancel",
                    cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
                    cx,
                ))
            })
            .child(self.main_button(
                accept,
                cx.listener(move |this, _, window, cx| this.accept(dialog.clone(), window, cx)),
                cx,
            ));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(p.display).opacity(0.6))
            .key_context("Dialog")
            .track_focus(&self.dialog_focus)
            .child(
                div()
                    .debug_selector(|| "dialog".to_string())
                    .w(px(width))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .bg(hsla(p.panel))
                    .border_1()
                    .border_color(hsla(p.input))
                    .child(
                        div()
                            .h(px(38.))
                            .px(px(16.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .border_b_1()
                            .border_color(hsla(p.line))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(body.min_h_0())
                    .child(buttons.flex_none()),
            )
    }

    fn unsaved_question(&self) -> String {
        let name = self
            .document()
            .map(|document| document.picture.name())
            .unwrap_or_default();
        format!("{name} was changed. Save the changes?")
    }

    /// How large the file will be with the options now set (spec 9.2).
    fn file_size_line(&self, cx: &App) -> Div {
        let p = palette(cx);
        let wanted = self.counted_now();
        let (_, ending) = wanted.options.format().names();
        let text = match self.counted {
            Some((made, Some(size))) if made == wanted => human_size(size),
            Some((made, None)) if made == wanted => "unknown".to_string(),
            _ => "counting...".to_string(),
        };
        div()
            .flex()
            .justify_between()
            .child(
                div()
                    .text_color(hsla(p.muted))
                    .child(format!("Size of the .{ending} file")),
            )
            .child(div().child(text))
    }

    fn settings_view(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let pages = SETTINGS.iter().enumerate().map(|(index, (name, _))| {
            let active = index == page;
            div()
                .id(("settings-page", index))
                .debug_selector(move || format!("settings-page.{index}"))
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .when(active, |row| {
                    row.bg(hsla(p.selected)).text_color(hsla(p.accent))
                })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(hsla(p.hover))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::Settings(index));
                    this.dialog_error = None;
                    cx.notify();
                }))
                .child(*name)
        });
        let side = div()
            .w(px(140.))
            .h_full()
            .flex_none()
            .py(px(8.))
            .flex()
            .flex_col()
            .bg(hsla(p.strip))
            .border_r_1()
            .border_color(hsla(p.line))
            .children(pages);
        let mut body = div()
            .id("settings-body")
            .p(px(16.))
            .pr(px(22.))
            .flex()
            .flex_col()
            .gap(px(18.));
        match page {
            KEYBOARD_PAGE => {
                let rows = keyed().into_iter().map(|(cmd, keys)| {
                    let waits = self.recording.as_ref().is_some_and(|(of, _)| *of == cmd);
                    let text = if waits {
                        "Press the keys, or Backspace for none".to_string()
                    } else {
                        keys
                    };
                    div()
                        .id(SharedString::from(cmd.name()))
                        .debug_selector(move || format!("key.{}", cmd.name()))
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|style| style.bg(hsla(p.hover)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.record_keys(cmd, window, cx);
                        }))
                        .child(cmd.label().trim_end_matches("..."))
                        .child(
                            div()
                                .text_color(hsla(if waits { p.accent } else { p.muted }))
                                .child(text),
                        )
                });
                body = body
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_color(hsla(p.muted))
                                    .child("Click a command to give it another key."),
                            )
                            .child(self.plain_button(
                                "Standard keys",
                                cx.listener(|this, _, _, cx| this.standard_keys(cx)),
                                cx,
                            )),
                    )
                    .child(div().flex().flex_col().children(rows));
            }
            ABOUT_PAGE => body = body.child(self.about(cx)),
            _ => {
                for (index, section) in dialog_sections(&Dialog::Settings(page), 0)
                    .into_iter()
                    .enumerate()
                {
                    let mut part = self.section(section, window, cx);
                    if page == GENERAL_PAGE {
                        part = match index {
                            0 => part.child(self.updates_row(cx)),
                            _ => part.child(self.types_note(cx)),
                        };
                    }
                    body = body.child(part);
                }
            }
        }
        div().flex().h(px(360.)).child(side).child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(body.size_full().overflow_y_scrollbar()),
        )
    }
}
