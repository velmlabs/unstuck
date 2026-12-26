// `unstuck desktop goal|status|stop|pause|resume|apps`: computer use on an Unstuck Desktop from a shell.
import { parseArgs, stripVTControlCharacters } from 'node:util';
import {
  ComputerError,
  GOAL_MAY_STILL_RUN,
  checkGoal,
  openComputer,
  readDeviceKey,
  type ComputerRefusal,
  type ComputerStatus,
  type GoalResult,
  type RemoteComputer,
} from '@velmlabs/unstuck-core';
import type { CuState } from '@velmlabs/unstuck-protocol';
import { STOP_SIGNALS, errorLine, hideDeviceKeys, resolveEndpoint, type DesktopCliIO } from './connect-cli';

export const COMPUTER_USAGE = `Usage: unstuck desktop goal "<text>" [options]
       unstuck desktop status | stop | pause | resume | apps [options]

Gives an online Unstuck Desktop a goal and follows it. Needs a device key from the
desktop. A person approves on the desktop what needs approval.

  goal "<text>"   Start a goal and wait for its result (Ctrl+C stops the goal)
  status          Show what the desktop is doing, and your goal
  stop            Stop your goal. One of another shell only when that shell is gone: while it runs, press
                  Ctrl+C there
  pause, resume   Pause your goal, or go on with it
  apps            List the apps on the desktop

A goal costs 1 credit through Unstuck Cloud. The other commands are free.

Options:
  --desktop <name>    Desktop name or ID (required when more than one desktop is online)
  --json              Print JSON on stdout, one line per event (goal: the result is last)
  --relay <url>       Self-hosted relay URL (or UNSTUCK_RELAY_URL)
  --agent-key <key>   Self-hosted relay agent key (or UNSTUCK_AGENT_KEY)
  --device-key <key>  Device key from Unstuck Desktop (better: UNSTUCK_DEVICE_KEY, which other programs can't see)
  --help              Show this help message

Exit codes: 0 done, 1 the goal ended without success or there is none of yours, 2 wrong usage,
3 no connection or the desktop refused.
`;

const COMMANDS = ['goal', 'status', 'stop', 'pause', 'resume', 'apps'] as const;
type Command = (typeof COMMANDS)[number];

export const isComputerCommand = (name: string | undefined): boolean => (COMMANDS as readonly unknown[]).includes(name);

const WAITING = 'Waiting for a person to answer on the desktop.';
const STATES: Record<CuState, string> = {
  ready: 'ready.',
  working: 'working.',
  waiting: `waiting. ${WAITING}`,
  busy: 'busy. The desktop is working on a goal that is not yours.',
  off: 'off. Computer use is switched off on the desktop.',
  offline: 'offline. Computer use is not running on the desktop.',
};

/** A newer desktop can have more of them. */
const isKnown = (state: string): state is CuState => Object.hasOwn(STATES, state);

export interface ComputerCliDeps {
  open?: typeof openComputer;
  /** How long Ctrl+C waits for the result. */
  stopWaitMs?: number;
  /** How long to wait for the result of an earlier goal: the desktop sends it next to its first status. */
  earlierResultMs?: number;
}

/** Text from the desktop without anything that could steer the terminal; `lines` keeps the line breaks. */
function plainText(text: string, lines = false): string {
  const clean = hideDeviceKeys(stripVTControlCharacters(text).replace(/[\u202a-\u202e\u2066-\u2069]/g, ''));
  return (lines ? clean.replace(/\r\n?/g, '\n').split('\n') : [clean])
    .map((line) => line.replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]+/g, ' ').trimEnd())
    .join('\n');
}

