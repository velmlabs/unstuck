import { EventEmitter } from 'node:events';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { openComputer } from '@velmlabs/unstuck-core';
import { fakeComputer, KEY, KEY_LINE, type FakeComputer, type FakeComputerOptions } from '@velmlabs/unstuck-core/testing/computer';
import { deviceWords } from '@velmlabs/unstuck-protocol';
import { main } from '../../src/cli';
import { runComputerCli } from '../../src/desktop/computer-cli';

const ENV = { UNSTUCK_RELAY_URL: 'wss://relay.example.test', UNSTUCK_AGENT_KEY: 'ak_secret', UNSTUCK_DEVICE_KEY: KEY_LINE };
const WAITING = 'Waiting for a person to answer on the desktop.';
const OWN = { t: 'status', state: 'working', paused: false, goal: { id: 'goal_from_before', mine: true, text: 'Earlier goal' } } as const;
const EARLIER = { t: 'result', goal: 'goal_from_before', ok: true, confirmed: false, cancelled: false, text: 'Written.', seconds: 9 } as const;
const READY = { t: 'status', state: 'ready', paused: false, goal: null } as const;

const desktops: FakeComputer[] = [];
async function desktopFor(o?: FakeComputerOptions) {
  const d = await fakeComputer(o);
  desktops.push(d);
  return d;
}
afterEach(() => {
  for (const d of desktops.splice(0)) expect(d.sessions).toHaveLength(0); // every command closes its connection
});

/** One shell: a command running against the desktop. */
function shell(desktop: FakeComputer, args: string[], env: Record<string, string | undefined> = ENV, stopWaitMs?: number) {
  const s = {
    out: '',
    err: '',
    signals: new EventEmitter(),
    code: undefined as unknown as Promise<number>,
    json: () => s.out.trimEnd().split('\n').map((l) => JSON.parse(l) as Record<string, unknown>),
  };
  const io = {
    stdout: { write: (t: string) => (s.out += t) },
    stderr: { write: (t: string) => (s.err += t) },
    signals: s.signals,
  };
  s.code = runComputerCli(args, io, env, {
    open: (o) => openComputer({ ...o, fetch: desktop.fetch, WebSocketImpl: desktop.WebSocketImpl }),
    earlierResultMs: 30,
    ...(stopWaitMs !== undefined ? { stopWaitMs } : {}),
  });
  return s;
}
const until = (check: () => void) => vi.waitFor(check, { interval: 2 });
const running = (d: FakeComputer) => until(() => expect(d.received.some((m) => m.t === 'goal')).toBe(true));

