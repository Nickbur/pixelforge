//! Long work asked for while other work goes on waits for its turn (spec
//! UX-04), with the settings it was asked with.

use super::Workbench;
use super::command::Cmd;
use super::values::Values;
use crate::picture::Kind;
use gpui_kit::*;
use image::Rgba;

/// Said where something can't wait: a stroke, a click on the picture, the
/// layers.
pub(super) const BUSY: &str = "Wait for the work in the status bar first";

/// More than this is a key held down and no plan.
const MOST: usize = 10;

type Start = Box<dyn FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

pub(super) struct Waiting {
    name: &'static str,
    /// The page on the screen then, in a file with pages.
    page: Option<usize>,
    start: Start,
}

/// What a command reads when it starts.
struct Setup {
    values: Values,
    foreground: Rgba<u8>,
    background: Rgba<u8>,
}

impl Workbench {
    /// Whether a command starts long work that means the same a little later.
    /// Those for a selection say at once when there is none.
    fn may_wait(&self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Trim
            | Cmd::AutoLevels
            | Cmd::AutoContrast
            | Cmd::AutoColour
            | Cmd::RedEyeAuto
            | Cmd::CutOut
            | Cmd::Upscale
            | Cmd::Denoise
            | Cmd::Colorize => true,
            Cmd::RemoveObject
            | Cmd::FillSelection
            | Cmd::StrokeSelection
            | Cmd::InvertSelection
            | Cmd::Feather
            | Cmd::Grow
            | Cmd::Shrink
            | Cmd::BorderSelection
            | Cmd::SmoothSelection => self.selection().is_some(),
            _ => false,
        }
    }

    /// Whether other work goes on. What can't wait is refused then, and the
    /// status bar says why.
    pub(super) fn is_busy(&mut self, cx: &mut Context<Self>) -> bool {
        let busy = self.work.is_some();
        if busy {
            self.say(BUSY, cx);
        }
        busy
    }

    /// Do a command now, or in its turn when it can wait for one.
    pub(super) fn do_or_queue(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_wait(cmd) {
            return self.perform(cmd, window, cx);
        }
        let setup = self.work.is_some().then(|| Setup {
            values: self.values.clone(),
            foreground: self.foreground,
            background: self.background,
        });
        self.in_turn(cmd.label(), window, cx, move |this, window, cx| {
            let Some(mut setup) = setup else {
                return this.perform(cmd, window, cx);
            };
            this.swap_setup(&mut setup);
            this.perform(cmd, window, cx);
            this.swap_setup(&mut setup);
        });
    }

    fn swap_setup(&mut self, setup: &mut Setup) {
        std::mem::swap(&mut self.values, &mut setup.values);
        std::mem::swap(&mut self.foreground, &mut setup.foreground);
        std::mem::swap(&mut self.background, &mut setup.background);
    }

    /// Start now, or after the work going on and all that waits. The same
    /// thing twice in a row is an impatient second click and counts once.
    pub(super) fn in_turn(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        start: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.work.is_none() {
            return self.start(name, Box::new(start), window, cx);
        }
        let last = self.waiting.back().map(|waiting| waiting.name);
        if last.or(self.asked) != Some(name) {
            self.wait_turn(name, cx, start);
        }
    }

    /// Put `start` at the end of the queue, the same thing again included: two
    /// quarter turns are a half one.
    pub(super) fn wait_turn(
        &mut self,
        name: &'static str,
        cx: &mut Context<Self>,
        start: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        // The picture this was meant for is about to go.
        if self.opening {
            return;
        }
        if self.waiting.len() == MOST {
            return self.say(format!("{MOST} more are waiting already"), cx);
        }
        self.waiting.push_back(Waiting {
            name,
            page: self.page(),
            start: Box::new(start),
        });
        cx.notify();
    }

    fn start(
        &mut self,
        name: &'static str,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        start(self, window, cx);
        self.asked = self.work.is_some().then_some(name);
    }

    /// The work is done or cancelled: the next in the queue begins. One that
    /// finds nothing to do makes room for the one after it.
    pub(super) fn start_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.work.is_none()
            && let Some(next) = self.waiting.pop_front()
        {
            self.go_to_page(next.page);
            self.start(next.name, next.start, window, cx);
        }
    }

    /// The queue in words: what comes next, and how many after it.
    pub(super) fn queue_words(&self) -> Option<String> {
        let next = self.waiting.front()?.name;
        Some(match self.waiting.len() - 1 {
            0 => format!("Next: {next}"),
            more => format!("Next: {next} and {more} more"),
        })
    }

    // Pages

    /// The page on the screen, in a file with pages: work for it has to come
    /// back to it.
    pub(super) fn page(&self) -> Option<usize> {
        let document = self.document()?;
        (document.picture.kind == Kind::Pages).then_some(document.frame)
    }

    pub(super) fn go_to_page(&mut self, page: Option<usize>) {
        if let Some(page) = page.filter(|page| self.page().is_some_and(|now| now != *page))
            && let Some(document) = self.document_mut()
        {
            document.frame = page;
            self.follow_frame();
        }
    }
}
