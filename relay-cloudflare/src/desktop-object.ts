import { DurableObject } from 'cloudflare:workers';
import {
  DESKTOP_ERRORS,
  DESKTOP_LIMITS,
  desktopSubprotocol,
  type DesktopError,
  type DesktopProtocolVersion,
} from '@velmlabs/unstuck-protocol';
import {
  DesktopHub,
  type DesktopAgentGrant,
  type DesktopHubRecord,
  type OnEvent,
  type RelaySocket,
} from '@velmlabs/unstuck-relay-core';

type DesktopAttachment =
  | { role: 'host'; active: boolean }
  | { role: 'agent'; sessionId: string; active: boolean };

export const H_DESKTOP_ID = 'x-unstuck-desktop-id';
export const H_DESKTOP_ACCOUNT = 'x-unstuck-desktop-account';
export const H_DESKTOP_GRANT = 'x-unstuck-desktop-grant';
/** The protocol version the Worker chose for this socket: 1 or 2. */
export const H_DESKTOP_PROTOCOL = 'x-unstuck-desktop-protocol';
const OPEN = 1; // WebSocket.OPEN
/** Persist forwarded-byte progress (usage, rate window) about once per MiB rather than on every frame. */
const BYTES_BUCKET = 1024 * 1024;

/** Internal kill-switch URL. Only reachable through a Durable Object stub: the public Worker never forwards to it. */
export const DESKTOP_CLOSE_URL = 'https://desktop-hub/close';
export type DesktopCloseTarget = 'all' | 'agent';

/**
 * Ends a desktop's live connections (Cloud: on remove, suspend or key revoke; or at a traffic cap).
 * 'agent' ends the current session; 'all' also closes the desktop's own socket with 4403.
 */
export async function closeDesktopHub(
  ns: DurableObjectNamespace,
  desktopId: string,
  target: DesktopCloseTarget,
  error: DesktopError,
): Promise<void> {
  const res = await ns.get(ns.idFromName(desktopId)).fetch(DESKTOP_CLOSE_URL, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ target, error }),
  });
  if (!res.ok) throw new Error(`closeDesktopHub failed: ${res.status}`);
}

function parseClose(raw: string): { target: DesktopCloseTarget; error: DesktopError } | null {
  try {
    const v = JSON.parse(raw) as { target?: unknown; error?: unknown };
    if ((v.target === 'all' || v.target === 'agent') && DESKTOP_ERRORS.includes(v.error as DesktopError)) {
      return { target: v.target, error: v.error as DesktopError };
    }
  } catch {
    // not JSON
  }
  return null;
}

export interface DesktopDoOptions<E> {
  onEvent?: (e: Parameters<OnEvent>[0], env: E) => void | Promise<void>;
  now: () => number;
}

export const desktopUpgradeResponse = (client: WebSocket, protocol: DesktopProtocolVersion) =>
  new Response(null, { status: 101, webSocket: client, headers: { 'Sec-WebSocket-Protocol': desktopSubprotocol(protocol) } });

/**
 * One Durable Object per paired Unstuck Desktop (hibernatable WebSocket API).
 * Storage is wiped and the alarm is deleted once neither a host nor a session remains.
 */
