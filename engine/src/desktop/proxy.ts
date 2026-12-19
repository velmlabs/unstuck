// CDP proxy between a remote agent and local Chrome over PipeCdp:
// filters commands, checks URL-bearing commands for private hosts, remaps command ids so engine and agent
// traffic never collide, isolates engine sessions (and the sessions Chrome auto-attaches under them), holds every
// non-read-only agent command to a tab (and its iframes) while a human check is pending, and on close detaches
// every session it opened so nothing the agent left behind (paused requests, auto-attach) outlives it.
//
// Two-session Fetch.enable chaining note:
// The engine's network guard (./net-guard) and the agent's own Fetch.enable (Playwright route(), Puppeteer request
// interception) run on separate sessions of the same target; Chrome chains both interceptors. The live-Chrome tests in
// engine/test/desktop/fetch-chain.spike.test.ts (UNSTUCK_SPIKE=1) and engine/test/desktop/live.test.ts prove it.
import type { CdpClient } from '@velmlabs/unstuck-core';
import type { DesktopError } from '@velmlabs/unstuck-protocol';
import { blockedUrl, type Lookup } from '../browser/network-guard';
import { filterCommand, type CdpCommand } from './filter';
import { attachNetworkGuard, type NetworkGuard } from './net-guard';
import type { PipeCdp } from './pipe-cdp';

const CDP_DENIED_CODE = -32000;
const MAX_TARGET_DEPTH = 32;

export interface EngineCdp extends CdpClient {
  attach(targetId: string): Promise<CdpClient>;
  /** The client of an engine session Chrome auto-attached under another engine session (from Target.attachedToTarget). */
  session(sessionId: string): CdpClient | undefined;
}

export interface DesktopProxyOptions {
  chrome: PipeCdp;
  downloadsDir: string;
  /** Whether the agent may reach private addresses; a getter so a settings change applies to the running session. */
  allowPrivate: boolean | (() => boolean);
  lookup?: Lookup;
}

export interface DesktopProxy {
  /** Sends the agent's downloads to downloadsDir and starts the network guard on every target. Call before the agent connects. */
  prepare(): Promise<void>;
  fromAgent(msg: object): Promise<void>;
  onToAgent(h: (msg: object) => void): () => void;
  onBeforeAgentCommand?(h: (info: { targetId: string; method: string; sessionId: string }) => void): () => void;
  engine(): EngineCdp;
  hold(targetId: string): void;
  release(targetId: string): void;
  failHeld(targetId: string, error: string): void;
  close(reason: DesktopError): void;
}

interface PendingAgentEntry {
  agentId: number;
  method: string;
  params?: any;
  sessionId?: string;
}

interface PendingEngineAttach {
  targetId: string;
  hub: CdpEventHub;
}

interface PendingEngineEntry {
  resolve: (result: any) => void;
  reject: (err: Error) => void;
  sessionId?: string;
  attach?: PendingEngineAttach;
}

interface SessionInfo {
  targetId: string;
  /** Session the target was auto-attached under (flat child session); undefined for root-level sessions. */
  parent?: string;
}

interface EngineSessionInfo extends SessionInfo {
  hub: CdpEventHub;
}

interface CdpEventHub {
  on(event: string, handler: (params: any) => void): () => void;
  onClose(handler: (reason: string) => void): () => void;
  emit(event: string, params: any): void;
  arm(): void;
  fireClose(reason: string): void;
}

function createEventHub(bufferEarly = false): CdpEventHub {
  const listeners = new Map<string, Set<(params: any) => void>>();
  const closeHandlers = new Set<(reason: string) => void>();
  let earlyEvents: Array<{ event: string; params: any }> | null = bufferEarly ? [] : null;
  let closed = false;
  let reason = '';

  return {
    on(event, handler) {
      let set = listeners.get(event);
      if (!set) {
        set = new Set();
        listeners.set(event, set);
      }
      set.add(handler);
      if (earlyEvents && earlyEvents.length > 0) {
        const remaining: Array<{ event: string; params: any }> = [];
        for (const item of earlyEvents) {
          if (item.event === event) handler(item.params);
          else remaining.push(item);
        }
        earlyEvents = remaining;
      }
      return () => {
        set!.delete(handler);
      };
    },
    onClose(handler) {
      if (closed) {
        handler(reason);
        return () => {};
      }
      closeHandlers.add(handler);
      return () => {
        closeHandlers.delete(handler);
      };
    },
    emit(event, params) {
      const set = listeners.get(event);
      if (set && set.size > 0) {
        for (const h of [...set]) h(params);
      } else if (earlyEvents) {
        earlyEvents.push({ event, params });
      }
    },
    arm() {
      earlyEvents = null;
    },
    fireClose(r) {
      if (closed) return;
      closed = true;
      reason = r;
      earlyEvents = null;
      for (const h of [...closeHandlers]) h(r);
      closeHandlers.clear();
      listeners.clear();
    },
  };
}

