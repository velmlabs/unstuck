import { inspect } from 'node:util';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CU_ERRORS, deviceWords, formatDeviceKey } from '@velmlabs/unstuck-protocol';
import { ComputerError, GOAL_MAY_STILL_RUN, openComputer, type RemoteComputer } from '../../src/desktop/computer';
import { APPS, KEY, KEY_LINE, fakeComputer, type FakeComputer, type FakeComputerOptions } from './fake-computer';

const options = (d: FakeComputer) => ({
  apiBase: 'https://relay.example.test',
  apiPathPrefix: '/v1/desktops',
  token: 'agent_key_secret',
  deviceKey: KEY_LINE,
  fetch: d.fetch,
  WebSocketImpl: d.WebSocketImpl,
});

const open: RemoteComputer[] = [];
async function start(o: FakeComputerOptions = {}) {
  const desktop = await fakeComputer(o);
  const computer = await openComputer(options(desktop));
  open.push(computer);
  return { desktop, computer };
}
const error = (p: Promise<unknown>) => p.then(() => { throw new Error('did not reject'); }, (e: unknown) => e as ComputerError);
const until = (check: () => void) => vi.waitFor(check, { interval: 2 });
/** Long enough for a message that should be ignored to have been handled. */
const settle = () => new Promise((r) => setTimeout(r, 20));

