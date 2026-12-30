import { readFileSync } from 'node:fs';
import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App, type WindowKind } from '../src/App';
import type { StoredAuthSession } from '../src/auth';
import { createSidecarBridge, type SidecarTransport } from '../src/bridge';
import { createCuHub, type CuDeviceEvent, type CuEvent, type CuHubTransport } from '../src/computer-use';
import { createCuDevicesApi, type CuDevice, type CuDevicesApi, type FoundPhone, type PhoneState } from '../src/cu-devices';
import type { CuWindows } from '../src/cu-question';
import { createCuSettingsApi, type CuSettings, type CuSettingsApi } from '../src/cu-settings';
import type { AppToPlan6, Plan6State, Plan6ToApp } from '../src/plan6';
import { createBrowserSettingsStore, DEFAULT_LOCAL_SETTINGS } from '../src/state';
import { WindowSeenContext, type WindowSeen } from '../src/window';
import { createFakeAuth } from './fake-auth';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

type Status = Extract<Plan6ToApp, { t: 'status' }>;
type Approval = Extract<Plan6ToApp, { t: 'approve_request' }>;
type Need = Extract<Plan6ToApp, { t: 'needs_you' }>;

const status = (state: Plan6State, more: Partial<Status> = {}): Status => ({
  t: 'status',
  protocol: 1,
  state,
  device: 'macos',
  goal: null,
  paused: false,
  watching: false,
  takeover: false,
  ...more,
});
const HTML = '<b>bold</b><img src=x onerror=alert(1)>';
const approval = (id: string, more: Partial<Approval> = {}): Approval => ({
  t: 'approve_request',
  id,
  text: `Allow it to tap "Send ${id}"?`,
  details: `in notes\n${HTML}`,
  seconds: 90,
  picture: '/9j/4AAQ',
  ...more,
});
const need = (id: string, kind: Need['kind']): Need => ({ t: 'needs_you', id, kind, text: `Help with ${id}?`, seconds: 600 });
const closed = (id: string, how: 'answered' | 'resolved' | 'cancelled' | 'timed_out' = 'answered'): Plan6ToApp => ({ t: 'closed', id, how });
const result = (more: Partial<Extract<Plan6ToApp, { t: 'result' }>> = {}): Plan6ToApp => ({
  t: 'result',
  ok: true,
  confirmed: true,
  cancelled: false,
  text: 'The note was shared.',
  seconds: 26,
  dollars: 0.0066,
  ...more,
});

/** The defaults of Rust. */
const OFF: CuSettings = {
  enabled: false,
  apps: [],
  max_steps: 60,
  max_dollars: 0.25,
  planner: {
    api: 'openai',
    url: 'https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/v1',
    model: '@cf/planner',
    key_env: 'CLOUDFLARE_API_TOKEN',
    price_in: 0.3,
    price_out: 1.2,
  },
  quick: { url: 'https://api.typesafe.ai', model: 'jev', key_env: 'TYPESAFE_API_KEY', price_in: 0.042 },
};

/** Settings as Rust keeps them, with a store of keys. */
function fakeSettings(first: Partial<CuSettings>) {
  const rust = { settings: { ...OFF, ...first }, keys: new Map<string, string>() };
  const api = {
    get: vi.fn(async () => structuredClone(rust.settings)),
    set: vi.fn(async (next: CuSettings) => void (rust.settings = structuredClone(next))),
    hasKey: vi.fn(async (name: string) => rust.keys.has(name)),
    setKey: vi.fn(async (name: string, value: string) => void rust.keys.set(name, value)),
    deleteRuns: vi.fn(async () => undefined),
    runsFolder: vi.fn(async (device?: string) => `/data/sh.unstuck.desktop/computer-use/${device ? `${device}/` : ''}runs`),
  } satisfies CuSettingsApi;
  return { rust, api };
}

const phone = (id: string, more: Partial<CuDevice> = {}): CuDevice => ({
  id,
  kind: 'phone',
  name: `Name of ${id}`,
  apps: ['Photos'],
  max_steps: 60,
  max_dollars: 0.25,
  enabled: true,
  ...more,
});

/** The devices as Rust keeps them. This computer is what `settings` says. */
function fakeDevices(settings: ReturnType<typeof fakeSettings>['rust'], phones: CuDevice[]) {
  const rust = { support: { computer: true, phones: true }, phones, consent: { here: true, phone: true }, adb: true, found: [] as FoundPhone[], inUse: false };
  const api = {
    list: vi.fn(async () => {
      const { apps, max_steps, max_dollars, enabled } = settings.settings;
      return structuredClone<CuDevice[]>([
        { id: 'here', kind: 'here', name: 'This computer', apps, max_steps, max_dollars, enabled },
        ...rust.phones,
      ]);
    }),
    support: vi.fn(async () => ({ ...rust.support })),
    findPhones: vi.fn(async () => structuredClone({ adb: rust.adb, phones: rust.found })),
    phoneAnswers: vi.fn(async (_id: string): Promise<PhoneState> => 'ready'),
    consent: vi.fn(async (kind: CuDevice['kind']) => rust.consent[kind]),
    giveConsent: vi.fn(async (kind: CuDevice['kind']) => void (rust.consent[kind] = true)),
    addPhone: vi.fn(async (_serial: string, name: string) => {
      const id = `phone-${rust.phones.length + 1}`;
      rust.phones = [...rust.phones, phone(id, { name, apps: [] })];
      return id;
    }),
    change: vi.fn(async (next: CuDevice) => void (rust.phones = rust.phones.map((p) => (p.id === next.id ? next : p)))),
    deleteRuns: vi.fn(async (_id: string) => undefined),
    remove: vi.fn(async (id: string) => {
      rust.phones = rust.phones.map((p) => (p.id === id ? { ...p, enabled: false } : p));
      if (rust.inUse) throw 'Not everything could be deleted: in use';
      rust.phones = rust.phones.filter((p) => p.id !== id);
    }),
    // These phones have no folders: see cu-storage.test.tsx.
    storage: createCuDevicesApi(vi.fn()).storage,
  } satisfies CuDevicesApi;
  return { rust, api };
}

let container: HTMLDivElement;
let root: Root | null = null;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
});

afterEach(() => {
  act(() => root?.unmount());
  root = null;
  container.remove();
  sessionStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function render(el: ReactElement): Promise<void> {
  root = createRoot(container);
  await act(async () => root!.render(el));
}

/** On the page rather than in the sidebar, which has a "Settings" too. */
const button = (label: string): HTMLButtonElement | undefined =>
  [...(container.querySelector('.hub-content') ?? container).querySelectorAll('button')].find((b) => b.textContent?.trim() === label);

async function click(label: string): Promise<void> {
  const el = button(label);
  expect(el, label).toBeDefined();
  await act(async () => el!.click());
}

async function type(selector: string, value: string): Promise<void> {
  const el = container.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector)!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value')!.set!.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

const silentSidecar: SidecarTransport = { send: async () => undefined, listen: async () => () => undefined };

/** A question as Rust keeps it for its window. */
const kept = (device: string, question: Plan6ToApp) => ({
  ...question,
  device,
  deviceName: device === 'here' ? 'This computer' : `Name of ${device}`,
  askedAt: Date.now(),
});

/** The app in one of its windows, with the engine and Rust's kept question played by the test. */
async function open(windowKind: WindowKind, opts: { prompt?: unknown; signedOut?: boolean; firstRun?: boolean; settings?: Partial<CuSettings>; phones?: CuDevice[]; support?: { computer: boolean; phones: boolean }; windowSeen?: WindowSeen; prepare?: (settings: ReturnType<typeof fakeSettings>) => void } = {}) {
  const sent: AppToPlan6[] = [];
  /** The device of each command in `sent`. */
  const sentTo: string[] = [];
  let handler: ((event: CuDeviceEvent) => void) | null = null;
  const transport = {
    send: vi.fn(async (device: string, cmd: AppToPlan6) => {
      sentTo.push(device);
      sent.push(cmd);
    }),
    listen: async (h: (event: CuDeviceEvent) => void) => {
      handler = h;
      return () => undefined;
    },
  } satisfies CuHubTransport;
  const hub = createCuHub(transport);
  await hub.start();
  const rust = { prompt: opts.prompt ?? null };
  const windows = {
    open: vi.fn(async () => undefined),
    close: vi.fn(async () => undefined),
    getPrompt: vi.fn(async (): Promise<unknown> => rust.prompt),
  } satisfies CuWindows;
  const settings = fakeSettings(opts.settings ?? { enabled: true, apps: ['Notes'] });
  opts.prepare?.(settings);
  const devices = fakeDevices(settings.rust, opts.phones ?? []);
  if (opts.support) devices.rust.support = opts.support;
  const openExternal = vi.fn(async () => undefined);
  const sendNotification = vi.fn(async (_title: string, _body: string) => undefined);
  const auth = createFakeAuth();
  if (!opts.signedOut) {
    auth.status.mockResolvedValue({ mode: 'self-hosted', relayUrl: 'https://relay.example' } as StoredAuthSession);
  }
  const store = createBrowserSettingsStore({ getItem: () => null, setItem: () => undefined } as unknown as Storage);
  store.load = () => ({ ...DEFAULT_LOCAL_SETTINGS, firstRunDone: !opts.firstRun });
  const save = vi.spyOn(store, 'save');
  const app = (
    <App
      bridge={createSidecarBridge(silentSidecar)}
      auth={auth}
      settingsStore={store}
      computerUse={hub}
      cuWindows={windows}
      cuSettings={settings.api}
      cuDevices={devices.api}
      openExternal={openExternal}
      sendNotification={sendNotification}
      windowKind={windowKind}
    />
  );
  await render(opts.windowSeen ? <WindowSeenContext.Provider value={opts.windowSeen}>{app}</WindowSeenContext.Provider> : app);
  const emitFrom = (device: string, ...events: CuEvent[]) =>
    act(async () => {
      for (const event of events) {
        if (event.t === 'approve_request' || event.t === 'needs_you') rust.prompt = kept(device, event);
        const shown = rust.prompt as { id?: string; device?: string } | null;
        if (event.t === 'closed' && shown?.id === event.id && shown.device === device) rust.prompt = null;
        handler?.({ device, event });
      }
    });
  return {
    sent,
    sentTo,
    transport,
    windows,
    rust,
    settings,
    devices,
    openExternal,
    sendNotification,
    save,
    hub,
    /** Like Rust: the kept question changes before the windows hear of it. */
    emit: (...events: CuEvent[]) => emitFrom('here', ...events),
    emitFrom,
  };
}

const goalBox = () => container.querySelector<HTMLTextAreaElement>('[aria-label="Goal"]')!;
/** The box can't be written in. */
const isLocked = () => goalBox().disabled || goalBox().readOnly;
const goTo = (tab: string) =>
  act(async () => [...container.querySelectorAll<HTMLButtonElement>('.nav-btn')].find((b) => b.textContent === tab)!.click());

async function openScreen(opts: Parameters<typeof open>[1] = {}) {
  const app = await open('main', opts);
  await goTo('Devices');
  return app;
}

/** That of the chosen device. */
const title = () => container.querySelector('.device-pane h2')!.textContent;

describe('This computer on the Devices page', () => {
  it('sends a goal only when the engine is ready and there is one', async () => {
    const app = await openScreen();
    expect(container.textContent).toContain('This computer');
    expect(container.textContent).toContain('Computer use is not running.');
    await type('[aria-label="Goal"]', 'share the note');
    expect(button('Start')!.disabled).toBe(true);
    await app.emit(status('offline'));
    expect(button('Start')!.disabled).toBe(true);
    await app.emit(status('ready'));
    await type('[aria-label="Goal"]', '   ');
    expect(button('Start')!.disabled).toBe(true);
    // Enter in the box goes through the form, which a disabled button does not stop everywhere.
    const press = (init: KeyboardEventInit) =>
      act(async () => void goalBox().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true, ...init })));
    await press({});
    expect(app.sent).toEqual([]);
    expect(button('Stop')).toBeUndefined();

    await type('[aria-label="Goal"]', ' share the note ');
    await press({ shiftKey: true });
    await press({ isComposing: true });
    expect(app.sent).toEqual([]);
    await press({});
    expect(app.sent).toEqual([{ t: 'goal', goal: 'share the note' }]);
    expect(goalBox().value).toBe('');
    expect(goalBox().placeholder).toBe('Starting…');
    // Under way from the moment it is sent, before any status says so.
    expect(isLocked()).toBe(true);
    expect(button('Stop')).toBeDefined();
  });

  it('shows Stop and Pause during a goal, and Resume while paused', async () => {
    const app = await openScreen();
    await app.emit(status('agent', { goal: 'share the note' }));
    expect(isLocked()).toBe(true);
    expect(goalBox().value).toBe('share the note');
    await click('Pause');
    await app.emit(status('agent', { goal: 'share the note', paused: true }));
    expect(button('Pause')).toBeUndefined();
    await click('Resume');
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'pause' }, { t: 'resume' }, { t: 'stop_agent' }]);
    await app.emit(result(), status('ready'));
    expect(button('Stop')).toBeUndefined();
    expect(isLocked()).toBe(false);
  });

  it('says why something could not be sent and keeps the goal in the box', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await type('[aria-label="Goal"]', 'share');
    await click('Start');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('computer use is not running');
    expect(goalBox().value).toBe('share');
    await click('Start');
    expect(container.querySelector('[role="alert"]')).toBeNull();
    app.transport.send.mockRejectedValueOnce(new Error('gone'));
    vi.spyOn(performance, 'now').mockReturnValue(performance.now() + 800);
    await click('Stop');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('gone');
  });

  it('takes no second click on "Start" for a click on "Stop"', async () => {
    vi.useFakeTimers();
    const app = await openScreen();
    await app.emit(status('ready'));
    await type('[aria-label="Goal"]', 'share');
    button('Start')!.focus();
    await click('Start');
    expect(document.activeElement).toBe(goalBox());
    await click('Stop');
    await wait(790);
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'goal', goal: 'share' }]);
    await wait(10);
    await click('Stop');
    expect(app.sent.at(-1)).toEqual({ t: 'stop_agent' });
  });

  it('stops also when the clock was set back after the start', async () => {
    vi.useFakeTimers();
    const app = await openScreen();
    await app.emit(status('ready'));
    await type('[aria-label="Goal"]', 'share');
    await click('Start');
    vi.setSystemTime(Date.now() - 3_600_000);
    await wait(800);
    await click('Stop');
    expect(app.sent.at(-1)).toEqual({ t: 'stop_agent' });
  });

  it('lists activity with its time, newest last, as text', async () => {
    const app = await openScreen();
    const at = Date.UTC(2026, 0, 2, 3, 4, 5);
    await app.emit({ t: 'activity', at, text: 'Planned 4 steps' }, { t: 'activity', at: at + 1000, text: HTML });
    const lines = [...container.querySelectorAll('.timeline-item')].map((li) => li.textContent);
    const time = new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    expect(lines).toEqual([`${time}Planned 4 steps`, `${time}${HTML}`]);
    expect(container.querySelector('.timeline b, .timeline img')).toBeNull();
  });

  it('tells the four ends of a goal apart, with time and cost', async () => {
    const app = await openScreen();
    const shown = () => container.querySelector('[data-testid="cu-result"]')!.textContent;
    await app.emit(result());
    expect(shown()).toContain('Done');
    expect(shown()).toContain('The note was shared.');
    expect(shown()).toContain('26 seconds · $0.0066');
    await app.emit(result({ confirmed: false, seconds: 1, dollars: 0 }));
    expect(shown()).toContain('The agent thinks it is done but could not see the result.');
    expect(shown()).toContain('1 second · $0.00');
    await app.emit(result({ ok: false, confirmed: false, cancelled: true, text: 'cancelled by owner' }));
    expect(shown()).toContain('Stopped.');
    expect(shown()).not.toContain('Done');
    await app.emit(result({ ok: false, confirmed: false, text: 'you did not allow it' }));
    expect(shown()).toContain('Not done');
    expect(shown()).toContain('you did not allow it');
  });

  it('names only the permission that is missing on macOS', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)');
    const app = await openScreen();
    const alert = async (why?: unknown) => {
      await app.emit({ t: 'error', error: 'device', detail: 'the device reported an error', why } as CuEvent);
      return container.querySelector('[role="alert"]')!.textContent;
    };
    const one = await alert(['screen_recording']);
    expect(one).toContain('› Screen Recording');
    expect(one).not.toContain('› Accessibility');
    expect(one).not.toContain('the device reported an error');
    expect(await alert(['accessibility'])).not.toContain('› Screen Recording');
    const both = await alert(['accessibility', 'screen_recording']);
    expect(both).toContain('› Accessibility');
    expect(both).toContain('› Screen Recording');
    // A permission is only blamed when it is known to be off.
    for (const why of [undefined, [], ['later'], 'accessibility'])
      expect(await alert(why)).toBe("The agent can't see or control this computer.the device reported an error");
  });

  it('says in the guide where the log is', () => {
    const guide = readFileSync('../../docs/computer-use.md', 'utf8');
    for (const words of ["The agent can't see or control this computer", 'sh.unstuck.desktop/computer-use/runs', String.raw`%APPDATA%\sh.unstuck.desktop\computer-use\runs`, 'look for `real_error`'])
      expect(guide).toContain(words);
  });

  it.each([
    ['macOS, with both permissions on', 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'],
    ['Windows', 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'],
  ])('says where the log is when Unstuck does not know the reason: %s', async (_, userAgent) => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(userAgent);
    const app = await openScreen();
    await app.emit({ t: 'error', error: 'device', detail: 'the device reported an error', log: '/data <b>/runs' } as CuEvent);
    const alert = container.querySelector('[role="alert"]')!;
    expect(alert.textContent).toBe(
      "The agent can't see or control this computer. The reason is in the log: open the newest file that has a number as its name, and look for real_error. It is in this folder:/data <b>/runs",
    );
    await app.emit({ t: 'error', error: 'device', detail: 'the device did not answer in time', log: 7 } as unknown as CuEvent);
    expect(container.querySelector('[role="alert"]')!.textContent).not.toContain('The reason is in the log');
  });

  describe('when what has to stay hidden cannot be read or stored', () => {
    it('says the file and what to do, on this computer', async () => {
      const app = await openScreen();
      await app.emit(hiddenError({ hidden, why: ['wayland'], log: '/x/runs' }));
      expectHidden(alertText());
      // The engine named no file: nobody knows that one is broken, so nothing is to be deleted.
      await app.emit(hiddenError({ detail: HIDDEN, hidden: { folder: '/data/state' } }));
      expect(alertText()).toContain("Quit Unstuck and open it again. If that doesn't help, install the newest version of Unstuck again.");
      expect(alertText()).not.toMatch(/delete|damaged/i);
      expect(alertText()).toContain('It is about a file in this folder:/data/state');
      expect(alertText()).toContain('You must be able to read and change this folder and the files in it, and there must be free disk space. Quit Unstuck');
      for (const wrong of [undefined, 7, {}, { folder: 7 }]) {
        await app.emit(hiddenError({ hidden: wrong }));
        expect(alertText()).toContain('What has to stay hidden on this device');
      }
    });

    it('says the same when a goal ended with it, once', async () => {
      const app = await openScreen();
      const over = result({ ok: false, confirmed: false, text: `lost the connection: ${HIDDEN_FILE}` });
      const shown = () => container.querySelector('[data-testid="cu-result"]')!.textContent;
      await app.emit({ ...over, hidden } as unknown as CuEvent);
      expect(shown()).toContain(`lost the connection: ${HIDDEN_FILE}`);
      expectHidden(alertText());
      await app.emit(hiddenError({ hidden }));
      expect(container.querySelectorAll('[role="alert"]')).toHaveLength(1);
      // Over when the device can be used again, and not back when it is lost for another reason.
      await app.emit({ ...status('ready') } as CuEvent);
      expect(alertText()).toBeNull();
      expect(shown()).toContain(`lost the connection: ${HIDDEN_FILE}`);
      await app.emit({ ...status('offline') } as CuEvent);
      expect(alertText()).toBeNull();
    });

    it('is in the guide', () => {
      const guide = readFileSync('../../docs/computer-use.md', 'utf8').replaceAll(/[*`]/g, '');
      for (const words of [
        'What you did not allow stays hidden',
        'That also holds after a restart or an update of Unstuck, and after you removed the phone and added it again',
        '30 days after it was last seen',
        'nobody can work out from it what you copied',
        'not the text and no fingerprint of it',
        'whether it has a digit',
        'what the system notes about that copy, such as its time',
        'how many letters the box held before',
        'can guess such names and words',
        'it knows the text and hides only that',
        'If something else was copied since',
        'can hide too much',
        'until it is empty',
        'so something harmless can be among them',
        'Unstuck asks you about what it hides that way',
        'May the agent see these texts?',
        'Show them to the agent',
        'Keep them hidden',
        'Look for what you copied first',
        'A yes is only for the texts in the list',
        'what you copied stays hidden if it is not among them',
        'up to three times in one goal',
        'more than 10,000 letters',
        'A yes counts only in your own goals',
        'until computer use starts again',
        'It stays hidden, also after a yes',
        'You can click Stop the whole time',
        'the whole page is grey for the agent',
        'for a message from anyone',
        'No question can free it',
        'If you are not sure, keep them hidden',
        'The goal waits for your answer, 2 minutes at most',
        'On Windows and Mac Unstuck cannot tell that',
        'you are asked more often there',
        'Before the agent taps a button or row whose text is hidden, Unstuck asks you each time',
        'It also asks before a tap on any other button there when a hidden text has a word such as send, pay or delete',
        'If there is a picture in the question, it is grey there',
        'Something on this screen needs you',
        'where a text is hidden from the agent',
        'Then it goes on, and they stay hidden',
        'A goal of an agent never asks',
        'whether you said that it should stay hidden',
        'A part of Unstuck is of another version',
        'Nothing is lost, so delete nothing',
        'on the same page or in the same chat',
        'can come up again when another page of the app shows it inside a longer text',
        'fewer than 8 letters and digits',
        'Only your account on this computer can open it',
        'Leave it out of your backups all the same',
        'computer-use-state',
        '%LOCALAPPDATA%\\sh.unstuck.desktop',
        'What has to stay hidden on this device cannot be read or stored',
        'first remove from your apps what you copied and did not allow',
        'delete all files in that folder',
        'A file that is named can be in order',
        'First free some disk space, make sure that you can read and change the file and its folder, and start Unstuck again',
        'Only if that does not help',
        'the page says so and how many',
        'Check the screen of the phone',
        'The rest of a text is only lost when you click Give back now',
        "when the 10 minutes of a takeover without a task, or of the agent's question, are over",
      ])
        expect(guide).toContain(words);
      for (const old of ['agents that you connected see them too', 'your answer, 10 minutes at most', 'so the same question can come again', 'Unstuck asks you once about', 'maybe also what you copied', 'can still come up later', 'only if what you copied is not among them', 'texts of exactly the same length, for at most 30 days', 'no longer knows what the text says, only where it is', 'as it was before', 'keep a hash']) expect(guide).not.toContain(old);
    });

    it('goes by the words of the engine', () => {
      expect(readFileSync('../../docs/computer-use.md', 'utf8')).not.toContain('work out parts of what you copied');
      expect(readFileSync('../../computer-use/core/src/marks.rs', 'utf8')).toContain(`const BROKEN: &str = "${HIDDEN}"`);
      expect(readFileSync('../../computer-use/core/src/told.rs', 'utf8')).toContain(`const LIST: &str = "${HIDDEN_FILE}"`);
    });
  });

  it('says that Unstuck needs an update when its parts do not fit together, and nothing of deleting', async () => {
    expect(readFileSync('../../computer-use/core/src/told.rs', 'utf8')).toContain(`"${OTHER_VERSION}"`);
    const app = await openScreen();
    const says = `A part of Unstuck is of another version, so the agent can't use this computer. ${UPDATE}`;
    for (const more of [{}, { log: '/x/runs' }, { why: ['wayland'] }]) {
      await app.emit({ t: 'error', error: 'device', detail: OTHER_VERSION, ...more } as CuEvent);
      expect(alertText()).toBe(says);
    }
    await app.emit({ ...status('ready') } as CuEvent);
    expect(alertText()).toBeNull();
    // When a goal ends with it, the engine says it again after the result (`gone` in computer-use/core/src/host.rs).
    await app.emit(result({ ok: false, confirmed: false, text: `lost the connection: ${OTHER_VERSION}` }));
    await app.emit({ t: 'error', error: 'device', detail: OTHER_VERSION });
    expect(alertText()).toBe(says);
  });

  it('offers a new start only where that can help', async () => {
    const app = await openScreen();
    await app.emit(status('offline'));
    expect(container.textContent).toContain('It can take a moment to start.');
    const starts = () => [...container.querySelectorAll('button')].some((b) => b.textContent === 'Start it again');
    await app.emit({ t: 'error', error: 'device', detail: HIDDEN_FILE });
    expect(container.textContent).not.toContain('It can take a moment to start.');
    expect(starts()).toBe(true);
    await app.emit({ t: 'error', error: 'device', detail: OTHER_VERSION });
    expect(container.textContent).not.toContain('It can take a moment to start.');
    expect(starts()).toBe(false);
  });

  it('says on Linux that the agent needs X11', async () => {
    const app = await openScreen();
    const alert = async (why: string) => {
      await app.emit({ t: 'error', error: 'device', detail: 'the device reported an error', why: [why] } as CuEvent);
      return container.querySelector('[role="alert"]')!.textContent;
    };
    expect(await alert('wayland')).toBe(
      "The agent can't see or control this computer. This desktop runs on Wayland, and the agent needs X11. Sign out, choose a session with X11 or Xorg on the sign-in screen, and sign in again.",
    );
    expect(await alert('no_x11')).toBe("The agent can't see or control this computer. Unstuck finds no X11 screen. Start Unstuck in a desktop session with X11.");
  });

  it('shows only the reason for a device error elsewhere', async () => {
    const app = await openScreen();
    await app.emit({ t: 'error', error: 'device', detail: 'no screen' });
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('no screen');
    expect(container.textContent).not.toContain('System Settings');
  });

  it.each([
    ['models', 'Add a model key.'],
    ['settings', 'Correct its settings.'],
    ['failed', 'Something went wrong'],
  ] as const)('shows a %s error with its detail', async (error, words) => {
    const app = await openScreen();
    await app.emit({ t: 'error', error, detail: `${HTML} is wrong` });
    const alert = container.querySelector('[role="alert"]')!;
    expect(alert.textContent).toContain(words);
    expect(alert.textContent).toContain(`${HTML} is wrong`);
    expect(alert.querySelector('img')).toBeNull();
  });

  it('opens the window of each question once, and again from the line on the screen', async () => {
    const app = await openScreen();
    await app.emit(approval('a'), status('needs_you', { goal: 'x' }));
    expect(app.windows.open.mock.calls).toEqual([['cu-approve']]);
    expect(container.textContent).toContain('Allow it to tap "Send a"?');
    await click('Show question');
    // That of this computer, also when another one was first.
    expect(app.windows.open.mock.calls).toEqual([['cu-approve'], ['cu-approve', 'here']]);

    await app.emit(closed('a'));
    expect(button('Show question')).toBeUndefined();
    await app.emit(need('b', 'takeover'));
    expect(app.windows.open).toHaveBeenLastCalledWith('cu-needs-you');
    await click('Show question');
    expect(app.windows.open).toHaveBeenCalledTimes(4);
    // The question windows close themselves: only they know whether another question came.
    expect(app.windows.close).not.toHaveBeenCalled();
  });

  it('calls the engine "the agent" on the page of the device too', async () => {
    const app = await openScreen();
    await app.emit({ ...approval('a'), text: 'Allow plan6 to tap "Allow plan6 to tap"?' });
    expect(container.textContent).toContain('The agent asks you: Allow the agent to tap "Allow plan6 to tap"?');
  });

  it('opens the window for a question of a phone too, and again for the one that waited behind it', async () => {
    const app = await openScreen();
    await app.emitFrom('phone-1', approval('a'));
    await app.emit(approval('a'));
    expect(app.windows.open.mock.calls).toEqual([['cu-approve'], ['cu-approve']]);
    // The page shows one device.
    expect(container.textContent!.match(/The agent asks you/g)).toHaveLength(1);
    await app.emit(closed('a'), status('agent', { goal: 'share' }), need('n', 'takeover'));
    expect(app.windows.open).toHaveBeenCalledWith('cu-needs-you');
    await app.emit(closed('n'), approval('b'));
    app.windows.open.mockClear();
    // The person may have closed the window meanwhile.
    await app.emitFrom('phone-1', closed('a'));
    expect(app.windows.open.mock.calls).toEqual([['cu-approve']]);
    expect(button('Show question')).toBeDefined();
    await app.emit(closed('b'));
    expect(app.windows.open).toHaveBeenCalledTimes(1);
  });

  it('shows the live picture only when asked to, and while the page is open', async () => {
    const app = await openScreen();
    const on = { t: 'watch', on: true };
    const off = { t: 'watch', on: false };
    await app.emit(status('ready'));
    expect(box('Show live picture')!.checked).toBe(false);
    expect(container.querySelector('.live-picture')).toBeNull();
    expect(app.sent).toEqual([]);

    await tick('Show live picture');
    expect(app.sent).toEqual([on]);
    expect(container.querySelector('.live-picture')!.textContent).toContain('View only');
    await app.emit(status('ready', { watching: true }), { t: 'picture', n: 1, w: 1280, h: 800, jpeg: '/9j/4AAQ' });
    expect(container.querySelector('.live-picture img')!.getAttribute('alt')).toBe('This computer');

    // The engine ends and starts again.
    await app.emit(status('offline'));
    expect(container.querySelector('.live-picture')!.textContent).toContain('Not connected');
    app.sent.length = 0;
    await app.emit(status('ready'));
    expect(app.sent).toEqual([on]);
    expect(container.querySelector('.live-picture')!.textContent).not.toContain('Not connected');

    // The choice stays when the person comes back.
    app.sent.length = 0;
    await goTo('Settings');
    expect(app.sent).toEqual([off]);
    await goTo('Devices');
    expect(app.sent).toEqual([off, on]);
    await tick('Show live picture');
    expect(app.sent).toEqual([off, on, off]);
    await goTo('Settings');
    await goTo('Devices');
    expect(box('Show live picture')!.checked).toBe(false);
    expect(app.sent).toHaveLength(3);
  });

  it('can be used, and stopped, without an account', async () => {
    const app = await openScreen({ signedOut: true });
    await app.emit(status('agent', { goal: 'share' }));
    expect(container.querySelector('.topbar-title')!.textContent).toContain('Devices');
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'stop_agent' }]);
  });
});

