//! What the sliders, choices and switches of the sub-panels and dialogs are
//! set to. A value not touched yet has the start its control names.

use super::dialogs;
use super::tools::{Control, GROUPS, HISTOGRAM, Section};
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Number(f32),
    /// An option of a choice, or one of nine places counted by rows.
    Index(usize),
    On(bool),
}

/// The middle of nine places.
const MIDDLE: usize = 4;

static STARTS: LazyLock<HashMap<&'static str, Value>> = LazyLock::new(|| {
    let tools = GROUPS
        .iter()
        .flat_map(|group| group.iter())
        .flat_map(|tool| tool.sections.iter());
    tools
        .chain(dialogs::sections())
        .chain([&HISTOGRAM])
        .flat_map(|section| section.controls.iter())
        .filter_map(|control| {
            let value = match control {
                Control::Slider { start, .. } => Value::Number(*start),
                Control::Choice { start, .. } => Value::Index(*start),
                Control::Switch { start, .. } => Value::On(*start),
                Control::Anchor { .. } => Value::Index(MIDDLE),
                _ => return None,
            };
            control.id().map(|id| (id, value))
        })
        .collect()
});

#[derive(Clone, Default)]
pub struct Values {
    changed: HashMap<&'static str, Value>,
}

impl Values {
    pub fn get(&self, id: &'static str) -> Value {
        self.changed
            .get(id)
            .or_else(|| STARTS.get(id))
            .copied()
            .unwrap_or_else(|| panic!("no control is named {id}"))
    }

    pub fn number(&self, id: &'static str) -> f32 {
        match self.get(id) {
            Value::Number(number) => number,
            other => panic!("{id} is {other:?}, not a number"),
        }
    }

    pub fn index(&self, id: &'static str) -> usize {
        match self.get(id) {
            Value::Index(index) => index,
            other => panic!("{id} is {other:?}, not a choice"),
        }
    }

    pub fn on(&self, id: &'static str) -> bool {
        match self.get(id) {
            Value::On(on) => on,
            other => panic!("{id} is {other:?}, not a switch"),
        }
    }

    pub fn is_at_start(&self, id: &'static str) -> bool {
        STARTS.get(id) == Some(&self.get(id))
    }

    pub fn set(&mut self, id: &'static str, value: Value) {
        self.changed.insert(id, value);
    }

    /// Back to the start: one value, or a whole sub-panel.
    pub fn reset(&mut self, id: &'static str) {
        self.changed.remove(id);
    }

    pub fn reset_all(&mut self, sections: &[Section]) {
        for id in sections
            .iter()
            .flat_map(|section| section.controls.iter())
            .filter_map(Control::id)
        {
            self.changed.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tools::ToolId;
    use super::*;

    #[test]
    fn values_start_where_their_controls_say_and_go_back() {
        let mut values = Values::default();
        assert_eq!(values.number("brush.size"), 24.);
        assert_eq!(values.index("balance.tones"), 1);
        assert!(values.on("text.smooth"));
        assert_eq!(values.index("canvas.place"), MIDDLE);
        values.set("brush.size", Value::Number(90.));
        values.set("brush.tilt", Value::On(true));
        values.set("pencil.size", Value::Number(3.));
        assert_eq!(values.number("brush.size"), 90.);
        values.reset("brush.size");
        assert_eq!(values.number("brush.size"), 24.);
        values.reset_all(ToolId::Brush.get().sections);
        assert!(!values.on("brush.tilt"));
        assert_eq!(values.number("pencil.size"), 3., "another tool's stays");
    }

    #[test]
    #[should_panic(expected = "no control is named brush.sise")]
    fn a_misspelt_name_is_caught() {
        Values::default().get("brush.sise");
    }
}
