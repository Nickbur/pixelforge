//! The window off screen: GPUI's test platform opens the real one, the tests
//! press its keys and buttons where they are drawn and read what it shows.
//! The system's file dialogs have no window to act on here and are never
//! opened.

use super::command::{Cmd, Run, bindings};
use super::crop::CropFrame;
use super::dialogs::{Dialog, Then};
use super::tools::{GROUPS, REPLACE_HUE, ToolId};
use super::values::Value;
use super::viewport::Fit;
use super::{Drag, Shown, Task, Workbench, menus, theme, wheel};
use crate::engine::job::Job;
use crate::engine::mask::Mask;
use crate::picture::Kind;
use crate::settings::{Appearance, OpenZoom, Settings, Wheel};
use crate::testing::Folder;
use gpui_kit::base::Root;
use gpui_kit::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PinchEvent, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, point, px, size,
};
use std::path::PathBuf;
use std::time::Duration;

pub(super) struct Window {
    pub workbench: Entity<Workbench>,
    pub cx: VisualTestContext,
    _app: TestAppContext,
    pub folder: Folder,
}

impl Window {
    /// An empty window with its own settings file.
    pub fn new(name: &str, settings: Settings) -> Window {
        let folder = Folder::new(&format!("window-{name}"));
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            cx.bind_keys(bindings(cx));
            menus::install(cx, false);
            theme::apply(cx, Appearance::Dark);
        });
        let settings_path = folder.0.join("settings.json");
        let built = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = built.clone();
        let handle = app.add_window(move |window, cx| {
            let workbench = cx.new(|cx| Workbench::new(window, cx, settings, settings_path, true));
            *slot.borrow_mut() = Some(workbench.clone());
            Root::new(workbench, window, cx)
        });
        let cx = VisualTestContext::from_window(*handle, &app);
        cx.simulate_resize(size(px(1280.), px(898.)));
        let workbench = built.borrow_mut().take().unwrap();
        let mut window = Window {
            workbench,
            cx,
            _app: app,
            folder,
        };
        window.settle();
        window
    }

    /// A window showing the first of `files`, each with its size.
    pub fn with(name: &str, files: &[(&str, u32, u32)]) -> Window {
        let mut window = Window::new(name, Settings::default());
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|(name, width, height)| window.folder.picture(name, *width, *height))
            .collect();
        window.open(paths[0].clone());
        window
    }

    pub fn settle(&mut self) {
        self.cx.run_until_parked();
        self.workbench.update(&mut self.cx, |_, cx| cx.notify());
        self.cx.run_until_parked();
    }

    pub fn open(&mut self, path: PathBuf) {
        self.update(|this, window, cx| this.open(path, window, cx));
    }

    pub fn read<R>(&mut self, read: impl FnOnce(&Workbench) -> R) -> R {
        self.workbench.read_with(&self.cx, |this, _| read(this))
    }

    pub fn update<R>(
        &mut self,
        update: impl FnOnce(
            &mut Workbench,
            &mut gpui_kit::Window,
            &mut gpui_kit::Context<Workbench>,
        ) -> R,
    ) -> R {
        let result = self.workbench.update_in(&mut self.cx, update);
        self.settle();
        result
    }

    pub fn run(&mut self, cmd: Cmd) {
        self.cx.dispatch_action(Run(cmd));
        self.settle();
    }

    pub fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// Ctrl on Windows, Cmd on macOS.
    pub fn command(&mut self, key: &str) {
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        self.keys(&format!("{modifier}-{key}"));
    }

    pub fn place(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    pub fn is_drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    pub fn click(&mut self, selector: &'static str) {
        let at = self.place(selector).center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    /// A place inside an element, from 0 to 1 across and down.
    pub fn inside(&mut self, selector: &'static str, x: f32, y: f32) -> Point<Pixels> {
        let area = self.place(selector);
        point(
            area.left() + area.size.width * x,
            area.top() + area.size.height * y,
        )
    }

    /// Press at the first place, go through the others with the button held,
    /// and let go at the last.
    pub fn drag(&mut self, places: &[Point<Pixels>], modifiers: Modifiers) {
        self.cx
            .simulate_mouse_down(places[0], MouseButton::Left, modifiers);
        for place in &places[1..] {
            self.cx.simulate_event(MouseMoveEvent {
                position: *place,
                pressed_button: Some(MouseButton::Left),
                modifiers,
            });
        }
        self.cx
            .simulate_mouse_up(places[places.len() - 1], MouseButton::Left, modifiers);
        self.settle();
    }

    /// The same with the right button.
    pub fn drag_right(&mut self, places: &[Point<Pixels>], modifiers: Modifiers) {
        self.cx
            .simulate_mouse_down(places[0], MouseButton::Right, modifiers);
        for place in &places[1..] {
            self.cx.simulate_event(MouseMoveEvent {
                position: *place,
                pressed_button: Some(MouseButton::Right),
                modifiers,
            });
        }
        self.cx
            .simulate_mouse_up(places[places.len() - 1], MouseButton::Right, modifiers);
        self.settle();
    }

    pub fn double_click(&mut self, at: Point<Pixels>) {
        for click_count in [1, 2] {
            self.cx.simulate_event(MouseDownEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count,
            });
        }
        self.settle();
    }

    /// The whole left panel is the tool's, so nothing of it has to be scrolled.
    pub fn without_layers(&mut self) {
        self.update(|this, _, _| this.settings.layers = false);
    }

    pub fn hover(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.settle();
    }

    /// What the pointer looks like over a place: an arrow when nobody says.
    pub fn pointer(&mut self, selector: &'static str) -> String {
        let at = self.place(selector).center();
        self.hover(at);
        let state = self.cx.read(gpui_kit::App::debug_state);
        state["windows"][0]["cursor_style"]
            .as_str()
            .unwrap_or("Arrow")
            .to_string()
    }

    pub fn scroll(&mut self, delta: ScrollDelta) {
        let position = self.place("canvas").center();
        self.cx.simulate_event(ScrollEvent {
            position,
            delta,
            ..Default::default()
        });
        self.settle();
    }

    /// Turn the mouse wheel by whole notches, up above zero.
    pub fn spin(&mut self, notches: f32, modifiers: Modifiers) {
        let position = self.place("canvas").center();
        // Windows tells a fast spin in one event, macOS sends one for a notch.
        let events = if cfg!(windows) {
            1.
        } else {
            notches.abs().ceil()
        };
        let lines = notches / events / wheel::in_notches(1.);
        for _ in 0..events as u32 {
            self.cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Lines(point(0., lines)),
                modifiers,
                ..Default::default()
            });
        }
        self.settle();
    }

    pub fn pass(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.settle();
    }

    pub fn name(&mut self) -> String {
        self.read(|this| {
            this.document()
                .map(|d| d.picture.name())
                .unwrap_or_default()
        })
    }

    pub fn size(&mut self) -> (u32, u32) {
        self.read(|this| this.picture_size().unwrap_or_default())
    }

    pub fn notice(&mut self) -> String {
        self.read(|this| this.notice.clone().unwrap_or_default().to_string())
    }

    /// Replace the text of a field by typing.
    pub fn type_into(&mut self, selector: &'static str, text: &str) {
        self.click(selector);
        self.command("a");
        self.cx.simulate_input(text);
        self.settle();
    }
}

#[test]
fn an_empty_window_waits_for_a_picture() {
    let mut window = Window::new("empty", Settings::default());
    assert!(window.is_drawn("Open..."));
    window.run(Cmd::RotateLeft);
    window.command("s");
    window.keys("right");
    window.run(Cmd::Info);
    assert!(window.read(|this| matches!(this.shown, Shown::Nothing) && this.dialog.is_none()));
    assert!(!window.is_drawn("sub-panel"), "there is nothing to tell");
}

#[test]
fn a_dim_button_says_why() {
    let why = |window: &mut Window, cmd| window.read(|this| this.why_dim(cmd));
    let mut window = Window::new("dim-empty", Settings::default());
    for cmd in [Cmd::RotateLeft, Cmd::Next, Cmd::Slideshow, Cmd::NewLayer] {
        assert_eq!(
            why(&mut window, cmd),
            Some("Open a picture first"),
            "{cmd:?}"
        );
    }
    assert_eq!(why(&mut window, Cmd::Open), None);

    let mut window = Window::with("dim-alone", &[("a.png", 60, 40)]);
    assert_eq!(why(&mut window, Cmd::RotateLeft), None);
    assert_eq!(
        why(&mut window, Cmd::Next),
        Some("No other pictures in this folder")
    );
    for (cmd, reason) in [
        (Cmd::LayerUp, "The layer is at the top already"),
        (Cmd::LayerDown, "There is no layer under this one"),
        (Cmd::MergeAll, "There is one layer only"),
        (Cmd::DeleteLayer, "A picture keeps one layer at least"),
    ] {
        assert_eq!(why(&mut window, cmd), Some(reason), "{cmd:?}");
    }
    assert!(
        why(&mut window, Cmd::MergeLayers)
            .unwrap()
            .starts_with("Select the layers")
    );
    assert_eq!(why(&mut window, Cmd::NewLayer), None);
}

#[test]
fn the_pointer_is_a_hand_over_what_can_be_pressed() {
    const HAND: &str = "PointingHand";
    let mut window = Window::new("hand-empty", Settings::default());
    assert_eq!(window.pointer("Open..."), HAND);
    assert_eq!(window.pointer("RotateLeft"), "Arrow", "nothing to turn yet");

    let mut window = Window::with("hand", &[("a.png", 600, 400)]);
    assert_eq!(window.pointer("canvas"), "Crosshair");
    assert_eq!(window.pointer("Undo"), "Arrow", "there is nothing to undo");
    assert_eq!(window.pointer("undo-steps"), "Arrow");
    assert_eq!(window.pointer("Next"), "Arrow", "the only picture");
    window.click("RotateLeft");
    for place in ["Undo", "undo-steps", "Editor", "Info"] {
        assert_eq!(window.pointer(place), HAND, "{place}");
    }
    window.click("undo-steps");
    assert_eq!(window.pointer("step.0"), HAND);
    window.keys("escape");

    window.command("e");
    window.keys("v");
    for place in ["fold", "wells", "layer.0", "layer.0.eye", "move.what.1"] {
        assert_eq!(window.pointer(place), HAND, "{place}");
    }
    assert_eq!(window.pointer("panel-edge"), "ResizeLeftRight");
    window.click("wells");
    assert_eq!(window.pointer("swatch.1"), HAND);

    window.command(",");
    for place in ["settings-page.1", "settings.theme.1", "Done"] {
        assert_eq!(window.pointer(place), HAND, "{place}");
    }
}

#[test]
fn keys_and_buttons_turn_the_folder_s_pictures() {
    let mut window = Window::with(
        "folder",
        &[("p1.png", 30, 20), ("p2.png", 30, 20), ("p10.png", 30, 20)],
    );
    assert_eq!(window.name(), "p1.png");
    window.keys("right");
    assert_eq!(window.name(), "p2.png");
    window.keys("pagedown");
    assert_eq!(window.name(), "p10.png");
    window.click("Next");
    assert_eq!(window.name(), "p1.png", "around the end");
    window.keys("left");
    assert_eq!(window.name(), "p10.png");
    window.keys("home");
    assert_eq!(window.name(), "p1.png");
    window.keys("end");
    assert_eq!(window.name(), "p10.png");
    assert_eq!(window.read(|this| this.siblings.place()), (3, 3));
}

#[test]
fn the_arrows_turn_a_picture_wider_than_the_window_too() {
    let mut window = Window::with("arrows", &[("wide.png", 5000, 400), ("z.png", 9, 9)]);
    window.command("1");
    assert_eq!(window.read(|this| this.viewport.zoom()), 1.);
    let before = window.read(|this| this.viewport.origin());
    window.keys("shift-right down up");
    assert_eq!(window.name(), "wide.png");
    assert!(window.read(|this| this.viewport.origin()).0 < before.0);
    window.keys("right");
    assert_eq!(window.name(), "z.png");
    window.keys("left");
    assert_eq!(window.name(), "wide.png");
}

#[test]
fn the_wheel_turns_the_folder_s_pictures() {
    let files = ["p1.png", "p2.png", "p3.png", "p4.png", "p5.png"].map(|name| (name, 30, 20));
    let mut window = Window::with("wheel", &files);
    let zoom = window.read(|this| this.viewport.zoom());
    window.spin(-1., Modifiers::none());
    assert_eq!(window.name(), "p2.png");
    window.spin(1., Modifiers::none());
    assert_eq!(window.name(), "p1.png");
    window.spin(-3., Modifiers::none());
    assert_eq!(window.name(), "p4.png", "none of a fast spin is lost");
    window.spin(1., Modifiers::control());
    assert_eq!(window.name(), "p4.png");
    assert!(window.read(|this| this.viewport.zoom()) > zoom);
    window.scroll(ScrollDelta::Lines(point(2., 0.)));
    assert_eq!(window.name(), "p4.png", "a wheel pushed to the side");

    // With a button of the mouse held the picture stays in the hand.
    let at = window.place("canvas").center();
    window
        .cx
        .simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
    window.spin(-1., Modifiers::none());
    assert_eq!(window.name(), "p4.png");
    window
        .cx
        .simulate_mouse_up(at, MouseButton::Middle, Modifiers::none());
    window.run(Cmd::RotateLeft);
    window.spin(-2., Modifiers::none());
    assert!(window.read(|this| this.dialog.is_some()), "asked once");
    assert_eq!(window.name(), "p4.png");
}

#[test]
fn a_picture_that_is_none_holds_nobody_up() {
    let mut window = Window::with("wheel-broken", &[("a.png", 30, 20), ("c.png", 30, 20)]);
    std::fs::write(window.folder.0.join("b.png"), "no picture").unwrap();
    let first = window.folder.0.join("a.png");
    window.open(first);
    window.spin(-1., Modifiers::none());
    assert!(window.read(|this| matches!(this.shown, Shown::Failed(_))));
    window.spin(1., Modifiers::control());
    window.spin(-1., Modifiers::none());
    assert_eq!(window.name(), "c.png");
    window.keys("left left");
    assert_eq!(window.name(), "a.png");
}

#[test]
fn the_wheel_and_the_arrows_stay_with_two_compared_pictures() {
    let files = [("a.png", 4000, 3000), ("b.png", 4000, 3000)];
    let mut window = Window::with("wheel-compare", &files);
    let other = window.folder.0.join("b.png");
    window.update(|this, window, cx| this.start_compare(other, window, cx));
    window.command("1");
    let before = window.read(|this| this.viewport.origin());
    window.keys("right");
    assert!(window.read(|this| this.viewport.origin()).0 < before.0);
    window.spin(1., Modifiers::none());
    assert!(window.read(|this| this.viewport.zoom()) > 1.);
    assert!(window.read(|this| this.compare.is_some()));
}

#[test]
fn turns_and_mirrors_can_be_undone() {
    let mut window = Window::with("edits", &[("a.png", 30, 20)]);
    window.click("RotateLeft");
    assert_eq!(window.size(), (20, 30));
    assert!(window.read(Workbench::is_changed));
    window.command("shift-h");
    window.run(Cmd::RotateHalf);
    window.run(Cmd::FlipVertical);
    window.run(Cmd::RotateRight);
    assert_eq!(window.size(), (30, 20));
    for _ in 0..5 {
        window.command("z");
    }
    assert!(!window.read(Workbench::is_changed));
    assert_eq!(window.size(), (30, 20));
    window.command("shift-z");
    assert_eq!(window.size(), (20, 30));
    window.run(Cmd::Info);
    assert!(window.is_drawn("sub-panel"));
}

#[test]
fn the_lists_of_steps_go_back_and_forth_in_one_go() {
    let mut window = Window::with("steps", &[("a.png", 30, 20)]);
    window.click("undo-steps");
    assert!(!window.is_drawn("steps"), "there is nothing to undo yet");
    let why = |window: &mut Window, cmd: Cmd| window.read(|this| this.why_dim(cmd));
    assert_eq!(why(&mut window, Cmd::Undo), Some("Nothing to undo yet"));
    assert_eq!(why(&mut window, Cmd::Redo), Some("Nothing to redo"));
    window.click("RotateLeft");
    window.click("FlipHorizontal");
    for _ in 0..28 {
        window.click("FlipVertical");
    }
    window.click("RotateLeft");
    window.click("undo-steps");
    let (arrow, list) = (window.place("undo-steps"), window.place("steps"));
    assert!(
        list.top() >= arrow.bottom() && list.size.height < px(420.),
        "it scrolls"
    );
    assert!(window.is_drawn("step.30"), "all of it is there");

    // The rows down to the pointer are the ones that go.
    let third = window.place("step.2").center();
    window.hover(third);
    assert_eq!(window.read(|this| this.steps.as_ref().unwrap().wanted), 3);
    window.click("step.2");
    assert!(!window.is_drawn("steps"));
    let count = |window: &mut Window| labels(window).len();
    assert_eq!((count(&mut window), window.size()), (28, (20, 30)));

    window.click("redo-steps");
    assert!(window.is_drawn("step.2") && !window.is_drawn("step.3"));
    window.click("step.2");
    assert_eq!((count(&mut window), window.size()), (31, (30, 20)));
    window.click("undo-steps");
    let position = window.place("steps").center();
    window.cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., -200.)),
        ..Default::default()
    });
    window.settle();
    assert!(window.place("step.30").bottom() <= window.place("steps").bottom());
    window.click("step.30");
    assert!(!window.read(Workbench::is_changed), "back at the file");
    assert_eq!(window.size(), (30, 20));

    // A press beside the list, the arrow itself and Escape close it.
    window.click("redo-steps");
    window.click("redo-steps");
    assert!(!window.is_drawn("steps"));
    window.click("redo-steps");
    window.keys("escape");
    assert!(!window.is_drawn("steps"));
    window.click("redo-steps");
    window.command("shift-z");
    assert!(!window.is_drawn("steps") && count(&mut window) == 1);
}

