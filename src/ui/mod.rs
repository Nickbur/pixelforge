//! The window: one picture, a viewer by default and an editor on demand (spec
//! PF1, PF9). [`Workbench`] holds everything the window shows; the other
//! files draw its parts.

mod canvas;
pub mod command;
mod controls;
mod crop;
mod curve;
mod dialog_view;
mod dialogs;
mod editing;
mod files;
mod guides;
mod histogram;
mod keys;
mod layering;
#[cfg(test)]
mod layering_tests;
pub mod media;
pub mod menus;
mod models;
mod overlay;
mod painting;
mod palettes;
mod panels;
mod pen;
#[cfg(all(test, debug_assertions, target_os = "macos"))]
mod picture_tests;
mod pointer;
mod preview;
mod queue;
#[cfg(test)]
mod queue_tests;
mod retouch;
mod run;
mod saving;
mod side;
mod steps;
pub mod theme;
pub mod tools;
mod updates;
mod values;
mod viewport;
mod wheel;
#[cfg(test)]
mod window_tests;

use crate::engine::float::Floating;
use crate::engine::history::History;
use crate::engine::job::Job;
use crate::engine::layers::{Seat, Stack};
use crate::engine::mask::{Combine, Mask};
use crate::engine::tone::Levels;
use crate::engine::warp::Quad;
use crate::picture::colour::Profile;
use crate::picture::decode::{self, OpenError};
use crate::picture::folder::Siblings;
use crate::picture::stats::Histogram;
use crate::picture::{Kind, Picture};
use crate::settings::{OpenZoom, Settings};
use crate::window_frame::Frame;
use canvas::TileCache;
use command::Cmd;
use crop::{CropFrame, Grip};
use curve::Curve;
use dialogs::{Dialog, Then};
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::*;
use image::{Rgba, RgbaImage};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tools::ToolId;
use values::Values;
use viewport::{Fit, Viewport};

/// Work shorter than this shows no progress: a message that flashes past
/// tells nothing.
const SHOW_WORK_AFTER: Duration = Duration::from_millis(300);

/// How fast an animation plays (spec VW-06): its own speed, twice, half.
const SPEEDS: [f32; 3] = [1., 2., 0.5];

/// Room around the picture while it is cropped, so the frame's handles are in
/// reach; in window pixels.
const CROP_MARGIN: f32 = 28.;

/// How long a notice stays in the status bar.
const NOTICE_STAYS: Duration = Duration::from_secs(7);
/// How long the window has to rest before its place is written down.
const WINDOW_RESTS: Duration = Duration::from_secs(1);

/// Why a picture didn't open, for the status bar.
fn in_words(error: &OpenError) -> String {
    format!("{}. {}", error.what, error.advice)
}

/// A picture ready for the screen.
pub(crate) struct Document {
    pub picture: Picture,
    /// Every frame with its layers; only a still picture has more than one.
    /// Nothing else holds their pixels, so a stroke changes them in place.
    frames: Vec<Stack>,
    /// How long an animation holds each frame.
    delays: Vec<Duration>,
    pub selection: Option<Arc<Mask>>,
    /// Of the picture as it is seen, and of the active layer when that is
    /// something else.
    histogram: Arc<Histogram>,
    layer_histogram: Option<Arc<Histogram>>,
    pub history: History,
    /// The fields or the resolution differ from the file's.
    details_changed: bool,
    guides: Vec<guides::Guide>,
    pub frame: usize,
    pub playing: bool,
    tiles: TileCache,
}

/// What opening a file brings, made off the main thread.
struct Loaded {
    picture: Picture,
    frames: Vec<Stack>,
    delays: Vec<Duration>,
    histogram: Histogram,
}

fn load(path: &Path) -> Result<Loaded, OpenError> {
    let mut picture = decode::open(path)?;
    let frames = std::mem::take(&mut picture.frames);
    let delays = frames.iter().map(|frame| frame.delay).collect();
    let clear = picture.has_alpha;
    let frames: Vec<Stack> = match picture.layers.take() {
        Some(stack) => vec![stack],
        None => frames
            .into_par_iter()
            .map(|frame| Stack::of(frame.pixels, clear))
            .collect(),
    };
    Ok(Loaded {
        histogram: Histogram::of(&frames[0].flat()),
        picture,
        frames,
        delays,
    })
}

