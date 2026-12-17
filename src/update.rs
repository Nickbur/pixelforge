//! Updates, only when the user allows them. Pixelforge asks the latest GitHub
//! release for its `latest.json`, downloads the package it names, checks the
//! download against the signing key built into Pixelforge and only then puts it
//! in place. This is the only code that goes online, and it runs only with the
//! check at start switched on in Settings or after Check now there.
//!
//! The AI models are over a gigabyte and rarely change, so an update leaves
//! them out and the ones there are stay. `latest.json` names such a package
//! under the set of models it goes with ([`MODELS`]). A release with other
//! models has none for this copy, which then offers the download page.

use cargo_packager_updater::semver::Version;
use cargo_packager_updater::url::Url;
use cargo_packager_updater::{Config, Error, Update, UpdaterBuilder};
use std::path::Path;
#[cfg(any(target_os = "macos", test))]
use std::path::PathBuf;
use std::time::Duration;

/// The manifest the release workflow attaches to every published release.
const ENDPOINT: &str = "https://github.com/Nickbur/pixelforge/releases/latest/download/latest.json";
const RELEASES_URL: &str = "https://github.com/Nickbur/pixelforge/releases";

/// The public half of the key the release workflow signs packages with
/// (`cargo packager signer`). A download that doesn't match it is rejected.
const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk5NDM3QTlDNzRGNUQ2RTMKUldUajF2VjBuSHBEbWRyWEVzUjVwbWRPUlFSay91bjE3S296VkRGWmpvVzhKUUQvL2N4a0ZFY1AK";

/// The set of AI models this version works with: the release of the repository
/// they are downloaded from (runtime.json).
pub const MODELS: &str = "models-1";

/// Long enough for a package of some 50 MB on a slow line.
const TIMEOUT: Duration = Duration::from_secs(600);

/// Where updates come from: the release feed, or a test server in tests.
pub struct Feed {
    endpoint: Url,
    public_key: String,
}

impl Feed {
    pub fn official() -> Feed {
        Feed {
            endpoint: ENDPOINT.parse().expect("valid update endpoint"),
            public_key: PUBLIC_KEY.into(),
        }
    }
}

/// A newer version.
#[derive(Clone, Debug)]
pub struct Available {
    pub version: String,
    update: Update,
    /// It works with the models this copy has, so it can take its place.
    pub fits: bool,
}

/// The GitHub release page of `version`, with its notes and downloads.
pub fn release_page(version: &str) -> String {
    format!("{RELEASES_URL}/tag/v{version}")
}

/// Ask the feed whether a version newer than `current` is out.
pub fn check(feed: &Feed, current: &str) -> Result<Option<Available>, String> {
    let system = cargo_packager_updater::target().ok_or("there are no updates for this system")?;
    let found = |update: Option<Update>, fits| {
        update.map(|update| Available {
            version: update.version.clone(),
            update,
            fits,
        })
    };
    match ask(feed, current, &format!("{system}-{MODELS}")) {
        Ok(update) => Ok(found(update, true)),
        // No package for the models of this copy: the whole one it is.
        Err(Error::TargetNotFound(_)) => ask(feed, current, &system)
            .map(|update| found(update, false))
            .map_err(|e| describe(&e)),
        Err(e) => Err(describe(&e)),
    }
}

fn ask(feed: &Feed, current: &str, target: &str) -> Result<Option<Update>, Error> {
    let version: Version = current.parse()?;
    let config = Config {
        endpoints: vec![feed.endpoint.clone()],
        pubkey: feed.public_key.clone(),
        windows: None,
    };
    UpdaterBuilder::new(version, config)
        .header("User-Agent", format!("Pixelforge/{current}"))?
        .target(target)
        .timeout(TIMEOUT)
        .build()?
        .check()
}

/// Download the package. The bytes come back only when their signature matches
/// the built-in key.
pub fn download(available: &Available) -> Result<Vec<u8>, String> {
    available.update.download().map_err(|e| describe(&e))
}

/// The library's error in words for the line in Settings: the cases people meet
/// get plain text, anything else keeps the library's message.
fn describe(error: &Error) -> String {
    match error {
        Error::ReleaseNotFound => "GitHub has no release of Pixelforge to compare with".into(),
        Error::Reqwest(e) if e.is_timeout() => "GitHub took too long to answer".into(),
        Error::Reqwest(e) if e.is_connect() => "no connection to GitHub".into(),
        Error::Minisign(_) => {
            "the download doesn't match Pixelforge's signing key, so it was not installed".into()
        }
        other => other.to_string(),
    }
}