#[test]
fn resting_on_a_step_shows_the_picture_there_and_leaving_brings_it_back() {
    let mut window = Window::with("steps-look", &[("a.png", 600, 400), ("b.png", 8, 8)]);
    let look = |window: &mut Window| {
        window.read(|this| {
            let document = this.document().unwrap();
            (document.stack().flat(), document.selection.clone())
        })
    };
    let file = look(&mut window);
    window.click("FlipHorizontal");
    let mirrored = look(&mut window);
    window.run(Cmd::NewLayer);
    window.run(Cmd::SelectAll);
    window.run(Cmd::RotateLeft);
    window.run(Cmd::Tool(ToolId::Crop));
    // What is no part of the history, but goes along with the picture.
    window.update(|this, window, cx| {
        this.viewport.zoom_to(3., (200., 100.));
        this.viewport.pan(-40., -25.);
        this.crop = Some(CropFrame {
            left: 10.,
            top: 20.,
            right: 90.,
            bottom: 70.,
        });
        this.choose_layer(0, window, cx);
    });
    let here = |window: &mut Window| {
        let seen = window.read(|this| {
            let layer = this.document().unwrap().stack().active();
            (this.viewport, this.crop, layer)
        });
        (look(window), seen, window.size(), labels(window))
    };
    let now = here(&mut window);

    window.click("undo-steps");
    // A slow machine needs more than one turn for the way.
    let arrive = |window: &mut Window| {
        let is_there = |this: &Workbench| {
            let steps = this.steps.as_ref().unwrap();
            steps.gone == steps.wanted
        };
        while !window.read(is_there) {
            window.pass(Duration::from_millis(2));
        }
    };
    let rest = |window: &mut Window, row: &'static str| {
        let at = window.place(row).center();
        window.hover(at);
        arrive(window);
    };
    rest(&mut window, "step.0");
    assert_eq!(window.size(), (600, 400), "the turn is taken back");
    rest(&mut window, "step.3");
    assert!(look(&mut window) == file, "nothing was done to it here");
    rest(&mut window, "step.2");
    assert!(look(&mut window) == mirrored);
    assert!(window.is_drawn("step.3"), "the list stays as it is");
    let beside = window.place("canvas").center();
    window.hover(beside);
    arrive(&mut window);
    assert_eq!(window.read(|this| this.steps.as_ref().unwrap().gone), 0);
    assert!(window.is_drawn("steps") && look(&mut window) == now.0);

    // However the list is left, all is as it was.
    rest(&mut window, "step.3");
    window.keys("escape");
    assert!(here(&mut window) == now);
    window.click("undo-steps");
    rest(&mut window, "step.3");
    window.cx.simulate_click(beside, Modifiers::none());
    window.settle();
    assert!(here(&mut window) == now);

    // A look at the file's own state is no reason to forget the changes.
    window.click("undo-steps");
    rest(&mut window, "step.3");
    assert!(!window.cx.simulate_close());
    assert_eq!(
        window.read(|this| this.dialog.clone()),
        Some(Dialog::Unsaved(Then::Close))
    );
    window.keys("escape");
    assert!(look(&mut window) == now.0);
    window.click("undo-steps");
    rest(&mut window, "step.3");
    let next = window.folder.0.join("b.png");
    window.open(next.clone());
    assert_eq!(
        window.read(|this| this.dialog.clone()),
        Some(Dialog::Unsaved(Then::Open(next)))
    );
    window.keys("escape");

    // A click stays where the look was, and the other list shows the way back.
    window.click("undo-steps");
    rest(&mut window, "step.2");
    window.click("step.2");
    assert!(look(&mut window) == mirrored);
    assert_eq!(labels(&mut window), ["Flip horizontally"]);
    window.click("redo-steps");
    rest(&mut window, "step.2");
    assert_eq!(window.size(), (400, 600));
    window.click("step.2");
    assert!(look(&mut window) == now.0 && labels(&mut window) == now.3);
}

#[test]
fn a_long_way_through_steps_on_the_disk_is_walked_in_turns() {
    let settings = Settings {
        undo_megabytes: 0,
        ..Settings::default()
    };
    let mut window = Window::new("steps-disk", settings);
    let path = window.folder.picture("a.png", 900, 700);
    window.open(path);
    for _ in 0..24 {
        window.command("shift-h");
    }
    let scratch = window.folder.0.join("scratch");
    let waiting = || std::fs::read_dir(&scratch).map_or(0, Iterator::count);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while waiting() < 23 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(waiting(), 23);
    let before = window.read(|this| this.document().unwrap().stack().flat());
    window.click("undo-steps");
    window.update(|this, window, cx| this.show_step(23, window, cx));
    for _ in 0..200 {
        window.pass(Duration::from_millis(2));
    }
    let gone = window.read(|this| this.steps.as_ref().unwrap().gone);
    assert_eq!(gone, 23);
    // An odd number of mirrors is left out: the picture is the other way round.
    assert!(window.read(|this| this.document().unwrap().stack().flat()) != before);
    window.keys("escape");
    assert!(window.read(|this| this.document().unwrap().stack().flat()) == before);
    assert_eq!(labels(&mut window).len(), 24);
}

#[test]
fn the_general_page_of_settings_has_updates_and_file_types() {
    let mut window = Window::with("settings-general", &[("a.png", 60, 40)]);
    window.run(Cmd::Settings);
    assert!(window.is_drawn("updates") && window.is_drawn("Check now"));
    window.click("settings.updates");
    assert!(window.read(|this| this.settings.updates));
    window.click("types.raw");
    assert!(window.read(|this| this.types) == [false, true, false, false]);
    window.click("types.raw");
    assert!(window.read(|this| this.types) == [false; 4]);

    // About, from the last page: the notices of this version are linked.
    window.click("settings-page.4");
    assert!(window.is_drawn("homepage") && window.is_drawn("NATIVE-NOTICES"));
}

#[test]
fn an_answer_about_updates_is_told_where_it_was_asked() {
    use super::updates::Updates;
    let mut window = Window::with("updates", &[("a.png", 60, 40)]);
    let wait = |window: &mut Window| {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let asks = |this: &Workbench| matches!(this.updates, Updates::Asking);
        while window.read(asks) && std::time::Instant::now() < deadline {
            window.pass(Duration::from_millis(10));
        }
    };
    let ask = |window: &mut Window, feed, quiet| {
        window.update(|this, _, cx| this.ask_for_update(feed, quiet, cx));
        wait(window);
    };
    // Switched off, nothing is asked.
    let feed = crate::update::test_feed("9.9.9", true);
    window.update(|this, _, cx| this.check_at_start(feed, cx));
    assert!(window.read(|this| matches!(this.updates, Updates::NotAsked)));

    ask(&mut window, crate::update::test_feed("9.9.9", true), true);
    assert!(window.notice().starts_with("Pixelforge 9.9.9 is out"));
    window.run(Cmd::Settings);
    // A build from source can't replace itself.
    assert!(window.is_drawn("Download page") && !window.is_drawn("Install and restart"));
    ask(&mut window, crate::update::test_feed("0.0.1", true), false);
    assert!(window.read(|this| matches!(this.updates, Updates::Latest)));

    let nowhere = || crate::update::test_feed("9.9.9", false);
    ask(&mut window, nowhere(), false);
    assert!(window.read(|this| matches!(this.updates, Updates::Failed(_))));
    ask(&mut window, nowhere(), true);
    assert!(
        window.read(|this| matches!(this.updates, Updates::NotAsked)),
        "at start only the log knows"
    );
}

#[test]
fn unsaved_changes_are_asked_about() {
    let mut window = Window::with("unsaved", &[("a.png", 30, 20), ("b.png", 8, 8)]);
    window.click("FlipHorizontal");
    window.click("Next");
    let next = window.folder.0.join("b.png");
    assert_eq!(
        window.read(|this| this.dialog.clone()),
        Some(Dialog::Unsaved(Then::Open(next)))
    );
    // The window's other commands wait for the answer.
    window.run(Cmd::RotateLeft);
    assert_eq!(window.size(), (30, 20));
    window.keys("escape");
    assert_eq!(window.name(), "a.png");
    assert!(!window.cx.simulate_close(), "closing asks too");
    assert_eq!(
        window.read(|this| this.dialog.clone()),
        Some(Dialog::Unsaved(Then::Close))
    );
    window.click("Save...");
    assert_eq!(window.read(|this| this.dialog.clone()), Some(Dialog::Save));
    window.click("Cancel");
    window.click("Next");
    window.click("Don't save");
    assert_eq!(window.name(), "b.png");
    assert!(window.cx.simulate_close());
}

#[test]
fn a_quit_from_the_system_is_asked_about_until_it_is_answered() {
    let mut window = Window::with("quit", &[("a.png", 30, 20)]);
    let may_quit =
        |window: &mut Window| window.update(|this, window, cx| this.may_close(window, cx));
    assert!(may_quit(&mut window), "nothing would be lost");
    window.click("FlipHorizontal");
    for _ in 0..2 {
        assert!(!may_quit(&mut window));
        assert_eq!(
            window.read(|this| this.dialog.clone()),
            Some(Dialog::Unsaved(Then::Close))
        );
        window.keys("escape");
    }
    assert!(!may_quit(&mut window));
    window.click("Don't save");
    assert!(window.read(Workbench::is_changed));
    assert!(
        may_quit(&mut window),
        "the system asks once more on the way out"
    );
}

#[test]
fn the_mode_button_adds_the_tools_and_a_tool_adds_its_settings() {
    let mut window = Window::with("modes", &[("a.png", 300, 200)]);
    assert!(!window.is_drawn("Tool(Brush)") && !window.is_drawn("sub-panel"));
    window.click("Editor");
    assert!(window.is_drawn("Tool(Brush)"));
    assert!(!window.is_drawn("sub-panel"), "the hand has no settings");
    window.click("Tool(Brush)");
    assert!(window.is_drawn("sub-panel") && window.is_drawn("brush.size"));
    window.click("Tool(Brush)");
    assert!(
        !window.is_drawn("sub-panel"),
        "the same tool again closes it"
    );
    window.keys("t");
    assert_eq!(window.read(|this| this.tool), ToolId::Text);
    window.click("text.words");
    window.keys("b");
    assert_eq!(
        window.read(|this| this.tool),
        ToolId::Text,
        "a letter typed into a field is no key"
    );
    window.click("wells");
    assert_eq!(window.read(|this| this.tool), ToolId::Eyedropper);
    window.click("Editor");
    assert!(!window.is_drawn("Tool(Brush)"));
}

#[test]
fn every_tool_draws_its_sub_panel() {
    let mut window = Window::with("tools", &[("a.png", 300, 200)]);
    for tool in GROUPS.iter().flat_map(|group| group.iter()) {
        window.run(Cmd::Tool(tool.id));
        assert_eq!(
            window.is_drawn("sub-panel"),
            !tool.sections.is_empty(),
            "{}",
            tool.label
        );
    }
    window.update(|_, window, _| window.resize(size(px(700.), px(500.))));
    window.cx.simulate_resize(size(px(700.), px(500.)));
    window.settle();
    assert!(
        window.is_drawn("Tool(Brush)"),
        "two columns in a low window"
    );
    window.click("fold");
    assert!(
        !window.read(|this| this.settings.two_columns),
        "a low window leaves no choice"
    );
}

#[test]
fn the_small_button_under_the_tools_puts_them_in_two_columns() {
    let mut window = Window::with("fold", &[("a.png", 300, 200)]);
    window.update(|_, window, _| window.resize(size(px(1200.), px(1000.))));
    window.cx.simulate_resize(size(px(1200.), px(1000.)));
    window.click("Editor");
    let row = |window: &mut Window, tool: &'static str| window.inside(tool, 0.5, 0.5).y;
    assert!(row(&mut window, "Tool(Hand)") < row(&mut window, "Tool(Move)"));
    window.click("fold");
    assert_eq!(
        row(&mut window, "Tool(Hand)"),
        row(&mut window, "Tool(Move)")
    );
    assert!(window.read(|this| this.settings.two_columns), "it is kept");
    window.click("fold");
    assert!(row(&mut window, "Tool(Hand)") < row(&mut window, "Tool(Move)"));
}

#[test]
fn the_crop_frame_is_dragged_and_enter_crops() {
    let mut window = Window::with("crop", &[("a.png", 400, 200)]);
    window.run(Cmd::Crop);
    assert_eq!(window.read(|this| this.tool), ToolId::Crop);
    window.keys("enter");
    assert!(window.notice().starts_with("Drag the frame"));
    let place = |this: &Workbench, at: (f64, f64)| {
        let (x, y) = this.viewport.to_view(at);
        let scale = f64::from(this.scale);
        point(
            this.canvas.left() + px((x / scale) as f32),
            this.canvas.top() + px((y / scale) as f32),
        )
    };
    let (corner, inner) =
        window.read(|this| (place(this, (400., 200.)), place(this, (300., 100.))));
    window.hover(corner);
    window.drag(&[corner, inner], Modifiers::none());
    let frame = window.read(|this| this.crop.unwrap());
    assert_eq!(frame.pixels((400, 200)), (0, 0, 300, 100));
    let (middle, moved) = window.read(|this| (place(this, (150., 50.)), place(this, (170., 60.))));
    window.drag(&[middle, moved], Modifiers::none());
    window.keys("enter");
    assert_eq!(window.size(), (300, 100));
    let first = window.read(|this| *this.document().unwrap().stack().flat().get_pixel(0, 0));
    assert_eq!(
        (first.0[0], first.0[1]),
        (20, 10),
        "cropped from where it was"
    );
}

#[test]
fn a_ratio_and_typed_sides_shape_the_frame() {
    let mut window = Window::with("ratio", &[("a.png", 400, 200)]);
    window.keys("c");
    window.update(|this, window, cx| {
        this.set_value("crop.ratio", Value::Index(2), window, cx);
    });
    let frame = window.read(|this| this.crop.unwrap());
    assert_eq!((frame.width(), frame.height()), (200., 200.));
    window.click("Whole picture");
    assert_eq!(
        window.read(|this| this.crop),
        Some(CropFrame::whole(400, 200))
    );
    window.type_into("crop.width", "120");
    assert_eq!(window.read(|this| this.crop.unwrap().width()), 120.);
    window.keys("escape");
    assert_eq!(
        window.read(|this| this.crop),
        Some(CropFrame::whole(400, 200))
    );
}

#[test]
fn margins_are_typed_and_follow_the_frame() {
    let mut window = Window::with("margins", &[("a.png", 400, 200)]);
    window.without_layers();
    window.keys("c");
    for (field, by) in [
        ("crop.left", "30"),
        ("crop.top", "20"),
        ("crop.right", "50"),
        ("crop.bottom", "10"),
    ] {
        window.type_into(field, by);
    }
    let frame = window.read(|this| this.crop.unwrap());
    assert_eq!(frame.margins((400, 200)), [30, 20, 50, 10]);
    let field = |window: &mut Window, id| {
        let text = window
            .workbench
            .read_with(&window.cx, |this, cx| this.field_text(id, cx));
        text.parse::<u32>().unwrap()
    };
    assert_eq!(field(&mut window, "crop.width"), 320);
    window.type_into("crop.width", "100");
    assert_eq!(field(&mut window, "crop.right"), 270, "what is left of it");
    window.keys("enter");
    assert_eq!(window.size(), (100, 170));
    assert_eq!(pixel(&mut window, 0, 0), [30, 20, 0, 255]);
    let now = field(&mut window, "crop.width");
    assert_eq!(now, 100, "the field typed in follows the new frame");
    window.type_into("crop.bottom", "9");
    window.keys("enter");
    assert_eq!(window.size(), (100, 161));
    assert_eq!(field(&mut window, "crop.bottom"), 0);
}

#[test]
fn typed_margins_are_exact_on_a_jpeg_too() {
    let mut window = Window::with("margins-jpeg", &[("a.jpg", 64, 48)]);
    window.run(Cmd::Tool(ToolId::Crop));
    window.type_into("crop.left", "10");
    window.click("Crop");
    assert_eq!(window.size(), (54, 48), "not moved out to the blocks");
    // The file has to be encoded by now, so no frame goes by the blocks.
    window.update(|this, _, _| this.crop.as_mut().unwrap().left = 19.);
    window.click("Crop");
    assert_eq!(window.size(), (54 - 19, 48));
}

#[test]
fn the_histogram_shows_one_channel_and_what_the_pointer_is_on() {
    let mut window = Window::with("histogram", &[("a.png", 256, 100)]);
    window.run(Cmd::Info);
    assert_eq!(window.read(|this| this.bar), None);
    let at = window.inside("histogram", 0.26, 0.5);
    window.hover(at);
    assert_eq!(window.read(|this| this.bar), Some(16));
    window.click("info.channel.2");
    assert_eq!(
        window.read(|this| this.value("info.channel")),
        Value::Index(2)
    );
    let away = window.place("canvas").center();
    window.hover(away);
    assert_eq!(window.read(|this| this.bar), None);
}

#[test]
fn replace_hue_has_its_own_colour_that_starts_with_the_one_at_hand() {
    let mut window = Window::with("hue", &[("a.png", 200, 100)]);
    window.run(Cmd::Tool(ToolId::Effects));
    assert!(!window.is_drawn("effect.hue"), "no other effect has one");
    window.update(|this, window, cx| {
        this.foreground = image::Rgba([0, 0, 200, 255]);
        this.set_value("effect.kind", Value::Index(REPLACE_HUE), window, cx);
    });
    assert!(window.is_drawn("effect.hue"));
    let hue = window.read(|this| this.value("effect.hue"));
    assert_eq!(hue, Value::Number(240.));
    window.update(|this, window, cx| {
        this.set_value("effect.hue", Value::Number(120.), window, cx);
    });
    let colour = window.read(|this| this.foreground.0);
    assert_eq!(colour, [0, 0, 200, 255], "the brush keeps its color");
    window.run(Cmd::Apply);
    let [red, green, blue, _] = pixel(&mut window, 180, 10);
    assert!(
        green > 150 && green > red && red == blue,
        "{red} {green} {blue}"
    );
}

/// The rectangle around the selection: left, top, right, bottom.
pub(super) fn selected(window: &mut Window) -> Option<(u32, u32, u32, u32)> {
    window.read(|this| {
        let area = this.selection()?.bounds()?;
        Some((area.x, area.y, area.right(), area.bottom()))
    })
}

