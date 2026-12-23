//! The swatches (spec PT-09) and the colour picked from anywhere on the screen
//! (PT-08).

use super::controls::SWATCHES;
use super::files::{Question, ask_for_file, ask_for_place};
use super::{Workbench, pointer};
use crate::engine::palette;
use crate::picture::encode::{self, Failure};
use crate::picture::stats;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;
use image::Rgba;

/// Colours taken from a picture.
const FROM_PICTURE: usize = 24;

/// What the menu of a swatch does.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = pixelforge, no_json)]
pub struct Swatch(pub usize, pub Deed);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deed {
    Replace,
    Add,
    Remove,
    Standard,
}

impl Workbench {
    /// The palette in use: the user's own, or the standard one.
    pub(super) fn colours(&self) -> Vec<Rgba<u8>> {
        let own: Vec<_> = self
            .settings
            .palette
            .iter()
            .filter_map(|text| stats::parse_hex(text))
            .collect();
        if own.is_empty() {
            SWATCHES
                .iter()
                .map(|hex| {
                    let [_, r, g, b] = hex.to_be_bytes();
                    Rgba([r, g, b, 255])
                })
                .collect()
        } else {
            own
        }
    }

    fn use_colours(&mut self, colours: &[Rgba<u8>], cx: &mut Context<Self>) {
        self.settings.palette = colours.iter().map(|colour| stats::hex(*colour)).collect();
        self.save_settings();
        cx.notify();
    }

    pub(super) fn swatch_menu(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let item = |menu: NativeMenu, label: &str, deed| {
            menu.menu(label.to_string(), Box::new(Swatch(index, deed)))
        };
        let menu = item(
            NativeMenu::new(),
            "Put the foreground color here",
            Deed::Replace,
        );
        let menu = item(menu, "Add the foreground color", Deed::Add);
        let menu = item(menu, "Remove this color", Deed::Remove);
        let menu = item(
            menu.separator(),
            "Back to the standard colors",
            Deed::Standard,
        );
        menu.show(window.mouse_position(), window, cx);
    }

    pub(super) fn change_swatch(&mut self, swatch: &Swatch, cx: &mut Context<Self>) {
        let Swatch(index, deed) = *swatch;
        let mut colours = self.colours();
        match deed {
            Deed::Replace => {
                if let Some(place) = colours.get_mut(index) {
                    *place = self.foreground;
                }
            }
            Deed::Add if colours.len() < palette::MOST => colours.push(self.foreground),
            Deed::Remove if colours.len() > 1 => {
                colours.remove(index.min(colours.len() - 1));
            }
            Deed::Standard => colours.clear(),
            _ => {}
        }
        self.use_colours(&colours, cx);
    }

    pub(super) fn palette_of_picture(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        // A small copy has the same colours.
        let stack = document.stack();
        let smallest = stack.pyramid().depth() - 1;
        let level = (0..smallest)
            .find(|level| stack.size().0 >> level <= 1024)
            .unwrap_or(smallest);
        let mut pixels = stack.flat_at(level).as_ref().clone();
        if let Some(profile) = self.profile() {
            profile.show(&mut pixels);
        }
        let colours = palette::of_picture(&pixels, FROM_PICTURE);
        if colours.is_empty() {
            self.say(
                "The whole picture is clear: there are no colors to take",
                cx,
            );
            return;
        }
        self.use_colours(&colours, cx);
        let count = colours.len();
        self.say(format!("The palette has {count} colors of the picture"), cx);
    }

    pub(super) fn import_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: "Import a palette",
            kinds: ("Palettes", &palette::ENDINGS),
        };
        let file = ask_for_file(question, window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = file.await else {
                return;
            };
            let read = std::fs::read(&path)
                .ok()
                .and_then(|bytes| palette::read(&bytes));
            let _ = this.update(cx, |this, cx| match read {
                Some(colours) => {
                    this.use_colours(&colours, cx);
                    this.say(format!("Imported {} colors", colours.len()), cx);
                }
                None => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    this.say(format!("{name} has no colors Pixelforge can read"), cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn save_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: "Save the palette",
            kinds: ("GIMP palette", &["gpl"]),
        };
        let place = ask_for_place(question, None, "palette.gpl", window);
        let colours = self.colours();
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = place.await else {
                return;
            };
            let path = super::files::ending_in(path, "gpl");
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let text = palette::write(&name, &colours);
            let written = encode::write(&path, text.as_bytes());
            let _ = this.update(cx, |this, cx| {
                this.say(
                    match written {
                        Err(Failure::Told(text)) => text,
                        _ => "The palette is saved".to_string(),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Wait for a click anywhere on the screen and take the colour there.
    pub(super) fn pick_from_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = pointer::pick_colour(cx.background_executor().clone());
        self.say("Click any place on the screen; Escape cancels", cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some([r, g, b]) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.foreground = Rgba([r, g, b, 255]);
                this.refresh_hex(window, cx);
                this.say(format!("Took {}", stats::hex(this.foreground)), cx);
            });
        })
        .detach();
    }
}
