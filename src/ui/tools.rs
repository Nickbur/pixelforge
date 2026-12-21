//! The editor's tools and what each one's sub-panel holds (spec sections 3 to
//! 7). The panels are data: the left panel, the sub-panels and the dialogs
//! draw whatever is listed here.

use super::command::Cmd;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    Hand,
    Move,
    Marquee,
    Lasso,
    Wand,
    Crop,
    Warp,
    Brush,
    Pencil,
    Eraser,
    Fill,
    Gradient,
    Shape,
    Text,
    Eyedropper,
    Light,
    Levels,
    Curves,
    Detail,
    Effects,
    Overlay,
    Retouch,
    Cutout,
    Restore,
}

impl ToolId {
    pub fn get(self) -> &'static Tool {
        GROUPS
            .iter()
            .flat_map(|group| group.iter())
            .find(|tool| tool.id == self)
            .expect("every tool is in a group")
    }

    /// Whether all it does is change the pixels the active layer has.
    pub fn changes_layer(self) -> bool {
        use ToolId::{Curves, Cutout, Detail, Effects, Levels, Light, Retouch};
        matches!(
            self,
            Light | Levels | Curves | Detail | Effects | Retouch | Cutout
        )
    }
}

pub struct Tool {
    pub id: ToolId,
    pub label: &'static str,
    pub icon: &'static str,
    /// Empty for a tool without settings: it opens no sub-panel.
    pub sections: &'static [Section],
    /// Settings that change the picture on Apply, with a live preview before
    /// it (spec AD-21).
    pub applies: bool,
}

pub struct Section {
    /// Empty when the sub-panel's own title says enough.
    pub title: &'static str,
    pub controls: &'static [Control],
}

/// One row of a sub-panel or a dialog. `id` names its value.
pub enum Control {
    Slider {
        id: &'static str,
        label: &'static str,
        range: (f32, f32),
        step: f32,
        start: f32,
        /// Where nothing changes: the fill grows from here.
        zero: f32,
        unit: &'static str,
    },
    /// Short options stand side by side, longer lists open a menu.
    Choice {
        id: &'static str,
        label: &'static str,
        options: &'static [&'static str],
        start: usize,
    },
    Switch {
        id: &'static str,
        label: &'static str,
        start: bool,
    },
    /// A typed whole number or text.
    Field {
        id: &'static str,
        label: &'static str,
        unit: &'static str,
        hint: &'static str,
    },
    /// Nine places: where a watermark or a canvas sits.
    Anchor {
        id: &'static str,
        label: &'static str,
    },
    /// The foreground and background colour.
    Colours,
    /// Hue, saturation and value of the foreground colour with its hex code.
    Mixer,
    Swatches,
    LevelsGraph,
    CurveGraph,
    Buttons(&'static [Cmd]),
    Note(&'static str),
}

/// The histogram in Info, which no tool has.
pub static HISTOGRAM: Section = Section {
    title: "Histogram",
    controls: &[choice(
        "info.channel",
        "Channel",
        &["All", "Red", "Green", "Blue"],
    )],
};

use Control::{
    Anchor, Buttons, Choice, Colours, CurveGraph, Field, LevelsGraph, Mixer, Note, Slider,
    Swatches, Switch,
};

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

const fn fine(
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
        step: 0.01,
        start,
        zero: 0.,
        unit,
    }
}

