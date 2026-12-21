//! Every debug scenario drawn for real, by the GPU but off screen. The tests
//! check what can be told from pixels; with `PIXELFORGE_SHOTS=<folder>` set
//! they also save the pictures, for the design review:
//!
//!     PIXELFORGE_SHOTS=/tmp/shots cargo test every_scenario_draws

use super::command::Cmd;
use super::dialogs::Dialog;
use super::guides::Guide;
use super::tools::ToolId;
use super::values::Value;
use super::{Workbench, command, menus, theme};
use crate::assets::Assets;
use crate::engine::mask::Mask;
use crate::scenario;
use crate::settings::{Appearance, Settings};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, HeadlessAppContext, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Window, base::Root, point, px, size,
};
use image::RgbaImage;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

struct Stage {
    folder: std::path::PathBuf,
    app: HeadlessAppContext,
    window: AnyWindowHandle,
    workbench: Entity<Workbench>,
}

impl Stage {
    fn open(name: &str, appearance: Appearance, own_menu_bar: bool) -> Stage {
        let text = Arc::new(gpui_apple::AppleTextSystem::new());
        let mut app = HeadlessAppContext::with_platform(
            text,
            Arc::new(Assets),
            gpui_kit::platform::current_headless_renderer,
        );
        let stage = scenario::from_args(["", "--scenario", name].map(String::from))
            .unwrap()
            .unwrap();
        let settings = Settings {
            appearance,
            ..Settings::default()
        };
        let settings_path = stage.folder.join("settings.json");
        app.update(|cx| {
            gpui_kit::init(cx);
            cx.bind_keys(command::bindings(cx));
            menus::install(cx, !own_menu_bar);
            theme::apply(cx, appearance);
        });
        let mut built = None;
        let window = app
            .open_window(size(px(1280.), px(898.)), |window, cx| {
                let workbench =
                    cx.new(|cx| Workbench::new(window, cx, settings, settings_path, own_menu_bar));
                built = Some(workbench.clone());
                cx.new(|cx| Root::new(workbench, window, cx))
            })
            .unwrap();
        let mut stage_window = Stage {
            folder: stage.folder.clone(),
            app,
            window: window.into(),
            workbench: built.unwrap(),
        };
        let workbench = stage_window.workbench.clone();
        stage_window
            .app
            .update_window(stage_window.window, |_, window, cx| {
                workbench.update(cx, |workbench, cx| workbench.begin(stage, window, cx));
            })
            .unwrap();
        stage_window.settle();
        stage_window
    }

    /// Let the opening and the scenario's commands finish.
    fn settle(&mut self) {
        for _ in 0..12 {
            self.app.run_until_parked();
            self.app.advance_clock(Duration::from_millis(40));
            self.draw();
        }
    }

    fn draw(&mut self) {
        let workbench = self.workbench.clone();
        self.app.update(|cx| {
            workbench.update(cx, |_, cx| cx.notify());
        });
        self.app.run_until_parked();
    }

