import crypto from 'node:crypto';
import type http from 'node:http';
import { b64urlDecode, b64urlEncode } from '@velmlabs/unstuck-protocol';
import { sameHash, type DesktopAuthorizer, type RelayEvent } from '@velmlabs/unstuck-relay-core';
import type { DesktopStore } from './desktop-store';

const CONNECT_GRANT_TTL_MS = 60_000;
const MAX_JSON_BODY = 16_384;
const OPEN_MODE_ERROR = 'desktops need UNSTUCK_AGENT_KEYS';

export interface NamedAgentKey {
  name: string;
  key: string;
  hint: string;
}

export interface DesktopApiOptions {
  store?: DesktopStore;
  agentKeys?: NamedAgentKey[];
  open?: boolean;
  publicUrl?: string;
  now?: () => number;
}

export interface DesktopApi {
  readonly enabled: boolean;
  readonly authorizer: DesktopAuthorizer;
  handleHttp(req: http.IncomingMessage, res: http.ServerResponse, url: URL, fallbackRelayUrl: string): Promise<boolean>;
  onEvent(ev: RelayEvent): void;
  revokeSession(sessionId: string): void;
  isCredentialActive(key: string): boolean;
  setOnlineCheck(fn: (desktopId: string) => boolean): void;
  prune(): void;
  close(): void;
}

interface PendingGrant {
  desktopId: string;
  sessionId: string;
  account: string;
  keyName: string;
  keyHint: string;
  agentPublicKey: string;
  credential: string;
  profile?: string;
  expiresAt: number;
}

function sha256Hex(value: string): string {
  return crypto.createHash('sha256').update(value, 'utf8').digest('hex');
}

export function isValidP256PublicKey(value: unknown): value is string {
  if (typeof value !== 'string' || !value) return false;
  const raw = b64urlDecode(value);
  return raw !== null && raw.length === 65 && raw[0] === 0x04;
}

export function parseAgentKeys(raw: string | undefined): NamedAgentKey[] {
  return (raw ?? '')
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
    .map((entry) => {
      const colon = entry.indexOf(':');
      if (colon > 0) {
        const name = entry.slice(0, colon).trim();
        const key = entry.slice(colon + 1).trim();
        if (name && key) {
          return { name, key, hint: `…${key.slice(-4)}` };
        }
      }
      const hint = `…${entry.slice(-4)}`;
      return { name: `key ${hint}`, key: entry, hint };
    });
}

