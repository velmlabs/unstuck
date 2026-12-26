// Entry for Workers and browsers (the workerd, worker and browser export conditions): everything runs in-process, so it
// never reaches Node built-ins or the engine binary. Deno and Bun load the Node entry and opt in with mode: 'in-process'.
// scripts/check-edge-graph.mjs proves that in CI.
import type { AskResult, TakeoverResult } from '@velmlabs/unstuck-protocol';
import { createMemorySessionStore, type SessionStore } from '@velmlabs/unstuck-core';
import { InProcessUnstuck } from './in-process';
import { createWrap } from './browser/wrap';
import type { WrapOptions, Wrapped } from './browser/options';
import { openRemoteBrowserTransport, type RemoteBrowser, type RemoteBrowserOptions, type RemoteBrowserTransport } from './desktop';
import { connectComputer, type ComputerOptions, type RemoteComputer } from './computer';
import { UnstuckConfigError } from './errors';
import { hideDeviceKey, validateOptions, type AskOptions, type TakeoverOptions, type UnstuckOptions } from './options';

export type { UnstuckOptions, TakeoverLink, TakeoverOptions, AskOptions } from './options';
export { UnstuckError, UnstuckEngineError, UnstuckConfigError, UnstuckRescueError, UnstuckDesktopError } from './errors';
export type { RemoteBrowser, RemoteBrowserOptions, RemoteBrowserTransport, HumanCheckEvent } from './desktop';
export type { WrapOptions, PageGuard, RescueEvent, Wrapped } from './browser/options';
export type { SessionStore, SiteRecord } from '@velmlabs/unstuck-core';
export type { StoredCookie, SiteSession, HumanCheck, RescueStatus, DesktopError } from '@velmlabs/unstuck-protocol';
export { siteOf } from '@velmlabs/unstuck-core';
export { PageClosedError } from './attach';
export type { TakeoverResult, TakeoverStatus, AskResult, AskAnswer } from '@velmlabs/unstuck-protocol';

export {
  ComputerError,
  type ComputerApp,
  type ComputerOptions,
  type ComputerRefusal,
  type ComputerResult,
  type ComputerStatus,
  type GoalOptions,
  type GoalResult,
  type RemoteComputer,
} from './computer';

/** Connects to computer use on an online Unstuck Desktop, to give it a goal. The environment isn't read here. */
export function openComputer(o?: ComputerOptions): Promise<RemoteComputer> {
  return connectComputer(o, {});
}

export class Unstuck {
  private readonly opts: UnstuckOptions;
  private readonly inner: InProcessUnstuck;
  /** Remembered sites live in memory here (no file system): one store per profile, for this client's lifetime. */
  private readonly stores = new Map<string, SessionStore>();
  private readonly wrapper: ReturnType<typeof createWrap>;

  constructor(opts: UnstuckOptions = {}) {
    validateOptions(opts);
    if (opts.mode === 'binary') throw new UnstuckConfigError('binary mode needs Node.js: this runtime loaded the in-process entry, which has no engine binary');
    this.opts = hideDeviceKey(opts);
    this.inner = new InProcessUnstuck(this.opts, {});
    this.wrapper = createWrap({
      takeover: (page, o) => this.takeover(page, o),
      store: (profile) => {
        let s = this.stores.get(profile);
        if (!s) this.stores.set(profile, (s = createMemorySessionStore()));
        return s;
      },
      approvalTimeoutS: opts.approvalTimeoutS,
    });
  }

  takeover(page: unknown, o: TakeoverOptions): Promise<TakeoverResult> {
    return this.inner.takeover(page, o);
  }

  /** Asks the person a question (no browser page) and resolves with their answer; see the Node entry. */
  ask(question: string, o?: AskOptions): Promise<AskResult> {
    return this.inner.ask(question, o);
  }

  /** Guards a Playwright page: a human check it lands on brings a person in (see the Node entry). */
  wrap<P extends object>(page: P, o?: WrapOptions): Wrapped<P> {
    return this.wrapper(page, o);
  }

  /** Node only: the edge build cannot bind a local WebSocket server; use `remoteBrowserTransport()`. */
  async remoteBrowser(_o?: RemoteBrowserOptions): Promise<RemoteBrowser> {
    throw new UnstuckConfigError('remoteBrowser() needs Node.js for the local WebSocket server; use remoteBrowserTransport() on edge runtimes');
  }

  /** Connects to an online Unstuck Desktop and returns a Puppeteer ConnectionTransport (no local server). */
  remoteBrowserTransport(o?: RemoteBrowserOptions): Promise<RemoteBrowserTransport> {
    return openRemoteBrowserTransport(this.opts, {}, o);
  }

  /** Cancels running takeovers (`engine_closed`) and resolves once they have ended; safe to call from inside onLink. */
  close(): Promise<void> {
    return this.inner.close();
  }
}
