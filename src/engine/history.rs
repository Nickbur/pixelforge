//! Undo and redo (spec PT-11, CQ-04). A brush stroke keeps only the rectangle
//! it changed, a resize the whole picture. Everything kept stays inside a
//! memory budget: past it the oldest steps move to a scratch folder, or are
//! let go when the user wants no scratch files.

use super::Area;
use super::layers::{Layer, Look, Stack};
use super::mask::Mask;
use super::original::{Source, pixels_of};
use crate::picture::lossless::Turn;
use image::RgbaImage;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// What a step puts back.
#[derive(Debug)]
pub enum Change {
    /// Every frame, with its smaller copies, so going back is instant.
    Whole(Vec<Stack>),
    /// One rectangle of one layer, and what the layer was drawn from: see
    /// [`Change::patch`].
    Patch {
        frame: usize,
        layer: usize,
        area: Area,
        pixels: RgbaImage,
        source: Option<Source>,
        /// The layer has the same original after the step, only placed
        /// otherwise. Its pixels are then the layer's and not the step's.
        shared: bool,
    },
    /// `take` layers of a frame, from `at` up, give way to `put`.
    Layers {
        frame: usize,
        at: usize,
        take: usize,
        put: Vec<Layer>,
        active: usize,
    },
    /// A layer goes to another place. Only a picture of one frame has more
    /// than one.
    Order {
        from: usize,
        to: usize,
    },
    Look {
        layer: usize,
        look: Look,
    },
    /// Only the selection changed.
    Nothing,
}

impl Change {
    /// What `area` of the active layer of `stack` was, and what the layer was
    /// drawn from. `stack` is as the step left it.
    pub fn patch(
        frame: usize,
        stack: &Stack,
        area: Area,
        pixels: RgbaImage,
        source: Option<Source>,
    ) -> Change {
        let before = source.as_ref().and_then(Source::original);
        let shared = before.is_some_and(|before| {
            let now = stack.layer().original();
            now.is_some_and(|now| now.shares(before))
        });
        Change::Patch {
            frame,
            layer: stack.active(),
            area,
            pixels,
            source,
            shared,
        }
    }

    fn bytes(&self) -> u64 {
        let size = |pixels: &RgbaImage| pixels.as_raw().len() as u64;
        match self {
            Change::Whole(frames) => frames.iter().map(Stack::bytes).sum(),
            Change::Patch {
                pixels,
                source,
                shared,
                ..
            } => {
                let original = pixels_of(source.as_ref()).filter(|_| !shared);
                size(pixels) + original.map_or(0, |pixels| size(pixels))
            }
            Change::Layers { put, .. } => put.iter().map(Layer::bytes).sum(),
            Change::Order { .. } | Change::Look { .. } | Change::Nothing => 0,
        }
    }
}

/// What has to be drawn again after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redraw {
    Whole,
    Area(usize, Area),
    /// All of it; every place on the picture is where it was.
    Layers,
    Selection,
}

impl Redraw {
    /// What two steps in a row ask for together.
    pub fn joined(self, other: Redraw) -> Redraw {
        match (self, other) {
            (Redraw::Selection, other) | (other, Redraw::Selection) => other,
            (Redraw::Whole, _) | (_, Redraw::Whole) => Redraw::Whole,
            (Redraw::Area(frame, a), Redraw::Area(same, b)) if frame == same => {
                Redraw::Area(frame, a.union(b))
            }
            _ => Redraw::Layers,
        }
    }
}

enum Kept {
    Memory(Change),
    Disk(ScratchFile),
    /// Being taken by undo or redo.
    Taken,
}

struct Step {
    label: &'static str,
    kept: Arc<Mutex<Kept>>,
    /// What it takes in memory; a step on the disk counts as nothing.
    bytes: u64,
    /// The selection before the step, when the step changed it.
    selection: Option<Option<Arc<Mask>>>,
    /// The file differs by this step; a selection is not part of it.
    in_file: bool,
    /// The same step on the blocks of a JPEG, when there is one.
    turn: Option<Turn>,
}

/// The picture a step works on.
pub struct State<'a> {
    pub frames: &'a mut Vec<Stack>,
    pub selection: &'a mut Option<Arc<Mask>>,
}

