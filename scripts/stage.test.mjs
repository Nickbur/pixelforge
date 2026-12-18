import { join, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
    crtFolder,
    isVcRuntime,
    modelsMacro,
    packagerConfig,
    peImports,
    run,
    runtimeNeeded,
    stem,
    unnoticed,
    vcRedist,
} from './stage.mjs';

/**
 * A minimal PE file whose import table names `imports` and whose delay-import table names `delayed`: the
 * DOS stub's pointer, the PE signature, a COFF header with one section, an optional header with its data
 * directories, and the tables in that section.
 */
function fakePe(imports, delayed = [], { pe32 = false } = {}) {
    const optionalSize = (pe32 ? 96 : 112) + 16 * 8;
    const table = 0x58 + optionalSize;
    const raw = 0x200;
    const base = 0x1000;
    const data = Buffer.alloc(0x400);
    let at = 0;
    const importAt = at;
    at += (imports.length + 1) * 20;
    const delayAt = at;
    at += (delayed.length + 1) * 32;
    const names = [...imports, ...delayed].map((name) => {
        const offset = at;
        data.write(`${name}\0`, offset, 'latin1');
        at += name.length + 1;
        return offset;
    });
    imports.forEach((_, i) => data.writeUInt32LE(base + names[i], importAt + i * 20 + 12));
    delayed.forEach((_, i) => data.writeUInt32LE(base + names[imports.length + i], delayAt + i * 32 + 4));

    const file = Buffer.alloc(raw + data.length);
    file.write('MZ', 0, 'latin1');
    file.writeUInt32LE(0x40, 0x3c);
    file.write('PE\0\0', 0x40, 'latin1');
    file.writeUInt16LE(0x8664, 0x44);
    file.writeUInt16LE(1, 0x46);
    file.writeUInt16LE(optionalSize, 0x54);
    file.writeUInt16LE(pe32 ? 0x10b : 0x20b, 0x58);
    const directories = 0x58 + (pe32 ? 96 : 112);
    if (imports.length > 0) file.writeUInt32LE(base + importAt, directories + 8);
    if (delayed.length > 0) file.writeUInt32LE(base + delayAt, directories + 13 * 8);
    file.write('.idata', table, 'latin1');
    file.writeUInt32LE(data.length, table + 8);
    file.writeUInt32LE(base, table + 12);
    file.writeUInt32LE(data.length, table + 16);
    file.writeUInt32LE(raw, table + 20);
    data.copy(file, raw);
    return file;
}

const ROOT = resolve('/work/pixelforge');
const CRT = join(resolve('/vs'), '14.50.1', 'x64', 'Microsoft.VC145.CRT');

const PACKAGE = {
    name: 'pixelforge',
    version: '1.2.0',
    description: 'An image viewer',
    authors: ['burakov'],
    metadata: {
        packager: {
            'product-name': 'Pixelforge',
            'out-dir': 'target/packages',
            icons: ['assets/icon.ico'],
            resources: ['NATIVE-NOTICES'],
            nsis: { template: 'installer.nsi', 'installer-icon': 'icon.ico', 'sidebar-image': 'side.bmp' },
            macos: { 'signing-identity': 'Developer ID Application', entitlements: 'entitlements.plist' },
        },
    },
};

