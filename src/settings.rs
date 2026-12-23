//! The user's settings, kept as JSON in the data folder (spec UX-07).

use crate::window_frame::Frame;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// How the app picks its light or dark theme (spec UX-01).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    /// The choice that overrides the system's, if any.
    pub fn forced_dark(self) -> Option<bool> {
        match self {
            Appearance::System => None,
            Appearance::Light => Some(false),
            Appearance::Dark => Some(true),
        }
    }
}

/// What the mouse wheel does over the picture; with Ctrl it always zooms. The
/// trackpad of a Mac moves the picture with two fingers and zooms with a pinch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wheel {
    /// To the previous and the next one.
    #[default]
    Pictures,
    Zoom,
}

impl Wheel {
    pub const ALL: [Wheel; 2] = [Wheel::Pictures, Wheel::Zoom];
}

/// The zoom a newly opened picture gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenZoom {
    /// The whole picture, never larger than its own size.
    #[default]
    Fit,
    Actual,
    /// The zoom the previous picture had.
    Keep,
}

impl OpenZoom {
    pub const ALL: [OpenZoom; 3] = [OpenZoom::Fit, OpenZoom::Actual, OpenZoom::Keep];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub mouse_wheel: Wheel,
    pub open_zoom: OpenZoom,
    /// Lines between pixels from 800% up (spec PT-10).
    pub pixel_grid: bool,
    /// Seconds a slideshow holds each picture (spec VW-03).
    pub slideshow_seconds: f32,
    pub slideshow_repeat: bool,
    pub slideshow_shuffle: bool,
    /// How much memory undo may take (spec CQ-04).
    pub undo_megabytes: u32,
    /// Keep steps past that on the disk instead of dropping them.
    pub scratch_files: bool,
    /// Lines over the picture every so many pixels, the rulers, and whether
    /// things are held by the lines (spec PT-10).
    pub grid: bool,
    pub grid_step: f32,
    pub rulers: bool,
    pub snap: bool,
    /// The tool panel has two columns. A low window folds it by itself.
    pub two_columns: bool,
    /// The layers are shown in the left panel of the editor.
    pub layers: bool,
    /// The width of the left panel, and the part of its height the layers get.
    pub panel_width: f32,
    pub layers_share: f32,
    /// Filters are shown at the full size of the picture instead of the
    /// screen's (spec CQ-03).
    pub full_preview: bool,
    /// The quicker model for cutting out (spec UX-07).
    pub fast_model: bool,
    /// Ask GitHub for a newer version at every start (spec CQ-05).
    pub updates: bool,
    /// Where the window was when it was closed.
    pub window: Option<Frame>,
    /// The user's own palette as hex codes; empty for the standard one.
    pub palette: Vec<String>,
    /// The user's own keys by the name of their command; an empty one takes
    /// the standard key away.
    pub keys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::default(),
            mouse_wheel: Wheel::default(),
            open_zoom: OpenZoom::default(),
            pixel_grid: true,
            slideshow_seconds: 4.,
            slideshow_repeat: true,
            slideshow_shuffle: false,
            undo_megabytes: 2048,
            scratch_files: true,
            grid: false,
            grid_step: 64.,
            rulers: false,
            snap: true,
            two_columns: false,
            layers: true,
            panel_width: 254.,
            layers_share: 0.45,
            full_preview: false,
            fast_model: false,
            updates: false,
            window: None,
            palette: Vec::new(),
            keys: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The saved settings. A missing file means a first launch; a damaged one
    /// is logged and the defaults are used.
    pub fn load(path: &Path) -> Settings {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_or_else(
                |e| {
                    log::warn!("cannot read {}: {e}", path.display());
                    Settings::default()
                },
                Settings::held,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                log::warn!("cannot read {}: {e}", path.display());
                Settings::default()
            }
        }
    }

    /// The numbers of a file edited by hand, held to what Settings offers: a
    /// slideshow of -1 seconds would end the program at its first picture.
    fn held(self) -> Settings {
        let usual = Settings::default();
        let held = |value: f32, (least, most): (f32, f32), usual: f32| {
            if value.is_finite() {
                value.clamp(least, most)
            } else {
                usual
            }
        };
        let finite = |value: f32, usual: f32| if value.is_finite() { value } else { usual };
        Settings {
            slideshow_seconds: held(self.slideshow_seconds, (1., 60.), usual.slideshow_seconds),
            grid_step: held(self.grid_step, (4., 512.), usual.grid_step),
            panel_width: finite(self.panel_width, usual.panel_width),
            layers_share: finite(self.layers_share, usual.layers_share),
            ..self
        }
    }

    /// Written under a temporary name and renamed, so a crash never leaves
    /// half a file.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&temp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use crate::window_frame::Fills;

    #[test]
    fn settings_survive_a_restart() {
        let folder = Folder::new("settings");
        let path = folder.0.join("settings.json");
        let settings = Settings {
            appearance: Appearance::Light,
            mouse_wheel: Wheel::Zoom,
            slideshow_seconds: 7.5,
            window: Some(Frame {
                x: -1720.5,
                width: 1280.,
                height: 930.,
                fills: Fills::Desktop,
                monitor: Some(u64::MAX),
                ..Frame::default()
            }),
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }

    #[test]
    fn a_missing_damaged_or_older_file_falls_back_to_defaults() {
        let folder = Folder::new("settings-damaged");
        let path = folder.0.join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::write(&path, r#"{"appearance":"dark","gone":1}"#).unwrap();
        let older = Settings::load(&path);
        assert_eq!(older.appearance, Appearance::Dark);
        assert_eq!(older.slideshow_seconds, 4.);
        assert_eq!(Settings::load(&folder.0), Settings::default(), "a folder");
        std::fs::write(
            &path,
            r#"{"slideshow_seconds":-1,"grid_step":0,"panel_width":1e39}"#,
        )
        .unwrap();
        let edited = Settings::load(&path);
        assert_eq!(
            (edited.slideshow_seconds, edited.grid_step),
            (1., 4.),
            "numbers past the sliders' ends"
        );
        assert_eq!(edited.panel_width, Settings::default().panel_width);
    }

    #[test]
    fn only_an_explicit_theme_overrides_the_system() {
        assert_eq!(Appearance::System.forced_dark(), None);
        assert_eq!(Appearance::Light.forced_dark(), Some(false));
        assert_eq!(Appearance::Dark.forced_dark(), Some(true));
    }
}