const OWN_NAMES = ['*', 'Unstuck', 'unstuck desktop', 'unstuck-desktop', '(no app ticked yet)'];
const apps = (...names: string[]): Plan6ToApp => ({
  t: 'apps',
  apps: names.map((name) => ({ name, allowed: false, commands: name === 'Terminal' })),
});
const box = (label: string) =>
  [...container.querySelectorAll('label')].find((l) => l.textContent?.trim().startsWith(label))?.querySelector('input');
const tick = (label: string) => act(async () => box(label)!.click());
const alertText = () => container.querySelector('[role="alert"]')?.textContent ?? null;
const HIDDEN = 'what has to stay hidden on this device cannot be read or stored, so the agent does not look at it';
/** With the file, for which the engine never says the folder. */
const HIDDEN_FILE = `${HIDDEN}: the file all.marks is damaged, missing or cannot be written`;
const MARKS_FILE = '/data <b>/computer-use-state/all.marks';
const hidden = { folder: '/data <b>/computer-use-state', file: MARKS_FILE };
const hiddenError = (more: object) => ({ t: 'error', error: 'device', detail: HIDDEN_FILE, ...more }) as CuEvent;
const expectHidden = (text: string | null | undefined) => {
  expect(text).toContain('What has to stay hidden on this device cannot be read or stored, so the agent does not look at it: the file all.marks is damaged, missing or cannot be written. It is about this file:');
  expect(text).toContain(MARKS_FILE);
  expect(text).toContain('You must be able to read and change this file and its folder, and there must be free disk space.');
  expect(text).toContain("If that doesn't help, a file there is damaged or missing. First remove from your apps what you copied and did not allow. Then delete all files in its folder and start again");
  for (const other of ["can't see or control", 'X11', 'real_error', "can't be reached", 'not connected', 'cable']) expect(text).not.toContain(other);
};
/** What the engine says of a driver that does not fit it. */
const OTHER_VERSION = 'the driver on the device is of another version than plan6';
const UPDATE = "Quit Unstuck and open it again. If that doesn't help, install the newest version of Unstuck again.";
const NO_PROGRAM = 'Computer use is not part of this build yet.';
const PRIVACY =
  'Text and pictures of your screen, and copied text when a goal needs it, are sent to the model services shown in Settings: Cloudflare and TypeSafe by default.';

const PHONE_PRIVACY =
  "Text and pictures of the phone's screen, and sound it plays when the agent listens, are sent to the model services shown in Settings: Cloudflare and TypeSafe by default. When a goal needs it, so are notifications of the apps you ticked, the names of quick settings, copied text and the words of voice messages.";

/** The settings screen, with the engine running. */
async function openSettings(opts: Parameters<typeof open>[1] = {}) {
  const app = await openScreen(opts);
  await app.emit(status('ready'));
  await click('Settings');
  return app;
}

describe('A new text about what is sent', () => {
  const agreeBefore = (app: Awaited<ReturnType<typeof open>>, kind: CuDevice['kind']) => {
    app.devices.rust.consent[kind] = false;
  };

  it.each([
    ['here', PRIVACY],
    ['phone', PHONE_PRIVACY],
  ] as const)('is agreed to once before the next goal: %s', async (kind, text) => {
    const id = kind === 'here' ? 'here' : 'phone-1';
    const app = await open('main', { phones: [phone('phone-1', { name: 'Brand A' })] });
    agreeBefore(app, kind);
    await goTo('Devices');
    if (kind === 'phone') await choose('Brand A');
    await app.emitFrom(id, status('ready'));
    expect(container.textContent).toContain(text);
    await type('[aria-label="Goal"]', 'share the note');
    expect(button('Start')!.disabled).toBe(true);
    app.devices.api.giveConsent.mockRejectedValueOnce('disk full');
    await tick('I agree');
    expect(alertText()).toContain('disk full');
    expect(button('Start')!.disabled).toBe(true);
    await tick('I agree');
    expect(app.devices.api.giveConsent.mock.calls).toEqual([[kind], [kind]]);
    expect(box('I agree')).toBeUndefined();
    expect(container.textContent).not.toContain(text);
    expect(alertText()).toBeNull();
    expect(goalBox().value).toBe('share the note');
    await click('Start');
    expect(app.sent.at(-1)).toEqual({ t: 'goal', goal: 'share the note' });
    // Nothing else of the settings was written.
    expect(app.settings.api.set).not.toHaveBeenCalled();
    expect(app.devices.api.change).not.toHaveBeenCalled();
  });

  it('is not shown to who agreed to it, and not twice to who switches this computer on', async () => {
    const app = await openScreen({ settings: { enabled: false, apps: ['Notes'] } });
    expect(container.textContent!.split(PRIVACY)).toHaveLength(2);
    expect(box('I agree')).toBeUndefined();
    await tick('Switch on computer use');
    await app.emit(status('ready'));
    expect(container.textContent).not.toContain(PRIVACY);
    expect(box('I agree')).toBeUndefined();
  });

  it('leaves it to Rust to refuse a goal when it cannot be found out', async () => {
    const app = await open('main');
    app.devices.api.consent.mockRejectedValueOnce('no file');
    await goTo('Devices');
    await app.emit(status('ready'));
    await type('[aria-label="Goal"]', 'share');
    expect(button('Start')!.disabled).toBe(false);
    expect(alertText()).toContain('no file');
    // It was that: now it can be found out, and the person can agree.
    app.devices.rust.consent.here = false;
    app.transport.send.mockRejectedValueOnce('Read what is sent to the model services and agree to it first.');
    await click('Start');
    expect(alertText()).toContain('agree to it first');
    await tick('I agree');
    expect(alertText()).toBeNull();
    expect(goalBox().value).toBe('share');
    expect(button('Start')!.disabled).toBe(false);
  });

  it('is asked for once when a goal of an agent was refused for it', async () => {
    const app = await open('main', { phones: [phone('phone-1', { name: 'Brand A' })] });
    const needed: CuEvent = { t: 'consent_needed', name: 'Posting <b>agent</b>' };
    const notice = () => container.querySelector('[aria-label="Computer use needs your yes"]');
    agreeBefore(app, 'here');
    await app.emit(status('ready'));
    expect(notice()).toBeNull();
    await app.emit(needed, needed);
    expect(notice()!.textContent).toContain('A goal of Posting <b>agent</b> did not start.');
    expect(notice()!.textContent).toContain('more is sent to the model services than you agreed to');
    expect(app.sendNotification.mock.calls).toEqual([
      ['A goal did not start', 'Computer use needs your yes first. Open Unstuck to read what is sent.'],
    ]);
    // Straight to the page of this computer, whatever was open there.
    await goTo('Devices');
    await choose('This computer');
    await click('Settings');
    await choose('Brand A');
    await app.emitFrom('phone-1', status('agent', { goal: 'x' }));
    await act(async () => notice()!.querySelector('button')!.click());
    expect(container.textContent).toContain(PRIVACY);
    expect(notice()).toBeNull();
    // Another try says nothing new until the person agreed.
    await goTo('Overview');
    await app.emit(needed);
    expect(notice()).toBeNull();
    await goTo('Devices');
    await choose('This computer');
    await tick('I agree');
    await goTo('Overview');
    // A later text can need it again.
    await app.emit(needed);
    expect(notice()).not.toBeNull();
    expect(app.sendNotification).toHaveBeenCalledTimes(2);
  });

  it('is read at once, also from the settings of this computer or the setup guide', async () => {
    const app = await open('main');
    const needed: CuEvent = { t: 'consent_needed', name: 'Posting agent' };
    const read = () => act(async () => container.querySelector<HTMLElement>('[aria-label="Computer use needs your yes"] button')!.click());
    agreeBefore(app, 'here');
    await goTo('Devices');
    await app.emit(status('ready'));
    await click('Settings');
    expect(container.textContent).not.toContain(PRIVACY);
    await app.emit(needed);
    await read();
    expect(container.textContent).toContain(PRIVACY);
    expect(box('I agree')).toBeTruthy();

    act(() => root!.unmount());
    const other = await open('main');
    agreeBefore(other, 'here');
    await goTo('Overview');
    await click('Setup guide');
    expect(container.querySelector('.device-pane')).toBeNull();
    await other.emit(status('ready'), needed);
    await read();
    expect(container.textContent).toContain(PRIVACY);
    expect(box('I agree')).toBeTruthy();
  });

  it('ends the setup guide only when that was open', async () => {
    const app = await open('main', { firstRun: true, signedOut: true });
    const read = () => act(async () => container.querySelector<HTMLElement>('[aria-label="Computer use needs your yes"] button')!.click());
    const needed: CuEvent = { t: 'consent_needed', name: 'Posting agent' };
    await app.emit(status('ready'), needed);
    await read();
    expect(container.querySelector('.device-pane')).not.toBeNull();
    expect(app.save).not.toHaveBeenCalled();

    act(() => root!.unmount());
    const signedIn = await open('main', { firstRun: true });
    await signedIn.emit(status('ready'), needed);
    await read();
    expect(container.querySelector('.device-pane')).not.toBeNull();
    expect(signedIn.save).toHaveBeenCalledWith(expect.objectContaining({ firstRunDone: true }));
  });

  it('is no longer asked for when the person agreed or switched it off in the meantime', async () => {
    for (const settings of [undefined, { enabled: false, apps: ['Notes'] }]) {
      const app = await open('main', { settings });
      await app.emit({ t: 'consent_needed', name: null });
      expect(container.textContent).toContain('A goal of another device did not start.');
      await goTo('Devices');
      expect(container.textContent).not.toContain('did not start');
      act(() => root!.unmount());
      root = null;
    }
  });

  it('shows on an open page as soon as a goal was refused for it', async () => {
    const app = await open('main');
    app.devices.api.consent.mockRejectedValueOnce('no file');
    await goTo('Devices');
    await app.emit(status('ready'));
    app.devices.rust.consent.here = false;
    expect(box('I agree')).toBeUndefined();
    await app.emit({ t: 'consent_needed', name: 'Posting agent' });
    expect(box('I agree')).toBeDefined();
  });
});

describe('A goal from another device', () => {
  const LONG = 'A'.repeat(64);
  const from = (name: string) => ({ owner: { kind: 'device' as const, name } });
  const here = { owner: { kind: 'desktop' as const } };
  const label = () => container.querySelector('.started-by');

  it('shows who started the goal', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    expect(label()).toBeNull();
    await app.emit({ ...status('agent', { goal: 'Write a note' }), ...from('Posting agent') });
    expect(label()!.textContent).toBe('Started by Posting agent');
    // Also while it asks something, and beside how it ended.
    await app.emit(approval('a'), { ...status('needs_you', { goal: 'Write a note' }), ...from('Posting agent') });
    expect(label()!.textContent).toBe('Started by Posting agent');
    await app.emit(closed('a'), result(), status('ready'));
    expect(container.querySelectorAll('.started-by')).toHaveLength(1);
    expect(container.querySelector('.device-result .started-by')!.textContent).toBe('Started by Posting agent');
  });

  it("does not mark the person's own goal, also after one of an agent", async () => {
    const app = await openScreen();
    await app.emit(status('ready'), { ...status('agent', { goal: 'x' }), ...from('Posting agent') }, result(), status('ready'));
    expect(label()).not.toBeNull();
    await type('[aria-label="Goal"]', 'share the note');
    expect(container.querySelector('form')!.textContent).not.toContain('Posting agent');
    await click('Start');
    expect(label()).toBeNull();
    await app.emit({ ...status('agent', { goal: 'share the note' }), ...here });
    expect(label()).toBeNull();
    await app.emit(result(), status('ready'));
    expect(label()).toBeNull();
  });

  it('shows a goal that is about to start, and can stop it', async () => {
    const app = await openScreen();
    await app.emit(status('ready'), { ...status('ready', { goal: 'Write a note' }), ...from('Posting agent') });
    expect(container.querySelector('.device-pane .badge')!.textContent).toBe('Working');
    expect(goalBox().value).toBe('Write a note');
    expect(isLocked()).toBe(true);
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'stop_agent' }]);
    await app.emit(status('ready'));
    expect(label()).toBeNull();
    expect(isLocked()).toBe(false);
  });

  it("Stop works on an agent's goal", async () => {
    const app = await openScreen();
    await app.emit({ ...status('agent', { goal: 'Write a note' }), ...from('Posting agent') });
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'stop_agent' }]);
    await app.emit(result({ ok: false, cancelled: true }), status('ready'));
    expect(container.querySelector('.device-result')!.textContent).toContain('Stopped.');
    expect(label()!.textContent).toBe('Started by Posting agent');
  });

  it('a result keeps its own name when the next goal has begun already', async () => {
    const app = await openScreen();
    await app.emit({ ...status('agent', { goal: 'x' }), ...from('Posting agent') });
    await app.emit({ ...status('ready', { goal: 'Write a note' }), ...from('Research agent') }, { ...result(), ...from('Posting agent') });
    expect(container.querySelector('.device-result .started-by')!.textContent).toBe('Started by Posting agent');
    expect(label()!.textContent).toBe('Started by Research agent');
    await app.emit({ ...result(), ...here });
    expect(container.querySelector('.device-result .started-by')).toBeNull();
  });

  it('the approval window says "the agent" for the name that the engine gives itself', async () => {
    for (const [text, shown] of [
      ['Allow plan6 to tap "Send"?', 'Allow the agent to tap "Send"?'],
      ['Allow plan6 to type "Allow plan6 to go"?', 'Allow the agent to type "Allow plan6 to go"?'],
      ['May I? Allow plan6 to tap "Send"?', 'May I? Allow plan6 to tap "Send"?'],
      ['Allow plan60 to tap?', 'Allow plan60 to tap?'],
    ]) {
      await open('cu-approve', { prompt: kept('here', { ...approval('a'), text } as Plan6ToApp) });
      expect(container.querySelector('h1')!.textContent).toBe(shown);
      act(() => root!.unmount());
    }
  });

  it('begins with an empty page: what is left of the goal before is not of this one', async () => {
    const app = await openScreen();
    const line = (text: string): Plan6ToApp => ({ t: 'activity', at: 1, text });
    await app.emit(status('agent', { goal: 'x' }), line('Goal: x'), { t: 'error', error: 'failed', detail: 'old' }, result(), status('ready'));
    await app.emit({ ...status('ready', { goal: 'Write a note' }), ...from('Posting agent') }, { ...status('agent', { goal: 'Write a note' }), ...from('Posting agent') });
    expect(container.querySelector('.device-result')).toBeNull();
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector('[aria-label="Activity"]')!.textContent).not.toContain('Goal: x');
    await app.emit(line('Goal: Write a note'), { ...status('agent', { goal: 'Write a note', paused: true }), ...from('Posting agent') });
    expect(container.querySelector('[aria-label="Activity"]')!.textContent).toContain('Goal: Write a note');
  });

  it.each(['cu-approve', 'cu-needs-you'] as const)('the %s window names who asked, from Rust and as text', async (windowKind) => {
    const question = windowKind === 'cu-approve' ? approval('a') : need('a', 'question');
    const app = await open(windowKind, { prompt: { ...kept('here', question), ...from(HTML) } });
    expect(label()!.textContent).toBe(`Started by ${HTML}`);
    expect(container.querySelector('b')).toBeNull();
    // Not from the event.
    await app.emit({ ...question, ...from('Somebody else') });
    expect(container.textContent).not.toContain('Somebody else');

    for (const other of [here, {}, { owner: { kind: 'device' } }]) {
      act(() => root!.unmount());
      await open(windowKind, { prompt: { ...kept('here', question), ...other } });
      expect(label()).toBeNull();
      expect(container.textContent).toContain('This computer');
    }
  });

  it('has the whole name of a device whose name does not fit', async () => {
    const app = await openScreen();
    await app.emit({ ...status('agent', { goal: 'x' }), ...from(LONG) });
    expect(label()!.getAttribute('title')).toBe(LONG);
  });
});

