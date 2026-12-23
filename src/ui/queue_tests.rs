//! Long work that waits for its turn, asked for in one go: the test platform
//! runs the background only when it is told to settle.

use super::command::Cmd;
use super::queue::BUSY;
use super::tools::ToolId;
use super::values::Value;
use super::window_tests::{Window, labels, pixel, selected};
use super::{Shown, Task, Workbench};
use crate::engine::job::Job;
use crate::engine::mask::Mask;
use crate::picture::Kind;
use crate::testing::coordinates;
use gpui_kit::Context;

type Platform = gpui_kit::Window;

fn edge(this: &mut Workbench, by: f32, window: &mut Platform, cx: &mut Context<Workbench>) {
    this.set_value("selection.edge", Value::Number(by), window, cx);
}

/// A window with a rectangle selected from 40, 40 to 80, 80.
fn with_selection(name: &str) -> Window {
    let mut window = Window::with(name, &[("a.png", 200, 160)]);
    window.update(|this, window, cx| {
        let mask = Mask::rectangle((200, 160), (40., 40., 80., 80.));
        this.select("Select", Some(mask), window, cx);
    });
    window
}

#[test]
fn work_asked_for_meanwhile_waits_and_keeps_its_order() {
    let mut window = Window::with("queue-order", &[("a.png", 60, 40)]);
    window.update(|this, window, cx| {
        this.run(Cmd::RotateLeft, window, cx);
        assert_eq!(this.queue_words(), None);
        this.run(Cmd::RotateLeft, window, cx);
        assert_eq!(this.queue_words().unwrap(), "Next: Rotate left");
        this.run(Cmd::FlipVertical, window, cx);
        this.run(Cmd::Trim, window, cx);
        let words = this.queue_words().unwrap();
        assert_eq!(words, "Next: Rotate left and 2 more");
    });
    let made = ["Rotate left", "Rotate left", "Flip vertically"];
    assert_eq!(labels(&mut window), made, "there are no margins to trim");
    assert_eq!(window.size(), (60, 40));
    assert_eq!(window.notice(), "There are no empty margins");
    // Half a turn and a flip are the other flip.
    assert_eq!(pixel(&mut window, 0, 7), [59, 7, 0, 255]);
}

#[test]
fn what_waits_keeps_the_settings_it_was_asked_with() {
    let mut window = with_selection("queue-settings");
    window.update(|this, window, cx| {
        edge(this, 10., window, cx);
        this.run(Cmd::Grow, window, cx);
        edge(this, 4., window, cx);
        this.run(Cmd::Shrink, window, cx);
        edge(this, 30., window, cx);
    });
    let (left, .., bottom) = selected(&mut window).unwrap();
    assert!(
        left.abs_diff(34) < 2 && bottom.abs_diff(86) < 2,
        "{left} {bottom}"
    );
    let now = window.read(|this| this.value("selection.edge"));
    assert_eq!(now, Value::Number(30.), "the slider stays where it was put");
}

#[test]
fn apply_waits_with_its_recipe_and_leaves_the_next_tool_alone() {
    let mut window = Window::with("queue-apply", &[("a.png", 60, 40)]);
    window.run(Cmd::Tool(ToolId::Light));
    window.update(|this, window, cx| {
        this.run(Cmd::FlipHorizontal, window, cx);
        this.set_value("light.brightness", Value::Number(100.), window, cx);
        this.run(Cmd::Apply, window, cx);
        this.run(Cmd::Apply, window, cx);
        assert_eq!(this.waiting.len(), 1, "a second click is no second wish");
        this.run(Cmd::Tool(ToolId::Detail), window, cx);
        this.set_value("blur.radius", Value::Number(9.), window, cx);
    });
    assert_eq!(labels(&mut window).len(), 2);
    assert!(pixel(&mut window, 30, 20)[2] > 0, "lighter than it was");
    window.read(|this| {
        assert_eq!(this.value("light.brightness"), Value::Number(0.));
        assert_eq!(this.value("blur.radius"), Value::Number(9.));
    });
}

