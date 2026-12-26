// Runtime-agnostic agent side of Unstuck Desktop: desktop discovery/selection, P-256 ECDH handshake (completed by the
// desktop's hello frame, the first binary frame on the socket),
// relay agent WebSocket connection, encrypted CDP framing, and human_check event delivery.
import {
  DESKTOP_ERRORS,
  DESKTOP_LIMITS,
  DESKTOP_SECRET_PREFIX,
  DESKTOP_SUBPROTOCOL,
  createDesktopEphemeralKey,
  parseDesktopPlaintext,
  parseRelayToDesktopAgent,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type HumanCheck,
} from '@velmlabs/unstuck-protocol';

const enc = new TextEncoder();
const dec = new TextDecoder();
const DESKTOP_ERROR_SET: ReadonlySet<string> = new Set(DESKTOP_ERRORS);

export interface DesktopInfo {
  id: string;
  name: string;
  online: boolean;
}

export interface DesktopRef {
  id: string;
  name: string;
}

export interface DesktopHumanCheckEvent {
  check: HumanCheck;
  viewerUrl?: string;
}

export interface DesktopBridgeOptions {
  /** Base HTTP/HTTPS URL of the Cloud API or self-hosted relay (without trailing slash). */
  apiBase: string;
  /** Path prefix for desktop endpoints: '/api/v1/desktops' (Cloud) or '/v1/desktops' (self-hosted). */
  apiPathPrefix: string;
  /** Bearer token: API key for Cloud, agent key for self-hosted relay. */
  token: string;
  /** Optional desktop name or ID (case-insensitive). */
  desktop?: string;
  /** Optional desktop Chrome profile name forwarded in POST .../connect. */
  profile?: string;
  /** Optional fetch implementation (defaults to globalThis.fetch). */
  fetch?: typeof fetch;
  /** Optional WebSocket implementation (defaults to globalThis.WebSocket). */
  WebSocketImpl?: typeof WebSocket;
  /** Timeout waiting for relay `ready` (including desktop approval). */
  connectTimeoutMs?: number;
}

export interface DesktopBridge {
  readonly desktop: DesktopRef;
  sendCdp(message: string): void;
  onCdpMessage(handler: (message: string) => void): () => void;
  onHumanCheck(handler: (event: DesktopHumanCheckEvent) => void): () => void;
  onClose(handler: (error?: DesktopError, detail?: string) => void): () => void;
  close(): Promise<void>;
}

export function isDesktopError(value: unknown): value is DesktopError {
  return typeof value === 'string' && DESKTOP_ERROR_SET.has(value);
}

const DESKTOP_ERROR_LABELS: Record<DesktopError, string> = {
  desktop_busy: 'desktop is busy',
  desktop_offline: 'desktop is offline',
  desktop_denied: 'desktop denied the connection',
  desktop_not_approved: 'desktop connection was not approved',
  desktop_stopped: 'desktop stopped the session',
  desktop_required: "multiple desktops are online; specify { desktop: '<name>' }",
  relay_quota_exceeded: 'relay quota exceeded',
  chrome_missing: 'Chrome not found on desktop',
  device_key_not_accepted: 'this desktop could not confirm the key',
  desktop_too_old: 'this desktop (or relay) is too old for device keys',
};

export function formatDesktopError(code: DesktopError, detail?: string): string {
  if (!detail) return DESKTOP_ERROR_LABELS[code];
  if (code === 'desktop_busy') return `desktop is busy (in use by ${detail})`;
  if (code === 'desktop_required') return `multiple desktops are online (${detail}); specify { desktop: '<name>' }`;
  return `${DESKTOP_ERROR_LABELS[code]} (${detail})`;
}

export class DesktopBridgeError extends Error {
  constructor(
    readonly code: DesktopError,
    message: string,
    readonly detail?: string,
  ) {
    super(message);
    this.name = 'DesktopBridgeError';
  }
}

/**
 * Selects a target desktop according to the desktop choice rules:
 * - named: case-insensitive name or id match (must be online, else desktop_offline)
 * - unnamed: the single online desktop; 0 online -> desktop_offline; >1 online -> desktop_required listing names
 */
export function selectDesktop(desktops: DesktopInfo[], nameOrId?: string): DesktopInfo {
  const trimmed = nameOrId?.trim();
  if (trimmed) {
    const want = trimmed.toLowerCase();
    const match = desktops.find((d) => d.id.toLowerCase() === want || d.name.toLowerCase() === want);
    if (!match) {
      throw new DesktopBridgeError('desktop_offline', `desktop "${trimmed}" not found`, trimmed);
    }
    if (!match.online) {
      throw new DesktopBridgeError('desktop_offline', `desktop "${match.name}" is offline`, match.name);
    }
    return match;
  }

  const online = desktops.filter((d) => d.online);
  if (online.length === 0) {
    throw new DesktopBridgeError('desktop_offline', 'no online desktop found');
  }
  if (online.length > 1) {
    const names = online.map((d) => d.name).join(', ');
    throw new DesktopBridgeError('desktop_required', formatDesktopError('desktop_required', names), names);
  }
  return online[0]!;
}