describe('Computer use before it is switched on', () => {
  it('says what it does and what is sent, and changes and sends nothing by itself', async () => {
    const app = await openScreen({ settings: {} });
    expect(container.textContent).toContain('works in the apps on this computer');
    expect(container.textContent).toContain(PRIVACY);
    expect(container.textContent).not.toContain('come without the program');
    expect(box('Switch on computer use')!.checked).toBe(false);
    expect(goalBox()).toBeNull();
    expect(app.sent).toEqual([]);
    expect(app.settings.api.set).not.toHaveBeenCalled();
    expect(app.settings.api.setKey).not.toHaveBeenCalled();
  });

  it('switches on, then shows the settings, where an app has to be ticked', async () => {
    const app = await openScreen({ settings: {} });
    await tick('Switch on computer use');
    expect(app.settings.api.set.mock.calls).toEqual([[{ ...OFF, enabled: true }]]);
    expect(title()).toBe('Settings of This computer');
    expect(app.sent).toEqual([]);
    await app.emit(status('ready'));
    expect(app.sent).toEqual([{ t: 'apps' }]);
  });

  it('goes to the goal when an app was ticked before', async () => {
    await openScreen({ settings: { apps: ['Notes'] } });
    await tick('Switch on computer use');
    expect(goalBox()).not.toBeNull();
    expect(document.activeElement).toBe(button('Settings'));
  });

  it('shows the message of a build without the program as it is, and stays off', async () => {
    const app = await openScreen({ settings: {} });
    app.settings.api.set.mockRejectedValueOnce(NO_PROGRAM);
    await tick('Switch on computer use');
    expect(alertText()).toBe(NO_PROGRAM);
    expect(box('Switch on computer use')!.checked).toBe(false);
    expect(box('Switch on computer use')!.disabled).toBe(false);
  });

  it('says why the settings could not be read, and still lets a goal be stopped', async () => {
    const app = await openScreen({ prepare: ({ api }) => api.get.mockRejectedValue(new Error('no folder')) });
    expect(alertText()).toBe('no folder');
    await app.emit(status('agent', { goal: 'x' }));
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'stop_agent' }]);
  });
});

describe('Computer use goal box', () => {
  it('stays disabled until an app is ticked, and says so', async () => {
    const app = await openScreen({ settings: { enabled: true } });
    await app.emit(status('ready'));
    expect(isLocked()).toBe(true);
    expect(container.textContent).toContain('Tick an app in Settings first.');
    await click('Settings');
    await app.emit(apps('Notes'));
    await tick('Notes');
    await click('Back');
    expect(document.activeElement).toBe(button('Settings'));
    expect(isLocked()).toBe(false);
    expect(container.textContent).not.toContain('Tick an app');
  });

  it('offers three ready-made goals while it is empty, and leaves starting to the person', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    expect(container.querySelectorAll('[aria-label="Ready-made goals"] button')).toHaveLength(3);
    await app.emit(status('offline'));
    expect(container.querySelector('[aria-label="Ready-made goals"]')).toBeNull();
    await app.emit(status('ready'));
    const ready = () => [...container.querySelectorAll<HTMLButtonElement>('[aria-label="Ready-made goals"] button')];
    expect(ready()).toHaveLength(3);
    const words = ready()[0]!.textContent!;
    await click(words);
    expect(goalBox().value).toBe(words);
    expect(ready()).toHaveLength(0);
    expect(app.sent).toEqual([]);
    await click('Start');
    expect(app.sent).toEqual([{ t: 'goal', goal: words }]);
    expect(ready()).toHaveLength(0);
  });

  it('starts again on request, and says why that fails', async () => {
    const app = await openScreen();
    app.settings.api.set.mockRejectedValueOnce(NO_PROGRAM);
    await click('Start it again');
    expect(app.settings.api.set.mock.calls[0]![0]).toMatchObject({ enabled: true, apps: ['Notes'] });
    expect(alertText()).toBe(NO_PROGRAM);
    await app.emit(status('offline'));
    await click('Start it again');
    expect(app.settings.api.set).toHaveBeenCalledTimes(2);
    expect(alertText()).toBeNull();
    await app.emit(status('ready'));
    expect(button('Start it again')).toBeUndefined();
  });

  it('waits for the list of apps, because the engine does one thing at a time', async () => {
    const app = await openSettings();
    await click('Back');
    await type('[aria-label="Goal"]', 'share');
    expect(button('Start')!.disabled).toBe(true);
    await app.emit(apps('Notes'));
    expect(button('Start')!.disabled).toBe(false);
  });

  it.each(['models', 'settings'] as const)('leads from a %s error to the settings', async (error) => {
    const app = await openScreen();
    await app.emit({ t: 'error', error, detail: 'wrong' });
    await act(async () => container.querySelector<HTMLButtonElement>('[role="alert"] button')!.click());
    expect(title()).toBe('Settings of This computer');
    expect(container.querySelector('[role="alert"] button')).toBeNull();
  });
});

describe('Computer use settings', () => {
  it('switches off', async () => {
    const app = await openSettings();
    await tick('Switch on computer use');
    expect(app.settings.rust.settings).toMatchObject({ enabled: false, apps: ['Notes'] });
    expect(container.textContent).toContain(PRIVACY);
    expect(document.activeElement).toBe(box('Switch on computer use'));
  });

  it('shows an error of switching off and what is stored after it', async () => {
    const app = await openSettings();
    app.settings.api.set.mockImplementationOnce(async () => {
      app.settings.rust.settings.enabled = false;
      throw 'The planner needs an interface and a price for its answers.';
    });
    await tick('Switch on computer use');
    expect(alertText()).toContain('The planner needs an interface');
    expect(box('Switch on computer use')!.checked).toBe(false);
    expect(container.textContent).toContain(PRIVACY);
  });

  const keyField = (name: string) => container.querySelector<HTMLFormElement>(`form[aria-label="${name}"]`)!;
  const saveKey = (name: string) => act(async () => keyField(name).querySelector('button')!.click());

  it('says whether each key is saved, and sends a new one once without keeping it', async () => {
    const app = await openSettings({ prepare: ({ rust }) => void rust.keys.set('TYPESAFE_API_KEY', 'old-secret') });
    expect(keyField('CLOUDFLARE_API_TOKEN').textContent).toContain('Not set');
    expect(keyField('TYPESAFE_API_KEY').textContent).toContain('Saved');
    const input = keyField('CLOUDFLARE_API_TOKEN').querySelector('input')!;
    expect(input.type).toBe('password');
    await type('form[aria-label="CLOUDFLARE_API_TOKEN"] input', ' sk-secret ');
    await saveKey('CLOUDFLARE_API_TOKEN');
    expect(app.settings.api.setKey.mock.calls).toEqual([['CLOUDFLARE_API_TOKEN', 'sk-secret']]);
    expect(keyField('CLOUDFLARE_API_TOKEN').querySelector('input')!.value).toBe('');
    expect(keyField('CLOUDFLARE_API_TOKEN').textContent).toContain('Saved');
    expect(container.innerHTML).not.toContain('secret');
  });

  it.each(['', 'é', 'x'.repeat(513)])('does not send a key that Rust would refuse: %s', async (value) => {
    const app = await openSettings();
    await type('form[aria-label="TYPESAFE_API_KEY"] input', value);
    await saveKey('TYPESAFE_API_KEY');
    expect(keyField('TYPESAFE_API_KEY').textContent).toContain('1 to 512');
    expect(app.settings.api.setKey).not.toHaveBeenCalled();
  });

  it('shows why a key was not saved, and clears it all the same', async () => {
    const app = await openSettings();
    app.settings.api.setKey.mockRejectedValueOnce('Stop the current task first.');
    await type('form[aria-label="TYPESAFE_API_KEY"] input', 'sk-secret');
    await saveKey('TYPESAFE_API_KEY');
    expect(alertText()).toBe('Stop the current task first.');
    expect(keyField('TYPESAFE_API_KEY').textContent).toContain('Not set');
    expect(keyField('TYPESAFE_API_KEY').querySelector('input')!.value).toBe('');
  });

  it('does not claim to know about a key that could not be looked up', async () => {
    await openSettings({ prepare: ({ api }) => api.hasKey.mockRejectedValue('no') });
    expect(keyField('TYPESAFE_API_KEY').textContent).toContain('Could not check');
  });

  it('asks once for a key that both models use', async () => {
    await openSettings({ settings: { enabled: true, quick: { ...OFF.quick, key_env: 'CLOUDFLARE_API_TOKEN' } } });
    expect(container.querySelectorAll('input[type="password"]')).toHaveLength(1);
  });

  it('puts the Cloudflare account ID into the address of the model, and lets it be corrected', async () => {
    const app = await openSettings();
    expect(container.textContent).toContain('does not work without it');
    const input = 'input[aria-label="Cloudflare account ID"]';
    for (const wrong of ['', 'A'.repeat(32), 'a'.repeat(31)]) {
      await type(input, wrong);
      await click('Save account ID');
      expect(container.textContent).toContain('32 characters');
    }
    expect(app.settings.api.set).not.toHaveBeenCalled();
    for (const id of ['0123456789abcdef'.repeat(2), 'f'.repeat(32)]) {
      await type(input, ` ${id} `);
      await click('Save account ID');
      expect(app.settings.rust.settings.planner).toEqual({
        ...OFF.planner,
        url: `https://api.cloudflare.com/client/v4/accounts/${id}/ai/v1`,
      });
      expect(container.querySelector<HTMLInputElement>(input)!.value).toBe(id);
      expect(container.textContent).not.toContain('32 characters');
    }
  });

  it('asks for the account ID of the quick model too', async () => {
    const app = await openSettings({ settings: { enabled: true, planner: { ...OFF.planner, url: 'https://models.example' }, quick: { ...OFF.quick, url: OFF.planner.url } } });
    await type('input[aria-label="Cloudflare account ID"]', 'f'.repeat(32));
    await click('Save account ID');
    expect(app.settings.rust.settings.quick.url).toContain(`/accounts/${'f'.repeat(32)}/`);
    expect(app.settings.rust.settings.planner.url).toBe('https://models.example');
  });

  it('asks for no account ID when no address needs one', async () => {
    await openSettings({ settings: { enabled: true, planner: { ...OFF.planner, url: 'https://models.example/v1' } } });
    expect(container.querySelector('input[aria-label="Cloudflare account ID"]')).toBeNull();
  });

  it('lists the apps of the engine without this app, and saves each tick', async () => {
    const app = await openSettings({ settings: { enabled: true } });
    expect(container.textContent).toContain('Looking for apps…');
    await app.emit(apps('Terminal', ...OWN_NAMES, 'Notes', 'Notes'));
    const names = () => [...container.querySelectorAll('[aria-label="Apps"] label')].map((l) => l.textContent);
    expect(names()).toEqual(['Notes', 'TerminalCan run commands: every step will ask you.']);
    await tick('Terminal');
    expect(app.settings.rust.settings.apps).toEqual(['Terminal']);
    await tick('Notes');
    expect(app.settings.rust.settings.apps).toEqual(['Terminal', 'Notes']);
    await tick('Terminal');
    expect(app.settings.api.set).toHaveBeenLastCalledWith({ ...OFF, enabled: true, apps: ['Notes'] });
    expect(box('Notes')!.checked).toBe(true);
    expect(box('Terminal')!.checked).toBe(false);
  });

  it('keeps a ticked app in the list that the engine does not name', async () => {
    const app = await openSettings({ settings: { enabled: true, apps: ['Gone'] } });
    await app.emit(apps('Notes'));
    await tick('Gone');
    expect(app.settings.rust.settings.apps).toEqual([]);
  });

  it('asks for the apps again after each start of the engine, one question at a time', async () => {
    const app = await openScreen({ settings: { enabled: true } });
    await click('Settings');
    expect(container.textContent).toContain('once the device is ready');
    expect(app.sent).toEqual([]);
    await app.emit(status('ready'));
    await click('Back');
    await click('Settings');
    expect(app.sent).toEqual([{ t: 'apps' }]);
    await app.emit(apps());
    expect(container.textContent).toContain('No apps to show.');
    await app.emit(status('offline'));
    await app.emit(status('ready'));
    expect(app.sent).toEqual([{ t: 'apps' }, { t: 'apps' }]);
  });

  it('says why the apps could not be asked for', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await click('Settings');
    expect(alertText()).toBe('computer use is not running');
    expect(container.textContent).not.toContain('Looking for apps…');
  });

  it('shows the limits and saves them', async () => {
    const app = await openSettings();
    const steps = () => container.querySelector<HTMLInputElement>('input[aria-label="Most steps for each goal"]')!;
    const dollars = () => container.querySelector<HTMLInputElement>('input[aria-label="Most dollars for each goal"]')!;
    expect([steps().value, dollars().value]).toEqual(['60', '0.25']);
    for (const wrong of ['0', '1.5', '', '-1', '4294967296']) {
      await type('input[aria-label="Most steps for each goal"]', wrong);
      await click('Save limits');
      expect(container.textContent).toContain('whole number from 1');
    }
    await type('input[aria-label="Most steps for each goal"]', '20');
    for (const wrong of ['0', '', '-1', 'x', '1e999']) {
      await type('input[aria-label="Most dollars for each goal"]', wrong);
      await click('Save limits');
      expect(container.textContent).toContain('more than 0');
    }
    expect(app.settings.api.set).not.toHaveBeenCalled();
    await type('input[aria-label="Most dollars for each goal"]', '1.5');
    await click('Save limits');
    expect(app.settings.rust.settings).toMatchObject({ max_steps: 20, max_dollars: 1.5 });
    expect(container.textContent).not.toContain('more than 0');
  });

  it('shows what is stored after a refused change', async () => {
    const app = await openSettings();
    app.settings.api.set.mockRejectedValueOnce('The settings could not be saved: disk full');
    await type('input[aria-label="Most steps for each goal"]', '20');
    await click('Save limits');
    expect(alertText()).toBe('The settings could not be saved: disk full');
    expect(container.querySelector<HTMLInputElement>('input[aria-label="Most steps for each goal"]')!.value).toBe('60');
    await click('Back');
    expect(alertText()).toBeNull();
  });

  it('shows the folder of the logs and deletes them after a confirmation', async () => {
    const app = await openSettings();
    expect(container.textContent).toContain('Where logs are kept');
    expect(container.textContent).toContain('/data/sh.unstuck.desktop/computer-use/runs');
    expect(container.textContent).toContain('What you always allowed stays until you remove it');
    const dialog = () => container.querySelector('[role="dialog"]')!.textContent!;
    const stays = 'What you always allowed stays, and so does the list of its uses, with the texts that were saved or sent that way. To delete that too, remove everything under Allowed without asking first, then delete again.';
    await click('Delete logs and pictures');
    expect(dialog()).toContain(stays);
    await click('Cancel');
    // Nothing is said about it when there is certainly nothing.
    await app.emit({ t: 'permits', permits: [{ id: 1, from: null, name: null, text: 'tap "Save" in Notes', most: 20, today: 0 }] });
    await click('Delete logs and pictures');
    expect(dialog()).toContain(stays);
    await app.emit({ t: 'permits_error', about: 'list', detail: 'x' });
    expect(dialog()).toContain(stays);
    await app.emit({ t: 'permits', permits: [] });
    expect(dialog()).toContain("You can't get them back.");
    expect(dialog()).not.toContain('always allowed');
    await click('Cancel');
    expect(container.querySelector('[role="dialog"]')).toBeNull();
    expect(app.settings.api.deleteRuns).not.toHaveBeenCalled();
    await click('Delete logs and pictures');
    await click('Delete');
    expect(app.settings.api.deleteRuns).toHaveBeenCalledTimes(1);
    expect(container.querySelector('[role="dialog"]')).toBeNull();
    expect(container.textContent).toContain('Logs and pictures were deleted.');

    app.settings.api.deleteRuns.mockRejectedValueOnce('Not everything could be deleted: in use');
    await click('Delete logs and pictures');
    await click('Delete');
    expect(alertText()).toBe('Not everything could be deleted: in use');
    expect(container.textContent).not.toContain('Logs and pictures were deleted.');
  });

  it('can still delete the logs when their folder could not be named', async () => {
    await openSettings({ prepare: ({ api }) => api.runsFolder.mockRejectedValue('no') });
    expect(container.textContent).toContain('The folder could not be read.');
    expect(button('Delete logs and pictures')!.disabled).toBe(false);
  });

  it('disables everything during a goal', async () => {
    const app = await openSettings();
    await app.emit(apps('Notes'), status('agent', { goal: 'x' }));
    expect(container.textContent).toContain('Stop the current task first.');
    const controls = [...container.querySelectorAll<HTMLInputElement | HTMLButtonElement>('.device-settings input, .device-settings button')];
    expect(controls.filter((c) => !c.disabled).map((c) => c.textContent)).toEqual(['Back']);
  });

  it('disables everything while a change is under way', async () => {
    const app = await openSettings();
    let finish: () => void = () => undefined;
    app.settings.api.set.mockReturnValueOnce(new Promise<undefined>((r) => (finish = () => r(undefined))));
    await click('Save limits');
    expect(button('Save limits')!.disabled).toBe(true);
    expect(box('Switch on computer use')!.disabled).toBe(true);
    await act(async () => finish());
    expect(button('Save limits')!.disabled).toBe(false);
  });
});

describe('createCuSettingsApi', () => {
  it('calls the commands with the names Rust gives their arguments', async () => {
    const invoke = vi.fn(async (cmd: string) => (cmd === 'cu_get_settings' ? OFF : cmd === 'cu_has_model_key'));
    const api = createCuSettingsApi(invoke as never, async () => '/runs');
    expect(await api.get()).toEqual(OFF);
    await api.set(OFF);
    expect(await api.hasKey('A_KEY')).toBe(true);
    await api.setKey('A_KEY', 'v');
    await api.deleteRuns();
    expect(await api.runsFolder()).toBe('/runs');
    expect(invoke.mock.calls).toEqual([
      ['cu_get_settings'],
      ['cu_set_settings', { next: OFF }],
      ['cu_has_model_key', { name: 'A_KEY' }],
      ['cu_set_model_key', { name: 'A_KEY', value: 'v' }],
      ['cu_delete_runs'],
    ]);
  });
});

const cards = () => [...container.querySelectorAll<HTMLButtonElement>('.device-card')];
const cardOf = (name: string) => cards().find((c) => c.querySelector('strong')!.textContent === name)!;
/** Name, line below it and state of each device. */
const listed = () => cards().map((c) => ['strong', 'small', '.badge'].map((part) => c.querySelector(part)!.textContent));
const choose = (name: string) => act(async () => cardOf(name).click());
const phoneStatus = (state: Plan6State, more: Partial<Status> = {}) => status(state, { device: 'android', ...more });
const picture = (n: number, more: { w?: number; h?: number; jpeg?: string } = {}): Plan6ToApp => ({ t: 'picture', n, w: 720, h: 1280, jpeg: '/9j/4AAQ', ...more });
const screenImage = () => container.querySelector<HTMLImageElement>('.live-picture img');
const loaded = () => act(async () => void screenImage()!.dispatchEvent(new Event('load')));
const liveBadge = () => container.querySelector('.live-badge')?.textContent ?? null;
const watched = (app: Awaited<ReturnType<typeof open>>) =>
  app.sent.flatMap((cmd, i) => (cmd.t === 'watch' ? [`${app.sentTo[i]} ${cmd.on ? 'on' : 'off'}`] : []));

const A = phone('phone-a', { name: 'Brand A', apps: ['Photos', 'Notes'] });
const B = phone('phone-b', { name: 'Brand B', apps: [] });

