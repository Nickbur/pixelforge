// Gathers what a Pixelforge package ships beside the binary and writes cargo-packager's configuration for it (BUILD.md,
// "Packages and releases"):
//
//     node scripts/stage.mjs [folder of the release binary, default target/release] [--unsigned]
//
// The native libraries come from native/ and the AI models from models/, both filled by scripts/get-runtime.mjs. On
// Windows, Microsoft's C++ runtime joins them, from Visual Studio's redistributable folder, so Pixelforge starts on a
// Windows that has none.
//
// Two configurations come out in target/package:
//
//     packager.json         the whole package, with the models
//     packager-update.json  Windows only: the update, which leaves the installed models alone (src/update.rs)
//
// On macOS the update is the finished app without its models, so one configuration does. `--unsigned` leaves the
// Developer ID out, for an app made and used on one Mac.
//
// Every library and model has to be named in NATIVE-NOTICES, or the script stops: nothing reaches a package without
// its licence notice.

import { execFileSync } from 'node:child_process';
import {
    copyFileSync,
    existsSync,
    mkdirSync,
    readFileSync,
    readdirSync,
    rmSync,
    statSync,
    writeFileSync,
} from 'node:fs';
import { dirname, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/** The folders of native/, each of which has to be there. */
const LIBRARIES = ['heif', 'raw', 'jxl', 'onnxruntime'];

/** The file name of a path of either system. */
const nameOf = (path) => path.split(/[\\/]/).pop();

/** Microsoft's C++ runtime DLLs, shipped next to the binary rather than looked for in Windows. */
export function isVcRuntime(name) {
    return /^(msvcp140(_\w+)?|vcruntime140(_\d)?|concrt140|vccorlib140)\.dll$/i.test(name);
}

/** The NUL-terminated ASCII string at `offset`. */
function cString(buffer, offset) {
    const end = buffer.indexOf(0, offset);
    return buffer.toString('latin1', offset, end < 0 ? buffer.length : end);
}

/** The names of the DLLs a PE file (EXE or DLL) imports, the delay-loaded ones included, in file order. */
export function peImports(buffer) {
    if (buffer.length < 0x40 || buffer.toString('latin1', 0, 2) !== 'MZ') throw new Error('not a PE file');
    const pe = buffer.readUInt32LE(0x3c);
    if (buffer.toString('latin1', pe, pe + 4) !== 'PE\0\0') throw new Error('not a PE file');
    const coff = pe + 4;
    const sections = buffer.readUInt16LE(coff + 2);
    const optionalSize = buffer.readUInt16LE(coff + 16);
    const optional = coff + 20;
    const magic = buffer.readUInt16LE(optional);
    const directories = optional + (magic === 0x20b ? 112 : 96);
    const table = optional + optionalSize;
    const toOffset = (rva) => {
        for (let i = 0; i < sections; i++) {
            const section = table + i * 40;
            const virtualSize = buffer.readUInt32LE(section + 8);
            const virtualAddress = buffer.readUInt32LE(section + 12);
            const rawSize = buffer.readUInt32LE(section + 16);
            const rawPointer = buffer.readUInt32LE(section + 20);
            if (rva >= virtualAddress && rva < virtualAddress + Math.max(virtualSize, rawSize)) {
                return rva - virtualAddress + rawPointer;
            }
        }
        throw new Error(`address ${rva} is in no section`);
    };
    const names = [];
    // Directory 1: imports, 20-byte descriptors with the name at 12. Directory 13: delay imports, 32-byte
    // descriptors with the name at 4. Both end with a descriptor of zeros.
    for (const [index, size, nameAt] of [
        [1, 20, 12],
        [13, 32, 4],
    ]) {
        const rva = buffer.readUInt32LE(directories + index * 8);
        if (rva === 0) continue;
        for (let descriptor = toOffset(rva); ; descriptor += size) {
            const nameRva = buffer.readUInt32LE(descriptor + nameAt);
            if (nameRva === 0) break;
            names.push(cString(buffer, toOffset(nameRva)));
        }
    }
    return names;
}

/** The file name a notice has to mention: without the version and the extension. */
export function stem(name) {
    return name
        .replace(/\.(dll|dylib)$/i, '')
        .replace(/(\.\d+)+$/, '')
        .replace(/-\d+$/, '');
}

/** The shipped files NATIVE-NOTICES doesn't name. */
export function unnoticed(names, notices) {
    const text = notices.toLowerCase();
    return names.filter((name) => !text.includes(stem(name).toLowerCase()));
}

/** The newest Microsoft.VC*.CRT folder of a Visual Studio redistributable folder (`...\VC\Redist\MSVC`). */
export function crtFolder(redist, { list, exists }) {
    const numbers = (text) => text.split(/\D+/).filter(Boolean).map(Number);
    const newer = (a, b) => {
        const [x, y] = [numbers(a), numbers(b)];
        for (let i = 0; i < Math.max(x.length, y.length); i++) {
            if ((x[i] ?? 0) !== (y[i] ?? 0)) return (y[i] ?? 0) - (x[i] ?? 0);
        }
        return 0;
    };
    const candidates = [];
    const versions = exists(join(redist, 'x64')) ? [''] : list(redist).sort(newer);
    for (const version of versions) {
        const x64 = join(redist, version, 'x64');
        if (!exists(x64)) continue;
        for (const crt of list(x64)
            .filter((name) => /^Microsoft\.VC\d+\.CRT$/i.test(name))
            .sort(newer)) {
            candidates.push(join(x64, crt));
        }
    }
    return candidates[0] ?? null;
}

/** Visual Studio's redistributable folder: the developer prompt's variable, else the one vswhere finds. */
export function vcRedist({ env, exec, exists }) {
    if (env.VCToolsRedistDir) return env.VCToolsRedistDir;
    const vswhere = join(
        env['ProgramFiles(x86)'] ?? 'C:\\Program Files (x86)',
        'Microsoft Visual Studio',
        'Installer',
        'vswhere.exe',
    );
    if (!exists(vswhere)) return null;
    // The newest install with the C++ build tools, which carry the redistributable; a Visual Studio without
    // them may be newer.
    const install = exec(vswhere, [
        '-latest',
        '-products',
        '*',
        '-requires',
        'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
        '-property',
        'installationPath',
    ]).trim();
    return install ? join(install, 'VC', 'Redist', 'MSVC') : null;
}

/** The shipped files of one system in native/: the DLLs, or the dylibs. */
function nativeLibraries(root, mac, io) {
    return LIBRARIES.flatMap((library) => {
        const folder = join(root, 'native', library, mac ? 'lib' : 'bin');
        const files = io.exists(folder) ? io.list(folder).filter((name) => /\.(dll|dylib)$/i.test(name)) : [];
        if (files.length === 0) throw new Error(`${folder} has no library: run node scripts/get-runtime.mjs`);
        return files.map((name) => join(folder, name));
    });
}

/** The models runtime.json lists, each with the size it has there. */
function models(root, io) {
    const { files } = JSON.parse(io.text(join(root, 'runtime.json'))).models;
    return Object.entries(files).map(([name, { size }]) => {
        const path = join(root, 'models', name);
        if (!io.exists(path) || io.size(path) !== size) {
            throw new Error(
                `models/${name} is missing or not the one of runtime.json: run node scripts/get-runtime.mjs`,
            );
        }
        return path;
    });
}

/** The DLLs of Microsoft's C++ runtime that `files` load, directly or through one another. */
export function runtimeNeeded(files, { read, locate }) {
    const found = new Map();
    const queue = [...files];
    while (queue.length > 0) {
        for (const name of peImports(read(queue.shift()))) {
            const key = name.toLowerCase();
            if (!isVcRuntime(key) || found.has(key)) continue;
            const path = locate(key);
            found.set(key, path);
            queue.push(path);
        }
    }
    return [...found.values()];
}

/** The macro packaging/windows/installer.nsi puts the models in place with. */
export function modelsMacro(paths) {
    const files = paths.map((path) => `  File /a "/oname=models\\${path.split(/[\\/]/).pop()}" "${path}"`);
    return [
        '!macro InstallModels',
        // A set is whole or not there: nothing of an older one stays.
        '  RMDir /r "$INSTDIR\\models"',
        '  CreateDirectory "$INSTDIR\\models"',
        '  SetCompress off',
        ...files,
        '  SetCompress auto',
        '!macroend',
    ].join('\n');
}

/** Cargo.toml's settings as a configuration of their own, with every path absolute. */
export function packagerConfig({ pkg, root, binaries }) {
    const absolute = (path) => (isAbsolute(path) ? path : join(root, path));
    const { nsis, macos, ...packager } = pkg.metadata.packager;
    return {
        ...packager,
        name: pkg.name,
        version: pkg.version,
        description: pkg.description,
        authors: pkg.authors,
        'binaries-dir': binaries,
        'out-dir': absolute(packager['out-dir']),
        icons: packager.icons.map(absolute),
        resources: packager.resources.map(absolute),
        nsis: {
            ...nsis,
            template: absolute(nsis.template),
            'installer-icon': absolute(nsis['installer-icon']),
            'sidebar-image': absolute(nsis['sidebar-image']),
        },
        macos: { ...macos, entitlements: absolute(macos.entitlements) },
    };
}

/** The real input and output; tests pass their own. */
export const system = {
    read: (path) => readFileSync(path),
    text: (path) => readFileSync(path, 'utf8'),
    list: (path) => readdirSync(path),
    size: (path) => statSync(path).size,
    exists: existsSync,
    copy: copyFileSync,
    write: writeFileSync,
    reset: (path) => {
        rmSync(path, { recursive: true, force: true });
        mkdirSync(path, { recursive: true });
    },
    exec: (program, args) => execFileSync(program, args, { encoding: 'utf8' }),
    env: process.env,
    platform: process.platform,
};

function cargoPackage(root, io) {
    const manifest = join(root, 'Cargo.toml');
    const args = ['metadata', '--no-deps', '--format-version', '1', '--manifest-path', manifest];
    return JSON.parse(io.exec('cargo', args)).packages.find(({ name }) => name === 'pixelforge');
}

/** Microsoft's C++ runtime next to the DLLs, for those of them that need it. */
function withRuntime(exe, libraries, io) {
    const redist = vcRedist(io);
    const folder = redist && io.exists(redist) ? crtFolder(redist, io) : null;
    if (!folder) throw new Error("Visual Studio's C++ redistributable folder wasn't found (VCToolsRedistDir)");
    const locate = (name) => {
        const path = join(folder, name);
        if (!io.exists(path)) throw new Error(`${name} is not in ${folder}`);
        return path;
    };
    return [...libraries, ...runtimeNeeded([exe, ...libraries], { read: io.read, locate })];
}

/** Gathers everything; returns the exit code. */
export function run(argv, { io = system, write = (text) => process.stdout.write(text), root = ROOT } = {}) {
    const unsigned = argv.includes('--unsigned');
    const folder = argv.find((argument) => !argument.startsWith('--'));
    const binaries = resolve(root, folder ?? join('target', 'release'));
    const mac = io.platform === 'darwin';
    const out = join(root, 'target', 'package');
    const save = (name, config) => io.write(join(out, name), `${JSON.stringify(config, null, 4)}\n`);
    try {
        const binary = join(binaries, mac ? 'pixelforge' : 'pixelforge.exe');
        if (!io.exists(binary)) throw new Error(`${binary} doesn't exist: build first (cargo build --release)`);
        const weights = models(root, io);
        let libraries = nativeLibraries(root, mac, io);
        if (!mac) libraries = withRuntime(binary, libraries, io);
        const missing = unnoticed([...libraries, ...weights].map(nameOf), io.text(join(root, 'NATIVE-NOTICES')));
        if (missing.length > 0) throw new Error(`NATIVE-NOTICES doesn't name ${missing.join(', ')}`);

        io.reset(out);
        const config = packagerConfig({ pkg: cargoPackage(root, io), root, binaries });
        // What is inside ONNX Runtime; NATIVE-NOTICES sends the reader here.
        config.resources.push(join(root, 'native', 'onnxruntime', 'ThirdPartyNotices.txt'));
        if (mac) {
            config.resources.push({ src: join(root, 'models', '*.onnx'), target: 'models' });
            config.macos.frameworks = libraries;
            if (unsigned) delete config.macos['signing-identity'];
            save('packager.json', config);
        } else {
            const staged = join(out, 'windows');
            io.reset(staged);
            for (const library of libraries) io.copy(library, join(staged, nameOf(library)));
            config.resources.push(...libraries.map((library) => join(staged, nameOf(library))));
            save('packager-update.json', config);
            const nsis = { ...config.nsis, 'preinstall-section': modelsMacro(weights) };
            save('packager.json', { ...config, nsis });
        }
        write(`ok: ${libraries.length} libraries and ${weights.length} models, configurations in ${out}\n`);
        return 0;
    } catch (error) {
        write(`FAIL stage: ${error.message}\n`);
        return 1;
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = run(process.argv.slice(2));
}
