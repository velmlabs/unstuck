import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import {
  DESKTOP_CHUNK_BYTES,
  DESKTOP_LIMITS,
  createKeyedController,
  exportDevicePublicKey,
  newDeviceKeyPair,
  type DesktopChannel,
  type HostToRelay,
  type KeyedDevice,
} from '@velmlabs/unstuck-protocol';
import type { SidecarToApp } from '../../src/desktop/app-protocol';
import { CU_DEPTH_MAX, CU_LINE_MAX_BYTES, CU_SESSIONS_MAX, CuSessions, type CuDevice } from '../../src/desktop/cu-sessions';

const enc = new TextEncoder();
const dec = new TextDecoder();
const NOW = 1_700_000_000_000;
type Device = CuDevice & KeyedDevice;
const posting: Device = { id: 'ab2c3d4e', name: 'Posting agent', kind: 'agent', key: new Uint8Array(32).fill(7) };
const phone: Device = { id: 'zz2c3d4e', name: 'My phone', kind: 'phone', key: new Uint8Array(32).fill(9) };

let pair: CryptoKeyPair;
let publicKey: string;
beforeAll(async () => {
  pair = await newDeviceKeyPair();
  publicKey = await exportDevicePublicKey(pair.publicKey);
});
afterEach(() => void vi.useRealTimers());

type Step = { relay: HostToRelay } | { chunk: Uint8Array; channel: number } | { app: SidecarToApp };

function setup(devices: Device[] = [posting, phone]) {
  const steps: Step[] = [];
  const list = { devices };
  const hooks = { sendChunk: (_channel: number, _chunk: Uint8Array) => {} };
  const cu = new CuSessions({
    privateKey: pair.privateKey,
    publicKey,
    devices: () => list.devices,
    toRelay: (relay) => void steps.push({ relay }),
    sendChunk: (channel, chunk) => {
      steps.push({ chunk, channel });
      hooks.sendChunk(channel, chunk);
    },
    toApp: (app) => void steps.push({ app }),
    now: () => NOW,
  });
  const relay = () => steps.flatMap((s) => ('relay' in s ? [s.relay] : []));
  const app = () => steps.flatMap((s) => ('app' in s ? [s.app] : []));
  const chunks = (channel: number) => steps.flatMap((s) => ('chunk' in s && s.channel === channel ? [s.chunk] : []));

  /** A controller on this channel, before it answers the hello. */
  async function start(channel: number, extra: { agentPublicKey?: string; profile?: string } = {}) {
    const sessionId = `s${channel}`;
    const controller = await createKeyedController();
    const connected = cu.connect({
      t: 'agent', sessionId, keyId: 'key_evil', keyName: 'Evil', keyHint: 'evil', credential: 'cred',
      agentPublicKey: controller.publicKey, keyed: true, purpose: 'computer-use', channel, ...extra,
    });
    let read = 0;
    let sealed!: DesktopChannel;
    const next = async () => {
      await vi.waitFor(() => expect(chunks(channel).length).toBeGreaterThan(read));
      return chunks(channel)[read++]!;
    };
    const c = {
      sessionId, connected, next,
      /** What the app calls the session. Known once joined, so join one after the other. */
      id: '',
      async confirm(key: Uint8Array) {
        const done = await controller.finish({
          desktopPublicKey: publicKey, hello: await next(), deviceKey: key,
          ctx: { sessionId, purpose: 'computer-use', ...(extra.profile !== undefined ? { profile: extra.profile } : {}) },
        });
        sealed = done.channel;
        cu.frame(channel, done.confirm);
        return done;
      },
      async join(key: Uint8Array = posting.key) {
        const opened = () => app().flatMap((m) => (m.t === 'cu_open' ? [m.sessionId] : []));
        const before = opened().length;
        const { checkDesktop } = await c.confirm(key);
        expect(await checkDesktop(await next())).toBe(true);
        expect(await c.read()).toEqual({ k: 'gate', state: 'open' });
        await vi.waitFor(() => expect(opened()).toHaveLength(before + 1));
        c.id = opened()[before]!;
        return c;
      },
      async read() {
        for (;;) {
          const opened = await sealed.open(await next());
          if (opened !== 'pending') return JSON.parse(dec.decode(opened!));
        }
      },
      async writeText(text: string) {
        for (const chunk of await sealed.seal(enc.encode(text))) cu.frame(channel, chunk);
      },
      write: (msg: object) => c.writeText(JSON.stringify(msg)),
      got: () => app().flatMap((m) => (m.t === 'cu_in' && m.sessionId === c.id ? [m.m] : [])),
      ended: (error = 'desktop_stopped') => vi.waitFor(() => expect(relay()).toContainEqual({ t: 'end', sessionId, error })),
      closes: () => app().filter((m) => m.t === 'cu_close' && m.sessionId === c.id).length,
    };
    return c;
  }
  const join = async (channel: number, key?: Uint8Array) => (await start(channel)).join(key);
  return { cu, steps, list, hooks, relay, app, chunks, start, join };
}
type Setup = ReturnType<typeof setup>;