// While a human check holds a tab, only these agent commands still reach it: they read the page, or keep the page and
// its frames loading (a challenge iframe that waits for the agent's debugger must still start), and cannot act on it.
const READ_ONLY_METHODS: ReadonlySet<string> = new Set([
  'Accessibility.getFullAXTree',
  'Accessibility.getPartialAXTree',
  'Accessibility.queryAXTree',
  'CSS.getComputedStyleForNode',
  'CSS.getMatchedStylesForNode',
  'DOM.describeNode',
  'DOM.getAttributes',
  'DOM.getBoxModel',
  'DOM.getContentQuads',
  'DOM.getDocument',
  'DOM.getFlattenedDocument',
  'DOM.getFrameOwner',
  'DOM.getNodeForLocation',
  'DOM.getOuterHTML',
  'DOM.querySelector',
  'DOM.querySelectorAll',
  'DOMSnapshot.captureSnapshot',
  'Fetch.continueWithAuth',
  'Network.getCookies',
  'Network.getResponseBody',
  'Page.captureScreenshot',
  'Page.getFrameTree',
  'Page.getLayoutMetrics',
  'Page.getNavigationHistory',
  'Page.getResourceTree',
  'Performance.getMetrics',
  'Runtime.releaseObject',
  'Runtime.releaseObjectGroup',
  'Runtime.runIfWaitingForDebugger',
  'Storage.getCookies',
  'Target.getTargetInfo',
  'Target.setAutoAttach',
]);

function isReadOnly(cmd: CdpCommand): boolean {
  const { method, params } = cmd;
  if (READ_ONLY_METHODS.has(method)) return true;
  if (method.endsWith('.enable') || method.endsWith('.disable')) return true;
  // A paused request may continue unchanged (else the page the person is solving hangs), never rewritten or fulfilled.
  if (method === 'Fetch.continueRequest' || method === 'Fetch.continueResponse') {
    return Object.keys(params ?? {}).every((k) => k === 'requestId' || k === 'interceptResponse');
  }
  return false;
}

/** Child target types whose root is the target of the session they were auto-attached under. */
function isChildType(type: unknown): boolean {
  return type === 'iframe' || type === 'worker';
}

const URL_CHECKED_METHODS: ReadonlySet<string> = new Set([
  'Page.navigate',
  'Target.createTarget',
  'Fetch.continueRequest',
  'Network.loadNetworkResource',
]);

function errorReply(id: number, message: string, sessionId?: string): object {
  const error = { code: CDP_DENIED_CODE, message };
  return sessionId !== undefined ? { id, sessionId, error } : { id, error };
}