/// Whether the running copy can replace itself: one put there by the installer
/// on Windows, or a `Pixelforge.app` on macOS. A portable copy, a package
/// manager's and a build from source update the way they were installed.
pub fn can_install() -> bool {
    !cfg!(debug_assertions)
        && std::env::current_exe().is_ok_and(|exe| platform::installed_by_installer(&exe))
}

/// Whether `exe` sits directly in `dir`. Windows paths compare without case.
#[cfg(any(windows, test))]
fn exe_in_dir(exe: &Path, dir: &Path) -> bool {
    let Some(parent) = exe.parent() else {
        return false;
    };
    let plain = |path: &Path| {
        let text = path.to_string_lossy().replace('\\', "/");
        let text = text.trim_end_matches('/').to_string();
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    plain(parent) == plain(dir)
}

/// Whether `exe` is the binary inside an `.app` bundle.
#[cfg(any(target_os = "macos", test))]
fn exe_in_app_bundle(exe: &Path) -> bool {
    exe.to_string_lossy()
        .replace('\\', "/")
        .contains(".app/Contents/MacOS/")
}

/// Where the models are in a bundle.
#[cfg(any(target_os = "macos", test))]
const IN_BUNDLE: &str = "Contents/Resources/models";

/// Put a second copy of the bundle's models into `folder`. On a Mac's own disk
/// that is a clone: it takes no time and no room.
#[cfg(any(target_os = "macos", test))]
fn set_aside(app: &Path, folder: &Path) -> Result<Option<PathBuf>, String> {
    let models = app.join(IN_BUNDLE);
    if !models.is_dir() {
        return Ok(None);
    }
    let aside = folder.join("models");
    copy_folder(&models, &aside)?;
    Ok(Some(aside))
}

/// Give a bundle that came without models those set aside. The same files under
/// the same seal: the new bundle was signed with them in it.
#[cfg(any(target_os = "macos", test))]
fn give_back(aside: &Path, app: &Path) -> Result<(), String> {
    let models = app.join(IN_BUNDLE);
    if models.is_dir() {
        return Ok(());
    }
    std::fs::rename(aside, &models).or_else(|_| copy_folder(aside, &models))
}

#[cfg(any(target_os = "macos", test))]
fn copy_folder(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
        let file = entry.map_err(|e| e.to_string())?.path();
        let name = file.file_name().expect("an entry of a folder has a name");
        std::fs::copy(&file, to.join(name)).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

/// Put the checked package in place; the caller then quits Pixelforge the
/// normal way.
///
/// Windows: the installer runs in passive mode (`/P`) and starts Pixelforge
/// again when it is done (`/R`). Before it copies anything it runs `pixelforge
/// --quit`, which waits for this copy to finish quitting.
/// macOS: the new `Pixelforge.app` replaces this one right away, and a helper
/// opens it as soon as this process has exited.
pub fn start_install(available: &Available, bytes: Vec<u8>) -> Result<(), String> {
    platform::start_install(available, bytes)
}

#[cfg(windows)]
mod platform {
    use super::{Available, exe_in_dir};
    use std::path::Path;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    /// The installer records where it put Pixelforge as the default value of
    /// this key; a copy running from anywhere else wasn't installed by it.
    const INSTALL_KEY: &str = r"Software\burakov\Pixelforge";

    pub fn installed_by_installer(exe: &Path) -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(INSTALL_KEY)
            .and_then(|key| key.get_value::<String, _>(""))
            .is_ok_and(|dir| exe_in_dir(exe, Path::new(&dir)))
    }

    pub fn start_install(available: &Available, bytes: Vec<u8>) -> Result<(), String> {
        let name = format!("Pixelforge-{}-update.exe", available.version);
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        std::process::Command::new(&path)
            .args(["/P", "/R"])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{Available, exe_in_app_bundle, give_back, set_aside};
    use std::path::Path;

    pub fn installed_by_installer(exe: &Path) -> bool {
        exe_in_app_bundle(exe)
    }

    pub fn start_install(available: &Available, bytes: Vec<u8>) -> Result<(), String> {
        let app = &available.update.extract_path;
        let folder = std::env::temp_dir().join(format!("pixelforge-update-{}", std::process::id()));
        let aside = set_aside(app, &folder)?;
        let installed = available.update.install(bytes).map_err(|e| e.to_string());
        if let (Ok(()), Some(aside)) = (&installed, &aside) {
            give_back(aside, app)?;
        }
        let _ = std::fs::remove_dir_all(&folder);
        installed?;
        // `$0` is the bundle path, passed as an argument so no quoting can break it.
        let script = format!(
            "while kill -0 {} 2>/dev/null; do sleep 0.2; done; open \"$0\"",
            std::process::id()
        );
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg(app)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Pixelforge is built for Windows and macOS only; elsewhere it doesn't update.
#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::Available;
    use std::path::Path;

    pub fn installed_by_installer(_exe: &Path) -> bool {
        false
    }

    pub fn start_install(_available: &Available, _bytes: Vec<u8>) -> Result<(), String> {
        Err("Pixelforge can't update itself on this system".into())
    }
}

/// A feed for the tests of the window, with or without a release.
#[cfg(test)]
pub fn test_feed(version: &str, released: bool) -> Feed {
    let targets = if released {
        vec![tests::slim()]
    } else {
        vec![]
    };
    tests::serve_version(version, &targets, b"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// A key made for these tests only (`cargo packager signer generate`, no
    /// password), the signature of [`SAMPLE`] made with it, and the sample.
    const TEST_PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDc1MTUzQ0Y2NkVGQkI1QjAKUldTd3RmdHU5andWZFI5WGNPaFlUN1pqM2pNVDhuUTdwd29FNzdMdXFtVDZUUTVtZk9obWduU0wK";
    const TEST_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIGNhcmdvLXBhY2thZ2VyIHNlY3JldCBrZXkKUlVTd3RmdHU5andWZGVFZTNGMTlkTythSGdLRUZYYkNNU21oZFlESzc2WTB1QU1RQWRFdXlUVlZFekRkYk5zUFhsVnE1dFFJQkVWSytZajFDaUNHWGh1OGQxWTU2akIvYXdjPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3NTM2NzEwCWZpbGU6c2FtcGxlLmJpbgpQeXh0ZktYMHc4MlJndTBianJRT3Q2ek5QVlhueFhOZi8yVXBLZ0k2TFZqNHhvWnZQTnhJTzFXa2V5YnZrR3NabitJQmFLSGduajRwMGEyaHNyQVpDZz09Cg==";
    const SAMPLE: &[u8] = b"Pixelforge test package 1.2.0";

    /// Serve `latest.json` of version 1.2.0: see [`serve_version`].
    fn serve(targets: &[String], package: &'static [u8]) -> Feed {
        serve_version("1.2.0", targets, package)
    }

    /// Serve `latest.json` of `version`, with packages for `targets`, and
    /// `package` as what is downloaded. Without targets there is no release.
    pub fn serve_version(version: &str, targets: &[String], package: &'static [u8]) -> Feed {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let platforms: Vec<String> = targets
            .iter()
            .map(|target| {
                format!(
                    r#""{target}":{{"url":"{base}/package","signature":"{TEST_SIGNATURE}","format":"nsis"}}"#
                )
            })
            .collect();
        let manifest = format!(
            r#"{{"version":"{version}","pub_date":"2026-12-17T00:00:00Z","platforms":{{{}}}}}"#,
            platforms.join(",")
        );
        let status = if targets.is_empty() {
            "404 Not Found"
        } else {
            "200 OK"
        };
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                reader.read_line(&mut request).unwrap();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() <= 2 {
                        break;
                    }
                }
                let body: &[u8] = if request.contains("latest.json") {
                    manifest.as_bytes()
                } else {
                    package
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        Feed {
            endpoint: format!("{base}/latest.json").parse().unwrap(),
            public_key: TEST_PUBLIC_KEY.into(),
        }
    }

    fn system() -> String {
        cargo_packager_updater::target().unwrap()
    }

    pub fn slim() -> String {
        format!("{}-{MODELS}", system())
    }

    #[test]
    fn a_newer_release_is_found_and_its_download_checked() {
        let feed = serve(&[system(), slim()], SAMPLE);
        let available = check(&feed, "1.0.0").unwrap().expect("1.2.0 is newer");
        assert_eq!(
            (available.version.as_str(), available.fits),
            ("1.2.0", true)
        );
        assert_eq!(download(&available).unwrap(), SAMPLE);
        assert!(check(&feed, "1.2.0").unwrap().is_none());
        assert!(check(&feed, "1.3.0").unwrap().is_none(), "no way back");
    }

    #[test]
    fn a_release_with_other_models_is_for_the_download_page() {
        let feed = serve(&[system(), format!("{}-models-99", system())], SAMPLE);
        let available = check(&feed, "1.0.0").unwrap().unwrap();
        assert!(!available.fits);
        assert!(release_page(&available.version).ends_with("/releases/tag/v1.2.0"));
        let other = serve(&["another-system".to_string()], SAMPLE);
        assert!(check(&other, "1.0.0").unwrap_err().contains("not found"));
    }

    #[test]
    fn a_changed_download_is_refused() {
        let feed = serve(&[slim()], b"Pixelforge test package 1.2.0 and more");
        let available = check(&feed, "1.0.0").unwrap().unwrap();
        let refused = download(&available).unwrap_err();
        assert!(refused.contains("doesn't match Pixelforge's signing key"));
    }

    #[test]
    fn what_goes_wrong_is_said_in_words() {
        assert_eq!(
            check(&serve(&[], b""), "1.0.0").unwrap_err(),
            "GitHub has no release of Pixelforge to compare with"
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let feed = Feed {
            endpoint: format!("http://{address}/latest.json").parse().unwrap(),
            public_key: TEST_PUBLIC_KEY.into(),
        };
        assert_eq!(
            check(&feed, "1.0.0").unwrap_err(),
            "no connection to GitHub"
        );
        assert!(check(&feed, "not a version").is_err());
    }

    #[test]
    fn the_official_feed_is_on_github() {
        let feed = Feed::official();
        assert!(feed.endpoint.as_str().starts_with(RELEASES_URL));
        assert!(feed.endpoint.as_str().ends_with("/latest.json"));
        assert!(!can_install(), "a test build never updates itself");
    }

    #[test]
    fn an_installed_copy_is_known_by_its_folder() {
        let (inside, same, other) = if cfg!(windows) {
            (
                r"C:\Users\olena\AppData\Local\Programs\Pixelforge\pixelforge.exe",
                r"c:\users\olena\appdata\local\programs\pixelforge\",
                r"C:\Users\olena\scoop\apps\pixelforge\current",
            )
        } else {
            (
                "/Users/olena/bin/pixelforge",
                "/Users/olena/bin/",
                "/Users/olena/Bin",
            )
        };
        assert!(exe_in_dir(Path::new(inside), Path::new(same)));
        assert!(!exe_in_dir(Path::new(inside), Path::new(other)));
        assert!(!exe_in_dir(Path::new(""), Path::new("/")));
        let bundled = "/Applications/Pixelforge.app/Contents/MacOS/pixelforge";
        assert!(exe_in_app_bundle(Path::new(bundled)));
        assert!(!exe_in_app_bundle(Path::new("/usr/local/bin/pixelforge")));
    }

    #[test]
    fn the_models_of_a_bundle_outlive_its_update() {
        let folder = Folder::new("update-models");
        let app = folder.0.join("Pixelforge.app");
        let aside = folder.0.join("aside");
        std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        assert_eq!(set_aside(&app, &aside).unwrap(), None, "a copy without any");
        std::fs::create_dir_all(app.join(IN_BUNDLE)).unwrap();
        std::fs::write(app.join(IN_BUNDLE).join("denoise.onnx"), b"weights").unwrap();
        let kept = set_aside(&app, &aside).unwrap().unwrap();
        // The new bundle takes the old one's place, without models.
        std::fs::remove_dir_all(&app).unwrap();
        std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        give_back(&kept, &app).unwrap();
        let model = app.join(IN_BUNDLE).join("denoise.onnx");
        assert_eq!(std::fs::read(&model).unwrap(), b"weights");
        // One that brought its own keeps them.
        std::fs::write(&model, b"newer").unwrap();
        give_back(&kept, &app).unwrap();
        assert_eq!(std::fs::read(&model).unwrap(), b"newer");
    }

    /// The scripts and the program speak of the same set.
    #[test]
    fn the_models_are_those_of_runtime_json() {
        let runtime: serde_json::Value =
            serde_json::from_str(include_str!("../runtime.json")).unwrap();
        assert_eq!(runtime["models"]["release"], MODELS);
    }
}
