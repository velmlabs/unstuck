import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createCuHub, createCuState, createCuTransport, reduceCuEvent, type CuHub } from '../src/computer-use';
import { createCuDevicesApi, type CuDevice, type CuStorage } from '../src/cu-devices';
import { createCuSettingsApi } from '../src/cu-settings';
import { LiveDevices } from '../src/screens/LiveDevices';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

type Shared = NonNullable<CuStorage['shared']>;
type Media = CuStorage['media'][number];
type Args = Record<string, unknown>;

const HERE = '/home/robin/Unstuck/Pixel 7/Unstuck';
const PICTURES = '/home/robin/Pictures/Products';
const shared = (more: Partial<Shared> = {}): Shared => ({ on: true, here: HERE, on_phone: 'Unstuck', cloud: null, cloud_maybe: false, problem: null, ...more });
const media = (folder: string, more: Partial<Media> = {}): Media => ({ folder, cloud: null, cloud_maybe: false, problem: null, ...more });
const files = (state: string, more: Args = {}) => ({
  t: 'files',
  state,
  at: Date.now(),
  to_phone: 0,
  from_phone: 0,
  kept_both: 0,
  may_return: false,
  skipped: [],
  detail: '',
  ...more,
});
const status = (state: string, goal: string | null = null) => ({
  t: 'status',
  protocol: 1,
  state,
  platform: 'android',
  goal,
  paused: false,
  watching: false,
  takeover: false,
});
const SETTINGS = {
  enabled: true,
  apps: [],
  max_steps: 60,
  max_dollars: 0.25,
  planner: { url: 'https://api.example', model: 'planner', key_env: 'KEY', price_in: 1 },
  quick: { url: 'https://api.example', model: 'quick', key_env: 'KEY', price_in: 1 },
};
const device = (id: string, name: string, storage: CuStorage | undefined): CuDevice => ({
  id,
  kind: storage ? 'phone' : 'here',
  name,
  apps: ['Photos'],
  max_steps: 60,
  max_dollars: 0.25,
  enabled: true,
  ...(storage && { storage }),
});

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
  for (const how of ['log', 'warn', 'error', 'info', 'debug'] as const) vi.spyOn(console, how);
});

afterEach(() => {
  // Errors of Rust can hold paths.
  for (const how of ['log', 'warn', 'error', 'info', 'debug'] as const) expect(console[how]).not.toHaveBeenCalled();
  act(() => root.unmount());
  container.remove();
  sessionStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** The Devices page over stand-ins for the commands of Rust, with the phone open. */
async function open(storage: CuStorage = { shared: null, media: [] }, { view = 'settings', consent = true } = {}) {
  const rust = {
    devices: [device('here', 'This computer', undefined), device('phone-a', 'Pixel 7', storage)],
    /** What the next call of a command does instead. */
    answers: {} as Record<string, (args: Args) => unknown>,
    consent,
  };
  const phone = () => rust.devices[1]!;
  const calls: [string, Args][] = [];
  let hear: (event: { payload: unknown }) => void = () => undefined;
  const invoke = vi.fn(async (cmd: string, args: Args = {}): Promise<unknown> => {
    calls.push([cmd, structuredClone(args)]);
    const answer = rust.answers[cmd];
    if (answer) return answer(args);
    switch (cmd) {
      case 'cu_devices':
        return structuredClone(rust.devices);
      case 'cu_change_device': {
        const next = args.device as CuDevice;
        rust.devices = rust.devices.map((d) => (d.id === next.id ? { ...next, storage: d.storage } : d));
        return undefined;
      }
      case 'cu_support':
        return { computer: true, phones: true };
      case 'cu_get_settings':
        return SETTINGS;
      case 'cu_snapshot':
        return [];
      case 'cu_storage_media_consent':
        return rust.consent;
      case 'cu_storage_give_media_consent':
        rust.consent = true;
        return undefined;
      default:
        return cmd.startsWith('cu_storage_') || cmd === 'cu_consent' ? true : undefined;
    }
  });
  const deps = {
    invoke: invoke as never,
    listen: async (_: string, handler: typeof hear) => {
      hear = handler;
      return () => undefined;
    },
  };
  const hub: CuHub = createCuHub(createCuTransport(deps as never));
  await hub.start();
  const api = createCuSettingsApi(deps.invoke, async () => '/data/runs');
  sessionStorage.setItem('cu-device', 'phone-a');
  const devicesApi = createCuDevicesApi(deps.invoke);
  const showDevices = () =>
    act(async () =>
      root.render(
        <LiveDevices
          hub={hub}
          settingsApi={api}
          devicesApi={devicesApi}
          onShowQuestion={() => undefined}
          onOpenLink={() => undefined}
          drafts={new Map()}
        />,
      ),
    );
  /** To another page of the app. */
  const leave = () => act(async () => root.render(null));
  await showDevices();
  const emit = (...events: object[]) => act(async () => events.forEach((event) => hear({ payload: { ...event, device: 'phone-a' } })));
  if (view === 'settings') await click('Settings');
  calls.length = 0;
  /** What was asked of Rust, without what only reads. */
  const asked = (...cmds: string[]) => calls.filter(([cmd]) => (cmds.length ? cmds.includes(cmd) : /^cu_(storage_|change|send)/.test(cmd)));
  return { rust, phone, calls, asked, emit, leave, showDevices };
}

const section = () => container.querySelector<HTMLElement>('section[aria-label="Storage"]')!;
const part = (name: string) => section().querySelector<HTMLElement>(`[role="group"][aria-label="${name}"]`)!;
const sharedPart = () => part('Shared folder');
const mediaPart = () => part('Media folders');
const toggle = () => sharedPart().querySelector<HTMLInputElement>('[role="switch"]')!;
const named = (label: string, within: Element = container) =>
  [...within.querySelectorAll('button')].filter((b) => (b.getAttribute('aria-label') ?? b.textContent) === label || b.textContent === label);
async function click(label: string, within?: Element) {
  const [button] = named(label, within);
  expect(button, label).toBeDefined();
  await act(async () => {
    button!.focus();
    button!.click();
  });
}
const alertIn = (el: Element) => el.querySelector('[role="alert"]')?.textContent;
const isFree = (label: string) => named(label, section()).some((button) => !button.disabled);
const copyNow = () => named('Copy now', section())[0]!;
const said = () => sharedPart().querySelector('[role="status"]')!.textContent;
const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
async function write(selector: string, value: string) {
  const el = container.querySelector<HTMLInputElement>(selector)!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
  });
}
const NAME = 'input[aria-label="Folder on the phone"]';
const COPIES = 'Files are copied before and after each goal. Nothing is deleted. Up to 500 MB each.';
const READERS = 'Every app on the phone that may read its storage can read these files.';
const MAY_RETURN = 'Files you deleted on one side may come back once.';
const QUESTION =
  'The agent may choose photos and videos from your media folders. When a goal needs one, small versions of the newest 100, with their names and dates, are sent to Cloudflare. So are larger versions of those that could fit, and of a video several moments. The name, the date and a description of what is chosen are sent to Cloudflare and TypeSafe. Your files are only read. Cloudflare and TypeSafe are the model services by default; Settings shows yours.';

