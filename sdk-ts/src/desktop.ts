import {
  CLOUD_API_URL,
  DesktopBridgeError,
  connectDesktopBridge,
  readDeviceKey,
  type DesktopBridge,
  type DesktopHumanCheckEvent,
  type DesktopRef,
} from '@velmlabs/unstuck-core';
import { UnstuckConfigError, UnstuckDesktopError } from './errors';
import { optionEnv, type UnstuckOptions } from './options';

export interface RemoteBrowserOptions {
  /** Target desktop name or ID (case-insensitive). Required when more than one desktop is online. */
  desktop?: string;
  /** Optional desktop Chrome profile name forwarded to Unstuck Desktop. */
  profile?: string;
}

export type HumanCheckEvent = DesktopHumanCheckEvent;

export interface RemoteBrowser {
  wsEndpoint: string;
  desktop: DesktopRef;
  on(ev: 'human_check', h: (e: HumanCheckEvent) => void): () => void;
  close(): Promise<void>;
}

/** Puppeteer ConnectionTransport backed by an encrypted Unstuck Desktop tunnel (no local server). */
export interface RemoteBrowserTransport {
  send(message: string): void;
  close(): void;
  onmessage?: (message: string) => void;
  onclose?: () => void;
  readonly desktop: DesktopRef;
  on(ev: 'human_check', h: (e: HumanCheckEvent) => void): () => void;
}

export type LocalServerStarter = (bridge: DesktopBridge) => Promise<{ wsEndpoint: string; close(): Promise<void> }>;

/** `call` is what the caller used, for the error. */
export function resolveDesktopEndpoint(
  merged: Record<string, string | undefined>,
  call = 'remoteBrowser()',
): { apiBase: string; apiPathPrefix: string; token: string } {
  if (merged.UNSTUCK_RELAY_URL) {
    const token = merged.UNSTUCK_AGENT_KEY;
    if (!token) {
      throw new UnstuckConfigError(`${call} with a self-hosted relay needs agentKey (or UNSTUCK_AGENT_KEY)`);
    }
    const apiBase = merged.UNSTUCK_RELAY_URL.replace(/^ws(s?):\/\//i, 'http$1://').replace(/\/+$/, '');
    return { apiBase, apiPathPrefix: '/v1/desktops', token };
  }

  const token = merged.UNSTUCK_API_KEY;
  if (!token) {
    throw new UnstuckConfigError(
      `${call} needs apiKey (or UNSTUCK_API_KEY) for Unstuck Cloud, or relay + agentKey for a self-hosted relay`,
    );
  }
  const apiBase = (merged.UNSTUCK_CLOUD_API || CLOUD_API_URL).replace(/\/+$/, '');
  return { apiBase, apiPathPrefix: '/api/v1/desktops', token };
}

/** The device key, if any; one that is set but empty or broken throws. */
export function resolveDeviceKey(opts: Pick<UnstuckOptions, 'deviceKey'>, merged: Record<string, string | undefined>): string | undefined {
  const device = readDeviceKey(undefined, merged);
  if ('error' in device) {
    throw new UnstuckConfigError(opts.deviceKey === undefined ? device.error : device.error.replace('UNSTUCK_DEVICE_KEY', 'deviceKey'));
  }
  return device.key;
}

async function openDesktopBridge(
  opts: UnstuckOptions,
  env: Record<string, string | undefined>,
  callOpts?: RemoteBrowserOptions,
): Promise<DesktopBridge> {
  const merged = { ...env, ...optionEnv(opts) };
  const endpoint = resolveDesktopEndpoint(merged);
  const deviceKey = resolveDeviceKey(opts, merged);
  try {
    return await connectDesktopBridge({
      ...endpoint,
      ...(deviceKey !== undefined ? { deviceKey } : {}),
      ...(callOpts?.desktop !== undefined ? { desktop: callOpts.desktop } : {}),
      ...(callOpts?.profile !== undefined ? { profile: callOpts.profile } : {}),
      ...(opts.fetch ? { fetch: opts.fetch } : {}),
    });
  } catch (e) {
    if (e instanceof DesktopBridgeError) {
      throw new UnstuckDesktopError(e.code, e.message, e.detail);
    }
    throw e;
  }
}

/** Node entry: connects to Unstuck Desktop and starts a loopback CDP WebSocket + /json/version server. */
export async function openRemoteBrowser(
  opts: UnstuckOptions,
  env: Record<string, string | undefined>,
  callOpts: RemoteBrowserOptions | undefined,
  startServer: LocalServerStarter,
): Promise<RemoteBrowser> {
  const bridge = await openDesktopBridge(opts, env, callOpts);
  let server: { wsEndpoint: string; close(): Promise<void> };
  try {
    server = await startServer(bridge);
  } catch (e) {
    await bridge.close();
    throw e;
  }

  let closed = false;
  return {
    wsEndpoint: server.wsEndpoint,
    desktop: bridge.desktop,
    on(_ev, h) {
      return bridge.onHumanCheck(h);
    },
    async close(): Promise<void> {
      if (closed) return;
      closed = true;
      await server.close();
      await bridge.close();
    },
  };
}

/** Edge/runtime-agnostic entry: connects to Unstuck Desktop and returns a Puppeteer ConnectionTransport. */
export async function openRemoteBrowserTransport(
  opts: UnstuckOptions,
  env: Record<string, string | undefined>,
  callOpts?: RemoteBrowserOptions,
): Promise<RemoteBrowserTransport> {
  const bridge = await openDesktopBridge(opts, env, callOpts);

  const transport: RemoteBrowserTransport = {
    desktop: bridge.desktop,
    send(message: string) {
      bridge.sendCdp(message);
    },
    close() {
      void bridge.close();
    },
    on(_ev, h) {
      return bridge.onHumanCheck(h);
    },
  };

  bridge.onCdpMessage((message) => {
    transport.onmessage?.(message);
  });

  bridge.onClose(() => {
    transport.onclose?.();
  });

  return transport;
}
