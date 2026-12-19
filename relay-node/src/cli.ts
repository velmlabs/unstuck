import path from 'node:path';
import { createRequire } from 'node:module';
import { parseArgs } from 'node:util';
import { createKeyAuthorizer } from '@velmlabs/unstuck-relay-core';
import { createDesktopApi, parseAgentKeys } from './desktop-api';
import { openDesktopStore } from './desktop-store';
import { createNodeRelay, type NodeRelay } from './server';

const USAGE = `Usage:
  unstuck-relay [--port 8787] [--host 0.0.0.0]
  unstuck-relay desktop add <name> [--port 8787] [--host 0.0.0.0]
  unstuck-relay desktop list
  unstuck-relay desktop remove <name>

Environment:
  UNSTUCK_AGENT_KEYS   comma-separated agent keys (optional name:key format)
  UNSTUCK_RELAY_OPEN   set to 1 to accept any agent for takeovers (local testing only; never opens desktops)
  UNSTUCK_DATA_DIR     directory for paired desktop state (desktops.json)
  UNSTUCK_PUBLIC_URL   public relay URL shown in pairing instructions and returned by desktop connect
  PORT                 port, when --port isn't given
  UNSTUCK_TRUST_PROXY  number of proxies you trust in front of the relay (usually 1): client IPs
                       then come from X-Forwarded-For, that many entries from the right
  UNSTUCK_HSTS         set to 1 to send Strict-Transport-Security (only when served over https)
`;
const OPEN_WARNING = 'relay is OPEN: anyone can register sessions (UNSTUCK_RELAY_OPEN=1); use UNSTUCK_AGENT_KEYS in production';

export const defaultViewerDir = () => path.join(path.dirname(createRequire(import.meta.url).resolve('@velmlabs/unstuck-viewer/package.json')), 'dist');

export interface CliIo {
  stdout?: { write(s: string): unknown };
  stderr: { write(s: string): unknown };
}

function runDesktopCommand(argv: string[], env: Record<string, string | undefined>, io: CliIo): number {
  const dataDir = env.UNSTUCK_DATA_DIR?.trim();
  if (!dataDir) {
    io.stderr.write('set UNSTUCK_DATA_DIR to use desktops\n');
    return 2;
  }
  const out = io.stdout ?? io.stderr;
  let values: { port?: string; host?: string };
  let positionals: string[];
  try {
    ({ values, positionals } = parseArgs({
      args: argv,
      options: { port: { type: 'string' }, host: { type: 'string' } },
      allowPositionals: true,
      strict: true,
    }));
  } catch (e) {
    io.stderr.write(`${(e as Error).message}\n${USAGE}`);
    return 2;
  }

  const [sub, arg] = positionals;
  const store = openDesktopStore(dataDir);

  if (sub === 'add') {
    const name = arg?.trim();
    if (!name) {
      io.stderr.write(USAGE);
      return 2;
    }
    const { code } = store.add(name);
    const publicUrl = env.UNSTUCK_PUBLIC_URL?.trim().replace(/\/+$/, '');
    const host = values.host ?? '0.0.0.0';
    const port = values.port ?? env.PORT ?? '8787';
    const relayUrl = publicUrl || `ws://${host}:${port}`;
    out.write(`Relay: ${relayUrl}\nPairing code: ${code} (valid 10 minutes)\n`);
    return 0;
  }

  if (sub === 'list') {
    const list = store.list();
    if (list.length === 0) {
      out.write('No paired desktops.\n');
      return 0;
    }
    for (const d of list) out.write(`${d.id}\t${d.name}\n`);
    return 0;
  }

  if (sub === 'remove') {
    const target = arg?.trim();
    if (!target) {
      io.stderr.write(USAGE);
      return 2;
    }
    if (!store.remove(target)) {
      io.stderr.write(`Desktop not found: ${target}\n`);
      return 1;
    }
    out.write(`Removed ${target}\n`);
    return 0;
  }

  io.stderr.write(USAGE);
  return 2;
}

/** Returns an exit code, or the running relay. */
export async function main(argv: string[], env: Record<string, string | undefined>, io: CliIo): Promise<number | NodeRelay> {
  if (argv[0] === 'desktop') {
    return runDesktopCommand(argv.slice(1), env, io);
  }

  let values: { port?: string; host?: string };
  try {
    ({ values } = parseArgs({ args: argv, options: { port: { type: 'string' }, host: { type: 'string' } }, strict: true }));
  } catch (e) {
    io.stderr.write(`${(e as Error).message}\n${USAGE}`);
    return 2;
  }
  const port = Number(values.port ?? env.PORT ?? 8787);
  if (!Number.isInteger(port) || port < 0) {
    io.stderr.write(USAGE);
    return 2;
  }
  const agentKeys = parseAgentKeys(env.UNSTUCK_AGENT_KEYS);
  const open = env.UNSTUCK_RELAY_OPEN === '1';
  if (!agentKeys.length && !open) {
    io.stderr.write(`[unstuck-relay] set UNSTUCK_AGENT_KEYS (or UNSTUCK_RELAY_OPEN=1 for local testing)\n${USAGE}`);
    return 2;
  }
  const trustProxy = env.UNSTUCK_TRUST_PROXY ? Number(env.UNSTUCK_TRUST_PROXY) : 0;
  if (!Number.isInteger(trustProxy) || trustProxy < 0) {
    io.stderr.write(`[unstuck-relay] UNSTUCK_TRUST_PROXY must be a number of proxies\n${USAGE}`);
    return 2;
  }
  const warn = () => io.stderr.write(`[unstuck-relay] ${OPEN_WARNING}\n`);
  if (open) warn();
  const dataDir = env.UNSTUCK_DATA_DIR?.trim();
  const store = dataDir ? openDesktopStore(dataDir) : undefined;
  const desktops = createDesktopApi({
    store,
    agentKeys,
    open,
    publicUrl: env.UNSTUCK_PUBLIC_URL?.trim() || undefined,
  });
  const relay = await createNodeRelay({
    port,
    host: values.host ?? '0.0.0.0',
    viewerDir: env.UNSTUCK_VIEWER_DIR ?? defaultViewerDir(),
    authorize: createKeyAuthorizer(open ? { open: true } : { keys: agentKeys.map((k) => k.key) }),
    desktops,
    onEvent: (e) => void io.stderr.write(JSON.stringify(e) + '\n'),
    trustProxy,
    hsts: env.UNSTUCK_HSTS === '1',
    onAgent: open ? warn : undefined,
  });
  io.stderr.write(`[unstuck-relay] listening on http://${values.host ?? '0.0.0.0'}:${relay.port}\n`);
  return relay;
}
