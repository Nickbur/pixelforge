//! Red eyes (spec AD-18): by a click, or all the eyes the program finds.

use super::Workbench;
use super::command::Cmd;
use crate::engine::filter::{find_eyes, fix_eye};
use gpui_kit::*;

/// A pupil takes up to this part of the picture's shorter side.
const EYE: u32 = 40;

impl Workbench {
    /// Take the red out of the eye under the pointer.
    pub(super) fn fix_eye_at(
        &mut self,
        at: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.may_recolour(cx) {
            return;
        }
        let (Some(at), Some(document)) = (self.pixel_at(at), self.document()) else {
            return;
        };
        let pixels = document.stack().pixels();
        let radius = (pixels.width().min(pixels.height()) / EYE).clamp(6, 120);
        match fix_eye(pixels, at, radius) {
            Some((area, fixed)) => self.patch("Red eye", area, &fixed, window, cx),
            None => self.say("There is no red here: click the middle of the pupil", cx),
        }
    }

    pub(super) fn fix_all_eyes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_recolour(cx) {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let label = Cmd::RedEyeAuto.label();
        let find = move |_: &crate::engine::job::Job| {
            let eyes = find_eyes(&pixels).into_iter();
            Ok(eyes
                .filter_map(|(at, radius)| fix_eye(&pixels, at, radius))
                .collect::<Vec<_>>())
        };
        self.work_on(label, window, cx, find, |this, fixed, window, cx| {
            let count = fixed.len();
            for (area, pixels) in fixed {
                this.patch("Red eye", area, &pixels, window, cx);
            }
            this.say(
                match count {
                    0 => "No red eyes found: click one by hand".to_string(),
                    1 => "Fixed 1 red eye".to_string(),
                    _ => format!("Fixed {count} red eyes"),
                },
                cx,
            );
        });
    }
}
