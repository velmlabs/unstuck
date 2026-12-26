import { createDecipheriv, createPrivateKey, createPublicKey, diffieHellman, hkdfSync } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { exportDevicePublicKey, newDeviceKeyPair } from '../src/alerts';
import { desktopHandshakeAccept, desktopHandshakeInit } from '../src/desktop';
import { createKeyedController, keyedDesktopAccept, type KeyedContext, type KeyedDevice } from '../src/desktop-keyed';
import { b64urlDecode, b64urlEncode } from '../src/e2e';
import * as publicApi from '../src/index';

const enc = new TextEncoder();
const dec = new TextDecoder();
const ctx: KeyedContext = { sessionId: 'sess_keyed_1', purpose: 'browser', profile: 'work' };
const newKey = () => crypto.getRandomValues(new Uint8Array(32));
const device = (id = 'ab2c3d4e'): KeyedDevice => ({ id, key: newKey() });
const freshPublicKey = async () => exportDevicePublicKey((await newDeviceKeyPair()).publicKey);

interface Over {
  devices?: KeyedDevice[];
  /** What the controller holds or is told; the desktop keeps the real value. */
  deviceKey?: Uint8Array;
  ctx?: Partial<KeyedContext>;
  desktopPublicKey?: string;
  hello?: (real: Uint8Array) => Uint8Array;
  /** What the desktop is told is the controller's key. */
  controllerPublicKey?: string;
}

/** Runs both sides up to the controller's first message. `over` is what a relay (or a wrong key) changes on the way. */
async function pair(over: Over = {}) {
  const desktopPair = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(desktopPair.publicKey);
  const devices = over.devices ?? [device()];
  const controller = await createKeyedController();
  const accept = () => keyedDesktopAccept({
    desktopPrivateKey: desktopPair.privateKey, desktopPublicKey, ctx,
    controllerPublicKey: over.controllerPublicKey ?? controller.publicKey,
  });
  const desktop = await accept();
  const agent = await controller.finish({
    desktopPublicKey: over.desktopPublicKey ?? desktopPublicKey,
    hello: over.hello?.(desktop.hello) ?? desktop.hello,
    deviceKey: over.deviceKey ?? devices[0]!.key,
    ctx: { ...ctx, ...over.ctx },
  });
  return { devices, desktop, agent, accept, controller, desktopPair, desktopPublicKey };
}

const helloFor = (publicKey: string) => new Uint8Array([0x01, ...b64urlDecode(publicKey)!]);
const text = (opened: Uint8Array | null | 'pending') => (opened instanceof Uint8Array ? dec.decode(opened) : opened);

