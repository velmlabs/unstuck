import { describe, expect, it } from 'vitest';
import http from 'node:http';
import { createRequire } from 'node:module';
import WebSocket from 'ws';
import type { DesktopBridge } from '@velmlabs/unstuck-core';
import type { DesktopError } from '@velmlabs/unstuck-protocol';
import { startLocalDesktopServer } from '../../src/desktop/server';
import { startChromium } from '../chromium';

const { chromium } = createRequire(import.meta.url)('playwright') as typeof import('playwright');

function createFakeBridge() {
  const sent: string[] = [];
  const cdpListeners = new Set<(m: string) => void>();
  const closeListeners = new Set<(error?: DesktopError, detail?: string) => void>();
  let closed = false;

  const bridge: DesktopBridge = {
    desktop: { id: 'dsk_1', name: 'Work Mac' },
    keyed: false,
    words: null,
    sendCdp(msg) {
      sent.push(msg);
    },
    onCdpMessage(h) {
      cdpListeners.add(h);
      return () => cdpListeners.delete(h);
    },
    onHumanCheck() {
      return () => {};
    },
    onClose(h) {
      closeListeners.add(h);
      return () => closeListeners.delete(h);
    },
    async close() {
      if (closed) return;
      closed = true;
      for (const h of closeListeners) h(undefined);
    },
  };

  return {
    bridge,
    sent,
    emitCdp(msg: string) {
      for (const h of cdpListeners) h(msg);
    },
    emitRemoteClose(error: DesktopError, detail?: string) {
      closed = true;
      for (const h of closeListeners) h(error, detail);
    },
  };
}

const origin = (server: { wsEndpoint: string }) => server.wsEndpoint.replace(/^ws:/, 'http:').replace(/\/devtools\/browser\/.*$/, '');
const portOf = (server: { wsEndpoint: string }) => new URL(server.wsEndpoint).port;

/** Raw HTTP/1.1 request with exact headers (fetch() won't let a test set Host or forge Origin). */
function rawRequest(port: string, pathname: string, headers: Record<string, string>): Promise<{ status: number; body: string }> {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port: Number(port), path: pathname, headers, setHost: false });
    req.on('response', (res) => {
      let body = '';
      res.on('data', (d) => (body += d));
      res.on('end', () => resolve({ status: res.statusCode!, body }));
    });
    // A refused upgrade comes back as a plain response; an accepted one would be 'upgrade'.
    req.on('upgrade', (res, socket) => {
      socket.destroy();
      resolve({ status: res.statusCode!, body: '' });
    });
    req.on('error', reject);
    req.end();
  });
}

