// Writes NATIVE-NOTICES (spec PF11, AI-10): the notices of the native libraries and the AI models that ship next to
// Pixelforge's binary, and of the C libraries compiled into it, with each one's version, licence, files and the place
// its exact source is, then every licence text, once each. THIRD-PARTY-NOTICES covers the Rust crates. Run it after a
// library or a model changes, from the repository folder, with native/ filled (scripts/get-runtime.mjs), and
// commit the result:
//
//     node scripts/native-notices.mjs

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const REPOSITORY = 'https://github.com/Nickbur/pixelforge';

/** The licence texts, by the name the components use, read from these files under the repository folder. */
export const TEXTS = {
    'LGPL-3.0, libheif': 'native/heif/LICENSE.libheif.txt',
    'LGPL-3.0, libde265': 'native/heif/LICENSE.libde265.txt',
    dav1d: 'native/heif/LICENSE.dav1d.txt',
    'LibRaw copyright': 'native/raw/COPYRIGHT.LibRaw.txt',
    'LGPL-2.1': 'native/raw/LICENSE.LibRaw-LGPL.txt',
    'CDDL-1.0': 'native/raw/LICENSE.LibRaw-CDDL.txt',
    'libjpeg-turbo': 'native/raw/LICENSE.libjpeg-turbo.txt',
    libjxl: 'native/jxl/LICENSE.libjxl.txt',
    Brotli: 'native/jxl/LICENSE.brotli.txt',
    skcms: 'native/jxl/LICENSE.skcms.txt',
    libwebp: 'assets/licences/libwebp.txt',
    'ONNX Runtime': 'native/onnxruntime/LICENSE.txt',
    DirectML: 'assets/licences/DirectML.txt',
    "DirectML's third-party notices": 'assets/licences/DirectML-ThirdPartyNotices.txt',
    BiRefNet: 'assets/licences/BiRefNet.txt',
    ViTMatte: 'assets/licences/ViTMatte.txt',
    'Real-ESRGAN': 'assets/licences/Real-ESRGAN.txt',
    'Apache-2.0': 'LICENSE-APACHE',
};

const BUILT = `unmodified, built by scripts/build-native-macos.sh and scripts/build-native-windows.sh in ${REPOSITORY}`;
const CONVERTED = `turned into ONNX by scripts/convert-models.py in ${REPOSITORY}`;

