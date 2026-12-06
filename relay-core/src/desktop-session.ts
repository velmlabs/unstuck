import {
  DESKTOP_LIMITS,
  RELAY_CLOSE,
  parseHostToRelay,
  type DesktopError,
  type RelayToDesktopAgent,
  type RelayToHost,
} from '@velmlabs/unstuck-protocol';
import type { DesktopAgentGrant, OnEvent, RelayEvent } from './hooks';
import type { RelaySocket } from './session';

/** Per-session state persisted across Durable Object hibernation. Never holds ciphertext or payloads. */
export interface DesktopSessionRecord {
  sessionId: string;
  account: string;
  keyName: string;
  keyHint: string;
  agentPublicKey: string;
  credential: string;
  profile?: string;
  accepted: boolean;
  createdAt: number;
  lastFrameAt: number;
  agentDownSince: number | null;
  bytesToHost: number;
  bytesToAgent: number;
}

/** Everything a DesktopHub must remember across hibernation. */
export interface DesktopHubRecord {
  desktopId: string | null;
  account: string | null;
  hostOnline: boolean;
  hostLastSeen: number;
  lastPing: number;
  session: DesktopSessionRecord | null;
}

export interface DesktopHubOptions {
  record?: DesktopHubRecord;
  onEvent?: OnEvent;
}

export type AttachAgentResult = 'ok' | 'desktop_offline' | 'desktop_busy';

function safeSend(s: RelaySocket | null, d: string | Uint8Array): void {
  if (!s) return;
  try {
    s.send(d);
  } catch {
    // already closed
  }
}

function safeClose(s: RelaySocket | null, code: number, reason?: string): void {
  if (!s) return;
  try {
    s.close(code, reason);
  } catch {
    // already closed
  }
}

function sendClosed(s: RelaySocket | null, error: DesktopError, detail?: string): void {
  const msg: RelayToDesktopAgent = detail !== undefined ? { t: 'closed', error, detail } : { t: 'closed', error };
  safeSend(s, JSON.stringify(msg));
  safeClose(s, 1000, error);
}

/**
 * One hub per paired Unstuck Desktop: pairs at most one host socket with at most one agent socket and
 * forwards opaque encrypted binary chunks between them. Owns no timers: hosts call tick(now) at deadline().
 */
export class DesktopHub {
  private rec: DesktopHubRecord = {
    desktopId: null,
    account: null,
    hostOnline: false,
    hostLastSeen: 0,
    lastPing: 0,
    session: null,
  };
  private host: RelaySocket | null = null;
  private agent: RelaySocket | null = null;
  private readonly onEvent?: OnEvent;
  private winStart = 0;
  private winBytes = 0;

  constructor(onEventOrOpts?: OnEvent | DesktopHubOptions) {
    if (typeof onEventOrOpts === 'function') {
      this.onEvent = onEventOrOpts;
    } else if (onEventOrOpts) {
      this.onEvent = onEventOrOpts.onEvent;
      if (onEventOrOpts.record) {
        this.rec = {
          ...onEventOrOpts.record,
          session: onEventOrOpts.record.session ? { ...onEventOrOpts.record.session } : null,
        };
      }
    }
  }

  get online(): boolean {
    return this.host !== null;
  }

  isHost(s: RelaySocket): boolean {
    return s === this.host;
  }

  isAgent(s: RelaySocket): boolean {
    return s === this.agent;
  }

  persisted(): DesktopHubRecord {
    return {
      ...this.rec,
      session: this.rec.session ? { ...this.rec.session } : null,
    };
  }

  /** Re-attach live sockets after Durable Object hibernation without re-emitting online/agent frames. */
  rebind(
    hostOrSockets: RelaySocket | null | { host?: RelaySocket | null; agent?: RelaySocket | null },
    agent?: RelaySocket | null,
  ): void {
    if (hostOrSockets !== null && typeof hostOrSockets === 'object' && !('send' in hostOrSockets)) {
      this.host = hostOrSockets.host ?? null;
      this.agent = hostOrSockets.agent ?? null;
    } else {
      this.host = hostOrSockets;
      this.agent = agent ?? null;
    }
    this.rec.hostOnline = this.host !== null;
  }

  attachHost(socket: RelaySocket, desktopId: string, account: string, now: number): void {
    const oldHost = this.host;
    if (oldHost && oldHost !== socket) {
      safeClose(oldHost, RELAY_CLOSE.replaced, 'replaced by reconnect');
      if (this.rec.session) {
        this.closeSessionWithError('desktop_offline', undefined, now, false);
      }
    }
    this.host = socket;
    this.rec.desktopId = desktopId;
    this.rec.account = account;
    this.rec.hostOnline = true;
    this.rec.hostLastSeen = now;
    this.rec.lastPing = now;
    if (!oldHost) {
      this.emit({ name: 'desktop_online', desktopId, account, at: now });
    }
  }

