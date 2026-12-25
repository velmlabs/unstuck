// Real Chrome: a site sees remote control only while an agent drives the browser, and tabs and sign-ins survive the
// switch between ordinary and controlled Chrome. The desktop workflow also runs it on macOS and Windows.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { expect, it, vi } from 'vitest';
import { findDesktopBrowser, launchDesktopChrome, launchOrdinaryChrome } from '../../src/desktop/chrome';

const require = createRequire(import.meta.url);
const pw = require('playwright') as typeof import('playwright');
const browserPath = findDesktopBrowser()?.path ?? pw.chromium.executablePath();
const linux = process.platform === 'linux';

it('switches ordinary -> controlled -> ordinary', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-switch-'));
  const seen: Array<{ webdriver: string | null; cookies: string | null }> = [];
  let firstVisit = true;
  let step = 0;
  const server = http.createServer((req, res) => {
    const u = new URL(req.url!, 'http://x');
    if (u.pathname === '/seen') seen.push({ webdriver: u.searchParams.get('w'), cookies: u.searchParams.get('c') });
    if (u.pathname !== '/page') return void res.end();
    if (firstVisit) res.setHeader('set-cookie', ['a=1', 'b=1; max-age=99999']);
    firstVisit = false;
    res.setHeader('content-type', 'text/html');
    res.end('<script>fetch("/seen?w=" + navigator.webdriver + "&c=" + encodeURIComponent(document.cookie), { cache: "no-store" })</script>');
  });
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
  const url = `http://127.0.0.1:${(server.address() as { port: number }).port}/page`;

  // Linux (not a supported desktop) runs headless and stops ordinary Chrome with a signal, which can lose tabs and
  // cookies: there the page is opened each time, and only the remote-control signal is checked.
  // Chrome on Windows drops the cookies that last until it closes (a) when its last window closes.
  const cookies = linux ? expect.any(String) : process.platform === 'win32' ? expect.stringContaining('b=1') : 'a=1; b=1';
  const base = { browserPath, profileDir: path.join(tmp, 'profile'), headless: linux };
  const visit = async (webdriver: string, chrome: { close(): Promise<void> }) => {
    step++;
    try {
      await vi.waitFor(() => expect(seen.length, `page opened in step ${step}`).toBeGreaterThan(0), { timeout: 30_000 });
      // Chrome writes its open tabs down every few seconds.
      await new Promise((r) => setTimeout(r, 3_000));
    } finally {
      const from = Date.now();
      await chrome.close();
      // Under the grace period: it quit by itself, so it saved its cookies.
      if (!linux) expect(Date.now() - from, `time to quit in step ${step}`).toBeLessThan(3_000);
    }
    for (const s of seen.splice(0)) expect(s, `step ${step}`).toEqual({ webdriver, cookies });
  };

  try {
    const openPage = ((cmd: string, args: string[], opts: object) =>
      spawn(cmd, cmd === browserPath ? [...args, url] : args, opts)) as typeof spawn;
    const restored = linux ? { spawn: openPage } : { restoreTabs: true };
    await visit('false', await launchOrdinaryChrome({ ...base, spawn: openPage }));
    await visit('true', await launchDesktopChrome({ ...base, ...restored, downloadsDir: tmp }));
    await visit('false', await launchOrdinaryChrome({ ...base, ...restored }));
  } finally {
    server.close();
    try {
      fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch {
      // Windows can hold files of a Chrome that just exited; the temp folder may stay.
    }
  }
}, 120_000);
