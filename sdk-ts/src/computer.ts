import { openComputer, type RemoteComputer } from '@velmlabs/unstuck-core';
import { resolveDesktopEndpoint, resolveDeviceKey } from './desktop';
import { optionEnv, validateOptions, type UnstuckOptions } from './options';

export {
  ComputerError,
  type ComputerApp,
  type ComputerRefusal,
  type ComputerResult,
  type ComputerStatus,
  type GoalOptions,
  type GoalResult,
  type RemoteComputer,
} from '@velmlabs/unstuck-core';

export interface ComputerOptions extends Pick<UnstuckOptions, 'apiKey' | 'cloudApi' | 'relay' | 'agentKey' | 'deviceKey' | 'fetch'> {
  /** Target desktop name or ID (case-insensitive). Required when more than one desktop is online. */
  desktop?: string;
}

/** What both entries' openComputer() does; `env` is the fallback for the options. */
export async function connectComputer(opts: ComputerOptions = {}, env: Record<string, string | undefined>): Promise<RemoteComputer> {
  validateOptions(opts);
  const merged = { ...env, ...optionEnv(opts) };
  const deviceKey = resolveDeviceKey(opts, merged);
  return openComputer({
    ...resolveDesktopEndpoint(merged, 'openComputer()'),
    ...(deviceKey !== undefined ? { deviceKey } : {}),
    ...(opts.desktop !== undefined ? { desktop: opts.desktop } : {}),
    ...(opts.fetch ? { fetch: opts.fetch } : {}),
  });
}
