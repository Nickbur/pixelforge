import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { COMPONENTS, TEXTS, normalize, render, run } from './native-notices.mjs';

const component = { name: 'libfoo 1', licence: 'MIT', texts: ['Foo'], files: ['libfoo.dylib'], source: 'foo.org' };

describe('the notices', () => {
    it('name each component with its files, licence and source', () => {
        const text = render([component], { Foo: 'foo.txt' }, () => 'Permission is granted');
        expect(text).toContain('\nlibfoo 1\n--------\nLicence: MIT\nFiles: libfoo.dylib\nSource: foo.org\n');
        expect(text).toMatch(/Licence text: Foo\n=+\n\nPermission is granted\n$/);
    });

    it('print a text two components share once', () => {
        const other = { ...component, name: 'libbar 2', texts: ['Bar'], files: [] };
        const texts = { Foo: 'foo.txt', Bar: 'bar.txt', Unused: 'none.txt' };
        const text = render([component, other], texts, (path) => (path === 'foo.txt' ? 'Same\r\n' : '\nSame  '));
        expect(text.match(/Same/g)).toHaveLength(1);
        expect(text).toContain('Licence text: Foo; Bar');
    });

    it('refuse a licence without its text', () => {
        expect(() => render([component], {}, () => '')).toThrow('no licence file for Foo');
    });

    it('ignore differences that are only space', () => {
        expect(normalize('\n\na  \r\nb\n\n')).toBe('a\nb');
    });
});

describe('the list of components', () => {
    it('has every model the program opens', () => {
        const source = readFileSync(new URL('../src/engine/ai/mod.rs', import.meta.url), 'utf8');
        const models = [...source.matchAll(/"([a-z0-9-]+\.onnx)"/g)].map(([, file]) => file);
        const named = COMPONENTS.flatMap(({ files }) => files);
        expect(models.length).toBe(11);
        for (const model of models) expect(named).toContain(model);
    });

    it('has every library runtime.json gets from Microsoft', () => {
        const runtime = JSON.parse(readFileSync(new URL('../runtime.json', import.meta.url), 'utf8'));
        const libraries = Object.values(runtime.onnxruntime)
            .flatMap((archives) => archives.flatMap(({ files }) => Object.keys(files)))
            .filter((path) => /\.(dll|dylib)$/.test(path))
            .map((path) => path.split('/').pop());
        const named = COMPONENTS.flatMap(({ files }) => files);
        expect(libraries).toContain('DirectML.dll');
        for (const library of libraries) expect(named).toContain(library);
    });

    it('names only texts that have a file', () => {
        for (const { texts } of COMPONENTS) for (const name of texts) expect(TEXTS).toHaveProperty([name]);
    });
});

describe('the command', () => {
    it('reads the texts of a folder and leaves the file there', () => {
        const root = mkdtempSync(join(tmpdir(), 'notices-'));
        for (const path of Object.values(TEXTS)) {
            mkdirSync(dirname(join(root, path)), { recursive: true });
            writeFileSync(join(root, path), `the text of ${path}`);
        }
        const said = vi.spyOn(process.stdout, 'write').mockReturnValue(true);
        expect(run({ root })).toBe(0);
        expect(said).toHaveBeenCalledOnce();
        said.mockRestore();
        expect(readFileSync(join(root, 'NATIVE-NOTICES'), 'utf8')).toContain('the text of LICENSE-APACHE');
        rmSync(root, { recursive: true });
    });

    it('writes the file and says how it went', () => {
        const said = [];
        let written = '';
        const say = (text) => said.push(text);
        expect(run({ read: () => 'a licence', write: (text) => (written = text), say })).toBe(0);
        expect(written).toContain('BiRefNet');
        expect(said.pop()).toBe(`ok: NATIVE-NOTICES, ${COMPONENTS.length} components\n`);
        const missing = () => {
            throw new Error('no such file');
        };
        expect(run({ read: missing, write: () => {}, say })).toBe(1);
        expect(said.pop()).toBe('FAIL native-notices: no such file\n');
    });
});
