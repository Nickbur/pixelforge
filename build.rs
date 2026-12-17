use std::path::{Path, PathBuf};

/// The native libraries of BUILD.md, by their folder in `native/`.
const LIBRARIES: [&str; 4] = ["heif", "raw", "jxl", "onnxruntime"];

/// Nothing is linked here: the program opens a library when a file needs it.
/// They are placed next to the binary, where it looks for them, as they lie in
/// a package. Without one the program builds and says what is missing.
fn main() {
    // Explorer, Task Manager and the file's Properties read these; the version
    // comes from Cargo.toml.
    #[cfg(windows)]
    {
        let mut details = winresource::WindowsResource::new();
        details.set_icon("assets/icon.ico");
        details.set("ProductName", "Pixelforge");
        details.set("FileDescription", "Pixelforge");
        details.set("CompanyName", "burakov");
        details.set("LegalCopyright", "Copyright (c) 2026 Mykola Burakov");
        details.set("OriginalFilename", "pixelforge.exe");
        details.set("InternalName", "pixelforge");
        details.compile().expect("the icon goes into the program");
    }
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let (folder, ending) = if windows {
        ("bin", "dll")
    } else {
        ("lib", "dylib")
    };
    // OUT_DIR lies under target/<profile>/build/; the binary is in
    // target/<profile>.
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo"));
    let profile = out
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("cargo's folders");
    for name in LIBRARIES {
        let from = root.join("native").join(name).join(folder);
        println!("cargo:rerun-if-changed={}", from.display());
        let Ok(entries) = std::fs::read_dir(&from) else {
            println!(
                "cargo:warning={name} is missing in native/: node scripts/get-runtime.mjs gets it"
            );
            continue;
        };
        for library in entries.flatten().map(|entry| entry.path()) {
            if library.extension().is_some_and(|e| e == ending) {
                place(
                    &library,
                    &profile.join(library.file_name().expect("a file")),
                );
            }
        }
    }
    // The models lie next to the binary too, in a folder of their own.
    let models = root.join("models");
    println!("cargo:rerun-if-changed={}", models.display());
    let Ok(entries) = std::fs::read_dir(&models) else {
        println!("cargo:warning=the AI models are missing: node scripts/get-runtime.mjs gets them");
        return;
    };
    let folder = profile.join("models");
    std::fs::create_dir_all(&folder).expect("a folder next to the binary");
    for model in entries.flatten().map(|entry| entry.path()) {
        if model.extension().is_some_and(|e| e == "onnx") {
            place(&model, &folder.join(model.file_name().expect("a file")));
        }
    }
}

/// Put `from` at `to` as a hard link, or a copy where links can't be made. The
/// same file already there stays: a running program holds it open, and Windows
/// can't replace it.
fn place(from: &Path, to: &Path) {
    let stamp = |path: &Path| {
        std::fs::metadata(path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()))
    };
    if stamp(to).is_some() && stamp(to) == stamp(from) {
        return;
    }
    let _ = std::fs::remove_file(to);
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to)
            .unwrap_or_else(|e| panic!("cannot copy {} to {}: {e}", from.display(), to.display()));
    }
}
