//! The tools that run a model (spec 7): cutting out with its brush, the AI
//! eraser, and the three passes over the whole picture.

use super::Workbench;
use super::command::Cmd;
use crate::engine::Area;
use crate::engine::ai::cutout::{self, Point};
use crate::engine::ai::inpaint::filled;
use crate::engine::ai::restore::{colourized, denoised, upscaled};
use crate::engine::ai::{self, Trouble};
use crate::engine::fill;
use crate::engine::job::{Cancelled, Job};
use crate::engine::layers::{Layer, Look, Stack, content};
use crate::engine::mask::{Combine, Mask};
use crate::picture::Kind;
use gpui_kit::*;
use image::RgbaImage;
use std::sync::Arc;
use std::time::Duration;

/// What the mask brush painted: the parts to keep, and those to remove.
#[derive(Clone, Default)]
pub(crate) struct Marks {
    pub keep: Option<Arc<Mask>>,
    pub remove: Option<Arc<Mask>>,
}

impl Marks {
    pub fn side(&mut self, keep: bool) -> &mut Option<Arc<Mask>> {
        if keep {
            &mut self.keep
        } else {
            &mut self.remove
        }
    }

    /// Lay new strokes over these: the last one over a place decides.
    fn add(&mut self, new: Marks) {
        for (keep, stroke) in [(true, new.keep), (false, new.remove)] {
            let Some(stroke) = stroke else {
                continue;
            };
            if let Some(other) = self.side(!keep) {
                *other = Arc::new(other.combined(Combine::Subtract, &stroke));
            }
            let mine = self.side(keep);
            *mine = Some(match mine.take() {
                Some(old) => Arc::new(old.combined(Combine::Add, &stroke)),
                None => stroke,
            });
        }
    }

    fn on(&self, mask: Mask) -> Mask {
        let mask = match &self.keep {
            Some(keep) => mask.combined(Combine::Add, keep),
            None => mask,
        };
        match &self.remove {
            Some(remove) => mask.combined(Combine::Subtract, remove),
            None => mask,
        }
    }
}

/// A finished cut, kept so its settings can still be changed.
#[derive(Clone)]
pub(crate) struct Cut {
    /// The picture before it.
    source: Arc<RgbaImage>,
    /// What the model found, and the same with its edge worked out.
    found: Arc<Mask>,
    refined: Option<Arc<Mask>>,
    marks: Marks,
    /// How many steps the history had right after it.
    depth: usize,
}

/// How a cut is finished.
#[derive(Clone, Copy)]
struct Finish {
    threshold: f32,
    feather: f32,
    hair: bool,
    result: usize,
    background: image::Rgba<u8>,
}

enum Outcome {
    Pixels(RgbaImage),
    Selection(Mask),
    /// The object alone, for a layer of its own.
    Object(RgbaImage),
}

struct Finished {
    outcome: Outcome,
    refined: Option<Arc<Mask>>,
}

/// How long the models stay in memory after their last use.
const REST: Duration = Duration::from_secs(180);

const CUT: &str = "Cut out";
const TRANSPARENT: usize = 0;
const COLOUR: usize = 1;
const SELECTION: usize = 2;

/// A model's trouble as the work's own outcome: cancelled, or a message.
fn told<T>(made: Result<T, Trouble>) -> Result<Result<T, String>, Cancelled> {
    match made {
        Ok(made) => Ok(Ok(made)),
        Err(Trouble::Told(text)) => Ok(Err(text)),
        Err(Trouble::Cancelled) => Err(Cancelled),
    }
}

impl Workbench {
    pub(super) fn run_model(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        self.note_use(cx);
        match cmd {
            Cmd::CutOut => self.cut_out(window, cx),
            Cmd::RemoveObject => match self.selection().cloned() {
                Some(mask) => self.fill_hole(mask, window, cx),
                None => self.say(
                    "Select the object first, or paint over it with the brush of this tool",
                    cx,
                ),
            },
            _ => self.restore(cmd, window, cx),
        }
    }

    // Cutting out

