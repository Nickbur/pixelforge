// Builds what a Pixelforge release publishes next to its packages. The release workflow runs it once every package is
// built, signed and in one folder, for latest.json, which the in-app updater reads, and SHA256SUMS.txt:
//
//     node scripts/release.mjs <folder> <version>
//
// Once the release is published, packages.yml makes the manifests for Scoop, winget and Homebrew. The checksums are
// all they need:
//
//     node scripts/release.mjs <folder with SHA256SUMS.txt> <version> --manifests

import { createHash } from 'node:crypto';
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, readSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

export const REPOSITORY = 'Nickbur/pixelforge';
const HOMEPAGE = 'https://burakov.net/projects/pixelforge/';
const DESCRIPTION =
    'Image viewer with a built-in editor: 57 file extensions, layers, filters and AI tools that work offline.';

/** The set of AI models this version works with: the release they come from. */
const MODELS = JSON.parse(readFileSync(new URL('../runtime.json', import.meta.url), 'utf8')).models.release;

/** The files every release carries, by what they are. */
export const ASSETS = {
    windowsSetup: 'Pixelforge-win-x64.exe',
    windowsPortable: 'Pixelforge-win-x64-portable.zip',
    windowsUpdate: 'Pixelforge-win-x64-update.exe',
    macDmg: 'Pixelforge-mac-arm64.dmg',
    macUpdate: 'Pixelforge-mac-arm64-update.app.tar.gz',
};

/**
 * What the updater (src/update.rs) is told, each with a `.sig` from `cargo packager signer sign` next to it. The entry
 * named after the models is the update without them, for a copy that has that set. One with another set finds only the
 * whole package, which it doesn't install itself but shows the download page for.
 */
const UPDATER_PLATFORMS = [
    { key: 'windows-x86_64', file: ASSETS.windowsSetup, format: 'nsis' },
    { key: `windows-x86_64-${MODELS}`, file: ASSETS.windowsUpdate, format: 'nsis' },
    { key: 'macos-aarch64', file: ASSETS.macDmg, format: 'app' },
    { key: `macos-aarch64-${MODELS}`, file: ASSETS.macUpdate, format: 'app' },
];

export function downloadUrl(version, file) {
    return `https://github.com/${REPOSITORY}/releases/download/v${version}/${file}`;
}

export function releasePage(version) {
    return `https://github.com/${REPOSITORY}/releases/tag/v${version}`;
}

/** The SHA-256 of a file, read piece by piece: the packages are over a gigabyte. */
export function sha256(path) {
    const hash = createHash('sha256');
    const piece = Buffer.alloc(1 << 22);
    const file = openSync(path);
    try {
        for (let read; (read = readSync(file, piece)) > 0;) hash.update(piece.subarray(0, read));
    } finally {
        closeSync(file);
    }
    return hash.digest('hex');
}

/** The static manifest cargo-packager-updater reads: one entry per `<os>-<arch>`. */
export function updateManifest({ version, date, signatures }) {
    const platforms = {};
    for (const { key, file, format } of UPDATER_PLATFORMS) {
        platforms[key] = { url: downloadUrl(version, file), signature: signatures[file], format };
    }
    return { version, pub_date: date, platforms };
}

/** `sha256sum`'s format, so `sha256sum -c SHA256SUMS.txt` checks a download. */
export function checksums(hashes) {
    return Object.keys(hashes)
        .sort()
        .map((file) => `${hashes[file]}  ${file}\n`)
        .join('');
}

/** The hashes `checksums` wrote, by file. */
export function readChecksums(text) {
    return Object.fromEntries(
        text
            .split('\n')
            .filter(Boolean)
            .map((line) => line.split('  ').reverse()),
    );
}

/** A Scoop manifest for the portable ZIP. */
export function scoopManifest({ version, hash }) {
    const manifest = {
        version,
        description: DESCRIPTION,
        homepage: HOMEPAGE,
        license: 'MIT|Apache-2.0',
        architecture: {
            '64bit': { url: downloadUrl(version, ASSETS.windowsPortable), hash },
        },
        shortcuts: [['pixelforge.exe', 'Pixelforge']],
        checkver: 'github',
        autoupdate: {
            architecture: {
                '64bit': { url: downloadUrl('$version', ASSETS.windowsPortable) },
            },
        },
    };
    return `${JSON.stringify(manifest, null, 4)}\n`;
}

/** A Homebrew cask for the disk image. */
export function homebrewCask({ version, hash }) {
    return `cask "pixelforge" do
  version "${version}"
  sha256 "${hash}"

  url "https://github.com/${REPOSITORY}/releases/download/v#{version}/${ASSETS.macDmg}"
  name "Pixelforge"
  desc "Image viewer with a built-in editor"
  homepage "${HOMEPAGE}"

  depends_on arch: :arm64
  depends_on macos: ">= :sonoma"

  app "Pixelforge.app"

  uninstall quit: "net.burakov.Pixelforge"

  zap trash: "~/Library/Application Support/net.burakov.Pixelforge"
end
`;
}