/** The session on `other` still passes a message each way. */
async function stillWorks(t: Setup, other: Awaited<ReturnType<Setup['start']>>) {
  const n = other.got().length;
  await other.write({ k: 'cu', m: { still: n } });
  await vi.waitFor(() => expect(other.got().slice(n)).toEqual([{ still: n }]));
  t.cu.out(other.id, { here: n });
  expect(await other.read()).toEqual({ k: 'cu', m: { here: n } });
}

const settle = () => new Promise<void>((r) => setTimeout(r, 30));

describe('getting in', () => {
  it('a keyed computer-use connection is admitted without asking the person', async () => {
    const t = setup();
    const c = await t.join(1, phone.key);
    const order = t.steps.map((s) => ('relay' in s ? s.relay.t : 'app' in s ? s.app.t : 'chunk'));
    // Hello; our confirmation; the open gate.
    expect(order).toEqual(['accept', 'chunk', 'chunk', 'device_used', 'admitted', 'chunk', 'cu_open']);
    expect(t.app()).toEqual([
      { t: 'device_used', id: phone.id, at: NOW },
      { t: 'cu_open', sessionId: c.id, deviceId: phone.id, kind: 'phone', name: 'My phone' },
    ]);
    // The relay chose 's1'; the app gets a name for the session that the relay can't choose.
    expect(c.id).toMatch(/^[0-9a-f-]{36}$/);
    expect(t.relay()).toEqual([{ t: 'accept', sessionId: 's1' }, { t: 'admitted', sessionId: 's1' }]);
  });

  it('the profile that the relay passes on is part of the handshake', async () => {
    const t = setup();
    await (await t.start(1, { profile: 'Work' })).join();
  });

  it('a wrong key, or none in time, ends the attempt and the app hears nothing', async () => {
    const t = setup([posting]);
    const c = await t.start(1);
    await c.confirm(phone.key);
    await c.ended('device_key_not_accepted');
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const slow = await t.start(2);
    await slow.connected;
    vi.advanceTimersByTime(DESKTOP_LIMITS.confirmMs);
    expect(t.relay()).toContainEqual({ t: 'end', sessionId: 's2', error: 'device_key_not_accepted' });
    expect(t.app()).toEqual([]);
    expect(t.cu.has(1) || t.cu.has(2)).toBe(false);
  });

  it('a public key that is no key is refused', async () => {
    const t = setup();
    await (await t.start(1, { agentPublicKey: 'nope' })).connected;
    expect(t.relay()).toEqual([{ t: 'refuse', sessionId: 's1', error: 'desktop_denied', detail: 'handshake failed' }]);
    expect(t.cu.has(1)).toBe(false);
  });

  it('one that leaves before the hello is ready, or before it confirms, gets nothing more', async () => {
    const t = setup();
    const c = await t.start(1);
    t.cu.gone('s1');
    await c.connected;
    expect(t.steps).toEqual([]);
    const later = await t.start(2);
    await later.connected;
    t.cu.gone('s2');
    await later.confirm(posting.key);
    await settle();
    expect(t.relay()).toEqual([{ t: 'accept', sessionId: 's2' }]);
    expect(t.app()).toEqual([]);
  });

  it(`takes ${CU_SESSIONS_MAX} at once, attempts included, and refuses one more as busy`, async () => {
    const t = setup();
    for (let i = 1; i < CU_SESSIONS_MAX; i++) await t.join(i);
    await (await t.start(CU_SESSIONS_MAX)).connected;
    await (await t.start(99)).connected;
    expect(t.relay().at(-1)).toEqual({ t: 'refuse', sessionId: 's99', error: 'desktop_busy' });
    t.cu.gone('s1');
    await t.join(100);
  });

  it('a frame before the gate is open ends the session, and the app never hears of it', async () => {
    const t = setup();
    const c = await t.start(1);
    // Our confirmation is the second chunk; the gate is not open yet right behind it.
    t.hooks.sendChunk = (channel) => {
      if (t.chunks(channel).length === 2) queueMicrotask(() => t.cu.frame(channel, new Uint8Array(30)));
    };
    await c.confirm(posting.key);
    await c.ended();
    await settle();
    expect(t.app().map((m) => m.t)).toEqual(['device_used']);
  });
});

