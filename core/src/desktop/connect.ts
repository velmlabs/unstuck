// Runtime-agnostic: opens an encrypted connection to an Unstuck Desktop through the relay. Desktop discovery/selection,
// the handshake (with a device key: protocol/src/desktop-keyed.ts; without: protocol/src/desktop.ts), and the agent
// WebSocket. The desktop's hello is the first binary frame on the socket. With a device key the order is strict:
// ready, hello, our confirmation, the desktop's confirmation, gate messages, gate "open". Anything else ends it.
import {
  DESKTOP_ERRORS,
  DESKTOP_LIMITS,
  DESKTOP_SECRET_PREFIX,
  createDesktopEphemeralKey,
  createKeyedController,
  desktopSubprotocol,
  deviceWords,
  parseDesktopPlaintext,
  parseDeviceKey,
  parseRelayToDesktopAgent,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type DesktopPurpose,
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

export interface DesktopConnectOptions {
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
  /** Timeout waiting for relay `ready` (including desktop approval), or with a device key for the desktop to let it in. */
  connectTimeoutMs?: number;
  /** Device key line made on the desktop (`udk_…`). With one, the older handshake is never used. */
  deviceKey?: string;
  /** What the connection is for (default 'browser'). 'computer-use' needs a device key. */
  purpose?: DesktopPurpose;
}

/** An open connection. Register the callbacks in the same turn it resolves: nothing is kept for later ones. */
export interface DesktopConnection {
  desktop: DesktopRef;
  /** The desktop proved that it holds the device key. */
  keyed: boolean;
  /** The key's four words, to compare with the desktop's device list; null without a key. */
  words: string | null;
  /** Resolves once the message is handed to the socket; rejects when the connection is closed. */
  send(message: DesktopPlaintext): Promise<void>;
  onMessage(cb: (message: DesktopPlaintext) => void): void;
  /** Called once when the desktop, the relay or a failure ends the connection, not for `close()`. */
  onClose(cb: (error: DesktopBridgeError) => void): void;
  close(): void;
}

/**
 * The device key for a connection: the flag, else UNSTUCK_DEVICE_KEY, else none. One that is set but empty or broken is
 * an error, never an unkeyed connection; the error names where it came from, never its value.
 */
export function readDeviceKey(flag: string | undefined, env: Record<string, string | undefined>): { key?: string } | { error: string } {
  const value = flag ?? env.UNSTUCK_DEVICE_KEY;
  if (value === undefined) return {};
  const source = flag !== undefined ? '--device-key' : 'UNSTUCK_DEVICE_KEY';
  if (!value.trim()) return { error: `${source} is set but empty` };
  return parseDeviceKey(value) ? { key: value.trim() } : { error: `${source} is not a device key` };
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
  // A dishonest relay could write instructions an AI agent reads, so this one never quotes it.
  if (!detail || code === 'device_key_not_accepted') return DESKTOP_ERROR_LABELS[code];
  if (code === 'desktop_busy') return `desktop is busy (in use by ${detail})`;
  if (code === 'desktop_required') return `multiple desktops are online (${detail}); specify { desktop: '<name>' }`;
  return `${DESKTOP_ERROR_LABELS[code]} (${detail})`;
}

/** The wire errors, and two that only this side raises, before any request. */
export type DesktopBridgeErrorCode = DesktopError | 'device_key_invalid' | 'device_key_required';

export class DesktopBridgeError extends Error {
  constructor(
    readonly code: DesktopBridgeErrorCode,
    message: string,
    readonly detail?: string,
  ) {
    super(message);
    this.name = 'DesktopBridgeError';
  }
}

function desktopError(code: DesktopError, detail?: string): DesktopBridgeError {
  // A relay can forge device_key_not_accepted, so it never means that the key is bad, and its detail is dropped.
  if (code === 'device_key_not_accepted') {
    return new DesktopBridgeError(code, `${formatDesktopError(code)}; check the device list on the desktop`);
  }
  return new DesktopBridgeError(code, formatDesktopError(code, detail), detail);
}

/**
 * Selects a target desktop according to the desktop choice rules:
 * - named: case-insensitive name or id match (must be online, else desktop_offline)
 * - unnamed: the single online desktop; 0 online -> desktop_offline; >1 online -> desktop_required listing names
 * The list is the relay's, so with a device key (`keyed`) the errors quote only `nameOrId` (see throwHttpError).
 */
export function selectDesktop(desktops: DesktopInfo[], nameOrId?: string, keyed = false): DesktopInfo {
  const trimmed = nameOrId?.trim();
  if (trimmed) {
    const want = trimmed.toLowerCase();
    const match = desktops.find((d) => d.id.toLowerCase() === want || d.name.toLowerCase() === want);
    if (!match) {
      throw new DesktopBridgeError('desktop_offline', `desktop "${trimmed}" not found`, trimmed);
    }
    if (!match.online) {
      const name = keyed ? trimmed : match.name;
      throw new DesktopBridgeError('desktop_offline', `desktop "${name}" is offline`, name);
    }
    return match;
  }

  const online = desktops.filter((d) => d.online);
  if (online.length === 0) {
    throw new DesktopBridgeError('desktop_offline', 'no online desktop found');
  }
  if (online.length > 1) {
    if (keyed) {
      const where = 'each computer shows its name in Unstuck Desktop, under Settings';
      throw new DesktopBridgeError('desktop_required', `${formatDesktopError('desktop_required')} (${where})`);
    }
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

/**
 * With a device key nothing that the relay wrote gets into an error, here or below: an AI agent may read it and do what
 * it says, such as unset the key and try again. Only the code stays.
 */
async function throwHttpError(res: Response, action: string, keyed: boolean): Promise<never> {
  const body = await readErrorBody(res);
  if (isDesktopError(body.error)) throw desktopError(body.error, keyed ? undefined : body.detail);
  if (keyed) throw new Error(`${action} failed (${res.status})`);
  const reason = body.message ?? body.error ?? res.statusText;
  throw new Error(`${action} failed (${res.status}): ${reason}`);
}

/** A failed request's cause can hold what the relay sent, or the address it redirects to; of it only a plain code stays. */
async function request(send: () => Promise<Response>, action: string, keyed: boolean): Promise<Response> {
  try {
    return await send();
  } catch (e) {
    if (!keyed) throw e;
    const code = (e as { cause?: { code?: unknown } } | null)?.cause?.code;
    const plain = typeof code === 'string' && /^[A-Z][A-Z0-9_]*$/.test(code) ? ` (${code})` : '';
    throw new Error(`${action} failed: no answer from the relay${plain}`);
  }
}

async function readAnswer<T>(res: Response, action: string, keyed: boolean): Promise<T> {
  try {
    return (await res.json()) as T;
  } catch (e) {
    if (!keyed) throw e;
    throw new Error(`${action} failed: the answer could not be read`); // the parser's message quotes it
  }
}

interface ConnectResponse {
  relayUrl: string;
  sessionId: string;
  secret: string;
  desktopPublicKey: string;
  /** Newest desktop protocol the relay speaks; missing before version 2. */
  protocol?: number;
}

async function toBytes(data: unknown): Promise<Uint8Array | null> {
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  if (data instanceof Blob) return new Uint8Array(await data.arrayBuffer());
  return null;
}

interface Handshake {
  channel: DesktopChannel;
  /** With a device key: our first message, and the check of the desktop's. */
  confirmation?: { ours: Uint8Array; check(chunk: Uint8Array): Promise<boolean> };
}

/** The ephemeral key for one connection, and what turns the desktop's hello into a channel. */
async function createHandshake(
  deviceKey: Uint8Array | undefined,
  purpose: DesktopPurpose,
  profile: string | undefined,
): Promise<{ publicKey: string; finish(grant: ConnectResponse, hello: Uint8Array): Promise<Handshake> }> {
  if (!deviceKey) {
    const ephemeral = await createDesktopEphemeralKey();
    return {
      publicKey: ephemeral.publicKey,
      finish: async (grant, hello) => ({ channel: await ephemeral.finish(grant.desktopPublicKey, grant.sessionId, hello) }),
    };
  }
  const controller = await createKeyedController();
  return {
    publicKey: controller.publicKey,
    async finish({ desktopPublicKey, sessionId }, hello) {
      const { channel, confirm, checkDesktop } = await controller.finish({
        desktopPublicKey,
        hello,
        deviceKey,
        ctx: { sessionId, purpose, ...(profile !== undefined ? { profile } : {}) },
      });
      return { channel, confirmation: { ours: confirm, check: checkDesktop } };
    },
  };
}

/**
 * Discovers the desktop, asks for a connection via POST .../connect, opens the relay's agent WebSocket and completes
 * the handshake. Resolves when messages may flow: with a device key once the desktop is confirmed and says the gate is
 * open, without one at the relay's `ready` and the desktop's hello.
 */
export async function openDesktopConnection(opts: DesktopConnectOptions): Promise<DesktopConnection> {
  const purpose = opts.purpose ?? 'browser';
  const device = opts.deviceKey !== undefined ? parseDeviceKey(opts.deviceKey) : undefined;
  if (device === null) {
    throw new DesktopBridgeError('device_key_invalid', 'this is not a device key; copy the whole key from Unstuck Desktop');
  }
  const keyed = device !== undefined;
  if (purpose === 'computer-use' && !keyed) {
    throw new DesktopBridgeError('device_key_required', 'computer use needs a device key from Unstuck Desktop');
  }
  const words = keyed ? await deviceWords(device.key) : null;

  const fetchFn = opts.fetch ?? globalThis.fetch;
  const WS = opts.WebSocketImpl ?? globalThis.WebSocket;
  const base = opts.apiBase.replace(/\/+$/, '');
  const prefix = opts.apiPathPrefix.replace(/\/+$/, '');
  const headers: Record<string, string> = { authorization: `Bearer ${opts.token}` };

  // 1. List paired desktops and select one.
  const listRes = await request(() => fetchFn(`${base}${prefix}`, { method: 'GET', headers }), 'list desktops', keyed);
  if (!listRes.ok) await throwHttpError(listRes, 'list desktops', keyed);
  const rawList = await readAnswer<DesktopInfo[] | { desktops?: DesktopInfo[] }>(listRes, 'list desktops', keyed);
  const desktops = Array.isArray(rawList) ? rawList : Array.isArray(rawList?.desktops) ? rawList.desktops : [];
  const chosen = selectDesktop(desktops, opts.desktop, keyed);

  // 2. Generate the ephemeral P-256 keypair first, then POST .../connect.
  const handshake = await createHandshake(device?.key, purpose, opts.profile);
  const ask = () =>
    fetchFn(`${base}${prefix}/${encodeURIComponent(chosen.id)}/connect`, {
      method: 'POST',
      headers: { ...headers, 'content-type': 'application/json' },
      body: JSON.stringify({
        agentPublicKey: handshake.publicKey,
        ...(keyed ? { keyed, purpose } : {}),
        ...(opts.profile !== undefined ? { profile: opts.profile } : {}),
      }),
    });
  const connectRes = await request(ask, 'connect desktop', keyed);
  if (!connectRes.ok) await throwHttpError(connectRes, 'connect desktop', keyed);
  const grant = await readAnswer<ConnectResponse>(connectRes, 'connect desktop', keyed);
  // Any newer relay will do: the subprotocol check below still guards what is spoken.
  if (keyed && !(Number.isInteger(grant.protocol) && grant.protocol! >= 2)) throw desktopError('desktop_too_old');

  // 3. Open agent WebSocket to <relayUrl>/v1/desktop/<desktopId>/agent with subprotocols.
  const wsUrl = `${grant.relayUrl.replace(/\/+$/, '')}/v1/desktop/${encodeURIComponent(chosen.id)}/agent`;
  const subprotocol = desktopSubprotocol(keyed ? 2 : 1);
  let ws: WebSocket;
  try {
    ws = new WS(wsUrl, [subprotocol, DESKTOP_SECRET_PREFIX + grant.secret]);
  } catch (e) {
    throw keyed ? desktopError('desktop_offline', 'connection error') : e; // the message quotes the address
  }
  ws.binaryType = 'arraybuffer';

  const messageCallbacks: ((message: DesktopPlaintext) => void)[] = [];
  const closeCallbacks: ((error: DesktopBridgeError) => void)[] = [];
  let hs: Handshake | null = null; // set once, by the first binary frame
  let isReady = false;
  let confirmed = false;
  let connected = false;
  let closed = false;
  let sendQueue: Promise<void> = Promise.resolve();
  let recvQueue: Promise<void> = Promise.resolve();

  const closeSocket = (reason: string) => {
    try {
      ws.close(1000, reason);
    } catch {
      // ignore already closed socket
    }
  };

  let onConnected!: () => void;
  let onFailed!: (error: DesktopBridgeError) => void;
  const opening = new Promise<void>((resolve, reject) => {
    onConnected = resolve;
    onFailed = reject;
  });

  /** Ends the connection: rejects while connecting, tells the close callbacks after. */
  const fail = (error: DesktopBridgeError) => {
    if (closed) return;
    closed = true;
    clearTimeout(timer);
    closeSocket(connected ? error.code : 'connect_failed');
    if (!connected) onFailed(error);
    else for (const cb of closeCallbacks) cb(error);
  };

  /** A failure while connecting; the note is in the message only. */
  const failConnect = (code: DesktopError, note: string) => fail(new DesktopBridgeError(code, formatDesktopError(code, note)));

  const timer = setTimeout(
    () => failConnect('desktop_not_approved', 'timed out'),
    opts.connectTimeoutMs ?? (keyed ? DESKTOP_LIMITS.admitMs : DESKTOP_LIMITS.approvalMs) + 5_000,
  );

  const connect = () => {
    connected = true;
    clearTimeout(timer);
    onConnected();
  };

  const onHello = async (hello: Uint8Array): Promise<void> => {
    let result: Handshake;
    try {
      result = await handshake.finish(grant, hello);
    } catch {
      return failConnect('desktop_offline', 'handshake failed'); // not always the hello's fault
    }
    if (closed) return;
    hs = result;
    if (result.confirmation) ws.send(result.confirmation.ours);
    else if (isReady) connect();
  };

  const onBinary = async (data: unknown): Promise<void> => {
    const bytes = await toBytes(data);
    if (!bytes || closed) return;
    if (!hs) return onHello(bytes);
    if (hs.confirmation && !confirmed) {
      confirmed = await hs.confirmation.check(bytes);
      if (!confirmed) fail(desktopError('device_key_not_accepted'));
      return;
    }
    if (!isReady) return;
    const opened = await hs.channel.open(bytes);
    if (opened === 'pending' || closed) return;
    if (opened === null) return fail(desktopError('desktop_offline', 'channel decryption failed'));
    const message = parseDesktopPlaintext(dec.decode(opened));
    if (connected) {
      if (message) for (const cb of messageCallbacks) cb(message);
    } else if (message?.k !== 'gate') {
      failConnect('desktop_offline', 'unexpected message from the desktop');
    } else if (message.state === 'open') {
      connect();
    }
  };

  ws.onopen = () => {
    // Most WebSocket clients refuse a wrong subprotocol themselves; this covers the ones that don't.
    if (keyed && ws.protocol !== subprotocol) fail(desktopError('desktop_too_old'));
  };

  ws.onmessage = (ev: { data: unknown }) => {
    if (closed) return;
    const data = ev.data;
    if (typeof data === 'string') {
      const ctrl = parseRelayToDesktopAgent(data);
      if (!ctrl) return;
      if (ctrl.t === 'closed') fail(desktopError(ctrl.error, keyed ? undefined : ctrl.detail));
      else if (keyed && isReady) fail(desktopError('desktop_offline', 'unexpected message from the relay'));
      else {
        isReady = true;
        if (!keyed && hs && !connected) connect();
      }
      return;
    }
    // With a key, `ready` comes first. Judged on receipt: a `ready` right behind must not excuse an early hello.
    if (keyed && !isReady) return failConnect('desktop_offline', 'unexpected message from the desktop');
    recvQueue = recvQueue
      .then(() => onBinary(data))
      .catch(() => fail(desktopError('desktop_offline', 'channel read failed')));
  };

  ws.onerror = () => {
    if (!connected) failConnect('desktop_offline', 'connection error');
  };

  ws.onclose = (ev: { code?: number; reason?: string }) => {
    fail(desktopError(isDesktopError(ev?.reason) ? ev.reason : 'desktop_offline'));
  };

  await opening;
  const { channel } = hs!;

  return {
    desktop: { id: chosen.id, name: chosen.name },
    keyed,
    words,

    send(message) {
      const plain = enc.encode(JSON.stringify(message));
      const assertOpen = () => {
        if (closed || ws.readyState !== 1) throw desktopError('desktop_offline', 'connection closed');
      };
      const sent = sendQueue.then(async () => {
        assertOpen();
        try {
          const chunks = await channel.seal(plain);
          for (const chunk of chunks) {
            assertOpen();
            ws.send(chunk);
          }
        } catch (e) {
          if (e instanceof DesktopBridgeError) throw e;
          const error = desktopError('desktop_offline', 'send failed');
          fail(error);
          throw error;
        }
      });
      sendQueue = sent.catch(() => {});
      return sent;
    },

    onMessage(cb) {
      messageCallbacks.push(cb);
    },

    onClose(cb) {
      closeCallbacks.push(cb);
    },

    close() {
      if (closed) return;
      closed = true;
      closeSocket('closed');
    },
  };
}