function toWsUrl(url: string): string {
  return url.trim().replace(/^http(s?):\/\//i, 'ws$1://').replace(/\/+$/, '');
}

function sendJson(res: http.ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' });
  res.end(JSON.stringify(body));
}

async function readJsonBody(req: http.IncomingMessage): Promise<Record<string, unknown> | null> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    total += buf.length;
    if (total > MAX_JSON_BODY) return null;
    chunks.push(buf);
  }
  const text = Buffer.concat(chunks).toString('utf8').trim();
  if (!text) return {};
  try {
    const parsed = JSON.parse(text);
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

export function createDesktopApi(opts: DesktopApiOptions): DesktopApi {
  const now = opts.now ?? Date.now;
  const open = opts.open === true;
  const keys = (opts.agentKeys ?? []).map((k) => ({ ...k, hash: sha256Hex(k.key) }));
  const grants = new Map<string, PendingGrant>();
  const activeCredentials = new Map<string, string>(); // sessionId -> sha256(credential)
  let isOnline = (_desktopId: string) => false;

  function authenticateAgent(req: http.IncomingMessage): { ok: true; key: NamedAgentKey } | { ok: false; status: 401 | 403; error: string } {
    if (open || keys.length === 0) {
      return { ok: false, status: 403, error: OPEN_MODE_ERROR };
    }
    const auth = req.headers.authorization ?? '';
    const token = auth.startsWith('Bearer ') ? auth.slice(7).trim() : '';
    if (!token) return { ok: false, status: 401, error: 'unauthorized' };
    const hash = sha256Hex(token);
    let matched: NamedAgentKey | null = null;
    for (const k of keys) {
      if (sameHash(k.hash, hash)) matched = k;
    }
    if (!matched) return { ok: false, status: 401, error: 'unauthorized' };
    return { ok: true, key: matched };
  }

  const authorizer: DesktopAuthorizer = {
    async host(token: string) {
      if (!opts.store) return { ok: false, status: 403 };
      const desktop = opts.store.byToken(token);
      if (!desktop) return { ok: false, status: 401 };
      opts.store.touch(desktop.id, now());
      return { ok: true, desktopId: desktop.id, account: 'default' };
    },

    async agent(secret: string, desktopId: string) {
      const hash = sha256Hex(secret);
      const grant = grants.get(hash);
      if (!grant) return { ok: false, status: 401, error: 'unauthorized' };
      grants.delete(hash);
      if (now() > grant.expiresAt) {
        activeCredentials.delete(grant.sessionId);
        return { ok: false, status: 401, error: 'unauthorized' };
      }
      if (grant.desktopId !== desktopId) {
        activeCredentials.delete(grant.sessionId);
        return { ok: false, status: 403, error: 'forbidden' };
      }
      return {
        ok: true,
        sessionId: grant.sessionId,
        account: grant.account,
        keyName: grant.keyName,
        keyHint: grant.keyHint,
        agentPublicKey: grant.agentPublicKey,
        credential: grant.credential,
        ...(grant.profile !== undefined ? { profile: grant.profile } : {}),
      };
    },
  };

  return {
    enabled: Boolean(opts.store),
    authorizer,

    setOnlineCheck(fn) {
      isOnline = fn;
    },

    async handleHttp(req, res, url, fallbackRelayUrl): Promise<boolean> {
      const p = url.pathname;

      if (p === '/v1/desktop/pair' && req.method === 'POST') {
        if (!opts.store) return false;
        const body = await readJsonBody(req);
        if (!body || typeof body.code !== 'string' || !body.code.trim() || !isValidP256PublicKey(body.publicKey)) {
          sendJson(res, 400, { error: 'invalid_pair_request' });
          return true;
        }
        const name = typeof body.name === 'string' ? body.name : undefined;
        const paired = opts.store.pair(body.code, body.publicKey, name);
        if (!paired) {
          sendJson(res, 401, { error: 'invalid_or_expired_code' });
          return true;
        }
        sendJson(res, 200, paired);
        return true;
      }

      if (p === '/v1/desktops' && req.method === 'GET') {
        const auth = authenticateAgent(req);
        if (!auth.ok) {
          sendJson(res, auth.status, { error: auth.error });
          return true;
        }
        if (!opts.store) return false;
        const list = opts.store.list().map((d) => ({ id: d.id, name: d.name, online: isOnline(d.id) }));
        sendJson(res, 200, list);
        return true;
      }

      const connectMatch = /^\/v1\/desktops\/([^/]+)\/connect$/.exec(p);
      if (connectMatch && req.method === 'POST') {
        const auth = authenticateAgent(req);
        if (!auth.ok) {
          sendJson(res, auth.status, { error: auth.error });
          return true;
        }
        if (!opts.store) return false;
        const desktopId = decodeURIComponent(connectMatch[1]!);
        const desktop = opts.store.byId(desktopId);
        if (!desktop) {
          sendJson(res, 404, { error: 'desktop_not_found' });
          return true;
        }
        const body = await readJsonBody(req);
        if (!body || !isValidP256PublicKey(body.agentPublicKey)) {
          sendJson(res, 400, { error: 'invalid_agent_public_key' });
          return true;
        }
        if (body.profile !== undefined && (typeof body.profile !== 'string' || body.profile.length > 128)) {
          sendJson(res, 400, { error: 'invalid_profile' });
          return true;
        }

        const sessionId = `ds_${b64urlEncode(crypto.randomBytes(16))}`;
        const secret = b64urlEncode(crypto.randomBytes(32));
        const credential = `uds_${b64urlEncode(crypto.randomBytes(32))}`;
        const grant: PendingGrant = {
          desktopId,
          sessionId,
          account: 'default',
          keyName: auth.key.name,
          keyHint: auth.key.hint,
          agentPublicKey: body.agentPublicKey,
          credential,
          ...(body.profile !== undefined ? { profile: body.profile } : {}),
          expiresAt: now() + CONNECT_GRANT_TTL_MS,
        };
        grants.set(sha256Hex(secret), grant);
        activeCredentials.set(sessionId, sha256Hex(credential));

        const relayUrl = opts.publicUrl
          ? toWsUrl(opts.publicUrl)
          : req.headers.host
            ? `ws://${req.headers.host}`
            : fallbackRelayUrl;

        sendJson(res, 200, {
          relayUrl,
          sessionId,
          secret,
          desktopPublicKey: desktop.publicKey,
          credential,
        });
        return true;
      }

      return false;
    },

    onEvent(ev: RelayEvent): void {
      if (ev.name === 'desktop_session_closed') {
        activeCredentials.delete(ev.sessionId);
      }
    },

    revokeSession(sessionId: string): void {
      activeCredentials.delete(sessionId);
    },

    isCredentialActive(key: string): boolean {
      if (!key || activeCredentials.size === 0) return false;
      const hash = sha256Hex(key);
      let match = false;
      for (const h of activeCredentials.values()) {
        match = sameHash(h, hash) || match;
      }
      return match;
    },

    prune(): void {
      const t = now();
      for (const [k, g] of grants) {
        if (t > g.expiresAt) {
          grants.delete(k);
          activeCredentials.delete(g.sessionId);
        }
      }
    },

    close(): void {
      grants.clear();
      activeCredentials.clear();
    },
  };
}