pub struct History {
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// How many changes the saved file is behind; `None` once its state is
    /// out of reach.
    unsaved: Option<isize>,
    budget: u64,
    scratch: Option<PathBuf>,
    /// A step left the memory since the window last asked.
    overflowed: bool,
}

impl History {
    /// `budget` in bytes; `scratch` is the folder for steps past it.
    pub fn new(budget: u64, scratch: Option<PathBuf>) -> History {
        History {
            undo: VecDeque::new(),
            redo: Vec::new(),
            unsaved: Some(0),
            budget,
            scratch,
            overflowed: false,
        }
    }

    pub fn set_limits(&mut self, budget: u64, scratch: Option<PathBuf>) {
        self.budget = budget;
        self.scratch = scratch;
        self.hold_budget();
    }

    /// Remember how it was before a change just made. `selection` is the one
    /// before, when the change touched it.
    pub fn push(
        &mut self,
        label: &'static str,
        before: Change,
        selection: Option<Option<Arc<Mask>>>,
    ) {
        if self.unsaved.is_some_and(|steps| steps < 0) {
            // The file's state was among the steps redo loses here.
            self.unsaved = None;
        }
        self.redo.clear();
        // A selection is not part of the file.
        if !matches!(before, Change::Nothing) {
            self.unsaved = self.unsaved.map(|steps| steps + 1);
        }
        self.undo.push_back(Step {
            label,
            in_file: !matches!(before, Change::Nothing),
            turn: None,
            bytes: before.bytes(),
            kept: Arc::new(Mutex::new(Kept::Memory(before))),
            selection,
        });
        self.hold_budget();
    }

    pub fn undo(&mut self, state: State) -> Option<(&'static str, Redraw)> {
        let step = self.undo.pop_back()?;
        let (step, redraw) = swap(step, state)?;
        if redraw != Redraw::Selection {
            self.unsaved = self.unsaved.map(|steps| steps - 1);
        }
        let label = step.label;
        self.redo.push(step);
        self.spill_far();
        Some((label, redraw))
    }

    pub fn redo(&mut self, state: State) -> Option<(&'static str, Redraw)> {
        let step = self.redo.pop()?;
        let (step, redraw) = swap(step, state)?;
        if redraw != Redraw::Selection {
            self.unsaved = self.unsaved.map(|steps| steps + 1);
        }
        let label = step.label;
        self.undo.push_back(step);
        self.spill_far();
        Some((label, redraw))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Whether the picture differs from the file on the disk.
    pub fn is_changed(&self) -> bool {
        self.unsaved != Some(0)
    }

    /// The file now holds what the window shows.
    pub fn saved(&mut self) {
        self.unsaved = Some(0);
    }

    /// The step just pushed can be made on a JPEG without decoding it.
    pub fn mark_turn(&mut self, turn: Turn) {
        if let Some(step) = self.undo.back_mut() {
            step.turn = Some(turn);
        }
    }

    /// The turns that lead from the file on the disk to what the window shows;
    /// `None` when anything else was done, or the way goes back.
    pub fn turns(&self) -> Option<Vec<Turn>> {
        let steps = usize::try_from(self.unsaved?).ok()?;
        let mut turns = Vec::with_capacity(steps);
        for step in self
            .undo
            .iter()
            .rev()
            .filter(|step| step.in_file)
            .take(steps)
        {
            turns.push(step.turn?);
        }
        turns.reverse();
        (turns.len() == steps).then_some(turns)
    }

    /// The names of the changes made, oldest first (spec MD-06).
    pub fn labels(&self) -> impl Iterator<Item = &'static str> {
        self.undo.iter().map(|step| step.label)
    }

