import {
  DESKTOP_LIMITS,
  RELAY_CLOSE,
  parseHostToRelay,
  tagFrame,
  untagFrame,
  type DesktopError,
  type DesktopProtocolVersion,
  type DesktopPurpose,
  type RelayToDesktopAgent,
  type RelayToHost,
} from '@velmlabs/unstuck-protocol';
import { refusalReason } from './close-reason';
import type { DesktopAgentGrant, OnEvent, RelayEvent } from './hooks';
import type { RelaySocket } from './session';

/** A `desktop_usage` event is emitted each time a session forwards this many bytes (both directions), and once at close. */
export const DESKTOP_USAGE_STEP_BYTES = 64 * 1024 * 1024;

/** Bytes that tagFrame puts before the chunk. */
const TAG_BYTES = 4;
const MAX_CHANNEL = 0xffffffff;

/** The relay→host `agent` message. */
type AgentToHostMessage = Extract<RelayToHost, { t: 'agent' }>;

/** Per-session state persisted across Durable Object hibernation. Never holds ciphertext, payloads, or bearer credentials. */
export interface DesktopSessionRecord {
  sessionId: string;
  account: string;
  keyName: string;
  /** Tags the session's frames on a version 2 host socket. */
  channel: number;
  keyed: boolean;
  purpose: DesktopPurpose;
  /** The host took the session: frames flow. */
  accepted: boolean;
  acceptedAt: number | null;
  /** The session is open: an unkeyed one from accept, a keyed one from the host's `admitted`. */
  admitted: boolean;
  createdAt: number;
  lastFrameAt: number;
  agentDownSince: number | null;
  bytesToHost: number;
  bytesToAgent: number;
  /** Forwarded bytes (both directions) not yet reported in a `desktop_usage` event. */
  bytesUnreported: number;
  /** Byte-rate window (DESKTOP_LIMITS.byteWindowMs), one budget per direction. Persisted so hibernation can't reset it. */
  winStart: number;
  winToHost: number;
  winToAgent: number;
}

/** Everything a DesktopHub must remember across hibernation. */
export interface DesktopHubRecord {
  desktopId: string | null;
  account: string | null;
  hostOnline: boolean;
  hostProtocol: DesktopProtocolVersion;
  /** Channel number of the next session. */
  nextChannel: number;
  hostLastSeen: number;
  lastPing: number;
  session: DesktopSessionRecord | null;
}

export interface DesktopHubOptions {
  record?: DesktopHubRecord;
  onEvent?: OnEvent;
}

