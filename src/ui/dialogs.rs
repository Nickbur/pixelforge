//! The dialogs and what they hold (spec 3, 8, 9.2 and 10), as data like the
//! sub-panels.

use super::tools::{Control, RESAMPLERS, Section};
use std::path::PathBuf;

/// What waits for the answer about unsaved changes.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Open(PathBuf),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Save,
    Resize,
    Canvas,
    Metadata,
    Settings(usize),
    About,
    Unsaved(Then),
}

use Control::{Anchor, Choice, Field, Note, Slider, Switch};

const fn section(title: &'static str, controls: &'static [Control]) -> Section {
    Section { title, controls }
}

const fn field(id: &'static str, label: &'static str, unit: &'static str) -> Control {
    Field {
        id,
        label,
        unit,
        hint: "",
    }
}

const fn choice(
    id: &'static str,
    label: &'static str,
    options: &'static [&'static str],
) -> Control {
    Choice {
        id,
        label,
        options,
        start: 0,
    }
}

const fn slider(
    id: &'static str,
    label: &'static str,
    range: (f32, f32),
    start: f32,
    unit: &'static str,
) -> Control {
    Slider {
        id,
        label,
        range,
        step: 1.,
        start,
        zero: 0.,
        unit,
    }
}

const fn switch(id: &'static str, label: &'static str, start: bool) -> Control {
    Switch { id, label, start }
}

pub const SAVE_NAME: Section = section(
    "",
    &[
        field("save.name", "Name", ""),
        choice(
            "save.format",
            "Format",
            &[
                "JPEG", "PNG", "WebP", "TIFF", "JPEG XL", "AVIF", "GIF", "BMP", "ICO", "PSD",
            ],
        ),
    ],
);

const SAVE_OPTIONS: [Section; 10] = [
    section(
        "",
        &[
            slider("save.jpeg.quality", "Quality", (1., 100.), 90., ""),
            choice(
                "save.jpeg.sampling",
                "Color detail",
                &["4:4:4", "4:2:2", "4:2:0"],
            ),
            switch("save.jpeg.progressive", "Progressive", false),
        ],
    ),
    section(
        "",
        &[
            choice(
                "save.png.level",
                "Compression",
                &["Normal", "Fast", "Smallest"],
            ),
            choice("save.png.depth", "Depth", &["8 bit", "16 bit"]),
        ],
    ),
    section(
        "",
        &[
            switch("save.webp.lossless", "Lossless", false),
            slider("save.webp.quality", "Quality", (1., 100.), 85., ""),
            slider("save.webp.effort", "Effort", (0., 6.), 4., ""),
        ],
    ),
    section(
        "",
        &[choice(
            "save.tiff.packing",
            "Compression",
            &["None", "Deflate", "LZW"],
        )],
    ),
    section(
        "",
        &[
            switch("save.jxl.lossless", "Lossless", false),
            slider("save.jxl.quality", "Quality", (1., 100.), 90., ""),
            slider("save.jxl.effort", "Effort", (1., 9.), 7., ""),
        ],
    ),
    section(
        "",
        &[
            slider("save.avif.quality", "Quality", (1., 100.), 80., ""),
            slider("save.avif.speed", "Speed", (1., 10.), 6., ""),
            Note("AVIF takes a while to write. It runs in the background."),
        ],
    ),
    section(
        "",
        &[Note(
            "A GIF holds 256 colors. The rest are matched to the nearest.",
        )],
    ),
    section("", &[Note("BMP has no options.")]),
    section(
        "",
        &[Note(
            "An icon is at most 256 px on a side. A larger picture is scaled down.",
        )],
    ),
    section(
        "",
        &[Note(
            "PSD keeps the layers. Text in them is saved as pixels: it can't be typed in again.",
        )],
    ),
];

pub fn save_options(format: usize) -> &'static Section {
    &SAVE_OPTIONS[format.min(SAVE_OPTIONS.len() - 1)]
}

pub const SAVE_REST: Section = section(
    "",
    &[switch("save.metadata", "Keep EXIF, IPTC and XMP", true)],
);

pub const RESIZE: Section = section(
    "",
    &[
        choice("resize.unit", "Measure in", &["Pixels", "Percent"]),
        field("resize.width", "Width", "px or %"),
        field("resize.height", "Height", "px or %"),
        switch("resize.keep", "Keep proportions", true),
        Choice {
            id: "resize.method",
            label: "Method",
            options: RESAMPLERS,
            start: 0,
        },
        field("resize.dpi", "Print resolution", "dpi"),
    ],
);

