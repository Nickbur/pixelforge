import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { run, sha256, system, systemName, tarProgram } from './get-runtime.mjs';

const made = [];

afterEach(() => {
    while (made.length > 0) rmSync(made.pop(), { recursive: true, force: true });
});

const hashOf = (text) => createHash('sha256').update(text).digest('hex');

const ORT = 'https://example.com/onnxruntime-osx-arm64-1.0.tgz';
const ORT_DIRECTML = 'https://example.com/microsoft.ml.onnxruntime.directml.1.0.nupkg';
const DIRECTML = 'https://example.com/microsoft.ai.directml.1.0.nupkg';

/** A file of an archive as runtime.json lists it; the tar below fills each with the path it comes from. */
const inside = (from) => ({ from, sha256: hashOf(from) });

/** A repository folder with runtime.json and nothing it lists. */
function repository() {
    const root = mkdtempSync(join(tmpdir(), 'pixelforge-get-'));
    made.push(root);
    const runtime = {
        models: { release: 'models-1', files: { 'denoise.onnx': { size: 7, sha256: hashOf('weights') } } },
        native: {
            release: 'native-1',
            systems: {
                'macos-arm64': { name: 'native-macos-arm64.tar.gz', sha256: hashOf('archive') },
                'windows-x64': { name: 'native-windows-x64.tar.gz', sha256: hashOf('archive') },
            },
        },
        onnxruntime: {
            'macos-arm64': [
                {
                    url: ORT,
                    sha256: hashOf('runtime'),
                    files: {
                        'lib/libonnxruntime.1.dylib': inside('onnxruntime-osx-arm64-1.0/lib/libonnxruntime.1.dylib'),
                        'ThirdPartyNotices.txt': inside('onnxruntime-osx-arm64-1.0/ThirdPartyNotices.txt'),
                    },
                },
            ],
            'windows-x64': [
                {
                    url: ORT_DIRECTML,
                    sha256: hashOf('runtime'),
                    files: { 'bin/onnxruntime.dll': inside('runtimes/win-x64/native/onnxruntime.dll') },
                },
                {
                    url: DIRECTML,
                    sha256: hashOf('directml'),
                    files: { 'bin/DirectML.dll': inside('bin/x64-win/DirectML.dll') },
                },
            ],
        },
    };
    writeFileSync(join(root, 'runtime.json'), JSON.stringify(runtime));
    return root;
}

function put(path, text) {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
}

/** A network with `files` by the end of their address, and a tar that unpacks what each archive stands for. */
function network(files, { signedIn = null, windows = false } = {}) {
    const asked = [];
    const io = {
        platform: windows ? 'win32' : 'darwin',
        arch: windows ? 'x64' : 'arm64',
        env: {},
        fetch: async (url) => {
            asked.push(url);
            const name = Object.keys(files).find((end) => url.endsWith(end));
            return name ? new Response(files[name]) : new Response('', { status: 404 });
        },
        exec: (program, args) => {
            if (program === 'gh') {
                const name = args[args.indexOf('--pattern') + 1];
                asked.push(`gh ${name}`);
                if (!signedIn?.[name]) throw new Error('not signed in');
                return writeFileSync(args[args.indexOf('--output') + 1], signedIn[name]);
            }
            const [, archive, , folder, ...members] = args;
            if (archive.includes('native-')) {
                for (const library of ['heif', 'raw', 'jxl'])
                    put(join(folder, 'native', library, windows ? 'bin' : 'lib', 'a'), library);
            } else {
                for (const member of members) put(join(folder, member), member);
            }
        },
    };
    return { io, asked };
}

const ALL = {
    'denoise.onnx': 'weights',
    'native-macos-arm64.tar.gz': 'archive',
    'native-windows-x64.tar.gz': 'archive',
    'onnxruntime-osx-arm64-1.0.tgz': 'runtime',
    'microsoft.ml.onnxruntime.directml.1.0.nupkg': 'runtime',
    'microsoft.ai.directml.1.0.nupkg': 'directml',
};

const LIBRARY = ['native', 'onnxruntime', 'lib', 'libonnxruntime.1.dylib'];

async function got(root, io) {
    const lines = [];
    const code = await run({ io, root, write: (text) => lines.push(text) });
    return { code, said: lines.join('') };
}

describe('systems', () => {
    it('are Apple Silicon and 64-bit Windows', () => {
        expect(systemName('darwin', 'arm64')).toBe('macos-arm64');
        expect(systemName('win32', 'x64')).toBe('windows-x64');
        expect(systemName('linux', 'x64')).toBeNull();
        expect(tarProgram({ platform: 'darwin', env: {} })).toBe('tar');
        expect(tarProgram({ platform: 'win32', env: { SystemRoot: 'D:\\Win' } })).toContain('tar.exe');
        expect(tarProgram({ platform: 'win32', env: {} })).toContain('System32');
    });
});

