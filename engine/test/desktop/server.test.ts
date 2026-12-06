import { describe, expect, it } from 'vitest';
import WebSocket from 'ws';
import type { DesktopBridge } from '@velmlabs/unstuck-core';
import type { DesktopError } from '@velmlabs/unstuck-protocol';
import { startLocalDesktopServer } from '../../src/desktop/server';

function createFakeBridge() {
  const sent: string[] = [];
  const cdpListeners = new Set<(m: string) => void>();
  const closeListeners = new Set<(error?: DesktopError, detail?: string) => void>();
  let closed = false;

  const bridge: DesktopBridge = {
    desktop: { id: 'dsk_1', name: 'Work Mac' },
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

describe('startLocalDesktopServer', () => {
  it('binds on 127.0.0.1 with random token path, serves /json/version, and proxies CDP', async () => {
    const fake = createFakeBridge();
    const server = await startLocalDesktopServer(fake.bridge);
    try {
      expect(server.wsEndpoint).toMatch(/^ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/[A-Za-z0-9_-]{22}$/);

      const httpBase = server.wsEndpoint.replace(/^ws:/, 'http:').replace(/\/devtools\/browser\/.*$/, '');
      const versionRes = await fetch(`${httpBase}/json/version`);
      expect(versionRes.status).toBe(200);
      const version = (await versionRes.json()) as { webSocketDebuggerUrl: string };
      expect(version.webSocketDebuggerUrl).toBe(server.wsEndpoint);

      const notFound = await fetch(`${httpBase}/other`);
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
