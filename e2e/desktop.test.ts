// Unstuck Desktop end to end with real Chrome and a self-hosted relay: relay-node (temp data dir) + a paired
// `unstuck-engine desktop-host` + the SDK's remoteBrowser() driven by Playwright over CDP.
import { describe, it, expect, beforeAll, afterAll } from 'vitest';
import { spawn, type ChildProcess } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';
import type { AddressInfo } from 'node:net';
import { Unstuck, type RemoteBrowser, type HumanCheckEvent } from '@velmlabs/unstuck';
import { main } from '@velmlabs/unstuck-relay';
import { chromium, chromiumNoSandbox, CHROMIUM, ENGINE } from './examples/harness';

const here = path.dirname(fileURLToPath(import.meta.url));
const AGENT_KEY = 'k1';
// relay-node's stable key id (first 16 hex of the key's SHA-256); "Always allow" is stored per key id and profile.
const KEY_ID = crypto.createHash('sha256').update(AGENT_KEY).digest('hex').slice(0, 16);
const PNG_1x1 = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==', 'base64');
const b64url = (b: Uint8Array) => Buffer.from(b).toString('base64url');
const runnable = fs.existsSync(ENGINE) && fs.existsSync(CHROMIUM);

let tmp: string;
let relay: { port: number; close(): Promise<void> };
let site: http.Server;
let siteUrl: string;
let pngHits = 0;
let solved = false;
let solvedServed = 0; // times /solved answered "1"
let host: ChildProcess;
const hostLines: Array<Record<string, unknown>> = [];
let unstuck: Unstuck;
let rb: RemoteBrowser;
let browser: any;
let page: any;
const humanChecks: HumanCheckEvent[] = [];

const sendHost = (msg: object) => host.stdin!.write(JSON.stringify(msg) + '\n');

async function until<T>(what: string, fn: () => T | undefined | Promise<T | undefined>, ms = 30_000): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    try {
      const v = await fn();
      if (v) return v;
    } catch {
      // not yet
    }
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 200));
  }
}

function startSite(): Promise<void> {
  const challenge = fs.readFileSync(path.join(here, 'fixtures/desktop-challenge.html'));
  site = http.createServer((req, res) => {
    const p = new URL(req.url ?? '/', 'http://x').pathname;
    const html = (b: string | Buffer) => void res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }).end(b);
    if (p === '/hello') return html('<!doctype html><title>Hello Desktop</title><p>hi</p>');
    if (p === '/challenge') return html(challenge);
    if (p === '/solved') {
      if (solved) solvedServed++;
      return void res.writeHead(200, { 'content-type': 'text/plain', 'cache-control': 'no-store' }).end(solved ? '1' : '0');
    }
    if (p === '/img') return html('<!doctype html><title>Img</title><img id="i" src="/a.png">');
    if (p === '/a.png') {
      pngHits++;
      return void res.writeHead(200, { 'content-type': 'image/png' }).end(PNG_1x1);
    }
    if (p === '/big') {
      // Random pixels do not compress: the PNG of this page is well over 6 MB.
      return html(`<!doctype html><title>Big</title><body style="margin:0"><canvas id="c" width="1200" height="2200"></canvas><script>
        const c = document.getElementById('c'), g = c.getContext('2d'), d = g.createImageData(1200, 2200);
        for (let i = 0; i < d.data.length; i += 65536) crypto.getRandomValues(d.data.subarray(i, i + 65536));
        for (let i = 3; i < d.data.length; i += 4) d.data[i] = 255;
        g.putImageData(d, 0, 0);</script></body>`);
    }
    res.writeHead(404).end('not found');
  });
  return new Promise((r) =>
    site.listen(0, '127.0.0.1', () => {
      siteUrl = `http://127.0.0.1:${(site.address() as AddressInfo).port}`;
      r();
    }),
  );
}

async function pairHost(relayHttp: string, code: string): Promise<{ token: string; privateKeyJwk: JsonWebKey }> {
  const kp = await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);
  const publicKey = b64url(new Uint8Array(await crypto.subtle.exportKey('raw', kp.publicKey)));
  const privateKeyJwk = await crypto.subtle.exportKey('jwk', kp.privateKey);
  const res = await fetch(`${relayHttp}/v1/desktop/pair`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ code, publicKey, name: 'e2e desktop' }),
  });
  expect(res.status).toBe(200);
  const { token } = (await res.json()) as { desktopId: string; token: string };
  return { token, privateKeyJwk };
}

