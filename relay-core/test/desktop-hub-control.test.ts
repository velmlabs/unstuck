import { describe, it, expect, beforeEach } from 'vitest';
import { DESKTOP_LIMITS, RELAY_CLOSE } from '@velmlabs/unstuck-protocol';
import { DESKTOP_USAGE_STEP_BYTES, DesktopHub, type DesktopAgentGrant, type RelayEvent } from '../src/index';
import { FakeSocket } from './helpers';

let now = 1_000_000;
let events: RelayEvent[];

const makeGrant = (overrides: Partial<DesktopAgentGrant> = {}): DesktopAgentGrant => ({
  sessionId: 'dsess_0123456789abcdef',
  account: 'acct_1',
  keyName: 'tiktok-bot',
  keyHint: 'a1b2',
  keyId: 'kid_0123456789ab',
  agentPublicKey: 'BPubKeyBase64Url_0123456789abcdef',
  credential: 'uds_0123456789abcdef',
  ...overrides,
});

function acceptedSession(hub = new DesktopHub((e) => void events.push(e))) {
  const host = new FakeSocket();
  hub.attachHost(host, 'desk_1', 'acct_1', now);
  const agent = new FakeSocket();
  const grant = makeGrant();
  expect(hub.attachAgent(agent, grant, now)).toBe('ok');
  hub.onMessage('host', JSON.stringify({ t: 'accept', sessionId: grant.sessionId }), now);
  return { hub, host, agent, grant };
}

const CHUNK = new Uint8Array(262_144);
const usage = () => events.filter((e) => e.name === 'desktop_usage');

beforeEach(() => {
  now = 1_000_000;
  events = [];
});

describe('DesktopHub keyId and busy', () => {
  it('sends the grant keyId to the host in the agent message', () => {
    const { host, grant } = acceptedSession();
    expect(host.json()[0]).toMatchObject({ t: 'agent', sessionId: grant.sessionId, keyId: 'kid_0123456789ab', keyHint: 'a1b2' });
  });

  it('desktop_busy does not reveal the other key name', () => {
    const { hub } = acceptedSession();
    const other = new FakeSocket();
    expect(hub.attachAgent(other, makeGrant({ sessionId: 'dsess_other', keyName: 'x' }), now)).toBe('desktop_busy');
    expect(other.json()).toEqual([{ t: 'closed', error: 'desktop_busy' }]);
  });
});

describe('DesktopHub.close (kill switch)', () => {
  it("close('agent') closes the agent with the error, tells the host, keeps the host online", () => {
    const { hub, host, agent, grant } = acceptedSession();
    hub.close('agent', 'desktop_denied', now + 10);
    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_denied' });
    expect(agent.closed).toEqual({ code: 1000, reason: 'desktop_denied' });
    expect(host.json().at(-1)).toEqual({ t: 'agent_gone', sessionId: grant.sessionId, reason: 'desktop_denied' });
    expect(host.closed).toBeNull();
    expect(hub.online).toBe(true);
    expect(hub.persisted().session).toBeNull();
    expect(events.at(-1)).toMatchObject({ name: 'desktop_session_closed', error: 'desktop_denied', at: now + 10 });
    // No session: nothing happens
    const n = events.length;
    hub.close('agent', 'desktop_denied', now + 20);
    expect(events).toHaveLength(n);
  });

  it("close('agent') also ends an unaccepted session", () => {
    const hub = new DesktopHub((e) => void events.push(e));
    const host = new FakeSocket();
    hub.attachHost(host, 'desk_1', 'acct_1', now);
    const agent = new FakeSocket();
    hub.attachAgent(agent, makeGrant(), now);
    hub.close('agent', 'relay_quota_exceeded');
    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'relay_quota_exceeded' });
    expect(hub.persisted().session).toBeNull();
  });

  it("close('all') closes agent and host (4403) and reports the desktop offline", () => {
    const { hub, host, agent, grant } = acceptedSession();
    hub.close('all', 'desktop_denied', now + 10);
    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_denied' });
    expect(host.json().at(-1)).toEqual({ t: 'agent_gone', sessionId: grant.sessionId, reason: 'desktop_denied' });
    expect(host.closed).toEqual({ code: RELAY_CLOSE.refused(403), reason: '{"error":"desktop_denied"}' });
    expect(hub.online).toBe(false);
    expect(hub.deadline()).toBeNull();
    expect(events.map((e) => e.name).slice(-2)).toEqual(['desktop_session_closed', 'desktop_offline']);
  });

  it("close('all') with only a host, and with nothing", () => {
    const hub = new DesktopHub((e) => void events.push(e));
    hub.close('all', 'desktop_denied', now);
    expect(events).toEqual([]);
    const host = new FakeSocket();
    hub.attachHost(host, 'desk_1', 'acct_1', now);
    hub.close('all', 'desktop_denied', now);
    expect(host.closed?.code).toBe(4403);
    expect(events.at(-1)).toMatchObject({ name: 'desktop_offline' });
  });
});

