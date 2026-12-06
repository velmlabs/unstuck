import { describe, it, expect, afterEach } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { openDesktopStore } from '../src/desktop-store';

const dirs: string[] = [];
function tmpDir(): string {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-desktop-store-'));
  dirs.push(d);
  return d;
}

afterEach(() => {
  for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

describe('openDesktopStore', () => {
  it('add -> pair -> byToken works, and stores only SHA-256 hashes on disk', () => {
    const dir = tmpDir();
    const store = openDesktopStore(dir);
    const added = store.add('Work Mac');
    expect(added.desktopId).toMatch(/^dsk_/);
    expect(added.code).toMatch(/^[ABCDEFGHJKLMNPQRSTUVWXYZ]{8}$/);

    const rawBefore = fs.readFileSync(path.join(dir, 'desktops.json'), 'utf8');
    expect(rawBefore).not.toContain(added.code);

    const paired = store.pair(added.code, 'PUBKEY_BASE64URL');
    expect(paired).not.toBeNull();
    expect(paired!.desktopId).toBe(added.desktopId);
    expect(paired!.token).toMatch(/^udt_/);

    const rawAfter = fs.readFileSync(path.join(dir, 'desktops.json'), 'utf8');
    expect(rawAfter).not.toContain(added.code);
    expect(rawAfter).not.toContain(paired!.token);

    const found = store.byToken(paired!.token);
    expect(found).toMatchObject({
      id: added.desktopId,
      name: 'Work Mac',
      publicKey: 'PUBKEY_BASE64URL',
    });
    expect(store.byToken('udt_wrong')).toBeNull();
  });

  it('rejects code reuse (single use)', () => {
    const dir = tmpDir();
    const store = openDesktopStore(dir);
    const { code } = store.add('Laptop');
    expect(store.pair(code, 'PUB1')).not.toBeNull();
    expect(store.pair(code, 'PUB2')).toBeNull();
  });

  it('accepts code at exact +10 min and rejects at +10 min + 1 ms', () => {
    const dir = tmpDir();
    let now = 1_000_000;
    const store = openDesktopStore(dir, { now: () => now });

    const okCase = store.add('OnTime');
    now += 10 * 60 * 1000;
    expect(store.pair(okCase.code, 'PUB_OK')).not.toBeNull();

    const expiredCase = store.add('TooLate');
    now += 10 * 60 * 1000 + 1;
    expect(store.pair(expiredCase.code, 'PUB_LATE')).toBeNull();
  });

  it('persists across reopen and supports list, byId, touch, and remove', () => {
    const dir = tmpDir();
    let now = 5_000_000;
    const store1 = openDesktopStore(dir, { now: () => now });
    const a = store1.add('Alpha');
    const b = store1.add('Beta');
    const pa = store1.pair(a.code, 'PUB_A')!;
    const pb = store1.pair(b.code, 'PUB_B')!;

    now += 1234;
    expect(store1.touch(a.desktopId, now)).toBe(true);
    expect(store1.touch(b.desktopId)).toBe(true);
    expect(store1.touch('dsk_missing', now)).toBe(false);

    const store2 = openDesktopStore(dir, { now: () => now });
    expect(store2.list().map((d) => ({ id: d.id, name: d.name, lastSeenAt: d.lastSeenAt }))).toEqual([
      { id: a.desktopId, name: 'Alpha', lastSeenAt: 5_001_234 },
      { id: b.desktopId, name: 'Beta', lastSeenAt: 5_001_234 },
    ]);
    expect(store2.byId(a.desktopId)?.name).toBe('Alpha');
    expect(store2.byId('dsk_missing')).toBeNull();
    expect(store2.byToken(pa.token)?.id).toBe(a.desktopId);
    expect(store2.byToken(pb.token)?.id).toBe(b.desktopId);

    expect(store2.remove('Alpha')).toBe(true);
    expect(store2.byToken(pa.token)).toBeNull();
    expect(store2.remove(b.desktopId)).toBe(true);
    expect(store2.remove('Nonexistent')).toBe(false);
    expect(store2.list()).toEqual([]);
  });

  it('rejects empty desktop name, empty token, and unknown codes', () => {
    const dir = tmpDir();
    const store = openDesktopStore(dir);
    expect(() => store.add('   ')).toThrow();
    expect(store.pair('ABCDEFGH', 'PUB')).toBeNull();
    expect(store.pair('', 'PUB')).toBeNull();
    expect(store.byToken('')).toBeNull();
  });
});
