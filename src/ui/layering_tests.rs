//! The layers in the real window, off screen: their part of the left panel, the
//! tools on the active layer, and what a file keeps of them.

use super::command::Cmd;
use super::tools::ToolId;
use super::values::Value;
use super::window_tests::{Window, labels, pixel, preview, seen, selected};
use super::{Shown, Workbench};
use crate::engine::blend::Blend;
use crate::engine::layers::{Layer, Look, Seat};
use crate::engine::mask::Mask;
use crate::picture::decode;
use crate::settings::Settings;
use gpui_kit::{Modifiers, MouseButton, point, px, size};
use image::{Rgba, RgbaImage};
use std::time::Duration;

const RED: [u8; 4] = [200, 0, 0, 255];

/// A picture of coordinates in the editor.
fn editor(name: &str) -> Window {
    let mut window = Window::with(name, &[("a.png", 600, 400), ("b.png", 8, 8)]);
    window.click("Editor");
    window
}

/// The same with a red square of a hundred pixels on a layer of its own.
fn with_square(name: &str) -> Window {
    let mut window = editor(name);
    add_square(&mut window, "Square", (100, 100));
    window
}

fn add_square(window: &mut Window, name: &str, at: (i64, i64)) {
    let square = RgbaImage::from_pixel(100, 100, Rgba(RED));
    window.update(|this, window, cx| {
        let layer = Layer::of_piece(Look::named(name), (600, 400), at, &square);
        let top = this.document().unwrap().stack().layers().len();
        this.add_layer("New layer", top, layer, window, cx);
    });
}

/// The names from the bottom up, and the place of the active one.
fn list(window: &mut Window) -> (Vec<String>, usize) {
    window.read(|this| {
        let stack = this.document().unwrap().stack();
        let names = stack.layers().iter().map(|layer| layer.look.name.clone());
        (names.collect(), stack.active())
    })
}

fn names(window: &mut Window) -> Vec<String> {
    list(window).0
}

/// A pixel of one layer alone.
fn own(window: &mut Window, x: u32, y: u32) -> [u8; 4] {
    window.read(|this| {
        let stack = this.document().unwrap().stack();
        stack.pixels().get_pixel(x, y).0
    })
}

fn look(window: &mut Window) -> Look {
    window.read(|this| this.look().unwrap().clone())
}

#[test]
fn the_icon_over_the_colours_shows_and_hides_the_layers() {
    let mut window = Window::with("layers-panel", &[("a.png", 600, 400)]);
    assert!(
        !window.is_drawn("layers-panel") && !window.is_drawn("Layers"),
        "the viewer shows the picture"
    );
    window.click("Editor");
    let over_the_wells = |window: &mut Window| {
        let (last, layers) = (window.place("Tool(Restore)"), window.place("Layers"));
        let wells = window.place("wells");
        assert!(layers.top() > last.bottom() && layers.left() == wells.left());
        assert!(wells.top() >= layers.bottom() && wells.top() < layers.bottom() + px(8.));
    };
    over_the_wells(&mut window);
    window.click("fold");
    over_the_wells(&mut window);
    window.click("fold");
    assert!(window.is_drawn("layers-panel"));
    let (canvas, panel) = (window.place("canvas"), window.place("layers-panel"));
    assert!(panel.right() <= canvas.left(), "left of the picture");
    let alone = panel.size.height;
    window.keys("b");
    let (tool, layers) = (window.place("sub-panel"), window.place("layers-panel"));
    assert!(tool.bottom() < layers.top(), "under the tool's settings");
    assert!(layers.size.height < alone && tool.left() == layers.left());
    window.keys("h");
    assert_eq!(
        window.place("layers-panel").size.height,
        alone,
        "the hand has no settings: the layers get all of it"
    );
    window.click("Layers");
    assert!(window.read(|this| this.editor) && !window.is_drawn("layers-panel"));
    assert!(window.place("canvas").size.width > canvas.size.width);
    window.click("Editor");
    window.keys("f7");
    assert!(
        window.read(|this| this.editor) && window.is_drawn("layers-panel"),
        "the key opens the editor with them"
    );
    window.click("Editor");
    assert!(!window.is_drawn("layers-panel"));
    window.click("Editor");
    assert!(window.is_drawn("layers-panel"), "it is remembered");
    let kept = Settings::load(&window.folder.0.join("settings.json"));
    assert!(kept.layers);
}

#[test]
fn an_empty_window_and_an_animation_say_why_they_have_no_layers() {
    let mut window = Window::new("layers-none", Settings::default());
    window.run(Cmd::Layers);
    assert!(window.is_drawn("layers-panel"));
    window.run(Cmd::NewLayer);
    let path = super::window_tests::animation(&window.folder);
    window.open(path);
    assert!(window.is_drawn("layer.0") && !window.is_drawn("layer.opacity"));
    window.run(Cmd::NewLayer);
    assert!(window.notice().starts_with("Only a still picture"));
    window.run(Cmd::Tool(ToolId::Cutout));
    window.update(|this, window, cx| {
        this.set_value("cutout.result", Value::Index(3), window, cx);
        this.say("", cx);
    });
    window.run(Cmd::CutOut);
    assert!(window.notice().starts_with("Only a still picture"));
    // What is placed on a frame is drawn into it.
    window.keys("u");
    let (a, b) = (
        window.inside("canvas", 0.495, 0.495),
        window.inside("canvas", 0.505, 0.505),
    );
    window.drag(&[a, b], Modifiers::none());
    assert_eq!(names(&mut window), ["Background"]);
}

