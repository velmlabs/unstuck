import { parseArgs } from 'node:util';
import { CLOUD_API_URL, DesktopBridgeError, connectDesktopBridge, readDeviceKey } from '@velmlabs/unstuck-core';
import type { DesktopError } from '@velmlabs/unstuck-protocol';
import { startLocalDesktopServer } from './server';

export const DESKTOP_USAGE = `Usage: unstuck desktop connect [--desktop <name>] [--profile <name>] [--port <n>] [--json]
                               [--relay <wss://…> --agent-key <key>] [--device-key <key>]
       unstuck desktop goal "<text>" | status | stop | pause | resume | apps
                               (computer use; see unstuck desktop goal --help)

Connects to an online Unstuck Desktop and exposes its Chrome browser over a local
loopback CDP WebSocket endpoint.

Options:
  --desktop <name>   Desktop name or ID (required when more than one desktop is online)
  --profile <name>   Desktop Chrome profile name to open
  --port <n>         Local 127.0.0.1 port to bind (default: random)
  --json             Print {"wsEndpoint":…,"desktop":…} as JSON on stdout
  --relay <url>      Self-hosted relay URL (or UNSTUCK_RELAY_URL)
  --agent-key <key>  Self-hosted relay agent key (or UNSTUCK_AGENT_KEY)
  --device-key <key>  Device key from Unstuck Desktop (better: UNSTUCK_DEVICE_KEY, which other programs can't see)
  --help             Show this help message

Uses UNSTUCK_API_KEY for Unstuck Cloud, or UNSTUCK_RELAY_URL + UNSTUCK_AGENT_KEY for a self-hosted relay.
`;

export const STOP_SIGNALS = ['SIGINT', 'SIGTERM', 'SIGHUP'] as const;

export interface DesktopCliIO {
  stdout: { write(s: string): unknown };
  stderr: { write(s: string): unknown };
  signals?: { once(sig: string, cb: () => void): unknown; off(sig: string, cb: () => void): unknown };
}

/** Leaves only the prefix of a device key in `text`. */
export const hideDeviceKeys = (text: string): string => text.replace(/udk_[\w-]*/g, 'udk_…');

/** Error text on one line (a relay's detail is in it) and without a device key typed into the wrong argument. */
export function errorLine(text: string): string {
  return hideDeviceKeys(text).replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]+/g, ' ');
}