    fn finish(&self) -> Finish {
        Finish {
            threshold: self.values.number("cutout.threshold") / 100.,
            feather: self.values.number("cutout.feather"),
            hair: self.values.on("cutout.hair"),
            result: self.values.index("cutout.result"),
            background: self.inks().1,
        }
    }

    fn cut_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_recolour(cx) {
            return;
        }
        let finish = self.finish();
        let Some(document) = self.document() else {
            return;
        };
        if finish.result > SELECTION && !document.takes_layers() {
            self.say(super::layering::ONE_LAYER, cx);
            return;
        }
        let source = document.stack().pixels().clone();
        let fast = self.values.index("cutout.model") == 1;
        let clicked = self.editor && self.values.index("cutout.what") == 1;
        let chosen = document.selection.clone().filter(|_| clicked);
        if clicked && chosen.is_none() {
            self.say("Click the object on the picture first", cx);
            return;
        }
        // The strokes stay until the cut is made: Cancel or a failure must not
        // lose them.
        let marks = self.marks.clone();
        let make = {
            let (source, marks) = (source.clone(), marks.clone());
            move |job: &Job| {
                let made = || -> Result<_, Trouble> {
                    let found = match chosen {
                        Some(mask) => mask,
                        None => Arc::new(cutout::subject(&source, fast, job)?),
                    };
                    if found.bounds().is_none() {
                        return Err(Trouble::Told(
                            "No subject stands out here: choose Clicked object and click it".into(),
                        ));
                    }
                    let finished = finished(&source, &found, None, &marks, finish, job)?;
                    Ok((found, finished))
                };
                told(made())
            }
        };
        self.work_on(
            "Cutting out",
            window,
            cx,
            make,
            move |this, made, window, cx| {
                let (found, finished) = match made {
                    Ok(made) => made,
                    Err(text) => return this.say(text, cx),
                };
                this.marks = Marks::default();
                let refined = finished.refined.clone();
                this.lay_cut(finished, window, cx);
                this.cut = Some(Cut {
                    source,
                    found,
                    refined,
                    marks,
                    depth: this.depth(),
                });
            },
        );
    }

    fn depth(&self) -> usize {
        self.document().map_or(0, |d| d.history.labels().count())
    }

    /// Put a finished cut on the picture as one step.
    fn lay_cut(&mut self, finished: Finished, window: &mut Window, cx: &mut Context<Self>) {
        match finished.outcome {
            Outcome::Pixels(pixels) => self.replace_pixels(CUT, pixels, window, cx),
            Outcome::Selection(mask) => self.select(CUT, Some(mask), window, cx),
            Outcome::Object(pixels) => {
                let Some(at) = self.document().map(|d| d.stack().active() + 1) else {
                    return;
                };
                let layer =
                    Layer::of_piece(Look::named("Object"), pixels.dimensions(), (0, 0), &pixels);
                self.add_layer(CUT, at, layer, window, cx);
            }
        }
    }

    /// Whether the last thing done is the cut kept in `self.cut`.
    fn is_cut_fresh(&self) -> bool {
        let Some(cut) = &self.cut else {
            return false;
        };
        let last = self.document().and_then(|d| d.history.labels().last());
        last == Some(CUT) && self.depth() == cut.depth
    }

    /// A setting of the tool changed right after a cut: finish the cut anew.
    /// While that runs, only the last change is remembered.
    pub(super) fn recut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.work.is_some() {
            self.recut_waits = self.cut.is_some();
            return;
        }
        if !self.is_cut_fresh() {
            return;
        }
        let Some(cut) = &self.cut else {
            return;
        };
        let finish = self.finish();
        let (source, found) = (cut.source.clone(), cut.found.clone());
        let (refined, marks) = (cut.refined.clone(), cut.marks.clone());
        let make = move |job: &Job| told(finished(&source, &found, refined, &marks, finish, job));
        self.work_on(CUT, window, cx, make, |this, made, window, cx| {
            match made {
                Ok(finished) if this.is_cut_fresh() => {
                    let refined = finished.refined.clone();
                    this.undo_or_redo(true, window, cx);
                    this.lay_cut(finished, window, cx);
                    let depth = this.depth();
                    if let Some(cut) = &mut this.cut {
                        cut.refined = refined.or(cut.refined.take());
                        cut.depth = depth;
                    }
                }
                Ok(_) => {}
                Err(text) => this.say(text, cx),
            }
            if std::mem::take(&mut this.recut_waits) {
                this.recut(window, cx);
            }
        });
    }

    /// The mask brush was lifted: after a cut its strokes change that cut,
    /// before one they wait for it.
    pub(super) fn use_marks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_cut_fresh() {
            self.say("The strokes count when you press Cut out", cx);
            return;
        }
        let new = std::mem::take(&mut self.marks);
        if let Some(cut) = &mut self.cut {
            cut.marks.add(new);
        }
        self.recut(window, cx);
    }

    /// Select the object under a click (spec AI-02); Shift adds another one,
    /// Alt takes one away.
    pub(super) fn pick_object(
        &mut self,
        at: (f64, f64),
        how: Combine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pixel_at(at).is_none() {
            return;
        }
        self.note_use(cx);
        let Some(pixels) = self.document().map(|d| d.stack().pixels().clone()) else {
            return;
        };
        let find =
            move |job: &Job| told(cutout::object(&pixels, &[Point { at, inside: true }], job));
        let label = "Select object";
        self.work_on(
            "Looking for the object",
            window,
            cx,
            find,
            move |this, mask, window, cx| match mask {
                Ok(mask) if mask.bounds().is_some() => {
                    this.select_with(label, how, mask, window, cx);
                    this.say(
                        "Shift and a click add more, Alt and a click take away; then press Cut out",
                        cx,
                    );
                }
                Ok(_) => this.say("There is no object here", cx),
                Err(text) => this.say(text, cx),
            },
        );
    }

    // The eraser

    /// Fill the covered part with what could be there (spec AI-05, AI-06).
    pub(super) fn fill_hole(
        &mut self,
        cover: Arc<Mask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.may_recolour(cx) {
            return;
        }
        let Some(pixels) = self.document().map(|d| d.stack().pixels().clone()) else {
            return;
        };
        self.note_use(cx);
        let make = move |job: &Job| told(filled(&pixels, &cover, job));
        self.work_on(
            "Removing the object",
            window,
            cx,
            make,
            |this, made, window, cx| match made {
                Ok(Some((area, pixels))) => {
                    this.patch("Remove object", area, &pixels, window, cx);
                }
                Ok(None) => {}
                Err(text) => this.say(text, cx),
            },
        );
    }

    // Whole pictures

    fn restore(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        if cmd == Cmd::Upscale {
            return self.upscale(window, cx);
        }
        if !self.may_recolour(cx) {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        let pixels = document.stack().pixels().clone();
        let selection = document.selection.clone();
        let strength = self.values.number("denoise.strength") / 100.;
        let (busy, label) = if cmd == Cmd::Denoise {
            ("Removing noise", "Remove noise")
        } else {
            ("Colorizing", "Colorize")
        };
        let make = move |job: &Job| {
            let made = if cmd == Cmd::Denoise {
                denoised(&pixels, strength, job)
            } else {
                colourized(&pixels, job)
            };
            told(made.map(|made| match &selection {
                Some(mask) => {
                    let whole = Area::whole(made.width(), made.height());
                    fill::through(&pixels, &made, whole, Some(mask))
                }
                None => made,
            }))
        };
        self.work_on(
            busy,
            window,
            cx,
            make,
            move |this, made, window, cx| match made {
                Ok(pixels) => {
                    this.replace_pixels(label, pixels, window, cx);
                    if cmd == Cmd::Colorize {
                        this.say("The colors are a guess, not a record of the real ones", cx);
                    }
                }
                Err(text) => this.say(text, cx),
            },
        );
    }

    /// Enlarge the picture, each layer by itself.
    fn upscale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        if document.picture.kind == Kind::Animation {
            self.say(
                "An animation keeps its size: save this frame as a picture first",
                cx,
            );
            return;
        }
        let twice = self.values.index("upscale.factor") == 0;
        let factor = if twice { 2 } else { 4 };
        let (width, height) = document.stack().size();
        let [wide, high] = [width, height].map(|side| f64::from(side) * f64::from(factor));
        if !super::run::is_size_allowed(wide, high) {
            self.say("The picture would be larger than 200 megapixels", cx);
            return;
        }
        let frames = document.frames.clone();
        let shown = document.frame;
        let drawing = self.values.index("upscale.kind") == 1;
        let make = move |job: &Job| {
            let larger = |pixels: &RgbaImage| upscaled(pixels, twice, drawing, job);
            told(enlarged(&frames[shown], factor, larger).map(|stack| {
                let mut frames = frames;
                frames[shown] = stack;
                frames
            }))
        };
        let (busy, label) = if twice {
            ("Upscaling 2x", "Upscale 2x")
        } else {
            ("Upscaling 4x", "Upscale 4x")
        };
        self.work_on(
            busy,
            window,
            cx,
            make,
            move |this, made, window, cx| match made {
                Ok(frames) => this.put_frames(label, false, frames, window, cx),
                Err(text) => this.say(text, cx),
            },
        );
    }

    /// Let the models go when none was used for a while: the largest takes two
    /// gigabytes of memory.
    fn note_use(&mut self, cx: &mut Context<Self>) {
        self.model_uses += 1;
        let uses = self.model_uses;
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, _| {
                if this.model_uses == uses && this.work.is_none() {
                    ai::unload();
                }
            });
        })
        .detach();
    }
}