export function createDesktopProxy(o: DesktopProxyOptions): DesktopProxy {
  const { chrome, downloadsDir, lookup } = o;
  const allowPrivateOpt = o.allowPrivate;
  const allowPrivate = typeof allowPrivateOpt === 'function' ? allowPrivateOpt : () => allowPrivateOpt;

  let nextProxyId = 1;
  let closed = false;
  let closeReason: DesktopError = 'desktop_stopped';
  let agentQueue: Promise<void> = Promise.resolve();
  let netGuard: NetworkGuard | null = null;

  const toAgentHandlers = new Set<(msg: object) => void>();
  const beforeAgentCommandHandlers = new Set<(info: { targetId: string; method: string; sessionId: string }) => void>();
  const pendingAgent = new Map<number, PendingAgentEntry>();
  const pendingEngine = new Map<number, PendingEngineEntry>();
  const agentSessions = new Map<string, SessionInfo>();
  const engineSessions = new Map<string, EngineSessionInfo>();
  const targetParent = new Map<string, string>(); // iframe/worker targetId -> targetId it lives in
  const pendingEngineAttaches = new Map<string, number>(); // targetId -> count
  const bufferedAttachedEvents = new Map<string, any[]>(); // targetId -> buffered Target.attachedToTarget events
  const heldTargets = new Set<string>();
  const heldQueues = new Map<string, CdpCommand[]>();

  const browserHub = createEventHub();

  const emitToAgent = (msg: object) => {
    for (const h of [...toAgentHandlers]) h(msg);
  };

  const rootOf = (targetId: string): string => {
    let t = targetId;
    for (let i = 0; i < MAX_TARGET_DEPTH; i++) {
      const parent = targetParent.get(t);
      if (parent === undefined) break;
      t = parent;
    }
    return t;
  };

  /** Records a flat child session's parent target (from a session-scoped Target.attachedToTarget). */
  const noteChildTarget = (parentTargetId: string | undefined, params: any): void => {
    const childTid = params?.targetInfo?.targetId;
    if (parentTargetId !== undefined && typeof childTid === 'string' && isChildType(params?.targetInfo?.type)) {
      targetParent.set(childTid, parentTargetId);
    }
  };

  const deliverBrowserAttached = (ev: any) => {
    const childSid = ev.params?.sessionId;
    const childTid = ev.params?.targetInfo?.targetId;
    if (typeof childSid === 'string' && typeof childTid === 'string') {
      agentSessions.set(childSid, { targetId: childTid });
    }
    browserHub.emit(ev.method, ev.params);
    emitToAgent(ev);
  };

  const finishEngineAttach = (targetId: string, engineSessionId?: string) => {
    const remaining = (pendingEngineAttaches.get(targetId) ?? 1) - 1;
    if (remaining <= 0) pendingEngineAttaches.delete(targetId);
    else pendingEngineAttaches.set(targetId, remaining);

    const buffered = bufferedAttachedEvents.get(targetId);
    if (!buffered) return;

    const kept =
      engineSessionId !== undefined
        ? buffered.filter((ev) => ev.params?.sessionId !== engineSessionId)
        : buffered;

    if (remaining <= 0) {
      bufferedAttachedEvents.delete(targetId);
      for (const ev of kept) deliverBrowserAttached(ev);
    } else {
      bufferedAttachedEvents.set(targetId, kept);
    }
  };

  const forwardAgentCommand = (cmd: CdpCommand) => {
    const proxyId = nextProxyId++;
    pendingAgent.set(proxyId, {
      agentId: cmd.id,
      method: cmd.method,
      params: cmd.params,
      sessionId: cmd.sessionId,
    });
    try {
      chrome.send({ ...cmd, id: proxyId });
    } catch {
      pendingAgent.delete(proxyId);
      emitToAgent(errorReply(cmd.id, closeReason, cmd.sessionId));
    }
  };

  const sendEngineCommand = <T = unknown>(
    method: string,
    params?: object,
    sessionId?: string,
    attach?: PendingEngineAttach,
  ): Promise<T> => {
    if (closed) return Promise.reject(new Error(closeReason));
    if (sessionId !== undefined && !engineSessions.has(sessionId)) {
      return Promise.reject(new Error('detached'));
    }
    const proxyId = nextProxyId++;
    return new Promise<T>((resolve, reject) => {
      pendingEngine.set(proxyId, { resolve, reject, sessionId, attach });
      const msg: Record<string, unknown> = { id: proxyId, method };
      if (params !== undefined) msg.params = params;
      if (sessionId !== undefined) msg.sessionId = sessionId;
      try {
        chrome.send(msg);
      } catch (err) {
        pendingEngine.delete(proxyId);
        if (attach) finishEngineAttach(attach.targetId);
        reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  };

  const dropEngineSession = (sid: string, reason: string): void => {
    const info = engineSessions.get(sid);
    if (!info) return;
    engineSessions.delete(sid);
    for (const [id, entry] of [...pendingEngine]) {
      if (entry.sessionId === sid) {
        pendingEngine.delete(id);
        entry.reject(new Error('detached'));
      }
    }
    info.hub.fireClose(reason);
  };

  /** Fire-and-forget command whose answer nobody waits for (cleanup on close). */
  const sendRaw = (method: string, params: object, sessionId?: string): void => {
    try {
      chrome.send({ id: nextProxyId++, method, params, ...(sessionId !== undefined ? { sessionId } : {}) });
    } catch {
      // pipe already gone
    }
  };

  const replyToAgent = (agent: PendingAgentEntry, msg: any): void => {
    const reply = { ...msg, id: agent.agentId };
    // Every browser context the agent creates downloads into the app's folder too, before the agent can use it.
    if (agent.method === 'Target.createBrowserContext' && !msg.error && typeof msg.result?.browserContextId === 'string') {
      void sendEngineCommand('Browser.setDownloadBehavior', {
        behavior: 'allow',
        downloadPath: downloadsDir,
        browserContextId: msg.result.browserContextId,
        eventsEnabled: true,
      })
        .catch(() => {})
        .then(() => emitToAgent(reply));
      return;
    }
    emitToAgent(reply);
  };

  const handleChromeMessage = (msg: any) => {
    if (!msg || typeof msg !== 'object') return;

    // Command response
    if (typeof msg.id === 'number') {
      const eng = pendingEngine.get(msg.id);
      if (eng) {
        pendingEngine.delete(msg.id);
        if (eng.attach) {
          if (!msg.error && typeof msg.result?.sessionId === 'string') {
            engineSessions.set(msg.result.sessionId, { hub: eng.attach.hub, targetId: eng.attach.targetId });
            finishEngineAttach(eng.attach.targetId, msg.result.sessionId);
          } else {
            finishEngineAttach(eng.attach.targetId);
          }
        }
        if (msg.error) {
          eng.reject(new Error(msg.error.message ?? JSON.stringify(msg.error)));
        } else {
          eng.resolve(msg.result);
        }
        return;
      }

      const agent = pendingAgent.get(msg.id);
      if (agent) {
        pendingAgent.delete(msg.id);
        if (
          agent.method === 'Target.attachToTarget' &&
          !msg.error &&
          typeof msg.result?.sessionId === 'string' &&
          typeof agent.params?.targetId === 'string'
        ) {
          agentSessions.set(msg.result.sessionId, {
            targetId: agent.params.targetId,
            ...(agent.sessionId !== undefined ? { parent: agent.sessionId } : {}),
          });
        } else if (
          agent.method === 'Target.detachFromTarget' &&
          !msg.error &&
          typeof agent.params?.sessionId === 'string'
        ) {
          agentSessions.delete(agent.params.sessionId);
        }
        replyToAgent(agent, msg);
      }
      return;
    }

    // Event
    if (typeof msg.method !== 'string') return;

    if (msg.method === 'Target.targetDestroyed' && typeof msg.params?.targetId === 'string') {
      targetParent.delete(msg.params.targetId);
    }

    // Session-scoped event
    if (typeof msg.sessionId === 'string') {
      const eng = engineSessions.get(msg.sessionId);
      if (eng) {
        if (msg.method === 'Target.attachedToTarget' && typeof msg.params?.sessionId === 'string') {
          const childTid = msg.params.targetInfo?.targetId;
          noteChildTarget(eng.targetId, msg.params);
          engineSessions.set(msg.params.sessionId, {
            hub: createEventHub(),
            targetId: typeof childTid === 'string' ? childTid : '',
            parent: msg.sessionId,
          });
        } else if (msg.method === 'Target.detachedFromTarget' && typeof msg.params?.sessionId === 'string') {
          dropEngineSession(msg.params.sessionId, 'detached');
        }
        eng.hub.emit(msg.method, msg.params);
        return;
      }
      const agentInfo = agentSessions.get(msg.sessionId);
      if (agentInfo) {
        if (
          msg.method === 'Target.attachedToTarget' &&
          typeof msg.params?.sessionId === 'string' &&
          typeof msg.params?.targetInfo?.targetId === 'string'
        ) {
          noteChildTarget(agentInfo.targetId, msg.params);
          agentSessions.set(msg.params.sessionId, { targetId: msg.params.targetInfo.targetId, parent: msg.sessionId });
        } else if (msg.method === 'Target.detachedFromTarget' && typeof msg.params?.sessionId === 'string') {
          agentSessions.delete(msg.params.sessionId);
        }
        emitToAgent(msg);
      }
      return;
    }

    // Browser-level event
    if (msg.method === 'Target.attachedToTarget') {
      const childSid = msg.params?.sessionId;
      const childTid = msg.params?.targetInfo?.targetId;
      if (typeof childSid === 'string') {
        if (engineSessions.has(childSid)) {
          return;
        }
        if (typeof childTid === 'string' && (pendingEngineAttaches.get(childTid) ?? 0) > 0) {
          let list = bufferedAttachedEvents.get(childTid);
          if (!list) {
            list = [];
            bufferedAttachedEvents.set(childTid, list);
          }
          list.push(msg);
          return;
        }
        if (typeof childTid === 'string') {
          agentSessions.set(childSid, { targetId: childTid });
        }
      }
    } else if (msg.method === 'Target.detachedFromTarget') {
      const sid = msg.params?.sessionId;
      if (typeof sid === 'string') {
        if (engineSessions.has(sid)) {
          dropEngineSession(sid, 'detached');
          return;
        }
        agentSessions.delete(sid);
      }
    }

    browserHub.emit(msg.method, msg.params);
    emitToAgent(msg);
  };

  const unsubChromeMessage = chrome.onMessage(handleChromeMessage);
  const unsubChromeClose = chrome.onClose(() => shutdown('desktop_stopped', false));

  /** Detaches every session this proxy opened and resets the root session state the agent may have changed. */
  const cleanUpChrome = (): void => {
    for (const [sid, info] of agentSessions) {
      const parent = info.parent !== undefined && agentSessions.has(info.parent) ? info.parent : undefined;
      sendRaw('Target.detachFromTarget', { sessionId: sid }, parent);
    }
    for (const [sid, info] of engineSessions) {
      if (info.parent === undefined) sendRaw('Target.detachFromTarget', { sessionId: sid });
    }
    // The pipe's root session is shared with the next agent and the user's own browsing: an auto-attach left waiting
    // for a debugger would freeze every new tab, and a browser-level Fetch.enable would hang every request.
    sendRaw('Target.setAutoAttach', { autoAttach: false, waitForDebuggerOnStart: false, flatten: true });
    sendRaw('Target.setDiscoverTargets', { discover: false });
    sendRaw('Fetch.disable', {});
  };

  const shutdown = (reason: DesktopError, chromeAlive: boolean): void => {
    if (closed) return;
    if (chromeAlive) cleanUpChrome();
    closed = true;
    closeReason = reason;
    netGuard?.dispose();
    netGuard = null;

    unsubChromeMessage();
    unsubChromeClose();

    for (const entry of pendingAgent.values()) {
      emitToAgent(errorReply(entry.agentId, reason, entry.sessionId));
    }
    pendingAgent.clear();

    for (const queue of heldQueues.values()) {
      for (const cmd of queue) {
        emitToAgent(errorReply(cmd.id, reason, cmd.sessionId));
      }
    }
    heldQueues.clear();
    heldTargets.clear();

    for (const entry of pendingEngine.values()) {
      entry.attach?.hub.fireClose(reason);
      entry.reject(new Error(reason));
    }
    pendingEngine.clear();
    pendingEngineAttaches.clear();
    bufferedAttachedEvents.clear();

    for (const info of engineSessions.values()) {
      info.hub.fireClose(reason);
    }
    engineSessions.clear();
    agentSessions.clear();

    browserHub.fireClose(reason);
  };

  const clientFor = (sessionId: string, hub: CdpEventHub): CdpClient => ({
    send: <T = unknown>(method: string, params?: object) => sendEngineCommand<T>(method, params, sessionId),
    on: (event, handler) => hub.on(event, handler),
    onClose: (handler) => hub.onClose(handler),
  });

  const engineClient: EngineCdp = {
    send: <T = unknown>(method: string, params?: object) => sendEngineCommand<T>(method, params),
    on: (event, handler) => browserHub.on(event, handler),
    onClose: (handler) => browserHub.onClose(handler),
    attach: async (targetId: string): Promise<CdpClient> => {
      if (closed) throw new Error(closeReason);
      const hub = createEventHub(true);
      pendingEngineAttaches.set(targetId, (pendingEngineAttaches.get(targetId) ?? 0) + 1);
      const { sessionId } = await sendEngineCommand<{ sessionId: string }>(
        'Target.attachToTarget',
        { targetId, flatten: true },
        undefined,
        { targetId, hub },
      );
      setImmediate(() => hub.arm());
      return clientFor(sessionId, hub);
    },
    session: (sessionId: string): CdpClient | undefined => {
      const info = engineSessions.get(sessionId);
      return info ? clientFor(sessionId, info.hub) : undefined;
    },
  };

  const handleAgent = async (raw: object): Promise<void> => {
    if (!raw || typeof raw !== 'object') return;
    const msg = raw as Partial<CdpCommand>;
    if (typeof msg.id !== 'number') return;

    const sessionId = typeof msg.sessionId === 'string' ? msg.sessionId : undefined;
    if (closed) {
      emitToAgent(errorReply(msg.id, closeReason, sessionId));
      return;
    }

    if (typeof msg.method !== 'string') {
      emitToAgent(errorReply(msg.id, 'not allowed by Unstuck Desktop: ', sessionId));
      return;
    }

    const cmd: CdpCommand = {
      id: msg.id,
      method: msg.method,
      ...(msg.params !== undefined ? { params: msg.params } : {}),
      ...(sessionId !== undefined ? { sessionId } : {}),
    };

    const denied = () => emitToAgent(errorReply(cmd.id, `not allowed by Unstuck Desktop: ${cmd.method}`, sessionId));

    if (sessionId !== undefined && engineSessions.has(sessionId)) {
      denied();
      return;
    }
    // The agent may not detach the engine's guard sessions.
    if (cmd.method === 'Target.detachFromTarget' && engineSessions.has((cmd.params as any)?.sessionId)) {
      denied();
      return;
    }

    const filtered = filterCommand(cmd, { downloadsDir });
    if (!filtered.allow) {
      emitToAgent(errorReply(cmd.id, filtered.error.message, sessionId));
      return;
    }

    const out = filtered.msg;
    if (URL_CHECKED_METHODS.has(out.method)) {
      const url = out.params?.url;
      const optional = out.method === 'Fetch.continueRequest';
      if (!(optional && url === undefined)) {
        const blocked = typeof url !== 'string' || (await blockedUrl(url, { allowPrivate: allowPrivate(), lookup }));
        if (closed) {
          emitToAgent(errorReply(out.id, closeReason, sessionId));
          return;
        }
        if (blocked) {
          denied();
          return;
        }
      }
    }

    if (sessionId !== undefined && !isReadOnly(out)) {
      const info = agentSessions.get(sessionId);
      if (info !== undefined) {
        const targetId = rootOf(info.targetId);
        for (const h of [...beforeAgentCommandHandlers]) {
          h({ targetId, method: out.method, sessionId });
        }
        if (heldTargets.has(targetId)) {
          heldQueues.get(targetId)!.push(out);
          return;
        }
      }
    }

    forwardAgentCommand(out);
  };

  // Agent commands are handled one at a time, so an async URL check never lets a later command overtake it.
  const fromAgent = (raw: object): Promise<void> => {
    const next = agentQueue.then(() => handleAgent(raw));
    agentQueue = next.catch(() => {});
    return next;
  };

  const prepare = async (): Promise<void> => {
    // Downloads never land in the user's own Downloads folder.
    await sendEngineCommand('Browser.setDownloadBehavior', {
      behavior: 'allow',
      downloadPath: downloadsDir,
      eventsEnabled: true,
    });
    const guard = await attachNetworkGuard({ engine: engineClient, allowPrivate, lookup });
    if (closed) {
      guard.dispose();
      return;
    }
    netGuard = guard;
  };

  return {
    prepare,
    fromAgent,
    onToAgent(h: (msg: object) => void): () => void {
      toAgentHandlers.add(h);
      return () => {
        toAgentHandlers.delete(h);
      };
    },
    onBeforeAgentCommand(h: (info: { targetId: string; method: string; sessionId: string }) => void): () => void {
      beforeAgentCommandHandlers.add(h);
      return () => {
        beforeAgentCommandHandlers.delete(h);
      };
    },
    engine: () => engineClient,
    hold(targetId: string): void {
      heldTargets.add(targetId);
      if (!heldQueues.has(targetId)) {
        heldQueues.set(targetId, []);
      }
    },
    release(targetId: string): void {
      heldTargets.delete(targetId);
      const queue = heldQueues.get(targetId);
      heldQueues.delete(targetId);
      if (!queue || closed) return;
      for (const cmd of queue) {
        forwardAgentCommand(cmd);
      }
    },
    failHeld(targetId: string, error: string): void {
      heldTargets.delete(targetId);
      const queue = heldQueues.get(targetId);
      heldQueues.delete(targetId);
      if (!queue) return;
      for (const cmd of queue) {
        emitToAgent(errorReply(cmd.id, error, cmd.sessionId));
      }
    },
    close: (reason: DesktopError) => shutdown(reason, true),
  };
}