/** A build machine in memory: files by path, with what they hold. */
function machine(
    platform,
    {
        without = [],
        notices = 'libheif libraw_r libraw libjxl libonnxruntime directml msvcp140 vcruntime140 denoise.onnx',
    } = {},
) {
    const mac = platform === 'darwin';
    const files = new Map();
    const add = (path, content) => {
        if (!without.some((part) => path.includes(part))) files.set(path, content);
    };
    const runtime = { models: { release: 'models-1', files: { 'denoise.onnx': { size: 7 } } } };
    add(join(ROOT, 'runtime.json'), JSON.stringify(runtime));
    add(join(ROOT, 'NATIVE-NOTICES'), notices);
    add(join(ROOT, 'models', 'denoise.onnx'), 'weights');
    add(
        join(ROOT, 'target', 'release', mac ? 'pixelforge' : 'pixelforge.exe'),
        fakePe(['KERNEL32.dll', 'VCRUNTIME140.dll']),
    );
    const names = mac
        ? {
              heif: 'libheif.1.dylib',
              raw: 'libraw_r.25.dylib',
              jxl: 'libjxl.0.13.dylib',
              onnxruntime: 'libonnxruntime.1.dylib',
          }
        : { heif: 'libheif.dll', raw: 'libraw.dll', jxl: 'jxl.dll', onnxruntime: 'onnxruntime.dll' };
    for (const [library, name] of Object.entries(names)) {
        add(join(ROOT, 'native', library, mac ? 'lib' : 'bin', name), fakePe(['MSVCP140.dll']));
    }
    if (!mac) add(join(ROOT, 'native', 'onnxruntime', 'bin', 'DirectML.dll'), fakePe(['KERNEL32.dll']));
    add(join(CRT, 'vcruntime140.dll'), fakePe([]));
    add(join(CRT, 'msvcp140.dll'), fakePe(['vcruntime140.dll']));
    const written = {};
    const copied = [];
    const io = {
        platform,
        env: { VCToolsRedistDir: resolve('/vs') },
        read: (path) => files.get(path),
        text: (path) => String(files.get(path)),
        size: (path) => files.get(path).length,
        exists: (path) => [...files.keys()].some((file) => file === path || file.startsWith(join(path, '/'))),
        list: (path) => {
            const inside = [...files.keys()].filter((file) => file.startsWith(join(path, '/')));
            return [...new Set(inside.map((file) => file.slice(join(path, '/').length).split(/[\\/]/)[0]))];
        },
        copy: (from, to) => copied.push(to),
        write: (path, text) => (written[path.split(/[\\/]/).pop()] = JSON.parse(text)),
        reset: () => {},
        exec: () => JSON.stringify({ packages: [{ name: 'other' }, PACKAGE] }),
    };
    return { io, written, copied };
}

function staged(platform, options, argv = []) {
    const { io, written, copied } = machine(platform, options);
    const lines = [];
    const code = run(argv, { io, root: ROOT, write: (text) => lines.push(text) });
    return { code, written, copied, said: lines.join('') };
}

describe('Windows libraries', () => {
    it('are read from the import tables of a PE file', () => {
        expect(peImports(fakePe(['a.dll', 'b.dll'], ['late.dll']))).toEqual(['a.dll', 'b.dll', 'late.dll']);
        expect(peImports(fakePe(['a.dll'], [], { pe32: true }))).toEqual(['a.dll']);
        expect(() => peImports(Buffer.from('text'))).toThrow('not a PE file');
    });

    it('bring the parts of the C++ runtime they need, each once', () => {
        const files = { exe: fakePe(['MSVCP140.dll', 'USER32.dll']), p: fakePe(['vcruntime140.dll']), v: fakePe([]) };
        const locate = (name) => ({ 'msvcp140.dll': 'p', 'vcruntime140.dll': 'v' })[name];
        expect(runtimeNeeded(['exe'], { read: (path) => files[path], locate })).toEqual(['p', 'v']);
        expect(isVcRuntime('VCRUNTIME140_1.dll') && !isVcRuntime('ucrtbase.dll')).toBe(true);
    });

    it('find the runtime of the newest Visual Studio', () => {
        const folders = {
            [join('/r')]: ['14.9.0', '14.50.1', 'v145'],
            [join('/r', '14.50.1', 'x64')]: ['Microsoft.VC145.CRT', 'Microsoft.VC145.MFC'],
            [join('/r', '14.9.0', 'x64')]: ['Microsoft.VC140.CRT'],
        };
        const io = { list: (path) => folders[path], exists: (path) => path in folders };
        expect(crtFolder(join('/r'), io)).toBe(join('/r', '14.50.1', 'x64', 'Microsoft.VC145.CRT'));
        expect(vcRedist({ env: {}, exists: () => false })).toBeNull();
        const exec = () => 'C:\\VS\r\n';
        expect(vcRedist({ env: {}, exists: () => true, exec })).toBe(join('C:\\VS', 'VC', 'Redist', 'MSVC'));
        expect(vcRedist({ env: {}, exists: () => true, exec: () => '' })).toBeNull();
    });
});

