import { parseArgs } from 'node:util';
import { createEmbeddedTransport, type AssetMap } from './embedded';
import { runStdioHost } from './stdio-host';
import { JsonlFileEventLog, defaultLogPath } from './jsonl-log';
import { VERSION } from './version';
import fs from 'node:fs';
import path from 'node:path';
import { createMcpServer, TOOL_NAMES } from './mcp';
import { BROWSE_TOOL_NAMES } from './mcp-browse';
import type { BrowseConfig } from './browser/session';
import { OBSCURA_NOT_FOUND } from './browser/launcher';
import { unstuckHome } from './browser/node-store-fs';
import { PROFILE_NAME, cleanAgentName } from '@velmlabs/unstuck-core';
import type { CheckKind } from '@velmlabs/unstuck-protocol';
import { formatReport, runDoctor } from './doctor';
import { runCheck } from './shell/check';
import { runCancel, runRequestChild, runStart, runWait } from './shell/start';
import { runDesktopHost } from './desktop/host';
import { isComputerCommand, runComputerCli } from './desktop/computer-cli';
import { runDesktopCli } from './desktop/connect-cli';
import { buildTransport, cloudAlertsFor, selectTransport } from './transport-select';
import { createCloudAlerter } from './cloud-alerts';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import type { Readable, Writable } from 'node:stream';

export const USAGE = `Usage: unstuck-engine --stdio [--host <host>] [--port <port>] [--relay <wss://…> [--agent-key <key>]]
       unstuck-engine --mcp [--open] [--host <host>] [--port <port>] [--relay <wss://…> [--agent-key <key>]]
                     [--agent-name <name>] [--rescue <kinds>]
                     [--browser[=chrome|obscura] [--obscura-path <path>] | --tools takeover|browser]
                     [--profile <name>] [--no-remember] [--max-rescues-per-hour <n>] [--allow-private-network]
       unstuck-engine doctor --cdp <url>
       unstuck-engine check    --cdp <url> [--tab <targetId>] [--url <requested>] [--rescue <kinds>]
       unstuck-engine rescue   --cdp <url> [--tab <targetId>] [--url <requested>] [--rescue <kinds>] [--reason <text>]
                               [--profile <name>] [--max-rescues-per-hour <n>]
                               [--timeout <s>] [--alerts true|false|required] [--agent-name <name>]
       unstuck-engine takeover --cdp <url> [--tab <targetId>] --reason <text> [--timeout <s>] [--alerts …]
       unstuck-engine ask      <question> [--choice <label>]… [--allow-text] [--public] [--details <text>]
                               [--timeout <s>] [--alerts …]
       unstuck-engine wait     <id> [--max-wait <s>]   (default 45, at most 120)
       unstuck-engine cancel   <id>
       unstuck-engine desktop connect [--desktop <name>] [--profile <name>] [--port <n>] [--json] [--device-key <key>]
       unstuck-engine desktop goal "<text>" | status | stop | pause | resume | apps  [--desktop <name>] [--json]
       unstuck-engine desktop-host
       rescue, takeover and ask also take [--relay <url> --agent-key <key>] (or UNSTUCK_API_KEY for Unstuck Cloud)
       unstuck-engine --version | --help

--mcp runs an MCP server on stdin/stdout. Tools: request_human_takeover (one
      step: blocks until the human is done) and start_human_takeover,
      wait_for_human_takeover, cancel_human_takeover (two steps: the agent gets
      the link at once to show in the chat). The browser comes from the tool's
      cdp_url or UNSTUCK_CDP_URL; --open opens each takeover link in this
      machine's browser.
--browser (Unstuck Browser) also adds fetch_page, get_session, forget_site,
      remember_site and resume_after_human, on a headless Chrome or Chromium
      Unstuck starts when first needed (--browser=obscura: Obscura). A human
      check on a page brings a person in. --tools browser adds the same tools
      on the browser at UNSTUCK_CDP_URL instead. Remembered sites live in
      ~/.unstuck/profiles/<profile> (--profile, default mcp; --no-remember
      keeps nothing); at most --max-rescues-per-hour person-checks (default 10).
      A browsing tool waits UNSTUCK_IN_TOOL_WAIT_S (default 40) for a person
      before it returns the link; keep it under your client's tool timeout.
      With no --open and no Cloud alerts it returns the link at once.
      The browser never opens localhost, intranet or cloud-metadata addresses
      (redirects included) unless --allow-private-network.
--agent-name (or UNSTUCK_AGENT_NAME) is the name phone alerts show for this agent.
--rescue <kinds> is a comma list of challenge, approval, login, 2fa: the human checks
      the browsing tools bring a person in for (default: all four; --rescue
      challenge is the old behaviour).
      ask_question (every --mcp server) asks the person a question; resume_after_human
      finishes any call that returned human_needed.
doctor checks a browser (live view, input, paste, cross-origin iframes, popups)
      in a tab of its own and prints whether Unstuck works fully with it.

Runs the Unstuck engine for one SDK process over JSON lines on stdin/stdout.
The viewer is served on 127.0.0.1 by default (UNSTUCK_HOST, UNSTUCK_PORT,
UNSTUCK_PUBLIC_URL and UNSTUCK_LOG override defaults).

Relay mode: --relay/--agent-key, else UNSTUCK_RELAY_URL + UNSTUCK_AGENT_KEY, else
UNSTUCK_API_KEY (Unstuck Cloud, wss://relay.unstuck.sh). UNSTUCK_REQUIRE_CODE=1 asks
humans for a 6-digit code sent with the link.
`;

