import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App, type WindowKind } from '../src/App';
import type { StoredAuthSession } from '../src/auth';
import { createSidecarBridge, type SidecarTransport } from '../src/bridge';
import { createCuHub, type CuDeviceEvent, type CuEvent, type CuHubTransport } from '../src/computer-use';
import { createCuDevicesApi, type CuDevice } from '../src/cu-devices';
import type { CuWindows } from '../src/cu-question';
import { createCuSettingsApi, type CuSettings, type CuSettingsApi } from '../src/cu-settings';
import type { AppToPlan6, Plan6State, Plan6ToApp } from '../src/plan6';
import { createBrowserSettingsStore, DEFAULT_LOCAL_SETTINGS } from '../src/state';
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
    runsFolder: vi.fn(async () => '/data/sh.unstuck.desktop/computer-use/runs'),
  } satisfies CuSettingsApi;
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

const button = (label: string): HTMLButtonElement | undefined =>
  [...container.querySelectorAll('button')].find((b) => b.textContent?.trim() === label);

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
async function open(windowKind: WindowKind, opts: { prompt?: unknown; signedOut?: boolean; settings?: Partial<CuSettings>; prepare?: (settings: ReturnType<typeof fakeSettings>) => void } = {}) {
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
  const auth = createFakeAuth();
  if (!opts.signedOut) {
    auth.status.mockResolvedValue({ mode: 'self-hosted', relayUrl: 'https://relay.example' } as StoredAuthSession);
  }
  const store = createBrowserSettingsStore({ getItem: () => null, setItem: () => undefined } as unknown as Storage);
  store.load = () => ({ ...DEFAULT_LOCAL_SETTINGS, firstRunDone: true });
  await render(
    <App
      bridge={createSidecarBridge(silentSidecar)}
      auth={auth}
      settingsStore={store}
      computerUse={hub}
      cuWindows={windows}
      cuSettings={settings.api}
      windowKind={windowKind}
    />,
  );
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
    /** Like Rust: the kept question changes before the windows hear of it. */
    emit: (...events: CuEvent[]) => emitFrom('here', ...events),
    emitFrom,
  };
}

const goalBox = () => container.querySelector<HTMLInputElement>('input[aria-label="Goal"]')!;

async function openScreen(opts: Parameters<typeof open>[1] = {}) {
  const app = await open('main', opts);
  await act(async () => [...container.querySelectorAll<HTMLButtonElement>('.nav-btn')].find((b) => b.textContent === 'Computer use')!.click());
  return app;
}

