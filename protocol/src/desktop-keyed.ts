// Handshake version 3: the version 2 channel (see desktop.ts) for a controller that holds a device key.
// The device key and a transcript of everything the relay passes on enter the key derivation, so a relay that swaps a
// public key or changes the session, purpose or profile ends up with keys neither side has. Each side's first encrypted
// message is a fixed text that proves it derived the same keys. The controller never sends its key id: the desktop
// tries every device it knows. Layout, with u16 big-endian and texts in UTF-8:
//   transcript = desktopStaticPub(65) || desktopEphemeralPub(65) || controllerEphemeralPub(65)
//             || u16 len || sessionId || purpose(1 byte) || u16 len || profile (empty if none)
//   ikm = ECDH(desktopStatic, controllerEph) || ECDH(desktopEph, controllerEph) || deviceKey(32)
//   key = HKDF-SHA-256(ikm, salt "unstuck-desktop-v3", info "a2d" or "d2a" || transcript)
import { exportDevicePublicKey, newDeviceKeyPair } from './alerts';
import { createChannel, ecdh, encodeDesktopHello, importRawPublicKey, parseDesktopHello, type DesktopChannel } from './desktop';
import { assertDeviceKey } from './device-keys';
import { b64urlDecode } from './e2e';

export type DesktopPurpose = 'browser' | 'computer-use';
export interface KeyedContext { sessionId: string; purpose: DesktopPurpose; profile?: string }
export interface KeyedDevice { id: string; key: Uint8Array }
export interface KeyedController {
  publicKey: string;
  /**
   * Derives the channel and the controller's first message. Send `confirm` first, and nothing else until `checkDesktop`
   * is true for the desktop's first message; drop the connection when it is false. Works once per controller, so no two
   * channels ever share keys and counters: a second derivation throws. So does a malformed desktop key, hello, context
   * or device key, which does not use the controller up.
   */
  finish(a: { desktopPublicKey: string; hello: Uint8Array; deviceKey: Uint8Array; ctx: KeyedContext }):
    Promise<{ confirm: Uint8Array; channel: DesktopChannel; checkDesktop(chunk: Uint8Array): Promise<boolean> }>;
}

const PURPOSE_BYTE: Record<DesktopPurpose, number> = { browser: 1, 'computer-use': 2 };
const CONTROLLER_CONFIRM = 'unstuck-confirm-controller';
const DESKTOP_CONFIRM = 'unstuck-confirm-desktop';

const enc = new TextEncoder();
const dec = new TextDecoder();
const HKDF_SALT = enc.encode('unstuck-desktop-v3');

function concat(...parts: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.byteLength, 0));
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.byteLength;
  }
  return out;
}

function decodePublicKey(encoded: string): Uint8Array {
  const raw = b64urlDecode(encoded);
  if (!raw || raw.length !== 65) throw new Error('invalid public key');
  return raw;
}

function withLength(text: string): Uint8Array {
  // A lone surrogate would be encoded as U+FFFD, so two different texts would give one transcript.
  if (/\p{Surrogate}/u.test(text)) throw new RangeError('session id or profile is not well-formed Unicode');
  const b = enc.encode(text);
  if (b.length > 0xffff) throw new RangeError('session id or profile too long');
  return concat(new Uint8Array([b.length >> 8, b.length & 0xff]), b);
}

function transcriptOf(desktopStatic: Uint8Array, desktopEphemeral: Uint8Array, controller: Uint8Array, ctx: KeyedContext): Uint8Array {
  const purpose = Object.hasOwn(PURPOSE_BYTE, ctx.purpose) ? PURPOSE_BYTE[ctx.purpose] : undefined;
  if (!purpose) throw new RangeError('unknown purpose');
  return concat(
    desktopStatic, desktopEphemeral, controller,
    withLength(ctx.sessionId), new Uint8Array([purpose]), withLength(ctx.profile ?? ''),
  );
}

/** `shared` is the two ECDH results, desktop static key first. */
async function deriveChannel(shared: Uint8Array, deviceKey: Uint8Array, transcript: Uint8Array, side: 'controller' | 'desktop'): Promise<DesktopChannel> {
  const hkdf = await crypto.subtle.importKey('raw', concat(shared, deviceKey), 'HKDF', false, ['deriveKey']);
  const derive = (dir: 'a2d' | 'd2a', usage: 'encrypt' | 'decrypt') =>
    crypto.subtle.deriveKey(
      { name: 'HKDF', hash: 'SHA-256', salt: HKDF_SALT, info: concat(enc.encode(dir), transcript) },
      hkdf,
      { name: 'AES-GCM', length: 256 },
      false,
      [usage],
    );
  const [send, receive] = side === 'controller' ? (['a2d', 'd2a'] as const) : (['d2a', 'a2d'] as const);
  return createChannel(...(await Promise.all([derive(send, 'encrypt'), derive(receive, 'decrypt')])));
}