const upgradeHeaders = { Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': '13', 'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==' };

describe('startLocalDesktopServer: local hijack protection', () => {
  it('does not reveal the secret path at /json/version or /json/list (any local process could read it)', async () => {
    const server = await startLocalDesktopServer(createFakeBridge().bridge);
    try {
      for (const p of ['/json/version', '/json/version/', '/json/list', '/json', `${new URL(server.wsEndpoint).pathname}x/json/version`]) {
        const res = await fetch(`${origin(server)}${p}`);
        expect(res.status, p).toBe(404);
        expect(await res.text(), p).not.toContain(new URL(server.wsEndpoint).pathname);
      }
    } finally {
      await server.close();
    }
  });

  it('refuses HTTP requests whose Host is not 127.0.0.1:<port> or localhost:<port> (DNS rebinding)', async () => {
    const server = await startLocalDesktopServer(createFakeBridge().bridge);
    const port = portOf(server);
    const versionPath = `${new URL(server.wsEndpoint).pathname}/json/version`;
    try {
      for (const host of [`evil.example:${port}`, `127.0.0.1.evil.example:${port}`, '127.0.0.1', `127.0.0.1:${Number(port) + 1}`, `[::1]:${port}`]) {
        const res = await rawRequest(port, versionPath, { Host: host });
        expect(res.status, host).toBe(403);
        expect(res.body, host).not.toContain('devtools');
      }
      // No Host at all: Node refuses it (400) before the handler runs.
      expect((await rawRequest(port, versionPath, {})).status).toBe(400);
      for (const host of [`127.0.0.1:${port}`, `localhost:${port}`, `LOCALHOST:${port}`]) {
        expect((await rawRequest(port, versionPath, { Host: host })).status, host).toBe(200);
      }
    } finally {
      await server.close();
    }
  });

  it('refuses WebSocket upgrades with a foreign Host (DNS rebinding)', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    const port = portOf(server);
    try {
      const res = await rawRequest(port, new URL(server.wsEndpoint).pathname, { ...upgradeHeaders, Host: `attacker.example:${port}` });
      expect(res.status).toBe(403);
      // The rejected attempt did not take the single tool slot: a real client still connects.
      const ws = new WebSocket(server.wsEndpoint.replace('127.0.0.1', 'localhost'));
      await new Promise<void>((res2, rej) => {
        ws.once('open', res2);
        ws.once('error', rej);
      });
      ws.close();
    } finally {
      await server.close();
    }
  });

  it('refuses WebSocket upgrades that carry an Origin header (only browsers send one)', async () => {
    const server = await startLocalDesktopServer(createFakeBridge().bridge);
    try {
      for (const o of ['http://evil.example', 'null', `http://127.0.0.1:${portOf(server)}`]) {
        const err = await new Promise<Error>((res) => {
          const ws = new WebSocket(server.wsEndpoint, { origin: o });
          ws.once('error', res);
        });
        expect(err.message, o).toContain('403');
      }
    } finally {
      await server.close();
    }
  });

  it('refuses WebSocket upgrades on a wrong path even with a valid Host', async () => {
    const server = await startLocalDesktopServer(createFakeBridge().bridge);
    const port = portOf(server);
    try {
      for (const p of ['/', '/devtools/browser', '/devtools/browser/', `${new URL(server.wsEndpoint).pathname}/json/version`]) {
        expect((await rawRequest(port, p, { ...upgradeHeaders, Host: `127.0.0.1:${port}` })).status, p).toBe(404);
      }
    } finally {
      await server.close();
    }
  });

  it('a real Playwright connectOverCDP(wsEndpoint) and connectOverCDP(http form) still work', async () => {
    const chrome = await startChromium();
    const upstream = new WebSocket(chrome.wsUrl);
    await new Promise<void>((res, rej) => {
      upstream.once('open', res);
      upstream.once('error', rej);
    });
    const listeners = new Set<(m: string) => void>();
    upstream.on('message', (d) => listeners.forEach((h) => h(d.toString())));
    const bridge: DesktopBridge = {
      desktop: { id: 'dsk_real', name: 'Real' },
      keyed: false,
      words: null,
      sendCdp: (m) => upstream.send(m),
      onCdpMessage(h) {
        listeners.add(h);
        return () => listeners.delete(h);
      },
      onHumanCheck: () => () => {},
      onClose: () => () => {},
      async close() {},
    };
    const server = await startLocalDesktopServer(bridge);
    try {
      const browser = await chromium.connectOverCDP(server.wsEndpoint);
      const context = browser.contexts()[0] ?? (await browser.newContext());
      const page = await context.newPage();
      await page.setContent('<title>ok</title>');
      expect(await page.title()).toBe('ok');
      await page.close();
      await browser.close();
    } finally {
      await server.close();
      upstream.close();
      await chrome.stop();
    }
  }, 60_000);
});

