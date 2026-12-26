import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App, type AppProps } from '../src/App';
import { createSidecarBridge, isSidecarEvent, type AppToSidecar, type PendingApproval, type SidecarToApp } from '../src/bridge';
import type { CloudApi } from '../src/cloud-api';
import { ControlDevices } from '../src/components/ControlDevices';
import { createControlDevicesApi, type ControlDevice, type ControlDevicesApi } from '../src/control-devices';
import { Approve } from '../src/screens/Approve';
import { Overview } from '../src/screens/Overview';
import { Settings } from '../src/screens/Settings';
import { SetupGuide } from '../src/screens/SetupGuide';
import { createBrowserSettingsStore, DEFAULT_LOCAL_SETTINGS, type LocalSettings } from '../src/state';
import { CLOUD_SESSION, createFakeAuth, SELF_HOSTED_SESSION } from './fake-auth';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root | null = null;

beforeEach(() => {
  localStorage.clear();
  container = document.createElement('div');
  document.body.appendChild(container);
});

afterEach(() => {
  unmount();
  container.remove();
  vi.restoreAllMocks();
});

function unmount(): void {
  act(() => root?.unmount());
  root = null;
}

async function render(el: ReactElement): Promise<void> {
  root ??= createRoot(container);
  await act(async () => root!.render(el));
}

async function click(el: Element | null | undefined): Promise<void> {
  expect(el).toBeTruthy();
  await act(async () => (el as HTMLElement).click());
}

async function type(input: Element | null, value: string): Promise<void> {
  expect(input).toBeTruthy();
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
    input!.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

const press = (key: string) =>
  act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true })));

const button = (label: string, scope: ParentNode = container) =>
  [...scope.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === label);
const nameInput = () => container.querySelector<HTMLInputElement>('input[aria-label="Name of the agent"]');
const dialog = () => container.querySelector('[role="dialog"]');
const alertText = () => container.querySelector('[role="alert"]')?.textContent;
const onlyKeyedBox = () =>
  [...container.querySelectorAll('label')]
    .find((l) => l.textContent === 'Only accept agents with a device key')
    ?.querySelector<HTMLInputElement>('input[type="checkbox"]');

const USED = Date.UTC(2026, 11, 24, 9, 30);
const POSTING: ControlDevice = {
  id: 'ab2c3d4e',
  name: 'Posting agent',
  kind: 'agent',
  words: 'corn-lamp-wide-nine',
  createdAt: 1,
  lastUsedAt: USED,
  connected: false,
};
const PHONE: ControlDevice = { ...POSTING, id: 'ph2c3d4e', name: 'My phone', kind: 'phone', words: 'river-salt-moon-east', lastUsedAt: null };
const LINE = 'udk_nw2c3d4e_not-a-real-key';

/** Rust, as the window sees it. */
function fakeDevices(list: ControlDevice[] = [], onlyKeyed = false) {
  const state = { list: [...list], onlyKeyed, afterDamage: false, changed: () => {} };
  const off = vi.fn();
  const api = {
    list: vi.fn(async () => [...state.list]),
    addAgent: vi.fn(async (name: string) => {
      const device: ControlDevice = { ...POSTING, id: 'nw2c3d4e', name, lastUsedAt: null };
      state.list.push(device);
      return { device, line: LINE };
    }),
    remove: vi.fn(async (id: string) => {
      state.list = state.list.filter((d) => d.id !== id);
    }),
    onlyKeyed: vi.fn(async () => ({ on: state.onlyKeyed, afterDamage: state.afterDamage })),
    setOnlyKeyed: vi.fn(async (on: boolean) => {
      state.onlyKeyed = on;
    }),
    onChange: vi.fn(async (handler: () => void) => {
      state.changed = handler;
      return off;
    }),
  } satisfies ControlDevicesApi;
  return { api, state, off };
}

function fakeTransport() {
  let handler: (ev: SidecarToApp) => void = () => {};
  const sent: AppToSidecar[] = [];
  return {
    sent,
    emit: (ev: SidecarToApp) => act(() => handler(ev)),
    transport: {
      send: async (cmd: AppToSidecar) => void sent.push(cmd),
      listen: async (h: typeof handler) => {
        handler = h;
        return () => {};
      },
    },
  };
}

