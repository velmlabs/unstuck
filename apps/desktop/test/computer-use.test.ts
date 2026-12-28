// @vitest-environment node
import { readFileSync } from 'node:fs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  MAX_CU_ACTIVITY,
  createCuBridge,
  createCuHub,
  createCuState,
  createCuTransport,
  reduceCuEvent,
  type CuBridge,
  type CuDeviceEvent,
  type CuEvent,
  type CuHubTransport,
  type CuState,
  type CuTransport,
} from '../src/computer-use';
import type { AppToPlan6, Plan6ErrorCode, Plan6State, Plan6ToApp } from '../src/plan6';

const recorded = readFileSync(new URL('./fixtures/plan6-session.jsonl', import.meta.url), 'utf8')
  .trim()
  .split('\n')
  .map((line) => JSON.parse(line) as { from: string; m: Plan6ToApp })
  .filter((line) => line.from === 'plan6')
  .map((line) => line.m);

type Status = Extract<Plan6ToApp, { t: 'status' }>;
const status = (state: Plan6State, goal: string | null = null): Status => ({
  t: 'status',
  protocol: 1,
  state,
  device: 'linux',
  goal,
  paused: false,
  watching: false,
  takeover: false,
});
const ask: Plan6ToApp = { t: 'approve_request', id: '1', text: 'Send?', details: 'all of it', seconds: 600 };
const need: Plan6ToApp = { t: 'needs_you', id: '2', kind: 'question', text: 'Which note?', seconds: 600 };
const closed = (id: string): Plan6ToApp => ({ t: 'closed', id, how: 'answered' });
const result: Plan6ToApp = { t: 'result', ok: true, confirmed: false, cancelled: false, text: 'Done', seconds: 1, dollars: 0 };
const failure = (error: Plan6ErrorCode): Plan6ToApp => ({ t: 'error', error, detail: `${error} happened` });
const settings: CuEvent = { t: 'error', error: 'settings', detail: 'plan6.toml: bad line' };

const play = (events: CuEvent[], from: CuState = createCuState()) => events.reduce(reduceCuEvent, from);

function fake(snapshot?: () => Promise<CuEvent[]>) {
  const sent: AppToPlan6[] = [];
  let handler: ((event: CuEvent) => void) | null = null;
  const unlisten = vi.fn(() => {
    handler = null;
  });
  const transport: CuTransport = {
    async send(cmd) {
      sent.push(cmd);
    },
    async listen(h) {
      handler = h;
      return unlisten;
    },
    ...(snapshot ? { snapshot } : {}),
  };
  return { transport, sent, unlisten, emit: (...events: CuEvent[]) => events.forEach((e) => handler?.(e)) };
}

describe('reduceCuEvent', () => {
  it('ends the recorded conversation with no open question and a result', () => {
    const state = play(recorded);
    expect(state.question).toBeNull();
    expect(state.result).toMatchObject({ cancelled: false, ok: true });
    expect(state.apps.map((a) => a.name)).toEqual(['bank', 'notes']);
    expect(state.status?.state).toBe('ready');
    expect(state.activity.at(-1)?.text).toContain('Done:');
  });

  it.each([ask, need])('keeps a $t open through a ready status until its own closed', (question) => {
    const open = play([question, status('ready')]);
    expect(open.question).toEqual(question);
    expect(reduceCuEvent(open, closed('other'))).toBe(open);
    expect(reduceCuEvent(open, closed((question as { id: string }).id)).question).toBeNull();
  });

  it('clears goalSent at a result, not at a status', () => {
    const sent: CuState = { ...createCuState(), goalSent: true };
    expect(play([status('ready')], sent).goalSent).toBe(true);
    expect(play([status('agent', 'share'), status('ready')], sent).goalSent).toBe(true);
    // A device that cannot be reached during a goal does not end it.
    expect(play([status('offline', 'share')], sent).goalSent).toBe(true);
    expect(play([result], sent).goalSent).toBe(false);
  });

  it('clears goalSent when the app says the engine is gone', () => {
    const sent: CuState = { ...createCuState(), goalSent: true };
    expect(play([status('offline')], sent).goalSent).toBe(false);
    expect(play([settings], sent).goalSent).toBe(false);
  });

  it('takes a takeover without a goal for what the person asked for, not for a question', () => {
    const hands: Plan6ToApp = { t: 'needs_you', id: '3', kind: 'takeover', text: 'You asked for it.', seconds: 600 };
    const taken = play([status('ready'), hands], { ...createCuState(), takeoverAsked: true });
    expect(taken).toMatchObject({ takeover: '3', takeoverAsked: false, question: null });
    expect(reduceCuEvent(taken, closed('other'))).toBe(taken);
    expect(reduceCuEvent(taken, closed('3')).takeover).toBeNull();
    // With a goal it is the agent that asks.
    for (const state of [play([status('agent', 'share')]), { ...createCuState(), goalSent: true }]) {
      expect(play([hands], state)).toMatchObject({ takeover: null, question: hands });
    }
  });

  it.each([failure('busy'), status('offline')])('ends the wait for a takeover at $t', (event) => {
    expect(play([event], { ...createCuState(), takeoverAsked: true }).takeoverAsked).toBe(false);
    expect(play([status('ready')], { ...createCuState(), takeoverAsked: true }).takeoverAsked).toBe(true);
  });

  it('keeps a result that is ok and not confirmed as it is', () => {
    expect(play([result]).result).toEqual(result);
  });

  it('keeps only the latest activity', () => {
    const lines = Array.from({ length: MAX_CU_ACTIVITY + 5 }, (_, i): CuEvent => ({ t: 'activity', at: i, text: `step ${i}` }));
    const { activity } = play(lines);
    expect(MAX_CU_ACTIVITY).toBe(200);
    expect(activity).toHaveLength(MAX_CU_ACTIVITY);
    expect(activity[0]).toEqual({ at: 5, text: 'step 5' });
    expect(activity.at(-1)).toEqual({ at: MAX_CU_ACTIVITY + 4, text: `step ${MAX_CU_ACTIVITY + 4}` });
  });

  it('keeps a models error through the result and statuses that follow', () => {
    expect(play([failure('models'), result, status('ready')]).error).toEqual({ error: 'models', detail: 'models happened' });
  });

  it('ends a models error with the engine, which starts again with the new key', () => {
    expect(play([failure('models'), status('offline')]).error).toBeNull();
    expect(play([failure('models'), status('offline', 'share')]).error?.error).toBe('models');
  });

  it.each([{ t: 'apps', apps: [] } as CuEvent, failure('failed'), settings, status('offline')])('ends the wait for the apps at %j', (event) => {
    const asked: CuState = { ...createCuState(), appsAsked: true };
    expect(play([status('ready')], asked).appsAsked).toBe(true);
    expect(play([event], asked).appsAsked).toBe(false);
  });

  it('keeps a device error until a ready status', () => {
    const broken = play([failure('device'), result, status('agent', 'x'), status('offline')]);
    expect(broken.error?.error).toBe('device');
    expect(reduceCuEvent(broken, status('ready')).error).toBeNull();
  });

  it('takes what fails during a takeover as a notice that ends nothing', () => {
    const lost: Plan6ToApp = { t: 'error', error: 'failed', detail: 'up to 5 letters were not typed' };
    const mine: Plan6ToApp = { t: 'needs_you', id: '3', kind: 'takeover', text: 'x', seconds: 600 };
    const held = { ...status('agent', 'share'), paused: true, takeover: true };
    for (const before of [play([held]), play([mine]), { ...play([held]), goalSent: true, appsAsked: true, takeoverAsked: true }]) {
      expect(reduceCuEvent(before, lost)).toEqual({ ...before, handsNotice: lost.detail });
    }
    // The end of the goal is no reason to hide it.
    expect(play([held, lost, result, status('ready')]).handsNotice).toBe(lost.detail);
    // Everything else is as without a takeover.
    expect(play([held, failure('device')])).toMatchObject({ handsNotice: null, error: { error: 'device' } });
    for (const without of [[], [held, status('agent', 'share')], [held, { ...status('offline'), takeover: true }]]) {
      expect(play([...without, lost])).toMatchObject({ handsNotice: null, error: { error: 'failed' } });
    }
  });

  it.each(['busy', 'bad_message', 'too_late', 'failed'] as const)('keeps a %s error until a result', (code) => {
    const broken = play([failure(code), status('ready')]);
    expect(broken.error?.error).toBe(code);
    expect(reduceCuEvent(broken, result).error).toBeNull();
  });

  it('keeps a settings error until a status that is not offline', () => {
    const broken = play([settings, result, status('offline')]);
    expect(broken.error).toEqual({ error: 'settings', detail: 'plan6.toml: bad line' });
    expect(reduceCuEvent(broken, status('ready')).error).toBeNull();
    expect(reduceCuEvent(broken, status('agent', 'x')).error).toBeNull();
  });

  it('leaves the state alone for the live picture', () => {
    const state = createCuState();
    expect(play([{ t: 'picture', n: 1, w: 2, h: 3, jpeg: 'x' }, { t: 'fields', fields: [] }, { t: 'focus', kind: null }], state)).toBe(state);
  });
});

