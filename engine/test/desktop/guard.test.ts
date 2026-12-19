import { PassThrough } from 'node:stream';
import { describe, expect, it, vi } from 'vitest';
import type { CdpClient, PageFacts, Transport } from '@velmlabs/unstuck-core';
import type { CheckKind, HumanCheck, TakeoverResult } from '@velmlabs/unstuck-protocol';
import { PipeCdp } from '../../src/desktop/pipe-cdp';
import { createDesktopProxy, type DesktopProxy, type EngineCdp } from '../../src/desktop/proxy';
import { attachDesktopGuard, type DesktopTakeoverRequest } from '../../src/desktop/guard';

const CF_MARKER = '#challenge-form, #challenge-stage, #cf-challenge-running, script[src*="/cdn-cgi/challenge-platform/"]';

const cleanPage = (o: Partial<PageFacts> = {}): PageFacts => ({
  url: 'https://shop.example/',
  title: 'Shop',
  iframes: [],
  markers: [],
  shown: [],
  tokenFields: {},
  passwordVisible: false,
  otpVisible: false,
  headings: [],
  bodyTextLength: 500,
  bodyTextHead: 'Welcome to the shop',
  ...o,
});

const cfInterstitial = (url = 'https://shop.example/'): PageFacts =>
  cleanPage({
    url,
    title: 'Just a moment...',
    markers: [CF_MARKER],
    bodyTextLength: 120,
    bodyTextHead: 'Checking if the site connection is secure',
  });

const approvalPage = (url = 'https://auth.example/verify'): PageFacts =>
  cleanPage({
    url,
    title: 'Sign in',
    bodyTextLength: 100,
    bodyTextHead: 'Check your phone to verify it is you and approve this sign-in',
  });

interface FakeTargetSession {
  cdp: CdpClient;
  state: { facts: PageFacts };
  emit: (event: string, params?: any) => void;
  close: (reason?: string) => void;
  sent: Array<{ method: string; params?: any }>;
}

function makeFakeTargetSession(initialFacts: PageFacts): FakeTargetSession {
  const listeners = new Map<string, Set<(params: any) => void>>();
  const closeHandlers = new Set<(reason: string) => void>();
  const sent: Array<{ method: string; params?: any }> = [];
  const state = { facts: initialFacts };

  const cdp: CdpClient = {
    async send<T = unknown>(method: string, params?: any): Promise<T> {
      sent.push({ method, params });
      if (method === 'Page.getFrameTree') {
        return { frameTree: { frame: { id: 'MAIN' } } } as T;
      }
      if (method === 'Runtime.evaluate') {
        const expr = String(params?.expression ?? '');
        if (expr === 'location.href') return { result: { value: state.facts.url } } as T;
        return { result: { value: state.facts } } as T;
      }
      return {} as T;
    },
    on(event: string, handler: (params: any) => void) {
      let set = listeners.get(event);
      if (!set) {
        set = new Set();
        listeners.set(event, set);
      }
      set.add(handler);
      return () => {
        set!.delete(handler);
      };
    },
    onClose(handler: (reason: string) => void) {
      closeHandlers.add(handler);
      return () => {
        closeHandlers.delete(handler);
      };
    },
  };

  return {
    cdp,
    state,
    sent,
    emit(event: string, params?: any) {
      for (const h of [...(listeners.get(event) ?? [])]) h(params);
    },
    close(reason = 'detached') {
      for (const h of [...closeHandlers]) h(reason);
    },
  };
}

interface FakeProxyHarness {
  proxy: DesktopProxy;
  targets: Map<string, FakeTargetSession>;
  held: Set<string>;
  holdCalls: string[];
  releaseCalls: string[];
  failHeldCalls: Array<{ targetId: string; error: string }>;
  engineSent: Array<{ method: string; params?: any }>;
  addTarget: (targetId: string, facts?: PageFacts, type?: string) => FakeTargetSession;
  destroyTarget: (targetId: string) => void;
  triggerBeforeAgentCommand: (targetId: string, method: string, sessionId?: string) => void;
}

