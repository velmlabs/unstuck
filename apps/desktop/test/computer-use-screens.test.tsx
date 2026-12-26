import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App, type WindowKind } from '../src/App';
import type { StoredAuthSession } from '../src/auth';
import { createSidecarBridge, type SidecarTransport } from '../src/bridge';
import { createCuBridge, type CuEvent, type CuTransport } from '../src/computer-use';
import type { CuWindows } from '../src/cu-question';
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

/** The app in one of its windows, with the engine and Rust's kept question played by the test. */
async function open(windowKind: WindowKind, opts: { prompt?: unknown; signedOut?: boolean; openExternal?: (url: string) => Promise<void> } = {}) {
  const sent: AppToPlan6[] = [];
  let handler: ((event: CuEvent) => void) | null = null;
  const transport = {
    send: vi.fn(async (cmd: AppToPlan6) => void sent.push(cmd)),
    listen: async (h: (event: CuEvent) => void) => {
      handler = h;
      return () => undefined;
    },
  } satisfies CuTransport;
  const bridge = createCuBridge(transport);
  await bridge.start();
  const rust = { prompt: opts.prompt ?? null };
  const windows = {
    open: vi.fn(async () => undefined),
    close: vi.fn(async () => undefined),
    getPrompt: vi.fn(async (): Promise<unknown> => rust.prompt),
  } satisfies CuWindows;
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
      computerUse={bridge}
      cuWindows={windows}
      windowKind={windowKind}
      openExternal={opts.openExternal}
    />,
  );
  return {
    sent,
    transport,
    windows,
    rust,
    /** Like Rust: the kept question changes before the windows hear of it. */
    emit: (...events: CuEvent[]) =>
      act(async () => {
        for (const event of events) {
          if (event.t === 'approve_request' || event.t === 'needs_you') rust.prompt = event;
          if (event.t === 'closed' && (rust.prompt as { id?: string } | null)?.id === event.id) rust.prompt = null;
          handler?.(event);
        }
      }),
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

  it('helps with macOS permissions and opens each settings page', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)');
    const openExternal = vi.fn(async () => undefined);
    const app = await openScreen({ openExternal });
    await app.emit({ t: 'error', error: 'device', detail: 'Accessibility: switch it on' });
    const text = container.querySelector('[role="alert"]')!.textContent;
    expect(text).toContain('Accessibility: switch it on');
    await click('Open Accessibility');
    await click('Open Screen Recording');
    expect(openExternal.mock.calls).toEqual([
      ['x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility'],
      ['x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture'],
    ]);

    openExternal.mockRejectedValueOnce(new Error('not allowed'));
    await click('Open Accessibility');
    expect(container.textContent).toContain('System Settings did not open. Open it yourself');
  });

  it('shows only the reason for a device error elsewhere', async () => {
    const app = await openScreen();
    await app.emit({ t: 'error', error: 'device', detail: 'no screen' });
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('no screen');
    expect(button('Open Accessibility')).toBeUndefined();
  });

  it.each([
    ['models', 'Add a model key in the settings'],
    ['settings', 'settings of computer use'],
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
    expect(app.windows.open.mock.calls).toEqual([['cu-approve'], ['cu-approve']]);

    await app.emit(closed('a'));
    expect(button('Show question')).toBeUndefined();
    await app.emit(need('b', 'takeover'));
    expect(app.windows.open).toHaveBeenLastCalledWith('cu-needs-you');
    await click('Show question');
    expect(app.windows.open).toHaveBeenCalledTimes(4);
    // The question windows close themselves: only they know whether another question came.
    expect(app.windows.close).not.toHaveBeenCalled();
  });

  it('can be used, and stopped, without an account', async () => {
    const app = await openScreen({ signedOut: true });
    await app.emit(status('agent', { goal: 'share' }));
    expect(container.querySelector('.topbar-title')!.textContent).toContain('Computer use');
    await click('Stop');
    expect(app.sent).toEqual([{ t: 'stop_agent' }]);
  });
});

/** Past the moment in which a click may still be meant for something else. */
const readyToAllow = () => wait(800);

