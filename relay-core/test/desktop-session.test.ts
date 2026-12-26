import { describe, it, expect, beforeEach } from 'vitest';
import {
  DESKTOP_LIMITS,
  RELAY_CLOSE,
  parseRelayToDesktopAgent,
} from '@velmlabs/unstuck-protocol';
import {
  DesktopHub,
  type DesktopAgentGrant,
  type DesktopAuthorizer,
  type RelayEvent,
} from '../src/index';
import { FakeSocket } from './helpers';

let now = 1_000_000;
let events: RelayEvent[];

const makeGrant = (overrides: Partial<DesktopAgentGrant> = {}): DesktopAgentGrant => ({
  sessionId: 'dsess_0123456789abcdef',
  account: 'acct_1',
  keyName: 'tiktok-bot',
  keyHint: 'a1b2',
  keyId: 'kid_a1b2',
  agentPublicKey: 'BPubKeyBase64Url_0123456789abcdef',
  credential: 'uds_0123456789abcdef',
  ...overrides,
});

function onlineHub() {
  const hub = new DesktopHub((e) => void events.push(e));
  const host = new FakeSocket();
  hub.attachHost(host, 'desk_1', 'acct_1', now);
  return { hub, host };
}

function acceptedSession(grantOverrides: Partial<DesktopAgentGrant> = {}) {
  const { hub, host } = onlineHub();
  const agent = new FakeSocket();
  const grant = makeGrant(grantOverrides);
  expect(hub.attachAgent(agent, grant, now)).toBe('ok');
  hub.onMessage('host', JSON.stringify({ t: 'accept', sessionId: grant.sessionId }), now);
  return { hub, host, agent, grant };
}

beforeEach(() => {
  now = 1_000_000;
  events = [];
});