describe('keyed desktop handshake', () => {
  it('both sides confirm and then talk both ways', async () => {
    const { desktop, agent, devices } = await pair();
    const r = (await desktop.identify(agent.confirm, devices))!;
    expect(r.device).toBe(devices[0]);
    expect(await agent.checkDesktop(r.confirm)).toBe(true);
    const [up] = await agent.channel.seal(enc.encode('ping'));
    expect(text(await r.channel.open(up!))).toBe('ping');
    const [down] = await r.channel.seal(enc.encode('pong'));
    expect(text(await agent.channel.open(down!))).toBe('pong');
  });

  it('finds the right one among 32 devices', async () => {
    const devices = Array.from({ length: 32 }, (_, i) => device(`device${String.fromCharCode(97 + (i >> 4), 97 + (i & 15))}`));
    const { desktop, agent } = await pair({ devices, deviceKey: devices[31]!.key });
    const r = (await desktop.identify(agent.confirm, devices))!;
    expect(r.device.id).toBe(devices[31]!.id);
    expect(await agent.checkDesktop(r.confirm)).toBe(true);
  });

  it('a wrong key is refused', async () => {
    const { desktop, agent, devices } = await pair({ deviceKey: newKey() });
    expect(await desktop.identify(agent.confirm, devices)).toBeNull();
  });

  it('an empty device list identifies nobody', async () => {
    const { desktop, agent } = await pair();
    expect(await desktop.identify(agent.confirm, [])).toBeNull();
  });

  it.each([
    ['sessionId', { sessionId: 'sess_keyed_2' }],
    ['purpose', { purpose: 'computer-use' }],
    ['profile', { profile: 'home' }],
  ] as [string, Partial<KeyedContext>][])('a changed %s is refused', async (_, change) => {
    const { desktop, agent, devices } = await pair({ ctx: change });
    expect(await desktop.identify(agent.confirm, devices)).toBeNull();
  });

  it('no profile and an empty profile are the same', async () => {
    const desktopPair = await newDeviceKeyPair();
    const desktopPublicKey = await exportDevicePublicKey(desktopPair.publicKey);
    const controller = await createKeyedController();
    const d = device();
    const bare = { sessionId: 'sess_keyed_1', purpose: 'browser' } as const;
    const desktop = await keyedDesktopAccept({
      desktopPrivateKey: desktopPair.privateKey, desktopPublicKey, controllerPublicKey: controller.publicKey, ctx: bare,
    });
    const agent = await controller.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: d.key, ctx: { ...bare, profile: '' } });
    expect((await desktop.identify(agent.confirm, [d]))?.device).toBe(d);
  });

  it('a swapped desktop static key, desktop fresh key or controller key is refused', async () => {
    const other = await freshPublicKey();
    for (const over of [{ desktopPublicKey: other }, { hello: () => helloFor(other) }, { controllerPublicKey: other }]) {
      const { desktop, agent, devices } = await pair(over);
      expect(await desktop.identify(agent.confirm, devices)).toBeNull();
    }
  });

  it('a relay holding both its own key pairs but no device key is refused by both sides', async () => {
    const real = await pair();
    const guess = device();
    // Towards the desktop the relay plays the controller, with its own fresh key.
    const asController = await createKeyedController();
    const toDesktop = await keyedDesktopAccept({
      desktopPrivateKey: real.desktopPair.privateKey, desktopPublicKey: real.desktopPublicKey, controllerPublicKey: asController.publicKey, ctx,
    });
    const forged = await asController.finish({ desktopPublicKey: real.desktopPublicKey, hello: toDesktop.hello, deviceKey: guess.key, ctx });
    expect(await toDesktop.identify(forged.confirm, real.devices)).toBeNull();

    // Towards the controller it plays the desktop, with its own static and fresh keys.
    const relayPair = await newDeviceKeyPair();
    const relayPublicKey = await exportDevicePublicKey(relayPair.publicKey);
    const controller = await createKeyedController();
    const asDesktop = async (controllerPublicKey: string) =>
      keyedDesktopAccept({ desktopPrivateKey: relayPair.privateKey, desktopPublicKey: relayPublicKey, controllerPublicKey, ctx });
    const fake = await asDesktop(controller.publicKey);
    const agent = await controller.finish({ desktopPublicKey: relayPublicKey, hello: fake.hello, deviceKey: real.devices[0]!.key, ctx });
    expect(await fake.identify(agent.confirm, [guess])).toBeNull();
    // Its best answer: a genuine desktop confirmation under the key it guessed.
    const own = await createKeyedController();
    const ownDesktop = await asDesktop(own.publicKey);
    const ownAgent = await own.finish({ desktopPublicKey: relayPublicKey, hello: ownDesktop.hello, deviceKey: guess.key, ctx });
    const answer = (await ownDesktop.identify(ownAgent.confirm, [guess]))!.confirm;
    expect(await agent.checkDesktop(answer)).toBe(false);
  });

  it('checkDesktop is false for a wrong, repeated or controller-made answer', async () => {
    const wrong = await pair();
    const answer = (await wrong.desktop.identify(wrong.agent.confirm, wrong.devices))!.confirm;
    answer[0]! ^= 1;
    expect(await wrong.agent.checkDesktop(answer)).toBe(false);
    answer[0]! ^= 1;
    expect(await wrong.agent.checkDesktop(answer)).toBe(false);

    const otherText = await pair();
    const r = (await otherText.desktop.identify(otherText.agent.confirm, otherText.devices))!;
    const [second] = await r.channel.seal(enc.encode('unstuck-confirm-desktop'));
    expect(await otherText.agent.checkDesktop(second!)).toBe(false); // not the desktop's first message

    const repeated = await pair();
    const once = (await repeated.desktop.identify(repeated.agent.confirm, repeated.devices))!.confirm;
    expect(await repeated.agent.checkDesktop(once)).toBe(true);
    expect(await repeated.agent.checkDesktop(once)).toBe(false);

    const reflected = await pair();
    expect(await reflected.agent.checkDesktop(reflected.agent.confirm)).toBe(false);
  });

  it('the first message replayed into a new session is refused', async () => {
    const { desktop, agent, devices, accept } = await pair();
    expect(await desktop.identify(agent.confirm, devices)).not.toBeNull();
    // Same controller key, session id and context: only the desktop's fresh key differs.
    expect(await (await accept()).identify(agent.confirm, devices)).toBeNull();
  });

  it('identify works once: a second call finds nobody, whatever the first one gave', async () => {
    const good = await pair();
    const both = await Promise.all([1, 2].map(() => good.desktop.identify(good.agent.confirm, good.devices)));
    expect(both.map((r) => r !== null)).toEqual([true, false]);
    const bad = await pair();
    expect(await bad.desktop.identify(new Uint8Array(47), bad.devices)).toBeNull();
    expect(await bad.desktop.identify(bad.agent.confirm, bad.devices)).toBeNull();
  });

  it('a version 2 agent message is refused by identify, and a version 3 one by the version 2 channel', async () => {
    const { desktopPair, desktopPublicKey, devices } = await pair();
    const v2 = await desktopHandshakeInit(desktopPublicKey, ctx.sessionId);
    const v3Desktop = await keyedDesktopAccept({ desktopPrivateKey: desktopPair.privateKey, desktopPublicKey, controllerPublicKey: v2.agentPublicKey, ctx });
    const [old] = await (await v2.finish(v3Desktop.hello)).seal(enc.encode('unstuck-confirm-controller'));
    expect(await v3Desktop.identify(old!, devices)).toBeNull();

    const v3 = await createKeyedController();
    const v2Desktop = await desktopHandshakeAccept(desktopPair.privateKey, v3.publicKey, ctx.sessionId);
    const agent = await v3.finish({ desktopPublicKey, hello: v2Desktop.hello, deviceKey: devices[0]!.key, ctx });
    expect(await v2Desktop.channel.open(agent.confirm)).toBeNull();
  });

  it('hostile first messages and answers give null and false, never an error', async () => {
    for (const bytes of [new Uint8Array(0), new Uint8Array(20), new Uint8Array(47), new Uint8Array(300_000).fill(0xff)]) {
      const { desktop, agent, devices } = await pair();
      expect(await desktop.identify(bytes, devices)).toBeNull();
      expect(await agent.checkDesktop(bytes)).toBe(false);
    }
  });

  it('a device key holder that says something else first is not identified', async () => {
    const { desktop, agent, devices } = await pair();
    const [second] = await agent.channel.seal(enc.encode('unstuck-confirm-controller'));
    expect(await desktop.identify(second!, devices)).toBeNull();
  });

  it('malformed public keys and hellos make accept and finish throw', async () => {
    const { controller, desktop, desktopPair, desktopPublicKey, devices } = await pair();
    const compressed = b64urlDecode(controller.publicKey)!.slice(0, 33);
    compressed[0] = 2 + (b64urlDecode(controller.publicKey)![64]! & 1); // a valid point, but not in the 65-byte form
    for (const bad of ['', '!!!', 'AAAA', b64urlEncode(compressed), b64urlEncode(new Uint8Array(65))]) {
      await expect(keyedDesktopAccept({ desktopPrivateKey: desktopPair.privateKey, desktopPublicKey, controllerPublicKey: bad, ctx })).rejects.toThrow();
      await expect(controller.finish({ desktopPublicKey: bad, hello: desktop.hello, deviceKey: devices[0]!.key, ctx })).rejects.toThrow();
    }
    const badPoint = new Uint8Array(66);
    badPoint[0] = 0x01;
    const wrongTag = desktop.hello.slice();
    wrongTag[0] = 0x02;
    for (const hello of [new Uint8Array(0), desktop.hello.slice(0, 65), wrongTag, badPoint]) {
      await expect(controller.finish({ desktopPublicKey, hello, deviceKey: devices[0]!.key, ctx })).rejects.toThrow();
    }
  });

  it('a context that has no place in the layout makes both sides throw', async () => {
    const { controller, desktop, desktopPair, desktopPublicKey, devices } = await pair();
    const long = 'é'.repeat(32_768); // 65,536 bytes
    for (const change of [{ sessionId: long }, { profile: long }, { purpose: 'other' as 'browser' }, { purpose: 'constructor' as 'browser' }]) {
      const bad = { ...ctx, ...change };
      await expect(keyedDesktopAccept({ desktopPrivateKey: desktopPair.privateKey, desktopPublicKey, controllerPublicKey: controller.publicKey, ctx: bad })).rejects.toThrow(RangeError);
      await expect(controller.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: devices[0]!.key, ctx: bad })).rejects.toThrow(RangeError);
    }
  });

  it('a device key that is not 32 bytes is refused by both sides, without showing it', async () => {
    const { controller, desktop, desktopPublicKey, agent, devices } = await pair();
    const refused = new RangeError('a device key must be 32 bytes');
    const short = new Uint8Array(31).fill(0xab);
    await expect(controller.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: short, ctx })).rejects.toThrow(refused);
    await expect(desktop.identify(agent.confirm, [...devices, { id: 'aaaaaaaa', key: short }])).rejects.toThrow(refused);
  });

  it('finish works once: a later or concurrent call throws, so no two channels share keys and nonces', async () => {
    const { controller, desktop, desktopPublicKey, devices } = await pair();
    const again = () => controller.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: devices[0]!.key, ctx });
    await expect(again()).rejects.toThrow('already used');
    const fresh = await createKeyedController();
    const both = await Promise.allSettled([1, 2].map(() => fresh.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: devices[0]!.key, ctx })));
    expect(both.map((r) => r.status)).toEqual(['fulfilled', 'rejected']);
  });

  it('a finish that fails validation does not use the controller up', async () => {
    const { desktop, desktopPublicKey, devices } = await pair();
    const controller = await createKeyedController();
    const good = { desktopPublicKey, hello: desktop.hello, deviceKey: devices[0]!.key, ctx };
    for (const bad of [
      { deviceKey: new Uint8Array(31) },
      { desktopPublicKey: 'AAAA' },
      { desktopPublicKey: b64urlEncode(new Uint8Array(65)) }, // right length, not a point
      { hello: new Uint8Array(0) },
      { ctx: { ...ctx, sessionId: '\ud800' } },
    ]) await expect(controller.finish({ ...good, ...bad })).rejects.toThrow();
    await expect(controller.finish(good)).resolves.toHaveProperty('confirm');
  });

  it('a session id or profile with a lone surrogate makes both sides throw', async () => {
    const { desktop, desktopPair, desktopPublicKey, devices } = await pair();
    const controller = await createKeyedController();
    for (const change of [{ sessionId: 'sess_\ud800' }, { profile: '\udc00work' }]) {
      const bad = { ...ctx, ...change };
      await expect(keyedDesktopAccept({ desktopPrivateKey: desktopPair.privateKey, desktopPublicKey, controllerPublicKey: controller.publicKey, ctx: bad })).rejects.toThrow(RangeError);
      await expect(controller.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: devices[0]!.key, ctx: bad })).rejects.toThrow(RangeError);
    }
    await expect(controller.finish({ desktopPublicKey, hello: desktop.hello, deviceKey: devices[0]!.key, ctx: { ...ctx, profile: '\ufeffkerja \u{1f600}' } })).resolves.toHaveProperty('confirm');
  });

  it('only the new functions are public', () => {
    expect(publicApi).toMatchObject({ createKeyedController, keyedDesktopAccept });
    for (const name of ['createChannel', 'ecdh', 'importRawPublicKey', 'encodeDesktopHello', 'assertDeviceKey']) expect(publicApi).not.toHaveProperty(name);
  });
});

