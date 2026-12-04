// End-to-end encrypted, chunked channel between agent and Unstuck Desktop. Web Crypto only.
// Handshake: agent ephemeral P-256 + desktop static P-256 -> HKDF-SHA-256 -> directional AES-256-GCM keys.
import { exportDevicePublicKey, newDeviceKeyPair } from './alerts';
import { b64urlDecode } from './e2e';

export const DESKTOP_CHUNK_BYTES = 262_144;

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
const HKDF_SALT = enc.encode('unstuck-desktop-v1');

async function importPeerPublicKey(encoded: string): Promise<CryptoKey> {
  const raw = b64urlDecode(encoded);
  if (!raw || raw.length !== PUB_BYTES) throw new Error('invalid desktop public key');
  return crypto.subtle.importKey('raw', new Uint8Array(raw), CURVE, false, []);
}

async function deriveChannelKeys(
  ownPrivateKey: CryptoKey,
  peerPublicKey: CryptoKey,
  sessionId: string,
  sendDir: 'a2d' | 'd2a',
  recvDir: 'a2d' | 'd2a',
): Promise<{ sendKey: CryptoKey; recvKey: CryptoKey }> {
  // Workers typings call this field `$public`; DOM and runtime WebCrypto call it `public`.
  const secret = await crypto.subtle.deriveBits({ name: 'ECDH', public: peerPublicKey } as never, ownPrivateKey, 256);
  const hkdf = await crypto.subtle.importKey('raw', secret, 'HKDF', false, ['deriveKey']);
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

function createChannel(sendKey: CryptoKey, recvKey: CryptoKey): DesktopChannel {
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

/** Generates an agent ephemeral P-256 keypair up front and finishes key agreement once desktop details arrive. */
export async function createDesktopEphemeralKey(): Promise<{
  publicKey: string;
  finish(desktopPublicKey: string, sessionId: string): Promise<DesktopChannel>;
}> {
  const pair = await newDeviceKeyPair();
  const publicKey = await exportDevicePublicKey(pair.publicKey);
  return {
    publicKey,
    async finish(desktopPublicKey: string, sessionId: string): Promise<DesktopChannel> {
      const peerPub = await importPeerPublicKey(desktopPublicKey);
      const { sendKey, recvKey } = await deriveChannelKeys(pair.privateKey, peerPub, sessionId, 'a2d', 'd2a');
      return createChannel(sendKey, recvKey);
    },
  };
}

/** Agent side handshake: generates an ephemeral P-256 keypair and derives the directional AES-256-GCM channel. */
export async function desktopHandshakeInit(
  desktopPublicKey: string,
  sessionId: string,
): Promise<{ agentPublicKey: string; channel: DesktopChannel }> {
  const eph = await createDesktopEphemeralKey();
  const channel = await eph.finish(desktopPublicKey, sessionId);
  return { agentPublicKey: eph.publicKey, channel };
}

/** Desktop side handshake: accepts an agent's ephemeral P-256 public key with the desktop's static private key. */
export async function desktopHandshakeAccept(
  desktopPrivateKey: CryptoKey,
  agentPublicKey: string,
  sessionId: string,
): Promise<DesktopChannel> {
  const peerPub = await importPeerPublicKey(agentPublicKey);
  const { sendKey, recvKey } = await deriveChannelKeys(desktopPrivateKey, peerPub, sessionId, 'd2a', 'a2d');
  return createChannel(sendKey, recvKey);
}
