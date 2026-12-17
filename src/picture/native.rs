//! The native libraries of spec PF11, opened when a file needs one. They lie
//! next to the program, or in the Frameworks folder of its bundle, as files of
//! their own that anyone can replace.

use libloading::Library;
use std::path::PathBuf;

/// The folders a library named `group` may be in.
fn folders(group: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(program) = std::env::current_exe()
        && let Some(folder) = program.parent()
    {
        out.push(folder.to_path_buf());
        out.push(folder.join("../Frameworks"));
    }
    // Tests run from folders of their own inside target/.
    if cfg!(debug_assertions) {
        let native = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("native")
            .join(group);
        out.push(native.join(if cfg!(windows) { "bin" } else { "lib" }));
    }
    out
}

/// The library whose file name starts with `name`; the rest of the name is its
/// version.
pub fn find(group: &str, name: &str) -> Option<PathBuf> {
    let ending = if cfg!(windows) { "dll" } else { "dylib" };
    folders(group).into_iter().find_map(|folder| {
        std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                let rest = file.strip_prefix(name);
                path.extension().is_some_and(|e| e == ending)
                    && rest.is_some_and(|rest| rest.starts_with(['.', '-']))
            })
    })
}

pub fn open(group: &str, name: &str) -> Option<Library> {
    let found = find(group, name)?;
    // SAFETY: the libraries of the program's own folder have no code that runs
    // on loading besides the C++ runtime's.
    #[cfg(not(windows))]
    let opened = unsafe { Library::new(&found) };
    // Windows looks for what a library needs next to the program, unless it is
    // told to look next to the library.
    // SAFETY: as above.
    #[cfg(windows)]
    let opened = unsafe {
        use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as Windows};
        Windows::load_with_flags(&found, LOAD_WITH_ALTERED_SEARCH_PATH).map(Library::from)
    };
    match opened {
        Ok(library) => Some(library),
        Err(e) => {
            log::error!("cannot open {}: {e}", found.display());
            None
        }
    }
}

/// Look up the functions of a library into a struct of their pointers.
macro_rules! functions {
    ($(#[$doc:meta])* $name:ident { $($function:ident: $symbol:literal fn($($argument:ty),* $(,)?) $(-> $result:ty)?,)* }) => {
        $(#[$doc])*
        struct $name {
            $($function: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
            _library: libloading::Library,
        }

        impl $name {
            fn load(library: libloading::Library) -> Option<$name> {
                // SAFETY: the signatures are those of the library's headers.
                unsafe {
                    Some($name {
                        $($function: *library.get($symbol.as_bytes()).ok()?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}
pub(crate) use functions;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_library_is_no_crash() {
        assert!(open("nothing", "libnothing").is_none());
    }
}
