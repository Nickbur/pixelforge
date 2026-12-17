//! Keys of the user's own choice (spec UX-02): the Keyboard page of Settings
//! takes a new combination for any command.

use super::Workbench;
use super::command::{self, Cmd};
use super::menus;
use gpui_kit::*;

/// Keys that dialogs and fields need for themselves.
const TAKEN: [&str; 4] = ["enter", "escape", "tab", "shift-tab"];

impl Workbench {
    /// Wait for the new keys of a command.
    pub(super) fn record_keys(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let listening = cx.intercept_keystrokes(move |event, window, cx| {
            let keystroke = event.keystroke.clone();
            let _ = view.update(cx, |this, cx| this.take_keys(&keystroke, window, cx));
            cx.stop_propagation();
        });
        window.focus(&self.dialog_focus, cx);
        self.recording = Some((cmd, listening));
        self.dialog_error = None;
        cx.notify();
    }

    fn take_keys(&mut self, keystroke: &Keystroke, _: &mut Window, cx: &mut Context<Self>) {
        let Some((cmd, _)) = self.recording.take() else {
            return;
        };
        cx.notify();
        let keys = keystroke.unparse(command::HOST);
        let name = cmd.name();
        match keys.as_str() {
            "escape" => return,
            "backspace" | "delete" => {
                self.settings.keys.insert(name, String::new());
            }
            taken if TAKEN.contains(&taken) => {
                self.dialog_error = Some("Dialogs need this key: pick another one.".into());
                return;
            }
            _ => {
                let other = command::of_keys(keystroke).filter(|other| *other != cmd);
                if let Some(other) = other {
                    // A key means one thing: the command it belonged to goes
                    // without.
                    self.settings.keys.insert(other.name(), String::new());
                    let label = other.label().trim_end_matches("...").to_string();
                    self.dialog_error = Some(format!("{label} has no key now.").into());
                }
                self.settings.keys.insert(name, keys);
            }
        }
        self.keys_changed(cx);
    }

    pub(super) fn standard_keys(&mut self, cx: &mut Context<Self>) {
        self.settings.keys.clear();
        self.recording = None;
        self.dialog_error = None;
        self.keys_changed(cx);
    }

    fn keys_changed(&mut self, cx: &mut Context<Self>) {
        self.save_settings();
        command::rebind(self.settings.keys.clone(), cx);
        // The menus show the keys.
        menus::install(cx, self.menu_bar.is_none());
        cx.notify();
    }
}