afterEach(() => {
  open.splice(0).forEach((c) => c.close());
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('openComputer', () => {
  it('opens a keyed computer-use connection and knows the status', async () => {
    const { desktop, computer } = await start();
    expect(desktop.connects).toEqual([{ agentPublicKey: expect.any(String), keyed: true, purpose: 'computer-use' }]);
    expect(computer.desktop).toEqual({ id: 'dsk_1', name: 'Work Mac' });
    expect(computer.words).toBe(await deviceWords(KEY));
    expect(computer.status()).toEqual({ device: 'this-computer', t: 'status', state: 'ready', paused: false, goal: null });
    expect(computer.lastResult()).toBeNull();
    expect(desktop.received).toEqual([]);
  });

  it('without a device key nothing is sent', async () => {
    const desktop = await fakeComputer();
    const e = await error(openComputer({ ...options(desktop), deviceKey: undefined }));
    expect(e).toBeInstanceOf(ComputerError);
    expect(e.code).toBe('device_key_required');
    expect((await error(openComputer({ ...options(desktop), deviceKey: 'udk_broken' }))).code).toBe('device_key_invalid');
    expect(desktop.requests).toBe(0);
  });

  it('a busy desktop, a refused key and a failed request are told apart, without the keys', async () => {
    const busy = await error(openComputer(options(await fakeComputer({ refuse: 'desktop_busy' }))));
    expect(busy.code).toBe('desktop_busy');
    expect(busy.message).toBe('Another connection to this desktop is open. Try again when it has closed.');

    const other = await error(openComputer({ ...options(await fakeComputer()), deviceKey: formatDeviceKey('ab2c3d4e', new Uint8Array(32).fill(9)) }));
    expect(other.code).toBe('device_key_not_accepted');

    const failing = { ...options(await fakeComputer()), fetch: (async () => new Response('', { status: 500 })) as typeof fetch };
    const http = await error(openComputer(failing));
    expect(http.message).toBe('list desktops failed (500)');
    for (const e of [busy, other, http]) {
      const shown = inspect(e, { showHidden: true, depth: 9 });
      expect(shown).not.toContain('udk_');
      expect(shown).not.toContain('agent_key_secret');
    }
  });

  it('a desktop that never tells its status, or goes first, is an error', async () => {
    const gone = await error(openComputer(options(await fakeComputer({ onOpen: (s) => s.end('desktop_stopped') }))));
    expect(gone.code).toBe('desktop_stopped');

    const silent = await fakeComputer({ onOpen: () => {} });
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const { setTimeout } = globalThis;
    let timers = 0;
    globalThis.setTimeout = ((...args: Parameters<typeof setTimeout>) => (timers++, setTimeout(...args))) as typeof setTimeout;
    const opening = error(openComputer(options(silent)));
    while (!silent.sessions.length) await new Promise((r) => setImmediate(r));
    // One timer for the connection, and the one for the first status only when that is up: later on a busy machine.
    while (timers < 2) await new Promise((r) => setImmediate(r));
    globalThis.setTimeout = setTimeout;
    await vi.advanceTimersByTimeAsync(20_000);
    expect((await opening).code).toBe('desktop_offline');
    expect(silent.sessions).toHaveLength(0);
  });

  it('never shows the keys when it is printed', async () => {
    const { computer } = await start();
    const shown = inspect(computer, { showHidden: true, depth: 9 }) + JSON.stringify(computer);
    expect(shown).not.toContain('udk_');
    expect(shown).not.toContain('agent_key_secret');
  });
});

describe('goal', () => {
  it('goal resolves with the result and reports activity', async () => {
    const { desktop, computer } = await start();
    const lines: unknown[] = [];
    const goal = computer.goal('Write a note', { onActivity: (l) => lines.push(l) });
    await until(() => expect(computer.status().state).toBe('working'));
    expect(desktop.received).toEqual([{ device: 'this-computer', t: 'goal', id: expect.stringMatching(/^[A-Za-z0-9_-]{16,64}$/), goal: 'Write a note' }]);
    desktop.activity('Opened Notes', 5);
    desktop.finish({ text: 'The note is written.', seconds: 12 });
    expect(await goal).toEqual({ ok: true, confirmed: true, cancelled: false, text: 'The note is written.', seconds: 12 });
    expect(lines).toEqual([{ at: 5, text: 'Opened Notes' }]);
    expect(computer.lastResult()).toBeNull();
  });

  it('nothing of another goal, another device or another kind is mixed in', async () => {
    const { desktop, computer } = await start();
    const lines: unknown[] = [];
    const done = vi.fn();
    const goal = computer.goal('Mine', { onActivity: (l) => lines.push(l) }).then(done);
    await until(() => expect(computer.status().state).toBe('working'));
    const { id } = computer.status().goal!;
    const result = { t: 'result', ok: true, confirmed: true, cancelled: false, text: 'x', seconds: 1 } as const;
    const session = desktop.sessions[0]!;
    session.tell({ t: 'activity', goal: 'other_goal', at: 1, text: 'not mine' });
    session.tell({ ...result, goal: 'other_goal' });
    session.tell({ ...result, goal: id, device: 'phone-1' });
    session.tell({ t: 'refused', what: 'goal', id: 'other_goal', error: 'busy' });
    session.plain({ k: 'cu', m: { t: 'result', goal: id } });
    session.plain({ k: 'rpc', m: { t: 'result', goal: id } });
    await settle();
    expect(done).not.toHaveBeenCalled();
    expect(lines).toEqual([]);
    desktop.finish();
    await goal;
    expect(computer.lastResult()).toMatchObject({ goal: 'other_goal', text: 'x' });
  });

  it('aborting the signal stops the goal and resolves cancelled', async () => {
    const { desktop, computer } = await start();
    const stop = new AbortController();
    const goal = computer.goal('Long work', { signal: stop.signal });
    await until(() => expect(computer.status().state).toBe('working'));
    const { id } = computer.status().goal!;
    stop.abort();
    expect(await goal).toMatchObject({ ok: false, cancelled: true });
    expect(desktop.received.at(-1)).toEqual({ device: 'this-computer', t: 'stop', id });
  });

  it('a signal aborted before the goal sends nothing', async () => {
    const { desktop, computer } = await start();
    expect(await computer.goal('Never', { signal: AbortSignal.abort() })).toEqual({ ok: false, confirmed: false, cancelled: true, text: '', seconds: 0 });
    await settle();
    expect(desktop.received).toEqual([]);
  });

  it('a stop that the desktop refuses after an abort rejects, and says either that the goal ended or that it may run', async () => {
    for (const code of ['too_late', 'off'] as const) {
      const { computer } = await start({
        on: (m, s) => m.t === 'stop' && (s.tell({ t: 'refused', what: 'stop', id: m.id, error: code }), true),
      });
      const stop = new AbortController();
      const goal = error(computer.goal('Long work', { signal: stop.signal }));
      stop.abort();
      const e = await goal;
      expect(e.code).toBe(code);
      if (code === 'too_late') {
        expect(e.message).toMatch(/already ended/);
        expect(e.message).not.toMatch(/still/);
      } else {
        expect(e.message).toContain(GOAL_MAY_STILL_RUN);
        expect(e.message).not.toMatch(/ended/);
      }
    }
  });

  it('no_credits, busy and off reject with a plain sentence', async () => {
    const said = new Set<string>();
    for (const code of CU_ERRORS) {
      for (const withId of [true, false]) {
        const { computer } = await start({
          on: (m, s) => (s.tell({ t: 'refused', what: 'goal', ...(withId && m.t === 'goal' ? { id: m.id } : {}), error: code }), true),
        });
        const e = await error(computer.goal('Write a note'));
        expect(e).toBeInstanceOf(ComputerError);
        expect(e.code).toBe(code);
        expect(e.message).toMatch(/^[A-Z][^\u2014]*\.$/);
        said.add(e.message);
      }
    }
    expect(said.size).toBe(CU_ERRORS.length);
  });

  it.each(['a_word_from_later', 'constructor'])('a refusal with a word that this version does not know rejects: %s', async (code) => {
    const { computer } = await start({
      on: (m, s) => m.t === 'goal' && (s.tell({ t: 'refused', what: 'goal', id: m.id, error: code }), true),
      onOpen: (s) => {
        s.tell({ t: 'status', state: 'asleep', paused: false, goal: null });
        s.tell({ t: 'refused', what: 'goal', id: 'goal_from_before', error: code });
      },
    });
    expect(computer.status().state).toBe('asleep');
    const e = await error(computer.goal('Write a note'));
    expect(e.code).toBe(code);
    expect(e.message).toBe('The desktop refused this for a reason that this version does not know. Update Unstuck and try again.');
    await until(() => expect(computer.lastRefusal()).toEqual({ goal: 'goal_from_before', code, message: e.message }));
  });

  it('a goal that is empty or too long is refused here', async () => {
    const { desktop, computer } = await start();
    for (const text of ['', '  \n', 'x'.repeat(4001), 7 as unknown as string]) {
      expect((await error(computer.goal(text))).code).toBe('bad_message');
    }
    await settle();
    expect(desktop.received).toEqual([]);
  });

  it('a lost connection rejects and says the goal may still be running', async () => {
    const { desktop, computer } = await start();
    const goal = error(computer.goal('Long work'));
    await until(() => expect(computer.status().state).toBe('working'));
    desktop.sessions[0]!.end('desktop_offline');
    const e = await goal;
    expect(e.code).toBe('desktop_offline');
    expect(e.message).toContain(GOAL_MAY_STILL_RUN);
    expect(GOAL_MAY_STILL_RUN).toMatch(/may still be running.*status.*stop/);

    const after = await error(computer.goal('Another'));
    expect(after.code).toBe('desktop_offline');
    expect(after.message).not.toContain('may still be running');
    expect(desktop.connects).toHaveLength(1); // no reconnecting on its own
  });

  it('closing with a goal running rejects the goal the same way', async () => {
    const { computer } = await start();
    const goal = error(computer.goal('Long work'));
    computer.close();
    computer.close();
    expect((await goal).message).toContain(GOAL_MAY_STILL_RUN);
    expect((await error(computer.apps())).code).toBe('desktop_offline');
  });

  it('a callback that throws does not end the goal', async () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    const { desktop, computer } = await start();
    computer.onStatus(() => { throw new Error('mine'); });
    const goal = computer.goal('Write a note', { onActivity: () => { throw new Error('mine'); } });
    await until(() => expect(computer.status().state).toBe('working'));
    desktop.activity('Opened Notes');
    desktop.finish();
    expect((await goal).ok).toBe(true);
    expect(log).toHaveBeenCalledWith('Unstuck: your onActivity handler threw (mine); the connection goes on');
    expect(log).toHaveBeenCalledWith('Unstuck: your onStatus handler threw (mine); the connection goes on');
  });
});

describe('stop, pause, resume, apps and status', () => {
  const OWN = { t: 'status', state: 'working', paused: false, goal: { id: 'goal_from_before', mine: true, text: 'Earlier' } } as const;

  it('a second connection stops, pauses and resumes the goal by the id in the status', async () => {
    const { desktop, computer } = await start();
    const goal = computer.goal('Long work');
    await until(() => expect(computer.status().state).toBe('working'));
    const second = await openComputer(options(desktop));
    open.push(second);
    expect(second.status().goal).toMatchObject({ mine: true, text: 'Long work' });
    await second.pause();
    expect(second.status().paused).toBe(true);
    await second.pause(); // already paused: nothing to say
    await second.resume();
    expect(second.status().paused).toBe(false);
    await second.stop();
    expect(await goal).toMatchObject({ cancelled: true });
    expect(second.lastResult()).toMatchObject({ t: 'result', cancelled: true });
    const { id } = desktop.received[0] as { id: string };
    expect(desktop.received.map((m) => m.t)).toEqual(['goal', 'pause', 'resume', 'stop']);
    expect(desktop.received.every((m) => 'id' in m && m.id === id)).toBe(true);
  });

  it('resume right behind pause is sent too', async () => {
    const { desktop, computer } = await start();
    const goal = computer.goal('Long work');
    await until(() => expect(computer.status().state).toBe('working'));
    await Promise.all([computer.pause(), computer.resume()]);
    expect(desktop.received.map((m) => m.t)).toEqual(['goal', 'pause', 'resume']);
    await until(() => expect(computer.status().paused).toBe(false));
    await computer.resume(); // all is confirmed, so there is nothing to say
    expect(desktop.received).toHaveLength(3);
    await computer.stop();
    await goal;
  });

  it('resume is sent after a pause that was not answered, and after a refused one it is not needed', async () => {
    let refuse = false;
    const { desktop, computer } = await start({
      onOpen: (s) => s.tell(OWN),
      on: (m, s) => {
        if (refuse && m.t === 'pause') s.tell({ t: 'refused', what: 'pause', id: m.id, error: 'off' });
        if (m.t === 'resume') s.tell(OWN);
        return true;
      },
    });
    refuse = true;
    expect((await error(computer.pause())).code).toBe('off');
    await computer.resume();
    expect(desktop.received.map((m) => m.t)).toEqual(['pause']);

    refuse = false;
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const pause = error(computer.pause());
    await vi.advanceTimersByTimeAsync(10_000);
    expect((await pause).code).toBe('desktop_offline');
    vi.useRealTimers();
    await computer.resume();
    expect(desktop.received.map((m) => m.t)).toEqual(['pause', 'pause', 'resume']);
  });

  it('a resume that changes nothing on the desktop ends well, although the desktop says nothing', async () => {
    const { desktop, computer } = await start({ onOpen: (s) => s.tell(OWN), on: () => true });
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const pause = error(computer.pause());
    const resume = computer.resume();
    await vi.advanceTimersByTimeAsync(10_000);
    expect((await pause).code).toBe('desktop_offline');
    await resume;
    vi.useRealTimers();
    await until(() => expect(desktop.received.map((m) => m.t)).toEqual(['pause', 'resume']));
  });

  it('two pauses in a row are both confirmed by one status', async () => {
    const { desktop, computer } = await start();
    const goal = computer.goal('Long work');
    await until(() => expect(computer.status().state).toBe('working'));
    await Promise.all([computer.pause(), computer.pause()]);
    await computer.pause();
    await until(() => expect(desktop.received.map((m) => m.t)).toEqual(['goal', 'pause', 'pause']));
    await settle();
    expect(desktop.received).toHaveLength(3);
    await computer.stop();
    await goal;
  });

  it('a pause that a person made is theirs to end', async () => {
    const { computer } = await start({
      onOpen: (s) => s.tell({ ...OWN, paused: true }),
      on: (m, s) => m.t === 'resume' && (s.tell({ t: 'refused', what: 'resume', id: m.id, error: 'not_yours' }), true),
    });
    const e = await error(computer.resume());
    expect(e.code).toBe('not_yours');
    expect(e.message).toBe('A person paused this at the desktop. Only they can let it go on.');
  });

  it('says nothing about a person when the goal is not shown as its own', async () => {
    const { computer } = await start({
      onOpen: (s) => s.tell({ t: 'status', state: 'busy', paused: false, goal: null }),
      on: (m, s) => (m.t === 'resume' && s.tell({ t: 'refused', what: 'resume', id: m.id, error: 'not_yours' }), true),
    });
    const goal = error(computer.goal('One'));
    const e = await error(computer.resume());
    expect(e.code).toBe('not_yours');
    expect(e.message).toMatch(/not started with this device key/);
    computer.close();
    await goal;
  });

  it('a confirmed resume leaves nothing of the pauses before it', async () => {
    const { desktop, computer } = await start({
      onOpen: (s) => s.tell(OWN),
      // Only the last state is told, as when both were done before anybody looked.
      on: (m, s) => (m.t === 'resume' && s.tell(OWN), true),
    });
    const pause = error(computer.pause());
    await computer.resume();
    await computer.resume();
    expect(desktop.received.map((m) => m.t)).toEqual(['pause', 'resume']);
    computer.close();
    await pause;
  });

  it('stop with two unanswered goals names the older one', async () => {
    const { desktop, computer } = await start({ on: () => true });
    const goals = [error(computer.goal('One')), error(computer.goal('Two'))];
    const stop = error(computer.stop());
    await until(() => expect(desktop.received).toHaveLength(3));
    const [one, , stopped] = desktop.received as { id: string }[];
    expect(stopped!.id).toBe(one!.id);
    computer.close();
    await Promise.all([...goals, stop]);
  });

  it('stop right behind goal names the new goal', async () => {
    const { desktop, computer } = await start();
    const goal = computer.goal('Long work');
    await computer.stop();
    expect((await goal).cancelled).toBe(true);
    const [first, second] = desktop.received as { id: string }[];
    expect(second!.id).toBe(first!.id);
  });

  it('a status from before the goal began does not count as its end', async () => {
    const { desktop, computer } = await start({ on: () => true });
    const goal = computer.goal('Long work');
    const settled = vi.fn();
    const asked = [computer.stop().then(settled), computer.pause().then(settled, settled)];
    await until(() => expect(desktop.received).toHaveLength(3));
    desktop.become('ready');
    await settle();
    expect(settled).not.toHaveBeenCalled();
    desktop.become('working', { goal: { id: (desktop.received[0] as { id: string }).id, mine: true } });
    desktop.finish({ ok: false, cancelled: true });
    await Promise.all([goal, ...asked]);
  });

  it('stop behind a goal that just ended does not name the old one', async () => {
    const { desktop, computer } = await start({ onOpen: (s) => s.tell(OWN) });
    desktop.sessions[0]!.tell({ t: 'result', goal: OWN.goal.id, ok: true, confirmed: true, cancelled: false, text: 'x', seconds: 1 });
    await until(() => expect(computer.lastResult()).not.toBeNull());
    expect((await error(computer.stop())).code).toBe('not_yours');
    expect(desktop.received).toEqual([]);
  });

  it('with no goal of ones own nothing is sent', async () => {
    for (const goal of [null, { id: 'somebody_elses', mine: false }]) {
      const { desktop, computer } = await start({ onOpen: (s) => s.tell({ t: 'status', state: 'busy', paused: false, goal }) });
      for (const act of ['stop', 'pause', 'resume'] as const) {
        const e = await error(computer[act]());
        expect(e.code).toBe('not_yours');
        expect(e.message).toBe('You have no goal running on this desktop.');
      }
      await settle();
      expect(desktop.received).toEqual([]);
    }
  });

  it('stop also ends when only the status shows that the goal is gone', async () => {
    const { computer } = await start({
      onOpen: (s) => s.tell(OWN),
      on: (_m, s) => (s.tell({ t: 'status', state: 'ready', paused: false, goal: null }), true),
    });
    await computer.stop();
  });

  it('pausing a goal that ends meanwhile, and a refusal, reject', async () => {
    const ending = await start({
      onOpen: (s) => s.tell(OWN),
      on: (_m, s) => (s.tell({ t: 'status', state: 'ready', paused: false, goal: null }), true),
    });
    expect((await error(ending.computer.pause())).code).toBe('too_late');
    const refusing = await start({
      onOpen: (s) => s.tell(OWN),
      on: (m, s) => m.t === 'stop' && (s.tell({ t: 'refused', what: 'stop', id: m.id, error: 'not_yours' }), true),
    });
    expect((await error(refusing.computer.stop())).code).toBe('not_yours');
  });

  it('a desktop that does not answer is an error after ten seconds', async () => {
    const { computer } = await start({ onOpen: (s) => s.tell(OWN), on: () => true });
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const asked = [error(computer.stop()), error(computer.apps())];
    await vi.advanceTimersByTimeAsync(10_000);
    const [stop, apps] = await Promise.all(asked);
    for (const e of [stop!, apps!]) {
      expect(e.code).toBe('desktop_offline');
      expect(e.message).toContain('did not answer');
    }
    expect(stop!.message).toMatch(/The stop was sent.*may still take effect.*status/);
    expect(apps!.message).not.toContain('stop');
  });

  it('lists the apps, or says why not', async () => {
    const { computer } = await start();
    expect(await computer.apps()).toEqual(APPS);
    const off = await start({ on: (_m, s) => (s.tell({ t: 'refused', what: 'apps', error: 'off' }), true) });
    expect((await error(off.computer.apps())).code).toBe('off');
  });

  it('onStatus follows the desktop until it is removed', async () => {
    const { desktop, computer } = await start();
    const seen: string[] = [];
    const off = computer.onStatus((s) => seen.push(s.state));
    desktop.become('off');
    await until(() => expect(seen).toEqual(['off']));
    off();
    desktop.become('ready');
    await until(() => expect(computer.status().state).toBe('ready'));
    expect(seen).toEqual(['off']);
  });

  it('keeps the result of a goal that ended while nobody was connected', async () => {
    const { computer } = await start({
      onOpen: (s) => {
        s.tell({ t: 'result', goal: 'goal_from_before', ok: true, confirmed: false, cancelled: false, text: 'Written.', seconds: 9 });
        s.tell({ t: 'status', state: 'ready', paused: false, goal: null });
      },
    });
    expect(computer.lastResult()).toMatchObject({ goal: 'goal_from_before', text: 'Written.' });
    expect(computer.lastRefusal()).toBeNull();
  });

  it('keeps the refusal of a goal that did not start while nobody was connected, apart from a new goal', async () => {
    const { desktop, computer } = await start({
      onOpen: (s) => {
        s.tell({ t: 'status', state: 'ready', paused: false, goal: null });
        s.tell({ t: 'refused', what: 'goal', id: 'goal_from_before', error: 'no_credits' });
        s.tell({ t: 'refused', what: 'stop', id: 'goal_from_before', error: 'too_late' });
      },
    });
    const goal = computer.goal('Next');
    await until(() => expect(computer.status().state).toBe('working'));
    desktop.finish();
    expect((await goal).ok).toBe(true);
    expect(computer.lastRefusal()).toEqual({ goal: 'goal_from_before', code: 'no_credits', message: expect.stringContaining('credits') });
  });

  it('a refused goal of its own is not kept as an earlier one', async () => {
    const { computer } = await start({ on: (_m, s) => (s.tell({ t: 'refused', what: 'goal', error: 'off' }), true) });
    await error(computer.goal('Next'));
    expect(computer.lastRefusal()).toBeNull();
  });
});
