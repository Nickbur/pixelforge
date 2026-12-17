//! Debug scenarios: `pixelforge --scenario <name>` opens the window in a state
//! that is hard to reach by hand, for the design review and its screenshots.
//! Release builds have none of this.
//!
//! A scenario works in a folder of its own in the system's temp folder, with
//! drawn pictures, and never reads or writes the owner's settings.

use crate::ui::command::Cmd;
use crate::ui::tools::ToolId;
use anyhow::{Context, Result, bail};
use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};

/// The state a scenario starts from: its folder, the picture to open and the
/// commands run once it is shown.
pub struct Stage {
    pub folder: PathBuf,
    pub open: Option<PathBuf>,
    pub commands: &'static [Cmd],
    /// A second picture to compare with.
    pub compare: Option<PathBuf>,
    /// A long task in the status bar (spec UX-04).
    pub task: bool,
}

struct Scenario {
    name: &'static str,
    files: &'static [File],
    commands: &'static [Cmd],
}

#[derive(Clone, Copy)]
enum File {
    /// A drawn landscape of this size.
    Landscape(&'static str, u32, u32),
    /// The same with a clear sky.
    Clear(&'static str, u32, u32),
    Animation(&'static str),
    Pages(&'static str),
    /// A postcard of four layers.
    Layers(&'static str, u32, u32),
    /// A file cut in half.
    Damaged(&'static str),
    /// Bytes no decoder takes.
    Unknown(&'static str),
}

const PHOTO: File = File::Landscape("carpathians-0412.png", 3000, 2000);
const NEXT: File = File::Landscape("carpathians-0413.png", 1800, 2400);

const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "empty",
        files: &[],
        commands: &[],
    },
    Scenario {
        name: "viewer",
        files: &[PHOTO, NEXT],
        commands: &[],
    },
    Scenario {
        name: "info",
        files: &[PHOTO, NEXT],
        commands: &[Cmd::Info],
    },
    Scenario {
        name: "editor",
        files: &[PHOTO, NEXT],
        commands: &[Cmd::Editor, Cmd::Tool(ToolId::Brush)],
    },
    Scenario {
        name: "crop",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Crop)],
    },
    Scenario {
        name: "selection",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Marquee), Cmd::SelectAll],
    },
    Scenario {
        name: "light",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Light)],
    },
    Scenario {
        name: "levels",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Levels)],
    },
    Scenario {
        name: "curves",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Curves)],
    },
    Scenario {
        name: "colours",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Eyedropper)],
    },
    Scenario {
        name: "cutout",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Cutout)],
    },
    Scenario {
        name: "watermark",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Overlay)],
    },
    Scenario {
        name: "save",
        files: &[PHOTO],
        commands: &[Cmd::SaveAs],
    },
    Scenario {
        name: "resize",
        files: &[PHOTO],
        commands: &[Cmd::Resize],
    },
    Scenario {
        name: "canvas",
        files: &[PHOTO],
        commands: &[Cmd::CanvasSize],
    },
    Scenario {
        name: "metadata",
        files: &[PHOTO],
        commands: &[Cmd::EditMetadata],
    },
    Scenario {
        name: "settings",
        files: &[PHOTO],
        commands: &[Cmd::Settings],
    },
    Scenario {
        name: "unsaved",
        files: &[PHOTO, NEXT],
        commands: &[Cmd::RotateLeft, Cmd::Next],
    },
    Scenario {
        name: "layers",
        files: &[File::Layers("postcard.psd", 1800, 1200)],
        commands: &[Cmd::Editor, Cmd::Tool(ToolId::Move)],
    },
    Scenario {
        name: "steps",
        files: &[PHOTO],
        commands: &[
            Cmd::FlipHorizontal,
            Cmd::AutoColour,
            Cmd::RotateHalf,
            Cmd::SelectAll,
            Cmd::Deselect,
            Cmd::NewLayer,
            Cmd::DuplicateLayer,
            Cmd::DeleteLayer,
            Cmd::FlipHorizontal,
            Cmd::RotateHalf,
            Cmd::FlipVertical,
            Cmd::NewLayer,
            Cmd::FlipVertical,
            Cmd::SelectAll,
            Cmd::InvertSelection,
            Cmd::RotateHalf,
            Cmd::RotateHalf,
        ],
    },
    Scenario {
        name: "animation",
        files: &[File::Animation("paper-boat.gif")],
        commands: &[],
    },
    Scenario {
        name: "pages",
        files: &[File::Pages("archive-scan.tiff")],
        commands: &[],
    },
    Scenario {
        name: "clear",
        files: &[File::Clear("ridge-cut-out.png", 1600, 1000)],
        commands: &[],
    },
    Scenario {
        name: "pixels",
        files: &[File::Landscape("tray-icon.png", 32, 32)],
        commands: &[Cmd::ZoomHeight],
    },
    Scenario {
        name: "long-name",
        files: &[File::Landscape(
            "scan of the letter from grandfather to the Chernivtsi city archive, page 3 of 11, second attempt, 600 dpi.png",
            900,
            1300,
        )],
        commands: &[Cmd::Info],
    },
    Scenario {
        name: "damaged",
        files: &[File::Damaged("carpathians-0411.png"), PHOTO],
        commands: &[],
    },
    Scenario {
        name: "unsupported",
        files: &[File::Unknown("IMG_2207.HEIC")],
        commands: &[],
    },
    Scenario {
        name: "compare",
        files: &[
            File::Landscape("ridge-before.png", 1600, 1200),
            File::Clear("ridge-after.png", 1600, 1200),
        ],
        commands: &[],
    },
    Scenario {
        name: "task",
        files: &[PHOTO],
        commands: &[Cmd::Tool(ToolId::Restore)],
    },
];