function makeFakeProxy(): FakeProxyHarness {
  const browserListeners = new Map<string, Set<(params: any) => void>>();
  const browserCloseHandlers = new Set<(reason: string) => void>();
  const beforeAgentHandlers = new Set<(info: { targetId: string; method: string; sessionId: string }) => void>();
  const targets = new Map<string, FakeTargetSession>();
  const held = new Set<string>();
  const holdCalls: string[] = [];
  const releaseCalls: string[] = [];
  const failHeldCalls: Array<{ targetId: string; error: string }> = [];
  const engineSent: Array<{ method: string; params?: any }> = [];

  const emitBrowser = (event: string, params?: any) => {
    for (const h of [...(browserListeners.get(event) ?? [])]) h(params);
  };

  const engine: EngineCdp = {
    async send<T = unknown>(method: string, params?: any): Promise<T> {
      engineSent.push({ method, params });
      return {} as T;
    },
    on(event: string, handler: (params: any) => void) {
      let set = browserListeners.get(event);
      if (!set) {
        set = new Set();
        browserListeners.set(event, set);
      }
      set.add(handler);
      return () => {
        set!.delete(handler);
      };
    },
    onClose(handler: (reason: string) => void) {
      browserCloseHandlers.add(handler);
      return () => {
        browserCloseHandlers.delete(handler);
      };
    },
    async attach(targetId: string): Promise<CdpClient> {
      const t = targets.get(targetId);
      if (!t) throw new Error(`unknown target ${targetId}`);
      return t.cdp;
    },
    session: () => undefined,
  };

  const proxy: DesktopProxy = {
    async prepare() {},
    async fromAgent() {},
    onToAgent: () => () => {},
    engine: () => engine,
    hold(targetId: string) {
      held.add(targetId);
      holdCalls.push(targetId);
    },
    release(targetId: string) {
      held.delete(targetId);
      releaseCalls.push(targetId);
    },
    failHeld(targetId: string, error: string) {
      held.delete(targetId);
      failHeldCalls.push({ targetId, error });
    },
    onBeforeAgentCommand(h) {
      beforeAgentHandlers.add(h);
      return () => {
        beforeAgentHandlers.delete(h);
      };
    },
    close() {
      for (const h of [...browserCloseHandlers]) h('desktop_stopped');
    },
  };

  return {
    proxy,
    targets,
    held,
    holdCalls,
    releaseCalls,
    failHeldCalls,
    engineSent,
    addTarget(targetId: string, facts = cleanPage(), type = 'page') {
      const session = makeFakeTargetSession(facts);
      targets.set(targetId, session);
      emitBrowser('Target.targetCreated', { targetInfo: { targetId, type, url: facts.url } });
      return session;
    },
    destroyTarget(targetId: string) {
      emitBrowser('Target.targetDestroyed', { targetId });
      targets.get(targetId)?.close('target_destroyed');
    },
    triggerBeforeAgentCommand(targetId: string, method: string, sessionId = `s-${targetId}`) {
      for (const h of [...beforeAgentHandlers]) h({ targetId, method, sessionId });
    },
  };
}

interface DeferredTakeover {
  req: DesktopTakeoverRequest;
  cancelledWith: string[];
  resolve: (res: TakeoverResult) => void;
  reject: (err: Error) => void;
  emitLink: (sessionId?: string, url?: string) => void;
}

function makeTakeoverStub(autoLink = true) {
  const calls: DeferredTakeover[] = [];
  const startTakeover = vi.fn((req: DesktopTakeoverRequest) => {
    let resolve!: (res: TakeoverResult) => void;
    let reject!: (err: Error) => void;
    const p = new Promise<TakeoverResult>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    const cancelledWith: string[] = [];
    const control = {
      cancel(detail: string) {
        cancelledWith.push(detail);
        resolve({ status: 'cancelled', sessionId: 'sess-1', url: `${req.viewerBase}/sess-1`, durationS: 1, detail });
      },
    };
    const emitLink = (sessionId = `sess-${calls.length}`, url = `${req.viewerBase}/${sessionId}`) => {
      req.onLink({ sessionId, url }, control);
    };
    const entry: DeferredTakeover = { req, cancelledWith, resolve, reject, emitLink };
    calls.push(entry);
    if (autoLink) {
      queueMicrotask(() => emitLink(`sess-${calls.length}`, `${req.viewerBase}/sess-${calls.length}`));
    }
    return p;
  });
  return { calls, startTakeover };
}

