// `unstuck-engine desktop-host`: sidecar connecting Unstuck Desktop to the relay,
// managing isolated Chrome profiles, approvals, E2E encryption, CDP proxy, and desktop guard.
import readline from 'node:readline';
import { WebSocket } from 'ws';
import {
  DESKTOP_LIMITS,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_SUBPROTOCOL_2,
  DESKTOP_TOKEN_PREFIX,
  b64urlDecode,
  b64urlEncode,
  desktopHandshakeAccept,
  keyedDesktopAccept,
  parseDesktopPlaintext,
  parseRelayToHost,
  pickDesktopProtocol,
  tagFrame,
  untagFrame,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type DesktopProtocolVersion,
  type HostToRelay,
  type KeyedDevice,
  type RelayToHost,
} from '@velmlabs/unstuck-protocol';
import {
  parseAppToSidecar,
  serializeSidecarMessage,
  type AllowedKey,
  type AppToSidecar,
  type HostDevice,
  type SidecarToApp,
} from './app-protocol';
import {
  closeLeftoverChrome,
  findDesktopBrowser,
  launchDesktopChrome,
  launchOrdinaryChrome,
  type DesktopBrowserMatch,
  type LaunchDesktopChromeOptions,
  type LaunchedDesktopChrome,
  type LaunchOrdinaryChromeOptions,
  type OrdinaryChrome,
} from './chrome';
import { clearProfileSiteByPath, inspectProfileSites } from './cookies';
import { CuSessions, type CuDevice } from './cu-sessions';
import { attachDesktopGuard, type AttachDesktopGuardOptions, type DesktopGuard } from './guard';
import { KeyedAttempt, sameDevice } from './keyed-attempt';
import { createProfileRegistry, type ProfileEntry, type ProfileRegistry } from './profiles';
import { createDesktopProxy, type DesktopProxy, type DesktopProxyOptions } from './proxy';

const BACKOFF_INITIAL_MS = 1_000;
/** How many agent public keys, and session ids, the host remembers to refuse a second use (oldest forgotten first). */
export const SEEN_AGENT_KEYS_MAX = 4096;
const BACKOFF_MAX_MS = 30_000;
const AUTH_REVOKED_CODES = new Set([4401, 4403]);
/** "Always allow" for a device is stored under this and its id. A key id that a relay sends never counts as one. */
const DEVICE_KEY_ID_PREFIX = 'device:';
const ONLY_KEYED = 'this desktop only accepts agents with a device key';
const CU_NEEDS_KEY = 'computer use needs a device key';

const enc = new TextEncoder();
const dec = new TextDecoder();

export interface DesktopHostIO {
  stdin: NodeJS.ReadableStream;
  stdout: NodeJS.WritableStream;
  stderr: { write(s: string): unknown };
}

export interface HostSocket {
  /** The subprotocol the relay chose, once open; '' if none. */
  protocol(): string;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  onOpen(h: () => void): void;
  onMessage(h: (data: string | Uint8Array, isBinary: boolean) => void): void;
  onClose(h: (code: number, reason: string) => void): void;
  onError(h: (err: Error) => void): void;
}

export interface DesktopHostDeps {
  connectSocket?: (url: string, protocols: string[]) => HostSocket;
  findBrowser?: () => DesktopBrowserMatch | null;
  launchChrome?: (opts: LaunchDesktopChromeOptions) => Promise<LaunchedDesktopChrome>;
  launchOrdinary?: (opts: LaunchOrdinaryChromeOptions) => Promise<OrdinaryChrome>;
  createProxy?: (opts: DesktopProxyOptions) => DesktopProxy;
  attachGuard?: (opts: AttachDesktopGuardOptions) => DesktopGuard;
  viewerBase?: string;
  now?: () => number;
}

/** Builds the relay host WebSocket URL (`<relayUrl>/v1/desktop/host`), stripping trailing slashes. */
export function hostSocketUrl(relayUrl: string): string {
  return `${relayUrl.replace(/\/+$/, '')}/v1/desktop/host`;
}

function viewerBaseFromRelay(relayUrl: string): string {
  return relayUrl.replace(/\/+$/, '').replace(/^ws(s?):\/\//, 'http$1://');
}

const allowedKeyOf = (keyId: string, profileId: string): string => `${keyId}\u0000${profileId}`;

/** Our public key as the relay knows it, from the private one's JWK. */
function publicKeyOf(jwk: JsonWebKey): string {
  return b64urlEncode(new Uint8Array([4, ...b64urlDecode(jwk.x!)!, ...b64urlDecode(jwk.y!)!]));
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export interface WebSocketLike {
  readonly readyState: number;
  readonly protocol: string;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  on(event: 'open', listener: () => void): unknown;
  on(event: 'message', listener: (raw: Buffer | ArrayBuffer | Buffer[], isBinary: boolean) => void): unknown;
  on(event: 'close', listener: (code: number, reason: Buffer) => void): unknown;
  on(event: 'error', listener: (err: unknown) => void): unknown;
}

export function wrapWebSocket(ws: WebSocketLike): HostSocket {
  return {
    protocol: () => ws.protocol,
    send(data) {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(data);
      }
    },
    close(code, reason) {
      ws.close(code, reason);
    },
    onOpen(h) {
      ws.on('open', h);
    },
    onMessage(h) {
      ws.on('message', (raw, isBinary) => {
        if (isBinary) {
          const buf = Buffer.isBuffer(raw)
            ? new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength)
            : Array.isArray(raw)
              ? new Uint8Array(Buffer.concat(raw))
              : new Uint8Array(raw);
          h(buf, true);
        } else {
          h(raw.toString(), false);
        }
      });
    },
    onClose(h) {
      ws.on('close', (code, reason) => h(code, reason.toString()));
    },
    onError(h) {
      ws.on('error', (err) => h(err instanceof Error ? err : new Error(String(err))));
    },
  };
}