async function sealText(channel: DesktopChannel, text: string): Promise<Uint8Array> {
  return (await channel.seal(enc.encode(text)))[0]!;
}

async function opensTo(channel: DesktopChannel, chunk: Uint8Array, text: string): Promise<boolean> {
  const plain = await channel.open(chunk);
  return plain instanceof Uint8Array && dec.decode(plain) === text;
}

/** Controller side: a fresh P-256 key pair (or `ephemeral`, for test vectors). Send `publicKey` through the relay. */
export async function createKeyedController(ephemeral?: CryptoKeyPair): Promise<KeyedController> {
  const pair = ephemeral ?? (await newDeviceKeyPair());
  const publicKey = await exportDevicePublicKey(pair.publicKey);
  let used = false;
  return {
    publicKey,
    async finish({ desktopPublicKey, hello, deviceKey, ctx }) {
      assertDeviceKey(deviceKey);
      const staticRaw = decodePublicKey(desktopPublicKey);
      const ephemeralRaw = parseDesktopHello(hello);
      if (!ephemeralRaw) throw new Error('invalid desktop hello');
      const transcript = transcriptOf(staticRaw, ephemeralRaw, decodePublicKey(publicKey), ctx);
      if (used) throw new Error('keyed controller already used');
      used = true; // before the first await, so a concurrent call sees it
      const [staticPub, ephemeralPub] = await Promise.all([importRawPublicKey(staticRaw), importRawPublicKey(ephemeralRaw)])
        .catch((error: unknown) => {
          used = false; // not a point on the curve: nothing was derived
          throw error;
        });
      const shared = concat(...(await Promise.all([ecdh(pair.privateKey, staticPub), ecdh(pair.privateKey, ephemeralPub)])));
      const channel = await deriveChannel(shared, deviceKey, transcript, 'controller');
      let checked = false;
      return {
        confirm: await sealText(channel, CONTROLLER_CONFIRM),
        channel,
        async checkDesktop(chunk) {
          if (checked) return false;
          checked = true;
          return opensTo(channel, chunk, DESKTOP_CONFIRM);
        },
      };
    },
  };
}

/**
 * Desktop side: send `hello` as the first binary frame, then give the controller's first message to `identify`.
 * Throws on a malformed controller key or context.
 *
 * `identify` returns the device whose key the controller holds, with its open channel and the `confirm` to send first,
 * or null. It never throws on what the network sends, only on a device in the list whose key is not 32 bytes. It works
 * once per accept: a second call gives null, so no two channels ever share keys and counters.
 */
export async function keyedDesktopAccept(a: {
  desktopPrivateKey: CryptoKey; desktopPublicKey: string; controllerPublicKey: string; ctx: KeyedContext; ephemeral?: CryptoKeyPair;
}): Promise<{
  hello: Uint8Array;
  identify<D extends KeyedDevice>(first: Uint8Array, devices: readonly D[]): Promise<{ device: D; channel: DesktopChannel; confirm: Uint8Array } | null>;
}> {
  const controllerRaw = decodePublicKey(a.controllerPublicKey);
  const controllerPub = await importRawPublicKey(controllerRaw);
  const eph = a.ephemeral ?? (await newDeviceKeyPair());
  const ephemeralRaw = decodePublicKey(await exportDevicePublicKey(eph.publicKey));
  const transcript = transcriptOf(decodePublicKey(a.desktopPublicKey), ephemeralRaw, controllerRaw, a.ctx);
  const shared = concat(...(await Promise.all([ecdh(a.desktopPrivateKey, controllerPub), ecdh(eph.privateKey, controllerPub)])));
  let used = false;
  return {
    hello: encodeDesktopHello(ephemeralRaw),
    async identify(first, devices) {
      if (used) return null;
      used = true;
      for (const d of devices) assertDeviceKey(d.key);
      // Every device is always tried, so timing does not tell the relay which one connected.
      const tried = await Promise.all(devices.map(async (device) => {
        const channel = await deriveChannel(shared, device.key, transcript, 'desktop');
        return (await opensTo(channel, first, CONTROLLER_CONFIRM)) ? { device, channel } : null;
      }));
      const found = tried.find((t) => t !== null);
      return found ? { ...found, confirm: await sealText(found.channel, DESKTOP_CONFIRM) } : null;
    },
  };
}
