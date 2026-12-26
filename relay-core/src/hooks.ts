import type { DesktopError, DesktopPurpose, SessionMode } from '@velmlabs/unstuck-protocol';

/** Decides whether an agent may register a session, and on whose account (relay spec §5.5). */
export type Authorize = (
  agentKey: string | null,
  ctx: { sessionId: string; ip: string },
) => Promise<{ ok: true; account: string } | { ok: false; status: 401 | 402 | 403 | 429; error: string }>;

/** Verified agent grant passed to DesktopHub.attachAgent after DesktopAuthorizer.agent succeeds. */
export interface DesktopAgentGrant {
  sessionId: string;
  account: string;
  keyName: string;
  keyHint: string;
  /** Stable, non-secret identity of the agent's key (e.g. a key ID or a short hash), sent to the desktop for "always allow". */
  keyId: string;
  agentPublicKey: string;
  credential: string;
  profile?: string;
  /** The agent says it holds a device key: needs a version 2 desktop, and the session opens when the desktop admits it. */
  keyed?: boolean;
  /** Default 'browser'. */
  purpose?: DesktopPurpose;
}

/** Authorizes Desktop host and agent WebSocket upgrades. */
export interface DesktopAuthorizer {
  host(token: string): Promise<{ ok: true; desktopId: string; account: string } | { ok: false; status: 401 | 403 }>;
  agent(
    secret: string,
    desktopId: string,
  ): Promise<({ ok: true } & DesktopAgentGrant) | { ok: false; status: 401 | 403 | 402; error: string }>;
}

export type RelayEvent =
  | { name: 'session_opened'; sessionId: string; account: string; at: number }
  | { name: 'viewer_connected'; sessionId: string; account: string; at: number }
  /** Billable: at most once per session. Control: a human first received a screen frame; approval and question: a viewer was confirmed. */
  | { name: 'takeover_opened'; sessionId: string; account: string; at: number; mode: SessionMode }
  | { name: 'agent_event'; sessionId: string; account: string; event: string; at: number }
  | {
      name: 'session_closed';
      sessionId: string;
      account: string;
      at: number;
      durationMs: number;
      bytesToViewers: number;
      bytesToAgent: number;
      viewers: number;
      mode: SessionMode;
    }
  | { name: 'desktop_online' | 'desktop_offline'; desktopId: string; account: string; at: number }
  /** Unkeyed: the desktop accepted. Keyed: the desktop admitted the agent (key confirmed and approved). At most once per session. */
  | {
      name: 'desktop_session_opened';
      desktopId: string;
      sessionId: string;
      account: string;
      at: number;
      purpose: DesktopPurpose;
      keyed: boolean;
    }
  /**
   * Bytes forwarded (both directions) since the previous desktop_usage event of the same session: emitted every
   * DESKTOP_USAGE_STEP_BYTES (64 MiB) and once just before desktop_session_closed. Sum these for metering; the totals
   * in desktop_session_closed cover the same bytes, so never add both.
   * A keyed session that is refused or never admitted can emit this and desktop_session_closed with bytes above 0
   * without a desktop_session_opened.
   */
  | { name: 'desktop_usage'; desktopId: string; sessionId: string; account: string; at: number; bytes: number }
  | {
      name: 'desktop_session_closed';
      desktopId: string;
      sessionId: string;
      account: string;
      at: number;
      durationMs: number;
      /** Session totals (already reported through desktop_usage deltas: don't add them to the deltas). */
      bytesToHost: number;
      bytesToAgent: number;
      error: DesktopError | null;
    };

export type OnEvent = (e: RelayEvent) => void | Promise<void>;
