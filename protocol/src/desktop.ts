// End-to-end encrypted, chunked channel between agent and Unstuck Desktop. Web Crypto only.
// Handshake: the agent sends an ephemeral P-256 key (via the relay's `agent` frame); the desktop answers with its own
// ephemeral P-256 key in a clear hello frame (the first binary frame, before any encrypted chunk). Both sides run
// HKDF-SHA-256 over ECDH(desktopStatic, agentEph) || ECDH(desktopEph, agentEph) into directional AES-256-GCM keys.
// The desktop's fresh key means a recorded agent stream replayed into a new session no longer decrypts.
import { exportDevicePublicKey, newDeviceKeyPair } from './alerts';
import { b64urlDecode } from './e2e';

export const DESKTOP_CHUNK_BYTES = 262_144;
/** Largest reassembled channel message (64 MiB); a longer one fails the channel. */
export const DESKTOP_MAX_MESSAGE_BYTES = 64 * 1024 * 1024;
/** Most chunks one message may span. */
export const DESKTOP_MAX_CHUNKS = DESKTOP_MAX_MESSAGE_BYTES / DESKTOP_CHUNK_BYTES;
/** Type tag of the desktop's clear hello frame: tag byte + 65-byte raw P-256 public key. */
export const DESKTOP_HELLO_TAG = 0x01;
export const DESKTOP_HELLO_BYTES = 66;

export interface DesktopChannel {
  seal(plain: Uint8Array): Promise<Uint8Array[]>;
  open(chunk: Uint8Array): Promise<Uint8Array | null | 'pending'>;
}

const PUB_BYTES = 65;
const IV_BYTES = 12;
const TAG_BYTES = 16;
const HEADER_BYTES = 5;
const FLAG_LAST = 0x01;
const MAX_COUNTER = 0xffff_ffff_ffff_ffffn;
const CURVE = { name: 'ECDH', namedCurve: 'P-256' } as const;

const enc = new TextEncoder();
const HKDF_SALT = enc.encode('unstuck-desktop-v2');

async function importPeerPublicKey(encoded: string): Promise<CryptoKey> {
  const raw = b64urlDecode(encoded);
  if (!raw || raw.length !== PUB_BYTES) throw new Error('invalid desktop public key');
  return crypto.subtle.importKey('raw', new Uint8Array(raw), CURVE, false, []);
}

export async function importRawPublicKey(raw: Uint8Array): Promise<CryptoKey> {
  return crypto.subtle.importKey('raw', new Uint8Array(raw), CURVE, false, []);
}

export async function ecdh(ownPrivateKey: CryptoKey, peerPublicKey: CryptoKey): Promise<Uint8Array> {
  // Workers typings call this field `$public`; DOM and runtime WebCrypto call it `public`.
  return new Uint8Array(await crypto.subtle.deriveBits({ name: 'ECDH', public: peerPublicKey } as never, ownPrivateKey, 256));
}

async function deriveChannelKeys(
  staticSecret: Uint8Array,
  ephemeralSecret: Uint8Array,
  sessionId: string,
  sendDir: 'a2d' | 'd2a',
  recvDir: 'a2d' | 'd2a',
): Promise<{ sendKey: CryptoKey; recvKey: CryptoKey }> {
  const ikm = new Uint8Array(staticSecret.byteLength + ephemeralSecret.byteLength);
  ikm.set(staticSecret, 0);
  ikm.set(ephemeralSecret, staticSecret.byteLength);
  const hkdf = await crypto.subtle.importKey('raw', ikm, 'HKDF', false, ['deriveKey']);
  const derive = (dir: 'a2d' | 'd2a', usage: 'encrypt' | 'decrypt') =>
    crypto.subtle.deriveKey(
      { name: 'HKDF', hash: 'SHA-256', salt: HKDF_SALT, info: enc.encode(`${sessionId}|${dir}`) },
      hkdf,
      { name: 'AES-GCM', length: 256 },
      false,
      [usage],
    );
  const [sendKey, recvKey] = await Promise.all([derive(sendDir, 'encrypt'), derive(recvDir, 'decrypt')]);
  return { sendKey, recvKey };
}