    /// What can be taken back, the latest first.
    pub fn behind(&self) -> impl Iterator<Item = &'static str> {
        self.undo.iter().rev().map(|step| step.label)
    }

    /// What can be made again, the next first.
    pub fn ahead(&self) -> impl Iterator<Item = &'static str> {
        self.redo.iter().rev().map(|step| step.label)
    }

    /// Whether steps left the memory since the last call, to say it once.
    pub fn take_overflow(&mut self) -> bool {
        std::mem::take(&mut self.overflowed)
    }

    fn in_memory(&self) -> u64 {
        let steps = self.undo.iter().chain(&self.redo);
        steps.map(|step| step.bytes).sum()
    }

    /// After a new step the oldest ones make room; the newest always stays, or
    /// the change just made could not be taken back.
    fn hold_budget(&mut self) {
        if self.scratch.is_some() {
            self.overflowed |= self.spill_far();
            return;
        }
        // Steps before a lost one can't be reached either.
        while self.in_memory() > self.budget && self.undo.len() > 1 {
            self.overflowed = true;
            self.undo.pop_front();
        }
    }

    /// Past the budget the steps farthest from here, in either direction, go to
    /// the disk. Nothing is lost by it: going along the history is no new step.
    fn spill_far(&mut self) -> bool {
        let Some(folder) = self.scratch.clone() else {
            return false;
        };
        let mut spilled = false;
        let (mut oldest, mut last) = (0, 0);
        while self.in_memory() > self.budget {
            let behind = self.undo.len() - oldest;
            let ahead = self.redo.len() - last;
            if behind.max(ahead) <= 1 {
                break;
            }
            let step = if behind >= ahead {
                oldest += 1;
                &mut self.undo[oldest - 1]
            } else {
                last += 1;
                &mut self.redo[last - 1]
            };
            if step.bytes > 0 {
                step.bytes = 0;
                spill(step.kept.clone(), folder.clone());
                spilled = true;
            }
        }
        spilled
    }
}

fn lock(kept: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    kept.lock().expect("no panic holds the lock")
}

/// Exchange what the step keeps with what the picture shows, so the same step
/// works in the other direction next time.
fn swap(step: Step, state: State) -> Option<(Step, Redraw)> {
    let kept = std::mem::replace(&mut *lock(&step.kept), Kept::Taken);
    let change = match kept {
        Kept::Memory(change) => change,
        Kept::Disk(file) => match file.read() {
            Ok(change) => change,
            Err(e) => {
                log::error!("cannot read an undo step back: {e}");
                return None;
            }
        },
        Kept::Taken => return None,
    };
    let (other, redraw) = match change {
        Change::Whole(frames) => (
            Change::Whole(std::mem::replace(state.frames, frames)),
            Redraw::Whole,
        ),
        Change::Patch {
            frame,
            layer,
            area,
            pixels,
            source,
            shared,
        } => {
            let stack = state.frames.get_mut(frame)?;
            stack.set_active(layer);
            let now = stack.pyramid().copy(area);
            let held = stack.layer().source.clone();
            let source = match (source, pixels_of(held.as_ref())) {
                (Some(source), Some(pixels)) if shared => Some(source.with_pixels(pixels)),
                (source, _) => source,
            };
            stack.write(area, &pixels);
            stack.set_source(source);
            (
                Change::patch(frame, stack, area, now, held),
                Redraw::Area(frame, area),
            )
        }
        Change::Layers {
            frame,
            at,
            take,
            put,
            active,
        } => {
            let stack = state.frames.get_mut(frame)?;
            let (was, count) = (stack.active(), put.len());
            let put = stack.splice(at, take, put, active);
            (
                Change::Layers {
                    frame,
                    at,
                    take: count,
                    put,
                    active: was,
                },
                Redraw::Layers,
            )
        }
        Change::Order { from, to } => {
            state.frames.first_mut()?.carry(from, to);
            (Change::Order { from: to, to: from }, Redraw::Layers)
        }
        Change::Look { layer, look } => {
            let look = state.frames.first_mut()?.swap_look(layer, look);
            (Change::Look { layer, look }, Redraw::Layers)
        }
        Change::Nothing => (Change::Nothing, Redraw::Selection),
    };
    let selection = step
        .selection
        .map(|before| std::mem::replace(state.selection, before));
    Some((
        Step {
            label: step.label,
            in_file: step.in_file,
            turn: step.turn,
            bytes: other.bytes(),
            kept: Arc::new(Mutex::new(Kept::Memory(other))),
            selection,
        },
        redraw,
    ))
}