#[test]
fn cancel_stops_one_and_the_next_begins() {
    let mut window = with_selection("queue-cancel");
    window.update(|this, window, cx| {
        edge(this, 10., window, cx);
        this.run(Cmd::Grow, window, cx);
        this.run(Cmd::InvertSelection, window, cx);
        this.task = Some(Task {
            label: "Grow".to_string(),
            done: None,
            job: Some(Job::default()),
        });
        this.run(Cmd::CancelTask, window, cx);
        assert_eq!(this.queue_words(), None);
    });
    assert_eq!(labels(&mut window), ["Select", "Invert selection"]);
    assert_eq!(selected(&mut window), Some((0, 0, 200, 160)));
}

#[test]
fn the_queue_stands_in_the_status_bar_and_can_be_cleared() {
    let mut window = Window::with("queue-shown", &[("a.png", 60, 40)]);
    window.update(|this, _, cx| {
        this.task = Some(Task {
            label: "Upscaling 2x".to_string(),
            done: Some(0.4),
            job: Some(Job::default()),
        });
        for _ in 0..11 {
            this.wait_turn("Test", cx, |_, _, _| panic!("the queue was cleared"));
        }
        assert_eq!(this.notice.as_deref(), Some("10 more are waiting already"));
    });
    assert!(window.is_drawn("cancel-task") && window.is_drawn("queue"));
    window.click("clear-queue");
    assert!(!window.is_drawn("queue") && window.is_drawn("cancel-task"));
    window.click("cancel-task");
    assert!(window.read(|this| this.waiting.is_empty() && this.task.is_none()));
}

#[test]
fn another_picture_empties_the_queue() {
    let files = [("a.png", 60, 40), ("b.png", 30, 20)];
    let mut window = Window::with("queue-open", &files);
    let next = window.folder.0.join("b.png");
    window.update(|this, window, cx| {
        this.run(Cmd::FlipVertical, window, cx);
        this.run(Cmd::RotateLeft, window, cx);
        this.open(next, window, cx);
        // Neither does anything get into the queue while it opens.
        this.run(Cmd::RotateLeft, window, cx);
        assert!(this.waiting.is_empty());
    });
    assert_eq!(
        (window.name(), window.size()),
        ("b.png".to_string(), (30, 20))
    );
    assert!(labels(&mut window).is_empty());
}

#[test]
fn a_crop_for_another_shape_is_not_made() {
    let mut window = Window::with("queue-crop", &[("a.png", 60, 40)]);
    let crop = |this: &mut Workbench, window: &mut Platform, cx: &mut Context<Workbench>| {
        this.run(Cmd::Tool(ToolId::Crop), window, cx);
        this.crop.as_mut().unwrap().right = 30.;
        this.run(Cmd::Crop, window, cx);
    };
    window.update(|this, window, cx| {
        this.run(Cmd::AutoContrast, window, cx);
        crop(this, window, cx);
    });
    assert_eq!(window.size(), (30, 40), "the same shape");
    window.update(|this, window, cx| {
        this.run(Cmd::RotateHalf, window, cx);
        this.crop.as_mut().unwrap().right = 10.;
        this.run(Cmd::Crop, window, cx);
    });
    assert_eq!(window.size(), (30, 40));
    assert_eq!(
        window.notice(),
        "The picture has another shape now: crop it again"
    );
}

#[test]
fn a_perspective_applied_during_other_work_waits_its_turn() {
    let mut window = Window::with("queue-perspective", &[("a.png", 60, 40)]);
    window.update(|this, window, cx| {
        this.quad = Some([(5., 4.), (55., 2.), (58., 38.), (2., 36.)]);
        this.run(Cmd::FlipVertical, window, cx);
        this.apply_quad(window, cx);
        assert_eq!(this.waiting.len(), 1);
        assert!(this.queue_words().unwrap().contains("Perspective"));
    });
    window.settle();
    let size = window.size();
    assert_ne!(size, (60, 40), "the corners made it another shape");
    assert!(window.read(|this| this.quad.is_none()));
}

