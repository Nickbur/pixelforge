//! Opening pictures from Explorer and Finder (spec UX-06). Formats come in four
//! groups, each with a switch in Settings.
//!
//! Windows lets only the user choose the default app, so a group switched on
//! makes Pixelforge one of the choices: in Open with for each of its types, and
//! on a page of its own in Settings, Default apps. The installer switches all
//! groups on with `pixelforge --register-file-types`, and the uninstaller takes
//! everything away with `--remove-file-types`. It all sits under
//! `HKEY_CURRENT_USER`, as the installer is per user:
//! - a ProgID per extension (`Pixelforge.JPG`) under `Software\Classes`, with
//!   the type's name, the app's icon and the command that opens the file;
//! - that ProgID as a value of `Software\Classes\.jpg\OpenWithProgids`, which
//!   lists Pixelforge in Open with without touching the type's default;
//! - `Software\Clients\Media\Pixelforge\Capabilities` with the ProgIDs, named in
//!   `Software\RegisteredApplications`, which gives Pixelforge its page in
//!   Default apps.
//!
//! macOS knows the types from the app's Info.plist, so Open With has them by
//! itself. A group switched on makes Pixelforge what a double click opens;
//! switched off, Preview gets it back.
//!
//! Debug builds use their own names on Windows ("Pixelforge-Dev") and change
//! nothing on macOS, so developing never touches an installed copy's entries.

use crate::picture::decode::EXTENSIONS;

/// The formats behind one switch of Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Photo,
    Raw,
    Other,
    Svg,
}

const PHOTO: [&str; 11] = [
    "jpg", "jpeg", "jpe", "jfif", "png", "webp", "heic", "heif", "hif", "avif", "jxl",
];
const RAW: [&str; 17] = [
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "rw2", "raw", "rwl", "raf", "orf",
    "pef", "srw", "dng", "3fr",
];
const SVG: [&str; 2] = ["svg", "svgz"];

impl Group {
    pub const ALL: [Group; 4] = [Group::Photo, Group::Raw, Group::Other, Group::Svg];

    /// The switch of Settings this group stands behind.
    pub fn of_switch(id: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|group| group.switch() == id)
    }

    pub fn switch(self) -> &'static str {
        match self {
            Group::Photo => "types.photo",
            Group::Raw => "types.raw",
            Group::Other => "types.other",
            Group::Svg => "types.svg",
        }
    }

    /// The most usual one first.
    pub fn extensions(self) -> Vec<&'static str> {
        match self {
            Group::Photo => PHOTO.to_vec(),
            Group::Raw => RAW.to_vec(),
            Group::Svg => SVG.to_vec(),
            Group::Other => EXTENSIONS
                .into_iter()
                .filter(|e| !PHOTO.contains(e) && !RAW.contains(e) && !SVG.contains(e))
                .collect(),
        }
    }
}

/// Which groups are on, in the order of [`Group::ALL`].
pub fn all_on() -> [bool; 4] {
    Group::ALL.map(is_on)
}

#[cfg(windows)]
pub use platform::{choose_default, install, remove};
#[cfg(all(windows, not(test)))]
pub use platform::{is_on, set};

#[cfg(all(target_os = "macos", not(test)))]
pub use finder::{is_on, set};

/// The tests of the window switch nothing on the computer they run on.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
mod nowhere {
    use super::Group;
    use std::cell::Cell;

    thread_local! {
        static ON: Cell<[bool; 4]> = const { Cell::new([false; 4]) };
    }

    fn place(group: Group) -> usize {
        Group::ALL.iter().position(|g| *g == group).unwrap_or(0)
    }

    pub fn is_on(group: Group) -> bool {
        ON.get()[place(group)]
    }

    pub fn set(group: Group, on: bool) -> anyhow::Result<()> {
        let mut all = ON.get();
        all[place(group)] = on;
        ON.set(all);
        Ok(())
    }
}

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
pub use nowhere::{is_on, set};

