import { describe, it, expect, beforeEach } from 'vitest';
import { DESKTOP_LIMITS, RELAY_CLOSE, tagFrame, type DesktopProtocolVersion } from '@velmlabs/unstuck-protocol';
import { DesktopHub, type DesktopAgentGrant, type DesktopHubRecord, type RelayEvent } from '../src/index';
import { FakeSocket } from './helpers';

const T0 = 1_000_000;
const ID = 'dsess_0123456789abcdef';
const CHUNK = new Uint8Array([1, 2, 3]);
let events: RelayEvent[];

const makeGrant = (overrides: Partial<DesktopAgentGrant> = {}): DesktopAgentGrant => ({
  sessionId: ID,
  account: 'acct_1',
  keyName: 'tiktok-bot',
  keyHint: 'a1b2',
  keyId: 'kid_0123456789ab',
  agentPublicKey: 'BPubKeyBase64Url_0123456789abcdef',
  credential: 'uds_0123456789abcdef',
  ...overrides,
});

function online(protocol?: DesktopProtocolVersion) {
  const hub = new DesktopHub((e) => void events.push(e));
  const host = new FakeSocket();
  hub.attachHost(host, 'desk_1', 'acct_1', T0, protocol);
  return { hub, host };
}

function attached(protocol: DesktopProtocolVersion, grant: Partial<DesktopAgentGrant> = {}) {
  const { hub, host } = online(protocol);
  const agent = new FakeSocket();
  expect(hub.attachAgent(agent, makeGrant(grant), T0)).toBe('ok');
  return { hub, host, agent };
}

/** A new hub from a stored record, with new sockets, as after Durable Object hibernation. */
function revive(record: DesktopHubRecord) {
  const hub = new DesktopHub({ record: JSON.parse(JSON.stringify(record)) as DesktopHubRecord, onEvent: (e) => void events.push(e) });
  const host = new FakeSocket();
  const agent = new FakeSocket();
  hub.rebind({ host, agent });
  return { hub, host, agent };
}

const say = (hub: DesktopHub, t: 'accept' | 'admitted', at = T0, sessionId = ID) =>
  hub.onMessage('host', JSON.stringify({ t, sessionId }), at);
const end = (hub: DesktopHub, at = T0, sessionId = ID) =>
  hub.onMessage('host', JSON.stringify({ t: 'end', sessionId, error: 'desktop_stopped' }), at);
const opened = () => events.filter((e) => e.name === 'desktop_session_opened');

beforeEach(() => {
  events = [];
});

describe('DesktopHub protocol versions', () => {
  it('a version 1 desktop gets exactly the old agent message and untagged frames', () => {
    const { hub, host, agent } = attached(1, { keyed: false, purpose: 'browser', profile: 'Work' });
    expect(host.json()).toEqual([
      {
        t: 'agent',
        sessionId: ID,
        keyName: 'tiktok-bot',
        keyHint: 'a1b2',
        keyId: 'kid_0123456789ab',
        agentPublicKey: 'BPubKeyBase64Url_0123456789abcdef',
        credential: 'uds_0123456789abcdef',
        profile: 'Work',
      },
    ]);
    say(hub, 'accept');
    hub.onMessage('agent', CHUNK, T0);
    hub.onMessage('host', CHUNK, T0);
    expect(host.bytes()).toEqual([CHUNK]);
    expect(agent.bytes()).toEqual([CHUNK]);
  });

  it('attachHost without a version is version 1', () => {
    expect(online().hub.persisted()).toMatchObject({ hostProtocol: 1 });
  });

  it('a version 2 desktop gets keyed, purpose and channel, and tagged frames both ways', () => {
    const { hub, host, agent } = attached(2, { keyed: true, purpose: 'computer-use' });
    expect(host.json()[0]).toMatchObject({ t: 'agent', sessionId: ID, keyed: true, purpose: 'computer-use', channel: 1 });
    say(hub, 'accept');
    hub.onMessage('agent', CHUNK, T0);
    hub.onMessage('host', tagFrame(1, new Uint8Array([9, 8])), T0);
    expect(host.bytes()).toEqual([tagFrame(1, CHUNK)]);
    expect(agent.bytes()).toEqual([new Uint8Array([9, 8])]);
    // The tag is not traffic
    expect(hub.persisted().session).toMatchObject({ bytesToHost: 3, bytesToAgent: 2, winToHost: 3, winToAgent: 2, bytesUnreported: 5 });
  });

  it('a version 2 desktop is told when an agent is unkeyed; the purpose defaults to browser', () => {
    const { host } = attached(2);
    expect(host.json()[0]).toMatchObject({ keyed: false, purpose: 'browser', channel: 1 });
  });

  it('a keyed agent on a version 1 desktop is closed with desktop_too_old', () => {
    const { hub, host } = online(1);
    const agent = new FakeSocket();
    expect(hub.attachAgent(agent, makeGrant({ keyed: true }), T0)).toBe('desktop_too_old');
    expect(agent.json()).toEqual([{ t: 'closed', error: 'desktop_too_old' }]);
    expect(agent.closed).toEqual({ code: 1000, reason: 'desktop_too_old' });
    expect(host.sent).toEqual([]);
    expect(hub.persisted().session).toBeNull();
    expect(events.map((e) => e.name)).toEqual(['desktop_online']);
  });

  it('a keyed agent on a busy version 1 desktop hears desktop_too_old: waiting would not help', () => {
    const { hub, agent: first } = attached(1);
    const agent = new FakeSocket();
    expect(hub.attachAgent(agent, makeGrant({ sessionId: 'dsess_other', keyed: true }), T0)).toBe('desktop_too_old');
    expect(first.closed).toBeNull();
    expect(hub.persisted().session).toMatchObject({ sessionId: ID });
  });
});