#[test]
fn selections_are_drawn_with_the_mouse() {
    let mut window = Window::with("select", &[("a.png", 2000, 1500)]);
    window.keys("m");
    let (a, b) = (
        window.inside("canvas", 0.3, 0.3),
        window.inside("canvas", 0.6, 0.5),
    );
    window.drag(&[a, b], Modifiers::shift());
    let (left, top, right, bottom) = selected(&mut window).unwrap();
    assert!(right - left > 50, "a real selection");
    assert_eq!(right - left, bottom - top, "Shift squares the first one");
    window.drag(&[a, b], Modifiers::none());
    let (left, top, right, bottom) = selected(&mut window).unwrap();
    assert!(right - left > bottom - top);
    window.run(Cmd::Crop);
    assert_eq!(
        window.size(),
        (right - left, bottom - top),
        "Crop takes the selection"
    );
    assert_eq!(selected(&mut window), None);
    window.command("z");
    assert!(selected(&mut window).is_some(), "undo brings it back");

    window.drag(&[a, a], Modifiers::none());
    assert_eq!(selected(&mut window), None, "a click lets it go");
    window.click("marquee.shape.1");
    window.drag(&[a, b], Modifiers::none());
    let round = window.read(|this| this.selection().unwrap().at(left + 1, top + 1));
    assert_eq!(round, 0, "an ellipse has no corners");
    window.command("d");
    assert_eq!(selected(&mut window), None);
    window.keys("l");
    let c = window.inside("canvas", 0.5, 0.7);
    window.drag(&[a, b, c], Modifiers::none());
    assert!(selected(&mut window).is_some());
    window.command("a");
    assert_eq!(selected(&mut window), Some((0, 0, 2000, 1500)));
    window.keys("escape");
    assert_eq!(selected(&mut window), None);
}

#[test]
fn the_right_button_selects_whatever_the_tool() {
    let mut window = Window::with("right", &[("a.png", 600, 400)]);
    let at = |window: &mut Window, x, y| window.read(|this| this.place((x, y)));
    window.keys("b");
    // A brush in the hand paints with the left button only.
    let (a, b) = (at(&mut window, 100., 80.), at(&mut window, 300., 200.));
    window.drag_right(&[a, b], Modifiers::none());
    assert_eq!(selected(&mut window), Some((100, 80, 300, 200)));
    assert_eq!(labels(&mut window), ["Select"]);
    window.run(Cmd::Crop);
    assert_eq!(window.size(), (200, 120));
    window.command("z");
    let (c, d) = (at(&mut window, 400., 80.), at(&mut window, 450., 230.));
    window.drag_right(&[c, d], Modifiers::shift());
    assert_eq!(selected(&mut window), Some((100, 80, 450, 230)), "added");
    assert_eq!(labels(&mut window), ["Select", "Select"]);
    // Drawn from the far corner and past the edge of the picture.
    let (c, d) = (at(&mut window, 560., 360.), at(&mut window, 500., 700.));
    window.drag_right(&[c, d], Modifiers::none());
    assert_eq!(selected(&mut window), Some((500, 360, 560, 400)));

    // A press that goes nowhere leaves everything: it opened the menu.
    window.drag_right(&[a, point(a.x + px(2.), a.y)], Modifiers::none());
    assert_eq!(selected(&mut window), Some((500, 360, 560, 400)));
    assert!(window.read(|this| this.drag.is_none() && this.outline.is_none()));
}

#[test]
fn the_crop_frame_s_size_shows_while_it_is_drawn_and_its_menu_starts_with_crop() {
    let mut window = Window::with("crop-size", &[("a.png", 600, 400)]);
    let at = |window: &mut Window, x, y| window.read(|this| this.place((x, y)));
    let (a, b) = (at(&mut window, 100., 80.), at(&mut window, 300., 200.));
    window
        .cx
        .simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    for position in [point((a.x + b.x) / 2., (a.y + b.y) / 2.), b] {
        window.cx.simulate_event(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        });
    }
    window.cx.run_until_parked();
    assert_eq!(window.notice(), "200 x 120 px");
    window
        .cx
        .simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    window.settle();
    let first = |window: &mut Window| window.read(|this| this.menu_groups()[0][0]);
    assert_eq!(first(&mut window), Cmd::Crop, "the viewer");
    window.run(Cmd::Editor);
    window.run(Cmd::Tool(ToolId::Crop));
    assert!(window.read(|this| this.crop.is_some()));
    assert_eq!(first(&mut window), Cmd::Crop, "the editor");
}

#[test]
fn in_the_viewer_the_left_button_draws_the_crop_frame() {
    let files = [("a.png", 600, 400), ("b.png", 600, 400)];
    let mut window = Window::with("viewer-crop", &files);
    let at = |window: &mut Window, x, y| window.read(|this| this.place((x, y)));
    let frame = |window: &mut Window| {
        window.read(|this| {
            let frame = this.crop?;
            let (x, y, width, height) = frame.pixels((600, 400));
            Some((x, y, x + width, y + height))
        })
    };
    let (a, b) = (at(&mut window, 100., 80.), at(&mut window, 300., 200.));
    // From any corner to any other.
    window.drag(&[b, a], Modifiers::none());
    assert_eq!(frame(&mut window), Some((100, 80, 300, 200)));
    assert!(window.notice().starts_with("200 x 120 px: Enter crops"));
    assert!(!window.read(|this| this.editor), "still the viewer");
    assert_eq!(selected(&mut window), None);

    // Its corner and the frame itself are dragged on.
    let (c, d) = (at(&mut window, 350., 250.), at(&mut window, 200., 150.));
    window.drag(&[b, c], Modifiers::none());
    assert_eq!(frame(&mut window), Some((100, 80, 350, 250)));
    let aside = point(d.x + (b.x - a.x) / 4., d.y);
    window.drag(&[d, aside], Modifiers::none());
    assert_eq!(frame(&mut window), Some((150, 80, 400, 250)));
    assert!(window.notice().starts_with("250 x 170 px"));

    // What is in the frame is what Copy takes.
    window.command("c");
    let copied = window.cx.read_from_clipboard().unwrap();
    let Some(gpui_kit::ClipboardEntry::Image(copied)) = copied.entries().first() else {
        panic!("no picture was copied");
    };
    let copied = image::load_from_memory(copied.bytes())
        .unwrap()
        .into_rgba8();
    assert_eq!(copied.dimensions(), (250, 170));
    assert_eq!(copied.get_pixel(0, 0).0, [150, 80, 0, 255]);

    window.keys("enter");
    assert_eq!(window.size(), (250, 170));
    assert_eq!(labels(&mut window), ["Crop"]);
    assert!(frame(&mut window).is_none() && window.notice().is_empty());
    window.command("z");

    // Escape, a click beside it and another picture take the frame away.
    for way in 0..3 {
        window.drag(&[a, b], Modifiers::none());
        assert!(frame(&mut window).is_some());
        match way {
            0 => window.keys("escape"),
            1 => window.drag(&[c, c], Modifiers::none()),
            _ => window.keys("pagedown"),
        }
        assert!(frame(&mut window).is_none(), "{way}");
        assert!(!window.notice().contains("Enter crops"), "{way}");
    }
    assert_eq!(window.name(), "b.png");
    window.drag(&[a, point(a.x + px(40.), a.y)], Modifiers::none());
    assert!(frame(&mut window).is_none(), "a line is no frame");
    window.drag(&[a, b], Modifiers::shift());
    assert_eq!(frame(&mut window), Some((100, 80, 220, 200)), "a square");

    // The crop tool takes the frame over.
    window.keys("c");
    assert!(window.read(|this| this.editor));
    assert_eq!(frame(&mut window), Some((100, 80, 220, 200)));
}

#[test]
fn in_the_viewer_the_right_button_is_the_hand() {
    let mut window = Window::with("viewer-hand", &[("a.png", 600, 400)]);
    window.update(|this, _, _| this.viewport.zoom_to(6., (300., 200.)));
    let corner = |window: &mut Window| window.read(|this| this.viewport.origin());
    let before = corner(&mut window);
    let (a, b) = (
        window.inside("canvas", 0.5, 0.5),
        window.inside("canvas", 0.4, 0.45),
    );
    window.drag_right(&[a, b], Modifiers::none());
    let after = corner(&mut window);
    assert!(
        after.0 < before.0 && after.1 < before.1,
        "{before:?} {after:?}"
    );
    assert_eq!(selected(&mut window), None);
    assert!(window.read(|this| this.crop.is_none() && this.drag.is_none()));
    // A press with the left button and no way draws nothing and moves nothing.
    window.drag(&[a, a], Modifiers::none());
    assert!(corner(&mut window) == after && window.read(|this| this.crop.is_none()));
}

#[test]
fn with_the_crop_tool_the_right_button_draws_its_frame() {
    let mut window = Window::with("right-crop", &[("a.png", 600, 400)]);
    window.run(Cmd::Tool(ToolId::Crop));
    let (a, b) = window.read(|this| (this.place((100., 100.)), this.place((300., 200.))));
    window.drag_right(&[a, b], Modifiers::none());
    let frame = window.read(|this| this.crop.unwrap());
    assert_eq!(
        frame,
        CropFrame {
            left: 100.,
            top: 100.,
            right: 300.,
            bottom: 200.
        }
    );
    assert_eq!(selected(&mut window), None);
    window.update(|this, window, cx| this.set_value("crop.ratio", Value::Index(2), window, cx));
    window.drag_right(&[a, b], Modifiers::none());
    let frame = window.read(|this| this.crop.unwrap());
    assert!((frame.width() - frame.height()).abs() < 1., "{frame:?}");
    window.keys("enter");
    assert_eq!(window.size().0, window.size().1);
}

#[test]
fn the_right_button_keeps_off_a_comparison_and_an_open_outline() {
    let mut window = Window::with("right-off", &[("a.png", 600, 400), ("b.png", 600, 400)]);
    let (a, b) = window.read(|this| (this.place((100., 80.)), this.place((300., 200.))));
    window.run(Cmd::Tool(ToolId::Lasso));
    window.update(|this, window, cx| this.set_value("lasso.kind", Value::Index(1), window, cx));
    window.cx.simulate_click(b, Modifiers::none());
    window.settle();
    window.drag_right(&[a, b], Modifiers::none());
    assert!(window.read(|this| matches!(this.outline, Some(super::Outline::Corners(..)))));
    window.keys("escape");
    let second = window.folder.0.join("b.png");
    window.update(|this, window, cx| this.start_compare(second, window, cx));
    window.drag_right(&[a, b], Modifiers::none());
    assert_eq!(selected(&mut window), None);
}

#[test]
fn shift_adds_to_a_selection_and_alt_takes_away() {
    let mut window = Window::with("combine", &[("a.png", 2000, 1500)]);
    window.keys("m");
    let at = |window: &mut Window, x, y| window.inside("canvas", x, y);
    let first = [at(&mut window, 0.3, 0.3), at(&mut window, 0.4, 0.4)];
    let second = [at(&mut window, 0.5, 0.3), at(&mut window, 0.6, 0.4)];
    window.drag(&first, Modifiers::none());
    let one = selected(&mut window).unwrap();
    window.drag(&second, Modifiers::shift());
    let both = selected(&mut window).unwrap();
    assert!(both.0 == one.0 && both.2 > one.2);
    let alt = Modifiers {
        alt: true,
        ..Modifiers::none()
    };
    window.drag(&second, alt);
    assert_eq!(selected(&mut window), Some(one));
}

#[test]
fn a_marquee_holds_the_typed_size_and_ratio() {
    let mut window = Window::with("marquee", &[("a.png", 2000, 1500)]);
    window.keys("m");
    window.click("marquee.size.2");
    window.type_into("marquee.width", "300");
    window.type_into("marquee.height", "100");
    let (a, b) = (
        window.inside("canvas", 0.3, 0.3),
        window.inside("canvas", 0.35, 0.6),
    );
    window.drag(&[a, b], Modifiers::none());
    let (left, top, right, bottom) = selected(&mut window).unwrap();
    assert_eq!((right - left, bottom - top), (300, 100));
    window.click("marquee.size.1");
    window.drag(&[a, b], Modifiers::none());
    let (left, top, right, bottom) = selected(&mut window).unwrap();
    let ratio = f64::from(right - left) / f64::from(bottom - top);
    assert!((ratio - 3.).abs() < 0.1, "{ratio}");
}

#[test]
fn the_wand_and_the_edge_commands_change_the_selection() {
    let mut window = Window::new("wand", Settings::default());
    let path = window.folder.0.join("two.png");
    let halves = image::RgbaImage::from_fn(400, 300, |x, _| {
        image::Rgba(if x < 200 {
            [20, 20, 20, 255]
        } else {
            [220, 20, 20, 255]
        })
    });
    halves.save(&path).unwrap();
    window.open(path);
    window.run(Cmd::Grow);
    assert_eq!(window.notice(), "Select something first");
    window.keys("w");
    let at = window.place("canvas").center();
    window
        .cx
        .simulate_click(point(at.x - px(40.), at.y), Modifiers::none());
    window.settle();
    assert_eq!(selected(&mut window), Some((0, 0, 200, 300)));
    window.click("Grow");
    assert_eq!(selected(&mut window), Some((0, 0, 208, 300)));
    window.click("Shrink");
    assert_eq!(selected(&mut window), Some((0, 0, 200, 300)));
    window.click("Invert selection");
    assert_eq!(selected(&mut window), Some((200, 0, 400, 300)));
    window.click("Border");
    assert_eq!(
        selected(&mut window),
        Some((196, 0, 400, 300)),
        "the picture's own edge is an edge too"
    );
    let chosen = |window: &mut Window, x| window.read(|this| this.selection().unwrap().at(x, 150));
    assert_eq!(
        (chosen(&mut window, 200), chosen(&mut window, 300)),
        (255, 0)
    );
    window.click("Shrink");
    assert_eq!(window.notice(), "Shrink: nothing would stay selected");
    for _ in 0..5 {
        window.command("z");
    }
    assert_eq!(selected(&mut window), None);
    assert!(!window.read(Workbench::is_changed), "the file is as it was");
}

#[test]
fn the_eyedropper_takes_the_colour_under_it() {
    let mut window = Window::with("eyedropper", &[("a.png", 200, 100)]);
    window.without_layers();
    window.keys("i");
    let at = window.place("canvas").center();
    window.hover(at);
    let seen = window.read(|this| this.under_pointer()).unwrap();
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    assert_eq!(window.read(|this| this.foreground), seen.1);
    window.click("eyedropper.area.1");
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    window.click("swatch.16");
    assert_eq!(
        window.read(|this| this.foreground.0),
        [0xC2, 0x40, 0x2F, 255]
    );
    window.type_into("mix.hex", "#336699");
    assert_eq!(
        window.read(|this| this.foreground.0),
        [0x33, 0x66, 0x99, 255]
    );
    let (low, high) = (
        window.inside("mix.saturation", 0.6, 0.5),
        window.inside("mix.saturation", 0.0, 0.5),
    );
    window.drag(&[low, high], Modifiers::none());
    assert_eq!(
        window.read(|this| this.foreground.0),
        [0x99, 0x99, 0x99, 255],
        "no saturation, the same value"
    );
    for id in ["mix.hue", "mix.value"] {
        window.update(|this, window, cx| this.set_value(id, Value::Number(40.), window, cx));
    }
    let before = window.read(|this| this.foreground);
    window.keys("escape");
    window.run(Cmd::SwapColours);
    assert_eq!(window.read(|this| this.background), before);
}

#[test]
fn sliders_choices_switches_and_places_keep_what_is_set() {
    let mut window = Window::with("controls", &[("a.png", 200, 100)]);
    window.run(Cmd::Tool(ToolId::Brush));
    let (from, to) = (
        window.inside("brush.hardness", 0.8, 0.5),
        window.inside("brush.hardness", 0.5, 0.5),
    );
    // The drag goes on past the slider's own height.
    let below = point(to.x, to.y + px(200.));
    window.drag(&[from, to, below], Modifiers::none());
    assert_eq!(
        window.read(|this| this.values.number("brush.hardness")),
        50.
    );
    window.double_click(to);
    assert_eq!(
        window.read(|this| this.values.number("brush.hardness")),
        80.
    );
    window.click("brush.pressure.2");
    assert_eq!(window.read(|this| this.values.index("brush.pressure")), 2);
    window.click("brush.tilt");
    assert!(window.read(|this| this.values.on("brush.tilt")));

    window.run(Cmd::Tool(ToolId::Overlay));
    window.click("mark.kind.1");
    assert!(window.is_drawn("mark.text"), "no picture was chosen");
    super::files::answer(window.folder.0.join("a.png"));
    window.click("mark.kind.1");
    assert!(!window.is_drawn("mark.text"), "a picture has no text");
    window.click("mark.place.8");
    assert_eq!(window.read(|this| this.values.index("mark.place")), 8);
    window.click("Reset");
    assert_eq!(window.read(|this| this.values.index("mark.place")), 4);
    window.run(Cmd::Tool(ToolId::Detail));
    window.click("Apply");
    assert_eq!(window.notice(), "Change a setting first");
    window.pass(Duration::from_secs(10));
    assert_eq!(window.notice(), "");
}

#[test]
fn the_curve_is_bent_with_the_mouse() {
    let mut window = Window::with("curve", &[("a.png", 200, 100)]);
    window.run(Cmd::Tool(ToolId::Curves));
    let (from, to) = (
        window.inside("curve", 0.5, 0.5),
        window.inside("curve", 0.5, 0.2),
    );
    window.drag(&[from, to], Modifiers::none());
    assert!((window.read(|this| this.curves[0].at(0.5)) - 0.8).abs() < 0.02);
    window.click("curves.channel.1");
    assert_eq!(window.read(|this| this.curves[1].points().len()), 2);
    window.click("curves.channel.0");
    window.double_click(to);
    assert_eq!(window.read(|this| this.curves[0].points().len()), 2);
}

/// The picture pixel under a place of the canvas, and its colour.
pub(super) fn seen(window: &mut Window, at: Point<Pixels>) -> ((u32, u32), [u8; 4]) {
    window.read(|this| {
        let (x, y) = this.pixel_at(this.in_picture(at)).expect("on the picture");
        let pixel = this.document().unwrap().stack().flat().get_pixel(x, y).0;
        ((x, y), pixel)
    })
}

pub(super) fn labels(window: &mut Window) -> Vec<&'static str> {
    window.read(|this| this.document().unwrap().history.labels().collect())
}

#[test]
fn the_brush_paints_and_undo_takes_the_whole_stroke_back() {
    let mut window = Window::with("brush", &[("a.png", 900, 700)]);
    window.keys("b");
    let (a, b, c) = (
        window.inside("canvas", 0.4, 0.4),
        window.inside("canvas", 0.5, 0.5),
        window.inside("canvas", 0.6, 0.4),
    );
    let before = seen(&mut window, b).1;
    window.drag(&[a, b, c], Modifiers::none());
    let colour = window.read(|this| this.foreground.0);
    for at in [a, b, c] {
        assert_eq!(seen(&mut window, at).1, colour);
    }
    assert_eq!(labels(&mut window), ["Brush"]);
    assert!(window.read(Workbench::is_changed));
    window.command("z");
    assert_eq!(seen(&mut window, b).1, before);
    assert!(!window.read(Workbench::is_changed));
    window.command("shift-z");
    assert_eq!(seen(&mut window, b).1, colour);

    window.keys("e");
    window.drag(&[b, b], Modifiers::none());
    assert_eq!(seen(&mut window, b).1, [0; 4], "erased to clear");
    window.click("eraser.to.1");
    window.drag(&[b, b], Modifiers::none());
    assert_eq!(
        seen(&mut window, b).1,
        window.read(|this| this.background.0)
    );
    window.keys("p");
    window.drag(&[b, b], Modifiers::none());
    assert_eq!(seen(&mut window, b).1, colour);
}