export type AttachAgentResult = 'ok' | 'desktop_offline' | 'desktop_busy' | 'desktop_too_old';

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
    hostProtocol: 1,
    nextChannel: 1,
    hostLastSeen: 0,
    lastPing: 0,
    session: null,
  };
  private host: RelaySocket | null = null;
  private agent: RelaySocket | null = null;
  private readonly onEvent?: OnEvent;

  constructor(onEventOrOpts?: OnEvent | DesktopHubOptions) {
    if (typeof onEventOrOpts === 'function') {
      this.onEvent = onEventOrOpts;
    } else if (onEventOrOpts) {
      this.onEvent = onEventOrOpts.onEvent;
      if (onEventOrOpts.record) {
        const s = onEventOrOpts.record.session;
        this.rec = {
          ...onEventOrOpts.record,
          // Records written by older versions lack the protocol 2, window and usage fields.
          hostProtocol: onEventOrOpts.record.hostProtocol ?? 1,
          nextChannel: onEventOrOpts.record.nextChannel ?? 2, // 1 goes to the session such a record may hold
          session: s
            ? {
                ...s,
                channel: s.channel ?? 1,
                keyed: s.keyed ?? false,
                purpose: s.purpose ?? 'browser',
                acceptedAt: s.acceptedAt ?? (s.accepted ? s.createdAt : null),
                admitted: s.admitted ?? s.accepted,
                bytesUnreported: s.bytesUnreported ?? 0,
                winStart: s.winStart ?? 0,
                winToHost: s.winToHost ?? 0,
                winToAgent: s.winToAgent ?? 0,
              }
            : null,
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

  attachHost(socket: RelaySocket, desktopId: string, account: string, now: number, protocol: DesktopProtocolVersion = 1): void {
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
    this.rec.hostProtocol = protocol;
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
    const v2 = this.rec.hostProtocol === 2;
    const keyed = grant.keyed ?? false;
    const purpose = grant.purpose ?? 'browser';
    // Before the busy check: trying again later would not help.
    if (keyed && !v2) {
      sendClosed(socket, 'desktop_too_old');
      return 'desktop_too_old';
    }

    const cur = this.rec.session;
    if (cur) {
      if (cur.agentDownSince !== null && now >= cur.agentDownSince + DESKTOP_LIMITS.graceMs) {
        this.endSessionNotifyHost('agent_disconnected', now);
      } else if (cur.sessionId !== grant.sessionId) {
        // The other key's name stays in host-side views only.
        sendClosed(socket, 'desktop_busy');
        return 'desktop_busy';
      } else {
        const oldAgent = this.agent;
        this.agent = socket;
        cur.agentDownSince = null;
        if (oldAgent && oldAgent !== socket) {
          safeClose(oldAgent, RELAY_CLOSE.replaced, 'replaced by reconnect');
        }
        if (cur.accepted) {
          safeSend(socket, JSON.stringify({ t: 'ready' } satisfies RelayToDesktopAgent));
        }
        return 'ok';
      }
    }

    const channel = this.rec.nextChannel;
    this.rec.nextChannel = channel === MAX_CHANNEL ? 1 : channel + 1;
    this.rec.session = {
      sessionId: grant.sessionId,
      account: grant.account,
      keyName: grant.keyName,
      channel,
      keyed,
      purpose,
      accepted: false,
      acceptedAt: null,
      admitted: false,
      createdAt: now,
      lastFrameAt: now,
      agentDownSince: null,
      bytesToHost: 0,
      bytesToAgent: 0,
      bytesUnreported: 0,
      winStart: now,
      winToHost: 0,
      winToAgent: 0,
    };
    this.agent = socket;

    const msg: AgentToHostMessage = {
      t: 'agent',
      sessionId: grant.sessionId,
      keyName: grant.keyName,
      keyHint: grant.keyHint,
      keyId: grant.keyId,
      agentPublicKey: grant.agentPublicKey,
      credential: grant.credential,
      ...(grant.profile !== undefined ? { profile: grant.profile } : {}),
      // A version 1 desktop refuses messages with keys it does not know.
      ...(v2 ? { keyed, purpose, channel } : {}),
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
    const s = this.rec.session;
    if (!this.withinRate(s, 'winToHost', data.length, now)) return;
    if (!s.accepted || !this.host) return;
    s.lastFrameAt = now;
    s.bytesToHost += data.length;
    this.countUsage(s, data.length, now);
    safeSend(this.host, this.rec.hostProtocol === 2 ? tagFrame(s.channel, data) : data);
  }

  /**
   * Kill switch (Cloud remove / suspend / key revoke). 'agent' ends the current session: the agent gets
   * `{t:'closed', error}` and the host `{t:'agent_gone', reason: error}`. 'all' also closes the host socket with
   * 4403 (the app treats it as revoked access) and reports the desktop offline.
   */
  close(target: 'all' | 'agent', error: DesktopError, now: number = Date.now()): void {
    this.closeSessionWithError(error, undefined, now, true, error);
    if (target === 'all' && this.host) {
      const h = this.host;
      this.hostOffline(now);
      safeClose(h, RELAY_CLOSE.refused(403), refusalReason(error));
    }
  }

  /** Counts `n` bytes into one direction's window; over budget ends the session (policy) and returns false. */
  private withinRate(s: DesktopSessionRecord, dir: 'winToHost' | 'winToAgent', n: number, now: number): boolean {
    if (now - s.winStart >= DESKTOP_LIMITS.byteWindowMs) {
      s.winStart = now;
      s.winToHost = 0;
      s.winToAgent = 0;
    }
    s[dir] += n;
    if (s[dir] <= DESKTOP_LIMITS.bytesPerWindow) return true;
    this.dropAgent(RELAY_CLOSE.policy, 'rate limited', 'rate_limited', now);
    return false;
  }

  private countUsage(s: DesktopSessionRecord, n: number, now: number): void {
    s.bytesUnreported += n;
    if (s.bytesUnreported >= DESKTOP_USAGE_STEP_BYTES) this.flushUsage(s, now);
  }

  private flushUsage(s: DesktopSessionRecord, now: number): void {
    if (s.bytesUnreported === 0) return;
    const bytes = s.bytesUnreported;
    s.bytesUnreported = 0;
    this.emit({ name: 'desktop_usage', desktopId: this.rec.desktopId!, sessionId: s.sessionId, account: s.account, at: now, bytes });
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
      } else if (!s.admitted) {
        times.push(s.acceptedAt! + DESKTOP_LIMITS.admitMs);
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
      } else if (
        (!s.accepted && now >= s.createdAt + DESKTOP_LIMITS.approvalMs) ||
        (s.accepted && !s.admitted && now >= s.acceptedAt! + DESKTOP_LIMITS.admitMs)
      ) {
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
      s.acceptedAt = now;
      s.lastFrameAt = now;
      safeSend(this.agent, JSON.stringify({ t: 'ready' } satisfies RelayToDesktopAgent));
      if (!s.keyed) this.openSession(s, now);
      return;
    }
    if (m.t === 'admitted') {
      if (!s.accepted || s.admitted) return;
      s.lastFrameAt = now;
      this.openSession(s, now);
      return;
    }
    if (m.t === 'refuse') {
      this.closeSessionWithError(m.error, m.detail, now, false);
      return;
    }
    this.closeSessionWithError(m.error, undefined, now, false);
  }

  private openSession(s: DesktopSessionRecord, now: number): void {
    s.admitted = true;
    this.emit({
      name: 'desktop_session_opened',
      desktopId: this.rec.desktopId!,
      sessionId: s.sessionId,
      account: s.account,
      at: now,
      purpose: s.purpose,
      keyed: s.keyed,
    });
  }

  private handleHostBinary(frame: Uint8Array, now: number): void {
    const v2 = this.rec.hostProtocol === 2;
    if (frame.length > DESKTOP_LIMITS.chunkMax + (v2 ? TAG_BYTES : 0)) {
      const h = this.host;
      this.hostOffline(now);
      safeClose(h, RELAY_CLOSE.tooBig, 'too big');
      return;
    }
    const s = this.rec.session;
    if (!s || !s.accepted || !this.agent) return;
    let data = frame;
    if (v2) {
      const tagged = untagFrame(frame);
      if (!tagged || tagged.channel !== s.channel) return;
      data = tagged.chunk;
    }
    if (!this.withinRate(s, 'winToAgent', data.length, now)) return;
    s.lastFrameAt = now;
    s.bytesToAgent += data.length;
    this.countUsage(s, data.length, now);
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
    this.flushUsage(s, now);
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