describe('Devices page', () => {
  it('has a card for each device with its kind, apps and state', async () => {
    const app = await openScreen({ phones: [A, B, phone('phone-c', { name: 'C', enabled: false })] });
    expect(listed()).toEqual([
      ['This computer', 'Computer · 1 app allowed', 'Not connected'],
      ['Brand A', 'Phone · 2 apps allowed', 'Not connected'],
      ['Brand B', 'Phone · no apps allowed', 'Not connected'],
      ['C', 'Phone · 1 app allowed', 'Off'],
    ]);
    await app.emit(status('ready'));
    const state = (name: string) => cardOf(name).querySelector('.badge')!.textContent;
    expect(listed()[0]).toEqual(['This computer', 'macOS · 1 app allowed', 'Ready']);
    await app.emitFrom('phone-a', phoneStatus('agent', { goal: 'x' }));
    expect(state('Brand A')).toBe('Working');
    await app.emitFrom('phone-a', phoneStatus('agent', { goal: 'x', paused: true }));
    expect(state('Brand A')).toBe('Paused');
    // The question comes before the status that goes with it.
    await app.emitFrom('phone-a', approval('q'));
    expect(state('Brand A')).toBe('Needs you');
    await app.emitFrom('phone-a', closed('q'), result(), phoneStatus('offline'));
    expect(state('Brand A')).toBe('Not connected');
    expect(state('Brand B')).toBe('Not connected');
    expect(state('This computer')).toBe('Ready');
  });

  it('has no page for computer use any more', async () => {
    await openScreen();
    expect([...container.querySelectorAll('.nav-btn')].map((b) => b.textContent)).not.toContain('Computer use');
    expect(container.querySelectorAll('h1')).toHaveLength(1);
  });

  it.each([
    ['needs the person', 'Brand B', approval('q')],
    ['works', 'Brand B', phoneStatus('agent', { goal: 'x' })],
    ['is paused', 'Brand B', phoneStatus('agent', { goal: 'x', paused: true })],
    ['is first, and not on one with an old pause', 'This computer', phoneStatus('ready', { paused: true })],
  ] as const)('opens on the device that %s', async (_what, name, event) => {
    const app = await open('main', { phones: [A, B] });
    await app.emitFrom('phone-a', phoneStatus('ready'));
    await app.emitFrom('phone-b', event as CuEvent);
    await goTo('Devices');
    expect(title()).toBe(name);
    expect(cardOf(name).getAttribute('aria-current')).toBe('true');
    expect(cards().filter((c) => c.hasAttribute('aria-current'))).toHaveLength(1);
  });

  it('opens on the one that needs the person rather than one that works, else on the last chosen, else on the first', async () => {
    const app = await openScreen({ phones: [A, B] });
    expect(title()).toBe('This computer');
    await choose('Brand B');
    await goTo('Settings');
    await goTo('Devices');
    expect(title()).toBe('Brand B');
    await goTo('Settings');
    await app.emit(status('agent', { goal: 'x' }));
    await app.emitFrom('phone-a', approval('q'));
    await goTo('Devices');
    expect(title()).toBe('Brand A');
    // It stays there: nothing that happens elsewhere takes the page away from the person.
    await app.emitFrom('phone-a', closed('q'));
    expect(title()).toBe('Brand A');
  });

  it('keeps two phones that work at the same time apart', async () => {
    const app = await openScreen({ phones: [A, B] });
    await app.emitFrom('phone-a', phoneStatus('agent', { goal: 'goal of A' }), { t: 'activity', at: 1, text: 'line of A' }, approval('q', { text: 'question of A' }));
    await app.emitFrom('phone-b', phoneStatus('agent', { goal: 'goal of B' }), { t: 'activity', at: 1, text: 'line of B' }, approval('q', { text: 'question of B' }));
    const pane = () => container.querySelector('.device-pane')!.textContent;
    for (const [name, own, other] of [['Brand A', 'A', 'B'], ['Brand B', 'B', 'A'], ['Brand A', 'A', 'B']] as const) {
      await choose(name);
      expect(goalBox().value).toBe(`goal of ${own}`);
      expect(pane()).toContain(`line of ${own}`);
      expect(pane()).toContain(`question of ${own}`);
      expect(pane()).not.toContain(`of ${other}`);
    }
    await app.emitFrom('phone-b', picture(1));
    expect(screenImage()).toBeNull();
    await app.emitFrom('phone-a', picture(1));
    expect(screenImage()!.alt).toBe('Brand A');

    app.sent.length = app.sentTo.length = 0;
    await click('Show question');
    expect(app.windows.open).toHaveBeenLastCalledWith('cu-approve', 'phone-a');
    await click('Pause');
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'pause' }, { t: 'stop_agent' }]);
    expect(app.sentTo).toEqual(['phone-a', 'phone-a']);
    // The question of B is not closed by that of A, although they have the same id.
    await app.emitFrom('phone-a', closed('q'), result({ text: 'result of A' }), phoneStatus('ready'));
    expect(button('Show question')).toBeUndefined();
    await choose('Brand B');
    expect(pane()).toContain('question of B');
    expect(pane()).not.toContain('result of A');
  });

  it('shows the picture of the chosen phone only, at once', async () => {
    const app = await openScreen({ phones: [A, B] });
    await app.emitFrom('phone-a', phoneStatus('ready'));
    expect(watched(app)).toEqual([]);
    await choose('Brand A');
    expect(watched(app)).toEqual(['phone-a on']);
    expect(box('Show live picture')).toBeUndefined();
    await choose('Brand B');
    expect(watched(app)).toEqual(['phone-a on', 'phone-a off', 'phone-b on']);
    await click('Settings');
    expect(watched(app).at(-1)).toBe('phone-b off');
    await click('Back');
    await goTo('Settings');
    expect(watched(app).slice(-2)).toEqual(['phone-b on', 'phone-b off']);
  });

  it('puts the picture in a frame of its own shape, upright or sideways', async () => {
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    await app.emitFrom('phone-a', phoneStatus('ready', { watching: true }), picture(1));
    const frame = () => container.querySelector<HTMLElement>('.phone-frame')!;
    expect([frame().style.getPropertyValue('--w'), frame().style.getPropertyValue('--h')]).toEqual(['720', '1280']);
    expect(frame().className).not.toContain('wide');
    expect(liveBadge()).toBeNull();
    await loaded();
    expect(liveBadge()).toBe('Live');
    // Nothing covers the screen of the phone: people click there.
    expect(frame().textContent).toBe('');
    await app.emitFrom('phone-a', picture(2, { w: 1280, h: 720 }));
    expect([frame().style.getPropertyValue('--w'), frame().style.getPropertyValue('--h')]).toEqual(['1280', '720']);
    expect(frame().className).toContain('live-picture-wide');
  });

  it('does not show the last picture of an unplugged phone as live, and comes back by itself', async () => {
    vi.useFakeTimers();
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    await app.emitFrom('phone-a', phoneStatus('ready', { watching: true }), picture(1));
    await loaded();
    await app.emitFrom('phone-a', phoneStatus('offline', { watching: true }));
    const frame = () => container.querySelector('.live-picture')!;
    expect(frame().className).toContain('live-picture-old');
    expect(frame().textContent).toBe('Not connected');
    expect(liveBadge()).toBeNull();
    expect(container.querySelector('.device-pane')!.textContent).toContain('It comes back by itself.');
    expect(button('Start it again')).toBeUndefined();
    expect(button('Start')!.disabled).toBe(true);
    app.sent.length = app.sentTo.length = 0;
    await wait(3000);
    expect(watched(app)).toEqual(['phone-a on']);
    await app.emitFrom('phone-a', phoneStatus('ready', { watching: true }), picture(1));
    await loaded();
    expect(frame().className).not.toContain('live-picture-old');
    expect(frame().textContent).toBe('');
    expect(liveBadge()).toBe('Live');
  });

  it('stops the picture while the window is hidden', async () => {
    let seen = true;
    const listeners = new Set<() => void>();
    const windowSeen = { get: () => seen, subscribe: (cb: () => void) => (listeners.add(cb), () => void listeners.delete(cb)) };
    const app = await openScreen({ phones: [A], windowSeen });
    await choose('Brand A');
    const show = (value: boolean) => act(async () => ((seen = value), listeners.forEach((cb) => cb())));
    await show(false);
    expect(watched(app)).toEqual(['phone-a on', 'phone-a off']);
    await show(true);
    expect(watched(app)).toEqual(['phone-a on', 'phone-a off', 'phone-a on']);
  });

  it('gives a goal to the chosen phone', async () => {
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    await app.emitFrom('phone-a', phoneStatus('ready'));
    await type('[aria-label="Goal"]', 'share');
    await click('Start');
    expect(app.sent.at(-1)).toEqual({ t: 'goal', goal: 'share' });
    expect(app.sentTo.at(-1)).toBe('phone-a');
    expect(cardOf('Brand A').textContent).toContain('Working');
  });

  it('says when a phone has not started, and starts it again', async () => {
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    expect(container.querySelector('.device-pane')!.textContent).toContain('This phone is not running.');
    await click('Start it again');
    expect(app.devices.api.change).toHaveBeenLastCalledWith(A);
    await app.emitFrom('phone-a', phoneStatus('offline'), { t: 'error', error: 'failed', detail: 'no adb' });
    expect(button('Start it again')).toBeDefined();
    // One message for a phone that is gone, with the reason of the engine.
    await app.emitFrom('phone-a', { t: 'error', error: 'device', detail: 'no answer' });
    expect(alertText()).toBeNull();
    expect(container.querySelector('.device-view-work')!.textContent).toContain('It comes back by itself.no answer');
    expect(button('Start it again')).toBeUndefined();
    // It can also get lost during a goal.
    await app.emitFrom('phone-a', phoneStatus('ready'), { t: 'error', error: 'device', detail: 'lost' });
    expect(alertText()).toBe("The phone can't be reached.lost");
  });

  it('says first that the phone has to allow this computer when that is the reason', async () => {
    const detail = 'the phone has not allowed this computer yet; its owner has to accept that on the phone';
    // The engine has no code for it.
    expect(readFileSync('../../computer-use/core/src/told.rs', 'utf8')).toContain(`(&["unauthorized"], "${detail}")`);
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    const work = () => container.querySelector('.device-view-work')!.textContent;
    const ALLOW = 'This phone has not allowed this computer yet. Unlock the phone and tap Allow on it.';
    for (const said of [detail, `lost the connection: ${detail}`]) {
      await app.emitFrom('phone-a', phoneStatus('offline'), { t: 'error', error: 'device', detail: said });
      expect(work()).toContain(`${ALLOW} It comes back by itself.`);
      expect(work()).not.toMatch(/cable|not connected|its owner/);
    }
    await app.emitFrom('phone-a', { t: 'error', error: 'device', detail: 'no answer' });
    expect(work()).toContain('Check its cable');
    // Also during a goal.
    await app.emitFrom('phone-a', phoneStatus('agent', { goal: 'x' }), { t: 'error', error: 'device', detail });
    expect(alertText()).toBe(ALLOW);
  });

  describe('when nothing comes from a phone during a goal', () => {
    const LOST = 'The phone does not answer. Trying to connect again.';
    const working = phoneStatus('agent', { goal: 'share', watching: true });
    const isLost = () => container.querySelector('.device-view-work')!.textContent!.includes(LOST);

    async function atWork() {
      vi.useFakeTimers();
      const app = await openScreen({ phones: [A] });
      await choose('Brand A');
      await app.emitFrom('phone-a', working, picture(1));
      return { app, asked: app.devices.api.phoneAnswers, say: (...events: CuEvent[]) => app.emitFrom('phone-a', ...events) };
    }

    it('says so as soon as adb does, with Stop, and is as before when the phone answers', async () => {
      const { asked, say } = await atWork();
      asked.mockResolvedValue('offline');
      await loaded();
      await wait(7900);
      expect(asked).not.toHaveBeenCalled();
      expect(liveBadge()).toBe('Live');
      await wait(200);
      expect(asked.mock.calls).toEqual([['phone-a']]);
      expect(isLost()).toBe(true);
      expect(button('Stop')!.disabled).toBe(false);
      expect(liveBadge()).toBe('Last picture');
      await wait(3000);
      expect(asked).toHaveBeenCalledTimes(2);
      expect(isLost()).toBe(true);
      asked.mockResolvedValue('ready');
      await wait(3000);
      expect(isLost()).toBe(false);
      asked.mockResolvedValue('offline');
      await wait(20_000);
      expect(isLost()).toBe(true);
      await say(picture(2));
      expect(isLost()).toBe(false);
    });

    it('says that the person has to tap Allow when the phone no longer lets this computer in', async () => {
      const { asked, say } = await atWork();
      asked.mockResolvedValue('unauthorized');
      await wait(8000);
      const text = () => container.querySelector('.device-view-work')!.textContent!;
      const ALLOW = 'This phone has not allowed this computer yet. Unlock the phone and tap Allow on it.';
      expect(text()).toContain(ALLOW);
      expect(isLost()).toBe(false);
      asked.mockResolvedValue('offline');
      await wait(3000);
      expect(text()).not.toContain(ALLOW);
      expect(isLost()).toBe(true);
      await say(picture(2));
      expect(isLost()).toBe(false);
    });

    it('asks nothing while pictures come, and less and less while the phone answers', async () => {
      const { asked, say } = await atWork();
      for (let n = 2; n < 8; n += 1) {
        await wait(5000);
        await say(picture(n));
      }
      expect(asked).not.toHaveBeenCalled();
      await wait(8000);
      expect(asked).toHaveBeenCalledTimes(1);
      await wait(15_900);
      expect(asked).toHaveBeenCalledTimes(1);
      await wait(200);
      expect(asked).toHaveBeenCalledTimes(2);
      await wait(600_000);
      expect(asked.mock.calls.length).toBeLessThan(14);
      expect(isLost()).toBe(false);
    });

    it('says nothing when nobody can tell, or a picture came before the answer', async () => {
      const { asked, say } = await atWork();
      asked.mockRejectedValueOnce('no list');
      await wait(8000);
      expect(asked).toHaveBeenCalledTimes(1);
      expect(isLost()).toBe(false);
      let answer = (_: PhoneState) => undefined as void;
      asked.mockImplementationOnce(() => new Promise((resolve) => void (answer = resolve)));
      await wait(16_000);
      expect(asked).toHaveBeenCalledTimes(2);
      await say(picture(2));
      await act(async () => answer('offline'));
      expect(isLost()).toBe(false);
    });

    it('stops asking when the goal is over', async () => {
      const { asked, say } = await atWork();
      asked.mockResolvedValue('offline');
      await wait(8000);
      expect(isLost()).toBe(true);
      await say(result(), phoneStatus('ready', { watching: true }));
      expect(isLost()).toBe(false);
      await wait(60_000);
      expect(asked).toHaveBeenCalledTimes(1);
    });
  });

  it('switches a phone off and on, without a picture in between', async () => {
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    await click('Settings');
    await tick('Use this phone');
    expect(app.devices.rust.phones[0]).toEqual({ ...A, enabled: false });
    expect(title()).toBe('Settings of Brand A');
    expect(document.activeElement).toBe(box('Use this phone'));
    await click('Back');
    expect(cardOf('Brand A').textContent).toContain('Off');
    expect(container.textContent).toContain('This phone is off.');
    expect(container.querySelector('.phone-frame')!.textContent).toBe('Off');
    expect(goalBox()).toBeNull();
    app.sent.length = app.sentTo.length = 0;
    await tick('Use this phone');
    expect(app.devices.rust.phones[0]).toEqual(A);
    expect(watched(app)).toEqual(['phone-a on']);
    expect(app.settings.api.set).not.toHaveBeenCalled();
  });

  it('keeps the apps and limits of a phone to itself, and shares the models', async () => {
    const app = await openScreen({ phones: [A, B] });
    await choose('Brand A');
    await app.emitFrom('phone-a', phoneStatus('ready'));
    await click('Settings');
    expect(title()).toBe('Settings of Brand A');
    expect(container.textContent).toContain('All your devices share these.');
    expect(container.textContent).toContain('/computer-use/phone-a/runs');
    await app.emitFrom('phone-a', { t: 'apps', apps: [{ name: 'Photos', allowed: true, commands: false }] });
    await tick('Photos');
    await type('input[aria-label="Most steps for each goal"]', '20');
    await click('Save limits');
    expect(app.devices.rust.phones).toEqual([{ ...A, apps: ['Notes'], max_steps: 20 }, B]);
    expect(cardOf('Brand A').textContent).toContain('1 app allowed');
    expect(app.settings.api.set).not.toHaveBeenCalled();

    await type('input[aria-label="Cloudflare account ID"]', 'f'.repeat(32));
    app.devices.api.change.mockClear();
    await click('Save account ID');
    expect(app.settings.rust.settings).toMatchObject({ enabled: true, apps: ['Notes'], max_steps: 60 });
    expect(app.settings.rust.settings.planner.url).toContain('f'.repeat(32));
    expect(app.devices.api.change).not.toHaveBeenCalled();

    await click('Delete logs and pictures');
    await click('Delete');
    expect(app.devices.api.deleteRuns.mock.calls).toEqual([['phone-a']]);
    expect(app.settings.api.deleteRuns).not.toHaveBeenCalled();
  });

  it('renames a phone, but not to a name that another device has', async () => {
    const app = await openScreen({ phones: [A, B] });
    await choose('Brand A');
    await click('Settings');
    const field = 'input[aria-label="Name of the phone"]';
    expect(container.querySelector<HTMLInputElement>(field)!.value).toBe('Brand A');
    for (const taken of [' brand b ', 'THIS COMPUTER']) {
      await type(field, taken);
      expect(alertText()).toContain('Another device has this name.');
      expect(button('Save name')!.disabled).toBe(true);
    }
    await type(field, ' ');
    expect(button('Save name')!.disabled).toBe(true);
    await type(field, ' BRAND A ');
    expect(alertText()).toBeNull();
    await click('Save name');
    expect(app.devices.rust.phones[0]).toEqual({ ...A, name: 'BRAND A' });
    expect(title()).toBe('Settings of BRAND A');
  });

  it('removes a phone after a question that says what is deleted', async () => {
    const app = await openScreen({ phones: [A, B] });
    await choose('Brand A');
    await click('Settings');
    const dialog = () => container.querySelector('[role="dialog"]');
    await click('Remove this phone');
    expect(dialog()!.textContent).toContain('Remove Brand A?');
    expect(dialog()!.textContent).toContain('activity, its pictures and what you always allowed there are deleted');
    expect(dialog()!.textContent).toContain('apps and data on the phone stay');
    expect(document.activeElement!.textContent).toBe('Cancel');
    await click('Cancel');
    await click('Remove this phone');
    await act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    expect(dialog()).toBeNull();
    expect(app.devices.api.remove).not.toHaveBeenCalled();

    app.devices.rust.inUse = true;
    await click('Remove this phone');
    await click('Remove');
    expect(alertText()).toContain('Not everything could be deleted: in use');
    expect(title()).toBe('Settings of Brand A');
    expect(cardOf('Brand A').textContent).toContain('Off');
    expect(document.activeElement).toBe(button('Remove this phone'));
    app.devices.rust.inUse = false;
    app.devices.api.list.mockClear();
    await click('Remove this phone');
    await click('Remove');
    expect(alertText()).toBeNull();
    expect(app.devices.api.remove.mock.calls).toEqual([['phone-a'], ['phone-a']]);
    expect(listed().map(([name]) => name)).toEqual(['This computer', 'Brand B']);
    expect(title()).toBe('This computer');
    expect(document.activeElement).toBe(container.querySelector('.device-pane'));
  });

  it('keeps Tab inside the question before a removal', async () => {
    await openScreen({ phones: [A] });
    await choose('Brand A');
    await click('Settings');
    await click('Remove this phone');
    const tab = (shiftKey: boolean) =>
      act(async () => {
        const free = document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true }));
        return void (free && button('Remove')!.focus());
      });
    await tab(true);
    expect(document.activeElement).toBe(button('Remove'));
    await tab(false);
    expect(document.activeElement).toBe(button('Cancel'));
    await tab(false);
    expect(document.activeElement).toBe(button('Remove'));
  });

  it('keeps the keyboard inside that question after a click on its text or beside it', async () => {
    await openScreen({ phones: [A] });
    await choose('Brand A');
    await click('Settings');
    await click('Remove this phone');
    const dialog = container.querySelector<HTMLElement>('[role="dialog"]')!;
    const press = (el: Element) => el.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }));
    // Beside it: the browser takes the focus away, unless it is told not to.
    expect(press(dialog.parentElement!)).toBe(false);
    // On its text: the dialog itself can take it.
    expect(press(dialog.querySelector('p')!)).toBe(true);
    dialog.focus();
    expect(document.activeElement).toBe(dialog);
    await act(async () => void dialog.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })));
    expect(document.activeElement).toBe(button('Cancel'));
  });

  it('lets a phone that is off be renamed, cleaned up and removed', async () => {
    const off = { ...A, enabled: false };
    const app = await openScreen({ phones: [off] });
    await choose('Brand A');
    await click('Settings');
    await type('input[aria-label="Name of the phone"]', 'Mine');
    await click('Save name');
    expect(app.devices.rust.phones).toEqual([{ ...off, name: 'Mine' }]);
    await click('Delete logs and pictures');
    await click('Delete');
    expect(app.devices.api.deleteRuns.mock.calls).toEqual([['phone-a']]);
    await click('Remove this phone');
    await click('Remove');
    expect(app.devices.rust.phones).toEqual([]);
  });

  it('leaves the person on the card they chose while a phone is still being removed', async () => {
    const app = await openScreen({ phones: [A, B] });
    await choose('Brand A');
    await click('Settings');
    let done: () => void = () => undefined;
    const { remove } = app.devices.api;
    const really = remove.getMockImplementation()!;
    remove.mockImplementationOnce(async (id) => {
      await new Promise<void>((r) => (done = r));
      await really(id);
    });
    await click('Remove this phone');
    await click('Remove');
    await choose('Brand B');
    cardOf('Brand B').focus();
    await act(async () => done());
    expect(listed().map(([name]) => name)).toEqual(['This computer', 'Brand B']);
    expect(title()).toBe('Brand B');
    expect(document.activeElement).toBe(cardOf('Brand B'));
    expect(alertText()).toBeNull();
  });

  it('leaves the focus where the person went while the phone on the page is still being removed', async () => {
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    await click('Settings');
    let done: () => void = () => undefined;
    const { remove } = app.devices.api;
    const really = remove.getMockImplementation()!;
    remove.mockImplementationOnce(async (id) => {
      await new Promise<void>((r) => (done = r));
      await really(id);
    });
    await click('Remove this phone');
    await click('Remove');
    cardOf('This computer').focus();
    await act(async () => done());
    expect(title()).toBe('This computer');
    expect(document.activeElement).toBe(cardOf('This computer'));
  });

  it('does not call the picture old during a goal, nor live', async () => {
    vi.useFakeTimers();
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    const working = phoneStatus('agent', { goal: 'share', watching: true });
    await app.emitFrom('phone-a', working, picture(1));
    await loaded();
    expect(liveBadge()).toBe('Live');
    await wait(15_000);
    const frame = () => container.querySelector('.live-picture')!;
    expect(liveBadge()).toBe('Last picture');
    expect(frame().className).not.toContain('live-picture-old');
    expect(frame().textContent).toBe('');
    await app.emitFrom('phone-a', picture(2));
    await loaded();
    expect(liveBadge()).toBe('Live');
    await app.emitFrom('phone-a', { ...working, state: 'offline' });
    expect(liveBadge()).toBeNull();
    expect(frame().className).toContain('live-picture-old');
    expect(frame().textContent).toBe('Getting ready…');
  });

  it('keeps what is typed for each device until it is started or the device is removed', async () => {
    const app = await openScreen({ phones: [A, B] });
    await choose('Brand A');
    await app.emitFrom('phone-a', phoneStatus('ready'));
    await type('[aria-label="Goal"]', 'for A');
    await choose('This computer');
    expect(goalBox().value).toBe('');
    await type('[aria-label="Goal"]', 'for here');
    await goTo('Settings');
    await goTo('Devices');
    await choose('Brand A');
    expect(goalBox().value).toBe('for A');
    expect(JSON.stringify({ ...sessionStorage, ...localStorage })).not.toContain('for A');
    await click('Start');
    await choose('This computer');
    expect(goalBox().value).toBe('for here');
    await choose('Brand A');
    await app.emitFrom('phone-a', result(), phoneStatus('ready'));
    expect(goalBox().value).toBe('');
    await type('[aria-label="Goal"]', 'again');
    await click('Settings');
    await click('Remove this phone');
    await click('Remove');
    app.devices.rust.phones = [A, B];
    await goTo('Settings');
    await goTo('Devices');
    await choose('Brand A');
    expect(goalBox().value).toBe('');
  });

  it('sends the models only when they were edited', async () => {
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    await click('Settings');
    // Changed in the meantime, by something else.
    app.settings.rust.settings.planner = { ...OFF.planner, model: 'newer' };
    await type('input[aria-label="Most steps for each goal"]', '20');
    await click('Save limits');
    expect(app.settings.api.set).not.toHaveBeenCalled();
    expect(app.settings.rust.settings.planner.model).toBe('newer');
    expect(app.devices.rust.phones[0]!.max_steps).toBe(20);
  });

  it('offers no removal for this computer', async () => {
    await openSettings();
    expect(button('Remove this phone')).toBeUndefined();
    expect(container.querySelector('input[aria-label="Name of the phone"]')).toBeNull();
  });

  it('says why the devices could not be read', async () => {
    const app = await open('main');
    app.devices.api.list.mockRejectedValue('The list of phones could not be read: denied');
    await goTo('Devices');
    expect(alertText()).toContain('could not be read: denied');
  });

  it('stays at the newest activity, unless the person scrolled up', async () => {
    const app = await openScreen();
    await app.emit({ t: 'activity', at: 1, text: 'one' });
    const list = container.querySelector<HTMLElement>('.device-activity')!;
    let top = 0;
    Object.defineProperties(list, {
      scrollHeight: { get: () => 1000 },
      clientHeight: { get: () => 200 },
      scrollTop: { get: () => top, set: (v: number) => (top = v) },
    });
    await app.emit({ t: 'activity', at: 2, text: 'two' });
    expect(top).toBe(1000);
    top = 100;
    await act(async () => void list.dispatchEvent(new Event('scroll', { bubbles: true })));
    await app.emit({ t: 'activity', at: 3, text: 'three' });
    expect(top).toBe(100);
  });
});

