import { describe, expect, it, vi } from 'vitest';
import {
  MAX_ACTIVITY_ENTRIES,
  createInitialState,
  createSidecarBridge,
  createTauriTransport,
  isSidecarEvent,
  reduceSidecarEvent,
  type AppToSidecar,
  type SidecarToApp,
  type SidecarTransport,
  type TauriIpcDeps,
} from '../src/bridge';

function createFakeTransport() {
  const sent: AppToSidecar[] = [];
  let handler: ((event: SidecarToApp) => void) | null = null;
  const unlisten = vi.fn(() => {
    handler = null;
  });

  const transport: SidecarTransport = {
    async send(cmd) {
      sent.push(cmd);
    },
    async listen(h) {
      handler = h;
      return unlisten;
    },
  };

  return {
    transport,
    sent,
    unlisten,
    emit(event: SidecarToApp) {
      handler?.(event);
    },
  };
}

describe('isSidecarEvent', () => {
  it('accepts all valid SidecarToApp payloads', () => {
    const valid: SidecarToApp[] = [
      { t: 'status', state: 'ready' },
      {
        t: 'status',
        state: 'agent',
        agent: {
          keyName: 'Claude',
          profileId: 'default',
          profileName: 'Default',
          site: 'example.com',
          tabs: [{ id: 'tab-1', title: 'Example', url: 'https://example.com' }],
        },
      },
      { t: 'profiles', profiles: [{ id: 'default', name: 'Default', isDefault: true, active: false }] },
      { t: 'profile_sites', id: 'default', sites: [{ domain: 'github.com', cookieCount: 2 }] },
      { t: 'approve_request', sessionId: 'sess-1', keyId: 'key_1', keyName: 'Claude', keyHint: 'usk_ab12', profileId: 'default', profileName: 'Default' },
      { t: 'needs_you', site: 'bank.example', kind: '2fa' },
      { t: 'activity', at: 1700000000000, text: 'Opened example.com' },
      { t: 'error', error: 'auth_revoked', detail: 'token expired' },
      { t: 'error', error: 'profile_error' },
      { t: 'always_allowed', keyId: 'key_1', keyHint: 'usk_ab12', keyName: 'Claude', profileId: 'default', profileName: 'Default' },
    ];
    for (const msg of valid) {
      expect(isSidecarEvent(msg)).toBe(true);
    }
  });

  it('rejects malformed payloads', () => {
    expect(isSidecarEvent(null)).toBe(false);
    expect(isSidecarEvent('status')).toBe(false);
    expect(isSidecarEvent([])).toBe(false);
    expect(isSidecarEvent({ t: 'unknown' })).toBe(false);
    expect(isSidecarEvent({ t: 'status', state: 'bogus' })).toBe(false);
    expect(isSidecarEvent({ t: 'status', state: 'agent', agent: null })).toBe(false);
    expect(isSidecarEvent({ t: 'status', state: 'agent', agent: { keyName: 1, profileId: 'a', profileName: 'b' } })).toBe(false);
    expect(
      isSidecarEvent({ t: 'status', state: 'agent', agent: { keyName: 'a', profileId: 'b', profileName: 'c', site: 42 } }),
    ).toBe(false);
    expect(
      isSidecarEvent({
        t: 'status',
        state: 'agent',
        agent: { keyName: 'a', profileId: 'b', profileName: 'c', tabs: [{ id: '1', title: 2, url: 'x' }] },
      }),
    ).toBe(false);
    expect(isSidecarEvent({ t: 'profiles', profiles: [{ id: '1' }] })).toBe(false);
    expect(isSidecarEvent({ t: 'profile_sites', id: '', sites: [] })).toBe(false);
    expect(isSidecarEvent({ t: 'profile_sites', id: 'default', sites: [{ domain: 'x.com', cookieCount: -1 }] })).toBe(false);
    expect(isSidecarEvent({ t: 'approval_closed', sessionId: 's' })).toBe(true);
    expect(isSidecarEvent({ t: 'approval_closed' })).toBe(false);
    expect(isSidecarEvent({ t: 'approve_request', sessionId: '', keyName: 'a', keyHint: 'b', profileName: 'c' })).toBe(false);
    expect(isSidecarEvent({ t: 'needs_you', site: 'x', kind: 'unknown' })).toBe(false);
    expect(isSidecarEvent({ t: 'activity', at: 'now', text: 'hi' })).toBe(false);
    expect(isSidecarEvent({ t: 'error', error: 'not_a_real_error' })).toBe(false);
    expect(isSidecarEvent({ t: 'error', error: 'auth_revoked', detail: 123 })).toBe(false);
    expect(isSidecarEvent({ t: 'always_allowed', keyHint: 123 })).toBe(false);
    // Old hint-only events are refused: grants are per key id and profile.
    expect(isSidecarEvent({ t: 'always_allowed', keyHint: 'ab12' })).toBe(false);
    expect(isSidecarEvent({ t: 'always_allowed', keyId: 'k', keyHint: 'ab12', keyName: 'n', profileId: '', profileName: 'p' })).toBe(false);
    expect(isSidecarEvent({ t: 'approve_request', sessionId: 's', keyName: 'a', keyHint: 'b', profileName: 'c' })).toBe(false);
  });
});