#[test]
fn paint_stays_inside_the_selection() {
    let mut window = Window::with("inside", &[("a.png", 900, 700)]);
    window.keys("m");
    let (a, b) = (
        window.inside("canvas", 0.3, 0.3),
        window.inside("canvas", 0.5, 0.6),
    );
    window.drag(&[a, b], Modifiers::none());
    window.keys("b");
    let (inner, outer) = (
        window.inside("canvas", 0.45, 0.45),
        window.inside("canvas", 0.6, 0.45),
    );
    let before = seen(&mut window, outer).1;
    window.drag(&[inner, outer], Modifiers::none());
    let colour = window.read(|this| this.foreground.0);
    assert_eq!(seen(&mut window, inner).1, colour);
    assert_eq!(seen(&mut window, outer).1, before);
    window.run(Cmd::FillSelection);
    let corner = point(a.x + px(4.), a.y + px(4.));
    assert_eq!(seen(&mut window, corner).1, colour);
    window.command("d");
    window.run(Cmd::FillSelection);
    assert_eq!(window.notice(), "Select something first");
}

#[test]
fn fills_strokes_patterns_and_gradients_cover_the_selection() {
    let mut window = Window::with("fills", &[("a.png", 600, 400)]);
    window.command("a");
    let red = image::RgbaImage::from_pixel(3, 3, image::Rgba([200, 0, 0, 255]));
    window.update(|this, window, cx| {
        this.fill_selection(Cmd::PatternFill, Some(red), window, cx);
    });
    let middle = window.place("canvas").center();
    assert_eq!(seen(&mut window, middle).1, [200, 0, 0, 255]);
    window.run(Cmd::StrokeSelection);
    assert_eq!(
        seen(&mut window, middle).1,
        [200, 0, 0, 255],
        "only the edge"
    );
    assert_eq!(labels(&mut window), ["Select all", "Pattern", "Stroke"]);

    window.run(Cmd::Tool(ToolId::Gradient));
    let (a, b) = (
        window.inside("canvas", 0.35, 0.5),
        window.inside("canvas", 0.65, 0.52),
    );
    window.drag(&[a, b], Modifiers::shift());
    let (dark, light) = window.read(|this| (this.foreground.0, this.background.0));
    let (from, to) = (seen(&mut window, a), seen(&mut window, b));
    assert!(from.1[0].abs_diff(dark[0]) < 4 && to.1[0].abs_diff(light[0]) < 4);

    window.command("d");
    window.keys("g");
    window.cx.simulate_click(a, Modifiers::none());
    window.settle();
    assert_eq!(seen(&mut window, a).1, dark);
    assert_eq!(labels(&mut window).last(), Some(&"Fill"));
}

#[test]
fn shapes_are_drawn_from_corner_to_corner() {
    let mut window = Window::with("shapes", &[("a.png", 600, 400)]);
    window.keys("u");
    window.update(|this, window, cx| {
        this.set_value("shape.kind", Value::Index(2), window, cx);
        this.set_value("shape.paint", Value::Index(2), window, cx);
    });
    let (a, b) = (
        window.inside("canvas", 0.45, 0.45),
        window.inside("canvas", 0.55, 0.55),
    );
    window.drag(&[a, b], Modifiers::none());
    let (outline, inside) = window.read(|this| (this.foreground.0, this.background.0));
    assert_eq!(seen(&mut window, a).1, outline);
    let middle = window.inside("canvas", 0.5, 0.5);
    assert_eq!(seen(&mut window, middle).1, inside);
    window.drag(&[a, a], Modifiers::none());
    assert_eq!(labels(&mut window), ["Shape"], "a click draws nothing");
}

#[test]
fn text_is_typed_where_the_picture_was_clicked() {
    let mut window = Window::with("text-click", &[("a.png", 900, 600)]);
    window.keys("t t");
    assert!(!window.is_drawn("text.words"), "the sub-panel is closed");
    let at = window.inside("canvas", 0.4, 0.4);
    let click = |window: &mut Window, at: Point<Pixels>| {
        window.cx.simulate_click(at, Modifiers::none());
        window.settle();
    };
    click(&mut window, at);
    assert!(window.notice().starts_with("Type the text"));
    assert!(window.is_drawn("text.words"));
    let edges =
        |window: &mut Window| window.read(|this| this.lifted.as_ref().map(|l| l.floating.edges()));
    assert_eq!(edges(&mut window), None);

    // The keys go to the text at once, those of the tools too.
    window.cx.simulate_input("vb");
    window.settle();
    let first = edges(&mut window).expect("the words are on the picture");
    assert_eq!(window.read(|this| this.tool), ToolId::Text);
    window.keys("backspace backspace");
    assert_eq!(edges(&mut window), None, "nothing is left of it");
    window.cx.simulate_input("vb");
    window.settle();
    assert_eq!(edges(&mut window), Some(first), "in the same place");
    window.keys("enter");
    assert_eq!(labels(&mut window), ["Text"]);

    // Another tool lets go of the place.
    window.type_into("text.words", " ");
    click(&mut window, at);
    assert!(window.read(|this| this.text_at.is_some()));
    window.click("Tool(Brush)");
    assert!(window.read(|this| this.text_at.is_none()));
}

#[test]
fn text_can_be_changed_until_it_is_fixed() {
    let mut window = Window::with("text", &[("a.png", 900, 600)]);
    window.keys("t");
    let at = window.inside("canvas", 0.4, 0.4);
    window.type_into("text.words", "Kyiv");
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    let width = |window: &mut Window| {
        window.read(|this| this.lifted.as_ref().map(|l| l.floating.pixels().width()))
    };
    let short = width(&mut window).unwrap();
    window.type_into("text.words", "Kyiv, Podil");
    let long = width(&mut window).unwrap();
    assert!(long > short + 20, "{short} {long}");
    window.update(|this, window, cx| {
        this.set_value("text.size", Value::Number(20.), window, cx);
        this.pick_font(&super::controls::PickFont("Menlo".to_string()), cx);
    });
    assert!(width(&mut window).unwrap() < long);
    assert!(
        !window.read(Workbench::is_changed),
        "nothing on the picture yet"
    );
    window.click("Fix on the picture");
    assert_eq!(width(&mut window), None);
    assert_eq!(labels(&mut window), ["Text"]);
}

#[test]
fn content_is_moved_scaled_and_put_back() {
    let mut window = Window::with("move", &[("a.png", 600, 400)]);
    window.update(|this, window, cx| {
        let mask = crate::engine::mask::Mask::rectangle((600, 400), (100., 100., 200., 200.));
        this.select("Select", Some(mask), window, cx);
    });
    let pixel = |window: &mut Window, x, y| {
        window.read(|this| this.document().unwrap().stack().flat().get_pixel(x, y).0)
    };
    let before = pixel(&mut window, 150, 150);
    window.keys("v");
    window.keys("right shift-down");
    assert_eq!(pixel(&mut window, 150, 150), [0; 4], "lifted off");
    window.keys("escape");
    assert_eq!(pixel(&mut window, 150, 150), before, "and put back");

    window.keys("right shift-down enter");
    assert_eq!(pixel(&mut window, 151, 160), before);
    assert_eq!(pixel(&mut window, 100, 100), [0; 4]);
    assert_eq!(labels(&mut window), ["Select", "Move"]);
    window.command("z");
    assert_eq!(pixel(&mut window, 100, 100), [100, 100, 0, 255]);
    assert_eq!(selected(&mut window), Some((100, 100, 200, 200)));

    window.update(|this, window, cx| {
        this.set_value("move.scale", Value::Number(50.), window, cx);
    });
    window.click("Apply");
    assert_eq!(pixel(&mut window, 110, 110), [0; 4], "half as large");
    assert_eq!(pixel(&mut window, 150, 150)[3], 255);
    window.command("z");

    window.click("move.what.1");
    let (a, b) = (
        window.inside("canvas", 0.5, 0.5),
        window.inside("canvas", 0.55, 0.5),
    );
    window.drag(&[a, b], Modifiers::none());
    let frame = selected(&mut window).unwrap();
    assert!(frame.0 > 100 && frame.2 - frame.0 == 100);
    window.keys("left");
    assert_eq!(selected(&mut window).unwrap().0, frame.0 - 1);
    assert_eq!(pixel(&mut window, 150, 150), before, "the content stays");
}

#[test]
fn pixels_go_through_the_clipboard() {
    let mut window = Window::with("clipboard", &[("a.png", 600, 400), ("b.png", 500, 300)]);
    window.command("v");
    assert_eq!(window.notice(), "There is no picture in the clipboard");
    window.update(|this, window, cx| {
        let mask = crate::engine::mask::Mask::rectangle((600, 400), (10., 20., 50., 50.));
        this.select("Select", Some(mask), window, cx);
    });
    window.command("c");
    assert_eq!(window.notice(), "Copied");
    window.command("x");
    let hole = window.read(|this| this.document().unwrap().stack().flat().get_pixel(10, 20).0);
    assert_eq!(hole, [0; 4]);
    window.command("z");
    window.command("z");
    window.keys("pagedown");
    assert_eq!(window.name(), "b.png");
    window.command("v");
    let pasted = window.read(|this| this.lifted.as_ref().unwrap().floating.clone());
    assert_eq!(pasted.pixels().dimensions(), (40, 30));
    assert_eq!(pasted.pixels().get_pixel(0, 0).0, [10, 20, 0, 255]);
    let (left, top, ..) = pasted.edges();
    window.keys("enter");
    let laid = window.read(|this| {
        let pixels = this.document().unwrap().stack().flat();
        pixels.get_pixel(left as u32, top as u32).0
    });
    assert_eq!(laid, [10, 20, 0, 255]);
    assert_eq!(labels(&mut window), ["Paste"]);
}

#[test]
fn the_quick_mask_is_painted_like_a_picture() {
    let mut window = Window::with("quick-mask", &[("a.png", 900, 600)]);
    assert!(!window.read(|this| this.is_on(Cmd::QuickMask)));
    window.run(Cmd::QuickMask);
    assert!(window.read(|this| this.is_on(Cmd::QuickMask)));
    assert!(window.notice().starts_with("Paint with the brush"));
    window.keys("b");
    let at = window.inside("canvas", 0.5, 0.5);
    let ((x, y), before) = seen(&mut window, at);
    window.drag(&[at, at], Modifiers::none());
    let chosen = |window: &mut Window| window.read(|this| this.selection().unwrap().at(x, y));
    assert!(chosen(&mut window) < 40, "a dark colour hides");
    assert_eq!(seen(&mut window, at).1, before, "the picture is untouched");
    window.keys("e");
    window.drag(&[at, at], Modifiers::none());
    assert_eq!(chosen(&mut window), 255, "the eraser selects again");
    window.command("z");
    window.command("z");
    assert_eq!(selected(&mut window), None);
}

pub(super) fn pixel(window: &mut Window, x: u32, y: u32) -> [u8; 4] {
    window.read(|this| this.document().unwrap().stack().flat().get_pixel(x, y).0)
}

/// The preview's left, top, right and bottom on the picture.
pub(super) fn preview(window: &mut Window) -> Option<(f64, f64, f64, f64)> {
    window.settle();
    window.read(|this| this.preview.edges())
}

#[test]
fn a_filter_shows_first_and_changes_the_picture_on_apply() {
    let mut window = Window::with("filter", &[("a.png", 600, 400)]);
    window.run(Cmd::Tool(ToolId::Light));
    assert_eq!(preview(&mut window), None);
    window.click("Apply");
    assert_eq!(window.notice(), "Change a setting first");
    window.update(|this, window, cx| {
        this.set_value("light.brightness", Value::Number(20.), window, cx);
    });
    assert_eq!(preview(&mut window), Some((0., 0., 600., 400.)));
    assert_eq!(pixel(&mut window, 10, 20), [10, 20, 0, 255]);
    window.keys("escape");
    assert_eq!(preview(&mut window), None);
    assert_eq!(
        window.read(|this| this.values.number("light.brightness")),
        0.
    );

    window.update(|this, window, cx| {
        let mask = crate::engine::mask::Mask::rectangle((600, 400), (0., 0., 50., 400.));
        this.select("Select", Some(mask), window, cx);
        this.set_value("light.brightness", Value::Number(20.), window, cx);
    });
    window.click("Apply");
    assert_eq!(pixel(&mut window, 10, 20), [36, 46, 26, 255]);
    assert_eq!(pixel(&mut window, 60, 20), [60, 20, 0, 255], "not selected");
    assert_eq!(
        preview(&mut window),
        None,
        "the settings are back at their start"
    );
    assert!(selected(&mut window).is_some(), "the selection stays");
    window.command("z");
    assert_eq!(pixel(&mut window, 10, 20), [10, 20, 0, 255]);
}

#[test]
fn every_filter_tool_has_its_preview() {
    let mut window = Window::with("previews", &[("a.png", 300, 200)]);
    for (tool, id, value) in [
        (ToolId::Light, "light.shadows", Value::Number(50.)),
        (ToolId::Levels, "levels.black", Value::Number(40.)),
        (ToolId::Detail, "blur.radius", Value::Number(5.)),
        (ToolId::Effects, "effect.kind", Value::Index(3)),
        (ToolId::Effects, "mono.on", Value::On(true)),
        (ToolId::Overlay, "frame.width", Value::Number(20.)),
        (ToolId::Warp, "warp.angle", Value::Number(10.)),
    ] {
        window.run(Cmd::Tool(tool));
        window.update(|this, window, cx| {
            this.panel_open = true;
            this.set_value(id, value, window, cx);
        });
        assert!(preview(&mut window).is_some(), "{id}");
        let before = window.read(|this| this.document().unwrap().stack().flat());
        window.run(Cmd::Confirm);
        let after = window.read(|this| this.document().unwrap().stack().flat());
        assert_ne!(before, after, "{id}");
        assert_eq!(preview(&mut window), None, "{id}");
        window.command("z");
    }
    window.run(Cmd::Tool(ToolId::Curves));
    let (a, b) = (
        window.inside("curve", 0.5, 0.5),
        window.inside("curve", 0.5, 0.2),
    );
    window.drag(&[a, b], Modifiers::none());
    assert!(preview(&mut window).is_some());
    window.click("Reset");
    assert_eq!(preview(&mut window), None);
}

#[test]
fn a_turn_that_would_pass_200_megapixels_is_refused() {
    // A strip 40000 pixels long, turned by 45 degrees, needs a box of 800
    // megapixels around it.
    let mut window = Window::with("turned-too-large", &[("a.png", 40_000, 2)]);
    window.run(Cmd::Tool(ToolId::Warp));
    window.update(|this, window, cx| {
        this.panel_open = true;
        this.set_value("warp.angle", Value::Number(45.), window, cx);
    });
    window.run(Cmd::Confirm);
    assert!(
        window
            .notice()
            .starts_with("The picture would grow past 200 megapixels"),
        "{}",
        window.notice()
    );
    let size = window.read(|this| this.document().unwrap().stack().size());
    assert_eq!(size, (40_000, 2));
}

#[test]
fn levels_and_balance_are_kept_for_each_channel() {
    let mut window = Window::with("channels", &[("a.png", 300, 200)]);
    window.run(Cmd::Tool(ToolId::Levels));
    let set = |window: &mut Window, id, value| {
        window.update(|this, window, cx| this.set_value(id, value, window, cx));
    };
    let black = |window: &mut Window| window.read(|this| this.values.number("levels.black"));
    set(&mut window, "levels.channel", Value::Index(1));
    set(&mut window, "levels.black", Value::Number(50.));
    set(&mut window, "levels.channel", Value::Index(2));
    assert_eq!(black(&mut window), 0.);
    set(&mut window, "levels.channel", Value::Index(1));
    assert_eq!(black(&mut window), 50.);
    window.click("Apply");
    let [red, green, ..] = pixel(&mut window, 60, 60);
    assert!(red < 20 && green == 60, "{red} {green}");

    window.run(Cmd::Tool(ToolId::Light));
    set(&mut window, "balance.red", Value::Number(80.));
    set(&mut window, "balance.tones", Value::Index(2));
    let red = window.read(|this| this.values.number("balance.red"));
    assert_eq!(red, 0.);
    let balance = window.read(|this| this.balance);
    assert_eq!(balance, [[0.; 3], [80., 0., 0.], [0.; 3]]);
}

#[test]
fn corrections_by_one_press_need_no_apply() {
    let mut window = Window::with("auto", &[("a.png", 100, 80)]);
    window.run(Cmd::AutoLevels);
    let [red, green, ..] = pixel(&mut window, 99, 79);
    assert!(red > 240 && green > 240, "{red} {green}");
    assert_eq!(labels(&mut window), ["Auto levels"]);
    window.run(Cmd::AutoLevels);
    assert_eq!(window.notice(), "Auto levels: nothing to correct");
    window.command("z");
    window.run(Cmd::AutoContrast);
    window.run(Cmd::AutoColour);
    assert_eq!(labels(&mut window), ["Auto contrast", "Auto color"]);
}

#[test]
fn a_drawn_horizon_levels_the_picture() {
    let mut window = Window::with("horizon", &[("a.png", 600, 400)]);
    window.run(Cmd::Straighten);
    assert!(window.notice().starts_with("Draw a line"));
    let canvas = window.place("canvas");
    let from = window.inside("canvas", 0.4, 0.5);
    let to = point(from.x + px(100.), from.y + px(10.));
    assert!(canvas.contains(&to));
    window.drag(&[from, to], Modifiers::none());
    let angle = window.read(|this| this.values.number("warp.angle"));
    assert!((angle + 5.71).abs() < 0.2, "{angle}");
    assert!(
        preview(&mut window).is_some_and(|edges| edges.0 < 0.),
        "it grows"
    );
    window.click("Apply");
    let size = window.read(|this| this.picture_size().unwrap());
    assert!(size.0 > 600 && size.1 > 400);
    assert!(window.read(|this| this.document().unwrap().picture.has_alpha));
}

