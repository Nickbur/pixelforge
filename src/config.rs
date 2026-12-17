//! Filesystem locations and app identity.
//!
//! Debug builds run as a separate "Pixelforge-Dev" app, with their own data
//! folder, settings and single-instance lock, so developing never touches an
//! installed Pixelforge.

use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::path::{Path, PathBuf};

#[cfg(not(debug_assertions))]
pub const APP_NAME: &str = "Pixelforge";
#[cfg(debug_assertions)]
pub const APP_NAME: &str = "Pixelforge-Dev";

/// The name the window and the menus show, the same in debug builds.
pub const PRODUCT_NAME: &str = "Pixelforge";

const QUALIFIER: &str = "net";
const ORGANIZATION: &str = "burakov";

#[cfg(not(debug_assertions))]
const SINGLE_INSTANCE_ID: &str = "net.burakov.pixelforge.instance";
#[cfg(debug_assertions)]
const SINGLE_INSTANCE_ID: &str = "net.burakov.pixelforge-dev.instance";

/// The per-user data folder (settings, log), created if missing.
pub fn data_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from(QUALIFIER, ORGANIZATION, APP_NAME)
        .context("cannot resolve platform project directories")?;
    let dir = dirs.data_dir();
    std::fs::create_dir_all(dir)
        .with_context(|| format!("cannot create data dir {}", dir.display()))?;
    Ok(dir.to_path_buf())
}

/// The single-instance guard's name. On macOS the guard locks a *file* at this
/// path, so it must be absolute: a bare name would land in the current
/// directory, which is the read-only `/` when Finder starts the app. Elsewhere
/// it names a mutex, where a plain id is required.
pub fn single_instance_id(data_dir: &Path) -> String {
    if cfg!(target_os = "macos") {
        data_dir
            .join("pixelforge.instance")
            .to_string_lossy()
            .into_owned()
    } else {
        SINGLE_INSTANCE_ID.to_string()
    }
}

pub fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

/// Log file written by release builds (debug builds log to the console).
pub fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("pixelforge.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_id_never_depends_on_the_working_directory() {
        let id = single_instance_id(&std::env::temp_dir().join("pixelforge-test-data"));
        if cfg!(target_os = "macos") {
            assert!(Path::new(&id).is_absolute(), "{id}");
        } else {
            assert!(!id.contains(['/', '\\']), "{id}");
        }
    }

    #[test]
    fn every_file_lives_in_the_data_folder() {
        let dir = Path::new("data");
        for path in [settings_path(dir), log_path(dir)] {
            assert_eq!(path.parent(), Some(dir));
        }
    }
}