describe('reduceSidecarEvent', () => {
  it('drops a waiting approval when the engine stops, not on other errors', () => {
    const waiting = reduceSidecarEvent(createInitialState(), {
      t: 'approve_request',
      sessionId: 's1',
      keyId: 'k',
      keyName: 'Agent',
      keyHint: 'ab12',
      profileId: 'agent',
      profileName: 'Agent',
    });
    expect(reduceSidecarEvent(waiting, { t: 'error', error: 'profile_error' }).pendingApproval?.sessionId).toBe('s1');
    expect(reduceSidecarEvent(waiting, { t: 'error', error: 'engine_failed' }).pendingApproval).toBeNull();
  });

  it('maps status transitions and clears stale prompts/errors appropriately', () => {
    let state = createInitialState();
    state = reduceSidecarEvent(state, { t: 'error', error: 'desktop_offline', detail: 'reconnecting' });
    state = reduceSidecarEvent(state, {
      t: 'approve_request',
      sessionId: 's1',
      keyId: 'key_x',
      keyName: 'Agent',
      keyHint: 'usk_1234',
      profileId: 'default',
      profileName: 'Default',
    });

    state = reduceSidecarEvent(state, { t: 'status', state: 'ready' });
    expect(state.status).toBe('ready');
    expect(state.agent).toBeNull();
    expect(state.lastError).toBeNull();
    expect(state.pendingApproval?.sessionId).toBe('s1');

    // Only the request that is over goes away.
    state = reduceSidecarEvent(state, { t: 'approval_closed', sessionId: 's0' });
    expect(state.pendingApproval?.sessionId).toBe('s1');
    state = reduceSidecarEvent(state, { t: 'approval_closed', sessionId: 's1' });
    expect(state.pendingApproval).toBeNull();

    state = reduceSidecarEvent(state, {
      t: 'status',
      state: 'agent',
      agent: { keyName: 'Agent', profileId: 'p1', profileName: 'Work', site: 'github.com' },
    });
    expect(state.status).toBe('agent');
    expect(state.agent?.site).toBe('github.com');

    state = reduceSidecarEvent(state, { t: 'needs_you', site: 'github.com', kind: 'login' });
    expect(state.status).toBe('needs_you');
    expect(state.needsYou).toEqual({ site: 'github.com', kind: 'login' });

    // Staying in needs_you preserves the prompt
    state = reduceSidecarEvent(state, {
      t: 'status',
      state: 'needs_you',
      agent: { keyName: 'Agent', profileId: 'p1', profileName: 'Work' },
    });
    expect(state.needsYou).toEqual({ site: 'github.com', kind: 'login' });

    // Going offline clears pendingApproval and needsYou, preserves error
    state = reduceSidecarEvent(state, { t: 'error', error: 'auth_revoked' });
    state = reduceSidecarEvent(state, { t: 'status', state: 'offline' });
    expect(state.status).toBe('offline');
    expect(state.needsYou).toBeNull();
    expect(state.pendingApproval).toBeNull();
    expect(state.lastError).toEqual({ error: 'auth_revoked' });
  });

  it('keeps an engine failure until the engine reports again', () => {
    const failed = { t: 'error', error: 'engine_failed', detail: 'exit code 1' } as const;
    expect(isSidecarEvent(failed)).toBe(true);
    const broken = reduceSidecarEvent(createInitialState(), failed);
    expect(broken.lastError).toEqual({ error: 'engine_failed', detail: 'exit code 1' });

    // A running engine answers with profiles or a status, even when its relay is unreachable.
    expect(reduceSidecarEvent(broken, { t: 'profiles', profiles: [] }).lastError).toBeNull();
    expect(reduceSidecarEvent(broken, { t: 'status', state: 'offline' }).lastError).toBeNull();
    // Profiles don't clear other errors.
    const profileError = reduceSidecarEvent(createInitialState(), { t: 'error', error: 'profile_error' });
    expect(reduceSidecarEvent(profileError, { t: 'profiles', profiles: [] }).lastError).toEqual({ error: 'profile_error' });
  });

  it('updates profiles, deduplicates always_allowed hints, and bounds activity log', () => {
    let state = createInitialState();
    state = reduceSidecarEvent(state, {
      t: 'profiles',
      profiles: [
        { id: 'default', name: 'Default', isDefault: true, active: true },
        { id: 'work', name: 'Work', isDefault: false, active: false },
      ],
    });
    expect(state.profiles).toHaveLength(2);

    state = reduceSidecarEvent(state, {
      t: 'profile_sites',
      id: 'work',
      sites: [{ domain: 'github.com', cookieCount: 3 }],
    });
    expect(state.profileSitesById.work).toEqual([{ domain: 'github.com', cookieCount: 3 }]);

    const grant = { keyId: 'k1', keyHint: '1111', keyName: 'Claude', profileId: 'work', profileName: 'Work' };
    state = reduceSidecarEvent(state, { t: 'always_allowed', ...grant });
    const sameRef = reduceSidecarEvent(state, { t: 'always_allowed', ...grant });
    expect(sameRef).toBe(state);
    // Same key on another profile is a separate grant.
    state = reduceSidecarEvent(state, { t: 'always_allowed', ...grant, profileId: 'personal', profileName: 'Personal' });
    expect(state.alwaysAllowed).toEqual([grant, { ...grant, profileId: 'personal', profileName: 'Personal' }]);

    for (let i = 0; i < MAX_ACTIVITY_ENTRIES + 5; i++) {
      state = reduceSidecarEvent(state, { t: 'activity', at: i, text: `step-${i}` });
    }
    expect(state.activity).toHaveLength(MAX_ACTIVITY_ENTRIES);
    expect(state.activity[0]).toEqual({ at: 5, text: 'step-5' });
    expect(state.activity[MAX_ACTIVITY_ENTRIES - 1]).toEqual({
      at: MAX_ACTIVITY_ENTRIES + 4,
      text: `step-${MAX_ACTIVITY_ENTRIES + 4}`,
    });
  });
});