const OPTIONS = {
  cdp: { type: 'string' },
  stdio: { type: 'boolean' },
  mcp: { type: 'boolean' },
  open: { type: 'boolean' },
  version: { type: 'boolean' },
  help: { type: 'boolean' },
  host: { type: 'string' },
  port: { type: 'string' },
  relay: { type: 'string' },
  'agent-key': { type: 'string' },
  browser: { type: 'string' },
  'obscura-path': { type: 'string' },
  tools: { type: 'string' },
  profile: { type: 'string' },
  'no-remember': { type: 'boolean' },
  'max-rescues-per-hour': { type: 'string' },
  'allow-private-network': { type: 'boolean' },
  'agent-name': { type: 'string' },
  rescue: { type: 'string' },
} as const;

/** parseArgs, with a bare `--browser` read as `--browser=chrome`. */
function parse(argv: string[]) {
  return parseArgs({ args: argv.map((a) => (a === '--browser' ? '--browser=chrome' : a)), allowPositionals: true, options: OPTIONS, strict: true });
}

const BROWSE_FLAGS = ['browser', 'obscura-path', 'tools', 'profile', 'no-remember', 'max-rescues-per-hour', 'allow-private-network'] as const;

const RESCUE_KINDS: readonly CheckKind[] = ['challenge', 'approval', 'login', '2fa'];

/** `--rescue challenge,approval,…`: the kinds of human check the MCP server brings a person in for. Throws the usage error. */
export function parseRescueKinds(value: string): CheckKind[] {
  const kinds: CheckKind[] = [];
  for (const raw of value.split(',')) {
    const k = raw.trim();
    if (!(RESCUE_KINDS as readonly string[]).includes(k)) throw new Error(`unknown --rescue kind "${k}" (use challenge, approval, login, 2fa)`);
    if (!kinds.includes(k as CheckKind)) kinds.push(k as CheckKind);
  }
  return kinds;
}

/** `obscura` on PATH, if there is one. */
function onPath(name: string, env: Record<string, string | undefined>): string | undefined {
  for (const dir of (env.PATH ?? '').split(path.delimiter)) {
    if (!dir) continue;
    const p = path.join(dir, name);
    try {
      fs.accessSync(p, fs.constants.X_OK);
      return p;
    } catch {
      // not here
    }
  }
  return undefined;
}

/** The Unstuck Browser options the flags ask for: `{}` for the takeover tools only, or the usage error. */
export function browseConfig(argv: string[], env: Record<string, string | undefined>): { browse?: BrowseConfig; error?: string } {
  let values: ReturnType<typeof parse>['values'];
  try {
    ({ values } = parse(argv));
  } catch (e) {
    return { error: (e as Error).message };
  }
  const used = BROWSE_FLAGS.filter((f) => values[f] !== undefined);
  if (used.length === 0) return {};
  if (!values.mcp) return { error: `--${used[0]} needs --mcp` };
  if (values.tools !== undefined && values.tools !== 'takeover' && values.tools !== 'browser') return { error: '--tools is takeover or browser' };
  if (values.browser !== undefined && values.browser !== 'chrome' && values.browser !== 'obscura') return { error: '--browser is chrome or obscura' };
  if (values.tools === 'takeover') {
    if (used.length > 1) return { error: `--tools takeover has no browser: drop ${used.filter((f) => f !== 'tools').map((f) => `--${f}`).join(', ')}` };
    return {};
  }
  let source: BrowseConfig['source'];
  if (values.browser === 'obscura') {
    const p = values['obscura-path'] ?? env.OBSCURA_PATH ?? onPath('obscura', env);
    if (!p) return { error: OBSCURA_NOT_FOUND };
    source = { kind: 'obscura', path: p };
  } else if (values.browser === 'chrome') source = { kind: 'chrome' };
  else if (values.tools === 'browser') {
    if (!env.UNSTUCK_CDP_URL) return { error: '--tools browser wraps the browser at UNSTUCK_CDP_URL; set it, or use --browser to let Unstuck start its own' };
    source = { kind: 'cdp', url: env.UNSTUCK_CDP_URL };
  } else return { error: `--${used[0]} needs --browser or --tools browser` };
  const profile = values.profile ?? 'mcp';
  if (!PROFILE_NAME.test(profile)) return { error: 'profile names are letters, digits, "-" and "_" (at most 64), e.g. "mcp"' };
  const max = values['max-rescues-per-hour'] === undefined ? 10 : Number(values['max-rescues-per-hour']);
  if (!Number.isInteger(max) || max < 1) return { error: '--max-rescues-per-hour is a whole number of at least 1' };
  const wait = inToolWaitFor(env);
  if (wait.error) return { error: wait.error };
  let rescue: CheckKind[] | undefined;
  if (values.rescue !== undefined) {
    try {
      rescue = parseRescueKinds(values.rescue);
    } catch (e) {
      return { error: (e as Error).message };
    }
  }
  return {
    browse: {
      source,
      profile,
      remember: !values['no-remember'],
      maxRescuesPerHour: max,
      home: unstuckHome(env),
      ...(wait.ms ? { inToolWaitMs: wait.ms } : {}),
      ...(rescue ? { rescue } : {}),
      ...(values['allow-private-network'] ? { allowPrivateNetwork: true } : {}),
    },
  };
}