interface Vector {
  sessionId: string; purpose: 'browser' | 'computer-use'; profile: string; deviceKey: string;
  desktopPrivateJwk: JsonWebKey; desktopPublicKey: string;
  desktopEphemeralPrivateJwk: JsonWebKey; desktopEphemeralPublicKey: string;
  controllerPrivateJwk: JsonWebKey; controllerPublicKey: string;
  hello: string; confirm: string; desktopConfirm: string;
  controllerPlaintext: string; controllerChunk: string; desktopPlaintext: string; desktopChunk: string;
}
const file = path.join(path.dirname(fileURLToPath(import.meta.url)), 'fixtures/device-key-vectors.json');
const vectors: Vector[] = JSON.parse(fs.readFileSync(file, 'utf8')).handshakes ?? [];
const bytes = (s: string) => new Uint8Array(b64urlDecode(s)!);
const curve = { name: 'ECDH', namedCurve: 'P-256' } as const;
const keyPair = async (jwk: JsonWebKey, publicKey: string): Promise<CryptoKeyPair> => ({
  privateKey: await crypto.subtle.importKey('jwk', jwk, curve, false, ['deriveBits']),
  publicKey: await crypto.subtle.importKey('raw', bytes(publicKey), curve, true, []),
});

describe('keyed handshake vectors', () => {
  it('matches the vectors', async () => {
    expect(vectors.map((v) => [v.purpose, v.profile])).toEqual([['browser', ''], ['computer-use', 'kerja-é']]);
    for (const v of vectors) {
      const controller = await createKeyedController(await keyPair(v.controllerPrivateJwk, v.controllerPublicKey));
      expect(controller.publicKey).toBe(v.controllerPublicKey);
      const own = await keyPair(v.desktopPrivateJwk, v.desktopPublicKey);
      const context = { sessionId: v.sessionId, purpose: v.purpose, profile: v.profile };
      const desktop = await keyedDesktopAccept({
        desktopPrivateKey: own.privateKey, desktopPublicKey: v.desktopPublicKey, controllerPublicKey: v.controllerPublicKey, ctx: context,
        ephemeral: await keyPair(v.desktopEphemeralPrivateJwk, v.desktopEphemeralPublicKey),
      });
      expect(b64urlEncode(desktop.hello)).toBe(v.hello);
      const agent = await controller.finish({ desktopPublicKey: v.desktopPublicKey, hello: desktop.hello, deviceKey: bytes(v.deviceKey), ctx: context });
      expect(b64urlEncode(agent.confirm)).toBe(v.confirm);
      const r = (await desktop.identify(agent.confirm, [{ id: 'ab2c3d4e', key: bytes(v.deviceKey) }]))!;
      expect(b64urlEncode(r.confirm)).toBe(v.desktopConfirm);
      expect(await agent.checkDesktop(r.confirm)).toBe(true);
      expect((await agent.channel.seal(enc.encode(v.controllerPlaintext))).map(b64urlEncode)).toEqual([v.controllerChunk]);
      expect((await r.channel.seal(enc.encode(v.desktopPlaintext))).map(b64urlEncode)).toEqual([v.desktopChunk]);
    }
  });

  // The layout written out a second time with other code, so the vectors are not only what the implementation says.
  it('the vectors follow the written layout', () => {
    expect(vectors).toHaveLength(2);
    for (const v of vectors) {
      const u16 = (b: Buffer) => Buffer.concat([Buffer.from([b.length >> 8, b.length & 255]), b]);
      const transcript = Buffer.concat([
        bytes(v.desktopPublicKey), bytes(v.desktopEphemeralPublicKey), bytes(v.controllerPublicKey),
        u16(Buffer.from(v.sessionId)), Buffer.from([v.purpose === 'browser' ? 1 : 2]), u16(Buffer.from(v.profile)),
      ]);
      const priv = createPrivateKey({ key: v.controllerPrivateJwk as never, format: 'jwk' });
      const shared = (jwk: JsonWebKey) =>
        diffieHellman({ privateKey: priv, publicKey: createPublicKey({ key: { kty: jwk.kty, crv: jwk.crv, x: jwk.x, y: jwk.y } as never, format: 'jwk' }) });
      const ikm = Buffer.concat([shared(v.desktopPrivateJwk), shared(v.desktopEphemeralPrivateJwk), bytes(v.deviceKey)]);
      const openAt = (direction: string, counter: number, chunk: string) => {
        const key = Buffer.from(hkdfSync('sha256', ikm, 'unstuck-desktop-v3', Buffer.concat([Buffer.from(direction), transcript]), 32));
        const iv = Buffer.alloc(12);
        iv.writeUInt32BE(counter, 8);
        const sealed = Buffer.from(bytes(chunk));
        const d = createDecipheriv('aes-256-gcm', key, iv);
        d.setAuthTag(sealed.subarray(-16));
        const plain = Buffer.concat([d.update(sealed.subarray(0, -16)), d.final()]);
        expect([...plain.subarray(0, 5)]).toEqual([1, 0, 0, 0, counter]); // last chunk, message index
        return plain.subarray(5).toString();
      };
      expect(openAt('a2d', 0, v.confirm)).toBe('unstuck-confirm-controller');
      expect(openAt('a2d', 1, v.controllerChunk)).toBe(v.controllerPlaintext);
      expect(openAt('d2a', 0, v.desktopConfirm)).toBe('unstuck-confirm-desktop');
      expect(openAt('d2a', 1, v.desktopChunk)).toBe(v.desktopPlaintext);
    }
  });
});