describe('A build without the engine', () => {
  const NONE = { computer: false, phones: false };
  const NO_PHONES = "This version of Unstuck can't use phones yet.";
  const NO_COMPUTER = "This version of Unstuck can't use this computer yet.";
  const pane = () => container.querySelector('.device-pane')!;
  const controls = () => [...pane().querySelectorAll('button, input, a, textarea')].map((el) => el.textContent);

  it.each([
    ['off', false],
    ['on, from an older build', true],
  ])('says so in place of the switch when this computer is %s', async (_what, enabled) => {
    const app = await openScreen({ support: NONE, settings: { enabled, apps: ['Notes'] } });
    await app.emit(status('offline'), { t: 'error', error: 'settings', detail: NO_PROGRAM });
    expect(pane().textContent).toBe(`This computerNot available${NO_COMPUTER}`);
    expect(controls()).toEqual([]);
    expect(cardOf('This computer').textContent).toBe('This computerNot availablemacOS');
    expect(app.sent).toEqual([]);
  });

  it.each([
    ['the engine', NONE],
    ['only the driver', { computer: true, phones: false }],
  ])('takes nobody through the steps for a phone without %s', async (_what, support) => {
    vi.useFakeTimers();
    const app = await openScreen({ support });
    await click('+ Add a phone');
    await wait(10_000);
    expect(pane().textContent).toBe(`Add a phoneCancel${NO_PHONES}`);
    expect(controls()).toEqual(['Cancel']);
    expect(app.devices.api.consent).not.toHaveBeenCalledWith('phone');
    expect(app.devices.api.findPhones).not.toHaveBeenCalled();
    await click('Cancel');
    expect(title()).toBe('This computer');
    expect(pane().textContent!.includes(NO_COMPUTER)).toBe(!support.computer);
    expect(goalBox() !== null).toBe(support.computer);
  });

  it('keeps the phones of an older build, to delete their logs and to remove them', async () => {
    const app = await openScreen({ support: NONE, phones: [A, { ...B, enabled: false }] });
    expect(listed().map(([name, , state]) => [name, state])).toEqual([
      ['This computer', 'Not available'],
      ['Brand A', 'Not available'],
      ['Brand B', 'Not available'],
    ]);
    await choose('Brand A');
    expect(pane().textContent).toContain(NO_PHONES);
    expect(pane().querySelector('img, textarea, [role="switch"], .live-picture')).toBeNull();
    expect(pane().textContent).toContain('/computer-use/phone-a/runs');
    await click('Delete logs and pictures');
    await click('Delete');
    expect(app.devices.api.deleteRuns).toHaveBeenCalledWith('phone-a');
    expect(pane().textContent).toContain('Logs and pictures were deleted.');

    app.devices.rust.inUse = true;
    await click('Remove this phone');
    await click('Remove');
    expect(alertText()).toContain('in use');
    app.devices.rust.inUse = false;
    await click('Remove this phone');
    await click('Remove');
    expect(listed().map(([name]) => name)).toEqual(['This computer', 'Brand B']);
    expect(app.sent).toEqual([]);
  });

  it('shows no device before it knows', async () => {
    let answer = (_: typeof NONE) => undefined as void;
    const app = await open('main', { settings: { enabled: true } });
    app.devices.api.support.mockImplementationOnce(() => new Promise((resolve) => void (answer = resolve)));
    await goTo('Devices');
    expect(container.querySelector('.device-card, .device-pane, .device-add')).toBeNull();
    await act(async () => answer(NONE));
    expect(pane().textContent).toContain(NO_COMPUTER);
  });
});

describe('Taking over a phone', () => {
  const HANDS: Need = { t: 'needs_you', id: 'mine', kind: 'takeover', text: 'You asked for it.', seconds: 600 };
  const ready = (more: Partial<Status> = {}) => phoneStatus('ready', { watching: true, ...more });
  const surface = () => container.querySelector<HTMLElement>('.live-surface')!;
  const keyboard = () => surface().querySelector('input')!;
  const controls = () => container.querySelector('.phone-frame-on') !== null;
  const words = () => container.querySelector('.device-view-bar')!.textContent;
  const tap = () =>
    act(async () => {
      for (const type of ['pointerdown', 'pointerup']) {
        surface().dispatchEvent(new MouseEvent(type, { clientX: 10, clientY: 20, bubbles: true, cancelable: true }));
      }
    });
  const press = (key: string) => act(async () => void keyboard().dispatchEvent(new KeyboardEvent('keydown', { key, code: key, bubbles: true, cancelable: true })));
  const windowHas = (focus: 'focus' | 'blur') => act(async () => void window.dispatchEvent(new Event(focus)));
  const inputs = (app: Awaited<ReturnType<typeof open>>) => app.sent.filter((m) => ['mouse', 'wheel', 'key', 'text'].includes(m.t));
  const TAP = [
    { t: 'mouse', action: 'down', x: 20, y: 40, button: 'left' },
    { t: 'mouse', action: 'up', x: 20, y: 40, button: 'left' },
  ];

  async function openPhone(more: Partial<CuDevice> = {}) {
    vi.useFakeTimers();
    vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 360, height: 640 } as DOMRect);
    const app = await openScreen({ phones: [{ ...A, ...more }, B] });
    await choose('Brand A');
    const say = (...events: CuEvent[]) => app.emitFrom('phone-a', ...events);
    const draw = async (n: number, more?: Parameters<typeof picture>[1]) => {
      await say(picture(n, more));
      await loaded();
    };
    await say(ready());
    await draw(1);
    app.sent.length = app.sentTo.length = 0;
    return { app, say, draw };
  }
  const taken = phoneStatus('needs_you', { watching: true, takeover: true });

  /** Without a goal, up to the first picture. */
  async function takeOver() {
    const phone = await openPhone();
    await click('Take over');
    await phone.say(HANDS, taken);
    await phone.draw(2);
    phone.app.sent.length = 0;
    await wait(800);
    return phone;
  }

  it('gives the phone to the person without a goal, and back', async () => {
    const { app, say, draw } = await openPhone();
    expect(button('Give back')).toBeUndefined();
    expect(keyboard().disabled).toBe(true);
    await click('Take over');
    await click('Take over');
    expect(app.sent).toEqual([{ t: 'takeover' }]);
    expect(app.sentTo).toEqual(['phone-a']);
    await tap();
    expect(app.sent).toHaveLength(1);
    await say(HANDS, taken);
    // Not on the picture from before: the phone may show something else by now. A screen that stands still would get
    // another one only after seconds, so one is asked for.
    expect(controls()).toBe(false);
    expect(app.sent.slice(1)).toEqual([{ t: 'watch', on: false }]);
    await tap();
    expect(app.sent).toHaveLength(2);
    await say({ ...taken, watching: false });
    expect(app.sent.slice(2)).toEqual([{ t: 'watch', on: true }]);
    await say(taken);
    await tap();
    expect(app.sent).toHaveLength(3);
    // The same number as the one before: the count is new.
    await draw(1);
    expect(controls()).toBe(true);
    expect(words()).toContain('You control this phone');
    expect(cardOf('Brand A').textContent).toContain('Taken over');
    expect(document.activeElement).toBe(keyboard());
    await tap();
    await press('é');
    expect(inputs(app)).toEqual([...TAP, { t: 'key', action: 'down', key: 'é', text: 'é', modifiers: 0 }]);
    // It is the person's own, so nothing asks.
    expect(app.windows.open).not.toHaveBeenCalled();
    expect(button('Show question')).toBeUndefined();
    expect(button('Start')!.disabled).toBe(true);

    app.sent.length = 0;
    await wait(800);
    await click('Give back');
    expect(button('Giving back…')!.disabled).toBe(true);
    expect(controls()).toBe(false);
    const answers = () => app.sent.filter((m) => m.t === 'needs_you_answer');
    await wait(2000);
    expect(answers()).toEqual([]);
    expect(container.textContent).toContain('Your text is still being typed on the phone. If you give back now, the rest of it is lost.');
    await say({ t: 'focus', kind: 'text' }, { t: 'focus', kind: 'text' });
    expect(answers()).toEqual([{ t: 'needs_you_answer', id: 'mine', outcome: 'done' }]);
    await say(closed('mine', 'resolved'), ready());
    expect(controls()).toBe(false);
    expect(words()).toContain('Screen');
    expect(button('Take over')!.disabled).toBe(false);
    app.sent.length = 0;
    await tap();
    await press('a');
    expect(app.sent).toEqual([]);
  });

  it('gives back at once without a goal too when the person wants that, and says what was lost', async () => {
    const { app, say } = await takeOver();
    await press('a');
    await click('Give back');
    // The picture can stand still while letters arrive, as in an app that allows no pictures.
    await wait(20_000);
    expect(app.sent.filter((m) => m.t === 'needs_you_answer')).toHaveLength(1);
    expect(container.textContent).toContain('Your text is still being typed on the phone. If you give back now, the rest of it is lost.');
    app.sent.length = 0;
    await click('Give back now');
    expect(app.sent.filter((m) => m.t !== 'mouse')).toEqual([{ t: 'stop_agent' }]);
    await say({ t: 'error', error: 'failed', detail: 'up to 1800 letters were not typed' }, closed('mine', 'cancelled'), ready());
    expect(alertText()).toContain('Up to 1800 letters were not typed.');
    expect(container.textContent).not.toContain('still being typed');
    expect(button('Take over')!.disabled).toBe(false);
  });

  it('says that the phone is gone without a goal as soon as during one, and does not call its picture live', async () => {
    const { app, say, draw } = await takeOver();
    const lost = () => container.textContent!.includes('The phone does not answer. Trying to connect again.');
    app.devices.api.phoneAnswers.mockResolvedValue('offline');
    await draw(3);
    expect(liveBadge()).toBe('Live');
    await wait(7900);
    expect(lost()).toBe(false);
    await wait(200);
    expect(lost()).toBe(true);
    expect(liveBadge()).toBe('Last picture');
    await draw(4);
    expect(lost()).toBe(false);
    expect(liveBadge()).toBe('Live');
    await wait(8000);
    expect(lost()).toBe(true);
    await say(closed('mine', 'cancelled'), phoneStatus('offline'));
    expect(lost()).toBe(false);
  });

  it('gives the keyboard to the picture also when a click does not focus a button, but not away from a goal', async () => {
    const { say, draw } = await openPhone();
    container.querySelector<HTMLElement>('.device-pane')!.focus();
    await click('Take over');
    await say(HANDS, taken);
    await draw(2);
    expect(document.activeElement).toBe(keyboard());
    await say(closed('mine'), ready());
    await wait(800);
    await click('Take over');
    container.querySelector<HTMLElement>('[aria-label="Goal"]')!.focus();
    await say(HANDS, taken);
    await draw(3);
    expect(document.activeElement).toBe(container.querySelector('[aria-label="Goal"]'));
  });

  it('takes no second click on "Take over" for "Give back"', async () => {
    const { app, say } = await openPhone();
    await click('Take over');
    await say(HANDS, taken);
    await click('Give back');
    expect(app.sent).toEqual([{ t: 'takeover' }, { t: 'watch', on: false }]);
  });

  it('pauses the agent for it during a goal, and says so', async () => {
    const { app, say, draw } = await openPhone();
    const working = phoneStatus('agent', { goal: 'share', watching: true });
    await say(working);
    // Where Start leaves it. Nobody writes there now.
    container.querySelector<HTMLElement>('[aria-label="Goal"]')!.focus();
    await click('Take over');
    expect(app.sent).toEqual([{ t: 'pause' }]);
    expect(container.textContent).toContain('The agent pauses before its next step. Then you control this phone.');
    await say({ ...working, paused: true });
    await tap();
    expect(app.sent).toHaveLength(1);
    await say({ ...working, paused: true, takeover: true });
    await draw(2);
    expect(controls()).toBe(true);
    expect(document.activeElement).toBe(keyboard());
    expect(container.textContent).toContain('The agent is paused until you give the phone back.');
    expect(button('Resume')).toBeUndefined();
    expect(button('Stop')).toBeDefined();
    await tap();
    expect(inputs(app)).toEqual(TAP);
    await wait(800);
    await click('Give back');
    expect(app.sent.at(-1)).toEqual({ t: 'resume' });
    expect(controls()).toBe(false);
    await say(working);
    expect(button('Take over')).toBeDefined();
    expect(button('Pause')).toBeDefined();
  });

  it('gives no control by a pause alone, and ends one that outlived its goal', async () => {
    const { app, say, draw } = await openPhone();
    const paused = phoneStatus('agent', { goal: 'share', watching: true, paused: true, takeover: true });
    await say(paused);
    await draw(2);
    await tap();
    expect(controls()).toBe(false);
    expect(app.sent.filter((m) => m.t !== 'drawn')).toEqual([{ t: 'watch', on: false }]);
    expect(button('Resume')).toBeDefined();
    await click('Take over');
    await draw(3);
    expect(controls()).toBe(true);
    // The goal ended all the same, and its pause was left.
    app.sent.length = 0;
    await say(result(), ready({ paused: true }));
    expect(controls()).toBe(false);
    expect(app.sent).toEqual([{ t: 'resume' }]);
    expect(cardOf('Brand A').textContent).toContain('Ready');
  });

  it.each([
    ['ends', 'Take over', ['resume', 'needs_you_answer']],
    ['leaves', 'Pause', ['needs_you_answer']],
  ])('%s the pause that came from "%s" when a question for the person is answered', async (_what, by, expected) => {
    for (const label of ['Done', "I can't"]) {
      const { app, say, draw } = await openPhone();
      const working = phoneStatus('agent', { goal: 'share', watching: true });
      await say(working);
      await click(by);
      expect(app.sent).toEqual([{ t: 'pause' }]);
      const paused = by === 'Pause';
      if (paused) {
        // The person can take over the paused phone too: it is still their pause.
        await say({ ...working, paused, takeover: true });
        await click('Take over');
      }
      // The agent got to a question before it got to a place to pause.
      await say({ ...working, paused: true }, need('q', 'takeover'), phoneStatus('needs_you', { goal: 'share', watching: true, paused: true, takeover: true }));
      await wait(800);
      await click('Take over');
      await draw(2);
      await wait(800);
      app.sent.length = 0;
      await click(label);
      expect(app.sent.map((m) => m.t)).toEqual(expected);
      await say(closed('q'), { ...working, paused });
      expect(button('Give back')).toBeUndefined();
      expect(button(paused ? 'Resume' : 'Pause')).toBeDefined();
      act(() => root?.unmount());
      root = null;
    }
  });

  /** Taken over during a goal, with a key that no picture has shown yet. */
  async function typeDuringGoal() {
    const phone = await openPhone();
    const working = phoneStatus('agent', { goal: 'share', watching: true });
    await phone.say(working);
    await click('Take over');
    await phone.say({ ...working, paused: true, takeover: true });
    await phone.draw(2);
    await press('a');
    await wait(800);
    phone.app.sent.length = 0;
    return { ...phone, working };
  }
  const labels = () => [...container.querySelectorAll('.device-view-work form button')].map((b) => b.textContent);

  it('keeps a question about hidden texts open while the person takes over, and gives them the phone after the answer', async () => {
    const { app, say } = await openPhone();
    const working = phoneStatus('needs_you', { goal: 'share', watching: true });
    await say(working, unhide());
    await click('Take over');
    expect(app.sent.map((m) => m.t)).toEqual(['pause']);
    // The engine waits for the answer before it lets go.
    await say({ ...working, paused: true });
    expect(button('Show question')).toBeDefined();
    expect(controls()).toBe(false);
    await say(closed('a'), { ...working, state: 'agent', paused: true, takeover: true });
    expect(button('Show question')).toBeUndefined();
    expect(button('Give back')).toBeDefined();
  });

  it('says that it gives back until what was typed has arrived, and only Stop works then', async () => {
    const { app, say, working } = await typeDuringGoal();
    await click('Give back');
    expect(labels()).toEqual(['Settings', 'Giving back…', 'Stop']);
    expect(button('Giving back…')!.disabled).toBe(true);
    expect(controls()).toBe(false);
    await wait(1000);
    // Another device and back.
    await choose('Brand B');
    await choose('Brand A');
    expect(button('Giving back…')!.disabled).toBe(true);
    expect(app.sent.filter((m) => m.t === 'resume')).toEqual([]);
    expect(container.textContent).not.toContain('Nothing on the screen');
    await wait(14_000);
    expect(app.sent.filter((m) => m.t === 'resume')).toEqual([]);
    expect(container.textContent).toContain('Your text is still being typed on the phone. Nothing on the screen has changed for a while. If you give back now, the rest of it is lost.');
    await click('Give back now');
    expect(app.sent.filter((m) => m.t === 'resume')).toHaveLength(1);
    expect(button('Giving back…')).toBeDefined();
    await say(working);
    expect(container.textContent).toContain('Some of what you typed or tapped may not have arrived. Check the screen of the phone.');
    await click('OK');
    expect(container.textContent).not.toContain('may not have arrived');
    expect(labels()).toEqual(['Settings', 'Take over', 'Pause', 'Stop']);
    expect(button('Take over')!.disabled).toBe(false);
  });

  it('shows what the phone did not take as a notice with OK, and the takeover goes on', async () => {
    const lost: CuEvent = { t: 'error', error: 'failed', detail: 'up to 5 letters were not typed; look at the text box before you go on' };
    const text = 'Up to 5 letters were not typed; look at the text box before you go on.';
    for (const start of [takeOver, typeDuringGoal]) {
      const { say } = await start();
      await say(lost);
      expect(alertText()).toContain(text);
      expect(alertText()).not.toContain('Something went wrong');
      expect(button('Give back')!.disabled).toBe(false);
      expect(controls()).toBe(true);
      await click('OK');
      expect(alertText()).toBeNull();
      expect(controls()).toBe(true);
      act(() => root?.unmount());
      root = null;
    }
  });

  it('says it on the page of a phone, whether a goal ended with it or not', async () => {
    const { say } = await openPhone();
    await say(hiddenError({ hidden }), phoneStatus('offline'));
    expectHidden(alertText());
    expect(container.textContent).not.toContain('This phone is not connected');
    await say(phoneStatus('agent', { goal: 'share' }), hiddenError({ hidden }));
    expectHidden(alertText());
  });

  it('says on the page of a phone that Unstuck needs an update', async () => {
    const { say } = await openPhone();
    const says = `A part of Unstuck is of another version, so the agent can't use this phone. ${UPDATE}`;
    await say({ t: 'error', error: 'device', detail: OTHER_VERSION }, phoneStatus('offline'));
    expect(alertText()).toBe(says);
    expect(container.textContent).not.toMatch(/not connected|cable|plan6/);
    await say(phoneStatus('agent', { goal: 'share' }), { t: 'error', error: 'device', detail: `lost the connection: ${OTHER_VERSION}` });
    expect(alertText()).toBe(says);
  });

  it('keeps the lines apart when it says why a goal got stuck', async () => {
    const { say } = await openPhone();
    await say(result({ ok: false, confirmed: false, text: 'the agent is stuck: Nothing on this screen matches "Swap".\nNOTE: the screen changed' }));
    const text = container.querySelector('[data-testid="cu-result"] .cu-text')!;
    expect(text.textContent).toBe('the agent is stuck: Nothing on this screen matches "Swap".\nNOTE: the screen changed');
    expect(readFileSync('src/styles.css', 'utf8')).toMatch(/\.device-result \.cu-text \{\s*white-space: pre-line;/);
  });

  it('says what was lost in the words of the engine, also when it was no letter', async () => {
    const { say } = await takeOver();
    for (const [detail, shown] of [
      ['the connection broke, and 1 key (such as enter) and 2 taps or clicks may not have arrived; look at the screen before you go on', 'The connection broke, and 1 key (such as enter) and 2 taps or clicks may not have arrived; look at the screen before you go on.'],
      ['too much was typed at once, so a part of it was left out; look at the text box before you go on', 'Too much was typed at once, so a part of it was left out; look at the text box before you go on.'],
    ]) {
      await say({ t: 'error', error: 'failed', detail: detail! });
      expect(alertText()).toBe(`${shown}OK`);
    }
  });

  it('says that a long text is still being typed, and gives back at once when the person wants that', async () => {
    const { app, say, working } = await typeDuringGoal();
    await click('Give back');
    expect(button('Give back now')).toBeUndefined();
    await wait(2000);
    const note = [...container.querySelectorAll('[role="status"]')].find((el) => el.textContent!.includes('still being typed'));
    expect(note!.textContent).toBe('Your text is still being typed on the phone.');
    expect(container.textContent).toContain('If you give back now, the rest of it is lost.');
    await click('Give back now');
    expect(app.sent.filter((m) => m.t === 'resume')).toHaveLength(1);
    expect(button('Give back now')).toBeUndefined();
    await say({ t: 'error', error: 'failed', detail: 'up to 1800 letters were not typed' }, working);
    expect(alertText()).toContain('Up to 1800 letters were not typed.');
    expect(container.textContent).not.toContain('may not have arrived');
  });

  it('says Done to the agent only when the text has arrived, and does not promise to be faster', async () => {
    const { app, say, draw } = await openPhone();
    const asked = phoneStatus('needs_you', { goal: 'share', watching: true, takeover: true });
    await say(phoneStatus('agent', { goal: 'share', watching: true }), { ...HANDS, id: 'q' }, asked);
    await click('Take over');
    await draw(2);
    await press('a');
    await wait(800);
    app.sent.length = 0;
    await click('Done');
    expect(labels()).toEqual(['Settings', 'Finishing…', 'Stop']);
    expect(button('Finishing…')!.disabled).toBe(true);
    await wait(2000);
    expect(container.textContent).toContain('Your text is still being typed on the phone. The agent goes on once all of it has arrived. A long text can take minutes.');
    for (const label of ['Done now', 'Give back now']) expect(button(label)).toBeUndefined();
    expect(app.sent.some((m) => m.t === 'needs_you_answer')).toBe(false);
    // Nothing changes on the phone, and the engine is still at it.
    await wait(20_000);
    expect(app.sent.filter((m) => m.t === 'needs_you_answer')).toEqual([{ t: 'needs_you_answer', id: 'q', outcome: 'done' }]);
    expect(button('Finishing…')!.disabled).toBe(true);
    expect(container.textContent).toContain('The agent goes on once all of it has arrived. A long text can take minutes.');
    await say(closed('q'), phoneStatus('agent', { goal: 'share', watching: true }));
    // The engine takes the rest before the answer, and says itself what was lost.
    expect(alertText()).toBeNull();
    expect(labels()).toEqual(['Settings', 'Take over', 'Pause', 'Stop']);
  });

  it('stops at once while it gives back', async () => {
    const { app } = await typeDuringGoal();
    await click('Give back');
    await click('Stop');
    await wait(5000);
    expect(app.sent.map((m) => m.t).filter((t) => t !== 'drawn' && t !== 'key' && t !== 'mouse')).toEqual(['stop_agent']);
    expect(button('Give back')).toBeUndefined();
    expect(button('Take over')!.disabled).toBe(false);
  });

  it('takes no takeover while a pause of the person ends', async () => {
    const { app, say } = await openPhone();
    await say(phoneStatus('agent', { goal: 'share', watching: true, paused: true, takeover: true }));
    await click('Resume');
    expect(app.sent).toEqual([{ t: 'watch', on: false }, { t: 'resume' }]);
    expect(button('Take over')!.disabled).toBe(true);
    expect(button('Resume')!.disabled).toBe(true);
  });

  it('still knows after another device was chosen that taking over paused the agent', async () => {
    const { app, say } = await openPhone();
    const working = phoneStatus('agent', { goal: 'share', watching: true });
    await say(working);
    await click('Take over');
    await say({ ...working, paused: true }, need('q', 'takeover'), phoneStatus('needs_you', { goal: 'share', watching: true, paused: true, takeover: true }));
    await choose('Brand B');
    await choose('Brand A');
    await click('Take over');
    await wait(800);
    app.sent.length = 0;
    await click('Done');
    expect(app.sent.map((m) => m.t)).toEqual(['resume', 'needs_you_answer']);
  });

  it('offers only the question again when the pause has ended and the answer is refused', async () => {
    const { app, say } = await openPhone();
    const working = phoneStatus('agent', { goal: 'share', watching: true });
    await say(working);
    await click('Take over');
    await say({ ...working, paused: true }, need('q', 'takeover'), phoneStatus('needs_you', { goal: 'share', watching: true, paused: true, takeover: true }));
    await wait(800);
    await click('Take over');
    await wait(800);
    app.transport.send.mockImplementation(async (_device, cmd) => {
      app.sent.push(cmd);
      if (cmd.t === 'needs_you_answer') throw new Error('refused');
    });
    app.sent.length = 0;
    await click('Done');
    await say(phoneStatus('needs_you', { goal: 'share', watching: true, takeover: true }));
    expect(container.textContent).toContain('refused');
    await click('Done');
    expect(app.sent.map((m) => m.t)).toEqual(['resume', 'needs_you_answer', 'needs_you_answer']);
    await say(closed('q'), working);
    expect(button('Take over')).toBeDefined();
    expect(button('Give back')).toBeUndefined();
  });

  it('lets the person give the phone back when the question was answered in its window', async () => {
    const { app, say } = await openPhone();
    const paused = phoneStatus('agent', { goal: 'share', watching: true, paused: true });
    await say(phoneStatus('agent', { goal: 'share', watching: true }));
    await click('Take over');
    await say(paused, need('q', 'takeover'));
    await wait(800);
    await click('Take over');
    await say(closed('q'), { ...paused, takeover: true });
    await wait(800);
    await click('Give back');
    expect(app.sent.at(-1)).toEqual({ t: 'resume' });
  });

  it('does not open an empty page when Enter is pressed while the picture is late', async () => {
    await takeOver();
    await windowHas('blur');
    expect(keyboard().readOnly).toBe(true);
    const submit = new Event('submit', { bubbles: true, cancelable: true });
    keyboard().form!.dispatchEvent(submit);
    expect(submit.defaultPrevented).toBe(true);
  });

  it('offers it for a question of the agent, with both answers', async () => {
    const { app, say, draw } = await openPhone();
    const asking = phoneStatus('needs_you', { goal: 'share', watching: true, takeover: true });
    await say(phoneStatus('agent', { goal: 'share', watching: true }), need('q', 'takeover'), asking);
    expect(app.windows.open).toHaveBeenCalledWith('cu-needs-you');
    expect(button('Show question')).toBeDefined();
    await draw(2);
    await tap();
    expect(inputs(app)).toEqual([]);
    for (const [label, outcome] of [['Done', 'done'], ["I can't", 'cant_solve']] as const) {
      app.sent.length = 0;
      await click('Take over');
      await click(label);
      expect(app.sent).toEqual([]);
      await draw(outcome === 'done' ? 3 : 5);
      expect(controls()).toBe(true);
      await tap();
      expect(inputs(app)).toEqual(TAP);
      await wait(800);
      await click(label);
      // Where the second click of a double click lands.
      await click('Take over');
      expect(controls()).toBe(false);
      expect(app.sent.filter((m) => m.t === 'needs_you_answer')).toEqual([{ t: 'needs_you_answer', id: label === 'Done' ? 'q' : 'q2', outcome }]);
      // The next question asks for itself.
      await say(closed(label === 'Done' ? 'q' : 'q2'), phoneStatus('agent', { goal: 'share', watching: true }), need('q2', 'takeover'), asking);
      expect(controls()).toBe(false);
      expect(button('Take over')).toBeDefined();
      await wait(800);
    }
  });

  it.each([
    ['the status changes', (p: Awaited<ReturnType<typeof takeOver>>) => p.say(ready())],
    ['the phone is gone', (p: Awaited<ReturnType<typeof takeOver>>) => p.say(phoneStatus('offline', { takeover: true }))],
    ['another device is chosen', () => choose('Brand B')],
    ['the window loses the focus', () => windowHas('blur')],
    ['the picture is old', () => wait(15_000)],
    ['the phone was turned and its picture has not come', (p: Awaited<ReturnType<typeof takeOver>>) => p.say(picture(3, { w: 1280, h: 720 }))],
  ])('stops at once and lets everything go when %s', async (_what, happen) => {
    const phone = await takeOver();
    await act(async () => void surface().dispatchEvent(new MouseEvent('pointerdown', { clientX: 10, clientY: 20, bubbles: true })));
    await press('a');
    phone.app.sent.length = phone.app.sentTo.length = 0;
    await happen(phone);
    expect(inputs(phone.app)).toEqual([TAP[1], { t: 'key', action: 'up', key: 'a', modifiers: 0 }]);
    expect(phone.app.sentTo[0]).toBe('phone-a');
    expect(controls()).toBe(false);
    phone.app.sent.length = 0;
    if (surface()) await tap();
    expect(inputs(phone.app)).toEqual([]);
  });

  it('goes on when the window has the focus again, and lands right when the phone is sideways', async () => {
    const { app, draw } = await takeOver();
    await windowHas('blur');
    expect(keyboard().readOnly).toBe(true);
    await windowHas('focus');
    expect(controls()).toBe(true);
    vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockReturnValue({ left: 0, top: 0, width: 640, height: 360 } as DOMRect);
    await draw(3, { w: 1280, h: 720 });
    app.sent.length = 0;
    await tap();
    expect(inputs(app)).toEqual(TAP);
  });

  it('has Back and Home of the phone, for as long as the person controls it', async () => {
    const { app, say } = await takeOver();
    await click('Back');
    await click('Home');
    const key = (name: string) => [
      { t: 'key', action: 'down', key: name, modifiers: 0 },
      { t: 'key', action: 'up', key: name, modifiers: 0 },
    ];
    expect(app.sent).toEqual([...key('BrowserBack'), ...key('BrowserHome')]);
    // The keyboard stays with the picture.
    expect(button('Back')!.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }))).toBe(false);
    await say(closed('mine'), ready());
    expect(button('Back')!.disabled && button('Home')!.disabled).toBe(true);
  });

  it('says how to leave the picture with the keyboard, and goes to "Give back"', async () => {
    await takeOver();
    const hint = document.getElementById(keyboard().getAttribute('aria-describedby')!)!;
    expect(hint.textContent).toContain('Press Escape twice');
    await press('Escape');
    await press('Escape');
    expect(document.activeElement).toBe(button('Give back'));
    // Not taken back when the picture goes on.
    await windowHas('blur');
    await windowHas('focus');
    expect(controls()).toBe(true);
    expect(document.activeElement).toBe(button('Give back'));
  });

  it('keeps nothing of what is typed, for a password box and any other', async () => {
    const { app, say } = await takeOver();
    await say({ t: 'focus', kind: 'password', field: { x: 1, y: 1, w: 1, h: 1, kind: 'password' } });
    expect(keyboard().type).toBe('password');
    app.transport.send.mockRejectedValueOnce('refused: hunter2');
    await act(async () => void keyboard().dispatchEvent(new InputEvent('beforeinput', { inputType: 'insertFromPaste', data: 'hunter2', cancelable: true })));
    expect(app.transport.send).toHaveBeenLastCalledWith('phone-a', { t: 'text', text: 'hunter2' });
    const kept = [container.innerHTML, keyboard().value, JSON.stringify(app.hub.device('phone-a').getState()), JSON.stringify({ ...sessionStorage })];
    expect(kept.join()).not.toContain('hunter2');
    expect(alertText()).toBeNull();
    await say({ t: 'focus', kind: null });
    expect(keyboard().type).toBe('text');
  });

  it('says why it could not begin or end, and lets the person try again', async () => {
    const { app, say } = await openPhone();
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await click('Take over');
    expect(alertText()).toContain('not running');
    await say(phoneStatus('agent', { goal: 'share' }));
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await click('Take over');
    expect(button('Take over')).toBeDefined();
    await say(result(), ready(), HANDS, taken);
    await wait(800);
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await click('Give back');
    expect(alertText()).toContain('not running');
    await click('Give back');
    expect(app.sent.at(-1)).toEqual({ t: 'needs_you_answer', id: 'mine', outcome: 'done' });
  });

  it('is only for phones that are connected, never for this computer', async () => {
    const { app, say } = await openPhone();
    await say(phoneStatus('offline'));
    expect(button('Take over')!.disabled).toBe(true);
    await choose('This computer');
    await app.emit(status('ready'));
    expect(button('Take over')).toBeUndefined();
    expect(container.querySelector('.live-surface')).toBeNull();
  });
});