#[test]
fn the_buttons_of_the_panel_arrange_the_layers() {
    let mut window = editor("layers-list");
    assert_eq!(names(&mut window), ["Background"]);
    window.click("DeleteLayer");
    window.click("LayerDown");
    window.run(Cmd::MergeDown);
    assert!(!window.read(Workbench::is_changed), "one layer has to stay");

    window.click("NewLayer");
    assert_eq!(
        list(&mut window),
        (vec!["Background".into(), "Layer 1".into()], 1)
    );
    window.click("DuplicateLayer");
    assert_eq!(names(&mut window)[2], "Layer 1 copy");
    window.command("[");
    window.command("[");
    assert_eq!(
        list(&mut window).1,
        0,
        "the moved layer stays the active one"
    );
    window.click("LayerUp");
    assert_eq!(
        names(&mut window),
        ["Background", "Layer 1 copy", "Layer 1"]
    );
    window.click("DeleteLayer");
    assert_eq!(
        list(&mut window),
        (vec!["Background".into(), "Layer 1".into()], 0)
    );
    for _ in 0..6 {
        window.command("z");
    }
    assert_eq!(names(&mut window), ["Background"]);
    assert!(!window.read(Workbench::is_changed));
    for _ in 0..3 {
        window.command("shift-z");
    }
    assert_eq!(names(&mut window).len(), 3);
}

#[test]
fn an_almost_empty_layer_says_why_nothing_seems_to_happen() {
    let mut window = with_square("layers-thin");
    let warning = "Only the layer \"Square\" changes, and it is almost empty";
    window.run(Cmd::Tool(ToolId::Light));
    assert!(window.is_drawn("thin-layer"), "before anything is tried");
    window.update(|this, window, cx| {
        this.set_value("light.brightness", Value::Number(40.), window, cx);
    });
    window.click("Apply");
    assert!(window.notice().starts_with(warning));
    assert_eq!(labels(&mut window), ["New layer", "Light and color"]);
    window.run(Cmd::RemoveObject);
    assert!(window.notice().starts_with("Select the object first"));
    window.run(Cmd::Tool(ToolId::Brush));
    assert!(!window.is_drawn("thin-layer"), "a brush fills any layer");

    // One color has nothing to correct: the layer is the reason all the same.
    window.click("AutoColour");
    assert!(window.notice().starts_with(warning));

    window.click("layer.0");
    window.run(Cmd::Tool(ToolId::Levels));
    assert!(!window.is_drawn("thin-layer"));
    window.update(|this, _, _| this.notice = None);
    window.run(Cmd::AutoContrast);
    assert!(!window.notice().starts_with("Only the layer"));
}

#[test]
fn a_row_is_chosen_hidden_renamed_and_dragged() {
    let mut window = with_square("layers-rows");
    assert_eq!(pixel(&mut window, 150, 150), RED);
    window.click("layer.1.eye");
    assert_eq!(pixel(&mut window, 150, 150), [150, 150, 0, 255]);
    assert_eq!(list(&mut window).1, 1, "the eye chooses nothing");
    window.keys("b");
    let at = window.place("canvas").center();
    window.drag(&[at, at], Modifiers::none());
    assert_eq!(window.notice(), "This layer is hidden: show it first");
    window.click("layer.1.eye");
    assert_eq!(
        labels(&mut window),
        ["New layer", "Hide layer", "Show layer"]
    );

    window.click("layer.0");
    assert_eq!(list(&mut window).1, 0);
    let place = window.place("layer.1").center();
    window.double_click(place);
    assert!(window.is_drawn("layer.name"));
    window.cx.simulate_input("Red stamp");
    window.keys("enter");
    assert_eq!(names(&mut window)[1], "Red stamp");
    assert!(!window.is_drawn("layer.name"));
    window.run(Cmd::RenameLayer);
    window.command("a");
    window.cx.simulate_input("Other");
    window.keys("escape");
    assert_eq!(names(&mut window)[1], "Red stamp", "Escape lets it go");
    window.run(Cmd::RenameLayer);
    window.command("a");
    window.cx.simulate_input("  ");
    window.click("layer.0");
    assert_eq!(names(&mut window)[1], "Red stamp", "a name has letters");

    let (from, to) = (window.place("layer.1"), window.place("layer.0"));
    let below = point(to.center().x, to.bottom() + px(60.));
    window.drag(&[from.center(), to.center(), below], Modifiers::none());
    assert_eq!(
        list(&mut window),
        (vec!["Red stamp".into(), "Background".into()], 0)
    );
    window.command("z");
    assert_eq!(names(&mut window), ["Background", "Red stamp"]);
    let row = window.place("layer.1").center();
    window.drag(&[row, row], Modifiers::none());
    assert_eq!(list(&mut window).1, 1, "a press alone chooses");
    let at = window.place("layer.0").center();
    window
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    window.settle();
    assert_eq!(list(&mut window).1, 0, "and so does the menu's");
}

#[test]
fn opacity_and_the_mode_are_one_step_each() {
    let mut window = with_square("layers-looks");
    let (from, to) = (
        window.inside("layer.opacity", 0.98, 0.5),
        window.inside("layer.opacity", 0.5, 0.5),
    );
    let way = window.inside("layer.opacity", 0.8, 0.5);
    window.drag(&[from, way, to], Modifiers::none());
    assert_eq!(look(&mut window).opacity, 0.5);
    assert_eq!(pixel(&mut window, 150, 150), [175, 75, 0, 255]);
    assert_eq!(labels(&mut window), ["New layer", "Layer opacity"]);
    window.double_click(to);
    assert_eq!(look(&mut window).opacity, 1.);
    window.update(|this, window, cx| {
        this.set_value("layer.blend", Value::Index(7), window, cx);
        this.set_value("layer.blend", Value::Index(7), window, cx);
    });
    assert_eq!(look(&mut window).blend, Blend::Add);
    assert_eq!(pixel(&mut window, 100, 100), [255, 100, 0, 255]);
    window.command("z");
    assert_eq!(look(&mut window).blend, Blend::Normal);
    window.command("z");
    assert_eq!(look(&mut window).opacity, 0.5);
}