impl Document {
    fn new(loaded: Loaded, history: History, playing: bool) -> Document {
        Document {
            playing: playing && loaded.picture.kind == Kind::Animation,
            picture: loaded.picture,
            frames: loaded.frames,
            delays: loaded.delays,
            selection: None,
            histogram: Arc::new(loaded.histogram),
            layer_histogram: None,
            history,
            details_changed: false,
            guides: Vec::new(),
            frame: 0,
            tiles: TileCache::default(),
        }
    }

    /// The frame on the screen.
    fn stack(&self) -> &Stack {
        &self.frames[self.frame]
    }

    fn stack_mut(&mut self) -> &mut Stack {
        &mut self.frames[self.frame]
    }

    /// Whether more than one layer can lie on it: the frames of an animation
    /// and the pages of a scan are pictures of their own.
    fn takes_layers(&self) -> bool {
        self.picture.kind == Kind::Still
    }
}

/// What the middle of the window shows.
pub(crate) enum Shown {
    Nothing,
    Picture(Box<Document>),
    Failed(OpenError),
}

/// A second picture next to the first (spec VW-04).
pub(crate) struct Compare {
    document: Document,
    /// The difference of the two, as it was last made.
    difference: Option<(Stack, TileCache)>,
    show_difference: bool,
    /// How far the second is moved against the first, in picture pixels.
    offset: (f64, f64),
    /// The first was changed or the second moved since the difference was
    /// started.
    outdated: bool,
    /// The difference on its way. It goes when the comparison does.
    making: Option<gpui_kit::Task<()>>,
}

impl Compare {
    fn drop_difference(&mut self, window: &mut Window) {
        if let Some((_, mut tiles)) = self.difference.take() {
            tiles.clear(window);
        }
        self.outdated = true;
    }

    /// The offset in whole pixels, as the difference takes it.
    fn shift(&self) -> (i64, i64) {
        (self.offset.0.round() as i64, self.offset.1.round() as i64)
    }
}

/// The outline of a selection while the mouse draws it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Outline {
    /// Left, top, right, bottom.
    Rectangle(f64, f64, f64, f64),
    Ellipse(f64, f64, f64, f64),
    Lasso(Vec<(f64, f64)>),
    /// Corners set click by click; the next one is under the pointer.
    Corners(Vec<(f64, f64)>, Combine),
}

/// What the pressed mouse button is moving.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drag {
    /// The picture; the last pointer place in the window.
    Pan(Point<Pixels>),
    Slider(&'static str),
    /// A new selection from this picture point, and what it does to the one
    /// there is.
    Select((f64, f64), Combine),
    Crop {
        grip: Grip,
        /// The pointer's place inside the frame at the press.
        held: (f64, f64),
    },
    Curve(usize),
    /// A stroke of the brush, the pencil or the eraser.
    Paint,
    /// A gradient or a shape, from where it starts.
    Line((f64, f64)),
    /// A corner of the perspective frame.
    Corner(usize),
    /// A guide, by its place in the list.
    Guide(usize),
    /// Lifted pixels; the last picture point under the pointer.
    Lifted((f64, f64)),
    /// The frame of the selection, from where it was taken.
    Frame((f64, f64)),
    /// The second picture of a comparison against the first.
    Align(Point<Pixels>),
    /// The right button, not moved yet: where it comes up here, it opens the
    /// menu.
    Press(Point<Pixels>),
    /// The left button in the viewer, not moved yet: where it comes up here, the
    /// crop frame goes.
    Draw(Point<Pixels>),
    /// A rectangle: in the viewer the crop frame, in the editor what the right
    /// button draws whatever the tool.
    Mark((f64, f64), Combine),
    /// A row of the layers, by its layer's place from the bottom.
    Layer(usize),
    /// The right edge of the left panel.
    Edge,
    /// The line between its two parts.
    Divider,
}

/// Work that takes long enough to show (spec UX-04).
pub(crate) struct Task {
    pub label: String,
    /// From 0 to 1, when the work knows it.
    pub done: Option<f32>,
    /// What Cancel stops; opening a file can't be stopped.
    pub job: Option<Job>,
}

/// Where a slider was drawn and what its ends mean.
#[derive(Clone, Copy)]
pub(crate) struct Track {
    bounds: Bounds<Pixels>,
    scale: controls::Scale,
}

/// Listen to pens and media keys; the event loop has to run.
pub fn watch_devices() {
    pen::watch();
    media::watch();
}

pub struct Workbench {
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    /// The menu row of a system without a menu bar of its own.
    menu_bar: Option<Entity<AppMenuBar>>,
    settings: Settings,
    settings_path: PathBuf,