export function resolveEndpoint(
  flags: { relay?: string; agentKey?: string },
  env: Record<string, string | undefined>,
): { apiBase: string; apiPathPrefix: string; token: string } | { error: string } {
  const relayUrl = flags.relay ?? env.UNSTUCK_RELAY_URL;
  if (relayUrl) {
    const token = flags.agentKey ?? env.UNSTUCK_AGENT_KEY;
    if (!token) {
      return { error: 'UNSTUCK_AGENT_KEY (or --agent-key) is required when using a self-hosted relay' };
    }
    const apiBase = relayUrl.replace(/^ws(s?):\/\//i, 'http$1://').replace(/\/+$/, '');
    return { apiBase, apiPathPrefix: '/v1/desktops', token };
  }

  const token = env.UNSTUCK_API_KEY;
  if (!token) {
    return { error: 'UNSTUCK_API_KEY (for Unstuck Cloud) or UNSTUCK_RELAY_URL + UNSTUCK_AGENT_KEY is required' };
  }
  const apiBase = (env.UNSTUCK_CLOUD_API || CLOUD_API_URL).replace(/\/+$/, '');
  return { apiBase, apiPathPrefix: '/api/v1/desktops', token };
}

/**
 * `unstuck desktop connect [--desktop <name>] [--profile <name>] [--port <n>] [--json]`
 *
 * Connects to Unstuck Desktop via `connectDesktopBridge` and starts the loopback CDP server
 * via `startLocalDesktopServer`. Exits 0 on signal/clean close, 2 on usage/config error,
 * and 3 (with the DesktopError code on stderr) when connecting fails or the desktop ends the session.
 */
export async function runDesktopCli(
  argv: string[],
  io: DesktopCliIO,
  env: Record<string, string | undefined>,
  deps?: { startServer?: typeof startLocalDesktopServer },
): Promise<number> {
  if (argv[0] === '--help' || argv[0] === '-h') {
    io.stdout.write(DESKTOP_USAGE);
    return 0;
  }
  if (argv[0] !== 'connect') {
    io.stderr.write(DESKTOP_USAGE);
    return 2;
  }

  let values: {
    desktop?: string;
    profile?: string;
    port?: string;
    json?: boolean;
    relay?: string;
    'agent-key'?: string;
    'device-key'?: string;
    help?: boolean;
  };
  let positionals: string[];
  try {
    ({ values, positionals } = parseArgs({
      args: argv.slice(1),
      allowPositionals: true,
      strict: true,
      options: {
        desktop: { type: 'string' },
        profile: { type: 'string' },
        port: { type: 'string' },
        json: { type: 'boolean' },
        relay: { type: 'string' },
        'agent-key': { type: 'string' },
        'device-key': { type: 'string' },
        help: { type: 'boolean', short: 'h' },
      },
    }));
  } catch (e) {
    io.stderr.write(`${errorLine((e as Error).message)}\n${DESKTOP_USAGE}`);
    return 2;
  }

  if (values.help) {
    io.stdout.write(DESKTOP_USAGE);
    return 0;
  }
  if (positionals.length > 0) {
    io.stderr.write(`unexpected argument: ${errorLine(positionals[0]!)}\n${DESKTOP_USAGE}`);
    return 2;
  }

  let port: number | undefined;
  if (values.port !== undefined) {
    port = Number(values.port);
    if (!Number.isInteger(port) || port < 0 || port > 65535) {
      io.stderr.write(`--port must be an integer between 0 and 65535\n`);
      return 2;
    }
  }

  const endpoint = resolveEndpoint({ relay: values.relay, agentKey: values['agent-key'] }, env);
  if ('error' in endpoint) {
    io.stderr.write(`${endpoint.error}\n`);
    return 2;
  }

  const device = readDeviceKey(values['device-key'], env);
  if ('error' in device) {
    io.stderr.write(`${device.error}\n`);
    return 2;
  }

  let bridge;
  try {
    bridge = await connectDesktopBridge({
      ...endpoint,
      ...(values.desktop !== undefined ? { desktop: values.desktop } : {}),
      ...(values.profile !== undefined ? { profile: values.profile } : {}),
      ...(device.key !== undefined ? { deviceKey: device.key } : {}),
    });
  } catch (e) {
    // The code stays first: sdk-py reads it up to the ':'.
    const code = e instanceof DesktopBridgeError ? `${e.code}: ` : '';
    io.stderr.write(`${code}${errorLine((e as Error).message)}\n`);
    return 3;
  }

  let closedEarly = false;
  let earlyCloseError: DesktopError | undefined;
  let onBridgeClose: ((error?: DesktopError) => void) | null = null;
  const offClose = bridge.onClose((error?: DesktopError) => {
    if (onBridgeClose) {
      onBridgeClose(error);
    } else {
      closedEarly = true;
      earlyCloseError = error;
    }
  });

  const startServer = deps?.startServer ?? startLocalDesktopServer;
  let server;
  try {
    server = await startServer(bridge, port !== undefined ? { port } : undefined);
  } catch (e) {
    offClose();
    await bridge.close();
    io.stderr.write(`${(e as Error).message}\n`);
    return 3;
  }

  let offHumanCheck: (() => void) | undefined;
  let exitCode = 0;

  try {
    if (closedEarly) {
      if (earlyCloseError) {
        io.stderr.write(`${earlyCloseError}\n`);
        return 3;
      }
      return 0;
    }

    offHumanCheck = bridge.onHumanCheck((event) => {
      const suffix = event.viewerUrl ? ` ${event.viewerUrl}` : '';
      io.stderr.write(`[unstuck] person needed: ${event.check.kind} on ${event.check.site}${suffix}\n`);
    });

    if (bridge.keyed) {
      io.stderr.write(`Device key confirmed: ${bridge.words}. Compare them with the desktop's device list.\n`);
    }
    if (values.json) {
      const keyed = bridge.keyed ? { keyed: true, words: bridge.words } : {};
      io.stdout.write(`${JSON.stringify({ wsEndpoint: server.wsEndpoint, desktop: bridge.desktop, ...keyed })}\n`);
    } else {
      io.stdout.write(`${server.wsEndpoint}\n`);
    }

    const signals = io.signals ?? process;
    exitCode = await new Promise<number>((resolve) => {
      let settled = false;
      const done = (code: number) => {
        if (settled) return;
        settled = true;
        onBridgeClose = null;
        for (const sig of STOP_SIGNALS) signals.off(sig, onSignal);
        resolve(code);
      };

      const onSignal = () => done(0);
      for (const sig of STOP_SIGNALS) signals.once(sig, onSignal);

      onBridgeClose = (error?: DesktopError) => {
        if (error) {
          io.stderr.write(`${error}\n`);
          done(3);
        } else {
          done(0);
        }
      };
    });
  } finally {
    onBridgeClose = null;
    offClose();
    offHumanCheck?.();
    await server.close();
    await bridge.close();
  }

  return exitCode;
}