export function makeDesktopHubDO<E>(opts: DesktopDoOptions<E>) {
  return class DesktopHubDO extends DurableObject<E> {
    private hub: DesktopHub | null = null;
    private readonly wrappers = new WeakMap<WebSocket, RelaySocket>();
    private alarmAt: number | null = null;
    private savedKey: string | null = null;

    private readonly onEvent: OnEvent = (e) => {
      const p = opts.onEvent?.(e, this.env);
      if (p) this.ctx.waitUntil(Promise.resolve(p).catch(() => {}));
    };

    private wrap(ws: WebSocket): RelaySocket {
      let s = this.wrappers.get(ws);
      if (!s) {
        s = {
          send: (d) => {
            try {
              ws.send(d);
            } catch {
              // already closed
            }
          },
          close: (code, reason) => {
            try {
              ws.close(code, reason);
            } catch {
              // already closed
            }
          },
          bufferedAmount: 0,
        };
        this.wrappers.set(ws, s);
      }
      return s;
    }

    private deactivateOthers(role: 'host' | 'agent', keep: WebSocket): void {
      for (const other of this.ctx.getWebSockets()) {
        if (other === keep) continue;
        const a = other.deserializeAttachment() as DesktopAttachment | null;
        if (a?.role === role && a.active) {
          other.serializeAttachment({ ...a, active: false } satisfies DesktopAttachment);
        }
      }
    }

    private async load(closing?: WebSocket): Promise<DesktopHub | null> {
      if (this.hub) return this.hub;
      const rec = await this.ctx.storage.get<DesktopHubRecord>('rec');
      if (!rec) return null;
      const hub = new DesktopHub({ record: rec, onEvent: this.onEvent });
      let host: RelaySocket | null = null;
      let agent: RelaySocket | null = null;
      const sockets = this.ctx.getWebSockets();
      const candidates = closing && !sockets.includes(closing) ? [...sockets, closing] : sockets;
      for (const ws of candidates) {
        const a = ws.deserializeAttachment() as DesktopAttachment | null;
        if (!a || !a.active || (ws.readyState !== OPEN && ws !== closing)) continue;
        if (a.role === 'host') host = this.wrap(ws);
        else if (rec.session) agent = this.wrap(ws);
      }
      hub.rebind({ host, agent });
      this.hub = hub;
      return hub;
    }

    private async settle(hub: DesktopHub, flush = false): Promise<void> {
      const at = hub.deadline();
      if (at === null) {
        this.hub = null;
        this.alarmAt = null;
        this.savedKey = null;
        await this.ctx.storage.deleteAll();
        await this.ctx.storage.deleteAlarm();
        return;
      }
      const r = hub.persisted();
      const s = r.session;
      const bucket = DESKTOP_LIMITS.heartbeatMs;
      const key = JSON.stringify([
        r.desktopId,
        r.account,
        r.hostOnline,
        r.hostProtocol,
        r.nextChannel,
        Math.floor(r.hostLastSeen / bucket),
        s
          ? [
              s.sessionId,
              s.account,
              s.keyName,
              s.accepted,
              s.acceptedAt,
              s.admitted,
              s.createdAt,
              s.agentDownSince,
              Math.floor(s.lastFrameAt / bucket),
              // Byte totals, unreported usage and the rate window are saved at least every MiB forwarded: an eviction
              // loses at most that much counting.
              Math.floor((s.bytesToHost + s.bytesToAgent) / BYTES_BUCKET),
              s.winStart,
            ]
          : null,
      ]);
      if (flush || key !== this.savedKey) {
        this.savedKey = key;
        await this.ctx.storage.put('rec', r);
      }
      if (at !== this.alarmAt) {
        this.alarmAt = at;
        await this.ctx.storage.setAlarm(at);
      }
    }

    override async fetch(req: Request): Promise<Response> {
      const path = new URL(req.url).pathname;
      let hub = await this.load();

      if (path === '/close') {
        if (req.method !== 'POST') return new Response('not found', { status: 404 });
        const cmd = parseClose(await req.text());
        if (!cmd) return new Response('bad request', { status: 400 });
        if (!hub) return new Response(null, { status: 204 });
        hub.close(cmd.target, cmd.error, opts.now());
        for (const ws of this.ctx.getWebSockets()) {
          const a = ws.deserializeAttachment() as DesktopAttachment | null;
          if (a?.active && (cmd.target === 'all' || a.role === 'agent')) ws.serializeAttachment({ ...a, active: false } satisfies DesktopAttachment);
        }
        await this.settle(hub, true);
        return new Response(null, { status: 204 });
      }
      if (path !== '/host' && path !== '/agent') return new Response('not found', { status: 404 });
      const [client, server] = Object.values(new WebSocketPair()) as [WebSocket, WebSocket];
      const protocol: DesktopProtocolVersion = req.headers.get(H_DESKTOP_PROTOCOL) === '2' ? 2 : 1;

      if (path === '/host') {
        const desktopId = req.headers.get(H_DESKTOP_ID) ?? '';
        const account = req.headers.get(H_DESKTOP_ACCOUNT) ?? '';
        if (!hub) this.hub = hub = new DesktopHub({ onEvent: this.onEvent });
        this.ctx.acceptWebSocket(server);
        this.deactivateOthers('host', server);
        server.serializeAttachment({ role: 'host', active: true } satisfies DesktopAttachment);
        hub.attachHost(this.wrap(server), desktopId, account, opts.now(), protocol);
        await this.settle(hub, true);
        return desktopUpgradeResponse(client, protocol);
      }

      // path === '/agent': Worker already authorized the secret and attached the verified grant.
      const grant = JSON.parse(decodeURIComponent(req.headers.get(H_DESKTOP_GRANT)!)) as DesktopAgentGrant;
      if (!hub) hub = new DesktopHub({ onEvent: this.onEvent });
      this.ctx.acceptWebSocket(server);
      const res = hub.attachAgent(this.wrap(server), grant, opts.now());
      if (res === 'ok') {
        this.deactivateOthers('agent', server);
        server.serializeAttachment({ role: 'agent', sessionId: grant.sessionId, active: true } satisfies DesktopAttachment);
      }
      await this.settle(hub);
      return desktopUpgradeResponse(client, protocol);
    }

    override async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): Promise<void> {
      const hub = await this.load();
      if (!hub) return ws.close(1011, 'desktop not found');
      const a = ws.deserializeAttachment() as DesktopAttachment | null;
      if (!a) return;
      const data = typeof message === 'string' ? message : new Uint8Array(message);
      hub.onMessage(a.role, data, opts.now(), this.wrap(ws));
      await this.settle(hub);
    }

    override async webSocketClose(ws: WebSocket): Promise<void> {
      const hub = await this.load(ws);
      if (!hub) return;
      const a = ws.deserializeAttachment() as DesktopAttachment | null;
      if (!a) return;
      hub.onClose(a.role, opts.now(), this.wrap(ws));
      await this.settle(hub);
    }

    override async webSocketError(ws: WebSocket): Promise<void> {
      await this.webSocketClose(ws);
    }

    override async alarm(): Promise<void> {
      this.alarmAt = null;
      const hub = await this.load();
      if (!hub) return void (await this.ctx.storage.deleteAll());
      hub.tick(opts.now());
      await this.settle(hub, true);
    }
  };
}