/// A gamma: 1 changes nothing.
const fn gamma(id: &'static str, label: &'static str) -> Control {
    Slider {
        id,
        label,
        range: (0.1, 4.),
        step: 0.01,
        start: 1.,
        zero: 1.,
        unit: "",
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

const fn switch(id: &'static str, label: &'static str, start: bool) -> Control {
    Switch { id, label, start }
}

const fn number(id: &'static str, label: &'static str, unit: &'static str) -> Control {
    Field {
        id,
        label,
        unit,
        hint: "",
    }
}

const fn field(id: &'static str, label: &'static str, hint: &'static str) -> Control {
    Field {
        id,
        label,
        unit: "",
        hint,
    }
}

const SIGNED: (f32, f32) = (-100., 100.);
const PERCENT: (f32, f32) = (0., 100.);
/// The place of Replace hue in the choice of the effect.
pub const REPLACE_HUE: usize = 7;

pub const RESAMPLERS: &[&str] = &["Lanczos", "Bicubic", "Bilinear", "Nearest"];

/// What every selection tool offers about the selection itself (SL-06 to
/// SL-09, SL-11).
const EDGES: Section = Section {
    title: "Edges",
    controls: &[
        slider("selection.edge", "Amount", (1., 200.), 8., "px"),
        Buttons(&[
            Cmd::Feather,
            Cmd::Grow,
            Cmd::Shrink,
            Cmd::BorderSelection,
            Cmd::SmoothSelection,
        ]),
    ],
};
const SELECTION: Section = Section {
    title: "Selection",
    controls: &[Buttons(&[
        Cmd::SelectAll,
        Cmd::Deselect,
        Cmd::InvertSelection,
        Cmd::QuickMask,
        Cmd::SaveSelection,
        Cmd::LoadSelection,
    ])],
};
const INSIDE: Section = Section {
    title: "Inside the selection",
    controls: &[
        Colours,
        Buttons(&[Cmd::FillSelection, Cmd::StrokeSelection, Cmd::PatternFill]),
    ],
};

/// The left panel, top to bottom, in groups.
pub const GROUPS: &[&[Tool]] = &[
    &[
        Tool {
            id: ToolId::Hand,
            label: "Hand",
            icon: "hand",
            sections: &[],
            applies: false,
        },
        Tool {
            id: ToolId::Move,
            label: "Move",
            icon: "move",
            sections: &[Section {
                title: "",
                controls: &[
                    choice("move.what", "Moves", &["Content", "Frame only"]),
                    slider("move.scale", "Scale", (10., 400.), 100., "%"),
                    fine("move.angle", "Angle", (-180., 180.), 0., "deg"),
                    Note("Arrow keys move by 1 px, with Shift by 10 px."),
                ],
            }],
            applies: true,
        },
        Tool {
            id: ToolId::Marquee,
            label: "Rectangle and ellipse selection",
            icon: "marquee",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        choice("marquee.shape", "Shape", &["Rectangle", "Ellipse"]),
                        choice("marquee.size", "Size", &["Free", "Ratio", "Fixed"]),
                        number("marquee.width", "Width", "px"),
                        number("marquee.height", "Height", "px"),
                    ],
                },
                EDGES,
                SELECTION,
                INSIDE,
            ],
            applies: false,
        },
        Tool {
            id: ToolId::Lasso,
            label: "Lasso",
            icon: "lasso",
            sections: &[
                Section {
                    title: "",
                    controls: &[choice("lasso.kind", "Draw", &["By hand", "By corners"])],
                },
                EDGES,
                SELECTION,
                INSIDE,
            ],
            applies: false,
        },
        Tool {
            id: ToolId::Wand,
            label: "Magic wand",
            icon: "wand",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        choice("wand.area", "Takes", &["Touching area", "Color anywhere"]),
                        slider("wand.tolerance", "Tolerance", (0., 255.), 32., ""),
                    ],
                },
                EDGES,
                SELECTION,
                INSIDE,
            ],
            applies: false,
        },
    ],
    &[
        Tool {
            id: ToolId::Crop,
            label: "Crop",
            icon: "crop",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        choice(
                            "crop.ratio",
                            "Ratio",
                            &["Free", "Original", "1:1", "4:3", "3:2", "16:9", "9:16"],
                        ),
                        number("crop.width", "Width", "px"),
                        number("crop.height", "Height", "px"),
                        choice("crop.grid", "Grid", &["Thirds", "Golden", "None"]),
                        switch(
                            "crop.lossless",
                            "Lossless for JPEG (8 or 16 px steps)",
                            true,
                        ),
                        Buttons(&[Cmd::Crop, Cmd::ResetCrop]),
                    ],
                },
                Section {
                    title: "Cut off exactly",
                    controls: &[
                        number("crop.left", "Left", "px"),
                        number("crop.top", "Top", "px"),
                        number("crop.right", "Right", "px"),
                        number("crop.bottom", "Bottom", "px"),
                    ],
                },
                Section {
                    title: "Empty margins",
                    controls: &[
                        choice("trim.by", "Color from", &["Corners", "All edges"]),
                        slider("trim.tolerance", "Tolerance", (0., 100.), 10., ""),
                        Buttons(&[Cmd::Trim]),
                    ],
                },
            ],
            applies: false,
        },
        Tool {
            id: ToolId::Warp,
            label: "Straighten and perspective",
            icon: "warp",
            sections: &[
                Section {
                    title: "Rotate by angle",
                    controls: &[
                        fine("warp.angle", "Angle", (-45., 45.), 0., "deg"),
                        Choice {
                            id: "warp.resampler",
                            label: "Method",
                            options: RESAMPLERS,
                            start: 0,
                        },
                        choice(
                            "warp.fill",
                            "New corners",
                            &["Transparent", "Color", "Cut off"],
                        ),
                        Buttons(&[Cmd::Straighten]),
                    ],
                },
                Section {
                    title: "Perspective",
                    controls: &[Buttons(&[Cmd::PerspectiveCorners, Cmd::PerspectiveAuto])],
                },
                Section {
                    title: "Lens",
                    controls: &[slider("warp.lens", "Pincushion to barrel", SIGNED, 0., "")],
                },
            ],
            applies: true,
        },
    ],
    &[
        Tool {
            id: ToolId::Brush,
            label: "Brush",
            icon: "brush",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        slider("brush.size", "Size", (1., 500.), 24., "px"),
                        slider("brush.hardness", "Hardness", PERCENT, 80., "%"),
                        slider("brush.opacity", "Opacity", PERCENT, 100., "%"),
                        Colours,
                    ],
                },
                Section {
                    title: "Pen",
                    controls: &[
                        choice(
                            "brush.pressure",
                            "Pressure sets",
                            &["Size", "Opacity", "Off"],
                        ),
                        switch("brush.tilt", "Tilt widens the stroke", false),
                        switch("brush.tail", "The other end erases", true),
                    ],
                },
            ],
            applies: false,
        },
        Tool {
            id: ToolId::Pencil,
            label: "Pencil",
            icon: "pencil",
            sections: &[Section {
                title: "",
                controls: &[slider("pencil.size", "Size", (1., 100.), 1., "px"), Colours],
            }],
            applies: false,
        },
        Tool {
            id: ToolId::Eraser,
            label: "Eraser",
            icon: "eraser",
            sections: &[Section {
                title: "",
                controls: &[
                    choice("eraser.to", "Leaves", &["Transparent", "Background"]),
                    slider("eraser.size", "Size", (1., 500.), 40., "px"),
                    slider("eraser.hardness", "Hardness", PERCENT, 80., "%"),
                    slider("eraser.opacity", "Opacity", PERCENT, 100., "%"),
                ],
            }],
            applies: false,
        },
        Tool {
            id: ToolId::Fill,
            label: "Fill",
            icon: "fill",
            sections: &[Section {
                title: "",
                controls: &[
                    choice("fill.area", "Fills", &["Touching", "Anywhere", "Selection"]),
                    slider("fill.tolerance", "Tolerance", (0., 255.), 32., ""),
                    slider("fill.opacity", "Opacity", PERCENT, 100., "%"),
                    Colours,
                ],
            }],
            applies: false,
        },
        Tool {
            id: ToolId::Gradient,
            label: "Gradient",
            icon: "gradient",
            sections: &[Section {
                title: "",
                controls: &[
                    choice("gradient.kind", "Shape", &["Linear", "Radial", "Conical"]),
                    choice(
                        "gradient.repeat",
                        "Past the ends",
                        &["Hold", "Repeat", "Mirror"],
                    ),
                    slider("gradient.opacity", "Opacity", PERCENT, 100., "%"),
                    Colours,
                ],
            }],
            applies: false,
        },
        Tool {
            id: ToolId::Shape,
            label: "Shapes",
            icon: "shape",
            sections: &[Section {
                title: "",
                controls: &[
                    choice(
                        "shape.kind",
                        "Shape",
                        &[
                            "Line",
                            "Arrow",
                            "Rectangle",
                            "Rounded rectangle",
                            "Ellipse",
                            "Polygon",
                        ],
                    ),
                    choice("shape.paint", "Draws", &["Outline", "Fill", "Both"]),
                    slider("shape.thickness", "Thickness", (1., 100.), 4., "px"),
                    slider("shape.corner", "Corner", (0., 200.), 16., "px"),
                    slider("shape.sides", "Polygon sides", (3., 12.), 6., ""),
                    Colours,
                ],
            }],
            applies: false,
        },
        Tool {
            id: ToolId::Text,
            label: "Text",
            icon: "text",
            sections: &[Section {
                title: "",
                controls: &[
                    field("text.words", "Text", "Type, or click the picture first"),
                    choice(
                        "text.font",
                        "Font",
                        &["System", "Serif", "Monospace", "Other..."],
                    ),
                    slider("text.size", "Size", (6., 400.), 48., "px"),
                    slider("text.opacity", "Opacity", PERCENT, 100., "%"),
                    switch("text.smooth", "Smooth edges", true),
                    Colours,
                    Buttons(&[Cmd::FixText]),
                ],
            }],
            applies: false,
        },
        Tool {
            id: ToolId::Eyedropper,
            label: "Eyedropper and colors",
            icon: "eyedropper",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        choice("eyedropper.area", "Takes", &["1 pixel", "3x3 average"]),
                        Buttons(&[Cmd::PickFromScreen]),
                    ],
                },
                Section {
                    title: "Color",
                    controls: &[Colours, Mixer],
                },
                Section {
                    title: "Palette",
                    controls: &[
                        Swatches,
                        Buttons(&[
                            Cmd::PaletteFromPicture,
                            Cmd::ImportPalette,
                            Cmd::SavePalette,
                        ]),
                    ],
                },
            ],
            applies: false,
        },
    ],
    &[
        Tool {
            id: ToolId::Light,
            label: "Light and color",
            icon: "light",
            sections: &[
                Section {
                    title: "",
                    controls: &[Buttons(&[
                        Cmd::AutoLevels,
                        Cmd::AutoContrast,
                        Cmd::AutoColour,
                    ])],
                },
                Section {
                    title: "Light",
                    controls: &[
                        slider("light.brightness", "Brightness", SIGNED, 0., "%"),
                        slider("light.contrast", "Contrast", SIGNED, 0., "%"),
                        fine("light.exposure", "Exposure", (-5., 5.), 0., "EV"),
                        gamma("light.gamma", "Gamma"),
                        slider("light.shadows", "Shadows", SIGNED, 0., ""),
                        slider("light.highlights", "Highlights", SIGNED, 0., ""),
                        slider("light.local", "Local contrast", PERCENT, 0., ""),
                    ],
                },
                Section {
                    title: "Color",
                    controls: &[
                        slider("colour.temperature", "Temperature", SIGNED, 0., ""),
                        slider("colour.tint", "Tint", SIGNED, 0., ""),
                        choice(
                            "colour.range",
                            "Changes",
                            &[
                                "All colors",
                                "Reds",
                                "Yellows",
                                "Greens",
                                "Cyans",
                                "Blues",
                                "Magentas",
                            ],
                        ),
                        slider("colour.hue", "Hue", (-180., 180.), 0., "deg"),
                        slider("colour.saturation", "Saturation", SIGNED, 0., "%"),
                        slider("colour.lightness", "Lightness", SIGNED, 0., "%"),
                    ],
                },
                Section {
                    title: "Balance",
                    controls: &[
                        Choice {
                            id: "balance.tones",
                            label: "In",
                            options: &["Shadows", "Midtones", "Highlights"],
                            start: 1,
                        },
                        slider("balance.red", "Cyan to red", SIGNED, 0., ""),
                        slider("balance.green", "Magenta to green", SIGNED, 0., ""),
                        slider("balance.blue", "Yellow to blue", SIGNED, 0., ""),
                    ],
                },
            ],
            applies: true,
        },
        Tool {
            id: ToolId::Levels,
            label: "Levels",
            icon: "levels",
            sections: &[Section {
                title: "",
                controls: &[
                    choice(
                        "levels.channel",
                        "Channel",
                        &["All", "Red", "Green", "Blue"],
                    ),
                    LevelsGraph,
                    slider("levels.black", "Black point", (0., 255.), 0., ""),
                    gamma("levels.middle", "Middle"),
                    slider("levels.white", "White point", (0., 255.), 255., ""),
                    slider("levels.low", "Darkest output", (0., 255.), 0., ""),
                    slider("levels.high", "Lightest output", (0., 255.), 255., ""),
                    Buttons(&[Cmd::AutoLevels]),
                ],
            }],
            applies: true,
        },
        Tool {
            id: ToolId::Curves,
            label: "Curves",
            icon: "curves",
            sections: &[Section {
                title: "",
                controls: &[
                    choice(
                        "curves.channel",
                        "Channel",
                        &["All", "Red", "Green", "Blue"],
                    ),
                    CurveGraph,
                    Note("Drag the line to bend it. A double click on a point removes it."),
                ],
            }],
            applies: true,
        },
        Tool {
            id: ToolId::Detail,
            label: "Sharpness, blur, noise",
            icon: "detail",
            sections: &[
                Section {
                    title: "Sharpness",
                    controls: &[
                        slider("sharpen.amount", "Amount", (0., 300.), 0., "%"),
                        fine("sharpen.radius", "Radius", (0.1, 20.), 1., "px"),
                        slider("sharpen.threshold", "Threshold", (0., 255.), 0., ""),
                    ],
                },
                Section {
                    title: "Blur",
                    controls: &[
                        choice("blur.kind", "Kind", &["Gaussian", "Box", "Motion"]),
                        fine("blur.radius", "Radius", (0., 100.), 0., "px"),
                        slider("blur.angle", "Motion angle", (0., 360.), 0., "deg"),
                    ],
                },
                Section {
                    title: "Noise",
                    controls: &[
                        slider("noise.reduce", "Reduce", PERCENT, 0., ""),
                        slider("noise.add", "Add", PERCENT, 0., ""),
                    ],
                },
            ],
            applies: true,
        },
        Tool {
            id: ToolId::Effects,
            label: "Effects",
            icon: "effects",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        choice(
                            "effect.kind",
                            "Effect",
                            &[
                                "None",
                                "Sepia",
                                "Greyscale",
                                "Invert",
                                "Threshold",
                                "Posterize",
                                "Solarize",
                                "Replace hue",
                            ],
                        ),
                        slider("effect.hue", "New hue", (0., 360.), 0., "deg"),
                        slider("effect.strength", "Strength", PERCENT, 100., "%"),
                    ],
                },
                Section {
                    title: "Black and white",
                    controls: &[
                        switch("mono.on", "Mix from channels", false),
                        slider("mono.red", "Red", (-200., 200.), 40., "%"),
                        slider("mono.green", "Green", (-200., 200.), 40., "%"),
                        slider("mono.blue", "Blue", (-200., 200.), 20., "%"),
                    ],
                },
                Section {
                    title: "Vignette",
                    controls: &[
                        slider("vignette.strength", "Strength", SIGNED, 0., ""),
                        slider("vignette.radius", "Radius", PERCENT, 70., "%"),
                    ],
                },
            ],
            applies: true,
        },
        Tool {
            id: ToolId::Overlay,
            label: "Watermark and frame",
            icon: "overlay",
            sections: &[
                Section {
                    title: "Watermark",
                    controls: &[
                        choice("mark.kind", "From", &["Text", "Picture"]),
                        field("mark.text", "Text", "Olena Koval, 2026"),
                        Anchor {
                            id: "mark.place",
                            label: "Place",
                        },
                        switch("mark.tile", "Repeat over the picture", false),
                        slider("mark.size", "Size", (1., 100.), 12., "%"),
                        slider("mark.opacity", "Opacity", PERCENT, 40., "%"),
                        slider("mark.angle", "Angle", (-180., 180.), 0., "deg"),
                    ],
                },
                Section {
                    title: "Frame",
                    controls: &[
                        slider("frame.width", "Width", (0., 400.), 0., "px"),
                        choice("frame.place", "Goes", &["Around", "Over the edge"]),
                        Colours,
                    ],
                },
            ],
            applies: true,
        },
    ],
    &[
        Tool {
            id: ToolId::Retouch,
            label: "Remove objects and red eye",
            icon: "retouch",
            sections: &[
                Section {
                    title: "Objects",
                    controls: &[
                        slider("retouch.size", "Brush size", (5., 500.), 60., "px"),
                        Note("Paint over the object; the area is filled when you let go."),
                        Buttons(&[Cmd::RemoveObject]),
                    ],
                },
                Section {
                    title: "Red eye",
                    controls: &[
                        Note("Click an eye, or let Pixelforge find them."),
                        Buttons(&[Cmd::RedEyeAuto]),
                    ],
                },
            ],
            applies: false,
        },
        Tool {
            id: ToolId::Cutout,
            label: "Cut out",
            icon: "cutout",
            sections: &[
                Section {
                    title: "",
                    controls: &[
                        choice("cutout.what", "Keeps", &["Main subject", "Clicked object"]),
                        choice("cutout.model", "Model", &["Precise", "Fast"]),
                        choice(
                            "cutout.result",
                            "Background",
                            &["Transparent", "Color", "Selection", "New layer"],
                        ),
                        slider("cutout.threshold", "Threshold", PERCENT, 50., "%"),
                        slider("cutout.feather", "Feather", (0., 50.), 1., "px"),
                        switch("cutout.hair", "Refine hair and fur", true),
                        Buttons(&[Cmd::CutOut]),
                    ],
                },
                Section {
                    title: "Fix the mask by hand",
                    controls: &[
                        choice("cutout.brush", "Brush", &["Keep", "Remove"]),
                        slider("cutout.size", "Size", (1., 500.), 40., "px"),
                    ],
                },
            ],
            applies: false,
        },
        Tool {
            id: ToolId::Restore,
            label: "Upscale, denoise, colorize",
            icon: "restore",
            sections: &[
                Section {
                    title: "Upscale",
                    controls: &[
                        choice("upscale.factor", "Size", &["2x", "4x"]),
                        choice("upscale.kind", "Picture", &["Photo", "Illustration"]),
                        Buttons(&[Cmd::Upscale]),
                    ],
                },
                Section {
                    title: "Noise",
                    controls: &[
                        slider("denoise.strength", "Strength", PERCENT, 50., "%"),
                        Buttons(&[Cmd::Denoise]),
                    ],
                },
                Section {
                    title: "Black and white photo",
                    controls: &[
                        Note("The colors are a guess, not a record of the real ones."),
                        Buttons(&[Cmd::Colorize]),
                    ],
                },
            ],
            applies: false,
        },
    ],
];