#[test]
fn four_corners_become_the_picture() {
    let mut window = Window::with("corners", &[("a.png", 600, 400)]);
    window.run(Cmd::PerspectiveCorners);
    let quad = window.read(|this| this.quad).unwrap();
    assert_eq!(quad[0], (75., 50.));
    let corner = window.read(|this| this.place((75., 50.)));
    let inner = window.read(|this| this.place((100., 100.)));
    window.drag(&[corner, inner], Modifiers::none());
    let quad = window.read(|this| this.quad).unwrap();
    assert!((quad[0].0 - 100.).abs() < 2. && (quad[0].1 - 100.).abs() < 2.);
    let last = window.read(|this| this.place((525., 350.)));
    window.drag(&[inner, last], Modifiers::none());
    assert_eq!(window.notice(), "The four corners must not cross");
    window.click("Apply");
    assert_eq!(window.read(|this| this.picture_size()), Some((600, 400)));
    window.keys("escape");
    assert_eq!(window.read(|this| this.quad), None);

    window.run(Cmd::PerspectiveCorners);
    window.keys("enter");
    assert_eq!(window.read(|this| this.picture_size()), Some((450, 300)));
    assert_eq!(pixel(&mut window, 0, 0)[0], 75);
    window.run(Cmd::PerspectiveAuto);
    assert!(window.notice().contains("walls"));
}

#[test]
fn empty_margins_are_trimmed() {
    let mut window = Window::with("trim", &[("a.png", 300, 200)]);
    window.run(Cmd::Trim);
    assert!(!window.read(Workbench::is_changed) || labels(&mut window) == ["Crop"]);
    window.update(|this, window, cx| {
        let white = image::Rgba([255; 4]);
        let pixels = image::RgbaImage::from_fn(300, 200, |x, y| {
            let inside = (40..240).contains(&x) && (30..150).contains(&y);
            if inside {
                image::Rgba([9, 9, 9, 255])
            } else {
                white
            }
        });
        this.patch(
            "Test",
            crate::engine::Area::whole(300, 200),
            &pixels,
            window,
            cx,
        );
    });
    window.run(Cmd::Trim);
    assert_eq!(window.read(|this| this.picture_size()), Some((200, 120)));
    window.run(Cmd::Trim);
    assert_eq!(window.notice(), "The whole picture is one color");
}

#[test]
fn red_eyes_are_fixed_by_a_click_or_all_at_once() {
    let mut window = Window::with("eyes", &[("a.png", 300, 200)]);
    let portrait = crate::testing::portrait();
    window.update(|this, window, cx| {
        let whole = crate::engine::Area::whole(300, 200);
        this.patch("Test", whole, &portrait, window, cx);
    });
    window.run(Cmd::Tool(ToolId::Retouch));
    let cheek = window.read(|this| this.place((100., 130.)));
    window.cx.simulate_click(cheek, Modifiers::none());
    window.settle();
    assert!(window.notice().starts_with("There is no red here"));
    let eye = window.read(|this| this.place((70., 80.)));
    window.cx.simulate_click(eye, Modifiers::none());
    window.settle();
    assert!(pixel(&mut window, 70, 80)[0] < 70);
    window.run(Cmd::RedEyeAuto);
    assert_eq!(window.notice(), "Fixed 1 red eye");
    assert!(pixel(&mut window, 130, 80)[0] < 70);
    window.run(Cmd::RedEyeAuto);
    assert!(window.notice().starts_with("No red eyes found"));
}

#[test]
fn the_lasso_goes_corner_by_corner() {
    let mut window = Window::with("corners-lasso", &[("a.png", 600, 400)]);
    window.keys("l");
    window.click("lasso.kind.1");
    let mut click = |at: (f64, f64), count| {
        let place = window.read(|this| this.place(at));
        window.cx.simulate_event(MouseDownEvent {
            position: place,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        window.settle();
    };
    click((100., 100.), 1);
    click((300., 100.), 1);
    click((300., 300.), 1);
    click((300., 300.), 2);
    let (left, top, right, bottom) = selected(&mut window).unwrap();
    assert!(left.abs_diff(100) < 3 && top.abs_diff(100) < 3);
    assert!(right.abs_diff(300) < 3 && bottom.abs_diff(300) < 3);
    window.command("d");
    let at = window.read(|this| this.place((50., 50.)));
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    assert!(window.read(|this| this.outline.is_some()));
    window.keys("escape");
    assert!(window.read(|this| this.outline.is_none()));
}

#[test]
fn a_watermark_waits_for_its_settings() {
    let mut window = Window::with("mark", &[("a.png", 600, 400)]);
    window.run(Cmd::Tool(ToolId::Overlay));
    window.type_into("mark.text", "Olena Koval");
    assert!(preview(&mut window).is_some());
    window.click("Apply");
    assert_eq!(labels(&mut window), ["Watermark and frame"]);
    assert_eq!(
        preview(&mut window),
        None,
        "not a second mark over the first"
    );
    let text = window.read(|this| this.fields.contains_key("mark.text"));
    assert!(text, "the text stays for the next picture");
    window.update(|this, window, cx| {
        let logo = image::RgbaImage::from_pixel(20, 10, image::Rgba([250, 0, 0, 255]));
        this.mark_picture = Some(std::sync::Arc::new(logo));
        this.values.set("mark.kind", Value::Index(1));
        this.set_value("mark.opacity", Value::Number(100.), window, cx);
    });
    window.click("Apply");
    assert_eq!(pixel(&mut window, 300, 200), [250, 0, 0, 255]);
}

#[test]
fn the_wheel_the_pinch_and_the_drag_move_the_view() {
    let mut window = Window::with("zoom", &[("a.png", 4000, 3000), ("b.png", 9, 9)]);
    let fitted = window.read(|this| this.viewport.zoom());
    window.spin(2. * wheel::in_notches(1.), Modifiers::control());
    let zoomed = window.read(|this| this.viewport.zoom());
    assert!((zoomed / fitted - 1.44).abs() < 1e-6);
    let before = window.read(|this| this.viewport.origin());
    window.scroll(ScrollDelta::Pixels(point(px(0.), px(-50.))));
    assert!(window.read(|this| this.viewport.origin()).1 < before.1);
    let (a, b) = (
        window.inside("canvas", 0.5, 0.5),
        window.inside("canvas", 0.4, 0.5),
    );
    let before = window.read(|this| this.viewport.origin());
    window.drag_right(&[a, b], Modifiers::none());
    assert!(window.read(|this| this.viewport.origin()).0 < before.0);
    window.cx.simulate_event(PinchEvent {
        position: a,
        delta: 0.5,
        ..Default::default()
    });
    window.settle();
    assert!(window.read(|this| this.viewport.zoom()) > zoomed * 1.4);
    window.double_click(a);
    assert_eq!(window.read(|this| this.viewport.zoom()), 1.);
    window.double_click(a);
    assert_eq!(window.read(|this| this.viewport.fit()), Fit::Whole);
    assert!(window.is_drawn("zoom"), "the zoom stands as a number too");

    // The number was drawn before the canvas had its new size, so the window
    // is drawn once more.
    window.run(Cmd::ZoomFit);
    let told = std::rc::Rc::new(std::cell::Cell::new(0.));
    let (last, workbench) = (told.clone(), window.workbench.clone());
    let _watching = window.cx.update(|_, cx| {
        cx.observe(&workbench, move |workbench, cx| {
            last.set(workbench.read(cx).viewport.zoom());
        })
    });
    let whole = window.read(|this| this.viewport.zoom());
    window
        .workbench
        .update_in(&mut window.cx, |this, window, cx| {
            this.run(Cmd::Info, window, cx);
        });
    window.cx.run_until_parked();
    assert!(
        window.read(|this| this.viewport.zoom()) < whole,
        "less room"
    );
    assert_eq!(told.get(), window.read(|this| this.viewport.zoom()));
    window.click("ZoomIn");
    window.click("ZoomOut");
    window.run(Cmd::ZoomWidth);
    assert_eq!(window.read(|this| this.viewport.fit()), Fit::Width);
    window.run(Cmd::ZoomHeight);
    window.update(|this, _, _| this.settings.mouse_wheel = Wheel::Zoom);
    let before = window.read(|this| this.viewport.zoom());
    window.spin(-1., Modifiers::none());
    assert!(window.read(|this| this.viewport.zoom()) < before);
    assert_eq!(window.name(), "a.png");
}

#[test]
fn only_the_tiles_in_view_are_kept() {
    let mut window = Window::with("tiles", &[("a.png", 6000, 4000)]);
    let tiles = |window: &mut Window| window.read(|this| this.document().unwrap().tiles.len());
    let fitted = tiles(&mut window);
    assert!(fitted > 0 && fitted < 40, "{fitted}");
    window.command("1");
    for _ in 0..40 {
        window.scroll(ScrollDelta::Pixels(point(px(-300.), px(-120.))));
    }
    assert!(tiles(&mut window) < 200);
    window.run(Cmd::FlipHorizontal);
    assert!(tiles(&mut window) < 40, "an edit starts the tiles anew");
}

#[test]
fn resize_keeps_proportions_and_refuses_nonsense() {
    let mut window = Window::with("resize", &[("a.png", 400, 200)]);
    window.click("Resize");
    assert_eq!(
        window.read(|this| this.dialog.clone()),
        Some(Dialog::Resize)
    );
    window.type_into("resize.width", "100");
    let height = |window: &mut Window| {
        window
            .workbench
            .read_with(&window.cx, |this, cx| this.field_text("resize.height", cx))
    };
    assert_eq!(height(&mut window), "50");
    window.type_into("resize.height", "0");
    window.keys("enter");
    assert!(window.read(|this| this.dialog_error.is_some()));
    window.click("resize.unit.1");
    assert_eq!(height(&mut window), "100");
    window.type_into("resize.height", "25");
    window.keys("enter");
    assert_eq!(window.size(), (100, 50));
    assert_eq!(window.read(|this| this.dialog.clone()), None);
}

#[test]
fn the_canvas_grows_from_the_chosen_corner() {
    let mut window = Window::with("canvas", &[("a.png", 40, 20)]);
    window.run(Cmd::CanvasSize);
    window.type_into("canvas.width", "60");
    window.click("canvas.place.0");
    window.click("canvas.fill.1");
    window.click("Change size");
    assert_eq!(window.size(), (60, 20));
    let (corner, new) = window.read(|this| {
        let pixels = this.document().unwrap().stack().flat();
        (*pixels.get_pixel(1, 0), *pixels.get_pixel(59, 0))
    });
    assert_eq!(corner.0, [1, 0, 0, 255]);
    assert_eq!(new, window.read(|this| this.background));
    window.run(Cmd::CanvasSize);
    window.type_into("canvas.height", "many");
    window.keys("enter");
    assert!(window.read(|this| this.dialog_error.is_some()));
}

#[test]
fn settings_work_at_once_and_are_saved() {
    let mut window = Window::with("settings", &[("a.png", 4000, 200)]);
    window.command(",");
    window.click("settings.theme.1");
    let body = window.cx.update(|_, cx| theme::palette(cx).body);
    assert_eq!(body, theme::LIGHT.body);
    window.click("settings-page.1");
    window.click("settings.open.1");
    window.click("settings.wheel.1");
    window.click("settings.pixels");
    window.click("settings.repeat");
    window.click("settings.shuffle");
    let at = window.inside("settings.seconds", 0.999, 0.5);
    window.drag(&[at, at], Modifiers::none());
    for page in ["settings-page.2", "settings-page.3", "settings-page.4"] {
        window.click(page);
    }
    window.click("Done");
    let saved = Settings::load(&window.folder.0.join("settings.json"));
    assert_eq!(
        saved,
        Settings {
            appearance: Appearance::Light,
            mouse_wheel: Wheel::Zoom,
            open_zoom: OpenZoom::Actual,
            pixel_grid: false,
            slideshow_seconds: 60.,
            slideshow_repeat: false,
            slideshow_shuffle: true,
            window: window.read(|this| this.settings.window),
            ..Settings::default()
        }
    );
    let path = window.folder.0.join("a.png");
    window.open(path.clone());
    assert_eq!(window.read(|this| this.viewport.zoom()), 1.);
    window.update(|this, _, _| this.settings.open_zoom = OpenZoom::Keep);
    window.run(Cmd::ZoomIn);
    window.open(path);
    assert_eq!(window.read(|this| this.viewport.zoom()), 1.5);
}

/// The window opens again as it was closed, and a slideshow is no state to
/// come back to.
#[test]
fn the_window_keeps_its_place_for_the_next_start() {
    let mut window = Window::with("place", &[("a.png", 40, 30), ("b.png", 40, 30)]);
    let kept = |window: &mut Window| {
        let saved = Settings::load(&window.folder.0.join("settings.json"));
        saved.window.map(|frame| (frame.width, frame.height))
    };
    window.cx.simulate_resize(size(px(1111.), px(777.)));
    window.settle();
    assert_ne!(kept(&mut window), Some((1111., 777.)), "not while it moves");
    window
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    window.settle();
    assert_eq!(kept(&mut window), Some((1111., 777.)));
    window.run(Cmd::Slideshow);
    window.cx.simulate_resize(size(px(1920.), px(1080.)));
    window.settle();
    assert!(window.update(|this, window, cx| this.may_close(window, cx)));
    assert_eq!(kept(&mut window), Some((1111., 777.)), "as before the show");
}

#[test]
fn a_slideshow_goes_through_the_folder() {
    let mut window = Window::with("slides", &[("a.png", 9, 9), ("b.png", 9, 9)]);
    window.keys("f5");
    assert!(window.read(|this| this.slideshow.is_some()));
    assert!(
        !window.is_drawn("Editor"),
        "full screen shows the picture only"
    );
    window.pass(Duration::from_millis(4100));
    assert_eq!(window.name(), "b.png");
    window.update(|this, _, _| this.settings.slideshow_repeat = false);
    window.pass(Duration::from_millis(4100));
    assert!(
        window.read(|this| this.slideshow.is_none()),
        "stops at the end"
    );
    window.update(|this, _, _| this.settings.slideshow_shuffle = true);
    window.run(Cmd::Slideshow);
    window.pass(Duration::from_millis(4100));
    assert_eq!(window.name(), "a.png", "the only other one");
    window.keys("escape");
    assert!(window.read(|this| this.slideshow.is_none()) && window.is_drawn("Editor"));
    window.keys("f11");
    assert!(!window.is_drawn("Editor"));
    window.keys("escape");
    assert!(window.is_drawn("Editor"));
}

#[test]
fn a_lone_picture_says_there_is_nowhere_to_go() {
    let mut window = Window::with("lone", &[("a.png", 9, 9)]);
    window.keys("pagedown");
    assert_eq!(window.notice(), "This is the only picture in the folder");
    window.run(Cmd::Slideshow);
    assert!(window.notice().starts_with("A slideshow needs"));
}

/// A GIF of three frames, a tenth of a second each.
pub(super) fn animation(folder: &Folder) -> PathBuf {
    let path = folder.0.join("a.gif");
    let mut encoder = image::codecs::gif::GifEncoder::new(std::fs::File::create(&path).unwrap());
    for side in [4, 5, 6] {
        let frame = image::Frame::from_parts(
            image::RgbaImage::from_pixel(8, 8, image::Rgba([side * 40, 0, 0, 255])),
            0,
            0,
            image::Delay::from_numer_denom_ms(100, 1),
        );
        encoder.encode_frame(frame).unwrap();
    }
    path
}

#[test]
fn an_animation_plays_stops_and_steps() {
    let mut window = Window::new("animation", Settings::default());
    let path = animation(&window.folder);
    window.open(path);
    let frame = |window: &mut Window| window.read(|this| this.document().unwrap().frame);
    assert!(window.read(|this| this.document().unwrap().picture.kind == Kind::Animation));
    window.pass(Duration::from_millis(101));
    assert_eq!(frame(&mut window), 1);
    window.keys("space");
    window.pass(Duration::from_millis(500));
    assert_eq!(frame(&mut window), 1, "paused");
    window.click("FrameForward");
    assert_eq!(frame(&mut window), 2);
    window.keys(".");
    assert_eq!(frame(&mut window), 0, "around the end");
    window.click("FrameBack");
    assert_eq!(frame(&mut window), 2);
    let start = window.inside("frames.at", 0., 0.5);
    window.drag(&[start, start], Modifiers::none());
    assert_eq!(frame(&mut window), 0);
    window.click("1x speed");
    window.click("PlayPause");
    window.pass(Duration::from_millis(51));
    assert_eq!(frame(&mut window), 1, "twice as fast");
}

#[test]
fn two_pictures_are_compared() {
    let mut window = Window::with(
        "compare",
        &[("a.png", 400, 300), ("b.png", 400, 300), ("c.png", 9, 9)],
    );
    window.run(Cmd::Difference);
    assert!(window.notice().starts_with("Pick a second picture"));
    let compare = |window: &mut Window, name: &str| {
        let path = window.folder.0.join(name);
        window.update(|this, window, cx| this.start_compare(path, window, cx));
    };
    compare(&mut window, "b.png");
    assert!(window.is_drawn("Stop comparing"));
    let (a, b) = (
        window.inside("canvas", 0.7, 0.5),
        window.inside("canvas", 0.75, 0.5),
    );
    window.hover(a);
    let alt = Modifiers {
        alt: true,
        ..Modifiers::none()
    };
    window.drag(&[a, b], alt);
    assert!(window.read(|this| this.compare.as_ref().unwrap().offset.0) > 1.);
    window.drag(&[a, b], Modifiers::none());
    window.click("Difference");
    assert!(window.read(|this| this.compare.as_ref().unwrap().difference.is_some()));
    window.click("Side by side");
    compare(&mut window, "c.png");
    window.click("Difference");
    assert!(
        window
            .notice()
            .starts_with("The difference needs two pictures of one size")
    );
    compare(&mut window, "gone.png");
    assert_eq!(
        window.notice(),
        "gone.png is gone. The file was moved, renamed or deleted. Open it from its new place."
    );
    window.keys("escape");
    assert!(window.read(|this| this.compare.is_none()));
}

#[test]
fn a_file_that_does_not_open_says_why_and_offers_the_next() {
    let mut window = Window::new("broken", Settings::default());
    window.folder.picture("b.png", 9, 9);
    let broken = window.folder.0.join("a.png");
    std::fs::write(&broken, "not a picture").unwrap();
    window.open(broken);
    window.update(|this, _, _| this.info = true);
    assert!(window.is_drawn("sub-panel"), "Info asks for a picture");
    assert!(
        window.read(|this| matches!(&this.shown, Shown::Failed(e) if e.what.contains("a.png")))
    );
    window.click("Next picture");
    assert_eq!(window.name(), "b.png");
}

#[test]
fn the_save_dialog_counts_the_size_of_the_file_it_writes() {
    let mut window = Window::with("save", &[("a.png", 120, 90)]);
    window.command("s");
    let counted = |window: &mut Window| window.read(|this| this.counted.unwrap().1);
    let png = counted(&mut window).unwrap();
    window.update(|this, window, cx| this.set_value("save.format", Value::Index(0), window, cx));
    let fine = counted(&mut window).unwrap();
    let low = window.inside("save.jpeg.quality", 0.1, 0.5);
    window.drag(&[low, low], Modifiers::none());
    let small = counted(&mut window).unwrap();
    assert!(small < fine && png > 0);
    window.type_into("save.name", "  ");
    window.keys("enter");
    let error = |window: &mut Window| window.read(|this| this.dialog_error.clone().unwrap());
    assert_eq!(error(&mut window), "Give the file a name.");
    window.type_into("save.name", "a/b");
    window.keys("enter");
    assert!(error(&mut window).starts_with("A name can't"));
    window.type_into("save.name", "pier.jpeg");
    window.keys("enter");
    assert_eq!(window.notice(), "Saved pier.jpg");
    let file = std::fs::read(window.folder.0.join("pier.jpg")).unwrap();
    assert_eq!(file.len() as u64, small);
    assert_eq!(
        window.name(),
        "pier.jpg",
        "the saved file is the open one now"
    );
    assert_eq!(window.read(|this| this.siblings.files().len()), 2);
}

#[test]
fn the_buttons_of_a_dialog_take_the_mouse() {
    let mut window = Window::with("dialog-buttons", &[("a.png", 60, 40)]);
    window.run(Cmd::Save);
    window.type_into("save.name", "b");
    window.click("Save");
    assert_eq!(window.notice(), "Saved b.png");
    window.run(Cmd::Resize);
    window.type_into("resize.width", "30");
    window.click("Resize");
    assert_eq!(window.read(|this| this.picture_size()), Some((30, 20)));
    window.run(Cmd::CanvasSize);
    window.type_into("canvas.width", "50");
    window.click("Change size");
    assert_eq!(window.read(|this| this.picture_size()), Some((50, 20)));
}

#[test]
fn saving_asks_before_it_takes_another_file_s_place() {
    let mut window = Window::with("replace", &[("a.png", 60, 40), ("b.png", 60, 40)]);
    window.run(Cmd::FlipHorizontal);
    window.command("s");
    window.type_into("save.name", "b");
    window.keys("enter");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert!(error.starts_with("b.png is in this folder already"));
    let before = std::fs::read(window.folder.0.join("b.png")).unwrap();
    window.keys("enter");
    assert_eq!(window.notice(), "Saved b.png");
    assert_ne!(
        std::fs::read(window.folder.0.join("b.png")).unwrap(),
        before
    );
    assert!(!window.read(Workbench::is_changed));

    window.run(Cmd::FlipHorizontal);
    window.command("s");
    window.keys("enter");
    assert_eq!(
        window.notice(),
        "Saved b.png",
        "its own file needs no question"
    );
    window.command("z");
    assert!(
        window.read(Workbench::is_changed),
        "undo leads away from the file"
    );
}

#[test]
fn save_as_goes_where_the_system_s_dialog_says() {
    let mut window = Window::with("save-as", &[("a.png", 60, 40)]);
    window.run(Cmd::SaveAs);
    window.keys("enter");
    assert_eq!(window.name(), "a.png", "the dialog was cancelled");
    let folder = window.folder.0.join("elsewhere");
    std::fs::create_dir(&folder).unwrap();
    super::files::answer(folder.join("pier"));
    window.run(Cmd::SaveAs);
    window.keys("enter");
    assert_eq!(window.notice(), "Saved pier.png");
    assert!(folder.join("pier.png").exists());
    super::files::answer(window.folder.0.join("gone/pier.png"));
    window.run(Cmd::SaveAs);
    window.keys("enter");
    assert!(
        window
            .notice()
            .starts_with("The folder of pier.png is gone")
    );
}

#[test]
fn unsaved_changes_are_saved_on_the_way_to_the_next_picture() {
    let mut window = Window::with("on-the-way", &[("a.png", 60, 40), ("b.png", 50, 30)]);
    window.run(Cmd::RotateLeft);
    window.keys("pagedown");
    window.click("Save...");
    window.keys("enter");
    assert_eq!(window.name(), "b.png");
    let saved = image::open(window.folder.0.join("a.png")).unwrap();
    assert_eq!((saved.width(), saved.height()), (40, 60));
}

#[test]
fn a_jpeg_only_turned_keeps_its_own_blocks() {
    let mut window = Window::with("turned", &[("a.jpg", 64, 48)]);
    window.run(Cmd::RotateRight);
    window.command("s");
    window.keys("enter");
    assert_eq!(window.notice(), "Saved a.jpg without encoding it again");
    window.run(Cmd::Tool(ToolId::Crop));
    window.update(|this, _, _| {
        let frame = this.crop.as_mut().unwrap();
        (frame.left, frame.top) = (19., 21.);
    });
    window.keys("enter");
    let size = window.read(|this| this.picture_size().unwrap());
    assert_eq!(size, (48 - 16, 64 - 16), "out to whole blocks");
    window.command("s");
    window.keys("enter");
    assert_eq!(window.notice(), "Saved a.jpg without encoding it again");
    window.run(Cmd::SelectAll);
    window.run(Cmd::FillSelection);
    window.command("s");
    window.keys("enter");
    assert_eq!(window.notice(), "Saved a.jpg");
}

#[test]
fn one_frame_is_saved_as_a_picture_of_its_own() {
    let mut window = Window::new("frame", Settings::default());
    let path = window.folder.0.join("wave.gif");
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new(file);
    for side in [1u8, 2] {
        let pixels = image::RgbaImage::from_pixel(20, 10, image::Rgba([side * 90, 0, 0, 255]));
        encoder.encode_frame(image::Frame::new(pixels)).unwrap();
    }
    drop(encoder);
    window.open(path.clone());
    window.run(Cmd::FrameForward);
    window.command("s");
    window.keys("enter");
    assert_eq!(window.name(), "wave.gif", "the animation stays open");
    let frame = image::open(window.folder.0.join("wave-2.gif"))
        .unwrap()
        .into_rgba8();
    assert!(frame.get_pixel(5, 5).0[0].abs_diff(180) < 4);
    window.run(Cmd::SaveFrame);
    window.type_into("save.name", "wave");
    window.keys("enter");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert!(error.starts_with("wave.gif has several frames"));
    assert_eq!(window.read(|this| this.document().unwrap().frames.len()), 2);
}

#[test]
fn a_picture_saved_as_a_frame_keeps_its_changes_for_its_own_file() {
    let mut window = Window::with("still-frame", &[("a.png", 40, 30)]);
    window.run(Cmd::RotateRight);
    window.run(Cmd::SaveFrame);
    window.type_into("save.name", "copy");
    window.keys("enter");
    assert_eq!(window.notice(), "Saved copy.png");
    assert_eq!(window.name(), "a.png");
    assert!(
        window.read(Workbench::is_changed),
        "a.png itself is not turned yet"
    );
}

#[test]
fn a_file_with_deeper_colors_asks_before_it_is_saved_over() {
    let mut window = Window::new("deep-save", Settings::default());
    let path = window.folder.0.join("deep.png");
    image::DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
        40,
        30,
        image::Rgba([1000u16, 2000, 3000, 65535]),
    ))
    .save(&path)
    .unwrap();
    window.open(path);
    window.run(Cmd::RotateRight);
    window.command("s");
    window.click("Save");
    let asked = window.read(|this| this.dialog_error.clone()).unwrap();
    assert!(asked.starts_with("deep.png has deeper colors"), "{asked}");
    window.click("Save");
    assert_eq!(window.notice(), "Saved deep.png");
    assert!(!window.read(Workbench::is_changed));
    assert!(!window.read(|this| this.document().unwrap().picture.reduced));
}