async function readErrorBody(res: Response): Promise<{ error?: string; detail?: string; message?: string }> {
  try {
    const json = (await res.json()) as Record<string, unknown>;
    return {
      error: typeof json?.error === 'string' ? json.error : undefined,
      detail: typeof json?.detail === 'string' ? json.detail : undefined,
      message: typeof json?.message === 'string' ? json.message : undefined,
    };
  } catch {
    return {};
  }
}

async function throwHttpError(res: Response, action: string): Promise<never> {
  const body = await readErrorBody(res);
  if (isDesktopError(body.error)) {
    throw new DesktopBridgeError(body.error, formatDesktopError(body.error, body.detail), body.detail);
  }
  const reason = body.message ?? body.error ?? res.statusText;
  throw new Error(`${action} failed (${res.status}): ${reason}`);
}

interface ConnectResponse {
  relayUrl: string;
  sessionId: string;
  secret: string;
  desktopPublicKey: string;
}

async function toBytes(data: unknown): Promise<Uint8Array | null> {
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  if (data instanceof Blob) return new Uint8Array(await data.arrayBuffer());
  return null;
}

/**
 * Discovers the desktop, performs the P-256 ephemeral handshake via POST .../connect,
 * opens the relay agent WebSocket, waits for `ready`, and returns an encrypted CDP bridge.
 */