/** UNSTUCK_IN_TOOL_WAIT_S: how long a tool waits for a person before it returns the link (the default when unset). */
export function inToolWaitFor(env: Record<string, string | undefined>): { ms?: number; error?: string } {
  if (env.UNSTUCK_IN_TOOL_WAIT_S === undefined) return {};
  const w = Number(env.UNSTUCK_IN_TOOL_WAIT_S);
  // Under 120 s: the default MCP client tool timeout is 60 s, and some raise it to 120 s.
  if (!Number.isInteger(w) || w < 1 || w > 110) return { error: 'UNSTUCK_IN_TOOL_WAIT_S is a whole number of seconds from 1 to 110' };
  return { ms: w * 1000 };
}

/** The Cloud alerter these flags and variables ask for (undefined without UNSTUCK_API_KEY). `--agent-name` beats UNSTUCK_AGENT_NAME. */
export function cloudAlerterFor(flags: { relay?: string; agentKey?: string; agentName?: string }, env: Record<string, string | undefined>, log: (line: string) => void) {
  const cloud = cloudAlertsFor(selectTransport({ relay: flags.relay, agentKey: flags.agentKey }, env), env);
  return cloud ? createCloudAlerter({ ...cloud, agentName: cleanAgentName(flags.agentName ?? env.UNSTUCK_AGENT_NAME), log }) : undefined;
}

export interface CliIO {
  stdin: NodeJS.ReadableStream;
  stdout: NodeJS.WritableStream;
  stderr: { write(s: string): unknown };
  env: Record<string, string | undefined>;
  assets: AssetMap;
  /** Where SIGINT, SIGTERM and SIGHUP arrive (default: this process). */
  signals?: { once(sig: string, cb: () => void): unknown; off(sig: string, cb: () => void): unknown };
}

const STOP_SIGNALS = ['SIGINT', 'SIGTERM', 'SIGHUP'] as const;

/** Shell commands for CLI browser agents (agent-browser and others): their own flags, JSON out, stable exit codes. */
const SHELL_COMMANDS: Record<string, (argv: string[], io: CliIO, env: Record<string, string | undefined>) => Promise<number>> = {
  check: (argv, io, env) => runCheck(argv, io, env),
  rescue: (argv, io, env) => runStart('rescue', argv, io, env),
  takeover: (argv, io, env) => runStart('takeover', argv, io, env),
  ask: (argv, io, env) => runStart('ask', argv, io, env),
  wait: (argv, io, env) => runWait(argv, io, env),
  cancel: (argv, io, env) => runCancel(argv, io, env),
  desktop: (argv, io, env) => (isComputerCommand(argv[0]) ? runComputerCli : runDesktopCli)(argv, io, env),
  'desktop-host': (_argv, io) => runDesktopHost({ stdin: io.stdin, stdout: io.stdout, stderr: io.stderr }),
  __request: (_argv, io, env) => runRequestChild({ stdin: io.stdin, stdout: io.stdout, env, assets: io.assets }, () => process.exit(0)).then(() => new Promise<number>(() => {})),
};