describe('Storage of a phone', () => {
  it('says in the guide what is sent, in the same words', () => {
    const guide = readFileSync('../../docs/computer-use.md', 'utf8');
    expect(guide).toContain(QUESTION);
    expect(guide).not.toMatch(/the path of the folder (is sent|goes) to Cloudflare/);
    expect(guide).toContain('the next copy goes on from there');
    expect(guide).not.toContain('may not have all of it');
    expect(guide).toContain('may come back once');
    // The engine has no way around it, so the person has to know.
    expect(guide).toContain('Changing only the capitals of a name stops that file from being copied');
  });

  it('is there for a phone, with both parts off, and not for this computer', async () => {
    await open();
    expect(toggle().checked).toBe(false);
    expect(section().querySelector('.storage-path')).toBeNull();
    expect(named('Copy now')).toEqual([]);
    expect(named('Add folder', mediaPart())).toHaveLength(1);
    await act(async () => container.querySelector<HTMLButtonElement>('.device-card')!.click());
    await click('Settings');
    expect(container.textContent).toContain('Settings of This computer');
    expect(section()).toBeNull();
    expect(container.textContent).not.toMatch(/storage|shared folder|media folder/i);
  });

  it('shows both folders and what happens with them when it is on', async () => {
    const app = await open();
    app.rust.answers.cu_storage_share = () => {
      app.phone().storage!.shared = shared();
      return true;
    };
    await act(async () => toggle().click());
    expect(app.asked()).toEqual([['cu_storage_share', { device: 'phone-a', on: true }]]);
    expect(app.asked('cu_devices')).toHaveLength(1);
    expect(toggle().checked).toBe(true);
    const text = sharedPart().textContent!;
    for (const expected of ['On this computer', HERE, 'On the phone', COPIES, READERS]) expect(text).toContain(expected);
    expect(named('Change', sharedPart())).toHaveLength(2);
    expect(named('Open', sharedPart())).toHaveLength(1);
    expect(named('Copy now', sharedPart())).toHaveLength(1);

    app.rust.answers.cu_storage_share = () => {
      app.phone().storage!.shared!.on = false;
      return true;
    };
    await act(async () => toggle().click());
    expect(app.asked().at(-1)).toEqual(['cu_storage_share', { device: 'phone-a', on: false }]);
    expect(toggle().checked).toBe(false);
    // Another folder can still be chosen: this one may be the reason why it cannot be turned on.
    expect(named('Change', sharedPart())).toHaveLength(2);
    expect(named('Copy now')).toEqual([]);
  });

  it('goes back to what is stored when the person did not want it', async () => {
    const app = await open();
    app.rust.answers.cu_storage_share = app.rust.answers.cu_storage_choose_shared = app.rust.answers.cu_storage_phone_folder = () => false;
    await act(async () => {
      toggle().focus();
      toggle().click();
    });
    expect(toggle().checked).toBe(false);
    expect(alertIn(section())).toBeUndefined();
    expect(document.activeElement).toBe(toggle());

    app.phone().storage!.shared = shared();
    await click('Add folder');
    expect(toggle().checked).toBe(true);
    await click('Change the folder on this computer');
    expect(sharedPart().textContent).toContain(HERE);
    await click('Change the folder on the phone');
    await write(NAME, 'Cloudy');
    await click('Save');
    expect(app.asked().at(-1)).toEqual(['cu_storage_phone_folder', { device: 'phone-a', name: 'Cloudy' }]);
    expect(container.querySelector(NAME)).toBeNull();
    expect(sharedPart().textContent).not.toContain('Cloudy');
    expect(alertIn(section())).toBeUndefined();
  });

  it('says beside the control why Rust refused, and lets the person choose another folder', async () => {
    const app = await open();
    app.rust.answers.cu_storage_share = () => Promise.reject('Another phone uses this folder.');
    await act(async () => toggle().click());
    expect(alertIn(sharedPart())).toBe('Another phone uses this folder.');
    expect(alertIn(mediaPart())).toBeUndefined();
    expect(toggle().checked).toBe(false);
    app.rust.answers.cu_storage_choose_shared = () => {
      app.phone().storage!.shared = shared({ on: false, here: '/home/robin/Phone/Unstuck' });
      return true;
    };
    await click('Choose another folder');
    expect(app.asked().at(-1)).toEqual(['cu_storage_choose_shared', { device: 'phone-a' }]);
    expect(alertIn(sharedPart())).toBeUndefined();
    expect(sharedPart().textContent).toContain('/home/robin/Phone/Unstuck');
    expect(named('Choose another folder')).toEqual([]);

    app.rust.answers.cu_storage_open_shared = () => Promise.reject(new Error('The folder could not be opened.'));
    await click('Open');
    expect(app.asked().at(-1)).toEqual(['cu_storage_open_shared', { device: 'phone-a' }]);
    expect(alertIn(sharedPart())).toBe('The folder could not be opened.');
  });

  it('changes the name of the folder on the phone in its place', async () => {
    const app = await open({ shared: shared(), media: [] });
    await click('Change the folder on the phone');
    const box = () => container.querySelector<HTMLInputElement>(NAME);
    expect(document.activeElement).toBe(box());
    expect(box()!.value).toBe('Unstuck');
    const press = (key: string) => act(async () => void box()!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true })));
    await press('a');
    await press('Escape');
    expect(box()).toBeNull();
    expect(document.activeElement).toBe(named('Change the folder on the phone')[0]);
    await click('Change the folder on the phone');
    await click('Cancel');
    expect(box()).toBeNull();

    await click('Change the folder on the phone');
    await write(NAME, '   ');
    expect(named('Save')[0]!.disabled).toBe(true);
    await write(NAME, '../x');
    app.rust.answers.cu_storage_phone_folder = () => Promise.reject('The folder on the phone can have plain letters.');
    await click('Save');
    expect(alertIn(sharedPart())).toBe('The folder on the phone can have plain letters.');
    expect(box()!.value).toBe('../x');
    app.rust.answers.cu_storage_phone_folder = ({ name }) => {
      app.phone().storage!.shared = shared({ on_phone: String(name) });
      return true;
    };
    await write(NAME, ' DCIM/Work ');
    await click('Save');
    expect(app.asked().at(-1)).toEqual(['cu_storage_phone_folder', { device: 'phone-a', name: 'DCIM/Work' }]);
    expect(box()).toBeNull();
    expect(alertIn(sharedPart())).toBeUndefined();
    expect(sharedPart().textContent).toContain('DCIM/Work');
    expect(document.activeElement).toBe(named('Change the folder on the phone')[0]);
  });

  it('says when files were copied last, and how many', async () => {
    const app = await open({ shared: shared(), media: [] });
    expect(said()).toBe('');
    const at = Date.now();
    for (const [to_phone, from_phone, expected] of [
      [3, 1, '3 files to the phone, 1 from it'],
      [1, 0, '1 file to the phone'],
      [0, 1, '1 file from the phone'],
      [0, 2, '2 files from the phone'],
      [0, 0, 'nothing was new'],
    ] as const) {
      await app.emit(files('done', { at, to_phone, from_phone }));
      expect(said()).toBe(`Last copied ${time(at)}: ${expected}`);
    }
    // Something was new then.
    await app.emit(files('done', { at, skipped: ['Unstuck/a: it did not arrive whole'] }));
    expect(said()).toBe(`Last copied ${time(at)}: no file was copied`);
    await app.emit(files('done', { at, to_phone: 2, skipped: ['Unstuck/a: it did not arrive whole'] }));
    expect(said()).toBe(`Last copied ${time(at)}: 2 files to the phone`);
    for (const skipped of [[], ['Unstuck/a: it did not arrive whole']]) {
      await app.emit(files('done', { at, kept_both: 1, skipped }));
      expect(said()).toBe(`Last copied ${time(at)}`);
    }
    await app.emit(files('done', { at, kept_both: 1 }));
    expect(sharedPart().textContent).toContain('1 file was different on each side. Both versions were kept.');
    expect(container.textContent).not.toContain(MAY_RETURN);
    await app.emit(files('failed', { at, may_return: true }));
    expect(sharedPart().textContent).toContain(MAY_RETURN);
    await app.emit(files('done', { at, may_return: true }));
    expect(sharedPart().textContent).toContain(MAY_RETURN);
    await app.emit(files('done', { at, kept_both: 2 }));
    expect(sharedPart().textContent).toContain('2 files were different on each side. Both versions were kept.');
    // The app can be open for days.
    const old = new Date(2026, 0, 5, 14, 5).getTime();
    await app.emit(files('done', { at: old }));
    expect(said()).toBe(`Last copied ${new Date(old).toLocaleDateString([], { day: 'numeric', month: 'short' })}, ${time(old)}: nothing was new`);
    await app.emit(files('none'));
    expect(said()).toBe('');
    expect(sharedPart().textContent).not.toContain('changed on both sides');
  });

  it('counts the files that were left out, and lists them behind "Show"', async () => {
    const app = await open({ shared: shared(), media: [] });
    await app.emit(files('done', { skipped: ['Unstuck/we:ird: its name does not work on every system'] }));
    expect(sharedPart().textContent).toContain('1 file was left out.');
    expect(sharedPart().textContent).not.toContain('we:ird');
    expect(named('Show')[0]!.getAttribute('aria-expanded')).toBe('false');
    await click('Show');
    expect(sharedPart().querySelector('li')!.textContent).toContain('we:ird');
    expect(named('Hide')[0]!.getAttribute('aria-expanded')).toBe('true');
    await click('Hide');
    expect(sharedPart().querySelector('li')).toBeNull();
    // Rust names 100 of them and counts the rest.
    const many = [...Array.from({ length: 100 }, (_, i) => `a${i}: too large`), 'and 7 more'];
    await app.emit(files('done', { skipped: many }));
    expect(sharedPart().textContent).toContain('107 files were left out.');
  });

  it('copies now, with a Stop that a second click does not press', async () => {
    vi.useFakeTimers({ toFake: ['performance'] });
    const app = await open({ shared: shared(), media: [] });
    await click('Copy now');
    expect(app.asked()).toEqual([['cu_storage_copy_now', { device: 'phone-a' }]]);
    await app.emit(files('copying'));
    expect(said()).toMatch(/^Copying files since .+…$/);
    expect(named('Copy now')).toEqual([]);
    // It has the place of the button that was pressed, and so the focus.
    expect(document.activeElement).toBe(named('Stop', section())[0]);
    await click('Stop', section());
    expect(app.asked('cu_send')).toEqual([]);
    vi.advanceTimersByTime(1000);
    app.rust.answers.cu_send = () => Promise.reject('computer use is not running');
    await click('Stop', section());
    expect(app.asked('cu_send')).toEqual([['cu_send', { device: 'phone-a', cmd: { t: 'stop_copy' } }]]);
    expect(alertIn(sharedPart())).toBe('computer use is not running');
    await app.emit(files('failed', { detail: 'Copying was stopped.' }));
    expect(said()).toBe('Copying was stopped. Some files may not have been copied.');
    // It was about the copy that is over.
    expect(alertIn(sharedPart())).toBeUndefined();
    vi.advanceTimersByTime(1000);
    app.rust.answers.cu_storage_copy_now = () => Promise.reject('Switch this phone on first.');
    await click('Copy now');
    expect(alertIn(sharedPart())).toBe('Switch this phone on first.');
    expect(isFree('Copy now')).toBe(true);
  });

  it('says since when it copies, and that it still does', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    const app = await open({ shared: shared(), media: [] });
    const at = Date.now();
    const later = (minutes: number) => act(async () => void vi.advanceTimersByTime(minutes * 60_000));
    await app.emit(files('copying', { at }));
    expect(said()).toBe(`Copying files since ${time(at)}…`);
    expect(sharedPart().textContent).not.toContain('Still running');
    await later(1);
    expect(sharedPart().textContent).toContain('Still running after 1 minute.');
    await later(2);
    expect(sharedPart().textContent).toContain('Still running after 3 minutes.');
    // The next one starts anew.
    await app.emit(files('done'), files('copying'));
    expect(sharedPart().textContent).not.toContain('Still running');
    await app.emit(files('done'));
    await later(2);
    expect(sharedPart().textContent).not.toContain('Still running');
  });

  it('does not copy again when Stop is clicked twice, or just as the copy ends', async () => {
    vi.useFakeTimers({ toFake: ['performance'] });
    const app = await open({ shared: shared(), media: [] });
    const copies = () => app.asked('cu_storage_copy_now').length;
    await app.emit(files('copying'));
    vi.advanceTimersByTime(5000);
    await click('Stop', section());
    vi.advanceTimersByTime(100);
    await app.emit(files('failed', { detail: 'Copying was stopped.' }));
    vi.advanceTimersByTime(100);
    await click('Copy now');
    expect(copies()).toBe(0);
    // A click that was meant for the Stop of a copy that has just ended.
    await app.emit(files('copying'));
    vi.advanceTimersByTime(5000);
    await app.emit(files('done'));
    vi.advanceTimersByTime(700);
    await click('Copy now');
    expect(copies()).toBe(0);
    vi.advanceTimersByTime(101);
    await click('Copy now');
    expect(copies()).toBe(1);
  });

  it('ends the goal and not the copy when the Stop is for a goal', async () => {
    const app = await open({ shared: shared(), media: [] });
    await app.emit(status('ready', 'post it'), files('copying'));
    await click('Stop', section());
    expect(app.asked('cu_send')).toEqual([['cu_send', { device: 'phone-a', cmd: { t: 'stop_agent' } }]]);
  });

  it('waits for the first word about a copy before the next one can be asked for', async () => {
    vi.useFakeTimers({ toFake: ['performance', 'setTimeout', 'clearTimeout'] });
    const app = await open({ shared: shared(), media: [] });
    await app.emit(files('done'));
    vi.advanceTimersByTime(1000);
    const pass = (ms: number) => act(async () => void vi.advanceTimersByTime(ms));
    await click('Copy now');
    // Rust looks at the folders first, which can take seconds.
    expect(copyNow().disabled).toBe(true);
    expect(toggle().disabled).toBe(true);
    expect(said()).toBe('Looking at the folders…');
    await pass(5000);
    expect(copyNow().disabled).toBe(true);
    await app.emit(files('copying'), files('done'));
    expect(copyNow().disabled).toBe(false);
    // The time of the first one is over by then, and does not count for the next.
    await pass(1000);
    await click('Copy now');
    await pass(19_000);
    expect(copyNow().disabled).toBe(true);
    // No word at all.
    await pass(1000);
    expect(copyNow().disabled).toBe(false);
    expect(said()).toContain('Last copied');
  });

  it.each(['Wait until the agent is done.', 'Wait until the files are copied.'])('forgets "%s" when that is over', async (why) => {
    const app = await open({ shared: shared(), media: [] });
    app.rust.answers.cu_storage_choose_shared = () => Promise.reject(why);
    const refuse = async () => {
      await click('Change the folder on this computer');
      expect(alertIn(sharedPart())).toBe(why);
    };
    await refuse();
    await app.emit(files('copying'), files('done'));
    expect(alertIn(sharedPart())).toBeUndefined();
    await refuse();
    await app.emit(status('agent', 'post it'));
    expect(alertIn(sharedPart())).toBe(why);
    await app.emit({ t: 'result', ok: true, confirmed: true, cancelled: false, text: 'Done', seconds: 1, dollars: 0 }, status('ready'));
    expect(alertIn(sharedPart())).toBeUndefined();
    // Another reason still counts.
    app.rust.answers.cu_storage_choose_shared = () => Promise.reject('Another phone uses this folder.');
    await click('Change the folder on this computer');
    await app.emit(files('copying'), files('done'));
    expect(alertIn(sharedPart())).toBe('Another phone uses this folder.');
  });

  it.each(['the settings', 'the devices'])('remembers what is under way when the person leaves %s', async (page) => {
    const app = await open({ shared: shared(), media: [] });
    let refuse: (why: string) => void = () => undefined;
    app.rust.answers.cu_storage_choose_shared = () => new Promise((_, reject) => (refuse = reject));
    await click('Change the folder on this computer');
    const away = page === 'the settings' ? () => click('Back') : app.leave;
    const back = async () => {
      if (page === 'the devices') await app.showDevices();
      await click('Settings');
    };
    await away();
    await back();
    // The window of the system is still open.
    expect(toggle().disabled).toBe(true);
    await away();
    await act(async () => refuse('Another phone uses this folder.'));
    await back();
    expect(alertIn(sharedPart())).toBe('Another phone uses this folder.');
    expect(toggle().disabled).toBe(false);
    // It has been read.
    await away();
    await back();
    expect(alertIn(section())).toBeUndefined();
  });

  it('shows what was chosen after the person came back', async () => {
    const app = await open({ shared: shared(), media: [] });
    let choose: () => void = () => undefined;
    app.rust.answers.cu_storage_choose_shared = () =>
      new Promise((resolve) => {
        choose = () => {
          app.phone().storage!.shared = shared({ here: '/home/robin/Phone/Unstuck' });
          resolve(true);
        };
      });
    await click('Change the folder on this computer');
    await click('Back');
    await click('Settings');
    await act(async () => choose());
    expect(sharedPart().textContent).toContain('/home/robin/Phone/Unstuck');
    expect(toggle().disabled).toBe(false);
  });

  it('lets long names wrap in what it says', async () => {
    const long = `The folder /home/robin/${'x'.repeat(200)} is not there.`;
    const app = await open({ shared: shared({ problem: long }), media: [media(PICTURES, { problem: long })] });
    await app.emit(files('failed', { detail: `${long} Look.` }));
    const holders = [...section().querySelectorAll('*')].filter((el) => [...el.childNodes].some((node) => node.nodeType === 3 && node.textContent!.includes(long)));
    expect(holders).toHaveLength(3);
    for (const el of holders) expect(el.closest('.cu-text'), el.outerHTML).not.toBeNull();
  });

  it('looks at the folders again after each copy, and says a problem once', async () => {
    const app = await open({ shared: shared(), media: [] });
    const problem = 'The folder is not there. Is its drive connected?';
    app.phone().storage!.shared!.problem = problem;
    await app.emit(files('copying'));
    expect(app.asked('cu_devices')).toHaveLength(0);
    await app.emit(files('failed', { detail: problem }));
    expect(app.asked('cu_devices')).toHaveLength(1);
    expect(sharedPart().textContent!.split(problem)).toHaveLength(2);
    expect(said()).toBe('Not all files were copied.');
    app.phone().storage!.shared!.problem = null;
    await app.emit(files('copying'), files('done'));
    expect(sharedPart().textContent).not.toContain(problem);
  });

  it('asks once before the first media folder', async () => {
    const app = await open(undefined, { consent: false });
    const question = () => mediaPart().querySelector<HTMLElement>('[role="group"]');
    await click('Add folder');
    expect(question()!.textContent).toContain(QUESTION);
    expect(document.activeElement).toBe(question());
    expect(app.asked('cu_storage_add_media', 'cu_storage_give_media_consent')).toEqual([]);
    await click('Cancel');
    expect(question()).toBeNull();
    expect(mediaPart().textContent).toContain(QUESTION);
    expect(document.activeElement).toBe(named('Add folder')[0]);
    await click('Add folder');
    await act(async () => void question()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true })));
    expect(question()).not.toBeNull();
    await act(async () => void question()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    expect(question()).toBeNull();
    expect(app.rust.consent).toBe(false);

    await click('Add folder');
    app.calls.length = 0;
    app.rust.answers.cu_storage_add_media = () => {
      app.phone().storage!.media.push(media(PICTURES));
      return true;
    };
    await click('Agree and choose');
    expect(app.asked()).toEqual([
      ['cu_storage_give_media_consent', {}],
      ['cu_storage_add_media', { device: 'phone-a' }],
    ]);
    expect(question()).toBeNull();
    expect(mediaPart().textContent).toContain(PICTURES);
    expect(document.activeElement).toBe(named('Add folder')[0]);

    app.calls.length = 0;
    app.rust.answers.cu_storage_add_media = () => false;
    await click('Add folder');
    expect(app.asked().map(([cmd]) => cmd)).toEqual(['cu_storage_media_consent', 'cu_storage_add_media']);
    expect(question()).toBeNull();
    app.rust.answers.cu_storage_media_consent = () => Promise.reject('The list of phones could not be read.');
    await click('Add folder');
    expect(alertIn(mediaPart())).toBe('The list of phones could not be read.');
    expect(alertIn(sharedPart())).toBeUndefined();
  });

  it('removes the media folder that is shown there, and says when the list has changed', async () => {
    const app = await open({ shared: null, media: [media('/home/robin/A'), media(PICTURES), media('/home/robin/Z')] });
    app.rust.answers.cu_storage_remove_media = ({ index }) => void app.phone().storage!.media.splice(Number(index), 1);
    await click(`Remove ${PICTURES}`);
    expect(app.asked()).toEqual([['cu_storage_remove_media', { device: 'phone-a', index: 1, folder: PICTURES }]]);
    expect(mediaPart().querySelectorAll('li')).toHaveLength(2);
    // The focus stays near.
    expect(document.activeElement).toBe(named('Remove /home/robin/Z')[0]);
    await click('Remove /home/robin/Z');
    expect(document.activeElement).toBe(named('Remove /home/robin/A')[0]);
    app.rust.answers.cu_storage_remove_media = () => Promise.reject('The list of phones could not be written.');
    await click('Remove /home/robin/A');
    expect(alertIn(mediaPart().querySelector('li')!)).toBe('The list of phones could not be written.');
    expect(document.activeElement).toBe(named('Remove /home/robin/A')[0]);
    app.rust.answers.cu_storage_remove_media = () => {
      app.phone().storage!.media = [];
      return Promise.reject('This folder is not in the list any more.');
    };
    await click('Remove /home/robin/A');
    // It is not there any more, so there is no other place.
    expect(alertIn(mediaPart())).toBe('This folder is not in the list any more.');
    expect(mediaPart().querySelectorAll('li')).toHaveLength(0);
    expect(document.activeElement).toBe(named('Add folder')[0]);
  });

  it('says beside a folder what is wrong with it, and looks again', async () => {
    const gone = 'The folder is not there. Is its drive connected?';
    const app = await open({ shared: shared({ problem: 'Another phone uses this folder.' }), media: [media(PICTURES), media('/media/robin/Card', { problem: gone })] });
    expect(sharedPart().textContent).toContain('Another phone uses this folder.');
    const [fine, missing] = mediaPart().querySelectorAll('li');
    expect(fine!.textContent).not.toContain(gone);
    expect(named('Check again', fine)).toEqual([]);
    expect(missing!.textContent).toContain(gone);
    app.rust.answers.cu_storage_check_again = () => false;
    await click('Check again', missing);
    expect(app.asked()).toEqual([['cu_storage_check_again', { device: 'phone-a' }]]);
    expect(app.asked('cu_devices')).toHaveLength(1);
    // Nothing else would tell that anything happened.
    const result = (li: Element) => li.querySelector('[role="status"]')!.textContent;
    expect(result(fine!)).toBe('');
    const check = `Check again: /media/robin/Card`;
    expect(document.activeElement).toBe(named(check)[0]);
    app.rust.answers.cu_storage_check_again = () => Promise.reject('Try it once more.');
    await click(check);
    expect(alertIn(missing!)).toBe('Try it once more.');
    expect(alertIn(fine!)).toBeUndefined();
    app.rust.answers.cu_storage_check_again = () => false;
    await click(check);
    expect(alertIn(missing!)).toBeUndefined();
    expect(result(missing!)).toBe('Checked again. The folder still cannot be used.');
    app.rust.answers.cu_storage_check_again = () => {
      app.phone().storage!.media[1]!.problem = null;
      return true;
    };
    await click('Check again');
    expect(mediaPart().textContent).not.toContain(gone);
    expect(result(missing!)).toBe('The folder can be used now.');
    expect(document.activeElement).toBe(named('Remove /media/robin/Card')[0]);
  });

  it('says for as long as a folder is used that a cloud service keeps it', async () => {
    await open({
      shared: shared({ cloud: 'Dropbox' }),
      media: [media('/a', { cloud: 'OneDrive' }), media('/b', { cloud: 'iCloud Drive', cloud_maybe: true }), media('/c')],
    });
    expect(sharedPart().textContent).toContain('In Dropbox: what arrives here is uploaded there too.');
    const notes = [...mediaPart().querySelectorAll('li')].map((li) => li.querySelector('.storage-note')!.textContent);
    expect(notes).toEqual(['In OneDrive.', 'May be in iCloud Drive.', '']);
  });

  it('says so too when the shared folder is only likely in a cloud', async () => {
    await open({ shared: shared({ cloud: 'a cloud service', cloud_maybe: true }), media: [] });
    expect(sharedPart().textContent).toContain('May be in a cloud service: what arrives here is uploaded there too.');
  });

  it('cuts a long path in the middle, and keeps all of it in the title', async () => {
    const long = `/home/robin/${'Projects and clients/'.repeat(8)}Unstuck`;
    const name = 'x'.repeat(90);
    await open({ shared: shared({ here: long }), media: [media(`C:\\Users\\robin\\${name}`), media('/a')] });
    const paths = [...section().querySelectorAll<HTMLElement>('.storage-path')];
    expect(paths.map((path) => path.title)).toEqual([long, 'Unstuck', `C:\\Users\\robin\\${name}`, '/a']);
    // The styles cut the end of the first half only.
    const halves = paths.map((path) => [...path.children].map((half) => half.textContent!));
    expect(halves.map((half) => half.join(''))).toEqual(paths.map((path) => path.title));
    expect(halves[0]![1]).toBe('/Unstuck');
    expect(halves[2]![1]).toBe('x'.repeat(20));
    expect(halves[3]).toEqual(['', '/a']);
  });

  it.each([
    ['a goal', status('agent', 'post it'), 'Wait until the agent is done.'],
    ['a copy', files('copying'), 'Wait until the files are copied.'],
  ])('can only be stopped during %s', async (_what, event, reason) => {
    const problem = 'It is not there.';
    const app = await open({ shared: shared(), media: [media(PICTURES, { problem })] });
    await app.emit(status('ready'), event);
    expect(section().textContent!.split(reason)).toHaveLength(2);
    const controls = [...section().querySelectorAll<HTMLButtonElement | HTMLInputElement>('button, input')];
    const free = controls.filter((control) => !control.disabled).map((control) => control.textContent);
    expect(free).toEqual(event.t === 'files' ? ['Stop'] : []);
    await app.emit(files('done'), status('ready'));
    expect(section().textContent).not.toContain(reason);
    expect(toggle().disabled).toBe(false);
  });

  it('takes one change at a time', async () => {
    const app = await open({ shared: shared(), media: [] });
    let answer: (chosen: boolean) => void = () => undefined;
    app.rust.answers.cu_storage_choose_shared = () => new Promise((resolve) => (answer = resolve));
    await click('Change the folder on this computer');
    const enabled = () => [...section().querySelectorAll<HTMLButtonElement | HTMLInputElement>('button, input')].filter((control) => !control.disabled);
    expect(enabled()).toEqual([]);
    await act(async () => answer(false));
    expect(enabled().length).toBeGreaterThan(3);
    expect(document.activeElement).toBe(named('Change the folder on this computer')[0]);
  });

  it('never sends a new path, nor the folders back with other changes', async () => {
    const app = await open({ shared: shared(), media: [media(PICTURES)] });
    await act(async () => toggle().click());
    await click('Change the folder on this computer');
    await click('Open');
    await click('Copy now');
    await click('Add folder');
    await click(`Remove ${PICTURES}`);
    await click('Save limits');
    await click('Save name');
    const requests = app.asked();
    expect(requests.filter(([cmd]) => cmd === 'cu_change_device')).toHaveLength(2);
    for (const [cmd, args] of requests) {
      // This one only says which is meant.
      if (cmd === 'cu_storage_remove_media') continue;
      expect(JSON.stringify(args), cmd).not.toMatch(/\/|\\|storage/);
    }
  });

  it('renames the phone as the page has it now', async () => {
    const app = await open({ shared: null, media: [] });
    await write('input[aria-label="Most steps for each goal"]', '20');
    // The list with the folders can take seconds, when a disk does not answer.
    await click('Save limits');
    app.calls.length = 0;
    await write('input[aria-label="Name of the phone"]', 'Work phone');
    await click('Save name');
    const before = app.calls.findIndex(([cmd]) => cmd === 'cu_change_device');
    expect(app.calls.slice(0, before).filter(([cmd]) => cmd === 'cu_devices')).toEqual([]);
    const { storage: _, ...sent } = device('phone-a', 'Work phone', { shared: null, media: [] });
    expect(app.asked('cu_change_device')).toEqual([['cu_change_device', { device: { ...sent, max_steps: 20 } }]]);
  });

  it('calls the button for the folder as the system does', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)');
    await open({ shared: shared(), media: [] });
    expect(named('Show in Finder', sharedPart())).toHaveLength(1);
    expect(named('Open', sharedPart())).toEqual([]);
  });

  it('says that the folders stay when logs or the phone are removed', async () => {
    const app = await open({ shared: shared(), media: [] });
    const stay = 'The shared folder, the media folders and their files are not deleted.';
    expect(container.textContent).toContain(stay);
    await click('Remove this phone');
    expect(container.querySelector('[role="dialog"]')!.textContent).toContain(`The shared folder on this computer stays too: ${HERE}`);
    await click('Cancel');
    app.phone().storage!.shared = null;
    await app.emit(files('done'));
    await click('Remove this phone');
    expect(container.querySelector('[role="dialog"]')!.textContent).not.toContain('shared folder');
    await click('Cancel');
    await act(async () => container.querySelector<HTMLButtonElement>('.device-card')!.click());
    await click('Settings');
    expect(container.textContent).toContain('Delete logs and pictures');
    expect(container.textContent).not.toContain(stay);
  });
});

