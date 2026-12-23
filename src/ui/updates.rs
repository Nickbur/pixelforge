//! The line about updates and the file types in Settings, General (spec UX-06,
//! UX-07), and About.

use super::Workbench;
use super::command::Cmd;
use super::theme::{MONO, hsla, palette};
use crate::associations::{self, Group};
use crate::update::{self, Available, Feed};
use gpui_kit::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const HOMEPAGE: &str = "https://burakov.net/projects/pixelforge/";

/// The notices of the crates in the program, and those of the libraries and the
/// models next to it.
const NOTICES: [(&str, &str); 2] = [
    ("THIRD-PARTY-NOTICES", "Licences of the Rust crates"),
    (
        "NATIVE-NOTICES",
        "Licences of the libraries and the AI models",
    ),
];

/// Where the question about a newer version stands.
#[derive(Clone, Debug, Default)]
pub(crate) enum Updates {
    #[default]
    NotAsked,
    Asking,
    Latest,
    Found(Box<Available>),
    Loading(String),
    Failed(String),
}

impl Updates {
    fn line(&self) -> String {
        match self {
            Updates::NotAsked => format!("This is version {VERSION}"),
            Updates::Asking => "Asking GitHub...".to_string(),
            Updates::Latest => format!("{VERSION} is the latest version"),
            Updates::Found(found) if !found.fits => {
                format!("Version {} is out, with other AI models", found.version)
            }
            Updates::Found(found) => format!("Version {} is out", found.version),
            Updates::Loading(version) => format!("Downloading version {version}..."),
            Updates::Failed(why) => format!("No update: {why}"),
        }
    }
}

/// A notices file of exactly this version. Both lie next to the program too.
fn notices_page(file: &str) -> String {
    format!(
        "{}/blob/v{VERSION}/{file}",
        env!("CARGO_PKG_REPOSITORY").trim_end_matches('/')
    )
}

impl Workbench {
    /// The check at start, when the user switched it on. Only a newer version
    /// is worth a word; what goes wrong goes to the log.
    pub fn check_at_start(&mut self, feed: Feed, cx: &mut Context<Self>) {
        if self.settings.updates {
            self.ask_for_update(feed, true, cx);
        }
    }

