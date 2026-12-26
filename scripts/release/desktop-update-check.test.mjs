import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { appDataDir, buildOldVersionConfig, checkUpdate, parseArgs, serveUpdate } from './desktop-update-check.mjs';
import { listProcesses } from './desktop-smoke.mjs';

const KEY = 'dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDEyMw==';
let dir;
const file = (name, text, mode = 0o755) => {
  const p = path.join(dir, name);
  fs.writeFileSync(p, text);
  fs.chmodSync(p, mode);
  return p;
};

beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'update-check-'));
});
afterEach(() => fs.rmSync(dir, { recursive: true, force: true }));

describe('desktop update check', () => {
  it('builds the old version with the real key and a local feed', () => {
    const config = buildOldVersionConfig(KEY, 1234);
    expect(config.version).toBe('0.0.1');
    expect(config.bundle.createUpdaterArtifacts).toBe(false);
    expect(config.plugins.updater).toEqual({
      pubkey: KEY,
      endpoints: ['http://127.0.0.1:1234/desktop-latest.json'],
      dangerousInsecureTransportProtocol: true,
    });
  });

  it('serves the manifest and the update', async () => {
    const bundle = file('b.tar.gz', 'bytes');
    file('b.tar.gz.sig', 'sig\n');
    const server = await serveUpdate({ bundle, platform: 'darwin-aarch64', version: '0.2.0', port: 0 });
    const base = `http://127.0.0.1:${server.address().port}`;
    try {
      const manifest = await (await fetch(`${base}/desktop-latest.json`)).json();
      expect(manifest.version).toBe('0.2.0');
      expect(manifest.platforms['darwin-aarch64']).toEqual({ signature: 'sig', url: `${base}/bundle` });
      expect(await (await fetch(`${base}/bundle`)).text()).toBe('bytes');
      expect((await fetch(`${base}/other`)).status).toBe(404);
    } finally {
      server.close();
    }
  });

  it("knows the app's data folder", () => {
    expect(appDataDir('win32', { APPDATA: '/Roaming' })).toBe('/Roaming/sh.unstuck.desktop');
    expect(appDataDir('darwin', {}, '/me')).toBe('/me/Library/Application Support/sh.unstuck.desktop');
  });

  it('names missing arguments', () => {
    expect(parseArgs(['--app', 'a', '--out', 'b'], ['app'])).toEqual({ app: 'a', out: 'b' });
    expect(() => parseArgs(['--app', 'a'], ['app', 'bundle'])).toThrow('missing --bundle');
  });

  // Shell scripts stand in for the app; the engine is a real process with the real engine's command line.
  describe.skipIf(process.platform === 'win32')('run', () => {
    const fast = { port: 0, timeoutMs: 2500, steadyMs: 300, pollMs: 100 };
    const run = (f, more) => checkUpdate(f, { ...fast, processes, dataDir: path.join(dir, 'data'), ...more });
    const PROGRAMS = ['plan6', 'plan6-desktop'];
    // Only this test's own processes, so tests running at the same time don't see each other's engines.
    const processes = () => listProcesses().filter((p) => p.command.includes(dir));
    function files(oldApp, newApp) {
      file('unstuck-engine', '#!/bin/sh\nsleep 30\n');
      fs.mkdirSync(path.join(dir, 'new'), { recursive: true });
      const expected = file('new/unstuck-desktop', newApp);
      for (const p of PROGRAMS) for (const to of [p, `new/${p}`]) file(to, `#!/bin/sh\n${p === 'plan6' ? '' : 'exec '}sleep 30\n`);
      const app = file('unstuck-desktop', oldApp);
      const bundle = file('bundle', 'x');
      file('bundle.sig', 'sig');
      return { app, expected, bundle, platform: 'darwin-aarch64', version: '0.2.0' };
    }
    const running = () => `#!/bin/sh\n"${dir}/unstuck-engine" desktop-host &\nwait\n`;
    const replace = (names) => names.map((n) => `cp "${dir}/new/${n}" "${dir}/next"; mv "${dir}/next" "${dir}/${n}"`).join('\n');
    const swap = () => replace([...PROGRAMS, 'unstuck-desktop']);
    /** An old version whose computer-use engine runs until it updates. */
    const old = (update) => `#!/bin/sh\n# old\ngrep -q '"enabled":true' "${dir}/data/computer-use.json" || exit 9\n"${dir}/plan6" --config x.toml host &\nsleep 0.8; kill $!\n${update}\n"${dir}/unstuck-desktop" >/dev/null 2>&1 &\n`;

    it('passes when the old version is replaced and reopens with an engine', async () => {
      expect(await run(files(old(swap()), running()))).toBeGreaterThan(0);
      await expect.poll(processes).toEqual([]);
      expect(fs.readdirSync(path.join(dir, 'data'))).toEqual([]);
    });

    it('sees on Windows that both programs were replaced', async () => {
      const windows = (update) => ({ ...files(old(update), running()), platform: 'windows-x86_64' });
      expect(await run(windows(swap()))).toBeGreaterThan(0);
      fs.rmSync(path.join(dir, 'new'), { recursive: true });
      await expect(run(windows(replace(['plan6', 'unstuck-desktop'])))).rejects.toThrow(/left an old plan6-desktop/);
    });

    it('fails when the computer-use engine did not run before the update', async () => {
      const f = files(old(swap()).replace('host &', 'other &'), running());
      await expect(run(f)).rejects.toThrow(/computer-use engine was not running/);
    });

    it("never touches a person's own settings", async () => {
      const f = files(old(swap()), running());
      fs.mkdirSync(path.join(dir, 'data'));
      const own = file('data/computer-use.json', '{}');
      await expect(run(f)).rejects.toThrow(/EEXIST/);
      expect(fs.readFileSync(own, 'utf8')).toBe('{}');
    });

    it.each([
      ['never closed', () => `#!/bin/sh\necho no update found\nexec sleep 30\n`, /never closed[\s\S]*no update found/],
      ['not installed', () => '#!/bin/sh\nexit 0\n', /was not installed/],
      ['does not open', () => `#!/bin/sh\n# old\n${swap()}\n`, /did not open/],
    ])('fails when %s', async (_, oldApp, message) => {
      await expect(run(files(oldApp(), running()))).rejects.toThrow(message);
    });

    it('fails when there is nothing to update or the app cannot start', async () => {
      await expect(run(files(running(), running()))).rejects.toThrow('already the new version');
      const f = files('old', running());
      fs.chmodSync(f.app, 0o644);
      await expect(run(f)).rejects.toThrow(/EACCES/);
    });
  });
});