describe('A goal of a phone with folders', () => {
  const goalBox = () => container.querySelector<HTMLTextAreaElement>('[aria-label="Goal"]')!;

  it('is under way with a Stop while it is prepared', async () => {
    const app = await open({ shared: shared(), media: [] }, { view: 'goal' });
    await app.emit(status('ready'));
    // The engine starts again for other media folders, and says so with the goal that waits.
    for (const step of [status('offline', 'post it'), status('ready', 'post it'), files('copying')]) {
      await app.emit(step);
      expect(goalBox().value).toBe('post it');
      expect(goalBox().readOnly).toBe(true);
      expect(named('Stop')).toHaveLength(1);
      expect(named('Start')).toEqual([]);
      expect(container.textContent).not.toContain('It can take a moment to start.');
      expect(container.querySelector('.device-view')!.textContent).not.toContain('Not connected');
      const badges = [...container.querySelectorAll('.device-card[aria-current] .badge, .device-view .badge')].map((badge) => badge.textContent);
      expect(badges).toEqual(Array(2).fill(step.t === 'status' && step.state === 'offline' ? 'Getting ready' : 'Working'));
    }
    expect(container.querySelector('.device-view-work')!.textContent).toContain('Copying files since ');
    await click('Stop');
    expect(app.asked()).toContainEqual(['cu_send', { device: 'phone-a', cmd: { t: 'stop_agent' } }]);
    const stopped = { t: 'result', ok: false, confirmed: false, cancelled: true, text: 'Stopped before it began.', seconds: 0, dollars: 0 };
    await app.emit(stopped, status('ready'), files('failed', { detail: 'Copying was stopped.' }));
    expect(container.querySelector('.device-result')!.textContent).toContain('Stopped.');
    expect(container.textContent).not.toContain('Copying files');
    expect(named('Stop')).toEqual([]);
    expect(goalBox().readOnly).toBe(false);
  });

  it('goes on when the files could not be copied, and the activity says so', async () => {
    const app = await open({ shared: shared(), media: [] }, { view: 'goal' });
    await app.emit(status('ready', 'post it'), files('failed', { detail: 'The folder is not there.' }), status('agent', 'post it'));
    expect(container.querySelector('[aria-label="Activity"]')!.textContent).toContain('Not all files were copied. The folder is not there.');
    expect(named('Stop')).toHaveLength(1);
    // It says already what happened.
    await app.emit(files('failed', { detail: 'The files could not be copied. Try it once more.' }));
    const lines = [...container.querySelectorAll('[aria-label="Activity"] li .cu-text')].map((line) => line.textContent);
    expect(lines.at(-1)).toBe('The files could not be copied. Try it once more.');
  });

  it('can be written while the files of the last one are copied, and that can be stopped', async () => {
    const app = await open({ shared: shared(), media: [] }, { view: 'goal' });
    await app.emit(status('ready'), files('copying'));
    expect(goalBox().disabled).toBe(false);
    await click('Stop');
    expect(app.asked('cu_send').at(-1)).toEqual(['cu_send', { device: 'phone-a', cmd: { t: 'stop_copy' } }]);
    await app.emit(files('done'));
    expect(named('Stop')).toEqual([]);
  });
});

describe('Events about files', () => {
  it('are kept until they are taken back, and only when they are complete', async () => {
    const app = await open({ shared: shared(), media: [] });
    await app.emit(files('done', { to_phone: 1 }));
    const before = said();
    expect(before).toContain('1 file to the phone');
    for (const wrong of [
      files('later'),
      { t: 'files', state: 'done' },
      files('done', { at: '1' }),
      files('done', { to_phone: null }),
      files('done', { from_phone: null }),
      files('done', { kept_both: null }),
      files('done', { may_return: 'yes' }),
      files('done', { skipped: [1] }),
      files('done', { skipped: 'x' }),
      files('failed', { detail: null }),
    ]) {
      await app.emit(wrong);
      expect(said()).toBe(before);
    }
    expect(createCuState().files).toBeNull();
    const kept = reduceCuEvent(createCuState(), files('copying') as never);
    expect(kept.files!.state).toBe('copying');
    expect(reduceCuEvent(kept, files('none') as never).files).toBeNull();
  });
});