describe('createTauriTransport', () => {
  it('invokes sidecar_send and filters incoming sidecar events', async () => {
    const invokeSpy = vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => undefined);
    const holder: { cb: ((e: { payload: unknown }) => void) | null } = { cb: null };
    const unlisten = vi.fn();
    const listenSpy = vi.fn(async (_event: string, cb: (e: { payload: unknown }) => void) => {
      holder.cb = cb;
      return unlisten;
    });

    const deps: TauriIpcDeps = {
      invoke: async <T = unknown>(cmd: string, args?: Record<string, unknown>) => {
        await invokeSpy(cmd, args);
        return undefined as T;
      },
      listen: async <T = unknown>(event: string, handler: (event: { payload: T }) => void) =>
        listenSpy(event, handler as (e: { payload: unknown }) => void),
    };

    const transport = createTauriTransport(deps);
    await transport.send({ t: 'stop_agent' });
    expect(invokeSpy).toHaveBeenCalledWith('sidecar_send', { cmd: { t: 'stop_agent' } });

    const received: SidecarToApp[] = [];
    const off = await transport.listen((ev) => received.push(ev));
    expect(listenSpy).toHaveBeenCalledWith('sidecar', expect.any(Function));

    holder.cb?.({ payload: { t: 'invalid' } });
    holder.cb?.({ payload: { t: 'status', state: 'ready' } });
    expect(received).toEqual([{ t: 'status', state: 'ready' }]);

    off();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});

describe('createSidecarBridge', () => {
  it('subscribes to events, notifies listeners, and sends helper commands', async () => {
    const fake = createFakeTransport();
    const bridge = createSidecarBridge(fake.transport);
    const states: string[] = [];
    const unsubscribe = bridge.subscribe((s) => states.push(s.status));

    await bridge.start();
    // Second start() is a no-op
    await bridge.start();

    fake.emit({ t: 'status', state: 'ready' });
    expect(bridge.getState().status).toBe('ready');
    expect(states).toEqual(['ready']);

    fake.emit({
      t: 'approve_request',
      sessionId: 'sess-9',
      keyId: 'key_x',
      keyName: 'Cursor',
      keyHint: 'usk_9999',
      profileId: 'default',
      profileName: 'Default',
    });
    await bridge.approve('sess-9', 'once');
    expect(bridge.getState().pendingApproval).toBeNull();
    expect(fake.sent).toContainEqual({ t: 'approve', sessionId: 'sess-9', decision: 'once' });

    // Approving a non-matching sessionId still sends without clobbering state
    await bridge.approve('other', 'deny');
    expect(fake.sent).toContainEqual({ t: 'approve', sessionId: 'other', decision: 'deny' });

    await bridge.stopAgent();
    await bridge.openAgentBrowser();
    await bridge.openAgentBrowser('work');
    await bridge.listProfileSites('work');
    await bridge.clearProfileSite('work', 'github.com');
    await bridge.send({ t: 'profile_list' });

    fake.emit({ t: 'needs_you', site: 'stripe.com', kind: 'challenge' });
    await bridge.answerNeedsYou('done');
    expect(bridge.getState().needsYou).toBeNull();

    fake.emit({ t: 'error', error: 'profile_error', detail: 'locked' });
    expect(bridge.getState().lastError).toEqual({ error: 'profile_error', detail: 'locked' });
    bridge.dismissError();
    expect(bridge.getState().lastError).toBeNull();
    // Second dismissError() is a no-op
    bridge.dismissError();

    expect(fake.sent).toEqual([
      { t: 'approve', sessionId: 'sess-9', decision: 'once' },
      { t: 'approve', sessionId: 'other', decision: 'deny' },
      { t: 'stop_agent' },
      { t: 'open_agent_browser' },
      { t: 'open_agent_browser', profileId: 'work' },
      { t: 'profile_sites', id: 'work' },
      { t: 'profile_clear_site', id: 'work', domain: 'github.com' },
      { t: 'profile_list' },
      { t: 'needs_you_answer', outcome: 'done' },
    ]);

    unsubscribe();
    bridge.stop();
    // Second stop() is a no-op
    bridge.stop();
    expect(fake.unlisten).toHaveBeenCalledTimes(1);
  });

  it('cleans up an in-flight start() listener if stop() is called before listen resolves', async () => {
    const resolvers: Array<() => void> = [];
    const unlistenSpies = [vi.fn(), vi.fn()];
    const activeHandlers = new Set<(event: SidecarToApp) => void>();

    const transport: SidecarTransport = {
      async send() {},
      listen(handler) {
        const idx = resolvers.length;
        const off = unlistenSpies[idx]!;
        activeHandlers.add(handler);
        return new Promise<() => void>((resolve) => {
          resolvers.push(() => {
            resolve(() => {
              activeHandlers.delete(handler);
              off();
            });
          });
        });
      },
    };

    const bridge = createSidecarBridge(transport);
    // Simulate React StrictMode: mount (start) -> immediate unmount (stop) -> remount (start)
    const firstStart = bridge.start();
    bridge.stop();
    const secondStart = bridge.start();

    // First listen resolves after stop() + second start() -> must immediately unlisten
    resolvers[0]!();
    await firstStart;
    expect(unlistenSpies[0]).toHaveBeenCalledTimes(1);
    expect(activeHandlers.size).toBe(1);

    // Second listen resolves -> remains active
    resolvers[1]!();
    await secondStart;
    expect(unlistenSpies[1]).not.toHaveBeenCalled();
    expect(activeHandlers.size).toBe(1);

    // Stopping cleans up the second listener
    bridge.stop();
    expect(unlistenSpies[1]).toHaveBeenCalledTimes(1);
    expect(activeHandlers.size).toBe(0);
  });
});

describe('state reported before the window listened', () => {
  it('applies the snapshot of the latest profiles and status once listening (the engine may report first)', async () => {
    const fake = createFakeTransport();
    const transport: SidecarTransport = {
      ...fake.transport,
      snapshot: async () => [
        { t: 'profiles', profiles: [{ id: 'agent', name: 'Agent', isDefault: true, active: false }] },
        { t: 'status', state: 'ready' },
      ],
    };
    const bridge = createSidecarBridge(transport);
    await bridge.start();
    expect(bridge.getState().status).toBe('ready');
    expect(bridge.getState().profiles.map((p) => p.name)).toEqual(['Agent']);
  });

  it('a transport without snapshot still starts', async () => {
    const bridge = createSidecarBridge(createFakeTransport().transport);
    await bridge.start();
    expect(bridge.getState().profiles).toEqual([]);
  });

  it('the Tauri transport reads the snapshot from Rust and drops anything malformed', async () => {
    const invoke = vi.fn(async (cmd: string) => (cmd === 'sidecar_snapshot' ? [{ t: 'status', state: 'agent' }, { nope: 1 }] : null));
    const transport = createTauriTransport({ invoke: invoke as never, listen: async () => () => {} });
    expect(await transport.snapshot!()).toEqual([{ t: 'status', state: 'agent' }]);
    expect(invoke).toHaveBeenCalledWith('sidecar_snapshot');
  });
});