    fn shot(&mut self) -> RgbaImage {
        self.draw();
        self.app.capture_screenshot(self.window).unwrap()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn save(shot: &RgbaImage, name: &str) {
    if let Some(folder) = std::env::var_os("PIXELFORGE_SHOTS") {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        shot.save(folder.join(format!("{name}.png"))).unwrap();
    }
}

fn colours(shot: &RgbaImage) -> usize {
    shot.pixels()
        .step_by(97)
        .map(|pixel| pixel.0)
        .collect::<HashSet<_>>()
        .len()
}

#[test]
fn full_screen_is_black_around_the_picture_in_both_themes() {
    for (theme, name) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
        let mut stage = Stage::open("viewer", theme, false);
        let before = stage.shot();
        let window = stage.window;
        stage
            .app
            .update_window(window, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        stage.settle();
        let shot = stage.shot();
        save(&shot, &format!("full-screen-{name}"));
        // The picture is wider than high: black is over it and under it.
        let middle = shot.width() / 2;
        for y in [4, shot.height() - 4] {
            assert_eq!(shot.get_pixel(middle, y).0, [0, 0, 0, 255], "{name} {y}");
            assert_ne!(before.get_pixel(middle, y).0, [0, 0, 0, 255]);
        }
    }
}

#[test]
fn every_scenario_draws() {
    for name in scenario::names() {
        let shot = Stage::open(name, Appearance::Dark, false).shot();
        save(&shot, name);
        assert!(colours(&shot) > 4, "{name} is blank");
    }
}

#[test]
fn the_light_theme_and_the_windows_menu_row_draw() {
    let light = Stage::open("editor", Appearance::Light, true).shot();
    save(&light, "editor-light");
    let dark = Stage::open("editor", Appearance::Dark, false).shot();
    let corner = |shot: &RgbaImage| shot.get_pixel(2, shot.height() - 3).0;
    assert!(corner(&light)[0] > 200 && corner(&dark)[0] < 60);
    let mut folded = Stage::open("editor", Appearance::Light, true);
    let workbench = folded.workbench.clone();
    folded.app.update(|cx| {
        workbench.update(cx, |this, _| this.settings.two_columns = true);
    });
    let folded = folded.shot();
    save(&folded, "editor-light-folded");
    let layers = Stage::open("layers", Appearance::Light, false).shot();
    save(&layers, "layers-light");
    let mut framed = Stage::open("viewer", Appearance::Light, false);
    let workbench = framed.workbench.clone();
    framed.app.update(|cx| {
        workbench.update(cx, |this, cx| {
            this.crop = Some(super::CropFrame {
                left: 700.,
                top: 300.,
                right: 2400.,
                bottom: 1500.,
            });
            this.finish_frame(cx);
        });
    });
    save(&framed.shot(), "viewer-crop");
    let mut several = Stage::open("layers", Appearance::Light, false);
    let workbench = several.workbench.clone();
    let window = several.window;
    several
        .app
        .update_window(window, |_, _, cx| {
            workbench.update(cx, |this, cx| this.choose_layers(3, &[0, 2, 3], cx));
        })
        .unwrap();
    let several = several.shot();
    save(&several, "layers-selected");
    assert_ne!(several, layers);
    let mut listed = Stage::open("steps", Appearance::Light, false);
    let workbench = listed.workbench.clone();
    let window = listed.window;
    listed
        .app
        .update_window(window, |_, window, cx| {
            workbench.update(cx, |this, cx| {
                this.open_steps(true, window, cx);
                this.show_step(5, window, cx);
            });
        })
        .unwrap();
    save(&listed.shot(), "steps");
    let mut rulers = Stage::open("viewer", Appearance::Light, false);
    let workbench = rulers.workbench.clone();
    rulers.app.update(|cx| {
        workbench.update(cx, |this, _| {
            this.settings.rulers = true;
            this.pointer = Some((1200., 700.));
        });
    });
    // Drawn once after the switch: no ruler may lag behind the canvas.
    let shot = rulers.shot();
    save(&shot, "rulers");
    let (width, height) = shot.dimensions();
    // The rows of both rulers four points away from the canvas, where every
    // tick shows and no number does.
    let (toolbar, status, ruler, off) = (80, 48, 36, 8);
    let marks = |y: u32| -> Vec<u32> {
        let is_mark = |x: &u32| shot.get_pixel(*x, y).0[0] < 160;
        (0..width).filter(is_mark).collect()
    };
    let top = marks(toolbar + ruler - off);
    let bottom = marks(height - status - ruler + off);
    assert!(top.len() > 40 && top == bottom, "{top:?} {bottom:?}");

    for (name, width, share) in [("panel-narrow", 220., 0.), ("panel-wide", 420., 0.6)] {
        let mut stage = Stage::open("layers", Appearance::Dark, false);
        let workbench = stage.workbench.clone();
        stage.app.update(|cx| {
            workbench.update(cx, |this, _| {
                this.tool = ToolId::Cutout;
                this.settings.panel_width = width;
                this.settings.layers_share = share;
            });
        });
        save(&stage.shot(), name);
    }
    assert_ne!(folded, light, "two columns of tools");
}

type Deed = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);

/// What the tools leave on the canvas, each after one use.
const DEEDS: [(&str, Deed); 12] = [
    ("light", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Light), window, cx);
        this.set_value("light.exposure", Value::Number(1.5), window, cx);
        this.set_value("colour.temperature", Value::Number(60.), window, cx);
    }),
    ("invert", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Effects), window, cx);
        this.set_value("effect.kind", Value::Index(3), window, cx);
        this.set_value("vignette.strength", Value::Number(90.), window, cx);
    }),
    ("turned", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Warp), window, cx);
        this.set_value("warp.angle", Value::Number(12.), window, cx);
    }),
    ("corners", |this, window, cx| {
        this.run(Cmd::PerspectiveCorners, window, cx);
    }),
    ("quick-mask", |this, window, cx| {
        this.run(Cmd::Editor, window, cx);
        let mask = Mask::ellipse((3000, 2000), (600., 400., 2200., 1600.));
        this.select("Select", Some(mask), window, cx);
        this.run(Cmd::QuickMask, window, cx);
    }),
    ("selected", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Marquee), window, cx);
        let mask = Mask::ellipse((3000, 2000), (600., 400., 2200., 1600.));
        this.select("Select", Some(mask), window, cx);
    }),
    ("strokes", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Brush), window, cx);
        this.set_value("brush.size", Value::Number(160.), window, cx);
        this.begin_stroke((700., 700.), window, cx);
        this.go_on_stroke((1500., 1400.), window, cx);
        this.go_on_stroke((2300., 600.), window, cx);
        this.end_stroke(window, cx);
    }),
    ("text", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Text), window, cx);
        this.fill_field("text.words", "Carpathians, June".to_string(), window, cx);
        this.set_value("text.size", Value::Number(300.), window, cx);
        this.place_text((500., 600.), window, cx);
    }),
    ("guides", |this, window, cx| {
        this.settings.grid = true;
        this.settings.grid_step = 200.;
        this.settings.rulers = true;
        this.run(Cmd::Editor, window, cx);
        if let Some(document) = this.document_mut() {
            document.guides = vec![
                Guide {
                    upright: true,
                    at: 1000.,
                },
                Guide {
                    upright: false,
                    at: 700.,
                },
            ];
        }
    }),
    ("frame", |this, window, cx| {
        this.run(Cmd::Tool(ToolId::Overlay), window, cx);
        this.fill_field("mark.text", "Olena Koval".to_string(), window, cx);
        this.set_value("mark.tile", Value::On(true), window, cx);
        this.set_value("frame.width", Value::Number(120.), window, cx);
    }),
    ("keyboard", |this, window, cx| {
        this.open_dialog(Dialog::Settings(3), window, cx);
        this.record_keys(Cmd::Undo, window, cx);
    }),
    ("about", |this, window, cx| {
        this.open_dialog(Dialog::Settings(4), window, cx);
    }),
];