    pub(crate) shown: Shown,
    siblings: Siblings,
    /// Counts shown pictures, so work for an earlier one is dropped.
    generation: u64,
    /// The opening or the edit going on. Opening another picture takes its
    /// place; another edit has to wait.
    work: Option<u64>,
    works: u64,
    /// Stops the work when another takes its place. A save has none: the file
    /// it was asked for is still to be written.
    drops: Option<Job>,
    /// The work is the opening of a picture.
    opening: bool,
    /// How far to turn over once it is open: the keys and the wheel went on
    /// meanwhile.
    turns: isize,
    notches: wheel::Notches,
    /// What the work was asked for by, when that was a command or Apply.
    asked: Option<&'static str>,
    waiting: VecDeque<queue::Waiting>,
    /// Counts the times the picture got another shape: a place on it from
    /// before means nothing after.
    shapes: u64,
    viewport: Viewport,
    pub(crate) compare: Option<Compare>,

    pub(crate) editor: bool,
    pub(crate) tool: ToolId,
    /// The tool's sub-panel; a click on the active tool closes it.
    pub(crate) panel_open: bool,
    pub(crate) info: bool,
    values: Values,
    fields: HashMap<&'static str, (Entity<InputState>, Subscription)>,
    foreground: Rgba<u8>,
    background: Rgba<u8>,
    /// One for each channel choice: all, red, green, blue.
    curves: [Curve; 4],
    levels: [Levels; 4],
    /// Shadows, midtones, highlights; red, green and blue in each.
    balance: [[f32; 3]; 3],
    /// The picture chosen as a watermark.
    mark_source: Option<Arc<RgbaImage>>,
    /// The same in the colours of the open picture.
    mark_picture: Option<Arc<RgbaImage>>,
    /// The watermark and the frame stay set for the next picture, so they show
    /// only after a setting was touched on this one.
    overlay_tried: bool,
    preview: preview::Preview,
    /// The four corners of a perspective being set.
    pub(crate) quad: Option<Quad>,
    /// The next line drawn is the horizon.
    horizon: bool,
    pub(crate) crop: Option<CropFrame>,
    /// The frame has typed margins: it isn't moved out to the blocks of a JPEG.
    crop_exact: bool,
    pub(crate) outline: Option<Outline>,
    /// The marching line of the selection, or the red film of the quick mask,
    /// as it was last drawn.
    film: overlay::Film,
    pub(crate) quick_mask: bool,
    /// What the brush of an AI tool covered, and how that was last drawn.
    marks: models::Marks,
    /// The stroke of the AI eraser, apart from the marks that wait for Cut out.
    erasing: Option<Arc<Mask>>,
    mark_films: [overlay::Film; 3],
    /// The last cut-out, while its settings can still change it, and whether
    /// one of them has since.
    cut: Option<models::Cut>,
    recut_waits: bool,
    /// Counts the uses of the AI models, to free their memory after a while.
    model_uses: u64,
    stroke: Option<painting::Painting>,
    /// The gradient or the shape being drawn.
    line: Option<((f64, f64), (f64, f64))>,
    pub(crate) lifted: Option<painting::Lifted>,
    /// Where the words typed next go: the picture was clicked before there were
    /// any.
    text_at: Option<(f64, f64)>,
    /// The same as the tiles show it now.
    raised: Option<(Floating, Seat)>,
    /// The open list of steps to undo or to redo.
    steps: Option<steps::Steps>,
    /// Where the left panel is in the window.
    side: Bounds<Pixels>,
    /// The width the controls being built have; a dialog has room enough.
    room: Option<f32>,
    /// The small pictures of the layers.
    thumbnails: layering::Thumbnails,
    /// The layers chosen besides the active one.
    together: layering::Together,
    /// A layer whose name is being typed.
    naming: Option<u64>,
    /// How a layer looked when its opacity was taken hold of.
    look_before: Option<layering::Before>,
    /// A font picked from the system's own list.
    font: String,
    /// The sides typed for a selection of a fixed ratio or size.
    marquee_size: (f64, f64),

    /// The command whose new keys are waited for.
    recording: Option<(Cmd, Subscription)>,
    pub(crate) dialog: Option<Dialog>,
    dialog_error: Option<SharedString>,
    saving: saving::Saving,
    /// What waits for the picture to be saved.
    after_save: Option<Then>,
    /// The question about unsaved changes is answered: nothing asks again on the
    /// way out.
    leaving: bool,
    /// A file the Save dialog has warned about replacing.
    replaces: Option<PathBuf>,
    /// The size of the file to be, and the options it was counted for.
    counted: Option<(saving::Counted, Option<u64>)>,
    counting: bool,