#[test]
fn what_cannot_wait_says_so() {
    let mut window = Window::with("queue-busy", &[("a.png", 60, 40)]);
    window.update(|this, window, cx| {
        this.run(Cmd::FlipVertical, window, cx);
        this.run(Cmd::PerspectiveAuto, window, cx);
        assert_eq!(this.notice.as_deref(), Some(BUSY));
        assert!(this.waiting.is_empty());
        // Nothing is selected: that is said at once too.
        this.run(Cmd::Grow, window, cx);
        assert_eq!(this.notice.as_deref(), Some("Select something first"));
    });
}

#[test]
fn undo_waits_for_the_work_and_says_so() {
    let mut window = Window::with("queue-undo", &[("a.png", 60, 40)]);
    window.click("FlipVertical");
    window.update(|this, window, cx| {
        this.run(Cmd::RotateLeft, window, cx);
        assert!(this.usable(Cmd::Undo), "work this short does not show");
        for cmd in [Cmd::Undo, Cmd::Redo] {
            this.notice = None;
            this.run(cmd, window, cx);
            assert_eq!(this.notice.as_deref(), Some(BUSY));
        }
        this.notice = None;
        this.open_steps(true, window, cx);
        assert_eq!(this.notice.as_deref(), Some(BUSY));
        this.task = Some(Task {
            label: "Rotate left".to_string(),
            done: None,
            job: None,
        });
        for cmd in [Cmd::Undo, Cmd::Redo] {
            assert!(!this.usable(cmd));
            assert_eq!(this.why_dim(cmd), Some(BUSY));
        }
    });
    assert_eq!(labels(&mut window), ["Flip vertically", "Rotate left"]);
    window.click("undo-steps");
    assert!(window.is_drawn("step.1"), "done: the list opens again");
}

#[test]
fn a_click_on_the_picture_during_work_is_answered() {
    let mut window = Window::with("queue-clicks", &[("a.png", 60, 40)]);
    window.update(|this, window, cx| {
        this.run(Cmd::FlipVertical, window, cx);
        type Act = fn(&mut Workbench, &mut Platform, &mut Context<Workbench>);
        let acts: [(ToolId, Act); 3] = [
            (ToolId::Brush, |this, window, cx| {
                this.begin_stroke((20., 20.), window, cx);
            }),
            (ToolId::Text, |this, window, cx| {
                this.place_text((20., 20.), window, cx);
            }),
            (ToolId::Move, |this, window, cx| {
                this.lift_content(window, cx);
            }),
        ];
        for (tool, act) in acts {
            this.run(Cmd::Tool(tool), window, cx);
            this.notice = None;
            act(this, window, cx);
            assert_eq!(this.notice.as_deref(), Some(BUSY), "{tool:?}");
        }
        assert!(this.lifted.is_none() && this.text_at.is_none());
    });
    assert_eq!(labels(&mut window), ["Flip vertically"]);
}

#[test]
fn work_comes_back_to_the_page_it_was_asked_for() {
    let mut window = Window::with("queue-pages", &[("a.png", 60, 40)]);
    window.update(|this, window, cx| {
        let Shown::Picture(document) = &mut this.shown else {
            panic!("a picture is open");
        };
        let page = document.frames[0].clone();
        document.frames.push(page);
        document.picture.kind = Kind::Pages;
        let mask = Mask::rectangle((60, 40), (0., 0., 60., 40.));
        this.select("Select", Some(mask), window, cx);
        this.foreground = image::Rgba([200, 0, 0, 255]);
        this.run(Cmd::FillSelection, window, cx);
        this.run(Cmd::FrameForward, window, cx);
        this.run(Cmd::StrokeSelection, window, cx);
        this.run(Cmd::FrameForward, window, cx);
    });
    window.read(|this| {
        let document = this.document().unwrap();
        let middle = |page: usize| document.frames[page].flat().get_pixel(30, 20).0;
        assert_eq!(
            middle(0),
            [200, 0, 0, 255],
            "filled, though the next was shown"
        );
        assert_eq!(middle(1), coordinates(60, 40).get_pixel(30, 20).0);
        let corner = document.frames[1].flat().get_pixel(0, 0).0;
        assert_eq!(corner, [200, 0, 0, 255], "the stroke was for the second");
        assert_eq!(document.frame, 1);
    });
}