describe('Add a phone', () => {
  const found = (serial: string, more: Partial<FoundPhone> = {}) => ({ serial, model: 'Pixel 7', state: 'ready', added: false, ...more }) as FoundPhone;
  const ADDED: FoundPhone = { model: 'Pixel 6', state: 'ready', added: true };
  const rows = () => [...container.querySelectorAll('.found-phone')];
  const nameOf = (i: number) => rows()[i]!.querySelector('input')!;
  const addButton = (i: number) => rows()[i]!.querySelector('button')!;

  async function openAdd(setUp: (rust: ReturnType<typeof fakeDevices>['rust']) => void, phones: CuDevice[] = [], before?: string) {
    const app = await openScreen({ phones });
    if (before) await choose(before);
    setUp(app.devices.rust);
    await click('+ Add a phone');
    return app;
  }

  it('explains the three steps, and asks once before anything is sent to a model', async () => {
    const app = await openAdd((rust) => {
      rust.consent.phone = false;
      rust.found = [found('SER1')];
    });
    expect(title()).toBe('Add a phone');
    const steps = [...container.querySelectorAll('.device-pane ol li')].map((li) => li.textContent);
    expect(steps).toHaveLength(3);
    expect(steps[0]).toContain('USB debugging');
    expect(steps[1]).toContain('cable');
    expect(steps[2]).toContain('Allow');
    expect(container.textContent).toContain(
      PHONE_PRIVACY,
    );
    expect(addButton(0).disabled).toBe(true);
    app.devices.api.giveConsent.mockRejectedValueOnce('disk full');
    await tick('I agree');
    expect(alertText()).toContain('disk full');
    expect(addButton(0).disabled).toBe(true);
    await tick('I agree');
    expect(box('I agree')).toBeUndefined();
    expect(addButton(0).disabled).toBe(false);
    expect(container.innerHTML).not.toContain('SER1');
  });

  it('says what each phone still needs', async () => {
    await openAdd((rust) => {
      rust.found = [found('1', { state: 'unauthorized', model: 'Phone' }), found('2', { state: 'offline' }), ADDED, found('4')];
    });
    expect(rows().map((r) => r.querySelector('.muted')!.textContent)).toEqual([
      'Tap Allow on the phone.',
      'Not ready. Unplug it and connect it again.',
      'Added already',
      'Ready to add',
    ]);
    expect(rows().map((r) => r.querySelector('button') !== null)).toEqual([false, false, false, true]);
  });

  it('looks every 2 seconds while it is open, one look at a time, and keeps what was typed', async () => {
    vi.useFakeTimers();
    const app = await openAdd((rust) => void (rust.found = []), [A, B], 'Brand B');
    const { findPhones } = app.devices.api;
    expect(container.textContent).toContain('No phone found yet.');
    expect(findPhones).toHaveBeenCalledTimes(1);
    app.devices.rust.found = [found('1')];
    await wait(2000);
    expect(rows()).toHaveLength(1);
    await type('.found-phone input', 'My phone');
    let answer: () => void = () => undefined;
    findPhones.mockReturnValueOnce(new Promise((r) => (answer = () => r({ adb: true, phones: [found('0'), found('1')] }))));
    await wait(5000);
    expect(findPhones).toHaveBeenCalledTimes(3);
    await act(async () => answer());
    expect([nameOf(0).value, nameOf(1).value]).toEqual(['Pixel 7', 'My phone']);
    findPhones.mockRejectedValueOnce('no list');
    await wait(2000);
    expect(alertText()).toContain('no list');
    await wait(2000);
    expect(alertText()).toBeNull();
    const calls = findPhones.mock.calls.length;
    await click('Cancel');
    expect(title()).toBe('Brand B');
    await wait(6000);
    expect(findPhones).toHaveBeenCalledTimes(calls);
  });

  it('does not look while the window is hidden', async () => {
    vi.useFakeTimers();
    let seen = true;
    const listeners = new Set<() => void>();
    const windowSeen = { get: () => seen, subscribe: (cb: () => void) => (listeners.add(cb), () => void listeners.delete(cb)) };
    const show = (value: boolean) => act(async () => ((seen = value), listeners.forEach((cb) => cb())));
    const app = await openScreen({ windowSeen });
    await click('+ Add a phone');
    await show(false);
    await wait(10_000);
    expect(app.devices.api.findPhones).toHaveBeenCalledTimes(1);
    await show(true);
    expect(app.devices.api.findPhones).toHaveBeenCalledTimes(2);
  });

  it('leaves the person on the card they chose while a phone is still being added', async () => {
    const app = await openAdd((rust) => void (rust.found = [found('SER1')]), [A]);
    let done: () => void = () => undefined;
    const { addPhone } = app.devices.api;
    const really = addPhone.getMockImplementation()!;
    addPhone.mockImplementationOnce(async (serial, name) => {
      await new Promise<void>((r) => (done = r));
      return really(serial, name);
    });
    await click('Add');
    await choose('Brand A');
    cardOf('Brand A').focus();
    await act(async () => done());
    expect(listed().map(([name]) => name)).toEqual(['This computer', 'Brand A', 'Pixel 7']);
    expect(title()).toBe('Brand A');
    expect(document.activeElement).toBe(cardOf('Brand A'));
    expect(sessionStorage.getItem('cu-device')).toBe('phone-a');
  });

  it('takes neither the focus nor the page away from who is somewhere else when a phone is added', async () => {
    const app = await openAdd((rust) => void (rust.found = [found('SER1'), found('SER2', { model: 'Pixel 9' })]), [A]);
    let done: () => void = () => undefined;
    const { addPhone } = app.devices.api;
    const really = addPhone.getMockImplementation()!;
    addPhone.mockImplementation(async (serial, name) => {
      await new Promise<void>((r) => (done = r));
      return really(serial, name);
    });
    await act(async () => addButton(0).click());
    // The name of the next phone: it would be gone with this page.
    nameOf(1).focus();
    await act(async () => done());
    expect(title()).toBe('Add a phone');
    expect(document.activeElement).toBe(nameOf(1));
    expect(listed().map(([name]) => name)).toEqual(['This computer', 'Brand A', 'Pixel 7']);

    await act(async () => addButton(1).click());
    cardOf('Brand A').focus();
    await act(async () => done());
    expect(title()).toBe('Pixel 9');
    expect(document.activeElement).toBe(cardOf('Brand A'));
  });

  it('says where to get adb, and opens the page of Google', async () => {
    const app = await openAdd((rust) => void (rust.adb = false));
    expect(container.textContent).toContain('https://developer.android.com/tools/releases/platform-tools');
    expect(container.textContent).not.toContain('No phone found yet.');
    await click('Open the page');
    expect(app.openExternal.mock.calls).toEqual([['https://developer.android.com/tools/releases/platform-tools']]);
  });

  it.each([
    ['Macintosh', 'Library/Android/sdk'],
    ['Windows NT 10.0', '%LOCALAPPDATA%\\Android\\Sdk'],
    ['X11; Linux', '~/Android/Sdk'],
  ])('names the folder for adb on %s', async (system, folder) => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(`Mozilla/5.0 (${system})`);
    await openAdd((rust) => void (rust.adb = false));
    expect(container.textContent).toContain(folder);
  });

  it('adds the phone under its model, a number when that is taken, and shows its screen', async () => {
    const app = await openAdd((rust) => void (rust.found = [found('SER1')]), [phone('phone-a', { name: 'pixel 7' })]);
    expect(nameOf(0).value).toBe('Pixel 7 2');
    await type('.found-phone input', 'PIXEL 7');
    expect(rows()[0]!.textContent).toContain('Another device has this name.');
    expect(addButton(0).disabled).toBe(true);
    await type('.found-phone input', '');
    expect(addButton(0).disabled).toBe(true);
    await type('.found-phone input', ' Mine ');
    app.devices.api.addPhone.mockRejectedValueOnce('This phone is not connected');
    await click('Add');
    expect(alertText()).toContain('This phone is not connected');
    await click('Add');
    expect(app.devices.api.addPhone).toHaveBeenLastCalledWith('SER1', 'Mine');
    expect(title()).toBe('Mine');
    expect(document.activeElement).toBe(container.querySelector('.device-pane'));
    expect(container.textContent).toContain('Tick an app in Settings first.');
    expect(watched(app)).toEqual(['phone-2 on']);
  });
});

/** Past the moment in which a click may still be meant for something else. */
const readyToAnswer = () => wait(800);