describe('DesktopHub usage and byte limits', () => {
  it('emits desktop_usage deltas every 64 MiB in both directions and the rest at close', () => {
    const { hub, host, grant } = acceptedSession();
    const perDir = DESKTOP_USAGE_STEP_BYTES / CHUNK.length / 2;
    for (let i = 0; i < perDir; i++) {
      hub.onMessage('agent', CHUNK, now);
      expect(usage()).toHaveLength(0);
      hub.onMessage('host', CHUNK, now);
    }
    expect(usage()).toEqual([
      { name: 'desktop_usage', desktopId: 'desk_1', sessionId: grant.sessionId, account: 'acct_1', at: now, bytes: DESKTOP_USAGE_STEP_BYTES },
    ]);
    hub.onMessage('agent', new Uint8Array(10), now + 1);
    hub.onMessage('host', new Uint8Array(5), now + 1);
    hub.onMessage('host', JSON.stringify({ t: 'end', sessionId: grant.sessionId, error: 'desktop_stopped' }), now + 2);
    expect(usage().at(-1)).toMatchObject({ bytes: 15, at: now + 2 });
    const closed = events.at(-1)!;
    expect(closed).toMatchObject({
      name: 'desktop_session_closed',
      bytesToHost: DESKTOP_USAGE_STEP_BYTES / 2 + 10,
      bytesToAgent: DESKTOP_USAGE_STEP_BYTES / 2 + 5,
    });
    // Sum of deltas equals the close totals
    const sum = usage().reduce((n, e) => n + (e.name === 'desktop_usage' ? e.bytes : 0), 0);
    expect(sum).toBe(DESKTOP_USAGE_STEP_BYTES + 15);
    expect(host.closed).toBeNull();
  });

  it('no usage event at close when nothing is unreported', () => {
    const { hub, grant } = acceptedSession();
    hub.onMessage('host', JSON.stringify({ t: 'end', sessionId: grant.sessionId, error: 'desktop_stopped' }), now);
    expect(usage()).toEqual([]);
  });

  it('host bytes over bytesPerWindow end the session; each direction has its own budget', () => {
    const { hub, host, agent, grant } = acceptedSession();
    const n = DESKTOP_LIMITS.bytesPerWindow / CHUNK.length;
    for (let i = 0; i < n; i++) {
      hub.onMessage('agent', CHUNK, now);
      hub.onMessage('host', CHUNK, now);
    }
    expect(agent.closed).toBeNull();
    hub.onMessage('host', new Uint8Array(1), now);
    expect(agent.closed?.code).toBe(RELAY_CLOSE.policy);
    expect(agent.bytes()).toHaveLength(n);
    expect(host.closed).toBeNull();
    expect(host.json().at(-1)).toEqual({ t: 'agent_gone', sessionId: grant.sessionId, reason: 'rate_limited' });
  });

  it('the byte window and unreported usage survive persisted() round-trips', () => {
    const { hub, grant } = acceptedSession();
    const n = DESKTOP_LIMITS.bytesPerWindow / CHUNK.length;
    for (let i = 0; i < n; i++) hub.onMessage('agent', CHUNK, now);
    const rec = hub.persisted();
    const revived = new DesktopHub({ record: rec, onEvent: (e) => void events.push(e) });
    const host2 = new FakeSocket();
    const agent2 = new FakeSocket();
    revived.rebind({ host: host2, agent: agent2 });
    revived.onMessage('agent', new Uint8Array(1), now + 1);
    expect(agent2.closed?.code).toBe(RELAY_CLOSE.policy);
    // the 64 MiB were reported once (before hibernation); the extra byte was dropped before forwarding
    expect(usage().map((e) => (e.name === 'desktop_usage' ? e.bytes : 0))).toEqual([DESKTOP_USAGE_STEP_BYTES]);
    expect(events.at(-1)).toMatchObject({ name: 'desktop_session_closed', sessionId: grant.sessionId, bytesToHost: DESKTOP_LIMITS.bytesPerWindow });
  });

  it('records from older versions without window/usage fields still load', () => {
    const { hub } = acceptedSession();
    const rec = hub.persisted();
    const s = rec.session as unknown as Record<string, unknown>;
    delete s.winStart;
    delete s.winToHost;
    delete s.winToAgent;
    delete s.bytesUnreported;
    const revived = new DesktopHub({ record: rec, onEvent: (e) => void events.push(e) });
    const host2 = new FakeSocket();
    revived.rebind({ host: host2, agent: new FakeSocket() });
    revived.onMessage('agent', new Uint8Array(3), now + 1);
    expect(host2.bytes()).toHaveLength(1);
    expect(revived.persisted().session).toMatchObject({ bytesUnreported: 3, winToHost: 3 });
  });
});