function defaultConnectSocket(url: string, protocols: string[]): HostSocket {
  return wrapWebSocket(new WebSocket(url, protocols));
}

type AgentRequest = Extract<RelayToHost, { t: 'agent' }>;

type Device = KeyedDevice & CuDevice;

/** An encrypted channel on the relay socket it was made on. */
interface Link {
  channel: DesktopChannel;
  /** Seals and sends in order. Never rejects: a socket that closes takes the session with it. */
  send(plain: DesktopPlaintext): Promise<void>;
  /** Resolves when everything given to `send` so far has left. */
  idle(): Promise<void>;
}

/** Who wants to connect, as shown to the person. With a device key all of it comes from the device list, not the relay. */
interface Agent {
  req: AgentRequest;
  sock: HostSocket;
  profile: ProfileEntry;
  keyId: string;
  keyName: string;
  keyHint: string;
  /** The device that proved its key. The relay already has our `accept` then, and the agent waits inside the link. */
  keyed?: { device: Device; link: Link };
}

/** For the activity list. Without a device key the name is only what the agent says. */
const nameInText = ({ keyed, keyName }: Agent, article: 'An' | 'an'): string =>
  keyed ? keyName : `${article} agent that calls itself “${keyName}”`;

/** A keyed attempt until the person is asked or Chrome starts. */
interface Confirming {
  req: AgentRequest;
  /** Null until the hello is ready. */
  attempt: KeyedAttempt<Device> | null;
  /** Set once the key is confirmed. */
  device: Device | null;
}

interface PendingApproval {
  agent: Agent;
  timer: ReturnType<typeof setTimeout>;
}

interface StartingSession {
  agent: Agent;
  cancelled: boolean;
}

interface ActiveSession {
  agent: Agent;
  link: Link;
  proxy: DesktopProxy;
  guard: DesktopGuard;
  /** False until a keyed agent was told that it may send. */
  gateOpen: boolean;
  site?: string;
  needsYou: boolean;
}

