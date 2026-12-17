import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
    ASSETS,
    checksums,
    downloadUrl,
    homebrewCask,
    readChecksums,
    run,
    scoopManifest,
    sha256,
    updateManifest,
    wingetManifests,
} from './release.mjs';

const SIGNED = [ASSETS.windowsSetup, ASSETS.windowsUpdate, ASSETS.macDmg, ASSETS.macUpdate];
const made = [];

afterEach(() => {
    while (made.length > 0) rmSync(made.pop(), { recursive: true, force: true });
});

/** A release folder with every package, each holding its own name, and the signatures. */
function releaseFolder({ skip = [] } = {}) {
    const folder = mkdtempSync(join(tmpdir(), 'pixelforge-release-'));
    made.push(folder);
    for (const file of Object.values(ASSETS)) {
        if (!skip.includes(file)) writeFileSync(join(folder, file), file);
    }
    for (const file of SIGNED) writeFileSync(join(folder, `${file}.sig`), `signature of ${file}\n`);
    return folder;
}

function collected() {
    const lines = [];
    return { lines, write: (text) => lines.push(text) };
}

const now = () => new Date('2026-12-17T09:30:00.000Z');

describe('update manifest', () => {
    it('names the update under the set of models it goes with, beside the whole package', () => {
        const signatures = Object.fromEntries(SIGNED.map((file) => [file, `sig ${file}`]));
        const { version, platforms } = updateManifest({ version: '1.2.0', date: 'today', signatures });
        expect(version).toBe('1.2.0');
        expect(Object.keys(platforms)).toEqual([
            'windows-x86_64',
            'windows-x86_64-models-1',
            'macos-aarch64',
            'macos-aarch64-models-1',
        ]);
        expect(platforms['windows-x86_64-models-1']).toEqual({
            url: 'https://github.com/Nickbur/pixelforge/releases/download/v1.2.0/Pixelforge-win-x64-update.exe',
            signature: `sig ${ASSETS.windowsUpdate}`,
            format: 'nsis',
        });
        expect(platforms['macos-aarch64-models-1'].format).toBe('app');
    });
});

describe('checksums', () => {
    it('are lines of sha256sum, sorted by file, and are read back', () => {
        const text = checksums({ 'b.dmg': 'bb', 'a.exe': 'aa' });
        expect(text).toBe('aa  a.exe\nbb  b.dmg\n');
        expect(readChecksums(text)).toEqual({ 'a.exe': 'aa', 'b.dmg': 'bb' });
    });

    it('come from the bytes of the file', () => {
        const folder = releaseFolder();
        writeFileSync(join(folder, 'abc'), 'abc');
        expect(sha256(join(folder, 'abc'))).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
    });
});

describe('package manager manifests', () => {
    it('point Scoop at the portable ZIP and let it follow GitHub releases', () => {
        const manifest = JSON.parse(scoopManifest({ version: '1.2.0', hash: 'abc' }));
        const url = downloadUrl('1.2.0', ASSETS.windowsPortable);
        expect(manifest.architecture['64bit']).toEqual({ url, hash: 'abc' });
        expect(manifest.shortcuts).toEqual([['pixelforge.exe', 'Pixelforge']]);
        expect(manifest.autoupdate.architecture['64bit'].url).toContain('/v$version/');
    });

    it('give Homebrew the disk image for Apple Silicon and the data to remove', () => {
        const cask = homebrewCask({ version: '1.2.0', hash: 'abc' });
        expect(cask).toContain('version "1.2.0"\n  sha256 "abc"');
        expect(cask).toContain('/v#{version}/Pixelforge-mac-arm64.dmg"');
        expect(cask).toContain('depends_on arch: :arm64');
        expect(cask).toContain('~/Library/Application Support/net.burakov.Pixelforge');
    });

    it('describe a per-user installer to winget, with an upper-case hash', () => {
        const files = wingetManifests({ version: '1.2.0', hash: 'abcdef', date: '2026-12-17' });
        expect(Object.keys(files)).toHaveLength(3);
        const installer = files['burakov.Pixelforge.installer.yaml'];
        for (const line of ['InstallerType: nullsoft', 'Scope: user', 'InstallerSha256: ABCDEF']) {
            expect(installer).toContain(line);
        }
        expect(files['burakov.Pixelforge.locale.en-US.yaml']).toContain('/releases/tag/v1.2.0');
    });
});

describe('run', () => {
    it('describes the packages, and later makes the manifests from the checksums alone', () => {
        const folder = releaseFolder();
        const { lines, write } = collected();
        expect(run([folder, '1.2.0'], { write, now })).toBe(0);
        expect(lines.join('')).toMatch(/^ok release: 1\.2\.0, 5 packages/);
        const manifest = JSON.parse(readFileSync(join(folder, 'latest.json'), 'utf8'));
        expect(manifest.pub_date).toBe('2026-12-17T09:30:00.000Z');
        expect(manifest.platforms['windows-x86_64'].signature).toBe(`signature of ${ASSETS.windowsSetup}`);

        const hash = sha256(join(folder, ASSETS.windowsSetup));
        for (const file of Object.values(ASSETS)) rmSync(join(folder, file));
        expect(run([folder, '1.2.0', '--manifests'], { write, now })).toBe(0);
        const winget = join(folder, 'packaging', 'winget', 'burakov.Pixelforge.installer.yaml');
        expect(readFileSync(winget, 'utf8')).toContain(hash.toUpperCase());
        expect(existsSync(join(folder, 'packaging', 'homebrew', 'pixelforge.rb'))).toBe(true);
        expect(existsSync(join(folder, 'packaging', 'scoop', 'pixelforge.json'))).toBe(true);
    });

    it('refuses a missing package, a missing folder and a version that is not x.y.z', () => {
        const folder = releaseFolder({ skip: [ASSETS.macDmg] });
        const { lines, write } = collected();
        expect(run([folder, '1.2.0'], { write })).toBe(1);
        expect(lines.join('')).toContain(`missing in ${folder}: ${ASSETS.macDmg}`);
        expect(run([], { write })).toBe(1);
        expect(run([folder, 'v1.2'], { write })).toBe(1);
        expect(run([folder, '1.2.0', '--manifests'], { write })).toBe(1);
        expect(lines.at(-2)).toContain('usage:');
    });

    it('runs from the command line, as the release workflow calls it', async () => {
        const folder = releaseFolder();
        const { argv, exitCode } = process;
        process.argv = [argv[0], fileURLToPath(new URL('./release.mjs', import.meta.url)), folder, '1.2.0'];
        try {
            vi.resetModules();
            await import('./release.mjs');
            expect(process.exitCode).toBe(0);
            expect(existsSync(join(folder, 'latest.json'))).toBe(true);
        } finally {
            process.argv = argv;
            process.exitCode = exitCode;
        }
    });
});