#[test]
fn tools_change_the_active_layer_and_undo_finds_it_again() {
    let mut window = with_square("layers-tools");
    window.click("layer.0");
    window.keys("b");
    let inside = window.read(|this| this.place((150., 150.)));
    let outside = window.read(|this| this.place((150., 250.)));
    let ink = window.read(|this| this.foreground.0);
    window.drag(&[inside, outside], Modifiers::none());
    assert_eq!(own(&mut window, 150, 150), ink);
    assert_eq!(seen(&mut window, inside).1, RED, "the square covers it");
    assert_eq!(seen(&mut window, outside).1, ink);
    window.click("layer.1");
    assert_eq!(own(&mut window, 150, 250), [0; 4]);
    window.command("z");
    assert_eq!(list(&mut window).1, 0, "undo shows where it was");
    assert_eq!(pixel(&mut window, 150, 250), [150, 250, 0, 255]);

    // The eraser lets the layer below through.
    window.click("layer.1");
    window.keys("e");
    window.drag(&[inside, inside], Modifiers::none());
    assert_eq!(pixel(&mut window, 150, 150), [150, 150, 0, 255]);
    window.keys("w");
    window.cx.simulate_click(inside, Modifiers::none());
    window.settle();
    assert!(selected(&mut window).is_some());
}

#[test]
fn a_filter_shows_the_layers_around_the_one_it_changes() {
    let mut window = with_square("layers-filter");
    window.click("layer.0");
    window.run(Cmd::Tool(ToolId::Light));
    window.update(|this, window, cx| {
        this.set_value("light.exposure", Value::Number(-2.), window, cx);
    });
    assert!(preview(&mut window).is_some());
    window.click("Apply");
    assert_eq!(pixel(&mut window, 150, 150), RED);
    assert!(pixel(&mut window, 250, 250)[0] < 200);
    assert_eq!(
        labels(&mut window),
        ["New layer", "Light and color"],
        "the square is as it was"
    );
    window.command("z");
    assert_eq!(pixel(&mut window, 250, 250), [250, 250, 0, 255]);
    window.run(Cmd::AutoContrast);
    assert!(window.read(|this| this.document().unwrap().layer_histogram.is_some()));
    // With the panel closed the status bar tells which layer it was.
    window.click("Layers");
    window.run(Cmd::AutoLevels);
    assert!(
        window.notice().contains("Background") || window.notice().contains("nothing"),
        "{}",
        window.notice()
    );
}

#[test]
fn changes_of_shape_take_all_layers_along() {
    let mut window = with_square("layers-shape");
    window.click("RotateRight");
    assert_eq!(window.size(), (400, 600));
    assert_eq!(pixel(&mut window, 250, 150), RED);
    assert_eq!(names(&mut window).len(), 2);
    window.command("z");
    window.run(Cmd::CanvasSize);
    window.type_into("canvas.width", "700");
    window.click("canvas.place.3");
    window.click("canvas.fill.1");
    window.click("Change size");
    assert_eq!(window.size(), (700, 400));
    let background = window.read(|this| this.background.0);
    assert_eq!(pixel(&mut window, 690, 10), background);
    assert_eq!(own(&mut window, 690, 10), [0; 4], "the layer stays clear");
    window.command("z");
    window.run(Cmd::Tool(ToolId::Warp));
    window.update(|this, window, cx| {
        this.set_value("warp.angle", Value::Number(90.), window, cx);
        this.set_value("warp.fill", Value::Index(1), window, cx);
    });
    window.click("Apply");
    assert_eq!(pixel(&mut window, 250, 150), RED);
    assert_eq!(own(&mut window, 10, 10)[3], 0);
}