#[test]
fn the_name_of_the_arrow_never_lies_over_its_list() {
    let mut stage = Stage::open("steps", Appearance::Light, false);
    let (window, workbench) = (stage.window, stage.workbench.clone());
    // The arrow next to Undo, by the widths of the toolbar's buttons.
    let arrow = point(px(165.), px(20.));
    let rest = |stage: &mut Stage, click: bool| {
        stage
            .app
            .update_window(window, |_, window, cx| {
                let mut send = |event| {
                    window.dispatch_event(event, cx);
                };
                let to = |position| {
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        ..Default::default()
                    })
                };
                send(to(point(px(600.), px(400.))));
                send(to(arrow));
                if click {
                    send(PlatformInput::MouseDown(MouseDownEvent {
                        position: arrow,
                        click_count: 1,
                        ..Default::default()
                    }));
                    send(PlatformInput::MouseUp(MouseUpEvent {
                        position: arrow,
                        click_count: 1,
                        ..Default::default()
                    }));
                    // No hand is still, and the list is not drawn yet.
                    send(to(point(arrow.x + px(1.), arrow.y)));
                }
            })
            .unwrap();
        let at_once = stage.shot();
        stage.app.advance_clock(Duration::from_secs(2));
        (at_once, stage.shot())
    };
    let (before, after) = rest(&mut stage, false);
    assert_ne!(before, after, "resting on the arrow tells its name");
    let (before, after) = rest(&mut stage, true);
    assert!(workbench.read_with(&stage.app, |this, _| this.steps.is_some()));
    save(&after, "steps-resting");
    assert_eq!(before, after);
}

#[test]
fn each_tool_shows_what_it_does() {
    let plain = Stage::open("editor", Appearance::Dark, false).shot();
    for (name, deed) in DEEDS {
        let mut stage = Stage::open("viewer", Appearance::Dark, false);
        let workbench = stage.workbench.clone();
        stage
            .app
            .update_window(stage.window, |_, window, cx| {
                workbench.update(cx, |this, cx| deed(this, window, cx));
            })
            .unwrap();
        stage.settle();
        let shot = stage.shot();
        save(&shot, &format!("tool-{name}"));
        let differs = shot
            .pixels()
            .zip(plain.pixels())
            .step_by(31)
            .filter(|(a, b)| a != b)
            .count();
        assert!(differs > 200, "{name}: {differs}");
    }
}