const flush = async (ticks = 6) => {
  for (let i = 0; i < ticks; i++) {
    await new Promise((r) => setTimeout(r, 0));
  }
};

describe('attachDesktopGuard', () => {
  it('discovers page targets, ignores non-page targets, and holds nothing when there is no check', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_agent_key_123',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    expect(h.engineSent).toContainEqual({ method: 'Target.setDiscoverTargets', params: { discover: true } });

    // Non-page target is ignored
    h.addTarget('sw-1', cleanPage(), 'service_worker');
    const t1 = h.addTarget('t1', cleanPage());
    await flush();

    t1.emit('Page.loadEventFired');
    await flush();

    expect(h.holdCalls).toEqual([]);
    expect(h.held.size).toBe(0);
    expect(onNeedsYou).not.toHaveBeenCalled();
    expect(emitToAgent).not.toHaveBeenCalled();
    expect(tk.startTakeover).not.toHaveBeenCalled();
    expect(onResolved).not.toHaveBeenCalled();

    guard.dispose();
  });

  it('holds target, starts takeover with agent credential, calls onNeedsYou and emits human_check on Cloudflare interstitial', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_agent_secret_42',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    await flush();

    t1.emit('Page.loadEventFired');
    await flush();

    expect(h.held.has('t1')).toBe(true);
    expect(tk.startTakeover).toHaveBeenCalledTimes(1);
    expect(tk.calls[0]!.req).toMatchObject({
      targetId: 't1',
      credential: 'usk_agent_secret_42',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      site: 'shop.example',
      kind: 'challenge',
    });
    expect(onNeedsYou).toHaveBeenCalledWith({
      site: 'shop.example',
      kind: 'challenge',
      sessionId: 'sess-1',
    });
    expect(emitToAgent).toHaveBeenCalledWith({
      name: 'human_check',
      check: expect.objectContaining({
        kind: 'challenge',
        vendor: 'cloudflare',
        ruleId: 'cloudflare.interstitial',
        site: 'shop.example',
      }),
      viewerUrl: 'https://view.unstuck.sh/v/0.5.0/sess-1',
    });

    guard.dispose();
  });

  it('releases on done() when check is gone, and stays held on done() while check is still present', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    await flush();
    t1.emit('Page.loadEventFired');
    await flush();

    expect(h.held.has('t1')).toBe(true);

    // User clicks Done while Cloudflare interstitial is still present → stays held
    guard.done();
    await flush();

    expect(h.held.has('t1')).toBe(true);
    expect(h.releaseCalls).toEqual([]);
    expect(onResolved).not.toHaveBeenCalled();
    expect(tk.calls[0]!.cancelledWith).toEqual([]);

    // Now the check clears and user clicks Done → released + takeover cancelled
    t1.state.facts = cleanPage();
    guard.done();
    await flush();

    expect(h.held.has('t1')).toBe(false);
    expect(h.releaseCalls).toEqual(['t1']);
    expect(onResolved).toHaveBeenCalledTimes(1);
    expect(onResolved).toHaveBeenCalledWith({ outcome: 'done' });
    expect(tk.calls[0]!.cancelledWith).toEqual(['resolved_on_desktop']);

    guard.dispose();
  });

  it('calls failHeld and cancels takeover on cantSolve()', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    await flush();
    t1.emit('Page.loadEventFired');
    await flush();

    guard.cantSolve();
    await flush();

    expect(h.held.has('t1')).toBe(false);
    expect(h.failHeldCalls).toEqual([{ targetId: 't1', error: 'check_failed' }]);
    expect(onResolved).toHaveBeenCalledTimes(1);
    expect(onResolved).toHaveBeenCalledWith({ outcome: 'failed' });
    expect(tk.calls[0]!.cancelledWith).toEqual(['cant_solve']);

    // Calling done/cantSolve with no active check is a safe no-op
    guard.done();
    guard.cantSolve();
    await flush();
    expect(onResolved).toHaveBeenCalledTimes(1);

    guard.dispose();
  });

  it('handles takeover finishing (resolved with check gone -> release, resolved with check still there -> stays held, timeout/failure -> failHeld)', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    await flush();
    t1.emit('Page.loadEventFired');
    await flush();

    // Remote takeover resolves while page is now clean -> release
    t1.state.facts = cleanPage();
    tk.calls[0]!.resolve({ status: 'resolved', sessionId: 'sess-1', url: 'https://view.unstuck.sh/v/0.5.0/sess-1', durationS: 4 });
    await flush();

    expect(h.held.has('t1')).toBe(false);
    expect(h.releaseCalls).toEqual(['t1']);
    expect(onResolved).toHaveBeenLastCalledWith({ outcome: 'done' });

    // Second check: takeover times out -> failHeld
    t1.state.facts = cfInterstitial();
    t1.emit('Page.navigatedWithinDocument');
    await flush();

    expect(h.held.has('t1')).toBe(true);
    tk.calls[1]!.resolve({ status: 'timed_out', sessionId: 'sess-2', url: 'https://view.unstuck.sh/v/0.5.0/sess-2', durationS: 600 });
    await flush();

    expect(h.held.has('t1')).toBe(false);
    expect(h.failHeldCalls).toEqual([{ targetId: 't1', error: 'check_failed' }]);
    expect(onResolved).toHaveBeenLastCalledWith({ outcome: 'failed' });

    // Third check: takeover rejects -> failHeld
    t1.emit('Page.loadEventFired');
    await flush();
    tk.calls[2]!.reject(new Error('relay_disconnected'));
    await flush();

    expect(h.held.has('t1')).toBe(false);
    expect(h.failHeldCalls).toHaveLength(2);
    expect(onResolved).toHaveBeenLastCalledWith({ outcome: 'failed' });

    // Fourth check: takeover resolves but check is still there -> stays held until done() with clean page
    t1.emit('Page.loadEventFired');
    await flush();
    tk.calls[3]!.resolve({ status: 'resolved', sessionId: 'sess-4', url: 'https://view.unstuck.sh/v/0.5.0/sess-4', durationS: 2 });
    await flush();
    expect(h.held.has('t1')).toBe(true);

    t1.state.facts = cleanPage();
    guard.done();
    await flush();
    expect(h.held.has('t1')).toBe(false);

    guard.dispose();
  });

  it('lets a second target keep working while the first target is held', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial('https://blocked.example/'));
    const t2 = h.addTarget('t2', cleanPage({ url: 'https://ok.example/' }));
    await flush();

    t1.emit('Page.loadEventFired');
    await flush();
    expect(h.held.has('t1')).toBe(true);

    // Second target loads and receives Input.* cleanly without staying held
    t2.emit('Page.loadEventFired');
    await flush();
    expect(h.held.has('t2')).toBe(false);

    h.triggerBeforeAgentCommand('t2', 'Input.dispatchMouseEvent');
    await flush();
    expect(h.held.has('t2')).toBe(false);
    expect(h.held.has('t1')).toBe(true);

    guard.dispose();
  });

  it('enforces the hourly person-check limit: fails held with check_failed and starts no takeover', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();
    let nowMs = 1_000_000;

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      now: () => nowMs,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    await flush();

    // Exhaust the default hourly limit (10 person-checks per hour)
    for (let i = 0; i < 10; i++) {
      t1.state.facts = cfInterstitial();
      t1.emit('Page.loadEventFired');
      await flush();
      expect(tk.startTakeover).toHaveBeenCalledTimes(i + 1);
      t1.state.facts = cleanPage();
      guard.done();
      await flush();
    }

    // 11th check within the same hour -> failHeld('check_failed') and NO takeover
    onNeedsYou.mockClear();
    emitToAgent.mockClear();
    onResolved.mockClear();

    t1.state.facts = cfInterstitial();
    t1.emit('Page.loadEventFired');
    await flush();

    expect(tk.startTakeover).toHaveBeenCalledTimes(10);
    expect(h.failHeldCalls).toEqual([{ targetId: 't1', error: 'check_failed' }]);
    expect(h.held.has('t1')).toBe(false);
    expect(onNeedsYou).not.toHaveBeenCalled();
    expect(emitToAgent).not.toHaveBeenCalled();
    expect(onResolved).toHaveBeenCalledWith({ outcome: 'failed' });

    // After 1 hour passes, a new check is allowed again
    nowMs += 3_600_001;
    t1.emit('Page.loadEventFired');
    await flush();
    expect(tk.startTakeover).toHaveBeenCalledTimes(11);
    expect(h.held.has('t1')).toBe(true);

    guard.dispose();
  });

  it('holds the first Input.* after a load until the check returns, then releases on real DesktopProxy', async () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const pipe = new PipeCdp(toChrome, fromChrome);
    const sentToChrome: any[] = [];
    let buf = Buffer.alloc(0);
    toChrome.on('data', (chunk: Buffer) => {
      buf = Buffer.concat([buf, chunk]);
      let idx: number;
      while ((idx = buf.indexOf(0)) !== -1) {
        const frame = buf.subarray(0, idx);
        buf = buf.subarray(idx + 1);
        if (frame.length > 0) {
          const msg = JSON.parse(frame.toString('utf8'));
          sentToChrome.push(msg);
          if (msg.sessionId === 'eng-s1') {
            if (msg.method === 'Page.getFrameTree') {
              sendFromChrome({ id: msg.id, result: { frameTree: { frame: { id: 'MAIN' } } } });
            } else {
              sendFromChrome({ id: msg.id, result: {} });
            }
          }
        }
      }
    });
    const sendFromChrome = (msg: object) => fromChrome.write(`${JSON.stringify(msg)}\0`);

    const proxy = createDesktopProxy({
      chrome: pipe,
      downloadsDir: '/tmp/dl',
      allowPrivate: false,
      lookup: async () => [{ address: '93.184.216.34' }],
    });

    let resolveDetect!: (v: HumanCheck | null) => void;
    const detect = vi.fn(
      () =>
        new Promise<HumanCheck | null>((r) => {
          resolveDetect = r;
        }),
    );

    const guard = attachDesktopGuard({
      proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou: vi.fn(),
      onResolved: vi.fn(),
      emitToAgent: vi.fn(),
      detect,
      startTakeover: makeTakeoverStub().startTakeover,
    });

    // Respond to engine Target.setDiscoverTargets
    await flush(2);
    const discoverCmd = sentToChrome.find((m) => m.method === 'Target.setDiscoverTargets');
    expect(discoverCmd).toBeDefined();
    sendFromChrome({ id: discoverCmd.id, result: {} });

    // Agent attaches to target t1
    const agentAttachP = proxy.fromAgent({ id: 1, method: 'Target.attachToTarget', params: { targetId: 't1', flatten: true } });
    await flush(2);
    const agentAttachCmd = sentToChrome.find((m) => m.method === 'Target.attachToTarget');
    sendFromChrome({ id: agentAttachCmd.id, result: { sessionId: 'agent-s1' } });
    await agentAttachP;

    // Chrome announces targetCreated for t1 -> engine attaches
    sendFromChrome({ method: 'Target.targetCreated', params: { targetInfo: { targetId: 't1', type: 'page', url: 'https://shop.example/' } } });
    await flush(2);
    const engAttachCmd = sentToChrome.filter((m) => m.method === 'Target.attachToTarget')[1];
    sendFromChrome({ id: engAttachCmd.id, result: { sessionId: 'eng-s1' } });
    await flush(4);

    // Agent sends first Input.* after target load before any check has completed
    await proxy.fromAgent({ id: 2, sessionId: 'agent-s1', method: 'Input.dispatchMouseEvent', params: { type: 'mousePressed', x: 10, y: 10 } });
    // Must NOT have been forwarded to Chrome yet while detect() is pending
    expect(sentToChrome.filter((m) => m.method === 'Input.dispatchMouseEvent')).toHaveLength(0);
    expect(detect).toHaveBeenCalledTimes(1);

    // Check returns null -> held Input.* is released and forwarded to Chrome
    resolveDetect(null);
    await flush();
    expect(sentToChrome.filter((m) => m.method === 'Input.dispatchMouseEvent')).toHaveLength(1);

    // Second Input.* is forwarded immediately without calling detect again
    await proxy.fromAgent({ id: 3, sessionId: 'agent-s1', method: 'Input.dispatchMouseEvent', params: { type: 'mouseReleased', x: 10, y: 10 } });
    expect(sentToChrome.filter((m) => m.method === 'Input.dispatchMouseEvent')).toHaveLength(2);
    expect(detect).toHaveBeenCalledTimes(1);

    guard.dispose();
    proxy.close('desktop_stopped');
  });

  it('detects cf-mitigated header and approval prompts, and cleans up on target destruction', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cleanPage());
    await flush();

    // Main document arrives with cf-mitigated: challenge header
    t1.emit('Network.responseReceived', {
      type: 'Document',
      frameId: 'MAIN',
      response: { url: 'https://shop.example/', status: 403, headers: { 'cf-mitigated': 'challenge' } },
    });
    t1.emit('Page.loadEventFired');
    await flush();

    expect(h.held.has('t1')).toBe(true);
    expect(onNeedsYou).toHaveBeenCalledWith({ site: 'shop.example', kind: 'challenge', sessionId: 'sess-1' });

    // Destroying target while held cancels takeover and fails held
    h.destroyTarget('t1');
    await flush();

    expect(tk.calls[0]!.cancelledWith).toEqual(['target_closed']);
    expect(h.failHeldCalls).toEqual([{ targetId: 't1', error: 'check_failed' }]);
    expect(onResolved).toHaveBeenCalledWith({ outcome: 'failed' });

    // Approval prompt opens takeover in approval mode
    const t2 = h.addTarget('t2', approvalPage());
    await flush();
    t2.emit('Page.loadEventFired');
    await flush();

    expect(tk.calls[1]!.req.mode).toBe('approval');
    expect(onNeedsYou).toHaveBeenLastCalledWith({ site: 'auth.example', kind: 'approval', sessionId: 'sess-2' });

    guard.dispose();
    expect(tk.calls[1]!.cancelledWith).toEqual(['disposed']);
    // Second dispose is a safe no-op
    guard.dispose();
  });

  it('wires default takeover through Engine, Transport, and CloudAlerter and closes on dispose', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const alerter = vi.fn(async () => ({ delivered: 1 as const }));
    const published: Array<{ sessionId: string; mode?: string }> = [];
    const closeTransport = vi.fn(async () => {});

    const transport: Transport = {
      async publish(sessionId, opts) {
        published.push({ sessionId, mode: opts.mode });
        return { baseUrl: `https://view.unstuck.sh/v/0.5.0/s/${sessionId}` };
      },
      onConnection() {},
      async unpublish() {},
      close: closeTransport,
    };

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_live_key',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      transport,
      alerter,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    await flush();
    t1.emit('Page.loadEventFired');
    await flush(10);

    expect(h.held.has('t1')).toBe(true);
    expect(published).toHaveLength(1);
    const sid = published[0]!.sessionId;
    expect(alerter).toHaveBeenCalledTimes(1);
    expect(onNeedsYou).toHaveBeenCalledWith({ site: 'shop.example', kind: 'challenge', sessionId: sid });
    expect(emitToAgent).toHaveBeenCalledWith({
      name: 'human_check',
      check: expect.objectContaining({ ruleId: 'cloudflare.interstitial' }),
      viewerUrl: expect.stringContaining(`https://view.unstuck.sh/v/0.5.0/s/${sid}`),
    });

    guard.dispose();
    await flush(6);
    expect(closeTransport).toHaveBeenCalledTimes(1);
  });

  it('handles pre-Input check finding a challenge, main-frame navigation re-arming, late onLink after cantSolve, and attach failures', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub(false); // manual link emission

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      startTakeover: tk.startTakeover,
      widgetGraceMs: 0,
    });

    const t1 = h.addTarget('t1', cleanPage());
    await flush();

    // Non-Input command is ignored by pre-Input hook
    h.triggerBeforeAgentCommand('t1', 'Runtime.evaluate');
    expect(h.holdCalls).toEqual([]);

    // First Input.* holds, runs check, releases on clean page
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchMouseEvent');
    expect(h.held.has('t1')).toBe(true);
    await flush();
    expect(h.held.has('t1')).toBe(false);

    // Subframe navigation does NOT re-arm pre-Input check
    t1.emit('Page.frameNavigated', { frame: { id: 'SUB', parentId: 'MAIN' } });
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchMouseEvent');
    expect(h.held.has('t1')).toBe(false);

    // Main-frame navigation DOES re-arm pre-Input check; if check is present, stays held and opens takeover
    t1.state.facts = cfInterstitial();
    t1.emit('Page.frameNavigated', { frame: { id: 'MAIN' } });
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchKeyEvent');
    expect(h.held.has('t1')).toBe(true);
    await flush();

    expect(tk.startTakeover).toHaveBeenCalledTimes(1);
    // cantSolve() before onLink arrives -> late onLink cancels control immediately and does not call onNeedsYou
    guard.cantSolve();
    tk.calls[0]!.emitLink('sess-late');
    await flush();

    expect(onNeedsYou).not.toHaveBeenCalled();
    expect(tk.calls[0]!.cancelledWith).toEqual(['settled']);
    expect(onResolved).toHaveBeenCalledWith({ outcome: 'failed' });

    // Unknown target attach failure is swallowed cleanly
    const brokenAttach = vi.spyOn(h.proxy.engine(), 'attach').mockRejectedValueOnce(new Error('gone'));
    h.addTarget('t-broken', cleanPage());
    await flush();
    expect(brokenAttach).toHaveBeenCalledWith('t-broken');

    guard.dispose();
  });

  it('deduplicates concurrent checks, ignores loads while held, coalesces re-entrant done(), and stops attach on dispose', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    let resolveDetect!: (v: HumanCheck | null) => void;
    const detect = vi.fn(
      () =>
        new Promise<HumanCheck | null>((r) => {
          resolveDetect = r;
        }),
    );

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      detect,
      startTakeover: tk.startTakeover,
    });

    const t1 = h.addTarget('t1', cleanPage());
    await flush();

    // Load starts detect, Input.* arrives while detect is still in flight -> shares same detect call
    t1.emit('Page.loadEventFired');
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchMouseEvent');
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchKeyEvent');
    expect(detect).toHaveBeenCalledTimes(1);
    expect(h.held.has('t1')).toBe(true);

    // Detect returns a challenge -> opens takeover; subsequent load/Input while active are ignored
    const check: HumanCheck = {
      kind: 'challenge',
      vendor: 'cloudflare',
      ruleId: 'cloudflare.interstitial',
      evidence: ['title "Just a moment..."'],
      url: 'https://shop.example/',
      site: 'shop.example',
    };
    resolveDetect(check);
    await flush();
    expect(tk.startTakeover).toHaveBeenCalledTimes(1);

    t1.emit('Page.loadEventFired');
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchMouseEvent');
    expect(detect).toHaveBeenCalledTimes(1);

    // Re-entrant done() while recheck is pending coalesces into one detect call
    guard.done();
    guard.done();
    expect(detect).toHaveBeenCalledTimes(2);
    resolveDetect(null);
    await flush();
    expect(h.held.has('t1')).toBe(false);
    expect(onResolved).toHaveBeenCalledWith({ outcome: 'done' });

    // Duplicate targetCreated for already-attached target is ignored, and destroying an unknown target is a no-op
    h.addTarget('t1', cleanPage());
    h.destroyTarget('non-existent');

    // Target session closing directly (without Target.targetDestroyed) also cleans up
    t1.close('detached');
    expect(h.held.has('t1')).toBe(false);

    // Disposing mid-attach cleans up tracker without registering target
    const pendingT3 = makeFakeTargetSession(cleanPage());
    let resolveTree!: (v: any) => void;
    const origPendingSend = pendingT3.cdp.send.bind(pendingT3.cdp);
    pendingT3.cdp.send = <T = unknown>(method: string, params?: any) => {
      if (method === 'Page.getFrameTree') {
        return new Promise<T>((r) => {
          resolveTree = r;
        });
      }
      return origPendingSend<T>(method, params);
    };
    h.targets.set('t3', pendingT3);
    vi.spyOn(h.targets, 'set').mockImplementationOnce(() => h.targets);
    h.addTarget('t3', cleanPage());
    await flush(2);
    guard.dispose();
    resolveTree({ frameTree: { frame: { id: 'MAIN' } } });
    await flush();
  });

  it('prevents duplicate takeovers and dead-target takeovers during limiter.tryStart() yield', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    const check: HumanCheck = {
      kind: 'challenge',
      vendor: 'cloudflare',
      ruleId: 'cloudflare.interstitial',
      evidence: ['title "Just a moment..."'],
      url: 'https://shop.example/',
      site: 'shop.example',
    };
    const detect = vi.fn(async () => check);

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      detect,
      startTakeover: tk.startTakeover,
      maxRescuesPerHour: 2,
    });

    const t1 = h.addTarget('t1', cfInterstitial());
    const t2 = h.addTarget('t2', cfInterstitial());
    await flush();

    // Trigger load on t1; after one microtask detect() has resolved and startCheck() is yielded at await limiter.tryStart()
    t1.emit('Page.loadEventFired');
    await Promise.resolve();
    // Second load during limiter.tryStart() must coalesce with in-flight checking, not re-detect or double-consume quota
    t1.emit('Page.loadEventFired');
    await flush();

    expect(detect).toHaveBeenCalledTimes(1);
    expect(tk.startTakeover).toHaveBeenCalledTimes(1);

    // Trigger load on t2, then destroy t2 while startCheck() is yielded at await limiter.tryStart()
    t2.emit('Page.loadEventFired');
    await Promise.resolve();
    expect(h.held.has('t2')).toBe(true);
    h.destroyTarget('t2');
    await flush();

    // Held commands on t2 were failed with check_failed and no takeover was started for t2
    expect(h.held.has('t2')).toBe(false);
    expect(h.failHeldCalls).toContainEqual({ targetId: 't2', error: 'check_failed' });
    expect(tk.startTakeover).toHaveBeenCalledTimes(1);

    guard.dispose();
  });

  it('fails held pre-Input commands with check_failed if target is destroyed mid-detect', async () => {
    const h = makeFakeProxy();
    const onNeedsYou = vi.fn();
    const onResolved = vi.fn();
    const emitToAgent = vi.fn();
    const tk = makeTakeoverStub();

    let resolveDetect!: (v: HumanCheck | null) => void;
    const detect = vi.fn(
      () =>
        new Promise<HumanCheck | null>((r) => {
          resolveDetect = r;
        }),
    );

    const guard = attachDesktopGuard({
      proxy: h.proxy,
      credential: 'usk_cred',
      relayUrl: 'wss://relay.unstuck.sh',
      viewerBase: 'https://view.unstuck.sh/v/0.5.0',
      onNeedsYou,
      onResolved,
      emitToAgent,
      detect,
      startTakeover: tk.startTakeover,
    });

    h.addTarget('t1', cleanPage());
    await flush();

    // First Input.* holds target while detect() is pending (not yet in activeChecks)
    h.triggerBeforeAgentCommand('t1', 'Input.dispatchMouseEvent');
    expect(h.held.has('t1')).toBe(true);
    expect(detect).toHaveBeenCalledTimes(1);

    // Target is destroyed before detect() resolves -> queued Input.* must be failed with check_failed
    h.destroyTarget('t1');
    expect(h.held.has('t1')).toBe(false);
    expect(h.failHeldCalls).toEqual([{ targetId: 't1', error: 'check_failed' }]);

    // Even if detect() later resolves with a check, no takeover or hold happens
    resolveDetect({
      kind: 'challenge',
      vendor: 'cloudflare',
      ruleId: 'cloudflare.interstitial',
      evidence: ['title "Just a moment..."'],
      url: 'https://shop.example/',
      site: 'shop.example',
    });
    await flush();

    expect(tk.startTakeover).not.toHaveBeenCalled();
    expect(h.held.has('t1')).toBe(false);

    guard.dispose();
  });
});
