// Cross-agent live Inbox poller: fetches sealed alerts from Cloud, unseals them
// locally with the desktop's P-256 private key, validates viewer URL origins,
// tracks waiting count, and notifies on newly seen sessions.
import { openAlert, parseAlertFragment, type SessionMode } from '@velmlabs/unstuck-protocol';
import { CLOUD_ORIGIN } from './auth';

export const DEFAULT_VIEW_ORIGIN = 'https://view.unstuck.sh';
export const DEFAULT_POLL_INTERVAL_MS = 5_000;

export interface RawInboxAlert {
  sessionId: string;
  kind?: string;
  agentName?: string;
  keyName?: string;
  deviceId?: string;
  createdAt: number;
  expiresAt: number;
  status?: string;
  blob: string;
  viewerUrl: string;
}

export interface RawInboxResponse {
  account?: string;
  alerts?: RawInboxAlert[];
}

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
  viewerUrl: string;
}

export interface InboxState {
  items: InboxItem[];
  waitingCount: number;
  loading: boolean;
  error: string | null;
  rejectedCount: number;
}

export interface InboxPollerOptions {
  desktopToken: string;
  privateKeyJwk: JsonWebKey;
  deviceId?: string;
  grant?: string;
  cloudOrigin?: string;
  viewOrigin?: string;
  pollIntervalMs?: number;
  fetchFn?: typeof fetch;
  onNewAlert?: (item: InboxItem) => void | Promise<void>;
  onUnauthorized?: () => void;
}

export interface InboxPoller {
  getState(): InboxState;
  subscribe(listener: (state: InboxState) => void): () => void;
  pollOnce(): Promise<InboxItem[]>;
  start(): void;
  stop(): void;
  verifyAlertSender(sessionId: string): Promise<{ keyName: string } | null>;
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

export async function importDevicePrivateKey(jwk: JsonWebKey): Promise<CryptoKey> {
  return crypto.subtle.importKey('jwk', jwk, { name: 'ECDH', namedCurve: 'P-256' }, false, ['deriveBits']);
}

function resolveDeviceId(raw: RawInboxAlert, validatedUrl: string, configuredDeviceId?: string): string {
  return configuredDeviceId ?? parseAlertFragment(new URL(validatedUrl).hash)?.deviceId ?? raw.deviceId ?? '';
}

export function createInboxPoller(opts: InboxPollerOptions): InboxPoller {
  const cloudOrigin = (opts.cloudOrigin ?? CLOUD_ORIGIN).replace(/\/$/, '');
  const viewOrigin = opts.viewOrigin ?? DEFAULT_VIEW_ORIGIN;
  const pollIntervalMs = opts.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
  const fetchFn = opts.fetchFn ?? fetch;

  let state: InboxState = {
    items: [],
    waitingCount: 0,
    loading: false,
    error: null,
    rejectedCount: 0,
  };

  const listeners = new Set<(next: InboxState) => void>();
  const seenSessionIds = new Set<string>();
  let keyPromise: Promise<CryptoKey> | null = null;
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

  function getPrivateKey(): Promise<CryptoKey> {
    if (!keyPromise) {
      keyPromise = importDevicePrivateKey(opts.privateKeyJwk);
    }
    return keyPromise;
  }

  async function pollOnce(): Promise<InboxItem[]> {
    if (stopped) return state.items;
    const mySeq = ++seq;
    emit({ loading: true });
    try {
      const headers = new Headers({ authorization: `Bearer ${opts.desktopToken}` });
      if (opts.grant) {
        headers.set('x-unstuck-grant', opts.grant);
      }

      const res = await fetchFn(`${cloudOrigin}/api/v1/devices/self/inbox`, { headers });
      if (isStale(mySeq)) return state.items;
      if (res.status === 401) {
        opts.onUnauthorized?.();
        emit({ loading: false, error: 'Inbox unauthorized (401)' });
        return state.items;
      }
      const body = (await res.json().catch(() => null)) as (RawInboxResponse & { error?: string }) | null;
      if (isStale(mySeq)) return state.items;
      if (!res.ok) {
        emit({ loading: false, error: body?.error ?? `Inbox request failed (${res.status})` });
        return state.items;
      }

      const rawAlerts = Array.isArray(body?.alerts) ? body.alerts : [];
      if (rawAlerts.length === 0) {
        emit({ items: [], waitingCount: 0, loading: false, error: null, rejectedCount: 0 });
        return [];
      }

      const privateKey = await getPrivateKey();
      const unsealed: InboxItem[] = [];
      let rejectedCount = 0;

      for (const raw of rawAlerts) {
        const safeUrl = validateViewerUrl(raw.viewerUrl, viewOrigin);
        if (!safeUrl) {
          rejectedCount += 1;
          continue;
        }
        const deviceId = resolveDeviceId(raw, safeUrl, opts.deviceId);
        const payload = await openAlert(privateKey, deviceId, raw.sessionId, raw.blob);
        if (!payload) {
          rejectedCount += 1;
          continue;
        }
        const mode: SessionMode = payload.mode ?? 'control';
        const agentName = raw.agentName ?? raw.keyName ?? 'Agent';
        unsealed.push({
          sessionId: raw.sessionId,
          kind: raw.kind ?? mode,
          agentName,
          keyName: raw.keyName ?? agentName,
          createdAt: raw.createdAt,
          expiresAt: payload.expiresAt,
          site: payload.site,
          reason: payload.reason,
          mode,
          question: payload.question,
          viewerUrl: safeUrl,
        });
      }

      if (isStale(mySeq)) return state.items;

      emit({
        items: unsealed,
        waitingCount: unsealed.length,
        loading: false,
        error: null,
        rejectedCount,
      });

      for (const item of unsealed) {
        if (!seenSessionIds.has(item.sessionId)) {
          seenSessionIds.add(item.sessionId);
          void opts.onNewAlert?.(item);
        }
      }

      return unsealed;
    } catch (err) {
      if (isStale(mySeq)) return state.items;
      const msg = err instanceof Error && err.message ? err.message : 'Failed to poll inbox';
      emit({ loading: false, error: msg });
      return state.items;
    }
  }

  async function verifyAlertSender(sessionId: string): Promise<{ keyName: string } | null> {
    try {
      const res = await fetchFn(`${cloudOrigin}/api/v1/devices/self/alerts/${encodeURIComponent(sessionId)}`, {
        headers: { authorization: `Bearer ${opts.desktopToken}` },
      });
      if (!res.ok) return null;
      const body = (await res.json().catch(() => null)) as { keyName?: unknown } | null;
      return typeof body?.keyName === 'string' ? { keyName: body.keyName } : null;
    } catch {
      return null;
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
    verifyAlertSender,
  };
}