const WINGET_ID = 'burakov.Pixelforge';
const WINGET_SCHEMA = '1.10.0';

/** The three winget manifests of a version, by file name. */
export function wingetManifests({ version, hash, date }) {
    const header = (type) =>
        `# yaml-language-server: $schema=https://aka.ms/winget-manifest.${type}.${WINGET_SCHEMA}.schema.json\n\n`;
    const versionFile = `${header('version')}PackageIdentifier: ${WINGET_ID}
PackageVersion: ${version}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: ${WINGET_SCHEMA}
`;
    const installerFile = `${header('installer')}PackageIdentifier: ${WINGET_ID}
PackageVersion: ${version}
InstallerType: nullsoft
Scope: user
InstallModes:
  - interactive
  - silent
  - silentWithProgress
UpgradeBehavior: install
ReleaseDate: ${date}
Installers:
  - Architecture: x64
    InstallerUrl: ${downloadUrl(version, ASSETS.windowsSetup)}
    InstallerSha256: ${hash.toUpperCase()}
ManifestType: installer
ManifestVersion: ${WINGET_SCHEMA}
`;
    const localeFile = `${header('defaultLocale')}PackageIdentifier: ${WINGET_ID}
PackageVersion: ${version}
PackageLocale: en-US
Publisher: burakov
PublisherUrl: https://burakov.net
PackageName: Pixelforge
PackageUrl: ${HOMEPAGE}
License: MIT OR Apache-2.0
LicenseUrl: https://github.com/${REPOSITORY}/blob/main/LICENSE-MIT
ShortDescription: ${DESCRIPTION}
Moniker: pixelforge
Tags:
  - image
  - photo
  - viewer
  - editor
  - paint
ReleaseNotesUrl: ${releasePage(version)}
ManifestType: defaultLocale
ManifestVersion: ${WINGET_SCHEMA}
`;
    return {
        [`${WINGET_ID}.yaml`]: versionFile,
        [`${WINGET_ID}.installer.yaml`]: installerFile,
        [`${WINGET_ID}.locale.en-US.yaml`]: localeFile,
    };
}

/** Write the manifests for Scoop, Homebrew and winget into `<folder>/packaging`. */
function writeManifests(folder, version, hashes, date) {
    const out = join(folder, 'packaging');
    for (const dir of ['scoop', 'homebrew', 'winget']) mkdirSync(join(out, dir), { recursive: true });
    const scoop = scoopManifest({ version, hash: hashes[ASSETS.windowsPortable] });
    writeFileSync(join(out, 'scoop', 'pixelforge.json'), scoop);
    const cask = homebrewCask({ version, hash: hashes[ASSETS.macDmg] });
    writeFileSync(join(out, 'homebrew', 'pixelforge.rb'), cask);
    const winget = wingetManifests({ version, hash: hashes[ASSETS.windowsSetup], date: date.slice(0, 10) });
    for (const [name, text] of Object.entries(winget)) writeFileSync(join(out, 'winget', name), text);
}

/** What a release adds to its packages, from the packages in `folder`. */
function describeRelease(folder, version, date) {
    const needed = [...Object.values(ASSETS), ...UPDATER_PLATFORMS.map(({ file }) => `${file}.sig`)];
    const missing = needed.filter((file) => !existsSync(join(folder, file)));
    if (missing.length > 0) throw new Error(`missing in ${folder}: ${missing.join(', ')}`);
    const hashes = {};
    for (const file of Object.values(ASSETS)) hashes[file] = sha256(join(folder, file));
    const signatures = {};
    for (const { file } of UPDATER_PLATFORMS) {
        signatures[file] = readFileSync(join(folder, `${file}.sig`), 'utf8').trim();
    }
    const manifest = updateManifest({ version, date, signatures });
    writeFileSync(join(folder, 'latest.json'), `${JSON.stringify(manifest, null, 4)}\n`);
    writeFileSync(join(folder, 'SHA256SUMS.txt'), checksums(hashes));
    return `${Object.keys(hashes).length} packages described`;
}

/** Runs the script; returns the exit code. */
export function run(argv, { write = (text) => process.stdout.write(text), now = () => new Date() } = {}) {
    const manifests = argv.includes('--manifests');
    const [folder, version] = argv.filter((argument) => !argument.startsWith('--'));
    if (!folder || !/^\d+\.\d+\.\d+$/.test(version ?? '')) {
        write('FAIL release: usage: node scripts/release.mjs <folder> <version, like 1.2.0> [--manifests]\n');
        return 1;
    }
    try {
        const date = now().toISOString();
        let done;
        if (manifests) {
            const hashes = readChecksums(readFileSync(join(folder, 'SHA256SUMS.txt'), 'utf8'));
            writeManifests(folder, version, hashes, date);
            done = `manifests in ${join(folder, 'packaging')}`;
        } else {
            done = describeRelease(folder, version, date);
        }
        write(`ok release: ${version}, ${done}\n`);
        return 0;
    } catch (error) {
        write(`FAIL release: ${error.message}\n`);
        return 1;
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = run(process.argv.slice(2));
}
