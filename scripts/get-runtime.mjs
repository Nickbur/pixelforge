// Gets what Pixelforge needs beside its own code into models/ and native/ (BUILD.md, "Models and native libraries"):
// the AI models, the libraries for HEIC, AVIF, raw files and JPEG XL, and ONNX Runtime from Microsoft, with DirectML on
// Windows. runtime.json lists every file with its SHA-256, and a file that doesn't match it is thrown away. What is
// there already stays.
//
//     node scripts/get-runtime.mjs
//
// The models and the libraries lie in two releases of this repository. While it is private they are fetched with
// GitHub's own program, which has to be signed in (gh auth login).

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
    copyFileSync,
    createReadStream,
    createWriteStream,
    existsSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    renameSync,
    rmSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const REPOSITORY = 'Nickbur/pixelforge';

/** The libraries that come in one archive; ONNX Runtime is apart. */
const LIBRARIES = ['heif', 'raw', 'jxl'];

/** The name runtime.json has for a system, or null for one Pixelforge isn't made for. */
export function systemName(platform, arch) {
    return { 'darwin arm64': 'macos-arm64', 'win32 x64': 'windows-x64' }[`${platform} ${arch}`] ?? null;
}

export async function sha256(path) {
    const hash = createHash('sha256');
    await pipeline(createReadStream(path), hash);
    return hash.digest('hex');
}

/** Windows' own tar, which reads ZIP files too; the one of Git for Windows doesn't. */
export function tarProgram({ platform, env }) {
    return platform === 'win32' ? join(env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe') : 'tar';
}

/** The real network and programs; tests pass their own. */
export const system = {
    platform: process.platform,
    arch: process.arch,
    env: process.env,
    fetch: (url) => fetch(url),
    exec: (program, args) => execFileSync(program, args, { stdio: ['ignore', 'pipe', 'pipe'] }),
};

/** Put what `url` holds at `to`. False when there is no such file, or none for a stranger. */
async function download(url, to, io) {
    const answer = await io.fetch(url);
    if (answer.status === 404) return false;
    if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
    await pipeline(Readable.fromWeb(answer.body), createWriteStream(to));
    return true;
}

/** Download a file, check it and only then give it its name. */
async function get({ url, release, hash, to }, io, write) {
    const name = basename(to);
    const part = `${to}.part`;
    mkdirSync(dirname(to), { recursive: true });
    write(`Downloading ${name}\n`);
    try {
        if (!(await download(url, part, io))) {
            if (!release) throw new Error(`${url} is gone`);
            try {
                const asked = ['release', 'download', release, '--repo', REPOSITORY, '--pattern', name];
                io.exec('gh', [...asked, '--output', part, '--clobber']);
            } catch {
                throw new Error(
                    `${name} of release ${release} can't be downloaded. A private repository needs gh auth login first`,
                );
            }
        }
        const found = await sha256(part);
        if (found !== hash) throw new Error(`the SHA-256 of ${name} is ${found}, expected ${hash}`);
        renameSync(part, to);
    } finally {
        rmSync(part, { force: true });
    }
}

const ofRelease = (release, name) => `https://github.com/${REPOSITORY}/releases/download/${release}/${name}`;

async function getModels({ release, files }, root, io, write) {
    for (const [name, { sha256: hash }] of Object.entries(files)) {
        const to = join(root, 'models', name);
        if (existsSync(to) && (await sha256(to)) === hash) continue;
        await get({ url: ofRelease(release, name), release, hash, to }, io, write);
    }
}

async function getLibraries({ release, systems }, name, root, folder, io, write) {
    const part = name.startsWith('windows') ? 'bin' : 'lib';
    if (LIBRARIES.every((library) => existsSync(join(root, 'native', library, part)))) return;
    const { name: archive, sha256: hash } = systems[name];
    const to = join(folder, archive);
    await get({ url: ofRelease(release, archive), release, hash, to }, io, write);
    io.exec(tarProgram(io), ['-xf', to, '-C', root]);
}

async function isInPlace(target, files) {
    for (const [name, { sha256: hash }] of files) {
        const path = join(target, name);
        if (!existsSync(path) || (await sha256(path)) !== hash) return false;
    }
    return true;
}

/**
 * ONNX Runtime, and on Windows the DirectML it runs on the graphics card with, from Microsoft's archives: each file
 * runtime.json names goes from its place in an archive to native/onnxruntime. The set is whole or taken anew, so a
 * runtime of another version leaves nothing of its own behind.
 */
async function getOnnxRuntime(archives, root, folder, io, write) {
    const target = join(root, 'native', 'onnxruntime');
    if (
        await isInPlace(
            target,
            archives.flatMap(({ files }) => Object.entries(files)),
        )
    )
        return;
    rmSync(target, { recursive: true, force: true });
    for (const [index, { url, sha256: hash, files }] of archives.entries()) {
        const to = join(folder, basename(url));
        await get({ url, hash, to }, io, write);
        const unpacked = join(folder, `unpacked-${index}`);
        mkdirSync(unpacked);
        const wanted = Object.entries(files);
        io.exec(tarProgram(io), ['-xf', to, '-C', unpacked, ...wanted.map(([, { from }]) => from)]);
        for (const [name, { from, sha256: expected }] of wanted) {
            const found = await sha256(join(unpacked, from));
            if (found !== expected) throw new Error(`the SHA-256 of ${name} is ${found}, expected ${expected}`);
            mkdirSync(dirname(join(target, name)), { recursive: true });
            copyFileSync(join(unpacked, from), join(target, name));
        }
    }
}

/** Gets everything that is missing; returns the exit code. */
export async function run({ io = system, write = (text) => process.stdout.write(text), root = ROOT } = {}) {
    const name = systemName(io.platform, io.arch);
    if (!name) {
        write(`FAIL get-runtime: there is nothing for ${io.platform} on ${io.arch}\n`);
        return 1;
    }
    const folder = mkdtempSync(join(tmpdir(), 'pixelforge-runtime-'));
    try {
        const runtime = JSON.parse(readFileSync(join(root, 'runtime.json'), 'utf8'));
        await getLibraries(runtime.native, name, root, folder, io, write);
        await getOnnxRuntime(runtime.onnxruntime[name], root, folder, io, write);
        await getModels(runtime.models, root, io, write);
        write('ok: the models and the native libraries are in place\n');
        return 0;
    } catch (error) {
        write(`FAIL get-runtime: ${error.message}\n`);
        return 1;
    } finally {
        rmSync(folder, { recursive: true, force: true });
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = await run();
}