/// Write a step out on a thread of its own: a large picture takes a while,
/// and until it is written the step stays usable in memory.
fn spill(kept: Arc<Mutex<Kept>>, folder: PathBuf) {
    std::thread::spawn(move || {
        let packed = match &*lock(&kept) {
            Kept::Memory(change) => Packed::of(change),
            _ => return,
        };
        let Some(packed) = packed else {
            return;
        };
        match ScratchFile::write(&folder, packed) {
            Ok(file) => {
                let mut kept = lock(&kept);
                // Undo may have taken the step meanwhile; the file then goes.
                if matches!(*kept, Kept::Memory(_)) {
                    *kept = Kept::Disk(file);
                }
            }
            Err(e) => log::error!("cannot write an undo step to the disk: {e}"),
        }
    });
}

/// The pixels of a step, shared with it and not copied where that is
/// possible, and the step without them.
struct Packed {
    bare: Change,
    pixels: Vec<Arc<RgbaImage>>,
}

impl Packed {
    fn of(change: &Change) -> Option<Packed> {
        let bare = |layers: &[Layer]| layers.iter().map(Layer::bare).collect::<Vec<_>>();
        let nothing = Arc::new(RgbaImage::new(0, 0));
        Some(match change {
            Change::Whole(frames) => Packed {
                bare: Change::Whole(frames.iter().map(Stack::bare).collect()),
                pixels: frames
                    .iter()
                    .flat_map(|frame| frame.layers().iter().flat_map(Layer::pictures))
                    .cloned()
                    .collect(),
            },
            Change::Patch {
                frame,
                layer,
                area,
                pixels,
                source,
                shared,
            } => Packed {
                bare: Change::Patch {
                    frame: *frame,
                    layer: *layer,
                    area: *area,
                    pixels: RgbaImage::new(0, 0),
                    source: source.as_ref().map(|s| s.with_pixels(&nothing)),
                    shared: *shared,
                },
                pixels: std::iter::once(Arc::new(pixels.clone()))
                    .chain(pixels_of(source.as_ref()).filter(|_| !shared).cloned())
                    .collect(),
            },
            Change::Layers {
                frame,
                at,
                take,
                put,
                active,
            } => Packed {
                bare: Change::Layers {
                    frame: *frame,
                    at: *at,
                    take: *take,
                    put: bare(put),
                    active: *active,
                },
                pixels: put.iter().flat_map(Layer::pictures).cloned().collect(),
            },
            Change::Order { .. } | Change::Look { .. } | Change::Nothing => return None,
        })
    }
}

/// Raw pixels in the scratch folder, deleted with the step.
struct ScratchFile {
    path: PathBuf,
    /// The step without its pixels.
    bare: Change,
    sizes: Vec<(u32, u32)>,
}

impl ScratchFile {
    fn write(folder: &Path, packed: Packed) -> std::io::Result<ScratchFile> {
        use std::io::Write;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(folder)?;
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        // Owns the path from here on, so a write that fails half way leaves
        // no file behind.
        let file = ScratchFile {
            path: folder.join(format!("{}-{number}.undo", std::process::id())),
            bare: packed.bare,
            sizes: packed.pixels.iter().map(|p| p.dimensions()).collect(),
        };
        let mut out = std::fs::File::create(&file.path)?;
        for pixels in &packed.pixels {
            out.write_all(pixels.as_raw())?;
        }
        Ok(file)
    }

    /// The step with its pixels again.
    fn read(mut self) -> std::io::Result<Change> {
        use std::io::Read;
        let mut input = std::fs::File::open(&self.path)?;
        let mut sizes = std::mem::take(&mut self.sizes).into_iter();
        let mut next = || -> std::io::Result<RgbaImage> {
            let (width, height) = sizes.next().expect("a size for every picture");
            let mut bytes = vec![0; width as usize * height as usize * 4];
            input.read_exact(&mut bytes)?;
            Ok(RgbaImage::from_raw(width, height, bytes)
                .expect("the buffer was made for this size"))
        };
        let mut bare = std::mem::replace(&mut self.bare, Change::Nothing);
        match &mut bare {
            Change::Whole(frames) => {
                for frame in frames {
                    frame.fill(&mut next)?;
                }
            }
            Change::Patch {
                pixels,
                source,
                shared,
                ..
            } => {
                *pixels = next()?;
                if let Some(Source::Original(original)) = source
                    && !*shared
                {
                    original.pixels = Arc::new(next()?);
                }
            }
            Change::Layers { put, .. } => {
                for layer in put {
                    layer.fill(&mut next)?;
                }
            }
            Change::Order { .. } | Change::Look { .. } | Change::Nothing => {}
        }
        Ok(bare)
    }
}

impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Files of a run that ended badly are of no use to this one.
pub fn clear_scratch(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_some_and(|e| e == "undo") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::original::Original;
    use crate::testing::{Folder, coordinates};
    use image::Rgba;
    use std::time::{Duration, Instant};

    fn frame(side: u32) -> Stack {
        Stack::of(Arc::new(coordinates(side, side)), false)
    }

    struct Picture {
        frames: Vec<Stack>,
        selection: Option<Arc<Mask>>,
    }

    impl Picture {
        fn new(side: u32) -> Picture {
            Picture {
                frames: vec![frame(side)],
                selection: None,
            }
        }

        fn state(&mut self) -> State<'_> {
            State {
                frames: &mut self.frames,
                selection: &mut self.selection,
            }
        }

        /// Paint a square and tell the history how it was.
        fn paint(&mut self, history: &mut History, x: u32, colour: u8) {
            let area = Area {
                x,
                y: 0,
                width: 4,
                height: 4,
            };
            let stack = &mut self.frames[0];
            let before = stack.pyramid().copy(area);
            let source = stack.layer().source.clone();
            stack.write(area, &RgbaImage::from_pixel(4, 4, Rgba([colour; 4])));
            let patch = Change::patch(0, stack, area, before, source);
            history.push("Brush", patch, None);
        }

        fn at(&self, x: u32) -> u8 {
            self.frames[0].flat().get_pixel(x, 0).0[0]
        }

        fn names(&self) -> Vec<&str> {
            let layers = self.frames[0].layers().iter();
            layers.map(|layer| layer.look.name.as_str()).collect()
        }

        /// Put a red square on a new layer and tell the history.
        fn add(&mut self, history: &mut History, name: &str) {
            let stack = &mut self.frames[0];
            let square = RgbaImage::from_pixel(3, 3, Rgba([200, 0, 0, 255]));
            let layer = Layer::of_piece(Look::named(name), stack.size(), (0, 0), &square);
            let (at, active) = (stack.active() + 1, stack.active());
            stack.splice(at, 0, vec![layer], at);
            let back = Change::Layers {
                frame: 0,
                at,
                take: 1,
                put: Vec::new(),
                active,
            };
            history.push("New layer", back, None);
        }
    }

    const PLENTY: u64 = 1 << 30;

    #[test]
    fn strokes_and_whole_changes_go_back_and_forth() {
        let mut picture = Picture::new(16);
        let mut history = History::new(PLENTY, None);
        picture.paint(&mut history, 8, 200);
        let small = vec![frame(3)];
        let before = std::mem::replace(&mut picture.frames, small);
        history.push("Resize", Change::Whole(before), None);
        assert!(history.is_changed() && history.can_undo() && !history.can_redo());
        assert_eq!(history.labels().collect::<Vec<_>>(), ["Brush", "Resize"]);
        assert_eq!(history.behind().collect::<Vec<_>>(), ["Resize", "Brush"]);

        assert_eq!(
            history.undo(picture.state()),
            Some(("Resize", Redraw::Whole))
        );
        assert_eq!((picture.frames[0].size().0, picture.at(8)), (16, 200));
        let (label, redraw) = history.undo(picture.state()).unwrap();
        assert!(matches!(redraw, Redraw::Area(0, area) if area.x == 8));
        assert_eq!((label, picture.at(8)), ("Brush", 8));
        assert!(!history.is_changed(), "back at the file");
        assert_eq!(history.ahead().collect::<Vec<_>>(), ["Brush", "Resize"]);
        assert_eq!(history.behind().count(), 0);
        assert_eq!(history.undo(picture.state()), None);

        history.redo(picture.state()).unwrap();
        assert_eq!(picture.at(8), 200);
        history.redo(picture.state()).unwrap();
        assert_eq!(picture.frames[0].size().0, 3);
        assert_eq!(history.redo(picture.state()), None);
    }

    #[test]
    fn steps_in_a_row_are_drawn_once() {
        let area = |x| Area {
            x,
            y: 0,
            width: 2,
            height: 2,
        };
        let both = Redraw::Area(0, area(0)).joined(Redraw::Area(0, area(6)));
        assert_eq!(both, Redraw::Area(0, area(0).union(area(6))));
        let frames = Redraw::Area(0, area(0)).joined(Redraw::Area(1, area(0)));
        assert_eq!(frames, Redraw::Layers);
        assert_eq!(Redraw::Selection.joined(both), both);
        assert_eq!(both.joined(Redraw::Selection), both);
        assert_eq!(both.joined(Redraw::Layers), Redraw::Layers);
        assert_eq!(Redraw::Layers.joined(Redraw::Whole), Redraw::Whole);
    }

    #[test]
    fn a_selection_comes_back_without_touching_the_file() {
        let mut picture = Picture::new(8);
        let mut history = History::new(PLENTY, None);
        picture.selection = Some(Arc::new(Mask::all(8, 8)));
        history.push("Select all", Change::Nothing, Some(None));
        assert!(!history.is_changed());
        assert_eq!(
            history.undo(picture.state()),
            Some(("Select all", Redraw::Selection))
        );
        assert!(picture.selection.is_none() && !history.is_changed());
        history.redo(picture.state()).unwrap();
        assert!(picture.selection.is_some());
    }

    #[test]
    fn saving_moves_the_state_the_file_has() {
        let mut picture = Picture::new(16);
        let mut history = History::new(PLENTY, None);
        picture.paint(&mut history, 0, 50);
        history.saved();
        assert!(!history.is_changed());
        history.undo(picture.state()).unwrap();
        assert!(history.is_changed(), "the file has the stroke");
        picture.paint(&mut history, 4, 60);
        history.undo(picture.state()).unwrap();
        assert!(history.is_changed(), "the saved state can't be reached");
    }

    #[test]
    fn without_scratch_files_the_oldest_steps_go() {
        let mut picture = Picture::new(32);
        let mut history = History::new(3 * 64, None);
        for step in 0..6 {
            picture.paint(&mut history, step * 4, 100);
        }
        assert!(history.take_overflow() && !history.take_overflow());
        let mut undone = 0;
        while history.undo(picture.state()).is_some() {
            undone += 1;
        }
        assert_eq!(undone, 3);
        assert_eq!((picture.at(0), picture.at(12)), (100, 12));
        assert!(history.is_changed());
        history.set_limits(0, None);
        assert!(history.can_redo());
    }

    #[test]
    fn steps_past_the_budget_wait_on_the_disk() {
        let folder = Folder::new("scratch");
        let files = || std::fs::read_dir(&folder.0).unwrap().count();
        let mut picture = Picture::new(600);
        let mut history = History::new(64, Some(folder.0.clone()));
        let small = vec![frame(64)];
        let before = std::mem::replace(&mut picture.frames, small);
        history.push("Resize", Change::Whole(before), None);
        for step in 0..5 {
            picture.paint(&mut history, step * 4, 100);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while files() < 5 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(files(), 5, "all but the newest");
        for step in (0..5).rev() {
            history.undo(picture.state()).unwrap();
            assert_eq!(picture.at(step * 4), (step * 4) as u8);
        }
        history.undo(picture.state()).unwrap();
        assert_eq!(picture.frames[0].pixels().as_ref(), &coordinates(600, 600));
        assert!(!history.is_changed());
        // The steps now ahead wait there as well, all but the next one.
        let until = |count: usize| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while files() != count && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(files(), count);
        };
        until(5);
        assert!(history.take_overflow() && history.ahead().count() == 6);
        history.redo(picture.state()).unwrap();
        for step in 0..5 {
            history.redo(picture.state()).unwrap();
            assert_eq!(picture.at(step * 4), 100);
        }
        assert!(!history.take_overflow(), "going along is no news");
        until(5);
        drop(history);
        until(0);
    }

    #[test]
    fn an_original_comes_back_from_memory_and_from_the_disk() {
        let folder = Folder::new("scratch-original");
        let files = |count: usize| {
            let there = || std::fs::read_dir(&folder.0).map_or(0, Iterator::count);
            let deadline = Instant::now() + Duration::from_secs(10);
            while there() != count && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(there(), count);
        };
        let pixels = Arc::new(coordinates(50, 40));
        let placed = |scale: f64| Original {
            pixels: pixels.clone(),
            centre: (10., 10.),
            scale,
            angle: 0.,
            mirrored: false,
        };
        for budget in [PLENTY, 64] {
            let mut picture = Picture::new(64);
            let mut history = History::new(budget, Some(folder.0.clone()));
            picture.frames[0].set_source(Some(Source::Original(placed(0.5))));
            // Scaled again: the step shares the original with the layer.
            let area = Area::whole(4, 4);
            let stack = &mut picture.frames[0];
            let before = (stack.pyramid().copy(area), stack.layer().source.clone());
            stack.write(area, &RgbaImage::new(4, 4));
            stack.set_source(Some(Source::Original(placed(0.2))));
            let patch = Change::patch(0, stack, area, before.0, before.1);
            assert_eq!(patch.bytes(), 64);
            history.push("Move", patch, None);
            // Painted over: from here on only the step has it.
            picture.paint(&mut history, 8, 90);
            assert_eq!(picture.frames[0].layer().source, None);
            assert_eq!(
                history.in_memory(),
                if budget == 64 { 64 + 8000 } else { 128 + 8000 }
            );
            picture.paint(&mut history, 12, 90);
            let whole = picture.frames.clone();
            history.push("Grey", Change::Whole(whole), None);
            files(if budget == 64 { 3 } else { 0 });
            for _ in 0..3 {
                history.undo(picture.state()).unwrap();
            }
            let held = |picture: &Picture| picture.frames[0].layer().original().cloned().unwrap();
            let back = held(&picture);
            assert_eq!((back.scale, &*back.pixels), (0.2, &*pixels));
            history.undo(picture.state()).unwrap();
            let first = held(&picture);
            assert_eq!((first.scale, &*first.pixels), (0.5, &*pixels));
            assert!(first.shares(&back), "there is one of it");
            history.redo(picture.state()).unwrap();
            assert_eq!(held(&picture).scale, 0.2);
            history.redo(picture.state()).unwrap();
            assert_eq!(picture.frames[0].layer().source, None);
            drop(history);
            files(0);
        }
    }

    #[test]
    fn layers_take_their_originals_to_the_disk() {
        let folder = Folder::new("scratch-layers-original");
        let mut picture = Picture::new(32);
        let original = Original {
            pixels: Arc::new(coordinates(20, 10)),
            centre: (5., 5.),
            scale: 0.5,
            angle: 10.,
            mirrored: true,
        };
        picture.frames[0].set_source(Some(Source::Original(original.clone())));
        let packed = Packed::of(&Change::Whole(picture.frames.clone())).unwrap();
        assert_eq!(packed.pixels.len(), 2);
        let layers = Change::Layers {
            frame: 0,
            at: 0,
            take: 1,
            put: picture.frames[0].layers().to_vec(),
            active: 0,
        };
        let Change::Whole(frames) = ScratchFile::write(&folder.0, packed)
            .unwrap()
            .read()
            .unwrap()
        else {
            panic!("another change came back");
        };
        let packed = Packed::of(&layers).unwrap();
        let Change::Layers { put, .. } = ScratchFile::write(&folder.0, packed)
            .unwrap()
            .read()
            .unwrap()
        else {
            panic!("another change came back");
        };
        for layer in [frames[0].layer(), &put[0]] {
            let back = layer.original().unwrap();
            assert_eq!(back.pixels, original.pixels);
            assert_eq!((back.angle, back.mirrored), (10., true));
            assert_eq!(layer.kept().as_ref(), &coordinates(32, 32));
        }
        assert_eq!(layers.bytes(), 20 * 10 * 4 + 32 * 32 * 4);
    }

    #[test]
    fn going_back_and_forth_loses_nothing_without_a_disk() {
        // A step that makes the picture larger weighs more once it is undone.
        let mut picture = Picture::new(8);
        let mut history = History::new(3_000, None);
        for step in 0..2 {
            picture.paint(&mut history, step * 4, 100);
        }
        let large = vec![frame(64)];
        let before = std::mem::replace(&mut picture.frames, large);
        history.push("Resize", Change::Whole(before), None);
        assert_eq!(history.behind().count(), 3);
        for _ in 0..3 {
            history.undo(picture.state()).unwrap();
        }
        for _ in 0..3 {
            history.redo(picture.state()).unwrap();
        }
        assert_eq!(history.behind().count(), 3);
        assert_eq!(picture.frames[0].size().0, 64);
    }

    #[test]
    fn layers_come_and_go_in_both_directions() {
        let mut picture = Picture::new(16);
        let mut history = History::new(PLENTY, None);
        picture.add(&mut history, "One");
        picture.add(&mut history, "Two");
        picture.paint(&mut history, 0, 90);
        let stack = &mut picture.frames[0];
        stack.carry(2, 0);
        history.push("Layer order", Change::Order { from: 0, to: 2 }, None);
        let half = Look {
            opacity: 0.5,
            ..Look::named("Half")
        };
        let look = stack.swap_look(1, half);
        history.push("Opacity", Change::Look { layer: 1, look }, None);
        assert_eq!(picture.names(), ["Two", "Half", "One"]);

        for names in [
            vec!["Two", "Background", "One"],
            vec!["Background", "One", "Two"],
        ] {
            let (_, redraw) = history.undo(picture.state()).unwrap();
            assert_eq!((redraw, picture.names()), (Redraw::Layers, names));
        }
        picture.frames[0].set_active(0);
        let (_, redraw) = history.undo(picture.state()).unwrap();
        assert!(matches!(redraw, Redraw::Area(0, _)));
        assert_eq!(picture.frames[0].active(), 2, "the stroke was on this one");
        assert_eq!(picture.at(0), 200);
        history.undo(picture.state()).unwrap();
        history.undo(picture.state()).unwrap();
        assert_eq!((picture.names(), picture.at(2)), (vec!["Background"], 2));
        assert!(picture.frames[0].is_plain() && !history.is_changed());

        while history.redo(picture.state()).is_some() {}
        assert_eq!(picture.names(), ["Two", "Half", "One"]);
        picture.frames[0].carry(0, 2);
        // The stroke let some of the red under it through.
        assert_eq!(picture.at(0), 161);
    }

    #[test]
    fn layers_taken_out_wait_on_the_disk_too() {
        let folder = Folder::new("scratch-layers");
        let files = || std::fs::read_dir(&folder.0).unwrap().count();
        let mut picture = Picture::new(700);
        let mut history = History::new(64, Some(folder.0.clone()));
        picture.add(&mut history, "One");
        let seen = picture.frames[0].flat();
        let before = picture.frames.clone();
        history.push("Filter", Change::Whole(before), None);
        picture.frames[0].set_active(0);
        let put = picture.frames[0].splice(1, 1, Vec::new(), 0);
        let back = Change::Layers {
            frame: 0,
            at: 1,
            take: 0,
            put,
            active: 1,
        };
        history.push("Delete layer", back, None);
        picture.paint(&mut history, 0, 9);
        let deadline = Instant::now() + Duration::from_secs(10);
        while files() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(files(), 2);
        history.undo(picture.state()).unwrap();
        history.undo(picture.state()).unwrap();
        assert!(picture.frames[0].flat() == seen);
        picture.frames[0].set_active(0);
        history.undo(picture.state()).unwrap();
        assert_eq!(picture.names(), ["Background", "One"]);
        assert!(picture.frames[0].flat() == seen);
        assert_eq!(picture.frames[0].active(), 1);
    }

    #[test]
    fn leftovers_of_an_earlier_run_are_cleared() {
        let folder = Folder::new("scratch-leftovers");
        std::fs::write(folder.0.join("1-1.undo"), "x").unwrap();
        std::fs::write(folder.0.join("settings.json"), "{}").unwrap();
        clear_scratch(&folder.0);
        clear_scratch(&folder.0.join("gone"));
        assert!(!folder.0.join("1-1.undo").exists());
        assert!(folder.0.join("settings.json").exists());
    }
}
