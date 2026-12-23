//! What each command does, and what the sub-panels' values change.

use super::command::Cmd;
use super::controls::{Pick, PickFont};
use super::crop::{CropFrame, MARGINS};
use super::dialogs::{self, Dialog, Then};
use super::files::{Question, ask_for_file};
use super::saving::Saving;
use super::theme;
use super::tools::{REPLACE_HUE, RESAMPLERS, ToolId};
use super::values::Value;
use super::viewport::Fit;
use super::{Drag, Outline, Task, Workbench};
use crate::associations::Group;
use crate::engine::blend::Blend;
use crate::engine::mask::Mask;
use crate::engine::shapes;
use crate::engine::tone::Auto;
use crate::picture::edit::Edit;
use crate::picture::lossless::Turn;
use crate::picture::stats;
use crate::picture::{Kind, decode};
use crate::settings::{Appearance, OpenZoom, Wheel};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::*;
use image::imageops::FilterType;
use image::{Rgba, RgbaImage};

/// A side may be this long, and a picture this large: 200 megapixels (spec
/// CQ-01).
const LONGEST_SIDE: u32 = 65_535;
const MOST_PIXELS: u64 = 200_000_000;

/// What the size fields take.
const SIZE_LIMITS: &str = "Width and height go from 1 to 65535 px, up to 200 megapixels.";

/// The print resolution offered for a file that has none.
const USUAL_DPI: f32 = 300.;

/// How far an arrow key moves the picture, in pixels of the window.
const ARROW: f64 = 60.;

impl Workbench {
    pub(crate) fn run(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        // A dialog takes the keys and the menus until it is answered.
        if self.dialog.is_some() && !matches!(cmd, Cmd::Confirm | Cmd::Cancel | Cmd::Close) {
            return;
        }
        if needs_picture(cmd) && self.document().is_none() {
            return;
        }
        // Escape lets an outline that is being drawn go, it doesn't make it.
        let draws_outline = matches!(self.drag, Some(Drag::Select(..) | Drag::Mark(..)));
        if !(cmd == Cmd::Cancel && draws_outline) {
            self.let_go(window, cx);
        }
        if cmd != Cmd::Cancel {
            self.leave_steps(window, cx);
        }
        let resets_move = cmd == Cmd::Reset && self.tool == ToolId::Move;
        if self.lifted.is_some() && !leaves_lifted(cmd) && !resets_move {
            self.settle_lifted(window, cx);
        }
        self.do_or_queue(cmd, window, cx);
    }