#[test]
fn a_shape_and_text_get_layers_of_their_own() {
    let mut window = editor("layers-objects");
    window.keys("u");
    window.update(|this, window, cx| {
        this.set_value("shape.kind", Value::Index(2), window, cx);
        this.set_value("shape.paint", Value::Index(1), window, cx);
        let mask = Mask::rectangle((600, 400), (0., 0., 600., 200.));
        this.select("Select", Some(mask), window, cx);
    });
    let (a, b) = window.read(|this| (this.place((100., 100.)), this.place((300., 300.))));
    window.drag(&[a, b], Modifiers::none());
    assert_eq!(names(&mut window), ["Background", "Rectangle"]);
    let ink = window.read(|this| this.foreground.0);
    assert_eq!(pixel(&mut window, 200, 150), ink);
    assert_eq!(own(&mut window, 200, 250), [0; 4], "the selection cuts it");
    window.command("d");

    window.keys("t");
    window.type_into("text.words", "Podil");
    let at = window.read(|this| this.place((320., 60.)));
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    assert_eq!(
        window.read(|this| this.lifted.as_ref().unwrap().seat),
        Seat::Above
    );
    window.click("Fix on the picture");
    assert_eq!(names(&mut window)[2], "Podil");
    assert_eq!(labels(&mut window).last(), Some(&"Text"));

    // A click on it takes the words up again, whatever the panel has now.
    window.click("layer.0");
    window.type_into("text.words", "Else");
    window.update(|this, window, cx| {
        this.set_value("text.size", Value::Number(90.), window, cx);
        this.foreground = Rgba(RED);
    });
    let letters = window.read(|this| this.place((335., 85.)));
    window.cx.simulate_click(letters, Modifiers::none());
    window.settle();
    assert_eq!(list(&mut window).1, 2);
    let (words, large) = window.workbench.read_with(&window.cx, |this, cx| {
        (
            this.field_text("text.words", cx),
            this.values.number("text.size"),
        )
    });
    assert_eq!((words.as_str(), large), ("Podil", 48.));
    assert_ne!(window.read(|this| this.foreground.0), RED);
    window.keys("enter");
    assert_eq!(
        labels(&mut window).len(),
        4,
        "looked at and left alone: no new step"
    );
    window.cx.simulate_click(letters, Modifiers::none());
    window.settle();
    window.type_into("text.words", "Podil, Kyiv");
    window.click("Fix on the picture");
    assert_eq!(names(&mut window).len(), 3, "the same layer");
    let words = |window: &mut Window| {
        window.read(|this| {
            let layer = this.document().unwrap().stack().layer().clone();
            let words = layer.source.as_ref()?.words()?.clone();
            Some((words.text.words, words.at))
        })
    };
    assert_eq!(words(&mut window).unwrap().0, "Podil, Kyiv");
    window.command("z");
    assert_eq!(words(&mut window).unwrap().0, "Podil");
    let before = words(&mut window).unwrap().1;
    window.keys("v");
    window.keys("right right enter");
    assert_eq!(
        words(&mut window).unwrap().1,
        (before.0 + 2., before.1),
        "moved text is still text"
    );
    window.keys("b");
    window.drag(&[letters, letters], Modifiers::none());
    assert_eq!(words(&mut window), None, "painted on, it is pixels");
    window.command("z");
    assert!(words(&mut window).is_some());
}

#[test]
fn pasted_pixels_and_a_part_of_a_layer_become_layers() {
    let mut window = with_square("layers-paste");
    window.command("a");
    window.command("c");
    window.command("d");
    window.command("v");
    window.keys("enter");
    assert_eq!(names(&mut window)[2], "Pasted");
    assert_eq!(
        window.read(|this| {
            let layer = this.document().unwrap().stack().layer();
            crate::engine::layers::content(layer.kept()).map(|area| (area.width, area.height))
        }),
        Some((100, 100)),
        "only the active layer was copied"
    );
    window.click("layer.0");
    window.update(|this, window, cx| {
        let mask = Mask::rectangle((600, 400), (10., 20., 30., 50.));
        this.select("Select", Some(mask), window, cx);
    });
    window.command("j");
    assert_eq!(list(&mut window).1, 1);
    assert_eq!(own(&mut window, 12, 22), [12, 22, 0, 255]);
    assert_eq!(own(&mut window, 40, 22), [0; 4]);

    // The viewer copies what is seen.
    window.command("d");
    window.click("Editor");
    window.command("c");
    window.click("Editor");
    window.command("v");
    window.keys("enter");
    let layer = list(&mut window).1;
    assert_eq!(names(&mut window)[layer], "Pasted");
    assert_eq!(own(&mut window, 150, 150), RED);
    assert_eq!(own(&mut window, 300, 300), [300u32 as u8, 44, 0, 255]);
}

#[test]
fn a_whole_layer_is_moved_without_its_neighbours() {
    let mut window = with_square("layers-move");
    window.keys("v");
    let (a, b) = window.read(|this| (this.place((150., 150.)), this.place((250., 190.))));
    window
        .cx
        .simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    window.settle();
    assert_eq!(
        window.read(|this| this.lifted.as_ref().unwrap().seat),
        Seat::Instead
    );
    window
        .cx
        .simulate_mouse_up(a, MouseButton::Left, Modifiers::none());
    window.keys("enter");
    assert_eq!(labels(&mut window), ["New layer"], "a press moves nothing");
    window.drag(&[a, b], Modifiers::none());
    window.keys("enter");
    assert_eq!(pixel(&mut window, 110, 110), [110, 110, 0, 255]);
    assert_eq!(pixel(&mut window, 290, 230), RED);
    window.command("z");
    assert_eq!(pixel(&mut window, 110, 110), RED);
    window.click("NewLayer");
    window.keys("v");
    window.drag(&[a, b], Modifiers::none());
    assert_eq!(
        window.notice(),
        "This layer is empty: there is nothing to move"
    );
}

/// A layer of coordinates, 100 pixels wide and high, with the Move tool on it.
fn with_fine_square(name: &str) -> Window {
    let mut window = editor(name);
    window.update(|this, window, cx| {
        let fine = crate::testing::coordinates(100, 100);
        let layer = Layer::of_piece(Look::named("Fine"), (600, 400), (100, 100), &fine);
        this.add_layer("New layer", 1, layer, window, cx);
    });
    window.keys("v");
    window
}

fn set_number(window: &mut Window, id: &'static str, number: f32) {
    window.update(|this, window, cx| this.set_value(id, Value::Number(number), window, cx));
}

/// What the sliders of the Move tool show.
fn lie(window: &mut Window) -> (f32, f32) {
    window.settle();
    window.read(|this| {
        let number = |id| this.values.number(id);
        (number("move.scale").round(), number("move.angle").round())
    })
}

fn layer_pixels(window: &mut Window) -> RgbaImage {
    window.read(|this| this.document().unwrap().stack().pixels().as_ref().clone())
}