describe('notices', () => {
    it('have to name every file, whatever its version', () => {
        expect(stem('libonnxruntime.1.32.0.dylib')).toBe('libonnxruntime');
        expect(unnoticed(['libheif.1.dylib', 'other.dll'], 'LIBHEIF 1.23.7')).toEqual(['other.dll']);
    });
});

describe('configuration', () => {
    it('is that of Cargo.toml with absolute paths', () => {
        const config = packagerConfig({ pkg: PACKAGE, root: ROOT, binaries: '/bin' });
        expect(config.version).toBe('1.2.0');
        expect(config['out-dir']).toBe(join(ROOT, 'target/packages'));
        expect(config.nsis.template).toBe(join(ROOT, 'installer.nsi'));
        expect(config.macos.entitlements).toBe(join(ROOT, 'entitlements.plist'));
    });

    it('puts the models in as they are, in place of an older set', () => {
        const macro = modelsMacro(['C:\\work\\models\\denoise.onnx']).split('\n');
        expect(macro[0]).toBe('!macro InstallModels');
        expect(macro[1]).toContain('RMDir /r "$INSTDIR\\models"');
        expect(macro).toContain('  File /a "/oname=models\\denoise.onnx" "C:\\work\\models\\denoise.onnx"');
        expect(macro.at(-1)).toBe('!macroend');
    });
});

describe('run', () => {
    it('makes the whole Windows package and the update without models', () => {
        const { code, written, copied, said } = staged('win32');
        expect([code, said]).toEqual([0, expect.stringContaining('ok: 7 libraries and 1 models')]);
        const shipped = copied.map((path) => path.split(/[\\/]/).pop());
        expect(shipped).toEqual(expect.arrayContaining(['msvcp140.dll', 'DirectML.dll']));
        expect(written['packager.json'].nsis['preinstall-section']).toContain('denoise.onnx');
        expect(written['packager-update.json'].nsis['preinstall-section']).toBeUndefined();
        expect(JSON.stringify(written['packager-update.json'])).not.toContain('denoise');
    });

    it('gives the Mac app its libraries as frameworks and the models as resources', () => {
        const { code, written } = staged('darwin');
        expect(code).toBe(0);
        const { macos, resources } = written['packager.json'];
        expect(macos.frameworks).toHaveLength(4);
        expect(macos['signing-identity']).toBe('Developer ID Application');
        expect(resources.at(-1).target).toBe('models');
        const unsigned = staged('darwin', {}, ['--unsigned', 'target/release']);
        expect(unsigned.written['packager.json'].macos['signing-identity']).toBeUndefined();
    });

    it('stops at whatever is missing', () => {
        const fails = (options, words, platform = 'win32') => {
            const { code, said } = staged(platform, options);
            expect([code, said]).toEqual([1, expect.stringContaining(words)]);
        };
        fails({ without: ['pixelforge.exe'] }, 'build first');
        fails({ without: ['denoise.onnx'] }, 'run node scripts/get-runtime.mjs');
        fails({ without: ['libraw'] }, 'has no library');
        fails({ without: ['msvcp140'] }, 'msvcp140.dll is not in');
        fails({ without: ['CRT'] }, 'redistributable folder');
        fails({ notices: 'nothing' }, "NATIVE-NOTICES doesn't name", 'darwin');
    });
});