export function counterNonce(counter: bigint): Uint8Array<ArrayBuffer> {
  if (counter < 0n || counter > MAX_COUNTER) throw new RangeError('desktop channel counter overflow');
  const iv = new Uint8Array(IV_BYTES);
  new DataView(iv.buffer).setBigUint64(4, counter, false);
  return iv;
}

export function createChannel(sendKey: CryptoKey, recvKey: CryptoKey): DesktopChannel {
  let sendCounter = 0n;
  let sendMsgIndex = 0;
  let recvCounter = 0n;
  let expectedMsgIndex = 0;
  let pendingParts: Uint8Array[] = [];
  let pendingBytes = 0;
  let failed = false;
  let recvQueue: Promise<unknown> = Promise.resolve();

  const fail = (): null => {
    failed = true;
    pendingParts = [];
    pendingBytes = 0;
    return null;
  };

  async function openOne(chunk: Uint8Array): Promise<Uint8Array | null | 'pending'> {
    if (failed || chunk.byteLength < HEADER_BYTES + TAG_BYTES) return fail();
    let rawPt: ArrayBuffer;
    try {
      const iv = counterNonce(recvCounter);
      recvCounter += 1n;
      rawPt = await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, recvKey, new Uint8Array(chunk));
    } catch {
      return fail();
    }
    const pt = new Uint8Array(rawPt);
    const flags = pt[0]!;
    if ((flags & ~FLAG_LAST) !== 0) return fail();
    const msgIndex = new DataView(pt.buffer, pt.byteOffset, pt.byteLength).getUint32(1, false);
    if (msgIndex !== expectedMsgIndex) return fail();

    const payload = pt.subarray(HEADER_BYTES);
    if (payload.byteLength > DESKTOP_CHUNK_BYTES || pendingParts.length >= DESKTOP_MAX_CHUNKS) return fail();
    if ((flags & FLAG_LAST) === 0) {
      pendingParts.push(payload);
      pendingBytes += payload.byteLength;
      return 'pending';
    }

    expectedMsgIndex = (expectedMsgIndex + 1) >>> 0;
    if (pendingParts.length === 0) {
      return payload.slice();
    }
    const full = new Uint8Array(pendingBytes + payload.byteLength);
    let offset = 0;
    for (const part of pendingParts) {
      full.set(part, offset);
      offset += part.byteLength;
    }
    full.set(payload, offset);
    pendingParts = [];
    pendingBytes = 0;
    return full;
  }

  return {
    async seal(plain: Uint8Array): Promise<Uint8Array[]> {
      if (plain.byteLength > DESKTOP_MAX_MESSAGE_BYTES) throw new RangeError('desktop channel message too large');
      const totalChunks = Math.max(1, Math.ceil(plain.byteLength / DESKTOP_CHUNK_BYTES));
      const baseCounter = sendCounter;
      const nextCounter = baseCounter + BigInt(totalChunks);
      counterNonce(nextCounter - 1n);
      sendCounter = nextCounter;
      const msgIndex = sendMsgIndex;
      sendMsgIndex = (sendMsgIndex + 1) >>> 0;

      const out: Uint8Array[] = [];
      for (let i = 0; i < totalChunks; i++) {
        const start = i * DESKTOP_CHUNK_BYTES;
        const slice = plain.subarray(start, Math.min(start + DESKTOP_CHUNK_BYTES, plain.byteLength));
        const inner = new Uint8Array(HEADER_BYTES + slice.byteLength);
        inner[0] = i === totalChunks - 1 ? FLAG_LAST : 0;
        new DataView(inner.buffer).setUint32(1, msgIndex, false);
        inner.set(slice, HEADER_BYTES);
        const ct = await crypto.subtle.encrypt(
          { name: 'AES-GCM', iv: counterNonce(baseCounter + BigInt(i)) },
          sendKey,
          inner,
        );
        out.push(new Uint8Array(ct));
      }
      return out;
    },

    open(chunk: Uint8Array): Promise<Uint8Array | null | 'pending'> {
      const next = recvQueue.then(() => openOne(chunk));
      recvQueue = next;
      return next;
    },
  };
}

