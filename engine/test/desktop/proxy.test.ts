import { PassThrough } from 'node:stream';
import { describe, expect, it, vi } from 'vitest';
import { PipeCdp } from '../../src/desktop/pipe-cdp';
import { createDesktopProxy } from '../../src/desktop/proxy';

interface FakeChrome {
  pipe: PipeCdp;
  sent: any[];
  sendFromChrome: (msg: object) => void;
  sendChunkFromChrome: (msgs: object[]) => void;
  closePipe: () => void;
}

function makeFakeChrome(): FakeChrome {
  const toChrome = new PassThrough();
  const fromChrome = new PassThrough();
  const pipe = new PipeCdp(toChrome, fromChrome);
  const sent: any[] = [];

  let buf = Buffer.alloc(0);
  toChrome.on('data', (chunk: Buffer) => {
    buf = Buffer.concat([buf, chunk]);
    let idx: number;
    while ((idx = buf.indexOf(0)) !== -1) {
      const frame = buf.subarray(0, idx);
      buf = buf.subarray(idx + 1);
      if (frame.length > 0) sent.push(JSON.parse(frame.toString('utf8')));
    }
  });

  return {
    pipe,
    sent,
    sendFromChrome: (msg: object) => {
      fromChrome.write(`${JSON.stringify(msg)}\0`);
    },
    sendChunkFromChrome: (msgs: object[]) => {
      fromChrome.write(msgs.map((m) => `${JSON.stringify(m)}\0`).join(''));
    },
    closePipe: () => {
      fromChrome.end();
      fromChrome.destroy();
      toChrome.destroy();
    },
  };
}

const publicLookup = async () => [{ address: '93.184.216.34' }];