  attachAgent(socket: RelaySocket, grant: DesktopAgentGrant, now: number): AttachAgentResult {
    if (!this.host) {
      sendClosed(socket, 'desktop_offline');
      return 'desktop_offline';
    }

    const cur = this.rec.session;
    if (cur) {
      if (cur.sessionId !== grant.sessionId) {
        sendClosed(socket, 'desktop_busy', cur.keyName);
        return 'desktop_busy';
      }
      if (cur.agentDownSince !== null && now >= cur.agentDownSince + DESKTOP_LIMITS.graceMs) {
        this.endSessionNotifyHost('agent_disconnected', now);
      } else {
        const oldAgent = this.agent;
        this.agent = socket;
        cur.agentDownSince = null;
        this.winStart = now;
        this.winBytes = 0;
        if (oldAgent && oldAgent !== socket) {
          safeClose(oldAgent, RELAY_CLOSE.replaced, 'replaced by reconnect');
        }
        if (cur.accepted) {
          safeSend(socket, JSON.stringify({ t: 'ready' } satisfies RelayToDesktopAgent));
        }
        return 'ok';
      }
    }

    this.rec.session = {
      sessionId: grant.sessionId,
      account: grant.account,
      keyName: grant.keyName,
      keyHint: grant.keyHint,
      agentPublicKey: grant.agentPublicKey,
      credential: grant.credential,
      ...(grant.profile !== undefined ? { profile: grant.profile } : {}),
      accepted: false,
      createdAt: now,
      lastFrameAt: now,
      agentDownSince: null,
      bytesToHost: 0,
      bytesToAgent: 0,
    };
    this.agent = socket;
    this.winStart = now;
    this.winBytes = 0;

    const msg: RelayToHost = {
      t: 'agent',
      sessionId: grant.sessionId,
      keyName: grant.keyName,
      keyHint: grant.keyHint,
      agentPublicKey: grant.agentPublicKey,
      credential: grant.credential,
      ...(grant.profile !== undefined ? { profile: grant.profile } : {}),
    };
    safeSend(this.host, JSON.stringify(msg));
    return 'ok';
  }

  onMessage(from: 'host' | 'agent', data: string | Uint8Array, now: number, socket?: RelaySocket): void {
    if (from === 'host') {
      if (!this.host || (socket && socket !== this.host)) return;
      this.rec.hostLastSeen = now;
      if (typeof data === 'string') {
        this.handleHostControl(data, now);
      } else {
        this.handleHostBinary(data, now);
      }
      return;
    }

    if (!this.agent || !this.rec.session || (socket && socket !== this.agent)) return;
    if (typeof data === 'string') {
      this.dropAgent(RELAY_CLOSE.badMessage, 'binary only', 'bad_message', now);
      return;
    }
    if (data.length > DESKTOP_LIMITS.chunkMax) {
      this.dropAgent(RELAY_CLOSE.tooBig, 'too big', 'too_big', now);
      return;
    }
    if (now - this.winStart >= DESKTOP_LIMITS.byteWindowMs) {
      this.winStart = now;
      this.winBytes = 0;
    }
    this.winBytes += data.length;
    if (this.winBytes > DESKTOP_LIMITS.bytesPerWindow) {
      this.dropAgent(RELAY_CLOSE.policy, 'rate limited', 'rate_limited', now);
      return;
    }
    if (!this.rec.session.accepted || !this.host) return;
    this.rec.session.lastFrameAt = now;
    this.rec.session.bytesToHost += data.length;
    safeSend(this.host, data);
  }

  onClose(from: 'host' | 'agent', now: number, socket?: RelaySocket): void {
    if (from === 'host') {
      if (!this.host || (socket && socket !== this.host)) return;
      this.hostOffline(now);
      return;
    }
    if (!this.agent || (socket && socket !== this.agent)) return;
    this.agent = null;
    if (this.rec.session) {
      this.rec.session.agentDownSince = now;
    }
  }

  deadline(): number | null {
    const times: number[] = [];
    if (this.host) {
      times.push(this.rec.lastPing + DESKTOP_LIMITS.heartbeatMs);
      times.push(this.rec.hostLastSeen + DESKTOP_LIMITS.idleMs);
    }
    const s = this.rec.session;
    if (s) {
      if (s.agentDownSince !== null) {
        times.push(s.agentDownSince + DESKTOP_LIMITS.graceMs);
      } else if (!s.accepted) {
        times.push(s.createdAt + DESKTOP_LIMITS.approvalMs);
      } else {
        times.push(s.lastFrameAt + DESKTOP_LIMITS.idleMs);
      }
    }
    return times.length ? Math.min(...times) : null;
  }