describe('DesktopHub opening a session', () => {
  it('unkeyed: accept opens the session at once', () => {
    const { hub, agent } = attached(2);
    say(hub, 'accept', T0 + 5);
    expect(agent.json()).toEqual([{ t: 'ready' }]);
    expect(opened()).toEqual([
      { name: 'desktop_session_opened', desktopId: 'desk_1', sessionId: ID, account: 'acct_1', at: T0 + 5, purpose: 'browser', keyed: false },
    ]);
    expect(hub.persisted().session).toMatchObject({ accepted: true, acceptedAt: T0 + 5, admitted: true });
  });

  it('keyed: accept only forwards; admitted opens the session, once', () => {
    const { hub, host, agent } = attached(2, { keyed: true, purpose: 'computer-use' });
    say(hub, 'accept', T0 + 5);
    expect(agent.json()).toEqual([{ t: 'ready' }]);
    hub.onMessage('agent', CHUNK, T0 + 6);
    hub.onMessage('host', tagFrame(1, CHUNK), T0 + 7);
    expect(host.bytes()).toHaveLength(1);
    expect(agent.bytes()).toHaveLength(1);
    expect(opened()).toEqual([]);

    say(hub, 'admitted', T0 + 8);
    say(hub, 'admitted', T0 + 9);
    say(hub, 'accept', T0 + 10);
    expect(opened()).toEqual([
      { name: 'desktop_session_opened', desktopId: 'desk_1', sessionId: ID, account: 'acct_1', at: T0 + 8, purpose: 'computer-use', keyed: true },
    ]);
    expect(agent.json()).toEqual([{ t: 'ready' }]);
    // From here only the idle limit applies
    expect(hub.persisted().session).toMatchObject({ admitted: true, lastFrameAt: T0 + 8 });
    hub.tick(T0 + 5 + DESKTOP_LIMITS.admitMs);
    expect(agent.closed).toBeNull();
  });

  it('keyed and never admitted: closed with desktop_not_approved after 160 s', () => {
    const { hub, host, agent } = attached(2, { keyed: true });
    const accepted = T0 + 100_000;
    say(hub, 'accept', accepted);
    // Traffic does not extend it
    hub.onMessage('agent', CHUNK, accepted + 1000);
    const due = accepted + 160_000;
    // Keep the heartbeat out of deadline()
    hub.tick(due - 1);
    expect(agent.closed).toBeNull();
    expect(hub.deadline()).toBe(due);
    hub.tick(due);
    expect(agent.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_not_approved' });
    expect(host.json().at(-1)).toEqual({ t: 'agent_gone', sessionId: ID, reason: 'approval_timeout' });
    expect(opened()).toEqual([]);
    expect(events.at(-1)).toMatchObject({ name: 'desktop_session_closed', error: 'desktop_not_approved', bytesToHost: 3 });
  });

  it('admitted before accept, or for an unkeyed session, is ignored', () => {
    const keyed = attached(2, { keyed: true });
    say(keyed.hub, 'admitted');
    expect(opened()).toEqual([]);
    expect(keyed.hub.persisted().session).toMatchObject({ accepted: false, admitted: false });
    say(keyed.hub, 'accept');
    expect(opened()).toEqual([]);

    const unkeyed = attached(2);
    say(unkeyed.hub, 'admitted');
    expect(opened()).toEqual([]);
    say(unkeyed.hub, 'accept');
    say(unkeyed.hub, 'admitted');
    expect(opened()).toHaveLength(1);
    expect(unkeyed.agent.closed).toBeNull();
  });

  it('a keyed agent that reconnects before it is admitted gets ready again and keeps the deadline', () => {
    const { hub } = attached(2, { keyed: true });
    say(hub, 'accept');
    hub.onClose('agent', T0 + 10);
    const again = new FakeSocket();
    expect(hub.attachAgent(again, makeGrant({ keyed: true }), T0 + 20)).toBe('ok');
    expect(again.json()).toEqual([{ t: 'ready' }]);
    hub.tick(T0 + DESKTOP_LIMITS.admitMs);
    expect(again.json().at(-1)).toEqual({ t: 'closed', error: 'desktop_not_approved' });
  });
});

describe('DesktopHub channels', () => {
  it('a frame with another channel number is dropped and the session lives on', () => {
    const { hub, host, agent } = attached(2);
    say(hub, 'accept');
    hub.onMessage('host', tagFrame(2, CHUNK), T0);
    hub.onMessage('host', new Uint8Array([0, 0, 0, 0, 1]), T0); // channel 0
    hub.onMessage('host', new Uint8Array([0, 0, 0, 1]), T0); // no chunk
    expect(agent.bytes()).toEqual([]);
    expect(hub.persisted().session).toMatchObject({ bytesToAgent: 0, winToAgent: 0 });
    hub.onMessage('host', tagFrame(1, CHUNK), T0);
    expect(agent.bytes()).toEqual([CHUNK]);
    expect(host.closed).toBeNull();
  });

  it('channel numbers are not reused after hibernation', () => {
    const before = attached(2, { keyed: true });
    say(before.hub, 'accept');
    const { hub, host, agent } = revive(before.hub.persisted());
    hub.onMessage('host', tagFrame(1, CHUNK), T0);
    expect(agent.bytes()).toEqual([CHUNK]);
    say(hub, 'admitted');
    expect(opened()).toHaveLength(1);
    end(hub);
    expect(hub.attachAgent(new FakeSocket(), makeGrant({ sessionId: 'dsess_next' }), T0)).toBe('ok');
    expect(host.json().at(-1)).toMatchObject({ t: 'agent', sessionId: 'dsess_next', channel: 2 });
  });

  it('channel numbers wrap from 2^32-1 to 1', () => {
    const { hub, host } = revive({ ...online(2).hub.persisted(), nextChannel: 0xffffffff });
    hub.attachAgent(new FakeSocket(), makeGrant(), T0);
    expect(host.json().at(-1)).toMatchObject({ channel: 0xffffffff });
    end(hub);
    hub.attachAgent(new FakeSocket(), makeGrant({ sessionId: 'dsess_next' }), T0);
    expect(host.json().at(-1)).toMatchObject({ channel: 1 });
  });

  it('a record written by the old version loads as protocol 1, unkeyed, browser', () => {
    const old = {
      desktopId: 'desk_1',
      account: 'acct_1',
      hostOnline: true,
      hostLastSeen: T0,
      lastPing: T0,
      session: {
        sessionId: ID,
        account: 'acct_1',
        keyName: 'tiktok-bot',
        accepted: true,
        createdAt: T0,
        lastFrameAt: T0 + 7,
        agentDownSince: null,
        bytesToHost: 0,
        bytesToAgent: 0,
        bytesUnreported: 0,
        winStart: T0,
        winToHost: 0,
        winToAgent: 0,
      },
    };
    const { hub, host, agent } = revive(old as unknown as DesktopHubRecord);
    expect(hub.persisted()).toMatchObject({
      hostProtocol: 1,
      session: { keyed: false, purpose: 'browser', admitted: true, acceptedAt: T0 },
    });
    hub.onMessage('agent', CHUNK, T0 + 8);
    hub.onMessage('host', CHUNK, T0 + 8);
    expect(host.bytes()).toEqual([CHUNK]);
    expect(agent.bytes()).toEqual([CHUNK]);
    hub.tick(T0 + DESKTOP_LIMITS.admitMs);
    expect(agent.closed).toBeNull();

    // Not accepted yet: the desktop can still accept it, which opens it
    const waiting = revive({ ...old, session: { ...old.session, accepted: false } } as unknown as DesktopHubRecord);
    expect(waiting.hub.persisted().session).toMatchObject({ admitted: false, acceptedAt: null });
    say(waiting.hub, 'accept');
    expect(opened()).toHaveLength(1);

    // No session
    expect(revive({ ...old, session: null } as unknown as DesktopHubRecord).hub.persisted()).toMatchObject({ hostProtocol: 1, session: null });
  });

  it('a maximum chunk plus its tag is not too big', () => {
    const { hub, host, agent } = attached(2);
    say(hub, 'accept');
    const max = new Uint8Array(DESKTOP_LIMITS.chunkMax);
    hub.onMessage('agent', max, T0);
    hub.onMessage('host', tagFrame(1, max), T0);
    expect(host.bytes()[0]).toHaveLength(DESKTOP_LIMITS.chunkMax + 4);
    expect(agent.bytes()[0]).toHaveLength(DESKTOP_LIMITS.chunkMax);
    expect(host.closed).toBeNull();
    // One byte more is, also on an unknown channel
    hub.onMessage('host', tagFrame(9, new Uint8Array(DESKTOP_LIMITS.chunkMax + 1)), T0);
    expect(host.closed?.code).toBe(RELAY_CLOSE.tooBig);
  });

  it('a version 1 desktop gets no room for a tag', () => {
    const { hub, host } = attached(1);
    hub.onMessage('host', new Uint8Array(DESKTOP_LIMITS.chunkMax + 1), T0);
    expect(host.closed?.code).toBe(RELAY_CLOSE.tooBig);
  });
});
