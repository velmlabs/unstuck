// CDP proxy between a remote agent and local Chrome over PipeCdp:
// filters commands, checks navigation/target URLs, remaps command ids so engine and agent
// traffic never collide, isolates engine sessions, and supports per-target command holds.
//
// Two-session Fetch.enable chaining note:
// The live-Chrome spike in engine/test/desktop/fetch-chain.spike.test.ts (runnable with
// UNSTUCK_SPIKE=1) attaches two separate sessions (engine + agent) to the same target,
// enables Fetch on both, and verifies that both interceptors see Fetch.requestPaused along
// with the exact observed order. If a target Chrome build does not chain Fetch across
// sessions, the fallback is Network.requestWillBeSent + Page.stopLoading.
import type { CdpClient } from '@velmlabs/unstuck-core';
import type { DesktopError } from '@velmlabs/unstuck-protocol';
import { blockedUrl, type Lookup } from '../browser/network-guard';
import { filterCommand, type CdpCommand } from './filter';
import type { PipeCdp } from './pipe-cdp';

const CDP_DENIED_CODE = -32000;

export interface EngineCdp extends CdpClient {
  attach(targetId: string): Promise<CdpClient>;
}

export interface DesktopProxyOptions {
  chrome: PipeCdp;
  downloadsDir: string;
  allowPrivate: boolean;
  lookup?: Lookup;
}

export interface DesktopProxy {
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

function isHoldableMethod(method: string): boolean {
  return method.startsWith('Input.') || method === 'Page.navigate' || method === 'Runtime.evaluate';
}

function errorReply(id: number, message: string, sessionId?: string): object {
  const error = { code: CDP_DENIED_CODE, message };
  return sessionId !== undefined ? { id, sessionId, error } : { id, error };
}

export function createDesktopProxy(o: DesktopProxyOptions): DesktopProxy {
  const { chrome, downloadsDir, allowPrivate, lookup } = o;

  let nextProxyId = 1;
  let closed = false;
  let closeReason: DesktopError = 'desktop_stopped';

  const toAgentHandlers = new Set<(msg: object) => void>();
  const beforeAgentCommandHandlers = new Set<(info: { targetId: string; method: string; sessionId: string }) => void>();
  const pendingAgent = new Map<number, PendingAgentEntry>();
  const pendingEngine = new Map<number, PendingEngineEntry>();
  const agentSessions = new Map<string, string>(); // sessionId -> targetId
  const engineSessions = new Map<string, CdpEventHub>();
  const pendingEngineAttaches = new Map<string, number>(); // targetId -> count
  const bufferedAttachedEvents = new Map<string, any[]>(); // targetId -> buffered Target.attachedToTarget events
  const heldTargets = new Set<string>();
  const heldQueues = new Map<string, CdpCommand[]>();

  const browserHub = createEventHub();

  const emitToAgent = (msg: object) => {
    for (const h of [...toAgentHandlers]) h(msg);
  };

  const deliverBrowserAttached = (ev: any) => {
    const childSid = ev.params?.sessionId;
    const childTid = ev.params?.targetInfo?.targetId;
    if (typeof childSid === 'string' && typeof childTid === 'string') {
      agentSessions.set(childSid, childTid);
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

  const handleChromeMessage = (msg: any) => {
    if (!msg || typeof msg !== 'object') return;

    // Command response
    if (typeof msg.id === 'number') {
      const eng = pendingEngine.get(msg.id);
      if (eng) {
        pendingEngine.delete(msg.id);
        if (eng.attach) {
          if (!msg.error && typeof msg.result?.sessionId === 'string') {
            engineSessions.set(msg.result.sessionId, eng.attach.hub);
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
          agentSessions.set(msg.result.sessionId, agent.params.targetId);
        } else if (
          agent.method === 'Target.detachFromTarget' &&
          !msg.error &&
          typeof agent.params?.sessionId === 'string'
        ) {
          agentSessions.delete(agent.params.sessionId);
        }
        emitToAgent({ ...msg, id: agent.agentId });
      }
      return;
    }

    // Event
    if (typeof msg.method !== 'string') return;

    // Session-scoped event
    if (typeof msg.sessionId === 'string') {
      const engHub = engineSessions.get(msg.sessionId);
      if (engHub) {
        engHub.emit(msg.method, msg.params);
        return;
      }
      if (agentSessions.has(msg.sessionId)) {
        if (
          msg.method === 'Target.attachedToTarget' &&
          typeof msg.params?.sessionId === 'string' &&
          typeof msg.params?.targetInfo?.targetId === 'string'
        ) {
          agentSessions.set(msg.params.sessionId, msg.params.targetInfo.targetId);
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
          agentSessions.set(childSid, childTid);
        }
      }
    } else if (msg.method === 'Target.detachedFromTarget') {
      const sid = msg.params?.sessionId;
      if (typeof sid === 'string') {
        const engHub = engineSessions.get(sid);
        if (engHub) {
          engineSessions.delete(sid);
          for (const [id, entry] of [...pendingEngine]) {
            if (entry.sessionId === sid) {
              pendingEngine.delete(id);
              entry.reject(new Error('detached'));
            }
          }
          engHub.fireClose('detached');
          return;
        }
        agentSessions.delete(sid);
      }
    }

    browserHub.emit(msg.method, msg.params);
    emitToAgent(msg);
  };

  const unsubChromeMessage = chrome.onMessage(handleChromeMessage);
  const unsubChromeClose = chrome.onClose(() => close('desktop_stopped'));

  const close = (reason: DesktopError): void => {
    if (closed) return;
    closed = true;
    closeReason = reason;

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

    for (const hub of engineSessions.values()) {
      hub.fireClose(reason);
    }
    engineSessions.clear();

    browserHub.fireClose(reason);
  };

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
      return {
        send: <T = unknown>(method: string, params?: object) => sendEngineCommand<T>(method, params, sessionId),
        on: (event, handler) => hub.on(event, handler),
        onClose: (handler) => hub.onClose(handler),
      };
    },
  };

  const fromAgent = async (raw: object): Promise<void> => {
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

    if (sessionId !== undefined && engineSessions.has(sessionId)) {
      emitToAgent(errorReply(cmd.id, `not allowed by Unstuck Desktop: ${cmd.method}`, sessionId));
      return;
    }

    const filtered = filterCommand(cmd, { downloadsDir });
    if (!filtered.allow) {
      emitToAgent(errorReply(cmd.id, filtered.error.message, sessionId));
      return;
    }

    const out = filtered.msg;
    if (out.method === 'Page.navigate' || out.method === 'Target.createTarget') {
      const url = out.params?.url;
      const blocked = typeof url !== 'string' || (await blockedUrl(url, { allowPrivate, lookup }));
      if (closed) {
        emitToAgent(errorReply(out.id, closeReason, sessionId));
        return;
      }
      if (blocked) {
        emitToAgent(errorReply(out.id, `not allowed by Unstuck Desktop: ${out.method}`, sessionId));
        return;
      }
    }

    if (sessionId !== undefined && isHoldableMethod(out.method)) {
      const targetId = agentSessions.get(sessionId);
      if (targetId !== undefined) {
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

  return {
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
    close,
  };
}