/** What ships, by component. `files` are what a package holds; nothing there means it is inside another file. */
export const COMPONENTS = [
    {
        name: 'libheif 1.23.7, with dav1d 1.5.5 inside',
        licence: 'LGPL-3.0-or-later; dav1d BSD-2-Clause',
        texts: ['LGPL-3.0, libheif', 'dav1d'],
        files: ['libheif.1.dylib', 'heif.dll'],
        source: `https://github.com/strukturag/libheif/releases/tag/v1.23.7 and https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/, ${BUILT}`,
    },
    {
        name: 'libde265 1.1.3',
        licence: 'LGPL-3.0-or-later',
        texts: ['LGPL-3.0, libde265'],
        files: ['libde265.0.dylib', 'libde265.dll'],
        source: `https://github.com/strukturag/libde265/releases/tag/v1.1.3, ${BUILT}`,
    },
    {
        name: 'LibRaw 0.22.3, with libjpeg-turbo 3.2.1 inside on macOS',
        licence: 'LGPL-2.1 or CDDL-1.0; libjpeg-turbo IJG, BSD-3-Clause and zlib',
        texts: ['LibRaw copyright', 'LGPL-2.1', 'CDDL-1.0', 'libjpeg-turbo'],
        files: ['libraw_r.25.dylib', 'libraw.dll'],
        source: `https://www.libraw.org/data/LibRaw-0.22.3.tar.gz, unmodified, built by scripts/build-native-macos.sh in ${REPOSITORY}; the DLL is the one of LibRaw-0.22.3-Win64.zip from the same place`,
    },
    {
        name: 'libjxl 0.13.0, with Highway and skcms inside, and Brotli 1.2',
        licence: 'BSD-3-Clause; Highway Apache-2.0 or BSD-3-Clause; Brotli MIT',
        texts: ['libjxl', 'Apache-2.0', 'skcms', 'Brotli'],
        files: [
            'libjxl.0.13.dylib',
            'libjxl_cms.0.13.dylib',
            'libbrotlicommon.1.dylib',
            'libbrotlidec.1.dylib',
            'libbrotlienc.1.dylib',
            'jxl.dll',
            'jxl_cms.dll',
            'brotlicommon.dll',
            'brotlidec.dll',
            'brotlienc.dll',
        ],
        source: `https://github.com/libjxl/libjxl/releases/tag/v0.13.0, unmodified, built by scripts/build-native-macos.sh in ${REPOSITORY}; the DLLs are those of the release`,
    },
    {
        name: 'libjpeg-turbo 3 and libwebp 1.3.1, inside the program',
        licence: 'IJG, BSD-3-Clause and zlib (libjpeg-turbo); BSD-3-Clause (libwebp)',
        texts: ['libjpeg-turbo', 'libwebp'],
        files: [],
        source: 'the crates turbojpeg-sys and libwebp-sys on https://crates.io, which carry them. This software is based in part on the work of the Independent JPEG Group',
    },
    {
        name: 'ONNX Runtime 1.32.0 on macOS, 1.24.4 with DirectML on Windows',
        licence: 'MIT; the parts inside it are listed in ThirdPartyNotices.txt next to it',
        texts: ['ONNX Runtime'],
        files: ['libonnxruntime.1.32.0.dylib', 'onnxruntime.dll'],
        source: 'https://github.com/microsoft/onnxruntime/releases/tag/v1.32.0 and the NuGet package Microsoft.ML.OnnxRuntime.DirectML 1.24.4, https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.DirectML/1.24.4, as released',
    },
    {
        name: 'DirectML 1.15.4, on Windows, which runs the AI models on the graphics card',
        licence: "Microsoft's licence terms for DirectML, which let applications for Windows ship it; not open source",
        texts: ['DirectML', "DirectML's third-party notices"],
        files: ['DirectML.dll'],
        source: 'the NuGet package Microsoft.AI.DirectML 1.15.4, https://www.nuget.org/packages/Microsoft.AI.DirectML/1.15.4, unmodified',
    },
    {
        name: 'BiRefNet and BiRefNet lite, which find the subject of a picture',
        licence: 'MIT',
        texts: ['BiRefNet'],
        files: ['cutout-precise.onnx', 'cutout-fast.onnx'],
        source: 'https://huggingface.co/onnx-community/BiRefNet-ONNX and https://huggingface.co/onnx-community/BiRefNet_lite-ONNX, at half precision, as released',
    },
    {
        name: 'ViTMatte small, which works out the edge of hair',
        licence: 'MIT (code), Apache-2.0 (weights)',
        texts: ['ViTMatte', 'Apache-2.0'],
        files: ['matting.onnx'],
        source: `https://huggingface.co/hustvl/vitmatte-small-composition-1k, its ONNX form from https://huggingface.co/Xenova/vitmatte-small-composition-1k, brought to half precision by scripts/convert-models.py in ${REPOSITORY}`,
    },
    {
        name: 'SAM 2.1 small, which finds the object under a click',
        licence: 'Apache-2.0',
        texts: ['Apache-2.0'],
        files: ['object-see.onnx', 'object-point.onnx'],
        source: 'https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX, at half precision, each graph joined with its weights',
    },
    {
        name: 'LaMa, which fills a hole',
        licence: 'Apache-2.0',
        texts: ['Apache-2.0'],
        files: ['inpaint.onnx'],
        source: 'https://huggingface.co/Carve/LaMa-ONNX, as released; the model is https://github.com/advimman/lama',
    },
    {
        name: 'Real-ESRGAN, which makes a picture larger',
        licence: 'BSD-3-Clause',
        texts: ['Real-ESRGAN'],
        files: ['upscale-x4plus.onnx', 'upscale-x2plus.onnx', 'upscale-anime.onnx'],
        source: `https://github.com/xinntao/Real-ESRGAN/releases, ${CONVERTED}`,
    },
    {
        name: 'SCUNet, which takes noise away',
        licence: 'Apache-2.0',
        texts: ['Apache-2.0'],
        files: ['denoise.onnx'],
        source: `https://github.com/cszn/SCUNet, the weights from https://github.com/cszn/KAIR/releases/tag/v1.0, ${CONVERTED}`,
    },
    {
        name: 'DDColor tiny, which colours black and white photos',
        licence: 'Apache-2.0',
        texts: ['Apache-2.0'],
        files: ['colorize.onnx'],
        source: `https://huggingface.co/piddnad/ddcolor_paper_tiny, ${CONVERTED}`,
    },
    {
        name: "Microsoft's Visual C++ runtime, on Windows",
        licence: "Microsoft's redistribution terms for Visual Studio's Distributable Code; not open source",
        texts: [],
        files: ['msvcp140.dll', 'msvcp140_1.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'],
        source: "Visual Studio's redistributable folder, unmodified; the files of Microsoft's Visual C++ Redistributable",
    },
];

