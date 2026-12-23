<p align="center">
  <img src="assets/icon.png" width="88" height="88" alt="Pixelforge">
</p>

<h1 align="center">Pixelforge</h1>

<p align="center">
  An image viewer with a built-in editor for Windows and macOS.<br>
  It opens 57 file extensions, and everything it does, the AI tools too, happens on your computer.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-17181B?style=flat-square" alt="Windows and macOS">
  <img src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-F2A93B?style=flat-square" alt="MIT or Apache-2.0">
</p>

<p align="center">
  <img src="docs/screenshots/viewer.jpg" width="900" alt="The viewer: one toolbar above the picture">
</p>

A picture opened from Explorer or Finder fills the window. The toolbar above it turns to the next one in the folder,
zooms, rotates and mirrors; a drag with the left button crops. The first button switches the editor on: the tools of a paint program appear on the
left, with the settings of the chosen tool and the layers beside them. The same button takes it all away again. Pixelforge
is free and open source, and it has no account.

## What it does

### The editor

<p align="center">
  <img src="docs/screenshots/editor.jpg" width="900" alt="The editor: tools, the settings of the Move tool and four layers on the left, a postcard with a title on the right">
</p>

- Layers with opacity and 16 blend modes. Text, shapes, pasted pixels and cut-out objects get layers of their own, text can
  be typed over later, and a layer made small keeps its original, so it is as sharp as before when it grows again. PSD files
  open with their layers and are saved with them.
- Selections by rectangle, ellipse, lasso, color or a click on an object, with feathering, growing and shrinking. A
  selection can be painted as a mask, saved and loaded.
- Painting with a brush, pencil and eraser that follow the pressure of a pen; fills, gradients, shapes and text.
- Light and color: exposure, balance, levels, curves, sharpness, blur, noise, effects, a vignette, a watermark and a frame.
  Each is shown on the picture before it is applied.
- Geometry: crop, resize, canvas size, any angle, leveling a horizon, perspective, lens distortion, trimming empty margins.
- AI tools that work without a network: cut a subject out down to the hair, remove an object and fill its place, enlarge
  two or four times, take noise away, color a black and white photo.

Undo goes back through everything. The arrows next to Undo and Redo open the list of steps, and resting the pointer on
one shows the picture as it was there.

Enlarging a photo runs on the graphics card. On Windows so do cutting out, selecting an object, refining its edges and
taking noise away; filling a hole and coloring a photo stay on the processor, as every AI tool but enlarging does on a
Mac. The graphics card on Windows needs DirectX 12, and whatever it can't do, for want of memory or otherwise, the
processor does instead, only slower.

### The viewer

<p align="center">
  <img src="docs/screenshots/crop.jpg" width="900" alt="The viewer in the light theme, with a crop frame drawn on the picture">
</p>

- The left button draws a crop frame, and Enter crops. The right button moves a picture larger than the window.
- Zoom from 1% to 3200%, full screen, a slideshow, two pictures side by side or their difference.
- The histogram, EXIF, IPTC and XMP, the color under the pointer, rulers, a grid and guides.
- Animations and files with pages, frame by frame.
- Colors are shown through the picture's own profile.

## Formats

| | |
| --- | --- |
| Opens | JPEG, PNG, WebP, TIFF, GIF, APNG, HEIC, AVIF, JPEG XL, SVG, PSD, PSB, BMP, TGA, QOI, ICO, CUR, PCX, PNM, XBM, XPM, EXR, HDR, Farbfeld, and the raw files of cameras: CR2, CR3, NEF, ARW, RAF, ORF, RW2, PEF, SRW, DNG and others |
| Saves | JPEG, PNG, WebP, TIFF, JPEG XL, AVIF, GIF, BMP, ICO, PSD |

Pictures can have up to 200 megapixels. The save dialog shows the size of the file while you change the quality. The
color profile and the metadata go along where the format takes them. A JPEG that was only turned, mirrored or cropped by
whole blocks is saved without encoding it again.

HEIC is read and not written: the one mature encoder for it is GPL. Raw files are shown and can be saved as something
else, but there is no raw developing.

## What it doesn't do

There are no layer groups, masks or adjustment layers, no batch conversion and no library of your pictures. Linux is not
supported.

## Your data

- Pixelforge has no account, no telemetry and no crash reports. It goes online only to ask GitHub for a newer version,
  and only after you press Check now or switch on the check at start in Settings.