/** Encodes the desktop's clear hello frame (tag byte + raw ephemeral public key). */
export function encodeDesktopHello(rawPublicKey: Uint8Array): Uint8Array {
  const hello = new Uint8Array(DESKTOP_HELLO_BYTES);
  hello[0] = DESKTOP_HELLO_TAG;
  hello.set(rawPublicKey, 1);
  return hello;
}

/** Returns the desktop's raw ephemeral public key from a hello frame, or null if the frame is not a hello. */
export function parseDesktopHello(frame: Uint8Array): Uint8Array | null {
  if (frame.byteLength !== DESKTOP_HELLO_BYTES || frame[0] !== DESKTOP_HELLO_TAG) return null;
  return frame.slice(1);
}

/**
 * Generates an agent ephemeral P-256 keypair up front; `finish` derives the channel once the desktop's static key
 * (from the connect response) and its hello frame (the first binary frame on the relay socket) have arrived.
 */
export async function createDesktopEphemeralKey(): Promise<{
  publicKey: string;
  finish(desktopPublicKey: string, sessionId: string, desktopHello: Uint8Array): Promise<DesktopChannel>;
}> {
  const pair = await newDeviceKeyPair();
  const publicKey = await exportDevicePublicKey(pair.publicKey);
  return {
    publicKey,
    async finish(desktopPublicKey: string, sessionId: string, desktopHello: Uint8Array): Promise<DesktopChannel> {
      const staticPub = await importPeerPublicKey(desktopPublicKey);
      const ephRaw = parseDesktopHello(desktopHello);
      if (!ephRaw) throw new Error('invalid desktop hello');
      const ephPub = await importRawPublicKey(ephRaw);
      const [ss1, ss2] = await Promise.all([ecdh(pair.privateKey, staticPub), ecdh(pair.privateKey, ephPub)]);
      const { sendKey, recvKey } = await deriveChannelKeys(ss1, ss2, sessionId, 'a2d', 'd2a');
      return createChannel(sendKey, recvKey);
    },
  };
}

/** Agent side handshake: generates an ephemeral P-256 keypair; `finish(hello)` derives the channel from the desktop hello. */
export async function desktopHandshakeInit(
  desktopPublicKey: string,
  sessionId: string,
): Promise<{ agentPublicKey: string; finish(desktopHello: Uint8Array): Promise<DesktopChannel> }> {
  await importPeerPublicKey(desktopPublicKey);
  const eph = await createDesktopEphemeralKey();
  return {
    agentPublicKey: eph.publicKey,
    finish: (desktopHello) => eph.finish(desktopPublicKey, sessionId, desktopHello),
  };
}

/**
 * Desktop side handshake: generates a fresh ephemeral P-256 key (or uses `ephemeral`, for test vectors) and derives
 * the channel. Send `hello` as the first binary frame, before any encrypted chunk.
 */
export async function desktopHandshakeAccept(
  desktopPrivateKey: CryptoKey,
  agentPublicKey: string,
  sessionId: string,
  ephemeral?: CryptoKeyPair,
): Promise<{ hello: Uint8Array; channel: DesktopChannel }> {
  const peerPub = await importPeerPublicKey(agentPublicKey);
  const eph = ephemeral ?? (await newDeviceKeyPair());
  const ephRaw = new Uint8Array((await crypto.subtle.exportKey('raw', eph.publicKey)) as ArrayBuffer);
  const [ss1, ss2] = await Promise.all([ecdh(desktopPrivateKey, peerPub), ecdh(eph.privateKey, peerPub)]);
  const { sendKey, recvKey } = await deriveChannelKeys(ss1, ss2, sessionId, 'd2a', 'a2d');
  return { hello: encodeDesktopHello(ephRaw), channel: createChannel(sendKey, recvKey) };
}