describe('Computer use screen', () => {
  it('sends a goal only when the engine is ready and there is one', async () => {
    const app = await openScreen();
    expect(container.textContent).toContain('This computer');
    expect(container.textContent).toContain('Computer use is not running.');
    await type('input[aria-label="Goal"]', 'share the note');
    expect(button('Start')!.disabled).toBe(true);
    await app.emit(status('offline'));
    expect(button('Start')!.disabled).toBe(true);
    await app.emit(status('ready'));
    await type('input[aria-label="Goal"]', '   ');
    expect(button('Start')!.disabled).toBe(true);
    // Enter in the box goes through the form, which a disabled button does not stop everywhere.
    await act(async () => void container.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })));
    expect(app.sent).toEqual([]);
    expect(button('Stop')).toBeUndefined();

    await type('input[aria-label="Goal"]', ' share the note ');
    await click('Start');
    expect(app.sent).toEqual([{ t: 'goal', goal: 'share the note' }]);
    expect(goalBox().value).toBe('');
    // Under way from the moment it is sent, before any status says so.
    expect(goalBox().disabled).toBe(true);
    expect(button('Stop')).toBeDefined();
  });

  it('shows Stop and Pause during a goal, and Resume while paused', async () => {
    const app = await openScreen();
    await app.emit(status('agent', { goal: 'share the note' }));
    expect(goalBox().disabled).toBe(true);
    expect(container.textContent).toContain('share the note');
    await click('Pause');
    await app.emit(status('agent', { goal: 'share the note', paused: true }));
    expect(button('Pause')).toBeUndefined();
    await click('Resume');
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'pause' }, { t: 'resume' }, { t: 'stop_agent' }]);
    await app.emit(result(), status('ready'));
    expect(button('Stop')).toBeUndefined();
    expect(goalBox().disabled).toBe(false);
  });

  it('says why something could not be sent and keeps the goal in the box', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await type('input[aria-label="Goal"]', 'share');
    await click('Start');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('computer use is not running');
    expect(goalBox().value).toBe('share');
    await click('Start');
    expect(container.querySelector('[role="alert"]')).toBeNull();
    app.transport.send.mockRejectedValueOnce(new Error('gone'));
    await click('Stop');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('gone');
  });

  it('lists activity with its time, newest last, as text', async () => {
    const app = await openScreen();
    const at = Date.UTC(2026, 0, 2, 3, 4, 5);
    await app.emit({ t: 'activity', at, text: 'Planned 4 steps' }, { t: 'activity', at: at + 1000, text: HTML });
    const lines = [...container.querySelectorAll('.timeline-item')].map((li) => li.textContent);
    expect(lines).toEqual([
      `Planned 4 steps${new Date(at).toLocaleTimeString()}`,
      `${HTML}${new Date(at + 1000).toLocaleTimeString()}`,
    ]);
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

  it('says from the start where macOS keeps both permissions', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)');
    const app = await openScreen();
    await app.emit({ t: 'error', error: 'device', detail: 'Accessibility: switch it on' });
    const text = container.querySelector('[role="alert"]')!.textContent;
    expect(text).toContain('System Settings › Privacy & Security › Accessibility');
    expect(text).toContain('System Settings › Privacy & Security › Screen Recording');
    expect(text).toContain('Accessibility: switch it on');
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

  it('opens the window for a question of a phone too, and again for the one that waited behind it', async () => {
    const app = await openScreen();
    await app.emitFrom('phone-1', approval('a'));
    await app.emit(approval('a'));
    expect(app.windows.open.mock.calls).toEqual([['cu-approve'], ['cu-approve']]);
    // This page is about this computer.
    expect(container.textContent!.match(/The agent asks you/g)).toHaveLength(1);
    await app.emit(closed('a'), need('n', 'takeover'));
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

  it('shows only this computer', async () => {
    const app = await openScreen();
    await app.emit(status('ready'));
    await app.emitFrom('phone-1', status('agent', { goal: 'on the phone' }), { t: 'activity', at: 1, text: 'phone line' }, result());
    expect(container.textContent).not.toContain('phone');
    expect(container.querySelector('[data-testid="cu-result"]')).toBeNull();
    await type('input[aria-label="Goal"]', 'share');
    await click('Start');
    expect(app.sentTo).toEqual(['here']);
  });

  it('shows the live picture only when asked to, and while the page is open', async () => {
    const app = await openScreen();
    const go = (tab: string) =>
      act(async () => [...container.querySelectorAll<HTMLButtonElement>('.nav-btn')].find((b) => b.textContent === tab)!.click());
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
    await go('Settings');
    expect(app.sent).toEqual([off]);
    await go('Computer use');
    expect(app.sent).toEqual([off, on]);
    await tick('Show live picture');
    expect(app.sent).toEqual([off, on, off]);
    await go('Settings');
    await go('Computer use');
    expect(box('Show live picture')!.checked).toBe(false);
    expect(app.sent).toHaveLength(3);
  });

  it('can be used, and stopped, without an account', async () => {
    const app = await openScreen({ signedOut: true });
    await app.emit(status('agent', { goal: 'share' }));
    expect(container.querySelector('.topbar-title')!.textContent).toContain('Computer use');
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
const NO_PROGRAM = 'Computer use is not part of this build yet.';
const PRIVACY = 'Text and pictures of your screen are sent to the model service you choose.';

/** The settings screen, with the engine running. */
async function openSettings(opts: Parameters<typeof open>[1] = {}) {
  const app = await openScreen(opts);
  await app.emit(status('ready'));
  await click('Open settings');
  return app;
}

describe('Computer use before it is switched on', () => {
  it('says what it does and what is sent, and changes and sends nothing by itself', async () => {
    const app = await openScreen({ settings: {} });
    expect(container.textContent).toContain('works in the apps on this computer');
    expect(container.textContent).toContain(PRIVACY);
    expect(container.textContent).toContain('come without the program');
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
    expect(container.querySelector('h1')!.textContent).toBe('Settings of computer use');
    expect(app.sent).toEqual([]);
    await app.emit(status('ready'));
    expect(app.sent).toEqual([{ t: 'apps' }]);
  });

  it('goes to the goal when an app was ticked before', async () => {
    await openScreen({ settings: { apps: ['Notes'] } });
    await tick('Switch on computer use');
    expect(goalBox()).not.toBeNull();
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
    expect(goalBox().disabled).toBe(true);
    expect(container.textContent).toContain('Tick an app in Settings first.');
    await click('Open settings');
    await app.emit(apps('Notes'));
    await tick('Notes');
    await click('Back');
    expect(goalBox().disabled).toBe(false);
    expect(container.textContent).not.toContain('Tick an app');
  });

  it('offers three ready-made goals while it is empty, and leaves starting to the person', async () => {
    const app = await openScreen();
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
    await type('input[aria-label="Goal"]', 'share');
    expect(button('Start')!.disabled).toBe(true);
    await app.emit(apps('Notes'));
    expect(button('Start')!.disabled).toBe(false);
  });

  it.each(['models', 'settings'] as const)('leads from a %s error to the settings', async (error) => {
    const app = await openScreen();
    await app.emit({ t: 'error', error, detail: 'wrong' });
    await act(async () => container.querySelector<HTMLButtonElement>('[role="alert"] button')!.click());
    expect(container.querySelector('h1')!.textContent).toBe('Settings of computer use');
    expect(container.querySelector('[role="alert"] button')).toBeNull();
  });
});

describe('Computer use settings', () => {
  it('switches off', async () => {
    const app = await openSettings();
    await tick('Switch on computer use');
    expect(app.settings.rust.settings).toMatchObject({ enabled: false, apps: ['Notes'] });
    expect(container.textContent).toContain(PRIVACY);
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
    await click('Open settings');
    expect(container.textContent).toContain('once computer use is running');
    expect(app.sent).toEqual([]);
    await app.emit(status('ready'));
    await click('Back');
    await click('Open settings');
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
    await click('Open settings');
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
    await click('Delete logs and pictures');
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
    const controls = [...container.querySelectorAll<HTMLInputElement | HTMLButtonElement>('.hub-content input, .hub-content button')];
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
    const answers: Record<string, unknown> = { cu_devices: [phone], cu_find_phones: found, cu_phone_consent: false, cu_add_phone: 'phone-1' };
    const invoke = vi.fn(async (cmd: string) => answers[cmd]);
    const api = createCuDevicesApi(invoke as never);
    expect(await api.list()).toEqual([phone]);
    expect(await api.findPhones()).toEqual(found);
    expect(await api.phoneConsent()).toBe(false);
    await api.givePhoneConsent();
    expect(await api.addPhone('A', 'Pixel 7')).toBe('phone-1');
    await api.change(phone);
    await api.deleteRuns('phone-1');
    await api.remove('phone-1');
    expect(invoke.mock.calls).toEqual([
      ['cu_devices'],
      ['cu_find_phones'],
      ['cu_phone_consent'],
      ['cu_give_phone_consent'],
      ['cu_add_phone', { serial: 'A', name: 'Pixel 7' }],
      ['cu_change_device', { device: phone }],
      ['cu_delete_runs', { device: 'phone-1' }],
      ['cu_remove_device', { id: 'phone-1' }],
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