    /// The command itself. `run` is what keys, menus and buttons call.
    pub(super) fn perform(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            Cmd::Cut | Cmd::Copy => self.copy(cmd == Cmd::Cut, window, cx),
            Cmd::Paste => self.paste(window, cx),
            Cmd::QuickMask => {
                self.quick_mask = !self.quick_mask;
                if self.quick_mask && self.selection().is_none() {
                    self.say("Paint with the brush: black hides, white selects", cx);
                }
            }
            Cmd::FillSelection | Cmd::StrokeSelection => self.fill_selection(cmd, None, window, cx),
            Cmd::PatternFill => self.pick_pattern(window, cx),
            Cmd::FixText => self.settle_lifted(window, cx),
            Cmd::Open => self.pick_file(false, window, cx),
            Cmd::Save => self.open_save(Saving::Here, window, cx),
            Cmd::SaveAs => self.open_save(Saving::Elsewhere, window, cx),
            Cmd::SaveFrame => self.open_save(Saving::Frame, window, cx),
            Cmd::SaveSelection => self.save_selection(window, cx),
            Cmd::LoadSelection => self.load_selection(window, cx),
            Cmd::EditMetadata => self.open_dialog(Dialog::Metadata, window, cx),
            Cmd::Settings => self.open_dialog(Dialog::Settings(0), window, cx),
            Cmd::About => self.open_dialog(Dialog::About, window, cx),
            Cmd::Resize => self.open_dialog(Dialog::Resize, window, cx),
            Cmd::CanvasSize => self.open_dialog(Dialog::Canvas, window, cx),
            Cmd::Previous => self.turn(-1, window, cx),
            Cmd::Next => self.turn(1, window, cx),
            Cmd::First | Cmd::Last => {
                let files = self.siblings.files();
                let end = if cmd == Cmd::First {
                    files.first()
                } else {
                    files.last()
                };
                if let Some(path) = end.cloned() {
                    self.open(path, window, cx);
                }
            }
            Cmd::Close => {
                if self.may_close(window, cx) {
                    self.leave(cx);
                }
            }
            // Taking back a move not settled yet is putting it back.
            Cmd::Undo if self.lifted.is_some() => self.return_lifted(window, cx),
            Cmd::Undo => self.undo_or_redo(true, window, cx),
            Cmd::Redo => self.undo_or_redo(false, window, cx),
            Cmd::RotateLeft => self.change(Edit::RotateLeft, window, cx),
            Cmd::RotateRight => self.change(Edit::RotateRight, window, cx),
            Cmd::RotateHalf => self.change(Edit::RotateHalf, window, cx),
            Cmd::FlipHorizontal => self.change(Edit::FlipHorizontal, window, cx),
            Cmd::FlipVertical => self.change(Edit::FlipVertical, window, cx),
            Cmd::Crop => self.crop(window, cx),
            Cmd::ResetCrop => {
                self.values.reset("crop.ratio");
                self.prepare_crop();
            }
            Cmd::SelectAll => {
                if let Some((width, height)) = self.picture_size() {
                    self.select(cmd.label(), Some(Mask::all(width, height)), window, cx);
                }
            }
            Cmd::Deselect => self.select(cmd.label(), None, window, cx),
            Cmd::InvertSelection
            | Cmd::Feather
            | Cmd::Grow
            | Cmd::Shrink
            | Cmd::BorderSelection
            | Cmd::SmoothSelection => self.change_selection(cmd, window, cx),
            Cmd::ZoomIn => self.viewport.step(true),
            Cmd::ZoomOut => self.viewport.step(false),
            Cmd::ZoomFit => self.viewport.set_fit(Fit::Whole),
            Cmd::ZoomWidth => self.viewport.set_fit(Fit::Width),
            Cmd::ZoomHeight => self.viewport.set_fit(Fit::Height),
            Cmd::ZoomActual => {
                let middle = self.view_middle();
                self.viewport.zoom_to(1., middle);
            }
            Cmd::PixelGrid => {
                self.settings.pixel_grid = !self.settings.pixel_grid;
                self.save_settings();
            }
            Cmd::Grid => {
                self.settings.grid = !self.settings.grid;
                self.save_settings();
            }
            Cmd::Rulers => {
                self.settings.rulers = !self.settings.rulers;
                self.save_settings();
            }
            Cmd::Guides => {
                self.settings.snap = !self.settings.snap;
                self.save_settings();
                self.say(
                    if self.settings.snap {
                        "Guides, the grid and the edges hold what comes near"
                    } else {
                        "Nothing is held by the guides now"
                    },
                    cx,
                );
            }
            Cmd::PickFromScreen => self.pick_from_screen(window, cx),
            Cmd::ImportPalette => self.import_palette(window, cx),
            Cmd::SavePalette => self.save_palette(window, cx),
            Cmd::PaletteFromPicture => self.palette_of_picture(cx),
            Cmd::Info => self.info = !self.info,
            Cmd::Compare => {
                if self.compare.is_some() {
                    self.stop_compare(window);
                } else {
                    self.pick_file(true, window, cx);
                }
            }
            Cmd::Difference => self.toggle_difference(window, cx),
            Cmd::Slideshow => {
                if self.slideshow.is_some() {
                    self.stop_slideshow(window, cx);
                } else {
                    self.start_slideshow(window, cx);
                }
            }
            Cmd::FullScreen => {
                self.slideshow = None;
                window.toggle_fullscreen();
            }
            Cmd::Editor => {
                self.editor = !self.editor;
                self.prepare_crop();
            }
            Cmd::Layers => {
                // In the viewer the key and the menu open the editor with them.
                self.settings.layers = !(self.editor && self.settings.layers);
                self.editor = true;
                self.save_settings();
                self.prepare_crop();
            }
            Cmd::NewLayer => self.new_layer(window, cx),
            Cmd::DuplicateLayer => self.duplicate_layer(window, cx),
            Cmd::DeleteLayer => self.delete_layers(window, cx),
            Cmd::RenameLayer => self.name_layer(window, cx),
            Cmd::LayerUp | Cmd::LayerDown => self.shift_layer(cmd == Cmd::LayerUp, window, cx),
            Cmd::MergeDown | Cmd::MergeLayers => self.merge_layers(cmd, window, cx),
            Cmd::MergeAll => self.merge_all(window, cx),
            Cmd::PlayPause => {
                if let Some(document) = self.document_mut()
                    && document.picture.kind == Kind::Animation
                {
                    document.playing = !document.playing;
                    if document.playing {
                        self.play(window, cx);
                    } else {
                        self.refresh_histogram(cx);
                    }
                }
            }
            Cmd::Speed => self.speed = (self.speed + 1) % super::SPEEDS.len(),
            Cmd::FrameBack => self.step_frame(-1, window, cx),
            Cmd::FrameForward => self.step_frame(1, window, cx),
            Cmd::Tool(tool) => self.take_tool(tool, window, cx),
            Cmd::Apply => self.apply(window, cx),
            Cmd::Reset if self.tool == ToolId::Move && self.values.index("move.what") == 0 => {
                self.reset_move(window, cx);
            }
            Cmd::Reset => {
                self.values.reset_all(self.tool.get().sections);
                self.reset_tool();
                self.prepare_crop();
            }
            Cmd::Trim => self.trim(window, cx),
            Cmd::AutoLevels => self.correct(cmd.label(), Auto::Levels, window, cx),
            Cmd::AutoContrast => self.correct(cmd.label(), Auto::Contrast, window, cx),
            Cmd::AutoColour => self.correct(cmd.label(), Auto::Colour, window, cx),
            Cmd::Straighten => self.ask_horizon(window, cx),
            Cmd::PerspectiveCorners => self.set_corners(window, cx),
            Cmd::PerspectiveAuto => self.find_walls(window, cx),
            Cmd::RedEyeAuto => self.fix_all_eyes(window, cx),
            Cmd::SwapColours => {
                std::mem::swap(&mut self.foreground, &mut self.background);
                self.refresh_hex(window, cx);
            }
            Cmd::Left | Cmd::FarLeft => self.arrow(-1., 0., cmd, window, cx),
            Cmd::Right | Cmd::FarRight => self.arrow(1., 0., cmd, window, cx),
            Cmd::Up | Cmd::FarUp => self.arrow(0., -1., cmd, window, cx),
            Cmd::Down | Cmd::FarDown => self.arrow(0., 1., cmd, window, cx),
            Cmd::Confirm => self.confirm(window, cx),
            Cmd::Cancel => self.cancel(window, cx),
            Cmd::CancelTask => {
                if let Some(Task { job: Some(job), .. }) = self.task.take() {
                    job.cancel();
                    self.work = None;
                    self.say("Cancelled", cx);
                    self.start_next(window, cx);
                }
            }
            Cmd::CutOut | Cmd::RemoveObject | Cmd::Upscale | Cmd::Denoise | Cmd::Colorize => {
                self.run_model(cmd, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn view_middle(&self) -> (f64, f64) {
        let size = self.canvas.size;
        let scale = f64::from(self.scale);
        (
            f64::from(f32::from(size.width)) * scale / 2.,
            f64::from(f32::from(size.height)) * scale / 2.,
        )
    }

    /// With the Move tool an arrow nudges by a pixel, with Shift by ten (spec
    /// PT-10). Otherwise Left and Right turn to the picture before and after
    /// (spec PF30). With Shift they move a picture wider than the window, as Up
    /// and Down do with a higher one. Over two compared ones they only move:
    /// turning would end the comparison (spec VW-04).
    fn arrow(&mut self, dx: f64, dy: f64, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let far = matches!(
            cmd,
            Cmd::FarLeft | Cmd::FarRight | Cmd::FarUp | Cmd::FarDown
        );
        let moves = self.lifted.is_some() || self.tool == ToolId::Move;
        if self.editor && moves {
            let step = if far { 10. } else { 1. };
            let by = (dx * step, dy * step);
            if self.lifted.is_none() && self.values.index("move.what") == 1 {
                self.move_frame(by, window, cx);
            } else {
                self.lift_content(window, cx);
                self.move_lifted(by);
            }
        } else if dx == 0. || self.compare.is_some() || (far && self.viewport.overflows().0) {
            let length = ARROW * f64::from(self.scale) * if far { 5. } else { 1. };
            self.viewport.pan(-dx * length, -dy * length);
        } else {
            self.turn(dx as isize, window, cx);
        }
    }

    /// The Apply button of a sub-panel.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tool {
            ToolId::Move if self.lifted.is_some() => self.settle_lifted(window, cx),
            ToolId::Move if self.values.index("move.what") == 1 => {
                self.move_frame((0., 0.), window, cx);
            }
            ToolId::Move => {
                self.lift_content(window, cx);
                self.settle_lifted(window, cx);
            }
            ToolId::Warp if self.quad.is_some() => self.apply_quad(window, cx),
            _ => self.apply_recipe(window, cx),
        }
    }

    fn pick_pattern(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection().is_none() {
            self.say("Select something first", cx);
            return;
        }
        self.pick_picture(
            "Fill with a picture",
            window,
            cx,
            |this, mut tile, window, cx| {
                if let Some(tile) = &mut tile {
                    this.keep_colours(tile);
                }
                if tile.is_some() {
                    this.fill_selection(Cmd::PatternFill, tile, window, cx);
                }
            },
        );
    }

    /// Ask for a picture file and hand its pixels on as sRGB; `None` when none was
    /// chosen or it can't be read.
    pub(super) fn pick_picture(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Option<RgbaImage>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let file = ask_for_file(Question::picture(title), window);
        cx.spawn_in(window, async move |this, cx| {
            let opened = match file.await {
                Some(path) => {
                    let work = cx.background_spawn(async move { decode::open(&path) });
                    Some(work.await)
                }
                None => None,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let pixels = match opened {
                    Some(Ok(picture)) => {
                        let mut pixels = picture.frames[0].pixels.as_ref().clone();
                        if let Some(profile) = &picture.profile {
                            profile.show(&mut pixels);
                        }
                        Some(pixels)
                    }
                    Some(Err(error)) => {
                        this.say(super::in_words(&error), cx);
                        None
                    }
                    None => None,
                };
                done(this, pixels, window, cx);
            });
        })
        .detach();
    }