describe('messages', () => {
  it('passes messages both ways in order', async () => {
    const t = setup();
    const c = await t.join(1);
    const sent = Array.from({ length: 20 }, (_, n) => ({ t: 'goal', n, text: n % 5 ? 'x' : 'é😀'.repeat(60_000) }));
    for (const m of sent) await c.write({ k: 'cu', m });
    await vi.waitFor(() => expect(c.got()).toHaveLength(sent.length));
    expect(c.got()).toEqual(sent);

    const large = { t: 'shot', data: 'y'.repeat(3 * DESKTOP_CHUNK_BYTES) };
    for (const m of [large, { n: 1 }, { n: 2 }]) t.cu.out(c.id, m);
    for (const m of [large, { n: 1 }, { n: 2 }]) expect(await c.read()).toEqual({ k: 'cu', m });
  });

  it('several sessions run side by side, each with its own messages', async () => {
    const t = setup();
    const [a, b] = [await t.join(1), await t.join(2, phone.key)];
    const again = await t.join(3); // the same device a second time
    for (const c of [a, b, again]) await stillWorks(t, c);
    expect(t.app().filter((m) => m.t === 'cu_open')).toHaveLength(3);
    t.cu.gone('s1');
    expect([a.closes(), b.closes(), again.closes()]).toEqual([1, 0, 0]);
    for (const c of [b, again]) await stillWorks(t, c);
  });

  const nested = (depth: number) => `{"k":"cu","m":${'{"a":'.repeat(depth)}1${'}'.repeat(depth)}}`;
  /** A message whose line for the app has exactly this many bytes. */
  const sized = (bytes: number) => {
    const empty = JSON.stringify({ t: 'cu_in', sessionId: crypto.randomUUID(), m: { a: '' } }).length;
    return JSON.stringify({ k: 'cu', m: { a: 'x'.repeat(bytes - empty) } });
  };

  describe('a message over 1 MiB, or not {k:"cu"}, ends that session only', () => {
    const bad: Record<string, string> = {
      'one byte over for the app': sized(CU_LINE_MAX_BYTES + 1),
      'far over': JSON.stringify({ k: 'cu', m: { secret: 'x'.repeat(8 * DESKTOP_CHUNK_BYTES) } }),
      'over, but not for the app': `{"k":"cu",${' '.repeat(CU_LINE_MAX_BYTES)}"m":{}}`,
      'longer for the app than it came': `{"k":"cu","m":{"a":[${Array(100_000).fill('1e20').join()}]}}`,
      'a browser command': '{"k":"cdp","m":{"secret":1}}',
      'a gate': '{"k":"gate","state":"open"}',
      'no object': '{"k":"cu","m":"secret"}',
      'a list': '{"k":"cu","m":["secret"]}',
      'one field more': '{"k":"cu","m":{},"secret":1}',
      'no JSON': 'secret',
      'nothing': '',
      'half a surrogate pair in a text': '{"k":"cu","m":{"a":[{"b":"secret \\ud83d"}]}}',
      'half a surrogate pair in a name': '{"k":"cu","m":{"\\ude00":1}}',
      'nested too deep for the app': nested(CU_DEPTH_MAX + 1),
      'nested so deep that writing it fails': nested(100_000),
    };
    it.each(Object.entries(bad))('%s', async (_what, text) => {
      const t = setup();
      const [other, c] = [await t.join(1), await t.join(2, phone.key)];
      await c.writeText(text);
      await c.ended();
      expect(c.got()).toEqual([]);
      expect(c.closes()).toBe(1);
      expect(JSON.stringify([t.relay(), t.app()])).not.toContain('secret');
      await stillWorks(t, other);
      expect(t.relay().filter((m) => m.t === 'end')).toHaveLength(1);
    });
  });

  it('the largest and the deepest message, and whole surrogate pairs, pass', async () => {
    const t = setup();
    const c = await t.join(1);
    await c.writeText(sized(CU_LINE_MAX_BYTES));
    await c.writeText(nested(CU_DEPTH_MAX));
    await c.writeText('{"k":"cu","m":{"\\ud83d\\ude00":"\\\\ud83d"}}');
    await vi.waitFor(() => expect(c.got()).toHaveLength(3));
    expect(Buffer.byteLength(JSON.stringify({ t: 'cu_in', sessionId: c.id, m: c.got()[0] }))).toBe(CU_LINE_MAX_BYTES);
    expect(c.got()[2]).toEqual({ '😀': '\\ud83d' });
  });

  it('a message that is too long ends the session before its last part comes', async () => {
    const t = setup();
    const c = await t.join(1);
    const parts: Uint8Array[] = [];
    const frame = vi.spyOn(t.cu, 'frame').mockImplementation((_channel, chunk) => void parts.push(chunk));
    await c.writeText('x'.repeat(8 * DESKTOP_CHUNK_BYTES));
    frame.mockRestore();
    for (const part of parts.slice(0, 5)) t.cu.frame(1, part);
    await c.ended();
  });

  it('a chunk that does not decrypt ends that session only', async () => {
    const t = setup();
    const [other, c] = [await t.join(1), await t.join(2)];
    t.cu.frame(2, new Uint8Array(40));
    t.cu.frame(77, new Uint8Array(40)); // nobody's
    await c.ended();
    await stillWorks(t, other);
  });

  it('cu_out for a closed session is ignored', async () => {
    const t = setup();
    const c = await t.join(1);
    t.cu.gone(c.sessionId);
    const before = t.steps.length;
    t.cu.out(c.id, { a: 1 });
    t.cu.out('never', { a: 1 });
    t.cu.end(c.id, 'desktop_stopped');
    t.cu.gone(c.sessionId);
    await settle();
    expect(t.steps).toHaveLength(before);
  });

  it('a message that cannot be sent ends the session', async () => {
    const t = setup();
    const c = await t.join(1);
    t.hooks.sendChunk = () => {
      throw new Error('socket closed');
    };
    t.cu.out(c.id, { a: 1 });
    await c.ended();
    expect(c.closes()).toBe(1);
  });
});