pub const CANVAS: Section = section(
    "",
    &[
        field("canvas.width", "Width", "px"),
        field("canvas.height", "Height", "px"),
        Anchor {
            id: "canvas.place",
            label: "Picture stays",
        },
        choice(
            "canvas.fill",
            "New area",
            &["Transparent", "Background color"],
        ),
    ],
);

pub const METADATA: Section = section(
    "",
    &[
        field("meta.title", "Title", ""),
        field("meta.author", "Author", ""),
        field("meta.description", "Description", ""),
        field("meta.keywords", "Keywords", ""),
        field("meta.copyright", "Copyright", ""),
        field("meta.taken", "Taken", ""),
        field("meta.latitude", "Latitude", ""),
        field("meta.longitude", "Longitude", ""),
    ],
);

/// The pages of Settings (spec UX-07). The last two are drawn by hand.
pub const SETTINGS: [(&str, &[Section]); 5] = [
    (
        "General",
        &[
            section(
                "",
                &[
                    choice("settings.theme", "Theme", &["System", "Light", "Dark"]),
                    switch("settings.updates", "Check for updates at start", false),
                ],
            ),
            section(
                "Open with Pixelforge",
                &[
                    switch("types.photo", "JPEG, PNG, WebP, HEIC, AVIF, JPEG XL", true),
                    switch("types.raw", "Camera RAW", true),
                    switch(
                        "types.other",
                        "TIFF, BMP, GIF, ICO, TGA, PSD and the rest",
                        true,
                    ),
                    switch("types.svg", "SVG", false),
                ],
            ),
        ],
    ),
    (
        "Viewing",
        &[
            section(
                "",
                &[
                    choice(
                        "settings.open",
                        "A picture opens",
                        &["Fitted", "Actual size", "As before"],
                    ),
                    choice("settings.wheel", "Mouse wheel", &["Zooms", "Next picture"]),
                    switch("settings.pixels", "Pixel grid from 800%", true),
                ],
            ),
            section(
                "Slideshow",
                &[
                    slider("settings.seconds", "Each picture", (1., 60.), 4., "s"),
                    switch("settings.repeat", "Start again after the last", true),
                    switch("settings.shuffle", "Random order", false),
                ],
            ),
        ],
    ),
    (
        "Editing",
        &[
            section(
                "Undo",
                &[
                    slider("settings.undo", "Memory", (256., 16384.), 2048., "MB"),
                    switch("settings.scratch", "Keep older steps on the disk", true),
                ],
            ),
            section(
                "Guides",
                &[slider("settings.grid", "Grid step", (4., 512.), 64., "px")],
            ),
            section(
                "Preview",
                &[choice(
                    "settings.preview",
                    "Filters show",
                    &["Fast preview", "Full size"],
                )],
            ),
            section(
                "Cut out",
                &[choice("settings.model", "Model", &["Precise", "Fast"])],
            ),
        ],
    ),
    ("Keyboard", &[]),
    ("About", &[]),
];

pub const GENERAL_PAGE: usize = 0;
pub const KEYBOARD_PAGE: usize = 3;
pub const ABOUT_PAGE: usize = 4;

/// Every section of every dialog, for the values they start with.
pub fn sections() -> impl Iterator<Item = &'static Section> {
    const SINGLE: [&Section; 5] = [&SAVE_NAME, &SAVE_REST, &RESIZE, &CANVAS, &METADATA];
    SINGLE
        .into_iter()
        .chain(&SAVE_OPTIONS)
        .chain(SETTINGS.iter().flat_map(|(_, sections)| sections.iter()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::encode::Format;

    #[test]
    fn the_save_dialog_offers_every_format_with_its_options() {
        let Choice { options, .. } = &SAVE_NAME.controls[1] else {
            panic!("the format choice moved");
        };
        let names: Vec<_> = Format::ALL.iter().map(|format| format.names().0).collect();
        assert_eq!(*options, names);
        for format in 0..Format::ALL.len() {
            assert!(!save_options(format).controls.is_empty());
        }
    }

    #[test]
    fn the_settings_pages_are_where_the_code_looks_for_them() {
        assert_eq!(SETTINGS[KEYBOARD_PAGE].0, "Keyboard");
        assert_eq!(SETTINGS[ABOUT_PAGE].0, "About");
        assert!(sections().count() > 15);
    }
}
