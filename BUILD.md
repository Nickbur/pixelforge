# Building Pixelforge from source

Pixelforge is written in Rust. The result of a build is one executable,
`pixelforge` (`pixelforge.exe` on Windows).

## What you need

- Rust 1.100 or newer, from <https://rustup.rs>, and the system's linker. On Windows the linker comes with the Visual
  Studio Build Tools, in the "Desktop development with C++" workload. On macOS it comes with the Xcode Command Line
  Tools: `xcode-select --install`.
- CMake, for libjpeg-turbo, and on Windows NASM, for the assembly of the JPEG and AVIF encoders:

    ```bash
    winget install Kitware.CMake NASM.NASM
    ```

    ```bash
    brew install cmake
    ```

    NASM's installer doesn't put it on the path: add `C:\Program Files\NASM` to it.
- Node.js 24.16 or newer, for the scripts.

Pixelforge runs on Windows 10 and 11 (x64) and on macOS 14 or newer with Apple Silicon.

## Models and native libraries

```bash
node scripts/get-runtime.mjs
```

This gets 1.2 GB once, 1.4 GB on Windows: the AI models into `models/` and the native libraries into `native/`.
`runtime.json` lists every file with its SHA-256. The models and the libraries for HEIC, AVIF, raw files and JPEG XL come
from two releases of this repository, `models-1` and `native-1`, and ONNX Runtime from Microsoft. On Windows that is its
build with DirectML, which runs the models on the graphics card, and DirectML itself, both from NuGet. While the
repository is private, the script needs GitHub's own program, signed in: `winget install GitHub.cli` or
`brew install gh`, then `gh auth login`.

`build.rs` places them next to the binary. Pixelforge opens each library when it needs it; without them it builds and
runs, and says which one a file would need.

## Build and run

```bash
cargo run --release
```

or with a picture:

```bash
cargo run --release -- ~/Pictures/photo.jpg
```

The first build compiles GPUI and takes a few minutes. Settings and the log are
in the standard per-user folder: `%APPDATA%\burakov\Pixelforge` on Windows,
`~/Library/Application Support/net.burakov.Pixelforge` on macOS.

Debug builds (`cargo run`) are a separate app, Pixelforge-Dev, with a data
folder of its own and the log in the terminal.

## Debug scenarios

A debug build can open the window in a state that is hard to reach by hand, on
drawn pictures in a temporary folder:

```bash
cargo run -- --scenario editor
```

`--scenario` with a wrong name lists them all: the empty window, the viewer, the
editor with each kind of sub-panel, every dialog, an animation, TIFF pages, a
damaged file, a comparison and more.

## Development commands

`package.json` is a list of commands for the editor's npm panel. They need
Node.js 24.16 or newer and one `npm install`, which also turns on the Git hooks.

```bash
npm run serve            # cargo run
npm run fix              # Prettier, cargo fmt, cargo clippy --fix
npm run build            # every check below, then the release binary
npm run license-check    # regenerate THIRD-PARTY-NOTICES
```

`npm run build` stops at the first failure:

1. Prettier, and `scripts/unslop-check.mjs`, the copy check
2. `cargo fmt --check`, `cargo clippy` with warnings as errors
3. `cargo deny check licenses bans sources`: permissive licences only, plus
   MPL-2.0 for crates used unmodified
4. Vitest for the scripts, at 80% coverage for each file
5. `cargo llvm-cov` for the Rust code: 80% of all lines and regions, 90% for the
   picture code, the engine and the view maths (`scripts/coverage-check.mjs`)
6. `cargo build --release`

It needs three cargo tools, installed once:

```bash
cargo install cargo-deny --locked
cargo install cargo-about --locked --features cli
cargo install cargo-llvm-cov --locked
```

## Tests

`cargo test` runs everything. Not with `--release`: the window tests find buttons by
their names, which GPUI records in debug builds only. Those tests (`src/ui/window_tests.rs`) open
the real window on GPUI's test platform and press its keys and buttons where
they are drawn. On macOS `src/ui/picture_tests.rs` also draws every scenario and every tool on
the GPU, off screen; it saves the pictures when told where:

```bash
PIXELFORGE_SHOTS=/tmp/shots cargo test picture_tests
```

The tests of the native formats and of the AI tools use the real libraries and
models, and pass without checking anything where those are missing: look for them
in `native/` and `models/` before trusting a green run.

To check the Windows code from a Mac, with `brew install mingw-w64` and
`rustup target add x86_64-pc-windows-gnu`:

```bash
cargo clippy --all-targets --target x86_64-pc-windows-gnu
```

## Packages and releases

`cargo build --release` gives you a binary you can run. The installers people download are made with
[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) 0.11.8, configured in `[package.metadata.packager]` of
`Cargo.toml`:

