//! The two palettes of the visual passport (dark and light, spec UX-01) and
//! its zero corner radius. Views read [`palette`]; no view writes a colour or
//! a radius of its own.
//!
//! The palette is also written into the component library's theme, so its
//! text fields, tooltips and menus follow it.

use crate::settings::Appearance;
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, FontFeatures, Global, Hsla, Pixels, WindowAppearance, px, rgb};
use std::sync::{Arc, LazyLock};

/// Zero everywhere (passport, "Corner radius").
pub const RADIUS: Pixels = px(0.);

#[derive(Clone, Copy)]
pub struct Palette {
    /// The toolbar and the tool panel.
    pub strip: u32,
    /// The window background, the status bar.
    pub body: u32,
    /// Sub-panels, dialogs, menus.
    pub panel: u32,
    /// The area around the picture: neutral, so it doesn't tint what the eye
    /// compares it with.
    pub display: u32,
    pub hover: u32,
    pub selected: u32,
    pub line: u32,
    pub input: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_fg: u32,
    /// Errors only.
    pub danger: u32,
}

pub(super) const DARK: Palette = Palette {
    strip: 0x101113,
    body: 0x17181B,
    panel: 0x1D1F23,
    display: 0x0C0B0A,
    hover: 0x24272C,
    selected: 0x352713,
    line: 0x2B2D31,
    input: 0x6B6F76,
    text: 0xE3E1DC,
    muted: 0x99958E,
    accent: 0xF2A93B,
    accent_fg: 0x1C1406,
    danger: 0xF0705C,
};

/// The greys of XnView: its toolbar, its status bar and its canvas.
pub(super) const LIGHT: Palette = Palette {
    strip: 0xDADADA,
    body: 0xE4E4E4,
    panel: 0xF8F8F8,
    display: 0xF1F1F1,
    hover: 0xEAEAEA,
    selected: 0xF2DFB4,
    line: 0xB9B9B9,
    input: 0x767676,
    text: 0x1E1E1E,
    muted: 0x575757,
    accent: 0x7D5300,
    accent_fg: 0xFFF6E3,
    danger: 0x9C3226,
};

/// Around the picture in full screen and in a slideshow, in both themes.
pub const FULL_SCREEN: u32 = 0x000000;

struct Current(Palette);

impl Global for Current {}

/// The palette in use.
pub fn palette(cx: &App) -> Palette {
    cx.try_global::<Current>().map_or(DARK, |current| current.0)
}

/// A passport token as the renderer's colour type.
pub fn hsla(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The font of values: coordinates, sizes, hex colours (passport,
/// "Typography").
pub const MONO: &str = if cfg!(windows) { "Consolas" } else { "Menlo" };

/// Digits of equal width in the system font, so changing numbers don't make
/// their neighbours jump.
pub fn tabular_numbers() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    TNUM.clone()
}

fn system_is_dark(cx: &App) -> bool {
    matches!(
        cx.window_appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Apply the theme picked in Settings: to the system's title bar and to the
/// window. Returns whether the palette changed.
pub fn apply(cx: &mut App, appearance: Appearance) -> bool {
    // The override goes first: `window_appearance` reports it.
    cx.set_window_appearance(appearance.forced_dark().map(|dark| {
        if dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }
    }));
    let dark = appearance
        .forced_dark()
        .unwrap_or_else(|| system_is_dark(cx));
    let next = if dark { DARK } else { LIGHT };
    if cx
        .try_global::<Current>()
        .is_some_and(|current| current.0.body == next.body)
    {
        return false;
    }
    cx.set_global(Current(next));
    install(cx, dark, next);
    true
}

/// The mode is set first: changing it reloads that mode's registered theme,
/// which would overwrite colours written in the same update.
fn install(cx: &mut App, dark: bool, p: Palette) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    let accent = hsla(p.accent);
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        c.background = hsla(p.body);
        c.foreground = hsla(p.text);
        c.muted = hsla(p.hover);
        c.muted_foreground = hsla(p.muted);
        c.border = hsla(p.line);
        c.input = hsla(p.input);
        c.primary = accent;
        c.primary_hover = accent;
        c.primary_active = accent;
        c.primary_foreground = hsla(p.accent_fg);
        c.secondary = hsla(p.panel);
        c.secondary_hover = hsla(p.hover);
        c.secondary_active = hsla(p.selected);
        c.secondary_foreground = hsla(p.text);
        c.accent = hsla(p.hover);
        c.accent_foreground = hsla(p.text);
        c.popover = hsla(p.panel);
        c.popover_foreground = hsla(p.text);
        c.title_bar = hsla(p.strip);
        c.title_bar_border = hsla(p.line);
        c.caret = accent;
        c.selection = accent.opacity(0.18);
        c.ring = accent;
        c.link = accent;
        c.link_hover = accent;
        c.scrollbar = hsla(p.panel);
        c.scrollbar_thumb = hsla(p.line);
        c.scrollbar_thumb_hover = hsla(p.input);
        c.danger = hsla(p.danger);
        c.danger_hover = hsla(p.danger);
        c.danger_active = hsla(p.danger);
        // A long sub-panel shows that there is more below.
        theme.scrollbar_mode = ScrollbarMode::Always;
        theme.radius = RADIUS;
        theme.radius_lg = RADIUS;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of a `0xRRGGBB` colour.
    fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((hex >> shift) & 0xFF) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_keeps_its_contrast_on_every_surface_of_both_themes() {
        for p in [DARK, LIGHT] {
            for surface in [p.strip, p.body, p.panel, p.display, p.hover, p.selected] {
                for (name, colour) in [
                    ("text", p.text),
                    ("muted", p.muted),
                    ("accent", p.accent),
                    ("danger", p.danger),
                ] {
                    let ratio = contrast(colour, surface);
                    assert!(
                        ratio >= 4.5,
                        "{name} {colour:06X} on {surface:06X}: {ratio:.2}"
                    );
                }
            }
            for surface in [p.strip, p.body, p.panel] {
                assert!(contrast(p.input, surface) >= 3.0, "input on {surface:06X}");
            }
            assert!(contrast(p.accent_fg, p.accent) >= 4.5);
        }
    }

    #[test]
    fn the_light_canvas_gives_the_picture_no_tint() {
        let [_, r, g, b] = LIGHT.display.to_be_bytes();
        assert!(r == g && g == b, "{:06X}", LIGHT.display);
    }
}
