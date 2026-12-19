// Network guard for every target an agent can use on Unstuck Desktop. The engine opens its own session on the browser
// target and auto-attaches (flat, waiting for the debugger) to every page, and through each page to its iframes and
// workers, enabling Fetch on each before it runs. Each request is paused and judged at request time: non-web schemes
// are refused, and so are hosts that are or resolve to loopback, private, link-local or reserved addresses, unless the
// user allows the local network (read live, so a settings change applies at once). These sessions are separate from
// the agent's, so the agent's own Fetch interception chains after the guard's.
//
// Limits (documented, not fixable from CDP):
// - DNS rebinding: the guard resolves the name when the request is paused and Chrome resolves it again when it
//   connects; a name with a zero TTL that answers public then private can slip between the two lookups.
// - WebSockets are not paused by Fetch. The guard watches Network.webSocketCreated and closes the tab (or worker's tab)
//   that opens one to a private host, but bytes exchanged before the tab closes can be read by the page.
import type { CdpClient } from '@velmlabs/unstuck-core';
import { blockedHost, blockedUrl, guardNetwork, type Lookup } from '../browser/network-guard';
import type { EngineCdp } from './proxy';

/** Target types that make network requests of their own. */
const FETCH_TYPES: ReadonlySet<string> = new Set(['page', 'iframe', 'worker', 'service_worker', 'shared_worker']);
/** Target types whose own children (OOPIF iframes, dedicated workers) must be auto-attached too. */
const PARENT_TYPES: ReadonlySet<string> = new Set(['page', 'iframe']);

export interface NetworkGuardOptions {
  engine: EngineCdp;
  allowPrivate: () => boolean;
  lookup?: Lookup;
  onBlock?: (host: string) => void;
}

export interface NetworkGuard {
  dispose(): void;
}

interface AttachedParams {
  sessionId: string;
  targetInfo: { targetId: string; type: string };
  waitingForDebugger?: boolean;
}

const noop = () => {};

export async function attachNetworkGuard(o: NetworkGuardOptions): Promise<NetworkGuard> {
  const { engine, lookup } = o;
  let disposed = false;
  const unsubs: Array<() => void> = [];
  const onBlock = o.onBlock ?? noop;

  const isBlocked = (u: URL): Promise<boolean> =>
    o.allowPrivate() ? Promise.resolve(false) : blockedHost(u.hostname, lookup);

  const guardTarget = async (p: AttachedParams, rootTargetId: string): Promise<void> => {
    const cdp = engine.session(p.sessionId);
    if (!cdp || disposed) return;
    const type = p.targetInfo.type;
    const targetId = p.targetInfo.targetId;
    if (PARENT_TYPES.has(type)) {
      const childRoot = type === 'page' ? targetId : rootTargetId;
      unsubs.push(cdp.on('Target.attachedToTarget', (child: AttachedParams) => void guardTarget(child, childRoot)));
    }
    if (FETCH_TYPES.has(type)) {
      await guardNetwork(cdp, { isBlocked, onBlock }).catch(noop);
      unsubs.push(
        cdp.on('Network.webSocketCreated', (ev: { url?: string }) => {
          if (disposed || typeof ev?.url !== 'string') return;
          void blockedUrl(ev.url, { allowPrivate: o.allowPrivate(), lookup }).then((blocked) => {
            if (!blocked || disposed) return;
            onBlock(safeHost(ev.url!));
            void engine.send('Target.closeTarget', { targetId: rootTargetId }).catch(noop);
          });
        }),
      );
      await cdp.send('Network.enable').catch(noop);
    }
    if (PARENT_TYPES.has(type)) {
      await cdp.send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true }).catch(noop);
    }
    if (p.waitingForDebugger) await cdp.send('Runtime.runIfWaitingForDebugger').catch(noop);
  };

  const { targetInfo } = await engine.send<{ targetInfo: { targetId: string } }>('Target.getTargetInfo');
  const browser: CdpClient = await engine.attach(targetInfo.targetId);
  unsubs.push(
    browser.on('Target.attachedToTarget', (p: AttachedParams) => void guardTarget(p, p.targetInfo.targetId)),
  );
  await browser.send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });

  return {
    dispose(): void {
      if (disposed) return;
      disposed = true;
      for (const u of unsubs) u();
      unsubs.length = 0;
    },
  };
}

function safeHost(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return url;
  }
}