```bash
cargo install cargo-packager --version 0.11.8 --locked
cargo build --release
node scripts/stage.mjs
```

`scripts/stage.mjs` gathers what ships beside the binary and writes a configuration for cargo-packager into
`target/package`. It stops when a file is missing or when `NATIVE-NOTICES` doesn't name it. Then, on Windows:

```bash
cargo packager --config target/package/packager.json --release --formats nsis
```

and on macOS:

```bash
cargo packager --config target/package/packager.json --release --formats app,dmg
```

The packages land in `target/packages`.

- **Windows:** a per-user installer, made from `packaging/windows/installer.nsi` (cargo-packager's template with
  Pixelforge's changes, each marked `Pixelforge:`). It asks a running Pixelforge to quit with `pixelforge --quit` and waits
  for its process to end before it replaces files. With unsaved changes a silent or passive install stops with exit code 1
  and leaves Pixelforge open. Then it runs `pixelforge --register-file-types`, which lists Pixelforge in Open with and in
  Default apps. The uninstaller takes all of it away. The DLLs include Microsoft's C++ runtime, from Visual Studio's
  redistributable folder. A new cargo-packager version means comparing its template with this one.
- **macOS:** `Pixelforge.app` and a `.dmg`. Packaging needs a Developer ID Application certificate in
  `APPLE_CERTIFICATE` and `APPLE_CERTIFICATE_PASSWORD`, and an App Store Connect API key for notarization in
  `APPLE_API_KEY`, `APPLE_API_ISSUER` and `APPLE_API_KEY_PATH`. `node scripts/stage.mjs --unsigned` makes an app for your
  own Mac without them.

### Updates

The models are over a gigabyte and rarely change, so the in-app updater gets a package without them:
`packager-update.json` on Windows, and on macOS the finished app with its models taken out. The installed models stay. On
macOS the updater puts them back into the new app, and the seal of the signature is whole again, because the app was
signed with the same files in it.

`latest.json` lists such an update under the name of the set of models it goes with, `models-1`. When a release brings
another set, `MODELS` in `src/update.rs` and `runtime.json` change together, and copies with the old set are sent to the
download page.

### Releases

GitHub Actions builds the releases:

1. Set the version in `Cargo.toml` and `package.json`, commit, and push a tag `vX.Y.Z` with the same number.
2. `release.yml` builds the installer, the portable ZIP, the disk image and the updates, and signs the updates with
   Pixelforge's update key. `scripts/release.mjs` adds `latest.json` and `SHA256SUMS.txt`. Everything goes into a draft
   release.
3. Publishing the draft runs `packages.yml`, which puts the version into the Scoop bucket, the Homebrew tap and winget.

The secrets live in the repository's `release` environment: the update key, the Apple certificate and API key, and, when
there is one, the token of [SignPath](https://signpath.org), which signs the Windows files. Without it the installer is
released unsigned.

`ci.yml` runs `npm run build` on Windows and macOS for every push and pull request.

## When a library or a model changes

The files of the releases `native-1` and `models-1` are made by these scripts, from the sources their authors publish:

- `sh scripts/build-native-macos.sh` builds the dylibs on a Mac (`brew install cmake meson ninja nasm`).
- `sh scripts/build-native-windows.sh` gets the DLLs. It runs on macOS, Linux or WSL with MinGW-w64, and cross-compiles
  libheif there.
- `sh scripts/pack-native.sh` packs both into `target/runtime` and prints what `runtime.json` has to say.
- `sh scripts/make-models.sh` downloads the weights, turns those published for PyTorch into ONNX
  (`scripts/convert-models.py`, which compares each with the original) and fills `models/`. It needs Python 3.11, 6 GB of
  free space and 15 minutes.

Give the new files a release of their own (`native-2`, `models-2`), marked as a pre-release, so it never counts as the
latest version of Pixelforge:

```bash
gh release create native-2 --prerelease --title "Native libraries 2" --notes "For scripts/get-runtime.mjs" target/runtime/*.tar.gz
```

Then change `runtime.json` and write NATIVE-NOTICES anew with `node scripts/native-notices.mjs`, on a Mac: the Windows
archive names its licence files differently.

ONNX Runtime and DirectML are Microsoft's files as released. A new version of either changes its archive in
`runtime.json`: the address, the SHA-256, and for each file taken from it the place inside and its own SHA-256.
`get-runtime.mjs` replaces the whole set when one file differs. Microsoft's last build of ONNX Runtime with DirectML is
1.24.4, so Windows stays there while macOS takes newer ones; the `api-24` feature of the `ort` crate needs 1.24 or newer.

libheif, libde265 and LibRaw are under the LGPL and stay files of their own, so anyone can put their own build in place.