describe('ending', () => {
  it('when the app ends a session, what it sent before arrives first', async () => {
    const t = setup();
    const c = await t.join(1);
    t.cu.out(c.id, { last: 'x'.repeat(DESKTOP_CHUNK_BYTES) });
    t.cu.end(c.id, 'desktop_denied');
    expect(c.closes()).toBe(1);
    await c.ended('desktop_denied');
    expect('relay' in t.steps.at(-1)!).toBe(true);
    expect(await c.read()).toMatchObject({ k: 'cu', m: { last: expect.any(String) } });
  });

  it('the channel number and the relay\'s id stay taken until everything sent before has left', async () => {
    const t = setup();
    for (const [channel, end] of [[1, (id: string) => t.cu.end(id, 'desktop_stopped')], [2, () => t.cu.gone('s2')]] as const) {
      const c = await t.join(channel);
      const free = () => !t.cu.has(channel) && !t.cu.hasRelayId(c.sessionId);
      t.cu.out(c.id, { last: 'x'.repeat(DESKTOP_CHUNK_BYTES) });
      let freeTooEarly = false;
      t.hooks.sendChunk = () => void (freeTooEarly ||= free());
      const before = t.chunks(channel).length;
      end(c.id);
      expect([c.closes(), free()]).toEqual([1, false]);
      t.cu.frame(channel, new Uint8Array(30)); // still from the old one: ignored
      await vi.waitFor(() => expect(free()).toBe(true));
      expect(t.chunks(channel)).toHaveLength(before + 2);
      expect(freeTooEarly).toBe(false);
    }
  });

  it('a removed device\'s session ends and the app gets cu_close', async () => {
    const t = setup();
    const [gone, other, twice] = [await t.join(1), await t.join(2, phone.key), await t.join(3)];
    t.cu.removeDevices(new Set([phone.id]));
    expect([gone.closes(), other.closes(), twice.closes()]).toEqual([1, 0, 1]);
    await gone.ended();
    await twice.ended();
    await stillWorks(t, other);
  });

  it('a device removed between its key and the open gate is not reported to the app', async () => {
    const t = setup();
    const c = await t.start(1);
    t.hooks.sendChunk = (channel) => {
      if (t.chunks(channel).length === 2) queueMicrotask(() => t.cu.removeDevices(new Set()));
    };
    await c.confirm(posting.key);
    await c.ended();
    await settle();
    expect(t.app().map((m) => m.t)).toEqual(['device_used']);
  });

  it('closing all ends sessions and attempts, once each', async () => {
    const t = setup();
    const open = await t.join(1);
    const waiting = await t.start(2);
    await waiting.connected;
    const preparing = await t.start(3);
    await t.cu.closeAll();
    await preparing.connected;
    await waiting.confirm(posting.key);
    await settle();
    expect(t.relay().filter((m) => m.t === 'end').map((m) => m.sessionId).sort()).toEqual(['s1', 's2', 's3']);
    expect(open.closes()).toBe(1);
    expect(t.app().filter((m) => m.t === 'cu_close')).toHaveLength(1);
    expect([1, 2, 3].some((n) => t.cu.has(n))).toBe(false);
  });
});