async function renderApp(props: Partial<AppProps>, settings: Partial<LocalSettings> = {}) {
  const fake = fakeTransport();
  const store = createBrowserSettingsStore();
  store.save({ ...DEFAULT_LOCAL_SETTINGS, computerName: 'Studio', firstRunDone: true, ...settings });
  const all: AppProps = { bridge: createSidecarBridge(fake.transport), auth: createFakeAuth(null), settingsStore: store, ...props };
  await render(<App {...all} />);
  return { ...fake, store };
}

const devicesCard = (devices: ControlDevicesApi, props: { onCopy?: (t: string) => void; onRemoved?: (id: string) => void } = {}) => (
  <ControlDevices devices={devices} onCopy={props.onCopy ?? (() => {})} onRemoved={props.onRemoved ?? (() => {})} />
);

describe('who may control this computer', () => {
  it('shows which devices are connected now, and follows them', async () => {
    const { api, state } = fakeDevices([POSTING, { ...PHONE, connected: true }]);
    await render(devicesCard(api));
    const shown = () => [...container.querySelectorAll('tbody tr')].map((tr) => tr.children[3]!.textContent);
    expect(shown()).toEqual([new Date(USED).toLocaleString(), 'Connected now']);
    state.list = [{ ...POSTING, connected: true }, PHONE];
    await act(async () => state.changed());
    expect(shown()).toEqual(['Connected now', 'Never']);
  });

  it('lists name, kind, four words, last use and Remove', async () => {
    const { api } = fakeDevices([POSTING, PHONE]);
    await render(devicesCard(api));
    const cells = [...container.querySelectorAll('tbody tr')].map((tr) => [...tr.children].map((td) => td.textContent));
    expect(cells).toEqual([
      ['Posting agent', 'Agent', 'corn-lamp-wide-nine', new Date(USED).toLocaleString(), 'Remove'],
      ['My phone', 'Phone', 'river-salt-moon-east', 'Never', 'Remove'],
    ]);
    expect(container.textContent).toContain('The cloud passes these connections along but cannot read or change them.');
    expect(container.textContent).toContain(
      'If you lose a device, remove it here. Removing it in the web dashboard is not enough.',
    );
    expect(container.textContent).not.toContain('Add a phone');
  });

  it('shows names as text', async () => {
    const { api } = fakeDevices([{ ...POSTING, name: '<img src=x onerror=alert(1)>' }]);
    await render(devicesCard(api));
    expect(container.querySelector('img')).toBeNull();
    expect(container.querySelector('td')?.textContent).toBe('<img src=x onerror=alert(1)>');
  });

  it('says so in one sentence when there are none', async () => {
    const { api } = fakeDevices();
    await render(devicesCard(api));
    expect(container.textContent).toContain('No device has a key yet.');
    expect(container.querySelector('table')).toBeNull();
  });

  it('marks a device whose key could not be read, and can remove it', async () => {
    const { api, state } = fakeDevices([{ ...POSTING, kind: null, words: null }]);
    await render(devicesCard(api));
    expect(container.querySelector('tbody')?.textContent).toContain('Not accepted now: its key could not be read.');
    await click(button('Remove Posting agent'));
    await click(button('Confirm remove'));
    expect(state.list).toEqual([]);
  });

  it("shows a new agent's line once and forgets it on Done", async () => {
    const { api } = fakeDevices();
    const write = vi.spyOn(Storage.prototype, 'setItem');
    const logs = (['log', 'warn', 'error', 'info', 'debug'] as const).map((m) => vi.spyOn(console, m));
    await render(devicesCard(api));
    expect(button('Add an agent')!.disabled).toBe(true);
    await type(nameInput(), '  Laptop agent ');
    await click(button('Add an agent'));
    expect(api.addAgent).toHaveBeenCalledWith('Laptop agent');
    expect(container.textContent).toContain(LINE);
    // One at a time, so that this line is not replaced unseen.
    expect(nameInput()).toBeNull();
    expect(document.activeElement?.textContent).toBe('Copy this line now. It is shown only once.');

    await click(button('Done'));
    expect(container.innerHTML).not.toContain('udk_');
    expect(container.querySelector('tbody')?.textContent).toContain('Laptop agent');
    expect(document.activeElement).toBe(nameInput());
    expect(nameInput()!.value).toBe('');

    unmount();
    await render(devicesCard(api));
    expect(container.innerHTML).not.toContain('udk_');
    expect(write).not.toHaveBeenCalled();
    for (const log of logs) expect(log).not.toHaveBeenCalled();
    expect(location.href).not.toContain('udk_');
  });

  it('Copy writes the line; the texts say it is shown only once', async () => {
    const { api } = fakeDevices();
    const onCopy = vi.fn();
    await render(devicesCard(api, { onCopy }));
    await type(nameInput(), 'Laptop agent');
    await click(button('Add an agent'));
    expect(container.textContent).toContain('Copy this line now. It is shown only once.');
    expect(container.textContent).toContain('Set it as UNSTUCK_DEVICE_KEY where your agent runs.');
    await click(button('Copy'));
    expect(onCopy).toHaveBeenCalledWith(LINE);
    expect(button('Copied')).toBeTruthy();
  });

  it('says when the line could not be copied', async () => {
    const { api } = fakeDevices();
    await render(devicesCard(api, { onCopy: () => Promise.reject(new Error('Clipboard is busy.')) }));
    await type(nameInput(), 'Laptop agent');
    await click(button('Add an agent'));
    await click(button('Copy'));
    expect(alertText()).toBe('Clipboard is busy.');
    expect(button('Copied')).toBeUndefined();
    expect(container.textContent).toContain(LINE);
  });

  it('Remove asks first, then removes', async () => {
    const { api } = fakeDevices([POSTING, PHONE]);
    const onRemoved = vi.fn();
    await render(devicesCard(api, { onRemoved }));
    await click(button('Remove Posting agent'));
    expect(dialog()?.textContent).toContain('Remove Posting agent?');
    expect(document.activeElement).toBe(button('Cancel', dialog()!));
    expect(api.remove).not.toHaveBeenCalled();

    // Kept: by the button and by Escape. The keyboard goes back to where it was.
    await click(button('Cancel'));
    expect(dialog()).toBeNull();
    expect(document.activeElement).toBe(button('Remove Posting agent'));
    await click(button('Remove Posting agent'));
    await press('Enter');
    expect(dialog()).not.toBeNull();
    await press('Escape');
    expect(dialog()).toBeNull();
    expect(api.remove).not.toHaveBeenCalled();

    await click(button('Remove Posting agent'));
    await click(button('Confirm remove'));
    expect(api.remove).toHaveBeenCalledWith('ab2c3d4e');
    expect(onRemoved).toHaveBeenCalledWith('ab2c3d4e');
    expect(dialog()).toBeNull();
    expect(container.querySelector('tbody')?.textContent).not.toContain('Posting agent');
    expect(document.activeElement?.textContent).toBe('Who may control this computer');
  });

  it('shows errors as given', async () => {
    const { api } = fakeDevices([POSTING]);
    api.addAgent.mockRejectedValueOnce('You can have at most 32 devices. Remove one first.');
    await render(devicesCard(api));
    await type(nameInput(), 'One more');
    await click(button('Add an agent'));
    expect(alertText()).toBe('You can have at most 32 devices. Remove one first.');
    expect(nameInput()!.value).toBe('One more');

    // It is out all the same: the list and the grants follow.
    const real = api.remove.getMockImplementation()!;
    api.remove.mockImplementationOnce(async (id) => {
      await real(id);
      throw 'The device can no longer control this computer, but its key could not be deleted.';
    });
    const onRemoved = vi.fn();
    await render(devicesCard(api, { onRemoved }));
    await click(button('Remove Posting agent'));
    await click(button('Confirm remove'));
    expect(alertText()).toBe('The device can no longer control this computer, but its key could not be deleted.');
    expect(container.querySelector('tbody')).toBeNull();
    expect(onRemoved).toHaveBeenCalledWith('ab2c3d4e');
  });

  it('a list that cannot be read is an error, not an empty list', async () => {
    const { api, state } = fakeDevices([POSTING]);
    api.list.mockRejectedValueOnce('The list of devices could not be read: denied');
    await render(devicesCard(api));
    expect(alertText()).toBe('The list of devices could not be read: denied');
    expect(container.textContent).not.toContain('No device has a key yet.');

    await act(async () => state.changed());
    expect(alertText()).toBeUndefined();
    expect(container.textContent).toContain('Posting agent');
  });

  it('reads the list again when Rust says so, and an older answer never replaces a newer one', async () => {
    const { api, state, off } = fakeDevices([POSTING]);
    await render(devicesCard(api));
    let late: (list: ControlDevice[]) => void = () => {};
    api.list.mockImplementationOnce(() => new Promise((resolve) => (late = resolve)));
    await act(async () => state.changed());
    state.list = [];
    await act(async () => state.changed());
    expect(container.querySelector('table')).toBeNull();
    await act(async () => late([POSTING]));
    expect(container.querySelector('table')).toBeNull();

    unmount();
    expect(off).toHaveBeenCalledTimes(1);
  });

  it('the switch "Only accept agents with a device key" saves', async () => {
    const { api, state } = fakeDevices();
    await render(devicesCard(api));
    expect(onlyKeyedBox()!.checked).toBe(false);
    await click(onlyKeyedBox());
    expect(api.setOnlyKeyed).toHaveBeenCalledWith(true);
    expect(onlyKeyedBox()!.checked).toBe(true);

    // Not saved: it shows what is enforced.
    api.setOnlyKeyed.mockRejectedValueOnce('The setting could not be saved: full');
    await click(onlyKeyedBox());
    expect(alertText()).toBe('The setting could not be saved: full');
    expect(onlyKeyedBox()!.checked).toBe(true);
    expect(state.onlyKeyed).toBe(true);
  });

  it('says why the switch is on after damage, until the person uses it', async () => {
    const { api, state } = fakeDevices([], true);
    const why = 'Turned on because the settings file was damaged. Your other settings are back to their defaults.';
    await render(devicesCard(api));
    expect(container.textContent).not.toContain(why);
    unmount();
    state.afterDamage = true;
    await render(devicesCard(api));
    expect(container.textContent).toContain(why);
    state.afterDamage = false;
    await click(onlyKeyedBox());
    expect(container.textContent).not.toContain(why);
  });

  it('the switch cannot be used while its state is not known', async () => {
    const { api } = fakeDevices();
    api.onlyKeyed.mockRejectedValue('no answer');
    await render(devicesCard(api));
    expect(onlyKeyedBox()!.disabled).toBe(true);
    expect(alertText()).toBe('no answer');
  });

  it('calls the commands of the desktop', async () => {
    const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => undefined as never);
    const listen = vi.fn(async (_event: string, handler: (e: { payload: never }) => void) => {
      handler({ payload: undefined as never });
      return () => {};
    });
    const api = createControlDevicesApi({ invoke, listen });
    const changed = vi.fn();
    await api.list();
    await api.addAgent('A');
    await api.remove('ab2c3d4e');
    await api.onlyKeyed();
    await api.setOnlyKeyed(true);
    await api.onChange(changed);
    expect(invoke.mock.calls).toEqual([
      ['devices_list'],
      ['devices_add_agent', { name: 'A' }],
      ['devices_remove', { id: 'ab2c3d4e' }],
      ['devices_only_keyed'],
      ['devices_set_only_keyed', { on: true }],
    ]);
    expect(listen.mock.calls[0]![0]).toBe('devices-changed');
    expect(changed).toHaveBeenCalledWith();
  });
});