describe('Computer use approval window', () => {
  it('shows what is asked as text, with the picture', async () => {
    await open('cu-approve', { prompt: kept('here', approval('a', { text: HTML })) });
    expect(container.querySelector('h1')!.textContent).toBe(HTML);
    expect(container.querySelector('pre')!.textContent).toBe(`in notes\n${HTML}`);
    expect(container.querySelector('b')).toBeNull();
    expect([...container.querySelectorAll('img')].map((i) => i.getAttribute('src'))).toEqual(['data:image/jpeg;base64,/9j/4AAQ']);
    expect(container.textContent).not.toMatch(/always/i);
  });

  it('says as the engine does whether the text is still there, in the question and in the result', async () => {
    const action = 'use what you copied; a step put it in, and it may still be there, and words of your own may be missing';
    await open('cu-approve', { prompt: kept('here', approval('a', { text: `Allow plan6 to ${action}?` })) });
    expect(container.querySelector('h1')!.textContent).toBe(`Allow the agent to ${action}?`);
    act(() => root?.unmount());
    const app = await openScreen();
    await app.emit({ t: 'result', ok: false, confirmed: false, cancelled: false, text: `the owner did not approve: ${action}`, seconds: 3, dollars: 0 } as CuEvent);
    expect(container.querySelector('[data-testid="cu-result"]')!.textContent).toContain(`the owner did not approve: ${action}`);
  });

  it('shows what the person had copied whole and under its own label', async () => {
    const copied = `  code 4471\n  ${HTML}\n  Text on the screen:\n${'  more\n'.repeat(400)}`;
    const before = 'The agent wants to type what you copied into "To"\nin notes\n\nWhy you are asked:\n  What was copied, and other text:\n';
    await open('cu-approve', { prompt: kept('here', approval('a', { details: `${before}\nWhat was copied, and other text:\n${copied}` })) });
    const part = container.querySelector('section[aria-label="What was copied, and other text"]')!;
    expect(part.querySelector('h2')!.textContent).toBe('What was copied, and other text');
    expect(part.querySelector('pre')!.textContent).toBe(copied.replace(/^ {2}/gm, ''));
    expect([...container.querySelectorAll('pre')].at(-1)!.textContent).toBe(before);
    expect(container.querySelector('b')).toBeNull();
    expect(button('Always allow…')).toBeUndefined();
  });

  it('shows what would be pasted before all else, then why, and the picture last', async () => {
    const details = 'The agent wants to tap "Paste"\nin notes\n\nWARNING:\n  careful\n\nWhat was copied, and other text:\n  PIN 4711\n';
    const order = () => [...container.querySelectorAll('.cu-question-body > *')].map((el) => el.querySelector('pre')?.textContent ?? el.textContent ?? '');
    await open('cu-approve', { prompt: kept('here', approval('a', { details, picture: '/9j/4AAQ' })) });
    expect(order()).toEqual(['PIN 4711\n', 'The agent wants to tap "Paste"\nin notes\n\nWARNING:\n  careful\n', '']);
    expect(container.querySelector('.cu-question-body > :last-child')!.tagName).toBe('IMG');
  });

  it('shows the picture first when nothing was copied', async () => {
    await open('cu-approve', { prompt: kept('here', approval('a', { picture: '/9j/4AAQ' })) });
    expect(container.querySelector('.cu-question-body > :first-child')!.tagName).toBe('IMG');
  });

  it('says that there is more below the edge, until it was scrolled to', async () => {
    let height = 900;
    let top = 0;
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockImplementation(() => height);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(400);
    vi.spyOn(HTMLElement.prototype, 'scrollTop', 'get').mockImplementation(() => top);
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    const more = () => container.querySelector('.cu-more')?.textContent;
    const scrolled = (to: number) =>
      act(async () => {
        top = to;
        container.querySelector('.cu-question-body')!.dispatchEvent(new Event('scroll'));
      });
    expect(more()).toBe('More below');
    await scrolled(450);
    expect(more()).toBe('More below');
    await scrolled(499);
    expect(more()).toBeUndefined();
    await scrolled(0);
    expect(more()).toBe('More below');
    // The window was made larger.
    height = 400;
    await act(async () => void window.dispatchEvent(new Event('resize')));
    expect(more()).toBeUndefined();
    expect(app.sent).toEqual([]);
  });

  it.each([
    ['iVBORw0KGgoAAAA=', 'data:image/png;base64,iVBORw0KGgoAAAA='],
    ['PHN2Zz48L3N2Zz4=', null],
    ['/9j/" onerror="alert(1)', null],
    ['https://example.com/a.jpg', null],
    [undefined, null],
  ])('takes only a JPEG or PNG as the picture: %s', async (picture, src) => {
    await open('cu-approve', { prompt: kept('here', approval('a', { picture })) });
    expect(container.querySelector('img')?.getAttribute('src') ?? null).toBe(src);
  });

  it('does not focus the allow button, and Enter allows nothing', async () => {
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    expect(document.activeElement).toBe(container.querySelector('h1'));
    expect(container.querySelector('form')).toBeNull();
    expect(button('Allow once')!.type).toBe('button');
    await act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
    expect(app.sent).toEqual([]);
  });

  it.each([
    ['Allow once', 'once'],
    ["Don't allow", 'deny'],
  ] as const)('%s sends %s once and closes when the engine has it', async (label, decision) => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    await click(label);
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision }]);
    expect(button('Allow once')!.disabled).toBe(true);
    expect(button("Don't allow")!.disabled).toBe(true);
    expect(app.windows.close).not.toHaveBeenCalled();
    await app.emit(closed('a'));
    await wait(0);
    expect(app.windows.close.mock.calls).toEqual([['cu-approve']]);
  });

  /** A click that reaches the handler although the button is disabled. */
  const callAllow = () =>
    act(async () => {
      const el = button('Allow once')! as unknown as Record<string, { onClick: () => void }>;
      el[Object.keys(el).find((k) => k.startsWith('__reactProps$'))!]!.onClick();
    });

  it('shows a tall picture whole, and a wide one in its own size', async () => {
    await open('cu-approve', { prompt: kept('phone-a', approval('a')) });
    const img = container.querySelector<HTMLImageElement>('.cu-question-body img')!;
    const load = async (w: number, h: number) => {
      Object.defineProperties(img, { naturalWidth: { value: w, configurable: true }, naturalHeight: { value: h, configurable: true } });
      await act(async () => void img.dispatchEvent(new Event('load')));
    };
    await load(1080, 2400);
    expect(img.className).toBe('cu-question-tall');
    await load(2400, 1080);
    expect(img.className).toBe('');
  });

  it('takes no click on "Allow once" right after opening', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await click('Allow once');
    await callAllow();
    await wait(799);
    await click('Allow once');
    await callAllow();
    expect(app.sent).toEqual([]);
    await wait(1);
    await click('Allow once');
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'once' }]);
  });

  it('takes no click on "Allow once" right after another question took the place of an answered one', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    await click('Allow once');
    await app.emit(closed('a'), approval('b'));
    expect(container.querySelector('h1')!.textContent).toBe('Allow it to tap "Send b"?');
    await click('Allow once');
    await callAllow();
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'once' }]);
    await readyToAnswer();
    await click('Allow once');
    expect(app.sent.slice(1)).toEqual([{ t: 'approve', id: 'b', decision: 'once' }]);
  });

  it('takes no second click on "Don\'t allow" for the question of the next device', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await click("Don't allow");
    expect(app.sent).toEqual([]);
    await readyToAnswer();
    await click("Don't allow");
    app.windows.getPrompt.mockImplementation(async () => kept('phone-1', approval('b')));
    await app.emit(closed('a'));
    await wait(0);
    expect(container.querySelector('h1')!.textContent).toContain('Send b');
    await click("Don't allow");
    expect(button("Don't allow")!.disabled).toBe(true);
    expect(app.sentTo).toEqual(['here']);
    await readyToAnswer();
    await click("Don't allow");
    expect(app.sentTo).toEqual(['here', 'phone-1']);
  });

  it('counts from when it was asked, also when it waited or the window is opened again', async () => {
    vi.useFakeTimers();
    const first = kept('here', approval('a'));
    const waited = kept('phone-1', approval('a', { text: 'Waited' }));
    const app = await open('cu-approve', { prompt: first });
    await wait(30_000);
    app.windows.getPrompt.mockImplementation(async () => waited);
    await app.emit(closed('a'));
    await wait(0);
    expect(container.querySelector('h1')!.textContent).toBe('Waited');
    expect(container.textContent).toContain('1:00 left');
    act(() => root!.unmount());

    await wait(20_000);
    await open('cu-approve', { prompt: waited });
    expect(container.textContent).toContain('0:40 left');
    act(() => root!.unmount());
    await wait(40_000);
    await open('cu-approve', { prompt: waited });
    expect(container.textContent).toContain('Time is up.');
    await readyToAnswer();
    expect(button("Don't allow")!.disabled).toBe(true);
  });

  it('shows another question when Rust puts that one first, and comes back to the first', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await app.emitFrom('phone-1', approval('b'));
    expect(container.querySelector('h1')!.textContent).toContain('Send b');
    app.windows.getPrompt.mockImplementation(async () => kept('here', approval('a')));
    await app.emitFrom('phone-1', closed('b'));
    await wait(0);
    expect(container.querySelector('h1')!.textContent).toContain('Send a');
    expect(app.windows.close).not.toHaveBeenCalled();
  });

  it('remembers for each device which question was closed while another was read', async () => {
    const app = await open('cu-approve', { prompt: kept('here', approval('x')) });
    let reply: (v: unknown) => void = () => undefined;
    app.windows.getPrompt.mockReturnValueOnce(new Promise((r) => (reply = r)));
    await app.emitFrom('phone-1', approval('b'), closed('b'));
    await app.emitFrom('phone-2', closed('b'));
    await act(async () => reply(kept('phone-1', approval('b'))));
    expect(container.querySelector('h1')!.textContent).toContain('Send x');
  });

  it('lets the person try again when the answer could not be sent', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await click('Allow once');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('computer use is not running');
    expect(button('Allow once')!.disabled).toBe(false);
  });

  it('counts down and ends when the time is up', async () => {
    vi.useFakeTimers();
    await open('cu-approve', { prompt: kept('here', approval('a', { seconds: 62 })) });
    expect(container.textContent).toContain('1:02 left');
    await wait(3000);
    expect(container.textContent).toContain('0:59 left');
    await wait(59_000);
    expect(container.textContent).toContain('Time is up.');
    expect(button('Allow once')!.disabled).toBe(true);
    expect(button("Don't allow")!.disabled).toBe(true);
  });

  it.each([
    ['timed_out', 'Time is up.'],
    ['cancelled', 'cancelled'],
    ['resolved', 'no longer needed'],
  ] as const)('says how a question ended that was %s, then closes', async (how, words) => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    await app.emit(closed('other', how));
    expect(button('Allow once')!.disabled).toBe(false);
    await app.emit(closed('a', how));
    expect(container.querySelector('[role="status"]')!.textContent).toContain(words);
    expect(button('Allow once')!.disabled).toBe(true);
    await wait(500);
    expect(app.windows.close).not.toHaveBeenCalled();
    await wait(2000);
    expect(app.windows.close).toHaveBeenCalledTimes(1);
  });

  it('stays open and shows a second question that arrives while it shows the first', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    button('Allow once')!.focus();
    // The next question comes before the window of the closed one has gone.
    await app.emit(closed('a', 'cancelled'), approval('b'));
    await wait(10_000);
    expect(app.windows.close).not.toHaveBeenCalled();
    expect(container.querySelector('h1')!.textContent).toBe('Allow it to tap "Send b"?');
    expect(document.activeElement).toBe(container.querySelector('h1'));
    expect(container.textContent).toContain('1:20 left');
    await click('Allow once');
    expect(app.sent).toEqual([{ t: 'approve', id: 'b', decision: 'once' }]);
  });

  it('shows a second question that replaces the first without a closed', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await app.emit(approval('b'), closed('a'));
    await readyToAnswer();
    expect(container.querySelector('h1')!.textContent).toBe('Allow it to tap "Send b"?');
    expect(button('Allow once')!.disabled).toBe(false);
    expect(app.windows.close).not.toHaveBeenCalled();
  });

  it('shows a new question under the id of one that ended, as after a restart of the engine', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    await click('Allow once');
    await app.emit(closed('a', 'cancelled'), approval('a', { text: 'Again?' }));
    await readyToAnswer();
    expect(container.querySelector('h1')!.textContent).toBe('Again?');
    expect(button('Allow once')!.disabled).toBe(false);
  });

  it('takes the words from Rust, not from the event', async () => {
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    app.windows.getPrompt.mockResolvedValue(kept('here', approval('b', { text: 'From Rust' })));
    await app.emit(approval('b', { text: 'From the event' }));
    expect(container.querySelector('h1')!.textContent).toBe('From Rust');
  });

  it('ignores an answer about a question that closed while it was read', async () => {
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    let reply: (v: unknown) => void = () => undefined;
    app.windows.getPrompt.mockReturnValueOnce(new Promise((r) => (reply = r)));
    await app.emit(closed('a'), approval('b'), closed('b'));
    await act(async () => reply(kept('here', approval('b'))));
    expect(container.querySelector('h1')!.textContent).toContain('Send a');
    expect(app.windows.close).toHaveBeenCalled();
  });

  it('closes when it opened too late for its question', async () => {
    const app = await open('cu-approve');
    expect(container.textContent).toContain('No open question.');
    expect(app.windows.close.mock.calls).toEqual([['cu-approve']]);
  });

  it('closes for a prompt of another kind, and stays open when none could be read', async () => {
    const other = await open('cu-approve', { prompt: kept('here', need('x', 'question')) });
    expect(other.windows.close).toHaveBeenCalledTimes(1);
    act(() => root!.unmount());
    const unreadable = await open('cu-approve', { prompt: Promise.reject(new Error('no')) });
    expect(container.textContent).toContain('No open question.');
    expect(unreadable.windows.close).not.toHaveBeenCalled();
  });
});

/** What the engine asks after a restart, when it hides texts by a guess (`doubts` in computer-use/core/src/clip.rs). */
const unhide = (id = 'a', texts = 'PIN 4711\n<b>Buy milk</b>', more: Partial<Approval> = {}) =>
  approval(id, {
    text: 'Allow plan6 to stop hiding these texts?',
    details: `The agent wants to stop hiding these texts\nin notes\n\nWhy you are asked:\n  you once copied something that came up there, and plan6 cannot tell any more which text it was\n\nText on the screen:\n${texts.replace(/^/gm, '  ')}\n`,
    picture: undefined,
    ...more,
  });

describe('A goal that waits', () => {
  const MAYBE = 'Nothing new for a while. The agent may be waiting, for example for an answer in a chat.';
  const said = (text: string): Plan6ToApp => ({ t: 'activity', at: Date.now(), text });
  const COPY = { at: 1, to_phone: 0, from_phone: 0, kept_both: 0, may_return: false, skipped: [], detail: '' };

  it('says so when nothing has come for a minute, until something comes', async () => {
    vi.useFakeTimers();
    const app = await openScreen();
    await app.emit(status('agent', { goal: 'chat' }), said('Planned 1 step'));
    await wait(59_000);
    expect(container.textContent).not.toContain(MAYBE);
    await wait(1000);
    expect(container.textContent).toContain(MAYBE);
    await wait(4 * 3_600_000);
    expect(button('Stop')!.disabled).toBe(false);
    await click('Stop');
    expect(app.sent.at(-1)).toEqual({ t: 'stop_agent' });
    await app.emit(said('Planning again: Dewi did not answer within 10 minutes.'));
    expect(container.textContent).not.toContain(MAYBE);
    await wait(60_000);
    expect(container.textContent).toContain(MAYBE);
    await app.emit(result(), status('ready'));
    expect(container.textContent).not.toContain(MAYBE);
  });

  it('does not say so while it is the person who is waited for', async () => {
    vi.useFakeTimers();
    const app = await openScreen();
    await app.emit(status('needs_you', { goal: 'chat' }), said('Asks you: x'), unhide());
    await wait(90_000);
    expect(container.textContent).not.toContain(MAYBE);
    await app.emit(closed('a'), status('agent', { goal: 'chat', paused: true }));
    await wait(90_000);
    expect(container.textContent).not.toContain(MAYBE);
    await app.emit(status('agent', { goal: 'chat' }));
    await wait(59_000);
    expect(container.textContent).not.toContain(MAYBE);
    await wait(1000);
    expect(container.textContent).toContain(MAYBE);
  });

  it('does not say so while files are copied or the phone does not answer', async () => {
    vi.useFakeTimers();
    const app = await openScreen({ phones: [A] });
    await choose('Brand A');
    const say = (...events: CuEvent[]) => app.emitFrom('phone-a', ...events);
    await say(phoneStatus('agent', { goal: 'chat' }), { t: 'files', state: 'copying', ...COPY });
    await wait(90_000);
    expect(container.textContent).not.toContain(MAYBE);
    await say({ t: 'files', state: 'done', ...COPY });
    await wait(59_000);
    expect(container.textContent).not.toContain(MAYBE);
    await wait(1000);
    expect(container.textContent).toContain(MAYBE);
    app.devices.api.phoneAnswers.mockResolvedValue('offline');
    await wait(60_000);
    expect(container.textContent).toContain('The phone does not answer.');
    expect(container.textContent).not.toContain(MAYBE);
    app.devices.api.phoneAnswers.mockResolvedValue('ready');
    await wait(3000);
    expect(container.textContent).not.toContain(MAYBE);
    await wait(60_000);
    expect(container.textContent).toContain(MAYBE);
  });
});

describe('A question about a screen with hidden texts', () => {
  const WHY = 'the text of this is hidden, so nobody but you can say what it does';
  const WARNING = 'a text on this screen is hidden here, so look at the screen itself before you say yes';
  const BESIDE = 'a hidden text on this screen may say what this does, and nobody but you can read it';
  const covered = (more: Partial<Approval> = {}) =>
    approval('a', {
      text: 'Allow plan6 to tap something whose text is hidden?',
      details: `The agent wants to tap something whose text is hidden\nin notes\n\nWhy you are asked:\n  ${WHY}\n\nWARNING:\n  ${WARNING}\n`,
      ...more,
    });

  it('goes by the words of the engine', () => {
    expect(readFileSync('../../computer-use/core/src/rules.rs', 'utf8')).toContain(`"${WHY}"`);
    expect(readFileSync('../../computer-use/core/src/run.rs', 'utf8')).toContain(`"${WARNING}"`);
    expect(readFileSync('../../computer-use/core/src/screen.rs', 'utf8')).toContain('HIDDEN: &str = "(hidden)"');
    expect(readFileSync('../../computer-use/core/src/rules.rs', 'utf8')).toContain(`"${BESIDE}"`);
    expect(readFileSync('../../computer-use/core/src/run.rs', 'utf8')).toContain('HIDDEN => "something whose text is hidden"');
  });

  it('says why it asks about a plain button beside a hidden text', async () => {
    const details = `The agent wants to tap "Next"\nin notes\n\nWhy you are asked:\n  ${BESIDE}\n\nWARNING:\n  ${WARNING}\n`;
    await open('cu-approve', { prompt: kept('here', covered({ text: 'Allow plan6 to tap "Next"?', details })) });
    expect(container.querySelector('h1')!.textContent).toBe('Allow the agent to tap "Next"?');
    expect(container.textContent).toContain('Why you are asked:\n  a text that is hidden from the agent may say what this does, and only you can read it\n');
    expect(container.querySelector('[role="note"]')!.textContent).toContain('You can see it: look at the app itself on this computer.');
  });

  it('keeps the exact text that would be typed', async () => {
    await open('cu-approve', { prompt: kept('here', covered({ text: 'Allow plan6 to type "tap something whose text is hidden" into a text box whose name is hidden?' })) });
    expect(container.querySelector('h1')!.textContent).toBe('Allow the agent to type "tap something whose text is hidden" into a text box whose name is hidden?');
  });

  it.each([
    ['here', 'look at the app itself on this computer'],
    ['phone-a', 'look at the phone, or at its picture under Devices in the main window'],
  ])('says in our words where to see the real screen: %s', async (device, where) => {
    await open('cu-approve', { prompt: kept(device, covered({ picture: '/9j/4AAQ' })) });
    expect(container.querySelector('h1')!.textContent).toBe('Allow the agent to tap something whose text is hidden?');
    const text = container.textContent!;
    expect(container.querySelector('[role="note"]')!.textContent).toBe(
      `A text on this screen is hidden from the agent, and grey in the picture here. You can see it: ${where}. Allow this only if you know what it does.`,
    );
    expect(text).toContain('Why you are asked:\n  the text of this is hidden from the agent, so only you can tell what it does\n');
    expect(text).toContain('WARNING:\n  a text on this screen is hidden from the agent\n');
    expect(text).not.toMatch(/\(hidden\)|screen itself|nobody but you|Always/);
  });

  it('speaks of a picture only when there is one', async () => {
    await open('cu-approve', { prompt: kept('here', covered({ picture: undefined })) });
    expect(container.querySelector('[role="note"]')!.textContent).toMatch(/^A text on this screen is hidden from the agent\. You can see it: /);
  });

  it('says it in the same words in the activity and the result', async () => {
    const app = await openScreen();
    await app.emit({ t: 'activity', at: 1, text: 'tap "(hidden)": you said no' }, result({ ok: false, text: 'You did not allow: tap "(hidden)"' }));
    expect(container.querySelector('.device-activity')!.textContent).toContain('tap something whose text is hidden: you said no');
    expect(container.querySelector('[data-testid="cu-result"]')!.textContent).toContain('You did not allow: tap something whose text is hidden');
  });

  it('says nothing of it for any other question, whatever a text on the screen says', async () => {
    await open('cu-approve', { prompt: kept('here', approval('a', { details: `in notes\n\nText on the screen:\n  x ${WARNING}\n` })) });
    expect(container.querySelector('[role="note"]')).toBeNull();
    expect(container.textContent).toContain(`x ${WARNING}`);
  });

  it('shows on the page of the device what the agent asks for', async () => {
    const app = await openScreen();
    await app.emit(status('needs_you', { goal: 'x' }), covered());
    expect(container.textContent).toContain('The agent asks you: Allow the agent to tap something whose text is hidden?');
  });
});