/// Every scenario by name.
#[cfg(test)]
pub fn names() -> impl Iterator<Item = &'static str> {
    SCENARIOS.iter().map(|scenario| scenario.name)
}

/// The scenario named on the command line, prepared.
pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Option<Stage>> {
    let mut args = args.into_iter().skip_while(|arg| arg != "--scenario");
    if args.next().is_none() {
        return Ok(None);
    }
    let name = args.next().unwrap_or_default();
    let Some(scenario) = SCENARIOS.iter().find(|scenario| scenario.name == name) else {
        let names: Vec<_> = SCENARIOS.iter().map(|scenario| scenario.name).collect();
        bail!("no scenario \"{name}\"; there are: {}", names.join(", "));
    };
    let folder = std::env::temp_dir().join(format!("pixelforge-scenario-{name}{}", own()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;
    let mut files = Vec::new();
    for file in scenario.files {
        files.push(draw(&folder, *file)?);
    }
    let compare = (name == "compare").then(|| files[1].clone());
    Ok(Some(Stage {
        folder,
        open: files.into_iter().next(),
        commands: scenario.commands,
        compare,
        task: name == "task",
    }))
}

/// The same scenario starts in the same folder, so the runs of a design review
/// leave one behind and not many.
#[cfg(not(test))]
fn own() -> String {
    String::new()
}

/// Tests draw the same scenarios at the same time: each has a folder of its own.
#[cfg(test)]
fn own() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("-{}-{number}", std::process::id())
}

fn draw(folder: &Path, file: File) -> Result<PathBuf> {
    let path = match file {
        File::Landscape(name, width, height) => {
            let path = folder.join(name);
            landscape(width, height, 0., false).save(&path)?;
            path
        }
        File::Clear(name, width, height) => {
            let path = folder.join(name);
            landscape(width, height, 0., true).save(&path)?;
            path
        }
        File::Animation(name) => {
            let path = folder.join(name);
            let mut encoder =
                image::codecs::gif::GifEncoder::new_with_speed(std::fs::File::create(&path)?, 30);
            encoder.set_repeat(image::codecs::gif::Repeat::Infinite)?;
            for step in 0..12u32 {
                encoder.encode_frame(image::Frame::from_parts(
                    landscape(480, 320, step as f32 / 12., false),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(120, 1),
                ))?;
            }
            path
        }
        File::Pages(name) => {
            use tiff::encoder::{TiffEncoder, colortype::RGB8};
            let path = folder.join(name);
            let mut encoder = TiffEncoder::new(std::fs::File::create(&path)?)?;
            for page in 0..4u32 {
                let picture = landscape(700, 990, page as f32 / 4., false);
                let rgb = image::DynamicImage::ImageRgba8(picture).into_rgb8();
                encoder.write_image::<RGB8>(700, 990, &rgb)?;
            }
            path
        }
        File::Layers(name, width, height) => {
            let path = folder.join(name);
            std::fs::write(&path, postcard(width, height))?;
            path
        }
        File::Damaged(name) => {
            let path = folder.join(name);
            landscape(800, 600, 0., false).save(&path)?;
            let bytes = std::fs::read(&path)?;
            std::fs::write(&path, &bytes[..bytes.len() / 2])?;
            path
        }
        File::Unknown(name) => {
            let path = folder.join(name);
            std::fs::write(&path, b"....ftypheic")?;
            path
        }
    };
    Ok(path)
}

/// A PSD: the landscape, light over it, a title and a title given up.
fn postcard(width: u32, height: u32) -> Vec<u8> {
    use crate::engine::blend::Blend;
    use crate::engine::layers::{Layer, Look, Stack};
    use crate::engine::shapes::Text;
    use crate::picture::details::Details;
    let size = (width, height);
    let title = |words: &str, y: f64| {
        let text = Text {
            words: words.into(),
            font: "serif".into(),
            size: f64::from(height) / 9.,
            colour: Rgba([255, 246, 227, 255]),
            smooth: true,
            angle: 0.,
        };
        let (corner, pixels) = text.draw((f64::from(width) / 12., y)).expect("letters");
        Layer::of_piece(Look::named(words), size, corner, &pixels)
    };
    let warm = RgbaImage::from_fn(width, height / 2, |_, y| {
        Rgba([240, 150, 60, (200 - y * 400 / height) as u8])
    });
    let mut light = Layer::of_piece(Look::named("Evening light"), size, (0, 0), &warm);
    light.look.blend = Blend::SoftLight;
    light.look.opacity = 0.7;
    let mut old = title("Carpathians, spring", f64::from(height) * 0.5);
    old.look.visible = false;
    let shown = title("Carpathians in April", f64::from(height) * 0.75);
    let photo = std::sync::Arc::new(landscape(width, height, 0., false));
    let mut stack = Stack::of(photo, false);
    stack.splice(1, 0, vec![light, old, shown], 3);
    crate::picture::psd_layers::write(&stack, &Details::default())
}

/// Three ridges under an evening sky; `time` from 0 to 1 moves the sun.
fn landscape(width: u32, height: u32, time: f32, clear_sky: bool) -> RgbaImage {
    let ridge = |x: f32, seed: f32, base: f32, rise: f32| {
        let wave = (x * 5. + seed).sin() * 0.5
            + (x * 13. + seed * 3.).sin() * 0.28
            + (x * 37. + seed * 7.).sin() * 0.12
            + (x * 90. + seed).sin() * 0.04;
        base - rise * wave
    };
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    RgbaImage::from_fn(width, height, |px, py| {
        let (x, y) = (px as f32 / width as f32, py as f32 / height as f32);
        let colour = if y > ridge(x, 4.2, 0.82, 0.07) {
            mix([38., 52., 42.], [22., 30., 27.], (y - 0.7) * 3.)
        } else if y > ridge(x, 1.7, 0.66, 0.1) {
            mix([70., 92., 84.], [48., 66., 60.], (y - 0.5) * 3.)
        } else if y > ridge(x, 0.3, 0.5, 0.13) {
            mix([118., 138., 148.], [92., 112., 120.], (y - 0.35) * 3.)
        } else if clear_sky {
            return Rgba([0, 0, 0, 0]);
        } else {
            let aspect = width as f32 / height as f32;
            let sun =
                ((x - 0.72).powi(2) * aspect * aspect + (y - 0.24 - time * 0.2).powi(2)).sqrt();
            let sky = mix([126., 158., 178.], [236., 204., 160.], (y * 1.9).min(1.));
            let glow = (1. - sun * 2.4).max(0.).powi(2);
            let lit = mix(sky, [255., 232., 190.], glow);
            if sun < 0.05 { [255., 244., 214.] } else { lit }
        };
        // Film grain, so flat areas look like a photo at high zoom.
        let grain = ((px.wrapping_mul(1_103) ^ py.wrapping_mul(2_741)) % 7) as f32 - 3.;
        let [r, g, b] = colour.map(|channel| (channel + grain).clamp(0., 255.) as u8);
        Rgba([r, g, b, 255])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{Kind, decode};

    fn stage(name: &str) -> Result<Option<Stage>> {
        from_args(["pixelforge", "--scenario", name].map(String::from))
    }

    #[test]
    fn every_scenario_has_a_name_of_its_own() {
        let mut names: Vec<_> = names().collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        assert!(stage("no-such-scenario").is_err());
    }

    #[test]
    fn scenarios_prepare_their_pictures() {
        let opened = |name: &str| {
            let stage = stage(name).unwrap().unwrap();
            let opened = decode::open(&stage.open.unwrap());
            std::fs::remove_dir_all(&stage.folder).unwrap();
            opened
        };
        let picture = opened("pixels").unwrap();
        assert_eq!(picture.frames[0].pixels.dimensions(), (32, 32));
        let picture = opened("animation").unwrap();
        assert_eq!((picture.kind, picture.frames.len()), (Kind::Animation, 12));
        for broken in ["damaged", "unsupported"] {
            assert!(opened(broken).is_err(), "{broken}");
        }
        let clear = landscape(40, 30, 0., true);
        assert_eq!(clear.get_pixel(20, 0).0[3], 0);
        for (name, opens, works) in [("empty", false, false), ("task", true, true)] {
            let stage = stage(name).unwrap().unwrap();
            assert_eq!((stage.open.is_some(), stage.task), (opens, works));
            std::fs::remove_dir_all(&stage.folder).unwrap();
        }
    }

    #[test]
    fn a_wrong_name_lists_the_right_ones() {
        let error = stage("nope").err().unwrap().to_string();
        assert!(error.contains("viewer") && error.contains("unsaved"));
        assert!(from_args(["pixelforge".to_string()]).unwrap().is_none());
    }
}