#[test]
fn the_fields_go_into_the_file_at_once_or_with_the_changes() {
    use crate::picture::details::Details;
    let mut window = Window::with("fields", &[("a.jpg", 64, 48)]);
    let path = window.folder.0.join("a.jpg");
    let read = || Details::read(&std::fs::read(&path).unwrap()).fields();
    window.run(Cmd::EditMetadata);
    window.type_into("meta.author", "Olena Koval");
    window.type_into("meta.taken", "yesterday");
    window.keys("enter");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert!(error.starts_with("Write the date like"));
    window.type_into("meta.taken", "2026-6-14");
    window.type_into("meta.latitude", "50.45");
    window.keys("enter");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert!(error.starts_with("A place is two numbers"));
    window.type_into("meta.longitude", "30,52");
    window.keys("enter");
    assert_eq!(window.notice(), "The fields are saved in the file");
    let fields = read();
    assert_eq!(
        (fields.author.as_str(), fields.taken.as_str()),
        ("Olena Koval", "2026-06-14 00:00:00")
    );
    assert!(fields.place.is_some() && !window.read(Workbench::is_changed));

    window.run(Cmd::FlipVertical);
    window.run(Cmd::EditMetadata);
    window.type_into("meta.title", "Podil");
    window.keys("enter");
    assert!(
        window
            .notice()
            .starts_with("The fields go into the file when")
    );
    assert_eq!(read().title, "");
    window.command("s");
    window.keys("enter");
    assert_eq!(read().title, "Podil");
    let rows = window.read(|this| this.document().unwrap().picture.rows());
    assert!(
        rows.iter()
            .any(|(name, value)| name == "Title" && value == "Podil")
    );

    let mut window = Window::with("fields-bmp", &[("a.bmp", 20, 20)]);
    window.run(Cmd::EditMetadata);
    window.type_into("meta.title", "Podil");
    window.keys("enter");
    assert!(
        window
            .notice()
            .starts_with("BMP files don't take the fields")
    );
    assert!(window.read(Workbench::is_changed));
}

#[test]
fn the_print_resolution_is_part_of_the_file() {
    use crate::picture::details::Details;
    let mut window = Window::with("dpi", &[("a.png", 60, 40)]);
    window.run(Cmd::Resize);
    window.type_into("resize.dpi", "0");
    window.keys("enter");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert!(error.starts_with("The print resolution"));
    window.type_into("resize.dpi", "72");
    window.keys("enter");
    assert_eq!(window.read(|this| this.picture_size()), Some((60, 40)));
    assert!(window.read(Workbench::is_changed));
    window.command("s");
    window.keys("enter");
    let file = std::fs::read(window.folder.0.join("a.png")).unwrap();
    assert_eq!(Details::read(&file).dpi.map(f32::round), Some(72.));
}

#[test]
fn a_wide_picture_is_painted_and_read_in_the_screen_s_colours() {
    use crate::picture::details::Details;
    let mut window = Window::new("wide", Settings::default());
    let path = window.folder.picture("a.png", 300, 200);
    let details = Details {
        icc: Some(std::sync::Arc::new(
            moxcms::ColorProfile::new_display_p3().encode().unwrap(),
        )),
        ..Details::default()
    };
    let file = details
        .write(std::fs::read(&path).unwrap(), (300, 200))
        .unwrap();
    std::fs::write(&path, file).unwrap();
    window.open(path.clone());
    window.run(Cmd::Info);
    assert!(window.is_drawn("sub-panel"));
    window.run(Cmd::Info);
    window.update(|this, _, _| this.foreground = image::Rgba([200, 60, 40, 255]));
    window.run(Cmd::SelectAll);
    window.run(Cmd::FillSelection);
    let kept = pixel(&mut window, 10, 10);
    assert!(kept[0] < 195 && kept[1] > 60, "P3 needs less red: {kept:?}");
    window.command("d");
    window.update(|this, _, _| this.foreground = image::Rgba([0, 0, 0, 255]));
    window.keys("i");
    let at = window.inside("canvas", 0.5, 0.5);
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    let picked = window.read(|this| this.foreground.0);
    let near = picked
        .iter()
        .zip([200u8, 60, 40, 255])
        .all(|(a, b)| a.abs_diff(b) <= 2);
    assert!(near, "{picked:?}");
    window.command("s");
    window.keys("enter");
    let saved = Details::read(&std::fs::read(&path).unwrap());
    assert_eq!(saved.icc, details.icc, "the profile stays with the picture");
}

#[test]
fn guides_come_out_of_the_rulers_and_hold_a_selection() {
    let mut window = Window::with("guides", &[("a.png", 600, 400)]);
    assert!(!window.is_drawn("ruler-top"));
    window.run(Cmd::Rulers);
    window.run(Cmd::Tool(ToolId::Hand));
    let guides = |window: &mut Window| window.read(|this| this.document().unwrap().guides.clone());
    let ruler = window.inside("ruler-left", 0.5, 0.5);
    let to = window.read(|this| this.place((200., 100.)));
    window.drag(&[ruler, to], Modifiers::none());
    let ruler = window.inside("ruler-top", 0.5, 0.5);
    let to = window.read(|this| this.place((300., 150.)));
    window.drag(&[ruler, to], Modifiers::none());
    let list = guides(&mut window);
    assert!((list[0].at - 200.).abs() <= 1. && list[0].upright);
    assert!((list[1].at - 150.).abs() <= 1. && !list[1].upright);

    window.keys("m");
    let from = window.read(|this| this.place((202., 152.)));
    let to = window.read(|this| this.place((400., 300.)));
    window.drag(&[from, to], Modifiers::none());
    let (left, top, ..) = selected(&mut window).unwrap();
    assert_eq!((f64::from(left), f64::from(top)), (list[0].at, list[1].at));
    window.run(Cmd::Guides);
    window.drag(&[from, to], Modifiers::none());
    let (left, ..) = selected(&mut window).unwrap();
    assert_ne!(f64::from(left), list[0].at, "nothing holds it now");
    window.run(Cmd::Guides);

    window.run(Cmd::Tool(ToolId::Move));
    let from = window.read(|this| this.place((200., 350.)));
    let beside = window.read(|this| this.place((-5., 350.)));
    window.drag(&[from, beside], Modifiers::none());
    assert_eq!(guides(&mut window).len(), 1, "let go beside the picture");
}

#[test]
fn the_button_puts_rulers_on_all_four_sides() {
    let mut window = Window::with("rulers", &[("a.png", 600, 400)]);
    let before = window.place("canvas");
    window.click("Rulers");
    let canvas = window.place("canvas");
    let [top, left, bottom, right] =
        ["ruler-top", "ruler-left", "ruler-bottom", "ruler-right"].map(|side| window.place(side));
    assert_eq!(top.bottom(), canvas.top());
    assert_eq!(bottom.top(), canvas.bottom());
    assert_eq!(left.right(), canvas.left());
    assert_eq!(right.left(), canvas.right());
    assert!(canvas.size.width < before.size.width && canvas.size.height < before.size.height);

    // In the viewer too a guide comes out of each, and goes again.
    let guides = |window: &mut Window| window.read(|this| this.document().unwrap().guides.clone());
    for (ruler, to) in [("ruler-right", (500., 90.)), ("ruler-bottom", (90., 300.))] {
        let from = window.place(ruler).center();
        let to = window.read(|this| this.place(to));
        window.drag(&[from, to], Modifiers::none());
    }
    let list = guides(&mut window);
    assert!((list[0].at - 500.).abs() <= 1. && list[0].upright);
    assert!((list[1].at - 300.).abs() <= 1. && !list[1].upright);
    let from = window.read(|this| this.place((500., 50.)));
    let beside = window.read(|this| this.place((640., 50.)));
    window.drag(&[from, beside], Modifiers::none());
    assert_eq!(guides(&mut window).len(), 1);

    window.click("Rulers");
    assert!(!window.is_drawn("ruler-right") && window.place("canvas") == before);
}

#[test]
fn edit_is_the_first_icon_of_the_toolbar() {
    let mut window = Window::with("edit-first", &[("a.png", 60, 40)]);
    let (edit, open) = (window.place("Editor"), window.place("Open"));
    assert!(edit.right() < open.left() && edit.size == open.size);
    assert!(window.place("Compare").right() < window.place("Rulers").right());
    window.click("Editor");
    assert!(window.read(|this| this.editor));
    window.click("Editor");
    assert!(!window.read(|this| this.editor));
}

#[test]
fn moved_pixels_stop_at_the_middle_of_the_picture() {
    let mut window = Window::with("hold-move", &[("a.png", 600, 400)]);
    window.update(|this, window, cx| {
        let mask = crate::engine::mask::Mask::rectangle((600, 400), (100., 100., 200., 200.));
        this.select("Select", Some(mask), window, cx);
    });
    window.keys("v");
    let from = window.read(|this| this.place((150., 150.)));
    let to = window.read(|this| this.place((303., 153.)));
    window.drag(&[from, to], Modifiers::none());
    let edges = window.read(|this| this.lifted.as_ref().unwrap().floating.edges());
    assert_eq!((edges.0, edges.2), (250., 350.));
}

#[test]
fn the_grid_has_the_step_of_the_settings() {
    let mut window = Window::with("grid", &[("a.png", 600, 400)]);
    window.run(Cmd::Grid);
    window.update(|this, window, cx| {
        this.set_value("settings.grid", Value::Number(50.), window, cx);
    });
    let held = window.read(|this| this.held((148., 203.)));
    assert_eq!(held, (150., 200.));
    let saved = Settings::load(&window.folder.0.join("settings.json"));
    assert!(saved.grid && saved.grid_step == 50.);
}

#[test]
fn drawing_past_the_edge_brings_the_picture_along() {
    let mut window = Window::with("edge", &[("a.png", 4000, 3000)]);
    window.run(Cmd::ZoomActual);
    window.keys("m");
    let canvas = window.place("canvas");
    let from = canvas.center();
    let past = point(canvas.right() + px(40.), canvas.center().y + px(90.));
    window
        .cx
        .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    window
        .cx
        .simulate_mouse_move(past, MouseButton::Left, Modifiers::none());
    let before = window.read(|this| this.viewport.origin().0);
    for _ in 0..10 {
        window.pass(Duration::from_millis(16));
    }
    let after = window.read(|this| this.viewport.origin().0);
    assert!(after < before - 50., "{before} {after}");
    window
        .cx
        .simulate_mouse_up(past, MouseButton::Left, Modifiers::none());
    window.settle();
    let width = selected(&mut window)
        .map(|(left, _, right, _)| right - left)
        .unwrap();
    assert!(width > 700, "{width}");
}