    /// Take a tool in the hand. The active one opens and closes its
    /// sub-panel; a tool chosen in the viewer switches the editor on.
    pub(super) fn take_tool(&mut self, tool: ToolId, window: &mut Window, cx: &mut Context<Self>) {
        if tool != self.tool {
            self.settle_lifted(window, cx);
            self.outline = None;
            self.quad = None;
            self.horizon = false;
            self.text_at = None;
        }
        // The frame drawn in the viewer goes on as the tool's.
        let drawn = self.crop.filter(|_| !self.editor && tool == ToolId::Crop);
        let again = self.editor && self.tool == tool && !self.info;
        self.panel_open = !(again && self.panel_open);
        self.info = false;
        self.editor = true;
        if self.tool != tool || self.crop.is_none() || drawn.is_some() {
            self.tool = tool;
            self.prepare_crop();
        }
        if drawn.is_some() {
            self.crop = drawn;
        }
        cx.notify();
    }

    fn crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picture) = self.picture_size() else {
            return;
        };
        let around = self.selection().and_then(|mask| mask.bounds());
        let frame = match (&self.crop, around) {
            (Some(frame), _) => *frame,
            (None, Some(area)) => CropFrame {
                left: f64::from(area.x),
                top: f64::from(area.y),
                right: f64::from(area.right()),
                bottom: f64::from(area.bottom()),
            },
            _ => {
                self.take_tool(ToolId::Crop, window, cx);
                return;
            }
        };
        let (x, y, width, height) = self.on_blocks(frame.pixels(picture));
        if (width, height) == picture {
            self.say("Drag the frame's edges first, then press Enter", cx);
            return;
        }
        // A field typed in shows what was typed as long as it has the keys.
        window.focus(&self.focus, cx);
        self.change(Edit::Crop(x, y, width, height), window, cx);
    }

    /// The crop with its corner moved out to the JPEG's blocks, when the switch
    /// is on and nothing so far needs the picture encoded again (spec GE-10).
    /// Typed margins are kept as they are (spec GE-06).
    pub(super) fn on_blocks(&self, crop: (u32, u32, u32, u32)) -> (u32, u32, u32, u32) {
        let turns = self.document().and_then(|d| d.history.turns());
        let block = self.document().and_then(|d| d.picture.block);
        let (Some(turns), Some((mut across, mut down)), true) = (
            turns,
            block,
            self.values.on("crop.lossless") && !self.crop_exact,
        ) else {
            return crop;
        };
        for turn in turns {
            match turn {
                Turn::Left | Turn::Right => std::mem::swap(&mut across, &mut down),
                Turn::Crop(x, y, ..) if x % across != 0 || y % down != 0 => return crop,
                _ => {}
            }
        }
        let (x, y, width, height) = crop;
        let (left, top) = (x / across * across, y / down * down);
        (left, top, x + width - left, y + height - top)
    }

    /// Enter: the dialog's main button, or the crop.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog.clone() {
            Some(dialog) => self.accept(dialog, window, cx),
            None if self.naming.is_some() => self.take_name(window, cx),
            None if self.lifted.is_some() => self.settle_lifted(window, cx),
            None if let Some(Outline::Corners(_, how)) = self.outline => {
                self.finish_outline(how, window, cx);
            }
            None if self.crop.is_some() => self.crop(window, cx),
            None if self.quad.is_some() || self.preview.edges().is_some() => {
                self.apply(window, cx);
            }
            None => {}
        }
    }

    /// Escape leaves whatever was entered last.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else if self.leave_steps(window, cx) {
            // The list of steps is closed.
        } else if self.naming.take().is_some() {
            window.focus(&self.focus, cx);
        } else if self.lifted.is_some() {
            self.return_lifted(window, cx);
        } else if self.outline.take().is_some() {
            // An outline not closed yet is let go.
        } else if self.quad.is_some() || self.horizon {
            self.quad = None;
            self.horizon = false;
        } else if !self.editor && self.crop.is_some() {
            self.prepare_crop();
        } else if self.slideshow.is_some() {
            self.stop_slideshow(window, cx);
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        } else if self.compare.is_some() {
            self.stop_compare(window);
        } else if self.preview.edges().is_some() {
            self.reset_tool();
        } else if self.selection().is_some() {
            self.select("Deselect", None, window, cx);
        } else if self.crop.is_some() {
            self.prepare_crop();
        }
    }

    fn pick_file(&mut self, compare: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = if compare {
            "Compare with"
        } else {
            "Open a picture"
        };
        let file = ask_for_file(Question::picture(title), window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = file.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if compare {
                    this.start_compare(path, window, cx);
                } else {
                    this.open(path, window, cx);
                }
            });
        })
        .detach();
    }

    // Dialogs

    pub(super) fn ask(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Dialog::Unsaved(then), window, cx);
    }

    pub(super) fn open_dialog(
        &mut self,
        dialog: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The show would turn the pictures under the dialog.
        self.stop_slideshow(window, cx);
        if let Some(document) = self.document() {
            let dpi = document.picture.details.dpi.unwrap_or(USUAL_DPI);
            let (width, height) = document.stack().size();
            let filled: Vec<(&'static str, String)> = match dialog {
                Dialog::Resize => {
                    self.values.reset("resize.unit");
                    vec![
                        ("resize.width", width.to_string()),
                        ("resize.height", height.to_string()),
                        ("resize.dpi", format!("{dpi:.0}")),
                    ]
                }
                Dialog::Canvas => vec![
                    ("canvas.width", width.to_string()),
                    ("canvas.height", height.to_string()),
                ],
                _ => Vec::new(),
            };
            for (id, text) in filled {
                self.fill_field(id, text, window, cx);
            }
        }
        if dialog == Dialog::Metadata {
            self.fill_details(window, cx);
        }
        if matches!(dialog, Dialog::Settings(_)) {
            self.refresh_types();
        }
        self.dialog = Some(dialog);
        self.dialog_error = None;
        window.focus(&self.dialog_focus, cx);
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.dialog_error = None;
        self.recording = None;
        self.after_save = None;
        self.replaces = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Another picture takes the place of this one: a dialog about this one
    /// would show its fields and act on the other.
    pub(super) fn close_picture_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.dialog,
            Some(
                Dialog::Save
                    | Dialog::Resize
                    | Dialog::Canvas
                    | Dialog::Metadata
                    | Dialog::Unsaved(_)
            )
        ) {
            self.close_dialog(window, cx);
        }
    }

    /// The dialog's main button.
    pub(super) fn accept(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        match dialog {
            Dialog::Save => self.accept_save(window, cx),
            Dialog::Metadata => self.accept_details(window, cx),
            Dialog::Resize => {
                let Some((width, height)) = self.asked_size(cx) else {
                    return self.refuse(SIZE_LIMITS, cx);
                };
                if !self.take_dpi(window, cx) {
                    return;
                }
                if self.picture_size() == Some((width, height)) {
                    return self.close_dialog(window, cx);
                }
                let filter = [
                    FilterType::Lanczos3,
                    FilterType::CatmullRom,
                    FilterType::Triangle,
                    FilterType::Nearest,
                ][self.values.index("resize.method").min(RESAMPLERS.len() - 1)];
                self.close_dialog(window, cx);
                let edit = Edit::Resize {
                    width,
                    height,
                    filter,
                };
                self.change(edit, window, cx);
            }
            Dialog::Canvas => {
                let (width, height) = (
                    self.field_number("canvas.width", cx),
                    self.field_number("canvas.height", cx),
                );
                let Some((width, height)) = checked_size(width, height) else {
                    return self.refuse(SIZE_LIMITS, cx);
                };
                let place = self.values.index("canvas.place");
                let fill = if self.values.index("canvas.fill") == 0 {
                    Rgba([0; 4])
                } else {
                    self.inks().1
                };
                self.close_dialog(window, cx);
                let edit = Edit::Canvas {
                    width,
                    height,
                    anchor: ((place % 3) as i8 - 1, (place / 3) as i8 - 1),
                    fill,
                };
                self.change(edit, window, cx);
            }
            Dialog::Settings(_) | Dialog::About => self.close_dialog(window, cx),
            Dialog::Unsaved(then) => {
                self.open_save(Saving::Here, window, cx);
                self.after_save = Some(then);
            }
        }
    }

    /// The print resolution typed in the Resize dialog: part of the file, not
    /// of the pixels.
    fn take_dpi(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let typed = self.field_number("resize.dpi", cx);
        let Some(dpi) = typed.filter(|dpi| (1. ..=10_000.).contains(dpi)) else {
            self.refuse("The print resolution goes from 1 to 10000 dpi.", cx);
            return false;
        };
        let dpi = dpi as f32;
        if let Some(document) = self.document_mut()
            && document.picture.details.dpi.unwrap_or(USUAL_DPI).round() != dpi.round()
        {
            document.picture.details.dpi = Some(dpi);
            document.details_changed = true;
            self.retitle(window);
        }
        true
    }

    /// Say in the dialog why its button did nothing.
    pub(super) fn refuse(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.dialog_error = Some(why.into());
        cx.notify();
    }

    /// Unsaved changes are let go: carry on with what was asked.
    pub(super) fn discard(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialog(window, cx);
        match then {
            Then::Open(path) => self.load(path, window, cx),
            Then::Close => self.leave(cx),
        }
    }

    /// The size typed in the Resize dialog, in pixels.
    fn asked_size(&self, cx: &App) -> Option<(u32, u32)> {
        let width = self.field_number("resize.width", cx);
        let height = self.field_number("resize.height", cx);
        if self.values.index("resize.unit") == 0 {
            return checked_size(width, height);
        }
        let picture = self.picture_size()?;
        checked_size(
            width.map(|percent| f64::from(picture.0) * percent / 100.),
            height.map(|percent| f64::from(picture.1) * percent / 100.),
        )
    }

    /// Text typed into a field changes what depends on it.
    pub(super) fn field_changed(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog_error = None;
        match id {
            "resize.width" | "resize.height" if self.values.on("resize.keep") => {
                let other = if id == "resize.width" {
                    "resize.height"
                } else {
                    "resize.width"
                };
                let Some(typed) = self.field_number(id, cx) else {
                    return;
                };
                let Some((width, height)) = self.picture_size() else {
                    return;
                };
                let follows = if self.values.index("resize.unit") == 1 {
                    typed
                } else if id == "resize.width" {
                    typed * f64::from(height) / f64::from(width)
                } else {
                    typed * f64::from(width) / f64::from(height)
                };
                self.fill_field(other, format!("{:.0}", follows.max(1.)), window, cx);
            }
            "mix.hex" => {
                let text = self.field_text(id, cx);
                if let Some(colour) = stats::parse_hex(&text) {
                    self.foreground = colour;
                }
            }
            "text.words" => self.refresh_text(cx),
            "mark.text" => self.overlay_tried = true,
            "marquee.width" | "marquee.height" => {
                let side = |id| self.field_number(id, cx).unwrap_or(0.).max(0.);
                self.marquee_size = (side("marquee.width"), side("marquee.height"));
            }
            "crop.width" | "crop.height" => {
                let typed = (
                    self.field_number("crop.width", cx),
                    self.field_number("crop.height", cx),
                );
                if let (Some(picture), Some(frame), (Some(width), Some(height))) =
                    (self.picture_size(), &mut self.crop, typed)
                {
                    frame.right = (frame.left + width.max(1.)).min(f64::from(picture.0));
                    frame.bottom = (frame.top + height.max(1.)).min(f64::from(picture.1));
                }
            }
            _ if let Some((_, side)) = MARGINS.iter().find(|(margin, _)| *margin == id) => {
                let typed = self.field_number(id, cx);
                if let (Some(picture), Some(frame), Some(by)) =
                    (self.picture_size(), &mut self.crop, typed)
                {
                    frame.cut(*side, by, picture);
                    self.crop_exact = true;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// The hex field follows a colour changed elsewhere.
    pub(super) fn refresh_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.contains_key("mix.hex") {
            self.fill_field("mix.hex", stats::hex(self.foreground), window, cx);
        }
    }

    // Values

    /// A control's value. The settings and the colour mixer keep theirs where
    /// they are used.
    pub(super) fn value(&self, id: &'static str) -> Value {
        let place = |found: Option<usize>| Value::Index(found.unwrap_or(0));
        let (hue, saturation, value) = stats::hsv(self.foreground);
        match id {
            "settings.theme" => place(
                Appearance::ALL
                    .iter()
                    .position(|a| *a == self.settings.appearance),
            ),
            "settings.open" => place(
                OpenZoom::ALL
                    .iter()
                    .position(|z| *z == self.settings.open_zoom),
            ),
            "settings.wheel" => place(
                Wheel::ALL
                    .iter()
                    .position(|w| *w == self.settings.mouse_wheel),
            ),
            "settings.pixels" => Value::On(self.settings.pixel_grid),
            "settings.seconds" => Value::Number(self.settings.slideshow_seconds),
            "settings.repeat" => Value::On(self.settings.slideshow_repeat),
            "settings.shuffle" => Value::On(self.settings.slideshow_shuffle),
            "settings.undo" => Value::Number(self.settings.undo_megabytes as f32),
            "settings.scratch" => Value::On(self.settings.scratch_files),
            "settings.grid" => Value::Number(self.settings.grid_step),
            "settings.preview" => Value::Index(usize::from(self.settings.full_preview)),
            "settings.model" => Value::Index(usize::from(self.settings.fast_model)),
            "settings.updates" => Value::On(self.settings.updates),
            _ if let Some(group) = Group::of_switch(id) => {
                let place = Group::ALL.iter().position(|g| *g == group);
                Value::On(place.is_some_and(|place| self.types[place]))
            }
            "mix.hue" => Value::Number(hue),
            "mix.saturation" => Value::Number(saturation),
            "mix.value" => Value::Number(value),
            "frames.at" => Value::Number(self.document().map_or(1., |d| d.frame as f32 + 1.)),
            "layer.opacity" => Value::Number(self.look().map_or(100., |l| l.opacity * 100.)),
            "layer.blend" => place(
                Blend::ALL
                    .iter()
                    .position(|blend| self.look().is_some_and(|l| l.blend == *blend)),
            ),
            _ => self.values.get(id),
        }
    }

    pub(super) fn set_value(
        &mut self,
        id: &'static str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.settings.clone();
        let (hue, saturation, brightness) = stats::hsv(self.foreground);
        match (id, value) {
            ("settings.theme", Value::Index(i)) => {
                self.settings.appearance = Appearance::ALL[i];
                theme::apply(cx, self.settings.appearance);
            }
            ("settings.open", Value::Index(i)) => self.settings.open_zoom = OpenZoom::ALL[i],
            ("settings.wheel", Value::Index(i)) => self.settings.mouse_wheel = Wheel::ALL[i],
            ("settings.pixels", Value::On(on)) => self.settings.pixel_grid = on,
            ("settings.seconds", Value::Number(n)) => self.settings.slideshow_seconds = n,
            ("settings.repeat", Value::On(on)) => self.settings.slideshow_repeat = on,
            ("settings.shuffle", Value::On(on)) => self.settings.slideshow_shuffle = on,
            ("settings.undo", Value::Number(n)) => self.settings.undo_megabytes = n as u32,
            ("settings.scratch", Value::On(on)) => self.settings.scratch_files = on,
            ("settings.grid", Value::Number(n)) => self.settings.grid_step = n,
            ("settings.updates", Value::On(on)) => self.settings.updates = on,
            (_, Value::On(on)) if let Some(group) = Group::of_switch(id) => {
                self.set_type(group, on, cx);
            }
            ("settings.preview", Value::Index(i)) => self.settings.full_preview = i == 1,
            ("settings.model", Value::Index(i)) => {
                self.settings.fast_model = i == 1;
                self.values.set("cutout.model", value);
            }
            ("mix.hue", Value::Number(n)) => {
                // A grey has no hue to turn: give it some colour first.
                self.foreground = stats::from_hsv(n, saturation.max(1.), brightness.max(1.));
                self.refresh_hex(window, cx);
            }
            ("mix.saturation", Value::Number(n)) => {
                self.foreground = stats::from_hsv(hue, n, brightness);
                self.refresh_hex(window, cx);
            }
            ("mix.value", Value::Number(n)) => {
                self.foreground = stats::from_hsv(hue, saturation, n);
                self.refresh_hex(window, cx);
            }
            ("frames.at", Value::Number(n)) => {
                if let Some(document) = self.document_mut() {
                    document.playing = false;
                    let last = document.frames.len() - 1;
                    let frame = (n as usize).saturating_sub(1).min(last);
                    self.show_frame(frame, window, cx);
                }
            }
            ("layer.opacity", Value::Number(n)) => self.set_opacity(n / 100., window, cx),
            ("layer.blend", Value::Index(i)) => self.set_blend(Blend::ALL[i], window, cx),
            _ => {
                self.values.set(id, value);
                self.value_changed(id, window, cx);
            }
        }
        if self.settings != before {
            self.save_settings();
            let (budget, scratch) = self.history_limits();
            if let Some(document) = self.document_mut() {
                document.history.set_limits(budget, scratch);
            }
        }
        cx.notify();
    }

    pub(super) fn value_changed(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            "crop.ratio" => self.prepare_crop(),
            "move.scale" | "move.angle" if self.values.index("move.what") == 0 => {
                self.apply_move_value(id, window, cx);
            }
            // The frame starts from where it is, whatever the layer was.
            "move.what" if self.lifted.is_none() => {
                self.values.reset("move.scale");
                self.values.reset("move.angle");
            }
            "layer.opacity" => self.set_opacity(1., window, cx),
            "text.font" if self.values.index(id) == 3 => self.show_fonts(window, cx),
            _ if id.starts_with("text.") => self.refresh_text(cx),
            "resize.unit" => {
                let Some((width, height)) = self.picture_size() else {
                    return;
                };
                let sides = if self.values.index(id) == 1 {
                    (100, 100)
                } else {
                    (width, height)
                };
                self.fill_field("resize.width", sides.0.to_string(), window, cx);
                self.fill_field("resize.height", sides.1.to_string(), window, cx);
            }
            _ if id.starts_with("save.") => {
                self.replaces = None;
                self.dialog_error = None;
                self.count_size(cx);
            }
            "mark.kind" if self.values.index(id) == 1 => self.pick_mark(window, cx),
            _ if id.starts_with("mark.") || id.starts_with("frame.") => self.overlay_tried = true,
            "cutout.threshold" | "cutout.feather" | "cutout.hair" | "cutout.result" => {
                self.recut(window, cx);
            }
            // The hue starts as the one at hand, picked from the picture perhaps.
            "effect.kind" if self.values.index(id) == REPLACE_HUE => {
                let (hue, ..) = stats::hsv(self.foreground);
                self.values.set("effect.hue", Value::Number(hue.round()));
            }
            _ => self.keep_part(id),
        }
    }

    /// The system's fonts, a submenu for every first letter.
    fn show_fonts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut letters: Vec<(char, NativeMenu)> = Vec::new();
        for name in shapes::families() {
            let letter = name.chars().next().unwrap_or('?').to_ascii_uppercase();
            if letters.last().is_none_or(|(last, _)| *last != letter) {
                letters.push((letter, NativeMenu::new()));
            }
            if let Some((_, menu)) = letters.last_mut() {
                let pick = Box::new(PickFont(name.clone()));
                *menu = std::mem::take(menu).menu_with_check(name.clone(), name == self.font, pick);
            }
        }
        let menu = letters
            .into_iter()
            .fold(NativeMenu::new(), |all, (letter, menu)| {
                all.submenu(letter.to_string(), menu)
            });
        menu.show(window.mouse_position(), window, cx);
    }

    pub(super) fn pick_font(&mut self, pick: &PickFont, cx: &mut Context<Self>) {
        self.font = pick.0.clone();
        self.refresh_text(cx);
    }

    pub(super) fn pick(&mut self, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.set_value(pick.0, Value::Index(pick.1), window, cx);
    }
}

