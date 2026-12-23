//! Changing the open picture: the work goes off the main thread, the result
//! comes back as one step of the history. Selections live here too.

use super::command::Cmd;
use super::models::Marks;
use super::queue::BUSY;
use super::{Drag, Outline, Workbench};
use crate::engine::Area;
use crate::engine::history::{Change, History, Redraw};
use crate::engine::job::{Cancelled, Job};
use crate::engine::layers::Stack;
use crate::engine::mask::{Combine, Mask};
use crate::engine::original::Source;
use crate::engine::warp::content;
use crate::picture::Kind;
use crate::picture::edit::Edit;
use crate::picture::stats::Histogram;
use gpui_kit::*;
use image::RgbaImage;
use std::sync::Arc;

impl Workbench {
    pub(super) fn new_history(&self) -> History {
        let (budget, scratch) = self.history_limits();
        History::new(budget, scratch)
    }

    /// The undo memory in bytes and the folder for what doesn't fit (spec
    /// CQ-04).
    pub(super) fn history_limits(&self) -> (u64, Option<std::path::PathBuf>) {
        let folder = self.settings_path.with_file_name("scratch");
        (
            u64::from(self.settings.undo_megabytes) * 1024 * 1024,
            self.settings.scratch_files.then_some(folder),
        )
    }