describe.skipIf(!runnable)('Unstuck Desktop through a self-hosted relay (real Chrome)', () => {
  beforeAll(async () => {
    tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-desktop-e2e-'));
    const env = { UNSTUCK_DATA_DIR: path.join(tmp, 'relay-data'), UNSTUCK_AGENT_KEYS: `bot:${AGENT_KEY}` };
    const quiet = { stderr: { write: () => true }, stdout: { write: () => true } };

    const started = await main(['--port', '0', '--host', '127.0.0.1'], env, quiet);
    if (typeof started === 'number') throw new Error(`relay did not start (${started})`);
    relay = started;
    const relayHttp = `http://127.0.0.1:${relay.port}`;
    const relayWs = `ws://127.0.0.1:${relay.port}`;

    let added = '';
    const code = await main(['desktop', 'add', 'e2e desktop', '--port', String(relay.port)], env, {
      stderr: quiet.stderr,
      stdout: { write: (s: string) => ((added += s), true) },
    });
    expect(code).toBe(0);
    const pairing = /Pairing code: (\S+)/.exec(added)?.[1];
    if (!pairing) throw new Error(`no pairing code in: ${added}`);
    const { token, privateKeyJwk } = await pairHost(relayHttp, pairing);

    await startSite();

    host = spawn(ENGINE, ['desktop-host'], {
      env: { ...process.env, CHROME_PATH: chromiumNoSandbox(), UNSTUCK_DESKTOP_HEADLESS: '1' },
      stdio: ['pipe', 'pipe', 'inherit'],
    });
    readline.createInterface({ input: host.stdout! }).on('line', (l) => {
      try {
        hostLines.push(JSON.parse(l));
      } catch {
        // not protocol output
      }
    });
    sendHost({
      t: 'start',
      relayUrl: relayWs,
      desktopToken: token,
      privateKeyJwk,
      profilesDir: path.join(tmp, 'profiles'),
      downloadsDir: path.join(tmp, 'downloads'),
      allowPrivate: true, // the fixture site is on loopback
      askEveryConnect: false,
      allowedKeys: [{ keyId: KEY_ID, profileId: 'agent' }],
    });

    unstuck = new Unstuck({ relay: relayWs, agentKey: AGENT_KEY });
    rb = await until('the desktop to come online', () => unstuck.remoteBrowser(), 40_000);
    rb.on('human_check', (e) => humanChecks.push(e));
    browser = await chromium.connectOverCDP(rb.wsEndpoint);
    const ctx = browser.contexts()[0] ?? (await browser.newContext());
    page = await ctx.newPage();
  }, 120_000);

  afterAll(async () => {
    await browser?.close().catch(() => {});
    await rb?.close().catch(() => {});
    await unstuck?.close().catch(() => {});
    if (host) {
      sendHost({ t: 'quit' });
      await new Promise((r) => (host.exitCode !== null ? r(null) : (host.once('exit', r), setTimeout(r, 5_000))));
      host.kill('SIGKILL');
    }
    await relay?.close();
    site?.close();
    if (tmp) fs.rmSync(tmp, { recursive: true, force: true });
  });

  it('navigates and reads the title', async () => {
    await page.goto(`${siteUrl}/hello`);
    expect(await page.title()).toBe('Hello Desktop');
  });

  it('refuses file:// navigations', async () => {
    await expect(page.goto('file:///etc/hosts')).rejects.toThrow();
  });

  it('a human check holds the click until the person answers done', async () => {
    solved = false;
    solvedServed = 0;
    const before = humanChecks.length;
    const hb = hostLines.length;
    let released = false;
    try {
      // Navigation itself is not held; wait for the guard to flag the challenge before acting on the page.
      await page.goto(`${siteUrl}/challenge`);
      const ev = await until('the human_check event', () => humanChecks[before]);
      expect(ev.check.kind).toBe('challenge');
      await until('needs_you on the desktop', () => hostLines.slice(hb).find((l) => l.t === 'needs_you'));

      const click = page.click('#go').then(() => 'clicked');
      click.catch(() => {}); // on the failure path the queued click is failed by failHeld; do not leave it unhandled
      const early = await Promise.race([click, new Promise((r) => setTimeout(() => r('held'), 3_000))]);
      expect(early).toBe('held');

      // The person solves it: the page removes the challenge itself (it polls /solved), so no CDP command
      // is sent to the held target. Wait until the page has seen the flag, then answer done.
      solved = true;
      await until('the page to see the solved flag', () => solvedServed > 0 || undefined);
      await new Promise((r) => setTimeout(r, 500));
      released = true;
      sendHost({ t: 'needs_you_answer', outcome: 'done' });
      expect(await click).toBe('clicked');
      expect(await page.evaluate(() => (window as any).clicks)).toBe(1);
    } finally {
      if (!released) {
        // Failure path: cant_solve fails the held queue deterministically (guard.cantSolve -> failHeld), unlike
        // done, which re-checks the page and would keep the hold while the challenge is still showing.
        released = true;
        solved = true;
        sendHost({ t: 'needs_you_answer', outcome: 'cant_solve' });
      }
    }
  });

  it("the agent's own Fetch interception (page.route) chains with the engine's", async () => {
    await page.route('**/*.png', (r: any) => r.abort());
    pngHits = 0;
    await page.goto(`${siteUrl}/img`);
    await page.waitForLoadState('load');
    expect(await page.evaluate(() => (document.getElementById('i') as HTMLImageElement).naturalWidth)).toBe(0);
    expect(pngHits).toBe(0);
    await page.unroute('**/*.png');
  });

  it('delivers a 6 MB+ full-page screenshot intact', async () => {
    await page.goto(`${siteUrl}/big`);
    const png: Buffer = await page.screenshot({ fullPage: true });
    expect(png.length).toBeGreaterThan(6 * 1024 * 1024);
    expect(png.subarray(0, 8).toString('hex')).toBe('89504e470d0a1a0a');
    expect(png.subarray(png.length - 8, png.length - 4).toString('hex')).toBe('49454e44'); // IEND
    expect(png.readUInt32BE(16)).toBeGreaterThanOrEqual(1200);
    expect(png.readUInt32BE(20)).toBeGreaterThanOrEqual(2200);
  });
});
