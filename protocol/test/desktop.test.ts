import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { exportDevicePublicKey, newDeviceKeyPair } from '../src/alerts';
import { b64urlDecode, b64urlEncode } from '../src/e2e';
import {
  DESKTOP_CHUNK_BYTES,
  DESKTOP_HELLO_BYTES,
  DESKTOP_HELLO_TAG,
  DESKTOP_MAX_CHUNKS,
  DESKTOP_MAX_MESSAGE_BYTES,
  createDesktopEphemeralKey,
  parseDesktopHello,
  desktopHandshakeAccept,
  desktopHandshakeInit,
  type DesktopChannel,
} from '../src/index';
import { counterNonce } from '../src/desktop';

const enc = new TextEncoder();
const dec = new TextDecoder();
const vectorFile = path.join(path.dirname(fileURLToPath(import.meta.url)), 'fixtures/desktop-vector.json');

async function makeChannels(sessionId = 'sess_desktop_1') {
  const desktopPair = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(desktopPair.publicKey);
  const init = await desktopHandshakeInit(desktopPublicKey, sessionId);
  const { hello, channel: desktop } = await desktopHandshakeAccept(desktopPair.privateKey, init.agentPublicKey, sessionId);
  const agent = await init.finish(hello);
  return { desktopPair, desktopPublicKey, agentPublicKey: init.agentPublicKey, agent, desktop, hello };
}