describe('startLocalDesktopServer', () => {
  it('binds on 127.0.0.1 with random token path, serves /json/version under the token path only, and proxies CDP', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    try {
      expect(server.wsEndpoint).toMatch(/^ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/[A-Za-z0-9_-]{22}$/);

      // The HTTP form of wsEndpoint is the discovery base (what connectOverCDP('http://…') appends json/version/ to).
      const tokenBase = server.wsEndpoint.replace(/^ws:/, 'http:');
      for (const suffix of ['/json/version', '/json/version/']) {
        const versionRes = await fetch(`${tokenBase}${suffix}`);
        expect(versionRes.status).toBe(200);
        const version = (await versionRes.json()) as { webSocketDebuggerUrl: string };
        expect(version.webSocketDebuggerUrl).toBe(server.wsEndpoint);
      }

      const root = origin(server);
      const notFound = await fetch(`${root}/other`);
      expect(notFound.status).toBe(404);

      // CDP before any tool connects is safely dropped
      fake.emitCdp(JSON.stringify({ method: 'Target.targetCreated' }));

      const ws = new WebSocket(server.wsEndpoint);
      await new Promise<void>((res, rej) => {
        ws.once('open', res);
        ws.once('error', rej);
      });

      // Second concurrent tool connection is rejected
      const secondErr = await new Promise<Error>((res) => {
        const ws2 = new WebSocket(server.wsEndpoint);
        ws2.once('error', (e) => res(e));
      });
      expect(secondErr.message).toContain('409');

      // CDP round-trip
      const received = new Promise<string>((res) => ws.once('message', (d) => res(d.toString())));
      ws.send(JSON.stringify({ id: 1, method: 'Browser.getVersion' }));
      await new Promise((r) => setTimeout(r, 20));
      expect(fake.sent).toEqual([JSON.stringify({ id: 1, method: 'Browser.getVersion' })]);

      fake.emitCdp(JSON.stringify({ id: 1, result: { product: 'Chrome' } }));
      expect(JSON.parse(await received)).toEqual({ id: 1, result: { product: 'Chrome' } });
    } finally {
      await server.close();
    }
  });

  it('closes connected tool socket with code 1011 and reason = DesktopError when tunnel closes', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    try {
      // CDP before any tool connects is safely dropped
      fake.emitCdp(JSON.stringify({ method: 'Target.targetCreated' }));

      const ws = new WebSocket(server.wsEndpoint);
      await new Promise<void>((res, rej) => {
        ws.once('open', res);
        ws.once('error', rej);
      });

      const closed = new Promise<{ code: number; reason: string }>((res) => {
        ws.once('close', (code, reason) => res({ code, reason: reason.toString() }));
      });

      fake.emitRemoteClose('desktop_offline');
      expect(await closed).toEqual({ code: 1011, reason: 'desktop_offline' });
    } finally {
      await server.close();
    }
  });

  it('rejects unknown WebSocket paths with 404', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    try {
      const badUrl = server.wsEndpoint.replace(/\/devtools\/browser\/.*$/, '/devtools/browser/wrong');
      const err = await new Promise<Error>((res) => {
        const ws = new WebSocket(badUrl);
        ws.once('error', res);
      });
      expect(err.message).toContain('404');
    } finally {
      await server.close();
    }
  });

  it('closes immediately with 1011 if tunnel already closed before tool connects, and handles local bridge close', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    try {
      fake.emitRemoteClose('desktop_stopped');
      // CDP before any tool connects is safely dropped
      fake.emitCdp(JSON.stringify({ method: 'Target.targetCreated' }));

      const ws = new WebSocket(server.wsEndpoint);
      const closed = await new Promise<{ code: number; reason: string }>((res) => {
        ws.once('close', (code, reason) => res({ code, reason: reason.toString() }));
      });
      expect(closed).toEqual({ code: 1011, reason: 'desktop_stopped' });
    } finally {
      await server.close();
      await server.close(); // idempotent
    }

    const fake2 = createFakeBridge();
    const server2 = await startLocalDesktopServer(fake2.bridge);
    try {
      const ws = new WebSocket(server2.wsEndpoint);
      await new Promise<void>((res, rej) => {
        ws.once('open', res);
        ws.once('error', rej);
      });
      const closed = new Promise<{ code: number; reason: string }>((res) => {
        ws.once('close', (code, reason) => res({ code, reason: reason.toString() }));
      });
      await fake2.bridge.close();
      expect(await closed).toEqual({ code: 1000, reason: 'closed' });
    } finally {
      await server2.close();
    }
  });

  it('handles abrupt tool socket errors (e.g. ECONNRESET) without uncaught exceptions and accepts a new tool', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    try {
      const ws1 = new WebSocket(server.wsEndpoint);
      await new Promise<void>((res, rej) => {
        ws1.once('open', res);
        ws1.once('error', rej);
      });

      // Abruptly destroy the underlying TCP socket (triggers server-side socket reset/error/close)
      const rawSocket = (ws1 as unknown as { _socket?: { resetAndDestroy?: () => void; destroy: () => void } })._socket;
      if (rawSocket?.resetAndDestroy) rawSocket.resetAndDestroy();
      else rawSocket?.destroy();

      await new Promise((r) => setTimeout(r, 30));

      // Server stays alive and accepts a new tool connection cleanly
      const ws2 = new WebSocket(server.wsEndpoint);
      await new Promise<void>((res, rej) => {
        ws2.once('open', res);
        ws2.once('error', rej);
      });
      const reply = new Promise<string>((res) => ws2.once('message', (d) => res(d.toString())));
      fake.emitCdp(JSON.stringify({ id: 2, result: { ok: true } }));
      expect(JSON.parse(await reply)).toEqual({ id: 2, result: { ok: true } });
      ws2.close();
    } finally {
      await server.close();
    }
  });
});
