import { connectComputer, type ComputerOptions, type RemoteComputer } from './computer';

export { Unstuck } from './unstuck';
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

/**
 * Connects to computer use on an online Unstuck Desktop, to give it a goal. It needs a device key from the desktop; the
 * environment is the fallback for the options.
 */
export function openComputer(o?: ComputerOptions): Promise<RemoteComputer> {
  return connectComputer(o, process.env);
}
