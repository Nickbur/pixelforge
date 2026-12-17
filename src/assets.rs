//! The asset source: Pixelforge's own icon set (passport, "Icons") under
//! `own/`, and the component library's icons for its controls.

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// The logo, for About.
pub const LOGO: &str = "logo.svg";

macro_rules! icons {
    ($($name:literal,)*) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("own/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
        ];
    };
}

// Drawn on the 16 grid with sharp corners and square line ends.
icons![
    "actual",
    "auto",
    "brush",
    "chevron-down",
    "close",
    "compare",
    "crop",
    "curves",
    "cutout",
    "delete",
    "detail",
    "down",
    "duplicate",
    "edit",
    "effects",
    "eraser",
    "eye",
    "eye-off",
    "eyedropper",
    "fill",
    "fit",
    "flip-h",
    "flip-v",
    "fullscreen",
    "gradient",
    "hand",
    "info",
    "lasso",
    "layer-add",
    "layers",
    "levels",
    "light",
    "marquee",
    "merge",
    "move",
    "narrow",
    "next",
    "open",
    "overlay",
    "pause",
    "pencil",
    "play",
    "previous",
    "redo",
    "resize",
    "restore",
    "retouch",
    "rotate-left",
    "rotate-right",
    "ruler",
    "save",
    "shape",
    "slideshow",
    "step-back",
    "step-forward",
    "swap",
    "text",
    "undo",
    "up",
    "wand",
    "warp",
    "widen",
    "zoom-in",
    "zoom-out",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/logo.svg"))));
        }
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut names: Vec<SharedString> = ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect();
        names.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(names)
    }
}

/// The asset path of an own icon.
pub fn icon(name: &str) -> SharedString {
    format!("own/{name}.svg").into()
}

#[cfg(test)]
pub fn has_icon(name: &str) -> bool {
    let path = icon(name);
    ICONS.iter().any(|(own, _)| *own == path.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_own_icon_is_a_sharp_drawing_on_the_16_grid() {
        for (name, bytes) in ICONS {
            let svg = std::str::from_utf8(bytes).unwrap();
            assert!(svg.contains("viewBox=\"0 0 16 16\""), "{name}");
            assert!(!svg.contains("round"), "{name}: round line ends or joins");
        }
        assert_eq!(Assets.list("own/").unwrap().len(), ICONS.len());
    }

    #[test]
    fn own_and_library_icons_are_both_served() {
        assert!(Assets.load(&icon("brush")).unwrap().is_some());
        assert!(Assets.load("icons/check.svg").unwrap().is_some());
        assert!(Assets.load(LOGO).unwrap().is_some());
        assert!(has_icon("crop") && !has_icon("sparkles"));
    }
}
