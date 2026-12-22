//! Everything the app can be told to do. The menus, the toolbar, the keys and
//! the sub-panels' buttons all send a [`Cmd`] through one action, so a command
//! has one name, one key and one implementation.

use super::tools::ToolId;
use gpui_kit::{
    Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke, NoAction, OperatingSystem,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Run a command.
#[derive(Clone, Copy, Debug, PartialEq, Action)]
#[action(namespace = pixelforge, no_json)]
pub struct Run(pub Cmd);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cmd {
    // File
    Open,
    Save,
    SaveAs,
    SaveFrame,
    EditMetadata,
    Previous,
    Next,
    First,
    Last,
    Settings,
    About,
    Close,
    // Edit
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    // The whole picture
    RotateLeft,
    RotateRight,
    RotateHalf,
    FlipHorizontal,
    FlipVertical,
    Resize,
    CanvasSize,
    Crop,
    ResetCrop,
    Trim,
    AutoLevels,
    AutoContrast,
    AutoColour,
    Straighten,
    PerspectiveCorners,
    PerspectiveAuto,
    // Selection
    SelectAll,
    Deselect,
    InvertSelection,
    Feather,
    Grow,
    Shrink,
    BorderSelection,
    SmoothSelection,
    QuickMask,
    SaveSelection,
    LoadSelection,
    FillSelection,
    StrokeSelection,
    PatternFill,
    // Layers
    NewLayer,
    DuplicateLayer,
    DeleteLayer,
    RenameLayer,
    LayerUp,
    LayerDown,
    MergeDown,
    MergeLayers,
    MergeAll,
    // View
    ZoomIn,
    ZoomOut,
    ZoomFit,
    ZoomWidth,
    ZoomHeight,
    ZoomActual,
    PixelGrid,
    Grid,
    Rulers,
    Guides,
    Info,
    Compare,
    Difference,
    Slideshow,
    FullScreen,
    Editor,
    Layers,
    // Frames and pages
    PlayPause,
    FrameBack,
    FrameForward,
    Speed,
    // Tools
    Tool(ToolId),
    Apply,
    Reset,
    SwapColours,
    PickFromScreen,
    ImportPalette,
    SavePalette,
    PaletteFromPicture,
    FixText,
    RedEyeAuto,
    // Local AI
    CutOut,
    RemoveObject,
    Upscale,
    Denoise,
    Colorize,
    // Keys with more than one meaning
    Left,
    Right,
    Up,
    Down,
    FarLeft,
    FarRight,
    FarUp,
    FarDown,
    Confirm,
    Cancel,
    CancelTask,
}

impl Cmd {
    pub fn label(self) -> &'static str {
        use Cmd::*;
        match self {
            Open => "Open...",
            Save => "Save",
            SaveAs => "Save as...",
            SaveFrame => "Save this frame...",
            EditMetadata => "Edit metadata...",
            Previous => "Previous picture",
            Next => "Next picture",
            First => "First picture",
            Last => "Last picture",
            Settings => "Settings...",
            About => "About Pixelforge",
            Close => "Quit Pixelforge",
            Undo => "Undo",
            Redo => "Redo",
            Cut => "Cut",
            Copy => "Copy",
            Paste => "Paste",
            RotateLeft => "Rotate left",
            RotateRight => "Rotate right",
            RotateHalf => "Rotate 180 degrees",
            FlipHorizontal => "Flip horizontally",
            FlipVertical => "Flip vertically",
            Resize => "Resize...",
            CanvasSize => "Canvas size...",
            Crop => "Crop",
            ResetCrop => "Whole picture",
            Trim => "Trim empty margins",
            AutoLevels => "Auto levels",
            AutoContrast => "Auto contrast",
            AutoColour => "Auto color",
            Straighten => "Draw the horizon",
            PerspectiveCorners => "Set four corners",
            PerspectiveAuto => "Straighten walls",
            SelectAll => "Select all",
            Deselect => "Deselect",
            InvertSelection => "Invert selection",
            Feather => "Feather",
            Grow => "Grow",
            Shrink => "Shrink",
            BorderSelection => "Border",
            SmoothSelection => "Smooth",
            QuickMask => "Quick mask",
            SaveSelection => "Save selection...",
            LoadSelection => "Load selection...",
            FillSelection => "Fill",
            StrokeSelection => "Stroke",
            PatternFill => "Pattern...",
            NewLayer => "New layer",
            DuplicateLayer => "Duplicate layer",
            DeleteLayer => "Delete layer",
            RenameLayer => "Rename layer",
            LayerUp => "Move layer up",
            LayerDown => "Move layer down",
            MergeDown => "Merge down",
            MergeLayers => "Merge selected layers",
            MergeAll => "Merge all layers",
            ZoomIn => "Zoom in",
            ZoomOut => "Zoom out",
            ZoomFit => "Fit to window",
            ZoomWidth => "Fit width",
            ZoomHeight => "Fit height",
            ZoomActual => "Actual size",
            PixelGrid => "Pixel grid",
            Grid => "Grid",
            Rulers => "Rulers",
            Guides => "Snap to guides",
            Info => "Info",
            Compare => "Compare with...",
            Difference => "Show the difference",
            Slideshow => "Slideshow",
            FullScreen => "Full screen",
            Editor => "Edit",
            Layers => "Layers",
            PlayPause => "Play or pause",
            FrameBack => "Previous frame",
            FrameForward => "Next frame",
            Speed => "Animation speed",
            Tool(tool) => tool.get().label,
            Apply => "Apply",
            Reset => "Reset",
            SwapColours => "Swap colors",
            PickFromScreen => "Pick from the screen",
            ImportPalette => "Import...",
            SavePalette => "Save...",
            PaletteFromPicture => "From the picture",
            FixText => "Fix on the picture",
            RedEyeAuto => "Find red eyes",
            CutOut => "Cut out",
            RemoveObject => "Remove what is selected",
            Upscale => "Upscale",
            Denoise => "Remove noise",
            Colorize => "Colorize",
            Left => "Left",
            Right => "Right",
            Up => "Up",
            Down => "Down",
            FarLeft => "Far left",
            FarRight => "Far right",
            FarUp => "Far up",
            FarDown => "Far down",
            Confirm => "Confirm",
            Cancel => "Cancel",
            CancelTask => "Cancel the task",
        }
    }

    /// The name the settings know the command by.
    pub fn name(self) -> String {
        format!("{self:?}")
    }

    /// The first key of the command, as a tooltip shows it.
    pub fn key(self) -> Option<String> {
        in_use()
            .into_iter()
            .find(|(_, cmd, _)| *cmd == self)
            .map(|(keys, ..)| pretty(&keys))
    }
}