impl Control {
    /// The name of the control's value, for those that have one.
    pub fn id(&self) -> Option<&'static str> {
        match self {
            Slider { id, .. }
            | Choice { id, .. }
            | Switch { id, .. }
            | Field { id, .. }
            | Anchor { id, .. } => Some(id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::has_icon;
    use std::collections::HashSet;

    fn tools() -> impl Iterator<Item = &'static Tool> {
        GROUPS.iter().flat_map(|group| group.iter())
    }

    fn controls() -> impl Iterator<Item = &'static Control> {
        tools().flat_map(|tool| tool.sections.iter().flat_map(|s| s.controls.iter()))
    }

    #[test]
    fn every_tool_has_its_own_name_and_drawing() {
        let labels: HashSet<_> = tools().map(|tool| tool.label).collect();
        let icons: HashSet<_> = tools().map(|tool| tool.icon).collect();
        assert_eq!((labels.len(), icons.len()), (24, 24));
        for tool in tools() {
            assert!(has_icon(tool.icon), "{}", tool.icon);
            assert_eq!(tool.id.get().label, tool.label);
        }
    }

    #[test]
    fn every_value_has_one_name_and_a_start_inside_its_range() {
        let mut seen = HashSet::new();
        for tool in tools() {
            for control in tool.sections.iter().flat_map(|s| s.controls.iter()) {
                // The selection tools share their common sections on purpose.
                if let Some(id) = control.id()
                    && !id.starts_with("selection.")
                {
                    assert!(seen.insert(id), "{id} is used twice");
                }
                match control {
                    Slider {
                        id, range, start, ..
                    } => assert!((range.0..=range.1).contains(start), "{id}"),
                    Choice {
                        id, options, start, ..
                    } => assert!(options.len() > 1 && *start < options.len(), "{id}"),
                    _ => {}
                }
            }
        }
        assert!(seen.len() > 80);
    }

