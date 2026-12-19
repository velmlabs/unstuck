import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { b64urlEncode } from '@velmlabs/unstuck-protocol';
import { sameHash } from '@velmlabs/unstuck-relay-core';

const CODE_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ'; // A-Z excluding I and O
const CODE_LENGTH = 8;
const CODE_TTL_MS = 10 * 60 * 1000;
const STORE_FILE = 'desktops.json';
const NAME_MAX = 128;
/** A lock file older than this is left over from a crashed writer and is taken over. */
const STALE_LOCK_MS = 10_000;
const LOCK_POLL_MS = 5;

interface PendingPairing {
  desktopId: string;
  name: string;
  codeHash: string;
  expiresAt: number;
}

interface StoredDesktop {
  id: string;
  name: string;
  publicKey: string;
  tokenHash: string;
  createdAt: number;
  lastSeenAt: number | null;
}

interface StoreData {
  /** Per-store random key (hex) for HMAC-hashing pairing codes. */
  salt?: string;
  desktops: StoredDesktop[];
  pending: PendingPairing[];
}

export interface DesktopSummary {
  id: string;
  name: string;
  publicKey: string;
  createdAt: number;
  lastSeenAt: number | null;
}

export interface DesktopStoreOptions {
  now?: () => number;
  /** How long a write waits for another process (CLI or relay) to release desktops.json.lock. Default 5000. */
  lockWaitMs?: number;
}

export interface DesktopStore {
  add(name: string): { desktopId: string; code: string };
  pair(code: string, publicKey: string, name?: string): { desktopId: string; token: string } | null;
  list(): DesktopSummary[];
  byId(desktopId: string): DesktopSummary | null;
  byToken(token: string): DesktopSummary | null;
  remove(nameOrId: string): boolean;
  /** Records when the desktop was last seen, in this process only (never written to disk). */
  touch(desktopId: string, now?: number): boolean;
}

function sha256Hex(value: string): string {
  return crypto.createHash('sha256').update(value, 'utf8').digest('hex');
}

function hmacHex(saltHex: string, value: string): string {
  return crypto.createHmac('sha256', Buffer.from(saltHex, 'hex')).update(value, 'utf8').digest('hex');
}

const sleepSync = (ms: number) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

function generateCode(): string {
  let out = '';
  for (let i = 0; i < CODE_LENGTH; i++) {
    out += CODE_ALPHABET[crypto.randomInt(0, CODE_ALPHABET.length)]!;
  }
  return out;
}