/** Returns the process exit code. */
export async function main(argv: string[], io: CliIO): Promise<number> {
  const shell = argv[0] !== undefined ? SHELL_COMMANDS[argv[0]] : undefined;
  if (shell) return shell(argv.slice(1), io, io.env);
  let positionals: string[];
  let values: ReturnType<typeof parse>['values'];
  try {
    ({ values, positionals } = parse(argv));
  } catch (e) {
    io.stderr.write(`${(e as Error).message}\n${USAGE}`);
    return 2;
  }
  if (values.version) {
    io.stdout.write(`${VERSION}\n`);
    return 0;
  }
  if (values.help) {
    io.stdout.write(USAGE);
    return 0;
  }
  if (positionals[0] === 'doctor') {
    if (!values.cdp || positionals.length > 1) {
      io.stderr.write(USAGE);
      return 2;
    }
    try {
      const report = await runDoctor(values.cdp);
      io.stdout.write(formatReport(report));
      return report.verdict === 'unsupported' ? 1 : 0;
    } catch (e) {
      io.stderr.write(`[unstuck] doctor: ${(e as Error).message}\n`);
      return 1;
    }
  }
  if (positionals.length > 0 || values.cdp) {
    io.stderr.write(USAGE);
    return 2;
  }
  const port = values.port === undefined ? undefined : Number(values.port);
  const modes = Number(!!values.stdio) + Number(!!values.mcp);
  if (modes !== 1 || (values.open && !values.mcp) || (port !== undefined && !Number.isInteger(port))) {
    io.stderr.write(USAGE);
    return 2;
  }
  const browsing = browseConfig(argv, io.env);
  if (browsing.error) {
    io.stderr.write(`${browsing.error}\n${USAGE}`);
    return 2;
  }
  if (values.rescue !== undefined) {
    // Only the MCP server's browsing tools use it; a bad kind is a usage error either way.
    try {
      parseRescueKinds(values.rescue);
    } catch (e) {
      io.stderr.write(`${(e as Error).message}\n${USAGE}`);
      return 2;
    }
  }
  const warn = (m: string) => io.stderr.write(`[unstuck] ${m}\n`);
  const requireCode = io.env.UNSTUCK_REQUIRE_CODE === '1';
  let transport;
  const relay = buildTransport({ relay: values.relay, agentKey: values['agent-key'] }, io.env, io.stderr);
  if (relay) {
    transport = relay.transport;
    io.stderr.write(`[unstuck] engine ${VERSION}; ${relay.description}\n`);
  } else {
    try {
      const embedded = await createEmbeddedTransport({ assets: io.assets, host: values.host, port, env: io.env, warn });
      transport = embedded;
      io.stderr.write(`[unstuck] engine ${VERSION}; viewer server listening on http://${embedded.host}:${embedded.port}\n`);
    } catch (e) {
      io.stderr.write(`[unstuck] could not start the viewer server: ${(e as Error).message}\n`);
      return 1;
    }
  }
  const agentName = cleanAgentName(values['agent-name'] ?? io.env.UNSTUCK_AGENT_NAME);
  const alerter = cloudAlerterFor({ relay: values.relay, agentKey: values['agent-key'], agentName: values['agent-name'] }, io.env, (l) => void io.stderr.write(l + '\n'));
  if (values.mcp) {
    // ask_question waits like the browsing tools do, browser or not.
    const wait = inToolWaitFor(io.env);
    if (wait.error) {
      io.stderr.write(`${wait.error}\n${USAGE}`);
      return 2;
    }
    const server = createMcpServer({
      transport,
      log: new JsonlFileEventLog(defaultLogPath(io.env)),
      env: io.env,
      stderr: io.stderr,
      open: values.open,
      alerter,
      ...(agentName ? { agentName } : {}),
      ...(wait.ms ? { inToolWaitMs: wait.ms } : {}),
      ...(browsing.browse ? { browse: browsing.browse } : {}),
    });
    // stdin closing, or a signal (Ctrl-C, a client killing its server): both close the server, which stops a browser it
    // started (in its own process group, so it doesn't get the signal) and removes that browser's profile.
    const signals = io.signals ?? process;
    let onSignal!: () => void;
    const closed = new Promise<void>((r) => {
      onSignal = () => r();
      io.stdin.once('end', onSignal);
      for (const sig of STOP_SIGNALS) signals.once(sig, onSignal);
    }).finally(() => {
      for (const sig of STOP_SIGNALS) signals.off(sig, onSignal);
    });
    await server.connect(new StdioServerTransport(io.stdin as Readable, io.stdout as Writable));
    const tools = [...TOOL_NAMES, ...(browsing.browse ? BROWSE_TOOL_NAMES : [])];
    io.stderr.write(`[unstuck] MCP server ready (tools: ${tools.join(', ')})\n`);
    await closed;
    await server.close();
    return 0;
  }
  await runStdioHost({ input: io.stdin, output: io.stdout, transport, log: new JsonlFileEventLog(defaultLogPath(io.env)), version: VERSION, requireCode, alerter, agentName });
  return 0;
}