fn has_original(window: &mut Window) -> bool {
    window.read(|this| {
        let layer = this.document().unwrap().stack().layer();
        layer.original().is_some()
    })
}

#[test]
fn a_layer_made_small_and_large_again_is_as_sharp_as_it_was() {
    let mut window = with_fine_square("layers-original");
    let first = layer_pixels(&mut window);
    assert_eq!(
        (lie(&mut window), has_original(&mut window)),
        ((100., 0.), false)
    );
    set_number(&mut window, "move.scale", 20.);
    window.click("Apply");
    assert_eq!(own(&mut window, 130, 150), [0; 4], "20 pixels are left");
    assert_eq!(own(&mut window, 150, 150)[3], 255);
    assert_eq!(
        (lie(&mut window), has_original(&mut window)),
        ((20., 0.), true)
    );

    // Only looked at: no step.
    window.click("Apply");
    assert_eq!(labels(&mut window), ["New layer", "Move"]);

    // The other slider leaves the scale alone, and so does the hand.
    set_number(&mut window, "move.angle", 90.);
    window.click("Apply");
    window.keys("right enter");
    assert_eq!(lie(&mut window), (20., 90.));
    window.keys("left enter");

    // Reset is not done before Apply, and Escape takes it back.
    window.click("Reset");
    assert_eq!(
        (lie(&mut window), labels(&mut window).len()),
        ((100., 0.), 5)
    );
    window.keys("escape");
    assert_eq!(lie(&mut window), (20., 90.));
    window.click("Reset");
    window.click("Apply");
    assert!(layer_pixels(&mut window) == first, "not a pixel is lost");
    assert!(!has_original(&mut window), "its own pixels are enough");

    // Every state of the history has its scale and its angle.
    window.command("z");
    assert_eq!(lie(&mut window), (20., 90.));
    for _ in 0..3 {
        window.command("z");
    }
    assert_eq!(lie(&mut window), (20., 0.));
    window.command("z");
    assert_eq!(lie(&mut window), (100., 0.));
    assert!(layer_pixels(&mut window) == first);
    window.command("shift-z");
    assert_eq!(lie(&mut window), (20., 0.));
}

#[test]
fn what_goes_over_the_edge_comes_back() {
    let mut window = with_fine_square("layers-edge");
    let first = layer_pixels(&mut window);
    let (a, b) = window.read(|this| (this.place((150., 150.)), this.place((10., 150.))));
    window.drag(&[a, b], Modifiers::none());
    window.keys("enter");
    assert!(has_original(&mut window));
    assert_eq!(own(&mut window, 0, 150)[3], 255);
    assert_eq!(own(&mut window, 80, 150)[3], 0);
    // Further, until nothing is seen of it.
    for _ in 0..9 {
        window.keys("shift-left");
    }
    window.keys("enter");
    assert!(
        layer_pixels(&mut window)
            .pixels()
            .all(|pixel| pixel.0[3] == 0)
    );
    let back = window.read(|this| {
        let layer = this.document().unwrap().stack().layer();
        150. - layer.original().unwrap().centre.0
    });
    window.update(|this, window, cx| {
        this.lift_content(window, cx);
        this.move_lifted((back, 0.));
    });
    window.keys("enter");
    assert!(layer_pixels(&mut window) == first);
}

#[test]
fn a_large_picture_pasted_and_made_to_fit_stays_whole() {
    let files = [("a.png", 600, 400), ("b.png", 900, 800)];
    let mut window = Window::with("layers-large", &files);
    window.keys("pagedown");
    window.command("c");
    window.keys("pageup");
    window.command("v");
    window.keys("enter");
    assert_eq!(names(&mut window), ["Background", "Pasted"]);
    assert_eq!(lie(&mut window), (100., 0.));
    set_number(&mut window, "move.scale", 40.);
    window.click("Apply");
    let (left, right) = (own(&mut window, 125, 200), own(&mut window, 475, 200));
    assert!(
        left[0] < 20 && left[3] == 255,
        "its left edge is there: {left:?}"
    );
    assert_eq!(right[3], 255);
}

#[test]
fn painting_ends_the_original_and_turning_the_picture_does_not() {
    let mut window = with_fine_square("layers-original-ends");
    set_number(&mut window, "move.scale", 50.);
    window.click("Apply");
    for cmd in [Cmd::FlipHorizontal, Cmd::RotateLeft, Cmd::FlipVertical] {
        window.run(cmd);
        assert!(has_original(&mut window), "{cmd:?}");
    }
    assert_eq!(lie(&mut window), (50., -90.));
    for _ in 0..3 {
        window.command("z");
    }

    window.keys("b");
    let at = window.read(|this| this.place((150., 150.)));
    window.drag(&[at, at], Modifiers::none());
    assert!(!has_original(&mut window));
    window.keys("v");
    assert_eq!(lie(&mut window), (100., 0.), "these pixels are new");
    window.command("z");
    assert_eq!(lie(&mut window), (50., 0.));

    // A copy has it as well; a merged layer is drawn anew.
    window.click("DuplicateLayer");
    assert_eq!(lie(&mut window), (50., 0.));
    window.click("MergeDown");
    assert!(!has_original(&mut window));
    window.command("z");

    // A selected part is moved for itself, and the frame alone as well.
    window.click("move.what.1");
    assert_eq!(lie(&mut window), (100., 0.));
    window.click("move.what.0");
    assert_eq!(lie(&mut window), (50., 0.));
    window.update(|this, window, cx| {
        let mask = Mask::rectangle((600, 400), (130., 130., 150., 150.));
        this.select("Select", Some(mask), window, cx);
    });
    assert_eq!(lie(&mut window), (100., 0.));
    window.keys("right escape");
    assert!(has_original(&mut window), "put back as it was");
    window.keys("right enter");
    assert!(!has_original(&mut window));
    window.command("z");
    assert!(has_original(&mut window));
}