export function openDesktopStore(dir: string, opts: DesktopStoreOptions = {}): DesktopStore {
  const now = opts.now ?? Date.now;
  const resolvedDir = path.resolve(dir);
  const filePath = path.join(resolvedDir, STORE_FILE);
  const lockPath = `${filePath}.lock`;
  const lockWaitMs = opts.lockWaitMs ?? 5_000;
  const seen = new Map<string, number>();

  const toSummary = (d: StoredDesktop): DesktopSummary => ({
    id: d.id,
    name: d.name,
    publicKey: d.publicKey,
    createdAt: d.createdAt,
    lastSeenAt: seen.get(d.id) ?? d.lastSeenAt,
  });

  function load(): StoreData {
    try {
      const parsed = JSON.parse(fs.readFileSync(filePath, 'utf8')) as Partial<StoreData>;
      return {
        ...(typeof parsed.salt === 'string' ? { salt: parsed.salt } : {}),
        desktops: Array.isArray(parsed.desktops) ? parsed.desktops : [],
        pending: Array.isArray(parsed.pending) ? parsed.pending : [],
      };
    } catch {
      return { desktops: [], pending: [] };
    }
  }

  /**
   * Read-modify-write under an O_EXCL lock file, so the CLI and a running relay never overwrite each other's changes.
   * The data is re-read inside the lock; `fn` returns false to skip the write.
   */
  function update<T>(fn: (data: StoreData) => { result: T; write: boolean }): T {
    fs.mkdirSync(resolvedDir, { recursive: true });
    const deadline = Date.now() + lockWaitMs;
    for (;;) {
      try {
        fs.closeSync(fs.openSync(lockPath, 'wx', 0o600));
        break;
      } catch (e) {
        if ((e as NodeJS.ErrnoException).code !== 'EEXIST') throw e;
      }
      let mtime: number | null = null;
      try {
        mtime = fs.statSync(lockPath).mtimeMs;
      } catch {
        continue; // released meanwhile: try again (never delete a lock we haven't seen)
      }
      if (Date.now() - mtime > STALE_LOCK_MS) {
        // Left by a crashed writer. (Two processes breaking the same stale lock at once is the one remaining race.)
        fs.rmSync(lockPath, { force: true });
        continue;
      }
      if (Date.now() >= deadline) throw new Error(`${STORE_FILE} is locked by another process (${lockPath})`);
      sleepSync(LOCK_POLL_MS);
    }
    try {
      const data = load();
      const { result, write } = fn(data);
      if (write) save(data);
      return result;
    } finally {
      fs.rmSync(lockPath, { force: true });
    }
  }

  function save(data: StoreData): void {
    fs.mkdirSync(resolvedDir, { recursive: true });
    const tmp = path.join(resolvedDir, `${STORE_FILE}.${process.pid}.${crypto.randomBytes(6).toString('hex')}.tmp`);
    fs.writeFileSync(tmp, JSON.stringify(data, null, 2) + '\n', { mode: 0o600 });
    fs.renameSync(tmp, filePath);
  }

  return {
    add(rawName: string): { desktopId: string; code: string } {
      const name = rawName.trim();
      if (!name) throw new Error('desktop name is required');
      const t = now();
      return update((data) => {
        data.salt ??= crypto.randomBytes(32).toString('hex');
        data.pending = data.pending.filter((p) => t <= p.expiresAt);
        const desktopId = `dsk_${b64urlEncode(crypto.randomBytes(12))}`;
        const code = generateCode();
        data.pending.push({ desktopId, name, codeHash: hmacHex(data.salt, code), expiresAt: t + CODE_TTL_MS });
        return { result: { desktopId, code }, write: true };
      });
    },

    pair(rawCode: string, publicKey: string, name?: string): { desktopId: string; token: string } | null {
      const code = rawCode.trim().toUpperCase();
      if (!code || !publicKey) return null;
      const t = now();
      const appName = name?.trim().slice(0, NAME_MAX);
      return update((data) => {
        if (!data.salt) return { result: null, write: false };
        const hash = hmacHex(data.salt, code);
        let idx = -1;
        for (let i = 0; i < data.pending.length; i++) {
          if (sameHash(data.pending[i]!.codeHash, hash)) idx = i;
        }
        if (idx === -1) return { result: null, write: false };
        const [entry] = data.pending.splice(idx, 1);
        if (t > entry!.expiresAt) return { result: null, write: true };
        const token = `udt_${b64urlEncode(crypto.randomBytes(32))}`;
        data.desktops.push({
          id: entry!.desktopId,
          name: appName || entry!.name,
          publicKey,
          tokenHash: sha256Hex(token),
          createdAt: t,
          lastSeenAt: null,
        });
        return { result: { desktopId: entry!.desktopId, token }, write: true };
      });
    },

    list(): DesktopSummary[] {
      return load().desktops.map(toSummary);
    },

    byId(desktopId: string): DesktopSummary | null {
      const found = load().desktops.find((d) => d.id === desktopId);
      return found ? toSummary(found) : null;
    },

    byToken(token: string): DesktopSummary | null {
      if (!token) return null;
      const hash = sha256Hex(token);
      let matched: StoredDesktop | null = null;
      for (const d of load().desktops) {
        if (sameHash(d.tokenHash, hash)) matched = d;
      }
      return matched ? toSummary(matched) : null;
    },

    remove(nameOrId: string): boolean {
      return update((data) => {
        const before = data.desktops.length + data.pending.length;
        data.desktops = data.desktops.filter((d) => d.id !== nameOrId && d.name !== nameOrId);
        data.pending = data.pending.filter((p) => p.desktopId !== nameOrId && p.name !== nameOrId);
        const removed = data.desktops.length + data.pending.length !== before;
        return { result: removed, write: removed };
      });
    },

    touch(desktopId: string, at?: number): boolean {
      if (!load().desktops.some((d) => d.id === desktopId)) return false;
      seen.set(desktopId, at ?? now());
      return true;
    },
  };
}