/// Every layer `factor` times as large. Only the part of it that has something
/// goes through `larger`, which takes seconds for every megapixel.
fn enlarged<E>(
    stack: &Stack,
    factor: u32,
    larger: impl Fn(&RgbaImage) -> Result<RgbaImage, E>,
) -> Result<Stack, E> {
    stack.remade(
        |_| None,
        |pixels, _| {
            let (width, height) = pixels.dimensions();
            let mut out = RgbaImage::new(width * factor, height * factor);
            let Some(area) = content(pixels) else {
                return Ok(out);
            };
            if area == Area::whole(width, height) {
                return larger(pixels);
            }
            let part = larger(&fill::crop(pixels, area))?;
            let (x, y) = (i64::from(area.x * factor), i64::from(area.y * factor));
            image::imageops::replace(&mut out, &part, x, y);
            Ok(out)
        },
    )
}

fn finished(
    source: &RgbaImage,
    found: &Mask,
    refined: Option<Arc<Mask>>,
    marks: &Marks,
    finish: Finish,
    job: &Job,
) -> Result<Finished, Trouble> {
    let refined = match refined {
        _ if !finish.hair => None,
        Some(refined) => Some(refined),
        None => Some(Arc::new(cutout::refined(source, found, job)?)),
    };
    let mut mask = cutout::at_threshold(refined.as_deref().unwrap_or(found), finish.threshold);
    if finish.feather > 0. {
        mask = mask.feathered(finish.feather);
    }
    let mask = marks.on(mask);
    job.step(0.9)?;
    let outcome = match finish.result {
        TRANSPARENT => Outcome::Pixels(cutout::cut(source, &mask, job)?),
        COLOUR => {
            let mut pixels = cutout::cut(source, &mask, job)?;
            for pixel in pixels.pixels_mut() {
                let part = f32::from(pixel.0[3]) / 255.;
                for (value, under) in pixel.0.iter_mut().zip(finish.background.0) {
                    *value = (f32::from(*value) * part + f32::from(under) * (1. - part)) as u8;
                }
                pixel.0[3] = 255;
            }
            Outcome::Pixels(pixels)
        }
        SELECTION => Outcome::Selection(mask),
        _ => Outcome::Object(cutout::cut(source, &mask, job)?),
    };
    Ok(Finished { outcome, refined })
}