describe('in the app', () => {
  it.each([
    ['signed out', null],
    ['on a self-hosted relay', SELF_HOSTED_SESSION],
    ['on Unstuck Cloud', CLOUD_SESSION],
  ])('works when %s', async (_name, session) => {
    const { api } = fakeDevices([POSTING]);
    const cloudApi = {
      listDevices: async () => [],
      getHistoryStats: () => Promise.reject(new Error('none')),
    } as unknown as CloudApi;
    await renderApp({ auth: createFakeAuth(session), controlDevices: api, cloudApiFactory: () => cloudApi });
    await click(button('Devices'));
    expect(container.textContent).toContain('Who may control this computer');
    expect(container.querySelectorAll('h1')).toHaveLength(1);
    // Alerts on a phone need Unstuck Cloud.
    expect(Boolean(button('Pair a phone'))).toBe(session === CLOUD_SESSION);
    await type(nameInput(), 'Laptop agent');
    await click(button('Add an agent'));
    expect(container.textContent).toContain(LINE);
  });

  it('forgets the line on leaving the page and on sign-out', async () => {
    const { api } = fakeDevices();
    const auth = createFakeAuth(SELF_HOSTED_SESSION);
    const app = await renderApp({ auth, controlDevices: api });
    await click(button('Devices'));
    await type(nameInput(), 'Laptop agent');
    await click(button('Add an agent'));
    expect(container.innerHTML).toContain('udk_');
    await click(button('Settings'));
    expect(container.innerHTML).not.toContain('udk_');
    await click(button('Devices'));
    expect(container.innerHTML).not.toContain('udk_');

    // Signed out from elsewhere, with this page open.
    await type(nameInput(), 'Office script');
    await click(button('Add an agent'));
    expect(container.innerHTML).toContain('udk_');
    app.emit({ t: 'error', error: 'auth_revoked' });
    await act(async () => {});
    expect(container.textContent).toContain('Not connected');
    expect(container.innerHTML).not.toContain('udk_');
    expect(JSON.stringify({ ...localStorage })).not.toContain('udk_');
  });

  it('removing a device drops its always-allow pairs from the settings, for good', async () => {
    const pair = (keyId: string, keyName: string) => ({ keyId, keyName, keyHint: 'hint', profileId: 'p', profileName: 'Work' });
    const { api } = fakeDevices([POSTING]);
    const app = await renderApp(
      { auth: createFakeAuth(SELF_HOSTED_SESSION), controlDevices: api },
      { allowedKeys: [pair('key_1', 'Claude'), pair('device:ab2c3d4e', 'Posting agent')] },
    );
    app.emit({ t: 'always_allowed', ...pair('device:ab2c3d4e', 'Posting agent'), profileId: 'q' });
    expect(app.store.load().allowedKeys).toHaveLength(3);
    await click(button('Devices'));
    await click(button('Remove Posting agent'));
    await click(button('Confirm remove'));
    expect(app.store.load().allowedKeys).toEqual([pair('key_1', 'Claude')]);

    // The next grant does not bring them back.
    app.emit({ t: 'always_allowed', ...pair('key_2', 'Cursor') });
    expect(app.store.load().allowedKeys.map((k) => k.keyId)).toEqual(['key_1', 'key_2']);
    await click(button('Settings'));
    expect(container.textContent).not.toContain('Posting agent');
  });

  it("Settings shows a device's name, not its id", async () => {
    const allowedKeys = [
      { keyId: 'device:ab2c3d4e', keyHint: 'ab2c3d4e', keyName: 'Posting agent', profileId: 'p', profileName: 'Work' },
      { keyId: 'key_1', keyHint: '1234', keyName: 'Claude', profileId: 'p', profileName: 'Work' },
    ];
    await render(
      <Settings
        mode="cloud"
        relayUrl="wss://relay"
        settings={{ ...DEFAULT_LOCAL_SETTINGS, allowedKeys }}
        onUpdateSettings={() => {}}
        onRenameComputer={async () => {}}
        onToggleAutostart={async () => {}}
        onSignOut={async () => {}}
      />,
    );
    expect([...container.querySelectorAll('li span')].map((s) => s.textContent)).toEqual([
      'Posting agent (device key) on Work',
      'An agent that calls itself “Claude” (…1234) on Work',
    ]);
    // What a screen reader says is no surer of the name.
    expect([...container.querySelectorAll('li button')].map((b) => b.getAttribute('aria-label'))).toEqual([
      'Remove Posting agent on Work',
      'Remove an agent that calls itself “Claude” on Work',
    ]);
  });

  it('the setup guide offers that switch, off', async () => {
    const { api } = fakeDevices();
    await renderApp({ auth: createFakeAuth(SELF_HOSTED_SESSION), controlDevices: api }, { firstRunDone: false });
    for (let i = 0; i < 3; i++) await click(button('Next'));
    expect(onlyKeyedBox()!.checked).toBe(false);
    expect(api.setOnlyKeyed).not.toHaveBeenCalled();
    await click(onlyKeyedBox());
    expect(api.setOnlyKeyed).toHaveBeenCalledWith(true);
  });

  it('the setup guide goes without the switch where there is none', async () => {
    await render(
      <SetupGuide
        computerName="Studio"
        mode="cloud"
        agent={null}
        error={null}
        onOpenAgentBrowser={async () => {}}
        onCopy={() => {}}
        onOpenKeys={() => {}}
        onDone={() => {}}
      />,
    );
    for (let i = 0; i < 3; i++) await click(button('Next'));
    expect(onlyKeyedBox()).toBeUndefined();
  });
});

