import { describe, it, expect, afterEach } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile } from 'node:child_process';
import crypto from 'node:crypto';
import { promisify } from 'node:util';
import { openDesktopStore } from '../src/desktop-store';

const run = promisify(execFile);
const TSX = path.resolve(__dirname, '../../node_modules/.bin/tsx');
const STORE_SRC = path.resolve(__dirname, '../src/desktop-store.ts');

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
  it('add -> pair -> byToken works, and stores only salted hashes on disk', () => {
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
    expect(store1.list().map((d) => ({ id: d.id, name: d.name, lastSeenAt: d.lastSeenAt }))).toEqual([
      { id: a.desktopId, name: 'Alpha', lastSeenAt: 5_001_234 },
      { id: b.desktopId, name: 'Beta', lastSeenAt: 5_001_234 },
    ]);
    expect(store1.byToken(pa.token)?.lastSeenAt).toBe(5_001_234);

    // touch is in memory only: it never rewrites desktops.json
    const store2 = openDesktopStore(dir, { now: () => now });
    expect(store2.list().map((d) => ({ id: d.id, name: d.name, lastSeenAt: d.lastSeenAt }))).toEqual([
      { id: a.desktopId, name: 'Alpha', lastSeenAt: null },
      { id: b.desktopId, name: 'Beta', lastSeenAt: null },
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

  it('hashes pairing codes with a per-store salt (HMAC), not bare SHA-256', () => {
    const dir1 = tmpDir();
    const dir2 = tmpDir();
    const s1 = openDesktopStore(dir1);
    const s2 = openDesktopStore(dir2);
    const { code } = s1.add('A');
    s2.add('B');
    const d1 = JSON.parse(fs.readFileSync(path.join(dir1, 'desktops.json'), 'utf8'));
    const d2 = JSON.parse(fs.readFileSync(path.join(dir2, 'desktops.json'), 'utf8'));
    expect(d1.salt).toMatch(/^[0-9a-f]{64}$/);
    expect(d1.salt).not.toBe(d2.salt);
    const bare = crypto.createHash('sha256').update(code).digest('hex');
    expect(d1.pending[0].codeHash).not.toBe(bare);
    expect(d1.pending[0].codeHash).toBe(crypto.createHmac('sha256', Buffer.from(d1.salt, 'hex')).update(code).digest('hex'));
    // The salt stays the same across writes
    s1.add('C');
    expect(JSON.parse(fs.readFileSync(path.join(dir1, 'desktops.json'), 'utf8')).salt).toBe(d1.salt);
    // A store file without a salt has no codes to match
    fs.writeFileSync(path.join(dir2, 'desktops.json'), JSON.stringify({ desktops: [], pending: [] }));
    expect(s2.pair('ABCDEFGH', 'PUB')).toBeNull();
  });

  it('uses the name the app sends when pairing, else the name given at add', () => {
    const store = openDesktopStore(tmpDir());
    const a = store.add('From CLI');
    expect(store.pair(a.code, 'PUB_A', '  Maya’s MacBook  ')).not.toBeNull();
    const b = store.add('Kept');
    expect(store.pair(b.code, 'PUB_B', '   ')).not.toBeNull();
    const c = store.add('Long');
    expect(store.pair(c.code, 'PUB_C', 'x'.repeat(500))).not.toBeNull();
    expect(store.list().map((d) => d.name)).toEqual(['Maya’s MacBook', 'Kept', 'x'.repeat(128)]);
  });

  it('waits for a held lock, takes over a stale one, and gives up after lockWaitMs', () => {
    const dir = tmpDir();
    const lock = path.join(dir, 'desktops.json.lock');
    const store = openDesktopStore(dir, { lockWaitMs: 50 });
    fs.writeFileSync(lock, '');
    expect(() => store.add('Blocked')).toThrow(/locked/);
    expect(store.list()).toEqual([]);
    // A lock older than the stale timeout is taken over
    const old = new Date(Date.now() - 60_000);
    fs.utimesSync(lock, old, old);
    expect(store.add('After stale').code).toMatch(/^[A-Z]{8}$/);
    expect(fs.existsSync(lock)).toBe(false);
  });

  it('loses no updates when several processes write at once', async () => {
    const dir = tmpDir();
    const script = `import { openDesktopStore } from ${JSON.stringify(STORE_SRC)};
const s = openDesktopStore(process.argv[2]);
for (let i = 0; i < 150; i++) s.add('p' + process.pid + '-' + i);`;
    const file = path.join(dir, 'writer.mts');
    fs.writeFileSync(file, script);
    await Promise.all([1, 2, 3, 4].map(() => run(TSX, [file, dir])));
    const store = openDesktopStore(dir);
    const data = JSON.parse(fs.readFileSync(path.join(dir, 'desktops.json'), 'utf8'));
    expect(data.pending).toHaveLength(600);
    expect(store.list()).toEqual([]);
  }, 30_000);
});