#[test]
fn swatches_are_taken_changed_imported_and_saved() {
    use super::palettes::{Deed, Swatch};
    let mut window = Window::with("palette", &[("a.png", 64, 48)]);
    window.without_layers();
    window.keys("i");
    let colours = |window: &mut Window| window.read(Workbench::colours);
    let standard = colours(&mut window);
    window.click("swatch.16");
    assert_eq!(window.read(|this| this.foreground), standard[16]);
    let mut change = |index, deed| {
        window.update(|this, _, cx| this.change_swatch(&Swatch(index, deed), cx));
    };
    change(0, Deed::Replace);
    change(0, Deed::Add);
    change(1, Deed::Remove);
    let changed = colours(&mut window);
    assert_eq!(
        (changed.len(), changed[0], changed[31]),
        (32, standard[16], standard[16])
    );
    assert_eq!(changed[1], standard[2]);

    let path = window.folder.0.join("mine.gpl");
    super::files::answer(path.clone());
    window.run(Cmd::SavePalette);
    assert_eq!(window.notice(), "The palette is saved");
    window.update(|this, _, cx| this.change_swatch(&Swatch(0, Deed::Standard), cx));
    assert_eq!(colours(&mut window), standard);
    super::files::answer(path);
    window.run(Cmd::ImportPalette);
    assert_eq!(window.notice(), "Imported 32 colors");
    assert_eq!(colours(&mut window), changed);
    super::files::answer(window.folder.0.join("a.png"));
    window.run(Cmd::ImportPalette);
    assert!(
        window
            .notice()
            .ends_with("has no colors Pixelforge can read")
    );
    window.run(Cmd::PaletteFromPicture);
    assert_eq!(window.notice(), "The palette has 24 colors of the picture");
    window.run(Cmd::PickFromScreen);
    assert_eq!(window.read(|this| this.foreground.0), [10, 20, 30, 255]);
}

#[test]
fn a_command_takes_the_keys_it_is_given() {
    let mut window = Window::with("keys", &[("a.png", 60, 40)]);
    window.run(Cmd::Settings);
    window.click("settings-page.3");
    window.click("key.Open");
    window.keys("escape");
    assert!(window.read(|this| this.dialog.is_some() && this.recording.is_none()));
    let give = |window: &mut Window, cmd: Cmd, keys: &str| {
        window.update(|this, gpui_window, cx| this.record_keys(cmd, gpui_window, cx));
        window.keys(keys);
    };
    give(&mut window, Cmd::RotateHalf, "f7");
    give(&mut window, Cmd::FlipVertical, "b");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert_eq!(error, "Brush has no key now.");
    give(&mut window, Cmd::FlipHorizontal, "enter");
    let error = window.read(|this| this.dialog_error.clone().unwrap());
    assert!(error.starts_with("Dialogs need this key"));
    give(&mut window, Cmd::Info, "backspace");
    window.keys("escape");
    window.keys("f7");
    window.keys("b");
    assert_eq!(
        labels(&mut window),
        ["Rotate 180 degrees", "Flip vertically"]
    );
    window.command("i");
    assert!(!window.read(|this| this.info));
    window.run(Cmd::Settings);
    window.click("settings-page.3");
    window.click("Standard keys");
    window.keys("escape");
    window.keys("b");
    assert_eq!(window.read(|this| this.tool), ToolId::Brush);
    assert!(window.read(|this| this.settings.keys.is_empty()));
}

/// A picture with one clear subject: a dark jar on a light table.
pub(super) fn jar() -> image::RgbaImage {
    image::RgbaImage::from_fn(320, 240, |x, y| {
        let (dx, dy) = ((f64::from(x) - 160.) / 50., (f64::from(y) - 130.) / 70.);
        let shade = (y / 8) as u8;
        if dx.powi(4) + dy.powi(4) < 1. {
            image::Rgba([40 + (x / 8) as u8, 60, 90, 255])
        } else {
            image::Rgba([205 + shade, 200 + shade, 190 + shade, 255])
        }
    })
}

pub(super) fn with_jar(name: &str) -> Window {
    let mut window = Window::with(name, &[("a.png", 320, 240)]);
    window.update(|this, window, cx| {
        let whole = crate::engine::Area::whole(320, 240);
        this.patch("Test", whole, &jar(), window, cx);
    });
    window
}

#[test]
fn a_subject_is_cut_out_and_its_settings_still_count() {
    use crate::engine::ai::Model;
    if !Model::CutoutFast.is_there() {
        return;
    }
    let mut window = with_jar("cutout");
    window.without_layers();
    window.run(Cmd::Tool(ToolId::Cutout));
    window.update(|this, window, cx| {
        this.set_value("cutout.model", Value::Index(1), window, cx);
        this.set_value("cutout.hair", Value::On(false), window, cx);
    });
    window.run(Cmd::CutOut);
    assert_eq!(labels(&mut window), ["Test", "Cut out"]);
    assert_eq!(pixel(&mut window, 10, 10)[3], 0);
    assert_eq!(pixel(&mut window, 160, 130)[3], 255);
    window.update(|this, window, cx| {
        this.set_value("cutout.result", Value::Index(1), window, cx);
    });
    let background = window.read(|this| this.background.0);
    assert_eq!(pixel(&mut window, 10, 10), background);
    assert_eq!(labels(&mut window), ["Test", "Cut out"], "still one step");

    let from = window.read(|this| this.place((30., 30.)));
    let to = window.read(|this| this.place((60., 30.)));
    window.drag(&[from, to], Modifiers::none());
    assert_eq!(
        pixel(&mut window, 45, 30),
        jar().get_pixel(45, 30).0,
        "kept by hand"
    );
    window.click("cutout.brush.1");
    let from = window.read(|this| this.place((150., 130.)));
    let to = window.read(|this| this.place((170., 130.)));
    window.drag(&[from, to], Modifiers::none());
    assert_eq!(pixel(&mut window, 160, 130), background, "removed by hand");
    window.command("z");
    assert_eq!(pixel(&mut window, 10, 10), jar().get_pixel(10, 10).0);
    window.update(|this, window, cx| {
        this.set_value("cutout.threshold", Value::Number(70.), window, cx);
    });
    assert_eq!(labels(&mut window), ["Test"], "a cut taken back stays so");
}

#[test]
fn a_clicked_object_is_selected_and_cut_out() {
    use crate::engine::ai::Model;
    if !Model::ObjectSee.is_there() || !Model::ObjectPoint.is_there() {
        return;
    }
    let mut window = with_jar("click-object");
    window.run(Cmd::Tool(ToolId::Cutout));
    window.click("cutout.what.1");
    window.run(Cmd::CutOut);
    assert_eq!(window.notice(), "Click the object on the picture first");
    let at = window.read(|this| this.place((160., 130.)));
    window.cx.simulate_click(at, Modifiers::none());
    window.settle();
    let (left, top, right, bottom) = selected(&mut window).unwrap();
    assert!(
        left.abs_diff(110) < 8 && right.abs_diff(210) < 8,
        "{left} {right}"
    );
    assert!(
        top.abs_diff(60) < 8 && bottom.abs_diff(200) < 8,
        "{top} {bottom}"
    );
    window.run(Cmd::CutOut);
    assert_eq!(pixel(&mut window, 10, 10)[3], 0);
    assert_eq!(pixel(&mut window, 160, 130)[3], 255);
}

#[test]
fn a_painted_object_is_gone_when_the_brush_is_lifted() {
    use crate::engine::ai::Model;
    if !Model::Inpaint.is_there() {
        return;
    }
    let mut window = with_jar("eraser");
    window.run(Cmd::RemoveObject);
    assert!(window.notice().starts_with("Select the object first"));
    window.run(Cmd::Tool(ToolId::Retouch));
    window.update(|this, window, cx| {
        this.set_value("retouch.size", Value::Number(130.), window, cx);
    });
    let places: Vec<_> = [(150., 100.), (170., 130.), (150., 170.)]
        .map(|at| window.read(|this| this.place(at)))
        .to_vec();
    window.drag(&places, Modifiers::none());
    assert_eq!(labels(&mut window), ["Test", "Remove object"]);
    let table = pixel(&mut window, 160, 130);
    assert!(table[0] > 170, "the table shows: {table:?}");
    assert!(window.read(|this| this.marks.remove.is_none()));
}

#[test]
fn a_whole_picture_is_upscaled_cleaned_and_coloured() {
    use crate::engine::ai::Model;
    let models = [Model::UpscaleDrawing, Model::Denoise, Model::Colorize];
    if !models.iter().all(|model| model.is_there()) {
        return;
    }
    let mut window = Window::with("restore", &[("a.png", 90, 60)]);
    window.run(Cmd::Tool(ToolId::Restore));
    window.run(Cmd::SelectAll);
    window.click("upscale.kind.1");
    window.run(Cmd::Upscale);
    assert_eq!(window.read(|this| this.picture_size()), Some((180, 120)));
    assert_eq!(selected(&mut window), None, "its places mean nothing now");
    window.command("z");
    assert_eq!(selected(&mut window), Some((0, 0, 90, 60)));
    window.command("d");
    window.run(Cmd::Denoise);
    window.run(Cmd::Colorize);
    assert!(window.notice().starts_with("The colors are a guess"));
    let steps = labels(&mut window);
    assert_eq!(steps[steps.len() - 2..], ["Remove noise", "Colorize"]);
}

#[test]
fn a_picture_too_large_is_not_upscaled() {
    let mut window = Window::with("large", &[("a.png", 9000, 4000)]);
    window.update(|this, window, cx| {
        this.set_value("upscale.factor", Value::Index(1), window, cx);
    });
    window.run(Cmd::Upscale);
    assert_eq!(
        window.notice(),
        "The picture would be larger than 200 megapixels"
    );
}

#[test]
fn a_selection_is_saved_and_loaded() {
    let mut window = Window::with("mask-file", &[("a.png", 60, 40), ("b.png", 30, 30)]);
    window.run(Cmd::SaveSelection);
    assert_eq!(window.notice(), "Select something first");
    window.update(|this, window, cx| {
        let mask = crate::engine::mask::Mask::rectangle((60, 40), (5., 6., 25., 26.));
        this.select("Select", Some(mask), window, cx);
    });
    let path = window.folder.0.join("a-selection.png");
    super::files::answer(path.clone());
    window.run(Cmd::SaveSelection);
    assert_eq!(window.notice(), "The selection is saved");
    window.command("d");
    super::files::answer(path.clone());
    window.run(Cmd::LoadSelection);
    assert_eq!(selected(&mut window), Some((5, 6, 25, 26)));
    super::files::answer(window.folder.0.join("b.png"));
    window.run(Cmd::LoadSelection);
    assert!(
        window
            .notice()
            .starts_with("The selection is for a picture of 30x30")
    );
}

/// Every command a menu holds runs without a file dialog of the system.
#[test]
fn every_menu_command_answers() {
    fn commands(menus: &[gpui_kit::Menu]) -> Vec<Cmd> {
        menus
            .iter()
            .flat_map(|menu| menu.items.iter())
            .flat_map(|item| match item {
                gpui_kit::MenuItem::Action { action, .. } => action
                    .as_any()
                    .downcast_ref::<Run>()
                    .map(|Run(cmd)| vec![*cmd])
                    .unwrap_or_default(),
                gpui_kit::MenuItem::Submenu(menu) => commands(std::slice::from_ref(menu)),
                _ => Vec::new(),
            })
            .collect()
    }
    let mut window = Window::with("menus", &[("a.png", 90, 60), ("b.png", 9, 9)]);
    for cmd in commands(&menus::menus(false)) {
        if matches!(cmd, Cmd::Open | Cmd::Compare | Cmd::Close) {
            continue;
        }
        window.update(|this, _, _| this.notice = None);
        window.run(cmd);
        if window.read(|this| this.dialog.is_some()) {
            window.keys("escape");
        }
        assert!(window.read(|this| this.dialog.is_none()), "{cmd:?}");
        window.update(|this, gpui_window, cx| {
            this.stop_slideshow(gpui_window, cx);
            if gpui_window.is_fullscreen() {
                gpui_window.toggle_fullscreen();
            }
        });
    }
}

#[test]
fn a_long_task_shows_and_can_be_cancelled() {
    let mut window = Window::with("task", &[("a.png", 90, 60)]);
    window.update(|this, _, _| {
        this.task = Some(super::Task {
            label: "Upscaling 2x".to_string(),
            done: Some(0.4),
            job: Some(crate::engine::job::Job::default()),
        });
    });
    window.click("cancel-task");
    assert!(window.read(|this| this.task.is_none()));
    assert_eq!(window.notice(), "Cancelled");
}

#[test]
fn a_dropped_file_opens() {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    let mut window = Window::with("drop", &[("a.png", 90, 60)]);
    let other = Folder::new("window-drop-source");
    let path = other.picture("dropped.png", 12, 12);
    let position = window.place("canvas").center();
    window.cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths([path].into_iter().collect()),
    });
    window.cx.simulate_event(FileDropEvent::Submit { position });
    window.settle();
    assert_eq!(window.name(), "dropped.png");
}

fn hold(window: &mut Window, at: Point<Pixels>) {
    window
        .cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    window.settle();
}

fn move_held(window: &mut Window, to: Point<Pixels>) {
    window.cx.simulate_event(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::none(),
    });
    window.settle();
}

fn release(window: &mut Window, at: Point<Pixels>) {
    window
        .cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    window.settle();
}

fn on_picture(window: &mut Window, x: f64, y: f64) -> Point<Pixels> {
    window.read(|this| this.place((x, y)))
}

/// Make the open picture a file of two pages, the second of this size.
fn add_page(window: &mut Window, width: u32, height: u32) {
    window.update(|this, _, cx| {
        let Shown::Picture(document) = &mut this.shown else {
            panic!("a picture is open");
        };
        let pixels = std::sync::Arc::new(crate::testing::coordinates(width, height));
        document
            .frames
            .push(crate::engine::layers::Stack::of(pixels, false));
        document.picture.kind = Kind::Pages;
        cx.notify();
    });
}

fn frame_pixel(window: &mut Window, frame: usize, x: u32, y: u32) -> [u8; 4] {
    window.read(|this| {
        let frames = &this.document().unwrap().frames;
        frames[frame].flat().get_pixel(x, y).0
    })
}

#[test]
fn undo_pressed_while_painting_ends_the_stroke_and_takes_it_back() {
    let mut window = Window::with("stroke-undo", &[("a.png", 600, 400)]);
    window.run(Cmd::RotateLeft);
    window.keys("b");
    let at = on_picture(&mut window, 200., 590.);
    hold(&mut window, at);
    window.command("z");
    // The same place lies under the picture as it was before the turn.
    move_held(&mut window, at);
    release(&mut window, at);
    assert_eq!(window.size(), (400, 600));
    assert_eq!(labels(&mut window), ["Rotate left"]);
}

#[test]
fn a_turn_asked_for_while_painting_comes_after_the_stroke() {
    let mut window = Window::with("stroke-turn", &[("a.png", 600, 400)]);
    window.keys("b");
    let from = on_picture(&mut window, 590., 200.);
    hold(&mut window, from);
    window.run(Cmd::RotateLeft);
    move_held(&mut window, from);
    release(&mut window, from);
    assert_eq!(labels(&mut window), ["Brush", "Rotate left"]);
}

#[test]
fn a_layer_deleted_while_painting_keeps_its_pixels_to_itself() {
    let mut window = Window::with("stroke-delete", &[("a.png", 600, 400)]);
    window.run(Cmd::Layers);
    window.run(Cmd::NewLayer);
    window.keys("b");
    let at = on_picture(&mut window, 300., 200.);
    let before = pixel(&mut window, 300, 200);
    hold(&mut window, at);
    window.run(Cmd::DeleteLayer);
    release(&mut window, at);
    assert_eq!(labels(&mut window), ["New layer", "Brush", "Delete layer"]);
    for _ in 0..3 {
        window.command("z");
    }
    assert_eq!(pixel(&mut window, 300, 200), before);
}

#[test]
fn undo_pressed_while_a_layer_row_is_held_lets_the_row_go() {
    let mut window = Window::with("row-undo", &[("a.png", 600, 400)]);
    window.run(Cmd::Layers);
    window.run(Cmd::NewLayer);
    let row = window.place("layer.1").center();
    hold(&mut window, row);
    window.command("z");
    let below = point(row.x, row.y + px(60.));
    move_held(&mut window, below);
    release(&mut window, below);
    let layers = window.read(|this| this.document().unwrap().stack().layers().len());
    assert_eq!(layers, 1);
}

#[test]
fn escape_while_a_curve_point_is_held_lets_the_point_go() {
    let mut window = Window::with("curve-escape", &[("a.png", 200, 100)]);
    window.run(Cmd::Tool(ToolId::Curves));
    let first = window.inside("curve", 0.3, 0.5);
    hold(&mut window, first);
    release(&mut window, first);
    let second = window.inside("curve", 0.7, 0.5);
    hold(&mut window, second);
    window.keys("escape");
    move_held(&mut window, first);
    release(&mut window, first);
    assert_eq!(window.read(|this| this.curves[0].points().len()), 2);
}

#[test]
fn a_result_that_resets_the_curve_lets_a_held_point_go() {
    let mut window = Window::with("curve-result", &[("a.png", 200, 100)]);
    window.run(Cmd::Tool(ToolId::Curves));
    window.update(|this, window, cx| {
        this.curves[0].grab((0.3, 0.6), 0.02);
        this.curves[0].grab((0.7, 0.8), 0.02);
        this.apply_recipe(window, cx);
        this.drag = Some(Drag::Curve(2));
    });
    let at = window.inside("curve", 0.5, 0.5);
    move_held(&mut window, at);
    assert_eq!(window.read(|this| this.curves[0].points().len()), 2);
}

#[test]
fn a_stroke_held_while_another_picture_is_opened_is_asked_about() {
    let files = [("a.png", 600, 400), ("b.png", 30, 20)];
    let mut window = Window::with("stroke-open", &files);
    let next = window.folder.0.join("b.png");
    window.keys("b");
    let at = on_picture(&mut window, 300., 200.);
    hold(&mut window, at);
    window.open(next);
    assert!(window.read(|this| matches!(this.dialog, Some(Dialog::Unsaved(_)))));
    assert_eq!(labels(&mut window), ["Brush"]);
}