#[test]
fn layers_are_merged_one_by_one_or_all() {
    let mut window = with_square("layers-merge");
    add_square(&mut window, "Second", (300, 100));
    window.click("layer.2.eye");
    window.click("MergeDown");
    assert!(
        window
            .notice()
            .starts_with("One of the layers to merge is hidden")
    );
    window.click("layer.2.eye");
    window.click("MergeDown");
    assert_eq!(names(&mut window), ["Background", "Square"]);
    assert_eq!(own(&mut window, 350, 150), RED);
    window.run(Cmd::MergeAll);
    assert_eq!(names(&mut window), ["Background"]);
    assert_eq!(pixel(&mut window, 350, 150), RED);
    window.command("z");
    window.command("z");
    assert_eq!(names(&mut window).len(), 3);
}

/// Press a row of the list with these keys held.
fn press(window: &mut Window, row: &'static str, button: MouseButton, keys: Modifiers) {
    let at = window.place(row).center();
    window.cx.simulate_mouse_down(at, button, keys);
    window.cx.simulate_mouse_up(at, button, keys);
    window.settle();
}

/// Add a row to the chosen ones, or take it out.
fn toggle(window: &mut Window, row: &'static str) {
    let keys = window.cx.update(|_, cx| Modifiers::secondary_key(cx));
    press(window, row, MouseButton::Left, keys);
}

fn chosen(window: &mut Window) -> Vec<usize> {
    window.read(Workbench::chosen_layers)
}

/// The background and four squares in a row, "One" to "Four".
fn four_squares(name: &str) -> Window {
    let mut window = editor(name);
    for (index, name) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
        add_square(&mut window, name, (index as i64 * 120, 100));
    }
    window
}

#[test]
fn rows_are_chosen_together_with_the_usual_keys() {
    let mut window = four_squares("layers-choose");
    assert_eq!(chosen(&mut window), [4]);
    assert!(!window.is_drawn("layers-chosen"));
    toggle(&mut window, "layer.1");
    toggle(&mut window, "layer.3");
    assert_eq!(chosen(&mut window), [1, 3, 4]);
    assert_eq!(list(&mut window).1, 4, "the tools stay on their layer");
    assert!(window.is_drawn("layers-chosen"));

    // Taken out again; without the active one the nearest takes its part.
    toggle(&mut window, "layer.1");
    assert_eq!(chosen(&mut window), [3, 4]);
    toggle(&mut window, "layer.1");
    toggle(&mut window, "layer.4");
    assert_eq!((chosen(&mut window), list(&mut window).1), (vec![1, 3], 3));
    toggle(&mut window, "layer.3");
    toggle(&mut window, "layer.1");
    assert_eq!(chosen(&mut window), [1], "one always stays");

    let shift = Modifiers::shift();
    press(&mut window, "layer.4", MouseButton::Left, shift);
    assert_eq!(
        (chosen(&mut window), list(&mut window).1),
        (vec![1, 2, 3, 4], 1)
    );
    press(&mut window, "layer.0", MouseButton::Left, shift);
    assert_eq!(chosen(&mut window), [0, 1]);

    // The menu is for all of them, or for the row it was opened on.
    press(
        &mut window,
        "layer.0",
        MouseButton::Right,
        Modifiers::none(),
    );
    assert_eq!((chosen(&mut window), list(&mut window).1), (vec![0, 1], 0));
    press(
        &mut window,
        "layer.3",
        MouseButton::Right,
        Modifiers::none(),
    );
    assert_eq!(chosen(&mut window), [3]);
    toggle(&mut window, "layer.2");
    window.click("layer.2");
    assert_eq!(chosen(&mut window), [2], "a plain press chooses one");

    // Another layer, or a list nobody sees, and the choice is over.
    toggle(&mut window, "layer.3");
    window.click("NewLayer");
    assert_eq!(chosen(&mut window), [3]);
    toggle(&mut window, "layer.1");
    window.click("Layers");
    assert_eq!(chosen(&mut window), [3]);
    window.click("Layers");
    let steps = labels(&mut window);
    assert!(steps.iter().all(|step| *step == "New layer"), "{steps:?}");
}