describe('DesktopHub', () => {
  it('a version 1 hub ignores `admitted`, which is not `end`', () => {
    const { hub, host, agent, grant } = acceptedSession();
    hub.onMessage('host', JSON.stringify({ t: 'admitted', sessionId: grant.sessionId }), now);
    expect(agent.closed).toBeNull();
    hub.onMessage('host', new Uint8Array([1]), now);
    expect(agent.bytes()).toEqual([new Uint8Array([1])]);
    expect(host.closed).toBeNull();
  });

  it('forwards binary chunks host↔agent unchanged and counts bytes', () => {
    const { hub, host, agent, grant } = acceptedSession({ profile: 'Work' });

    const hostFrame0 = JSON.parse(host.sent[0] as string);
    expect(hostFrame0).toEqual({
      t: 'agent',
      sessionId: grant.sessionId,
      keyName: 'tiktok-bot',
      keyHint: 'a1b2',
      keyId: 'kid_a1b2',
      agentPublicKey: grant.agentPublicKey,
      credential: grant.credential,
      profile: 'Work',
    });
    expect(parseRelayToDesktopAgent(agent.sent[0] as string)).toEqual({ t: 'ready' });
    expect(events.map((e) => e.name)).toEqual(['desktop_online', 'desktop_session_opened']);

    const a2h1 = new Uint8Array([1, 2, 3, 4, 5]);
    const a2h2 = new Uint8Array([6, 7, 8]);
    const h2a1 = new Uint8Array([9, 10, 11, 12]);

    now += 100;
    hub.onMessage('agent', a2h1, now);
    now += 100;
    hub.onMessage('agent', a2h2, now);
    now += 100;
    hub.onMessage('host', h2a1, now);

    expect(host.bytes()).toEqual([a2h1, a2h2]);
    expect(agent.bytes()).toEqual([h2a1]);
    expect(hub.persisted().session).toMatchObject({
      bytesToHost: 8,
      bytesToAgent: 4,
    });

    now += 200;
    hub.onMessage('host', JSON.stringify({ t: 'end', sessionId: grant.sessionId, error: 'desktop_stopped' }), now);
    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_stopped' });
    expect(agent.closed?.code).toBe(1000);
    expect(events.at(-1)).toEqual({
      name: 'desktop_session_closed',
      desktopId: 'desk_1',
      sessionId: grant.sessionId,
      account: 'acct_1',
      at: now,
      durationMs: 500,
      bytesToHost: 8,
      bytesToAgent: 4,
      error: 'desktop_stopped',
    });
  });

  it('agent without an online host is closed with desktop_offline', () => {
    const hub = new DesktopHub((e) => void events.push(e));
    const agent = new FakeSocket();
    const res = hub.attachAgent(agent, makeGrant(), now);

    expect(res).toBe('desktop_offline');
    expect(agent.json()).toEqual([{ t: 'closed', error: 'desktop_offline' }]);
    expect(agent.closed).toEqual({ code: 1000, reason: 'desktop_offline' });
    expect(events).toHaveLength(0);

    // Also when a host connected earlier and then went offline
    const host = new FakeSocket();
    hub.attachHost(host, 'desk_1', 'acct_1', now);
    hub.onClose('host', now + 50);
    const agent2 = new FakeSocket();
    expect(hub.attachAgent(agent2, makeGrant({ sessionId: 'dsess_second_0123456789' }), now + 100)).toBe('desktop_offline');
    expect(agent2.json()).toEqual([{ t: 'closed', error: 'desktop_offline' }]);
    expect(agent2.closed?.code).toBe(1000);
  });

  it('second agent with a different session gets desktop_busy without the first key name', () => {
    const { hub, agent: firstAgent } = acceptedSession({ keyName: 'primary-agent-key' });

    const secondAgent = new FakeSocket();
    const res = hub.attachAgent(
      secondAgent,
      makeGrant({ sessionId: 'dsess_other_session_999', keyName: 'intruder-key' }),
      now + 100,
    );

    expect(res).toBe('desktop_busy');
    expect(secondAgent.json()).toEqual([
      { t: 'closed', error: 'desktop_busy' },
    ]);
    expect(secondAgent.closed).toEqual({ code: 1000, reason: 'desktop_busy' });
    expect(firstAgent.closed).toBeNull();
  });

  it('same session reconnecting within grace replaces the old socket', () => {
    const { hub, host, agent: firstAgent, grant } = acceptedSession();

    // Case 1: reconnect after disconnect within graceMs
    now += 1_000;
    hub.onClose('agent', now);
    expect(hub.persisted().session?.agentDownSince).toBe(now);

    // Another session during grace still gets desktop_busy
    const otherAgent = new FakeSocket();
    expect(
      hub.attachAgent(otherAgent, makeGrant({ sessionId: 'dsess_different_12345' }), now + 5_000),
    ).toBe('desktop_busy');
    expect(otherAgent.json()).toEqual([
      { t: 'closed', error: 'desktop_busy' },
    ]);

    now += DESKTOP_LIMITS.graceMs - 1;
    const reconnect1 = new FakeSocket();
    expect(hub.attachAgent(reconnect1, grant, now)).toBe('ok');
    expect(hub.persisted().session?.agentDownSince).toBeNull();
    expect(reconnect1.json()).toEqual([{ t: 'ready' }]);

    // Forwarding resumes on the new socket
    const payload = new Uint8Array([42, 43]);
    hub.onMessage('agent', payload, now);
    expect(host.bytes()).toEqual([payload]);

    // Case 2: reconnect while old socket is still open replaces old socket with 4409
    const reconnect2 = new FakeSocket();
    now += 500;
    expect(hub.attachAgent(reconnect2, grant, now)).toBe('ok');
    expect(reconnect1.closed?.code).toBe(RELAY_CLOSE.replaced);
    expect(reconnect2.json()).toEqual([{ t: 'ready' }]);

    // Late close event from the replaced socket must not disturb the active socket
    hub.onClose('agent', now + 10, reconnect1);
    expect(hub.persisted().session?.agentDownSince).toBeNull();
    expect(firstAgent.closed).toBeNull(); // firstAgent was closed by caller before hub.onClose
  });

  it('without reconnect within graceMs, the session ends and notifies host agent_gone', () => {
    const { hub, host, grant } = acceptedSession();
    hub.onMessage('agent', new Uint8Array([1, 2, 3]), now + 100);
    hub.onClose('agent', now + 200);

    // Earliest deadline is host heartbeat at now + heartbeatMs; after that tick, next deadline is graceMs expiry
    expect(hub.deadline()).toBe(now + DESKTOP_LIMITS.heartbeatMs);
    hub.tick(now + DESKTOP_LIMITS.heartbeatMs);
    expect(hub.deadline()).toBe(now + 200 + DESKTOP_LIMITS.graceMs);

    hub.tick(now + 200 + DESKTOP_LIMITS.graceMs - 1);
    expect(hub.persisted().session).not.toBeNull();

    const endAt = now + 200 + DESKTOP_LIMITS.graceMs;
    hub.tick(endAt);
    expect(hub.persisted().session).toBeNull();
    expect(host.json().at(-1)).toEqual({
      t: 'agent_gone',
      sessionId: grant.sessionId,
      reason: 'agent_disconnected',
    });
    expect(events.at(-1)).toEqual({
      name: 'desktop_session_closed',
      desktopId: 'desk_1',
      sessionId: grant.sessionId,
      account: 'acct_1',
      at: endAt,
      durationMs: 200 + DESKTOP_LIMITS.graceMs,
      bytesToHost: 3,
      bytesToAgent: 0,
      error: null,
    });
  });

  it('unaccepted session times out after approvalMs with desktop_not_approved', () => {
    const { hub, host } = onlineHub();
    const agent = new FakeSocket();
    const grant = makeGrant();
    expect(hub.attachAgent(agent, grant, now)).toBe('ok');

    // Binary frames before accept are ignored without crashing
    hub.onMessage('agent', new Uint8Array([1, 2]), now + 10);
    hub.onMessage('host', new Uint8Array([3, 4]), now + 20);
    expect(host.bytes()).toHaveLength(0);
    expect(agent.bytes()).toHaveLength(0);

    // Deadline while awaiting approval is min(heartbeat, approvalMs)
    expect(hub.deadline()).toBe(now + DESKTOP_LIMITS.heartbeatMs);

    const expireAt = now + DESKTOP_LIMITS.approvalMs;
    hub.tick(expireAt);
    expect(agent.json()).toEqual([{ t: 'closed', error: 'desktop_not_approved' }]);
    expect(agent.closed).toEqual({ code: 1000, reason: 'desktop_not_approved' });
    expect(host.json()).toContainEqual({
      t: 'agent_gone',
      sessionId: grant.sessionId,
      reason: 'approval_timeout',
    });
    expect(events.at(-1)).toMatchObject({
      name: 'desktop_session_closed',
      sessionId: grant.sessionId,
      error: 'desktop_not_approved',
    });
  });

  it('silent host without pongs times out after idleMs and closes active agent', () => {
    const { hub, host, agent, grant } = acceptedSession();
    const deadAt = now + DESKTOP_LIMITS.idleMs;
    hub.tick(deadAt);

    expect(host.closed).toEqual({ code: 1001, reason: 'idle' });
    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_offline' });
    expect(hub.online).toBe(false);
    expect(events.map((e) => e.name)).toContain('desktop_offline');
    expect(events.find((e) => e.name === 'desktop_session_closed')).toMatchObject({
      sessionId: grant.sessionId,
      error: 'desktop_offline',
    });
  });

  it('same session reconnecting after graceMs expired starts a fresh session', () => {
    const { hub, host, grant } = acceptedSession();
    hub.onClose('agent', now + 100);

    const lateAgent = new FakeSocket();
    const res = hub.attachAgent(lateAgent, grant, now + 100 + DESKTOP_LIMITS.graceMs);
    expect(res).toBe('ok');
    expect(host.json().some((m) => m.t === 'agent_gone' && m.reason === 'agent_disconnected')).toBe(true);
    expect(host.json().at(-1)).toMatchObject({ t: 'agent', sessionId: grant.sessionId });
    expect(hub.persisted().session?.accepted).toBe(false);
  });

  it('different agent connecting after graceMs expired before tick() expires the dead session and connects', () => {
    const { hub, host, grant } = acceptedSession({ keyName: 'first-key' });
    hub.onClose('agent', now + 100);

    const secondAgent = new FakeSocket();
    const secondGrant = makeGrant({ sessionId: 'dsess_second_after_grace', keyName: 'second-key' });
    const connectAt = now + 100 + DESKTOP_LIMITS.graceMs;

    // No tick() called yet: attachAgent itself must expire the dead session rather than returning desktop_busy
    expect(hub.attachAgent(secondAgent, secondGrant, connectAt)).toBe('ok');
    expect(secondAgent.closed).toBeNull();
    expect(host.json()).toContainEqual({
      t: 'agent_gone',
      sessionId: grant.sessionId,
      reason: 'agent_disconnected',
    });
    expect(host.json().at(-1)).toMatchObject({
      t: 'agent',
      sessionId: secondGrant.sessionId,
      keyName: 'second-key',
    });
    expect(hub.persisted().session).toMatchObject({
      sessionId: secondGrant.sessionId,
      keyName: 'second-key',
      accepted: false,
    });
    expect(events.at(-1)).toMatchObject({
      name: 'desktop_session_closed',
      sessionId: grant.sessionId,
      error: null,
    });
  });

  it('host closing closes the agent with desktop_offline', () => {
    const { hub, agent, grant } = acceptedSession();
    hub.onMessage('agent', new Uint8Array([10, 20]), now + 100);

    now += 500;
    hub.onClose('host', now);

    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_offline' });
    expect(agent.closed).toEqual({ code: 1000, reason: 'desktop_offline' });
    expect(events.slice(-2)).toEqual([
      {
        name: 'desktop_session_closed',
        desktopId: 'desk_1',
        sessionId: grant.sessionId,
        account: 'acct_1',
        at: now,
        durationMs: 500,
        bytesToHost: 2,
        bytesToAgent: 0,
        error: 'desktop_offline',
      },
      {
        name: 'desktop_offline',
        desktopId: 'desk_1',
        account: 'acct_1',
        at: now,
      },
    ]);
    expect(hub.deadline()).toBeNull();
  });

  it('host refuse(desktop_denied) closes the agent with that error', () => {
    const { hub, host } = onlineHub();
    const agent = new FakeSocket();
    const grant = makeGrant();
    expect(hub.attachAgent(agent, grant, now)).toBe('ok');

    now += 250;
    hub.onMessage(
      'host',
      JSON.stringify({
        t: 'refuse',
        sessionId: grant.sessionId,
        error: 'desktop_denied',
        detail: 'user clicked Deny',
      }),
      now,
    );

    expect(agent.json()).toEqual([
      { t: 'closed', error: 'desktop_denied', detail: 'user clicked Deny' },
    ]);
    expect(agent.closed).toEqual({ code: 1000, reason: 'desktop_denied' });
    expect(host.closed).toBeNull();
    // Refusal must never emit desktop_session_opened
    expect(events.map((e) => e.name)).toEqual(['desktop_online', 'desktop_session_closed']);
    expect(events.at(-1)).toMatchObject({
      name: 'desktop_session_closed',
      sessionId: grant.sessionId,
      error: 'desktop_denied',
      durationMs: 250,
    });
  });

  it('a binary frame larger than DESKTOP_LIMITS.chunkMax closes the sender with tooBig', () => {
    // Agent sends oversize chunk
    const s1 = acceptedSession();
    s1.hub.onMessage('agent', new Uint8Array(DESKTOP_LIMITS.chunkMax), now);
    expect(s1.agent.closed).toBeNull();
    expect(s1.host.bytes()).toHaveLength(1);

    s1.hub.onMessage('agent', new Uint8Array(DESKTOP_LIMITS.chunkMax + 1), now + 10);
    expect(s1.agent.closed?.code).toBe(RELAY_CLOSE.tooBig);
    expect(s1.host.bytes()).toHaveLength(1);
    expect(s1.host.json().at(-1)).toEqual({
      t: 'agent_gone',
      sessionId: s1.grant.sessionId,
      reason: 'too_big',
    });

    // Host sends oversize chunk
    const s2 = acceptedSession({ sessionId: 'dsess_host_toobig_12345' });
    s2.hub.onMessage('host', new Uint8Array(DESKTOP_LIMITS.chunkMax + 1), now + 20);
    expect(s2.host.closed?.code).toBe(RELAY_CLOSE.tooBig);
    expect(s2.agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_offline' });
    expect(s2.agent.closed?.code).toBe(1000);
  });

  it('agent bytes over bytesPerWindow close it with policy', () => {
    const { hub, host, agent, grant } = acceptedSession();
    const chunkSize = 262_144; // <= chunkMax (262144 + 64)
    const chunk = new Uint8Array(chunkSize);
    const fullWindowChunks = Math.floor(DESKTOP_LIMITS.bytesPerWindow / chunkSize);

    for (let i = 0; i < fullWindowChunks; i++) {
      hub.onMessage('agent', chunk, now);
    }
    expect(agent.closed).toBeNull();
    expect(host.bytes()).toHaveLength(fullWindowChunks);

    // Window resets after byteWindowMs
    now += DESKTOP_LIMITS.byteWindowMs;
    for (let i = 0; i < fullWindowChunks; i++) {
      hub.onMessage('agent', chunk, now);
    }
    expect(agent.closed).toBeNull();

    // 1 byte over bytesPerWindow in the current window closes with policy (1008)
    hub.onMessage('agent', new Uint8Array(1), now);
    expect(agent.closed?.code).toBe(RELAY_CLOSE.policy);
    expect(host.bytes()).toHaveLength(2 * fullWindowChunks);
    expect(host.json().at(-1)).toEqual({
      t: 'agent_gone',
      sessionId: grant.sessionId,
      reason: 'rate_limited',
    });
  });

  it('idle 600000 ms with no frames ends the session; emits desktop_session_closed with bytes', () => {
    const { hub, host, agent, grant } = acceptedSession();
    hub.onMessage('agent', new Uint8Array(100), now);
    hub.onMessage('host', new Uint8Array(250), now);

    // Heartbeat pings/pongs every 30 s keep the host online without resetting session frame idle
    for (let elapsed = DESKTOP_LIMITS.heartbeatMs; elapsed < DESKTOP_LIMITS.idleMs; elapsed += DESKTOP_LIMITS.heartbeatMs) {
      hub.tick(now + elapsed);
      hub.onMessage('host', '{"t":"pong"}', now + elapsed);
    }
    expect(host.json().filter((m) => m.t === 'ping').length).toBeGreaterThan(0);
    expect(hub.persisted().session).not.toBeNull();
    expect(agent.closed).toBeNull();

    // At 600000 ms with no binary frames, the session ends while host remains online
    const idleAt = now + DESKTOP_LIMITS.idleMs;
    hub.tick(idleAt);

    expect(agent.closed).toEqual({ code: 1001, reason: 'idle' });
    expect(host.closed).toBeNull();
    expect(hub.online).toBe(true);
    expect(host.json()).toContainEqual({
      t: 'agent_gone',
      sessionId: grant.sessionId,
      reason: 'idle',
    });
    expect(events.find((e) => e.name === 'desktop_session_closed')).toEqual({
      name: 'desktop_session_closed',
      desktopId: 'desk_1',
      sessionId: grant.sessionId,
      account: 'acct_1',
      at: idleAt,
      durationMs: DESKTOP_LIMITS.idleMs,
      bytesToHost: 100,
      bytesToAgent: 250,
      error: null,
    });
  });

  it('persisted() round-trips through a new hub', () => {
    const { hub, grant } = acceptedSession();
    hub.onMessage('agent', new Uint8Array([1, 2, 3, 4]), now + 100);
    hub.onMessage('host', new Uint8Array([5, 6]), now + 200);

    const snap = hub.persisted();
    // Never persist bearer credentials or unused grant metadata in durable hibernation state
    expect(snap.session).not.toHaveProperty('credential');
    expect(snap.session).not.toHaveProperty('agentPublicKey');
    expect(snap.session).not.toHaveProperty('keyHint');
    expect(snap.session).not.toHaveProperty('profile');
    expect(JSON.stringify(snap)).not.toContain(grant.credential);
    // Mutating the snapshot must not mutate the original hub
    snap.desktopId = 'mutated';
    expect(hub.persisted().desktopId).toBe('desk_1');

    const revivedEvents: RelayEvent[] = [];
    const host2 = new FakeSocket();
    const agent2 = new FakeSocket();
    const revived = new DesktopHub({ record: hub.persisted(), onEvent: (e) => void revivedEvents.push(e) });
    revived.rebind({ host: host2, agent: agent2 });

    expect(revived.online).toBe(true);
    expect(revived.isHost(host2)).toBe(true);
    expect(revived.isAgent(agent2)).toBe(true);
    // Rehydration must not re-emit desktop_online or resend {t:'agent'}
    expect(revivedEvents).toHaveLength(0);
    expect(host2.sent).toHaveLength(0);

    // Forwarding continues and accumulates onto persisted byte totals
    revived.onMessage('agent', new Uint8Array([7, 8, 9]), now + 300);
    revived.onMessage('host', new Uint8Array([10]), now + 400);
    expect(host2.bytes()).toEqual([new Uint8Array([7, 8, 9])]);
    expect(agent2.bytes()).toEqual([new Uint8Array([10])]);

    revived.onMessage('host', JSON.stringify({ t: 'end', sessionId: grant.sessionId, error: 'desktop_stopped' }), now + 500);
    expect(revivedEvents).toEqual([
      { name: 'desktop_usage', desktopId: 'desk_1', sessionId: grant.sessionId, account: 'acct_1', at: now + 500, bytes: 10 },
      {
        name: 'desktop_session_closed',
        desktopId: 'desk_1',
        sessionId: grant.sessionId,
        account: 'acct_1',
        at: now + 500,
        durationMs: 500,
        bytesToHost: 7,
        bytesToAgent: 3,
        error: 'desktop_stopped',
      },
    ]);
  });

  it('handles unaccepted hibernation round-trip, host replacement, bad agent text, and hook errors', () => {
    // 1. Unaccepted session survives hibernation and accepts cleanly
    const hub1 = new DesktopHub();
    const h1 = new FakeSocket();
    const a1 = new FakeSocket();
    const g1 = makeGrant();
    hub1.attachHost(h1, 'desk_1', 'acct_1', now);
    hub1.attachAgent(a1, g1, now + 50);

    const hub2 = new DesktopHub({
      record: hub1.persisted(),
      onEvent: () => {
        throw new Error('hook boom');
      },
    });
    hub2.rebind(h1, a1);
    hub2.onMessage('host', JSON.stringify({ t: 'accept', sessionId: g1.sessionId }), now + 100);
    expect(a1.json()).toEqual([{ t: 'ready' }]);

    // Invalid or mismatched control messages from host are ignored safely
    hub2.onMessage('host', 'not json', now + 110);
    hub2.onMessage('host', JSON.stringify({ t: 'accept', sessionId: g1.sessionId }), now + 110); // duplicate accept ignored
    hub2.onMessage('host', JSON.stringify({ t: 'accept', sessionId: 'other_id' }), now + 110);
    hub2.onMessage('host', JSON.stringify({ t: 'refuse', sessionId: 'other_id', error: 'desktop_denied' }), now + 110);
    hub2.onMessage('host', JSON.stringify({ t: 'end', sessionId: 'other_id', error: 'desktop_stopped' }), now + 110);
    expect(hub2.deadline()).toBe(now + DESKTOP_LIMITS.heartbeatMs);
    expect(a1.closed).toBeNull();

    // Text frame from agent closes agent with badMessage (1003)
    hub2.onMessage('agent', '{"t":"unexpected"}', now + 120);
    expect(a1.closed?.code).toBe(RELAY_CLOSE.badMessage);
    expect(h1.json().at(-1)).toEqual({
      t: 'agent_gone',
      sessionId: g1.sessionId,
      reason: 'bad_message',
    });

    // 2. Host replacement closes old host with 4409 and drops active agent with desktop_offline
    const a2 = new FakeSocket();
    a2.close = () => {
      throw new Error('socket close error');
    };
    const g2 = makeGrant({ sessionId: 'dsess_replace_host_123' });
    expect(hub2.attachAgent(a2, g2, now + 200)).toBe('ok');
    const h2 = new FakeSocket();
    hub2.attachHost(h2, 'desk_1', 'acct_1', now + 250);
    expect(h1.closed?.code).toBe(RELAY_CLOSE.replaced);
    expect(a2.json()).toEqual([{ t: 'closed', error: 'desktop_offline' }]);
    // Stale close/message from h1 ignored
    hub2.onMessage('host', new Uint8Array([1]), now + 260, h1);
    hub2.onClose('host', now + 260, h1);
    hub2.onMessage('agent', new Uint8Array([1]), now + 260, a2);
    hub2.onClose('agent', now + 260, a2);
    expect(hub2.online).toBe(true);

    // Rebind with empty sockets object marks hub offline; safeSend swallows send errors
    const throwHost = new FakeSocket();
    throwHost.send = () => {
      throw new Error('send boom');
    };
    hub2.rebind({ host: throwHost });
    hub2.tick(now + 260 + DESKTOP_LIMITS.heartbeatMs);
    hub2.rebind({});
    expect(hub2.online).toBe(false);
    expect(hub2.deadline()).toBeNull();

    // Type-check DesktopAuthorizer shape
    const auth: DesktopAuthorizer = {
      host: async (token) => (token === 'ok' ? { ok: true, desktopId: 'desk_1', account: 'acct_1' } : { ok: false, status: 401 }),
      agent: async (secret) =>
        secret === 'ok'
          ? { ok: true, ...makeGrant() }
          : { ok: false, status: 403, error: 'desktop_denied' },
    };
    expect(auth).toBeDefined();
  });
});