export function runDesktopHost(io: DesktopHostIO, deps: DesktopHostDeps = {}): Promise<number> {
  const connectSocket = deps.connectSocket ?? defaultConnectSocket;
  const findBrowser = deps.findBrowser ?? (() => findDesktopBrowser());
  const launchChrome = deps.launchChrome ?? launchDesktopChrome;
  const launchOrdinary = deps.launchOrdinary ?? launchOrdinaryChrome;
  const createProxy = deps.createProxy ?? createDesktopProxy;
  const attachGuard = deps.attachGuard ?? attachDesktopGuard;
  const now = deps.now ?? Date.now;

  const emit = (msg: SidecarToApp): void => {
    io.stdout.write(`${serializeSidecarMessage(msg)}\n`);
  };

  const log = (text: string): void => {
    io.stderr.write(`[unstuck-desktop] ${text}\n`);
  };

  let started = false;
  let quitting = false;
  let authRevoked = false;
  let wsOpen = false;
  let backoffMs = BACKOFF_INITIAL_MS;
  let reconnectTimer: ReturnType<typeof setTimeout> | null = null;

  let relayUrl = '';
  let desktopToken = '';
  let privateKey: CryptoKey | null = null;
  let publicKey = '';
  let downloadsDir = '';
  let allowPrivate = false;
  let askEveryConnect = false;
  let allowedKeys = new Set<string>();
  let devices: Device[] = [];
  let onlyKeyed = false;
  const seenAgentKeys = new Set<string>();
  /** Session ids already used, each with the time until which an answer to its approval may still come (0: never asked). */
  const seenSessions = new Map<string, number>();
  let registry: ProfileRegistry | null = null;

  let socket: HostSocket | null = null;
  let relayVersion: DesktopProtocolVersion = 1;
  /** Computer use, for the socket above. Independent of the four below, which are about the browser. */
  let cuSessions: CuSessions | null = null;
  // At most one of these four is set: one agent at a time.
  let confirming: Confirming | null = null;
  let pendingApproval: PendingApproval | null = null;
  let startingSession: StartingSession | null = null;
  let activeSession: ActiveSession | null = null;
  /** Chrome under remote control, for agents. */
  const browsers = new Map<string, LaunchedDesktopChrome>();
  /** Ordinary Chrome the person opened. A profile is open in one of the two at most. */
  const ordinary = new Map<string, OrdinaryChrome>();
  /** Opening, closing and switching browsers happen one at a time. */
  let browserQueue: Promise<unknown> = Promise.resolve();
  const inBrowserQueue = <T>(fn: () => Promise<T>): Promise<T> => {
    const next = browserQueue.then(fn);
    browserQueue = next.catch(() => {});
    return next;
  };

  const rl = readline.createInterface({ input: io.stdin, crlfDelay: Infinity });
  let resolveDone!: (code: number) => void;
  const done = new Promise<number>((r) => (resolveDone = r));
  let shutdownPromise: Promise<void> | null = null;

  const sendRelay = (msg: HostToRelay): void => {
    if (!socket || !wsOpen) return;
    socket.send(JSON.stringify(msg));
  };

  /** The number that tags this agent's frames, or undefined on a version 1 relay, which has no tags. */
  const tagOf = (req: Pick<AgentRequest, 'channel'>): number | undefined => (relayVersion === 2 ? req.channel : undefined);

  const sendChunk = (sock: HostSocket, req: Pick<AgentRequest, 'channel'>, chunk: Uint8Array): void => {
    if (socket !== sock || !wsOpen) return;
    const tag = tagOf(req);
    sock.send(tag === undefined ? chunk : tagFrame(tag, chunk));
  };

  const createLink = (sock: HostSocket, req: AgentRequest, channel: DesktopChannel): Link => {
    let queue: Promise<void> = Promise.resolve();
    return {
      channel,
      send(plain) {
        queue = queue
          .then(async () => {
            if (socket !== sock || !wsOpen) return;
            for (const chunk of await channel.seal(enc.encode(JSON.stringify(plain)))) sendChunk(sock, req, chunk);
          })
          .catch(() => {
            // Socket closed mid-send; teardown handles cleanup.
          });
        return queue;
      },
      idle: () => queue,
    };
  };

  /** Tells the relay that an agent does not get in. After our `accept` that is an `end`, which has no detail. */
  const turnAway = ({ req, keyed }: Agent, error: DesktopError, detail?: string): void => {
    if (keyed) sendRelay({ t: 'end', sessionId: req.sessionId, error });
    else sendRelay({ t: 'refuse', sessionId: req.sessionId, error, ...(detail ? { detail } : {}) });
  };

  const emitProfiles = (): void => {
    if (!registry) return;
    emit({ t: 'profiles', profiles: registry.listProfiles() });
  };

  const emitIdleStatus = (): void => {
    emit({ t: 'status', state: wsOpen ? 'ready' : 'offline' });
  };

  const keyedFields = ({ keyed }: Agent) => ({ keyed: keyed !== undefined, ...(keyed ? { deviceId: keyed.device.id } : {}) });

  const emitAgentStatus = (session: ActiveSession): void => {
    emit({
      t: 'status',
      state: session.needsYou ? 'needs_you' : 'agent',
      agent: {
        keyName: session.agent.keyName,
        profileId: session.agent.profile.id,
        profileName: session.agent.profile.name,
        ...keyedFields(session.agent),
        ...(session.site ? { site: session.site } : {}),
      },
    });
  };

  const clearConfirming = (): Confirming | null => {
    const c = confirming;
    c?.attempt?.dispose();
    confirming = null;
    return c;
  };

  const endConfirming = (error: DesktopError): void => {
    const c = clearConfirming();
    if (c) sendRelay({ t: 'end', sessionId: c.req.sessionId, error });
  };

  const clearPendingApproval = (): PendingApproval | null => {
    const p = pendingApproval;
    if (!p) return null;
    clearTimeout(p.timer);
    pendingApproval = null;
    emit({ t: 'approval_closed', sessionId: p.agent.req.sessionId });
    return p;
  };

  const cancelStartingSession = (notifyEnd: boolean): boolean => {
    const st = startingSession;
    if (!st) return false;
    st.cancelled = true;
    startingSession = null;
    if (notifyEnd) {
      sendRelay({ t: 'end', sessionId: st.agent.req.sessionId, error: 'desktop_stopped' });
    }
    return true;
  };

  /** Turns away the agent that waits to get in, whatever it waits for. */
  const endWaiting = (error: DesktopError, detail?: string): void => {
    endConfirming(error);
    const agent = clearPendingApproval()?.agent ?? startingSession?.agent;
    cancelStartingSession(false);
    if (agent) turnAway(agent, error, detail);
  };

  const stopActiveSession = async (reason: DesktopError, notifyRelay: boolean): Promise<void> => {
    const session = activeSession;
    if (!session) return;
    activeSession = null;
    session.guard.dispose();
    session.proxy.close(reason);
    // Flush any encrypted error replies queued by proxy.close(reason) before sending relay `end`.
    await session.link.idle();
    if (notifyRelay) {
      sendRelay({ t: 'end', sessionId: session.agent.req.sessionId, error: reason });
    }
    emitIdleStatus();
    emitProfiles();
  };

  /** Closes the person's ordinary Chrome on a profile, if any. Call it in the browser queue. */
  const closeOrdinary = async (profileId: string): Promise<boolean> => {
    const open = ordinary.get(profileId);
    if (!open) return closeLeftoverChrome(registry!.profileDir(profileId));
    ordinary.delete(profileId);
    await open.close();
    return true;
  };

  /** Starts ordinary Chrome on a profile. Call it in the browser queue. */
  const startOrdinary = async (profileId: string, restoreTabs: boolean): Promise<{ error: string } | null> => {
    const match = findBrowser();
    if (!match) return { error: 'chrome_missing' };
    try {
      const launched = await launchOrdinary({
        browserPath: match.path,
        profileDir: registry!.profileDir(profileId),
        restoreTabs,
      });
      if (quitting) {
        await launched.close();
        return null;
      }
      // Already open: this one only brought up a window there, and exits by itself.
      if (ordinary.has(profileId)) return null;
      ordinary.set(profileId, launched);
      launched.onExit(() => {
        if (ordinary.get(profileId) !== launched) return;
        ordinary.delete(profileId);
        emitProfiles();
      });
      emitProfiles();
      return null;
    } catch (err) {
      return { error: errorText(err) };
    }
  };

  /** Opens a profile for the person: ordinary Chrome, unless an agent is using it. */
  const openForPerson = (profileId: string): Promise<{ error: string } | null> =>
    inBrowserQueue(async () => {
      if (quitting || activeSession?.agent.profile.id === profileId || startingSession?.agent.profile.id === profileId) return null;
      const controlled = browsers.get(profileId);
      if (controlled) {
        browsers.delete(profileId);
        await controlled.close();
      }
      return startOrdinary(profileId, controlled !== undefined);
    });

  const profileCdp = (id: string) =>
    activeSession?.agent.profile.id === id ? activeSession.proxy.engine() : browsers.get(id)?.cdp ?? null;

  /** Runs a cookie task on a profile. Ordinary Chrome holds the profile, so it is closed for it and opened again. */
  const withProfileFree = <T>(profileId: string, fn: () => Promise<T>): Promise<T> =>
    inBrowserQueue(async () => {
      const reopen = ordinary.has(profileId);
      if (!browsers.has(profileId)) await closeOrdinary(profileId);
      try {
        return await fn();
      } finally {
        if (reopen && !quitting) await startOrdinary(profileId, true);
      }
    });

  const ensureChrome = (agent: Agent): Promise<LaunchedDesktopChrome | { error: string }> =>
    inBrowserQueue(async () => {
      const { profile } = agent;
      const existing = browsers.get(profile.id);
      if (existing) return existing;
      const match = findBrowser();
      if (!match) return { error: 'chrome_missing' };
      try {
        const restoreTabs = await closeOrdinary(profile.id);
        const launched = await launchChrome({
          browserPath: match.path,
          profileDir: registry!.profileDir(profile.id),
          downloadsDir,
          restoreTabs,
        });
        browsers.set(profile.id, launched);
        launched.cdp.onClose(() => {
          if (browsers.get(profile.id) === launched) {
            browsers.delete(profile.id);
            emitProfiles();
            if (activeSession?.agent.profile.id === profile.id) {
              void stopActiveSession('desktop_stopped', true);
            }
          }
        });
        if (restoreTabs) {
          emit({ t: 'activity', at: now(), text: `Restarted the ${profile.name} browser so ${nameInText(agent, 'an')} can use it` });
        }
        emitProfiles();
        return launched;
      } catch (err) {
        return { error: errorText(err) };
      }
    });

  /** The older handshake, without a device key. Null when the agent's key is no good. */
  const unkeyedHandshake = async ({ req, sock }: Agent): Promise<{ link: Link; hello: Uint8Array } | null> => {
    try {
      const { channel, hello } = await desktopHandshakeAccept(privateKey!, req.agentPublicKey, req.sessionId);
      return { link: createLink(sock, req, channel), hello };
    } catch {
      return null;
    }
  };

  /**
   * Starts Chrome and opens the session. An agent that is no longer welcome after a wait was cancelled when the list
   * changed (see applyDevices), so `aborted` covers it.
   */
  const startSession = async (agent: Agent): Promise<void> => {
    if (!socket || !wsOpen || quitting) return;
    const { profile } = agent;
    const starting: StartingSession = { agent, cancelled: false };
    startingSession = starting;
    const aborted = () => starting.cancelled || socket !== agent.sock || quitting || !wsOpen;

    try {
      const browser = await ensureChrome(agent);
      if (aborted()) return;
      if ('error' in browser) {
        const detail = browser.error === 'chrome_missing' ? undefined : browser.error;
        turnAway(agent, 'chrome_missing', detail);
        emit({ t: 'error', error: 'chrome_missing', ...(detail ? { detail } : {}) });
        return;
      }

      if (agent.keyed) {
        await openSession(agent, browser, agent.keyed.link, null, aborted);
        return;
      }
      const handshake = await unkeyedHandshake(agent);
      if (aborted()) return;
      if (handshake) await openSession(agent, browser, handshake.link, handshake.hello, aborted);
      else turnAway(agent, 'desktop_denied', 'handshake failed');
    } finally {
      if (startingSession === starting) startingSession = null;
    }
  };

  /** Puts the agent at the other end of `link` in front of the browser. `hello`: still to be sent, for an unkeyed one. */
  const openSession = async (
    agent: Agent,
    browser: LaunchedDesktopChrome,
    link: Link,
    hello: Uint8Array | null,
    aborted: () => boolean,
  ): Promise<void> => {
    const { req, profile } = agent;
    const proxy = createProxy({
      chrome: browser.cdp,
      downloadsDir,
      allowPrivate: () => allowPrivate,
    });
    try {
      // Downloads folder and the network guard on every target, before the agent can send anything.
      await proxy.prepare();
    } catch (err) {
      proxy.close('desktop_stopped');
      if (!aborted()) turnAway(agent, 'desktop_denied', `browser setup failed: ${errorText(err)}`);
      return;
    }
    if (aborted()) {
      proxy.close('desktop_stopped');
      return;
    }

    const session: ActiveSession = {
      agent,
      link,
      proxy,
      guard: null as unknown as DesktopGuard,
      gateOpen: hello !== null,
      needsYou: false,
    };

    if (hello) {
      sendRelay({ t: 'accept', sessionId: req.sessionId });
      // The hello (our fresh key for this session) is the first binary frame, before any encrypted chunk.
      sendChunk(agent.sock, req, hello);
    } else {
      sendRelay({ t: 'admitted', sessionId: req.sessionId });
      // Queued before the proxy or the guard can send anything: the agent takes nothing else until the gate is open.
      void link.send({ k: 'gate', state: 'open' }).then(() => {
        session.gateOpen = true;
      });
    }

    proxy.onToAgent((cdpMsg) => {
      void link.send({ k: 'cdp', m: cdpMsg });
    });

    const viewerBase = deps.viewerBase ?? viewerBaseFromRelay(relayUrl);
    session.guard = attachGuard({
      proxy,
      credential: req.credential,
      relayUrl,
      viewerBase,
      now,
      onNeedsYou: ({ site, kind }) => {
        if (activeSession !== session) return;
        session.needsYou = true;
        session.site = site;
        emitAgentStatus(session);
        emit({ t: 'needs_you', site, kind });
        emit({ t: 'activity', at: now(), text: `Needs you on ${site} (${kind})` });
      },
      onResolved: ({ outcome }) => {
        if (activeSession !== session) return;
        session.needsYou = false;
        emitAgentStatus(session);
        emit({ t: 'activity', at: now(), text: outcome === 'done' ? 'Check resolved' : 'Check failed' });
      },
      emitToAgent: (ev) => {
        void link.send({ k: 'event', ...ev });
      },
    });

    activeSession = session;
    emitAgentStatus(session);
    emit({ t: 'activity', at: now(), text: `${nameInText(agent, 'An')} connected (${profile.name})` });
    emitProfiles();
  };

  /** The request of the agent that uses the browser or is on its way to it. */
  const browserRequest = (): AgentRequest | undefined =>
    confirming?.req ?? (pendingApproval ?? startingSession ?? activeSession)?.agent.req;

  /** The relay's id of a session that is open or on its way in. */
  const isLive = (sessionId: string): boolean =>
    browserRequest()?.sessionId === sessionId || cuSessions?.hasRelayId(sessionId) === true;

  /**
   * Makes room for a session id and remembers it. False when every remembered one was asked about so recently that the
   * person's answer may still come: forgetting it would let the relay give that answer to another agent. The id of a
   * live session is never forgotten either.
   */
  const rememberSession = (sessionId: string): boolean => {
    if (seenSessions.size >= SEEN_AGENT_KEYS_MAX) {
      const oldest = [...seenSessions].find(([id, answerableUntil]) => answerableUntil <= now() && !isLive(id));
      if (!oldest) return false;
      seenSessions.delete(oldest[0]);
    }
    seenSessions.set(sessionId, 0);
    return true;
  };

  const handleAgentRequest = (req: AgentRequest): void => {
    if (quitting) return;
    // An agent key is single-use: the same one again is a recorded `agent` frame replayed by the relay.
    if (seenAgentKeys.has(req.agentPublicKey)) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: 'agent key already used' });
      return;
    }
    seenAgentKeys.add(req.agentPublicKey);
    if (seenAgentKeys.size > SEEN_AGENT_KEYS_MAX) {
      seenAgentKeys.delete(seenAgentKeys.values().next().value!);
    }
    // So is a session id: the person's answer names only that, and it is meant for the agent they were shown.
    if (seenSessions.has(req.sessionId) || isLive(req.sessionId)) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: 'session id already used' });
      return;
    }
    if (!rememberSession(req.sessionId)) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_busy' });
      return;
    }

    const keyed = relayVersion === 2 && req.keyed === true;
    const forComputerUse = req.purpose === 'computer-use';
    // Before the busy check: trying again later would not help.
    if (forComputerUse && !keyed) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: CU_NEEDS_KEY });
      return;
    }
    if (onlyKeyed && !keyed) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: ONLY_KEYED });
      return;
    }
    if (relayVersion === 2 && req.channel === undefined) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: 'no channel number' });
      return;
    }
    if (req.channel !== undefined && (cuSessions!.has(req.channel) || (forComputerUse && browserRequest()?.channel === req.channel))) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: 'channel number already used' });
      return;
    }
    if (forComputerUse) {
      void cuSessions!.connect({ ...req, channel: req.channel! });
      return;
    }

    if (activeSession || confirming || pendingApproval || startingSession) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_busy' });
      return;
    }

    const profile = registry!.resolveProfile(req.profile);
    if (!profile) {
      sendRelay({
        t: 'refuse',
        sessionId: req.sessionId,
        error: 'desktop_denied',
        detail: `unknown profile: ${req.profile}`,
      });
      return;
    }

    if (keyed) {
      void confirmKey(req, profile, socket!);
      return;
    }
    const { keyId, keyName, keyHint } = req;
    askOrStart({ req, sock: socket!, profile, keyId, keyName, keyHint });
  };

  /** Accepts a keyed attempt and finds out whose key it is. Refusals stay between us and the relay: nobody to name yet. */
  const confirmKey = async (req: AgentRequest, profile: ProfileEntry, sock: HostSocket): Promise<void> => {
    const { sessionId } = req;
    const mine: Confirming = { req, attempt: null, device: null };
    confirming = mine;
    let accepted: Awaited<ReturnType<typeof keyedDesktopAccept>>;
    try {
      accepted = await keyedDesktopAccept({
        desktopPrivateKey: privateKey!,
        desktopPublicKey: publicKey,
        controllerPublicKey: req.agentPublicKey,
        ctx: { sessionId, purpose: 'browser', ...(req.profile !== undefined ? { profile: req.profile } : {}) },
      });
    } catch {
      if (confirming !== mine) return;
      confirming = null;
      sendRelay({ t: 'refuse', sessionId, error: 'desktop_denied', detail: 'handshake failed' });
      return;
    }
    if (confirming !== mine) return;

    sendRelay({ t: 'accept', sessionId });
    mine.attempt = new KeyedAttempt<Device>({
      accepted,
      devices: () => devices,
      send: (chunk) => sendChunk(sock, req, chunk),
      onRefused: () => endConfirming('device_key_not_accepted'),
      onDevice: async (device, channel) => {
        mine.device = device;
        emit({ t: 'device_used', id: device.id, at: now() });
        const link = createLink(sock, req, channel);
        await link.send({ k: 'gate', state: 'waiting' });
        if (confirming !== mine) return;
        confirming = null;
        askOrStart({
          req,
          sock,
          profile,
          keyId: DEVICE_KEY_ID_PREFIX + device.id,
          keyName: device.name,
          keyHint: device.id,
          keyed: { device, link },
        });
      },
    });
  };

  /** "Always allow" can apply: not for a relay that names a device without its key. */
  const canBeRemembered = (agent: Agent): boolean => agent.keyed !== undefined || !agent.keyId.startsWith(DEVICE_KEY_ID_PREFIX);

  const askOrStart = (agent: Agent): void => {
    const { req, profile, keyId, keyName, keyHint } = agent;
    if (!askEveryConnect && canBeRemembered(agent) && allowedKeys.has(allowedKeyOf(keyId, profile.id))) {
      void startSession(agent);
      return;
    }

    const timer = setTimeout(() => {
      if (pendingApproval?.agent !== agent) return;
      clearPendingApproval();
      turnAway(agent, 'desktop_not_approved');
      emit({ t: 'activity', at: now(), text: `Approval timed out for ${nameInText(agent, 'an')}` });
    }, DESKTOP_LIMITS.approvalMs);

    pendingApproval = { agent, timer };
    // Longer than the question is open, for an answer already on its way when it closes.
    seenSessions.set(req.sessionId, now() + DESKTOP_LIMITS.admitMs);
    emit({
      t: 'approve_request',
      sessionId: req.sessionId,
      keyId,
      keyName,
      keyHint,
      profileId: profile.id,
      profileName: profile.name,
      ...keyedFields(agent),
    });
  };

  /** Replaces the "always allow" grants. One for a device that is not in the list is left out: it would outlive the key. */
  const applyAllowedKeys = (keys: AllowedKey[]): void => {
    const listed = keys.filter((k) => !k.keyId.startsWith(DEVICE_KEY_ID_PREFIX) || devices.some((d) => k.keyId === DEVICE_KEY_ID_PREFIX + d.id));
    allowedKeys = new Set(listed.map((k) => allowedKeyOf(k.keyId, k.profileId)));
  };

  /**
   * Takes over the device list and ends whoever is no longer welcome, in the same turn. So whatever waits for a key,
   * a person or Chrome never goes on with an older list.
   */
  const applyDevices = (list: HostDevice[], only: boolean): void => {
    onlyKeyed = only;
    const before = devices;
    devices = list.flatMap(({ id, name, kind, key: encoded }) => {
      const key = b64urlDecode(encoded);
      if (key?.length === 32) return [{ id, name, kind, key }];
      log(`device ${id} is skipped: its key is damaged`);
      return [];
    });
    const removed = (device: Device | null | undefined) => !!device && !devices.some((d) => sameDevice(d, device));

    // "Always allow" belongs to the key, so it goes with it.
    for (const { id } of before.filter(removed)) {
      for (const k of allowedKeys) if (k.startsWith(allowedKeyOf(DEVICE_KEY_ID_PREFIX + id, ''))) allowedKeys.delete(k);
    }

    // An id that got another key is another device, so it does not keep its sessions.
    const gone = new Set(before.filter(removed).map((d) => d.id));
    cuSessions?.removeDevices(new Set(devices.map((d) => d.id).filter((id) => !gone.has(id))));

    const waiting = pendingApproval?.agent ?? startingSession?.agent;
    if (removed(confirming?.device ?? waiting?.keyed?.device)) endWaiting('desktop_stopped');
    else if (onlyKeyed && waiting && !waiting.keyed) endWaiting('desktop_denied', ONLY_KEYED);

    // An open session without a key stays.
    if (removed(activeSession?.agent.keyed?.device)) {
      void stopActiveSession('desktop_stopped', true);
      emit({ t: 'activity', at: now(), text: 'Agent stopped' });
    }
  };

  const handleBinaryFromRelay = async (frame: Uint8Array): Promise<void> => {
    const tagged = relayVersion === 2 ? untagFrame(frame) : { channel: undefined, chunk: frame };
    if (!tagged) return;
    const { chunk } = tagged;
    if (tagged.channel !== undefined && cuSessions?.has(tagged.channel)) {
      cuSessions.frame(tagged.channel, chunk);
      return;
    }
    const isFor = (req: AgentRequest | undefined) => req !== undefined && tagOf(req) === tagged.channel;

    const session = activeSession;
    if (!session) {
      const waiting = pendingApproval?.agent ?? startingSession?.agent;
      if (isFor(confirming?.req) && !confirming!.device) confirming!.attempt?.frame(chunk);
      // An agent whose key is confirmed sends nothing until the gate opens.
      else if (isFor(confirming?.req) || (waiting?.keyed && isFor(waiting.req))) endWaiting('desktop_stopped');
      return;
    }
    if (!isFor(session.agent.req)) return;
    if (!session.gateOpen) {
      await stopActiveSession('desktop_stopped', true);
      return;
    }
    const opened = await session.link.channel.open(chunk);
    if (activeSession !== session) return;
    if (opened === 'pending') return;
    if (opened === null) {
      await stopActiveSession('desktop_stopped', true);
      return;
    }
    const plain = parseDesktopPlaintext(dec.decode(opened));
    if (!plain) return;
    if (plain.k === 'cdp') {
      void session.proxy.fromAgent(plain.m);
    }
  };

  const scheduleReconnect = (): void => {
    if (quitting || authRevoked || reconnectTimer) return;
    const delay = backoffMs;
    backoffMs = Math.min(backoffMs * 2, BACKOFF_MAX_MS);
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      connect();
    }, delay);
  };

  const connect = (): void => {
    if (quitting || authRevoked || !started) return;
    const url = hostSocketUrl(relayUrl);
    const sock = connectSocket(url, [DESKTOP_SUBPROTOCOL_2, DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}${desktopToken}`]);
    socket = sock;
    cuSessions = new CuSessions({
      privateKey: privateKey!,
      publicKey,
      devices: () => devices,
      toRelay: (msg) => {
        if (socket === sock) sendRelay(msg);
      },
      sendChunk: (channel, chunk) => sendChunk(sock, { channel }, chunk),
      toApp: emit,
      now,
    });

    sock.onOpen(() => {
      wsOpen = true;
      relayVersion = pickDesktopProtocol([sock.protocol()]) ?? 1;
      backoffMs = BACKOFF_INITIAL_MS;
      emit({ t: 'status', state: 'ready' });
    });

    sock.onMessage((data, isBinary) => {
      if (isBinary) {
        void handleBinaryFromRelay(data as Uint8Array);
        return;
      }
      const parsed = parseRelayToHost(data as string);
      if (!parsed) return;
      if (parsed.t === 'ping') {
        sendRelay({ t: 'pong' });
      } else if (parsed.t === 'agent') {
        handleAgentRequest(parsed);
      } else if (parsed.t === 'agent_gone') {
        cuSessions?.gone(parsed.sessionId);
        if (confirming?.req.sessionId === parsed.sessionId) {
          clearConfirming();
        } else if (pendingApproval?.agent.req.sessionId === parsed.sessionId) {
          clearPendingApproval();
        } else if (startingSession?.agent.req.sessionId === parsed.sessionId) {
          cancelStartingSession(false);
        } else if (activeSession?.agent.req.sessionId === parsed.sessionId) {
          const { keyed, keyName } = activeSession.agent;
          void stopActiveSession('desktop_stopped', false);
          // The reason is the relay's text, so it is not shown for a keyed agent.
          emit({ t: 'activity', at: now(), text: keyed ? `${keyName} disconnected` : `Agent disconnected (${parsed.reason})` });
        }
      }
    });

    sock.onClose((code) => {
      if (socket !== sock) return;
      socket = null;
      wsOpen = false;
      void cuSessions?.closeAll();
      clearConfirming();
      clearPendingApproval();
      cancelStartingSession(false);
      void stopActiveSession('desktop_stopped', false);

      if (AUTH_REVOKED_CODES.has(code)) {
        authRevoked = true;
        emit({ t: 'status', state: 'offline' });
        emit({ t: 'error', error: 'auth_revoked' });
        return;
      }

      if (!quitting) {
        emit({ t: 'status', state: 'offline' });
        scheduleReconnect();
      }
    });

    sock.onError(() => {
      log('relay socket error');
    });
  };

  const shutdown = (): Promise<void> =>
    (shutdownPromise ??= (async () => {
      quitting = true;
      rl.close();
      if (reconnectTimer) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      endConfirming('desktop_stopped');
      clearPendingApproval();
      cancelStartingSession(true);
      await Promise.all([stopActiveSession('desktop_stopped', true), cuSessions?.closeAll()]);
      if (socket) {
        const s = socket;
        socket = null;
        wsOpen = false;
        s.close(1000, 'quit');
      }
      // A browser still starting is waited for, so it can't be left open.
      await browserQueue;
      const toClose = [...browsers.values(), ...ordinary.values()];
      browsers.clear();
      ordinary.clear();
      await Promise.all(toClose.map((b) => b.close().catch(() => {})));
      resolveDone(0);
    })());

  const answerApproval = (msg: Extract<AppToSidecar, { t: 'approve' }>): void => {
    if (!pendingApproval || pendingApproval.agent.req.sessionId !== msg.sessionId) return;
    const { agent } = clearPendingApproval()!;
    const { profile, keyId, keyHint, keyName } = agent;
    if (msg.decision === 'deny') {
      turnAway(agent, 'desktop_denied');
      return;
    }
    if (msg.decision === 'always' && canBeRemembered(agent)) {
      allowedKeys.add(allowedKeyOf(keyId, profile.id));
      emit({
        t: 'always_allowed',
        keyId,
        keyHint,
        keyName,
        profileId: profile.id,
        profileName: profile.name,
      });
    }
    void startSession(agent);
  };

  const applySettings = (msg: Pick<Extract<AppToSidecar, { t: 'settings' }>, 'allowPrivate' | 'askEveryConnect' | 'allowedKeys'>): void => {
    allowPrivate = msg.allowPrivate;
    askEveryConnect = msg.askEveryConnect;
    applyAllowedKeys(msg.allowedKeys);
  };

  /** The person's emergency stop: ends the browser agent, whether it is connected or still on its way in. */
  const stopAgent = (): void => {
    const stopped = () => emit({ t: 'activity', at: now(), text: 'Agent stopped' });
    endConfirming('desktop_stopped');
    const pending = clearPendingApproval();
    if (pending) turnAway(pending.agent, 'desktop_stopped');
    if (cancelStartingSession(true)) stopped();
    if (activeSession) void stopActiveSession('desktop_stopped', true).then(stopped);
  };

  /**
   * What decides who gets in applies in the order it arrives, before and during `start` too, and never behind a message
   * that waits for a browser: a removed device or a stopped agent is out at once, and an old list can't come back. True
   * when that is all.
   */
  const applyOnArrival = (msg: AppToSidecar): boolean => {
    switch (msg.t) {
      case 'start':
        if (!started) {
          applyDevices(msg.devices ?? [], msg.onlyKeyed ?? false);
          applySettings(msg);
        }
        return false;
      case 'devices':
        applyDevices(msg.devices, msg.onlyKeyed ?? onlyKeyed);
        return true;
      case 'settings':
        applySettings(msg);
        return true;
      case 'approve':
        answerApproval(msg);
        return true;
      case 'stop_agent':
        stopAgent();
        return true;
      case 'cu_out':
        cuSessions?.out(msg.sessionId, msg.m);
        return true;
      case 'cu_end':
        cuSessions?.end(msg.sessionId, msg.error);
        return true;
      default:
        return false;
    }
  };

  const handleAppMessage = async (msg: AppToSidecar): Promise<void> => {
    if (msg.t === 'quit') {
      await shutdown();
      return;
    }
    if (msg.t === 'start') {
      if (started) return;
      try {
        privateKey = await crypto.subtle.importKey(
          'jwk',
          msg.privateKeyJwk,
          { name: 'ECDH', namedCurve: 'P-256' },
          false,
          ['deriveBits'],
        );
        publicKey = publicKeyOf(msg.privateKeyJwk);
      } catch {
        emit({ t: 'error', error: 'auth_revoked', detail: 'invalid private key' });
        return;
      }
      relayUrl = msg.relayUrl;
      desktopToken = msg.desktopToken;
      downloadsDir = msg.downloadsDir;
      registry = createProfileRegistry(msg.profilesDir, {
        isActive: (id) => activeSession?.agent.profile.id === id || browsers.has(id) || ordinary.has(id),
      });
      started = true;
      emitProfiles();
      connect();
      return;
    }

    if (!registry) return;

    switch (msg.t) {
      case 'open_agent_browser': {
        const profile = registry.resolveProfile(msg.profileId);
        if (!profile) {
          emit({ t: 'error', error: 'profile_error', detail: `unknown profile: ${msg.profileId}` });
          return;
        }
        const failed = await openForPerson(profile.id);
        if (failed) {
          const detail = failed.error === 'chrome_missing' ? undefined : failed.error;
          emit({ t: 'error', error: 'chrome_missing', ...(detail ? { detail } : {}) });
        }
        return;
      }

      case 'profile_list': {
        emitProfiles();
        return;
      }

      case 'profile_create': {
        try {
          registry.createProfile(msg.name);
          emitProfiles();
        } catch (err) {
          emit({ t: 'error', error: 'profile_error', detail: errorText(err) });
        }
        return;
      }

      case 'profile_rename': {
        try {
          registry.renameProfile(msg.id, msg.name);
          emitProfiles();
        } catch (err) {
          emit({ t: 'error', error: 'profile_error', detail: errorText(err) });
        }
        return;
      }

      case 'profile_wipe': {
        try {
          registry.wipeProfile(msg.id);
          emitProfiles();
        } catch (err) {
          emit({ t: 'error', error: 'profile_error', detail: errorText(err) });
        }
        return;
      }

      case 'profile_delete': {
        try {
          registry.deleteProfile(msg.id);
          emitProfiles();
        } catch (err) {
          emit({ t: 'error', error: 'profile_error', detail: errorText(err) });
        }
        return;
      }

      case 'profile_sites': {
        const exists = registry.listProfiles().some((p) => p.id === msg.id);
        if (!exists) {
          emit({ t: 'error', error: 'profile_error', detail: `unknown profile: ${msg.id}` });
          return;
        }
        const { id } = msg;
        try {
          const sites = await withProfileFree(id, () =>
            inspectProfileSites({
              profileDir: registry!.profileDir(id),
              downloadsDir,
              activeCdp: profileCdp(id),
              findBrowser,
              launchChrome,
            }),
          );
          emit({ t: 'profile_sites', id: msg.id, sites });
        } catch (err) {
          const text = errorText(err);
          if (text === 'chrome_missing') {
            emit({ t: 'error', error: 'chrome_missing' });
          } else {
            emit({ t: 'error', error: 'profile_error', detail: text });
          }
        }
        return;
      }

      case 'profile_clear_site': {
        const exists = registry.listProfiles().some((p) => p.id === msg.id);
        if (!exists) {
          emit({ t: 'error', error: 'profile_error', detail: `unknown profile: ${msg.id}` });
          return;
        }
        const { id } = msg;
        try {
          const sites = await withProfileFree(id, () =>
            clearProfileSiteByPath({
              profileDir: registry!.profileDir(id),
              downloadsDir,
              domain: msg.domain,
              activeCdp: profileCdp(id),
              findBrowser,
              launchChrome,
            }),
          );
          emit({ t: 'profile_sites', id: msg.id, sites });
        } catch (err) {
          const text = errorText(err);
          if (text === 'chrome_missing') {
            emit({ t: 'error', error: 'chrome_missing' });
          } else {
            emit({ t: 'error', error: 'profile_error', detail: text });
          }
        }
        return;
      }

      case 'needs_you_answer': {
        if (!activeSession) return;
        if (msg.outcome === 'done') activeSession.guard.done();
        else activeSession.guard.cantSolve();
        return;
      }
    }
  };

  let lineQueue = Promise.resolve();
  rl.on('line', (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    const parsed = parseAppToSidecar(trimmed, log);
    if (!parsed || applyOnArrival(parsed)) return;
    lineQueue = lineQueue.then(() => handleAppMessage(parsed));
  });

  rl.on('close', () => {
    lineQueue = lineQueue.then(() => shutdown());
  });

  return done;
}