/** A text without carriage returns, trailing spaces and blank lines at its ends: copies that differ only there count once. */
export function normalize(text) {
    return text
        .replace(/\r\n?/g, '\n')
        .split('\n')
        .map((line) => line.trimEnd())
        .join('\n')
        .replace(/^\n+|\n+$/g, '');
}

/** The whole file, from the components and `read(path)` for the licence files. */
export function render(components, texts, read) {
    const used = new Set(components.flatMap((component) => component.texts));
    const unknown = [...used].filter((name) => !(name in texts));
    if (unknown.length > 0) throw new Error(`no licence file for ${unknown.join(', ')}`);
    const out = [
        'Pixelforge: notices of the native libraries and the AI models',
        '',
        'Pixelforge is MIT OR Apache-2.0. THIRD-PARTY-NOTICES covers the Rust crates compiled into its binary. This file',
        'covers the C libraries in it, and what ships next to it as files of its own: native libraries, used unmodified',
        'and opened when a picture needs them, and the models of the AI functions. A library under the LGPL can be',
        'replaced by your own build of the same version: put it in place of the shipped file (Contents/Frameworks in the',
        "macOS app). Each entry says where that version's source is.",
    ];
    for (const { name, licence, files, source, texts: named } of components) {
        out.push('', '', name, '-'.repeat(name.length), `Licence: ${licence}`);
        if (files.length > 0) out.push(`Files: ${files.join(', ')}`);
        out.push(`Source: ${source}`);
        if (named.length > 0) out.push(`Licence texts below: ${named.join(', ')}`);
    }
    const seen = new Map();
    for (const name of Object.keys(texts).filter((name) => used.has(name))) {
        const text = normalize(read(texts[name]));
        seen.set(text, [...(seen.get(text) ?? []), name]);
    }
    for (const [text, names] of seen) {
        const title = `Licence text: ${names.join('; ')}`;
        out.push('', '', '='.repeat(title.length), title, '='.repeat(title.length), '', text);
    }
    return `${out.join('\n')}\n`;
}

/** Writes the file; returns the exit code. */
export function run({
    root = ROOT,
    read = (path) => readFileSync(join(root, path), 'utf8'),
    write = (text) => writeFileSync(join(root, 'NATIVE-NOTICES'), text),
    say = (text) => process.stdout.write(text),
} = {}) {
    try {
        write(render(COMPONENTS, TEXTS, read));
        say(`ok: NATIVE-NOTICES, ${COMPONENTS.length} components\n`);
        return 0;
    } catch (error) {
        say(`FAIL native-notices: ${error.message}\n`);
        return 1;
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = run();
}