pub(super) fn is_size_allowed(width: f64, height: f64) -> bool {
    checked_size(Some(width), Some(height)).is_some()
}

fn checked_size(width: Option<f64>, height: Option<f64>) -> Option<(u32, u32)> {
    let side = |value: Option<f64>| {
        let value = value?.round();
        (1. ..=f64::from(LONGEST_SIDE))
            .contains(&value)
            .then_some(value as u32)
    };
    let (width, height) = (side(width)?, side(height)?);
    (u64::from(width) * u64::from(height) <= MOST_PIXELS).then_some((width, height))
}

/// Commands that can run while pixels are lifted off the picture. All others
/// settle them first.
fn leaves_lifted(cmd: Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Left
            | Cmd::Right
            | Cmd::Up
            | Cmd::Down
            | Cmd::FarLeft
            | Cmd::FarRight
            | Cmd::FarUp
            | Cmd::FarDown
            | Cmd::Confirm
            | Cmd::Cancel
            | Cmd::Undo
            | Cmd::Apply
            | Cmd::FixText
            | Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::ZoomFit
            | Cmd::ZoomWidth
            | Cmd::ZoomHeight
            | Cmd::ZoomActual
            | Cmd::SwapColours
            | Cmd::PixelGrid
            | Cmd::Info
            | Cmd::Layers
            | Cmd::Tool(_)
    )
}

