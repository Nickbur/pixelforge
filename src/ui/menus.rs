//! The menus: the system's menu bar on macOS, a row under the title bar on
//! Windows. Both hold the same commands (spec UX-06).

use super::command::{Cmd, Run};
use super::tools::{GROUPS, ToolId};
#[cfg(target_os = "macos")]
use crate::config::PRODUCT_NAME;
use gpui_kit::*;

#[cfg(target_os = "macos")]
actions!(pixelforge, [HideApp, HideOtherApps, ShowAllApps]);

fn item(cmd: Cmd) -> MenuItem {
    MenuItem::action(cmd.label(), Run(cmd))
}

fn line() -> MenuItem {
    MenuItem::separator()
}

/// The menus in order. The app's own menu exists on macOS only; elsewhere its
/// commands close File and Help.
pub fn menus(mac: bool) -> Vec<Menu> {
    let tools = |group: usize| GROUPS[group].iter().map(|tool| item(Cmd::Tool(tool.id)));
    let mut file = vec![
        item(Cmd::Open),
        line(),
        item(Cmd::Save),
        item(Cmd::SaveAs),
        item(Cmd::SaveFrame),
        line(),
        item(Cmd::EditMetadata),
        line(),
        item(Cmd::Previous),
        item(Cmd::Next),
        item(Cmd::First),
        item(Cmd::Last),
    ];
    if !mac {
        file.extend([line(), item(Cmd::Settings), line(), item(Cmd::Close)]);
    }
    let mut menus = vec![
        Menu::new("File").items(file),
        Menu::new("Edit").items([
            item(Cmd::Undo),
            item(Cmd::Redo),
            line(),
            item(Cmd::Cut),
            item(Cmd::Copy),
            item(Cmd::Paste),
            line(),
            MenuItem::submenu(Menu::new("Draw").items(tools(2))),
            item(Cmd::SwapColours),
        ]),
        Menu::new("Image").items([
            item(Cmd::RotateLeft),
            item(Cmd::RotateRight),
            item(Cmd::RotateHalf),
            item(Cmd::FlipHorizontal),
            item(Cmd::FlipVertical),
            line(),
            item(Cmd::Crop),
            item(Cmd::Trim),
            item(Cmd::Tool(ToolId::Warp)),
            line(),
            item(Cmd::Resize),
            item(Cmd::CanvasSize),
        ]),
        Menu::new("Layer").items([
            item(Cmd::NewLayer),
            item(Cmd::DuplicateLayer),
            item(Cmd::RenameLayer),
            item(Cmd::DeleteLayer),
            line(),
            item(Cmd::LayerUp),
            item(Cmd::LayerDown),
            line(),
            item(Cmd::MergeDown),
            item(Cmd::MergeLayers),
            item(Cmd::MergeAll),
        ]),
        Menu::new("Selection").items([
            item(Cmd::SelectAll),
            item(Cmd::Deselect),
            item(Cmd::InvertSelection),
            line(),
            item(Cmd::Feather),
            item(Cmd::Grow),
            item(Cmd::Shrink),
            item(Cmd::BorderSelection),
            item(Cmd::SmoothSelection),
            line(),
            item(Cmd::QuickMask),
            item(Cmd::SaveSelection),
            item(Cmd::LoadSelection),
        ]),
        Menu::new("Adjust").items(
            [
                item(Cmd::AutoLevels),
                item(Cmd::AutoContrast),
                item(Cmd::AutoColour),
                line(),
            ]
            .into_iter()
            .chain(tools(3)),
        ),
        Menu::new("AI").items(
            [item(Cmd::CutOut), item(Cmd::RemoveObject), line()]
                .into_iter()
                .chain(tools(4)),
        ),
        Menu::new("View").items([
            item(Cmd::Editor),
            item(Cmd::Info),
            item(Cmd::Layers),
            line(),
            item(Cmd::ZoomIn),
            item(Cmd::ZoomOut),
            item(Cmd::ZoomFit),
            item(Cmd::ZoomWidth),
            item(Cmd::ZoomHeight),
            item(Cmd::ZoomActual),
            line(),
            item(Cmd::PixelGrid),
            item(Cmd::Grid),
            item(Cmd::Rulers),
            item(Cmd::Guides),
            line(),
            item(Cmd::Compare),
            item(Cmd::Difference),
            line(),
            item(Cmd::PlayPause),
            item(Cmd::FrameBack),
            item(Cmd::FrameForward),
            item(Cmd::Speed),
            line(),
            item(Cmd::Slideshow),
            item(Cmd::FullScreen),
        ]),
    ];
    if mac {
        #[cfg(target_os = "macos")]
        menus.insert(
            0,
            Menu::new(PRODUCT_NAME).items([
                item(Cmd::About),
                line(),
                item(Cmd::Settings),
                line(),
                MenuItem::action("Hide Pixelforge", HideApp),
                MenuItem::action("Hide others", HideOtherApps),
                MenuItem::action("Show all", ShowAllApps),
                line(),
                item(Cmd::Close),
            ]),
        );
    } else {
        menus.push(Menu::new("Help").items([item(Cmd::About)]));
    }
    menus
}

/// Put the menus into the system's menu bar, or where the window's own menu
/// row reads them from.
pub fn install(cx: &mut App, mac: bool) {
    if mac {
        #[cfg(target_os = "macos")]
        {
            cx.on_action(|_: &HideApp, cx| cx.hide());
            cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
            cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
            cx.bind_keys([
                KeyBinding::new("cmd-h", HideApp, None),
                KeyBinding::new("cmd-alt-h", HideOtherApps, None),
            ]);
        }
        cx.set_menus(menus(true));
    } else {
        let owned = menus(false).into_iter().map(Menu::owned).collect();
        base::GlobalState::global_mut(cx).set_app_menus(owned);
    }
}

#[cfg(test)]
mod tests {
    // Named imports: the glob of GPUI brings its own `test` attribute along.
    use super::{Cmd, GROUPS, Run, menus};
    use gpui_kit::{Menu, MenuItem};

    /// Every command a set of menus holds, submenus included.
    fn commands(menus: &[Menu]) -> Vec<Cmd> {
        menus
            .iter()
            .flat_map(|menu| menu.items.iter())
            .flat_map(|item| match item {
                MenuItem::Action { action, .. } => action
                    .as_any()
                    .downcast_ref::<Run>()
                    .map(|Run(cmd)| vec![*cmd])
                    .unwrap_or_default(),
                MenuItem::Submenu(menu) => commands(std::slice::from_ref(menu)),
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn both_systems_reach_the_same_commands() {
        let (mac, windows) = (commands(&menus(true)), commands(&menus(false)));
        for cmd in [
            Cmd::Open,
            Cmd::Settings,
            Cmd::About,
            Cmd::Close,
            Cmd::CutOut,
        ] {
            assert!(windows.contains(&cmd), "{cmd:?}");
            assert!(!cfg!(target_os = "macos") || mac.contains(&cmd), "{cmd:?}");
        }
    }

    #[test]
    fn every_editing_tool_but_the_selections_is_in_a_menu() {
        let windows = commands(&menus(false));
        for tool in GROUPS[2..].iter().flat_map(|group| group.iter()) {
            assert!(windows.contains(&Cmd::Tool(tool.id)), "{}", tool.label);
        }
    }
}