    pub(super) fn ask_for_update(&mut self, feed: Feed, quiet: bool, cx: &mut Context<Self>) {
        self.updates = Updates::Asking;
        cx.notify();
        let answer = cx.background_spawn(async move { update::check(&feed, VERSION) });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.updates = match answer {
                    Ok(Some(found)) => {
                        if quiet {
                            let version = &found.version;
                            let place = "Settings, General, has the button";
                            this.say(format!("Pixelforge {version} is out: {place}"), cx);
                        }
                        Updates::Found(Box::new(found))
                    }
                    Ok(None) => Updates::Latest,
                    Err(e) => {
                        log::warn!("no answer about updates: {e}");
                        if quiet {
                            Updates::NotAsked
                        } else {
                            Updates::Failed(e)
                        }
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Download the new version, check it, put it in place and quit; it opens
    /// by itself.
    fn install_update(&mut self, found: Available, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_lifted(window, cx);
        if self.is_changed() {
            self.updates = Updates::Failed("save the open picture first".into());
            return cx.notify();
        }
        self.updates = Updates::Loading(found.version.clone());
        cx.notify();
        let work = cx.background_spawn(async move {
            let bytes = update::download(&found)?;
            update::start_install(&found, bytes)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = work.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                // Changes made while it downloaded are asked about, as on any
                // other way out.
                Ok(()) => {
                    log::info!("the new version is being put in place");
                    this.run(Cmd::Close, window, cx);
                }
                Err(e) => {
                    log::warn!("the update was not installed: {e}");
                    this.updates = Updates::Failed(e);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What is known about a newer version, and the button that goes on.
    pub(super) fn updates_row(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let failed = matches!(self.updates, Updates::Failed(_));
        let button = match &self.updates {
            Updates::Asking | Updates::Loading(_) => None,
            Updates::Found(found) if found.fits && update::can_install() => {
                let found = found.as_ref().clone();
                let install = cx.listener(move |this, _, window, cx| {
                    this.install_update(found.clone(), window, cx);
                });
                Some(self.plain_button("Install and restart", install, cx))
            }
            Updates::Found(found) => {
                let page = update::release_page(&found.version);
                let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| cx.open_url(&page);
                Some(self.plain_button("Download page", open, cx))
            }
            _ => {
                let ask = cx.listener(|this, _, _, cx| {
                    this.ask_for_update(Feed::official(), false, cx);
                });
                Some(self.plain_button("Check now", ask, cx))
            }
        };
        div()
            .debug_selector(|| "updates".to_string())
            .min_h(px(26.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .min_w_0()
                    .text_color(hsla(if failed { p.danger } else { p.muted }))
                    .child(self.updates.line()),
            )
            .children(button)
    }

    /// What the switches of the file types do on this system.
    pub(super) fn types_note(&self, cx: &App) -> Div {
        let p = palette(cx);
        let note = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .text_color(hsla(p.muted));
        #[cfg(windows)]
        let note = note
            .child("These list Pixelforge in Open with. Windows lets only you pick the default.")
            .child(self.plain_button(
                "Pick the default",
                |_, _, cx| cx.open_url(&associations::choose_default()),
                cx,
            ));
        #[cfg(not(windows))]
        let note = note.child("Switched on, a double click in Finder opens them in Pixelforge.");
        note
    }

    /// Look again which file types are Pixelforge's: they can be changed
    /// outside.
    pub(super) fn refresh_types(&mut self) {
        self.types = associations::all_on();
    }

    pub(super) fn set_type(&mut self, group: Group, on: bool, cx: &mut Context<Self>) {
        self.dialog_error = associations::set(group, on)
            .inspect_err(|e| log::warn!("cannot change the file types: {e:#}"))
            .err()
            .map(|e| SharedString::from(format!("Not changed: {e}")));
        self.refresh_types();
        // macOS answers a moment later.
        cx.spawn(async move |this, cx| {
            let pause = std::time::Duration::from_millis(500);
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_types();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn about(&self, cx: &App) -> Div {
        let p = palette(cx);
        let link = |id: &'static str, text: &'static str, page: String| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .text_color(hsla(p.accent))
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.open_url(&page))
                .child(text)
        };
        let words = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(crate::config::PRODUCT_NAME),
            )
            .child(
                div()
                    .font_family(MONO)
                    .text_color(hsla(p.muted))
                    .child(VERSION),
            )
            .child("An image viewer with a built-in editor, by Mykola Burakov. Open source under MIT or Apache-2.0.")
            .child(link(
                "homepage",
                "burakov.net/projects/pixelforge",
                HOMEPAGE.to_string(),
            ))
            .children(
                NOTICES
                    .into_iter()
                    .map(|(file, text)| link(file, text, notices_page(file))),
            );
        div()
            .flex()
            .items_start()
            .gap(px(14.))
            .child(img(crate::assets::LOGO).size(px(64.)).flex_none())
            .child(words)
    }
}

#[cfg(test)]
mod tests {
    use super::{NOTICES, Updates, VERSION, notices_page};

    #[test]
    fn the_line_says_where_the_question_stands() {
        assert!(Updates::default().line().ends_with(VERSION));
        assert!(Updates::Asking.line().contains("GitHub"));
        assert!(Updates::Latest.line().starts_with(VERSION));
        assert!(Updates::Loading("1.2.0".into()).line().contains("1.2.0"));
        let failed = Updates::Failed("no connection to GitHub".into());
        assert_eq!(failed.line(), "No update: no connection to GitHub");
    }

    #[test]
    fn the_notices_are_those_of_this_version() {
        let page = notices_page(NOTICES[0].0);
        assert!(page.starts_with("https://github.com/Nickbur/pixelforge/blob/v"));
        assert!(page.ends_with("/THIRD-PARTY-NOTICES"));
    }
}