    pub(crate) task: Option<Task>,
    pub(crate) notice: Option<SharedString>,
    notices: u64,
    /// Set while a slideshow runs; its number tells an old timer to stop.
    pub(crate) slideshow: Option<u64>,
    slideshows: u64,
    /// What a slideshow in random order has shown in this round.
    slides_seen: HashSet<PathBuf>,
    /// Counts histograms asked for, so an older one doesn't replace a newer.
    counts: u64,
    /// Tells an old animation timer to stop.
    plays: u64,
    /// A place in [`SPEEDS`].
    speed: usize,

    drag: Option<Drag>,
    /// The last window place of a drag, and whether the picture moves because
    /// that is past the canvas.
    hand: Point<Pixels>,
    edge_pans: bool,
    /// The picture point under the pointer.
    pointer: Option<(f64, f64)>,
    canvas: Bounds<Pixels>,
    scale: f32,
    tracks: HashMap<&'static str, Track>,
    /// The bar of the histogram under the pointer.
    bar: Option<usize>,
    updates: updates::Updates,
    /// Which groups of file types are Pixelforge's, as Settings last saw it.
    types: [bool; 4],
    /// Counts the moves of the window, so only the last one is written down.
    moves: u64,
    _appearance: Subscription,
    _moved: [Subscription; 2],
}