- An update installs only when you press the button, and only after the download was checked against Pixelforge's signing
  key.
- The AI models are files next to the program. No picture leaves your computer.
- Settings, undo steps that don't fit into memory, and `pixelforge.log` are in your user data folder:
  `%APPDATA%\burakov\Pixelforge\data` on Windows, `~/Library/Application Support/net.burakov.Pixelforge` on macOS.

## Install

Each release on the [Releases page](https://github.com/Nickbur/pixelforge/releases) has:

- `Pixelforge-win-x64.exe`, an installer for Windows 10 and 11 that puts Pixelforge into
  `%LOCALAPPDATA%\Programs\Pixelforge` for your account, without administrator rights, and lists it in Open with for the
  pictures it opens. Windows lets only you pick the default app: Settings in Pixelforge has a button for that page.
- `Pixelforge-win-x64-portable.zip`, the same files without an installer.
- `Pixelforge-mac-arm64.dmg` for Macs with Apple Silicon and macOS 14 or newer, signed and notarized.
- `SHA256SUMS.txt` with the checksum of every file.

The packages are about 1.2 GB, because the AI models are inside. An update from Settings leaves the models alone and is
about 30 MB.

Package managers get each release too:

```bash
winget install burakov.Pixelforge
scoop bucket add burakov https://github.com/Nickbur/scoop-bucket && scoop install pixelforge
brew install --cask nickbur/tap/pixelforge
```

Until the first release is published, build Pixelforge yourself: the commands are under [Development](#development).

Windows may show "Windows protected your PC" for an installer that isn't signed: click "More info", then "Run anyway". The
checksum tells you that the file is the one published here.

## Development

Pixelforge is a native Rust application: [GPUI Kit](https://crates.io/crates/gpui-kit) 0.13 for the interface, `image`,
`jxl-oxide`, `resvg` and libjpeg-turbo for most formats, libheif, LibRaw and libjxl as separate libraries for the rest,
and [ONNX Runtime](https://onnxruntime.ai) for the models. The PSD code is its own. [BUILD.md](BUILD.md) has the toolchain,
the models and the packaging.

```bash
git clone https://github.com/Nickbur/pixelforge.git
cd pixelforge
node scripts/get-runtime.mjs
cargo run --release
```

Issues and pull requests are welcome; [CONTRIBUTING.md](CONTRIBUTING.md) says how, and [SECURITY.md](SECURITY.md) how to
report a security issue. Before you send a change, run `npm install` once and then `npm run build`: it checks the
formatting, the wording, Clippy's warnings, the licenses of the dependencies and the coverage of the tests, and builds a
release binary. A debug build (`cargo run`) is a separate app, Pixelforge-Dev, with its own data folder, so it never
touches an installed Pixelforge.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [Mykola Burakov](https://github.com/Nickbur)
- Approvers: [Mykola Burakov](https://github.com/Nickbur)

SignPath signs the Windows program `pixelforge.exe` and its two installers, `Pixelforge-win-x64.exe` and
`Pixelforge-win-x64-update.exe`, built from the source code of this repository by
[`release.yml`](.github/workflows/release.yml) on GitHub's servers. I approve each signing request by hand. The native
libraries that ship beside it as files of their own, listed in [NATIVE-NOTICES](NATIVE-NOTICES), are other open source
projects' and stay unsigned. A release signed this way says so on its release page.

Privacy: Pixelforge has no telemetry. What it sends over the network, and when, is listed under [Your data](#your-data).

## License

Pixelforge is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Every package carries two notice files, and About links to both:

- [`THIRD-PARTY-NOTICES`](THIRD-PARTY-NOTICES): the Rust crates compiled into Pixelforge;
- [`NATIVE-NOTICES`](NATIVE-NOTICES): the libraries and the AI models that ship as files of their own, each with its
  version, license and source.

libheif, libde265 and LibRaw are under the LGPL. They are used unmodified and opened from their own files, so you can
put your own build of the same version in place of the shipped one (in `Contents/Frameworks` of the macOS app).

<p align="center">
  <sub>Made by <a href="https://burakov.net">burakov</a> / <a href="https://docs.burakov.net/pixelforge">User guide</a> / <a href="https://github.com/Nickbur/pixelforge/issues">Issues</a></sub>
</p>
