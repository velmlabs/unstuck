import { describe, expect, it, vi } from 'vitest';
import type { CdpClient } from '@velmlabs/unstuck-core';
import { attachNetworkGuard } from '../../src/desktop/net-guard';
import type { EngineCdp } from '../../src/desktop/proxy';

interface FakeSession extends CdpClient {
  sent: Array<{ method: string; params?: any }>;
  emit(event: string, params: any): void;
}

function fakeSession(fail: Set<string> = new Set()): FakeSession {
  const listeners = new Map<string, Set<(p: any) => void>>();
  const sent: Array<{ method: string; params?: any }> = [];
  return {
    sent,
    send: async (method: string, params?: any) => {
      sent.push({ method, ...(params !== undefined ? { params } : {}) });
      if (fail.has(method)) throw new Error('nope');
      return {} as any;
    },
    on: (event, h) => {
      if (!listeners.has(event)) listeners.set(event, new Set());
      listeners.get(event)!.add(h);
      return () => listeners.get(event)!.delete(h);
    },
    onClose: () => () => {},
    emit: (event, params) => {
      for (const h of [...(listeners.get(event) ?? [])]) h(params);
    },
  };
}

function fakeEngine() {
  const browser = fakeSession();
  const sessions = new Map<string, FakeSession>();
  const root: Array<{ method: string; params?: any }> = [];
  const engine: EngineCdp = {
    send: async (method: string, params?: any) => {
      root.push({ method, params });
      if (method === 'Target.getTargetInfo') return { targetInfo: { targetId: 'BROWSER' } } as any;
      return {} as any;
    },
    on: () => () => {},
    onClose: () => () => {},
    attach: async () => browser,
    session: (sid) => sessions.get(sid),
  };
  return { engine, browser, sessions, root };
}

const flush = () => new Promise((r) => setTimeout(r, 10));
const attached = (sessionId: string, targetId: string, type: string, waitingForDebugger = false) => ({
  sessionId,
  targetInfo: { targetId, type },
  waitingForDebugger,
});

describe('attachNetworkGuard', () => {
  it('guards pages, iframes and workers, and closes the tab that opens a WebSocket to a private host', async () => {
    const { engine, browser, sessions, root } = fakeEngine();
    let allow = false;
    const onBlock = vi.fn();
    const lookup = async (h: string) => (h === 'nas.home' ? [{ address: '10.0.0.2' }] : [{ address: '93.184.216.34' }]);
    const guard = await attachNetworkGuard({ engine, allowPrivate: () => allow, lookup, onBlock });
    expect(browser.sent).toEqual([{ method: 'Target.setAutoAttach', params: { autoAttach: true, waitForDebuggerOnStart: true, flatten: true } }]);

    const page = fakeSession();
    sessions.set('S_P', page);
    browser.emit('Target.attachedToTarget', attached('S_P', 'PAGE', 'page', true));
    await flush();
    expect(page.sent.map((m) => m.method)).toEqual(['Fetch.enable', 'Network.enable', 'Target.setAutoAttach', 'Runtime.runIfWaitingForDebugger']);

    const iframe = fakeSession(new Set(['Network.enable']));
    sessions.set('S_F', iframe);
    page.emit('Target.attachedToTarget', attached('S_F', 'IFRAME', 'iframe', true));
    const worker = fakeSession();
    sessions.set('S_W', worker);
    await flush();
    iframe.emit('Target.attachedToTarget', attached('S_W', 'WORKER', 'worker'));
    await flush();
    expect(worker.sent.map((m) => m.method)).toEqual(['Fetch.enable', 'Network.enable']);

    // Requests are judged with allowPrivate read live.
    iframe.emit('Fetch.requestPaused', { requestId: 'r1', request: { url: 'http://nas.home/' } });
    await flush();
    expect(iframe.sent.at(-1)).toEqual({ method: 'Fetch.failRequest', params: { requestId: 'r1', errorReason: 'BlockedByClient' } });
    expect(onBlock).toHaveBeenLastCalledWith('nas.home');
    allow = true;
    iframe.emit('Fetch.requestPaused', { requestId: 'r2', request: { url: 'http://nas.home/' } });
    await flush();
    expect(iframe.sent.at(-1)).toEqual({ method: 'Fetch.continueRequest', params: { requestId: 'r2' } });
    allow = false;

    // WebSockets: Fetch does not see them, so the tab (the worker's top page) is closed.
    worker.emit('Network.webSocketCreated', { url: 'ws://127.0.0.1:9/' });
    worker.emit('Network.webSocketCreated', { url: 'wss://example.com/' });
    worker.emit('Network.webSocketCreated', {});
    iframe.emit('Network.webSocketCreated', { url: 'not a url' });
    await flush();
    expect(root.filter((m) => m.method === 'Target.closeTarget').map((m) => m.params)).toEqual([
      { targetId: 'PAGE' },
      { targetId: 'PAGE' },
    ]);
    expect(onBlock).toHaveBeenCalledWith('127.0.0.1');
    expect(onBlock).toHaveBeenCalledWith('not a url');

    // Other target types and unknown sessions are left alone.
    const other = fakeSession();
    sessions.set('S_O', other);
    browser.emit('Target.attachedToTarget', attached('S_O', 'OTHER', 'browser'));
    browser.emit('Target.attachedToTarget', attached('S_GONE', 'GONE', 'page'));
    await flush();
    expect(other.sent).toEqual([]);

    guard.dispose();
    guard.dispose();
    worker.emit('Network.webSocketCreated', { url: 'ws://127.0.0.1:9/' });
    browser.emit('Target.attachedToTarget', attached('S_P', 'PAGE', 'page'));
    await flush();
    expect(root.filter((m) => m.method === 'Target.closeTarget')).toHaveLength(2);
  });

  it('a WebSocket check that finishes after dispose does nothing', async () => {
    const { engine, browser, sessions, root } = fakeEngine();
    let resolve!: (v: { address: string }[]) => void;
    const guard = await attachNetworkGuard({ engine, allowPrivate: () => false, lookup: () => new Promise((r) => (resolve = r)) });
    const page = fakeSession();
    sessions.set('S_P', page);
    browser.emit('Target.attachedToTarget', attached('S_P', 'PAGE', 'page'));
    await flush();
    page.emit('Network.webSocketCreated', { url: 'ws://nas.home/' });
    guard.dispose();
    resolve([{ address: '10.0.0.1' }]);
    await flush();
    expect(root.filter((m) => m.method === 'Target.closeTarget')).toEqual([]);
  });
});
