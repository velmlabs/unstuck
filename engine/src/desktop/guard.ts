// Desktop guard: watches every page target on a DesktopProxy, holds targets when a human check
// appears, opens a relay takeover as the agent's credential (sending phone alerts at once),
// notifies desktop UI and the remote agent, and enforces the hourly person-check limit.
import {
  alertKindOf,
  type AlertKind,
  type CheckKind,
  type HumanCheck,
  type TakeoverResult,
} from '@velmlabs/unstuck-protocol';
import {
  CLOUD_API_URL,
  createCloudAlerter,
  createEngine,
  createMemorySessionStore,
  createRateLimiter,
  createRelayTransport,
  detectHumanCheck,
  reasonFor,
  sendTakeoverAlert,
  trackMainDocument,
  type CdpClient,
  type CloudAlerter,
  type DocResponse,
  type Engine,
  type Transport,
} from '@velmlabs/unstuck-core';
import type { DesktopProxy } from './proxy';

const DEFAULT_SCOPE: readonly CheckKind[] = ['challenge', 'approval'];

export interface DesktopTakeoverRequest {
  cdp: CdpClient;
  targetId: string;
  check: HumanCheck;
  credential: string;
  relayUrl: string;
  viewerBase: string;
  reason: string;
  site: string;
  kind: AlertKind;
  mode?: 'control' | 'approval';
  onLink(info: { sessionId: string; url: string }, control: { cancel(detail: string): void }): void;
}

export type DesktopTakeoverStarter = (req: DesktopTakeoverRequest) => Promise<TakeoverResult>;

export type DesktopDetector = (
  cdp: CdpClient,
  opts: { scope: readonly CheckKind[]; document: DocResponse | null; widgetGraceMs?: number },
) => Promise<HumanCheck | null>;

export interface AttachDesktopGuardOptions {
  proxy: DesktopProxy;
  credential: string;
  relayUrl: string;
  viewerBase: string;
  onNeedsYou(e: { site: string; kind: CheckKind; sessionId: string }): void;
  onResolved(e: { outcome: 'done' | 'failed' }): void;
  emitToAgent(ev: { name: 'human_check'; check: HumanCheck; viewerUrl?: string }): void;
  now?: () => number;
  apiBase?: string;
  maxRescuesPerHour?: number;
  widgetGraceMs?: number;
  scope?: readonly CheckKind[];
  startTakeover?: DesktopTakeoverStarter;
  detect?: DesktopDetector;
  transport?: Transport;
  alerter?: CloudAlerter;
}

export interface DesktopGuard {
  done(): void;
  cantSolve(): void;
  dispose(): void;
}

interface TargetState {
  targetId: string;
  cdp: CdpClient;
  tracker: { last(): DocResponse | null; stop(): void };
  unsubs: Array<() => void>;
  needsPreInputCheck: boolean;
  heldForPreInput: boolean;
  checking: Promise<HumanCheck | null> | null;
}

interface ActiveCheck {
  targetId: string;
  target: TargetState;
  check: HumanCheck;
  settled: boolean;
  rechecking: boolean;
  control?: { cancel(detail: string): void };
}

