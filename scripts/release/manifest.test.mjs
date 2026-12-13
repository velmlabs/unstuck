import { describe, it, expect, afterAll } from 'vitest';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { VIEWER_BASE, npmState, pypiState, sha1, sha256, verifyManifest, viewerHosted, writeManifest } from './manifest.mjs';
const madeDirs = [];
/** A temporary folder this test file removes when it finishes (engine builds here are ~100 MB each). */
const tmpDir = (prefix) => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  madeDirs.push(d);
  return d;
};
afterAll(() => madeDirs.forEach((d) => fs.rmSync(d, { recursive: true, force: true })));


const tmp = () => tmpDir('manifest-');
const json = (status, body) => async () => ({ status, ok: status < 300, json: async () => body });

describe('hashes', () => {
  it('sha1 and sha256 of a file, hex', () => {
    const f = path.join(tmp(), 'a');
    fs.writeFileSync(f, 'hello');
    expect(sha1(f)).toBe(crypto.createHash('sha1').update('hello').digest('hex'));
    expect(sha256(f)).toBe(crypto.createHash('sha256').update('hello').digest('hex'));
  });
});

describe('the dry-run record', () => {
  const setup = () => {
    const out = tmp();
    fs.mkdirSync(path.join(out, 'npm'));
    fs.writeFileSync(path.join(out, 'npm/a.tgz'), 'a');
    fs.writeFileSync(path.join(out, 'b.whl'), 'b');
    writeManifest(out, ['npm/a.tgz', 'b.whl'], 'c0ffee');
    return out;
  };
  it('records the commit and each file hash, and verifies against them', () => {
    const out = setup();
    const rec = JSON.parse(fs.readFileSync(path.join(out, 'dry-run-passed.json'), 'utf8'));
    expect(rec.commit).toBe('c0ffee');
    expect(rec.files['b.whl']).toBe(sha256(path.join(out, 'b.whl')));
    expect(verifyManifest(out, 'c0ffee')).toEqual(['npm/a.tgz', 'b.whl']);
  });
  it('refuses with no dry run, another commit, a changed or a missing file', () => {
    expect(() => verifyManifest(tmp(), 'c0ffee')).toThrow(/run pnpm release first/);
    const out = setup();
    expect(() => verifyManifest(out, 'beef')).toThrow(/dry run passed for c0ffee, but HEAD is beef/);
    fs.writeFileSync(path.join(out, 'b.whl'), 'changed');
    expect(() => verifyManifest(out, 'c0ffee')).toThrow(/b.whl changed since the dry run/);
    fs.rmSync(path.join(out, 'npm/a.tgz'));
    expect(() => verifyManifest(out, 'c0ffee')).toThrow(/npm\/a.tgz is missing/);
  });
});

describe('npm registry state', () => {
  it('free when the package or version does not exist', async () => {
    expect(await npmState('@velmlabs/unstuck', '0.1.7', 'x', json(404, {}))).toBe('free');
    expect(await npmState('@velmlabs/unstuck', '0.1.7', 'x', json(200, { versions: { '0.0.1': {} }, time: {} }))).toBe('free');
  });
  it('same or different by the tarball sha1', async () => {
    const body = { versions: { '0.1.7': { dist: { shasum: 'abc' } } }, time: { '0.1.7': 't' } };
    expect(await npmState('@velmlabs/unstuck', '0.1.7', 'abc', json(200, body))).toBe('same');
    expect(await npmState('@velmlabs/unstuck', '0.1.7', 'def', json(200, body))).toBe('different');
  });
  it('a version published then unpublished can never be reused', async () => {
    expect(await npmState('@velmlabs/unstuck', '0.1.7', 'abc', json(200, { versions: {}, time: { '0.1.7': 't' } }))).toBe('different');
  });
  it('asks for the scoped name escaped, and fails loudly on a registry error', async () => {
    let url;
    await npmState('@velmlabs/unstuck-core', '0.1.7', 'x', async (u) => ((url = u), { status: 404, ok: false }));
    expect(url).toBe('https://registry.npmjs.org/@velmlabs%2funstuck-core');
    await expect(npmState('@velmlabs/unstuck', '0.1.7', 'x', json(500, {}))).rejects.toThrow(/npm registry answered 500/);
  });
});

describe('PyPI state', () => {
  const release = { urls: [{ filename: 'u.whl', digests: { sha256: 'abc' } }] };
  it('free when the project, the release or that file is not there', async () => {
    expect(await pypiState('unstuck', '0.1.7', 'u.whl', 'abc', json(404, {}))).toBe('free');
    expect(await pypiState('unstuck', '0.1.7', 'v.whl', 'abc', json(200, release))).toBe('free');
  });
  it('same or different by the file sha256', async () => {
    expect(await pypiState('unstuck', '0.1.7', 'u.whl', 'abc', json(200, release))).toBe('same');
    expect(await pypiState('unstuck', '0.1.7', 'u.whl', 'def', json(200, release))).toBe('different');
  });
  it('asks for that release, and fails loudly on an error', async () => {
    let url;
    await pypiState('unstuck', '0.1.7', 'u.whl', 'abc', async (u) => ((url = u), { status: 404, ok: false }));
    expect(url).toBe('https://pypi.org/pypi/unstuck/0.1.7/json');
    await expect(pypiState('unstuck', '0.1.7', 'u.whl', 'abc', json(503, {}))).rejects.toThrow(/PyPI answered 503/);
  });
});

describe('hosted viewer (links from this version open view.unstuck.sh/v/<version>/)', () => {
  it('asks view.unstuck.sh for that version\'s SHA256SUMS.json', async () => {
    let url;
    await viewerHosted('0.6.0', async (u) => ((url = u), { status: 200, ok: true, json: async () => ({}) }));
    expect(url).toBe('https://view.unstuck.sh/v/0.6.0/SHA256SUMS.json');
  });

  it('is hosted only when that file answers 200 with JSON', async () => {
    expect(await viewerHosted('0.6.0', json(200, { 'index.html': 'x' }))).toBe(true);
    expect(await viewerHosted('0.6.0', json(404, {}))).toBe(false);
    expect(await viewerHosted('0.6.0', async () => ({ status: 200, ok: true, json: async () => { throw new Error('not json'); } }))).toBe(false);
  });

  it('uses the same viewer origin the SDKs link to', () => {
    const transport = fs.readFileSync(path.join(import.meta.dirname, '../../core/src/cloud/transport.ts'), 'utf8');
    expect(transport).toContain(`export const CLOUD_VIEWER_URL = '${VIEWER_BASE}';`);
  });

  it('publish.mjs checks it before uploading anything', () => {
    const src = fs.readFileSync(path.join(import.meta.dirname, '../publish.mjs'), 'utf8');
    const check = src.indexOf('viewerHosted(VERSION)');
    expect(check).toBeGreaterThan(-1);
    expect(check).toBeLessThan(src.indexOf("console.log('\\n▸ PyPI')"));
  });
});