describe('device key or not', () => {
  const REQUEST: PendingApproval = {
    sessionId: 's1',
    keyId: 'key_1',
    keyName: 'Posting agent',
    keyHint: 'ab12',
    profileId: 'work',
    profileName: 'Work',
  };

  it('the approval window and the connected agent show "Device key confirmed" or "No device key"', async () => {
    await render(<Approve approval={{ ...REQUEST, keyed: true }} onDecision={() => {}} />);
    expect(container.textContent).toContain('Device key confirmed');
    expect(container.querySelector('p')?.textContent).toBe('Allow Posting agent to use Work?');

    // The same name without a key: the agent chose it.
    for (const keyed of [false, undefined, 'true' as unknown as boolean]) {
      await render(<Approve approval={{ ...REQUEST, keyed }} onDecision={() => {}} />);
      expect(container.textContent).toContain('No device key');
      expect(container.textContent).not.toContain('Device key confirmed');
      expect(container.querySelector('p')?.textContent).toBe(
        'Allow an agent that calls itself “Posting agent” (key …ab12) to use Work?',
      );
    }

    const agent = { keyName: 'Posting agent', profileId: 'p', profileName: 'Work' };
    const overview = (keyed?: boolean) => (
      <Overview
        mode="self-hosted"
        status="agent"
        agent={{ ...agent, keyed }}
        computerName="Studio"
        cloudApi={null}
        onStopAgent={() => {}}
        onCopy={() => {}}
      />
    );
    await render(overview(true));
    expect(container.textContent).toContain('Device key confirmed');
    await render(overview());
    expect(container.textContent).toContain('No device key');
    expect(container.textContent).not.toContain('Device key confirmed');
  });

  it('the banner in the main window shows it too', async () => {
    const app = await renderApp({ auth: createFakeAuth(SELF_HOSTED_SESSION) });
    app.emit({ t: 'approve_request', ...REQUEST, keyed: false });
    const banner = () => container.querySelector('.connect-banner')?.textContent;
    expect(banner()).toContain('An agent that calls itself “Posting agent” wants to use Work.');
    expect(banner()).toContain('No device key');
    app.emit({ t: 'approve_request', ...REQUEST, sessionId: 's2', keyed: true });
    expect(banner()).toContain('Device key confirmed');
    expect(banner()).toMatch(/^Posting agent wants to use Work\./);
  });

  it.each([
    [true, false],
    [false, true],
    [undefined, true],
  ])('no place shows the name of an agent without a key as a fact (keyed: %s)', async (keyed, quoted) => {
    const app = await renderApp({ auth: createFakeAuth(SELF_HOSTED_SESSION) });
    app.emit({ t: 'status', state: 'agent', agent: { keyName: 'Posting agent', profileId: 'p', profileName: 'Work', keyed } });
    const names = () => {
      const text = container.textContent!;
      const all = text.split('Posting agent').length - 1;
      return { all, quoted: text.split('calls itself “Posting agent”').length - 1 };
    };
    for (const page of ['Overview', 'Browsers & Sessions', 'Setup guide']) {
      if (page === 'Setup guide') await click(button('Overview'));
      await click(button(page));
      if (page === 'Setup guide') for (let i = 0; i < 2; i++) await click(button('Next'));
      const found = names();
      expect(found.all).toBeGreaterThan(0);
      expect(found.quoted).toBe(quoted ? found.all : 0);
      if (page !== 'Setup guide') expect(button(quoted ? 'Stop agent' : 'Stop Posting agent')).toBeTruthy();
    }
  });

  it('only a real true or false from the engine is read', () => {
    const agent = { keyName: 'a', profileId: 'p', profileName: 'n' };
    expect(isSidecarEvent({ t: 'approve_request', ...REQUEST, keyed: true })).toBe(true);
    expect(isSidecarEvent({ t: 'approve_request', ...REQUEST, keyed: 'true' })).toBe(false);
    expect(isSidecarEvent({ t: 'status', state: 'agent', agent: { ...agent, keyed: false } })).toBe(true);
    expect(isSidecarEvent({ t: 'status', state: 'agent', agent: { ...agent, keyed: 1 } })).toBe(false);
  });

  it('an open approval window shows the newest request and answers that one', async () => {
    const windows = {
      openApprove: async () => {},
      openNeedsYou: async () => {},
      closeAuxiliary: vi.fn(async () => {}),
      getInitialPrompt: async () => ({ ...REQUEST, keyed: true }),
    };
    const app = await renderApp({ windowKind: 'approve', windows });
    expect(container.textContent).toContain('Device key confirmed');
    const before = button('Allow once');

    app.emit({ t: 'approval_closed', sessionId: 's1' });
    app.emit({ t: 'approve_request', ...REQUEST, sessionId: 's2', profileName: 'Bank', keyed: false });
    expect(container.textContent).toContain('No device key');
    expect(container.textContent).toContain('Bank');
    // A new button: a click that began on the old question does not answer this one.
    expect(button('Allow once')).not.toBe(before);
    await click(button('Allow once'));
    expect(app.sent).toEqual([{ t: 'approve', sessionId: 's2', decision: 'once' }]);
    // The first request is over, so it does not come back.
    expect(container.textContent).toContain('No pending approval.');
  });
});