describe('createCuTransport', () => {
  /** As Rust sends it: the `device` of a status goes on as `platform`. */
  const tagged = (device: string, event: CuEvent) => {
    const { device: platform, ...rest } = event as Status;
    return platform ? { ...rest, device, platform } : { ...event, device };
  };
  const bad = [
    status('ready'),
    { ...tagged('here', status('ready')), device: 7 },
    { ...tagged('here', status('ready')), platform: 'toaster' },
    { device: 'here', t: 'status' },
    { device: 'here', t: 'later_type' },
    { device: 'here', t: 'error', error: 'other', detail: 'x' },
    { device: 'here', t: 'error', error: 'settings' },
    { t: 'closed', id: '1', how: 'answered' },
    'text',
    null,
  ];

  it('sends through cu_send and passes on only events it knows, from plan6, with their device', async () => {
    let emit: (event: { payload: unknown }) => void = () => {};
    const invoke = vi.fn(async () => undefined);
    const listen = vi.fn(async (_name: string, handler: typeof emit) => {
      emit = handler;
      return () => {};
    });
    const transport = createCuTransport({ invoke: invoke as never, listen: listen as never });

    await transport.send('phone-1', { t: 'stop_agent' });
    expect(invoke).toHaveBeenCalledWith('cu_send', { device: 'phone-1', cmd: { t: 'stop_agent' } });

    const received: CuDeviceEvent[] = [];
    await transport.listen((event) => received.push(event));
    expect(listen).toHaveBeenCalledWith('plan6', expect.any(Function));
    for (const payload of [...bad, tagged('here', status('ready')), tagged('phone-1', settings)]) emit({ payload });
    expect(received).toEqual([
      { device: 'here', event: status('ready') },
      { device: 'phone-1', event: settings },
    ]);
  });

  it('reads the snapshot and drops what it does not know', async () => {
    const invoke = vi.fn(async () => [tagged('here', status('offline')), ...bad, tagged('phone-1', ask)]);
    const transport = createCuTransport({ invoke: invoke as never, listen: async () => () => {} });
    expect(await transport.snapshot!()).toEqual([
      { device: 'here', event: status('offline') },
      { device: 'phone-1', event: ask },
    ]);
    expect(invoke).toHaveBeenCalledWith('cu_snapshot');
  });

  it('takes a snapshot that is not a list as empty', async () => {
    const transport = createCuTransport({ invoke: (async () => null) as never, listen: async () => () => {} });
    expect(await transport.snapshot!()).toEqual([]);
  });
});

