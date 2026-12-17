//! One window with one picture (spec PF9): only one Pixelforge runs at a
//! time. A picture opened from Explorer or a terminal while it runs is handed
//! over as a request file in the data folder; the running copy takes it on its
//! next look and shows the picture. macOS sends an event instead.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const REQUEST_SUFFIX: &str = ".open-request";

/// What a launch, or a request of a later one, asks for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Wish {
    /// Show these pictures; none only brings the window to the front.
    Open(Vec<PathBuf>),
    /// `--quit`: the installer and the uninstaller ask a running copy to quit
    /// before they replace or remove the program.
    Quit,
    /// `--register-file-types`, from the installer (src/associations.rs).
    RegisterTypes,
    /// `--remove-file-types`, from the uninstaller.
    RemoveTypes,
}

/// Read the command line, without the program's name. Other words starting with
/// "--" are switches of no meaning here.
pub fn wish_from_args(args: impl IntoIterator<Item = OsString>) -> Wish {
    let mut files = Vec::new();
    for arg in args {
        match arg.to_str() {
            Some("--quit") => return Wish::Quit,
            Some("--register-file-types") => return Wish::RegisterTypes,
            Some("--remove-file-types") => return Wish::RemoveTypes,
            Some(switch) if switch.starts_with("--") => {}
            _ => files.push(PathBuf::from(arg)),
        }
    }
    Wish::Open(files)
}

/// The files of a macOS open-documents event, which come as `file://`
/// addresses with percent escapes.
pub fn files_from_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|url| url.strip_prefix("file://"))
        .map(|path| PathBuf::from(unescape(path)))
        .collect()
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Hand a wish to the running copy. Written under a temporary name and renamed,
/// so half a request is never read.
pub fn send(dir: &Path, wish: &Wish) -> Result<()> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!("{nanos:024}-{}{REQUEST_SUFFIX}", std::process::id());
    // The running copy has another working directory.
    let complete = |file: &PathBuf| std::path::absolute(file).unwrap_or_else(|_| file.clone());
    let wish = match wish {
        Wish::Open(files) => Wish::Open(files.iter().map(complete).collect()),
        other => other.clone(),
    };
    let temp = dir.join(format!("{name}.tmp"));
    std::fs::write(&temp, serde_json::to_string(&wish)?)
        .with_context(|| format!("cannot write {}", temp.display()))?;
    std::fs::rename(&temp, dir.join(&name))
        .with_context(|| format!("cannot hand the picture over in {}", dir.display()))
}

/// The newest request waiting in `dir`; all of them are cleared. The window
/// holds one picture, so of several the last wins, and quitting wins over all.
pub fn take(dir: &Path) -> Option<Wish> {
    let mut requests: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.to_string_lossy().ends_with(REQUEST_SUFFIX))
        .collect();
    requests.sort();
    let mut newest = None;
    for path in requests {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        match serde_json::from_str(&text) {
            Ok(_) if newest == Some(Wish::Quit) => {}
            Ok(wish) => newest = Some(wish),
            Err(e) => log::warn!("cannot read the request {}: {e}", path.display()),
        }
    }
    newest
}

/// Wait until no copy holds the lock named `id`. Says whether that came before
/// the time was up.
pub fn wait_for_exit(id: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let free = single_instance::SingleInstance::new(id).is_ok_and(|probe| probe.is_single());
        if free || Instant::now() >= deadline {
            return free;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn switches_are_told_apart_from_pictures() {
        let args = ["--scenario", "a b.png", "--later"].map(OsString::from);
        assert_eq!(wish_from_args(args), Wish::Open(vec!["a b.png".into()]));
        for (arg, wish) in [
            ("--quit", Wish::Quit),
            ("--register-file-types", Wish::RegisterTypes),
            ("--remove-file-types", Wish::RemoveTypes),
        ] {
            assert_eq!(wish_from_args([OsString::from(arg)]), wish);
        }
    }

    #[test]
    fn the_installer_waits_for_the_running_copy() {
        let folder = Folder::new("instance");
        let id = crate::config::single_instance_id(&folder.0.join(std::process::id().to_string()));
        std::fs::create_dir_all(folder.0.join(std::process::id().to_string())).unwrap();
        let running = single_instance::SingleInstance::new(&id).unwrap();
        if cfg!(target_os = "macos") {
            assert!(!wait_for_exit(&id, Duration::from_millis(150)));
        }
        drop(running);
        assert!(wait_for_exit(&id, Duration::from_secs(5)));
        send(&folder.0, &Wish::Quit).unwrap();
        send(&folder.0, &open("late.png")).unwrap();
        assert_eq!(take(&folder.0), Some(Wish::Quit));
    }

    fn open(path: impl Into<PathBuf>) -> Wish {
        Wish::Open(vec![path.into()])
    }

    #[test]
    fn finder_addresses_become_paths() {
        let urls = [
            "file:///Users/olena/Pictures/%D0%9B%D1%96%D1%81%20100%25.jpg".to_string(),
            "https://example.com/a.png".to_string(),
            "file:///odd%zz".to_string(),
        ];
        assert_eq!(
            files_from_urls(&urls),
            [
                PathBuf::from("/Users/olena/Pictures/Ліс 100%.jpg"),
                PathBuf::from("/odd%zz")
            ]
        );
    }

    #[test]
    fn the_running_copy_takes_the_last_picture_once() {
        let folder = Folder::new("requests");
        let dir = &folder.0;
        assert_eq!(take(dir), None);
        send(dir, &open(dir.join("first.png"))).unwrap();
        send(dir, &open(dir.join("second.png"))).unwrap();
        std::fs::write(dir.join("1-1.open-request.tmp"), "[").unwrap();
        assert_eq!(take(dir), Some(open(dir.join("second.png"))));
        assert_eq!(take(dir), None);
        assert!(dir.join("1-1.open-request.tmp").exists(), "half written");
    }

    #[test]
    fn a_damaged_request_is_dropped_and_a_relative_path_is_completed() {
        let folder = Folder::new("requests-damaged");
        std::fs::write(folder.0.join("1-1.open-request"), "not json").unwrap();
        assert_eq!(take(&folder.0), None);
        send(&folder.0, &open("near.png")).unwrap();
        let Some(Wish::Open(taken)) = take(&folder.0) else {
            panic!("no pictures in the request");
        };
        assert!(taken[0].is_absolute() && taken[0].ends_with("near.png"));
        assert_eq!(take(&folder.0.join("gone")), None);
    }
}