/// Commands that work on the open picture and do nothing without one. The
/// toolbar greys them out.
pub(super) fn needs_picture(cmd: Cmd) -> bool {
    !matches!(
        cmd,
        Cmd::Open
            | Cmd::Previous
            | Cmd::Next
            | Cmd::First
            | Cmd::Last
            | Cmd::Left
            | Cmd::Right
            | Cmd::FarLeft
            | Cmd::FarRight
            | Cmd::Settings
            | Cmd::About
            | Cmd::Close
            | Cmd::PixelGrid
            | Cmd::Grid
            | Cmd::Rulers
            | Cmd::Guides
            | Cmd::FullScreen
            | Cmd::Editor
            | Cmd::Layers
            | Cmd::Tool(_)
            | Cmd::Reset
            | Cmd::SwapColours
            | Cmd::Confirm
            | Cmd::Cancel
            | Cmd::CancelTask
            | Cmd::PickFromScreen
            | Cmd::ImportPalette
            | Cmd::SavePalette
    )
}

/// Every section of the open dialog is drawn from its data; this is which.
pub(super) fn dialog_sections(
    dialog: &Dialog,
    format: usize,
) -> Vec<&'static super::tools::Section> {
    match dialog {
        Dialog::Save => vec![
            &dialogs::SAVE_NAME,
            dialogs::save_options(format),
            &dialogs::SAVE_REST,
        ],
        Dialog::Resize => vec![&dialogs::RESIZE],
        Dialog::Canvas => vec![&dialogs::CANVAS],
        Dialog::Metadata => vec![&dialogs::METADATA],
        Dialog::Settings(page) => dialogs::SETTINGS[*page].1.iter().collect(),
        Dialog::About | Dialog::Unsaved(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::checked_size;

    #[test]
    fn sizes_are_held_to_what_a_picture_can_be() {
        assert_eq!(checked_size(Some(10.4), Some(20.)), Some((10, 20)));
        for (width, height) in [
            (None, Some(5.)),
            (Some(0.), Some(5.)),
            (Some(70_000.), Some(5.)),
            (Some(60_000.), Some(60_000.)),
        ] {
            assert_eq!(checked_size(width, height), None);
        }
    }
}
