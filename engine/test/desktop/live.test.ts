// Real-Chrome regression tests for the Unstuck Desktop CDP proxy: the review's live findings (local files, raw Target
// channels, localhost and the home network, downloads) and session cleanup, run through createDesktopProxy on a
// Chrome launched the way the desktop app launches it (launchDesktopChrome, --remote-debugging-pipe).
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { WebSocketServer } from 'ws';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { findDesktopBrowser, launchDesktopChrome, type LaunchedDesktopChrome } from '../../src/desktop/chrome';
import { createDesktopProxy, type DesktopProxy } from '../../src/desktop/proxy';

const require = createRequire(import.meta.url);
const pw = require('playwright') as typeof import('playwright');
const browserPath = findDesktopBrowser()?.path ?? pw.chromium.executablePath();

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

interface Agent {
  send(method: string, params?: object, sessionId?: string): Promise<any>;
  events: any[];
  waitEvent(pred: (m: any) => boolean, ms?: number): Promise<any>;
}

function agentFor(proxy: DesktopProxy): Agent {
  let id = 1;
  const waits = new Map<number, (m: any) => void>();
  const events: any[] = [];
  const eventWaiters = new Set<{ pred: (m: any) => boolean; resolve: (m: any) => void }>();
  proxy.onToAgent((m: any) => {
    if (typeof m.id === 'number' && waits.has(m.id)) {
      waits.get(m.id)!(m);
      waits.delete(m.id);
      return;
    }
    events.push(m);
    for (const w of [...eventWaiters]) {
      if (w.pred(m)) {
        eventWaiters.delete(w);
        w.resolve(m);
      }
    }
  });
  return {
    events,
    send: (method, params = {}, sessionId) =>
      new Promise((resolve) => {
        const i = id++;
        waits.set(i, resolve);
        void proxy.fromAgent({ id: i, method, params, ...(sessionId ? { sessionId } : {}) });
      }),
    waitEvent: (pred, ms = 10_000) => {
      const hit = events.find(pred);
      if (hit) return Promise.resolve(hit);
      return new Promise((resolve, reject) => {
        const w = { pred, resolve };
        eventWaiters.add(w);
        setTimeout(() => {
          eventWaiters.delete(w);
          reject(new Error('timed out waiting for event'));
        }, ms);
      });
    },
  };
}

async function evaluate(agent: Agent, sessionId: string, expression: string): Promise<unknown> {
  const r = await agent.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }, sessionId);
  return r.result?.result?.value;
}

async function newTab(agent: Agent, url = 'about:blank'): Promise<{ targetId: string; sessionId: string }> {
  const t = await agent.send('Target.createTarget', { url });
  const a = await agent.send('Target.attachToTarget', { targetId: t.result.targetId, flatten: true });
  return { targetId: t.result.targetId, sessionId: a.result.sessionId };
}

