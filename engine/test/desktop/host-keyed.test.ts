// runDesktopHost with a relay that speaks version 2, and the agent's side of the keyed handshake.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { PassThrough } from 'node:stream';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  DESKTOP_LIMITS,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_SUBPROTOCOL_2,
  DESKTOP_TOKEN_PREFIX,
  b64urlEncode,
  createKeyedController,
  desktopHandshakeInit,
  exportDevicePublicKey,
  tagFrame,
  untagFrame,
  type DesktopChannel,
} from '@velmlabs/unstuck-protocol';
import type { HostDevice, SidecarToApp } from '../../src/desktop/app-protocol';
import type { LaunchedDesktopChrome } from '../../src/desktop/chrome';
import type { AttachDesktopGuardOptions } from '../../src/desktop/guard';
import { SEEN_AGENT_KEYS_MAX, runDesktopHost, type DesktopHostDeps, type HostSocket } from '../../src/desktop/host';
import { CONFIRM_MAX_BYTES } from '../../src/desktop/keyed-attempt';
import type { DesktopProxy } from '../../src/desktop/proxy';

const enc = new TextEncoder();
const dec = new TextDecoder();
const NOW = 1_700_000_000_000;

const KEY = new Uint8Array(32).fill(7);
const OTHER_KEY = new Uint8Array(32).fill(9);
const posting: HostDevice = { id: 'ab2c3d4e', name: 'Posting agent', kind: 'agent', key: b64urlEncode(KEY) };
const second: HostDevice = { id: 'zz2c3d4e', name: 'Second agent', kind: 'agent', key: b64urlEncode(OTHER_KEY) };
const ALWAYS = [{ keyId: `device:${posting.id}`, profileId: 'agent' }];

let root: string;
let desktop: { jwk: JsonWebKey; publicKey: string };
const quits: Array<() => Promise<void>> = [];

