// Device keys: the line an agent is configured with (udk_<key id>_<key>) and the four words a person compares.
import { DEVICE_WORDS } from './device-words';
import { b64urlDecode, b64urlEncode } from './e2e';

export type DeviceKind = 'phone' | 'agent';
export interface DeviceKeyLine { id: string; key: Uint8Array }
export const DEVICE_KEYS_MAX = 32;
export const DEVICE_KEY_ID_RE = /^[a-z2-7]{8}$/;

/** Throws unless the key is 32 bytes. The message never shows the key. */
export function assertDeviceKey(key: Uint8Array): void {
  if (key.length !== 32) throw new RangeError('a device key must be 32 bytes');
}

export function formatDeviceKey(id: string, key: Uint8Array): string {
  assertDeviceKey(key);
  return `udk_${id}_${b64urlEncode(key)}`;
}

/** Null unless the line is exactly what formatDeviceKey writes, give or take surrounding whitespace. */
export function parseDeviceKey(line: string): DeviceKeyLine | null {
  // By position, not by splitting on '_': the key itself may contain '_'.
  const m = /^udk_(.{8})_(.{43})$/.exec(line.trim());
  if (!m || !DEVICE_KEY_ID_RE.test(m[1]!)) return null;
  const key = b64urlDecode(m[2]!);
  // Re-encoding refuses a last character with stray bits, so one key has one spelling.
  return key && b64urlEncode(key) === m[2] ? { id: m[1]!, key } : null;
}

const WORDS_LABEL = new TextEncoder().encode('unstuck-device-words-v1');

/** Four words for a key, e.g. "river-salt-moon-east": the first 44 bits of a labelled SHA-256, 11 bits a word. */
export async function deviceWords(key: Uint8Array): Promise<string> {
  assertDeviceKey(key);
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', new Uint8Array([...WORDS_LABEL, ...key])));
  const bits = digest.subarray(0, 6).reduce((n, byte) => n * 256 + byte, 0); // 48 bits, exact in a number
  const top = Math.floor(bits / 16); // 44
  return [3, 2, 1, 0].map((i) => DEVICE_WORDS[Math.floor(top / 2048 ** i) % 2048]).join('-');
}