export async function connectDesktopBridge(opts: DesktopBridgeOptions): Promise<DesktopBridge> {
  const fetchFn = opts.fetch ?? globalThis.fetch;
  const WS = opts.WebSocketImpl ?? globalThis.WebSocket;
  const base = opts.apiBase.replace(/\/+$/, '');
  const prefix = opts.apiPathPrefix.replace(/\/+$/, '');
  const headers: Record<string, string> = { authorization: `Bearer ${opts.token}` };

  // 1. List paired desktops and select one.
  const listRes = await fetchFn(`${base}${prefix}`, { method: 'GET', headers });
  if (!listRes.ok) await throwHttpError(listRes, 'list desktops');
  const rawList = (await listRes.json()) as DesktopInfo[] | { desktops?: DesktopInfo[] };
  const desktops = Array.isArray(rawList) ? rawList : Array.isArray(rawList?.desktops) ? rawList.desktops : [];
  const chosen = selectDesktop(desktops, opts.desktop);

  // 2. Generate ephemeral P-256 keypair first, then POST .../connect with { agentPublicKey, profile? }.
  const ephemeral = await createDesktopEphemeralKey();
  const connectBody: { agentPublicKey: string; profile?: string } = {
    agentPublicKey: ephemeral.publicKey,
    ...(opts.profile !== undefined ? { profile: opts.profile } : {}),
  };
  const connectRes = await fetchFn(`${base}${prefix}/${encodeURIComponent(chosen.id)}/connect`, {
    method: 'POST',
    headers: { ...headers, 'content-type': 'application/json' },
    body: JSON.stringify(connectBody),
  });
  if (!connectRes.ok) await throwHttpError(connectRes, 'connect desktop');
  const grant = (await connectRes.json()) as ConnectResponse;

  // 4. Open agent WebSocket to <relayUrl>/v1/desktop/<desktopId>/agent with subprotocols.
  const wsUrl = `${grant.relayUrl.replace(/\/+$/, '')}/v1/desktop/${encodeURIComponent(chosen.id)}/agent`;
  const ws = new WS(wsUrl, [DESKTOP_SUBPROTOCOL, DESKTOP_SECRET_PREFIX + grant.secret]);
  ws.binaryType = 'arraybuffer';

  const cdpListeners = new Set<(message: string) => void>();
  const humanCheckListeners = new Set<(event: DesktopHumanCheckEvent) => void>();
  const closeListeners = new Set<(error?: DesktopError, detail?: string) => void>();

  // 3. The channel is derived from the desktop's hello frame (its fresh ephemeral key), the first binary frame.
  let channel: DesktopChannel | null = null;
  let isReady = false;
  let closed = false;
  let sendQueue: Promise<void> = Promise.resolve();
  let recvQueue: Promise<void> = Promise.resolve();

  const notifyClosed = (error?: DesktopError, detail?: string) => {
    if (closed) return;
    closed = true;
    for (const h of [...closeListeners]) h(error, detail);
  };

  const closeWithError = (error: DesktopError, detail?: string) => {
    notifyClosed(error, detail);
    try {
      ws.close(1000, error);
    } catch {
      // ignore already closed socket
    }
  };

  const timeoutMs = opts.connectTimeoutMs ?? DESKTOP_LIMITS.approvalMs + 5_000;

  let settledWithError = false;
  await new Promise<void>((resolve, reject) => {
    let settled = false;
    const finishResolve = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve();
    };
    const finishReject = (err: Error) => {
      if (settled) return;
      settled = true;
      settledWithError = true;
      clearTimeout(timer);
      try {
        ws.close(1000, 'connect_failed');
      } catch {
        // ignore
      }
      reject(err);
    };

    const timer = setTimeout(() => {
      finishReject(new DesktopBridgeError('desktop_not_approved', formatDesktopError('desktop_not_approved', 'timed out')));
    }, timeoutMs);

    const maybeResolve = () => {
      if (isReady && channel) finishResolve();
    };

    const deliver = (opened: Uint8Array) => {
      const plain = parseDesktopPlaintext(dec.decode(opened));
      if (!plain) return;
      if (plain.k === 'cdp') {
        const text = JSON.stringify(plain.m);
        for (const h of [...cdpListeners]) h(text);
      } else if (plain.k === 'event') {
        const event: DesktopHumanCheckEvent = {
          check: plain.check,
          ...(plain.viewerUrl !== undefined ? { viewerUrl: plain.viewerUrl } : {}),
        };
        for (const h of [...humanCheckListeners]) h(event);
      }
    };

    const onBinary = async (data: unknown): Promise<void> => {
      const bytes = await toBytes(data);
      if (!bytes || closed || settledWithError) return;
      if (!channel) {
        try {
          channel = await ephemeral.finish(grant.desktopPublicKey, grant.sessionId, bytes);
        } catch {
          finishReject(new DesktopBridgeError('desktop_offline', formatDesktopError('desktop_offline', 'invalid desktop hello')));
          return;
        }
        maybeResolve();
        return;
      }
      if (!isReady) return;
      const opened = await channel.open(bytes);
      if (opened === 'pending') return;
      if (opened === null) {
        closeWithError('desktop_offline', 'channel decryption failed');
        return;
      }
      deliver(opened);
    };

    ws.onmessage = (ev: { data: unknown }) => {
      const data = ev.data;
      if (typeof data === 'string') {
        const ctrl = parseRelayToDesktopAgent(data);
        if (!ctrl) return;
        if (ctrl.t === 'ready') {
          isReady = true;
          maybeResolve();
        } else if (!isReady || !channel) {
          finishReject(new DesktopBridgeError(ctrl.error, formatDesktopError(ctrl.error, ctrl.detail), ctrl.detail));
        } else {
          closeWithError(ctrl.error, ctrl.detail);
        }
        return;
      }

      if (closed) return;
      recvQueue = recvQueue
        .then(() => onBinary(data))
        .catch(() => {
          closeWithError('desktop_offline', 'channel read failed');
        });
    };

    ws.onerror = () => {
      if (!isReady || !channel) {
        finishReject(new DesktopBridgeError('desktop_offline', formatDesktopError('desktop_offline', 'connection error')));
      }
    };

    ws.onclose = (ev: { code?: number; reason?: string }) => {
      const reason = ev?.reason;
      const errCode: DesktopError = isDesktopError(reason) ? reason : 'desktop_offline';
      if (!isReady || !channel) {
        finishReject(new DesktopBridgeError(errCode, formatDesktopError(errCode)));
      } else if (!closed) {
        notifyClosed(errCode);
      }
    };
  });

  return {
    desktop: { id: chosen.id, name: chosen.name },

    sendCdp(message: string): void {
      if (closed) return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(message);
      } catch {
        return;
      }
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return;
      const envelope: DesktopPlaintext = { k: 'cdp', m: parsed as object };
      const plainBytes = enc.encode(JSON.stringify(envelope));
      sendQueue = sendQueue.then(async () => {
        if (closed || ws.readyState !== 1) return;
        try {
          const chunks = await channel!.seal(plainBytes);
          for (const chunk of chunks) {
            if (closed || ws.readyState !== 1) return;
            ws.send(chunk);
          }
        } catch {
          closeWithError('desktop_offline', 'send failed');
        }
      });
    },

    onCdpMessage(handler) {
      cdpListeners.add(handler);
      return () => void cdpListeners.delete(handler);
    },

    onHumanCheck(handler) {
      humanCheckListeners.add(handler);
      return () => void humanCheckListeners.delete(handler);
    },

    onClose(handler) {
      closeListeners.add(handler);
      return () => void closeListeners.delete(handler);
    },

    async close(): Promise<void> {
      if (closed) return;
      notifyClosed(undefined);
      try {
        ws.close(1000, 'closed');
      } catch {
        // ignore
      }
    },
  };
}