#[test]
fn layers_chosen_anywhere_in_the_list_become_one() {
    let mut window = four_squares("layers-merge-chosen");
    let seen_before = pixel(&mut window, 130, 150);
    window.run(Cmd::MergeLayers);
    assert!(
        window
            .notice()
            .starts_with("Select the layers to merge first")
    );
    assert!(window.is_drawn("MergeDown") && !window.is_drawn("MergeLayers"));
    window.click("layer.1");
    toggle(&mut window, "layer.3");
    toggle(&mut window, "layer.4");
    window.click("layer.3.eye");
    window.click("MergeLayers");
    assert!(
        window
            .notice()
            .starts_with("One of the layers to merge is hidden")
    );
    window.click("layer.3.eye");
    window.click("MergeLayers");
    assert_eq!(
        list(&mut window),
        (vec!["Background".into(), "Two".into(), "One".into()], 2)
    );
    assert_eq!(chosen(&mut window), [2]);
    for (x, colour) in [(50, RED), (170, [0; 4]), (290, RED), (410, RED)] {
        assert_eq!(own(&mut window, x, 150), colour);
    }
    assert_eq!(pixel(&mut window, 130, 150), seen_before);
    assert_eq!(labels(&mut window).last(), Some(&"Merge selected layers"));

    // Undo brings back the layers, and which of them were chosen.
    window.command("z");
    assert_eq!(
        names(&mut window),
        ["Background", "One", "Two", "Three", "Four"]
    );
    assert_eq!(
        (chosen(&mut window), list(&mut window).1),
        (vec![1, 3, 4], 1)
    );
    window.command("shift-z");
    assert_eq!(names(&mut window), ["Background", "Two", "One"]);

    // With the background among them the rest stays in sight; the key of Merge
    // down does the same.
    window.click("layer.2");
    toggle(&mut window, "layer.0");
    window.command("shift-e");
    assert_eq!(
        list(&mut window),
        (vec!["Background".into(), "Two".into()], 0)
    );
    assert_eq!(own(&mut window, 50, 150), RED);
    assert_eq!(pixel(&mut window, 170, 150), RED);
    window.command("z");
    window.command("z");
    assert_eq!(names(&mut window).len(), 5);
}

#[test]
fn every_chosen_layer_is_deleted_but_never_all() {
    let mut window = four_squares("layers-delete-chosen");
    toggle(&mut window, "layer.2");
    window.click("DeleteLayer");
    assert_eq!(
        list(&mut window),
        (vec!["Background".into(), "One".into(), "Three".into()], 1)
    );
    assert_eq!(labels(&mut window).last(), Some(&"Delete layers"));
    window.command("z");
    assert_eq!(chosen(&mut window), [2, 4]);
    assert_eq!(pixel(&mut window, 410, 150), RED);
    window.click("layer.0");
    press(
        &mut window,
        "layer.4",
        MouseButton::Left,
        Modifiers::shift(),
    );
    window.click("DeleteLayer");
    assert_eq!(names(&mut window).len(), 5, "one has to stay");
}

#[test]
fn a_press_after_pasting_chooses_the_row_that_was_pressed() {
    let mut window = four_squares("layers-press-lifted");
    window.click("layer.1");
    window.run(Cmd::SelectAll);
    window.command("c");
    window.command("v");
    window.click("layer.2");
    let (names, active) = list(&mut window);
    assert_eq!(names.len(), 6, "what was pasted became a layer");
    assert_eq!(names[active], "Two");
}

#[test]
fn a_frame_around_the_picture_is_a_layer_on_top() {
    let mut window = with_square("layers-frame");
    window.run(Cmd::Tool(ToolId::Overlay));
    let frame = |window: &mut Window, place| {
        window.update(|this, window, cx| {
            this.set_value("mark.text", Value::On(true), window, cx);
            this.set_value("frame.width", Value::Number(10.), window, cx);
            this.set_value("frame.place", Value::Index(place), window, cx);
        });
        window.click("Apply");
    };
    frame(&mut window, 0);
    assert_eq!(window.size(), (620, 420));
    assert_eq!(names(&mut window), ["Background", "Square", "Frame"]);
    let ink = window.read(|this| this.foreground.0);
    assert_eq!(pixel(&mut window, 3, 3), ink);
    assert_eq!(pixel(&mut window, 115, 115), RED);
    assert_eq!(own(&mut window, 115, 115), [0; 4]);
    window.command("z");
    assert_eq!(window.size(), (600, 400));
    frame(&mut window, 1);
    assert_eq!(window.size(), (600, 400));
    assert_eq!(names(&mut window).len(), 3);
    assert_eq!(pixel(&mut window, 3, 3), ink);
}

#[test]
fn work_going_on_keeps_the_layers_as_they_are() {
    let mut window = with_square("layers-busy");
    window.update(|this, window, cx| {
        this.begin_work("Opening".into(), None, cx);
        this.choose_layer(0, window, cx);
        this.delete_layers(window, cx);
        this.set_value("layer.opacity", Value::Number(10.), window, cx);
        this.set_value("layer.blend", Value::Index(3), window, cx);
    });
    assert_eq!(window.notice(), "Wait for the work in the status bar first");
    assert_eq!(list(&mut window).1, 1);
    assert_eq!(look(&mut window), Look::named("Square"));
}

#[test]
fn a_psd_keeps_the_layers_and_other_formats_say_they_do_not() {
    let mut window = with_square("layers-save");
    window.command("s");
    assert!(window.read(|this| this.drops_layers()) == Some("PNG"));
    window.type_into("save.name", "flat");
    window.click("Save");
    assert!(window.notice().contains("The layers are not in it"));
    assert!(!window.read(Workbench::is_changed));
    let flat = decode::open(&window.folder.0.join("flat.png")).unwrap();
    assert_eq!(flat.frames[0].pixels.get_pixel(150, 150).0, RED);

    window.command("s");
    window.update(|this, window, cx| {
        this.set_value("save.format", Value::Index(9), window, cx);
    });
    assert_eq!(window.read(|this| this.drops_layers()), None);
    window.type_into("save.name", "layered");
    window.click("Save");
    let path = window.folder.0.join("layered.psd");
    assert_eq!(window.notice(), "Saved layered.psd");
    window.open(path.clone());
    assert_eq!(names(&mut window), ["Background", "Square"]);
    assert_eq!(pixel(&mut window, 150, 150), RED);
    assert!(!window.read(Workbench::is_changed));

    // A file that holds more than is shown here asks before it is replaced.
    window.update(|this, _, _| {
        if let Shown::Picture(document) = &mut this.shown {
            document.picture.simplified = true;
        }
    });
    window.click("layer.1.eye");
    window.command("s");
    window.click("Save");
    let asked = window.read(|this| this.dialog_error.clone()).unwrap();
    assert!(asked.contains("would be lost"), "{asked}");
    window.click("Save");
    assert!(window.read(|this| this.dialog.is_none()));
    let saved = decode::open(&path).unwrap();
    assert!(!saved.layers.unwrap().layers()[1].look.visible);
}