    /// Run `make` off the main thread, then `done` with what it made. One
    /// piece of work at a time; Cancel drops it. What can wait comes here in its
    /// turn (`queue.rs`).
    pub(super) fn work_on<T: Send + 'static>(
        &mut self,
        label: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        make: impl FnOnce(&Job) -> Result<T, Cancelled> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.work.is_some() {
            if !self.opening {
                self.say(BUSY, cx);
            }
            return;
        }
        self.stop_playing();
        let page = self.page();
        let job = Job::default();
        let id = self.begin_work(label.into(), Some(job.clone()), cx);
        let work = cx.background_spawn(async move { make(&job) });
        cx.spawn_in(window, async move |this, cx| {
            let made = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // A result that another picture or Cancel has overtaken is of
                // no use.
                if this.finish_work(id) {
                    if let Ok(made) = made {
                        this.go_to_page(page, window, cx);
                        // A result may remake the list that a held row or curve
                        // point has its place in.
                        if matches!(this.drag, Some(Drag::Layer(_) | Drag::Curve(_))) {
                            this.drag = None;
                        }
                        done(this, made, window, cx);
                    }
                    this.start_next(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One of the changes to the whole picture.
    pub(super) fn change(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(size) = self.picture_size() else {
            return;
        };
        if self.work.is_some() {
            let shapes = self.shapes;
            return self.wait_turn(edit.label(), cx, move |this, window, cx| {
                if matches!(edit, Edit::Crop(..)) && this.shapes != shapes {
                    return this.say("The picture has another shape now: crop it again", cx);
                }
                this.change(edit, window, cx);
            });
        }
        let make = move |pixels: &RgbaImage, bottom: bool, _: &Job| {
            Ok(if bottom { edit } else { edit.over() }.apply(pixels))
        };
        let source = move |source: &Source| source.after(edit, size);
        self.remake(edit.label(), false, window, cx, source, make, move |this| {
            if let (Some(turn), Some(document)) = (edit.turn(), this.document_mut()) {
                document.history.mark_turn(turn);
            }
        });
    }

    /// Change the colours of the active layer, off the main thread; every place
    /// stays where it is. An animation changes in all its frames. `done` runs
    /// once the new pixels are in.
    pub(super) fn recolour(
        &mut self,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        make: impl Fn(&RgbaImage, &Job) -> Result<RgbaImage, Cancelled> + Send + 'static,
        done: impl FnOnce(&mut Self) + 'static,
    ) {
        if !self.may_recolour(cx) {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        if document.picture.kind == Kind::Animation {
            let make = move |pixels: &RgbaImage, _: bool, job: &Job| make(pixels, job);
            return self.remake(label, true, window, cx, |_| None, make, done);
        }
        let pixels = document.stack().pixels().clone();
        self.work_on(
            label,
            window,
            cx,
            move |job| make(&pixels, job),
            move |this, made, window, cx| {
                this.replace_pixels(label, made, window, cx);
                done(this);
            },
        );
    }

    /// Make the whole picture anew off the main thread, each layer by itself:
    /// every frame of an animation, the page on the screen of a file with
    /// pages. `make` is told whether new area takes a colour, and `source` says
    /// what becomes of what a layer was drawn from. `places_stay` when every place on the
    /// picture is where it was, and a selection with them. `done` runs once the
    /// new frames are in.
    #[expect(clippy::too_many_arguments, reason = "GPUI's two and three closures")]
    pub(super) fn remake(
        &mut self,
        label: &'static str,
        places_stay: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        source: impl Fn(&Source) -> Option<Source> + Send + 'static,
        make: impl Fn(&RgbaImage, bool, &Job) -> Result<RgbaImage, Cancelled> + Send + 'static,
        done: impl FnOnce(&mut Self) + 'static,
    ) {
        let Some(document) = self.document() else {
            return;
        };
        let all = document.picture.kind != Kind::Pages;
        let shown = document.frame;
        let frames = document.frames.clone();
        let make = move |job: &Job| {
            let mut made = Vec::with_capacity(frames.len());
            for (index, frame) in frames.into_iter().enumerate() {
                if !all && index != shown {
                    made.push(frame);
                    continue;
                }
                made.push(frame.remade(&source, |pixels, bottom| {
                    job.check()?;
                    make(pixels, bottom, job)
                })?);
            }
            Ok(made)
        };
        self.work_on(label, window, cx, make, move |this, made, window, cx| {
            this.put_frames(label, places_stay, made, window, cx);
            done(this);
        });
    }

    /// Frames made anew take the place of those shown.
    pub(super) fn put_frames(
        &mut self,
        label: &'static str,
        places_stay: bool,
        made: Vec<Stack>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = std::mem::replace(&mut document.frames, made);
        let selection = document.selection.take_if(|_| !places_stay);
        let selection = selection.is_some().then_some(selection);
        document
            .history
            .push(label, Change::Whole(before), selection);
        let redraw = if places_stay {
            Redraw::Layers
        } else {
            Redraw::Whole
        };
        self.picture_changed(redraw, window, cx);
    }

    /// Cut away margins of one colour (spec GE-07). An animation keeps what
    /// any of its frames needs.
    pub(super) fn trim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        let size = document.stack().size();
        let frames = if document.picture.kind == Kind::Pages {
            vec![document.stack().clone()]
        } else {
            document.frames.clone()
        };
        let by_corners = self.values.index("trim.by") == 0;
        let tolerance = self.values.number("trim.tolerance") as u8;
        let find = move |job: &Job| {
            let mut kept: Option<Area> = None;
            for frame in &frames {
                job.check()?;
                if let Some(area) = content(&frame.flat(), by_corners, tolerance) {
                    kept = Some(kept.map_or(area, |kept| kept.union(area)));
                }
            }
            Ok(kept)
        };
        let label = Cmd::Trim.label();
        self.work_on(
            label,
            window,
            cx,
            find,
            move |this, kept, window, cx| match kept {
                Some(area) if (area.width, area.height) != size => {
                    let crop = Edit::Crop(area.x, area.y, area.width, area.height);
                    this.change(crop, window, cx);
                }
                Some(_) => this.say("There are no empty margins", cx),
                None => this.say("The whole picture is one color", cx),
            },
        );
    }

    /// Put new pixels over one rectangle of the active layer.
    pub(super) fn patch(
        &mut self,
        label: &'static str,
        area: Area,
        pixels: &image::RgbaImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_playing();
        let Some(document) = self.document_mut() else {
            return;
        };
        let frame = document.frame;
        let stack = document.stack_mut();
        let before = stack.pyramid().copy(area);
        let source = stack.layer().source.clone();
        stack.write(area, pixels);
        let change = Change::patch(frame, stack, area, before, source);
        document.history.push(label, change, None);
        self.picture_changed(Redraw::Area(frame, area), window, cx);
    }

    /// Draw what a change touched, and bring everything that depends on the
    /// pixels up to date.
    pub(super) fn picture_changed(
        &mut self,
        redraw: Redraw,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.redraw_touched(redraw, window, cx);
        if redraw != Redraw::Selection {
            self.follow_pixels(window, cx);
        }
    }

    /// Let go of all that shows the picture as it was.
    pub(super) fn redraw_touched(
        &mut self,
        redraw: Redraw,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document_mut() else {
            return;
        };
        // A step taken back or made again on another page brings the selection
        // of the page it was made on.
        let size = document.stack().size();
        if document
            .selection
            .as_ref()
            .is_some_and(|mask| mask.size() != size)
        {
            document.selection = None;
        }
        match redraw {
            Redraw::Whole => {
                document.tiles.clear(window);
                self.shapes += 1;
                self.viewport.set_picture(size.0, size.1);
                self.drop_places();
                self.prepare_crop();
            }
            Redraw::Area(frame, area) => document.tiles.forget(frame, area, window),
            Redraw::Layers => document.tiles.clear(window),
            Redraw::Selection => return,
        }
        self.difference_outdated(window, cx);
    }

    /// What was set down by its place on the picture means nothing once the
    /// picture has another size or shape.
    pub(super) fn drop_places(&mut self) {
        self.marks = Marks::default();
        self.erasing = None;
        self.cut = None;
        self.quad = None;
        self.outline = None;
        self.text_at = None;
        self.pointer = None;
    }

    /// The title, the histogram and the size of the file to be, after the pixels
    /// changed.
    pub(super) fn follow_pixels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.counted = None;
        self.retitle(window);
        self.refresh_histogram(cx);
        let overflowed = self
            .document_mut()
            .is_some_and(|document| document.history.take_overflow());
        if overflowed {
            self.say(
                if self.settings.scratch_files {
                    "The undo memory is full: older steps moved to the disk"
                } else {
                    "The undo memory is full: the oldest steps were dropped"
                },
                cx,
            );
        }
        let lost = self
            .document_mut()
            .and_then(|document| document.history.take_loss());
        if let Some(text) = lost {
            self.say(text, cx);
        }
    }

    /// Count the histogram again off the main thread.
    pub(super) fn refresh_histogram(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        let stack = document.stack().clone();
        let generation = self.generation;
        self.counts += 1;
        let count = self.counts;
        let work = cx.background_spawn(async move {
            let own = (!stack.is_plain()).then(|| Arc::new(Histogram::of(stack.pixels())));
            (Histogram::of(&stack.flat()), own)
        });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let (histogram, own) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation
                    && this.counts == count
                    && let Some(document) = this.document_mut()
                {
                    document.histogram = Arc::new(histogram);
                    document.layer_histogram = own;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Selections

    pub(super) fn selection(&self) -> Option<&Arc<Mask>> {
        self.document()?.selection.as_ref()
    }

    /// Take a new selection, or none, as a step of the history.
    pub(super) fn select(
        &mut self,
        label: &'static str,
        new: Option<Mask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document_mut() else {
            return;
        };
        // A mask with nothing in it would only block every tool.
        let new = new.filter(|mask| mask.bounds().is_some()).map(Arc::new);
        if new.is_none() && document.selection.is_none() {
            return;
        }
        let before = std::mem::replace(&mut document.selection, new);
        document.history.push(label, Change::Nothing, Some(before));
        self.picture_changed(Redraw::Selection, window, cx);
    }

    /// Join a selection just made with the one there is.
    pub(super) fn select_with(
        &mut self,
        label: &'static str,
        how: Combine,
        new: Mask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let joined = match self.selection() {
            Some(old) => old.combined(how, &new),
            None if how == Combine::Subtract => return,
            None => new,
        };
        self.select(label, Some(joined), window, cx);
    }

    /// The mouse has drawn an outline: make it a selection.
    pub(super) fn finish_outline(
        &mut self,
        how: Combine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(outline), Some(size)) = (self.outline.take(), self.picture_size()) else {
            return;
        };
        let mask = match outline {
            Outline::Rectangle(left, top, right, bottom) => {
                Mask::rectangle(size, (left, top, right, bottom))
            }
            Outline::Ellipse(left, top, right, bottom) => {
                Mask::ellipse(size, (left, top, right, bottom))
            }
            Outline::Lasso(points) | Outline::Corners(points, _) => Mask::polygon(size, &points),
        };
        if mask.bounds().is_none() {
            // A click without a drag lets the selection go.
            if how == Combine::Replace {
                self.select("Deselect", None, window, cx);
            }
            return;
        }
        self.select_with("Select", how, mask, window, cx);
    }

    /// The magic wand (spec SL-03, SL-04).
    pub(super) fn pick_similar(
        &mut self,
        at: (f64, f64),
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(seed) = self.pixel_at(at) else {
            return;
        };
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let how = self.combine(modifiers);
        let tolerance = self.values.number("wand.tolerance") as u8;
        let touching = self.values.index("wand.area") == 0;
        self.work_on(
            "Magic wand",
            window,
            cx,
            move |_| Ok(Mask::similar(&pixels, seed, tolerance, touching)),
            move |this, mask, window, cx| this.select_with("Magic wand", how, mask, window, cx),
        );
    }

    /// The whole pixel at a picture point, when it is on the picture.
    pub(super) fn pixel_at(&self, at: (f64, f64)) -> Option<(u32, u32)> {
        let (width, height) = self.picture_size()?;
        let inside =
            at.0 >= 0. && at.1 >= 0. && at.0 < f64::from(width) && at.1 < f64::from(height);
        inside.then_some((at.0 as u32, at.1 as u32))
    }

    /// The commands that change the edge of a selection (spec SL-06, SL-11).
    pub(super) fn change_selection(
        &mut self,
        cmd: Cmd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mask) = self.selection().cloned() else {
            self.say("Select something first", cx);
            return;
        };
        let amount = self.values.number("selection.edge");
        let make = move |_: &Job| {
            Ok(match cmd {
                Cmd::InvertSelection => mask.inverted(),
                Cmd::Feather => mask.feathered(amount),
                Cmd::Grow => mask.grown(amount),
                Cmd::Shrink => mask.shrunk(amount),
                Cmd::BorderSelection => mask.bordered(amount),
                _ => mask.smoothed(amount),
            })
        };
        let label = cmd.label();
        self.work_on(label, window, cx, make, move |this, mask, window, cx| {
            if mask.bounds().is_none() {
                this.say(format!("{label}: nothing would stay selected"), cx);
                return;
            }
            this.select(label, Some(mask), window, cx);
        });
    }
}