    /// What the spec lists for the sub-panels, by a value or a command that
    /// answers it. A line added to the spec needs its control here.
    #[test]
    fn the_sub_panels_hold_what_the_spec_lists() {
        let ids: HashSet<_> = controls().filter_map(Control::id).collect();
        let commands: HashSet<_> = controls()
            .filter_map(|control| match control {
                Buttons(commands) => Some(commands.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        for (spec, id) in [
            ("GE-03", "warp.angle"),
            ("GE-05", "crop.grid"),
            ("GE-06", "crop.ratio"),
            ("GE-06", "crop.left"),
            ("GE-07", "trim.by"),
            ("GE-10", "crop.lossless"),
            ("GE-12", "warp.lens"),
            ("SL-01", "marquee.shape"),
            ("SL-02", "lasso.kind"),
            ("SL-03", "wand.tolerance"),
            ("SL-04", "wand.area"),
            ("SL-05", "move.scale"),
            ("PT-01", "brush.pressure"),
            ("PT-02", "pencil.size"),
            ("PT-03", "eraser.to"),
            ("PT-04", "fill.tolerance"),
            ("PT-05", "gradient.repeat"),
            ("PT-06", "shape.kind"),
            ("PT-07", "text.words"),
            ("PT-08", "eyedropper.area"),
            ("AD-01", "light.brightness"),
            ("AD-02", "light.gamma"),
            ("AD-03", "light.exposure"),
            ("AD-04", "levels.black"),
            ("AD-05", "curves.channel"),
            ("AD-06", "colour.range"),
            ("AD-07", "mono.red"),
            ("AD-08", "balance.tones"),
            ("AD-09", "colour.temperature"),
            ("AD-11", "sharpen.threshold"),
            ("AD-12", "blur.kind"),
            ("AD-13", "noise.reduce"),
            ("AD-14", "effect.kind"),
            ("AD-14", "effect.hue"),
            ("AD-15", "light.shadows"),
            ("AD-16", "light.local"),
            ("AD-17", "vignette.radius"),
            ("AD-19", "mark.tile"),
            ("AD-20", "frame.width"),
            ("AI-01", "cutout.model"),
            ("AI-02", "cutout.what"),
            ("AI-03", "cutout.hair"),
            ("AI-04", "cutout.brush"),
            ("AI-06", "retouch.size"),
            ("AI-07", "upscale.kind"),
        ] {
            assert!(ids.contains(id), "{spec}: {id}");
        }
        for (spec, command) in [
            ("GE-04", Cmd::Straighten),
            ("GE-11", Cmd::PerspectiveAuto),
            ("SL-06", Cmd::Feather),
            ("SL-07", Cmd::PatternFill),
            ("SL-08", Cmd::QuickMask),
            ("SL-09", Cmd::SaveSelection),
            ("SL-11", Cmd::InvertSelection),
            ("PT-09", Cmd::ImportPalette),
            ("AD-10", Cmd::AutoColour),
            ("AD-18", Cmd::RedEyeAuto),
            ("AI-05", Cmd::RemoveObject),
            ("AI-08", Cmd::Denoise),
            ("AI-09", Cmd::Colorize),
        ] {
            assert!(commands.contains(&command), "{spec}: {command:?}");
        }
    }
}
