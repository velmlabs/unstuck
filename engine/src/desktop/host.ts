// `unstuck-engine desktop-host`: sidecar connecting Unstuck Desktop to the relay,
// managing isolated Chrome profiles, approvals, E2E encryption, CDP proxy, and desktop guard.
import readline from 'node:readline';
import { WebSocket } from 'ws';
import {
  DESKTOP_LIMITS,
  DESKTOP_SUBPROTOCOL,
  DESKTOP_TOKEN_PREFIX,
  desktopHandshakeAccept,
  parseDesktopPlaintext,
  parseRelayToHost,
  type DesktopChannel,
  type DesktopError,
  type DesktopPlaintext,
  type HostToRelay,
  type RelayToHost,
} from '@velmlabs/unstuck-protocol';
import {
  parseAppToSidecar,
  serializeSidecarMessage,
  type AllowedKey,
  type AppToSidecar,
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
import { attachDesktopGuard, type AttachDesktopGuardOptions, type DesktopGuard } from './guard';
import { createProfileRegistry, type ProfileEntry, type ProfileRegistry } from './profiles';
import { createDesktopProxy, type DesktopProxy, type DesktopProxyOptions } from './proxy';

const BACKOFF_INITIAL_MS = 1_000;
/** How many agent public keys the host remembers to refuse a replayed `agent` frame (oldest forgotten first). */
export const SEEN_AGENT_KEYS_MAX = 4096;
const BACKOFF_MAX_MS = 30_000;
const AUTH_REVOKED_CODES = new Set([4401, 4403]);

const enc = new TextEncoder();
const dec = new TextDecoder();

export interface DesktopHostIO {
  stdin: NodeJS.ReadableStream;
  stdout: NodeJS.WritableStream;
  stderr: { write(s: string): unknown };
}

export interface HostSocket {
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
const allowedKeySet = (keys: AllowedKey[]): Set<string> => new Set(keys.map((k) => allowedKeyOf(k.keyId, k.profileId)));

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export interface WebSocketLike {
  readonly readyState: number;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  on(event: 'open', listener: () => void): unknown;
  on(event: 'message', listener: (raw: Buffer | ArrayBuffer | Buffer[], isBinary: boolean) => void): unknown;
  on(event: 'close', listener: (code: number, reason: Buffer) => void): unknown;
  on(event: 'error', listener: (err: unknown) => void): unknown;
}

export function wrapWebSocket(ws: WebSocketLike): HostSocket {
  return {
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

interface PendingApproval {
  req: AgentRequest;
  profile: ProfileEntry;
  timer: ReturnType<typeof setTimeout>;
}

interface StartingSession {
  sessionId: string;
  keyName: string;
  profileId: string;
  sock: HostSocket;
  cancelled: boolean;
}

interface ActiveSession {
  sessionId: string;
  keyName: string;
  profileId: string;
  profileName: string;
  channel: DesktopChannel;
  proxy: DesktopProxy;
  guard: DesktopGuard;
  site?: string;
  needsYou: boolean;
  sendQueue: Promise<void>;
  enqueueSend(plain: DesktopPlaintext): Promise<void>;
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
  let downloadsDir = '';
  let allowPrivate = false;
  let askEveryConnect = false;
  let allowedKeys = new Set<string>();
  const seenAgentKeys = new Set<string>();
  let registry: ProfileRegistry | null = null;

  let socket: HostSocket | null = null;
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

  const emitProfiles = (): void => {
    if (!registry) return;
    emit({ t: 'profiles', profiles: registry.listProfiles() });
  };

  const emitIdleStatus = (): void => {
    emit({ t: 'status', state: wsOpen ? 'ready' : 'offline' });
  };

  const emitAgentStatus = (session: ActiveSession): void => {
    emit({
      t: 'status',
      state: session.needsYou ? 'needs_you' : 'agent',
      agent: {
        keyName: session.keyName,
        profileId: session.profileId,
        profileName: session.profileName,
        ...(session.site ? { site: session.site } : {}),
      },
    });
  };

  const clearPendingApproval = (): PendingApproval | null => {
    const p = pendingApproval;
    if (!p) return null;
    clearTimeout(p.timer);
    pendingApproval = null;
    emit({ t: 'approval_closed', sessionId: p.req.sessionId });
    return p;
  };

  const cancelStartingSession = (notifyEnd: boolean): boolean => {
    const st = startingSession;
    if (!st) return false;
    st.cancelled = true;
    startingSession = null;
    if (notifyEnd) {
      sendRelay({ t: 'end', sessionId: st.sessionId, error: 'desktop_stopped' });
    }
    return true;
  };

  const stopActiveSession = async (reason: DesktopError, notifyRelay: boolean): Promise<void> => {
    const session = activeSession;
    if (!session) return;
    activeSession = null;
    session.guard.dispose();
    session.proxy.close(reason);
    // Flush any encrypted error replies queued by proxy.close(reason) before sending relay `end`.
    await session.sendQueue;
    if (notifyRelay) {
      sendRelay({ t: 'end', sessionId: session.sessionId, error: reason });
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

  /**
   * Starts ordinary Chrome on a profile. Call it in the browser queue. It always continues where it left off: otherwise
   * Chrome drops the sign-ins that last until it closes, and they must survive the restart for an agent.
   */
  const startOrdinary = async (profileId: string): Promise<{ error: string } | null> => {
    const match = findBrowser();
    if (!match) return { error: 'chrome_missing' };
    try {
      const launched = await launchOrdinary({
        browserPath: match.path,
        profileDir: registry!.profileDir(profileId),
        restoreTabs: !ordinary.has(profileId),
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
      if (quitting || activeSession?.profileId === profileId || startingSession?.profileId === profileId) return null;
      const controlled = browsers.get(profileId);
      if (controlled) {
        browsers.delete(profileId);
        await controlled.close();
      }
      return startOrdinary(profileId);
    });

  const profileCdp = (id: string) =>
    activeSession?.profileId === id ? activeSession.proxy.engine() : browsers.get(id)?.cdp ?? null;

  /** Runs a cookie task on a profile. Ordinary Chrome holds the profile, so it is closed for it and opened again. */
  const withProfileFree = <T>(profileId: string, fn: () => Promise<T>): Promise<T> =>
    inBrowserQueue(async () => {
      const reopen = ordinary.has(profileId);
      if (!browsers.has(profileId)) await closeOrdinary(profileId);
      try {
        return await fn();
      } finally {
        if (reopen && !quitting) await startOrdinary(profileId);
      }
    });

  const ensureChrome = (profile: ProfileEntry, keyName: string): Promise<LaunchedDesktopChrome | { error: string }> =>
    inBrowserQueue(async () => {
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
            if (activeSession?.profileId === profile.id) {
              void stopActiveSession('desktop_stopped', true);
            }
          }
        });
        if (restoreTabs) {
          emit({ t: 'activity', at: now(), text: `Restarted the ${profile.name} browser so ${keyName} can use it` });
        }
        emitProfiles();
        return launched;
      } catch (err) {
        return { error: errorText(err) };
      }
    });

  const startSession = async (req: AgentRequest, profile: ProfileEntry): Promise<void> => {
    if (!socket || !wsOpen || quitting) return;
    const starting: StartingSession = {
      sessionId: req.sessionId,
      keyName: req.keyName,
      profileId: profile.id,
      sock: socket,
      cancelled: false,
    };
    startingSession = starting;
    const aborted = () => starting.cancelled || socket !== starting.sock || quitting || !wsOpen;

    try {
      const browser = await ensureChrome(profile, req.keyName);
      if (aborted()) return;
      if ('error' in browser) {
        const detail = browser.error === 'chrome_missing' ? undefined : browser.error;
        sendRelay({
          t: 'refuse',
          sessionId: req.sessionId,
          error: 'chrome_missing',
          ...(detail ? { detail } : {}),
        });
        emit({ t: 'error', error: 'chrome_missing', ...(detail ? { detail } : {}) });
        return;
      }

      let channel: DesktopChannel;
      let hello: Uint8Array;
      try {
        ({ channel, hello } = await desktopHandshakeAccept(privateKey!, req.agentPublicKey, req.sessionId));
      } catch {
        if (!aborted()) {
          sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: 'handshake failed' });
        }
        return;
      }

      if (aborted()) return;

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
        if (!aborted()) {
          sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: `browser setup failed: ${errorText(err)}` });
        }
        return;
      }
      if (aborted()) {
        proxy.close('desktop_stopped');
        return;
      }

      const session: ActiveSession = {
        sessionId: req.sessionId,
        keyName: req.keyName,
        profileId: profile.id,
        profileName: profile.name,
        channel,
        proxy,
        guard: null as unknown as DesktopGuard,
        needsYou: false,
        sendQueue: Promise.resolve(),
        enqueueSend(plain: DesktopPlaintext): Promise<void> {
          const next = session.sendQueue
            .then(async () => {
              if (!socket || !wsOpen) return;
              const chunks = await channel.seal(enc.encode(JSON.stringify(plain)));
              for (const chunk of chunks) {
                socket.send(chunk);
              }
            })
            .catch(() => {
              // Socket closed mid-send; teardown handles cleanup.
            });
          session.sendQueue = next;
          return next;
        },
      };

      proxy.onToAgent((cdpMsg) => {
        void session.enqueueSend({ k: 'cdp', m: cdpMsg });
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
          void session.enqueueSend({ k: 'event', ...ev });
        },
      });

      activeSession = session;
      sendRelay({ t: 'accept', sessionId: req.sessionId });
      // The hello (our fresh key for this session) is the first binary frame, before any encrypted chunk.
      socket!.send(hello);
      emitAgentStatus(session);
      emit({ t: 'activity', at: now(), text: `${req.keyName} connected (${profile.name})` });
      emitProfiles();
    } finally {
      if (startingSession === starting) startingSession = null;
    }
  };

  const handleAgentRequest = (req: AgentRequest): void => {
    // An agent key is single-use: the same one again is a recorded `agent` frame replayed by the relay.
    if (seenAgentKeys.has(req.agentPublicKey)) {
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied', detail: 'agent key already used' });
      return;
    }
    seenAgentKeys.add(req.agentPublicKey);
    if (seenAgentKeys.size > SEEN_AGENT_KEYS_MAX) {
      seenAgentKeys.delete(seenAgentKeys.values().next().value!);
    }

    if (activeSession || pendingApproval || startingSession) {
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

    if (allowedKeys.has(allowedKeyOf(req.keyId, profile.id)) && !askEveryConnect) {
      void startSession(req, profile);
      return;
    }

    const timer = setTimeout(() => {
      if (pendingApproval?.req.sessionId !== req.sessionId) return;
      clearPendingApproval();
      sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_not_approved' });
      emit({ t: 'activity', at: now(), text: `Approval timed out for ${req.keyName}` });
    }, DESKTOP_LIMITS.approvalMs);

    pendingApproval = { req, profile, timer };
    emit({
      t: 'approve_request',
      sessionId: req.sessionId,
      keyId: req.keyId,
      keyName: req.keyName,
      keyHint: req.keyHint,
      profileId: profile.id,
      profileName: profile.name,
    });
  };

  const handleBinaryFromRelay = async (chunk: Uint8Array): Promise<void> => {
    const session = activeSession;
    if (!session) return;
    const opened = await session.channel.open(chunk);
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
    const sock = connectSocket(url, [DESKTOP_SUBPROTOCOL, `${DESKTOP_TOKEN_PREFIX}${desktopToken}`]);
    socket = sock;

    sock.onOpen(() => {
      wsOpen = true;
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
        if (pendingApproval?.req.sessionId === parsed.sessionId) {
          clearPendingApproval();
        } else if (startingSession?.sessionId === parsed.sessionId) {
          cancelStartingSession(false);
        } else if (activeSession?.sessionId === parsed.sessionId) {
          void stopActiveSession('desktop_stopped', false);
          emit({ t: 'activity', at: now(), text: `Agent disconnected (${parsed.reason})` });
        }
      }
    });

    sock.onClose((code) => {
      if (socket !== sock) return;
      socket = null;
      wsOpen = false;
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
      clearPendingApproval();
      cancelStartingSession(true);
      await stopActiveSession('desktop_stopped', true);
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
      } catch {
        emit({ t: 'error', error: 'auth_revoked', detail: 'invalid private key' });
        return;
      }
      relayUrl = msg.relayUrl;
      desktopToken = msg.desktopToken;
      downloadsDir = msg.downloadsDir;
      allowPrivate = msg.allowPrivate;
      askEveryConnect = msg.askEveryConnect;
      allowedKeys = allowedKeySet(msg.allowedKeys);
      registry = createProfileRegistry(msg.profilesDir, {
        isActive: (id) => activeSession?.profileId === id || browsers.has(id) || ordinary.has(id),
      });
      started = true;
      emitProfiles();
      connect();
      return;
    }

    if (!registry) return;

    switch (msg.t) {
      case 'approve': {
        if (!pendingApproval || pendingApproval.req.sessionId !== msg.sessionId) return;
        const { req, profile } = clearPendingApproval()!;
        if (msg.decision === 'deny') {
          sendRelay({ t: 'refuse', sessionId: req.sessionId, error: 'desktop_denied' });
          return;
        }
        if (msg.decision === 'always') {
          allowedKeys.add(allowedKeyOf(req.keyId, profile.id));
          emit({
            t: 'always_allowed',
            keyId: req.keyId,
            keyHint: req.keyHint,
            keyName: req.keyName,
            profileId: profile.id,
            profileName: profile.name,
          });
        }
        void startSession(req, profile);
        return;
      }

      case 'stop_agent': {
        const pending = clearPendingApproval();
        if (pending) {
          sendRelay({ t: 'refuse', sessionId: pending.req.sessionId, error: 'desktop_stopped' });
        }
        if (cancelStartingSession(true)) {
          emit({ t: 'activity', at: now(), text: 'Agent stopped' });
        }
        if (activeSession) {
          await stopActiveSession('desktop_stopped', true);
          emit({ t: 'activity', at: now(), text: 'Agent stopped' });
        }
        return;
      }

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

      case 'settings': {
        allowPrivate = msg.allowPrivate;
        askEveryConnect = msg.askEveryConnect;
        allowedKeys = allowedKeySet(msg.allowedKeys);
        return;
      }
    }
  };

  let lineQueue = Promise.resolve();
  rl.on('line', (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    const parsed = parseAppToSidecar(trimmed);
    if (!parsed) return;
    lineQueue = lineQueue.then(() => handleAppMessage(parsed));
  });

  rl.on('close', () => {
    lineQueue = lineQueue.then(() => shutdown());
  });

  return done;
}