describe('unstuck desktop goal', () => {
  it('prints the result on stdout, the rest on stderr, and exits 0', async () => {
    const d = await desktopFor();
    const s = shell(d, ['goal', 'Write a note']);
    await running(d);
    d.activity('Opened Notes');
    d.become('waiting');
    d.become('waiting'); // the desktop repeats its status now and then
    d.become('working');
    d.become('working', { paused: true });
    d.become('working', { paused: false });
    d.finish({ text: 'The note is written.', seconds: 12 });
    expect(await s.code).toBe(0);
    expect(s.out).toBe('The note is written.\n');
    expect(s.err).toBe(
      [
        `Device key confirmed: ${await deviceWords(KEY)}. Compare them with the desktop's device list.`,
        'Opened Notes',
        WAITING,
        'Paused.',
        'Resumed.',
        'Done in 12 s.',
        '',
      ].join('\n'),
    );
    expect(d.received).toEqual([expect.objectContaining({ t: 'goal', goal: 'Write a note' })]);
  });

  it('exits 1 when the goal ended without success, and says what a result is worth', async () => {
    for (const [result, code, line] of [
      [{ ok: false, confirmed: false, text: 'No such app.' }, 1, 'Ended without success after 3 s.'],
      [{ ok: true, confirmed: false }, 0, 'Done in 3 s. The desktop could not check the result.'],
      [{ ok: false, cancelled: true, text: '' }, 1, 'Stopped after 3 s.'],
    ] as const) {
      const d = await desktopFor();
      const s = shell(d, ['goal', 'Write a note']);
      await running(d);
      d.finish(result);
      expect(await s.code).toBe(code);
      expect(s.err).toContain(`${line}\n`);
      if ('text' in result && !result.text) expect(s.out).toBe('');
    }
  });

  it('--json prints one JSON line per event, the result last', async () => {
    const d = await desktopFor();
    const s = shell(d, ['goal', 'Write a note', '--json']);
    await running(d);
    const { id } = d.received[0] as { id: string };
    d.activity('Opened\u009b31m Notes', 5);
    d.become('waiting');
    d.finish({ text: 'Two\nlines', seconds: 12 });
    expect(await s.code).toBe(0);
    const goal = { id, mine: true, text: 'Write a note' };
    expect(s.json()).toEqual([
      { device: 'this-computer', t: 'status', state: 'working', paused: false, goal },
      { t: 'activity', at: 5, text: 'Opened\u009b31m Notes' },
      { device: 'this-computer', t: 'status', state: 'waiting', paused: false, goal },
      { t: 'result', ok: true, confirmed: true, cancelled: false, text: 'Two\nlines', seconds: 12 },
    ]);
    expect(s.out).not.toMatch(/[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/);
  });

  it('text from the desktop cannot steer the terminal, or show a device key', async () => {
    const d = await desktopFor();
    const s = shell(d, ['goal', 'Write a note']);
    await running(d);
    d.activity(`\u001b[2J\u001b]0;title\u0007Opened\r\nNotes \u009b1mnow\u202e ${KEY_LINE}`);
    d.finish({ text: '\u001b[31mFirst\u001b[0m\r\n\tSecond\u0008\u2028line' });
    expect(await s.code).toBe(0);
    expect(s.err).toContain('\nOpened Notes now udk_…\n');
    expect(s.out).toBe('First\n Second line\n');
  });

  it('Ctrl+C stops the goal, prints the result and exits 1', async () => {
    const d = await desktopFor();
    const s = shell(d, ['goal', 'Long work']);
    await running(d);
    s.signals.emit('SIGINT');
    expect(await s.code).toBe(1);
    expect(d.received.map((m) => m.t)).toEqual(['goal', 'stop']);
    expect(s.out).toBe('Stopped.\n');
    expect(s.err).toContain('Stopping the goal. Press Ctrl+C again to leave at once.\n');
    expect(s.signals.eventNames()).toEqual([]);
  });

  it('a second Ctrl+C, or ten seconds without a result, exits 3 and says that the goal may still be running', async () => {
    for (const twice of [true, false]) {
      const d = await desktopFor({ on: (m) => m.t === 'stop' });
      const s = shell(d, ['goal', 'Long work'], ENV, twice ? 60_000 : 20);
      await running(d);
      s.signals.emit('SIGINT');
      await until(() => expect(d.received).toHaveLength(2));
      if (twice) s.signals.emit('SIGINT');
      expect(await s.code).toBe(3);
      expect(s.err).toContain('The goal may still be running.');
      expect(s.out).toBe('');
      expect(s.signals.eventNames()).toEqual([]);
    }
  });

  it('stop from a second shell with the same key stops the goal', async () => {
    const d = await desktopFor();
    const first = shell(d, ['goal', 'Long work']);
    await running(d);
    const second = shell(d, ['stop']);
    expect(await second.code).toBe(0);
    expect(second.out).toBe('Stopped.\n');
    expect(await first.code).toBe(1);
    expect(first.err).toContain('Stopped after 3 s.');
  });

  it('a refusal or a lost connection exits 3 with the code and a sentence', async () => {
    const refusing = await desktopFor({ on: (m, x) => (x.tell({ t: 'refused', what: 'goal', error: 'no_credits' }), m.t === 'goal') });
    const s = shell(refusing, ['goal', 'Write a note']);
    expect(await s.code).toBe(3);
    expect(s.err).toMatch(/\nno_credits: There are no Unstuck Cloud credits left[^\n]*\n$/);

    const busy = shell(await desktopFor({ refuse: 'desktop_busy' }), ['goal', 'Write a note']);
    expect(await busy.code).toBe(3);
    expect(busy.err).toBe('desktop_busy: Another connection to this desktop is open. Try again when it has closed, or use Stop on the desktop.\n');

    const d = await desktopFor();
    const lost = shell(d, ['goal', 'Write a note']);
    await running(d);
    d.sessions[0]!.end();
    expect(await lost.code).toBe(3);
    expect(lost.err).toContain('desktop_offline: The connection to the desktop was lost (desktop is offline). The goal may still be running.');
  });

  it('a new goal does not mix in the one before it', async () => {
    const d = await desktopFor({ onOpen: (x) => (x.tell(EARLIER), x.tell(OWN)), on: (m, x) => (x.tell(OWN), false) });
    const s = shell(d, ['goal', 'Next', '--json']);
    await running(d);
    d.finish();
    expect(await s.code).toBe(0);
    expect(s.json().map((m) => m.t)).toEqual(['status', 'result']);
    expect(s.err).toContain('Your earlier goal: Done in 9 s. The desktop could not check the result.\nWritten.\n');
  });
});

describe('unstuck desktop status, stop, pause, resume and apps', () => {
  it('status prints one line per fact', async () => {
    const own = shell(await desktopFor({ onOpen: (x) => x.tell({ ...OWN, state: 'waiting', paused: true }) }), ['status']);
    expect(await own.code).toBe(0);
    expect(own.out).toBe(`State: waiting. ${WAITING}\nPaused: yes\nYour goal: goal_from_before\nGoal text: Earlier goal\n`);

    for (const [state, line] of [
      ['ready', 'State: ready.'],
      ['working', 'State: working.'],
      ['off', 'State: off. Computer use is switched off on the desktop.'],
      ['offline', 'State: offline. Computer use is not running on the desktop.'],
      ['busy', 'State: busy. The desktop is working on a goal that is not yours.'],
    ] as const) {
      const s = shell(await desktopFor({ onOpen: (x) => x.tell({ ...READY, state }) }), ['status']);
      expect(await s.code).toBe(0);
      expect(s.out).toBe(`${line}\nPaused: no\nYour goal: none\n`);
    }
    const noText = shell(await desktopFor({ onOpen: (x) => x.tell({ ...OWN, goal: { id: 'goal_1234', mine: true } }) }), ['status']);
    await noText.code;
    expect(noText.out).toBe('State: working.\nPaused: no\nYour goal: goal_1234\n');
  });

  it('status shows the result of a goal that ended meanwhile, in either order', async () => {
    for (const messages of [[READY, EARLIER], [EARLIER, READY]] as const) {
      const say: FakeComputerOptions = { onOpen: (x) => messages.forEach((m) => x.tell(m)) };
      const text = shell(await desktopFor(say), ['status']);
      expect(await text.code).toBe(0);
      expect(text.out).toBe('State: ready.\nPaused: no\nYour goal: none\nYour earlier goal: Done in 9 s. The desktop could not check the result.\nIts result: Written.\n');
      const json = shell(await desktopFor(say), ['status', '--json']);
      expect(await json.code).toBe(0);
      expect(json.json()).toEqual([{ device: 'this-computer', ...READY, lastResult: { device: 'this-computer', ...EARLIER } }]);
    }
  });

  it('status --json is the message on one line', async () => {
    const s = shell(await desktopFor(), ['status', '--json']);
    expect(await s.code).toBe(0);
    expect(s.json()).toEqual([{ device: 'this-computer', ...READY }]);
  });

  it('pause and resume act on the goal of an earlier connection', async () => {
    const d = await desktopFor();
    const goal = shell(d, ['goal', 'Long work']);
    await running(d);
    const pause = shell(d, ['pause']);
    expect(await pause.code).toBe(0);
    expect(pause.out).toBe('Paused.\n');
    const resume = shell(d, ['resume', '--json']);
    expect(await resume.code).toBe(0);
    expect(resume.json()).toEqual([expect.objectContaining({ t: 'status', state: 'working', paused: false })]);
    const stop = shell(d, ['stop', '--json']);
    expect(await stop.code).toBe(0);
    expect(stop.json()).toEqual([expect.objectContaining({ t: 'result', cancelled: true })]);
    expect(await goal.code).toBe(1);
  });

  it('a result that comes instead of the answer is printed when pause, resume, stop or apps fail', async () => {
    for (const command of ['pause', 'resume', 'stop', 'apps'] as const) {
      const d = await desktopFor({
        onOpen: (x) => x.tell({ ...OWN, paused: command === 'resume' }),
        on: (m, x) => {
          x.tell(EARLIER);
          if (m.t === 'apps') x.tell({ t: 'refused', what: 'apps', error: 'off' });
          x.tell(READY);
          return true;
        },
      });
      const s = shell(d, [command]);
      expect(await s.code).toBe(command === 'stop' ? 0 : 3);
      expect(s.out + s.err).toContain('Written.\n');
      expect((s.out + s.err).match(/Written\./g)).toHaveLength(1);
      if (command === 'pause' || command === 'resume') {
        expect(s.err).toContain('too_late: That goal has already ended.\nYour earlier goal: Done in 9 s.');
      }
    }
  });

  it('shows words that this version does not know, without what could steer the terminal', async () => {
    const d = await desktopFor({
      onOpen: (x) => x.tell({ ...READY, state: 'asleep\u0007\u001b[31m' }),
      on: (m, x) => m.t === 'goal' && (x.tell({ t: 'refused', what: 'goal', id: m.id, error: 'later\u0007\u001b[31m' }), true),
    });
    const status = shell(d, ['status']);
    expect(await status.code).toBe(0);
    expect(status.out).toBe('State: asleep.\nPaused: no\nYour goal: none\n');
    const goal = shell(d, ['goal', 'Write a note']);
    expect(await goal.code).toBe(3);
    expect(goal.err).toContain('later: The desktop refused this');
    expect(goal.err).not.toMatch(/[\u001b\u0007]/);
  });

  it('every command tells of a goal that was refused while nobody was connected', async () => {
    const refused = { t: 'refused', what: 'goal', id: 'goal_from_before', error: 'no_credits' } as const;
    const sentence = 'There are no Unstuck Cloud credits left, so the goal did not start. Add credits and try again.';
    const say: FakeComputerOptions = { onOpen: (x) => (x.tell(READY), x.tell(refused)) };
    const status = shell(await desktopFor(say), ['status']);
    expect(await status.code).toBe(0);
    expect(status.out).toBe(`State: ready.\nPaused: no\nYour goal: none\nYour earlier goal: refused. ${sentence}\n`);
    const json = shell(await desktopFor(say), ['status', '--json']);
    await json.code;
    expect(json.json()).toEqual([
      { device: 'this-computer', ...READY, lastRefusal: { goal: 'goal_from_before', code: 'no_credits', message: sentence } },
    ]);
    for (const [args, code] of [[['stop'], 1], [['pause'], 1], [['resume'], 1], [['apps'], 0], [['goal', 'Next'], 0]] as const) {
      const d = await desktopFor(say);
      const s = shell(d, [...args]);
      if (args[0] === 'goal') {
        await running(d);
        d.finish();
      }
      expect(await s.code).toBe(code);
      expect(s.err).toContain(`Your earlier goal: refused. ${sentence}\n`);
    }
  });

  it('stop does not take the result of an earlier goal for its own', async () => {
    const d = await desktopFor({
      onOpen: (x) => (x.tell({ ...EARLIER, goal: 'goal_long_ago' }), x.tell(OWN)),
      on: (_m, x) => (x.tell(READY), true),
    });
    const s = shell(d, ['stop']);
    expect(await s.code).toBe(0);
    expect(s.out).toBe('Stopped.\n');
    expect(s.err).toContain('Your earlier goal: Done in 9 s.');
  });

  it('stop --json without a result prints the status', async () => {
    const s = shell(await desktopFor({ onOpen: (x) => x.tell(OWN), on: (_m, x) => (x.tell(READY), true) }), ['stop', '--json']);
    expect(await s.code).toBe(0);
    expect(s.json()).toEqual([{ device: 'this-computer', ...READY }]);
  });

  it('with no goal of ones own they say so, send nothing and exit 1', async () => {
    for (const command of ['stop', 'pause', 'resume']) {
      const d = await desktopFor({ onOpen: (x) => (x.tell({ ...READY, state: 'busy' }), command === 'stop' && x.tell(EARLIER)) });
      const s = shell(d, [command]);
      expect(await s.code).toBe(1);
      expect(s.out).toBe('');
      expect(s.err).toContain('You have no goal running on this desktop.\n');
      if (command === 'stop') expect(s.err).toContain('Your earlier goal: Done in 9 s.');
      expect(d.received).toEqual([]);
    }
  });

  it('apps lists the apps', async () => {
    const s = shell(await desktopFor(), ['apps']);
    expect(await s.code).toBe(0);
    expect(s.out).toBe('Notes: allowed\nTerminal: not allowed, can run commands\n');
    const json = shell(await desktopFor(), ['apps', '--json']);
    await json.code;
    expect(json.json()).toEqual([{ t: 'apps', apps: [expect.objectContaining({ name: 'Notes' }), expect.objectContaining({ name: 'Terminal' })] }]);
    const none = shell(await desktopFor({ on: (_m, x) => (x.tell({ t: 'apps', apps: [] }), true) }), ['apps']);
    expect(await none.code).toBe(0);
    expect(none.out).toBe('No apps found.\n');
  });
});

describe('usage of the computer-use commands', () => {
  it('without a device key nothing goes over the network, for every command', async () => {
    const d = await desktopFor();
    for (const args of [['goal', 'Write a note'], ['status'], ['stop'], ['pause'], ['resume'], ['apps']]) {
      const s = shell(d, args, { ...ENV, UNSTUCK_DEVICE_KEY: undefined });
      expect(await s.code).toBe(2);
      expect(s.err).toBe('Computer use needs a device key from Unstuck Desktop: set UNSTUCK_DEVICE_KEY or use --device-key.\n');
      const broken = shell(d, [...args, '--device-key', `${KEY_LINE}x`]);
      expect(await broken.code).toBe(2);
      expect(broken.err).toBe('--device-key is not a device key\n');
    }
    expect(d.requests).toBe(0);
  });

  it('wrong arguments exit 2 without a request and without a device key in the text', async () => {
    const d = await desktopFor();
    for (const [args, message] of [
      [['goal'], 'What should the desktop do?'],
      [['goal', '  '], 'A goal is 1 to 4000 characters of text.'],
      [['goal', 'x'.repeat(4001)], 'A goal is 1 to 4000 characters of text.'],
      [['goal', 'Write', KEY_LINE], 'Unexpected argument. Put the whole goal in quotes.'],
      [['status', 'uk_secret'], 'Unexpected argument.\n'],
      [['status', '--profile', 'x'], '--profile'],
    ] as const) {
      const s = shell(d, [...args]);
      expect(await s.code).toBe(2);
      expect(s.err).toContain(message);
      expect(s.err).not.toContain(KEY_LINE);
      expect(s.err).not.toContain('uk_secret');
    }
    const nowhere = shell(d, ['status'], { UNSTUCK_DEVICE_KEY: KEY_LINE });
    expect(await nowhere.code).toBe(2);
    expect(nowhere.err).toContain('UNSTUCK_API_KEY');
    expect(d.requests).toBe(0);
  });

  it('an error that is not from the desktop exits 3 with its text', async () => {
    const d = await desktopFor();
    const s = shell({ ...d, fetch: (async () => new Response('', { status: 500 })) as typeof fetch }, ['status', '--desktop', 'work mac']);
    expect(await s.code).toBe(3);
    expect(s.err).toBe('list desktops failed (500)\n');
  });

  it('unstuck desktop reaches the commands, and the help names them, the exit codes and the cost', async () => {
    const run = async (...args: string[]) => {
      let out = '';
      const io = { stdout: { write: (t: string) => (out += t) }, stderr: { write: (t: string) => (out += t) }, env: {}, assets: {} };
      return { code: await main(['desktop', ...args], io as never), out: () => out };
    };
    const help = await run('goal', '--help');
    expect(help.code).toBe(0);
    for (const text of ['desktop goal', 'status', 'stop', 'pause', 'resume', 'apps', '1 credit', 'free', 'Exit codes', '--device-key', '--json']) {
      expect(help.out()).toContain(text);
    }
    const all = await run('--help');
    expect(all.code).toBe(0);
    expect(all.out()).toContain('unstuck desktop goal');
    expect((await run('status')).code).toBe(2);
    expect((await run('nonsense')).code).toBe(2);
  });
});