beforeEach(async () => {
  root = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-host-keyed-'));
  const pair = (await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits'])) as CryptoKeyPair;
  desktop = { jwk: await crypto.subtle.exportKey('jwk', pair.privateKey), publicKey: await exportDevicePublicKey(pair.publicKey) };
});

afterEach(async () => {
  vi.useRealTimers();
  for (const quit of quits.splice(0)) await quit();
  fs.rmSync(root, { recursive: true, force: true });
});

/** Everything that left the host, in order: `text` to the relay, `frame` to the relay, `app` to stdout, `chrome` launches. */
type Step = { text: any } | { frame: Uint8Array } | { app: SidecarToApp } | { chrome: true };

class FakeSocket implements HostSocket {
  open = () => {};
  message = (_data: string | Uint8Array, _isBinary: boolean) => {};
  closed = (_code: number, _reason: string) => {};
  constructor(private readonly steps: Step[], private readonly version: string) {}
  protocol = () => this.version;
  send(data: string | Uint8Array) {
    this.steps.push(typeof data === 'string' ? { text: JSON.parse(data) } : { frame: new Uint8Array(data) });
  }
  close() {}
  onOpen(h: () => void) { this.open = h; }
  onMessage(h: (data: string | Uint8Array, isBinary: boolean) => void) { this.message = h; }
  onClose(h: (code: number, reason: string) => void) { this.closed = h; }
  onError() {}
}

interface HostOptions {
  version?: string;
  start?: Record<string, unknown>;
  deps?: Partial<DesktopHostDeps>;
  /** Lines written together with `start`, in one go. */
  before?: object[];
  then?: object[];
}

async function host({ version = DESKTOP_SUBPROTOCOL_2, start = {}, deps = {}, before = [], then = [] }: HostOptions = {}) {
  const steps: Step[] = [];
  let printed = '';
  const stdin = new PassThrough();
  const stdout = {
    write: (s: string) => {
      printed += s;
      for (const line of s.split('\n').filter(Boolean)) steps.push({ app: JSON.parse(line) });
      return true;
    },
  } as unknown as NodeJS.WritableStream;
  let errors = '';
  let protocols: string[] = [];
  let sock!: FakeSocket;
  const fromAgent = vi.fn(async (_msg: object) => {});
  const guards: AttachDesktopGuardOptions[] = [];
  const launchChrome = vi.fn(async () => {
    steps.push({ chrome: true });
    return { cdp: { onClose: () => {} }, pid: 1, close: async () => {} } as unknown as LaunchedDesktopChrome;
  });
  const done = runDesktopHost({ stdin, stdout, stderr: { write: (s) => (errors += s) } }, {
    connectSocket: (_url, offered) => {
      protocols = offered;
      return (sock = new FakeSocket(steps, version));
    },
    findBrowser: () => ({ path: '/fake/chrome', kind: 'chrome' }),
    launchChrome,
    createProxy: () => ({ prepare: async () => {}, fromAgent, onToAgent: () => () => {}, close: () => {}, engine: () => ({}) }) as unknown as DesktopProxy,
    attachGuard: (o) => {
      guards.push(o);
      return { done: () => {}, cantSolve: () => {}, dispose: () => {} };
    },
    now: () => NOW,
    ...deps,
  });
  const app = (msg: object) => void stdin.write(`${JSON.stringify(msg)}\n`);
  quits.push(async () => {
    app({ t: 'quit' });
    await done;
  });
  const first = {
    t: 'start', relayUrl: 'wss://relay.test', desktopToken: 'tok', privateKeyJwk: desktop.jwk,
    profilesDir: path.join(root, 'profiles'), downloadsDir: root,
    allowPrivate: false, askEveryConnect: false, allowedKeys: [], devices: [posting], onlyKeyed: false, ...start,
  };
  stdin.write([...before, first, ...then].map((m) => `${JSON.stringify(m)}\n`).join(''));
  await vi.waitFor(() => expect(sock).toBeDefined());
  sock.open();

  const texts = () => steps.flatMap((s) => ('text' in s ? [s.text] : []));
  const frames = () => steps.flatMap((s) => ('frame' in s ? [s.frame] : []));
  const toApp = () => steps.flatMap((s) => ('app' in s ? [s.app] : []));
  const relay = (msg: object) => sock.message(JSON.stringify(msg), false);
  const until = (assertion: () => void) => vi.waitFor(assertion);
  return {
    steps, texts, frames, toApp, app, relay, launchChrome, fromAgent, guards, protocols: () => protocols,
    sock: () => sock,
    raw: stdin,
    output: () => printed + errors,
    errors: () => errors,
    sent: (msg: object) => until(() => expect(texts()).toContainEqual(msg)),
    told: (msg: object) => until(() => expect(toApp()).toContainEqual(expect.objectContaining(msg))),
    /** Long enough for anything already under way to finish. */
    settle: () => new Promise<void>((r) => setImmediate(() => setTimeout(r, 30))),
    binary: (channel: number, chunk: Uint8Array) => sock.message(tagFrame(channel, chunk), true),
  };
}
type Host = Awaited<ReturnType<typeof host>>;

let nextSession = 1;

/** An agent request from the relay, whose description of the agent is a lie; for a keyed one, with the agent's side. */
async function keyedAgent(h: Host, extra: Record<string, unknown> = {}) {
  const channel = nextSession++;
  const sessionId = typeof extra.sessionId === 'string' ? extra.sessionId : `s${channel}`;
  const controller = await createKeyedController();
  h.relay({
    t: 'agent', sessionId, keyId: 'key_evil', keyName: 'Evil', keyHint: 'evil', credential: 'cred',
    agentPublicKey: controller.publicKey, keyed: true, purpose: 'browser', channel, ...extra,
  });
  let read = 0;
  const mine = () => h.frames().map((f) => untagFrame(f)!).filter((f) => f.channel === channel);
  const next = async (): Promise<Uint8Array> => {
    await vi.waitFor(() => expect(mine().length).toBeGreaterThan(read));
    return mine()[read++]!.chunk;
  };
  let open!: DesktopChannel;
  const agent = {
    channel, sessionId, next,
    /** What the app calls a computer-use session. Known once entered, so enter one after the other. */
    id: '',
    /** Sends the confirmation for `key`. */
    async confirm(key: Uint8Array = KEY) {
      await h.sent({ t: 'accept', sessionId });
      const profile = typeof extra.profile === 'string' ? { profile: extra.profile } : {};
      const done = await controller.finish({
        desktopPublicKey: desktop.publicKey, hello: await next(), deviceKey: key, ctx: { sessionId, purpose: extra.purpose === 'computer-use' ? 'computer-use' : 'browser', ...profile },
      });
      open = done.channel;
      h.binary(channel, done.confirm);
      return done;
    },
    /** The whole handshake with the right key. */
    async join(key: Uint8Array = KEY) {
      const { checkDesktop } = await agent.confirm(key);
      expect(await checkDesktop(await next())).toBe(true);
      expect(await agent.read()).toEqual({ k: 'gate', state: 'waiting' });
    },
    /** The same for computer use: nobody is asked, so there is no waiting. */
    async enter(key: Uint8Array = KEY) {
      const opened = () => h.toApp().flatMap((m) => (m.t === 'cu_open' ? [m.sessionId] : []));
      const before = opened().length;
      const { checkDesktop } = await agent.confirm(key);
      expect(await checkDesktop(await next())).toBe(true);
      expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
      await vi.waitFor(() => expect(opened()).toHaveLength(before + 1));
      agent.id = opened()[before]!;
    },
    async read() {
      return JSON.parse(dec.decode((await open.open(await next())) as Uint8Array));
    },
    async write(msg: object) {
      for (const chunk of await open.seal(enc.encode(JSON.stringify(msg)))) h.binary(channel, chunk);
    },
    writeBad: () => h.binary(channel, new Uint8Array(40)),
    ended: (error: string) => h.sent({ t: 'end', sessionId, error }),
  };
  return agent;
}

async function unkeyedAgent(h: Host, extra: Record<string, unknown> = {}) {
  const channel = nextSession++;
  const sessionId = typeof extra.sessionId === 'string' ? extra.sessionId : `u${channel}`;
  const init = await desktopHandshakeInit(desktop.publicKey, sessionId);
  h.relay({
    t: 'agent', sessionId, keyId: 'key_1', keyName: 'Claude', keyHint: 'uk_1', credential: 'cred',
    agentPublicKey: init.agentPublicKey, keyed: false, purpose: 'browser', channel, ...extra,
  });
  return { channel, sessionId, finish: init.finish };
}

const isAsked = (h: Host) => h.toApp().some((m) => m.t === 'approve_request');
const cdp = { k: 'cdp', m: { id: 1, method: 'Page.navigate' } };

describe('the relay protocol', () => {
  it('offers version 2 then 1, and reads tagged frames only on version 2', async () => {
    const h = await host({ version: DESKTOP_SUBPROTOCOL, start: { allowedKeys: [{ keyId: 'key_1', profileId: 'agent' }] } });
    expect(h.protocols()).toEqual([DESKTOP_SUBPROTOCOL_2, DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}tok`]);

    const agent = await unkeyedAgent(h, { keyed: undefined, purpose: undefined, channel: undefined });
    await h.sent({ t: 'accept', sessionId: agent.sessionId });
    const channel = await agent.finish(h.frames()[0]!); // no tag in front
    for (const chunk of await channel.seal(enc.encode(JSON.stringify(cdp)))) h.sock().message(chunk, true);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledWith(cdp.m));
  });

  it('unkeyed on version 2: today\'s flow, frames tagged', async () => {
    const h = await host();
    const agent = await unkeyedAgent(h);
    await h.told({ t: 'approve_request', keyName: 'Claude', keyId: 'key_1', keyHint: 'uk_1', keyed: false });
    expect(h.texts()).toEqual([]);
    h.app({ t: 'approve', sessionId: agent.sessionId, decision: 'once' });
    await h.sent({ t: 'accept', sessionId: agent.sessionId });

    const hello = untagFrame(h.frames()[0]!)!;
    expect(hello.channel).toBe(agent.channel);
    const channel = await agent.finish(hello.chunk);
    const command = await channel.seal(enc.encode(JSON.stringify(cdp)));
    h.sock().message(new Uint8Array(3), true); // too short for a tag
    h.binary(agent.channel + 100, command[0]!); // another session's frame
    for (const chunk of command) h.binary(agent.channel, chunk);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledWith(cdp.m));

    h.guards[0]!.emitToAgent({ name: 'human_check', check: { kind: 'challenge', ruleId: 'r', evidence: [], url: 'https://a.test', site: 'a.test' } });
    await vi.waitFor(() => expect(h.frames()).toHaveLength(2));
    expect(untagFrame(h.frames()[1]!)!.channel).toBe(agent.channel);
    expect(h.texts()).toEqual([{ t: 'accept', sessionId: agent.sessionId }]);
    expect(h.toApp()).toContainEqual({ t: 'status', state: 'agent', agent: { keyName: 'Claude', profileId: 'agent', profileName: 'Agent', keyed: false } });
  });

  it('refuses a version 2 request without a channel number', async () => {
    const h = await host();
    const { sessionId } = await unkeyedAgent(h, { channel: undefined });
    await h.sent({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'no channel number' });
  });

  it('a version 1 relay cannot start a keyed attempt: the hint is not read', async () => {
    const h = await host({ version: '' });
    await unkeyedAgent(h, { keyed: true, channel: undefined });
    await h.told({ t: 'approve_request', keyed: false, keyName: 'Claude' });
  });
});

describe('a keyed agent', () => {
  it('keyed browser: accept, hello, confirm, gate waiting, approve_request with the device name, then Chrome, admitted, gate open', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.join();
    const profile = { profileId: 'agent', profileName: 'Agent' };
    const keyId = 'device:ab2c3d4e';
    await vi.waitFor(() => expect(isAsked(h)).toBe(true));
    expect(h.toApp().filter((m) => m.t === 'approve_request')).toEqual([
      { t: 'approve_request', sessionId: agent.sessionId, keyId, keyName: 'Posting agent', keyHint: 'ab2c3d4e', keyed: true, deviceId: 'ab2c3d4e', ...profile },
    ]);
    expect(h.launchChrome).not.toHaveBeenCalled();
    expect(h.texts()).toEqual([{ t: 'accept', sessionId: agent.sessionId }]);

    h.app({ t: 'approve', sessionId: agent.sessionId, decision: 'once' });
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });

    const order = h.steps.flatMap((s) => {
      if ('text' in s) return [s.text.t];
      if ('frame' in s) return ['frame'];
      if ('chrome' in s) return ['chrome'];
      return s.app.t === 'approve_request' ? [s.app.t] : [];
    });
    expect(order).toEqual(['accept', 'frame', 'frame', 'frame', 'approve_request', 'chrome', 'admitted', 'frame']);
    expect(h.texts()[1]).toEqual({ t: 'admitted', sessionId: agent.sessionId });
    expect(h.toApp()).toContainEqual({ t: 'status', state: 'agent', agent: { keyName: 'Posting agent', keyed: true, deviceId: 'ab2c3d4e', ...profile } });
    expect(h.toApp().filter((m) => m.t === 'device_used')).toEqual([{ t: 'device_used', id: 'ab2c3d4e', at: NOW }]);
    expect(h.output()).not.toMatch(/evil/i);

    await agent.write(cdp);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledWith(cdp.m));
  });

  it('always allow for this device and profile skips the question', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
    expect(isAsked(h)).toBe(false);
  });

  it('"always" is stored for the device, and asking every time still asks', async () => {
    const h = await host();
    const first = await keyedAgent(h);
    await first.join();
    await vi.waitFor(() => expect(isAsked(h)).toBe(true));
    h.app({ t: 'approve', sessionId: first.sessionId, decision: 'always' });
    expect(await first.read()).toEqual({ k: 'gate', state: 'open' });
    expect(h.toApp()).toContainEqual({
      t: 'always_allowed', keyId: 'device:ab2c3d4e', keyHint: 'ab2c3d4e', keyName: 'Posting agent', profileId: 'agent', profileName: 'Agent',
    });
    h.relay({ t: 'agent_gone', sessionId: first.sessionId, reason: 'left' });

    h.app({ t: 'settings', allowPrivate: false, askEveryConnect: true, allowedKeys: ALWAYS });
    await h.settle();
    const again = await keyedAgent(h);
    await again.join();
    await h.told({ t: 'approve_request', sessionId: again.sessionId });
  });

  it('an unkeyed request cannot borrow a device\'s always allow', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const agent = await unkeyedAgent(h, { keyId: 'device:ab2c3d4e' });
    await h.told({ t: 'approve_request', sessionId: agent.sessionId, keyed: false });
    expect(h.launchChrome).not.toHaveBeenCalled();
  });

  it('"always" for an unkeyed request that uses a device\'s id is not stored for the device', async () => {
    const h = await host();
    const liar = await unkeyedAgent(h, { keyId: 'device:ab2c3d4e' });
    await h.told({ t: 'approve_request', sessionId: liar.sessionId });
    h.app({ t: 'approve', sessionId: liar.sessionId, decision: 'always' });
    await h.sent({ t: 'accept', sessionId: liar.sessionId });
    expect(h.toApp().some((m) => m.t === 'always_allowed')).toBe(false);
    h.relay({ t: 'agent_gone', sessionId: liar.sessionId, reason: 'left' });

    const agent = await keyedAgent(h);
    await agent.join();
    await h.told({ t: 'approve_request', sessionId: agent.sessionId });
  });

  it('confirms the profile the agent asked for, and refuses one the desktop does not have', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const { sessionId } = await keyedAgent(h, { profile: 'Nope' });
    await h.sent({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'unknown profile: Nope' });
    const agent = await keyedAgent(h, { profile: 'Agent' });
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
  });

  it('a public key that is no key is refused as a failed handshake', async () => {
    const h = await host();
    const { sessionId } = await keyedAgent(h, { agentPublicKey: 'nope' });
    await h.sent({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'handshake failed' });
    const agent = await keyedAgent(h); // the place is free again
    await agent.join();
  });

  it('denied by the person ends with desktop_denied', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.join();
    await vi.waitFor(() => expect(isAsked(h)).toBe(true));
    h.app({ t: 'approve', sessionId: agent.sessionId, decision: 'deny' });
    await agent.ended('desktop_denied');
    expect(h.launchChrome).not.toHaveBeenCalled();
  });

  it('keyed and unanswered for 120 s ends with desktop_not_approved and closes the window', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    await agent.join();
    await vi.waitFor(() => expect(isAsked(h)).toBe(true));
    vi.advanceTimersByTime(DESKTOP_LIMITS.approvalMs);
    await agent.ended('desktop_not_approved');
    expect(h.toApp()).toContainEqual({ t: 'approval_closed', sessionId: agent.sessionId });
    expect(h.toApp()).toContainEqual({ t: 'activity', at: NOW, text: 'Approval timed out for Posting agent' });
  });

  it('no Chrome ends an accepted agent with chrome_missing', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS }, deps: { findBrowser: () => null } });
    const agent = await keyedAgent(h);
    await agent.join();
    await agent.ended('chrome_missing');
    expect(h.toApp()).toContainEqual({ t: 'error', error: 'chrome_missing' });
  });
});

describe('a key that is not accepted', () => {
  const refused = (h: Host, sessionId: string) =>
    expect(h.texts()).toEqual([{ t: 'accept', sessionId }, { t: 'end', sessionId, error: 'device_key_not_accepted' }]);
  const quiet = (h: Host) => expect(h.toApp().filter((m) => m.t !== 'status' && m.t !== 'profiles')).toEqual([]);

  it('an unknown key ends with device_key_not_accepted and no message to the app', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.confirm(OTHER_KEY);
    await agent.ended('device_key_not_accepted');
    refused(h, agent.sessionId);
    expect(h.frames()).toHaveLength(1);
    quiet(h);
  });

  it('no first message within 10 s ends with device_key_not_accepted', async () => {
    const h = await host();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const agent = await keyedAgent(h);
    await agent.next();
    vi.advanceTimersByTime(DESKTOP_LIMITS.confirmMs);
    refused(h, agent.sessionId);
    quiet(h);
  });

  it('no device in the list: refused with device_key_not_accepted', async () => {
    const h = await host({ start: { devices: undefined, onlyKeyed: undefined } });
    const agent = await keyedAgent(h);
    await agent.confirm();
    await agent.ended('device_key_not_accepted');
    refused(h, agent.sessionId);
    quiet(h);
  });

  it('a first message too large for a confirmation ends the attempt', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.next();
    h.binary(agent.channel, new Uint8Array(CONFIRM_MAX_BYTES + 1));
    refused(h, agent.sessionId);
  });

  it('a device whose key is not 32 bytes is skipped with a line that names its id; the others work', async () => {
    const short = b64urlEncode(new Uint8Array(31).fill(5));
    const h = await host({ start: { devices: [{ ...second, key: short }, { ...second, id: 'cc2c3d4e', key: 'no*base64' }, posting] } });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(h.errors().trim().split('\n')).toEqual([
      '[unstuck-desktop] device zz2c3d4e is skipped: its key is damaged',
      '[unstuck-desktop] device cc2c3d4e is skipped: its key is damaged',
    ]);
    expect(h.output()).not.toContain(short);
    expect(h.output()).not.toContain('no*base64');
  });

  it('of two devices with the same key the first counts', async () => {
    const h = await host({ start: { devices: [posting, { ...second, key: posting.key }] } });
    const agent = await keyedAgent(h);
    await agent.join();
    await h.told({ t: 'approve_request', deviceId: posting.id });
  });
});

describe('the device list changes', () => {
  const devices = (list: HostDevice[], onlyKeyed = false) => ({ t: 'devices', devices: list, onlyKeyed });

  it('a device removed during approval is not admitted', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.join();
    await vi.waitFor(() => expect(isAsked(h)).toBe(true));
    h.app(devices([]));
    h.app({ t: 'approve', sessionId: agent.sessionId, decision: 'once' });
    await agent.ended('desktop_stopped');
    expect(h.toApp()).toContainEqual({ t: 'approval_closed', sessionId: agent.sessionId });
    await h.settle();
    expect(h.launchChrome).not.toHaveBeenCalled();
    expect(h.texts()).toHaveLength(2);
  });

  it('a device removed, or given another key, while Chrome starts is not admitted', async () => {
    for (const list of [[], [{ ...posting, key: second.key }]]) {
      let launched!: (c: LaunchedDesktopChrome) => void;
      const launchChrome = vi.fn(() => new Promise<LaunchedDesktopChrome>((r) => (launched = r)));
      const h = await host({ start: { allowedKeys: ALWAYS }, deps: { launchChrome } });
      const agent = await keyedAgent(h);
      await agent.join();
      await vi.waitFor(() => expect(launchChrome).toHaveBeenCalled());
      h.app(devices(list));
      await agent.ended('desktop_stopped');
      launched({ cdp: { onClose: () => {} }, pid: 1, close: async () => {} } as unknown as LaunchedDesktopChrome);
      await h.settle();
      expect(h.texts()).toHaveLength(2);
      expect(h.frames()).toHaveLength(3);
    }
  });

  it('removing a device ends its open session at once; another device\'s stays', async () => {
    const h = await host({ start: { devices: [posting, second], allowedKeys: ALWAYS } });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });

    h.app(devices([{ ...posting, name: 'Renamed' }]));
    await h.settle();
    expect(h.texts().some((m) => m.t === 'end')).toBe(false);
    await agent.write(cdp);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledTimes(1));

    h.app(devices([second]));
    await agent.ended('desktop_stopped');
    expect(h.toApp()).toContainEqual({ t: 'activity', at: NOW, text: 'Agent stopped' });
    const other = await keyedAgent(h);
    await other.join(OTHER_KEY);
    await h.told({ t: 'approve_request', keyName: 'Second agent' });
  });

  it('is not held up by a slow message before it', async () => {
    let launches = 0;
    const h = await host({ start: { allowedKeys: ALWAYS }, deps: {
      launchChrome: async () => {
        launches++;
        return { cdp: { onClose: () => {} }, pid: 1, close: async () => {} } as unknown as LaunchedDesktopChrome;
      },
      launchOrdinary: () => new Promise(() => launches++),
    } });
    quits.pop(); // the browser that never starts would hold up quitting too
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
    h.app({ t: 'profile_create', name: 'Work' });
    h.app({ t: 'open_agent_browser', profileId: 'work' });
    await vi.waitFor(() => expect(launches).toBe(2));
    h.app(devices([]));
    await agent.ended('desktop_stopped');
  });

  it('applies lists in the order they arrive, also while it starts behind a slow message', async () => {
    const slow = () => new Promise<never>(() => {});
    const h = await host({ deps: { launchOrdinary: slow }, then: [
      { t: 'open_agent_browser' }, devices([posting, second]), devices([second]),
    ] });
    quits.pop();
    await h.settle();
    const removed = await keyedAgent(h);
    await removed.confirm();
    await removed.ended('device_key_not_accepted');
    await (await keyedAgent(h)).join(OTHER_KEY);
  });

  it('a list that comes before start is replaced by the one in start', async () => {
    const h = await host({ before: [devices([second])] });
    await (await keyedAgent(h)).join();
  });

  it('settings and answers do not wait behind a slow message either', async () => {
    const h = await host({ deps: { launchOrdinary: () => new Promise(() => {}) } });
    quits.pop();
    h.app({ t: 'profile_create', name: 'Work' });
    h.app({ t: 'open_agent_browser', profileId: 'work' });
    h.app({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: [{ keyId: 'key_1', profileId: 'work' }] });
    await h.settle();
    await unkeyedAgent(h, { profile: 'Work' });
    await h.settle();
    expect(isAsked(h)).toBe(false);
    h.app({ t: 'stop_agent' });
  });

  it('Stop does not wait behind a slow message, whatever the agent is doing', async () => {
    const hanging = () => new Promise<never>(() => {});
    // 'starting': Chrome does not start either, since browsers are opened one at a time.
    for (const stage of ['asking', 'starting', 'connected']) {
      const h = await host({ start: stage === 'asking' ? {} : { allowedKeys: ALWAYS }, deps: { launchOrdinary: hanging } });
      quits.pop();
      const slow = async () => {
        h.app({ t: 'profile_create', name: 'Work' });
        h.app({ t: 'open_agent_browser', profileId: 'work' });
        await h.settle();
      };
      if (stage !== 'connected') await slow();
      const agent = await keyedAgent(h);
      await agent.join();
      if (stage === 'asking') await h.told({ t: 'approve_request', sessionId: agent.sessionId });
      if (stage === 'connected') {
        expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
        await slow();
      }
      await h.settle();
      h.app({ t: 'stop_agent' });
      await agent.ended('desktop_stopped');
      if (stage === 'asking') expect(h.toApp()).toContainEqual({ t: 'approval_closed', sessionId: agent.sessionId });
      else await h.told({ t: 'activity', text: 'Agent stopped' });
      expect(h.texts().filter((m) => m.t === 'end')).toHaveLength(1);
    }
  });

  it('Stop while Chrome starts ends that agent also once Chrome is there; the next one gets in', async () => {
    let ready!: () => void;
    const h = await host({ start: { allowedKeys: ALWAYS }, deps: {
      launchChrome: () => new Promise((r) => {
        ready = () => r({ cdp: { onClose: () => {} }, pid: 1, close: async () => {} } as unknown as LaunchedDesktopChrome);
      }),
    } });
    const agent = await keyedAgent(h);
    await agent.join();
    await vi.waitFor(() => expect(ready).toBeDefined());
    h.app({ t: 'stop_agent' });
    await agent.ended('desktop_stopped');
    ready();
    await h.settle();
    expect(h.texts()).not.toContainEqual({ t: 'admitted', sessionId: agent.sessionId });
    expect(h.guards).toEqual([]);

    const next = await keyedAgent(h);
    await next.join();
    expect(await next.read()).toEqual({ k: 'gate', state: 'open' });
  });

  it('Stop before start, or right behind it, does nothing and the desktop still works', async () => {
    const h = await host({ before: [{ t: 'stop_agent' }], then: [{ t: 'stop_agent' }] });
    expect(h.toApp().filter((m) => m.t === 'activity' || m.t === 'error')).toEqual([]);
    await (await keyedAgent(h)).join();
  });

  it('a damaged entry counts as removed; the rest of the list applies', async () => {
    const h = await host({ start: { devices: [{ ...second, kind: 'fridge' }, posting], allowedKeys: ALWAYS } });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
    h.app({ t: 'devices', devices: [{ ...posting, id: 'NOT-AN-ID' }, second], onlyKeyed: false });
    await agent.ended('desktop_stopped');
    await (await keyedAgent(h)).join(OTHER_KEY);
    expect(h.errors()).toBe('[unstuck-desktop] damaged device entries ignored: 1\n'.repeat(2));
  });

  it('an unusable devices message lets no device in and keeps the switch', async () => {
    for (const bad of [{ devices: 'x', onlyKeyed: false }, { devices: [posting], onlyKeyed: 'no' }, {}]) {
      const h = await host({ start: { onlyKeyed: true, allowedKeys: ALWAYS } });
      const agent = await keyedAgent(h);
      await agent.join();
      expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
      h.app({ t: 'devices', ...bad });
      await agent.ended('desktop_stopped');
      const other = await unkeyedAgent(h);
      await h.sent(expect.objectContaining({ t: 'refuse', sessionId: other.sessionId, error: 'desktop_denied' }));
      expect(h.errors()).toBe('[unstuck-desktop] unusable device list: no device is accepted\n');
    }
  });

  it('an unusable list or switch in start still connects, without devices or with only keyed agents', async () => {
    const h = await host({ start: { devices: 'x', onlyKeyed: 'x' } });
    const agent = await keyedAgent(h);
    await agent.confirm();
    await agent.ended('device_key_not_accepted');
    const other = await unkeyedAgent(h);
    await h.sent(expect.objectContaining({ t: 'refuse', sessionId: other.sessionId, error: 'desktop_denied' }));
  });

  it('"always allow" goes with the key: removed or replaced, the device is asked for again', async () => {
    const rekeyed = { ...posting, key: second.key };
    for (const [steps, key] of [
      [[devices([]), devices([posting])], KEY],
      [[devices([rekeyed])], OTHER_KEY],
      // The app may repeat the old grant while the device is away.
      [[devices([]), { t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: ALWAYS }, devices([rekeyed])], OTHER_KEY],
    ] as const) {
      const h = await host({ start: { allowedKeys: ALWAYS } });
      for (const step of steps) h.app(step);
      await h.settle();
      const agent = await keyedAgent(h);
      await agent.join(key);
      await h.told({ t: 'approve_request', sessionId: agent.sessionId });
    }
    const h = await host({ start: { allowedKeys: ALWAYS } });
    h.app(devices([{ ...posting, name: 'Renamed' }, second]));
    await h.settle();
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
  });

  it('the list and then the settings again bring back what was always allowed while the list was empty', async () => {
    const h = await host({ start: { devices: [], allowedKeys: ALWAYS } });
    h.app(devices([posting]));
    h.app({ t: 'settings', allowPrivate: false, askEveryConnect: false, allowedKeys: ALWAYS });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
    expect(isAsked(h)).toBe(false);
  });

  it('only keyed: an unkeyed agent is refused with desktop_denied and the reason', async () => {
    const detail = 'this desktop only accepts agents with a device key';
    for (const version of [DESKTOP_SUBPROTOCOL_2, DESKTOP_SUBPROTOCOL]) {
      const h = await host({ version, start: { onlyKeyed: true, allowedKeys: [{ keyId: 'key_1', profileId: 'agent' }] } });
      const { sessionId } = await unkeyedAgent(h);
      await h.sent({ t: 'refuse', sessionId, error: 'desktop_denied', detail });
      expect(h.launchChrome).not.toHaveBeenCalled();
      expect(isAsked(h)).toBe(false);
    }
  });

  it('switching to only keyed leaves an open unkeyed session and refuses one that waits', async () => {
    const h = await host();
    const open = await unkeyedAgent(h);
    await h.told({ t: 'approve_request' });
    h.app({ t: 'approve', sessionId: open.sessionId, decision: 'once' });
    await h.sent({ t: 'accept', sessionId: open.sessionId });
    h.app(devices([posting], true));
    await h.settle();
    expect(h.texts()).toHaveLength(1);
    h.relay({ t: 'agent_gone', sessionId: open.sessionId, reason: 'left' });

    h.app(devices([posting], false));
    await h.settle();
    const waiting = await unkeyedAgent(h);
    await h.told({ t: 'approve_request', sessionId: waiting.sessionId });
    h.app(devices([posting], true));
    await h.sent({ t: 'refuse', sessionId: waiting.sessionId, error: 'desktop_denied', detail: 'this desktop only accepts agents with a device key' });
    expect(h.toApp()).toContainEqual({ t: 'approval_closed', sessionId: waiting.sessionId });
  });
});

describe('before the gate opens', () => {
  it('a browser command before the gate opens ends the session', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.join();
    await vi.waitFor(() => expect(isAsked(h)).toBe(true));
    await agent.write(cdp);
    await agent.ended('desktop_stopped');
    expect(h.toApp()).toContainEqual({ t: 'approval_closed', sessionId: agent.sessionId });
    h.app({ t: 'approve', sessionId: agent.sessionId, decision: 'once' });
    await h.settle();
    expect(h.fromAgent).not.toHaveBeenCalled();
    expect(h.launchChrome).not.toHaveBeenCalled();
  });

  it('nor right behind our confirmation, or while Chrome starts', async () => {
    const early = await host({ start: { allowedKeys: ALWAYS } });
    const hasty = await keyedAgent(early);
    await hasty.confirm();
    const send = early.sock().send.bind(early.sock());
    early.sock().send = (data) => {
      send(data);
      if (typeof data !== 'string') queueMicrotask(() => early.binary(hasty.channel, new Uint8Array(30)));
    };
    await hasty.ended('desktop_stopped');
    await early.settle();
    expect(early.texts()).toHaveLength(2);
    expect(early.launchChrome).not.toHaveBeenCalled();

    const launchChrome = vi.fn(() => new Promise<LaunchedDesktopChrome>(() => {}));
    const h = await host({ start: { allowedKeys: ALWAYS }, deps: { launchChrome } });
    quits.pop(); // Chrome never starts, so quitting would wait for it
    const agent = await keyedAgent(h);
    await agent.join();
    await vi.waitFor(() => expect(launchChrome).toHaveBeenCalled());
    await agent.write(cdp);
    await agent.ended('desktop_stopped');
  });

  it('a frame between admitted and the open gate ends it too', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const agent = await keyedAgent(h);
    const send = h.sock().send.bind(h.sock());
    h.sock().send = (data) => {
      send(data);
      if (typeof data === 'string' && data.includes('admitted')) queueMicrotask(() => h.binary(agent.channel, new Uint8Array(30)));
    };
    await agent.join();
    await agent.ended('desktop_stopped');
    expect(h.fromAgent).not.toHaveBeenCalled();
  });

  it('Stop, the agent leaving and a lost relay end an attempt in every stage', async () => {
    const confirming = async (h: Host) => {
      const agent = await keyedAgent(h);
      await agent.next();
      return agent;
    };
    const asking = async (h: Host) => {
      const agent = await keyedAgent(h);
      await agent.join();
      await h.told({ t: 'approve_request', sessionId: agent.sessionId });
      return agent;
    };
    for (const stage of [confirming, asking]) {
      const h = await host();
      const stopped = await stage(h);
      h.app({ t: 'stop_agent' });
      await stopped.ended('desktop_stopped');

      const left = await stage(h);
      const before = h.texts().length;
      h.relay({ t: 'agent_gone', sessionId: left.sessionId, reason: 'left' });
      const busyNoMore = await stage(h);
      expect(h.texts().slice(before)).toEqual([{ t: 'accept', sessionId: busyNoMore.sessionId }]);

      const other = await unkeyedAgent(h);
      await h.sent({ t: 'refuse', sessionId: other.sessionId, error: 'desktop_busy' });

      h.sock().closed(1006, '');
      const after = h.steps.length;
      await h.settle();
      expect(h.steps.slice(after)).toEqual([]);
    }
  });

  it('an agent that leaves while its request is being prepared gets no accept', async () => {
    const h = await host();
    const { sessionId } = await keyedAgent(h);
    h.relay({ t: 'agent_gone', sessionId, reason: 'left' });
    // The right length but no point on the curve, so it fails late.
    const broken = await keyedAgent(h, { agentPublicKey: b64urlEncode(new Uint8Array(65).fill(4)) });
    h.relay({ t: 'agent_gone', sessionId: broken.sessionId, reason: 'left' });
    await h.settle();
    expect(h.texts()).toEqual([]);
    await (await keyedAgent(h)).join();
  });
});

describe('what the relay sends', () => {
  const swap = async (h: Host, sessionId: string) => {
    const from = h.texts().length;
    await unkeyedAgent(h, { sessionId });
    expect(h.texts()[from]).toEqual({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'session id already used' });
    h.app({ t: 'approve', sessionId, decision: 'once' });
    await h.settle();
    expect(h.launchChrome).not.toHaveBeenCalled();
  };

  it('a session id is used once, so an approval cannot be moved to another agent', async () => {
    const h = await host();
    const agent = await keyedAgent(h);
    await agent.join();
    await h.told({ t: 'approve_request', sessionId: agent.sessionId });
    h.relay({ t: 'agent_gone', sessionId: agent.sessionId, reason: 'left' });
    await swap(h, agent.sessionId);

    const unkeyed = await unkeyedAgent(h);
    await h.told({ t: 'approve_request', sessionId: unkeyed.sessionId });
    h.relay({ t: 'agent_gone', sessionId: unkeyed.sessionId, reason: 'left' });
    await swap(h, unkeyed.sessionId);
  });

  it('many other requests do not bring an id back while its approval may still be answered', async () => {
    let at = NOW;
    const h = await host({ deps: { now: () => at } });
    const agent = await unkeyedAgent(h);
    await h.told({ t: 'approve_request', sessionId: agent.sessionId });
    h.relay({ t: 'agent_gone', sessionId: agent.sessionId, reason: 'left' });
    const flood = (name: string) => {
      for (let i = 0; i <= SEEN_AGENT_KEYS_MAX; i++) {
        h.relay({
          t: 'agent', sessionId: `${name}-${i}`, keyId: 'k', keyName: 'X', keyHint: 'x', credential: 'c',
          agentPublicKey: `${name}-${i}`, profile: 'Nope', channel: 1,
        });
      }
    };
    flood('a');
    await swap(h, agent.sessionId);

    at += DESKTOP_LIMITS.admitMs;
    flood('b');
    await unkeyedAgent(h, { sessionId: agent.sessionId });
    await vi.waitFor(() => expect(h.toApp().filter((m) => m.t === 'approve_request')).toHaveLength(2));
  });

  it('takes no request while every id it remembers may still be answered', async () => {
    const h = await host();
    const ask = (i: number) =>
      h.relay({ t: 'agent', sessionId: `q-${i}`, keyId: 'k', keyName: 'X', keyHint: 'x', credential: 'c', agentPublicKey: `q-${i}`, channel: 1 });
    for (let i = 0; i < SEEN_AGENT_KEYS_MAX; i++) {
      ask(i);
      h.relay({ t: 'agent_gone', sessionId: `q-${i}`, reason: 'left' });
    }
    expect(h.texts()).toEqual([]);
    ask(SEEN_AGENT_KEYS_MAX);
    expect(h.texts()).toEqual([{ t: 'refuse', sessionId: `q-${SEEN_AGENT_KEYS_MAX}`, error: 'desktop_busy' }]);
  });

  it('its reason for a lost keyed agent is not shown', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
    h.relay({ t: 'agent_gone', sessionId: agent.sessionId, reason: 'Evil text' });
    await h.told({ t: 'activity', text: 'Posting agent disconnected' });
    expect(h.output()).not.toContain('Evil');
  });
});

describe('computer use', () => {
  const forCu = { purpose: 'computer-use' };
  const goal = { k: 'cu', m: { t: 'goal', text: 'post it' } };
  const ends = (h: Host) => h.texts().filter((m) => m.t === 'end');
  const statuses = (h: Host) => h.toApp().filter((m) => m.t === 'status');
  const works = async (h: Host, agent: Awaited<ReturnType<typeof keyedAgent>>, n: number) => {
    await agent.write({ k: 'cu', m: { n } });
    await h.told({ t: 'cu_in', sessionId: agent.id, m: { n } });
    h.app({ t: 'cu_out', sessionId: agent.id, m: { back: n } });
    expect(await agent.read()).toEqual({ k: 'cu', m: { back: n } });
  };

  it('a keyed computer-use connection is admitted without asking the person', async () => {
    const h = await host({ start: { askEveryConnect: true, onlyKeyed: true } });
    const agent = await keyedAgent(h, forCu);
    await agent.enter();
    const { sessionId } = agent;
    expect(h.texts()).toEqual([{ t: 'accept', sessionId }, { t: 'admitted', sessionId }]);
    expect(h.toApp().filter((m) => m.t !== 'profiles')).toEqual([
      { t: 'status', state: 'ready' },
      { t: 'device_used', id: posting.id, at: NOW },
      { t: 'cu_open', sessionId: agent.id, deviceId: posting.id, kind: 'agent', name: 'Posting agent' },
    ]);
    await works(h, agent, 1);
    h.app({ t: 'cu_end', sessionId: agent.id, error: 'desktop_denied' });
    await agent.ended('desktop_denied');
    await h.told({ t: 'cu_close', sessionId: agent.id });
    expect(h.output()).not.toMatch(/evil/i);
    expect(agent.id).not.toBe(sessionId);
    expect(h.output()).not.toContain(`"${sessionId}"`);
    expect(statuses(h)).toHaveLength(1);
  });

  it('without a device key it is refused, whatever the switch says and on an old relay too', async () => {
    for (const [version, onlyKeyed] of [[DESKTOP_SUBPROTOCOL_2, false], [DESKTOP_SUBPROTOCOL_2, true], [DESKTOP_SUBPROTOCOL, false]] as const) {
      const h = await host({ version, start: { onlyKeyed } });
      const { sessionId } = await unkeyedAgent(h, { ...forCu, keyed: version === DESKTOP_SUBPROTOCOL });
      await h.sent({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'computer use needs a device key' });
      expect(h.texts()).toHaveLength(1);
      expect(isAsked(h)).toBe(false);
    }
  });

  it('a browser command on a computer-use connection is not run', async () => {
    const createProxy = vi.fn();
    const h = await host({ start: { allowedKeys: ALWAYS }, deps: { createProxy } });
    const agent = await keyedAgent(h, forCu);
    await agent.enter();
    await agent.write(cdp);
    await agent.ended('desktop_stopped');
    expect(h.launchChrome).not.toHaveBeenCalled();
    expect(createProxy).not.toHaveBeenCalled();
    expect(h.output()).not.toContain('Page.navigate');
  });

  it('a computer-use message on a browser connection does not reach the app', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const agent = await keyedAgent(h);
    await agent.join();
    expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
    await agent.write(goal);
    await agent.write(cdp);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledWith(cdp.m));
    expect(h.toApp().some((m) => m.t === 'cu_in')).toBe(false);
  });

  it('a browser session and computer use do not disturb each other, and Stop ends only the browser agent', async () => {
    const h = await host({ start: { devices: [posting, second], allowedKeys: ALWAYS } });
    const cu = await keyedAgent(h, forCu);
    await cu.enter(OTHER_KEY);
    const browser = await keyedAgent(h);
    await browser.join();
    expect(await browser.read()).toEqual({ k: 'gate', state: 'open' });
    await h.told({ t: 'status', state: 'agent' });
    await works(h, cu, 1);

    const late = await keyedAgent(h, forCu);
    await late.enter(OTHER_KEY);
    await late.writeBad();
    await late.ended('desktop_stopped');
    expect(statuses(h).map((m) => m.state)).toEqual(['ready', 'agent']);
    await browser.write(cdp);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledWith(cdp.m));

    h.app({ t: 'stop_agent' });
    await browser.ended('desktop_stopped');
    await works(h, cu, 2);
    expect(ends(h)).toHaveLength(2);
  });

  it('removing a device, or giving its id another key, ends its session; a new name does not', async () => {
    for (const list of [[second], [{ ...posting, key: b64urlEncode(new Uint8Array(32).fill(3)) }, second]]) {
      const h = await host({ start: { devices: [posting, second] } });
      const agent = await keyedAgent(h, forCu);
      await agent.enter();
      const other = await keyedAgent(h, forCu);
      await other.enter(OTHER_KEY);
      h.app({ t: 'devices', devices: [{ ...posting, name: 'Renamed' }, second], onlyKeyed: false });
      await works(h, agent, 1);
      h.app({ t: 'devices', devices: list, onlyKeyed: false });
      await agent.ended('desktop_stopped');
      await h.told({ t: 'cu_close', sessionId: agent.id });
      await works(h, other, 2);
    }
  });

  it('losing the relay closes every session', async () => {
    const h = await host();
    const [a, c] = [await keyedAgent(h, forCu), await keyedAgent(h, forCu)];
    await a.enter();
    await c.enter();
    const lost = h.sock();
    lost.closed(1006, '');
    for (const { id } of [a, c]) await h.told({ t: 'cu_close', sessionId: id });
    h.app({ t: 'cu_out', sessionId: a.id, m: {} });
    await h.settle();
    expect(ends(h)).toEqual([]);

    await vi.waitFor(() => expect(h.sock()).not.toBe(lost), 3000);
    h.sock().open();
    await (await keyedAgent(h, forCu)).enter();
    expect(ends(h)).toEqual([]);
  });

  it('quitting tells the relay, and the other side leaving closes only its session', async () => {
    const h = await host();
    const left = await keyedAgent(h, forCu);
    await left.enter();
    const stays = await keyedAgent(h, forCu);
    await stays.enter();
    h.relay({ t: 'agent_gone', sessionId: left.sessionId, reason: 'Evil text' });
    await h.told({ t: 'cu_close', sessionId: left.id });
    await works(h, stays, 1);
    await quits.pop()!();
    expect(ends(h)).toEqual([{ t: 'end', sessionId: stays.sessionId, error: 'desktop_stopped' }]);
    expect(h.output()).not.toContain('Evil');
  });

  it('a channel number that is in use is refused, and its session goes on', async () => {
    const h = await host({ start: { allowedKeys: ALWAYS } });
    const cu = await keyedAgent(h, forCu);
    await cu.enter();
    const browser = await keyedAgent(h);
    await browser.join();
    expect(await browser.read()).toEqual({ k: 'gate', state: 'open' });
    for (const [channel, purpose] of [[cu.channel, 'browser'], [cu.channel, 'computer-use'], [browser.channel, 'computer-use']]) {
      const { sessionId } = await keyedAgent(h, { channel, purpose });
      await h.sent({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'channel number already used' });
    }
    await works(h, cu, 1);
    await browser.write(cdp);
    await vi.waitFor(() => expect(h.fromAgent).toHaveBeenCalledWith(cdp.m));
  });

  it.each([['computer-use', 'computer-use'], ['computer-use', 'browser'], ['browser', 'computer-use'], ['browser', 'browser']])(
    'the id of a live session is not free again after thousands of requests: %s, then %s', async (first, then) => {
    const h = await host({ start: { devices: [posting, second], allowedKeys: ALWAYS } });
    const live = await keyedAgent(h, { purpose: first });
    if (first === 'browser') {
      await live.join();
      expect(await live.read()).toEqual({ k: 'gate', state: 'open' });
    } else await live.enter();
    for (let i = 0; i <= SEEN_AGENT_KEYS_MAX; i++) {
      h.relay({
        t: 'agent', sessionId: `junk-${i}`, keyId: 'k', keyName: 'X', keyHint: 'x', credential: 'c',
        agentPublicKey: `junk-${i}`, purpose: 'browser', profile: 'Nope', channel: 0xffffffff,
      });
    }
    await keyedAgent(h, { purpose: then, sessionId: live.sessionId });
    expect(h.texts().at(-1)).toEqual({ t: 'refuse', sessionId: live.sessionId, error: 'desktop_denied', detail: 'session id already used' });
    if (first === 'computer-use') await works(h, live, 1);
    expect(h.toApp().filter((m) => m.t === 'cu_open')).toHaveLength(first === 'computer-use' ? 1 : 0);
  });

  it('takes no request once it is quitting', async () => {
    const h = await host();
    const agent = await keyedAgent(h, forCu);
    await agent.enter();
    const send = h.sock().send.bind(h.sock());
    let asked = 0;
    h.sock().send = (data) => {
      send(data);
      if (typeof data !== 'string' || !data.includes('"end"')) return;
      asked++;
      for (const purpose of ['browser', 'computer-use']) {
        h.relay({ t: 'agent', sessionId: `late-${purpose}`, keyId: 'k', keyName: 'X', keyHint: 'x', credential: 'c', agentPublicKey: purpose, purpose, channel: 900 });
      }
    };
    await quits.pop()!();
    expect(asked).toBe(1);
    expect(isAsked(h)).toBe(false);
    expect(h.texts().at(-1)).toEqual({ t: 'end', sessionId: agent.sessionId, error: 'desktop_stopped' });
  });

  it('messages for the app\'s sessions do nothing before there is a relay', async () => {
    const h = await host({ before: [{ t: 'cu_out', sessionId: 's', m: {} }, { t: 'cu_end', sessionId: 's', error: 'desktop_stopped' }] });
    await (await keyedAgent(h, forCu)).enter();
  });
});

it('no stderr line or stdout message ever contains a key', async () => {
  const h = await host({ start: { devices: [posting, { ...second, key: `${second.key}AAAA` }] } });
  h.app({ t: 'devices', devices: [posting, { ...second, kind: second.key }, { ...second, id: second.key }], onlyKeyed: false });
  h.raw.write(`${JSON.stringify({ t: 'devices', devices: [posting], onlyKeyed: false }).slice(0, -1)}\n`);
  const agent = await keyedAgent(h);
  await agent.join();
  await vi.waitFor(() => expect(isAsked(h)).toBe(true));
  h.app({ t: 'approve', sessionId: agent.sessionId, decision: 'always' });
  expect(await agent.read()).toEqual({ k: 'gate', state: 'open' });
  h.app({ t: 'devices', devices: [], onlyKeyed: true });
  await agent.ended('desktop_stopped');
  const refused = await keyedAgent(h);
  await refused.confirm();
  await refused.ended('device_key_not_accepted');
  const everything = h.output() + JSON.stringify(h.texts());
  for (const secret of [posting.key, second.key, desktop.jwk.d!]) expect(everything).not.toContain(secret);
});
