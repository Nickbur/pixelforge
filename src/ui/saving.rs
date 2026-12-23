//! Saving the picture, one frame, the selection and the fields people fill in
//! (spec 8, 9.2, VW-06, SL-09).

use super::Workbench;
use super::dialogs::{Dialog, Then};
use super::files::{Question, ask_for_place};
use crate::engine::job::Job;
use crate::engine::mask::Mask;
use crate::picture::details::{Details, Fields, full_date};
use crate::picture::encode::{
    self, Failure, Format, Level, Options, Order, Packing, Sampling, Source, Stamp,
};
use crate::picture::folder::Siblings;
use crate::picture::{Kind, lossless};
use gpui_kit::*;
use std::path::{Path, PathBuf};

/// What the Save dialog is open for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Saving {
    /// Into the picture's own folder.
    #[default]
    Here,
    /// The system asks for the place.
    Elsewhere,
    /// The frame or the page on the screen, as a picture of its own.
    Frame,
}

/// What the size in the dialog was counted for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Counted {
    pub options: Options,
    pub details: bool,
}

/// Characters a file name can't have on Windows or macOS.
const FORBIDDEN: [char; 9] = ['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

impl Workbench {
    pub(super) fn open_save(
        &mut self,
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document() else {
            return;
        };
        let name = document.picture.name();
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        // Several frames don't fit into one picture: each gets its number, so
        // the file they came from isn't written over.
        let saving = if document.picture.kind != Kind::Still && saving == Saving::Here {
            Saving::Frame
        } else {
            saving
        };
        let stem = if document.picture.kind == Kind::Still {
            stem.to_string()
        } else {
            format!("{stem}-{}", document.frame + 1)
        };
        // The file's own format first; PNG loses nothing of one Pixelforge
        // doesn't write.
        let format = Format::ALL
            .iter()
            .position(|format| format.names().0 == document.picture.format)
            .unwrap_or(1);
        self.saving = saving;
        self.replaces = None;
        self.values
            .set("save.format", super::values::Value::Index(format));
        self.fill_field("save.name", stem, window, cx);
        self.open_dialog(Dialog::Save, window, cx);
        self.count_size(cx);
    }

    /// The options as the dialog has them.
    pub(super) fn save_options(&self) -> Options {
        let values = &self.values;
        let number = |id| values.number(id);
        match Format::ALL[values.index("save.format").min(Format::ALL.len() - 1)] {
            Format::Jpeg => {
                let ids = [
                    "save.jpeg.quality",
                    "save.jpeg.sampling",
                    "save.jpeg.progressive",
                ];
                Options::Jpeg {
                    quality: number(ids[0]) as u8,
                    sampling: [Sampling::Full, Sampling::Half, Sampling::Quarter]
                        [values.index(ids[1])],
                    progressive: values.on(ids[2]),
                    keeps: ids.iter().all(|id| values.is_at_start(id)),
                }
            }
            Format::Png => Options::Png {
                level: [Level::Normal, Level::Fast, Level::Smallest]
                    [values.index("save.png.level")],
                deep: values.index("save.png.depth") == 1,
            },
            Format::WebP => Options::WebP {
                lossless: values.on("save.webp.lossless"),
                quality: number("save.webp.quality"),
                effort: number("save.webp.effort") as u8,
            },
            Format::Tiff => Options::Tiff(
                [Packing::None, Packing::Deflate, Packing::Lzw][values.index("save.tiff.packing")],
            ),
            Format::JpegXl => Options::JpegXl {
                lossless: values.on("save.jxl.lossless"),
                quality: number("save.jxl.quality"),
                effort: number("save.jxl.effort") as u8,
            },
            Format::Avif => Options::Avif {
                quality: number("save.avif.quality") as u8,
                speed: number("save.avif.speed") as u8,
            },
            Format::Gif => Options::Gif,
            Format::Bmp => Options::Bmp,
            Format::Ico => Options::Ico,
            Format::Psd => Options::Psd,
        }
    }

    /// The name of the chosen format, when the picture has layers that it
    /// can't hold.
    pub(super) fn drops_layers(&self) -> Option<&'static str> {
        let layers = self.document()?.stack().layers().len();
        let format = self.save_options().format();
        (layers > 1 && format != Format::Psd).then(|| format.names().0)
    }

    pub(super) fn counted_now(&self) -> Counted {
        Counted {
            options: self.save_options(),
            details: self.values.on("save.metadata"),
        }
    }

    fn save_order(&self) -> Option<Order> {
        let document = self.document()?;
        let picture = &document.picture;
        let Counted { options, details } = self.counted_now();
        let source = (picture.format == Format::Jpeg.names().0)
            .then(|| {
                Some(Source {
                    path: picture.path.clone(),
                    stamp: picture.stamp.clone()?,
                    turns: document.history.turns()?,
                })
            })
            .flatten();
        Some(Order {
            picture: document.stack().clone(),
            options,
            details: if details {
                picture.details.clone()
            } else {
                picture.details.without_blocks()
            },
            profile: picture.profile.clone(),
            source,
        })
    }

    /// Count the size of the file with the options now set, one attempt at a
    /// time.
    pub(super) fn count_size(&mut self, cx: &mut Context<Self>) {
        let wanted = self.counted_now();
        if self.counting || self.counted.is_some_and(|(made, _)| made == wanted) {
            return;
        }
        let Some(order) = self.save_order() else {
            return;
        };
        let generation = self.generation;
        self.counting = true;
        let work = cx.background_spawn(async move { encode::size(&order, &Job::default()) });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let size = work.await;
            let _ = this.update(cx, |this, cx| {
                this.counting = false;
                if this.generation == generation {
                    this.counted = Some((wanted, size));
                }
                // The slider may have moved on meanwhile.
                if this.dialog == Some(Dialog::Save) {
                    this.count_size(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The dialog's Save button.
    pub(super) fn accept_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        let options = self.save_options();
        let (_, ending) = options.format().names();
        let typed = self.field_text("save.name", cx);
        let typed = typed.trim();
        let stem = match typed.rsplit_once('.') {
            Some((stem, end)) if Format::of_ending(end).is_some() => stem,
            _ => typed,
        };
        if stem.is_empty() {
            return self.refuse("Give the file a name.", cx);
        }
        if stem.contains(FORBIDDEN) || stem.starts_with('.') {
            return self.refuse(
                "A name can't start with a dot or have / \\ : * ? \" < > | in it.",
                cx,
            );
        }
        let simplified = document.picture.simplified;
        // A JPEG that was only turned keeps its own blocks, inks and all.
        let lossless = matches!(options, Options::Jpeg { keeps: true, .. })
            && document.picture.format == Format::Jpeg.names().0
            && document.history.turns().is_some();
        let reduced = document.picture.reduced && !lossless;
        let own = document.picture.path.clone();
        let still = document.picture.kind == Kind::Still;
        let own_stem = own.file_stem().unwrap_or_default().to_string_lossy();
        let own_format = own
            .extension()
            .and_then(|end| Format::of_ending(&end.to_string_lossy()));
        // "photo.JPG" saved under its own name stays the same file.
        let path = if own_stem == stem && own_format == Some(options.format()) {
            own.clone()
        } else {
            own.with_file_name(format!("{stem}.{ending}"))
        };
        if self.saving == Saving::Elsewhere {
            let then = self.after_save.take();
            self.close_dialog(window, cx);
            self.ask_where(path, then, window, cx);
            return;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let takes_place = path.exists() && (path != own || !still || simplified || reduced);
        if takes_place && self.replaces.as_ref() != Some(&path) {
            let text = if path == own && still && simplified {
                format!(
                    "{name} has groups, masks, smart objects, effects or text that would be lost. Press Save again to do it."
                )
            } else if path == own && still {
                format!(
                    "{name} has deeper colors, printing inks or saved selections that Pixelforge doesn't keep, and would get only what is shown. Press Save again to do it."
                )
            } else if path == own {
                format!(
                    "{name} has several frames and would become this one. Press Save again to do it."
                )
            } else {
                format!("{name} is in this folder already. Press Save again to replace it.")
            };
            self.replaces = Some(path);
            return self.refuse(text, cx);
        }
        let then = self.after_save.take();
        self.close_dialog(window, cx);
        self.save_to(path, then, window, cx);
    }

    fn ask_where(
        &mut self,
        path: PathBuf,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let format = self.save_options().format();
        let (kind, ending) = format.names();
        let question = Question {
            title: "Save the picture",
            kinds: (kind, &[ending]),
        };
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let folder = path.parent().map(Path::to_path_buf);
        let place = ask_for_place(question, folder, &name, window);
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let chosen = place.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(mut path) = chosen else {
                    return;
                };
                // The answer is about the picture that was shown when it was
                // asked for.
                if this.generation != generation {
                    this.say(
                        "Not saved: another picture was opened meanwhile. Open the first one and save it again",
                        cx,
                    );
                    return;
                }
                let ends_right = path
                    .extension()
                    .and_then(|end| Format::of_ending(&end.to_string_lossy()))
                    == Some(format);
                if !ends_right {
                    let mut name = path.file_name().unwrap_or_default().to_os_string();
                    name.push(format!(".{ending}"));
                    path.set_file_name(name);
                }
                this.save_to(path, then, window, cx);
            });
        })
        .detach();
    }

    fn save_to(
        &mut self,
        path: PathBuf,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(order) = self.save_order() else {
            return;
        };
        if self.work.is_some() {
            self.say("Wait for the work in the status bar, then save", cx);
            return;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let target = path.clone();
        let details = order.details.clone();
        // What the save is for, as it was asked: the dialog may be open again
        // and another picture shown by the time it is written.
        let (generation, as_frame, format) = (
            self.generation,
            self.saving == Saving::Frame,
            self.save_options().format(),
        );
        let shown_details = self.document().map(|d| d.picture.details.clone());
        let make = move |job: &Job| {
            let made = encode::make(&order, job).and_then(|made| {
                job.check()?;
                encode::write(&target, &made.bytes)?;
                let block = lossless::block(&made.bytes);
                Ok((
                    made.bytes.len() as u64,
                    made.lossless,
                    made.flattened,
                    block,
                ))
            });
            match made {
                Err(Failure::Cancelled) => Err(crate::engine::job::Cancelled),
                Err(Failure::Told(text)) => Ok(Err(text)),
                Ok(saved) => Ok(Ok(saved)),
            }
        };
        let label = format!("Saving {name}");
        self.work_on(label, window, cx, make, move |this, saved, window, cx| {
            let (length, lossless, flattened, block) = match saved {
                Ok(saved) => saved,
                Err(text) => return this.say(text, cx),
            };
            if this.generation != generation {
                return this.say(format!("Saved {name}"), cx);
            }
            let mut whole = false;
            if let Some(document) = this.document_mut()
                // One frame or page of several, or a still saved as a frame,
                // leaves the picture's own file without the changes.
                && !as_frame
                && document.picture.kind == Kind::Still
            {
                whole = true;
                document.history.saved();
                let picture = &mut document.picture;
                // Fields or a resolution typed while it was written are not in
                // the file yet.
                if shown_details.as_ref() == Some(&picture.details) {
                    picture.details = details;
                    document.details_changed = false;
                }
                picture.stamp = Stamp::of(&path);
                picture.simplified = false;
                picture.reduced = false;
                picture.format = format.names().0;
                picture.file_size = length;
                picture.block = block;
                picture.path = path.clone();
                window.set_document_path(Some(&path));
                this.siblings = Siblings::around(&path);
            }
            this.retitle(window);
            let drops = this.drops_layers().is_some();
            this.say(
                if drops {
                    format!("Saved {name}. The layers are not in it: PSD keeps them")
                } else if lossless {
                    format!("Saved {name} without encoding it again")
                } else if flattened {
                    format!("Saved {name}. JPEG has no transparency: the clear parts are white")
                } else {
                    format!("Saved {name}")
                },
                cx,
            );
            match then {
                // The other frames or pages still have their changes: the
                // question comes again instead of leaving them.
                Some(then) if !whole => this.ask(then, window, cx),
                Some(Then::Open(path)) => this.load(path, window, cx),
                Some(Then::Close) => this.leave(cx),
                None => {}
            }
        });
        // Opening another picture must not stop the write that was asked for.
        self.drops = None;
    }

    // The fields

    pub(super) fn fill_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        let fields = document.picture.details.fields();
        let (latitude, longitude) = fields
            .place
            .map(|(a, b)| (format!("{a:.6}"), format!("{b:.6}")))
            .unwrap_or_default();
        for (id, text) in [
            ("meta.title", fields.title),
            ("meta.author", fields.author),
            ("meta.description", fields.description),
            ("meta.keywords", fields.keywords),
            ("meta.copyright", fields.copyright),
            ("meta.taken", fields.taken),
            ("meta.latitude", latitude),
            ("meta.longitude", longitude),
        ] {
            self.fill_field(id, text, window, cx);
        }
    }

    /// The Metadata dialog's Save button. The fields go straight into the file
    /// when its pixels are as they were; with other changes waiting they wait
    /// along.
    pub(super) fn accept_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = |id| self.field_text(id, cx).trim().to_string();
        let taken = text("meta.taken");
        let place = match (text("meta.latitude"), text("meta.longitude")) {
            (a, b) if a.is_empty() && b.is_empty() => None,
            _ => {
                let angle = |id, most: f64| {
                    self.field_number(id, cx)
                        .filter(|angle| angle.abs() <= most)
                };
                let place = angle("meta.latitude", 90.).zip(angle("meta.longitude", 180.));
                if place.is_none() {
                    return self.refuse("A place is two numbers, like 50.45 and 30.52.", cx);
                }
                place
            }
        };
        if !taken.is_empty() && full_date(&taken).is_none() {
            return self.refuse("Write the date like 2026-06-14 18:32:05.", cx);
        }
        let fields = Fields {
            title: text("meta.title"),
            author: text("meta.author"),
            description: text("meta.description"),
            keywords: text("meta.keywords"),
            copyright: text("meta.copyright"),
            taken: full_date(&taken).unwrap_or_default(),
            place,
        };
        self.close_dialog(window, cx);
        let Some(document) = self.document_mut() else {
            return;
        };
        let waits = document.history.is_changed() || document.details_changed;
        document.picture.details.set_fields(&fields);
        document.details_changed = true;
        self.counted = None;
        self.retitle(window);
        if waits {
            self.say("The fields go into the file when you save the picture", cx);
            return;
        }
        let Some(path) = self.document().map(|d| d.picture.path.clone()) else {
            return;
        };
        let target = path.clone();
        let write = move |_: &Job| {
            let file = std::fs::read(&target).unwrap_or_default();
            let Some(new) = Details::with_fields(file, &fields) else {
                return Ok(None);
            };
            Ok(Some(
                encode::write(&target, &new).map(|()| new.len() as u64),
            ))
        };
        self.work_on("Saving the fields", window, cx, write, move |this, done, window, cx| {
            match done {
                Some(Ok(length)) => {
                    if let Some(document) = this.document_mut() {
                        document.details_changed = false;
                        document.picture.stamp = Stamp::of(&path);
                        document.picture.file_size = length;
                    }
                    this.say("The fields are saved in the file", cx);
                }
                Some(Err(Failure::Told(text))) => this.say(text, cx),
                _ => {
                    let format = this.document().map_or("This", |d| d.picture.format);
                    this.say(
                        format!("{format} files don't take the fields: save the picture as JPEG, PNG, WebP or TIFF"),
                        cx,
                    );
                }
            }
            this.retitle(window);
        });
    }

    // Selections

    /// Save the selection as a grey picture: white is selected.
    pub(super) fn save_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mask) = self.selection().cloned() else {
            self.say("Select something first", cx);
            return;
        };
        let Some(path) = self.document().map(|d| d.picture.path.clone()) else {
            return;
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let name = format!("{stem}-selection.png");
        let question = Question {
            title: "Save the selection",
            kinds: ("PNG", &["png"]),
        };
        let place = ask_for_place(
            question,
            path.parent().map(Path::to_path_buf),
            &name,
            window,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = place.await else {
                return;
            };
            let path = super::files::ending_in(path, "png");
            let work = cx.background_spawn(async move { write_mask(&mask, &path) });
            let written = work.await;
            let _ = this.update(cx, |this, cx| {
                this.say(
                    match written {
                        Ok(()) => "The selection is saved".to_string(),
                        Err(text) => text,
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn load_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_picture("Load a selection", window, cx, |this, pixels, window, cx| {
            let (Some(pixels), Some(size)) = (pixels, this.picture_size()) else {
                return;
            };
            if pixels.dimensions() != size {
                let (width, height) = pixels.dimensions();
                this.say(
                    format!(
                        "The selection is for a picture of {width}x{height} px, and this one has {}x{}",
                        size.0, size.1
                    ),
                    cx,
                );
                return;
            }
            let mask = Mask::of_picture(&pixels);
            if mask.bounds().is_none() {
                this.say("Nothing is selected in that file", cx);
                return;
            }
            this.select("Load selection", Some(mask), window, cx);
        });
    }
}

fn write_mask(mask: &Mask, path: &Path) -> Result<(), String> {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    let (width, height) = mask.size();
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(mask.bytes(), width, height, ExtendedColorType::L8)
        .map_err(|e| format!("Couldn't pack the selection: {e}"))?;
    match encode::write(path, &out) {
        Err(Failure::Told(text)) => Err(text),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::Saving;
    use crate::settings::Settings;
    use crate::ui::Workbench;
    use crate::ui::command::Cmd;
    use crate::ui::dialogs::{Dialog, Then};
    use crate::ui::window_tests::Window;

    #[test]
    fn a_page_saved_on_the_way_out_asks_again_for_the_file_itself() {
        use tiff::encoder::{TiffEncoder, colortype};
        let mut window = Window::new("pages-out", Settings::default());
        let path = window.folder.0.join("scan.tiff");
        let mut encoder = TiffEncoder::new(std::fs::File::create(&path).unwrap()).unwrap();
        for _ in 0..2 {
            encoder
                .write_image::<colortype::RGB8>(4, 2, &[90; 24])
                .unwrap();
        }
        drop(encoder);
        window.open(path);
        window.run(Cmd::FlipHorizontal);
        assert!(!window.cx.simulate_close());
        window.click("Save...");
        window.keys("enter");
        assert!(window.folder.0.join("scan-1.tiff").exists());
        assert_eq!(
            window.read(|this| this.dialog.clone()),
            Some(Dialog::Unsaved(Then::Close)),
            "scan.tiff itself is not flipped"
        );
        assert!(window.read(Workbench::is_changed));
    }

    #[test]
    fn fields_typed_while_the_picture_is_written_wait_for_the_next_save() {
        let mut window = Window::with("typed-during-save", &[("a.png", 40, 30)]);
        window.run(Cmd::FlipHorizontal);
        window.update(|this, window, cx| {
            this.open_save(Saving::Here, window, cx);
            this.accept_save(window, cx);
            let document = this.document_mut().unwrap();
            document.picture.details.dpi = Some(123.);
            document.details_changed = true;
        });
        window.settle();
        assert_eq!(window.notice(), "Saved a.png");
        let details_changed = window.read(|this| this.document().unwrap().details_changed);
        assert!(details_changed, "the resolution is not in the file yet");
        let dpi = window.read(|this| this.document().unwrap().picture.details.dpi);
        assert_eq!(dpi, Some(123.));
    }
}
