// Cross-agent live Inbox poller. Rust (`inbox_poll`) fetches the sealed alerts with the
// desktop token and unseals them with the device private key, so neither reaches the
// webview; this module re-checks viewer URL origins, tracks the waiting count and
// notifies on newly seen sessions.
import type { SessionMode } from '@velmlabs/unstuck-protocol';

export const DEFAULT_VIEW_ORIGIN = 'https://view.unstuck.sh';
export const DEFAULT_POLL_INTERVAL_MS = 5_000;

export interface InboxItem {
  sessionId: string;
  kind: string;
  agentName: string;
  keyName: string;
  createdAt: number;
  expiresAt: number;
  site: string;
  reason: string;
  mode: SessionMode;
  question?: string;
  /** Opens the takeover: it ends with the link's secret, so it is never stored or logged. */
  viewerUrl: string;
}

export interface InboxState {
  items: InboxItem[];
  waitingCount: number;
  loading: boolean;
  error: string | null;
  rejectedCount: number;
}

/** Result of the Rust `inbox_poll` command (alerts already unsealed). */
export interface InboxPollResult {
  status: number;
  error?: string;
  items: InboxItem[];
  rejectedCount: number;
}

export type InboxFetch = () => Promise<InboxPollResult>;

export function createTauriInboxFetch(
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>,
): InboxFetch {
  return () => invoke<InboxPollResult>('inbox_poll');
}

export interface InboxPollerOptions {
  fetchInbox: InboxFetch;
  viewOrigin?: string;
  pollIntervalMs?: number;
  onNewAlert?: (item: InboxItem) => void | Promise<void>;
  onUnauthorized?: () => void;
}

export interface InboxPoller {
  getState(): InboxState;
  subscribe(listener: (state: InboxState) => void): () => void;
  pollOnce(): Promise<InboxItem[]>;
  start(): void;
  stop(): void;
}

/**
 * Validates that a viewer URL is HTTPS and matches the allowed viewer origin
 * (`https://view.unstuck.sh` by default), with no userinfo or unexpected port.
 * Fails closed (returns null) for any untrusted origin, scheme, or malformed URL.
 */
export function validateViewerUrl(rawUrl: string, allowedOrigin = DEFAULT_VIEW_ORIGIN): string | null {
  let expected: URL;
  let parsed: URL;
  try {
    expected = new URL(allowedOrigin);
    parsed = new URL(rawUrl);
  } catch {
    return null;
  }
  if (expected.protocol !== 'https:' || parsed.protocol !== 'https:') return null;
  if (parsed.origin !== expected.origin) return null;
  if (parsed.username || parsed.password) return null;
  return parsed.toString();
}

export function createInboxPoller(opts: InboxPollerOptions): InboxPoller {
  const viewOrigin = opts.viewOrigin ?? DEFAULT_VIEW_ORIGIN;
  const pollIntervalMs = opts.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;

  let state: InboxState = {
    items: [],
    waitingCount: 0,
    loading: false,
    error: null,
    rejectedCount: 0,
  };

  const listeners = new Set<(next: InboxState) => void>();
  const seenSessionIds = new Set<string>();
  let timer: ReturnType<typeof setInterval> | null = null;
  let stopped = false;
  let seq = 0;

  function isStale(mySeq: number): boolean {
    return stopped || mySeq !== seq;
  }

  function emit(patch: Partial<InboxState>) {
    state = { ...state, ...patch };
    for (const listener of listeners) {
      listener(state);
    }
  }

  async function pollOnce(): Promise<InboxItem[]> {
    if (stopped) return state.items;
    const mySeq = ++seq;
    emit({ loading: true });
    try {
      const res = await opts.fetchInbox();
      if (isStale(mySeq)) return state.items;
      if (res.status === 401) {
        opts.onUnauthorized?.();
        emit({ loading: false, error: 'Inbox unauthorized (401)' });
        return state.items;
      }
      if (res.status < 200 || res.status >= 300) {
        emit({ loading: false, error: res.error ?? `Inbox request failed (${res.status})` });
        return state.items;
      }

      const items: InboxItem[] = [];
      let rejectedCount = res.rejectedCount;
      for (const item of res.items) {
        const safeUrl = validateViewerUrl(item.viewerUrl, viewOrigin);
        if (!safeUrl) {
          rejectedCount += 1;
          continue;
        }
        items.push({ ...item, viewerUrl: safeUrl });
      }

      emit({
        items,
        waitingCount: items.length,
        loading: false,
        error: null,
        rejectedCount,
      });

      for (const item of items) {
        if (!seenSessionIds.has(item.sessionId)) {
          seenSessionIds.add(item.sessionId);
          void opts.onNewAlert?.(item);
        }
      }

      return items;
    } catch (err) {
      if (isStale(mySeq)) return state.items;
      const msg = err instanceof Error && err.message ? err.message : typeof err === 'string' && err ? err : 'Failed to poll inbox';
      emit({ loading: false, error: msg });
      return state.items;
    }
  }

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    pollOnce,
    start() {
      if (timer !== null) return;
      stopped = false;
      void pollOnce();
      timer = setInterval(() => {
        void pollOnce();
      }, pollIntervalMs);
    },
    stop() {
      stopped = true;
      seq += 1;
      if (timer !== null) {
        clearInterval(timer);
        timer = null;
      }
    },
  };
}