describe('Unstuck Desktop proxy on real Chrome', () => {
  let tmp: string;
  let downloadsDir: string;
  let chrome: LaunchedDesktopChrome;
  let server: http.Server;
  let wsServer: WebSocketServer;
  let local: string;
  let hits: string[];

  beforeAll(async () => {
    tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-desktop-live-'));
    downloadsDir = path.join(tmp, 'downloads');
    fs.mkdirSync(downloadsDir);
    hits = [];
    server = http.createServer((req, res) => {
      hits.push(req.url ?? '');
      res.setHeader('content-type', 'text/html');
      res.setHeader('access-control-allow-origin', '*');
      res.end(`LOCAL-SECRET ${req.url}`);
    });
    wsServer = new WebSocketServer({ server });
    wsServer.on('connection', (s) => s.send('LOCAL-WS'));
    await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
    local = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
    chrome = await launchDesktopChrome({ browserPath, profileDir: path.join(tmp, 'profile'), downloadsDir, headless: true });
  }, 30_000);

  afterAll(async () => {
    await chrome?.close();
    wsServer?.close();
    server?.close();
    fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  });

  async function session(allowPrivate: boolean | (() => boolean) = false) {
    const proxy = createDesktopProxy({ chrome: chrome.cdp, downloadsDir, allowPrivate });
    await proxy.prepare();
    return { proxy, agent: agentFor(proxy) };
  }

  it('refuses DOM.setFileInputFiles, file choosers and non-flat Target channels', async () => {
    const { proxy, agent } = await session();
    try {
      const { targetId, sessionId } = await newTab(agent);
      await agent.send('Page.navigate', { url: 'data:text/html,<input type=file id=f>' }, sessionId);
      // Wait for the input itself, not a fixed time: a loaded CI machine can take longer than 300 ms to load the page.
      for (let i = 0; i < 100 && !(await evaluate(agent, sessionId, '!!document.getElementById("f")')); i++) await sleep(50);
      const doc = await agent.send('DOM.getDocument', {}, sessionId);
      const q = await agent.send('DOM.querySelector', { nodeId: doc.result.root.nodeId, selector: '#f' }, sessionId);
      const set = await agent.send('DOM.setFileInputFiles', { nodeId: q.result.nodeId, files: ['/etc/passwd'] }, sessionId);
      expect(set.error?.message).toBe('not allowed by Unstuck Desktop: DOM.setFileInputFiles');
      expect(await evaluate(agent, sessionId, 'document.getElementById("f").files.length')).toBe(0);
      const chooser = await agent.send('Page.setInterceptFileChooserDialog', { enabled: true }, sessionId);
      expect(chooser.error?.message).toContain('Page.setInterceptFileChooserDialog');

      const nonFlat = await agent.send('Target.attachToTarget', { targetId, flatten: false });
      expect(nonFlat.error?.message).toBe('not allowed by Unstuck Desktop: Target.attachToTarget');
      const raw = await agent.send('Target.sendMessageToTarget', {
        sessionId,
        message: JSON.stringify({ id: 1, method: 'Page.navigate', params: { url: 'file:///etc/hostname' } }),
      });
      expect(raw.error?.message).toBe('not allowed by Unstuck Desktop: Target.sendMessageToTarget');
      expect((await agent.send('Target.attachToBrowserTarget')).error).toBeDefined();
    } finally {
      proxy.close('desktop_stopped');
    }
  }, 30_000);

  it('keeps pages off localhost: script navigation, fetch, iframes, workers, Fetch.continueRequest and loadNetworkResource', async () => {
    const { proxy, agent } = await session();
    try {
      const { sessionId } = await newTab(agent, 'data:text/html,<p>start</p>');
      await sleep(300);
      hits.length = 0;

      await evaluate(agent, sessionId, `location.href = "${local}/nav"`);
      await sleep(800);
      const after = String(await evaluate(agent, sessionId, 'location.href + " :: " + document.body.innerText'));
      expect(after).not.toContain('LOCAL-SECRET');

      await agent.send('Page.navigate', { url: 'data:text/html,<p>again</p>' }, sessionId);
      await sleep(300);
      expect(await evaluate(agent, sessionId, `fetch("${local}/fetch").then(r => r.text()).catch(e => "ERR " + e)`)).toMatch(/^ERR/);
      expect(
        await evaluate(
          agent,
          sessionId,
          `new Promise(r => { const w = new Worker(URL.createObjectURL(new Blob(['fetch("${local}/worker").then(r => r.text()).then(t => postMessage(t), e => postMessage("ERR " + e))'], {type: 'text/javascript'}))); w.onmessage = e => r(e.data); setTimeout(() => r("timeout"), 4000); })`,
        ),
      ).toMatch(/^ERR/);
      await evaluate(agent, sessionId, `document.body.innerHTML = '<iframe src="${local}/iframe"></iframe>'`);
      await sleep(800);

      const res = await agent.send('Network.loadNetworkResource', { url: `${local}/load`, options: { disableCache: true, includeCredentials: false } }, sessionId);
      expect(res.error?.message).toBe('not allowed by Unstuck Desktop: Network.loadNetworkResource');

      // The agent's own interception still works next to the guard, but may not redirect a request to localhost.
      await agent.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] }, sessionId);
      const paused = agent.waitEvent((m) => m.method === 'Fetch.requestPaused' && m.sessionId === sessionId);
      void evaluate(agent, sessionId, 'fetch("http://example.invalid/x").catch(() => 0)');
      const p = await paused;
      const redirect = await agent.send('Fetch.continueRequest', { requestId: p.params.requestId, url: `${local}/redirected` }, sessionId);
      expect(redirect.error?.message).toBe('not allowed by Unstuck Desktop: Fetch.continueRequest');
      await agent.send('Fetch.failRequest', { requestId: p.params.requestId, errorReason: 'Failed' }, sessionId);
      await agent.send('Fetch.disable', {}, sessionId);

      expect(hits).toEqual([]);
    } finally {
      proxy.close('desktop_stopped');
    }
  }, 40_000);

  it('closes a tab that opens a WebSocket to localhost', async () => {
    const { proxy, agent } = await session();
    try {
      await agent.send('Target.setDiscoverTargets', { discover: true });
      const { targetId, sessionId } = await newTab(agent, 'data:text/html,<p>ws</p>');
      await sleep(300);
      void evaluate(agent, sessionId, `new WebSocket("${local.replace('http', 'ws')}/")`);
      await agent.waitEvent((m) => m.method === 'Target.targetDestroyed' && m.params.targetId === targetId);
    } finally {
      proxy.close('desktop_stopped');
    }
  }, 30_000);

  it('applies "Allow my local network" to the running session and lets Playwright route() chain with the guard', async () => {
    let allowPrivate = true;
    const { proxy } = await session(() => allowPrivate);
    const wss = new WebSocketServer({ port: 0, host: '127.0.0.1' });
    wss.on('connection', (ws) => {
      const off = proxy.onToAgent((m) => ws.send(JSON.stringify(m)));
      ws.on('message', (d) => void proxy.fromAgent(JSON.parse(String(d))));
      ws.on('close', off);
    });
    await new Promise((r) => wss.once('listening', r));
    const browser = await pw.chromium.connectOverCDP(`ws://127.0.0.1:${(wss.address() as { port: number }).port}/`);
    try {
      const page = await browser.contexts()[0]!.newPage();
      const routed: string[] = [];
      await page.route('**/*', (route) => {
        routed.push(route.request().url());
        void route.continue();
      });
      await page.goto(`${local}/allowed`);
      expect(await page.textContent('body')).toBe('LOCAL-SECRET /allowed');
      expect(routed).toContain(`${local}/allowed`);

      allowPrivate = false;
      await expect(page.goto(`${local}/refused`)).rejects.toThrow();
      expect(await page.evaluate(`fetch("${local}/refused-fetch").then(() => "ok", () => "ERR")`)).toBe('ERR');
      expect(hits).not.toContain('/refused');
      expect(hits).not.toContain('/refused-fetch');
    } finally {
      await browser.close().catch(() => {});
      proxy.close('desktop_stopped');
      wss.close();
    }
  }, 60_000);

  it('saves downloads to the app downloads folder, also in browser contexts the agent creates', async () => {
    const { proxy, agent } = await session();
    try {
      const page = 'data:text/html,<a id=a download="NAME" href="data:text/plain,hello">x</a>';
      const { sessionId } = await newTab(agent, page.replace('NAME', 'default.txt'));
      await sleep(300);
      await evaluate(agent, sessionId, 'document.getElementById("a").click()');

      const ctx = await agent.send('Target.createBrowserContext', { disposeOnDetach: true });
      const t = await agent.send('Target.createTarget', { url: page.replace('NAME', 'context.txt'), browserContextId: ctx.result.browserContextId });
      const a = await agent.send('Target.attachToTarget', { targetId: t.result.targetId, flatten: true });
      await sleep(300);
      await evaluate(agent, a.result.sessionId, 'document.getElementById("a").click()');

      for (let i = 0; i < 100 && fs.readdirSync(downloadsDir).filter((f) => f.endsWith('.txt')).length < 2; i++) await sleep(100);
      expect(fs.readdirSync(downloadsDir).sort()).toEqual(['context.txt', 'default.txt']);
    } finally {
      proxy.close('desktop_stopped');
    }
  }, 30_000);

  it('detaches the agent on close: a request it left paused and its auto-attach do not hang the next session', async () => {
    const first = await session(true);
    // Same-origin page: Chrome's own local network access rules would refuse a data: page's fetch to 127.0.0.1.
    const { targetId, sessionId } = await newTab(first.agent, `${local}/one`);
    await sleep(500);
    await first.agent.send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
    await first.agent.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] }, sessionId);
    const paused = first.agent.waitEvent((m) => m.method === 'Fetch.requestPaused');
    void evaluate(first.agent, sessionId, `window.result = fetch("${local}/left-paused").then(r => r.text())`);
    await paused;
    first.proxy.close('desktop_stopped');

    const second = await session(true);
    try {
      const a = await second.agent.send('Target.attachToTarget', { targetId, flatten: true });
      // Chrome ends the request the first agent left paused when its session detaches, so the page does not hang.
      expect(await evaluate(second.agent, a.result.sessionId, 'window.result.then(t => t, e => "ERR " + e)')).toMatch(/^(LOCAL-SECRET|ERR)/);
      expect(await evaluate(second.agent, a.result.sessionId, `fetch("${local}/after").then(r => r.text())`)).toBe('LOCAL-SECRET /after');
      // A new tab is not left waiting for the first agent's debugger.
      const tab = await newTab(second.agent, `${local}/new-tab`);
      let text: unknown;
      for (let i = 0; i < 50 && text !== 'LOCAL-SECRET /new-tab'; i++) {
        await sleep(100);
        text = await evaluate(second.agent, tab.sessionId, 'document.body?.innerText');
      }
      expect(text).toBe('LOCAL-SECRET /new-tab');
    } finally {
      second.proxy.close('desktop_stopped');
    }
  }, 30_000);
});