  tick(now: number): void {
    if (this.host && now - this.rec.hostLastSeen >= DESKTOP_LIMITS.idleMs) {
      const h = this.host;
      this.hostOffline(now);
      safeClose(h, 1001, 'idle');
      return;
    }

    const s = this.rec.session;
    if (s) {
      if (s.agentDownSince !== null && now >= s.agentDownSince + DESKTOP_LIMITS.graceMs) {
        this.endSessionNotifyHost('agent_disconnected', now);
      } else if (!s.accepted && now >= s.createdAt + DESKTOP_LIMITS.approvalMs) {
        this.closeSessionWithError('desktop_not_approved', undefined, now, true, 'approval_timeout');
      } else if (s.accepted && now - s.lastFrameAt >= DESKTOP_LIMITS.idleMs) {
        this.dropAgent(1001, 'idle', 'idle', now);
      }
    }

    if (this.host && now - this.rec.lastPing >= DESKTOP_LIMITS.heartbeatMs) {
      safeSend(this.host, '{"t":"ping"}');
      this.rec.lastPing = now;
    }
  }

  private handleHostControl(raw: string, now: number): void {
    const m = parseHostToRelay(raw);
    if (!m) return;
    if (m.t === 'pong') return;
    const s = this.rec.session;
    if (!s || s.sessionId !== m.sessionId) return;

    if (m.t === 'accept') {
      if (s.accepted) return;
      s.accepted = true;
      s.lastFrameAt = now;
      safeSend(this.agent, JSON.stringify({ t: 'ready' } satisfies RelayToDesktopAgent));
      this.emit({
        name: 'desktop_session_opened',
        desktopId: this.rec.desktopId!,
        sessionId: s.sessionId,
        account: s.account,
        at: now,
      });
      return;
    }
    if (m.t === 'refuse') {
      this.closeSessionWithError(m.error, m.detail, now, false);
      return;
    }
    this.closeSessionWithError(m.error, undefined, now, false);
  }

  private handleHostBinary(data: Uint8Array, now: number): void {
    if (data.length > DESKTOP_LIMITS.chunkMax) {
      const h = this.host;
      this.hostOffline(now);
      safeClose(h, RELAY_CLOSE.tooBig, 'too big');
      return;
    }
    const s = this.rec.session;
    if (!s || !s.accepted || !this.agent) return;
    s.lastFrameAt = now;
    s.bytesToAgent += data.length;
    safeSend(this.agent, data);
  }

  private hostOffline(now: number): void {
    this.host = null;
    this.rec.hostOnline = false;
    if (this.rec.session) {
      this.closeSessionWithError('desktop_offline', undefined, now, false);
    }
    if (this.rec.desktopId && this.rec.account) {
      this.emit({
        name: 'desktop_offline',
        desktopId: this.rec.desktopId,
        account: this.rec.account,
        at: now,
      });
    }
  }

  private dropAgent(code: number, reason: string, hostReason: string, now: number): void {
    const a = this.agent;
    this.agent = null;
    safeClose(a, code, reason);
    this.endSessionNotifyHost(hostReason, now);
  }

  private endSessionNotifyHost(reason: string, now: number): void {
    const s = this.rec.session;
    if (!s) return;
    this.rec.session = null;
    this.agent = null;
    safeSend(this.host, JSON.stringify({ t: 'agent_gone', sessionId: s.sessionId, reason } satisfies RelayToHost));
    this.emitClosed(s, now, null);
  }

  private closeSessionWithError(
    error: DesktopError,
    detail: string | undefined,
    now: number,
    notifyHost: boolean,
    hostReason?: string,
  ): void {
    const s = this.rec.session;
    if (!s) return;
    const a = this.agent;
    this.rec.session = null;
    this.agent = null;
    sendClosed(a, error, detail);
    if (notifyHost && hostReason) {
      safeSend(this.host, JSON.stringify({ t: 'agent_gone', sessionId: s.sessionId, reason: hostReason } satisfies RelayToHost));
    }
    this.emitClosed(s, now, error);
  }

  private emitClosed(s: DesktopSessionRecord, now: number, error: DesktopError | null): void {
    this.emit({
      name: 'desktop_session_closed',
      desktopId: this.rec.desktopId!,
      sessionId: s.sessionId,
      account: s.account,
      at: now,
      durationMs: now - s.createdAt,
      bytesToHost: s.bytesToHost,
      bytesToAgent: s.bytesToAgent,
      error,
    });
  }

  private emit(ev: RelayEvent): void {
    if (!this.onEvent) return;
    try {
      void Promise.resolve(this.onEvent(ev)).catch(() => {});
    } catch {
      // a failing hook never breaks forwarding
    }
  }
}