describe('Computer use approval window', () => {
  it('shows what is asked as text, with the picture', async () => {
    await open('cu-approve', { prompt: approval('a', { text: HTML }) });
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
    await open('cu-approve', { prompt: approval('a', { picture }) });
    expect(container.querySelector('img')?.getAttribute('src') ?? null).toBe(src);
  });

  it('does not focus the allow button, and Enter allows nothing', async () => {
    const app = await open('cu-approve', { prompt: approval('a') });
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
    const app = await open('cu-approve', { prompt: approval('a') });
    await readyToAllow();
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
    const app = await open('cu-approve', { prompt: approval('a') });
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
    const app = await open('cu-approve', { prompt: approval('a') });
    await readyToAllow();
    await click('Allow once');
    await app.emit(closed('a'), approval('b'));
    expect(container.querySelector('h1')!.textContent).toBe('Allow it to tap "Send b"?');
    await click('Allow once');
    await callAllow();
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'once' }]);
    await readyToAllow();
    await click('Allow once');
    expect(app.sent.slice(1)).toEqual([{ t: 'approve', id: 'b', decision: 'once' }]);
  });

  it('takes "Don\'t allow" at once', async () => {
    const app = await open('cu-approve', { prompt: approval('a') });
    await click("Don't allow");
    expect(app.sent).toEqual([{ t: 'approve', id: 'a', decision: 'deny' }]);
  });

  it('lets the person try again when the answer could not be sent', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: approval('a') });
    await readyToAllow();
    app.transport.send.mockRejectedValueOnce('computer use is not running');
    await click('Allow once');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('computer use is not running');
    expect(button('Allow once')!.disabled).toBe(false);
  });

  it('counts down and ends when the time is up', async () => {
    vi.useFakeTimers();
    await open('cu-approve', { prompt: approval('a', { seconds: 62 }) });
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
    const app = await open('cu-approve', { prompt: approval('a') });
    await readyToAllow();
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
    const app = await open('cu-approve', { prompt: approval('a') });
    await readyToAllow();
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
    const app = await open('cu-approve', { prompt: approval('a') });
    await app.emit(approval('b'), closed('a'));
    await readyToAllow();
    expect(container.querySelector('h1')!.textContent).toBe('Allow it to tap "Send b"?');
    expect(button('Allow once')!.disabled).toBe(false);
    expect(app.windows.close).not.toHaveBeenCalled();
  });

  it('shows a new question under the id of one that ended, as after a restart of the engine', async () => {
    vi.useFakeTimers();
    const app = await open('cu-approve', { prompt: approval('a') });
    await readyToAllow();
    await click('Allow once');
    await app.emit(closed('a', 'cancelled'), approval('a', { text: 'Again?' }));
    await readyToAllow();
    expect(container.querySelector('h1')!.textContent).toBe('Again?');
    expect(button('Allow once')!.disabled).toBe(false);
  });

  it('takes the words from Rust, not from the event', async () => {
    const app = await open('cu-approve', { prompt: approval('a') });
    app.windows.getPrompt.mockResolvedValue(approval('b', { text: 'From Rust' }));
    await app.emit(approval('b', { text: 'From the event' }));
    expect(container.querySelector('h1')!.textContent).toBe('From Rust');
  });

  it('ignores an answer about a question that closed while it was read', async () => {
    const app = await open('cu-approve', { prompt: approval('a') });
    let reply: (v: unknown) => void = () => undefined;
    app.windows.getPrompt.mockReturnValueOnce(new Promise((r) => (reply = r)));
    await app.emit(closed('a'), approval('b'), closed('b'));
    await act(async () => reply(approval('b')));
    expect(container.querySelector('h1')!.textContent).toContain('Send a');
    expect(app.windows.close).toHaveBeenCalled();
  });

  it('closes when it opened too late for its question', async () => {
    const app = await open('cu-approve');
    expect(container.textContent).toContain('No open question.');
    expect(app.windows.close.mock.calls).toEqual([['cu-approve']]);
  });

  it('closes for a prompt of another kind, and stays open when none could be read', async () => {
    const other = await open('cu-approve', { prompt: need('x', 'question') });
    expect(other.windows.close).toHaveBeenCalledTimes(1);
    act(() => root!.unmount());
    const unreadable = await open('cu-approve', { prompt: Promise.reject(new Error('no')) });
    expect(container.textContent).toContain('No open question.');
    expect(unreadable.windows.close).not.toHaveBeenCalled();
  });
});

describe('Computer use needs-you window', () => {
  it('sends the written answer to a question', async () => {
    const app = await open('cu-needs-you', { prompt: need('q', 'question') });
    expect(container.querySelector('h1')!.textContent).toBe('Help with q?');
    expect(button('Done')).toBeUndefined();
    expect(button('Send')!.disabled).toBe(true);
    await type('textarea', ' Meeting ');
    await click('Send');
    expect(app.sent).toEqual([{ t: 'needs_you_answer', id: 'q', text: 'Meeting' }]);
    expect(container.querySelector('textarea')!.disabled).toBe(true);
    await app.emit(closed('q'));
    await vi.waitFor(() => expect(app.windows.close.mock.calls).toEqual([['cu-needs-you']]));
  });

  it.each([
    ['Done', 'done'],
    ["I can't", 'cant_solve'],
  ] as const)('%s ends a takeover with %s', async (label, outcome) => {
    const app = await open('cu-needs-you', { prompt: need('t', 'takeover') });
    expect(container.querySelector('textarea')).toBeNull();
    await click(label);
    expect(app.sent).toEqual([{ t: 'needs_you_answer', id: 't', outcome }]);
    expect(button(label)!.disabled).toBe(true);
  });

  it('says how it ended and why an answer was not sent', async () => {
    const app = await open('cu-needs-you', { prompt: need('t', 'takeover') });
    app.transport.send.mockRejectedValueOnce(new Error('gone'));
    await click('Done');
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('gone');
    await app.emit(closed('t', 'timed_out'));
    expect(container.querySelector('[role="status"]')!.textContent).toContain('Time is up.');
    expect(button('Done')!.disabled).toBe(true);
  });

  it('leaves approvals to the other window', async () => {
    const app = await open('cu-needs-you', { prompt: need('q', 'question') });
    await act(async () => undefined);
    const reads = app.windows.getPrompt.mock.calls.length;
    app.rust.prompt = need('q', 'question');
    await app.emit(approval('a'));
    expect(app.windows.getPrompt.mock.calls.length).toBe(reads);
    expect(container.querySelector('h1')!.textContent).toBe('Help with q?');
  });
});