/// Where a key works: everywhere in the window, or only while no text field
/// has the cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Where {
    Window,
    Picture,
}

pub const WINDOW: &str = "Pixelforge";
/// The window while the picture, not a text field or a dialog, takes the keys.
const PICTURE: &str = "Pixelforge && !Dialog && !Input";

/// A key with Cmd on macOS and Ctrl elsewhere.
#[cfg(target_os = "macos")]
macro_rules! command {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! command {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

const KEYS: &[(&str, Cmd, Where)] = {
    use Where::*;
    &[
        (command!("o"), Cmd::Open, Window),
        (command!("s"), Cmd::Save, Window),
        (command!("shift-s"), Cmd::SaveAs, Window),
        (command!(","), Cmd::Settings, Window),
        (command!("q"), Cmd::Close, Window),
        (command!("w"), Cmd::Close, Window),
        (command!("e"), Cmd::Editor, Window),
        (command!("i"), Cmd::Info, Window),
        (command!("z"), Cmd::Undo, Picture),
        (command!("shift-z"), Cmd::Redo, Picture),
        (command!("y"), Cmd::Redo, Picture),
        (command!("x"), Cmd::Cut, Picture),
        (command!("c"), Cmd::Copy, Picture),
        (command!("v"), Cmd::Paste, Picture),
        (command!("a"), Cmd::SelectAll, Picture),
        (command!("d"), Cmd::Deselect, Picture),
        (command!("shift-i"), Cmd::InvertSelection, Picture),
        (command!("l"), Cmd::RotateLeft, Picture),
        (command!("r"), Cmd::RotateRight, Picture),
        (command!("shift-h"), Cmd::FlipHorizontal, Picture),
        (command!("shift-v"), Cmd::FlipVertical, Picture),
        (command!("alt-i"), Cmd::Resize, Picture),
        (command!("alt-c"), Cmd::CanvasSize, Picture),
        (command!("shift-n"), Cmd::NewLayer, Picture),
        (command!("j"), Cmd::DuplicateLayer, Picture),
        (command!("]"), Cmd::LayerUp, Picture),
        (command!("["), Cmd::LayerDown, Picture),
        (command!("shift-e"), Cmd::MergeDown, Picture),
        (command!("="), Cmd::ZoomIn, Picture),
        (command!("+"), Cmd::ZoomIn, Picture),
        ("+", Cmd::ZoomIn, Picture),
        ("=", Cmd::ZoomIn, Picture),
        (command!("-"), Cmd::ZoomOut, Picture),
        ("-", Cmd::ZoomOut, Picture),
        (command!("0"), Cmd::ZoomFit, Picture),
        ("0", Cmd::ZoomFit, Picture),
        (command!("1"), Cmd::ZoomActual, Picture),
        ("1", Cmd::ZoomActual, Picture),
        ("f5", Cmd::Slideshow, Window),
        ("f7", Cmd::Layers, Window),
        ("f11", Cmd::FullScreen, Window),
        #[cfg(target_os = "macos")]
        ("ctrl-cmd-f", Cmd::FullScreen, Window),
        ("pageup", Cmd::Previous, Picture),
        ("pagedown", Cmd::Next, Picture),
        ("home", Cmd::First, Picture),
        ("end", Cmd::Last, Picture),
        ("left", Cmd::Left, Picture),
        ("right", Cmd::Right, Picture),
        ("up", Cmd::Up, Picture),
        ("down", Cmd::Down, Picture),
        ("shift-left", Cmd::FarLeft, Picture),
        ("shift-right", Cmd::FarRight, Picture),
        ("shift-up", Cmd::FarUp, Picture),
        ("shift-down", Cmd::FarDown, Picture),
        ("space", Cmd::PlayPause, Picture),
        (",", Cmd::FrameBack, Picture),
        (".", Cmd::FrameForward, Picture),
        ("enter", Cmd::Confirm, Window),
        ("escape", Cmd::Cancel, Window),
        ("x", Cmd::SwapColours, Picture),
        ("h", Cmd::Tool(ToolId::Hand), Picture),
        ("v", Cmd::Tool(ToolId::Move), Picture),
        ("m", Cmd::Tool(ToolId::Marquee), Picture),
        ("l", Cmd::Tool(ToolId::Lasso), Picture),
        ("w", Cmd::Tool(ToolId::Wand), Picture),
        ("c", Cmd::Tool(ToolId::Crop), Picture),
        ("b", Cmd::Tool(ToolId::Brush), Picture),
        ("p", Cmd::Tool(ToolId::Pencil), Picture),
        ("e", Cmd::Tool(ToolId::Eraser), Picture),
        ("g", Cmd::Tool(ToolId::Fill), Picture),
        ("u", Cmd::Tool(ToolId::Shape), Picture),
        ("t", Cmd::Tool(ToolId::Text), Picture),
        ("i", Cmd::Tool(ToolId::Eyedropper), Picture),
    ]
};

/// Commands that have no key of their own at the start but may get one, next
/// to all those in [`KEYS`].
const MORE: [Cmd; 54] = [
    Cmd::SaveFrame,
    Cmd::EditMetadata,
    Cmd::About,
    Cmd::RotateHalf,
    Cmd::Crop,
    Cmd::Trim,
    Cmd::AutoLevels,
    Cmd::AutoContrast,
    Cmd::AutoColour,
    Cmd::Straighten,
    Cmd::PerspectiveCorners,
    Cmd::PerspectiveAuto,
    Cmd::Feather,
    Cmd::Grow,
    Cmd::Shrink,
    Cmd::BorderSelection,
    Cmd::SmoothSelection,
    Cmd::QuickMask,
    Cmd::SaveSelection,
    Cmd::LoadSelection,
    Cmd::FillSelection,
    Cmd::StrokeSelection,
    Cmd::PatternFill,
    Cmd::DeleteLayer,
    Cmd::RenameLayer,
    Cmd::MergeLayers,
    Cmd::MergeAll,
    Cmd::ZoomWidth,
    Cmd::ZoomHeight,
    Cmd::PixelGrid,
    Cmd::Grid,
    Cmd::Rulers,
    Cmd::Guides,
    Cmd::Compare,
    Cmd::Difference,
    Cmd::Speed,
    Cmd::PickFromScreen,
    Cmd::RedEyeAuto,
    Cmd::CutOut,
    Cmd::RemoveObject,
    Cmd::Upscale,
    Cmd::Denoise,
    Cmd::Colorize,
    Cmd::Tool(ToolId::Warp),
    Cmd::Tool(ToolId::Gradient),
    Cmd::Tool(ToolId::Light),
    Cmd::Tool(ToolId::Levels),
    Cmd::Tool(ToolId::Curves),
    Cmd::Tool(ToolId::Detail),
    Cmd::Tool(ToolId::Effects),
    Cmd::Tool(ToolId::Overlay),
    Cmd::Tool(ToolId::Retouch),
    Cmd::Tool(ToolId::Cutout),
    Cmd::Tool(ToolId::Restore),
];

thread_local! {
    /// The user's own keys, as the settings have them. Only the thread of the
    /// window asks for them.
    static OWN: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// Every key with its command: the standard ones, with the user's own in place
/// of those they changed.
fn in_use() -> Vec<(String, Cmd, Where)> {
    let own = OWN.with_borrow(BTreeMap::clone);
    let mut out: Vec<(String, Cmd, Where)> = Vec::new();
    for (keys, cmd, place) in KEYS {
        match own.get(&cmd.name()) {
            None => out.push(((*keys).to_string(), *cmd, *place)),
            Some(keys) if !keys.is_empty() && !out.iter().any(|(_, listed, _)| listed == cmd) => {
                out.push((keys.clone(), *cmd, place_of(keys, *place)));
            }
            Some(_) => {}
        }
    }
    for cmd in MORE {
        if let Some(keys) = own.get(&cmd.name()).filter(|keys| !keys.is_empty()) {
            out.push((keys.clone(), cmd, Where::Picture));
        }
    }
    out
}

/// Where the user's own keys for a command work. Keys that type a letter stay
/// out of the text fields, or Info set to "i" would open while a name is typed.
fn place_of(keys: &str, place: Where) -> Where {
    let types = Keystroke::parse_with_os(keys, HOST).is_ok_and(|keys| {
        let held = keys.modifiers;
        let letter = keys.key.chars().count() == 1 || keys.key == "space";
        letter && !(held.control || held.alt || held.platform)
    });
    if types { Where::Picture } else { place }
}

pub const HOST: OperatingSystem = if cfg!(target_os = "macos") {
    OperatingSystem::Mac
} else {
    OperatingSystem::Windows
};

/// The command these keys run now.
pub fn of_keys(keys: &Keystroke) -> Option<Cmd> {
    in_use()
        .into_iter()
        .find(|(listed, ..)| {
            Keystroke::parse_with_os(listed, HOST)
                .is_ok_and(|listed| listed.key == keys.key && listed.modifiers == keys.modifiers)
        })
        .map(|(_, cmd, _)| cmd)
}

/// The keys in use as bindings of `action`.
fn bound(cx: &App, action: impl Fn(Cmd) -> Box<dyn Action>) -> Vec<KeyBinding> {
    in_use()
        .into_iter()
        .filter_map(|(keys, cmd, place)| {
            let context = match place {
                Where::Window => WINDOW,
                Where::Picture => PICTURE,
            };
            let context = KeyBindingContextPredicate::parse(context).expect("a constant");
            let binding =
                KeyBinding::load(&keys, action(cmd), Some(Rc::new(context)), false, None, cx);
            // The settings file can be edited by hand.
            binding
                .inspect_err(|e| log::warn!("the settings have no such key: {e}"))
                .ok()
        })
        .collect()
}

pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    bound(cx, |cmd| Box::new(Run(cmd)))
}

/// Put the user's own keys in place of those bound before.
pub fn rebind(own: BTreeMap<String, String>, cx: &mut App) {
    // A later binding wins, so one that does nothing lets the old key go.
    let nothing = bound(cx, |_| Box::new(NoAction {}));
    OWN.set(own);
    cx.bind_keys(nothing);
    cx.bind_keys(bindings(cx));
}

/// Every command that can have a key, with the one it has now, for the list in
/// Settings.
pub fn keyed() -> Vec<(Cmd, String)> {
    let hidden = |cmd: &Cmd| {
        matches!(
            cmd,
            Cmd::Left
                | Cmd::Right
                | Cmd::Up
                | Cmd::Down
                | Cmd::FarLeft
                | Cmd::FarRight
                | Cmd::FarUp
                | Cmd::FarDown
                | Cmd::Confirm
                | Cmd::Cancel
        )
    };
    let mut rows: Vec<(Cmd, String)> = Vec::new();
    for cmd in KEYS.iter().map(|(_, cmd, _)| *cmd).chain(MORE) {
        if !hidden(&cmd) && !rows.iter().any(|(listed, _)| *listed == cmd) {
            rows.push((cmd, cmd.key().unwrap_or_default()));
        }
    }
    rows
}

/// "ctrl-shift-s" as people read it: "Ctrl+Shift+S".
fn pretty(keys: &str) -> String {
    // "ctrl--" ends in the key "-" itself.
    let (modifiers, key) = match keys.strip_suffix("--") {
        Some(modifiers) => (modifiers, "-"),
        None => keys
            .rsplit_once('-')
            .filter(|_| keys != "-")
            .unwrap_or(("", keys)),
    };
    let key = match key {
        "pageup" => "Page Up".to_string(),
        "pagedown" => "Page Down".to_string(),
        other => {
            let mut letters = other.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        }
    };
    modifiers
        .split('-')
        .filter(|modifier| !modifier.is_empty())
        .map(|modifier| match modifier {
            "cmd" => "Cmd",
            "shift" => "Shift",
            "alt" if cfg!(target_os = "macos") => "Option",
            "alt" => "Alt",
            _ => "Ctrl",
        })
        .chain([key.as_str()])
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_the_way_keyboards_are_labelled() {
        let command = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        assert_eq!(Cmd::SaveAs.key(), Some(format!("{command}+Shift+S")));
        assert_eq!(pretty(command!("-")), format!("{command}+-"));
        assert_eq!(pretty("-"), "-");
        assert_eq!(pretty("pagedown"), "Page Down");
        assert_eq!(Cmd::Tool(ToolId::Brush).key(), Some("B".to_string()));
        assert_eq!(Cmd::Trim.key(), None);
    }

    #[test]
    fn no_key_means_two_things() {
        let mut keys: Vec<&str> = KEYS.iter().map(|(keys, ..)| *keys).collect();
        let total = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), total);
        assert_eq!(in_use().len(), total);
        assert!(
            MORE.iter()
                .all(|cmd| !KEYS.iter().any(|(_, keyed, _)| keyed == cmd))
        );
    }

    #[test]
    fn every_tool_can_have_a_key() {
        let keyed = |tool| {
            let cmd = Cmd::Tool(tool);
            KEYS.iter().any(|(_, keyed, _)| *keyed == cmd) || MORE.contains(&cmd)
        };
        for tool in super::super::tools::GROUPS
            .iter()
            .flat_map(|group| group.iter())
        {
            assert!(keyed(tool.id), "{:?}", tool.id);
        }
    }

    #[test]
    fn a_key_of_the_user_s_that_types_a_letter_leaves_text_fields_alone() {
        OWN.with_borrow_mut(|own| {
            own.insert(Cmd::Info.name(), "i".into());
            own.insert(Cmd::Settings.name(), "f2".into());
        });
        let place = |wanted: Cmd| {
            in_use()
                .into_iter()
                .find(|(_, cmd, _)| *cmd == wanted)
                .map(|(.., place)| place)
        };
        assert_eq!(place(Cmd::Info), Some(Where::Picture));
        assert_eq!(place(Cmd::Settings), Some(Where::Window));
        OWN.with_borrow_mut(BTreeMap::clear);
    }

    #[test]
    fn the_key_list_names_each_command_once() {
        let rows = keyed();
        assert!(rows.iter().any(|(cmd, _)| *cmd == Cmd::Open));
        assert!(!rows.iter().any(|(cmd, _)| *cmd == Cmd::Confirm));
        assert_eq!(
            rows.iter().filter(|(cmd, _)| *cmd == Cmd::ZoomIn).count(),
            1
        );
    }
}