/** One line of JSON; the control characters that JSON allows as they are get escaped too. */
function jsonLine(value: unknown): string {
  const escape = (c: string) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`;
  return `${hideDeviceKeys(JSON.stringify(value)).replace(/[\u007f-\u009f\u2028-\u202e\u2066-\u2069]/g, escape)}\n`;
}

function outcome(r: GoalResult): string {
  const time = `${Math.round(r.seconds)} s.`;
  if (r.cancelled) return `Stopped after ${time}`;
  if (!r.ok) return `Ended without success after ${time}`;
  return `Done in ${time}${r.confirmed ? '' : ' The desktop could not check the result.'}`;
}

const refusedLine = (r: ComputerRefusal): string => `Your earlier goal: refused. ${r.message}`;

/** `unstuck desktop <goal|status|stop|pause|resume|apps>`; the exit codes are in COMPUTER_USAGE. */
export async function runComputerCli(
  argv: string[],
  io: DesktopCliIO,
  env: Record<string, string | undefined>,
  deps: ComputerCliDeps = {},
): Promise<number> {
  const command = argv[0] as Command;
  const print = (s: string) => void io.stdout.write(s);
  const say = (s: string) => void io.stderr.write(`${s}\n`);
  const wrongUsage = (message: string) => {
    say(message);
    return 2;
  };

  let parsed;
  try {
    parsed = parseArgs({
      args: argv.slice(1),
      allowPositionals: true,
      strict: true,
      options: {
        desktop: { type: 'string' },
        json: { type: 'boolean' },
        relay: { type: 'string' },
        'agent-key': { type: 'string' },
        'device-key': { type: 'string' },
        help: { type: 'boolean', short: 'h' },
      },
    });
  } catch (e) {
    return wrongUsage(`${errorLine((e as Error).message)}\n${COMPUTER_USAGE}`);
  }
  const { values, positionals } = parsed;
  if (values.help) {
    print(COMPUTER_USAGE);
    return 0;
  }
  const text = command === 'goal' ? positionals.shift() : undefined;
  // Not quoted back: it could be a key.
  if (positionals.length > 0) return wrongUsage(`Unexpected argument.${command === 'goal' ? ' Put the whole goal in quotes.' : ''}\n${COMPUTER_USAGE}`);
  if (command === 'goal') {
    if (text === undefined) return wrongUsage(`What should the desktop do? unstuck desktop goal "<text>"\n${COMPUTER_USAGE}`);
    const problem = checkGoal(text);
    if (problem) return wrongUsage(problem);
  }

  const endpoint = resolveEndpoint({ relay: values.relay, agentKey: values['agent-key'] }, env);
  if ('error' in endpoint) return wrongUsage(endpoint.error);
  const device = readDeviceKey(values['device-key'], env);
  if ('error' in device) return wrongUsage(device.error);
  if (device.key === undefined) {
    return wrongUsage('Computer use needs a device key from Unstuck Desktop: set UNSTUCK_DEVICE_KEY or use --device-key.');
  }

  const json = values.json ?? false;
  let computer: RemoteComputer | undefined;
  /** The goal whose result was printed as the command's own. */
  let printed: string | undefined;
  try {
    computer = await (deps.open ?? openComputer)({
      ...endpoint,
      deviceKey: device.key,
      ...(values.desktop !== undefined ? { desktop: values.desktop } : {}),
    });
    say(`Device key confirmed: ${computer.words}. Compare them with the desktop's device list.`);
    return await run(computer);
  } catch (e) {
    const code = e instanceof ComputerError ? `${plainText(e.code)}: ` : '';
    say(`${code}${errorLine((e as Error).message)}`);
    return 3;
  } finally {
    if (computer && command !== 'status') sayEarlierGoal(computer);
    computer?.close();
  }

  async function run(c: RemoteComputer): Promise<number> {
    if (command === 'goal') return runGoal(c, text!);
    if (command === 'apps') {
      const apps = await c.apps();
      if (json) print(jsonLine({ t: 'apps', apps }));
      else if (apps.length === 0) print('No apps found.\n');
      else for (const a of apps) print(`${plainText(a.name)}: ${a.allowed ? 'allowed' : 'not allowed'}${a.commands ? ', can run commands' : ''}\n`);
      return 0;
    }

    if (!c.status().goal?.mine && !c.lastResult() && !c.lastRefusal()) await new Promise((r) => setTimeout(r, deps.earlierResultMs ?? 300));
    if (command === 'status') {
      printStatus(c);
      return 0;
    }
    const own = c.status().goal;
    if (!own?.mine) {
      say('You have no goal running on this desktop.');
      return 1;
    }
    await c[command]();
    if (command !== 'stop') {
      print(json ? jsonLine(c.status()) : command === 'pause' ? 'Paused.\n' : 'Resumed.\n');
      return 0;
    }
    const last = c.lastResult();
    const result = last?.goal === own.id ? last : null;
    printed = result?.goal;
    if (json) print(jsonLine(result ?? c.status()));
    else if (result) printResult(result);
    else print('Stopped.\n');
    return 0;
  }

  function printResult(r: GoalResult): void {
    if (r.text) print(`${plainText(r.text, true)}\n`);
    say(outcome(r));
  }

  /** The desktop tells only once how a goal ended that nobody was connected for, so no command may swallow it. */
  function sayEarlierGoal(c: RemoteComputer): void {
    const refusal = c.lastRefusal();
    if (refusal) say(refusedLine(refusal));
    const r = c.lastResult();
    if (r && r.goal !== printed) say(`Your earlier goal: ${outcome(r)}${r.text ? `\n${plainText(r.text, true)}` : ''}`);
  }

  function printStatus(c: RemoteComputer): void {
    const { state, paused, goal } = c.status();
    const last = c.lastResult();
    const refusal = c.lastRefusal();
    if (json) return print(jsonLine({ ...c.status(), ...(last ? { lastResult: last } : {}), ...(refusal ? { lastRefusal: refusal } : {}) }));
    const own = goal?.mine ? goal : null;
    print(`State: ${isKnown(state) ? STATES[state] : `${plainText(state)}.`}\nPaused: ${paused ? 'yes' : 'no'}\nYour goal: ${own ? plainText(own.id) : 'none'}\n`);
    if (own?.text) print(`Goal text: ${plainText(own.text)}\n`);
    if (last) print(`Your earlier goal: ${outcome(last)}\n${last.text ? `Its result: ${plainText(last.text)}\n` : ''}`);
    if (refusal) print(`${refusedLine(refusal)}\n`);
  }

  async function runGoal(c: RemoteComputer, goal: string): Promise<number> {
    const earlier = c.status().goal?.id;
    let shown = { state: 'working', paused: false } as Pick<ComputerStatus, 'state' | 'paused'>;
    let first = true;
    c.onStatus((s) => {
      if (!s.goal?.mine || s.goal.id === earlier) return;
      const news = s.state !== shown.state || s.paused !== shown.paused;
      if (json) {
        if (news || first) print(jsonLine(s));
      } else {
        if (s.state === 'waiting' && shown.state !== 'waiting') say(WAITING);
        if (s.paused !== shown.paused) say(s.paused ? 'Paused.' : 'Resumed.');
      }
      first = false;
      shown = s;
    });

    const stop = new AbortController();
    let giveUp!: (value: null) => void;
    const gaveUp = new Promise<null>((resolve) => (giveUp = resolve));
    let timer: ReturnType<typeof setTimeout> | undefined;
    const signals = io.signals ?? process;
    const onSignal = () => {
      if (stop.signal.aborted) return giveUp(null);
      for (const sig of STOP_SIGNALS) {
        signals.off(sig, onSignal);
        signals.once(sig, onSignal);
      }
      say('Stopping the goal. Press Ctrl+C again to leave at once.');
      timer = setTimeout(() => giveUp(null), deps.stopWaitMs ?? 10_000);
      stop.abort();
    };
    for (const sig of STOP_SIGNALS) signals.once(sig, onSignal);

    try {
      const onActivity = (line: { at: number; text: string }) => (json ? print(jsonLine({ t: 'activity', ...line })) : say(plainText(line.text)));
      const result = await Promise.race([c.goal(goal, { signal: stop.signal, onActivity }), gaveUp]);
      if (!result) {
        say(GOAL_MAY_STILL_RUN);
        return 3;
      }
      if (json) print(jsonLine({ t: 'result', ...result }));
      else printResult(result);
      return result.ok && !result.cancelled ? 0 : 1;
    } finally {
      clearTimeout(timer);
      for (const sig of STOP_SIGNALS) signals.off(sig, onSignal);
    }
  }
}
