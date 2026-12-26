import { describe, it, expect } from 'vitest';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DEVICE_KEY_ID_RE, DEVICE_KEYS_MAX, deviceWords, formatDeviceKey, parseDeviceKey } from '../src/device-keys';
import { DEVICE_WORDS } from '../src/device-words';
import { b64urlDecode } from '../src/e2e';

const file = path.join(path.dirname(fileURLToPath(import.meta.url)), 'fixtures/device-key-vectors.json');
const fixture: { words: { key: string; words: string }[]; lines: { id: string; key: string; line: string }[] } =
  JSON.parse(fs.readFileSync(file, 'utf8'));
const sha256Hex = (s: string) => createHash('sha256').update(s).digest('hex');

describe('device key line', () => {
  it('round-trips, and a key containing _ or - still parses', () => {
    for (const byte of [0xff, 0xfb]) { // base64url: "_____…" and "-_v7…"
      const key = new Uint8Array(32).fill(byte);
      expect(parseDeviceKey(` ${formatDeviceKey('ab2c3d4e', key)}\n`)).toEqual({ id: 'ab2c3d4e', key });
    }
  });

  it.each(['', 'udk_', 'udk_ab2c3d4e', 'udk_ab2c3d4e_short', 'udk_AB2C3D4E_' + 'A'.repeat(43), 'uk_ab2c3d4e_' + 'A'.repeat(43),
    'udk_ab2c3d4e_' + 'A'.repeat(44), 'udk_ab2c3d4e_' + 'A'.repeat(42) + 'B'])('refuses %j', (s) => expect(parseDeviceKey(s)).toBeNull());

  it('matches the fixture lines', () => {
    expect(fixture.lines).toHaveLength(3);
    for (const v of fixture.lines) {
      const key = new Uint8Array(b64urlDecode(v.key)!);
      expect(v.id).toMatch(DEVICE_KEY_ID_RE);
      expect(formatDeviceKey(v.id, key)).toBe(v.line);
      expect(parseDeviceKey(v.line)).toEqual({ id: v.id, key });
    }
  });

  it.each([0, 16, 31, 33])('refuses to write or name a key of %i bytes, without showing it', async (length) => {
    const key = new Uint8Array(length).fill(0xab);
    const refused = new RangeError('a device key must be 32 bytes');
    expect(() => formatDeviceKey('ab2c3d4e', key)).toThrow(refused);
    await expect(deviceWords(key)).rejects.toThrow(refused);
  });

  it('allows 32 devices', () => expect(DEVICE_KEYS_MAX).toBe(32));
});

describe('four words', () => {
  it('the word list is the English BIP-39 list', () => {
    expect(DEVICE_WORDS).toHaveLength(2048);
    expect(sha256Hex(DEVICE_WORDS.join('\n') + '\n')).toBe('2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda');
  });

  it('carries its licence in a comment that bundlers keep', () => {
    const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
    const notice = fs.readFileSync(path.join(root, '../THIRD_PARTY_NOTICES.md'), 'utf8')
      .split('## BIP-39 English word list')[1]!.split('```')[1]!.trim();
    expect(notice).toContain('Wei Lu');
    const comment = /\/\*!([\s\S]*?)\*\//.exec(fs.readFileSync(path.join(root, 'src/device-words.ts'), 'utf8'))?.[1] ?? '';
    expect(comment.replace(/^ \* ?/gm, '')).toContain(notice);
  });

  it('gives four words, the same for the same key', async () => {
    for (const v of fixture.words) expect(await deviceWords(new Uint8Array(b64urlDecode(v.key)!))).toBe(v.words);
    expect(fixture.words).toHaveLength(3);
  });

  it('takes the first 44 bits of SHA-256(label || key), big-endian, 11 bits a word', async () => {
    for (const v of fixture.words) {
      const hex = createHash('sha256').update('unstuck-device-words-v1').update(b64urlDecode(v.key)!).digest('hex');
      const bits = BigInt('0x' + hex.slice(0, 11)); // 11 hex digits = 44 bits
      const expected = [33n, 22n, 11n, 0n].map((shift) => DEVICE_WORDS[Number((bits >> shift) & 2047n)]).join('-');
      expect(await deviceWords(new Uint8Array(b64urlDecode(v.key)!))).toBe(expected);
    }
  });
});