#[test]
fn lifted_pixels_are_drawn_among_the_layers_until_they_settle() {
    let mut window = with_square("layers-lifted");
    add_square(&mut window, "Cover", (200, 100));
    window.click("layer.1");
    window.keys("v");
    window.keys("shift-right");
    window.pass(Duration::from_millis(20));
    assert!(window.read(|this| this.raised.is_some()));
    window.keys("escape");
    assert!(window.read(|this| this.raised.is_none() && this.lifted.is_none()));
    assert_eq!(pixel(&mut window, 110, 110), RED);
    window.update(|_, window, _| window.resize(size(px(900.), px(700.))));
    assert_eq!(labels(&mut window), ["New layer", "New layer"]);
}

#[test]
fn a_step_of_one_page_goes_back_on_that_page() {
    let mut window = editor("layers-pages");
    window.update(|this, window, cx| {
        let Shown::Picture(document) = &mut this.shown else {
            panic!("a picture is open");
        };
        let page = document.frames[0].clone();
        document.frames.push(page);
        document.frame = 1;
        this.replace_pixels(
            "Test",
            RgbaImage::from_pixel(600, 400, Rgba(RED)),
            window,
            cx,
        );
        let document = this.document_mut().unwrap();
        document.frame = 0;
        let last = document.history.labels().last();
        assert_eq!(last, Some("Test"));
        this.undo_or_redo(true, window, cx);
        let pages = &this.document().unwrap().frames;
        assert!(pages[1].flat() == pages[0].flat());
    });
}

#[test]
fn the_line_between_tool_and_layers_is_dragged() {
    let mut window = editor("side-divider");
    assert!(!window.is_drawn("panel-divider"), "one part has no line");
    window.keys("b");
    let before = window.place("layers-panel").size.height;
    let line = window.place("panel-divider").center();
    let to = |by: f32| point(line.x, line.y + px(by));
    window.drag(&[line, to(-40.), to(-100.)], Modifiers::none());
    let higher = window.place("layers-panel").size.height;
    assert!((f32::from(higher - before) - 100.).abs() < 2., "{higher:?}");
    let kept = Settings::load(&window.folder.0.join("settings.json"));
    assert!(kept.layers_share > 0.5);

    let line = window.place("panel-divider").center();
    let far = point(line.x, px(5000.));
    window.drag(&[line, far], Modifiers::none());
    let (tool, layers) = (window.place("sub-panel"), window.place("layers-panel"));
    assert!(layers.size.height >= px(130.), "never dragged away");
    assert!(
        window.is_drawn("NewLayer") && window.is_drawn("layer.opacity"),
        "what does not fit scrolls"
    );
    let line = window.place("panel-divider").center();
    let far = point(line.x, px(0.));
    window.drag(&[line, far], Modifiers::none());
    let least = window.place("sub-panel").size.height;
    assert!(least >= px(95.) && least < tool.size.height);
    let line = window.place("panel-divider").center();
    window.double_click(line);
    assert_eq!(window.place("layers-panel").size.height, before);
}

#[test]
fn the_left_panel_is_made_wider_and_narrower() {
    let mut window = editor("side-edge");
    window.keys("b");
    let (panel, canvas) = (window.place("sub-panel"), window.place("canvas"));
    let edge = window.place("panel-edge").center();
    let to = |by: f32| point(edge.x + px(by), edge.y);
    window.drag(&[edge, to(50.), to(120.)], Modifiers::none());
    let wide = window.place("sub-panel").size.width;
    assert!((f32::from(wide - panel.size.width) - 120.).abs() < 2.);
    assert_eq!(window.place("layers-panel").size.width, wide);
    assert!(window.place("canvas").size.width < canvas.size.width);
    let edge = window.place("panel-edge").center();
    window.drag(&[edge, point(px(0.), edge.y)], Modifiers::none());
    assert_eq!(window.place("sub-panel").size.width, px(220.));
    let edge = window.place("panel-edge").center();
    window.double_click(edge);
    assert_eq!(window.place("sub-panel").size, panel.size);

    // Info in the viewer has the same edge, and no layers under it.
    window.click("Editor");
    assert!(!window.is_drawn("panel-edge"));
    window.run(Cmd::Info);
    assert!(window.is_drawn("panel-edge") && !window.is_drawn("panel-divider"));
    let edge = window.place("panel-edge").center();
    window.drag(&[edge, point(edge.x + px(60.), edge.y)], Modifiers::none());
    let kept = Settings::load(&window.folder.0.join("settings.json"));
    assert!((kept.panel_width - 314.).abs() < 2., "{}", kept.panel_width);
}

#[test]
fn words_of_a_choice_stand_side_by_side_while_they_fit() {
    let mut window = editor("side-choice");
    window.run(Cmd::Tool(ToolId::Cutout));
    assert!(!window.is_drawn("cutout.result.0"), "a menu");
    window.update(|this, _, _| this.settings.panel_width = 400.);
    assert!(window.is_drawn("cutout.result.3"));
    window.update(|this, _, _| this.settings.panel_width = 220.);
    assert!(window.is_drawn("cutout.model.0") && !window.is_drawn("cutout.result.0"));
}