#[cfg(test)]
mod tests {
    // Named imports: the glob of GPUI brings its own `test` attribute along.
    use super::{
        COLOUR, Finish, Job, Layer, Look, Marks, Mask, Outcome, SELECTION, Stack, TRANSPARENT,
        enlarged, finished,
    };
    use image::RgbaImage;
    use std::sync::Arc;

    fn part(left: f64, right: f64) -> Option<Arc<Mask>> {
        Some(Arc::new(Mask::rectangle((30, 10), (left, 0., right, 10.))))
    }

    #[test]
    fn the_last_stroke_over_a_place_decides() {
        let mut marks = Marks::default();
        marks.add(Marks {
            keep: part(0., 20.),
            remove: None,
        });
        marks.add(Marks {
            keep: None,
            remove: part(10., 30.),
        });
        let mask = marks.on(Mask::rectangle((30, 10), (15., 0., 25., 10.)));
        let chosen: Vec<u8> = [5, 12, 18, 28].map(|x| mask.at(x, 5)).to_vec();
        assert_eq!(chosen, [255, 0, 0, 0]);
        marks.add(Marks {
            keep: part(15., 22.),
            remove: None,
        });
        assert_eq!(marks.on(Mask::empty(30, 10)).at(18, 5), 255);
    }

    #[test]
    fn layers_grow_together_and_only_where_they_have_something() {
        let red = image::Rgba([200, 0, 0, 255]);
        let photo = RgbaImage::from_pixel(30, 10, image::Rgba([9, 9, 9, 255]));
        let mut stack = Stack::of(Arc::new(photo), false);
        let square = RgbaImage::from_pixel(4, 3, red);
        let layer = Layer::of_piece(Look::named("Square"), (30, 10), (20, 5), &square);
        let empty = Layer::of_piece(Look::named("Empty"), (30, 10), (90, 0), &square);
        stack.splice(1, 0, vec![layer, empty], 1);
        let asked = std::cell::RefCell::new(Vec::new());
        let larger = |pixels: &RgbaImage| -> Result<RgbaImage, ()> {
            asked.borrow_mut().push(pixels.dimensions());
            let (width, height) = (pixels.width() * 2, pixels.height() * 2);
            let method = image::imageops::FilterType::Nearest;
            Ok(image::imageops::resize(pixels, width, height, method))
        };
        let made = enlarged(&stack, 2, larger).unwrap();
        assert_eq!(*asked.borrow(), [(30, 10), (4, 3)]);
        assert_eq!((made.size(), made.layers().len()), ((60, 20), 3));
        let seen = made.flat();
        assert_eq!(
            (seen.get_pixel(40, 10), seen.get_pixel(47, 15)),
            (&red, &red)
        );
        assert_eq!(seen.get_pixel(39, 10).0, [9, 9, 9, 255]);
    }