describe('the real system', () => {
    it('fetches and runs programs', async () => {
        const answer = await system.fetch('data:text/plain,weights');
        expect(await answer.text()).toBe('weights');
        expect(String(system.exec(process.execPath, ['-p', '1 + 1'])).trim()).toBe('2');
    });
});

describe('run', () => {
    it('gets what is missing, and nothing the second time', async () => {
        const root = repository();
        const { io, asked } = network(ALL);
        expect(await got(root, io)).toEqual({ code: 0, said: expect.stringContaining('ok: the models') });
        expect(await sha256(join(root, 'models', 'denoise.onnx'))).toBe(hashOf('weights'));
        expect(existsSync(join(root, 'native', 'jxl', 'lib', 'a'))).toBe(true);
        const library = readFileSync(join(root, ...LIBRARY), 'utf8');
        expect(library).toBe('onnxruntime-osx-arm64-1.0/lib/libonnxruntime.1.dylib');
        expect(existsSync(join(root, 'native', 'onnxruntime', 'ThirdPartyNotices.txt'))).toBe(true);
        expect(asked).toHaveLength(3);
        await got(root, io);
        expect(asked).toHaveLength(3);
        // A model that is not the listed one is fetched again.
        writeFileSync(join(root, 'models', 'denoise.onnx'), 'another');
        await got(root, io);
        expect(asked).toHaveLength(4);
    });

    it('puts DirectML next to ONNX Runtime on Windows', async () => {
        const root = repository();
        const { io, asked } = network(ALL, { windows: true });
        expect((await got(root, io)).code).toBe(0);
        const bin = join(root, 'native', 'onnxruntime', 'bin');
        expect(readFileSync(join(bin, 'onnxruntime.dll'), 'utf8')).toBe('runtimes/win-x64/native/onnxruntime.dll');
        expect(readFileSync(join(bin, 'DirectML.dll'), 'utf8')).toBe('bin/x64-win/DirectML.dll');
        expect(asked).toEqual([
            expect.stringContaining('native-1/native-windows-x64.tar.gz'),
            ORT_DIRECTML,
            DIRECTML,
            expect.stringContaining('models-1/denoise.onnx'),
        ]);
    });

    it('takes ONNX Runtime anew when the one in place is of another version', async () => {
        const root = repository();
        const { io, asked } = network(ALL);
        await got(root, io);
        writeFileSync(join(root, ...LIBRARY), 'version 0.9');
        const older = join(root, 'native', 'onnxruntime', 'lib', 'libonnxruntime.0.dylib');
        writeFileSync(older, 'version 0.9');
        expect((await got(root, io)).code).toBe(0);
        expect(asked.slice(3)).toEqual([ORT]);
        expect(readFileSync(join(root, ...LIBRARY), 'utf8')).toContain('libonnxruntime.1.dylib');
        expect(existsSync(older)).toBe(false);
    });

    it('refuses a file of an archive that is not the listed one', async () => {
        const root = repository();
        const path = join(root, 'runtime.json');
        const runtime = JSON.parse(readFileSync(path, 'utf8'));
        runtime.onnxruntime['macos-arm64'][0].files['lib/libonnxruntime.1.dylib'].sha256 = hashOf('another');
        writeFileSync(path, JSON.stringify(runtime));
        const { code, said } = await got(root, network(ALL).io);
        expect([code, said]).toEqual([1, expect.stringContaining('the SHA-256 of lib/libonnxruntime.1.dylib')]);
        expect(existsSync(join(root, ...LIBRARY))).toBe(false);
    });

    it('goes through gh while the repository is private', async () => {
        const root = repository();
        const { io, asked } = network({ 'onnxruntime-osx-arm64-1.0.tgz': 'runtime' }, { signedIn: ALL });
        expect((await got(root, io)).code).toBe(0);
        expect(asked).toContain('gh denoise.onnx');
        const stranger = network({ 'onnxruntime-osx-arm64-1.0.tgz': 'runtime' });
        const { code, said } = await got(repository(), stranger.io);
        expect([code, said]).toEqual([1, expect.stringContaining('gh auth login')]);
    });

    it('throws away a file that is not the listed one', async () => {
        const root = repository();
        const { code, said } = await got(root, network({ ...ALL, 'denoise.onnx': 'tampered' }).io);
        expect([code, said]).toEqual([1, expect.stringContaining('the SHA-256 of denoise.onnx')]);
        expect(existsSync(join(root, 'models', 'denoise.onnx'))).toBe(false);
        expect(existsSync(join(root, 'models', 'denoise.onnx.part'))).toBe(false);
    });

    it('says what else is in the way', async () => {
        const gone = network({ 'denoise.onnx': 'weights', 'native-macos-arm64.tar.gz': 'archive' });
        expect((await got(repository(), gone.io)).said).toContain('is gone');
        const broken = { ...network(ALL).io, fetch: async () => new Response('', { status: 503 }) };
        expect((await got(repository(), broken)).said).toContain('answered 503');
        const linux = { ...network(ALL).io, platform: 'linux' };
        expect((await got(repository(), linux)).said).toContain('nothing for linux');
    });
});