impl Workbench {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        settings: Settings,
        settings_path: PathBuf,
        own_menu_bar: bool,
    ) -> Workbench {
        let appearance = cx.observe_window_appearance(window, |this, _, cx| {
            if theme::apply(cx, this.settings.appearance) {
                cx.notify();
            }
        });
        let moved = [
            cx.observe_window_bounds(window, Self::window_moved),
            cx.observe_window_display(window, Self::window_moved),
        ];
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.may_close(window, cx))
                .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut values = Values::default();
        let fast = usize::from(settings.fast_model);
        values.set("cutout.model", values::Value::Index(fast));
        Workbench {
            focus,
            dialog_focus: cx.focus_handle(),
            menu_bar: own_menu_bar.then(|| AppMenuBar::new(cx)),
            settings,
            settings_path,
            shown: Shown::Nothing,
            siblings: Siblings::default(),
            generation: 0,
            work: None,
            works: 0,
            drops: None,
            opening: false,
            turns: 0,
            notches: wheel::Notches::default(),
            asked: None,
            waiting: VecDeque::new(),
            shapes: 0,
            viewport: Viewport::new(),
            compare: None,
            editor: false,
            tool: ToolId::Hand,
            panel_open: true,
            info: false,
            values,
            fields: HashMap::new(),
            foreground: Rgba([0x1F, 0x1D, 0x18, 255]),
            background: Rgba([0xF7, 0xF4, 0xEE, 255]),
            curves: Default::default(),
            levels: Default::default(),
            balance: Default::default(),
            mark_source: None,
            mark_picture: None,
            overlay_tried: false,
            preview: preview::Preview::default(),
            quad: None,
            horizon: false,
            crop: None,
            crop_exact: false,
            outline: None,
            film: overlay::Film::default(),
            quick_mask: false,
            marks: models::Marks::default(),
            erasing: None,
            mark_films: Default::default(),
            cut: None,
            recut_waits: false,
            model_uses: 0,
            stroke: None,
            line: None,
            lifted: None,
            text_at: None,
            raised: None,
            steps: None,
            side: Bounds::default(),
            room: None,
            thumbnails: layering::Thumbnails::default(),
            together: layering::Together::default(),
            naming: None,
            look_before: None,
            font: "sans-serif".to_string(),
            marquee_size: (0., 0.),
            recording: None,
            dialog: None,
            dialog_error: None,
            saving: saving::Saving::default(),
            after_save: None,
            leaving: false,
            replaces: None,
            counted: None,
            counting: false,
            task: None,
            notice: None,
            notices: 0,
            slideshow: None,
            slideshows: 0,
            slides_seen: HashSet::new(),
            counts: 0,
            plays: 0,
            speed: 0,
            drag: None,
            hand: Point::default(),
            edge_pans: false,
            pointer: None,
            canvas: Bounds::default(),
            scale: 1.,
            tracks: HashMap::new(),
            bar: None,
            updates: updates::Updates::default(),
            types: [false; 4],
            moves: 0,
            _appearance: appearance,
            _moved: moved,
        }
    }

    pub(crate) fn document(&self) -> Option<&Document> {
        match &self.shown {
            Shown::Picture(document) => Some(document),
            _ => None,
        }
    }

    fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.shown {
            Shown::Picture(document) => Some(document),
            _ => None,
        }
    }

    /// The size the picture has now, after the edits.
    fn picture_size(&self) -> Option<(u32, u32)> {
        self.document().map(|document| document.stack().size())
    }

    /// The profile of the open picture, when it isn't sRGB.
    fn profile(&self) -> Option<&Arc<Profile>> {
        self.document()?.picture.profile.as_ref()
    }

    /// sRGB pixels from elsewhere, as the open picture keeps its own.
    fn keep_colours(&self, pixels: &mut RgbaImage) {
        if let Some(profile) = self.profile() {
            profile.keep(pixels);
        }
    }

    fn is_changed(&self) -> bool {
        self.document()
            .is_some_and(|document| document.history.is_changed() || document.details_changed)
    }

    // Opening

    /// Show `path`, after asking about unsaved changes.
    pub fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // What is held or lifted belongs to the picture about to go, and a look
        // at an earlier step must not pass for a picture without changes.
        self.let_go(window, cx);
        self.leave_steps(window, cx);
        self.settle_lifted(window, cx);
        if self.is_changed() {
            self.ask(Then::Open(path), window, cx);
        } else {
            self.load(path, window, cx);
        }
    }

    fn load(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.waiting.clear();
        self.close_picture_dialog(window, cx);
        let id = self.begin_work(format!("Opening {name}"), None, cx);
        let work = cx.background_spawn(async move {
            let loaded = load(&path);
            (Siblings::around(&path), path, loaded)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (siblings, path, loaded) = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.finish_work(id) {
                    return;
                }
                this.siblings = siblings;
                this.show(loaded, window, cx);
                if let Some(document) = this.document()
                    && document.picture.simplified
                    && document.stack().is_plain()
                {
                    this.say(
                        "The layers of this file need effects or colors that Pixelforge doesn't have: it is opened as one picture",
                        cx,
                    );
                }
                window.set_document_path(Some(&path));
                this.retitle(window);
                let turns = std::mem::take(&mut this.turns);
                if turns != 0 {
                    this.turn(turns, window, cx);
                }
            });
        })
        .detach();
    }

    fn show(
        &mut self,
        loaded: Result<Loaded, OpenError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One may have been opened while this picture was on its way.
        self.close_picture_dialog(window, cx);
        self.forget_tiles(window);
        self.compare = None;
        self.drop_frame();
        self.outline = None;
        self.film.clear(window);
        self.stroke = None;
        self.drag = None;
        self.line = None;
        self.lifted = None;
        self.text_at = None;
        self.raised = None;
        self.naming = None;
        self.look_before = None;
        self.steps = None;
        self.quick_mask = false;
        self.marks = models::Marks::default();
        self.erasing = None;
        self.cut = None;
        self.preview.clear(window);
        self.reset_tool();
        self.pointer = None;
        self.counted = None;
        self.generation += 1;
        match loaded {
            Ok(loaded) => {
                let document = Document::new(loaded, self.new_history(), !cx.reduce_motion());
                let (width, height) = document.stack().size();
                let playing = document.playing;
                self.shown = Shown::Picture(Box::new(document));
                self.fit_mark();
                self.viewport.set_picture(width, height);
                match self.settings.open_zoom {
                    OpenZoom::Fit => self.viewport.set_fit(Fit::Whole),
                    OpenZoom::Actual => self.viewport.zoom_to(1., (0., 0.)),
                    OpenZoom::Keep => {}
                }
                if playing {
                    self.play(window, cx);
                }
                self.prepare_crop();
            }
            Err(error) => self.shown = Shown::Failed(error),
        }
        cx.notify();
    }

    /// The renderer keeps a texture for every tile until it is told not to.
    fn forget_tiles(&mut self, window: &mut Window) {
        if let Shown::Picture(document) = &mut self.shown {
            document.tiles.clear(window);
        }
        if let Some(compare) = &mut self.compare {
            compare.document.tiles.clear(window);
            compare.drop_difference(window);
        }
    }

    /// The name in the title bar; the dot or star of an unsaved file is the
    /// system's.
    fn retitle(&self, window: &mut Window) {
        let product = crate::config::PRODUCT_NAME;
        let name = match &self.shown {
            Shown::Picture(document) => Some(document.picture.name()),
            _ => None,
        };
        let star = if self.is_changed() && !cfg!(target_os = "macos") {
            "*"
        } else {
            ""
        };
        match name {
            Some(name) => window.set_window_title(&format!("{star}{name} - {product}")),
            None => window.set_window_title(product),
        }
        window.set_window_edited(self.is_changed());
    }

    /// Start work that takes the place of any other. The status bar names it
    /// if it is still going on after a moment, with its progress when it comes
    /// with a job.
    fn begin_work(&mut self, label: String, job: Option<Job>, cx: &mut Context<Self>) -> u64 {
        if let Some(replaced) = std::mem::replace(&mut self.drops, job.clone()) {
            replaced.cancel();
        }
        // Its Cancel would stop the work that takes its place.
        self.task = None;
        self.works += 1;
        let id = self.works;
        self.work = Some(id);
        self.opening = job.is_none();
        self.turns = 0;
        self.asked = None;
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(SHOW_WORK_AFTER).await;
                let goes_on = this.update(cx, |this, cx| {
                    let goes_on = this.work == Some(id);
                    if goes_on {
                        this.task = Some(Task {
                            label: label.clone(),
                            done: job.as_ref().map(Job::done),
                            job: job.clone(),
                        });
                        cx.notify();
                    }
                    goes_on
                });
                if !goes_on.unwrap_or(false) || job.is_none() {
                    return;
                }
            }
        })
        .detach();
        id
    }

    /// Whether the work `id` still counts; its result is dropped otherwise.
    fn finish_work(&mut self, id: u64) -> bool {
        if self.work != Some(id) {
            return false;
        }
        self.work = None;
        self.drops = None;
        self.opening = false;
        self.task = None;
        true
    }

    /// The picture `step` places away in the folder.
    fn turn(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening {
            self.turns += step;
            return;
        }
        match self.siblings.step(step).cloned() {
            Some(path) => self.open(path, window, cx),
            None if self.document().is_some() => {
                self.say("This is the only picture in the folder", cx)
            }
            None => {}
        }
    }

    /// The words about the viewer's frame go along with it.
    fn drop_frame(&mut self) {
        self.crop_exact = false;
        if self.crop.take().is_some() && !self.editor {
            self.notice = None;
        }
    }

    /// The crop tool starts from the whole picture, in the chosen ratio, and the
    /// viewer without a frame.
    fn prepare_crop(&mut self) {
        self.drop_frame();
        if self.editor
            && self.tool == ToolId::Crop
            && let Some((width, height)) = self.picture_size()
        {
            let mut frame = CropFrame::whole(width, height);
            if let Some(ratio) = self.crop_ratio() {
                frame.set_ratio(ratio);
            }
            self.crop = Some(frame);
        }
        let margin = if self.crop.is_some() { CROP_MARGIN } else { 0. };
        self.viewport.set_margin(f64::from(margin * self.scale));
    }

    /// The viewer has no place to choose one.
    fn crop_ratio(&self) -> Option<f64> {
        let (width, height) = self.picture_size().filter(|_| self.editor)?;
        match self.values.index("crop.ratio") {
            1 => Some(f64::from(width) / f64::from(height)),
            2 => Some(1.),
            3 => Some(4. / 3.),
            4 => Some(3. / 2.),
            5 => Some(16. / 9.),
            6 => Some(9. / 16.),
            _ => None,
        }
    }

    // Animations

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.plays += 1;
        let run = self.plays;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(Some(delay)) = this.update(cx, |this, _| {
                    let document = this.document()?;
                    (this.plays == run && document.playing)
                        .then(|| document.delays[document.frame].div_f32(SPEEDS[this.speed]))
                }) else {
                    return;
                };
                cx.background_executor().timer(delay).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.plays == run
                        && let Some(document) = this.document()
                        && document.playing
                    {
                        let next = (document.frame + 1) % document.frames.len();
                        this.show_frame(next, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn step_frame(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(document) = self.document_mut() {
            document.playing = false;
            let count = document.frames.len() as isize;
            let frame = (document.frame as isize + step).rem_euclid(count) as usize;
            self.show_frame(frame, window, cx);
        }
    }

    /// An edit belongs to one frame, so an animation waits on it.
    fn stop_playing(&mut self) {
        if let Some(document) = self.document_mut() {
            document.playing = false;
        }
    }

    /// Every change of the frame or page on the screen comes through here: a
    /// stroke and lifted pixels are put down on the one they were made on.
    fn show_frame(&mut self, frame: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .document()
            .is_none_or(|document| document.frame == frame)
        {
            return;
        }
        if self.drag == Some(Drag::Paint) {
            self.drag = None;
        }
        self.end_stroke(window, cx);
        self.settle_lifted(window, cx);
        // A finished cut holds the pixels of its frame: changed here, it would
        // lay them over another one.
        self.cut = None;
        let before = self.picture_size();
        let Some(document) = self.document_mut() else {
            return;
        };
        document.frame = frame;
        // A frame that only goes by while the animation plays has no
        // histogram to stop for; it is counted when the playing stops.
        let still = !document.playing;
        let (width, height) = document.stack().size();
        // The pages of a file may differ in size.
        if before != Some((width, height)) {
            document.selection = None;
            self.drop_places();
            self.viewport.set_picture(width, height);
            self.prepare_crop();
        }
        if still {
            self.refresh_histogram(cx);
        }
        self.difference_outdated(window, cx);
        cx.notify();
    }

    // Slideshow

    fn start_slideshow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.siblings.files().len() < 2 {
            self.say("A slideshow needs a folder with two pictures or more", cx);
            return;
        }
        self.slideshows += 1;
        let run = self.slideshows;
        self.slideshow = Some(run);
        self.slides_seen.clear();
        if !window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(Some(hold)) = this.update(cx, |this, _| {
                    (this.slideshow == Some(run))
                        .then(|| Duration::from_secs_f32(this.settings.slideshow_seconds))
                }) else {
                    return;
                };
                cx.background_executor().timer(hold).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.slideshow == Some(run) {
                        this.next_slide(window, cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn next_slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (place, total) = self.siblings.place();
        if self.settings.slideshow_shuffle {
            self.random_slide(window, cx);
        } else if place == total && !self.settings.slideshow_repeat {
            self.stop_slideshow(window, cx);
        } else {
            self.turn(1, window, cx);
        }
    }

    /// Every picture once in a random order, then all of them again when the
    /// show is to start over.
    fn random_slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The one still opening has had no time on the screen.
        if self.opening {
            return;
        }
        let files = self.siblings.files();
        let (place, _) = self.siblings.place();
        let Some(current) = files.get(place - 1) else {
            return;
        };
        self.slides_seen.insert(current.clone());
        let all_seen = files.iter().all(|file| self.slides_seen.contains(file));
        if all_seen && self.settings.slideshow_repeat {
            self.slides_seen.retain(|seen| seen == current);
        }
        let unseen: Vec<&PathBuf> = files
            .iter()
            .filter(|file| !self.slides_seen.contains(*file))
            .collect();
        if unseen.is_empty() {
            return self.stop_slideshow(window, cx);
        }
        let next = unseen[random(unseen.len() as u64) as usize].clone();
        self.open(next, window, cx);
    }

    fn stop_slideshow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.slideshow.take().is_some() {
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            cx.notify();
        }
    }

    // Comparing

    fn start_compare(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let work = cx.background_spawn(async move { load(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match loaded {
                    Ok(loaded) => {
                        this.stop_compare(window);
                        this.compare = Some(Compare {
                            document: Document::new(loaded, History::new(0, None), false),
                            difference: None,
                            show_difference: false,
                            offset: (0., 0.),
                            outdated: true,
                            making: None,
                        });
                        cx.notify();
                    }
                    Err(error) => this.say(in_words(&error), cx),
                }
            });
        })
        .detach();
    }

    fn stop_compare(&mut self, window: &mut Window) {
        if let Some(mut compare) = self.compare.take() {
            compare.document.tiles.clear(window);
            compare.drop_difference(window);
        }
    }

    /// Switch between the two pictures side by side and their difference.
    fn toggle_difference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.compare.as_ref().map(|compare| compare.show_difference) else {
            self.say("Pick a second picture first: View, Compare with...", cx);
            return;
        };
        if !shown && let Some(why) = self.unlike() {
            self.say(why, cx);
            return;
        }
        if let Some(compare) = &mut self.compare {
            compare.show_difference = !shown;
            // One from before the last change must not flash by.
            if compare.outdated {
                compare.drop_difference(window);
            }
        }
        cx.notify();
        self.make_difference(window, cx);
    }

    /// Why the two compared pictures have no difference to show.
    fn unlike(&self) -> Option<String> {
        let a = self.picture_size()?;
        let b = self.compare.as_ref()?.document.stack().size();
        (a != b).then(|| {
            format!(
                "The difference needs two pictures of one size: these are {}x{} and {}x{}",
                a.0, a.1, b.0, b.1
            )
        })
    }

    /// The first picture changed, or the second moved against it.
    pub(super) fn difference_outdated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(compare) = &mut self.compare {
            compare.outdated = true;
            self.make_difference(window, cx);
        }
    }

    /// Move the second picture against the first, by window pixels.
    pub(super) fn align(&mut self, by: (f64, f64), window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.viewport.zoom();
        let Some(compare) = &mut self.compare else {
            return;
        };
        let before = compare.shift();
        compare.offset.0 += by.0 / zoom;
        compare.offset.1 += by.1 / zoom;
        if compare.shift() != before {
            self.difference_outdated(window, cx);
        }
    }

    /// Make the difference off the main thread while it is shown, one at a time:
    /// what changes meanwhile is taken up once that one has landed.
    fn make_difference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unlike = self.unlike();
        let own_profile = self.profile().cloned();
        let Some(first) = self.document().map(|d| d.stack().clone()) else {
            return;
        };
        let Some(compare) = &mut self.compare else {
            return;
        };
        if !compare.show_difference || !compare.outdated || compare.making.is_some() {
            return;
        }
        if let Some(why) = unlike {
            compare.show_difference = false;
            compare.drop_difference(window);
            return self.say(why, cx);
        }
        compare.outdated = false;
        let second = compare.document.stack().clone();
        let second_profile = compare.document.picture.profile.clone();
        let (right, down) = compare.shift();
        let work = cx.background_spawn(async move {
            let as_seen = |stack: Stack, profile: Option<Arc<Profile>>| {
                let mut pixels = stack.flat();
                if let Some(profile) = profile {
                    profile.show(Arc::make_mut(&mut pixels));
                }
                pixels
            };
            let first = as_seen(first, own_profile);
            let second = as_seen(second, second_profile);
            // Where the second doesn't reach, the first shows as it is.
            let mut placed = RgbaImage::new(first.width(), first.height());
            image::imageops::replace(&mut placed, &*second, right, down);
            let difference = crate::picture::stats::difference(&first, &placed);
            Stack::of(Arc::new(difference), false)
        });
        compare.making = Some(cx.spawn_in(window, async move |this, cx| {
            let difference = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(compare) = &mut this.compare else {
                    return;
                };
                compare.making = None;
                let made = (difference, TileCache::default());
                if let Some((_, mut before)) = compare.difference.replace(made) {
                    before.clear(window);
                }
                cx.notify();
                this.make_difference(window, cx);
            });
        }));
    }

    // Messages

    /// A line in the status bar that goes away by itself.
    pub(crate) fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self.notices += 1;
        let number = self.notices;
        cx.notify();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor().timer(NOTICE_STAYS).await;
            let _ = this.update(cx, |this, cx| {
                if this.notices == number {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Closing

    /// Asked by the system when the window is about to close or the app to quit.
    /// An unsaved picture gets its question first.
    pub(crate) fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.let_go(window, cx);
        self.leave_steps(window, cx);
        self.settle_lifted(window, cx);
        if self.is_changed() && !self.leaving {
            self.ask(Then::Close, window, cx);
            return false;
        }
        self.save_settings();
        true
    }

    /// Quit without another question.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.leaving = true;
        cx.quit();
    }

    /// The window has another place, size or state: kept for the next start
    /// once it rests. A slideshow fills the screen only as long as it runs.
    fn window_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = Frame::of(window, cx).or(self.settings.window);
        if self.slideshow.is_some() || frame == self.settings.window {
            return;
        }
        self.settings.window = frame;
        self.moves += 1;
        let number = self.moves;
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor().timer(WINDOW_RESTS).await;
            let _ = this.update(cx, |this, _| {
                if this.moves == number {
                    this.save_settings();
                }
            });
        })
        .detach();
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.save(&self.settings_path) {
            log::error!("cannot save the settings: {e}");
        }
    }

    /// Put the window in a debug scenario's state.
    #[cfg(debug_assertions)]
    pub fn begin(
        &mut self,
        stage: crate::scenario::Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = stage.open else {
            return;
        };
        self.open(path, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            for cmd in stage.commands {
                // Each command waits for the one before it to show.
                loop {
                    let ready = this.update(cx, |this, _| {
                        !matches!(this.shown, Shown::Nothing) && this.work.is_none()
                    });
                    match ready {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(_) => return,
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                }
                let _ = this.update_in(cx, |this, window, cx| this.run(*cmd, window, cx));
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(path) = stage.compare {
                    this.start_compare(path, window, cx);
                }
                if stage.task {
                    this.task = Some(Task {
                        label: "Upscaling 2x".to_string(),
                        done: Some(0.38),
                        job: Some(Job::default()),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// A number below `limit`, different enough from call to call for picking the
/// next slide.
fn random(limit: u64) -> u64 {
    use std::hash::{BuildHasher, Hasher, RandomState};
    RandomState::new().build_hasher().finish() % limit.max(1)
}