export function attachDesktopGuard(o: AttachDesktopGuardOptions): DesktopGuard {
  const { proxy, credential, relayUrl, viewerBase } = o;
  const scope = o.scope ?? DEFAULT_SCOPE;
  const detect: DesktopDetector = o.detect ?? ((cdp, opts) => detectHumanCheck(cdp, opts));
  const limiter = createRateLimiter(createMemorySessionStore({ now: o.now }), {
    maxPerHour: o.maxRescuesPerHour,
    now: o.now,
  });

  let disposed = false;
  let defaultEngine: Engine | null = null;
  let defaultAlerter: CloudAlerter | null = null;

  const startTakeover: DesktopTakeoverStarter =
    o.startTakeover ??
    ((req) => {
      defaultEngine ??= createEngine({
        transport: o.transport ?? createRelayTransport({ url: relayUrl, agentKey: credential, viewerUrl: viewerBase }),
        now: o.now,
      });
      defaultAlerter ??=
        o.alerter ??
        createCloudAlerter({
          apiBase: o.apiBase ?? CLOUD_API_URL,
          apiKey: credential,
          now: o.now,
        });
      const alerter = defaultAlerter;
      return defaultEngine.takeover(req.cdp, {
        reason: req.reason,
        site: req.site,
        kind: req.kind,
        mode: req.mode,
        onLink(info, takeover) {
          sendTakeoverAlert(alerter, true, info, req.site, takeover);
          req.onLink({ sessionId: info.sessionId, url: info.url }, takeover);
        },
      });
    });

  const engine = proxy.engine();
  const attaching = new Set<string>();
  const targets = new Map<string, TargetState>();
  const activeChecks = new Map<string, ActiveCheck>();

  const currentActive = (): ActiveCheck | undefined => activeChecks.values().next().value;

  const settle = (active: ActiveCheck, outcome: 'done' | 'failed', cancelReason?: string): void => {
    active.settled = true;
    activeChecks.delete(active.targetId);
    active.target.needsPreInputCheck = false;
    active.target.heldForPreInput = false;
    if (cancelReason) active.control?.cancel(cancelReason);
    if (outcome === 'done') proxy.release(active.targetId);
    else proxy.failHeld(active.targetId, 'check_failed');
    o.onResolved({ outcome });
  };

  const runDetect = (target: TargetState): Promise<HumanCheck | null> =>
    detect(target.cdp, {
      scope,
      document: target.tracker.last(),
      widgetGraceMs: o.widgetGraceMs,
    });

  const recheckAndRelease = async (active: ActiveCheck, cancelReason?: string): Promise<void> => {
    if (active.rechecking) return;
    active.rechecking = true;
    try {
      const still = await runDetect(active.target);
      if (!active.settled && !disposed && !still) {
        settle(active, 'done', cancelReason);
      }
    } finally {
      active.rechecking = false;
    }
  };

  const runTakeover = async (active: ActiveCheck): Promise<void> => {
    const { target, check } = active;
    const req: DesktopTakeoverRequest = {
      cdp: target.cdp,
      targetId: target.targetId,
      check,
      credential,
      relayUrl,
      viewerBase,
      reason: reasonFor(check),
      site: check.site,
      kind: alertKindOf(check.kind),
      ...(check.kind === 'approval' ? { mode: 'approval' as const } : {}),
      onLink(info, control) {
        if (active.settled || disposed) {
          control.cancel('settled');
          return;
        }
        active.control = control;
        o.onNeedsYou({
          site: check.site,
          kind: check.kind as CheckKind,
          sessionId: info.sessionId,
        });
        o.emitToAgent({
          name: 'human_check',
          check,
          viewerUrl: info.url,
        });
      },
    };

    try {
      const res = await startTakeover(req);
      if (active.settled || disposed) return;
      if (res.status === 'resolved') {
        await recheckAndRelease(active);
      } else {
        settle(active, 'failed');
      }
    } catch {
      if (!active.settled && !disposed) {
        settle(active, 'failed');
      }
    }
  };

  const startCheck = async (target: TargetState, check: HumanCheck): Promise<void> => {
    if (!target.heldForPreInput) {
      proxy.hold(target.targetId);
      target.heldForPreInput = true;
    }

    const slot = await limiter.tryStart();
    if (disposed || !targets.has(target.targetId)) return;

    target.heldForPreInput = false;
    if (!slot.ok) {
      target.needsPreInputCheck = false;
      proxy.failHeld(target.targetId, 'check_failed');
      o.onResolved({ outcome: 'failed' });
      return;
    }

    const active: ActiveCheck = {
      targetId: target.targetId,
      target,
      check,
      settled: false,
      rechecking: false,
    };
    activeChecks.set(target.targetId, active);
    void runTakeover(active);
  };

  const checkTarget = (target: TargetState, clearPreInputOnClean: boolean): Promise<HumanCheck | null> => {
    if (disposed || activeChecks.has(target.targetId)) return Promise.resolve(null);
    if (target.checking) return target.checking;

    const p = (async () => {
      const check = await runDetect(target);
      if (disposed || !targets.has(target.targetId)) return null;
      if (check) {
        await startCheck(target, check);
        return check;
      }
      if (clearPreInputOnClean) {
        target.needsPreInputCheck = false;
      }
      if (target.heldForPreInput) {
        target.heldForPreInput = false;
        target.needsPreInputCheck = false;
        proxy.release(target.targetId);
      }
      return null;
    })().finally(() => {
      target.checking = null;
    });
    target.checking = p;
    return p;
  };

  const cleanupTarget = (targetId: string): void => {
    attaching.delete(targetId);
    const active = activeChecks.get(targetId);
    if (active) {
      settle(active, 'failed', 'target_closed');
    }
    const target = targets.get(targetId);
    if (!target) return;
    targets.delete(targetId);
    if (!active && target.heldForPreInput) {
      target.heldForPreInput = false;
      proxy.failHeld(targetId, 'check_failed');
    }
    target.tracker.stop();
    for (const unsub of target.unsubs) unsub();
    target.unsubs.length = 0;
  };

  const attachTarget = async (targetId: string): Promise<void> => {
    if (disposed || targets.has(targetId) || attaching.has(targetId)) return;
    attaching.add(targetId);
    try {
      const cdp = await engine.attach(targetId);
      if (disposed || !attaching.has(targetId)) return;

      await cdp.send('Page.enable');
      const tracker = await trackMainDocument(cdp);
      if (disposed || !attaching.has(targetId)) {
        tracker.stop();
        return;
      }

      const target: TargetState = {
        targetId,
        cdp,
        tracker,
        unsubs: [],
        needsPreInputCheck: true,
        heldForPreInput: false,
        checking: null,
      };
      targets.set(targetId, target);
      attaching.delete(targetId);

      target.unsubs.push(
        cdp.on('Page.loadEventFired', () => {
          target.needsPreInputCheck = true;
          void checkTarget(target, false);
        }),
        cdp.on('Page.navigatedWithinDocument', () => {
          target.needsPreInputCheck = true;
          void checkTarget(target, false);
        }),
        cdp.on('Page.frameNavigated', (p: { frame?: { parentId?: string } }) => {
          if (!p?.frame?.parentId) {
            target.needsPreInputCheck = true;
          }
        }),
        cdp.onClose(() => cleanupTarget(targetId)),
      );
    } catch {
      attaching.delete(targetId);
    }
  };

  const unsubCreated = engine.on(
    'Target.targetCreated',
    (p: { targetInfo?: { targetId?: string; type?: string } }) => {
      const info = p?.targetInfo;
      if (info?.type === 'page' && typeof info.targetId === 'string') {
        void attachTarget(info.targetId);
      }
    },
  );

  const unsubDestroyed = engine.on('Target.targetDestroyed', (p: { targetId?: string }) => {
    if (typeof p?.targetId === 'string') {
      cleanupTarget(p.targetId);
    }
  });

  const unsubBeforeCmd = proxy.onBeforeAgentCommand?.(({ targetId, method }) => {
    if (!method.startsWith('Input.')) return;
    const target = targets.get(targetId);
    if (!target || activeChecks.has(targetId)) return;
    if (!target.needsPreInputCheck && !target.checking) return;
    if (!target.heldForPreInput) {
      target.heldForPreInput = true;
      proxy.hold(targetId);
    }
    void checkTarget(target, true);
  });

  const noop = () => {};
  void engine.send('Target.setDiscoverTargets', { discover: true }).catch(noop);

  return {
    done(): void {
      const active = currentActive();
      if (!active) return;
      void recheckAndRelease(active, 'resolved_on_desktop');
    },
    cantSolve(): void {
      const active = currentActive();
      if (!active) return;
      settle(active, 'failed', 'cant_solve');
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      unsubCreated();
      unsubDestroyed();
      unsubBeforeCmd?.();
      for (const active of [...activeChecks.values()]) {
        active.settled = true;
        active.control?.cancel('disposed');
      }
      activeChecks.clear();
      for (const target of [...targets.values()]) {
        target.tracker.stop();
        for (const unsub of target.unsubs) unsub();
      }
      targets.clear();
      attaching.clear();
      if (defaultEngine) {
        const eng = defaultEngine;
        defaultEngine = null;
        void eng.close();
      }
    },
  };
}