describe('createCuHub', () => {
  function fakeHub(snapshot?: () => Promise<CuDeviceEvent[]>) {
    const sent: [string, AppToPlan6][] = [];
    let handler: ((event: CuDeviceEvent) => void) | null = null;
    const unlisten = vi.fn();
    const transport: CuHubTransport = {
      send: async (device, cmd) => void sent.push([device, cmd]),
      async listen(h) {
        handler = h;
        return unlisten;
      },
      ...(snapshot ? { snapshot } : {}),
    };
    return { transport, sent, unlisten, emit: (device: string, ...events: CuEvent[]) => events.forEach((event) => handler!({ device, event })) };
  }
  const settled = () => new Promise((done) => setTimeout(done));
  const picture = (n: number): Plan6ToApp => ({ t: 'picture', n, w: 2, h: 3, jpeg: `${n}` });

  it('keeps two devices apart: state, pictures, commands and Stop', async () => {
    const f = fakeHub();
    const hub = createCuHub(f.transport);
    const here = hub.device('here');
    const phone = hub.device('phone-1');
    expect(hub.device('phone-1')).toBe(phone);
    const seen: string[] = [];
    here.onPicture((p) => seen.push(`here ${p.n}`));
    phone.onPicture((p) => seen.push(`phone ${p.n}`));
    await hub.start();
    await settled();
    f.emit('here', status('agent', 'a'), picture(3));
    f.emit('phone-1', status('ready'), picture(3), { t: 'activity', at: 1, text: 'on the phone' });
    // Each counts for itself.
    f.emit('here', picture(3));
    expect(seen).toEqual(['here 3', 'phone 3']);
    expect(here.getState()).toMatchObject({ status: { state: 'agent' }, activity: [] });
    expect(phone.getState()).toMatchObject({ status: { state: 'ready' }, activity: [{ text: 'on the phone' }] });

    f.sent.length = 0;
    await phone.stop();
    await phone.watch(true);
    await phone.drawn(3);
    expect(f.sent).toEqual([
      ['phone-1', { t: 'stop_agent' }],
      ['phone-1', { t: 'watch', on: true }],
      ['phone-1', { t: 'drawn', n: 3 }],
    ]);
    // Only the phone is asked for its picture again.
    f.emit('phone-1', status('ready'));
    f.emit('here', status('ready'));
    expect(f.sent.slice(3)).toEqual([['phone-1', { t: 'watch', on: true }]]);
  });

  it('lists the open questions of all devices, first come first', async () => {
    const f = fakeHub();
    const hub = createCuHub(f.transport);
    const changed = vi.fn();
    const off = hub.subscribe(changed);
    await hub.start();
    f.emit('phone-1', ask);
    f.emit('here', ask, status('ready'));
    await settled();
    expect(hub.questions()).toEqual([
      { device: 'phone-1', question: ask },
      { device: 'here', question: ask },
    ]);
    expect(changed).toHaveBeenCalledTimes(2);
    const before = hub.questions();
    f.emit('phone-1', { t: 'activity', at: 1, text: 'x' }, closed('other'));
    expect(hub.questions()).toBe(before);
    // The same id on the other device is another question.
    f.emit('phone-1', closed('1'));
    expect(hub.questions()).toEqual([{ device: 'here', question: ask }]);
    expect(hub.questions()[0]).toBe(before[1]);
    off();
    f.emit('here', need);
    expect(hub.questions()).toEqual([{ device: 'here', question: need }]);
    expect(changed).toHaveBeenCalledTimes(3);
  });

  it('finds what each device said before the page was there, also of one nobody has asked for', async () => {
    const f = fakeHub(async () => [
      { device: 'here', event: status('ready') },
      { device: 'phone-1', event: { ...status('needs_you', 'x'), watching: true } },
      { device: 'phone-1', event: ask },
    ]);
    const hub = createCuHub(f.transport);
    await hub.start();
    await settled();
    expect(hub.questions()).toEqual([{ device: 'phone-1', question: ask }]);
    expect(hub.device('here').getState().status?.state).toBe('ready');
    // Nobody looks at its picture any more.
    expect(f.sent).toEqual([['phone-1', { t: 'watch', on: false }]]);
  });

  it('passes on every event with its device', async () => {
    const f = fakeHub();
    const hub = createCuHub(f.transport, { controlsPicture: false });
    const seen: CuDeviceEvent[] = [];
    const off = hub.onEvent((event) => seen.push(event));
    await hub.start();
    f.emit('phone-1', { ...status('ready'), watching: true });
    await settled();
    off();
    f.emit('phone-1', ask);
    expect(seen).toEqual([{ device: 'phone-1', event: { ...status('ready'), watching: true } }]);
    expect(f.sent).toEqual([]);
  });

  it.each([
    ['here', 'macos', 0],
    ['phone-1', 'android', 3],
  ] as const)('asks for the picture of %s again while it is offline only when it is a phone', async (id, platform, times) => {
    vi.useFakeTimers();
    try {
      const f = fakeHub();
      const hub = createCuHub(f.transport);
      await hub.start();
      const said = (state: Plan6State, watching: boolean): CuEvent => ({ ...status(state), device: platform, watching });
      await hub.device(id).watch(true);
      await vi.advanceTimersByTimeAsync(0);
      f.emit(id, said('offline', true));
      f.sent.length = 0;
      await vi.advanceTimersByTimeAsync(9000);
      expect(f.sent).toHaveLength(times);
      // The engine that "Start it again" brings knows nothing of the picture.
      f.sent.length = 0;
      f.emit(id, said('ready', false));
      expect(f.sent).toEqual([[id, { t: 'watch', on: true }]]);
      hub.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it('goes on without a snapshot, and stops listening', async () => {
    const f = fakeHub(() => Promise.reject(new Error('not allowed')));
    const hub = createCuHub(f.transport);
    await hub.start();
    f.emit('here', status('ready'));
    await settled();
    expect(hub.device('here').getState().status?.state).toBe('ready');
    hub.dispose();
    expect(f.unlisten).toHaveBeenCalledTimes(1);
    f.emit('here', status('offline'));
    expect(hub.device('here').getState().status?.state).toBe('ready');
  });
});

describe('createCuBridge', () => {
  it('asks once for a takeover, until it comes or can not be sent', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    await bridge.takeOver();
    await bridge.takeOver();
    expect(f.sent).toEqual([{ t: 'takeover' }]);
    f.emit({ t: 'needs_you', id: '3', kind: 'takeover', text: 'You asked for it.', seconds: 600 }, closed('3'));
    f.transport.send = async () => Promise.reject(new Error('gone'));
    await expect(bridge.takeOver()).rejects.toThrow('gone');
    expect(bridge.getState().takeoverAsked).toBe(false);
  });

  it('gives back only after the input that is on its way, but does not wait for ever', async () => {
    vi.useFakeTimers();
    try {
      for (const last of ['resume', 'needs_you_answer'] as const) {
        const f = fake();
        const bridge = createCuBridge(f.transport);
        const begun: string[] = [];
        let finish = () => undefined as void;
        f.transport.send = (m) => {
          begun.push(m.t);
          return m.t === 'text' ? new Promise((resolve) => void (finish = resolve)) : Promise.resolve();
        };
        const end = () => (last === 'resume' ? bridge.resume() : bridge.answer('1', { outcome: 'done' }));
        void bridge.input({ t: 'text', text: 'a' });
        void end();
        await vi.advanceTimersByTimeAsync(500);
        expect(begun).toEqual(['text']);
        finish();
        await vi.advanceTimersByTimeAsync(0);
        expect(begun).toEqual(['text', last]);
        void bridge.input({ t: 'text', text: 'stuck' });
        void end();
        await vi.advanceTimersByTimeAsync(3000);
        expect(begun).toEqual(['text', last, 'text', last]);
      }
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  describe('ending a pause during a goal after something was typed', () => {
    const working: Status = { ...status('agent', 'share'), watching: true };
    const held: Status = { ...working, paused: true, takeover: true };
    const focus: CuEvent = { t: 'focus', kind: 'text' };
    const up = { t: 'mouse', action: 'up', x: 0, y: 0, button: 'left' };
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());

    /** Whoever types looks at the picture. */
    async function typed(looks = true) {
      const f = fake();
      const bridge = createCuBridge(f.transport);
      await bridge.start();
      if (looks) await bridge.watch(true);
      f.emit(looks ? held : { ...held, watching: false });
      await bridge.input({ t: 'text', text: 'a' });
      f.sent.length = 0;
      return { f, bridge };
    }
    let n = 0;
    const picture = (jpeg = `${n}`): CuEvent => ({ t: 'picture', n: (n += 1), w: 1, h: 1, jpeg });
    const later = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

    it('waits for two answers, because the first can be from before', async () => {
      const { f, bridge } = await typed();
      f.emit(focus);
      void bridge.resume();
      await later();
      // Letting go of no button does nothing, but the engine tells the focus after it.
      expect(f.sent).toEqual([up]);
      f.emit(focus);
      await later(100);
      expect(f.sent).toEqual([up, up]);
      f.emit(focus);
      await later();
      expect(f.sent).toEqual([up, up, { t: 'resume' }]);
      expect(bridge.getState().typingUnsure).toBe(false);
      f.emit(working);
      expect(vi.getTimerCount()).toBe(0);
      f.emit(held);
      // Nothing is on its way, and letting a key go does nothing on the device.
      await bridge.input({ t: 'key', action: 'up', key: 'a', modifiers: 0 });
      f.sent.length = 0;
      await bridge.resume();
      expect(f.sent).toEqual([{ t: 'resume' }]);
    });

    it('waits as long as pictures change or the focus comes, however long that takes', async () => {
      const { f, bridge } = await typed();
      void bridge.resume();
      for (let i = 0; i < 20; i += 1) {
        await later(14_900);
        f.emit(picture());
      }
      expect(f.sent).toEqual([up]);
      for (let i = 0; i < 2; i += 1) {
        await later(14_900);
        expect(f.sent).not.toContainEqual({ t: 'resume' });
        f.emit(focus);
      }
      await later();
      expect(f.sent.at(-1)).toEqual({ t: 'resume' });
      expect(bridge.getState().typingUnsure).toBe(false);
    });

    it('goes on waiting when nothing changes, and says that, until the engine says that all is done', async () => {
      for (const pictures of [false, true]) {
        const { f, bridge } = await typed();
        f.emit(picture('still'));
        void bridge.resume();
        // The engine repeats a picture that stays the same.
        for (let i = 0; i < 14; i += 1) {
          await later(1000);
          if (pictures) f.emit(picture('still'));
        }
        await later(900);
        expect(bridge.getState().nothingChanges).toBe(false);
        await later(100);
        expect(bridge.getState()).toMatchObject({ nothingChanges: true, stillTyping: true });
        f.emit(picture());
        expect(bridge.getState()).toMatchObject({ nothingChanges: false, stillTyping: true });
        await later(600_000);
        expect(bridge.getState()).toMatchObject({ nothingChanges: true, stillTyping: true });
        expect(f.sent).not.toContainEqual({ t: 'resume' });
        f.emit(focus, focus);
        await later();
        expect(f.sent.at(-1)).toEqual({ t: 'resume' });
        expect(bridge.getState()).toMatchObject({ nothingChanges: false, stillTyping: false });
        f.emit(working);
        expect(vi.getTimerCount()).toBe(0);
        expect(bridge.getState().typingUnsure).toBe(false);
      }
    });

    it('asks again while nothing changes, as the engine leaves out what is too much at once', async () => {
      const { f, bridge } = await typed();
      const { send } = f.transport;
      f.transport.send = async (m) => (m.t === 'mouse' ? Promise.reject(new Error('lost')) : send(m));
      void bridge.resume();
      await later(14_000);
      f.transport.send = send;
      expect(f.sent).toEqual([]);
      await later(1000);
      expect(f.sent).toEqual([up]);
      await later(15_000);
      expect(f.sent).toEqual([up, up]);
      f.emit(focus, focus);
      await later();
      expect(f.sent.at(-1)).toEqual({ t: 'resume' });
      f.emit(working);
      expect(vi.getTimerCount()).toBe(0);
    });

    it('has the engine show pictures for it when nobody looks, as it says nothing else', async () => {
      const { f, bridge } = await typed(false);
      void bridge.resume();
      await later();
      expect(f.sent).toEqual([{ t: 'watch', on: true }, up]);
      f.emit({ ...held, watching: true } as CuEvent, focus, focus);
      await later();
      expect(f.sent.filter((m) => m.t !== 'mouse')).toEqual([{ t: 'watch', on: true }, { t: 'watch', on: false }, { t: 'resume' }]);
    });

    it('keeps a notice of the engine until it is read, or the next takeover or goal', async () => {
      const lost: Plan6ToApp = { t: 'error', error: 'failed', detail: 'up to 5 letters were not typed' };
      for (const next of [(b: CuBridge) => b.dismissHandsNotice(), (b: CuBridge) => b.takeOver(), (b: CuBridge) => b.sendGoal('x')]) {
        const { f, bridge } = await typed();
        f.emit(lost, working);
        expect(bridge.getState().handsNotice).toBe(lost.detail);
        await next(bridge);
        expect(bridge.getState().handsNotice).toBeNull();
      }
    });

    it('leaves it to the engine to say what was lost, whenever that comes', async () => {
      const lost: Plan6ToApp = { t: 'error', error: 'failed', detail: 'up to 5 letters were not typed' };
      for (const before of [true, false]) {
        const { f, bridge } = await typed();
        const seen: [boolean, string | null][] = [];
        bridge.subscribe(({ typingUnsure, handsNotice }) => seen.push([typingUnsure, handsNotice]));
        if (before) f.emit(lost);
        void bridge.resume();
        await later(1000);
        void bridge.giveBackNow();
        await later();
        f.emit({ ...held, paused: false } as CuEvent);
        // It finishes what it had begun first.
        await later(4000);
        if (!before) f.emit(lost);
        f.emit(working);
        expect(seen.at(-1)).toEqual([false, lost.detail]);
        expect(seen.some(([unsure]) => unsure)).toBe(false);
      }
    });

    it('hears the end of the takeover while the resume is on its way', async () => {
      const { f, bridge } = await typed();
      f.transport.send = async (m) => (m.t === 'resume' ? f.emit(working) : undefined);
      void bridge.resume();
      await later(1000);
      void bridge.giveBackNow();
      await later();
      expect(bridge.getState().typingUnsure).toBe(true);
    });

    it('does not say so of a takeover that went on', async () => {
      const { f, bridge } = await typed();
      void bridge.resume();
      await later(1000);
      void bridge.giveBackNow();
      await later();
      await bridge.pause();
      f.emit(held);
      await bridge.input({ t: 'text', text: 'b' });
      void bridge.resume();
      await later();
      f.emit(focus, focus);
      await later();
      f.emit(working);
      expect(bridge.getState().typingUnsure).toBe(false);
    });

    it('says so until the next takeover or goal', async () => {
      for (const next of [(b: CuBridge) => b.takeOver(), (b: CuBridge) => b.sendGoal('x')]) {
        const { f, bridge } = await typed();
        void bridge.resume();
        await later(1000);
        void bridge.giveBackNow();
        await later();
        f.emit(working);
        expect(bridge.getState().typingUnsure).toBe(true);
        await next(bridge);
        expect(bridge.getState().typingUnsure).toBe(false);
      }
    });
  });

  describe('giving back a long text', () => {
    const working = { ...status('agent', 'share'), watching: true } as CuEvent;
    const held = { ...working, paused: true, takeover: true } as CuEvent;
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());
    const later = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

    async function givingBack() {
      const f = fake();
      const bridge = createCuBridge(f.transport);
      await bridge.start();
      await bridge.watch(true);
      f.emit(held);
      await bridge.input({ t: 'text', text: 'a'.repeat(2000) });
      f.sent.length = 0;
      void bridge.resume('give back');
      await later();
      return { f, bridge, said: () => f.sent.filter((m) => m.t !== 'mouse') };
    }

    it('says after a moment that it is still being typed, until that is done', async () => {
      const { f, bridge, said } = await givingBack();
      await later(1400);
      expect(bridge.getState().stillTyping).toBe(false);
      await later(200);
      expect(bridge.getState().stillTyping).toBe(true);
      f.emit({ t: 'focus', kind: 'text' }, { t: 'focus', kind: 'text' });
      await later();
      expect(bridge.getState()).toMatchObject({ stillTyping: false, resuming: 'give back' });
      expect(said()).toEqual([{ t: 'resume' }]);
    });

    it('gives back at once when the person says so, and only once', async () => {
      const { f, bridge, said } = await givingBack();
      await later(2000);
      bridge.giveBackNow();
      bridge.giveBackNow();
      await later();
      expect(said()).toEqual([{ t: 'resume' }]);
      expect(bridge.getState()).toMatchObject({ stillTyping: false, resuming: 'give back' });
      f.emit(working);
      bridge.giveBackNow();
      expect(said()).toEqual([{ t: 'resume' }]);
      expect(vi.getTimerCount()).toBe(0);
    });

    it('goes on watching for that when the picture has left the screen, and stops then', async () => {
      const { f, bridge, said } = await givingBack();
      await bridge.watch(false);
      f.emit(held);
      expect(said()).toEqual([]);
      bridge.giveBackNow();
      await later();
      expect(said()).toEqual([{ t: 'watch', on: false }, { t: 'resume' }]);
    });

    it('leaves the picture on when it has come back meanwhile', async () => {
      const { bridge, said } = await givingBack();
      await bridge.watch(false);
      await bridge.watch(true);
      bridge.giveBackNow();
      await later();
      expect(said()).toEqual([{ t: 'watch', on: true }, { t: 'resume' }]);
    });
  });

  describe('ending a takeover that is a question after something was typed', () => {
    const mine: CuEvent = { t: 'needs_you', id: 'q', kind: 'takeover', text: 'x', seconds: 600 };
    const focus: CuEvent = { t: 'focus', kind: 'text' };
    const answer: AppToPlan6 = { t: 'needs_you_answer', id: 'q', outcome: 'done' };
    const end: AppToPlan6 = { t: 'stop_agent' };
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());
    const later = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

    async function typed(goal: string | null, more: Partial<Status> = {}) {
      const f = fake();
      const bridge = createCuBridge(f.transport);
      await bridge.start();
      if (goal) f.emit(status('agent', goal));
      f.emit(mine, { ...status('needs_you', goal), takeover: true, ...more });
      await bridge.input({ t: 'text', text: 'a' });
      f.sent.length = 0;
      return { f, bridge, said: () => f.sent.filter((m) => m.t !== 'mouse' && m.t !== 'watch') };
    }
    const over = (goal: string | null) => [closed('q'), status(goal ? 'agent' : 'ready', goal)];

    it.each([[null], ['share']])('says Done only when all has arrived, with the goal %s', async (goal) => {
      const { f, bridge, said } = await typed(goal);
      void bridge.answer('q', { outcome: 'done' });
      void bridge.answer('q', { outcome: 'done' });
      await later(2000);
      expect(said()).toEqual([]);
      expect(bridge.getState()).toMatchObject({ answering: 'q', stillTyping: true });
      f.emit(focus, focus);
      await later();
      expect(said()).toEqual([answer]);
      f.emit(...over(goal));
      expect(bridge.getState()).toMatchObject({ answering: null, stillTyping: false, typingUnsure: false });
      expect(vi.getTimerCount()).toBe(0);
    });

    it.each([
      ['the person does not wait', (b: CuBridge) => void b.giveBackNow()],
      ['nothing changes any more', () => later(15_000)],
    ])('leaves it to the engine to say what was lost when %s', async (_what, end) => {
      const lost: Plan6ToApp = { t: 'error', error: 'failed', detail: 'up to 5 letters were not typed' };
      for (const told of [false, true]) {
        const { f, bridge, said } = await typed('share');
        void bridge.answer('q', { outcome: 'done' });
        await later();
        await end(bridge);
        await later();
        expect(said()).toEqual([answer]);
        if (told) f.emit(lost);
        f.emit(...over('share'));
        expect(bridge.getState()).toMatchObject({ typingUnsure: false, handsNotice: told ? lost.detail : null });
      }
    });

    it.each([[1000], [20_000]])('drops the rest without a goal only when the person does not wait, here for %s ms', async (ms) => {
      const lost: Plan6ToApp = { t: 'error', error: 'failed', detail: 'up to 5 letters were not typed' };
      const before = ms > 15_000 ? [answer] : [];
      for (const told of [false, true]) {
        const { f, bridge, said } = await typed(null);
        void bridge.answer('q', { outcome: 'done' });
        await later(ms);
        expect(said()).toEqual(before);
        void bridge.giveBackNow();
        void bridge.giveBackNow();
        await later();
        expect(said()).toEqual([...before, end]);
        expect(bridge.getState().answering).toBe('q');
        if (told) f.emit(lost);
        f.emit(closed('q'), status('ready'));
        expect(bridge.getState()).toMatchObject({ answering: null, takeover: null, typingUnsure: !told, handsNotice: told ? lost.detail : null });
        expect(vi.getTimerCount()).toBe(0);
      }
    });

    it.each([[null], ['share']])('says that it is still being typed until the takeover has ended, with the goal %s', async (goal) => {
      const { f, bridge, said } = await typed(goal);
      void bridge.answer('q', { outcome: 'done' });
      await later(60_000);
      expect(said()).toEqual([answer]);
      expect(bridge.getState()).toMatchObject({ answering: 'q', stillTyping: true });
      f.emit(...over(goal));
      expect(bridge.getState()).toMatchObject({ answering: null, stillTyping: false, typingUnsure: false, handsNotice: null });
    });

    it('can be pressed again when the engine did not take it', async () => {
      const { f, bridge, said } = await typed(null);
      const { send } = f.transport;
      void bridge.answer('q', { outcome: 'done' });
      await later(2000);
      f.transport.send = async () => Promise.reject(new Error('gone'));
      await expect(bridge.giveBackNow()).rejects.toThrow('gone');
      expect(bridge.getState()).toMatchObject({ answering: null, stillTyping: false, takeover: 'q' });
      f.transport.send = send;
      void bridge.answer('q', { outcome: 'done' });
      await later(2000);
      await bridge.giveBackNow();
      expect(said()).toEqual([end]);
      f.emit(...over(null));
      expect(bridge.getState().typingUnsure).toBe(true);
    });

    it.each<[string, (b: CuBridge, f: ReturnType<typeof fake>) => unknown, string[]]>([
      ['the end of the question', (_, f) => f.emit(closed('q')), []],
      ['the engine going away', (_, f) => f.emit(status('offline')), []],
      ['Stop', (b) => b.stop(), ['stop_agent']],
      ['the end of the bridge', (b) => b.dispose(), []],
    ])('is called off by %s', async (_what, happen, expected) => {
      const { f, bridge, said } = await typed('share');
      void bridge.answer('q', { outcome: 'done' });
      await later(1000);
      happen(bridge, f);
      await later(20_000);
      expect(said().map((m) => m.t)).toEqual(expected);
      expect(bridge.getState().answering).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
    });

    it('waits also when a pause has to end before it', async () => {
      const { f, bridge, said } = await typed('share', { paused: true });
      await bridge.resume('give back');
      void bridge.answer('q', { outcome: 'done' });
      await later(1000);
      expect(said()).toEqual([{ t: 'resume' }]);
      f.emit(focus, focus);
      await later();
      expect(said()).toEqual([{ t: 'resume' }, answer]);
    });

    it('waits for nothing when the person could not do it, or typed nothing since', async () => {
      const { f, bridge, said } = await typed('share');
      await bridge.answer('q', { outcome: 'cant_solve' });
      expect(said()).toHaveLength(1);
      void bridge.answer('q', { outcome: 'done' });
      await later();
      f.emit(focus, focus);
      await later();
      f.emit(closed('q'), mine);
      await bridge.answer('q', { outcome: 'done' });
      expect(said()).toHaveLength(3);
    });

    it('can be said again when it is refused', async () => {
      const { f, bridge } = await typed(null);
      f.transport.send = async () => Promise.reject(new Error('gone'));
      const refused = expect(bridge.answer('q', { outcome: 'done' })).rejects.toThrow('gone');
      await later(15_000);
      await refused;
      f.emit(...over(null));
      expect(bridge.getState()).toMatchObject({ answering: null, typingUnsure: false });
    });
  });

  describe('giving back while the device still works on the input', () => {
    const working = { ...status('agent', 'share'), watching: true } as CuEvent;
    const held = { ...working, paused: true, takeover: true } as CuEvent;
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());

    /** Without the question whether the input is done. */
    const said = (f: ReturnType<typeof fake>) => f.sent.map((m) => m.t).filter((t) => t !== 'mouse' && t !== 'watch');

    /** The device has done all input. */
    async function arrived(f: ReturnType<typeof fake>) {
      await vi.advanceTimersByTimeAsync(1000);
      f.emit({ t: 'focus', kind: 'text' }, { t: 'focus', kind: 'text' });
      await vi.advanceTimersByTimeAsync(0);
    }

    /** Paused by a takeover, with text that the device may still work on. */
    async function typed() {
      const f = fake();
      const bridge = createCuBridge(f.transport);
      await bridge.start();
      await bridge.watch(true);
      f.emit(working);
      await bridge.takeOver();
      f.emit(held);
      await bridge.input({ t: 'text', text: 'a' });
      f.sent.length = 0;
      return { f, bridge };
    }

    it('shows it until the pause has ended, and does it once', async () => {
      const { f, bridge } = await typed();
      expect(bridge.getState()).toMatchObject({ resuming: null, pausedByTakeover: true });
      void bridge.resume('give back');
      void bridge.resume();
      expect(bridge.getState().resuming).toBe('give back');
      await arrived(f);
      expect(said(f)).toEqual(['resume']);
      expect(bridge.getState()).toMatchObject({ resuming: 'give back', pausedByTakeover: false });
      f.emit(working);
      expect(bridge.getState().resuming).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
    });

    it.each<[string, (b: CuBridge, f: ReturnType<typeof fake>) => unknown, string[]]>([
      ['a new takeover', (b) => b.takeOver(), []],
      ['Resume and then Pause', (b) => [b.resume(), b.pause()], ['pause']],
      ['Stop', (b) => b.stop(), ['stop_agent']],
      ['a new goal', (b) => b.sendGoal('next'), ['goal']],
      ['the end of the goal', (_, f) => f.emit({ t: 'result', ok: true, confirmed: true, cancelled: false, text: 'x', seconds: 1, dollars: 0 }), []],
      ['the end of the pause', (_, f) => f.emit(working), []],
      ['the engine going away', (_, f) => f.emit({ ...status('offline'), watching: true } as CuEvent), []],
      ['the end of the bridge', (b) => b.dispose(), []],
    ])('is called off by %s', async (_what, happen, expected) => {
      const { f, bridge } = await typed();
      void bridge.resume('give back');
      await vi.advanceTimersByTimeAsync(1000);
      happen(bridge, f);
      expect(bridge.getState().resuming).toBeNull();
      await vi.advanceTimersByTimeAsync(20_000);
      expect(said(f)).toEqual(expected);
      expect(vi.getTimerCount()).toBe(0);
    });

    it('leaves the pause of the next goal alone after Stop', async () => {
      const { f, bridge } = await typed();
      void bridge.resume('give back');
      await bridge.stop();
      f.emit({ t: 'result', ok: false, confirmed: false, cancelled: true, text: 'x', seconds: 1, dollars: 0 }, status('ready'));
      await bridge.sendGoal('next');
      f.emit(status('agent', 'next'));
      await bridge.pause();
      f.emit({ ...status('agent', 'next'), paused: true } as CuEvent);
      await vi.advanceTimersByTimeAsync(20_000);
      expect(said(f)).toEqual(['stop_agent', 'goal', 'pause']);
      expect(bridge.getState().pausedByTakeover).toBe(false);
    });

    it('pauses again for a takeover that comes when the resume is on its way', async () => {
      const { f, bridge } = await typed();
      void bridge.resume('give back');
      await arrived(f);
      await bridge.takeOver();
      expect(said(f)).toEqual(['resume', 'pause']);
      expect(bridge.getState()).toMatchObject({ resuming: null, pausedByTakeover: true });
    });

    it('does not wait for a tap', async () => {
      const { f, bridge } = await typed();
      void bridge.resume('give back');
      await arrived(f);
      f.emit(working, held);
      await bridge.input({ t: 'mouse', action: 'down', x: 1, y: 1, button: 'left' });
      await bridge.input({ t: 'mouse', action: 'up', x: 1, y: 1, button: 'left' });
      f.sent.length = 0;
      void bridge.resume('give back');
      await vi.advanceTimersByTimeAsync(0);
      expect(f.sent).toEqual([{ t: 'resume' }]);
    });

    it('does not say it for ever when there is no pause, or one that does not end', async () => {
      const { f, bridge } = await typed();
      f.emit(working);
      void bridge.resume('give back');
      await vi.advanceTimersByTimeAsync(0);
      expect(bridge.getState().resuming).toBeNull();

      f.emit(held);
      void bridge.resume('give back');
      await vi.advanceTimersByTimeAsync(4900);
      expect(bridge.getState().resuming).toBe('give back');
      await vi.advanceTimersByTimeAsync(100);
      expect(bridge.getState().resuming).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
    });

    it('keeps the pause when the resume or the pause is refused', async () => {
      const { f, bridge } = await typed();
      f.transport.send = async () => Promise.reject(new Error('gone'));
      const refused = expect(bridge.resume('give back')).rejects.toThrow('gone');
      await arrived(f);
      await refused;
      expect(bridge.getState()).toMatchObject({ resuming: null, pausedByTakeover: true });
      f.emit(working);
      expect(bridge.getState().pausedByTakeover).toBe(false);
      await expect(bridge.takeOver()).rejects.toThrow('gone');
      expect(bridge.getState().pausedByTakeover).toBe(false);
    });
  });

  it('ends a pause that outlived its goal, in the main window only', async () => {
    const paused = { ...status('ready'), paused: true } as CuEvent;
    const working = { ...status('agent', 'share'), paused: true } as CuEvent;
    const done: CuEvent = { t: 'result', ok: false, confirmed: false, cancelled: true, text: 'x', seconds: 1, dollars: 0 };
    for (const [events, expected] of [
      [[paused], 1],
      [[working], 0],
      [[working, done, paused], 1],
      [[working, paused, done], 1],
    ] as const) {
      const f = fake();
      const bridge = createCuBridge(f.transport);
      await bridge.start();
      f.emit(...events);
      await vi.waitFor(() => expect(f.sent.filter((m) => m.t === 'resume').length).toBeGreaterThanOrEqual(expected));
      expect(f.sent.some((m) => m.t === 'resume')).toBe(expected > 0);
    }
    const f = fake();
    await createCuBridge(f.transport, { controlsPicture: false }).start();
    f.emit(paused);
    await Promise.resolve();
    expect(f.sent).toEqual([]);
  });

  it('sends input in the order it was made, one at a time, and says nothing about what fails', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    const done: (() => void)[] = [];
    const begun: string[] = [];
    f.transport.send = (m) => {
      begun.push((m as { text: string }).text);
      return new Promise((resolve, reject) => done.push(begun.length === 1 ? () => reject(new Error('refused')) : resolve));
    };
    const all = ['a', 'b', 'c'].map((text) => bridge.input({ t: 'text', text }));
    await Promise.resolve();
    expect(begun).toEqual(['a']);
    for (let i = 0; i < 3; i += 1) {
      done[i]!();
      await vi.waitFor(() => expect(begun).toHaveLength(Math.min(i + 2, 3)));
    }
    await expect(Promise.all(all)).resolves.toBeDefined();
    expect(begun).toEqual(['a', 'b', 'c']);
    expect(JSON.stringify(bridge.getState())).toBe(JSON.stringify(createCuState()));
  });

  it('reports states to subscribers until they leave, and listens only once', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    const seen: CuState[] = [];
    const off = bridge.subscribe((s) => seen.push(s));
    await bridge.start();
    await bridge.start();

    f.emit(status('ready'), closed('nothing'));
    expect(seen).toHaveLength(1);
    expect(bridge.getState()).toBe(seen[0]);
    off();
    f.emit(ask);
    expect(seen).toHaveLength(1);

    bridge.dispose();
    bridge.dispose();
    expect(f.unlisten).toHaveBeenCalledTimes(1);
  });

  it('sends each command, and never quit', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.sendGoal('share the note');
    await bridge.pause();
    await bridge.resume();
    await bridge.stop();
    await bridge.askApps();
    await bridge.approve('1', 'once');
    await bridge.approve('1', 'deny');
    await bridge.answer('2', { text: 'the first' });
    await bridge.answer('3', { outcome: 'cant_solve' });
    await bridge.approve('1', 'always', 5);
    await bridge.askPermits();
    await bridge.removePermit(3);
    for (const most of [undefined, 0, 201, 1.5, Number.NaN]) {
      await expect(bridge.approve('1', 'always', most as never)).rejects.toThrow('1 to 200');
    }
    await expect(bridge.approve('1', 'sometimes' as never)).rejects.toThrow('decision');

    expect(f.sent).toEqual([
      { t: 'goal', goal: 'share the note' },
      { t: 'pause' },
      { t: 'resume' },
      { t: 'stop_agent' },
      { t: 'apps' },
      { t: 'approve', id: '1', decision: 'once' },
      { t: 'approve', id: '1', decision: 'deny' },
      { t: 'needs_you_answer', id: '2', text: 'the first' },
      { t: 'needs_you_answer', id: '3', outcome: 'cant_solve' },
      { t: 'approve', id: '1', decision: 'always', most: 5 },
      { t: 'permits' },
      { t: 'permit_remove', id: 3 },
    ]);
  });

  it('passes on the live picture to whoever wants it, and nothing else', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    const picture: Plan6ToApp = { t: 'picture', n: 1, w: 2, h: 3, jpeg: 'x' };
    const seen: unknown[] = [];
    const off = bridge.onPicture((p) => seen.push(p));
    f.emit(status('ready'), picture, { t: 'fields', fields: [] });
    off();
    f.emit(picture);
    expect(seen).toEqual([picture]);
    await bridge.drawn(1);
    expect(f.sent).toEqual([{ t: 'drawn', n: 1 }]);
  });

  it('asks for the live picture again when the engine does not send it, as after a new start', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    f.emit(status('ready'));
    expect(f.sent).toEqual([]);
    await bridge.watch(true);
    f.emit({ ...status('ready'), watching: true }, { ...status('agent', 'x'), watching: true });
    expect(f.sent).toEqual([{ t: 'watch', on: true }]);
    f.emit(status('ready'));
    expect(f.sent).toEqual([{ t: 'watch', on: true }, { t: 'watch', on: true }]);
    await bridge.watch(false);
    f.emit(status('ready'));
    expect(f.sent.slice(2)).toEqual([{ t: 'watch', on: false }]);
  });

  const picture = (n: number, jpeg = `${n}`): Plan6ToApp => ({ t: 'picture', n, w: 2, h: 3, jpeg });
  const watched = (on: boolean): CuEvent => ({ ...status('ready'), watching: on });

  it('drops only a picture that came twice: a lower number is a new count', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    const seen: string[] = [];
    bridge.onPicture((p) => seen.push(p.jpeg));
    await bridge.watch(true);
    f.emit(watched(true), picture(5), picture(5, 'twice'), picture(1), picture(2));
    expect(seen).toEqual(['5', '1', '2']);

    // One from before is still on its way.
    await bridge.watch(false);
    await bridge.watch(true);
    f.emit(picture(3), watched(false), watched(true), picture(3, 'same number'));
    expect(seen.slice(3)).toEqual(['3', 'same number']);

    await bridge.watch(true);
    f.emit(picture(3, 'asked again'));
    // The engine ends and starts again.
    f.emit(status('offline'), status('ready'), watched(true), picture(3, 'new engine'));
    expect(seen.slice(5)).toEqual(['asked again', 'new engine']);
  });

  it('gets a new picture of a screen that stands still', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    f.emit(watched(false));
    await bridge.renewPicture();
    expect(f.sent).toEqual([]);
    const seen: string[] = [];
    bridge.onPicture((p) => seen.push(p.jpeg));
    await bridge.watch(true);
    f.emit(watched(true), picture(1, 'old'));
    f.sent.length = 0;
    await bridge.renewPicture();
    expect(f.sent).toEqual([{ t: 'watch', on: false }]);
    // The engine says when it has ended the old count. One from before can come until then.
    f.emit(picture(2, 'on its way'), watched(false));
    expect(f.sent).toEqual([{ t: 'watch', on: false }, { t: 'watch', on: true }]);
    f.emit(watched(true), picture(1, 'new'));
    expect(f.sent).toHaveLength(2);
    expect(seen).toEqual(['old', 'on its way', 'new']);
  });

  it('stops a live picture that nobody watches, as after the page was loaded again', async () => {
    const f = fake(async () => [watched(true)]);
    const send = vi.fn(async () => {
      throw new Error('computer use does not respond');
    });
    const bridge = createCuBridge({ ...f.transport, send });
    await bridge.start();
    await new Promise((done) => setTimeout(done));
    expect(send.mock.calls).toEqual([[{ t: 'watch', on: false }]]);
    f.emit(watched(false));
    expect(send).toHaveBeenCalledTimes(1);
  });

  it('says it again when the live picture goes on because the engine did not take the end of it', async () => {
    const f = fake();
    let full = true;
    const send = vi.fn(async (_cmd: AppToPlan6) => {
      if (full) throw new Error('computer use does not respond');
    });
    const bridge = createCuBridge({ ...f.transport, send });
    await bridge.start();
    await expect(bridge.watch(false)).rejects.toThrow('respond');
    f.emit(picture(1));
    await Promise.resolve();
    await Promise.resolve();
    expect(send).toHaveBeenCalledTimes(2);
    full = false;
    f.emit(picture(2));
    await Promise.resolve();
    // This one was on its way.
    f.emit(picture(3));
    expect(send.mock.calls.map(([cmd]) => cmd)).toEqual(Array(3).fill({ t: 'watch', on: false }));
  });

  it('leaves the live picture to the main window', async () => {
    const f = fake(async () => [watched(true)]);
    const bridge = createCuBridge(f.transport, { controlsPicture: false });
    await bridge.start();
    f.emit(watched(false), watched(true), picture(1));
    expect(f.sent).toEqual([]);
  });

  it('asks for the live picture when the engine runs at last', async () => {
    const f = fake();
    let running = false;
    const bridge = createCuBridge({
      ...f.transport,
      send: async (cmd) => {
        if (!running) throw new Error('computer use is not running');
        await f.transport.send(cmd);
      },
    });
    await bridge.start();
    await expect(bridge.watch(true)).rejects.toThrow('not running');
    f.emit(status('offline'));
    running = true;
    f.emit(status('ready'));
    expect(f.sent).toEqual([{ t: 'watch', on: true }]);
  });

  describe('while the device is offline', () => {
    const on = { t: 'watch', on: true };
    const offline: CuEvent = { ...status('offline'), watching: true };
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());

    async function watching(options?: Parameters<typeof createCuBridge>[1]) {
      const f = fake();
      const bridge = createCuBridge(f.transport, { looksAgain: true, ...options });
      await bridge.start();
      await bridge.watch(true);
      f.emit(watched(true));
      f.sent.length = 0;
      return { ...f, bridge };
    }

    it('asks for the picture every 3 seconds, because the engine looks for a lost device only then', async () => {
      const f = await watching();
      await vi.advanceTimersByTimeAsync(10_000);
      expect(f.sent).toEqual([]);
      f.emit(offline);
      await vi.advanceTimersByTimeAsync(2999);
      expect(f.sent).toEqual([]);
      await vi.advanceTimersByTimeAsync(1);
      expect(f.sent).toEqual([on]);
      // The engine says that it did not find it. That starts no second clock.
      f.emit(failure('device'), offline);
      await vi.advanceTimersByTimeAsync(3000);
      expect(f.sent).toEqual([on, on]);
      f.emit(watched(true));
      await vi.advanceTimersByTimeAsync(10_000);
      expect(f.sent).toEqual([on, on]);
    });

    it('stops when nobody looks any more, and starts when somebody does', async () => {
      const f = await watching();
      f.emit(offline);
      await f.bridge.watch(false);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(f.sent).toEqual([{ t: 'watch', on: false }]);
      f.sent.length = 0;
      await f.bridge.watch(true);
      await vi.advanceTimersByTimeAsync(3000);
      expect(f.sent).toEqual([on, on]);
      f.bridge.dispose();
      await vi.advanceTimersByTimeAsync(10_000);
      expect(f.sent).toEqual([on, on]);
    });

    it('goes on when the engine does not take it, and leaves it to the main window', async () => {
      const f = fake();
      const send = vi.fn(async () => {
        throw new Error('computer use is not running');
      });
      const bridge = createCuBridge({ ...f.transport, send }, { looksAgain: true });
      await bridge.start();
      f.emit(offline);
      await bridge.watch(true).catch(() => undefined);
      send.mockClear();
      await vi.advanceTimersByTimeAsync(6000);
      expect(send).toHaveBeenCalledTimes(2);

      const other = await watching({ controlsPicture: false });
      other.emit(offline);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(other.sent).toEqual([]);
    });
  });

  it('leaves a question open after an answer, until the engine closes it', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    f.emit(ask);
    await bridge.approve('1', 'once');
    expect(bridge.getState().question).toEqual(ask);
    f.emit(closed('1'));
    expect(bridge.getState().question).toBeNull();
  });

  it('clears the last goal when one is sent, and waits for its result', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    f.emit({ t: 'activity', at: 1, text: 'old' }, failure('models'), result);

    await bridge.sendGoal('next');
    expect(bridge.getState()).toMatchObject({ result: null, error: null, activity: [], goalSent: true });
    f.emit(status('ready'));
    expect(bridge.getState().goalSent).toBe(true);
    f.emit(result);
    expect(bridge.getState().goalSent).toBe(false);
  });

  it('keeps who started the goal under way when another one is not taken', async () => {
    const { transport, emit } = fake();
    const bridge = createCuBridge(transport);
    await bridge.start();
    const owner = { kind: 'device' as const, name: 'Posting agent' };
    emit({ ...status('agent', 'x'), owner });
    transport.send = async () => {
      throw new Error('Stop the current task first.');
    };
    await expect(bridge.sendGoal('mine')).rejects.toThrow('Stop');
    expect(bridge.getState()).toMatchObject({ startedBy: 'Posting agent', goalSent: false });
  });

  it('does not wait for a goal that could not be sent, and keeps why the engine is not running', async () => {
    const f = fake();
    const bridge = createCuBridge({
      ...f.transport,
      send: async () => {
        throw new Error('computer use is not running');
      },
    });
    await bridge.start();
    f.emit(settings);
    await expect(bridge.sendGoal('share')).rejects.toThrow('not running');
    expect(bridge.getState().goalSent).toBe(false);
    expect(bridge.getState().error?.error).toBe('settings');
  });

  it('still waits for the goal under way when a second one cannot be sent', async () => {
    let fail = false;
    const bridge = createCuBridge({
      ...fake().transport,
      send: async () => {
        if (fail) throw new Error('too many commands');
      },
    });
    await bridge.sendGoal('first');
    fail = true;
    await expect(bridge.sendGoal('second')).rejects.toThrow('too many');
    expect(bridge.getState().goalSent).toBe(true);
  });

  it('shows a window that opened late the status, the question and the error', async () => {
    const bridge = createCuBridge(fake(async () => [status('needs_you', 'share'), ask, failure('device')]).transport);
    await bridge.start();
    expect(bridge.getState()).toMatchObject({ status: { state: 'needs_you' }, question: ask, error: { error: 'device' } });
  });

  it('applies what arrived while the snapshot was read after the snapshot', async () => {
    let give: (events: CuEvent[]) => void = () => {};
    const f = fake(() => new Promise((resolve) => (give = resolve)));
    const bridge = createCuBridge(f.transport);
    const starting = bridge.start();
    await Promise.resolve();
    f.emit(closed('1'), status('ready'));
    give([status('needs_you', 'share'), ask]);
    await starting;
    expect(bridge.getState().question).toBeNull();
    expect(bridge.getState().status?.state).toBe('ready');
    // Afterwards events are applied as they come.
    f.emit(need);
    expect(bridge.getState().question).toEqual(need);
  });

  it('starts when the snapshot cannot be read', async () => {
    let fail: () => void = () => {};
    const f = fake(() => new Promise((_resolve, reject) => (fail = () => reject(new Error('not allowed')))));
    const bridge = createCuBridge(f.transport);
    const starting = bridge.start();
    await Promise.resolve();
    f.emit(status('ready'));
    fail();
    await starting;
    expect(bridge.getState().status?.state).toBe('ready');
  });

  it('drops a listener and a snapshot that come after dispose', async () => {
    const early = fake();
    const one = createCuBridge(early.transport);
    const first = one.start();
    one.dispose();
    await first;
    expect(early.unlisten).toHaveBeenCalledTimes(1);

    let give: (events: CuEvent[]) => void = () => {};
    const late = fake(() => new Promise((resolve) => (give = resolve)));
    const two = createCuBridge(late.transport);
    const second = two.start();
    await Promise.resolve();
    two.dispose();
    give([status('ready')]);
    await second;
    expect(two.getState().status).toBeNull();
  });
});