describe('The question whether the agent may see hidden texts', () => {
  const ASKS = 'Unstuck asks you: may the agent see texts that are hidden now? The goal waits for your answer. Without one it goes on after 10 minutes, and they stay hidden.';
  const texts = () => container.querySelector('section[aria-label="Hidden from the agent now"] pre')!.textContent;

  it('goes by the words of the engine', () => {
    expect(readFileSync('../../computer-use/core/src/clip.rs', 'utf8')).toContain('let action = "stop hiding these texts"');
    expect(readFileSync('../../computer-use/core/src/owner.rs', 'utf8')).toContain('"Text on the screen:"');
  });

  it('says what it is about and what each answer does, with all texts and nothing for good', async () => {
    const many = Array.from({ length: 300 }, (_, i) => `${HTML} ${i}\n  Text on the screen:`).join('\n');
    await open('cu-approve', { prompt: kept('here', unhide('a', many, { always: { text: 'x' } })) });
    expect(container.querySelector('h1')!.textContent).toBe('May the agent see these texts?');
    expect(texts()).toBe(`${many}\n`);
    expect(container.querySelector('.cu-copied pre')).not.toBeNull();
    expect(container.querySelector('b')).toBeNull();
    const text = container.textContent!;
    for (const words of [
      'came up in notes',
      'Since a restart Unstuck can no longer tell which text it was',
      'Look for it in the list before you answer',
      'the agent sees exactly these texts there, only in your own goals and until computer use starts again',
      'Anything else there stays hidden, also what you copied if it is not in the list',
      'Then you can be asked again',
      'If you are not sure, keep them hidden',
      'you are not asked about that place again',
      'No answer: the goal waits until the time is up. Then it goes on, they stay hidden, and a later goal asks again',
    ])
      expect(text).toContain(words);
    expect(text).not.toMatch(/plan6|agents that|always|Allow once|Don't allow|not in the list and/i);
  });

  it.each([
    [1, '1 place with a text of more than 10,000 letters is not in the list. It stays hidden, also after a yes.'],
    [3, '3 places with a text of more than 10,000 letters are not in the list. They stay hidden, also after a yes.'],
  ])('says that %d too long for the list stay hidden', async (count, says) => {
    const left = `. Not in this list and still hidden: ${count} with a text that is too long to show here`;
    const question = unhide('a', 'Not in this list and still hidden: 7 with a text that is too long to show here');
    question.details = question.details.replace('which text it was\n', `which text it was${left}\n`);
    await open('cu-approve', { prompt: kept('here', question) });
    expect(container.textContent).toContain(says);
    expect(container.textContent).not.toContain('7 places');
    expect(readFileSync('../../computer-use/core/src/clip.rs', 'utf8')).toContain('". Not in this list and still hidden: {n} with a text that is too long to show here"');
  });

  it('says for a phone until when a yes counts', async () => {
    await open('cu-approve', { prompt: kept('phone-a', unhide()) });
    expect(container.textContent).toContain('the agent sees exactly these texts there, only in your own goals and until Unstuck connects to the phone again.');
  });

  it.each([
    ['no list', ''],
    ['an empty list', '\nText on the screen:\n  \n'],
  ])('offers no yes when no text can be shown: %s', async (_, end) => {
    vi.useFakeTimers();
    const details =
      'The agent wants to stop hiding these texts\nin notes\n\nWhy you are asked:\n  plan6 cannot tell. Not in this list and still hidden: 2 with a text that is too long to show here\n' + end;
    const app = await open('cu-approve', { prompt: kept('here', unhide('a', '', { details })) });
    expect(container.querySelector('section')).toBeNull();
    expect(container.textContent).toContain('came up in notes');
    expect(container.textContent).toContain('No text can be shown here, so they all stay hidden.');
    expect(container.textContent).not.toMatch(/plan6|list|Show them/);
    await readyToAnswer();
    expect(button('Show them to the agent')).toBeUndefined();
    await click('Keep them hidden');
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'deny' }]);
  });

  it('shows up to three in one goal, each with its own list, and takes no answer over', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', unhide('a', 'first text')) });
    for (const [id, now, next] of [
      ['a', 'first text', 'b'],
      ['b', 'second text', 'c'],
      ['c', 'third text', null],
    ] as const) {
      expect(texts()).toBe(`${now}\n`);
      expect(document.activeElement).toBe(container.querySelector('h1'));
      const box = container.querySelector('.cu-copied')!;
      expect(box.scrollTop).toBe(0);
      box.scrollTop = 50;
      await wait(700);
      await click('Show them to the agent');
      expect(app.sent).toHaveLength(id === 'a' ? 0 : id === 'b' ? 1 : 2);
      await wait(100);
      await click('Show them to the agent');
      expect(app.sent.at(-1)).toEqual({ t: 'approve', id, decision: 'once' });
      app.windows.getPrompt.mockResolvedValue(null);
      const question = next && unhide(next, next === 'b' ? 'second text' : 'third text');
      await app.emit(closed(id), ...(question ? [question] : []));
      await wait(0);
      if (question) {
        app.windows.getPrompt.mockResolvedValue(kept('here', question));
        await app.emit(question);
      }
    }
    expect(app.windows.close).toHaveBeenLastCalledWith('cu-approve');
  });

  it('gives the list the room, and shows all of many long texts', async () => {
    const long = Array.from({ length: 40 }, (_, i) => `${i} ${'x'.repeat(9990)}`).join('\n');
    await open('cu-approve', { prompt: kept('here', unhide('a', long)) });
    expect(texts()).toBe(`${long}\n`);
    expect(container.querySelector('.cu-copied')!.classList).toContain('cu-copied-list');
  });

  it.each([
    [600, '10 minutes'],
    [120, '2 minutes'],
    [60, '1 minute'],
    [20, '1 minute'],
  ])('says on the page how long the goal waits: %d seconds', async (seconds, time) => {
    const app = await openScreen();
    await app.emit(status('needs_you', { goal: 'share' }), unhide('a', undefined, { seconds }));
    expect(container.textContent).toContain(`Without one it goes on after ${time}, and they stay hidden.`);
  });

  it('shows all that the engine says when it says it in another way', async () => {
    await open('cu-approve', { prompt: kept('here', unhide('a', '', { details: 'PIN 4711' })) });
    expect(texts()).toBe('PIN 4711');
    expect(container.textContent).toContain('came up in an app');
  });

  it.each([
    ['Show them to the agent', 'once'],
    ['Keep them hidden', 'deny'],
  ] as const)('%s sends %s once', async (label, decision) => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', unhide()) });
    expect(document.activeElement).toBe(container.querySelector('h1'));
    expect(button(label)!.disabled).toBe(true);
    await readyToAnswer();
    await click(label);
    await click(label);
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision }]);
    app.windows.getPrompt.mockResolvedValue(null);
    await app.emit(closed('a'));
    await wait(0);
    expect(app.windows.close).toHaveBeenCalledWith('cu-approve');
  });

  it.each([
    ['timed_out', 'Time is up.'],
    ['cancelled', 'The question was cancelled.'],
  ] as const)('can no longer be answered when it is %s', async (how, says) => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', unhide()) });
    await readyToAnswer();
    await app.emit(closed('a', how));
    expect(container.textContent).toContain(says);
    expect(button('Show them to the agent')!.disabled).toBe(true);
    expect(button('Keep them hidden')!.disabled).toBe(true);
  });

  it.each(['answered', 'timed_out', 'cancelled'] as const)('is on the page of the device without the texts, until it is %s', async (how) => {
    const app = await openScreen();
    await app.emit(status('needs_you', { goal: 'share' }), unhide('a', undefined, { seconds: 600 }));
    expect(container.textContent).toContain(ASKS);
    expect(container.textContent).not.toMatch(/4711|Buy milk|plan6/);
    expect(app.sendNotification).not.toHaveBeenCalled();
    await app.emit(closed('a', how));
    expect(container.textContent).not.toContain(ASKS);
    if (how === 'cancelled') await app.emit(result({ ok: false, confirmed: false, cancelled: true }), status('ready'));
    else await app.emit(status('agent', { goal: 'share' }));
    expect(button('Stop') !== undefined).toBe(how !== 'cancelled');
    expect(alertText()).toBeNull();
  });
});

describe('Always allow', () => {
  const SAVE = 'tap "Save" in Notes, with "<b>Rina</b>" at the top';
  const offered = (id = 'a', more: Partial<Approval> = {}) => approval(id, { always: { text: SAVE }, ...more });
  const agent = { owner: { kind: 'device' as const, name: 'Posting agent' } };
  const labels = () => [...container.querySelectorAll('button')].map((b) => b.textContent);
  const most = () => container.querySelector<HTMLInputElement>('[aria-label="Times a day"]')!;
  const heading = () => container.querySelector('h1')!.textContent;

  async function openSecond(prompt: unknown = kept('here', { ...offered(), ...agent } as Approval)) {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt });
    await readyToAnswer();
    await click('Always allow…');
    return app;
  }

  it('is offered only when the engine offers it', async () => {
    await open('cu-approve', { prompt: kept('here', offered()) });
    expect(labels()).toEqual(['Allow once', 'Always allow…', "Don't allow"]);
    act(() => root!.unmount());
    root = null;
    await open('cu-approve', { prompt: kept('here', approval('b')) });
    expect(labels()).toEqual(['Allow once', "Don't allow"]);
  });

  it('says who and what in a second step, as text, and stores nothing before that', async () => {
    const app = await openSecond();
    expect(app.sent).toEqual([]);
    expect(heading()).toBe('Always allow Posting agent to:');
    expect(container.querySelector('pre')!.textContent).toBe(SAVE);
    expect(container.querySelector('b')).toBeNull();
    expect(most().value).toBe('20');
    expect(labels()).toEqual(['Always allow', 'Back']);
    expect(container.textContent).toMatch(/\d:\d\d left/);
    // No button has the focus, and a second click is too soon.
    expect(document.activeElement).toBe(container.querySelector('h1'));
    expect(button('Always allow')!.disabled).toBe(true);
    await readyToAnswer();
    await type('[aria-label="Times a day"]', '5');
    await act(async () => void most().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
    expect(app.sent).toEqual([]);
    await click('Always allow');
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'always', most: 5 }]);
    expect(button('Always allow')!.disabled).toBe(true);
    expect(button('Back')!.disabled).toBe(true);
    await app.emit(closed('a'));
    await wait(0);
    expect(app.windows.close).toHaveBeenCalled();
  });

  it("says that it is for the person's own goals", async () => {
    await openSecond(kept('phone-a', offered()));
    expect(heading()).toBe('Always allow in your own goals:');
  });

  it('goes back without an answer', async () => {
    const app = await openSecond();
    // It is where the button of the first step was, so a double click must not come back at once.
    expect(button('Back')!.disabled).toBe(true);
    await readyToAnswer();
    await click('Back');
    expect(document.activeElement).toBe(container.querySelector('h1'));
    expect(button('Allow once')!.disabled).toBe(true);
    await readyToAnswer();
    await click('Allow once');
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'once' }]);
  });

  it.each(['', '0', '201', '1.5', '-3', 'many'])('takes only a number from 1 to 200: %j', async (value) => {
    await openSecond();
    await readyToAnswer();
    await type('[aria-label="Times a day"]', value);
    expect(button('Always allow')!.disabled).toBe(true);
    expect(container.textContent).toContain('a number from 1 to 200');
    await type('[aria-label="Times a day"]', ' 200 ');
    expect(button('Always allow')!.disabled).toBe(false);
  });

  it('closes with its question, and when the time is up', async () => {
    const app = await openSecond();
    await app.emit(closed('a', 'cancelled'));
    expect(container.textContent).toContain('The question was cancelled.');
    expect(button('Always allow')!.disabled).toBe(true);
    await wait(1500);
    expect(app.windows.close).toHaveBeenCalled();
    // The next one starts at its own first step.
    await app.emit(offered('b', { seconds: 2 }));
    expect(labels()).toContain('Allow once');
    await readyToAnswer();
    await click('Always allow…');
    await wait(3000);
    expect(container.textContent).toContain('Time is up.');
    expect(button('Always allow')!.disabled).toBe(true);
  });

  it('can be answered again when the engine refuses it, or nothing was sent', async () => {
    const app = await openSecond();
    await readyToAnswer();
    await click('Always allow');
    await app.emitFrom('phone-a', { t: 'error', error: 'bad_message', detail: 'x' });
    expect(alertText()).toBeNull();
    await app.emit({ t: 'error', error: 'bad_message', detail: 'most must be a whole number' });
    expect(alertText()).toContain('This could not be allowed for good.');
    expect(button('Always allow')!.disabled).toBe(false);
    app.transport.send.mockRejectedValueOnce('computer use does not respond');
    await click('Always allow');
    expect(alertText()).toContain('computer use does not respond');
    await click('Back');
    await readyToAnswer();
    await click('Allow once');
    await app.emit({ t: 'error', error: 'bad_message', detail: 'x' });
    expect(alertText()).toContain('Your answer did not count.');
    expect(button('Allow once')!.disabled).toBe(false);
  });

  it('says on the page and outside of it when it could not be kept', async () => {
    const app = await openScreen();
    await app.emit(status('ready'), { t: 'permits_error', about: 'keep', detail: 'disk full' });
    expect(alertText()).toContain('It was allowed once, but could not be kept for later. You will be asked again.');
    expect(alertText()).toContain('disk full');
    expect(app.sendNotification.mock.calls).toEqual([['Allowed only once', 'It could not be kept for later. You will be asked again.']]);
    await click('OK');
    expect(alertText()).toBeNull();
  });
});

describe('Allowed without asking', () => {
  const section = () => container.querySelector<HTMLElement>('[aria-label="Allowed without asking"]');
  const permits: CuEvent = {
    t: 'permits',
    permits: [
      { id: 1, from: 'abcdefgh', name: 'Posting agent', text: `tap "Save" in ${HTML}`, most: 20, today: 3 },
      { id: 4, from: null, name: null, text: 'press ctrl+s in Notes', most: 1, today: 1 },
    ],
  };
  const rows = () => [...section()!.querySelectorAll('li')];

  it('lists who, what and how often, as text, and takes one away', async () => {
    const app = await openScreen();
    await app.emit(status('ready'), permits);
    expect(rows().map((r) => r.querySelector('strong')!.textContent)).toEqual(['Posting agent', 'Your own goals']);
    expect(rows().map((r) => r.querySelector('code')!.textContent)).toEqual([`tap "Save" in ${HTML}`, 'press ctrl+s in Notes']);
    expect(rows().map((r) => r.textContent!.match(/\d+ of \d+ today/)![0])).toEqual(['3 of 20 today', '1 of 1 today']);
    expect(section()!.querySelector('b')).toBeNull();
    app.sent.length = 0;
    const remove = rows()[0]!.querySelector('button')!;
    remove.focus();
    await act(async () => remove.click());
    expect(app.sent).toEqual([{ t: 'permit_remove', id: 1 }]);
    await app.emit({ t: 'permits', permits: [] });
    expect(section()!.textContent).toContain('Nothing yet.');
    expect(document.activeElement).toBe(section());
    app.transport.send.mockRejectedValueOnce('computer use does not respond');
    await app.emit(permits);
    await act(async () => rows()[1]!.querySelector('button')!.click());
    expect(alertText()).toContain('computer use does not respond');
  });

  it('still shows what could not be removed, with its buttons', async () => {
    const app = await openScreen();
    await app.emit(status('ready'), permits);
    const failed: CuEvent = { t: 'permits_error', about: 'remove', id: 4, detail: 'permits.json: Read-only <b>file</b> system' };
    await act(async () => rows()[1]!.querySelector('button')!.click());
    await app.emit(failed, permits);
    expect(rows()).toHaveLength(2);
    expect(section()!.textContent).not.toContain('asked each time');
    expect(rows()[0]!.querySelector('[role="alert"]')).toBeNull();
    expect(rows()[1]!.querySelector('[role="alert"]')!.textContent).toContain('This could not be removed. It is still allowed.');
    expect(rows()[1]!.textContent).toContain('Read-only <b>file</b> system');
    app.sent.length = 0;
    await act(async () => rows()[1]!.querySelector('button')!.click());
    expect(app.sent).toEqual([{ t: 'permit_remove', id: 4 }]);
    expect(section()!.querySelector('[role="alert"]')).toBeNull();
    await app.emit(failed, { t: 'permits', permits: [] });
    expect(section()!.textContent).not.toContain('could not be removed');
  });

  it('asks again for a list that is missing', async () => {
    const app = await openScreen({ phones: [phone('phone-1', { name: 'Brand A' })] });
    const missing: CuEvent = { t: 'permits_error', about: 'list', detail: 'permits.json cannot be read' };
    await app.emitFrom('phone-1', status('ready'), missing);
    app.sent.length = 0;
    await choose('Brand A');
    expect(app.sent).toContainEqual({ t: 'permits' });
    await app.emitFrom('phone-1', permits);
    expect(rows()).toHaveLength(2);
    // Quietly, when nothing runs that could have one.
    await app.emit(status('offline'), { t: 'permits_error', about: 'ended', detail: '' });
    app.transport.send.mockRejectedValue('computer use is not running');
    await choose('This computer');
    expect(app.transport.send).toHaveBeenLastCalledWith('here', { t: 'permits' });
    expect(alertText()).toBeNull();
  });

  it('does not say that nothing counts when it only cannot be shown', async () => {
    const app = await openScreen();
    await app.emit(status('ready'), { t: 'permits_error', about: 'show', detail: 'there are too many permissions to show' });
    expect(section()!.textContent).toContain("This list can't be shown now. What you allowed can still be done without asking.");
    expect(section()!.textContent).toContain('too many permissions');
    expect(section()!.textContent).not.toContain('asked each time');
  });

  it('is there for a phone too, each with its own', async () => {
    const app = await openScreen({ phones: [phone('phone-1', { name: 'Brand A' })] });
    await app.emitFrom('phone-1', status('ready'), permits);
    expect(section()).toBeNull();
    await choose('Brand A');
    expect(rows()).toHaveLength(2);
    // What was used today can be from yesterday.
    expect(app.sent.at(-1)).toEqual({ t: 'permits' });
    expect(app.sentTo.at(-1)).toBe('phone-1');
  });

  it('says when it cannot be shown, and shows nothing without it or when off', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    expect(section()).toBeNull();
    await app.emit(permits, status('offline'), { t: 'permits_error', about: 'ended', detail: '' });
    expect(section()!.textContent).toContain("This list can't be shown while computer use is not running.");
    expect(rows()).toHaveLength(0);
    await app.emit(status('ready'), { t: 'permits_error', about: 'list', detail: 'permits.json cannot be read' });
    expect(section()!.textContent).toContain("This list can't be read. Until that is fixed you are asked each time.");
    expect(section()!.textContent).toContain('permits.json cannot be read');
    act(() => root!.unmount());
    root = null;
    const off = await openScreen({ settings: { enabled: false, apps: ['Notes'] } });
    await off.emit(permits);
    expect(section()).toBeNull();
  });
});

describe('Computer use question windows with several devices', () => {
  it('name the device and answer to it', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('phone-1', approval('a')) });
    expect(container.textContent).toContain('Name of phone-1');
    await readyToAnswer();
    await click('Allow once');
    expect(app.sentTo).toEqual(['phone-1']);

    act(() => root!.unmount());
    const other = await open('cu-needs-you', { prompt: kept('phone-2', need('t', 'takeover')) });
    expect(container.textContent).toContain('Name of phone-2');
    await readyToAnswer();
    await click('Done');
    expect(other.sentTo).toEqual(['phone-2']);
  });

  it('show the question that waited once the first is over, even with the same id', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: kept('here', approval('a')) });
    await readyToAnswer();
    app.windows.getPrompt.mockImplementation(async () => kept('here', approval('a')));
    await app.emitFrom('phone-1', approval('a', { text: 'Second' }));
    expect(container.textContent).toContain('This computer');
    // Nothing that happens on the other device ends this one.
    await app.emitFrom('phone-2', closed('a'));
    expect(button('Allow once')!.disabled).toBe(false);

    app.windows.getPrompt.mockImplementation(async () => kept('phone-1', approval('a', { text: 'Second' })));
    await app.emit(closed('a'));
    await wait(0);
    expect(container.querySelector('h1')!.textContent).toBe('Second');
    expect(container.textContent).toContain('Name of phone-1');
    expect(button('Allow once')!.disabled).toBe(true);
    expect(app.windows.close).not.toHaveBeenCalled();
    await readyToAnswer();
    await click('Allow once');
    expect(app.sentTo).toEqual(['phone-1']);
  });

  it('take nothing without a device or a time', async () => {
    const early = await open('cu-approve', { prompt: { ...kept('here', approval('a')), askedAt: undefined } });
    expect(early.windows.close).toHaveBeenCalledTimes(1);
    act(() => root!.unmount());
    const app = await open('cu-approve', { prompt: approval('a') });
    expect(container.textContent).toContain('No open question.');
    expect(app.windows.close).toHaveBeenCalledTimes(1);
  });
});

describe('createCuDevicesApi', () => {
  it('calls the commands with the names Rust gives their arguments', async () => {
    const phone: CuDevice = { id: 'phone-1', kind: 'phone', name: 'Pixel 7', apps: [], max_steps: 60, max_dollars: 0.25, enabled: true };
    const found = { adb: true, phones: [{ serial: 'A', model: 'Pixel 7', state: 'ready', added: false }] };
    const answers: Record<string, unknown> = { cu_devices: [phone], cu_support: { computer: true, phones: false }, cu_find_phones: found, cu_phone_answers: 'unauthorized', cu_consent: false, cu_add_phone: 'phone-1' };
    const invoke = vi.fn(async (cmd: string) => answers[cmd]);
    const api = createCuDevicesApi(invoke as never);
    expect(await api.list()).toEqual([phone]);
    expect(await api.support()).toEqual({ computer: true, phones: false });
    expect(await api.findPhones()).toEqual(found);
    expect(await api.phoneAnswers('phone-1')).toBe('unauthorized');
    expect(await api.consent('here')).toBe(false);
    await api.giveConsent('phone');
    expect(await api.addPhone('A', 'Pixel 7')).toBe('phone-1');
    await api.change(phone);
    await api.deleteRuns('phone-1');
    await api.remove('phone-1');
    await api.storage.share('phone-1', true);
    await api.storage.chooseShared('phone-1');
    await api.storage.setPhoneFolder('phone-1', 'Unstuck');
    await api.storage.openShared('phone-1');
    await api.storage.copyNow('phone-1');
    await api.storage.mediaConsent();
    await api.storage.giveMediaConsent();
    await api.storage.addMedia('phone-1');
    await api.storage.removeMedia('phone-1', 0, '/photos');
    await api.storage.checkAgain('phone-1');
    expect(invoke.mock.calls).toEqual([
      ['cu_devices'],
      ['cu_support'],
      ['cu_find_phones'],
      ['cu_phone_answers', { device: 'phone-1' }],
      ['cu_consent', { kind: 'here' }],
      ['cu_give_consent', { kind: 'phone' }],
      ['cu_add_phone', { serial: 'A', name: 'Pixel 7' }],
      ['cu_change_device', { device: phone }],
      ['cu_delete_runs', { device: 'phone-1' }],
      ['cu_remove_device', { id: 'phone-1' }],
      ['cu_storage_share', { device: 'phone-1', on: true }],
      ['cu_storage_choose_shared', { device: 'phone-1' }],
      ['cu_storage_phone_folder', { device: 'phone-1', name: 'Unstuck' }],
      ['cu_storage_open_shared', { device: 'phone-1' }],
      ['cu_storage_copy_now', { device: 'phone-1' }],
      ['cu_storage_media_consent'],
      ['cu_storage_give_media_consent'],
      ['cu_storage_add_media', { device: 'phone-1' }],
      ['cu_storage_remove_media', { device: 'phone-1', index: 0, folder: '/photos' }],
      ['cu_storage_check_again', { device: 'phone-1' }],
    ]);
  });
});

describe('Computer use needs-you window', () => {
  it('sends the written answer to a question', async () => {
    vi.useFakeTimers();
    const app = await open('cu-needs-you', { prompt: kept('here', need('q', 'question')) });
    expect(container.querySelector('h1')!.textContent).toBe('Help with q?');
    expect(button('Done')).toBeUndefined();
    expect(button('Send')!.disabled).toBe(true);
    await type('textarea', ' Meeting ');
    expect(button('Send')!.disabled).toBe(true);
    await readyToAnswer();
    await click('Send');
    expect(app.sent).toEqual([{ t: 'needs_you_answer', id: 'q', text: 'Meeting' }]);
    expect(container.querySelector('textarea')!.disabled).toBe(true);
    await app.emit(closed('q'));
    await wait(0);
    expect(app.windows.close.mock.calls).toEqual([['cu-needs-you']]);
  });

  it.each([
    ['Done', 'done'],
    ["I can't", 'cant_solve'],
  ] as const)('%s ends a takeover with %s', async (label, outcome) => {
    vi.useFakeTimers();
    const app = await open('cu-needs-you', { prompt: kept('here', need('t', 'takeover')) });
    expect(container.querySelector('textarea')).toBeNull();
    // Perhaps the second click of a double click on the question before.
    await click(label);
    expect(app.sent).toEqual([]);
    await readyToAnswer();
    await click(label);
    expect(app.sent).toEqual([{ t: 'needs_you_answer', id: 't', outcome }]);
    expect(button(label)!.disabled).toBe(true);
  });

  it('says how it ended and why an answer was not sent', async () => {
    vi.useFakeTimers();
    const app = await open('cu-needs-you', { prompt: kept('here', need('t', 'takeover')) });
    await readyToAnswer();
    app.transport.send.mockRejectedValueOnce(new Error('gone'));
    await click('Done');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('gone');
    await app.emit(closed('t', 'timed_out'));
    expect(container.querySelector('[role="status"]')!.textContent).toContain('Time is up.');
    expect(button('Done')!.disabled).toBe(true);
  });

  it('leaves approvals to the other window', async () => {
    const app = await open('cu-needs-you', { prompt: kept('here', need('q', 'question')) });
    await act(async () => undefined);
    const reads = app.windows.getPrompt.mock.calls.length;
    app.rust.prompt = kept('here', need('q', 'question'));
    await app.emit(approval('a'));
    expect(app.windows.getPrompt.mock.calls.length).toBe(reads);
    expect(container.querySelector('h1')!.textContent).toBe('Help with q?');
  });
});
