import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  DESKTOP_PLATFORMS,
  DESKTOP_UPDATER_ENDPOINT,
  buildLatestJson,
  buildUpdaterConfig,
  writeUpdaterConfig,
  buildSha256Sums,
  discoverArtifacts,
  normalizeVersion,
  parseCliArgs,
  writeDesktopReleaseManifests,
} from './desktop-manifest.mjs';
import { selectPlatforms } from './build-engines.mjs';

const { describe, it, afterAll } = process.env.VITEST
  ? await import('vitest')
  : await import('node:test').then((m) => ({
      describe: m.describe,
      it: m.it,
      afterAll: m.after,
    }));

const madeDirs = [];
const tmpDir = (prefix = 'desktop-manifest-') => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  madeDirs.push(dir);
  return dir;
};
afterAll(() => {
  for (const dir of madeDirs) {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

const repoRoot = path.join(path.dirname(new URL(import.meta.url).pathname), '../..');

const sha256Of = (content) => crypto.createHash('sha256').update(content).digest('hex');

describe('normalizeVersion', () => {
  it('strips desktop-v and v prefixes', () => {
    assert.equal(normalizeVersion('desktop-v0.1.0'), '0.1.0');
    assert.equal(normalizeVersion('v0.1.0'), '0.1.0');
    assert.equal(normalizeVersion('0.1.0'), '0.1.0');
    assert.equal(normalizeVersion('desktop-v1.2.3-rc.1'), '1.2.3-rc.1');
  });

  it('rejects empty or invalid version strings', () => {
    assert.throws(() => normalizeVersion(''), /invalid version/i);
    assert.throws(() => normalizeVersion(null), /invalid version/i);
    assert.throws(() => normalizeVersion('desktop-v'), /invalid version/i);
    assert.throws(() => normalizeVersion('not-a-version'), /invalid version/i);
  });
});

describe('buildLatestJson', () => {
  it('emits the Tauri updater latest.json shape for all three desktop targets', () => {
    const manifest = buildLatestJson({
      version: 'desktop-v0.1.0',
      notes: 'Initial unsigned desktop release.\n',
      pubDate: '2026-12-07T00:00:00Z',
      baseUrl: 'https://github.com/velmlabs/unstuck/releases/download/desktop-v0.1.0/',
      platforms: {
        'darwin-aarch64': {
          file: '/tmp/Unstuck_0.1.0_aarch64.app.tar.gz',
          signature: 'SIG_ARM64\n',
        },
        'darwin-x86_64': {
          file: '/tmp/Unstuck_0.1.0_x64.app.tar.gz',
          signature: 'SIG_X64',
        },
        'windows-x86_64': {
          file: '/tmp/Unstuck_0.1.0_x64-setup.exe',
          signature: 'SIG_WIN64',
        },
      },
    });

    assert.deepEqual(manifest, {
      version: '0.1.0',
      notes: 'Initial unsigned desktop release.',
      pub_date: '2026-12-07T00:00:00Z',
      platforms: {
        'darwin-aarch64': {
          signature: 'SIG_ARM64',
          url: 'https://github.com/velmlabs/unstuck/releases/download/desktop-v0.1.0/Unstuck_0.1.0_aarch64.app.tar.gz',
        },
        'darwin-x86_64': {
          signature: 'SIG_X64',
          url: 'https://github.com/velmlabs/unstuck/releases/download/desktop-v0.1.0/Unstuck_0.1.0_x64.app.tar.gz',
        },
        'windows-x86_64': {
          signature: 'SIG_WIN64',
          url: 'https://github.com/velmlabs/unstuck/releases/download/desktop-v0.1.0/Unstuck_0.1.0_x64-setup.exe',
        },
      },
    });
    assert.deepEqual(Object.keys(manifest.platforms), DESKTOP_PLATFORMS);
  });

  it('supports explicit url overrides and rejects unknown platforms or missing signatures', () => {
    const manifest = buildLatestJson({
      version: '0.2.0',
      notes: 'Patch',
      pubDate: '2026-12-08T12:00:00Z',
      platforms: {
        'darwin-aarch64': {
          url: 'https://example.com/custom.app.tar.gz',
          signature: 'SIG_CUSTOM',
        },
      },
    });
    assert.equal(manifest.platforms['darwin-aarch64'].url, 'https://example.com/custom.app.tar.gz');

    assert.throws(
      () =>
        buildLatestJson({
          version: '0.2.0',
          notes: 'Bad',
          pubDate: '2026-12-08T12:00:00Z',
          baseUrl: 'https://example.com',
          platforms: { 'linux-x86_64': { file: 'a.AppImage', signature: 'SIG' } },
        }),
      /unsupported desktop platform/i,
    );

    assert.throws(
      () =>
        buildLatestJson({
          version: '0.2.0',
          notes: 'Bad',
          pubDate: '2026-12-08T12:00:00Z',
          baseUrl: 'https://example.com',
          platforms: { 'darwin-aarch64': { file: 'a.app.tar.gz', signature: '   ' } },
        }),
      /missing signature/i,
    );

    assert.throws(
      () =>
        buildLatestJson({
          version: '0.2.0',
          notes: 'Bad',
          pubDate: '2026-12-08T12:00:00Z',
          baseUrl: 'https://example.com',
          platforms: {},
        }),
      /at least one platform/i,
    );
  });

  it('rejects duplicate basenames and duplicate URLs across platforms', () => {
    assert.throws(
      () =>
        buildLatestJson({
          version: '0.2.0',
          pubDate: '2026-12-08T12:00:00Z',
          baseUrl: 'https://example.com',
          platforms: {
            'darwin-aarch64': { file: '/tmp/arm64/Unstuck.app.tar.gz', signature: 'SIG_ARM' },
            'darwin-x86_64': { file: '/tmp/x64/Unstuck.app.tar.gz', signature: 'SIG_X64' },
          },
        }),
      /duplicate artifact basename "Unstuck\.app\.tar\.gz"/i,
    );

    assert.throws(
      () =>
        buildLatestJson({
          version: '0.2.0',
          pubDate: '2026-12-08T12:00:00Z',
          platforms: {
            'darwin-aarch64': { url: 'https://example.com/Unstuck.app.tar.gz', signature: 'SIG_ARM' },
            'darwin-x86_64': { url: 'https://example.com/Unstuck.app.tar.gz', signature: 'SIG_X64' },
          },
        }),
      /duplicate updater url/i,
    );
  });

  it('enforces all desktop platforms when requireAll is true', () => {
    const complete = buildLatestJson({
      version: '0.2.0',
      pubDate: '2026-12-08T12:00:00Z',
      baseUrl: 'https://example.com',
      requireAll: true,
      platforms: {
        'darwin-aarch64': { file: 'Unstuck_darwin-aarch64.app.tar.gz', signature: 'SIG_ARM' },
        'darwin-x86_64': { file: 'Unstuck_darwin-x86_64.app.tar.gz', signature: 'SIG_X64' },
        'windows-x86_64': { file: 'Unstuck_0.2.0_x64-setup.exe', signature: 'SIG_WIN' },
      },
    });
    assert.deepEqual(Object.keys(complete.platforms), DESKTOP_PLATFORMS);

    assert.throws(
      () =>
        buildLatestJson({
          version: '0.2.0',
          pubDate: '2026-12-08T12:00:00Z',
          baseUrl: 'https://example.com',
          requireAll: true,
          platforms: {
            'darwin-aarch64': { file: 'Unstuck_darwin-aarch64.app.tar.gz', signature: 'SIG_ARM' },
            'windows-x86_64': { file: 'Unstuck_0.2.0_x64-setup.exe', signature: 'SIG_WIN' },
          },
        }),
      /missing required desktop platform\(s\): darwin-x86_64/i,
    );
  });
});

describe('buildSha256Sums', () => {
  it('emits sorted GNU sha256sum lines for each artifact', () => {
    const dir = tmpDir();
    const dmg = path.join(dir, 'Unstuck_0.1.0_aarch64.dmg');
    const exe = path.join(dir, 'Unstuck_0.1.0_x64-setup.exe');
    const tgz = path.join(dir, 'Unstuck_0.1.0_aarch64.app.tar.gz');
    fs.writeFileSync(dmg, 'dmg-bytes');
    fs.writeFileSync(exe, 'exe-bytes');
    fs.writeFileSync(tgz, 'tgz-bytes');

    const sums = buildSha256Sums([exe, dmg, tgz]);
    assert.equal(
      sums,
      [
        `${sha256Of('tgz-bytes')}  Unstuck_0.1.0_aarch64.app.tar.gz`,
        `${sha256Of('dmg-bytes')}  Unstuck_0.1.0_aarch64.dmg`,
        `${sha256Of('exe-bytes')}  Unstuck_0.1.0_x64-setup.exe`,
      ].join('\n') + '\n',
    );
  });

  it('returns an empty string for an empty file list', () => {
    assert.equal(buildSha256Sums([]), '');
  });

  it('rejects duplicate basenames across different directories', () => {
    const root = tmpDir();
    const armDir = path.join(root, 'darwin-aarch64');
    const x64Dir = path.join(root, 'darwin-x86_64');
    fs.mkdirSync(armDir, { recursive: true });
    fs.mkdirSync(x64Dir, { recursive: true });
    const armTgz = path.join(armDir, 'Unstuck.app.tar.gz');
    const x64Tgz = path.join(x64Dir, 'Unstuck.app.tar.gz');
    fs.writeFileSync(armTgz, 'arm');
    fs.writeFileSync(x64Tgz, 'x64');

    assert.throws(
      () => buildSha256Sums([armTgz, x64Tgz]),
      /duplicate artifact basename in sha256sums: "Unstuck\.app\.tar\.gz"/i,
    );
  });
});

describe('discoverArtifacts & writeDesktopReleaseManifests', () => {
  it('discovers per-platform artifacts and writes desktop-latest.json and SHA256SUMS.txt', () => {
    const root = tmpDir();
    const artifactsDir = path.join(root, 'artifacts');
    const outDir = path.join(root, 'out');
    const notesPath = path.join(root, 'desktop-v0.1.0.md');
    fs.writeFileSync(notesPath, '## Unstuck Desktop 0.1.0\n\nUnsigned preview.\n');

    const armDir = path.join(artifactsDir, 'desktop-darwin-aarch64');
    const x64Dir = path.join(artifactsDir, 'desktop-darwin-x86_64');
    const winDir = path.join(artifactsDir, 'desktop-windows-x86_64');
    for (const d of [armDir, x64Dir, winDir]) fs.mkdirSync(d, { recursive: true });

    fs.writeFileSync(path.join(armDir, 'Unstuck_0.1.0_aarch64.dmg'), 'arm-dmg');
    fs.writeFileSync(path.join(armDir, 'Unstuck_0.1.0_aarch64.app.tar.gz'), 'arm-tgz');
    fs.writeFileSync(path.join(armDir, 'Unstuck_0.1.0_aarch64.app.tar.gz.sig'), 'ARM_SIG\n');

    fs.writeFileSync(path.join(x64Dir, 'Unstuck_0.1.0_x64.dmg'), 'x64-dmg');
    fs.writeFileSync(path.join(x64Dir, 'Unstuck_0.1.0_x64.app.tar.gz'), 'x64-tgz');
    fs.writeFileSync(path.join(x64Dir, 'Unstuck_0.1.0_x64.app.tar.gz.sig'), 'X64_SIG\n');

    fs.writeFileSync(path.join(winDir, 'Unstuck_0.1.0_x64-setup.exe'), 'win-exe');
    fs.writeFileSync(path.join(winDir, 'Unstuck_0.1.0_x64-setup.exe.sig'), 'WIN_SIG\n');

    const discovered = discoverArtifacts(artifactsDir);
    assert.deepEqual(Object.keys(discovered.platforms).sort(), [...DESKTOP_PLATFORMS].sort());
    assert.equal(discovered.checksumFiles.length, 5);

    const result = writeDesktopReleaseManifests({
      artifactsDir,
      outDir,
      tag: 'desktop-v0.1.0',
      repo: 'velmlabs/unstuck',
      notesFile: notesPath,
      pubDate: '2026-12-07T03:00:00Z',
    });

    const latest = JSON.parse(fs.readFileSync(result.latestPath, 'utf8'));
    assert.equal(latest.version, '0.1.0');
    assert.equal(latest.pub_date, '2026-12-07T03:00:00Z');
    assert.match(latest.notes, /Unsigned preview/);
    assert.equal(latest.platforms['darwin-aarch64'].signature, 'ARM_SIG');
    assert.equal(
      latest.platforms['darwin-aarch64'].url,
      'https://github.com/velmlabs/unstuck/releases/download/desktop-v0.1.0/Unstuck_0.1.0_aarch64.app.tar.gz',
    );
    assert.equal(latest.platforms['darwin-x86_64'].signature, 'X64_SIG');
    assert.equal(latest.platforms['windows-x86_64'].signature, 'WIN_SIG');

    const sums = fs.readFileSync(result.sha256sumsPath, 'utf8');
    assert.match(sums, new RegExp(`^${sha256Of('arm-dmg')}  Unstuck_0\\.1\\.0_aarch64\\.dmg$`, 'm'));
    assert.match(sums, new RegExp(`^${sha256Of('win-exe')}  Unstuck_0\\.1\\.0_x64-setup\\.exe$`, 'm'));
  });

  it('detects flat-directory artifacts by filename and ignores orphan or unknown .sig files', () => {
    const dir = tmpDir();
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_aarch64.app.tar.gz'), 'arm');
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_aarch64.app.tar.gz.sig'), 'SIG1');
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_x64.app.tar.gz'), 'x64');
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_x64.app.tar.gz.sig'), 'SIG2');
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_x64-setup.exe'), 'win');
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_x64-setup.exe.sig'), 'SIG3');
    fs.writeFileSync(path.join(dir, 'orphan.app.tar.gz.sig'), 'ORPHAN');
    fs.writeFileSync(path.join(dir, 'notes.txt'), 'hello');
    fs.writeFileSync(path.join(dir, 'notes.txt.sig'), 'UNKNOWN');
    // The engine sidecar inside a build is not a release download: SHA256SUMS lists only what the release attaches.
    fs.mkdirSync(path.join(dir, 'win32-x64'));
    fs.writeFileSync(path.join(dir, 'win32-x64', 'unstuck-engine.exe'), 'engine');

    const { platforms, checksumFiles } = discoverArtifacts(dir);
    assert.ok(!checksumFiles.some((f) => f.endsWith('unstuck-engine.exe')));
    assert.deepEqual(Object.keys(platforms).sort(), [...DESKTOP_PLATFORMS].sort());
    assert.equal(checksumFiles.length, 3);

    const outDir = tmpDir();
    const res = writeDesktopReleaseManifests({
      artifactsDir: dir,
      outDir,
      tag: 'desktop-v0.1.0',
    });
    assert.equal(res.latest.notes, '');
    const resWithNotes = writeDesktopReleaseManifests({
      artifactsDir: dir,
      outDir,
      tag: 'desktop-v0.1.0',
      notes: 'Inline notes',
      requireAll: true,
    });
    assert.equal(resWithNotes.latest.notes, 'Inline notes');
  });

  it('throws when requireAll is true and a platform omits its .sig file', () => {
    const root = tmpDir();
    const artifactsDir = path.join(root, 'artifacts');
    const outDir = path.join(root, 'out');
    const armDir = path.join(artifactsDir, 'desktop-darwin-aarch64');
    const x64Dir = path.join(artifactsDir, 'desktop-darwin-x86_64');
    const winDir = path.join(artifactsDir, 'desktop-windows-x86_64');
    for (const d of [armDir, x64Dir, winDir]) fs.mkdirSync(d, { recursive: true });

    fs.writeFileSync(path.join(armDir, 'Unstuck_darwin-aarch64.app.tar.gz'), 'arm-tgz');
    fs.writeFileSync(path.join(armDir, 'Unstuck_darwin-aarch64.app.tar.gz.sig'), 'ARM_SIG\n');
    fs.writeFileSync(path.join(x64Dir, 'Unstuck_darwin-x86_64.app.tar.gz'), 'x64-tgz');
    // intentionally omit .sig for darwin-x86_64
    fs.writeFileSync(path.join(winDir, 'Unstuck_0.1.0_x64-setup.exe'), 'win-exe');
    fs.writeFileSync(path.join(winDir, 'Unstuck_0.1.0_x64-setup.exe.sig'), 'WIN_SIG\n');

    assert.throws(
      () =>
        writeDesktopReleaseManifests({
          artifactsDir,
          outDir,
          tag: 'desktop-v0.1.0',
          requireAll: true,
        }),
      /missing required desktop platform\(s\): darwin-x86_64/i,
    );
  });
});

describe('parseCliArgs', () => {
  it('parses all supported flags', () => {
    assert.deepEqual(
      parseCliArgs([
        '--artifacts',
        'in',
        '--out',
        'out',
        '--tag',
        'desktop-v0.1.0',
        '--repo',
        'velmlabs/unstuck',
        '--notes-file',
        'notes.md',
        '--pub-date',
        '2026-12-07T00:00:00Z',
        '--require-all',
      ]),
      {
        artifactsDir: 'in',
        outDir: 'out',
        tag: 'desktop-v0.1.0',
        repo: 'velmlabs/unstuck',
        notesFile: 'notes.md',
        pubDate: '2026-12-07T00:00:00Z',
        requireAll: true,
      },
    );
  });

  it('rejects unknown flags and missing required flags', () => {
    assert.throws(() => parseCliArgs(['--bogus', '1']), /unknown argument/i);
    assert.throws(() => parseCliArgs(['--artifacts', 'in']), /usage:/i);
  });
});

describe('selectPlatforms', () => {
  it('filters to a single platform with --only or returns all platforms', () => {
    assert.equal(selectPlatforms('darwin-arm64').map((p) => p.id).join(','), 'darwin-arm64');
    assert.ok(selectPlatforms().length >= 5);
    assert.throws(() => selectPlatforms('nonexistent-arch'), /unknown platform/i);
  });
});

describe('updater configuration', () => {
  const PUBKEY = Buffer.from('untrusted comment: minisign public key ABCDEF\nRWQ' + 'A'.repeat(53)).toString('base64');

  it('builds a Tauri config overlay that enables the updater', () => {
    assert.deepEqual(buildUpdaterConfig(`  ${PUBKEY}\n`), {
      bundle: { createUpdaterArtifacts: true },
      plugins: { updater: { pubkey: PUBKEY, endpoints: [DESKTOP_UPDATER_ENDPOINT] } },
    });
    assert.match(DESKTOP_UPDATER_ENDPOINT, /^https:\/\/github\.com\/velmlabs\/unstuck\/releases\/download\/desktop-latest\//);
  });

  it('refuses a missing, short or placeholder key', () => {
    for (const bad of [undefined, '', 'abc', 'REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY', `${PUBKEY}!`]) {
      assert.throws(() => buildUpdaterConfig(bad), /TAURI_UPDATER_PUBKEY/);
    }
  });

  it('writes the overlay from the environment', () => {
    const out = path.join(tmpDir(), 'updater.json');
    writeUpdaterConfig(['--out', out], { TAURI_UPDATER_PUBKEY: PUBKEY });
    assert.equal(JSON.parse(fs.readFileSync(out, 'utf8')).plugins.updater.pubkey, PUBKEY);
    assert.throws(() => writeUpdaterConfig([], { TAURI_UPDATER_PUBKEY: PUBKEY }), /Usage/);
    assert.throws(() => writeUpdaterConfig(['--out', out], {}), /TAURI_UPDATER_PUBKEY/);
  });

  it('ships tauri.conf.json without an updater key, so builds without one have the updater off', () => {
    const raw = fs.readFileSync(path.join(repoRoot, 'apps/desktop/src-tauri/tauri.conf.json'), 'utf8');
    const conf = JSON.parse(raw);
    assert.doesNotMatch(raw, /REPLACE_WITH/);
    assert.equal(conf.plugins?.updater, undefined);
    assert.equal(conf.bundle.createUpdaterArtifacts, false);
  });

  it('writes only SHA256SUMS.txt when no updater signatures were built', () => {
    const dir = tmpDir();
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_aarch64.dmg'), 'arm');
    fs.writeFileSync(path.join(dir, 'Unstuck_0.1.0_x64-setup.exe'), 'win');
    const outDir = tmpDir();
    const res = writeDesktopReleaseManifests({ artifactsDir: dir, outDir, tag: 'desktop-v0.1.0' });
    assert.equal(res.latest, null);
    assert.equal(res.latestPath, null);
    assert.equal(fs.existsSync(path.join(outDir, 'desktop-latest.json')), false);
    assert.equal(res.sha256sums.split('\n').filter(Boolean).length, 2);

    // --require-all still demands every signed platform
    assert.throws(() => writeDesktopReleaseManifests({ artifactsDir: dir, outDir, tag: 'desktop-v0.1.0', requireAll: true }), /least one platform/);
    // and an empty artifacts directory is an error
    assert.throws(() => writeDesktopReleaseManifests({ artifactsDir: tmpDir(), outDir, tag: 'desktop-v0.1.0' }), /No installers/);
  });
});