describe('Permissions', () => {
  const permit = { id: 1, from: 'abcdefgh', name: 'Posting agent', text: 'tap "Save" in Notes', most: 20, today: 3 };
  const error = (about: 'list' | 'show' | 'keep' | 'ended', detail = ''): CuEvent => ({ t: 'permits_error', about, detail });

  it('keeps the newest list, or why there is none', () => {
    expect(createCuState().permits).toBeNull();
    const listed = play([{ t: 'permits', permits: [permit] }]);
    expect(listed.permits).toEqual({ list: [permit] });
    expect(play([error('list', 'permits.json cannot be read')], listed).permits).toEqual({ missing: 'list', detail: 'permits.json cannot be read' });
    expect(play([error('ended'), { t: 'permits', permits: [] }], listed).permits).toEqual({ list: [] });
    expect(play([error('ended')], listed).permits).toEqual({ missing: 'ended', detail: '' });
    expect(play([error('show', 'too many')], listed).permits).toEqual({ missing: 'show', detail: 'too many' });
  });

  it('keeps that one could not be stored until the person has read it', async () => {
    const f = fake();
    const bridge = createCuBridge(f.transport);
    await bridge.start();
    f.emit({ t: 'permits', permits: [permit] });
    f.emit(error('keep', 'disk full'));
    f.emit(result);
    f.emit(status('agent', 'the next goal'));
    expect(bridge.getState().notKept).toBe('disk full');
    expect(bridge.getState().permits).toEqual({ list: [permit] });
    expect(bridge.getState().error).toBeNull();
    bridge.dismissNotKept();
    expect(bridge.getState().notKept).toBeNull();
  });

  it('come from Rust with the names of the agents', async () => {
    let raw: (event: { payload: unknown }) => void = () => undefined;
    const transport = createCuTransport({
      invoke: (async () => undefined) as never,
      listen: (async (_: string, handler: typeof raw) => {
        raw = handler;
        return () => undefined;
      }) as never,
    });
    const heard: CuDeviceEvent[] = [];
    await transport.listen((e) => heard.push(e));
    raw({ payload: { t: 'permits', device: 'here', permits: [permit] } });
    raw({ payload: { t: 'permits_error', device: 'here', about: 'ended', detail: '' } });
    raw({ payload: { t: 'consent_needed', device: 'here', name: 'Posting agent' } });
    raw({ payload: { t: 'consent_needed', device: 'here', name: 4 } });
    for (const bad of [{ about: 'x', detail: '' }, { about: 'list' }, { about: 'remove', detail: '' }, { about: 'forget', detail: '' }]) raw({ payload: { t: 'permits_error', device: 'here', ...bad } });
    expect(heard).toEqual([
      { device: 'here', event: { t: 'permits', permits: [permit] } },
      { device: 'here', event: { t: 'permits_error', about: 'ended', detail: '' } },
      { device: 'here', event: { t: 'consent_needed', name: 'Posting agent' } },
    ]);
  });
});