    #[test]
    fn a_cut_is_finished_by_its_settings() {
        let source = RgbaImage::from_pixel(30, 10, image::Rgba([200, 0, 0, 255]));
        let found = Mask::rectangle((30, 10), (0., 0., 15., 10.));
        let finish = Finish {
            threshold: 0.5,
            feather: 0.,
            hair: false,
            result: TRANSPARENT,
            background: image::Rgba([0, 0, 250, 255]),
        };
        let made = |finish: Finish| {
            let marks = Marks::default();
            let made = finished(&source, &found, None, &marks, finish, &Job::default());
            made.unwrap().outcome
        };
        let Outcome::Pixels(clear) = made(finish) else {
            panic!("pixels were asked for");
        };
        assert_eq!(
            (clear.get_pixel(5, 5).0[3], clear.get_pixel(25, 5).0[3]),
            (255, 0)
        );
        let Outcome::Pixels(filled) = made(Finish {
            result: COLOUR,
            ..finish
        }) else {
            panic!("pixels were asked for");
        };
        assert_eq!(filled.get_pixel(25, 5).0, [0, 0, 250, 255]);
        let Outcome::Object(object) = made(Finish {
            result: SELECTION + 1,
            ..finish
        }) else {
            panic!("an object was asked for");
        };
        assert_eq!(object, clear);
        let Outcome::Selection(soft) = made(Finish {
            result: SELECTION,
            feather: 4.,
            ..finish
        }) else {
            panic!("a selection was asked for");
        };
        assert!((100..160).contains(&soft.at(15, 5)), "{}", soft.at(15, 5));
    }
}