describe('desktop channel', () => {
  it('round-trips a small message both directions', async () => {
    const { agent, desktop } = await makeChannels();

    const a2dChunks = await agent.seal(enc.encode('hello'));
    expect(a2dChunks).toHaveLength(1);
    const a2dPlain = await desktop.open(a2dChunks[0]!);
    expect(a2dPlain).toBeInstanceOf(Uint8Array);
    expect(dec.decode(a2dPlain as Uint8Array)).toBe('hello');

    const d2aChunks = await desktop.seal(enc.encode('hello back'));
    expect(d2aChunks).toHaveLength(1);
    const d2aPlain = await agent.open(d2aChunks[0]!);
    expect(d2aPlain).toBeInstanceOf(Uint8Array);
    expect(dec.decode(d2aPlain as Uint8Array)).toBe('hello back');

    // Empty message also seals into one chunk and round-trips cleanly.
    const emptyChunks = await agent.seal(new Uint8Array(0));
    expect(emptyChunks).toHaveLength(1);
    expect(await desktop.open(emptyChunks[0]!)).toEqual(new Uint8Array(0));
  });

  it('supports split ephemeral key generation via createDesktopEphemeralKey', async () => {
    const desktopPair = await newDeviceKeyPair();
    const desktopPublicKey = await exportDevicePublicKey(desktopPair.publicKey);
    const eph = await createDesktopEphemeralKey();
    expect(b64urlDecode(eph.publicKey)?.length).toBe(65);

    const { hello, channel: desktop } = await desktopHandshakeAccept(desktopPair.privateKey, eph.publicKey, 'sess_split');
    expect(hello).toHaveLength(DESKTOP_HELLO_BYTES);
    expect(hello[0]).toBe(DESKTOP_HELLO_TAG);
    const agent = await eph.finish(desktopPublicKey, 'sess_split', hello);

    const [c1] = await agent.seal(enc.encode('ping'));
    expect(dec.decode((await desktop.open(c1!)) as Uint8Array)).toBe('ping');
    const [c2] = await desktop.seal(enc.encode('pong'));
    expect(dec.decode((await agent.open(c2!)) as Uint8Array)).toBe('pong');
  });

  it('chunks a 6 MB message into 24 chunks of at most DESKTOP_CHUNK_BYTES + overhead and reassembles it', async () => {
    expect(DESKTOP_CHUNK_BYTES).toBe(262_144);
    const { agent, desktop } = await makeChannels();

    const size = 6 * 1024 * 1024;
    const big = new Uint8Array(size);
    for (let i = 0; i < size; i++) big[i] = (i * 31 + (i >>> 8)) & 0xff;

    const chunks = await agent.seal(big);
    expect(chunks).toHaveLength(24);
    // 5-byte header + 16-byte GCM tag = 21 bytes overhead per chunk.
    for (const chunk of chunks) {
      expect(chunk.byteLength).toBeLessThanOrEqual(DESKTOP_CHUNK_BYTES + 21);
    }

    for (let i = 0; i < chunks.length - 1; i++) {
      expect(await desktop.open(chunks[i]!)).toBe('pending');
    }
    const reassembled = await desktop.open(chunks[chunks.length - 1]!);
    expect(reassembled).toBeInstanceOf(Uint8Array);
    expect((reassembled as Uint8Array).byteLength).toBe(big.byteLength);
    expect(Buffer.compare(reassembled as Uint8Array, big)).toBe(0);

    // Subsequent message still works with incremented message index and chunk counters.
    const [followUp] = await agent.seal(enc.encode('after-6mb'));
    expect(dec.decode((await desktop.open(followUp!)) as Uint8Array)).toBe('after-6mb');
  });

  it('rejects a replayed chunk', async () => {
    const { agent, desktop } = await makeChannels();
    const [chunk] = await agent.seal(enc.encode('once'));
    expect(dec.decode((await desktop.open(chunk!)) as Uint8Array)).toBe('once');
    expect(await desktop.open(chunk!)).toBeNull();

    // Once poisoned by a bad/replayed chunk, subsequent chunks also return null.
    const [next] = await agent.seal(enc.encode('twice'));
    expect(await desktop.open(next!)).toBeNull();
  });

  it('rejects a chunk from the wrong direction and rejects a chunk sealed for another sessionId', async () => {
    const { desktopPair, agentPublicKey, agent, desktop } = await makeChannels('sess_a');
    const [a2d] = await agent.seal(enc.encode('dir-check'));
    const [d2a] = await desktop.seal(enc.encode('dir-check-back'));

    // Wrong direction on each end.
    expect(await agent.open(a2d!)).toBeNull();
    expect(await desktop.open(d2a!)).toBeNull();

    // Another sessionId with the same keys.
    const { channel: wrongSessionDesktop } = await desktopHandshakeAccept(desktopPair.privateKey, agentPublicKey, 'sess_b');
    expect(await wrongSessionDesktop.open(a2d!)).toBeNull();
  });

  it('rejects a truncated chunk and out-of-order chunks', async () => {
    const { agent, desktop } = await makeChannels();
    const [valid] = await agent.seal(enc.encode('truncate-me'));

    // Shorter than header + GCM tag (21 bytes).
    expect(await desktop.open(new Uint8Array(0))).toBeNull();

    const { agent: agent2, desktop: desktop2 } = await makeChannels();
    const [valid2] = await agent2.seal(enc.encode('truncate-tag'));
    expect(await desktop2.open(valid2!.slice(0, valid2!.length - 1))).toBeNull();

    // Out-of-order chunk (chunk 1 before chunk 0).
    const { agent: agent3, desktop: desktop3 } = await makeChannels();
    const twoChunks = await agent3.seal(new Uint8Array(DESKTOP_CHUNK_BYTES + 10));
    expect(twoChunks).toHaveLength(2);
    expect(await desktop3.open(twoChunks[1]!)).toBeNull();

    // Mid-message out-of-order chunk (chunk 0 -> pending, chunk 2 -> null, channel poisoned).
    const { agent: agent4, desktop: desktop4 } = await makeChannels();
    const threeChunks = await agent4.seal(new Uint8Array(DESKTOP_CHUNK_BYTES * 2 + 10));
    expect(threeChunks).toHaveLength(3);
    expect(await desktop4.open(threeChunks[0]!)).toBe('pending');
    expect(await desktop4.open(threeChunks[2]!)).toBeNull();
    expect(await desktop4.open(threeChunks[1]!)).toBeNull();
    expect(valid!.byteLength).toBeGreaterThan(21);
  });

  it('builds 12-byte big-endian counter nonces and guards 64-bit counter overflow', () => {
    expect(counterNonce(0n)).toEqual(new Uint8Array(12));
    expect(counterNonce(0x0102030405060708n)).toEqual(
      new Uint8Array([0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]),
    );
    expect(() => counterNonce(-1n)).toThrow(RangeError);
    expect(() => counterNonce(1n << 64n)).toThrow(RangeError);
  });

  it('rejects malformed peer public keys during handshake', async () => {
    const { desktopPair } = await makeChannels();
    await expect(desktopHandshakeInit('!!!', 'sess')).rejects.toThrow();
    await expect(desktopHandshakeInit('AAAA', 'sess')).rejects.toThrow();
    await expect(desktopHandshakeAccept(desktopPair.privateKey, 'AAAA', 'sess')).rejects.toThrow();
    // 65 zero bytes is not a valid uncompressed P-256 point.
    const badPoint = b64urlEncode(new Uint8Array(65));
    await expect(desktopHandshakeAccept(desktopPair.privateKey, badPoint, 'sess')).rejects.toThrow();
  });

  it('rejects a malformed desktop hello frame', async () => {
    const desktopPair = await newDeviceKeyPair();
    const desktopPublicKey = await exportDevicePublicKey(desktopPair.publicKey);
    const init = await desktopHandshakeInit(desktopPublicKey, 'sess');
    const { hello } = await desktopHandshakeAccept(desktopPair.privateKey, init.agentPublicKey, 'sess');
    expect(parseDesktopHello(hello)).toHaveLength(65);
    expect(parseDesktopHello(hello.slice(0, 65))).toBeNull();
    const wrongTag = hello.slice();
    wrongTag[0] = 0x02;
    expect(parseDesktopHello(wrongTag)).toBeNull();
    await expect(init.finish(wrongTag)).rejects.toThrow('invalid desktop hello');
    const badPoint = new Uint8Array(DESKTOP_HELLO_BYTES);
    badPoint[0] = DESKTOP_HELLO_TAG;
    await expect(init.finish(badPoint)).rejects.toThrow();
  });

  it('mixes a fresh desktop key into every session: a replayed agent stream does not decrypt', async () => {
    const desktopPair = await newDeviceKeyPair();
    const desktopPublicKey = await exportDevicePublicKey(desktopPair.publicKey);
    const init = await desktopHandshakeInit(desktopPublicKey, 'sess_replay');
    const first = await desktopHandshakeAccept(desktopPair.privateKey, init.agentPublicKey, 'sess_replay');
    const agent = await init.finish(first.hello);
    const recorded = await agent.seal(enc.encode('{"k":"cdp","m":{"id":1,"method":"Runtime.evaluate"}}'));
    expect(await first.channel.open(recorded[0]!)).toBeInstanceOf(Uint8Array);

    // A dishonest relay replays the same agent frame and chunks into a new accept.
    const second = await desktopHandshakeAccept(desktopPair.privateKey, init.agentPublicKey, 'sess_replay');
    expect(Buffer.compare(second.hello, first.hello)).not.toBe(0);
    expect(await second.channel.open(recorded[0]!)).toBeNull();
  });

  it('caps a reassembled message at DESKTOP_MAX_MESSAGE_BYTES on both seal and open', async () => {
    expect(DESKTOP_MAX_MESSAGE_BYTES).toBe(64 * 1024 * 1024);
    expect(DESKTOP_MAX_CHUNKS).toBe(DESKTOP_MAX_MESSAGE_BYTES / DESKTOP_CHUNK_BYTES);
    const { agent } = await makeChannels();
    await expect(agent.seal(new Uint8Array(DESKTOP_MAX_MESSAGE_BYTES + 1))).rejects.toThrow(RangeError);
  });

  it('matches fixed JWK test vector and rejects header/index tampering under valid key', async () => {
    const v = JSON.parse(fs.readFileSync(vectorFile, 'utf8'));
    const curve = { name: 'ECDH', namedCurve: 'P-256' } as const;
    const importPriv = (jwk: JsonWebKey) => crypto.subtle.importKey('jwk', jwk, curve, false, ['deriveBits']);
    const importPub = (b64: string) => crypto.subtle.importKey('raw', new Uint8Array(b64urlDecode(b64)!), curve, true, []);
    const desktopPriv = await importPriv(v.desktopPrivateJwk);
    const ephemeral = { privateKey: await importPriv(v.desktopEphemeralPrivateJwk), publicKey: await importPub(v.desktopEphemeralPublicKey) };
    const accept = () => desktopHandshakeAccept(desktopPriv, v.agentPublicKey, v.sessionId, ephemeral);
    const { hello, channel: desktop } = await accept();
    expect(b64urlEncode(hello)).toBe(v.desktopHello);

    // Deterministic d2a seal from fixed keys matches the fixture.
    const [d2a] = await desktop.seal(enc.encode(v.plaintext));
    expect(b64urlEncode(d2a!)).toBe(v.d2aChunk);

    // Deterministic a2d chunk from fixture opens cleanly to the expected plaintext.
    const opened = await desktop.open(b64urlDecode(v.a2dChunk)!);
    expect(dec.decode(opened as Uint8Array)).toBe(v.plaintext);

    // The agent side derives the same keys from the hello.
    const agentPriv = await importPriv(v.agentPrivateJwk);
    const desktopPub = await importPub(v.desktopPublicKey);
    const ss1 = new Uint8Array(await crypto.subtle.deriveBits({ name: 'ECDH', public: desktopPub } as never, agentPriv, 256));
    const ss2 = new Uint8Array(await crypto.subtle.deriveBits({ name: 'ECDH', public: ephemeral.publicKey } as never, agentPriv, 256));
    const ikm = new Uint8Array(64);
    ikm.set(ss1, 0);
    ikm.set(ss2, 32);
    const hkdf = await crypto.subtle.importKey('raw', ikm, 'HKDF', false, ['deriveKey']);
    const a2dKey = await crypto.subtle.deriveKey(
      { name: 'HKDF', hash: 'SHA-256', salt: enc.encode('unstuck-desktop-v2'), info: enc.encode(`${v.sessionId}|a2d`) },
      hkdf,
      { name: 'AES-GCM', length: 256 },
      false,
      ['encrypt'],
    );
    const sealAt = async (counter: bigint, inner: Uint8Array) =>
      new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: counterNonce(counter) }, a2dKey, new Uint8Array(inner)));
    expect(b64urlEncode(await sealAt(0n, new Uint8Array([0x01, 0, 0, 0, 0, ...enc.encode(v.plaintext)])))).toBe(v.a2dChunk);

    // Invalid flags byte (0x02) at counter 0.
    expect(await (await accept()).channel.open(await sealAt(0n, new Uint8Array([0x02, 0, 0, 0, 0, 0x61])))).toBeNull();

    // Wrong message index (msgIndex = 1 when 0 is expected).
    const wrongIdx: DesktopChannel = (await accept()).channel;
    expect(await wrongIdx.open(await sealAt(0n, new Uint8Array([0x01, 0, 0, 0, 1, 0x61])))).toBeNull();

    // Truncated multi-chunk message: chunk 0 (non-last, msgIndex=0) followed by msgIndex=1 at counter 1.
    const truncMulti = (await accept()).channel;
    expect(await truncMulti.open(await sealAt(0n, new Uint8Array([0x00, 0, 0, 0, 0, 0x61])))).toBe('pending');
    expect(await truncMulti.open(await sealAt(1n, new Uint8Array([0x01, 0, 0, 0, 1, 0x62])))).toBeNull();

    // A chunk whose payload is larger than DESKTOP_CHUNK_BYTES poisons the channel.
    const oversized = (await accept()).channel;
    const bigInner = new Uint8Array(5 + DESKTOP_CHUNK_BYTES + 1);
    bigInner[0] = 0x01;
    expect(await oversized.open(await sealAt(0n, bigInner))).toBeNull();

    // More than DESKTOP_MAX_CHUNKS non-final chunks of one message poisons the channel.
    const endless = (await accept()).channel;
    for (let i = 0; i < DESKTOP_MAX_CHUNKS; i++) {
      expect(await endless.open(await sealAt(BigInt(i), new Uint8Array([0x00, 0, 0, 0, 0, 0x61])))).toBe('pending');
    }
    expect(await endless.open(await sealAt(BigInt(DESKTOP_MAX_CHUNKS), new Uint8Array([0x00, 0, 0, 0, 0, 0x61])))).toBeNull();
  });
});
