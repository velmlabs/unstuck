import type { DesktopError, SessionMode } from '@velmlabs/unstuck-protocol';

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
  agentPublicKey: string;
  credential: string;
  profile?: string;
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
  | { name: 'desktop_session_opened'; desktopId: string; sessionId: string; account: string; at: number }
  | {
      name: 'desktop_session_closed';
      desktopId: string;
      sessionId: string;
      account: string;
      at: number;
      durationMs: number;
      bytesToHost: number;
      bytesToAgent: number;
      error: DesktopError | null;
    };

export type OnEvent = (e: RelayEvent) => void | Promise<void>;