#[test]
fn a_new_picture_comes_with_nothing_held() {
    let files = [("a.png", 60, 40), ("b.png", 30, 20)];
    let mut window = Window::with("held-open", &files);
    let next = window.folder.0.join("b.png");
    window.update(|this, window, cx| {
        this.open(next, window, cx);
        this.drag = Some(Drag::Layer(3));
    });
    assert_eq!(window.read(|this| this.drag), None);
}

#[test]
fn a_selection_stays_behind_on_a_page_of_another_size() {
    let mut window = Window::with("page-selection", &[("a.png", 60, 40)]);
    add_page(&mut window, 600, 400);
    window.command("a");
    window.run(Cmd::FrameForward);
    assert_eq!(selected(&mut window), None);
    window.keys("b");
    let at = on_picture(&mut window, 500., 300.);
    window.drag(&[at, at], Modifiers::none());
    assert_eq!(labels(&mut window), ["Select all", "Brush"]);
}

#[test]
fn undo_does_not_bring_the_selection_of_a_page_of_another_size() {
    let mut window = Window::with("page-undo", &[("a.png", 60, 40)]);
    add_page(&mut window, 600, 400);
    window.command("a");
    window.command("d");
    window.run(Cmd::FrameForward);
    window.command("z");
    assert_eq!(selected(&mut window), None);
    window.keys("b");
    let at = on_picture(&mut window, 500., 300.);
    window.drag(&[at, at], Modifiers::none());
}

#[test]
fn the_crop_frame_starts_anew_on_a_page_of_another_size() {
    let mut window = Window::with("page-crop", &[("a.png", 600, 400)]);
    add_page(&mut window, 60, 40);
    window.run(Cmd::Tool(ToolId::Crop));
    window.run(Cmd::FrameForward);
    let frame = window.read(|this| this.crop);
    assert_eq!(frame, Some(CropFrame::whole(60, 40)));
}

#[test]
fn lifted_pixels_are_put_down_on_their_own_page_before_another_shows() {
    let mut window = Window::with("page-lifted", &[("a.png", 60, 40)]);
    add_page(&mut window, 600, 400);
    window.run(Cmd::Tool(ToolId::Move));
    window.keys("right");
    window.update(|this, window, cx| {
        this.set_value("frames.at", Value::Number(2.), window, cx);
    });
    assert!(window.read(|this| this.lifted.is_none()));
    assert_eq!(labels(&mut window), ["Move"]);
    assert_eq!(frame_pixel(&mut window, 0, 0, 0)[3], 0);
    assert_eq!(frame_pixel(&mut window, 1, 0, 0), [0, 0, 0, 255]);
}

#[test]
fn brush_marks_and_corners_are_dropped_when_the_picture_changes_shape() {
    let mut window = Window::with("shape-marks", &[("a.png", 600, 400)]);
    window.run(Cmd::Tool(ToolId::Cutout));
    let at = on_picture(&mut window, 300., 200.);
    window.drag(&[at, at], Modifiers::none());
    assert!(window.read(|this| this.marks.keep.is_some()));
    window.run(Cmd::RotateLeft);
    assert!(window.read(|this| this.marks.keep.is_none()));
    let low = on_picture(&mut window, 200., 500.);
    window.drag(&[low, low], Modifiers::none());
    window.command("z");
    assert!(window.read(|this| this.marks.keep.is_none()));

    window.run(Cmd::Tool(ToolId::Warp));
    window.run(Cmd::PerspectiveCorners);
    window.run(Cmd::RotateLeft);
    assert!(window.read(|this| this.quad.is_none()));
}

#[test]
fn a_stroke_on_an_animation_stops_it_and_stays_on_its_frame() {
    let mut window = Window::new("animation-stroke", Settings::default());
    let path = animation(&window.folder);
    window.open(path);
    let original = [0, 1, 2].map(|frame| frame_pixel(&mut window, frame, 6, 6));
    window.keys("b");
    let (from, to) = (
        on_picture(&mut window, 1., 1.),
        on_picture(&mut window, 6., 6.),
    );
    hold(&mut window, from);
    window.pass(Duration::from_millis(500));
    move_held(&mut window, to);
    release(&mut window, to);
    let now = window.read(|this| {
        let document = this.document().unwrap();
        (document.frame, document.playing)
    });
    assert_eq!(now, (0, false));
    assert_ne!(frame_pixel(&mut window, 0, 6, 6), original[0]);
    assert_eq!(frame_pixel(&mut window, 1, 6, 6), original[1]);
    window.command("z");
    assert_eq!(frame_pixel(&mut window, 0, 6, 6), original[0]);
}

#[test]
fn work_on_an_animation_lands_on_the_frame_it_started_on() {
    let mut window = Window::new("animation-work", Settings::default());
    let path = animation(&window.folder);
    window.open(path);
    let second = frame_pixel(&mut window, 1, 4, 4);
    window.command("a");
    window.update(|this, window, cx| {
        this.foreground = image::Rgba([0, 90, 0, 255]);
        this.run(Cmd::FillSelection, window, cx);
        assert!(!this.document().unwrap().playing);
        this.run(Cmd::FrameForward, window, cx);
    });
    assert_eq!(frame_pixel(&mut window, 0, 4, 4), [0, 90, 0, 255]);
    assert_eq!(frame_pixel(&mut window, 1, 4, 4), second);
    assert_eq!(window.read(|this| this.document().unwrap().frame), 0);
}

#[test]
fn lifting_and_pasting_stop_an_animation() {
    let mut window = Window::new("animation-lift", Settings::default());
    let path = animation(&window.folder);
    window.open(path);
    let playing = |window: &mut Window| window.read(|this| this.document().unwrap().playing);
    window.run(Cmd::Tool(ToolId::Move));
    window.keys("right");
    assert!(!playing(&mut window), "lifted");
    window.keys("escape");
    window.command("c");
    window.run(Cmd::PlayPause);
    assert!(playing(&mut window));
    window.command("v");
    assert!(!playing(&mut window), "pasted");
}

#[test]
fn a_row_pressed_with_the_other_button_while_painting_ends_the_stroke_first() {
    let mut window = Window::with("stroke-row", &[("a.png", 600, 400)]);
    window.run(Cmd::Layers);
    window.run(Cmd::NewLayer);
    window.keys("b");
    let at = on_picture(&mut window, 300., 200.);
    let before = pixel(&mut window, 300, 200);
    hold(&mut window, at);
    let row = window.place("layer.0").center();
    window
        .cx
        .simulate_mouse_down(row, MouseButton::Right, Modifiers::none());
    window.settle();
    release(&mut window, at);
    assert_eq!(labels(&mut window), ["New layer", "Brush"]);
    window.command("z");
    assert_eq!(pixel(&mut window, 300, 200), before);
}

#[test]
fn a_middle_click_leaves_a_stroke_in_the_hand() {
    let mut window = Window::with("stroke-middle", &[("a.png", 600, 400)]);
    window.keys("b");
    let at = on_picture(&mut window, 300., 200.);
    hold(&mut window, at);
    window
        .cx
        .simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
    window.settle();
    assert_eq!(window.read(|this| this.drag), Some(Drag::Paint));
    window
        .cx
        .simulate_mouse_up(at, MouseButton::Middle, Modifiers::none());
    window.settle();
    release(&mut window, at);
    window.drag(&[at, at], Modifiers::none());
    assert_eq!(labels(&mut window), ["Brush", "Brush"]);
}

#[test]
fn pasting_during_work_is_refused_so_the_work_keeps_its_layer() {
    let mut window = Window::with("paste-busy", &[("a.png", 60, 40)]);
    window.command("c");
    window.update(|this, window, cx| {
        this.run(Cmd::FlipVertical, window, cx);
        this.run(Cmd::Paste, window, cx);
        assert_eq!(this.notice.as_deref(), Some(super::queue::BUSY));
        assert!(this.lifted.is_none());
    });
    assert_eq!(labels(&mut window), ["Flip vertically"]);
}

#[test]
fn a_cancelled_cut_out_keeps_the_painted_strokes() {
    let mut window = Window::with("cut-cancel", &[("a.png", 60, 40)]);
    window.run(Cmd::Tool(ToolId::Cutout));
    window.update(|this, window, cx| {
        this.values.set("cutout.what", Value::Index(1));
        this.values.set("cutout.hair", Value::On(false));
        let object = Mask::rectangle((60, 40), (10., 10., 40., 30.));
        this.select("Select", Some(object), window, cx);
        let stroke = Mask::rectangle((60, 40), (0., 0., 5., 5.));
        this.marks.keep = Some(std::sync::Arc::new(stroke));
        this.run(Cmd::CutOut, window, cx);
        this.task = Some(Task {
            label: "Cutting out".to_string(),
            done: None,
            job: Some(Job::default()),
        });
        this.run(Cmd::CancelTask, window, cx);
    });
    assert!(window.read(|this| this.marks.keep.is_some()));
    assert_eq!(labels(&mut window), ["Select"]);
    window.run(Cmd::CutOut);
    assert_eq!(labels(&mut window), ["Select", "Cut out"]);
    assert!(window.read(|this| this.marks.keep.is_none()));
    assert_eq!(pixel(&mut window, 2, 2)[3], 255, "kept by the stroke");
}

#[test]
fn opening_a_dialog_stops_the_slideshow() {
    let mut window = Window::with("dialog-show", &[("a.png", 9, 9), ("b.png", 9, 9)]);
    window.keys("f5");
    window.run(Cmd::EditMetadata);
    window.pass(Duration::from_secs(9));
    assert!(window.read(|this| this.slideshow.is_none()));
    assert_eq!(window.name(), "a.png");
    assert_eq!(
        window.read(|this| this.dialog.clone()),
        Some(Dialog::Metadata)
    );
}

#[test]
fn a_dialog_about_a_picture_closes_when_another_is_shown() {
    let files = [("a.png", 60, 40), ("b.png", 30, 20)];
    let mut window = Window::with("dialog-other", &files);
    let (first, second) = (window.folder.0.join("a.png"), window.folder.0.join("b.png"));
    window.run(Cmd::EditMetadata);
    window.open(second.clone());
    assert_eq!(window.read(|this| this.dialog.clone()), None);
    // One opened while the next picture is on its way goes too.
    window.update(|this, window, cx| {
        this.open(first, window, cx);
        this.open_dialog(Dialog::Resize, window, cx);
    });
    assert_eq!(window.read(|this| this.dialog.clone()), None);
    window.run(Cmd::Settings);
    window.open(second);
    let settings = Some(Dialog::Settings(0));
    assert_eq!(window.read(|this| this.dialog.clone()), settings);
}

#[test]
fn a_place_chosen_for_one_picture_does_not_get_the_next_one() {
    let files = [("a.png", 60, 40), ("b.png", 30, 20)];
    let mut window = Window::with("save-as-other", &files);
    let second = window.folder.0.join("b.png");
    let chosen = window.folder.0.join("pier.png");
    super::files::answer(chosen.clone());
    window.run(Cmd::SaveAs);
    window.update(|this, window, cx| {
        this.run(Cmd::Confirm, window, cx);
        this.show(super::load(&second), window, cx);
    });
    assert!(!chosen.exists());
    assert!(window.notice().starts_with("Not saved: another picture"));
}

#[test]
fn a_save_goes_on_when_another_picture_is_opened() {
    let files = [("a.png", 60, 40), ("b.png", 30, 20)];
    let mut window = Window::with("save-goes-on", &files);
    let second = window.folder.0.join("b.png");
    window.run(Cmd::Save);
    window.update(|this, window, cx| {
        this.fill_field("save.name", "copy".to_string(), window, cx);
        this.run(Cmd::Confirm, window, cx);
        this.open(second, window, cx);
    });
    assert!(window.folder.0.join("copy.png").exists());
    assert_eq!(window.name(), "b.png");
}

#[test]
fn work_given_up_for_another_picture_is_cancelled() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let files = [("a.png", 60, 40), ("b.png", 30, 20)];
    let mut window = Window::with("work-replaced", &files);
    let second = window.folder.0.join("b.png");
    let cancelled = Arc::new(AtomicBool::new(false));
    let seen = cancelled.clone();
    window.update(|this, window, cx| {
        let make = move |job: &Job| {
            seen.store(job.check().is_err(), Ordering::SeqCst);
            Ok(())
        };
        this.work_on("Upscaling 2x", window, cx, make, |_, (), _, _| {});
        this.open(second, window, cx);
    });
    assert!(cancelled.load(Ordering::SeqCst));
    assert_eq!(window.name(), "b.png");
}

#[test]
fn the_arrows_never_end_a_comparison_of_fitted_pictures() {
    let files = [("a.png", 60, 40), ("b.png", 60, 40)];
    let mut window = Window::with("compare-fitted", &files);
    let other = window.folder.0.join("b.png");
    window.update(|this, window, cx| this.start_compare(other, window, cx));
    window.keys("right left shift-right");
    assert_eq!(window.name(), "a.png");
    assert!(window.read(|this| this.compare.is_some()));
}

/// A pixel of the difference of the two compared pictures.
fn difference_at(window: &mut Window, x: u32, y: u32) -> [u8; 4] {
    window.read(|this| {
        let compare = this.compare.as_ref().unwrap();
        let (stack, _) = compare.difference.as_ref().expect("a difference");
        stack.flat().get_pixel(x, y).0
    })
}

#[test]
fn the_difference_follows_the_alignment_and_the_edits() {
    let files = [("a.png", 200, 160), ("b.png", 200, 160)];
    let mut window = Window::with("difference", &files);
    let other = window.folder.0.join("b.png");
    window.update(|this, window, cx| this.start_compare(other, window, cx));
    window.run(Cmd::Difference);
    assert_eq!(difference_at(&mut window, 100, 80), [0, 0, 0, 255]);

    let from = window.inside("canvas", 0.5, 0.5);
    let to = point(from.x + px(10.), from.y);
    let alt = Modifiers {
        alt: true,
        ..Modifiers::none()
    };
    window.drag(&[from, to], alt);
    let right = window.read(|this| this.compare.as_ref().unwrap().offset.0.round()) as u8;
    assert!(right > 1, "moved by {right}");
    // The red channel of these pictures counts the columns.
    assert_eq!(difference_at(&mut window, 100, 80), [right, 0, 0, 255]);
    let uncovered = difference_at(&mut window, 0, 80);
    assert_eq!(uncovered, [0, 80, 0, 255], "the first as it is");

    window.run(Cmd::FlipHorizontal);
    let flipped = (199 - 100u8).abs_diff(100 - right);
    assert_eq!(difference_at(&mut window, 100, 80), [flipped, 0, 0, 255]);

    window.click("Side by side");
    window.run(Cmd::FlipHorizontal);
    window.click("Difference");
    assert_eq!(difference_at(&mut window, 100, 80), [right, 0, 0, 255]);

    window.run(Cmd::RotateLeft);
    let shown = window.read(|this| this.compare.as_ref().unwrap().show_difference);
    assert!(!shown, "side by side again: the sizes differ now");
    assert!(
        window
            .notice()
            .starts_with("The difference needs two pictures of one size")
    );
}

#[test]
fn the_eraser_brush_leaves_the_strokes_of_cut_out_alone() {
    let mut window = Window::with("two-brushes", &[("a.png", 600, 400)]);
    window.run(Cmd::Tool(ToolId::Cutout));
    window.update(|this, _, _| this.values.set("cutout.brush", Value::Index(1)));
    let marked = on_picture(&mut window, 100., 100.);
    window.drag(&[marked, marked], Modifiers::none());
    window.run(Cmd::Tool(ToolId::Retouch));
    let clicked = on_picture(&mut window, 400., 300.);
    hold(&mut window, clicked);
    window.read(|this| {
        let filled = this.erasing.as_ref().expect("the stroke being drawn");
        assert_eq!((filled.at(100, 100), filled.at(400, 300)), (0, 255));
    });
    release(&mut window, clicked);
    window.read(|this| {
        let removed = this.marks.remove.as_ref().expect("Cut out waits for it");
        assert_eq!((removed.at(100, 100), removed.at(400, 300)), (255, 0));
        assert!(this.erasing.is_none());
    });
}

#[test]
fn a_long_message_is_shown_whole_under_the_pointer() {
    let mut window = Window::with("long-notice", &[("a.png", 60, 40)]);
    super::files::answer(window.folder.0.join("gone.png"));
    window.run(Cmd::LoadSelection);
    assert_eq!(
        window.notice(),
        "gone.png is gone. The file was moved, renamed or deleted. Open it from its new place."
    );
    let at = window.place("notice").center();
    window.hover(at);
    window.pass(Duration::from_secs(1));
    assert!(window.is_drawn("whole-notice"));
}

#[test]
fn a_slideshow_in_random_order_shows_every_picture_once() {
    let files = ["a.png", "b.png", "c.png", "d.png"].map(|name| (name, 9, 9));
    let mut window = Window::with("shuffle", &files);
    window.update(|this, _, _| {
        this.settings.slideshow_shuffle = true;
        this.settings.slideshow_repeat = false;
    });
    window.keys("f5");
    let mut shown = std::collections::BTreeSet::from([window.name()]);
    for _ in 0..3 {
        window.pass(Duration::from_millis(4100));
        shown.insert(window.name());
    }
    assert_eq!(shown.len(), 4, "{shown:?}");
    window.pass(Duration::from_millis(4100));
    assert!(
        window.read(|this| this.slideshow.is_none()),
        "all were shown"
    );

    window.update(|this, _, _| this.settings.slideshow_repeat = true);
    window.keys("f5");
    for _ in 0..9 {
        let before = window.name();
        window.pass(Duration::from_millis(4100));
        assert_ne!(window.name(), before);
    }
    assert!(window.read(|this| this.slideshow.is_some()), "starts over");
}

#[test]
fn leaving_the_steps_gives_back_marks_and_corners() {
    let mut window = Window::with("steps-places", &[("a.png", 600, 400)]);
    window.run(Cmd::RotateLeft);
    window.run(Cmd::Tool(ToolId::Cutout));
    let at = on_picture(&mut window, 200., 300.);
    window.drag(&[at, at], Modifiers::none());
    let corners = [(10., 10.), (90., 12.), (88., 70.), (8., 66.)];
    window.update(|this, _, _| this.quad = Some(corners));
    window.click("undo-steps");
    window.update(|this, window, cx| this.show_step(1, window, cx));
    assert!(window.read(|this| this.marks.keep.is_none() && this.quad.is_none()));
    window.keys("escape");
    assert!(window.read(|this| this.marks.keep.is_some()));
    assert_eq!(window.read(|this| this.quad), Some(corners));
}