/// What Windows gets to know.
#[cfg(any(windows, test))]
mod registry {
    use super::Group;
    use crate::config::APP_NAME;
    use std::path::Path;

    /// Where ProgIDs and the extensions' Open with lists live.
    pub const CLASSES: &str = r"Software\Classes";

    /// The registry list of apps that have a Default apps page.
    pub const REGISTERED_APPLICATIONS: &str = r"Software\RegisteredApplications";

    /// The key `RegisteredApplications` points at.
    pub fn capabilities() -> String {
        format!(r"Software\Clients\Media\{APP_NAME}\Capabilities")
    }

    /// The ProgID of one extension: `Pixelforge.JPG`.
    pub fn prog_id(extension: &str) -> String {
        format!("{APP_NAME}.{}", extension.to_ascii_uppercase())
    }

    /// The type's name in Explorer's Type column while Pixelforge opens it.
    pub fn type_name(extension: &str) -> String {
        let upper = extension.to_ascii_uppercase();
        if Group::Raw.extensions().contains(&extension) {
            format!("{upper} camera raw picture")
        } else {
            format!("{upper} picture")
        }
    }

    pub fn command(exe: &Path) -> String {
        format!("\"{}\" \"%1\"", exe.display())
    }

    /// A registry key to write, from `HKEY_CURRENT_USER`, with its string
    /// values; the default value has the empty name.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Key {
        pub path: String,
        pub values: Vec<(String, String)>,
    }

    fn key(path: String, values: &[(&str, String)]) -> Key {
        Key {
            path,
            values: values
                .iter()
                .map(|(name, value)| ((*name).to_string(), value.clone()))
                .collect(),
        }
    }

    /// Every key `exe` has with these extensions.
    pub fn keys(exe: &Path, extensions: &[&str]) -> Vec<Key> {
        let icon = format!("\"{}\",0", exe.display());
        let mut keys = Vec::new();
        let mut associations = Vec::new();
        for extension in extensions {
            let prog_id = prog_id(extension);
            let class = format!(r"{CLASSES}\{prog_id}");
            keys.push(key(class.clone(), &[("", type_name(extension))]));
            keys.push(key(format!(r"{class}\DefaultIcon"), &[("", icon.clone())]));
            keys.push(key(
                format!(r"{class}\shell\open\command"),
                &[("", command(exe))],
            ));
            keys.push(key(
                format!(r"{CLASSES}\.{extension}\OpenWithProgids"),
                &[(&prog_id, String::new())],
            ));
            associations.push((format!(".{extension}"), prog_id));
        }
        keys.push(key(
            capabilities(),
            &[
                ("ApplicationName", APP_NAME.to_string()),
                (
                    "ApplicationDescription",
                    "An image viewer with a built-in editor.".to_string(),
                ),
                ("ApplicationIcon", icon),
            ],
        ));
        keys.push(Key {
            path: format!(r"{}\FileAssociations", capabilities()),
            values: associations,
        });
        keys.push(key(
            REGISTERED_APPLICATIONS.to_string(),
            &[(APP_NAME, capabilities())],
        ));
        keys
    }

    /// What taking extensions away deletes.
    #[derive(Default)]
    pub struct Removal {
        /// Whole keys.
        pub keys: Vec<String>,
        /// A key and the value to delete from it.
        pub values: Vec<(String, String)>,
        /// Keys deleted only when nothing else is left in them, child before
        /// parent, so the registry ends as it was before.
        pub if_empty: Vec<String>,
    }

    pub fn removal(extensions: &[&str]) -> Removal {
        let mut removal = Removal::default();
        for extension in extensions {
            let prog_id = prog_id(extension);
            removal.keys.push(format!(r"{CLASSES}\{prog_id}"));
            let open_with = format!(r"{CLASSES}\.{extension}\OpenWithProgids");
            removal.values.push((open_with.clone(), prog_id));
            let listed = format!(r"{}\FileAssociations", capabilities());
            removal.values.push((listed, format!(".{extension}")));
            removal.if_empty.push(open_with);
            removal.if_empty.push(format!(r"{CLASSES}\.{extension}"));
        }
        removal
    }

    /// What goes with the last extension: the page in Default apps.
    pub fn page() -> Removal {
        Removal {
            keys: vec![format!(r"Software\Clients\Media\{APP_NAME}")],
            values: Vec::new(),
            if_empty: vec![
                r"Software\Clients\Media".to_string(),
                r"Software\Clients".to_string(),
            ],
        }
    }

    /// Pixelforge's own page in Default apps (Windows 11; Windows 10 opens the
    /// list), or the list while nothing is registered.
    pub fn default_apps_page(registered: bool) -> String {
        if registered {
            format!("ms-settings:defaultapps?registeredAppUser={APP_NAME}")
        } else {
            "ms-settings:defaultapps".to_string()
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::Group;
    use super::registry::{
        CLASSES, Key, REGISTERED_APPLICATIONS, Removal, capabilities, default_apps_page, keys,
        page, prog_id, removal,
    };
    use crate::config::APP_NAME;
    use anyhow::{Context, Result};
    use std::path::Path;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

    /// Write the keys of `groups` under `root` (`HKEY_CURRENT_USER` outside the
    /// tests).
    pub fn write(root: &RegKey, exe: &Path, groups: &[Group]) -> Result<()> {
        let extensions: Vec<&str> = groups.iter().flat_map(|g| g.extensions()).collect();
        for Key { path, values } in keys(exe, &extensions) {
            let (key, _) = root
                .create_subkey(&path)
                .with_context(|| format!("cannot create {path}"))?;
            for (name, value) in values {
                key.set_value(&name, &value)
                    .with_context(|| format!("cannot write {path}"))?;
            }
        }
        Ok(())
    }

    fn gone(outcome: std::io::Result<()>, what: &str) -> Result<()> {
        match outcome {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("cannot delete {what}")),
        }
    }

    fn is_empty(root: &RegKey, path: &str) -> bool {
        root.open_subkey_with_flags(path, KEY_READ)
            .and_then(|key| key.query_info())
            .is_ok_and(|info| info.sub_keys == 0 && info.values == 0)
    }

    fn take_away(root: &RegKey, removal: &Removal) -> Result<()> {
        for path in &removal.keys {
            gone(root.delete_subkey_all(path), path)?;
        }
        for (path, name) in &removal.values {
            if let Ok(key) = root.open_subkey_with_flags(path, KEY_SET_VALUE) {
                gone(key.delete_value(name), path)?;
            }
        }
        for path in &removal.if_empty {
            if is_empty(root, path) {
                gone(root.delete_subkey(path), path)?;
            }
        }
        Ok(())
    }

    /// Take away what [`write`] wrote for `groups`, and with the last of them
    /// the page in Default apps. The value that names the page goes only while
    /// it still points at Pixelforge's key.
    pub fn erase(root: &RegKey, groups: &[Group]) -> Result<()> {
        let extensions: Vec<&str> = groups.iter().flat_map(|g| g.extensions()).collect();
        take_away(root, &removal(&extensions))?;
        if Group::ALL.iter().any(|group| is_on_in(root, *group)) {
            return Ok(());
        }
        take_away(root, &page())?;
        if is_registered_in(root)
            && let Ok(key) =
                root.open_subkey_with_flags(REGISTERED_APPLICATIONS, KEY_SET_VALUE | KEY_READ)
        {
            gone(key.delete_value(APP_NAME), REGISTERED_APPLICATIONS)?;
        }
        Ok(())
    }

    /// Whether `RegisteredApplications` under `root` names Pixelforge's key.
    pub fn is_registered_in(root: &RegKey) -> bool {
        root.open_subkey_with_flags(REGISTERED_APPLICATIONS, KEY_READ)
            .and_then(|key| key.get_value::<String, _>(APP_NAME))
            .is_ok_and(|value| value == capabilities())
    }

    /// Whether the group's first type has its ProgID.
    pub fn is_on_in(root: &RegKey, group: Group) -> bool {
        let prog_id = prog_id(group.extensions()[0]);
        root.open_subkey_with_flags(format!(r"{CLASSES}\{prog_id}"), KEY_READ)
            .is_ok()
    }

    fn user() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// Explorer reads the new types at once.
    fn tell_explorer() {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        // SAFETY: SHCNE_ASSOCCHANGED takes no items; both pointers are null.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }

    /// The installer's part: a first install switches every group on, an update
    /// keeps those the user left on and points them at the new copy.
    pub fn install(exe: &Path) -> Result<()> {
        let root = user();
        let on: Vec<Group> = Group::ALL
            .into_iter()
            .filter(|group| is_on_in(&root, *group))
            .collect();
        let groups = if on.is_empty() { &Group::ALL[..] } else { &on };
        write(&root, exe, groups)?;
        tell_explorer();
        Ok(())
    }

    pub fn remove() -> Result<()> {
        erase(&user(), &Group::ALL)?;
        tell_explorer();
        Ok(())
    }

    #[cfg(not(test))]
    pub fn is_on(group: Group) -> bool {
        is_on_in(&user(), group)
    }

    #[cfg(not(test))]
    pub fn set(group: Group, on: bool) -> Result<()> {
        if on {
            write(&user(), &std::env::current_exe()?, &[group])?;
        } else {
            erase(&user(), &[group])?;
        }
        tell_explorer();
        Ok(())
    }

    /// The page of Windows' Settings where Pixelforge becomes the default.
    pub fn choose_default() -> String {
        default_apps_page(is_registered_in(&user()))
    }

    #[cfg(test)]
    mod tests {
        use super::super::registry::command;
        use super::*;
        use crate::scratch_registry::Scratch;

        fn exe() -> std::path::PathBuf {
            r"C:\Users\Taras Melnyk\AppData\Local\Programs\Pixelforge\pixelforge.exe".into()
        }

        #[test]
        fn writing_and_erasing_leaves_the_registry_as_it_was() {
            let scratch = Scratch::new("round-trip");
            write(&scratch.root, &exe(), &Group::ALL).unwrap();
            assert!(is_registered_in(&scratch.root));
            let open = format!(r"{CLASSES}\{}\shell\open\command", prog_id("webp"));
            let key = scratch.root.open_subkey_with_flags(open, KEY_READ).unwrap();
            assert_eq!(key.get_value::<String, _>("").unwrap(), command(&exe()));
            erase(&scratch.root, &Group::ALL).unwrap();
            assert!(!is_registered_in(&scratch.root));
            // Software\Classes and Software\RegisteredApplications are the
            // system's own; nothing of Pixelforge is left in them.
            let classes = scratch
                .root
                .open_subkey_with_flags(CLASSES, KEY_READ)
                .unwrap();
            assert_eq!(classes.query_info().unwrap().sub_keys, 0);
            assert!(scratch.root.open_subkey(r"Software\Clients").is_err());
            // Erasing again finds nothing and is fine.
            erase(&scratch.root, &Group::ALL).unwrap();
        }

        #[test]
        fn one_group_goes_and_the_others_stay() {
            let scratch = Scratch::new("groups");
            write(&scratch.root, &exe(), &Group::ALL).unwrap();
            erase(&scratch.root, &[Group::Svg]).unwrap();
            assert!(!is_on_in(&scratch.root, Group::Svg));
            assert!(is_on_in(&scratch.root, Group::Photo) && is_registered_in(&scratch.root));
            let listed = scratch
                .root
                .open_subkey_with_flags(format!(r"{}\FileAssociations", capabilities()), KEY_READ)
                .unwrap();
            assert!(listed.get_value::<String, _>(".svg").is_err());
            assert!(listed.get_value::<String, _>(".jpg").is_ok());
        }

        #[test]
        fn erasing_keeps_other_programs_entries() {
            let scratch = Scratch::new("others");
            let (png, _) = scratch
                .root
                .create_subkey(r"Software\Classes\.png\OpenWithProgids")
                .unwrap();
            png.set_value("XnViewMP.png", &"").unwrap();
            let (registered, _) = scratch.root.create_subkey(REGISTERED_APPLICATIONS).unwrap();
            registered
                .set_value("Other Viewer", &r"Software\Other\Capabilities")
                .unwrap();
            write(&scratch.root, &exe(), &Group::ALL).unwrap();
            erase(&scratch.root, &Group::ALL).unwrap();
            let names: Vec<String> = scratch
                .root
                .open_subkey_with_flags(r"Software\Classes\.png\OpenWithProgids", KEY_READ)
                .unwrap()
                .enum_values()
                .map(|value| value.unwrap().0)
                .collect();
            assert_eq!(names, ["XnViewMP.png"]);
            assert!(registered.get_value::<String, _>(APP_NAME).is_err());
            assert!(registered.get_value::<String, _>("Other Viewer").is_ok());
        }
    }
}

#[cfg(all(target_os = "macos", not(test)))]
mod finder {
    use super::Group;
    use anyhow::{Context, Result};
    use block2::DynBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSError, NSString};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "UniformTypeIdentifiers", kind = "framework")]
    unsafe extern "C" {}

    type Object = Retained<AnyObject>;

    fn workspace() -> Object {
        // SAFETY: the shared workspace always exists.
        unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] }
    }

    fn content_type(extension: &str) -> Option<Object> {
        let extension = NSString::from_str(extension);
        // SAFETY: the method takes a string and may return nil.
        unsafe { msg_send![class!(UTType), typeWithFilenameExtension: &*extension] }
    }

    fn path(url: &AnyObject) -> String {
        // SAFETY: `url` is an NSURL of a file, whose path is a string.
        let path: Option<Retained<NSString>> = unsafe { msg_send![url, path] };
        path.map(|path| path.to_string()).unwrap_or_default()
    }

    /// This app's bundle. A binary run from a terminal has none, and a debug
    /// build never becomes the default.
    fn own_bundle() -> Option<Object> {
        // SAFETY: the main bundle always exists and has an address.
        let url: Object = unsafe {
            let bundle: Object = msg_send![class!(NSBundle), mainBundle];
            msg_send![&*bundle, bundleURL]
        };
        let is_app = path(&url).ends_with(".app") && !cfg!(debug_assertions);
        is_app.then_some(url)
    }

    pub fn is_on(group: Group) -> bool {
        let (Some(own), Some(kind)) = (own_bundle(), content_type(group.extensions()[0])) else {
            return false;
        };
        // SAFETY: the method takes a UTType and may return nil.
        let opens: Option<Object> =
            unsafe { msg_send![&*workspace(), URLForApplicationToOpenContentType: &*kind] };
        opens.is_some_and(|app| path(&app) == path(&own))
    }

    pub fn set(group: Group, on: bool) -> Result<()> {
        let own = own_bundle().context("only the installed Pixelforge can open from Finder")?;
        let app = if on {
            own
        } else {
            let preview = NSString::from_str("com.apple.Preview");
            // SAFETY: the method takes a string and may return nil.
            let url: Option<Object> = unsafe {
                msg_send![&*workspace(), URLForApplicationWithBundleIdentifier: &*preview]
            };
            url.context("Preview is not on this Mac")?
        };
        for kind in group.extensions().into_iter().filter_map(content_type) {
            let nobody: Option<&DynBlock<dyn Fn(*mut NSError)>> = None;
            // SAFETY: an NSURL of an app, a UTType, and no completion handler.
            let () = unsafe {
                msg_send![
                    &*workspace(),
                    setDefaultApplicationAtURL: &*app,
                    toOpenContentType: &*kind,
                    completionHandler: nobody
                ]
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::registry::*;
    use super::*;
    use crate::config::APP_NAME;
    use std::path::PathBuf;

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Users\Taras Melnyk\AppData\Local\Programs\Pixelforge\pixelforge.exe")
    }

    fn find(keys: &[Key], path: &str) -> Key {
        keys.iter()
            .find(|key| key.path == path)
            .unwrap_or_else(|| panic!("no key {path}"))
            .clone()
    }

    #[test]
    fn every_format_is_behind_exactly_one_switch() {
        let mut all: Vec<&str> = Group::ALL.iter().flat_map(|g| g.extensions()).collect();
        assert_eq!(all.len(), EXTENSIONS.len());
        all.sort_unstable();
        let mut expected = EXTENSIONS.to_vec();
        expected.sort_unstable();
        assert_eq!(all, expected);
        for group in Group::ALL {
            assert_eq!(Group::of_switch(group.switch()), Some(group));
        }
        assert_eq!(Group::of_switch("settings.theme"), None);
    }

    #[test]
    fn each_type_gets_a_name_an_icon_and_a_command_and_no_default() {
        let keys = keys(&exe(), &["jpg", "cr3"]);
        let jpg = format!(r"Software\Classes\{APP_NAME}.JPG");
        assert_eq!(find(&keys, &jpg).values[0].1, "JPG picture");
        let icon = find(&keys, &format!(r"{jpg}\DefaultIcon"));
        assert_eq!(icon.values[0].1, format!("\"{}\",0", exe().display()));
        let open = find(&keys, &format!(r"{jpg}\shell\open\command"));
        assert!(open.values[0].1.ends_with(r#"pixelforge.exe" "%1""#));
        assert_eq!(type_name("cr3"), "CR3 camera raw picture");
        let listed = find(&keys, r"Software\Classes\.jpg\OpenWithProgids");
        assert_eq!(listed.values, [(prog_id("jpg"), String::new())]);
        // Nothing writes the default value of an extension's own key.
        assert!(!keys.iter().any(|key| key.path == r"Software\Classes\.jpg"));
        let page = find(&keys, &format!(r"{}\FileAssociations", capabilities()));
        assert_eq!(page.values[1], (".cr3".to_string(), prog_id("cr3")));
        let named = find(&keys, REGISTERED_APPLICATIONS);
        assert_eq!(named.values, [(APP_NAME.to_string(), capabilities())]);
    }

    #[test]
    fn removing_names_everything_written() {
        let removal = removal(&["svg"]);
        assert_eq!(removal.keys, [format!(r"{CLASSES}\{}", prog_id("svg"))]);
        assert_eq!(removal.values.len(), 2);
        assert_eq!(
            removal.if_empty,
            [
                r"Software\Classes\.svg\OpenWithProgids",
                r"Software\Classes\.svg"
            ]
        );
        assert!(page().keys[0].ends_with(APP_NAME));
        assert!(default_apps_page(true).ends_with(APP_NAME));
        assert_eq!(default_apps_page(false), "ms-settings:defaultapps");
    }

    /// The macOS app gets its document types from Cargo.toml.
    #[test]
    fn the_document_types_of_the_mac_app_are_the_same_list() {
        let manifest = include_str!("../Cargo.toml");
        let list = manifest.split("file-associations = [").nth(1).unwrap();
        let list = list.split("extensions = [").nth(1).unwrap();
        let named: Vec<&str> = list[..list.find(']').unwrap()]
            .split(',')
            .map(|item| item.trim().trim_matches('"'))
            .filter(|item| !item.is_empty())
            .collect();
        assert_eq!(named, EXTENSIONS);
    }

    #[test]
    fn a_switch_is_remembered() {
        assert_eq!(all_on(), [false; 4]);
        set(Group::Raw, true).unwrap();
        assert_eq!(all_on(), [false, true, false, false]);
        set(Group::Raw, false).unwrap();
    }
}
