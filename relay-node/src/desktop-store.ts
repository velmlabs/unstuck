import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { b64urlEncode } from '@velmlabs/unstuck-protocol';
import { sameHash } from '@velmlabs/unstuck-relay-core';

const CODE_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ'; // A-Z excluding I and O
const CODE_LENGTH = 8;
const CODE_TTL_MS = 10 * 60 * 1000;
const STORE_FILE = 'desktops.json';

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
}

export interface DesktopStore {
  add(name: string): { desktopId: string; code: string };
  pair(code: string, publicKey: string, name?: string): { desktopId: string; token: string } | null;
  list(): DesktopSummary[];
  byId(desktopId: string): DesktopSummary | null;
  byToken(token: string): DesktopSummary | null;
  remove(nameOrId: string): boolean;
  touch(desktopId: string, now?: number): boolean;
}

function sha256Hex(value: string): string {
  return crypto.createHash('sha256').update(value, 'utf8').digest('hex');
}

function generateCode(): string {
  let out = '';
  for (let i = 0; i < CODE_LENGTH; i++) {
    out += CODE_ALPHABET[crypto.randomInt(0, CODE_ALPHABET.length)]!;
  }
  return out;
}

function toSummary(d: StoredDesktop): DesktopSummary {
  return {
    id: d.id,
    name: d.name,
    publicKey: d.publicKey,
    createdAt: d.createdAt,
    lastSeenAt: d.lastSeenAt,
  };
}

export function openDesktopStore(dir: string, opts: DesktopStoreOptions = {}): DesktopStore {
  const now = opts.now ?? Date.now;
  const resolvedDir = path.resolve(dir);
  const filePath = path.join(resolvedDir, STORE_FILE);

  function load(): StoreData {
    try {
      const parsed = JSON.parse(fs.readFileSync(filePath, 'utf8')) as Partial<StoreData>;
      return {
        desktops: Array.isArray(parsed.desktops) ? parsed.desktops : [],
        pending: Array.isArray(parsed.pending) ? parsed.pending : [],
      };
    } catch {
      return { desktops: [], pending: [] };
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
      const data = load();
      data.pending = data.pending.filter((p) => t <= p.expiresAt);
      const desktopId = `dsk_${b64urlEncode(crypto.randomBytes(12))}`;
      const code = generateCode();
      data.pending.push({
        desktopId,
        name,
        codeHash: sha256Hex(code),
        expiresAt: t + CODE_TTL_MS,
      });
      save(data);
      return { desktopId, code };
    },

    pair(rawCode: string, publicKey: string, name?: string): { desktopId: string; token: string } | null {
      const code = rawCode.trim().toUpperCase();
      if (!code || !publicKey) return null;
      const hash = sha256Hex(code);
      const t = now();
      const data = load();
      let idx = -1;
      for (let i = 0; i < data.pending.length; i++) {
        if (sameHash(data.pending[i]!.codeHash, hash)) idx = i;
      }
      if (idx === -1) return null;
      const [entry] = data.pending.splice(idx, 1);
      if (t > entry!.expiresAt) {
        save(data);
        return null;
      }
      const token = `udt_${b64urlEncode(crypto.randomBytes(32))}`;
      data.desktops.push({
        id: entry!.desktopId,
        name: entry!.name,
        publicKey,
        tokenHash: sha256Hex(token),
        createdAt: t,
        lastSeenAt: null,
      });
      save(data);
      return { desktopId: entry!.desktopId, token };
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
      const data = load();
      const before = data.desktops.length + data.pending.length;
      data.desktops = data.desktops.filter((d) => d.id !== nameOrId && d.name !== nameOrId);
      data.pending = data.pending.filter((p) => p.desktopId !== nameOrId && p.name !== nameOrId);
      if (data.desktops.length + data.pending.length === before) return false;
      save(data);
      return true;
    },

    touch(desktopId: string, at?: number): boolean {
      const data = load();
      const found = data.desktops.find((d) => d.id === desktopId);
      if (!found) return false;
      found.lastSeenAt = at ?? now();
      save(data);
      return true;
    },
  };
}