describe('createDesktopProxy', () => {
  it('remaps agent ids without colliding with engine ids and restores original agent ids on response', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    const unsub = proxy.onToAgent((m) => toAgent.push(m));

    // Agent uses id 1; engine also sends a command concurrently
    await proxy.fromAgent({ id: 1, method: 'Browser.getVersion' });
    const enginePromise = proxy.engine().send<{ product: string }>('Browser.getVersion');

    expect(chrome.sent).toHaveLength(2);
    const agentSent = chrome.sent[0];
    const engineSent = chrome.sent[1];
    expect(agentSent.method).toBe('Browser.getVersion');
    expect(engineSent.method).toBe('Browser.getVersion');
    expect(agentSent.id).not.toBe(engineSent.id);

    // Respond to engine first, then agent
    chrome.sendFromChrome({ id: engineSent.id, result: { product: 'Chrome/Engine' } });
    chrome.sendFromChrome({ id: agentSent.id, result: { product: 'Chrome/Agent' } });

    await expect(enginePromise).resolves.toEqual({ product: 'Chrome/Engine' });
    // Only the agent's response reached the agent, with original id 1
    expect(toAgent).toEqual([{ id: 1, result: { product: 'Chrome/Agent' } }]);

    // Unsubscribe stops further deliveries
    unsub();
    await proxy.fromAgent({ id: 2, method: 'Browser.getVersion' });
    chrome.sendFromChrome({ id: chrome.sent[2].id, result: { product: 'Chrome/Agent2' } });
    expect(toAgent).toHaveLength(1);
  });

  it('answers denied methods locally with exact error and rewrites downloadPath when allowed', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/safe/downloads',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    await proxy.fromAgent({ id: 7, method: 'Browser.close' });
    expect(chrome.sent).toHaveLength(0);
    expect(toAgent).toEqual([
      { id: 7, error: { code: -32000, message: 'not allowed by Unstuck Desktop: Browser.close' } },
    ]);

    await proxy.fromAgent({
      id: 8,
      method: 'Browser.setDownloadBehavior',
      params: { behavior: 'allow' },
    });
    expect(chrome.sent).toHaveLength(1);
    expect(chrome.sent[0].params).toEqual({ behavior: 'allow', downloadPath: '/safe/downloads' });
  });

  it('checks URLs for Page.navigate and Target.createTarget using blockedUrl', async () => {
    const lookup = vi.fn(async (host: string) =>
      host === 'internal.corp' ? [{ address: '10.0.0.5' }] : [{ address: '93.184.216.34' }],
    );
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    // Attach an agent session first
    await proxy.fromAgent({ id: 1, method: 'Target.attachToTarget', params: { targetId: 'T1', flatten: true } });
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_A1' } });
    toAgent.length = 0;

    // Blocked file:// navigation
    await proxy.fromAgent({
      id: 2,
      sessionId: 'S_A1',
      method: 'Page.navigate',
      params: { url: 'file:///etc/passwd' },
    });
    expect(chrome.sent).toHaveLength(1);
    expect(toAgent).toEqual([
      {
        id: 2,
        sessionId: 'S_A1',
        error: { code: -32000, message: 'not allowed by Unstuck Desktop: Page.navigate' },
      },
    ]);

    // Blocked private IP via DNS
    await proxy.fromAgent({
      id: 3,
      sessionId: 'S_A1',
      method: 'Page.navigate',
      params: { url: 'https://internal.corp/secret' },
    });
    expect(chrome.sent).toHaveLength(1);
    expect(toAgent[1]).toEqual({
      id: 3,
      sessionId: 'S_A1',
      error: { code: -32000, message: 'not allowed by Unstuck Desktop: Page.navigate' },
    });

    // Missing URL on Page.navigate
    await proxy.fromAgent({
      id: 4,
      sessionId: 'S_A1',
      method: 'Page.navigate',
      params: {},
    });
    expect(toAgent[2]).toEqual({
      id: 4,
      sessionId: 'S_A1',
      error: { code: -32000, message: 'not allowed by Unstuck Desktop: Page.navigate' },
    });

    // Allowed public URL on Page.navigate
    await proxy.fromAgent({
      id: 5,
      sessionId: 'S_A1',
      method: 'Page.navigate',
      params: { url: 'https://example.com' },
    });
    expect(chrome.sent).toHaveLength(2);
    expect(chrome.sent[1]).toMatchObject({
      sessionId: 'S_A1',
      method: 'Page.navigate',
      params: { url: 'https://example.com' },
    });

    // Blocked Target.createTarget to file:// and localhost
    await proxy.fromAgent({
      id: 6,
      method: 'Target.createTarget',
      params: { url: 'file:///etc/hosts' },
    });
    await proxy.fromAgent({
      id: 7,
      method: 'Target.createTarget',
      params: { url: 'http://127.0.0.1:9222/json' },
    });
    expect(chrome.sent).toHaveLength(2);
    expect(toAgent[3]).toEqual({
      id: 6,
      error: { code: -32000, message: 'not allowed by Unstuck Desktop: Target.createTarget' },
    });
    expect(toAgent[4]).toEqual({
      id: 7,
      error: { code: -32000, message: 'not allowed by Unstuck Desktop: Target.createTarget' },
    });

    // Allowed Target.createTarget to about:blank
    await proxy.fromAgent({
      id: 8,
      method: 'Target.createTarget',
      params: { url: 'about:blank' },
    });
    expect(chrome.sent).toHaveLength(3);
    expect(chrome.sent[2]).toMatchObject({ method: 'Target.createTarget', params: { url: 'about:blank' } });

    // With allowPrivate: true, localhost is allowed
    const chrome2 = makeFakeChrome();
    const proxyPrivate = createDesktopProxy({
      chrome: chrome2.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: true,
      lookup,
    });
    await proxyPrivate.fromAgent({
      id: 1,
      method: 'Target.createTarget',
      params: { url: 'http://127.0.0.1:3000' },
    });
    expect(chrome2.sent).toHaveLength(1);
  });

  it('routes allowed commands on agent child sessions and denies unknown/disallowed methods on child sessions (Review Focus 2)', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    // Agent attaches to target T1
    await proxy.fromAgent({
      id: 10,
      method: 'Target.attachToTarget',
      params: { targetId: 'T1', flatten: true },
    });
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_CHILD' } });

    // Allowed command on child session
    await proxy.fromAgent({
      id: 11,
      sessionId: 'S_CHILD',
      method: 'Page.captureScreenshot',
      params: { format: 'png' },
    });
    expect(chrome.sent).toHaveLength(2);
    expect(chrome.sent[1]).toMatchObject({
      sessionId: 'S_CHILD',
      method: 'Page.captureScreenshot',
      params: { format: 'png' },
    });
    expect(chrome.sent[1].id).not.toBe(11);

    chrome.sendFromChrome({ id: chrome.sent[1].id, sessionId: 'S_CHILD', result: { data: 'abc' } });
    expect(toAgent[1]).toEqual({ id: 11, sessionId: 'S_CHILD', result: { data: 'abc' } });

    // Unknown method on child session is denied locally
    await proxy.fromAgent({
      id: 12,
      sessionId: 'S_CHILD',
      method: 'Foo.bar',
    });
    expect(chrome.sent).toHaveLength(2);
    expect(toAgent[2]).toEqual({
      id: 12,
      sessionId: 'S_CHILD',
      error: { code: -32000, message: 'not allowed by Unstuck Desktop: Foo.bar' },
    });

    // Disallowed domain method on child session is denied locally
    await proxy.fromAgent({
      id: 13,
      sessionId: 'S_CHILD',
      method: 'Browser.close',
    });
    expect(chrome.sent).toHaveLength(2);
    expect(toAgent[3]).toEqual({
      id: 13,
      sessionId: 'S_CHILD',
      error: { code: -32000, message: 'not allowed by Unstuck Desktop: Browser.close' },
    });

    // Events on agent child session are forwarded to agent
    chrome.sendFromChrome({
      sessionId: 'S_CHILD',
      method: 'Page.loadEventFired',
      params: { timestamp: 123 },
    });
    expect(toAgent[4]).toEqual({
      sessionId: 'S_CHILD',
      method: 'Page.loadEventFired',
      params: { timestamp: 123 },
    });

    // Auto-attached nested child session on agent session is also tracked
    chrome.sendFromChrome({
      sessionId: 'S_CHILD',
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_NESTED', targetInfo: { targetId: 'T_NESTED' } },
    });
    chrome.sendFromChrome({
      sessionId: 'S_NESTED',
      method: 'Runtime.consoleAPICalled',
      params: { type: 'log' },
    });
    expect(toAgent[6]).toEqual({
      sessionId: 'S_NESTED',
      method: 'Runtime.consoleAPICalled',
      params: { type: 'log' },
    });

    // Detaching cleans up agent session tracking
    chrome.sendFromChrome({
      sessionId: 'S_CHILD',
      method: 'Target.detachedFromTarget',
      params: { sessionId: 'S_NESTED' },
    });
    chrome.sendFromChrome({
      sessionId: 'S_NESTED',
      method: 'Runtime.consoleAPICalled',
      params: { type: 'warn' },
    });
    expect(toAgent).toHaveLength(8); // detachedFromTarget forwarded, subsequent S_NESTED event dropped

    // Explicit Target.detachFromTarget removes session
    await proxy.fromAgent({
      id: 14,
      method: 'Target.detachFromTarget',
      params: { sessionId: 'S_CHILD' },
    });
    chrome.sendFromChrome({ id: chrome.sent[2].id, result: {} });
    chrome.sendFromChrome({ sessionId: 'S_CHILD', method: 'Page.frameNavigated', params: {} });
    expect(toAgent).toHaveLength(9); // response for id 14 forwarded, post-detach event dropped
  });

  it('isolates engine sessions: engine events never reach agent and agent cannot address engine sessions', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    const browserEvents: any[] = [];
    const unsubBrowserEvent = proxy.engine().on('Target.targetCreated', (p) => browserEvents.push(p));

    // Engine attaches to target T1
    const attachPromise = proxy.engine().attach('T1');
    expect(chrome.sent).toHaveLength(1);
    expect(chrome.sent[0]).toMatchObject({
      method: 'Target.attachToTarget',
      params: { targetId: 'T1', flatten: true },
    });

    // Chrome emits Target.attachedToTarget right before the attach response
    chrome.sendFromChrome({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_ENG1', targetInfo: { targetId: 'T1' }, waitingForDebugger: false },
    });
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_ENG1' } });

    const engSession = await attachPromise;
    expect(toAgent).toEqual([]); // neither attachedToTarget nor attach response leaked

    // Engine session sends a command and receives events
    const engEvents: any[] = [];
    const unsubEngEvent = engSession.on('Fetch.requestPaused', (p) => engEvents.push(p));
    const fetchEnable = engSession.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
    expect(chrome.sent[1]).toMatchObject({
      sessionId: 'S_ENG1',
      method: 'Fetch.enable',
      params: { patterns: [{ urlPattern: '*' }] },
    });
    chrome.sendFromChrome({ id: chrome.sent[1].id, sessionId: 'S_ENG1', result: {} });
    await expect(fetchEnable).resolves.toEqual({});

    chrome.sendFromChrome({
      sessionId: 'S_ENG1',
      method: 'Fetch.requestPaused',
      params: { requestId: 'r1' },
    });
    expect(engEvents).toEqual([{ requestId: 'r1' }]);
    expect(toAgent).toEqual([]);

    unsubEngEvent();
    chrome.sendFromChrome({
      sessionId: 'S_ENG1',
      method: 'Fetch.requestPaused',
      params: { requestId: 'r2' },
    });
    expect(engEvents).toHaveLength(1);

    // Agent trying to send a command on the engine's sessionId is refused locally
    await proxy.fromAgent({
      id: 99,
      sessionId: 'S_ENG1',
      method: 'Page.reload',
    });
    expect(chrome.sent).toHaveLength(2);
    expect(toAgent).toEqual([
      {
        id: 99,
        sessionId: 'S_ENG1',
        error: { code: -32000, message: 'not allowed by Unstuck Desktop: Page.reload' },
      },
    ]);

    // Browser-level events go to both engine and agent
    chrome.sendFromChrome({
      method: 'Target.targetCreated',
      params: { targetInfo: { targetId: 'T2' } },
    });
    expect(browserEvents).toEqual([{ targetInfo: { targetId: 'T2' } }]);
    expect(toAgent[1]).toEqual({
      method: 'Target.targetCreated',
      params: { targetInfo: { targetId: 'T2' } },
    });
    unsubBrowserEvent();

    // Engine command error rejects promise
    const errPromise = engSession.send('Runtime.evaluate', { expression: 'bad' });
    chrome.sendFromChrome({
      id: chrome.sent[2].id,
      sessionId: 'S_ENG1',
      error: { code: -32000, message: 'eval failed' },
    });
    await expect(errPromise).rejects.toThrow('eval failed');

    // Detaching engine session rejects in-flight commands and fires onClose, never reaches agent
    const sessionClosed = vi.fn();
    engSession.onClose(sessionClosed);
    const inFlightEng = engSession.send('Page.captureScreenshot');
    chrome.sendFromChrome({
      method: 'Target.detachedFromTarget',
      params: { sessionId: 'S_ENG1' },
    });
    await expect(inFlightEng).rejects.toThrow('detached');
    expect(sessionClosed).toHaveBeenCalledWith('detached');
    expect(toAgent).toHaveLength(2); // detachedFromTarget for engine session not forwarded

    // Late onClose registration on detached session invokes immediately
    const lateClose = vi.fn();
    engSession.onClose(lateClose);
    expect(lateClose).toHaveBeenCalledWith('detached');
    await expect(engSession.send('Page.reload')).rejects.toThrow('detached');
  });

  it('hold() queues Input.*, Page.navigate, Runtime.evaluate for that target only and release() flushes in order', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    // Attach agent sessions to T1 and T2 (one via attachToTarget, one via browser-level attachedToTarget)
    await proxy.fromAgent({ id: 1, method: 'Target.attachToTarget', params: { targetId: 'T1', flatten: true } });
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_T1' } });

    chrome.sendFromChrome({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_T2', targetInfo: { targetId: 'T2' } },
    });
    toAgent.length = 0;
    chrome.sent.length = 0;

    // Hold T1 (calling twice is idempotent)
    proxy.hold('T1');
    proxy.hold('T1');

    // Holdable commands on T1 are queued
    await proxy.fromAgent({
      id: 10,
      sessionId: 'S_T1',
      method: 'Input.dispatchMouseEvent',
      params: { type: 'mousePressed', x: 1, y: 2 },
    });
    await proxy.fromAgent({
      id: 11,
      sessionId: 'S_T1',
      method: 'Page.navigate',
      params: { url: 'https://example.com' },
    });
    await proxy.fromAgent({
      id: 12,
      sessionId: 'S_T1',
      method: 'Runtime.evaluate',
      params: { expression: '1+1' },
    });
    expect(chrome.sent).toHaveLength(0);

    // Non-holdable command on T1 still passes through
    await proxy.fromAgent({
      id: 13,
      sessionId: 'S_T1',
      method: 'Page.captureScreenshot',
    });
    expect(chrome.sent).toHaveLength(1);
    expect(chrome.sent[0]).toMatchObject({ sessionId: 'S_T1', method: 'Page.captureScreenshot' });

    // Holdable command on T2 is unaffected
    await proxy.fromAgent({
      id: 14,
      sessionId: 'S_T2',
      method: 'Input.dispatchMouseEvent',
      params: { type: 'mousePressed', x: 5, y: 6 },
    });
    expect(chrome.sent).toHaveLength(2);
    expect(chrome.sent[1]).toMatchObject({ sessionId: 'S_T2', method: 'Input.dispatchMouseEvent' });

    // Events on T1 still flow while held
    chrome.sendFromChrome({ sessionId: 'S_T1', method: 'Page.frameNavigated', params: {} });
    expect(toAgent).toEqual([{ sessionId: 'S_T1', method: 'Page.frameNavigated', params: {} }]);

    // Release T1: queued commands are sent to Chrome in FIFO order
    proxy.release('T1');
    expect(chrome.sent).toHaveLength(5);
    expect(chrome.sent.slice(2).map((m) => m.method)).toEqual([
      'Input.dispatchMouseEvent',
      'Page.navigate',
      'Runtime.evaluate',
    ]);

    // Responses restore original agent ids
    chrome.sendFromChrome({ id: chrome.sent[2].id, sessionId: 'S_T1', result: {} });
    chrome.sendFromChrome({ id: chrome.sent[3].id, sessionId: 'S_T1', result: { frameId: 'f1' } });
    chrome.sendFromChrome({ id: chrome.sent[4].id, sessionId: 'S_T1', result: { result: { value: 2 } } });
    expect(toAgent.slice(1)).toEqual([
      { id: 10, sessionId: 'S_T1', result: {} },
      { id: 11, sessionId: 'S_T1', result: { frameId: 'f1' } },
      { id: 12, sessionId: 'S_T1', result: { result: { value: 2 } } },
    ]);

    // Release on non-held target is a harmless no-op
    proxy.release('T_UNKNOWN');
  });

  it('failHeld() answers each held command with { code: -32000, message } and releases the hold', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    await proxy.fromAgent({ id: 1, method: 'Target.attachToTarget', params: { targetId: 'T1', flatten: true } });
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_T1' } });
    toAgent.length = 0;
    chrome.sent.length = 0;

    proxy.hold('T1');
    await proxy.fromAgent({ id: 20, sessionId: 'S_T1', method: 'Input.dispatchKeyEvent', params: { type: 'keyDown' } });
    await proxy.fromAgent({ id: 21, sessionId: 'S_T1', method: 'Runtime.evaluate', params: { expression: 'document.title' } });
    expect(chrome.sent).toHaveLength(0);

    proxy.failHeld('T1', 'check_failed');
    expect(chrome.sent).toHaveLength(0);
    expect(toAgent).toEqual([
      { id: 20, sessionId: 'S_T1', error: { code: -32000, message: 'check_failed' } },
      { id: 21, sessionId: 'S_T1', error: { code: -32000, message: 'check_failed' } },
    ]);

    // After failHeld, subsequent commands on T1 flow normally
    await proxy.fromAgent({ id: 22, sessionId: 'S_T1', method: 'Input.dispatchKeyEvent', params: { type: 'keyUp' } });
    expect(chrome.sent).toHaveLength(1);
    expect(chrome.sent[0].method).toBe('Input.dispatchKeyEvent');
  });

  it('close() answers pending and held commands with reason, rejects engine commands, fires onClose, and detaches', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    const engineClosed = vi.fn();
    proxy.engine().onClose(engineClosed);

    // Attach agent session and engine session
    await proxy.fromAgent({ id: 1, method: 'Target.attachToTarget', params: { targetId: 'T1', flatten: true } });
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_A1' } });

    const engAttach = proxy.engine().attach('T1');
    chrome.sendFromChrome({ id: chrome.sent[1].id, result: { sessionId: 'S_E1' } });
    const engSession = await engAttach;
    const engSessionClosed = vi.fn();
    engSession.onClose(engSessionClosed);

    toAgent.length = 0;

    // One in-flight agent command, one held agent command, one in-flight engine command
    await proxy.fromAgent({ id: 30, sessionId: 'S_A1', method: 'Page.captureScreenshot' });
    proxy.hold('T1');
    await proxy.fromAgent({ id: 31, sessionId: 'S_A1', method: 'Input.dispatchMouseEvent', params: {} });
    const engCmd = engSession.send('Runtime.evaluate', { expression: '1' });

    proxy.close('desktop_stopped');
    // Second close is a no-op
    proxy.close('desktop_offline');

    expect(toAgent).toEqual([
      { id: 30, sessionId: 'S_A1', error: { code: -32000, message: 'desktop_stopped' } },
      { id: 31, sessionId: 'S_A1', error: { code: -32000, message: 'desktop_stopped' } },
    ]);
    await expect(engCmd).rejects.toThrow('desktop_stopped');
    expect(engineClosed).toHaveBeenCalledTimes(1);
    expect(engineClosed).toHaveBeenCalledWith('desktop_stopped');
    expect(engSessionClosed).toHaveBeenCalledTimes(1);
    expect(engSessionClosed).toHaveBeenCalledWith('desktop_stopped');

    // Detached from Chrome pipe: subsequent messages from Chrome are ignored
    chrome.sendFromChrome({ method: 'Target.targetCreated', params: {} });
    expect(toAgent).toHaveLength(2);

    // Commands after close fail immediately with close reason
    await proxy.fromAgent({ id: 32, method: 'Browser.getVersion' });
    expect(toAgent[2]).toEqual({ id: 32, error: { code: -32000, message: 'desktop_stopped' } });
    await expect(proxy.engine().send('Browser.getVersion')).rejects.toThrow('desktop_stopped');

    // Late onClose on browser-level engine invokes immediately
    const lateEngineClose = vi.fn();
    proxy.engine().onClose(lateEngineClose);
    expect(lateEngineClose).toHaveBeenCalledWith('desktop_stopped');
  });

  it('handles close during async URL check, Chrome pipe close, and malformed agent messages', async () => {
    let resolveLookup!: (ips: { address: string }[]) => void;
    const slowLookup = () => new Promise<{ address: string }[]>((r) => (resolveLookup = r));

    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: slowLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    // Malformed messages don't crash
    await proxy.fromAgent({} as any);
    await proxy.fromAgent({ id: 50 } as any);
    expect(toAgent).toEqual([
      { id: 50, error: { code: -32000, message: 'not allowed by Unstuck Desktop: ' } },
    ]);
    toAgent.length = 0;

    // Start async URL check, then close Chrome pipe before lookup resolves
    const navPromise = proxy.fromAgent({
      id: 51,
      method: 'Page.navigate',
      params: { url: 'https://slow.example' },
    });
    chrome.closePipe();
    await new Promise((r) => setImmediate(r));
    resolveLookup([{ address: '93.184.216.34' }]);
    await navPromise;

    expect(chrome.sent).toHaveLength(0);
    expect(toAgent).toEqual([
      { id: 51, error: { code: -32000, message: 'desktop_stopped' } },
    ]);
  });

  it('handles chrome.send errors, browser-level agent detach, onClose unsubscribe, and concurrent engine attaches', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    // Unsubscribing onClose prevents callback on close
    const unsubbedClose = vi.fn();
    const unsub = proxy.engine().onClose(unsubbedClose);
    unsub();

    // Concurrent engine attaches to same target track refcount cleanly
    const a1 = proxy.engine().attach('T1');
    const a2 = proxy.engine().attach('T1');
    chrome.sendFromChrome({ id: chrome.sent[0].id, result: { sessionId: 'S_E1' } });
    chrome.sendFromChrome({ id: chrome.sent[1].id, result: { sessionId: 'S_E2' } });
    await Promise.all([a1, a2]);

    // Browser-level Target.detachedFromTarget removes agent session and forwards to agent
    chrome.sendFromChrome({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_A9', targetInfo: { targetId: 'T9' } },
    });
    chrome.sendFromChrome({
      method: 'Target.detachedFromTarget',
      params: { sessionId: 'S_A9' },
    });
    chrome.sendFromChrome({
      sessionId: 'S_A9',
      method: 'Page.loadEventFired',
      params: {},
    });
    expect(toAgent).toHaveLength(2); // attached + detached forwarded, post-detach event dropped

    // failHeld on non-held target is a no-op
    proxy.failHeld('T_NONE', 'check_failed');

    // chrome.send throwing fails both agent and engine commands cleanly
    const sendSpy = vi.spyOn(chrome.pipe, 'send').mockImplementation(() => {
      throw new Error('pipe broken');
    });
    await proxy.fromAgent({ id: 70, method: 'Browser.getVersion' });
    expect(toAgent[2]).toEqual({ id: 70, error: { code: -32000, message: 'desktop_stopped' } });
    await expect(proxy.engine().send('Browser.getVersion')).rejects.toThrow('pipe broken');
    sendSpy.mockRestore();

    proxy.close('desktop_stopped');
    expect(unsubbedClose).not.toHaveBeenCalled();
  });

  it('buffers Target.attachedToTarget during concurrent engine attach so agent auto-attach events are not swallowed', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    // Engine begins attaching to T1
    const engAttach = proxy.engine().attach('T1');
    const attachReqId = chrome.sent[0].id;

    // While engine attach is in flight, Chrome emits both an agent auto-attach and the engine's own attachedToTarget for T1
    chrome.sendFromChrome({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_AGENT_AUTO', targetInfo: { targetId: 'T1' } },
    });
    chrome.sendFromChrome({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_ENG1', targetInfo: { targetId: 'T1' } },
    });
    expect(toAgent).toEqual([]); // buffered until engine attach resolves

    // Engine attach resolves with S_ENG1: S_ENG1 is dropped, S_AGENT_AUTO is flushed to agent
    chrome.sendFromChrome({ id: attachReqId, result: { sessionId: 'S_ENG1' } });
    await engAttach;

    expect(toAgent).toEqual([
      {
        method: 'Target.attachedToTarget',
        params: { sessionId: 'S_AGENT_AUTO', targetInfo: { targetId: 'T1' } },
      },
    ]);

    // Agent can route commands and receive events on S_AGENT_AUTO
    await proxy.fromAgent({
      id: 80,
      sessionId: 'S_AGENT_AUTO',
      method: 'Page.captureScreenshot',
    });
    expect(chrome.sent[1]).toMatchObject({
      sessionId: 'S_AGENT_AUTO',
      method: 'Page.captureScreenshot',
    });

    // If an engine attach fails with an error, buffered attachedToTarget events are still flushed
    const failAttach = proxy.engine().attach('T2');
    const failReqId = chrome.sent[2].id;
    chrome.sendFromChrome({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_AGENT_T2', targetInfo: { targetId: 'T2' } },
    });
    chrome.sendFromChrome({ id: failReqId, error: { code: -32000, message: 'target gone' } });
    await expect(failAttach).rejects.toThrow('target gone');
    expect(toAgent[1]).toEqual({
      method: 'Target.attachedToTarget',
      params: { sessionId: 'S_AGENT_T2', targetInfo: { targetId: 'T2' } },
    });
  });

  it('delivers same-chunk session events arriving with Target.attachToTarget response to the engine session and not the agent', async () => {
    const chrome = makeFakeChrome();
    const proxy = createDesktopProxy({
      chrome: chrome.pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: publicLookup,
    });

    const toAgent: any[] = [];
    proxy.onToAgent((m) => toAgent.push(m));

    const attachPromise = proxy.engine().attach('T1');
    const attachReqId = chrome.sent[0].id;

    // Chrome sends attach response + two session events in the exact same chunk
    chrome.sendChunkFromChrome([
      { id: attachReqId, result: { sessionId: 'S_ENG_FAST' } },
      { sessionId: 'S_ENG_FAST', method: 'Page.frameNavigated', params: { frame: { id: 'f1' } } },
      { sessionId: 'S_ENG_FAST', method: 'Log.entryAdded', params: { text: 'hi' } },
    ]);

    const engSession = await attachPromise;
    const navigated: any[] = [];
    engSession.on('Page.frameNavigated', (p) => navigated.push(p));

    expect(navigated).toEqual([{ frame: { id: 'f1' } }]);
    expect(toAgent).toEqual([]);

    // After setImmediate arming, early buffer is discarded
    await new Promise((r) => setImmediate(r));
    const logs: any[] = [];
    engSession.on('Log.entryAdded', (p) => logs.push(p));
    expect(logs).toEqual([]);

    // attach() after close rejects with closeReason
    proxy.close('desktop_stopped');
    await expect(proxy.engine().attach('T1')).rejects.toThrow('desktop_stopped');
  });
});
